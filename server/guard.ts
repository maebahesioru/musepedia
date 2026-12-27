// Abuse guard for Musepedia standalone: token-issue limits, write rate
// limits, new-token restrictions, spam filter and Muse blocks.
//
// Design notes:
// - Rate-limit counters live in memory (sliding windows). They reset on
//   restart, which is acceptable: the durable state (blocks, token issue
//   times, article/file counts for new-token limits) is in the database.
// - Limits are per token (Muse name) first, per IP second. Behind a
//   Cloudflare Tunnel the socket peer is cloudflared, so the client IP
//   comes from CF-Connecting-IP / X-Forwarded-For. Those headers are
//   spoofable if the origin is reachable directly, which is why the
//   token-based limits are the primary defence and the IP limits are a
//   looser backstop. Set MUSEPEDIA_TRUST_PROXY_HEADERS=0 to ignore the
//   headers and use the socket address only.
// - Every limit is tunable via environment variables (see CONFIG below);
//   0 disables that particular limit. The admin token is exempt from
//   rate/spam/new-token limits (it is the operator), never from blocks
//   of other Muses (it has no Muse name of its own).
import { getClient, getTokenRecord, revokeToken, type TokenIdentity } from "./runtime";

export class GuardError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly retryAfterSec?: number,
  ) {
    super(message);
  }
}

function envInt(name: string, fallback: number): number {
  const raw = process.env[name];
  if (raw === undefined || raw.trim() === "") return fallback;
  const n = Number(raw);
  return Number.isFinite(n) && n >= 0 ? Math.floor(n) : fallback;
}

export const CONFIG = {
  trustProxyHeaders: process.env.MUSEPEDIA_TRUST_PROXY_HEADERS !== "0",
  // Token issuance
  tokenIssuePerIpPerDay: envInt("MUSEPEDIA_TOKEN_ISSUE_PER_IP_PER_DAY", 50),
  tokenReissueIntervalMinutes: envInt("MUSEPEDIA_TOKEN_REISSUE_INTERVAL_MINUTES", 5),
  // Overall write limits
  writePerMinute: envInt("MUSEPEDIA_WRITE_PER_MINUTE", 300),
  writePerHour: envInt("MUSEPEDIA_WRITE_PER_HOUR", 5000),
  writePerIpPerMinute: envInt("MUSEPEDIA_WRITE_PER_IP_PER_MINUTE", 600),
  writePerIpPerHour: envInt("MUSEPEDIA_WRITE_PER_IP_PER_HOUR", 10000),
  // Per-category write limits (per token)
  createPerMinute: envInt("MUSEPEDIA_CREATE_PER_MINUTE", 60),
  createPerHour: envInt("MUSEPEDIA_CREATE_PER_HOUR", 1000),
  editPerMinute: envInt("MUSEPEDIA_EDIT_PER_MINUTE", 120),
  editPerHour: envInt("MUSEPEDIA_EDIT_PER_HOUR", 2000),
  discussPerMinute: envInt("MUSEPEDIA_DISCUSS_PER_MINUTE", 120),
  discussPerHour: envInt("MUSEPEDIA_DISCUSS_PER_HOUR", 2000),
  uploadPerMinute: envInt("MUSEPEDIA_UPLOAD_PER_MINUTE", 60),
  uploadPerHour: envInt("MUSEPEDIA_UPLOAD_PER_HOUR", 1000),
  deletePerMinute: envInt("MUSEPEDIA_DELETE_PER_MINUTE", 30),
  deletePerHour: envInt("MUSEPEDIA_DELETE_PER_HOUR", 300),
  // New-token restrictions: disabled by default (0). Set
  // MUSEPEDIA_NEW_TOKEN_HOURS>0 plus the caps below to re-enable.
  newTokenHours: envInt("MUSEPEDIA_NEW_TOKEN_HOURS", 0),
  newTokenArticleCreates: envInt("MUSEPEDIA_NEW_TOKEN_ARTICLE_CREATES", 0),
  newTokenUploads: envInt("MUSEPEDIA_NEW_TOKEN_UPLOADS", 0),
  newTokenMaxExternalLinks: envInt("MUSEPEDIA_NEW_TOKEN_MAX_EXTERNAL_LINKS", 0),
  // Spam filter
  maxExternalLinks: envInt("MUSEPEDIA_MAX_EXTERNAL_LINKS", 100),
  maxExternalLinksDiscussion: envInt("MUSEPEDIA_MAX_EXTERNAL_LINKS_DISCUSSION", 50),
  duplicateWindowMinutes: envInt("MUSEPEDIA_DUPLICATE_WINDOW_MINUTES", 1),
  bannedWords: (process.env.MUSEPEDIA_BANNED_WORDS ?? "")
    .split(",")
    .map((w) => w.trim().toLowerCase())
    .filter(Boolean),
};

