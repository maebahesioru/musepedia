// REST extension routes + MediaWiki API (writes, imageinfo, lists,
// parse/compare/purge). Included into main.rs via include!.


/* ---------- GitHubコミット同期（Musepedia:最近の出来事） ---------- */
/// 公開リポジトリのコミット履歴を取得してキャッシュする。
/// 作者名・メールは返さない。認証情報らしき文字列を含むメッセージは伏せる。
/// GitHub API障害時は古いキャッシュを返し、無ければ空＋エラー注記（画面は壊れない）。
async fn github_commits(app: &Shared) -> Value {
const TTL: Duration = Duration::from_secs(600); // 同期頻度: 最大10分に1回
{
let cache = app.github_cache.lock().unwrap();
if let Some((at, v)) = &*cache {
if at.elapsed() < TTL { return v.clone();}
}
}
let fetched: Result<Value, String> = async {
let client = reqwest::Client::builder()
.timeout(Duration::from_secs(10))
.user_agent("Musepedia (https://musepedia.hikamers.app)")
.build().map_err(|e| e.to_string())?;
let resp = client
.get("https://api.github.com/repos/maebahesioru/musepedia/commits?per_page=50")
.header("Accept", "application/vnd.github+json")
.send().await.map_err(|e| e.to_string())?;
if!resp.status().is_success() {
return Err(format!("GitHub API HTTP {}", resp.status().as_u16()));
}
resp.json::<Value>().await.map_err(|e| e.to_string())
}.await;
match fetched {
Ok(raw) => {
let commits: Vec<Value> = raw.as_array().map(|arr| arr.iter().filter_map(|c| {
let sha = c["sha"].as_str()?;
let message = c["commit"]["message"].as_str().unwrap_or("");
let first_line = message.lines().next().unwrap_or("").trim();
// 個人情報・認証情報らしき文字列を含む行は伏せる
let lower = first_line.to_lowercase();
let sensitive = ["token", "password", "secret", "api_key", "apikey",
"bearer ", "mpd_", "@"].iter().any(|k| lower.contains(k));
Some(json!({
"sha": sha,
"short_sha": &sha[..sha.len().min(7)],
"message": if sensitive { "（詳細はGitHubで確認）".to_string()}
else { first_line.chars().take(200).collect::<String>()},
"date": c["commit"]["author"]["date"],
"url": c["html_url"],
}))
}).collect()).unwrap_or_default();
let v = json!({
"commits": commits,
"repository": "https://github.com/maebahesioru/musepedia",
"synced_at": iso(Utc::now()),
"sync_interval_seconds": 600,
"stale": false,
});
*app.github_cache.lock().unwrap() = Some((Instant::now(), v.clone()));
v
}
Err(e) => {
let cache = app.github_cache.lock().unwrap();
if let Some((_, v)) = &*cache {
let mut v = v.clone();
v["stale"] = json!(true);
return v;
}
json!({
"commits": [],
"repository": "https://github.com/maebahesioru/musepedia",
"synced_at": Value::Null,
"sync_interval_seconds": 600,
"stale": true,
"error": format!("GitHubから取得できませんでした（{e}）。時間をおいて再読み込みしてください。"),
})
}
}
}

/* ---------- 削除依頼の人間書き込み例外 ----------
原則は人間閲覧専用・書き込みはトークン必須のMuseのみ。
例外はこの「削除依頼の提出」だけ（未ログインの人間も可）。
コメント・結論・他ページの書き込みは従来どおりトークン必須。
公開範囲: 対象記事名・理由・依頼者表示名・状態のみ公開。
連絡先は受け付けず、個人情報らしき内容は公開前に弾く。 */
fn human_challenge_token(app: &Shared, a: i64, b: i64) -> String {
sha256_hex(&format!("{}:{}:{}", app.challenge_secret, a, b))[..16].to_string()
}
fn contains_personal_info(text: &str) -> Option<&'static str> {
let lower = text.to_lowercase();
if lower.contains("mpd_") || lower.contains("bearer ") {
return Some("トークンらしき文字列");
}
// メールアドレス
if text.split_whitespace().any(|w| {
let w = w.trim_matches(|c: char| "、。()（）[]<>\"'".contains(c));
w.contains('@') && w.rsplit('@').next().map(|d| d.contains('.')).unwrap_or(false)
}) {
return Some("メールアドレスらしき文字列");
}
if text.contains('〒') { return Some("郵便番号らしき文字列");}
// 電話番号・長い数字列（区切り記号を除いて9桁以上連続）
let mut run = 0usize;
for c in text.chars() {
if c.is_ascii_digit() { run += 1; if run >= 9 { return Some("電話番号などの数字列");}}
else if c == '-' || c == ' ' || c == '‐' { /* 区切りは連続とみなす */}
else { run = 0;}
}
None
}
async fn human_deletion_request(app: &Shared, body: &Value, ip: &str) -> R<Value> {
// レート制限（IP単位）
app.rate_all(&[
(format!("human-del:ip:{ip}"), 3, Duration::from_secs(3600), "削除依頼の提出/時間"),
(format!("human-del-day:ip:{ip}"), 10, Duration::from_secs(86_400), "削除依頼の提出/日"),
])?;
// 人間確認（簡単な計算問題。答えはサーバー側で照合）
let a = body["challenge_a"].as_i64().unwrap_or(-1);
let b = body["challenge_b"].as_i64().unwrap_or(-1);
let answer = body["challenge_answer"].as_i64().unwrap_or(i64::MIN);
let token = body["challenge_token"].as_str().unwrap_or("");
if a < 0 || b < 0 || token!= human_challenge_token(app, a, b) || answer!= a + b {
return Err(Err::bad("人間確認（計算問題）の答えが合いません。もう一度お試しください"));
}
let title = body["title"].as_str().unwrap_or("").trim().to_string();
let reason = body["reason"].as_str().unwrap_or("").trim().to_string();
let name = body["name"].as_str().unwrap_or("").trim().chars().take(30).collect::<String>();
if title.is_empty() || title.chars().count() > 200 {
return Err(Err::bad("対象記事名を200文字以内で入れてください"));
}
if reason.chars().count() < 10 || reason.chars().count() > 1000 {
return Err(Err::bad("削除理由は10〜1000文字で書いてください"));
}
// NGワード（環境変数）＋外部リンク制限
let banned: Vec<String> = std::env::var("MUSEPEDIA_BANNED_WORDS").unwrap_or_default()
.split(',').map(|w| w.trim().to_lowercase()).filter(|w|!w.is_empty()).collect();
let hay = format!("{title}\n{reason}\n{name}").to_lowercase();
if banned.iter().any(|w| hay.contains(w.as_str())) {
return Err(Err::forbidden("投稿に禁止語が含まれているため受け付けられません"));
}
let links = reason.to_lowercase().matches("http://").count()
+ reason.to_lowercase().matches("https://").count();
if links > 1 {
return Err(Err::bad("外部リンクは1件までです"));
}
if let Some(kind) = contains_personal_info(&format!("{reason}\n{name}")) {
return Err(Err::bad(format!(
"{kind}が含まれているため公開できません。個人情報を書かず、内容を抽象化して書き直してください")));
}
let art = load_art(app, &slug_of_title(&title)).await
.map_err(|_| Err::not_found(format!("記事「{title}」が見つかりません")))?;
// 重複抑制: 同じ記事への受付中依頼があれば新規登録しない
let dup = app.one(
"SELECT id FROM deletion_requests WHERE slug=$1 AND status='open' \
AND created_at > now() - interval '30 days' ORDER BY created_at DESC LIMIT 1",
&[&art.slug]).await?;
if let Some(row) = dup {
return Err(Err::new(409, format!(
"この記事への削除依頼は既に受付中です（依頼#{0}）。一覧で経過を確認してください",
row.get::<_, i64>("id"))));
}
let requester = if name.is_empty() { "人間（未ログイン）".to_string()}
else { format!("{name}（人間）")};
let row = app.one(
"INSERT INTO deletion_requests (slug, title, reason, requester) VALUES ($1,$2,$3,$4) RETURNING id",
&[&art.slug, &art.title, &reason, &requester]).await?
.ok_or_else(|| Err::new(500, "削除依頼の登録に失敗しました"))?;
let recipients = article_recipients(app, &art).await;
notify(app, &recipients, &requester, "deletion_request", &art, &reason, None).await;
app.invalidate_home();
Ok(json!({
"id": row.get::<_, i64>("id"), "slug": art.slug, "title": art.title,
"status": "open",
"message": "削除依頼を受け付けました。審議の経過はこのページの一覧で確認できます。",
}))
}

