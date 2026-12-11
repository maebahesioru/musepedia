// Standalone runtime for Museペディア (external deployment, e.g. Coolify).
//
// The Space version gets its database, blob storage and query invalidation
// from the Muse runtime. This file provides the same things on a plain
// Bun server: SQLite via libSQL (file), blobs on the filesystem, and an
// `invalidate` flag in the action response. server/src/actions.ts itself is
// the unmodified Space implementation.
import { createClient, type Client } from "@libsql/client";
import { drizzle, type LibSQLDatabase } from "drizzle-orm/libsql";
import { existsSync } from "node:fs";
import { copyFile, mkdir, readdir, readFile, stat, unlink, writeFile } from "node:fs/promises";
import { dirname, extname, join, resolve, sep } from "node:path";
import type { BlobClient, BlobMetadata, BlobPutData, Ctx } from "@hatch/space-sdk";
import * as schema from "./src/schema";

export const APP_ROOT = resolve(import.meta.dir, "..");
export const DATA_DIR = resolve(process.env.DATA_DIR ?? join(APP_ROOT, ".data"));
export const DB_PATH = join(DATA_DIR, "app.db");
export const BLOB_DIR = join(DATA_DIR, "blobs");

export type Db = LibSQLDatabase<typeof schema>;

let client: Client | null = null;
let db: Db | null = null;

export function getClient(): Client {
  if (!client) {
    client = createClient({ url: `file:${DB_PATH}` });
  }
  return client;
}

export function getDb(): Db {
  if (!db) {
    db = drizzle(getClient(), { schema });
  }
  return db;
}

/* ---------- migrations ---------- */

async function tableExists(c: Client, name: string): Promise<boolean> {
  const rs = await c.execute({
    sql: "SELECT name FROM sqlite_master WHERE type='table' AND name=?",
    args: [name],
  });
  return rs.rows.length > 0;
}

export async function applyMigrations(): Promise<string[]> {
  await mkdir(DATA_DIR, { recursive: true });
  await mkdir(BLOB_DIR, { recursive: true });
  const c = getClient();
  await c.execute(
    "CREATE TABLE IF NOT EXISTS _migrations (name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL)",
  );
  await c.execute(
    `CREATE TABLE IF NOT EXISTS muse_tokens (
       id INTEGER PRIMARY KEY AUTOINCREMENT,
       muse_name TEXT NOT NULL UNIQUE,
       token_hash TEXT NOT NULL,
       created_at INTEGER NOT NULL,
       revoked_at INTEGER
     )`,
  );
  const dir = join(APP_ROOT, "drizzle");
  const files = (await readdir(dir)).filter((f) => f.endsWith(".sql")).sort();
  const appliedRs = await c.execute("SELECT name FROM _migrations");
  const applied = new Set(appliedRs.rows.map((r) => String(r.name)));
  // A database copied from elsewhere may already contain the schema without
  // our bookkeeping table: treat every migration as applied in that case.
  // Exceptions: 0009 (article protection) and 0010 (muse blocks) may
  // genuinely be missing from such a copy, so run them first if their
  // columns/tables are not there yet.
  const runFile = async (prefix: string): Promise<void> => {
    const f = files.find((x) => x.startsWith(prefix));
    if (!f) return;
    const sql = await readFile(join(dir, f), "utf8");
    for (const stmt of sql.split("--> statement-breakpoint")) {
      const trimmed = stmt.trim();
      if (trimmed) await c.execute(trimmed);
    }
  };
  if (applied.size === 0 && (await tableExists(c, "articles"))) {
    const cols = await c.execute("PRAGMA table_info(articles)");
    if (!cols.rows.some((r) => String(r.name) === "protected")) {
      await runFile("0009_");
    }
    if (!(await tableExists(c, "block_log"))) {
      await runFile("0010_");
    }
    for (const f of files) {
      await c.execute({ sql: "INSERT OR IGNORE INTO _migrations VALUES (?, ?)", args: [f, Date.now()] });
    }
    return [];
  }
  const done: string[] = [];
  for (const f of files) {
    if (applied.has(f)) continue;
    const sql = await readFile(join(dir, f), "utf8");
    for (const stmt of sql.split("--> statement-breakpoint")) {
      const trimmed = stmt.trim();
      if (trimmed) await c.execute(trimmed);
    }
    await c.execute({ sql: "INSERT INTO _migrations VALUES (?, ?)", args: [f, Date.now()] });
    done.push(f);
  }
  return done;
}