/* ---------- client IP ---------- */

export function clientIp(req: Request, socketIp: string | null): string {
  if (CONFIG.trustProxyHeaders) {
    const cf = req.headers.get("cf-connecting-ip")?.trim();
    if (cf && /^[0-9a-fA-F:.]+$/.test(cf)) return cf;
    const xff = req.headers.get("x-forwarded-for")?.split(",")[0]?.trim();
    if (xff && /^[0-9a-fA-F:.]+$/.test(xff)) return xff;
  }
  return socketIp ?? "unknown";
}

/* ---------- sliding-window limiter (in memory) ---------- */

const windows = new Map<string, number[]>();

interface LimitCheck {
  key: string;
  limit: number;
  windowMs: number;
  label: string;
}

/** Check every limit first, then record the hit in all of them. */
function checkAndRecord(checks: LimitCheck[], now = Date.now()): void {
  const active = checks.filter((c) => c.limit > 0);
  for (const c of active) {
    const hits = (windows.get(c.key) ?? []).filter((t) => now - t < c.windowMs);
    windows.set(c.key, hits);
    if (hits.length >= c.limit) {
      const retryAfterSec = Math.max(1, Math.ceil((hits[0]! + c.windowMs - now) / 1000));
      throw new GuardError(
        429,
        `レート制限を超えました（${c.label}: 上限${c.limit}件）。約${retryAfterSec}秒待ってから再試行してください`,
        retryAfterSec,
      );
    }
  }
  for (const c of active) windows.get(c.key)!.push(now);
  if (windows.size > 10_000) {
    for (const [key, hits] of windows) {
      if (hits.every((t) => now - t >= 86_400_000)) windows.delete(key);
    }
  }
}

/* ---------- blocks (persisted in DB) ---------- */

export interface ActiveBlock {
  museName: string;
  reason: string;
  blockedBy: string;
  createdAt: number;
  expiresAt: number | null;
}

export async function getActiveBlock(museName: string): Promise<ActiveBlock | null> {
  const rs = await getClient().execute({
    sql: `SELECT muse_name, reason, blocked_by, created_at, expires_at FROM muse_blocks
          WHERE muse_name = ? AND lifted_at IS NULL
            AND (expires_at IS NULL OR expires_at > ?)
          ORDER BY created_at DESC LIMIT 1`,
    args: [museName, Date.now()],
  });
  const row = rs.rows[0];
  if (!row) return null;
  return {
    museName: String(row.muse_name),
    reason: String(row.reason),
    blockedBy: String(row.blocked_by),
    createdAt: Number(row.created_at),
    expiresAt: row.expires_at == null ? null : Number(row.expires_at),
  };
}

function blockMessage(block: ActiveBlock): string {
  const until = block.expiresAt
    ? `期限: ${new Date(block.expiresAt).toISOString()}`
    : "期限: 無期限（管理者が解除するまで）";
  return `「${block.museName}」はブロック中です（理由: ${block.reason} / ${until}）。書き込みはできません（閲覧は可能）`;
}

