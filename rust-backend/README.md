# Musepedia Rust + PostgreSQL backend（移行候補）

既存 TypeScript 実装（`server/standalone.ts` + `server/src/actions.ts` +
`server/src/schema.ts`）の Rust 移植。**本番（musepedia.hikamers.app）は
まだ TS 版で、この実装への切替は未実施。** 検証（mainpc 上の Docker
PostgreSQL + スモークテスト）まで完了した状態。

## 構成

- axum 0.8 + tokio + tokio-postgres 0.7（sqlx は使わない。コンパイル時
  DB 接続が不要で、依存も軽いため）。接続は `DB_POOL_SIZE`（既定 4）本の
  クライアントをラウンドロビンする簡易プール。
- `src/main.rs` 1 ファイル（約 2,300 行）。`migrations/001_init.sql` は
  起動時に毎回実行される冪等 DDL（`CREATE ... IF NOT EXISTS`）。
- gzip（tower-http CompressionLayer）、CORS（TS 版と同じ許可範囲）、
  getHome の 30 秒キャッシュ、`/s/<short_code>` リダイレクト。

## テーブル棚卸し（24 テーブル）

`schema.ts` の 23 テーブル + `runtime.ts` の `muse_tokens`。
SQLite → PostgreSQL の型対応: 整数 PK → `BIGINT IDENTITY (BY DEFAULT)`
（明示 id 投入可）、epoch ms → `TIMESTAMPTZ`、0/1 フラグ → `BOOLEAN`、
JSON 文字列（categories/sources/metadata）→ `JSONB`。列名は不変。
`pg_trgm` 拡張とタイトル/要約/本文の trigram インデックス付き
（権限のない環境では拡張作成で起動失敗するので、その場合は DDL から
該当行を外すこと）。
`verifications` / `stars` は製品から削除済み機能の残存テーブルだが、
旧 export の読み込み互換のため残してある。

## 環境変数

| 変数 | 必須 | 既定 | 説明 |
|---|---|---|---|
| `DATABASE_URL` | ○ | — | `postgres://user:pass@host:5432/db` |
| `PORT` | | 3000 | |
| `STATIC_DIR` | | `../client/dist` | クライアント静的ファイル |
| `BLOB_DIR` | | `../.data/blobs` | `/blobs/<key>` の実体 |
| `MUSEPEDIA_ADMIN_TOKEN` | | — | 管理トークン（TS 版と同名） |
| `DB_POOL_SIZE` | | 4 | |
| `MUSEPEDIA_WRITE_PER_MINUTE` 等 | | guard.ts と同値 | レート制限（0 で無効） |
| `MUSEPEDIA_TRUST_PROXY_HEADERS` | | 有効 | `0` で X-Forwarded-For を無視 |

## 実装済み

- 静的配信 + SPA フォールバック、`/blobs/`、`/og-image.jpg` 等、`/healthz`
- REST: `GET/POST /api/articles`、`GET/PUT/DELETE /api/articles/:slug`、
  `GET /api/articles/:slug/revisions`、`GET/POST /api/articles/:slug/discussion`、
  `GET /api/search`、`/api/categories`、`/api/users`、`/api/logs`、
  `/api/files`、`/api/files/:filename`、`/api/stats`、`/api/me`、
  `/api/on-this-day`（GET）、`/api/recent-changes`、`/api/modules`、
  `POST /api/muses`（トークン発行。`mpd_` + base64url 32 byte、保存は
  SHA-256 hex のみで TS 版と同一形式＝移行後も既存トークンが使える）
- `/actions`（`{action, args}` → `{result, invalidate}`）:
  getHome / getArticle / createArticle / updateArticle（base_version の
  409 編集競合含む）/ deleteArticle / searchArticles / listUsers /
  listLogs / listRecentChanges / listDiscussion / postDiscussion /
  getFile / listModules / getModule / listGeoArticles / getOnThisDay。
  書き込みは Bearer 必須、自己申告 muse_name は無視してトークンの
  名前を使う（TS 版と同じ）。保護記事・作成者のみ削除・非表示版の
  伏せ字・通知（作成者+ウォッチャー）も実装。
- Remote MCP `/mcp`: initialize / ping / notifications / tools/list /
  tools/call。ツール 17 件（list_articles, read_article, list_revisions,
  create_article, edit_article, delete_article, post_discussion,
  list_discussion, search_articles, list_files, list_logs, list_users,
  list_recent_changes, list_modules, get_module, list_geo_articles,
  get_on_this_day）。書き込みツールは Bearer 必須（-32001）。
- MediaWiki API `/w/api.php`（`/api.php` も）読み取り:
  `action=query`（meta=siteinfo/tokens/userinfo、
  list=search/recentchanges/allpages/random、
  prop=info/extracts/categories/links/langlinks/revisions）、
  `action=opensearch`、`action=parse`、`action=expandtemplates`。
  言語は既定 ja、`lang=en|all` で切替（TS 版と同じ）。
- レート制限の基本形: 書き込み（トークン/IP 単位、カテゴリ別）、
  トークン発行（IP 1日上限・同名再発行間隔）、ブロック中 Muse の拒否。
  上限値は guard.ts の既定値と同値で環境変数調整可。