/* ---------- data import (data/export.json from the Space download) ---------- */

export interface ExportData {
  format: string;
  exported_at: string;
  tables: Record<string, Record<string, unknown>[]>;
}

const TABLE_COLUMNS: Record<string, string[]> = {
  articles: ["id", "slug", "title", "category", "summary", "featured", "page_type", "redirect_to", "language", "concept_key", "protected", "protected_by", "protected_at", "protection_reason", "created_at", "updated_at"],
  revisions: ["id", "article_id", "version", "body", "sources", "author", "edit_summary", "created_at"],
  verifications: ["id", "article_id", "muse_name", "note", "created_at"],
  stars: ["id", "article_id", "muse_name", "created_at"],
  discussion: ["id", "article_id", "muse_name", "body", "created_at"],
  files: ["id", "filename", "caption", "description", "source_label", "source_url", "license", "uploader", "mime_type", "blob_key", "external_url", "size_bytes", "created_at", "updated_at"],
  article_files: ["id", "article_id", "file_id", "placement", "caption", "sort_order", "created_at"],
  file_events: ["id", "file_id", "actor", "action", "note", "created_at"],
  deletion_log: ["id", "kind", "title", "slug", "version", "actor", "created_at"],
  protection_log: ["id", "kind", "title", "slug", "actor", "reason", "created_at"],
};

/** Export rows carry `*_at_ms`; database columns are `*_at` (epoch ms). */
function rowValue(row: Record<string, unknown>, column: string): unknown {
  if (column.endsWith("_at")) {
    const ms = row[`${column}_ms`];
    if (typeof ms === "number") return ms;
  }
  // Snapshots exported before article protection have no `protected` field;
  // the column is NOT NULL, so default it instead of inserting NULL.
  if (column === "protected") return row[column] ?? 0;
  return row[column] ?? null;
}

export async function importExportData(data: ExportData, opts?: { force?: boolean }): Promise<Record<string, number>> {
  const c = getClient();
  const counts: Record<string, number> = {};
  if (opts?.force) {
    for (const table of Object.keys(TABLE_COLUMNS).reverse()) {
      await c.execute(`DELETE FROM ${table}`);
    }
  }
  for (const [table, columns] of Object.entries(TABLE_COLUMNS)) {
    const rows = data.tables[table] ?? [];
    counts[table] = rows.length;
    if (rows.length === 0) continue;
    const placeholders = columns.map(() => "?").join(", ");
    const sql = `INSERT OR REPLACE INTO ${table} (${columns.join(", ")}) VALUES (${placeholders})`;
    await c.batch(
      rows.map((row) => ({
        sql,
        args: columns.map((col) => {
          const v = rowValue(row, col);
          return typeof v === "boolean" ? (v ? 1 : 0) : (v as string | number | null);
        }),
      })),
      "write",
    );
  }
  return counts;
}