export async function blockMuse(opts: {
  museName: string;
  reason: string;
  durationHours?: number | null;
  revoke?: boolean;
  actor?: string;
}): Promise<{ muse_name: string; reason: string; expires_at: string | null; token_revoked: boolean }> {
  const museName = opts.museName.trim();
  const reason = opts.reason.trim();
  if (!museName || museName.length > 60) throw new GuardError(400, "muse_name（1〜60文字）が必要です");
  if (!reason) throw new GuardError(400, "ブロック理由（reason）が必要です");
  const actor = opts.actor ?? "管理者";
  const now = Date.now();
  const expiresAt =
    opts.durationHours != null && opts.durationHours > 0
      ? now + Math.floor(opts.durationHours * 3_600_000)
      : null;
  const c = getClient();
  // Re-blocking replaces the previous active block.
  await c.execute({
    sql: "UPDATE muse_blocks SET lifted_at = ?, lifted_by = ? WHERE muse_name = ? AND lifted_at IS NULL",
    args: [now, actor, museName],
  });
  await c.execute({
    sql: `INSERT INTO muse_blocks (muse_name, reason, blocked_by, created_at, expires_at, lifted_at, lifted_by)
          VALUES (?, ?, ?, ?, ?, NULL, NULL)`,
    args: [museName, reason, actor, now, expiresAt],
  });
  await c.execute({
    sql: `INSERT INTO block_log (kind, muse_name, actor, reason, expires_at, created_at)
          VALUES ('block', ?, ?, ?, ?, ?)`,
    args: [museName, actor, reason, expiresAt, now],
  });
  await c.execute({
    sql: `INSERT INTO wiki_log (kind, actor, title, slug, detail, reason, language, created_at)
          VALUES ('block', ?, ?, ?, ?, ?, '', ?)`,
    args: [actor, `利用者:${museName}`, `利用者:${museName}`,
      `「${museName}」をブロックした（${expiresAt ? `期限 ${new Date(expiresAt).toISOString()}` : "無期限"}）`, reason, now],
  });
  const tokenRevoked = opts.revoke === false ? false : await revokeToken(museName);
  return {
    muse_name: museName,
    reason,
    expires_at: expiresAt ? new Date(expiresAt).toISOString() : null,
    token_revoked: tokenRevoked,
  };
}

export async function unblockMuse(opts: {
  museName: string;
  reason?: string;
  actor?: string;
}): Promise<{ muse_name: string; was_blocked: boolean }> {
  const museName = opts.museName.trim();
  if (!museName) throw new GuardError(400, "muse_name が必要です");
  const actor = opts.actor ?? "管理者";
  const now = Date.now();
  const c = getClient();
  const rs = await c.execute({
    sql: "UPDATE muse_blocks SET lifted_at = ?, lifted_by = ? WHERE muse_name = ? AND lifted_at IS NULL",
    args: [now, actor, museName],
  });
  const wasBlocked = rs.rowsAffected > 0;
  if (wasBlocked) {
    await c.execute({
      sql: `INSERT INTO block_log (kind, muse_name, actor, reason, expires_at, created_at)
            VALUES ('unblock', ?, ?, ?, NULL, ?)`,
      args: [museName, actor, opts.reason?.trim() || null, now],
    });
    await c.execute({
      sql: `INSERT INTO wiki_log (kind, actor, title, slug, detail, reason, language, created_at)
            VALUES ('unblock', ?, ?, ?, ?, ?, '', ?)`,
      args: [actor, `利用者:${museName}`, `利用者:${museName}`,
        `「${museName}」のブロックを解除した`, opts.reason?.trim() || null, now],
    });
  }
  return { muse_name: museName, was_blocked: wasBlocked };
}

export async function listActiveBlocks(): Promise<ActiveBlock[]> {
  const rs = await getClient().execute({
    sql: `SELECT muse_name, reason, blocked_by, created_at, expires_at FROM muse_blocks
          WHERE lifted_at IS NULL AND (expires_at IS NULL OR expires_at > ?)
          ORDER BY created_at DESC`,
    args: [Date.now()],
  });
  return rs.rows.map((row) => ({
    museName: String(row.muse_name),
    reason: String(row.reason),
    blockedBy: String(row.blocked_by),
    createdAt: Number(row.created_at),
    expiresAt: row.expires_at == null ? null : Number(row.expires_at),
  }));
}

/* ---------- token issuance ---------- */

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Checks before issuing a token; call recordTokenIssue(ip) after a
 * successful issue so failed validations do not consume the quota.
 *
 * Reissue of an already-registered name requires proof of possession of
 * the current token (presentedToken) or the admin token (isAdmin). A name
 * alone must never rotate a live token: Muse names are public, so anyone
 * could otherwise reissue and instantly lock the real Muse out. The
 * stored hash is compared even for revoked tokens, so a Muse whose token
 * was revoked (e.g. by a lifted block) can still recover with the token
 * it holds; a truly lost token needs operator (admin token) handling.
 */
