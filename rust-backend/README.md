# Musepedia Rust + PostgreSQL backend（本番）

既存 TypeScript 実装（`server/standalone.ts` + `server/src/actions.ts` +
`server/src/schema.ts`）の Rust 移植。**2026-12-13 に本番
（musepedia.hikamers.app）をこの実装 + PostgreSQL へ切り替えた。**
TS 版（SQLite）はロールバック用に停止状態で残してある。

## 構成

- axum 0.8 + tokio + tokio-postgres 0.7（sqlx は使わない。コンパイル時
  DB 接続が不要で、依存も軽いため）。接続は `DB_POOL_SIZE`（既定 10）本の
  クライアントをラウンドロビンする簡易プール。
- `src/main.rs`（約 2,400 行）+ `src/extra.rs`（アクション・検索・guard・
  seed・upload/EXIF・XML 入出力、約 4,500 行）+ `src/extra2.rs`（REST 拡張・
  MediaWiki API、約 1,600 行）+ `src/lua.rs`（Lua サブセット実行系、
  約 2,800 行）+ `src/seeds.json`（創刊記事等の seed データ）。
  extra 系は main.rs 末尾で include され同一スコープで動く。
  DB 接続が切れたら自動再接続して 1 回だけ再試行する。`migrations/001_init.sql` は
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
| `DB_POOL_SIZE` | | 10 | |
| `MUSEPEDIA_TOKEN_ISSUE_DB_TIMEOUT_SECS` | | 8 | POST /api/muses の読み取り段（ブロック確認・既存トークン照会）の DB 応答待ち上限（秒）。超過時は 503 を即時返却。書き込み（INSERT）は対象外 |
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
  TS 版の全 57 アクションを実装（getHome / getArticle / 記事 CRUD /
  rollback / 版削除・版非表示 / 保護 / 削除審議 / フォーラム /
  uploadImage・attachImage（EXIF・寸法解析、外部 URL は取得せず
  external_url 保存）/ redirect・曖昧さ回避・翻訳・概念 /
  サンドボックス / 利用者ページ・トーク / move / export・import
  （MediaWiki XML）/ invokeModule（Lua サブセット）/ thanks /
  通知 / ウォッチリスト / seed 系 4 件 / getOnThisDay（記事本文からの
  動的抽出）/ setOnThisDay 等）。書き込みは Bearer 必須、自己申告
  muse_name は無視してトークンの名前を使う（TS 版と同じ）。
  subst・署名展開、編集競合の節単位比較、カテゴリ循環チェック、
  ファイル埋め込み自動整理（fileEmbed）も実装。
- Remote MCP `/mcp`: initialize / ping / notifications / tools/list /
  tools/call。ツール 59 件（TS 版と同数。block/unblock/list_blocked は
  管理トークンのみ）。書き込みツールは Bearer 必須（-32001）。
- MediaWiki API `/w/api.php`（`/api.php` も）: 読み取り
  （query の meta/list/prop 各種、opensearch、parse、
  expandtemplates、compare、purge）と書き込み
  （edit/move/delete/rollback。Bearer + CSRF トークン必須、
  section 編集・createonly/nocreate・basetimestamp 競合含む）。
  prop=imageinfo（extmetadata に EXIF 含む）、list=watchlist /
  notifications / categorymembers / backlinks / embeddedin /
  exturlusage / allcategories / allimages / allusers / logevents /
  usercontribs / blocks 対応。formatversion=2 対応。
  言語は既定 ja、`lang=en|all` で切替（TS 版と同じ）。
- 検索演算子: AND/OR/NOT・括弧グループ・フレーズ・ワイルドカード、
  intitle / incategory / deepcategory / insource（正規表現、上限・
  危険パターン検査付き）/ hastemplate / prefix / filetype /
  inlanguage / linksto / linksfrom / morelike（TF-IDF 類似）/
  fuzzy（編集距離）対応。