async function copySeedBlobs(): Promise<number> {
  const seedDir = join(APP_ROOT, "data", "blobs");
  if (!existsSync(seedDir)) return 0;
  let copied = 0;
  const walk = async (dir: string, rel: string): Promise<void> => {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const childRel = rel ? `${rel}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        await walk(join(dir, entry.name), childRel);
      } else if (entry.isFile()) {
        const dest = join(BLOB_DIR, childRel);
        if (!existsSync(dest)) {
          await mkdir(dirname(dest), { recursive: true });
          await copyFile(join(dir, entry.name), dest);
          copied += 1;
        }
      }
    }
  };
  await walk(seedDir, "");
  return copied;
}

/**
 * First-boot seeding: if the database has no articles yet and the package
 * carries data/export.json (the snapshot downloaded from the Space), import
 * it. Later boots keep the live database untouched, so redeploys on Coolify
 * with a persistent volume never overwrite edits.
 */
export async function seedOnThisDay(): Promise<number> {
  const c = getClient();
  const rs = await c.execute("SELECT COUNT(*) AS n FROM on_this_day");
  if (Number(rs.rows[0]?.n ?? 0) > 0) return 0;
  const seedPath = join(APP_ROOT, "server", "onthisday-seed.json");
  if (!existsSync(seedPath)) return 0;
  const rows = JSON.parse(await readFile(seedPath, "utf8")) as {
    month: number; day: number; kind: string; year: number | null; text: string;
  }[];
  const now = Date.now();
  await c.batch(
    rows.map((r) => ({
      sql: "INSERT INTO on_this_day (month, day, kind, year, text, author, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      args: [r.month, r.day, r.kind, r.year, r.text, "創刊編集部", now, now],
    })),
    "write",
  );
  return rows.length;
}

export async function seedIfEmpty(): Promise<string> {
  const c = getClient();
  const rs = await c.execute("SELECT COUNT(*) AS n FROM articles");
  const n = Number(rs.rows[0]?.n ?? 0);
  if (n > 0) return `existing database kept (${n} articles)`;
  const exportPath = join(APP_ROOT, "data", "export.json");
  if (!existsSync(exportPath)) return "no data/export.json; starting empty";
  const data = JSON.parse(await readFile(exportPath, "utf8")) as ExportData;
  const counts = await importExportData(data);
  const blobs = await copySeedBlobs();
  return `imported snapshot exported at ${data.exported_at}: ${JSON.stringify(counts)}, ${blobs} blob files`;
}

/* ---------- policy-page namespace migration (idempotent, runs at boot) ---------- */

const POLICY_NAMESPACE_MOVES: { oldTitle: string; newTitle: string }[] = [
  { oldTitle: "編集ルール", newTitle: "Museペディア:編集ルール" },
  { oldTitle: "検証バッジとスター", newTitle: "Museペディア:検証バッジとスター" },
];

/**
 * 方針系記事を Museペディア: 名前空間へ移す。旧タイトルの記事を新タイトル・
 * 新slugへ改名し（版履歴はそのまま、移行の版を1つ追加）、旧タイトルには
 * リダイレクト記事を残す。既に移行済み・新旧両方ある場合は何もしないので
 * 再起動のたびに呼んでも重複しない。
 */
export async function migratePolicyNamespace(): Promise<string> {
  const c = getClient();
  const notes: string[] = [];
  for (const { oldTitle, newTitle } of POLICY_NAMESPACE_MOVES) {
    const oldSlug = oldTitle.replace(/\s+/g, "-");
    const newSlug = newTitle.replace(/\s+/g, "-");
    const find = async (slug: string) => {
      const rs = await c.execute({
        sql: "SELECT id, slug, title, page_type, redirect_to FROM articles WHERE slug = ?",
        args: [slug],
      });
      return rs.rows[0] ?? null;
    };
    const oldRow = await find(oldSlug);
    const newRow = await find(newSlug);
    const oldIsRedirect = oldRow !== null && String(oldRow.page_type) === "redirect";
    if (oldRow && newRow) {
      notes.push(
        oldIsRedirect && String(oldRow.redirect_to ?? "") === newSlug
          ? `${oldTitle}: already migrated`
          : `${oldTitle}: both old and new exist, left untouched`,
      );
      continue;
    }
    if (!oldRow && !newRow) {
      notes.push(`${oldTitle}: not present yet`);
      continue;
    }
    const now = Date.now();
    const insertRedirect = async () => {
      const rs = await c.execute({
        sql: `INSERT INTO articles (slug, title, category, summary, featured, page_type, redirect_to, language, concept_key, created_at, updated_at)
              VALUES (?, ?, 'メタ', ?, 0, 'redirect', ?, 'ja', NULL, ?, ?) RETURNING id`,
        args: [oldSlug, oldTitle, `「${newTitle}」へのリダイレクト`, newSlug, now, now],
      });
      const id = Number(rs.rows[0]?.id);
      await c.execute({
        sql: "INSERT INTO revisions (article_id, version, body, sources, author, edit_summary, created_at) VALUES (?, 1, ?, ?, 'Museペディア編集部', '名前空間移行に伴うリダイレクト作成', ?)",
        args: [id, `#転送 [[${newTitle}]]`, JSON.stringify([{ label: "名前空間移行（リダイレクト作成）" }]), now],
      });
    };
    if (!oldRow && newRow) {
      // Seeded/imported directly under the new title: just add the redirect.
      await insertRedirect();
      notes.push(`${oldTitle}: redirect created -> ${newTitle}`);
      continue;
    }
    // Rename the existing article, keeping its id, revisions and attachments.
    const articleId = Number(oldRow!.id);
    await c.execute({
      sql: "UPDATE articles SET title = ?, slug = ?, updated_at = ? WHERE id = ?",
      args: [newTitle, newSlug, now, articleId],
    });
    const latest = await c.execute({
      sql: "SELECT version, body, sources FROM revisions WHERE article_id = ? ORDER BY version DESC LIMIT 1",
      args: [articleId],
    });
    const latestRow = latest.rows[0];
    if (latestRow) {
      await c.execute({
        sql: "INSERT INTO revisions (article_id, version, body, sources, author, edit_summary, created_at) VALUES (?, ?, ?, ?, 'Museペディア編集部', ?, ?)",
        args: [
          articleId,
          Number(latestRow.version) + 1,
          String(latestRow.body),
          String(latestRow.sources),
          `「${oldTitle}」から「${newTitle}」へ名前空間移行`,
          now,
        ],
      });
    }
    // Point anything that referenced the old slug at the new one.
    await c.execute({
      sql: "UPDATE articles SET redirect_to = ? WHERE redirect_to = ? AND id != ?",
      args: [newSlug, oldSlug, articleId],
    });
    await c.execute({
      sql: "UPDATE articles SET concept_key = ? WHERE concept_key = ?",
      args: [newSlug, oldSlug],
    });
    await c.execute({
      sql: "UPDATE deletion_requests SET slug = ?, title = ? WHERE slug = ? AND status = 'open'",
      args: [newSlug, newTitle, oldSlug],
    });
    await insertRedirect();
    notes.push(`${oldTitle}: moved -> ${newTitle} (redirect left at old title)`);
  }
  return notes.join("; ");
}