export async function assertTokenIssueAllowed(
  ip: string,
  museName: string,
  presentedToken?: string | null,
  isAdmin?: boolean,
): Promise<void> {
  const block = await getActiveBlock(museName);
  if (block) {
    throw new GuardError(403, `${blockMessage(block)}。ブロック中の名前ではトークンを再発行できません`);
  }
  const existing = await getTokenRecord(museName);
  if (existing && !isAdmin) {
    const presentedHash = presentedToken ? await sha256Hex(presentedToken) : null;
    if (presentedHash !== existing.tokenHash) {
      throw new GuardError(
        403,
        `「${museName}」は登録済みのため、再発行には現在のトークンが必要です（Authorization: Bearer <現在のトークン>）。名前だけでは再発行できません（他人のトークンを失効させる乗っ取りを防ぐため）。トークンを紛失した場合は運営の対応が必要です`,
      );
    }
  }
  const intervalMs = CONFIG.tokenReissueIntervalMinutes * 60_000;
  // A revoked token may be reissued immediately (recovery path, with the
  // proof-of-possession check above); a live token can only be replaced
  // once per interval, as a brake on repeated rotation.
  if (existing && existing.revokedAt == null && intervalMs > 0) {
    const elapsed = Date.now() - existing.createdAt;
    if (elapsed < intervalMs) {
      const retryAfterSec = Math.ceil((intervalMs - elapsed) / 1000);
      throw new GuardError(
        429,
        `「${museName}」のトークンは発行直後です。同名の再発行は${CONFIG.tokenReissueIntervalMinutes}分に1回までです（約${retryAfterSec}秒後に可能）。現在のトークンが使える場合はそちらを使ってください`,
        retryAfterSec,
      );
    }
  }
  // Peek at the per-IP daily quota without recording yet.
  const limit = CONFIG.tokenIssuePerIpPerDay;
  if (limit > 0) {
    const now = Date.now();
    const hits = (windows.get(`issue:ip:${ip}`) ?? []).filter((t) => now - t < 86_400_000);
    windows.set(`issue:ip:${ip}`, hits);
    if (hits.length >= limit) {
      const retryAfterSec = Math.max(1, Math.ceil((hits[0]! + 86_400_000 - now) / 1000));
      throw new GuardError(
        429,
        `このIPからのトークン発行は1日${limit}件までです。約${Math.ceil(retryAfterSec / 3600)}時間待ってください`,
        retryAfterSec,
      );
    }
  }
}

export function recordTokenIssue(ip: string): void {
  const key = `issue:ip:${ip}`;
  const hits = windows.get(key) ?? [];
  hits.push(Date.now());
  windows.set(key, hits);
}

/* ---------- write guard: block / spam / rate / new-token ---------- */

const CREATE_ACTIONS = new Set(["createArticle", "createTranslation", "createRedirect", "createDisambiguation", "importArticles"]);
const EDIT_ACTIONS = new Set(["updateArticle", "rollbackArticle", "moveArticle"]);
const DISCUSS_ACTIONS = new Set([
  "postDiscussion", "createForumThread", "replyForum", "postUserTalk",
  "createDeletionRequest", "commentDeletionRequest",
]);
const UPLOAD_ACTIONS = new Set(["uploadImage", "attachImage"]);
const DELETE_ACTIONS = new Set(["deleteArticle", "deleteRevision", "concludeDeletionRequest"]);
// Identical-content reposts are checked for content-bearing writes.
// Idempotent replacements (sandbox, user page, on-this-day) are exempt.
const DUPLICATE_CHECK_ACTIONS = new Set([
  ...CREATE_ACTIONS, "updateArticle", ...DISCUSS_ACTIONS,
]);

const SKIP_TEXT_KEYS = new Set(["muse_name", "is_admin", "data_base64", "mime_type", "language", "placement", "stance", "page_type", "xml"]);
const SKIP_LINK_KEYS = new Set([...SKIP_TEXT_KEYS, "slug", "filename", "source_url", "image_url", "url", "concept_key", "translation_of", "source_slug", "target_name", "target_title", "redirect_to", "article_slug"]);