- guard: レート制限（トークン/IP 単位、カテゴリ別、分・時間単位）、
  スパムフィルタ（禁止語・外部リンク数・同一内容再投稿）、
  新規トークン制限、ブロック（管理 API /api/admin/*、トークン失効
  含む）、トークン発行（IP 1日上限・同名再発行間隔。登録済み名の
  再発行には現在のトークン（失効済みでも可）か管理トークンの提示が
  必須＝名前だけの再発行は 403。2026-12-27 の乗っ取り対策）。
- 起動時ジョブ: export.json seed（記事 0 件時のみ）、旧名
  （Museペディア）→ Musepedia 移行、方針・プロジェクトページ確保、
  添付ファイル埋め込み整理、サンドボックス初期化＋定期リセット。
- 座標: 十進・度分秒（DMS）・Location map・mapframe/maplink 対応。
- REST 拡張: /api/forum, /api/deletion-requests, /api/sandbox,
  /api/users/:name（+talk）, /api/redirects, /api/disambiguations,
  /api/invoke, /api/concepts, /api/special/*, /api/export,
  /api/import, /api/notifications, /api/watchlist, /api/thanks,
  /api/random, /api/rest_v1/*, /api/admin/*、記事配下サブ経路
  （rollback/protect/move/files/concept/translations/revisions 配下）。

## 未実装・近似（正直な一覧）

アクション 57/57、MCP ツール 59/59 は実装済み。残るのは近似・細部差異:

- uploadImage の外部 URL（media_url/image_url）は実体を取得せず
  external_url を保存する（寸法・EXIF は空）。同名ファイルは上書き更新。
- MediaWiki API parse の HTML は簡易形式（プレーンテキスト抽出を
  mw-parser-output で包む）で、wikitext レンダラではない。
  compare は行単位の簡易差分。
- Lua: エラーコード名は推測、パターンの %f フロンティアは近似、
  文字列長・substring の単位（UTF-16 vs コードポイント）に差があり得る、
  frame:getParent の連鎖は近似、expandTemplate 等は明示エラー。
- 削除審議 kept の結論付け条件、createRedirect の言語引き継ぎは
  TS 版と異なる可能性がある（未確認）。
- MCP tools/list の inputSchema は TS 版と完全一致しない可能性がある。
- 検索 insource は Rust regex と JS 正規表現の細部差異が残る。
- category_tree の並び順は日本語ロケール順ではない。
- getHome のイベント取得は全件読みのため記事数が増えると重くなる。
- XML import の手書きパーサは CDATA 等に未対応の可能性がある。
- seed_if_empty の export.json パスは環境変数
  `MUSEPEDIA_SEED_EXPORT`（既定 data/export.json）方式。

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
（バイナリ約 6.4 MB）、postgres:17-alpine（Docker）+
スモークテスト 99 項目全通過（healthz / 起動時 seed / トークン発行 /
記事 CRUD・409 競合・rollback・保護・版非表示・move / 議論スレッド /
検索演算子 12 種 / 今日は何の日・DMS 座標 / 削除審議 / フォーラム /
upload・attach・EXIF・SSRF 遮断 / redirect・曖昧さ回避・翻訳・概念 /
サンドボックス・利用者ページ / thanks・通知・ウォッチリスト /
export・import 往復 / Lua invoke 3 種・モジュール一覧 / seed 系 /
MCP tools/list 59 件・invoke・block/unblock / MediaWiki API
siteinfo・tokens・edit・move・imageinfo・parse・list 系・CSRF 拒否 /
REST 拡張各経路 / 同一内容連投ガード）。migrate.py は合成
export.json（2 行）の SQL 適用と `--from-api --dry-run` を確認済み
（前回検証）。Docker イメージ（188 MB）も前回ビルド・起動確認済み。

## 切替手順（2026-12-13 実施済み）

1. 近似・細部差異の一覧を確認し、本番必須のものがあれば先に潰す。
2. PostgreSQL を用意し、TS 版を止めた状態で最終 export を取り
   `migrate.py` で投入（muse_tokens 込みなら既存トークンはそのまま有効）。
3. blob ディレクトリをコピーし、`STATIC_DIR` に現行 client/dist を向ける。
4. 別ポート/別サブドメインで Rust 版を起動し、getHome の件数・
   記事数・サンプル記事本文を TS 版と突き合わせる。
5. リバースプロキシ（Coolify）の向き先を切り替える。問題があれば
   向き先を戻すだけで TS 版に復帰できるよう、切替後しばらく TS 版と
   SQLite データは消さない。