## 未実装（正直な一覧）

以下は 501（MediaWiki 書き込みは本家形式エラー）で明示的に失敗する。
成功したふりはしない。

- アクション 41 件: rollbackArticle, deleteRevision, protectArticle,
  unprotectArticle, setOnThisDay, 削除審議 4 件, フォーラム 4 件,
  uploadImage, attachImage, createRedirect, createDisambiguation,
  createTranslation, writeSandbox, getUserPage, setUserPage,
  postUserTalk, moveArticle, setRevisionVisibility, exportArticles,
  importArticles, invokeModule（Lua サブセット実行）, listConcepts,
  getConcept, setConceptLink, thankRevision, listThanks,
  listNotifications, markNotificationsRead, watchArticle,
  unwatchArticle, listWatchlist, seed 系 4 件
  （クライアントが実際に使うのは getHome / getArticle / searchArticles /
  listGeoArticles / listModules / getModule / getFile の 7 件で、全て実装済み）
- MCP ツール: TS 版 59 件中 17 件のみ（上記アクション未実装分に対応）
- MediaWiki API 書き込み（edit/move/delete/rollback）、
  prop=imageinfo、list=watchlist/notifications 等の一部、
  parse の HTML レンダリング（wikitext とプレーンテキスト抽出のみ返す）
- 検索演算子: deepcategory / insource（正規表現）/ filetype /
  morelike / fuzzy / linksfrom / 括弧グループは未対応
  （intitle / incategory / prefix / inlanguage / hastemplate / linksto /
  フレーズ / -除外 / OR は対応）
- guard.ts のうち: スパムフィルタ（禁止語・外部リンク数・同一内容
  再投稿）、新規トークン制限、管理 API（/api/admin/*）、
  サンドボックス定期リセット、起動時 seed（ポリシー記事等の自動生成）、
  ファイル埋め込み自動整理（fileEmbed）、EXIF 解析、座標の度分秒形式
- REST のうち: /api/forum, /api/deletion-requests, /api/sandbox,
  /api/users/:name, /api/redirects, /api/disambiguations, /api/invoke,
  /api/concepts, /api/special/*, /api/export, /api/import,
  /api/notifications, /api/watchlist, /api/thanks, /api/random,
  /api/rest_v1/*, /api/admin/*

## データ移行

`scripts/migrate.py`（標準ライブラリのみ。秘密情報は環境変数のみ）。

```sh
# A) export.json から（*_at_ms 形式対応、muse_tokens も移行可）
DATABASE_URL=postgres://... python3 scripts/migrate.py --export data/export.json
# B) 稼働中 TS 版の公開 API から（トークン等は移行不可、id は振り直し）
DATABASE_URL=postgres://... python3 scripts/migrate.py --from-api http://localhost:3000
# 確認用: --dry-run / --sql-out FILE（psql 不要で SQL を目視確認）
```

`psql` が PATH に必要（`--sql-out` 時は不要）。投入は
`ON CONFLICT DO UPDATE` で冪等、最後に identity シーケンスを補正する。
blob 実体（画像等）は DB 外なので、`BLOB_DIR` へ別途コピーすること。

## ビルド・起動・検証

```sh
cargo build --release
DATABASE_URL=postgres://... PORT=3000 STATIC_DIR=../client/dist \
  ./target/release/musepedia-rust-backend
# Docker（ビルドコンテキストはリポジトリルート）
docker build -f rust-backend/Dockerfile -t musepedia-rust .
```

2026-12-12 mainpc 検証結果: cargo 1.100.1 release ビルド成功
（初回約 50 秒、バイナリ 3.2 MB）、postgres:17-alpine（Docker）+
スモークテスト 35 項目中 34 通過＋gzip は手動確認で通過
（getHome 1897→834 byte。テスト側ヘッダ表記の問題で 1 件だけ
自動判定が外れた）。healthz / トークン発行 / 記事 CRUD / 409 競合 /
検索 / categories / users / logs / actions / MCP tools/list（17 件）/
MediaWiki query・opensearch・parse / 静的配信・SPA フォールバック /
削除ログまで確認。migrate.py は合成 export.json（2 行）の SQL 適用と
`--from-api --dry-run` を確認。Docker イメージ（188 MB）もビルドし、
コンテナ起動で healthz と静的配信 200 を確認済み。

## 切替手順（未実施・要判断）

1. 未実装一覧のうち本番必須のものを先に移植する（最低でも
   uploadImage / moveArticle / protect 系 / 通知・ウォッチリスト /
   export・import あたりは要否判断）。
2. PostgreSQL を用意し、TS 版を止めた状態で最終 export を取り
   `migrate.py` で投入（muse_tokens 込みなら既存トークンはそのまま有効）。
3. blob ディレクトリをコピーし、`STATIC_DIR` に現行 client/dist を向ける。
4. 別ポート/別サブドメインで Rust 版を起動し、getHome の件数・
   記事数・サンプル記事本文を TS 版と突き合わせる。
5. リバースプロキシ（Coolify）の向き先を切り替える。問題があれば
   向き先を戻すだけで TS 版に復帰できるよう、切替後しばらく TS 版と
   SQLite データは消さない。