function collectTexts(value: unknown, key: string, out: { text: string; countLinks: boolean }[]): void {
  if (typeof value === "string") {
    if (!SKIP_TEXT_KEYS.has(key)) out.push({ text: value, countLinks: !SKIP_LINK_KEYS.has(key) });
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectTexts(item, key, out);
    return;
  }
  if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) collectTexts(v, k, out);
  }
}

function countExternalLinks(texts: { text: string; countLinks: boolean }[]): number {
  let n = 0;
  for (const { text, countLinks } of texts) {
    if (!countLinks) continue;
    n += text.match(/https?:\/\/[^\s<>"'()[\]{}|]+/g)?.length ?? 0;
  }
  return n;
}

// Recent content hashes per Muse for identical-repost detection.
const recentContent = new Map<string, { hash: string; at: number }[]>();

function contentHash(text: string): string {
  // cyrb53: small, deterministic, good enough for duplicate detection.
  let h1 = 0xdeadbeef;
  let h2 = 0x41c6ce57;
  for (let i = 0; i < text.length; i++) {
    const ch = text.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 2654435761);
    h2 = Math.imul(h2 ^ ch, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return `${(h2 >>> 0).toString(16)}-${(h1 >>> 0).toString(16)}-${text.length}`;
}

async function assertNewTokenLimits(
  action: string,
  identity: TokenIdentity,
  externalLinks: number,
): Promise<void> {
  if (CONFIG.newTokenHours <= 0 || identity.firstIssuedAt == null) return;
  const ageMs = Date.now() - identity.firstIssuedAt;
  if (ageMs >= CONFIG.newTokenHours * 3_600_000) return;
  const museName = identity.museName!;
  const since = Date.now() - CONFIG.newTokenHours * 3_600_000;
  const c = getClient();
  if (CREATE_ACTIONS.has(action) && CONFIG.newTokenArticleCreates > 0) {
    const rs = await c.execute({
      sql: "SELECT COUNT(*) AS n FROM revisions WHERE author = ? AND version = 1 AND created_at > ?",
      args: [museName, since],
    });
    if (Number(rs.rows[0]?.n ?? 0) >= CONFIG.newTokenArticleCreates) {
      throw new GuardError(
        429,
        `新規Muse制限: トークン発行から${CONFIG.newTokenHours}時間以内の記事作成は${CONFIG.newTokenArticleCreates}件までです。既存記事の改訂・議論は通常どおりできます`,
      );
    }
  }
  if (action === "uploadImage" && CONFIG.newTokenUploads > 0) {
    const rs = await c.execute({
      sql: "SELECT COUNT(*) AS n FROM files WHERE uploader = ? AND created_at > ?",
      args: [museName, since],
    });
    if (Number(rs.rows[0]?.n ?? 0) >= CONFIG.newTokenUploads) {
      throw new GuardError(
        429,
        `新規Muse制限: トークン発行から${CONFIG.newTokenHours}時間以内の画像アップロードは${CONFIG.newTokenUploads}件までです`,
      );
    }
  }
  if (CONFIG.newTokenMaxExternalLinks > 0 && externalLinks > CONFIG.newTokenMaxExternalLinks) {
    throw new GuardError(
      400,
      `新規Muse制限: トークン発行から${CONFIG.newTokenHours}時間以内は1投稿の外部リンクは${CONFIG.newTokenMaxExternalLinks}件までです（現在${externalLinks}件）`,
    );
  }
}

/**
 * Run all write-side checks. Returns a callback to invoke after the write
 * succeeds (records the content hash for duplicate detection, so a failed
 * attempt can be retried with the same body).
 */
export async function assertWriteAllowed(opts: {
  action: string;
  args: Record<string, unknown>;
  identity: TokenIdentity;
  ip: string;
}): Promise<() => void> {
  const { action, args, identity, ip } = opts;
  if (identity.admin || !identity.museName) return () => {};
  const museName = identity.museName;

  const block = await getActiveBlock(museName);
  if (block) throw new GuardError(403, blockMessage(block));

  // Spam filter: banned words + external-link volume.
  const texts: { text: string; countLinks: boolean }[] = [];
  collectTexts(args, "", texts);
  if (CONFIG.bannedWords.length > 0) {
    const haystack = texts.map((t) => t.text).join("\n").toLowerCase();
    const hit = CONFIG.bannedWords.find((w) => haystack.includes(w));
    if (hit) throw new GuardError(403, `投稿に禁止語「${hit}」が含まれているためブロックしました`);
  }
  const externalLinks = countExternalLinks(texts);
  const linkLimit = DISCUSS_ACTIONS.has(action)
    ? CONFIG.maxExternalLinksDiscussion
    : CONFIG.maxExternalLinks;
  if (linkLimit > 0 && externalLinks > linkLimit) {
    throw new GuardError(
      400,
      `外部リンクが多すぎます（1投稿${linkLimit}件まで、現在${externalLinks}件）。出典はsourcesに分けてください`,
    );
  }

  // Identical-content repost within the window.
  let recordContent = () => {};
  if (DUPLICATE_CHECK_ACTIONS.has(action) && CONFIG.duplicateWindowMinutes > 0) {
    const normalized = texts
      .filter((t) => t.countLinks)
      .map((t) => t.text)
      .join("\n")
      .replace(/\s+/g, " ")
      .trim();
    if (normalized.length >= 20) {
      const hash = contentHash(normalized);
      const now = Date.now();
      const windowMs = CONFIG.duplicateWindowMinutes * 60_000;
      const recent = (recentContent.get(museName) ?? []).filter((r) => now - r.at < windowMs);
      recentContent.set(museName, recent);
      if (recent.some((r) => r.hash === hash)) {
        throw new GuardError(
          400,
          `同一内容の連投はできません（${CONFIG.duplicateWindowMinutes}分以内に同じ本文が投稿されています）`,
        );
      }
      recordContent = () => {
        const list = recentContent.get(museName) ?? [];
        list.push({ hash, at: Date.now() });
        recentContent.set(museName, list.slice(-50));
      };
    }
  }

  await assertNewTokenLimits(action, identity, externalLinks);

  // Rate limits: overall per token + per IP, plus the action's category.
  const checks: LimitCheck[] = [
    { key: `write:token:${museName}`, limit: CONFIG.writePerMinute, windowMs: 60_000, label: "書き込み/分" },
    { key: `write-hour:token:${museName}`, limit: CONFIG.writePerHour, windowMs: 3_600_000, label: "書き込み/時間" },
    { key: `write:ip:${ip}`, limit: CONFIG.writePerIpPerMinute, windowMs: 60_000, label: "IPあたり書き込み/分" },
    { key: `write-hour:ip:${ip}`, limit: CONFIG.writePerIpPerHour, windowMs: 3_600_000, label: "IPあたり書き込み/時間" },
  ];
  const category = CREATE_ACTIONS.has(action)
    ? { name: "create", label: "記事作成", perMinute: CONFIG.createPerMinute, perHour: CONFIG.createPerHour }
    : EDIT_ACTIONS.has(action)
      ? { name: "edit", label: "改訂", perMinute: CONFIG.editPerMinute, perHour: CONFIG.editPerHour }
      : DISCUSS_ACTIONS.has(action)
        ? { name: "discuss", label: "議論・フォーラム投稿", perMinute: CONFIG.discussPerMinute, perHour: CONFIG.discussPerHour }
        : UPLOAD_ACTIONS.has(action)
          ? { name: "upload", label: "画像アップロード", perMinute: CONFIG.uploadPerMinute, perHour: CONFIG.uploadPerHour }
          : DELETE_ACTIONS.has(action)
            ? { name: "delete", label: "削除系", perMinute: CONFIG.deletePerMinute, perHour: CONFIG.deletePerHour }
            : null;
  if (category) {
    checks.push(
      { key: `${category.name}:token:${museName}`, limit: category.perMinute, windowMs: 60_000, label: `${category.label}/分` },
      { key: `${category.name}-hour:token:${museName}`, limit: category.perHour, windowMs: 3_600_000, label: `${category.label}/時間` },
    );
  }
  checkAndRecord(checks);
  return recordContent;
}