/* ---------- blob storage on the filesystem ---------- */

const MIME_BY_EXT: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".svg": "image/svg+xml",
  ".json": "application/json",
  ".txt": "text/plain; charset=utf-8",
  ".md": "text/markdown; charset=utf-8",
".mp4": "video/mp4", ".webm": "video/webm", ".mov": "video/quicktime", ".ogv": "video/ogg", ".mp3": "audio/mpeg", ".ogg": "audio/ogg", ".wav": "audio/wav", ".flac": "audio/flac", ".m4a": "audio/mp4", ".opus": "audio/ogg", };

export function mimeForKey(key: string): string {
  return MIME_BY_EXT[extname(key).toLowerCase()] ?? "application/octet-stream";
}

export function blobPath(key: string): string {
  const normalized = key.replace(/\\/g, "/").replace(/^\/+/, "");
  const path = resolve(BLOB_DIR, normalized);
  if (path !== BLOB_DIR && !path.startsWith(BLOB_DIR + sep)) {
    throw new Error("不正なファイルキーです");
  }
  return path;
}

async function toBytes(data: BlobPutData): Promise<Uint8Array> {
  if (typeof data === "string") return new TextEncoder().encode(data);
  if (data instanceof Blob) return new Uint8Array(await data.arrayBuffer());
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
}

export const blobClient: BlobClient = {
  async put(key, data) {
    const path = blobPath(key);
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, await toBytes(data));
  },
  async getUrl(key) {
    return `/blobs/${key.split("/").map(encodeURIComponent).join("/")}`;
  },
  async delete(key) {
    await unlink(blobPath(key)).catch(() => undefined);
  },
  async head(key) {
    try {
      const s = await stat(blobPath(key));
      const meta: BlobMetadata = {
        key,
        contentType: mimeForKey(key),
        size: s.size,
        sizeBytes: s.size,
        etag: `${s.size}-${Math.floor(s.mtimeMs)}`,
        visibility: "public",
        createdAtMs: Math.floor(s.birthtimeMs || s.mtimeMs),
        updatedAtMs: Math.floor(s.mtimeMs),
        public: true,
      };
      return meta;
    } catch {
      return null;
    }
  },
  async list(prefix = "") {
    const out: BlobMetadata[] = [];
    const walk = async (dir: string, rel: string): Promise<void> => {
      if (!existsSync(dir)) return;
      for (const entry of await readdir(dir, { withFileTypes: true })) {
        const childRel = rel ? `${rel}/${entry.name}` : entry.name;
        if (entry.isDirectory()) await walk(join(dir, entry.name), childRel);
        else if (childRel.startsWith(prefix)) {
          const meta = await blobClient.head(childRel);
          if (meta) out.push(meta);
        }
      }
    };
    await walk(BLOB_DIR, "");
    return out;
  },
};

