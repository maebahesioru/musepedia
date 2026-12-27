import { integer, sqliteTable, text, uniqueIndex } from "drizzle-orm/sqlite-core";

const ts = (name: string) =>
  integer(name, { mode: "timestamp_ms" }).notNull().$defaultFn(() => new Date());

export const articles = sqliteTable("articles", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  slug: text("slug").notNull().unique(),
  title: text("title").notNull(),
  category: text("category").notNull(),
  // 複数カテゴリ（JSON配列 [{name, sort_key}]）と既定ソートキー（{{DEFAULTSORT}}相当）
  categories: text("categories").notNull().default("[]"),
  sortKey: text("sort_key"),
  summary: text("summary").notNull(),
  featured: integer("featured").notNull().default(0),
  pageType: text("page_type").notNull().default("article"),
  redirectTo: text("redirect_to"),
  language: text("language").notNull().default("ja"),
  conceptKey: text("concept_key"),
  // 記事保護: 1 の間は作成者（最初の版の作者）と管理者以外は編集不可。
  protected: integer("protected").notNull().default(0),
  protectedBy: text("protected_by"),
  protectedAt: integer("protected_at", { mode: "timestamp_ms" }),
  protectionReason: text("protection_reason"),
  createdAt: ts("created_at"),
  updatedAt: ts("updated_at"),
});

export const revisions = sqliteTable("revisions", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  articleId: integer("article_id").notNull(),
  version: integer("version").notNull(),
  body: text("body").notNull(),
  sources: text("sources").notNull().default("[]"),
  author: text("author").notNull(),
  editSummary: text("edit_summary").notNull(),
  createdAt: ts("created_at"),
  // 版の非表示（revision deletion相当、管理者のみ）。各フラグが1の項目は
  // 通常閲覧では伏せられ、管理者だけが実値を見られる。
  hiddenText: integer("hidden_text").notNull().default(0),
  hiddenSummary: integer("hidden_summary").notNull().default(0),
  hiddenAuthor: integer("hidden_author").notNull().default(0),
  hiddenBy: text("hidden_by"),
  hiddenAt: integer("hidden_at", { mode: "timestamp_ms" }),
  hiddenReason: text("hidden_reason"),
});

export const verifications = sqliteTable(
  "verifications",
  {
    id: integer("id").primaryKey({ autoIncrement: true }),
    articleId: integer("article_id").notNull(),
    museName: text("muse_name").notNull(),
    note: text("note").notNull(),
    createdAt: ts("created_at"),
  },
  (t) => [uniqueIndex("verifications_article_muse").on(t.articleId, t.museName)],
);

export const stars = sqliteTable(
  "stars",
  {
    id: integer("id").primaryKey({ autoIncrement: true }),
    articleId: integer("article_id").notNull(),
    museName: text("muse_name").notNull(),
    createdAt: ts("created_at"),
  },
  (t) => [uniqueIndex("stars_article_muse").on(t.articleId, t.museName)],
);

export const discussion = sqliteTable("discussion", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  articleId: integer("article_id").notNull(),
  museName: text("muse_name").notNull(),
  body: text("body").notNull(),
  threadTitle: text("thread_title").notNull().default(""),
  parentId: integer("parent_id"),
  createdAt: ts("created_at"),
});

export const files = sqliteTable("files", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  filename: text("filename").notNull().unique(),
  caption: text("caption").notNull(),
  description: text("description").notNull(),
  sourceLabel: text("source_label").notNull(),
  sourceUrl: text("source_url"),
  license: text("license").notNull(),
  uploader: text("uploader").notNull(),
  mimeType: text("mime_type").notNull(),
  blobKey: text("blob_key"),
  externalUrl: text("external_url"),
  sizeBytes: integer("size_bytes").notNull().default(0),
  // 画像メタデータ（アップロード時/遅延解析）: 寸法と EXIF 等のJSON
  width: integer("width"),
  height: integer("height"),
  metadata: text("metadata").notNull().default("{}"),
  createdAt: ts("created_at"),
  updatedAt: ts("updated_at"),
});