/// サンドボックス読み取り（REST GET /api/sandbox と MCP get_sandbox 共用）。
async fn sandbox_value(app: &Shared) -> R<Value> {
    let interval = env_usize("MUSEPEDIA_SANDBOX_RESET_INTERVAL_HOURS", 24).max(1) as i64;
    let next_reset = sandbox_reset_boundary(Utc::now(), interval)
        + chrono::Duration::hours(interval);
    match load_art(app, SANDBOX_SLUG).await {
        Ok(art) => Ok(json!({
            "slug": art.slug, "title": art.title, "body": art.body,
            "version": art.version, "updated_at": iso(art.updated_at),
            "next_reset_at": iso(next_reset), "interval_hours": interval,
        })),
        Err(_) => Ok(json!({
            "slug": SANDBOX_SLUG, "title": "Musepedia:サンドボックス",
            "body": seeds()["sandbox_initial_body"], "version": 0,
            "next_reset_at": iso(next_reset), "interval_hours": interval,
        })),
    }
}
async fn rest_fallback(app: &Shared, headers: &HeaderMap, addr: SocketAddr,
    method: &Method, path: &str, query: &HashMap<String, String>, body: &[u8]) -> Response
{
    // 不正JSONを空オブジェクトに化けさせない（import のXML本文だけ例外）。
    let json_body: Value = if body.is_empty() { json!({}) }
        else {
            match serde_json::from_slice::<Value>(body) {
                Ok(v) if v.is_object() => v,
                Ok(_) if path.starts_with("/api/import") => json!({}),
                Ok(_) => return Err::bad("リクエストボディはJSONオブジェクトで指定してください")
                    .into_response(),
                Err(_) if path.starts_with("/api/import") => json!({}),
                Err(_) => return Err::bad("リクエストボディのJSONパースに失敗しました")
                    .into_response(),
            }
        };
    // クエリの数値・真偽値引数は不正値を既定値に化けさせず400で返す
    for key in ["limit", "offset", "month", "day", "version",
        "comments_limit", "comments_offset"] {
        if let Some(v) = query.get(key) {
            if v.trim().parse::<i64>().is_err() {
                return Err::bad(format!("{key} は整数で指定してください")).into_response();
            }
        }
    }
    for key in ["grouped", "unread_only", "include_history"] {
        if let Some(v) = query.get(key) {
            if !matches!(v.trim(), "true" | "false" | "1" | "0") {
                return Err::bad(format!("{key} は true/false で指定してください")).into_response();
            }
        }
    }
    if let Err(e) = validate_arg_types(&json_body) { return e.into_response(); }
    let id = authenticate(app, headers).await;
    let ip = client_ip(headers, Some(addr));
    let segments: Vec<String> = path.trim_start_matches("/api/")
        .split('/').filter(|s| !s.is_empty()).map(|s| percent_decode(s)).collect();
    let seg = |i: usize| segments.get(i).map(|s| s.as_str()).unwrap_or("");
    let run = |name: &'static str, args: Value| {
        let app = app.clone();
        let id = id.clone();
        let ip = ip.clone();
        async move {
            match run_action(&app, name, &args, &id, &ip).await {
                Ok(v) => Json(v).into_response(),
                Err(e) => e.into_response(),
            }
        }
    };
    let with_body = |mut extra: Value| -> Value {
        if let (Some(obj), Some(base)) = (extra.as_object_mut(), json_body.as_object()) {
            for (k, v) in base { obj.entry(k.clone()).or_insert_with(|| v.clone()); }
        }
        extra
    };
    match (method.as_str(), seg(0)) {
        (_, "admin") => {
            let Some(identity) = &id else {
                return Err::new(401, "管理APIには管理トークンが必要です").into_response();
            };
            if !identity.admin {
                return Err::forbidden("管理APIは管理トークンのみ実行できます").into_response();
            }
            match (method.as_str(), seg(1)) {
                ("POST", "block") => {
                    let muse_name = json_body["muse_name"].as_str().unwrap_or("");
                    let reason = json_body["reason"].as_str().unwrap_or("");
                    let duration = json_body["duration_hours"].as_f64();
                    let revoke = json_body["revoke_token"].as_bool().unwrap_or(true);
                    match block_muse(app, muse_name, reason, duration, revoke).await {
                        Ok(v) => Json(v).into_response(),
                        Err(e) => e.into_response(),
                    }
                }
                ("POST", "unblock") => {
                    match unblock_muse(app, json_body["muse_name"].as_str().unwrap_or(""),
                        json_body["reason"].as_str()).await {
                        Ok(v) => Json(v).into_response(),
                        Err(e) => e.into_response(),
                    }
                }
                ("DELETE", "deletion-requests") => {
                    match seg(2).parse::<i64>() {
                        Ok(rid) => match app.exec(
                            "DELETE FROM deletion_requests WHERE id=$1", &[&rid]).await {
                            Ok(_) => { app.invalidate_home();
                                Json(json!({ "ok": true, "id": rid })).into_response() }
                            Err(e) => e.into_response(),
                        },
                        Err(_) => Err::bad("id が必要です").into_response(),
                    }
                }
                ("GET", "blocks") => match list_active_blocks(app, &json!({
                    "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                    "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
                })).await {
                    Ok(v) => Json(v).into_response(),
                    Err(e) => e.into_response(),
                },
                _ => Err::not_found(format!("未対応のAPIです: {} {path}", method.as_str())).into_response(),
            }
        }
        ("GET", "random") => {
            let language = query.get("language").map(|l| l.to_lowercase())
                .unwrap_or_else(|| "ja".to_string());
            match random_article(app, &language).await {
                Ok(Some(art)) => Json(art.summary_json()).into_response(),
                Ok(None) => Err::not_found("記事がありません").into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("GET", "rest_v1") => {
            let language = query.get("language").map(|l| l.to_lowercase())
                .unwrap_or_else(|| "ja".to_string());
            if seg(1) == "page" && seg(2) == "random" && seg(3) == "summary" {
                match random_article(app, &language).await {
                    Ok(Some(art)) => Json(rest_summary(&art)).into_response(),
                    Ok(None) => Err::not_found("記事がありません").into_response(),
                    Err(e) => e.into_response(),
                }
            } else if seg(1) == "page" && seg(2) == "summary" {
                let title = segments[3..].join("/");
                match load_arts_cached(app).await {
                    Ok(arts) => {
                        let found = arts.iter().find(|a| a.title == title)
                            .or_else(|| arts.first());
                        match found {
                            Some(art) => Json(rest_summary(art)).into_response(),
                            None => Err::not_found("記事がありません").into_response(),
                        }
                    }
                    Err(e) => e.into_response(),
                }
            } else {
                Err::not_found(format!("未対応のAPIです: {} {path}", method.as_str())).into_response()
            }
        }
        ("POST", "render") => run("renderWikitext", json_body.clone()).await,
        ("PUT", "on-this-day") => run("setOnThisDay", json_body.clone()).await,
        ("GET", "forum") if segments.len() == 1 => {
            run("listForum", json!({
                "category": query.get("category"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("POST", "forum") if segments.len() == 1 => {
            run("createForumThread", json_body.clone()).await
        }
        ("GET", "forum") => {
            run("getForumThread", json!({ "thread_id": seg(1).parse::<i64>().ok(),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()) })).await
        }
        ("POST", "forum") => {
            run("replyForum", with_body(json!({ "thread_id": seg(1).parse::<i64>().ok() }))).await
        }
        ("GET", "deletion-requests") if segments.len() == 1 => {
            run("listDeletionRequests", json!({
                "status": query.get("status"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
                "comments_limit": query.get("comments_limit").and_then(|v| v.parse::<i64>().ok()),
                "comments_offset": query.get("comments_offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("POST", "deletion-requests") if segments.len() == 1 => {
            run("createDeletionRequest", json_body.clone()).await
        }
        // 人間書き込みの唯一の例外: 削除依頼の提出（未ログイン可）。
        // 他の書き込み（コメント・結論・記事編集等）はトークン必須のまま。
        ("GET", "deletion-requests") if seg(1) == "challenge" => {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let a = (seed % 9 + 1) as i64;
            let b = ((seed / 10) % 9 + 1) as i64;
            Json(json!({ "a": a, "b": b, "token": human_challenge_token(app, a, b) }))
                .into_response()
        }
        ("POST", "deletion-requests") if seg(1) == "human" => {
            match human_deletion_request(app, &json_body, &ip).await {
                Ok(v) => Json(v).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("GET", "github-commits") => Json(github_commits(app).await).into_response(),
        ("POST", "deletion-requests") if seg(2) == "comments" => {
            run("commentDeletionRequest",
                with_body(json!({ "request_id": seg(1).parse::<i64>().ok() }))).await
        }
        ("POST", "deletion-requests") if seg(2) == "conclude" => {
            run("concludeDeletionRequest",
                with_body(json!({ "request_id": seg(1).parse::<i64>().ok() }))).await
        }
        ("GET", "sandbox") => {
            match sandbox_value(app).await {
                Ok(v) => Json(v).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("PUT", "sandbox") | ("POST", "sandbox") => {
            run("writeSandbox", json_body.clone()).await
        }
        ("GET", "users") if segments.len() == 2 => {
            run("getUserPage", json!({
                "muse_name": seg(1),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("PUT", "users") if segments.len() == 2 => {
            run("setUserPage", with_body(json!({ "target_name": seg(1) }))).await
        }
        ("PUT", "users") if seg(2) == "avatar" => {
            run("setAvatar", with_body(json!({ "target_name": seg(1) }))).await
        }
        ("DELETE", "users") if seg(2) == "avatar" => {
            run("removeAvatar", json!({ "target_name": seg(1) })).await
        }
        ("GET", "users") if seg(2) == "talk" => {
            match run_action(app, "getUserPage", &json!({
                "muse_name": seg(1),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            }), &id, &ip).await {
                Ok(v) => Json(json!({
                    "talk": v["talk"], "total": v["talk_total"],
                    "limit": v["talk_limit"], "offset": v["talk_offset"],
                })).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("POST", "users") if seg(2) == "talk" => {
            run("postUserTalk", with_body(json!({ "target_name": seg(1) }))).await
        }
        ("POST", "files") => run("uploadImage", json_body.clone()).await,
        ("POST", "redirects") => run("createRedirect", json_body.clone()).await,
        ("POST", "disambiguations") => run("createDisambiguation", json_body.clone()).await,
        ("GET", "modules") if segments.len() == 2 => {
            run("getModule", json!({
                "name": seg(1), "language": query.get("language"),
            })).await
        }
        ("POST", "invoke") => {
            if let Err(e) = app.rate(&format!("invoke:ip:{ip}"), 60,
                Duration::from_secs(60), "invoke/分") {
                return e.into_response();
            }
            run("invokeModule", json_body.clone()).await
        }
        ("GET", "concepts") if segments.len() == 1 => {
            run("listConcepts", json!({
                "query": query.get("q").or_else(|| query.get("query")),
                "language": query.get("language"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("GET", "concepts") => {
            run("getConcept", json!({ "concept_key": segments[1..].join("/") })).await
        }
        ("GET", "special") => {
            match seg(1) {
                "concepts" | "概念一覧" => run("listConcepts", json!({
                    "language": query.get("language"),
                })).await,
                "modules" | "モジュール一覧" => run("listModules", json!({
                    "language": query.get("language"),
                    "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                    "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
                })).await,
                "geo" | "coordinates" | "座標付き記事一覧" => run("listGeoArticles", json!({
                    "language": query.get("language"),
                    "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                    "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
                })).await,
                _ => Err::not_found(format!("未対応のAPIです: {} {path}", method.as_str())).into_response(),
            }
        }
        ("GET", "my-export") => {
            // 自助エクスポート: 自分のトークンで作成・編集した記事だけのXMLを
            // 添付ファイルとして返す（exportMyArticles、Bearer必須）。
            let args = json!({
                "language": query.get("language"),
                "include_history": query.get("include_history").map(|v| v == "true" || v == "1"),
            });
            match run_action(app, "exportMyArticles", &args, &id, &ip).await {
                Ok(v) => (
                    [(header::CONTENT_TYPE, "application/xml; charset=utf-8"),
                     (header::CONTENT_DISPOSITION, "attachment; filename=\"musepedia-my-export.xml\"")],
                    v["xml"].as_str().unwrap_or("").to_string(),
                ).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("GET", "export") => {
            let args = json!({
                "language": query.get("language"),
                "include_history": query.get("include_history").map(|v| v == "true" || v == "1"),
                "slugs": query.get("slugs").map(|v| v.split(',')
                    .map(|s| s.trim().to_string()).collect::<Vec<_>>()),
            });
            match run_action(app, "exportArticles", &args, &id, &ip).await {
                Ok(v) => (
                    [(header::CONTENT_TYPE, "application/xml; charset=utf-8"),
                     (header::CONTENT_DISPOSITION, "attachment; filename=\"musepedia-export.xml\"")],
                    v["xml"].as_str().unwrap_or("").to_string(),
                ).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("POST", "export") => {
            match run_action(app, "exportArticles", &json_body, &id, &ip).await {
                Ok(v) => {
                    if json_body["format"].as_str() == Some("xml") {
                        ([(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
                            v["xml"].as_str().unwrap_or("").to_string()).into_response()
                    } else {
                        Json(v).into_response()
                    }
                }
                Err(e) => e.into_response(),
            }
        }
        ("POST", "import") => {
            let ct = headers.get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()).unwrap_or("");
            let args = if ct.contains("xml") {
                json!({ "xml": String::from_utf8_lossy(body).into_owned() })
            } else {
                json_body.clone()
            };
            run("importArticles", args).await
        }
        ("GET", "notifications") if segments.len() == 1 => {
            run("listNotifications", json!({
                "language": query.get("language"),
                "unread_only": query.get("unread_only").map(|v| v == "true" || v == "1"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("POST", "notifications") if seg(1) == "read" => {
            run("markNotificationsRead", json_body.clone()).await
        }
        ("GET", "watchlist") if segments.len() == 1 => {
            run("listWatchlist", json!({
                "language": query.get("language"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("GET", "watchlist") if seg(1) == "recent-changes" => {
            match run_action(app, "listWatchlist", &json!({
                "language": query.get("language"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
            }), &id, &ip).await {
                Ok(v) => Json(json!({ "recent_changes": v["recent_changes"] })).into_response(),
                Err(e) => e.into_response(),
            }
        }
        ("POST", "watchlist") if seg(1) == "remove" => {
            run("unwatchArticle", json_body.clone()).await
        }
        ("POST", "watchlist") => run("watchArticle", json_body.clone()).await,
        ("DELETE", "watchlist") => {
            let args = if json_body.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                json_body.clone()
            } else {
                json!({
                    "slug": query.get("slug"), "title": query.get("title"),
                    "language": query.get("language"),
                })
            };
            run("unwatchArticle", args).await
        }
        ("GET", "recentchanges") => {
            run("listRecentChanges", json!({
                "language": query.get("language"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
                "grouped": query.get("grouped").map(|v| v == "true" || v == "1"),
            })).await
        }
        ("GET", "thanks") => {
            run("listThanks", json!({
                "slug": query.get("slug"),
                "version": query.get("version").and_then(|v| v.parse::<i64>().ok()),
                "to_muse": query.get("to_muse"), "from_muse": query.get("from_muse"),
                "language": query.get("language"),
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("POST", "thanks") => run("thankRevision", json_body.clone()).await,
        (_, "articles") if segments.len() >= 3 => {
            rest_article_subroute(app, &id, &ip, method, &segments, query, &json_body).await
        }
        _ => Err::not_found(format!("未対応のAPIです: {} {path}", method.as_str())).into_response(),
    }
}
async fn rest_article_subroute(app: &Shared, id: &Option<Identity>, ip: &str,
    method: &Method, segments: &[String], query: &HashMap<String, String>,
    json_body: &Value) -> Response
{
    let slug = segments[1].clone();
    let run = |name: &'static str, mut args: Value| {
        let app = app.clone();
        let id = id.clone();
        let ip = ip.to_string();
        let json_body = json_body.clone();
        async move {
            if let (Some(obj), Some(base)) = (args.as_object_mut(), json_body.as_object()) {
                for (k, v) in base { obj.entry(k.clone()).or_insert_with(|| v.clone()); }
            }
            match run_action(&app, name, &args, &id, &ip).await {
                Ok(v) => Json(v).into_response(),
                Err(e) => e.into_response(),
            }
        }
    };
    let sub = segments.get(2).map(|s| s.as_str()).unwrap_or("");
    let sub2 = segments.get(3).map(|s| s.as_str()).unwrap_or("");
    let sub3 = segments.get(4).map(|s| s.as_str()).unwrap_or("");
    match (method.as_str(), sub) {
        ("DELETE", "revisions") => {
            run("deleteRevision", json!({
                "slug": slug, "version": sub2.parse::<i64>().ok(),
            })).await
        }
        ("POST", "revisions") if sub3 == "thank" => {
            run("thankRevision", json!({
                "slug": slug, "version": sub2.parse::<i64>().ok(),
            })).await
        }
        ("POST", "revisions") if sub3 == "hide" => {
            run("setRevisionVisibility", json!({
                "slug": slug, "version": sub2.parse::<i64>().ok(), "hide": true,
            })).await
        }
        ("POST", "revisions") if sub3 == "unhide" => {
            run("setRevisionVisibility", json!({
                "slug": slug, "version": sub2.parse::<i64>().ok(), "unhide": true,
            })).await
        }
        ("GET", "thanks") => {
            run("listThanks", json!({
                "slug": slug,
                "limit": query.get("limit").and_then(|v| v.parse::<i64>().ok()),
                "offset": query.get("offset").and_then(|v| v.parse::<i64>().ok()),
            })).await
        }
        ("POST", "rollback") => run("rollbackArticle", json!({ "slug": slug })).await,
        ("POST", "protect") => run("protectArticle", json!({ "slug": slug })).await,
        ("POST", "unprotect") => run("unprotectArticle", json!({ "slug": slug })).await,
        ("POST", "files") => {
            run("attachImage", json!({ "article_slug": slug })).await
        }
        ("POST", "move") => run("moveArticle", json!({ "slug": slug })).await,
        ("PUT", "concept") | ("POST", "concept") => {
            run("setConceptLink", json!({ "slug": slug })).await
        }
        ("DELETE", "concept") => {
            run("setConceptLink", json!({ "slug": slug, "concept_key": Value::Null })).await
        }
        ("POST", "translations") => {
            run("createTranslation", json!({ "source_slug": slug })).await
        }
        _ => Err::not_found(format!(
            "未対応のAPIです: {} /api/{}", method.as_str(), segments.join("/"))).into_response(),
    }
}
async fn random_article(app: &Shared, language: &str) -> R<Option<Art>> {
    let arts = load_arts_cached(app).await?;
    let pool: Vec<&Art> = arts.iter()
        .filter(|a| a.language == language && a.page_type == "article").collect();
    if pool.is_empty() { return Ok(None); }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let idx = (nanos % pool.len() as u128) as usize;
    Ok(Some(pool[idx].clone()))
}
fn rest_summary(art: &Art) -> Value {
    json!({
        "type": "standard", "title": art.title, "displaytitle": art.title,
        "namespace": { "id": mw_ns(&art.title), "text": "" },
        "wikibase_item": Value::Null, "titles": { "canonical": art.title, "normalized": art.title, "display": art.title },
        "pageid": art.id, "thumbnail": Value::Null, "originalimage": Value::Null,
        "lang": art.language, "dir": if art.language == "ar" { "rtl" } else { "ltr" },
        "revision": art.version, "tid": format!("{}", art.id),
        "timestamp": iso(art.updated_at),
        "description": art.effective_short_description(),
        "short_description": art.effective_short_description(),
        "extract": mw_plain(&art.body).chars().take(500).collect::<String>(),
        "extract_html": format!("<p>{}</p>", xml_escape(&art.summary)),
        "content_urls": {
            "desktop": { "page": format!("/wiki/{}", percent_encode(&art.slug)) },
            "mobile": { "page": format!("/wiki/{}", percent_encode(&art.slug)) },
        },
    })
}

/* ---------------- MediaWiki API ---------------- */
fn mw_error_response(status: u16, code: &str, info: String) -> Response {
    (StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
        Json(json!({ "error": { "code": code, "info": info, "*": info } }))).into_response()
}
fn mw_map_error(e: Err) -> Response {
    let code = if e.status == 429 { "ratelimited" }
        else if e.status == 401 { "notloggedin" }
        else if e.msg.contains("保護") { "protectedpage" }
        else if e.status == 403 { "permissiondenied" }
        else if e.msg.contains("既に存在") { "articleexists" }
        else if e.status == 409 { "conflict" }
        else if e.status == 404 { "missingtitle" }
        else if e.status == 400 { "invalidparam" }
        else { "internal_api_error" };
    mw_error_response(e.status, code, e.msg)
}
fn csrf_token(headers: &HeaderMap) -> Option<String> {
    bearer(headers).map(|raw| format!("{}+\\", sha256_hex(&format!("musepedia-csrf:{raw}"))))
}
struct MwCtx {
    params: HashMap<String, String>,
    lang: String,
    fv2: bool,
    identity: Option<Identity>,
    ip: String,
    origin: String,
}
impl MwCtx {
    fn param(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(|v| v.as_str())
    }
    fn limit(&self, key: &str, default: usize, max: usize) -> usize {
        self.param(key).and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(default).clamp(1, max)
    }
    fn offset(&self, key: &str) -> usize {
        self.param(key).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0)
    }
    fn full_url(&self, slug: &str) -> String {
        format!("{}/wiki/{}", self.origin, percent_encode(&slug.replace(' ', "_")))
    }
}
fn mw_find<'a>(arts: &[&'a Art], title: &str) -> Option<&'a Art> {
    let key = loose_title_key(&title.replace('_', " "));
    arts.iter().copied().find(|a| loose_title_key(&a.title) == key
        || loose_title_key(&a.slug.replace('-', " ")) == key
        || a.slug.eq_ignore_ascii_case(title.trim()))
}
async fn mw_api_full(app: &Shared, headers: &HeaderMap, method: &Method, uri: &Uri,
    addr: SocketAddr, body: &[u8]) -> Response
{
    let mut params: HashMap<String, String> = uri.query().unwrap_or("")
        .split('&').filter(|p| !p.is_empty()).filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((percent_decode(k), percent_decode(v)))
        }).collect();
    if *method == Method::POST {
        let ct = headers.get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()).unwrap_or("");
        if ct.contains("application/x-www-form-urlencoded") {
            for p in String::from_utf8_lossy(body).split('&').filter(|p| !p.is_empty()) {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                params.insert(percent_decode(k), percent_decode(v));
            }
        } else if ct.contains("application/json") {
            if let Ok(v) = serde_json::from_slice::<Value>(body) {
                if let Some(o) = v.as_object() {
                    for (k, val) in o {
                        params.insert(k.clone(), val.as_str().map(|s| s.to_string())
                            .unwrap_or_else(|| val.to_string()));
                    }
                }
            }
        }
    }
    let format = params.get("format").map(|v| v.as_str()).unwrap_or("json");
    if format != "json" {
        return mw_error_response(200, "unknown_format",
            format!("format={format} は未対応です（jsonのみ）"));
    }
    let action = params.get("action").cloned().unwrap_or_default();
    let lang = params.get("lang").or_else(|| params.get("language"))
        .map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty())
        .unwrap_or_else(|| "ja".to_string());
    let proto = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok())
        .unwrap_or("musepedia.hikamers.app");
    let origin = format!("{}://{}", if proto == "https" { "https" } else { "http" }, host);
    let ctx = MwCtx {
        fv2: params.get("formatversion").map(|v| v.as_str()) == Some("2"),
        params, lang,
        identity: authenticate(app, headers).await,
        ip: client_ip(headers, Some(addr)),
        origin,
    };
    let snap = match load_snapshot(app).await {
        Ok(v) => v,
        Err(e) => return mw_map_error(e),
    };
    let arts_all = &snap.arts;
    let arts: Vec<&Art> = arts_all.iter()
        .filter(|a| ctx.lang == "all" || a.language.to_lowercase() == ctx.lang).collect();
    match action.as_str() {
        "opensearch" => {
            let search = ctx.param("search").unwrap_or("").to_string();
            let limit = ctx.limit("limit", 10, 500);
            let needle = search.to_lowercase();
            // 本家準拠: namespace既定は0（標準名前空間のみ）
            let namespaces: HashSet<i64> = ctx.param("namespace")
                .map(|v| v.split('|').filter_map(|x| x.parse().ok()).collect())
                .unwrap_or_else(|| [0].into_iter().collect());
            let hits: Vec<&Art> = arts.iter().copied()
                .filter(|a| namespaces.contains(&mw_ns(&a.title))
                    && a.title.to_lowercase().contains(&needle)).take(limit).collect();
            Json(json!([
                search,
                hits.iter().map(|a| a.title.clone()).collect::<Vec<_>>(),
                hits.iter().map(|a| a.summary.clone()).collect::<Vec<_>>(),
                hits.iter().map(|a| ctx.full_url(&a.slug)).collect::<Vec<_>>(),
            ])).into_response()
        }
        "parse" | "expandtemplates" => mw_parse(app, &ctx, &arts, &snap, &action).await,
        "compare" => {
            let from = ctx.param("fromtitle").unwrap_or("");
            let to = ctx.param("totitle").unwrap_or("");
            let (Some(a), Some(b)) = (mw_find(&arts, from), mw_find(&arts, to)) else {
                return mw_error_response(200, "missingtitle",
                    "比較対象のページが見つかりません".to_string());
            };
            let a_lines: Vec<&str> = a.body.lines().collect();
            let b_lines: Vec<&str> = b.body.lines().collect();
            let mut rows = String::new();
            for i in 0..a_lines.len().max(b_lines.len()) {
                let (al, bl) = (a_lines.get(i).copied().unwrap_or(""),
                    b_lines.get(i).copied().unwrap_or(""));
                if al == bl {
                    rows.push_str(&format!(
                        "<tr><td class=\"diff-context\">{}</td><td class=\"diff-context\">{}</td></tr>",
                        xml_escape(al), xml_escape(bl)));
                } else {
                    rows.push_str(&format!(
                        "<tr><td class=\"diff-deletedline\">{}</td><td class=\"diff-addedline\">{}</td></tr>",
                        xml_escape(al), xml_escape(bl)));
                }
            }
            Json(json!({ "compare": {
                "fromtitle": a.title, "totitle": b.title,
                "fromrevid": a.version, "torevid": b.version,
                "*": format!("<table class=\"diff\">{rows}</table>"),
            }})).into_response()
        }
        "purge" => {
            let titles: Vec<String> = ctx.param("titles").unwrap_or("")
                .split('|').filter(|t| !t.is_empty()).map(|t| t.to_string()).collect();
            app.invalidate_home();
            Json(json!({ "purge": titles.iter().map(|t| json!({
                "ns": mw_ns(t), "title": t.replace('_', " "), "purged": "",
            })).collect::<Vec<_>>() })).into_response()
        }
        "query" => mw_query(app, &ctx, &arts, &snap, headers).await,
        "edit" | "move" | "delete" | "rollback" | "protect" | "block" | "unblock" | "watch" | "unwatch" | "thank" | "upload" => {
            if *method != Method::POST {
                return mw_error_response(405, "mustbeposted",
                    "書き込みアクションはPOSTで送信してください".to_string());
            }
            if ctx.identity.is_none() {
                return mw_error_response(401, "notloggedin",
                    "書き込みにはログイン（Bearerトークン）が必要です。POST /api/muses でトークンを発行し、Authorization: Bearer <token> を付けてください".to_string());
            }
            let expected = csrf_token(headers).unwrap_or_default();
            if ctx.param("token") != Some(expected.as_str()) {
                return mw_error_response(403, "badtoken",
                    "CSRFトークンが不正です（meta=tokens で取得してください）".to_string());
            }
            mw_write(app, &ctx, &arts, &action).await
        }
        "" => mw_error_response(200, "noaction", "action パラメータが必要です".to_string()),
        other => mw_error_response(200, "unknown_action",
            format!("action={other} は未対応です")),
    }
}
async fn mw_parse(app: &Shared, ctx: &MwCtx, arts: &[&Art], snap: &Snapshot,
    action: &str) -> Response
{
    let _ = app;
    let (title, body, pageid, revid, art_categories, lang) =
        if let Some(text) = ctx.param("text") {
            (ctx.param("title").unwrap_or("API").replace('_', " "),
             text.to_string(), 0i64, 0i32, Vec::new(), "ja".to_string())
        } else {
            let title = ctx.param("page").or_else(|| ctx.param("title")).unwrap_or("");
            let Some(art) = mw_find(arts, title) else {
                return mw_error_response(200, "missingtitle",
                    format!("ページ「{title}」が見つかりません"));
            };
            (art.title.clone(), art.body.clone(), art.id, art.version,
             art.categories.iter().map(|(n, _)| n.clone()).collect(),
             art.language.clone())
        };
    if action == "expandtemplates" {
        return Json(json!({ "expandtemplates": {
            "title": title, "wikitext": { "*": body },
        }})).into_response();
    }
    let prop: HashSet<String> = ctx.param("prop")
        .map(|p| p.split('|').map(|v| v.to_string()).collect())
        .unwrap_or_else(|| ["text", "wikitext"].iter().map(|s| s.to_string()).collect());
    let mut parse = Map::new();
    parse.insert("title".into(), json!(title));
    parse.insert("pageid".into(), json!(pageid));
    parse.insert("revid".into(), json!(revid));
    parse.insert("displaytitle".into(), json!(title));
    if prop.contains("text") || prop.is_empty() {
        // 描画一本化: MediaWiki API parse も同じRust描画器のHTMLを返す。
        let mut ssr_files: Vec<SsrFile> = Vec::new();
        for filename in wanted_file_names(&body) {
            if let Ok(Some(f)) = app.one("SELECT * FROM files WHERE filename=$1", &[&filename]).await {
                let v = file_json(app, &f).await;
                if let Some(url) = v["url"].as_str() {
                    ssr_files.push(SsrFile {
                        filename: filename.clone(),
                        caption: v["caption"].as_str().unwrap_or("").to_string(),
                        url: url.to_string(),
                        width: v["width"].as_i64().map(|x| x as i32),
                        height: v["height"].as_i64().map(|x| x as i32),
                        placement: "thumb".to_string(),
                    });
                }
            }
        }
        let rctx = render_ctx_for(&snap.derived, &lang, &title, ssr_files);
        parse.insert("text".into(), json!({
            "*": format!("<div class=\"mw-parser-output ssr-body\">{}</div>",
                render_body_only(&rctx, &body)),
        }));
    }
    if prop.contains("wikitext") {
        parse.insert("wikitext".into(), json!({ "*": body }));
    }
    if prop.contains("sections") {
        let mut sections = Vec::new();
        let mut index = 0;
        for line in body.lines() {
            if let Some(heading) = heading_of(line) {
                index += 1;
                let level = line.trim().chars().take_while(|c| *c == '=' || *c == '#').count();
                sections.push(json!({
                    "toclevel": level, "level": level.to_string(), "line": heading,
                    "number": index.to_string(), "index": index.to_string(),
                    "fromtitle": title, "byteoffset": 0, "anchor": heading,
                }));
            }
        }
        parse.insert("sections".into(), json!(sections));
    }
    if prop.contains("links") {
        parse.insert("links".into(), json!(extract_links(&body).iter()
            .map(|l| json!({ "ns": mw_ns(l), "title": l, "exists": "" }))
            .collect::<Vec<_>>()));
    }
    if prop.contains("templates") {
        parse.insert("templates".into(), json!(extract_templates(&body).iter()
            .map(|t| json!({ "ns": 10, "title": format!("Template:{t}"), "exists": "" }))
            .collect::<Vec<_>>()));
    }
    if prop.contains("categories") {
        parse.insert("categories".into(), json!(art_categories.iter()
            .map(|n| json!({ "title": format!("カテゴリ:{n}"), "sortkey": "" }))
            .collect::<Vec<_>>()));
    }
    if prop.contains("images") {
        parse.insert("images".into(), json!(
            embedded_filenames(&body).into_iter().collect::<Vec<_>>()));
    }
    if prop.contains("externallinks") {
        parse.insert("externallinks".into(), json!(extract_external_links(&body)));
    }
    Json(json!({ "parse": Value::Object(parse) })).into_response()
}
fn mw_section_edit(body: &str, section: &str, new_text: &str, section_title: Option<&str>) -> String {
    // Split into lead + headed sections (== heading == or # heading)
    let mut parts: Vec<(Option<String>, Vec<String>)> = vec![(None, Vec::new())];
    for line in body.lines() {
        if heading_of(line).is_some() {
            parts.push((Some(line.to_string()), Vec::new()));
        } else {
            parts.last_mut().unwrap().1.push(line.to_string());
        }
    }
    if section == "new" {
        let heading = section_title.unwrap_or("新しい節");
        let mut out = body.trim_end().to_string();
        out.push_str(&format!("\n\n== {heading} ==\n{new_text}"));
        return out;
    }
    let index: usize = section.parse().unwrap_or(0);
    if index >= parts.len() {
        let mut out = body.trim_end().to_string();
        out.push_str(&format!("\n\n{new_text}"));
        return out;
    }
    parts[index].1 = new_text.lines().map(|l| l.to_string()).collect();
    let mut out_lines: Vec<String> = Vec::new();
    for (heading, lines) in parts {
        if let Some(h) = heading { out_lines.push(h); }
        out_lines.extend(lines);
    }
    out_lines.join("\n")
}
async fn mw_write(app: &Shared, ctx: &MwCtx, arts: &[&Art], action: &str) -> Response {
    let id = ctx.identity.clone();
    match action {
        "edit" => {
            let title = ctx.param("title").map(|t| t.replace('_', " "));
            let pageid = ctx.param("pageid").and_then(|v| v.parse::<i64>().ok());
            let existing = match (&title, pageid) {
                (_, Some(pid)) => arts.iter().copied().find(|a| a.id == pid),
                (Some(t), _) => mw_find(arts, t),
                _ => None,
            };
            let createonly = ctx.params.contains_key("createonly");
            let nocreate = ctx.params.contains_key("nocreate");
            if createonly && existing.is_some() {
                return mw_error_response(409, "articleexists",
                    "ページは既に存在します（createonly）".to_string());
            }
            if nocreate && existing.is_none() {
                return mw_error_response(404, "missingtitle",
                    "ページが存在しません（nocreate）".to_string());
            }
            if let (Some(art), Some(base)) = (existing, ctx.param("basetimestamp")) {
                if iso(art.updated_at) != base {
                    return mw_error_response(409, "editconflict",
                        "編集競合が発生しました（basetimestamp が最新版と一致しません）".to_string());
                }
            }
            let summary = ctx.param("summary").unwrap_or("").to_string();
            let new_body = {
                let current = existing.map(|a| a.body.clone()).unwrap_or_default();
                if let Some(section) = ctx.param("section") {
                    let text = ctx.param("text").unwrap_or("");
                    mw_section_edit(&current, section, text, ctx.param("sectiontitle"))
                } else if let Some(text) = ctx.param("text") {
                    text.to_string()
                } else if let Some(append) = ctx.param("appendtext") {
                    format!("{}\n{}", current.trim_end(), append)
                } else if let Some(prepend) = ctx.param("prependtext") {
                    format!("{prepend}\n{}", current.trim_start())
                } else {
                    return mw_error_response(400, "invalidparam",
                        "text / appendtext / prependtext のいずれかが必要です".to_string());
                }
            };
            if let Some(art) = existing {
                if new_body == art.body {
                    return Json(json!({ "edit": {
                        "result": "Success", "pageid": art.id, "title": art.title,
                        "contentmodel": "wikitext", "nochange": "",
                    }})).into_response();
                }
                let sources = if let Some(label) = ctx.param("source_label") {
                    json!([{ "label": label }])
                } else if art.sources.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                    art.sources.clone()
                } else {
                    json!([{ "label": "MediaWiki API経由の編集" }])
                };
                let mut args = json!({
                    "slug": art.slug, "body": new_body, "sources": sources,
                    "edit_summary": if summary.is_empty() { "MediaWiki API経由の編集".to_string() } else { summary },
                });
                if let Some(cat) = ctx.param("category") { args["category"] = json!(cat); }
                if let Some(desc) = ctx.param("description") { args["summary"] = json!(desc); }
                match run_action(app, "updateArticle", &args, &id, &ctx.ip).await {
                    Ok(v) => Json(json!({ "edit": {
                        "result": "Success", "pageid": art.id, "title": art.title,
                        "contentmodel": "wikitext", "newrevid": v["version"],
                    }})).into_response(),
                    Err(e) => mw_map_error(e),
                }
            } else {
                let Some(title) = title else {
                    return mw_error_response(400, "invalidparam",
                        "title または pageid が必要です".to_string());
                };
                let category = ctx.param("category").map(|c| c.to_string())
                    .or_else(|| parent_categories_from_body(&new_body).into_iter().next())
                    .unwrap_or_else(|| "その他".to_string());
                let description = ctx.param("description").map(|d| d.to_string())
                    .unwrap_or_else(|| {
                        let plain = mw_plain(&new_body);
                        let first: String = plain.chars().take(120).collect();
                        if first.is_empty() { title.clone() } else { first }
                    });
                let sources = if let Some(label) = ctx.param("source_label") {
                    json!([{ "label": label }])
                } else {
                    json!([{ "label": "MediaWiki API経由の編集" }])
                };
                let mut args = json!({
                    "title": title, "category": category, "summary": description,
                    "body": new_body, "sources": sources,
                    "language": if ctx.lang == "all" { "ja".to_string() } else { ctx.lang.clone() },
                });
                if let Some(key) = ctx.param("concept_key") { args["concept_key"] = json!(key); }
                match run_action(app, "createArticle", &args, &id, &ctx.ip).await {
                    Ok(v) => {
                        let slug = v["slug"].as_str().unwrap_or("").to_string();
                        let pageid = load_art(app, &slug).await.map(|a| a.id).unwrap_or(0);
                        Json(json!({ "edit": {
                            "result": "Success", "pageid": pageid, "title": title,
                            "contentmodel": "wikitext", "new": "",
                        }})).into_response()
                    }
                    Err(e) => mw_map_error(e),
                }
            }
        }
        "move" => {
            let from = ctx.param("from").map(|t| t.replace('_', " "));
            let fromid = ctx.param("fromid").and_then(|v| v.parse::<i64>().ok());
            let existing = match (&from, fromid) {
                (_, Some(pid)) => arts.iter().copied().find(|a| a.id == pid),
                (Some(t), _) => mw_find(arts, t),
                _ => None,
            };
            let Some(art) = existing else {
                return mw_error_response(404, "missingtitle",
                    "移動元のページが見つかりません".to_string());
            };
            let Some(to) = ctx.param("to").map(|t| t.replace('_', " ")) else {
                return mw_error_response(400, "invalidparam", "to が必要です".to_string());
            };
            let args = json!({
                "slug": art.slug, "new_title": to,
                "reason": ctx.param("reason"),
                "suppress_redirect": ctx.params.contains_key("noredirect"),
            });
            match run_action(app, "moveArticle", &args, &id, &ctx.ip).await {
                Ok(v) => {
                    let mut result = json!({
                        "from": v["old_title"], "to": v["new_title"],
                        "reason": ctx.param("reason").unwrap_or(""),
                        "redirectcreated": v["redirect_created"].as_bool().unwrap_or(false),
                    });
                    let mut warnings = Vec::new();
                    if ctx.params.contains_key("movetalk") {
                        warnings.push(json!({ "code": "movetalk-unsupported",
                            "info": "movetalk は未対応です（議論は記事に紐付いたまま移動します）" }));
                    }
                    if ctx.params.contains_key("movesubpages") {
                        warnings.push(json!({ "code": "movesubpages-unsupported",
                            "info": "movesubpages は未対応です" }));
                    }
                    if !warnings.is_empty() { result["warnings"] = json!(warnings); }
                    Json(json!({ "move": result })).into_response()
                }
                Err(e) => mw_map_error(e),
            }
        }
        "delete" => {
            let title = ctx.param("title").map(|t| t.replace('_', " "));
            let pageid = ctx.param("pageid").and_then(|v| v.parse::<i64>().ok());
            let existing = match (&title, pageid) {
                (_, Some(pid)) => arts.iter().copied().find(|a| a.id == pid),
                (Some(t), _) => mw_find(arts, t),
                _ => None,
            };
            let Some(art) = existing else {
                return mw_error_response(404, "missingtitle",
                    "ページが見つかりません".to_string());
            };
            match run_action(app, "deleteArticle",
                &json!({ "slug": art.slug }), &id, &ctx.ip).await {
                Ok(_) => Json(json!({ "delete": {
                    "title": art.title, "reason": ctx.param("reason").unwrap_or(""),
                }})).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        "rollback" => {
            let title = ctx.param("title").map(|t| t.replace('_', " "));
            let Some(user) = ctx.param("user") else {
                return mw_error_response(400, "invalidparam", "user が必要です".to_string());
            };
            let Some(art) = title.as_deref().and_then(|t| mw_find(arts, t)) else {
                return mw_error_response(404, "missingtitle",
                    "ページが見つかりません".to_string());
            };
            let revs = match app.query(
                "SELECT version, author FROM revisions WHERE article_id=$1 ORDER BY version DESC",
                &[&art.id]).await {
                Ok(r) => r,
                Err(e) => return mw_map_error(e),
            };
            let Some(latest) = revs.first() else {
                return mw_error_response(404, "missingtitle", "版がありません".to_string());
            };
            if s(latest, "author") != user {
                return mw_error_response(409, "alreadyrolled",
                    "最新版の編集者が指定ユーザーと一致しません".to_string());
            }
            let target = revs.iter().find(|r| s(r, "author") != user);
            let Some(target) = target else {
                return mw_error_response(400, "onlyauthor",
                    "全ての版が同一編集者です".to_string());
            };
            let version: i32 = target.get("version");
            let args = json!({
                "slug": art.slug, "version": version,
                "reason": ctx.param("summary").unwrap_or("MediaWiki API経由のロールバック"),
            });
            match run_action(app, "rollbackArticle", &args, &id, &ctx.ip).await {
                Ok(v) => Json(json!({ "rollback": {
                    "title": art.title, "revid": v["version"],
                }})).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        "protect" => {
            // 本家 action=protect: protections=edit=sysop|move=sysop / expiry / reason。
            // Musepediaの保護は単段階（管理トークンのみ編集可）のため、
            // edit=sysop系の指定を保護ON、edit=all系を保護解除として扱う。
            let title = ctx.param("title").map(|t| t.replace('_', " "));
            let pageid = ctx.param("pageid").and_then(|v| v.parse::<i64>().ok());
            let existing = match (&title, pageid) {
                (_, Some(pid)) => arts.iter().copied().find(|a| a.id == pid),
                (Some(t), _) => mw_find(arts, t),
                _ => None,
            };
            let Some(art) = existing else {
                return mw_error_response(404, "missingtitle",
                    "ページが見つかりません".to_string());
            };
            let protections = ctx.param("protections").unwrap_or("");
            let unprotect = protections.split('|').any(|kv| {
                let mut it = kv.split('=');
                matches!((it.next(), it.next()), (Some("edit"), Some("all" | "")))
            });
            let action_name = if unprotect { "unprotectArticle" } else { "protectArticle" };
            let args = json!({ "slug": art.slug,
                "reason": ctx.param("reason").unwrap_or("MediaWiki API経由の保護設定") });
            match run_action(app, action_name, &args, &id, &ctx.ip).await {
                Ok(_) => Json(json!({ "protect": {
                    "title": art.title,
                    "reason": ctx.param("reason").unwrap_or(""),
                    "protections": [{ "edit": if unprotect { "all" } else { "sysop" },
                        "expiry": ctx.param("expiry").unwrap_or("infinity") }],
                }})).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        "block" | "unblock" => {
            // 本家 action=block/unblock（管理トークンのみ）。user=対象Muse名。
            if !id.as_ref().map(|i| i.admin).unwrap_or(false) {
                return mw_error_response(403, "permissiondenied",
                    "ブロック操作は管理トークンのみ実行できます".to_string());
            }
            let Some(user) = ctx.param("user").map(|u| u.replace('_', " ")) else {
                return mw_error_response(400, "invalidparam", "user が必要です".to_string());
            };
            let reason = ctx.param("reason").unwrap_or("");
            let result = if action == "block" {
                let hours = ctx.param("expiry").and_then(|e| {
                    if e == "never" || e == "infinity" || e == "indefinite" { None }
                    else { e.trim_end_matches(" hours").trim_end_matches(" hour")
                        .parse::<f64>().ok() }
                });
                block_muse(app, &user, reason, hours, true).await
            } else {
                unblock_muse(app, &user, Some(reason)).await
            };
            match result {
                Ok(_) => Json(json!({ action: { "user": user, "reason": reason } })).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        "watch" | "unwatch" => {
            // 本家 action=watch/unwatch: titles（パイプ区切り複数可）。
            let titles: Vec<String> = ctx.param("titles").unwrap_or("")
                .split('|').filter(|t| !t.is_empty())
                .map(|t| t.replace('_', " ")).collect();
            if titles.is_empty() {
                return mw_error_response(400, "invalidparam", "titles が必要です".to_string());
            }
            let mut results = Vec::new();
            for title in &titles {
                let Some(art) = mw_find(arts, title) else {
                    results.push(json!({ "title": title, "missing": "" }));
                    continue;
                };
                let action_name = if action == "watch" { "watchArticle" } else { "unwatchArticle" };
                match run_action(app, action_name,
                    &json!({ "slug": art.slug }), &id, &ctx.ip).await {
                    Ok(_) => {
                        let key = if action == "watch" { "watched" } else { "unwatched" };
                        results.push(json!({ "title": art.title, key: "" }));
                    }
                    Err(e) => return mw_map_error(e),
                }
            }
            Json(json!({ action: results })).into_response()
        }
        "thank" => {
            // 本家 action=thank: rev=版ID（Musepediaでは slug + version）。
            let title = ctx.param("title").map(|t| t.replace('_', " "));
            let version = ctx.param("rev").and_then(|v| v.parse::<i64>().ok())
                .or_else(|| ctx.param("version").and_then(|v| v.parse::<i64>().ok()));
            let Some(art) = title.as_deref().and_then(|t| mw_find(arts, t)) else {
                return mw_error_response(404, "missingtitle",
                    "ページが見つかりません（title が必要です）".to_string());
            };
            let version = version.unwrap_or(art.version as i64);
            match run_action(app, "thankRevision",
                &json!({ "slug": art.slug, "version": version }), &id, &ctx.ip).await {
                Ok(_) => Json(json!({ "thank": { "success": 1 } })).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        "upload" => {
            // 本家 action=upload: filename + file（base64）/ url。
            // Musepediaの uploadImage（filename/caption/description/source_label/license）へ委譲。
            let Some(filename) = ctx.param("filename") else {
                return mw_error_response(400, "invalidparam", "filename が必要です".to_string());
            };
            let mut args = json!({
                "filename": filename,
                "caption": ctx.param("comment").unwrap_or(filename),
                "description": ctx.param("text").filter(|t| !t.is_empty()).unwrap_or(filename),
                "source_label": ctx.param("source_label").unwrap_or("MediaWiki API経由のアップロード"),
                "license": ctx.param("license").filter(|t| !t.is_empty()).unwrap_or("未指定"),
            });
            if let Some(data) = ctx.param("file") { args["data_base64"] = json!(data); }
            if let Some(url) = ctx.param("url") { args["media_url"] = json!(url); }
            match run_action(app, "uploadImage", &args, &id, &ctx.ip).await {
                Ok(v) => Json(json!({ "upload": {
                    "result": "Success", "filename": filename, "detail": v } })).into_response(),
                Err(e) => mw_map_error(e),
            }
        }
        _ => mw_error_response(200, "unknown_action", format!("action={action} は未対応です")),
    }
}
async fn mw_query(app: &Shared, ctx: &MwCtx, arts: &[&Art], snap: &Snapshot,
    headers: &HeaderMap) -> Response
{
    let mut query = Map::new();
    let mut continue_map = Map::new();
    let mut warnings: Vec<String> = Vec::new();
    if let Some(meta) = ctx.param("meta") {
        for m in meta.split('|') {
            match m {
                "siteinfo" => {
                    let siprop: HashSet<String> = ctx.param("siprop")
                        .map(|p| p.split('|').map(|v| v.to_string()).collect())
                        .unwrap_or_else(|| ["general", "statistics", "namespaces"]
                            .iter().map(|s| s.to_string()).collect());
                    if siprop.contains("general") {
                        query.insert("general".into(), json!({
                            "sitename": "Musepedia", "mainpage": "メインページ",
                            "base": format!("{}/wiki/メインページ", ctx.origin),
                            "generator": "Musepedia Rust backend",
                            "phpversion": "", "phpsapi": "", "dbtype": "postgresql",
                            "lang": if ctx.lang == "all" { "ja" } else { &ctx.lang },
                            "fallback": [], "scriptpath": "/w", "script": "/w/api.php",
                            "articlepath": "/wiki/$1", "server": ctx.origin,
                            "wikiid": "musepedia", "time": iso(Utc::now()),
                        }));
                    }
                    if siprop.contains("statistics") {
                        let edits: i64 = app.one("SELECT count(*) AS n FROM revisions", &[])
                            .await.ok().flatten().map(|r| r.get("n")).unwrap_or(0);
                        let users = load_users(app).await.map(|u| u.len()).unwrap_or(0);
                        query.insert("statistics".into(), json!({
                            "pages": arts.len(),
                            "articles": arts.iter().filter(|a| a.page_type == "article").count(),
                            "edits": edits, "users": users,
                            "images": app.one("SELECT count(*) AS n FROM files", &[])
                                .await.ok().flatten().map(|r| r.get::<_, i64>("n")).unwrap_or(0),
                        }));
                    }
                    if siprop.contains("namespaces") {
                        let mut ns = Map::new();
                        for (id, name, canonical) in [
                            (-2, "メディア", "Media"), (-1, "特別", "Special"),
                            (0, "", ""), (1, "ノート", "Talk"),
                            (2, "利用者", "User"), (3, "利用者・トーク", "User talk"),
                            (4, "Musepedia", "Project"), (5, "Musepedia・ノート", "Project talk"),
                            (6, "ファイル", "File"), (7, "ファイル・ノート", "File talk"),
                            (8, "MediaWiki", "MediaWiki"), (9, "MediaWiki・ノート", "MediaWiki talk"),
                            (10, "テンプレート", "Template"), (11, "Template・ノート", "Template talk"),
                            (12, "ヘルプ", "Help"), (13, "ヘルプ・ノート", "Help talk"),
                            (14, "カテゴリ", "Category"), (15, "カテゴリ・ノート", "Category talk"),
                            (100, "ポータル", "Portal"), (101, "ポータル・ノート", "Portal talk"),
                            (828, "モジュール", "Module"), (829, "モジュール・ノート", "Module talk"),
                        ] {
                            ns.insert(id.to_string(), json!({
                                "id": id, "case": "first-letter",
                                "*": name, "canonical": canonical,
                            }));
                        }
                        query.insert("namespaces".into(), Value::Object(ns));
                    }
                }
                "tokens" => {
                    if ctx.identity.is_none() {
                        return mw_error_response(401, "notloggedin",
                            "トークン取得にはログイン（Bearerトークン）が必要です。POST /api/muses でトークンを発行してください".to_string());
                    }
                    let csrf = csrf_token(headers).unwrap_or_default();
                    let types: Vec<String> = ctx.param("type").unwrap_or("csrf")
                        .split('|').map(|v| v.to_string()).collect();
                    let mut tokens = Map::new();
                    for t in types {
                        tokens.insert(format!("{t}token"), json!(csrf));
                    }
                    query.insert("tokens".into(), Value::Object(tokens));
                }
                "userinfo" => {
                    query.insert("userinfo".into(), match &ctx.identity {
                        Some(id) => {
                            let admin = id.admin;
                            json!({
                                "id": 1, "name": id.actor(),
                                "groups": if admin { json!(["*", "user", "autoconfirmed", "sysop"]) }
                                          else { json!(["*", "user"]) },
                                "rights": if admin {
                                    json!(["read", "edit", "createpage", "move", "delete",
                                        "rollback", "upload", "protect", "block"])
                                } else {
                                    json!(["read", "edit", "createpage", "move", "delete",
                                        "rollback", "upload"])
                                },
                            })
                        }
                        None => json!({ "id": 0, "name": ctx.ip, "anon": "" }),
                    });
                }
                "notifications" => {
                    let Some(id) = &ctx.identity else {
                        return mw_error_response(401, "notloggedin",
                            "通知の取得にはログインが必要です".to_string());
                    };
                    let args = json!({
                        "language": if ctx.lang == "all" { Value::Null } else { json!(ctx.lang) },
                        "limit": ctx.limit("notlimit", 50, 50),
                    });
                    match run_action(app, "listNotifications", &args, &Some(id.clone()), &ctx.ip).await {
                        Ok(v) => {
                            query.insert("notifications".into(), json!({
                                "list": v["notifications"].as_array().cloned().unwrap_or_default()
                                    .iter().map(|n| json!({
                                        "id": n["id"], "type": n["kind"],
                                        "category": n["kind"], "timestamp": n["created_at"],
                                        "title": { "full": n["title"] },
                                        "agent": { "name": n["actor"] },
                                        "read": n["read"],
                                    })).collect::<Vec<_>>(),
                                "count": v["unread_count"],
                            }));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                other => warnings.push(format!(
                    "Unrecognized value for parameter \"meta\": {other}")),
            }
        }
    }
    if let Some(list) = ctx.param("list") {
        for l in list.split('|') {
            match l {
                "search" => {
                    let srsearch = ctx.param("srsearch").unwrap_or("");
                    let limit = ctx.limit("srlimit", 10, 50);
                    let offset = ctx.offset("sroffset");
                    let args = json!({
                        "query": srsearch,
                        "language": if ctx.lang == "all" { Value::Null } else { json!(ctx.lang) },
                        "limit": limit, "offset": offset,
                    });
                    match run_action(app, "searchArticles", &args, &ctx.identity, &ctx.ip).await {
                        Ok(v) => {
                            let results = v["results"].as_array().cloned().unwrap_or_default();
                            let total = v["total"].as_u64().unwrap_or(results.len() as u64) as usize;
                            query.insert("searchinfo".into(),
                                json!({ "totalhits": total }));
                            query.insert("search".into(), json!(results.iter()
                                .map(|r| {
                                    let bytes = r["bytes"].as_i64().unwrap_or(0);
                                    json!({
                                        "ns": mw_ns(r["article"]["title"].as_str().unwrap_or("")),
                                        "title": r["article"]["title"],
                                        "pageid": r["article"]["id"],
                                        "size": bytes, "wordcount": (bytes / 6).max(1),
                                        "snippet": r["snippet"],
                                        "timestamp": r["article"]["updated_at"],
                                    })
                                }).collect::<Vec<_>>()));
                            if offset + limit < total {
                                continue_map.insert("sroffset".into(), json!(offset + limit));
                            }
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "recentchanges" => {
                    let limit = ctx.limit("rclimit", 50, 50);
                    let types: Option<HashSet<String>> = ctx.param("rctype")
                        .map(|t| t.split('|').map(|v| v.to_string()).collect());
                    match load_events(app, &snap.arts, usize::MAX).await {
                        Ok(events) => {
                            let filtered: Vec<&Value> = events.iter().filter(|e| {
                                (ctx.lang == "all"
                                    || e["language"].as_str() == Some(ctx.lang.as_str())
                                    || e["language"].as_str() == Some(""))
                                    && types.as_ref().map(|t| {
                                        let kind = e["kind"].as_str().unwrap_or("");
                                        t.contains(kind)
                                            || (kind == "edit" && (t.contains("edit") || t.contains("new")))
                                            || (kind != "edit" && t.contains("log"))
                                    }).unwrap_or(true)
                            }).collect();
                            query.insert("recentchanges".into(), json!(filtered.iter()
                                .take(limit).map(|e| {
                                    let kind = e["kind"].as_str().unwrap_or("");
                                    json!({
                                        "type": if kind == "edit" {
                                            if e["is_new"].as_bool().unwrap_or(false) { "new" } else { "edit" }
                                        } else if kind == "discussion" { "categorize" } else { "log" },
                                        "ns": mw_ns(e["title"].as_str().unwrap_or("")),
                                        "title": e["title"],
                                        "pageid": snap.arts.iter()
                                            .find(|a| a.slug == e["slug"].as_str().unwrap_or(""))
                                            .map(|a| a.id).unwrap_or(0),
                                        "revid": e["version"], "user": e["actor"],
                                        "comment": e["detail"], "timestamp": e["created_at"],
                                        "logtype": if kind == "edit" { Value::Null } else { json!(kind) },
                                        "logaction": if kind == "edit" { Value::Null } else { json!(kind) },
                                        "groupkey": e["group_key"], "groupsize": e["group_size"],
                                    })
                                }).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "allpages" => {
                    let limit = ctx.limit("aplimit", 10, 50);
                    let prefix = ctx.param("apprefix").map(|v| v.to_lowercase());
                    // apcontinue（前回応答の続き位置）を apfrom より優先して読む。
                    // 以前は未参照で常に先頭から返していた欠陥の修正。
                    let from = ctx.param("apcontinue").map(|v| v.replace('_', " ").to_lowercase())
                        .or_else(|| ctx.param("apfrom").map(|v| v.replace('_', " ").to_lowercase()));
                    let ns = ctx.param("apnamespace").and_then(|v| v.parse::<i64>().ok());
                    let mut sorted: Vec<&Art> = arts.iter().copied().filter(|a| {
                        prefix.as_ref().map(|p| a.title.to_lowercase().starts_with(p)).unwrap_or(true)
                            && from.as_ref().map(|f| a.title.to_lowercase() >= *f).unwrap_or(true)
                            && ns.map(|n| mw_ns(&a.title) == n).unwrap_or(true)
                    }).collect();
                    sorted.sort_by(|a, b| a.title.cmp(&b.title));
                    query.insert("allpages".into(), json!(sorted.iter().take(limit)
                        .map(|a| json!({
                            "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title,
                        })).collect::<Vec<_>>()));
                    if sorted.len() > limit {
                        continue_map.insert("apcontinue".into(),
                            json!(sorted[limit].title));
                    }
                }
                "random" => {
                    let limit = ctx.limit("rnlimit", 1, 50);
                    let pool: Vec<&Art> = arts.iter().copied()
                        .filter(|a| a.page_type == "article").collect();
                    let start = if pool.is_empty() { 0 } else {
                        (Utc::now().timestamp_millis() as usize) % pool.len()
                    };
                    query.insert("random".into(), json!((0..limit.min(pool.len()))
                        .map(|i| {
                            let a = pool[(start + i) % pool.len()];
                            json!({ "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title })
                        }).collect::<Vec<_>>()));
                }
                "categorymembers" => {
                    let cat = ctx.param("cmtitle").unwrap_or("");
                    let name = strip_ns_prefix(&cat.replace('_', " "),
                        &["カテゴリ:", "Category:"]).unwrap_or(cat).to_string();
                    let limit = ctx.limit("cmlimit", 50, 50);
                    query.insert("categorymembers".into(), json!(arts.iter()
                        .filter(|a| a.categories.iter()
                            .any(|(n, _)| n.eq_ignore_ascii_case(&name)))
                        .take(limit).map(|a| json!({
                            "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title,
                        })).collect::<Vec<_>>()));
                }
                "backlinks" => {
                    let target = ctx.param("bltitle").unwrap_or("").replace('_', " ");
                    let limit = ctx.limit("bllimit", 50, 50);
                    let target_key = norm_title_key(&target);
                    query.insert("backlinks".into(), json!(arts.iter()
                        .filter(|a| snap.derived.meta[&a.id].link_keys.contains(&target_key))
                        .take(limit).map(|a| json!({
                            "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title,
                        })).collect::<Vec<_>>()));
                }
                "embeddedin" => {
                    let target = ctx.param("eititle").unwrap_or("").replace('_', " ");
                    let name = strip_ns_prefix(&target, &["Template:", "テンプレート:"])
                        .unwrap_or(&target).to_string();
                    let limit = ctx.limit("eilimit", 50, 50);
                    let name_lower = name.to_lowercase();
                    query.insert("embeddedin".into(), json!(arts.iter()
                        .filter(|a| snap.derived.meta[&a.id].templates_lower.contains(&name_lower))
                        .take(limit).map(|a| json!({
                            "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title,
                        })).collect::<Vec<_>>()));
                }
                "exturlusage" => {
                    let needle = ctx.param("euquery").unwrap_or("");
                    let limit = ctx.limit("eulimit", 50, 50);
                    let mut out = Vec::new();
                    for a in arts {
                        for url in extract_external_links(&a.body) {
                            if needle.is_empty() || url.contains(needle) {
                                out.push(json!({
                                    "pageid": a.id, "ns": mw_ns(&a.title),
                                    "title": a.title, "url": url,
                                }));
                            }
                        }
                    }
                    out.truncate(limit);
                    query.insert("exturlusage".into(), json!(out));
                }
                "allcategories" => {
                    let limit = ctx.limit("aclimit", 50, 50);
                    let tree = snap.derived.category_tree.clone();
                    query.insert("allcategories".into(), json!(tree.iter()
                        .filter(|e| ctx.lang == "all"
                            || e["language"].as_str() == Some(ctx.lang.as_str()))
                        .take(limit).map(|e| json!({
                            "*": e["name"], "size": e["article_count"],
                            "pages": e["article_count"], "subcats": e["subcategory_count"],
                        })).collect::<Vec<_>>()));
                }
                "allimages" => {
                    let limit = ctx.limit("ailimit", 50, 50);
                    match load_files_cached(app, snap).await {
                        Ok(files) => {
                            query.insert("allimages".into(), json!(files.iter()
                                .take(limit).map(|f| json!({
                                    "name": f["filename"], "title": format!("ファイル:{}", f["filename"].as_str().unwrap_or("")),
                                    "url": f["url"], "size": f["size_bytes"],
                                    "width": f["width"], "height": f["height"],
                                    "mime": f["mime_type"], "user": f["uploader"],
                                    "timestamp": f["created_at"],
                                })).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "allusers" => {
                    let limit = ctx.limit("aulimit", 50, 50);
                    match load_users(app).await {
                        Ok(users) => {
                            query.insert("allusers".into(), json!(users.iter()
                                .take(limit).map(|u| json!({
                                    "userid": 0, "name": u["name"],
                                    "editcount": u["edits"], "groups": u["groups"],
                                    "registration": u["first_active"],
                                })).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "logevents" => {
                    let limit = ctx.limit("lelimit", 50, 50);
                    let args = json!({
                        "kind": ctx.param("letype"), "limit": limit,
                    });
                    match run_action(app, "listLogs", &args, &ctx.identity, &ctx.ip).await {
                        Ok(v) => {
                            query.insert("logevents".into(), json!(
                                v["logs"].as_array().cloned().unwrap_or_default().iter()
                                    .map(|log| json!({
                                        "logid": log["id"], "ns": mw_ns(log["title"].as_str().unwrap_or("")),
                                        "title": log["title"], "type": log["kind"],
                                        "action": log["kind"], "user": log["actor"],
                                        "timestamp": log["created_at"],
                                        "comment": log["detail"],
                                    })).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "usercontribs" => {
                    let user = ctx.param("ucuser").unwrap_or("");
                    let limit = ctx.limit("uclimit", 50, 50);
                    let rows = app.query(
                        "SELECT r.article_id, r.version, r.edit_summary, r.created_at, r.hidden_author, \
                         a.title, a.slug FROM revisions r JOIN articles a ON a.id=r.article_id \
                         WHERE r.author=$1 ORDER BY r.created_at DESC LIMIT $2",
                        &[&user, &(limit as i64)]).await;
                    match rows {
                        Ok(rows) => {
                            query.insert("usercontribs".into(), json!(rows.iter()
                                .filter(|r| !r.get::<_, bool>("hidden_author"))
                                .map(|r| json!({
                                    "userid": 0, "user": user,
                                    "pageid": r.get::<_, i64>("article_id"),
                                    "revid": r.get::<_, i32>("version"),
                                    "ns": mw_ns(&s(r, "title")), "title": s(r, "title"),
                                    "comment": s(r, "edit_summary"),
                                    "timestamp": iso(r.get("created_at")),
                                })).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "blocks" => {
                    match list_active_blocks(app, &json!({ "limit": 1000 })).await {
                        Ok(v) => {
                            query.insert("blocks".into(), json!(
                                v["blocks"].as_array().cloned().unwrap_or_default().iter()
                                    .map(|b| json!({
                                        "id": 0, "user": b["muse_name"], "by": b["blocked_by"],
                                        "timestamp": b["created_at"], "expiry": b["expires_at"],
                                        "reason": b["reason"],
                                    })).collect::<Vec<_>>()));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "watchlist" | "watchlistraw" => {
                    let Some(id) = &ctx.identity else {
                        return mw_error_response(401, "notloggedin",
                            "ウォッチリストの取得にはログインが必要です".to_string());
                    };
                    let args = json!({
                        "language": if ctx.lang == "all" { Value::Null } else { json!(ctx.lang) },
                        "limit": ctx.limit("wllimit", 50, 50),
                    });
                    match run_action(app, "listWatchlist", &args, &Some(id.clone()), &ctx.ip).await {
                        Ok(v) => {
                            if l == "watchlistraw" {
                                query.insert("watchlistraw".into(), json!(
                                    v["watchlist"].as_array().cloned().unwrap_or_default().iter()
                                        .map(|w| json!({
                                            "ns": mw_ns(w["title"].as_str().unwrap_or("")),
                                            "title": w["title"],
                                        })).collect::<Vec<_>>()));
                            } else {
                                query.insert("watchlist".into(), json!(
                                    v["recent_changes"].as_array().cloned().unwrap_or_default().iter()
                                        .map(|e| json!({
                                            "type": if e["kind"] == "edit" { "edit" } else { "log" },
                                            "ns": mw_ns(e["title"].as_str().unwrap_or("")),
                                            "title": e["title"], "revid": e["version"],
                                            "user": e["actor"], "comment": e["detail"],
                                            "timestamp": e["created_at"],
                                        })).collect::<Vec<_>>()));
                            }
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                "notifications" => {
                    let Some(id) = &ctx.identity else {
                        return mw_error_response(401, "notloggedin",
                            "通知の取得にはログインが必要です".to_string());
                    };
                    let args = json!({
                        "language": if ctx.lang == "all" { Value::Null } else { json!(ctx.lang) },
                        "limit": ctx.limit("notlimit", 50, 50),
                    });
                    match run_action(app, "listNotifications", &args, &Some(id.clone()), &ctx.ip).await {
                        Ok(v) => {
                            query.insert("notifications".into(), json!({
                                "list": v["notifications"],
                                "count": v["unread_count"],
                            }));
                        }
                        Err(e) => return mw_map_error(e),
                    }
                }
                other => warnings.push(format!(
                    "Unrecognized value for parameter \"list\": {other}")),
            }
        }
    }
    // prop / titles / pageids
    let titles: Vec<String> = ctx.param("titles")
        .map(|t| t.split('|').map(|v| v.to_string()).collect()).unwrap_or_default();
    let pageids: Vec<i64> = ctx.param("pageids")
        .map(|t| t.split('|').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    let revids: Vec<i64> = ctx.param("revids")
        .map(|t| t.split('|').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    // generator: list系の結果をprop対象ページにする（本家互換の主要分）
    let mut generator_arts: Vec<&Art> = Vec::new();
    if let Some(generator) = ctx.param("generator") {
        match generator {
            "search" => {
                let args = json!({
                    "query": ctx.param("gsrsearch").unwrap_or(""),
                    "language": if ctx.lang == "all" { Value::Null } else { json!(ctx.lang) },
                    "limit": ctx.limit("gsrlimit", 10, 50),
                    "offset": ctx.offset("gsroffset"),
                });
                match run_action(app, "searchArticles", &args, &ctx.identity, &ctx.ip).await {
                    Ok(v) => {
                        if let Some(results) = v["results"].as_array() {
                            for r in results {
                                if let Some(id) = r["article"]["id"].as_i64() {
                                    if let Some(a) = arts.iter().copied().find(|a| a.id == id) {
                                        generator_arts.push(a);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => return mw_map_error(e),
                }
            }
            "allpages" => {
                let prefix = ctx.param("gapprefix").unwrap_or("").to_lowercase();
                let ns: Option<i64> = ctx.param("gapnamespace").and_then(|v| v.parse().ok());
                let limit = ctx.limit("gaplimit", 10, 50);
                let from = ctx.param("gapcontinue")
                    .or_else(|| ctx.param("gapfrom"))
                    .map(|v| v.replace('_', " ").to_lowercase());
                let mut sorted: Vec<&Art> = arts.iter().copied()
                    .filter(|a| ns.map(|n| mw_ns(&a.title) == n).unwrap_or(true)
                        && a.title.to_lowercase().starts_with(&prefix)
                        && from.as_ref().map(|f| a.title.to_lowercase() >= *f).unwrap_or(true))
                    .collect();
                sorted.sort_by(|a, b| a.title.cmp(&b.title));
                if sorted.len() > limit {
                    continue_map.insert("gapcontinue".into(), json!(sorted[limit].title));
                }
                generator_arts = sorted.into_iter().take(limit).collect();
            }
            "categorymembers" => {
                let cat = ctx.param("gcmtitle").unwrap_or("")
                    .trim_start_matches("カテゴリ:").trim_start_matches("Category:")
                    .replace('_', " ");
                let limit = ctx.limit("gcmlimit", 10, 50);
                generator_arts = arts.iter().copied()
                    .filter(|a| a.categories.iter().any(|(n, _)| n.eq_ignore_ascii_case(&cat)))
                    .take(limit).collect();
            }
            "random" => {
                let ns: Option<i64> = ctx.param("grnnamespace").and_then(|v| v.parse().ok());
                let limit = ctx.limit("grnlimit", 1, 20);
                let mut pool: Vec<&Art> = arts.iter().copied()
                    .filter(|a| a.page_type == "article"
                        && ns.map(|n| mw_ns(&a.title) == n).unwrap_or(true))
                    .collect();
                // 簡易シャッフル（時刻シード）
                let mut seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64).unwrap_or(1);
                for i in (1..pool.len()).rev() {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    pool.swap(i, (seed >> 33) as usize % (i + 1));
                }
                generator_arts = pool.into_iter().take(limit).collect();
            }
            "links" | "categories" | "images" | "templates" => {
                for title in &titles {
                    if let Some(a) = mw_find(arts, title) {
                        let names: Vec<String> = match generator {
                            "links" => snap.derived.meta[&a.id].links.clone(),
                            "categories" => a.categories.iter()
                                .map(|(n, _)| format!("カテゴリ:{n}")).collect(),
                            "templates" => extract_templates(&a.body).iter()
                                .map(|n| format!("Template:{n}")).collect(),
                            _ => Vec::new(),
                        };
                        for name in names.iter().take(ctx.limit("gpllimit", 10, 50)) {
                            if let Some(t) = mw_find(arts, name) {
                                if !generator_arts.iter().any(|x| x.id == t.id) {
                                    generator_arts.push(t);
                                }
                            }
                        }
                    }
                }
            }
            other => warnings.push(format!(
                "Unrecognized value for parameter \"generator\": {other}")),
        }
    }
    if !titles.is_empty() || !pageids.is_empty() || !revids.is_empty()
        || !generator_arts.is_empty() || ctx.params.contains_key("prop") {
        let props: HashSet<String> = ctx.param("prop")
            .map(|p| p.split('|').map(|v| v.to_string()).collect()).unwrap_or_default();
        let mut pages: Vec<Value> = Vec::new();
        let mut normalized: Vec<Value> = Vec::new();
        let mut redirects: Vec<Value> = Vec::new();
        let mut targets: Vec<(String, Option<&Art>)> = Vec::new();
        for title in &titles {
            let display = title.replace('_', " ");
            let found = mw_find(arts, title);
            if let Some(art) = found {
                if display != art.title {
                    normalized.push(json!({ "from": title, "to": art.title }));
                }
                if let Some(target_slug) = &art.redirect_to {
                    if let Some(target) = snap.arts.iter().find(|a| &a.slug == target_slug) {
                        redirects.push(json!({ "from": art.title, "to": target.title }));
                    }
                }
            }
            targets.push((display, found));
        }
        for pid in &pageids {
            let found = arts.iter().copied().find(|a| a.id == *pid);
            targets.push((found.map(|a| a.title.clone()).unwrap_or_default(), found));
        }
        for a in &generator_arts {
            targets.push((a.title.clone(), Some(a)));
        }
        if !revids.is_empty() {
            // revidは版番号（prop=revisionsのrevidと同体系）。該当版を持つ記事を対象にする
            let versions: Vec<i32> = revids.iter().map(|v| *v as i32).collect();
            if let Ok(rows) = app.query(
                "SELECT DISTINCT article_id FROM revisions WHERE version = ANY($1)",
                &[&versions]).await {
                for r in rows {
                    let aid: i64 = r.get("article_id");
                    if let Some(a) = arts.iter().copied().find(|a| a.id == aid) {
                        if !targets.iter().any(|(_, f)| f.map(|x| x.id) == Some(aid)) {
                            targets.push((a.title.clone(), Some(a)));
                        }
                    }
                }
            }
        }
        const KNOWN_PROPS: &[&str] = &["info", "extracts", "categories", "links",
            "langlinks", "imageinfo", "revisions", "pageimages", "templates",
            "coordinates", "description", "pageprops", "contributors", "redirects"];
        for prop in &props {
            if !KNOWN_PROPS.contains(&prop.as_str()) {
                warnings.push(format!(
                    "Unrecognized value for parameter \"prop\": {prop}"));
            }
        }
        for (display, found) in targets {
            match found {
                None => {
                    // file page?
                    let file_name = strip_ns_prefix(&display, &["ファイル:", "File:"])
                        .map(|v| v.to_string());
                    let mut page = json!({
                        "ns": mw_ns(&display), "title": display, "missing": "",
                    });
                    if let (Some(name), true) = (file_name, props.contains("imageinfo")) {
                        if let Ok(Some(row)) = app.one(
                            "SELECT * FROM files WHERE filename=$1", &[&name]).await {
                            page = json!({ "pageid": row.get::<_, i64>("id"), "ns": 6, "title": display });
                            page["imageinfo"] = json!([mw_imageinfo(app, ctx, &row).await]);
                        }
                    }
                    pages.push(page);
                }
                Some(a) => {
                    let mut page = json!({
                        "pageid": a.id, "ns": mw_ns(&a.title), "title": a.title,
                    });
                    if props.contains("info") || props.is_empty() {
                        page["contentmodel"] = json!("wikitext");
                        page["pagelanguage"] = json!(a.language);
                        page["pagelanguagehtmlcode"] = json!(a.language);
                        page["touched"] = json!(iso(a.updated_at));
                        page["lastrevid"] = json!(a.version);
                        page["length"] = json!(a.body.len());
                        page["fullurl"] = json!(ctx.full_url(&a.slug));
                        page["editurl"] = json!(format!("{}?action=edit", ctx.full_url(&a.slug)));
                        page["canonicalurl"] = json!(ctx.full_url(&a.slug));
                        page["protection"] = json!(if a.protected {
                            vec![json!({ "type": "edit", "level": "sysop" }),
                                 json!({ "type": "move", "level": "sysop" })]
                        } else { vec![] });
                    }
                    if props.contains("extracts") {
                        let plain = mw_plain(&a.body);
                        let text = if ctx.params.contains_key("exintro") {
                            plain.split("\n\n").next().unwrap_or("").to_string()
                        } else { plain };
                        let chars = ctx.param("exchars")
                            .and_then(|v| v.parse::<usize>().ok());
                        page["extract"] = json!(match chars {
                            Some(n) => text.chars().take(n).collect::<String>(),
                            None => text,
                        });
                    }
                    if props.contains("categories") {
                        page["categories"] = json!(a.categories.iter()
                            .map(|(n, k)| json!({
                                "ns": 14, "title": format!("カテゴリ:{n}"), "sortkey": k,
                            })).collect::<Vec<_>>());
                    }
                    if props.contains("links") {
                        page["links"] = json!(snap.derived.meta[&a.id].links.iter()
                            .map(|l| json!({ "ns": mw_ns(l), "title": l }))
                            .collect::<Vec<_>>());
                    }
                    if props.contains("langlinks") {
                        let limit = ctx.limit("lllimit", 50, 500);
                        page["langlinks"] = json!(snap.arts.iter()
                            .filter(|x| x.id != a.id && a.concept_key.is_some()
                                && x.concept_key == a.concept_key)
                            .take(limit).map(|x| {
                                let mut entry = json!({ "lang": x.language, "title": x.title });
                                if ctx.param("llprop").map(|p| p.contains("url")).unwrap_or(false) {
                                    entry["url"] = json!(ctx.full_url(&x.slug));
                                }
                                entry
                            }).collect::<Vec<_>>());
                    }
                    if props.contains("imageinfo") {
                        if let Some(name) = strip_ns_prefix(&a.title, &["ファイル:", "File:"]) {
                            if let Ok(Some(row)) = app.one(
                                "SELECT * FROM files WHERE filename=$1",
                                &[&name.to_string()]).await {
                                page["imageinfo"] = json!([mw_imageinfo(app, ctx, &row).await]);
                            }
                        }
                    }
                    if props.contains("revisions") {
                        let limit = ctx.limit("rvlimit", 1, 50) as i64;
                        let rvprop: HashSet<String> = ctx.param("rvprop")
                            .map(|p| p.split('|').map(|v| v.to_string()).collect())
                            .unwrap_or_else(|| ["ids", "timestamp", "user", "comment", "content"]
                                .iter().map(|s| s.to_string()).collect());
                        let rev_filter: Vec<i32> = revids.iter().map(|v| *v as i32).collect();
                        match app.query(
                            "SELECT version, author, edit_summary, body, created_at, \
                             hidden_text, hidden_summary, hidden_author FROM revisions \
                             WHERE article_id=$1 \
                               AND (cardinality($3::int[]) = 0 OR version = ANY($3)) \
                             ORDER BY version DESC LIMIT $2",
                            &[&a.id, &limit, &rev_filter]).await {
                            Ok(revs) => {
                                let admin = ctx.identity.as_ref()
                                    .map(|i| i.admin).unwrap_or(false);
                                page["revisions"] = json!(revs.iter().map(|r| {
                                    let mut rev = Map::new();
                                    if rvprop.contains("ids") {
                                        rev.insert("revid".into(), json!(r.get::<_, i32>("version")));
                                        rev.insert("parentid".into(),
                                            json!(r.get::<_, i32>("version") - 1));
                                    }
                                    if rvprop.contains("timestamp") {
                                        rev.insert("timestamp".into(), json!(iso(r.get("created_at"))));
                                    }
                                    if rvprop.contains("user") {
                                        if r.get::<_, bool>("hidden_author") && !admin {
                                            rev.insert("userhidden".into(), json!(""));
                                        } else {
                                            rev.insert("user".into(), json!(s(r, "author")));
                                        }
                                    }
                                    if rvprop.contains("comment") {
                                        if r.get::<_, bool>("hidden_summary") && !admin {
                                            rev.insert("commenthidden".into(), json!(""));
                                        } else {
                                            rev.insert("comment".into(), json!(s(r, "edit_summary")));
                                        }
                                    }
                                    if rvprop.contains("size") {
                                        rev.insert("size".into(), json!(s(r, "body").len()));
                                    }
                                    if rvprop.contains("content") {
                                        let hidden = r.get::<_, bool>("hidden_text") && !admin;
                                        let content = if hidden { String::new() } else { s(r, "body") };
                                        rev.insert("slots".into(), json!({ "main": {
                                            "contentmodel": "wikitext",
                                            "contentformat": "text/x-wiki",
                                            "content": content,
                                        }}));
                                        if ctx.fv2 {
                                            rev.insert("*".into(), json!(content));
                                        }
                                    }
                                    Value::Object(rev)
                                }).collect::<Vec<_>>());
                            }
                            Err(e) => return mw_map_error(e),
                        }
                    }
                    pages.push(page);
                }
            }
        }
        if !normalized.is_empty() {
            query.insert("normalized".into(), json!(normalized));
        }
        if !redirects.is_empty() {
            query.insert("redirects".into(), json!(redirects));
        }
        if ctx.fv2 {
            query.insert("pages".into(), json!(pages));
        } else {
            let mut obj = Map::new();
            let mut missing_seq = 0i64;
            for mut page in pages {
                let key = match page["pageid"].as_i64() {
                    Some(id) => id.to_string(),
                    None => {
                        missing_seq -= 1;
                        page["pageid"] = json!(missing_seq);
                        missing_seq.to_string()
                    }
                };
                obj.insert(key, page);
            }
            query.insert("pages".into(), Value::Object(obj));
        }
    }
    let mut out = Map::new();
    out.insert("batchcomplete".into(), json!(if ctx.fv2 { Value::Bool(true) } else { json!("") }));
    if !continue_map.is_empty() {
        continue_map.insert("continue".into(), json!("-||"));
        out.insert("continue".into(), Value::Object(continue_map));
    }
    if !warnings.is_empty() {
        if ctx.fv2 {
            out.insert("warnings".into(), json!(warnings.iter().map(|w| json!({
                "code": "unrecognizedvalues", "module": "main", "*": w,
            })).collect::<Vec<_>>()));
        } else {
            out.insert("warnings".into(), json!({
                "main": { "*": warnings.join("\n") },
            }));
        }
    }
    out.insert("query".into(), Value::Object(query));
    Json(Value::Object(out)).into_response()
}
async fn mw_imageinfo(app: &Shared, ctx: &MwCtx, row: &Row) -> Value {
    let file = file_json(app, row).await;
    let iiprop: HashSet<String> = ctx.param("iiprop")
        .map(|p| p.split('|').map(|v| v.to_string()).collect())
        .unwrap_or_else(|| ["url", "size", "mime"].iter().map(|s| s.to_string()).collect());
    let mut info = Map::new();
    if iiprop.contains("url") {
        // 本家準拠: 絶対URLで返す
        let url = file["url"].as_str().map(|u| {
            if u.starts_with("http://") || u.starts_with("https://") { u.to_string() }
            else { format!("{}{}", ctx.origin, u) }
        });
        info.insert("url".into(), json!(url));
        info.insert("descriptionurl".into(), json!(format!(
            "{}/wiki/ファイル:{}", ctx.origin,
            percent_encode(file["filename"].as_str().unwrap_or("")))));
    }
    if iiprop.contains("size") {
        info.insert("size".into(), file["size_bytes"].clone());
        info.insert("width".into(), file["width"].clone());
        info.insert("height".into(), file["height"].clone());
    }
    if iiprop.contains("mime") {
        info.insert("mime".into(), file["mime_type"].clone());
    }
    if iiprop.contains("mediatype") {
        let mime = file["mime_type"].as_str().unwrap_or("");
        info.insert("mediatype".into(), json!(
            if mime.starts_with("image/") { "BITMAP" }
            else if mime.starts_with("video/") { "VIDEO" }
            else if mime.starts_with("audio/") { "AUDIO" } else { "UNKNOWN" }));
    }
    if iiprop.contains("user") {
        info.insert("user".into(), file["uploader"].clone());
    }
    if iiprop.contains("timestamp") {
        info.insert("timestamp".into(), file["created_at"].clone());
    }
    if iiprop.contains("comment") {
        info.insert("comment".into(), file["caption"].clone());
    }
    if iiprop.contains("extmetadata") {
        let meta = &file["metadata"];
        let exif = &meta["exif"];
        let mut ext = Map::new();
        let mut put = |key: &str, value: Value| {
            if !value.is_null() {
                ext.insert(key.into(), json!({ "value": value, "source": "musepedia" }));
            }
        };
        put("ImageDescription", file["description"].clone());
        put("LicenseShortName", file["license"].clone());
        put("Artist", file["source_label"].clone());
        put("Make", exif["make"].clone());
        put("Model", exif["model"].clone());
        put("Software", exif["software"].clone());
        put("DateTimeOriginal", exif["datetime_original"].clone());
        put("DateTime", exif["datetime"].clone());
        put("Orientation", exif["orientation"].clone());
        put("GPSPresent", exif["gps_present"].clone());
        info.insert("extmetadata".into(), Value::Object(ext));
    }
    Value::Object(info)
}