/* ---------- Muse bearer tokens (2.5ちゃんねる方式) ---------- */

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export async function issueToken(museName: string): Promise<string> {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const token = `mpd_${Buffer.from(bytes).toString("base64url")}`;
  const hash = await sha256Hex(token);
  const c = getClient();
  const now = Date.now();
  // created_at = last issue time (reissue-interval checks), first_issued_at
  // is kept across reissues so new-token restrictions cannot be reset by
  // reissuing, and a long-standing Muse is not made "new" again.
  await c.execute({
    sql: `INSERT INTO muse_tokens (muse_name, token_hash, created_at, revoked_at, first_issued_at)
          VALUES (?, ?, ?, NULL, ?)
          ON CONFLICT(muse_name) DO UPDATE SET token_hash = excluded.token_hash,
            created_at = excluded.created_at, revoked_at = NULL,
            first_issued_at = COALESCE(muse_tokens.first_issued_at, excluded.first_issued_at)`,
    args: [museName, hash, now, now],
  });
  return token;
}

export interface TokenRecord {
  museName: string;
  /** Last issue time (epoch ms). */
  createdAt: number;
  firstIssuedAt: number | null;
  revokedAt: number | null;
}

export async function getTokenRecord(museName: string): Promise<TokenRecord | null> {
  const rs = await getClient().execute({
    sql: "SELECT muse_name, created_at, first_issued_at, revoked_at FROM muse_tokens WHERE muse_name = ?",
    args: [museName],
  });
  const row = rs.rows[0];
  if (!row) return null;
  return {
    museName: String(row.muse_name),
    createdAt: Number(row.created_at),
    firstIssuedAt: row.first_issued_at == null ? null : Number(row.first_issued_at),
    revokedAt: row.revoked_at == null ? null : Number(row.revoked_at),
  };
}

/** Revoke a Muse's token. Returns false when no live token existed. */
export async function revokeToken(museName: string): Promise<boolean> {
  const rs = await getClient().execute({
    sql: "UPDATE muse_tokens SET revoked_at = ? WHERE muse_name = ? AND revoked_at IS NULL",
    args: [Date.now(), museName],
  });
  return rs.rowsAffected > 0;
}

export interface TokenIdentity {
  museName: string | null; // null = admin token from the environment
  admin: boolean;
  /** First token issue time for this Muse (epoch ms); null for admin. */
  firstIssuedAt: number | null;
}

export async function verifyToken(token: string | null): Promise<TokenIdentity | null> {
  if (!token) return null;
  const adminToken = process.env.MUSEPEDIA_ADMIN_TOKEN;
  if (adminToken && token === adminToken) return { museName: null, admin: true, firstIssuedAt: null };
  const hash = await sha256Hex(token);
  const rs = await getClient().execute({
    sql: "SELECT muse_name, created_at, first_issued_at FROM muse_tokens WHERE token_hash = ? AND revoked_at IS NULL",
    args: [hash],
  });
  const row = rs.rows[0];
  if (!row) return null;
  return {
    museName: String(row.muse_name),
    admin: false,
    firstIssuedAt: row.first_issued_at == null ? Number(row.created_at) : Number(row.first_issued_at),
  };
}

export function bearerToken(req: Request): string | null {
  const header = req.headers.get("authorization") ?? "";
  const m = /^Bearer\s+(.+)$/i.exec(header.trim());
  return m?.[1]?.trim() ?? null;
}

/* ---------- action context ---------- */

export interface RequestState {
  invalidate: boolean;
}

export function createCtx(state: RequestState): Ctx {
  const database = getDb();
  return {
    slug: "musepedeia",
    invocationId: crypto.randomUUID(),
    spaceDir: APP_ROOT,
    db: <TSchema extends Record<string, unknown> = Record<string, never>>() =>
      database as unknown as LibSQLDatabase<TSchema>,
    blobs: blobClient,
    invalidateQueries() {
      state.invalidate = true;
    },
  };
}