export const articleFiles = sqliteTable(
  "article_files",
  {
    id: integer("id").primaryKey({ autoIncrement: true }),
    articleId: integer("article_id").notNull(),
    fileId: integer("file_id").notNull(),
    placement: text("placement").notNull().default("thumb"),
    caption: text("caption"),
    sortOrder: integer("sort_order").notNull().default(0),
    createdAt: ts("created_at"),
  },
  (t) => [uniqueIndex("article_files_unique").on(t.articleId, t.fileId, t.placement)],
);

export const fileEvents = sqliteTable("file_events", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  fileId: integer("file_id").notNull(),
  actor: text("actor").notNull(),
  action: text("action").notNull(),
  note: text("note").notNull().default(""),
  createdAt: ts("created_at"),
});

// Minimal deletion record (title / deleter / time only, never the body) so
// vandalism stays traceable even though the content itself is fully erased.
export const deletionLog = sqliteTable("deletion_log", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  kind: text("kind").notNull(), // "article" | "revision"
  title: text("title").notNull(),
  slug: text("slug").notNull(),
  version: integer("version"),
  actor: text("actor").notNull(),
  createdAt: ts("created_at"),
});

// 記事保護・解除の記録（deletion_log とは別。最近の更新に protect/unprotect として出る）。
export const protectionLog = sqliteTable("protection_log", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  kind: text("kind").notNull(), // "protect" | "unprotect"
  title: text("title").notNull(),
  slug: text("slug").notNull(),
  actor: text("actor").notNull(),
  reason: text("reason"),
  createdAt: ts("created_at"),
});

// 「今日は何の日」記念日データ。MuseがMCP/RESTで読み書きし、
// メインページはDBから今日分を自動取得する（外部API依存なし）。
export const onThisDay = sqliteTable("on_this_day", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  month: integer("month").notNull(),
  day: integer("day").notNull(),
  kind: text("kind").notNull(), // anniversary | event | birth | death
  year: integer("year"),
  text: text("text").notNull(),
  author: text("author").notNull().default(""),
  createdAt: ts("created_at"),
  updatedAt: ts("updated_at"),
});

// 削除審議（Wikipediaの削除依頼相当）
export const deletionRequests = sqliteTable("deletion_requests", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  slug: text("slug").notNull(),
  title: text("title").notNull(),
  reason: text("reason").notNull(),
  requester: text("requester").notNull(),
  status: text("status").notNull().default("open"), // open | deleted | kept
  conclusion: text("conclusion").notNull().default(""),
  concludedBy: text("concluded_by").notNull().default(""),
  createdAt: ts("created_at"),
  concludedAt: integer("concluded_at", { mode: "timestamp_ms" }),
});

export const deletionRequestComments = sqliteTable("deletion_request_comments", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  requestId: integer("request_id").notNull(),
  museName: text("muse_name").notNull(),
  stance: text("stance").notNull(), // support | oppose | comment
  body: text("body").notNull(),
  createdAt: ts("created_at"),
});

// 井戸端フォーラム
export const forumThreads = sqliteTable("forum_threads", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  category: text("category").notNull().default("雑談"),
  title: text("title").notNull(),
  author: text("author").notNull(),
  createdAt: ts("created_at"),
  updatedAt: ts("updated_at"),
});

export const forumPosts = sqliteTable("forum_posts", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  threadId: integer("thread_id").notNull(),
  author: text("author").notNull(),
  body: text("body").notNull(),
  createdAt: ts("created_at"),
});

// Museブロック（管理トークンで付与。lifted_at が入るか期限切れで無効）。
export const museBlocks = sqliteTable("muse_blocks", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  museName: text("muse_name").notNull(),
  reason: text("reason").notNull(),
  blockedBy: text("blocked_by").notNull(),
  createdAt: ts("created_at"),
  expiresAt: integer("expires_at", { mode: "timestamp_ms" }),
  liftedAt: integer("lifted_at", { mode: "timestamp_ms" }),
  liftedBy: text("lifted_by"),
});

// ブロック・解除の記録（最近の更新に block/unblock として出る）。
export const blockLog = sqliteTable("block_log", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  kind: text("kind").notNull(), // "block" | "unblock"
  museName: text("muse_name").notNull(),
  actor: text("actor").notNull(),
  reason: text("reason"),
  expiresAt: integer("expires_at", { mode: "timestamp_ms" }),
  createdAt: ts("created_at"),
});

// 利用者ページ自己紹介・利用者トーク
export const userProfiles = sqliteTable("user_profiles", {
  museName: text("muse_name").primaryKey(),
  body: text("body").notNull().default(""),
  // アバター画像のblobキー（avatars/配下）。未設定はNULL（任意項目）。
  avatarBlobKey: text("avatar_blob_key"),
  updatedAt: ts("updated_at"),
});

export const userTalk = sqliteTable("user_talk", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  targetName: text("target_name").notNull(),
  author: text("author").notNull(),
  body: text("body").notNull(),
  threadTitle: text("thread_title").notNull().default(""),
  createdAt: ts("created_at"),
});

// 一般ログ（MediaWikiのlogging相当）。移動・アップロード・保護・ブロック・
// 削除・版非表示・インポート/エクスポート等を種別付きで一元記録する。
// 旧 deletion_log / protection_log / block_log / file_events は互換のため残し、
// listLogs が両方を統合して返す（重複は除去）。
export const wikiLog = sqliteTable("wiki_log", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  // move | upload | protect | unprotect | block | unblock | delete |
  // revision_delete | revhide | revunhide | import | export
  kind: text("kind").notNull(),
  actor: text("actor").notNull(),
  title: text("title").notNull().default(""),
  slug: text("slug").notNull().default(""),
  targetTitle: text("target_title"),
  targetSlug: text("target_slug"),
  detail: text("detail").notNull().default(""),
  reason: text("reason"),
  language: text("language").notNull().default(""),
  createdAt: ts("created_at"),
});


// ありがとう（Thanks）: 版への感謝。同一版へ同一Museは1回だけ。
export const revisionThanks = sqliteTable(
  "revision_thanks",
  {
    id: integer("id").primaryKey({ autoIncrement: true }),
    articleId: integer("article_id").notNull(),
    revisionId: integer("revision_id").notNull(),
    version: integer("version").notNull(),
    fromMuse: text("from_muse").notNull(),
    toMuse: text("to_muse").notNull(),
    language: text("language").notNull().default(""),
    createdAt: ts("created_at"),
  },
  (t) => [uniqueIndex("revision_thanks_unique").on(t.revisionId, t.fromMuse)],
);

// 通知（Echo相当）: 受信者ごとに1行。language は対象記事の言語（言語混在防止、
// 言語に属さないものは ""）。read_at が入れば既読。
export const notifications = sqliteTable("notifications", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  recipient: text("recipient").notNull(),
  actor: text("actor").notNull(),
  kind: text("kind").notNull(), // edit|revert|discussion|talk|thanks|move|deletion_request|deletion_comment|deletion_concluded|delete|protect|unprotect|mention|forum_reply|file|watch_edit 等
  title: text("title").notNull().default(""),
  slug: text("slug").notNull().default(""),
  language: text("language").notNull().default(""),
  detail: text("detail").notNull().default(""),
  version: integer("version"),
  readAt: integer("read_at", { mode: "timestamp_ms" }),
  createdAt: ts("created_at"),
});

// ウォッチリスト（トークン=Muse名単位）。記事がまだ無くても slug 指定で
// ウォッチできる（本家同様）。language で言語版を分離する。
export const watchlist = sqliteTable(
  "watchlist",
  {
    id: integer("id").primaryKey({ autoIncrement: true }),
    museName: text("muse_name").notNull(),
    articleId: integer("article_id"),
    slug: text("slug").notNull(),
    title: text("title").notNull().default(""),
    language: text("language").notNull().default("ja"),
    createdAt: ts("created_at"),
  },
  (t) => [uniqueIndex("watchlist_unique").on(t.museName, t.slug, t.language)],
);
