// Ported TS behaviour: guard, subst/signatures, file embeds, geo,
// on-this-day dynamic extraction, full search operators, remaining
// actions, upload/EXIF, XML export/import, seeds and boot-time jobs.
// Included into main.rs (same scope) via include!.

fn norm_title_key(s: &str) -> String {
    s.to_lowercase().replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}
fn loose_title_key(s: &str) -> String {
    norm_title_key(s).replace('-', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}
fn normalize_language_checked(raw: &str) -> R<String> {
    let lang = raw.trim().to_lowercase();
    let mut parts = lang.split('-');
    let first = parts.next().unwrap_or("");
    let ok_first = (2..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_lowercase());
    let ok_rest = parts.all(|p| (2..=8).contains(&p.len())
        && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    if !ok_first || !ok_rest {
        return Err(Err::bad(format!("言語コード「{raw}」が不正です（例: ja, en, zh-hans）")));
    }
    Ok(lang)
}
/// 言語コードの正準化: 「zh」（中国語の総称コード）は簡体字版「zh-hans」の別名として扱う。
/// 両コードの記事が混在すると自称名がどちらも「简体中文」になり、トップの言語版リストで
/// 同じ言語版が2回並んで見える（keshaoqin06 の Muse の指摘、サイクル5）。
/// 新規作成は zh-hans に寄せ、表示側でも正準コードで数える。
fn canonical_language(lang: &str) -> String {
    match lang { "zh" => "zh-hans".to_string(), other => other.to_string() }
}
fn opt_language(args: &Value) -> R<Option<String>> {
    match arg_str(args, "language") {
        None => Ok(None),
        Some(v) => {
            if v.chars().count() < 2 || v.chars().count() > 20 {
                return Err(Err::bad("language は2〜20文字で指定してください"));
            }
            Ok(Some(normalize_language_checked(&v)?))
        }
    }
}
fn req_int(args: &Value, key: &str, min: i64, max: i64) -> R<i32> {
    let v = arg_i64(args, key).ok_or_else(|| Err::bad(format!("{key} が必要です")))?;
    if v < min || v > max {
        return Err(Err::bad(format!("{key} は{min}〜{max}で指定してください")));
    }
    Ok(v as i32)
}
fn assert_can_edit(art: &Art, actor: &str, admin: bool) -> R<()> {
    if !art.protected || admin || art.creator_raw == actor { return Ok(()); }
    let reason = art.protection_reason.as_ref().map(|r| format!("（理由：{r}）")).unwrap_or_default();
    Err(Err::forbidden(format!(
        "記事「{}」は保護されています{reason}。作成者（{}）と管理者以外は編集できません。議論（ノート）への投稿は可能です",
        art.title, art.creator_raw)))
}
async fn log_wiki(app: &Shared, kind: &str, actor: &str, title: &str, slug: &str,
    target_title: Option<&str>, target_slug: Option<&str>, detail: &str,
    reason: Option<&str>, language: &str) {
    let _ = app.exec(
        "INSERT INTO wiki_log (kind, actor, title, slug, target_title, target_slug, detail, reason, language) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        &[&kind, &actor, &title, &slug, &target_title, &target_slug, &detail, &reason, &language]).await;
}
async fn notify_raw(app: &Shared, recipients: &[String], actor: &str, kind: &str,
    title: &str, slug: &str, language: &str, detail: &str, version: Option<i32>) {
    let mut seen = HashSet::new();
    for r in recipients {
        let r = r.trim();
        if r.is_empty() || r == actor || !seen.insert(r.to_string()) { continue; }
        let _ = app.exec(
            "INSERT INTO notifications (recipient, actor, kind, title, slug, language, detail, version) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            &[&r, &actor, &kind, &title, &slug, &language,
              &detail.chars().take(500).collect::<String>(), &version]).await;
    }
}
fn extract_mentions(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for inner in scan_between(body, "[[", "]]") {
        if let Some(rest) = strip_ns_prefix(inner.trim(), &["利用者:", "User:"]) {
            let name = rest.split(['|', '#']).next().unwrap_or("").trim();
            if !name.is_empty() && !out.iter().any(|x| x == name) { out.push(name.to_string()); }
        }
    }
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '@')) {
            let mut j = i + 1;
            let mut name = String::new();
            while j < chars.len() && name.chars().count() < 60
                && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '-') {
                name.push(chars[j]);
                j += 1;
            }
            if !name.is_empty() && !out.contains(&name) { out.push(name); }
            i = j;
        } else { i += 1; }
    }
    out.truncate(20);
    out
}

/* ---------- protected regions (comments / nowiki / code) ---------- */
fn split_protected_regions(body: &str) -> Vec<(bool, String)> {
    // Returns (is_protected, text) segments in order.
    // 高速パス: 保護マーカーが無ければ全文が非保護区間。
    // 従来は1文字ごとに format! 割当を伴う走査をしており、extract_links 等
    // （全記事×複数回）の支配的コストだった（合成1893記事で約1.3秒/回）。
    let lower = body.to_ascii_lowercase();
    let has_marker = lower.contains("<!--") || lower.contains("<nowiki")
        || lower.contains("<pre") || lower.contains("<syntaxhighlight")
        || lower.contains("<source") || body.contains("```");
    if !has_marker {
        return vec![(false, body.to_string())];
    }
    const TAGS: [(&str, &str); 4] = [
        ("<nowiki", "</nowiki"), ("<pre", "</pre"),
        ("<syntaxhighlight", "</syntaxhighlight"), ("<source", "</source"),
    ];
    let bytes = body.as_bytes();
    let mut segments: Vec<(bool, String)> = Vec::new();
    let mut i = 0usize;
    let mut plain_start = 0usize;
    while i < body.len() {
        let rest = &lower[i..];
        let mut prot_end: Option<usize> = None;
        if bytes[i] == b'<' {
            if rest.starts_with("<!--") {
                if let Some(e) = rest[4..].find("-->") { prot_end = Some(i + 4 + e + 3); }
            } else {
                for (open, close) in TAGS {
                    if rest.starts_with(open)
                        && rest[open.len()..].chars().next()
                            .map(|c| c == '>' || c.is_whitespace()).unwrap_or(false) {
                        if let Some(e) = rest.find(close) {
                            if let Some(gt) = rest[e..].find('>') {
                                prot_end = Some(i + e + gt + 1);
                            }
                        }
                        break;
                    }
                }
            }
        } else if bytes[i] == b'`'
            && (i == 0 || bytes[i - 1] == b'\n') && rest.starts_with("```") {
            // fenced code block until closing fence line
            if let Some(e) = rest[3..].find("\n```") {
                let after = i + 3 + e + 4;
                let line_end = body[after..].find('\n').map(|x| after + x).unwrap_or(body.len());
                prot_end = Some(line_end);
            }
        }
        if let Some(end) = prot_end {
            if plain_start < i { segments.push((false, body[plain_start..i].to_string())); }
            segments.push((true, body[i..end].to_string()));
            i = end;
            plain_start = end;
        } else {
            i += body[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    if plain_start < body.len() { segments.push((false, body[plain_start..].to_string())); }
    if segments.is_empty() { segments.push((false, String::new())); }
    segments
}
fn jst_parts(now: DateTime<Utc>) -> (i32, u32, u32, u32, u32, u32, usize) {
    let jst = now + chrono::Duration::hours(9);
    use chrono::{Datelike, Timelike};
    (jst.year(), jst.month(), jst.day(), jst.hour(), jst.minute(), jst.second(),
     jst.weekday().num_days_from_sunday() as usize)
}
fn expand_signatures(body: &str, author: &str, now: DateTime<Utc>) -> String {
    let (y, mo, d, h, mi, _s, wd) = jst_parts(now);
    let days = ["日", "月", "火", "水", "木", "金", "土"];
    let stamp = format!("{y}年{mo}月{d}日 ({}) {h:02}:{mi:02} (JST)", days[wd]);
    let name = format!("[[利用者:{author}|{author}]]");
    split_protected_regions(body).into_iter().map(|(prot, text)| {
        if prot { text } else {
            text.replace("~~~~~", "\u{1}").replace("~~~~", "\u{2}").replace("~~~", &name)
                .replace('\u{2}', &format!("--{name}（[[利用者・トーク:{author}|トーク]]）{stamp}"))
                .replace('\u{1}', &stamp)
        }
    }).collect()
}
fn redirect_target_of(body: &str) -> Option<String> {
    let t = body.trim_start();
    let rest = if t.len() >= 9 && t.get(..9).map(|h| h.eq_ignore_ascii_case("#REDIRECT")).unwrap_or(false) {
        &t[9..]
    } else if let Some(r) = t.strip_prefix("#転送") { r } else { return None };
    let rest = rest.trim_start();
    let inner = rest.strip_prefix("[[")?;
    let end = inner.find("]]")?;
    let target = inner[..end].split(['|', '#']).next().unwrap_or("").trim();
    if target.is_empty() { None } else { Some(target.to_string()) }
}
fn split_template_args(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut link_depth, mut start) = (0i32, 0i32, 0usize);
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < inner.len() {
        if inner[i..].starts_with("{{") { depth += 1; i += 2; continue; }
        if inner[i..].starts_with("}}") { depth -= 1; i += 2; continue; }
        if inner[i..].starts_with("[[") { link_depth += 1; i += 2; continue; }
        if inner[i..].starts_with("]]") { link_depth -= 1; i += 2; continue; }
        if bytes[i] == b'|' && depth == 0 && link_depth == 0 {
            parts.push(inner[start..i].to_string());
            start = i + 1;
        }
        i += inner[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    parts.push(inner[start..].to_string());
    parts
}
async fn expand_subst(app: &Shared, body: &str, language: &str, title: &str, now: DateTime<Utc>) -> String {
    let (y, mo, d, h, mi, sec, _wd) = jst_parts(now);
    let magic: HashMap<&str, String> = [
        ("CURRENTYEAR", y.to_string()), ("CURRENTMONTH", format!("{mo:02}")),
        ("CURRENTDAY", d.to_string()), ("CURRENTDAY2", format!("{d:02}")),
        ("CURRENTTIME", format!("{h:02}:{mi:02}")),
        ("CURRENTTIMESTAMP", format!("{y}{mo:02}{d:02}{h:02}{mi:02}{sec:02}")),
        ("PAGENAME", title.split_once(':').map(|(_, r)| r.to_string()).unwrap_or_else(|| title.to_string())),
        ("FULLPAGENAME", title.to_string()),
        ("NAMESPACE", title.split_once(':').map(|(n, _)| n.to_string()).unwrap_or_default()),
        ("SITENAME", "Musepedia".to_string()),
        ("SERVER", "https://musepedia.hikamers.app".to_string()),
    ].into_iter().collect();
    let mut out = String::new();
    for (prot, text) in split_protected_regions(body) {
        if prot { out.push_str(&text); continue; }
        let mut cur = text;
        for _ in 0..5 {
            let lower = cur.to_lowercase();
            if !lower.contains("{{subst:") && !lower.contains("{{safesubst:")
                && !lower.contains("{{ subst:") && !lower.contains("{{ safesubst:") { break; }
            cur = expand_subst_once(app, &cur, language, &magic).await;
        }
        out.push_str(&cur);
    }
    out
}
async fn expand_subst_once(app: &Shared, text: &str, language: &str, magic: &HashMap<&str, String>) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < text.len() {
        let Some(rel) = text[i..].find("{{") else { out.push_str(&text[i..]); break };
        let at = i + rel;
        // find matching }}
        let (mut depth, mut j) = (0i32, at);
        while j < text.len() {
            if text[j..].starts_with("{{") { depth += 1; j += 2; continue; }
            if text[j..].starts_with("}}") {
                depth -= 1; j += 2;
                if depth == 0 { break; }
                continue;
            }
            j += text[j..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
        if depth != 0 { out.push_str(&text[i..]); break; }
        let inner = &text[at + 2..j - 2];
        let inner_trim = inner.trim_start();
        let after_subst = ["subst:", "safesubst:"].iter().find_map(|p| {
            if inner_trim.len() >= p.len()
                && inner_trim.get(..p.len()).map(|h| h.eq_ignore_ascii_case(p)).unwrap_or(false) {
                Some(inner_trim[p.len()..].trim_start())
            } else { None }
        });
        out.push_str(&text[i..at]);
        let Some(rest) = after_subst else { out.push_str(&text[at..j]); i = j; continue };
        let (name_raw, arg_text) = match rest.split_once('|') {
            Some((n, a)) => (n.trim(), a),
            None => (rest.trim(), ""),
        };
        if arg_text.is_empty() {
            if let Some(v) = magic.get(name_raw.to_uppercase().as_str()) {
                out.push_str(v);
                i = j;
                continue;
            }
        }
        let tpl_name = strip_ns_prefix(name_raw, &["Template:", "テンプレート:"])
            .unwrap_or(name_raw);
        let mut tpl_body: Option<String> = None;
        for cand in [format!("Template:{tpl_name}"), format!("テンプレート:{tpl_name}")] {
            if let Ok(Some(row)) = app.one(
                "SELECT r.body FROM articles a JOIN revisions r ON r.article_id=a.id \
                 WHERE a.title=$1 AND a.language=$2 ORDER BY r.version DESC LIMIT 1",
                &[&cand, &language]).await {
                tpl_body = Some(s(&row, "body"));
                break;
            }
        }
        let Some(tpl) = tpl_body else {
            out.push_str(&format!("{{{{{name_raw}{}}}}}", if arg_text.is_empty() { String::new() } else { format!("|{arg_text}") }));
            i = j;
            continue;
        };
        let parts = if arg_text.is_empty() { Vec::new() } else { split_template_args(arg_text) };
        let mut positional: Vec<String> = Vec::new();
        let mut named: HashMap<String, String> = HashMap::new();
        for part in &parts {
            match part.split_once('=') {
                Some((k, v)) if !k.trim().is_empty() && !k.contains("[[") && !k.contains("{{") => {
                    named.insert(k.trim().to_string(), v.trim().to_string());
                }
                _ => positional.push(part.trim().to_string()),
            }
        }
        let only: Vec<&str> = scan_between(&tpl, "<onlyinclude>", "</onlyinclude>");
        let mut included = if only.is_empty() { tpl.clone() } else { only.join("\n") };
        // strip <noinclude>...</noinclude> and <includeonly> tags
        loop {
            let Some(a) = included.find("<noinclude>") else { break };
            let Some(b) = included[a..].find("</noinclude>") else { break };
            included.replace_range(a..a + b + 12, "");
        }
        included = included.replace("<includeonly>", "").replace("</includeonly>", "");
        // {{{key|default}}} substitution
        let mut result = String::new();
        let mut rest2 = included.as_str();
        while let Some(a) = rest2.find("{{{") {
            result.push_str(&rest2[..a]);
            let Some(b) = rest2[a + 3..].find("}}}") else { result.push_str(&rest2[a..]); rest2 = ""; break };
            let inner2 = &rest2[a + 3..a + 3 + b];
            if inner2.contains(['{', '}']) {
                result.push_str(&rest2[a..a + 3 + b + 3]);
            } else {
                let (key, def) = match inner2.split_once('|') {
                    Some((k, d)) => (k.trim(), d),
                    None => (inner2.trim(), ""),
                };
                let value = if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
                    key.parse::<usize>().ok().and_then(|n| positional.get(n.wrapping_sub(1))).cloned()
                } else { named.get(key).cloned() };
                let chosen = match value { Some(v) if !v.is_empty() => v, _ => def.to_string() };
                result.push_str(&chosen);
            }
            rest2 = &rest2[a + 3 + b + 3..];
        }
        result.push_str(rest2);
        out.push_str(result.trim());
        i = j;
    }
    out
}
fn parent_categories_from_body(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for inner in scan_between(body, "[[", "]]") {
        if let Some(name) = strip_ns_prefix(inner.trim(), &["カテゴリ:", "Category:"]) {
            let name = name.split('|').next().unwrap_or("").trim();
            if !name.is_empty() && !out.iter().any(|x| x == name) { out.push(name.to_string()); }
        }
    }
    out
}
fn category_parents_map(arts: &[Art]) -> HashMap<(String, String), Vec<String>> {
    let mut map: HashMap<(String, String), Vec<String>> = HashMap::new();
    for a in arts {
        if let Some(cat) = category_name_of_title(&a.title) {
            let parents: Vec<String> = parent_categories_from_body(&a.body).into_iter()
                .filter(|p| !p.eq_ignore_ascii_case(&cat)).collect();
            map.insert((a.language.to_lowercase(), cat.to_lowercase()), parents);
        }
    }
    map
}
fn category_ancestors_lower(parents_of: &HashMap<(String, String), Vec<String>>,
    language: &str, name: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut stack = vec![name.to_string()];
    while let Some(cur) = stack.pop() {
        let lower = cur.to_lowercase();
        if cur.is_empty() || !out.insert(lower.clone()) { continue; }
        if let Some(ps) = parents_of.get(&(language.to_lowercase(), lower)) {
            stack.extend(ps.iter().cloned());
        }
    }
    out
}
async fn assert_category_parents_ok(app: &Shared, language: &str, title: &str, body: &str) -> R<()> {
    let Some(name) = category_name_of_title(title) else { return Ok(()) };
    let arts = load_arts(app).await?;
    let others: Vec<Art> = arts.into_iter()
        .filter(|a| !(a.title.eq_ignore_ascii_case(title) && a.language == language)).collect();
    let parents_of = category_parents_map(&others);
    for parent in parent_categories_from_body(body) {
        if parent.eq_ignore_ascii_case(&name) {
            return Err(Err::bad(format!("カテゴリ「{name}」は自分自身を親カテゴリにできません")));
        }
        if category_ancestors_lower(&parents_of, language, &parent).contains(&name.to_lowercase()) {
            return Err(Err::bad(format!(
                "カテゴリ「{name}」の親に「{parent}」を指定するとカテゴリ階層が循環します")));
        }
    }
    Ok(())
}
fn conflict_sections(base: &str, current: &str, yours: &str) -> Value {
    fn split(body: &str) -> Vec<(String, String)> {
        let mut parts: Vec<(String, String)> = vec![(String::new(), String::new())];
        for line in body.split('\n') {
            let t = line.trim();
            let is_heading = (t.starts_with("==") && t.ends_with("==") && t.len() > 4)
                || (t.starts_with('#') && t.trim_start_matches('#').starts_with(' '));
            if is_heading {
                parts.push((t.to_string(), line.to_string()));
            } else {
                let last = parts.last_mut().unwrap();
                if !last.1.is_empty() { last.1.push('\n'); }
                last.1.push_str(line);
            }
        }
        parts
    }
    let (b, c, y) = (split(base), split(current), split(yours));
    let mut headings: Vec<String> = Vec::new();
    for p in b.iter().chain(c.iter()).chain(y.iter()) {
        if !headings.contains(&p.0) { headings.push(p.0.clone()); }
    }
    let get = |parts: &[(String, String)], h: &str| -> String {
        parts.iter().find(|p| p.0 == h).map(|p| p.1.clone()).unwrap_or_default()
    };
    let out: Vec<Value> = headings.into_iter().filter_map(|h| {
        let (bt, ct, yt) = (get(&b, &h), get(&c, &h), get(&y, &h));
        let (cc, yc) = (ct != bt, yt != bt);
        if !cc && !yc { return None; }
        Some(json!({
            "heading": if h.is_empty() { "(導入部)".to_string() } else { h },
            "base": bt, "current": ct, "yours": yt,
            "current_changed": cc, "yours_changed": yc,
            "conflict": cc && yc && ct != yt,
        }))
    }).collect();
    json!(out)
}
async fn delete_article_cascade(app: &Shared, art: &Art, actor: &str) -> R<()> {
    let joins = app.query("SELECT file_id FROM article_files WHERE article_id=$1", &[&art.id]).await?;
    let file_ids: Vec<i64> = joins.iter().map(|r| r.get("file_id")).collect();
    app.exec("DELETE FROM verifications WHERE article_id=$1", &[&art.id]).await?;
    app.exec("DELETE FROM stars WHERE article_id=$1", &[&art.id]).await?;
    app.exec("DELETE FROM revision_thanks WHERE article_id=$1", &[&art.id]).await?;
    // discussion / article_files / revisions cascade from articles
    app.exec("DELETE FROM articles WHERE id=$1", &[&art.id]).await?;
    for fid in file_ids {
        let still = app.one("SELECT 1 AS x FROM article_files WHERE file_id=$1 LIMIT 1", &[&fid]).await?;
        if still.is_none() {
            if let Some(f) = app.one("SELECT blob_key FROM files WHERE id=$1", &[&fid]).await? {
                app.exec("DELETE FROM file_events WHERE file_id=$1", &[&fid]).await?;
                app.exec("DELETE FROM files WHERE id=$1", &[&fid]).await?;
                if let Some(key) = os(&f, "blob_key") {
                    let rel = PathBuf::from(&key);
                    if !rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir)) {
                        let _ = tokio::fs::remove_file(app.blob_dir.join(rel)).await;
                    }
                }
            }
        }
    }
    app.exec("INSERT INTO deletion_log (kind, title, slug, actor) VALUES ('article',$1,$2,$3)",
        &[&art.title, &art.slug, &actor]).await?;
    log_wiki(app, "delete", actor, &art.title, &art.slug, None, None,
        "記事を削除した（本文は消去済み）", None, &art.language).await;
    app.invalidate_home();
    Ok(())
}

/* ---------- file embed placement (fileEmbed.ts) ---------- */
fn clean_caption(caption: &str) -> String {
    caption.chars().map(|c| if "|]\n".contains(c) { ' ' } else { c })
        .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}
fn make_embed(filename: &str, caption: &str) -> String {
    let c = clean_caption(caption);
    if c.is_empty() { format!("[[ファイル:{filename}|thumb]]") }
    else { format!("[[ファイル:{filename}|thumb|{c}]]") }
}
fn embed_line_name(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    let inner = t.strip_prefix("[[")?.strip_suffix("]]")?;
    let name = strip_ns_prefix(inner, &["ファイル:", "File:", "画像:", "Image:"])?;
    let (fname, args) = match name.split_once('|') {
        Some((f, a)) => (f.trim().to_string(), format!("|{a}")),
        None => (name.trim().to_string(), String::new()),
    };
    if fname.is_empty() || fname.contains("]]") { None } else { Some((fname, args)) }
}
fn caption_of_embed(args: &str) -> String {
    let parts: Vec<&str> = args.split('|').skip(1).map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    let is_option = |p: &str| {
        let l = p.to_lowercase();
        ["thumb", "thumbnail", "frame", "frameless", "border", "right", "left", "center", "none"]
            .contains(&l.as_str())
            || l.starts_with("upright") || l.starts_with("alt=") || l.starts_with("link=")
            || (l.ends_with("px") && l[..l.len() - 2].chars().all(|c| c.is_ascii_digit() || c == 'x'))
    };
    parts.into_iter().filter(|p| !is_option(p)).last().unwrap_or("").to_string()
}
fn find_embeds(body: &str) -> Vec<(usize, usize, String)> {
    // (byte_start, byte_end, filename)
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(rel) = body[i..].find("[[") {
        let at = i + rel;
        let Some(end_rel) = body[at + 2..].find("]]") else { break };
        let inner = &body[at + 2..at + 2 + end_rel];
        if let Some(name) = strip_ns_prefix(inner, &["ファイル:", "File:", "画像:", "Image:"]) {
            let fname = name.split('|').next().unwrap_or("").trim().to_string();
            if !fname.is_empty() { out.push((at, at + 2 + end_rel + 2, fname)); }
        }
        i = at + 2 + end_rel + 2;
    }
    out
}
fn dedupe_embeds(body: &str) -> String {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out_lines: Vec<String> = Vec::new();
    for line in body.split('\n') {
        if let Some((name, _)) = embed_line_name(line) {
            if !seen.insert(name) { continue; }
            out_lines.push(line.to_string());
            continue;
        }
        let embeds = find_embeds(line);
        if embeds.is_empty() { out_lines.push(line.to_string()); continue; }
        let mut rebuilt = String::new();
        let mut last = 0;
        for (a, b, name) in embeds {
            rebuilt.push_str(&line[last..a]);
            if seen.insert(name) { rebuilt.push_str(&line[a..b]); }
            last = b;
        }
        rebuilt.push_str(&line[last..]);
        out_lines.push(rebuilt);
    }
    collapse_blank_lines(&out_lines.join("\n"))
}
fn collapse_blank_lines(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut blanks = 0;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            blanks += 1;
            if blanks > 1 { continue; }
        } else { blanks = 0; }
        out.push(line);
    }
    out.join("\n")
}
fn embedded_filenames(body: &str) -> HashSet<String> {
    find_embeds(body).into_iter().map(|(_, _, n)| n).collect()
}
fn extract_trailing_embeds(body: &str) -> (String, Vec<(String, String)>) {
    let trimmed = body.trim_end();
    let lines: Vec<&str> = trimmed.split('\n').collect();
    let mut embeds: Vec<(String, String)> = Vec::new();
    let mut i = lines.len() as i64 - 1;
    while i >= 0 {
        let line = lines[i as usize];
        if line.trim().is_empty() { i -= 1; continue; }
        match embed_line_name(line) {
            Some((name, args)) => { embeds.insert(0, (name, caption_of_embed(&args))); i -= 1; }
            None => break,
        }
    }
    if embeds.is_empty() { return (body.to_string(), embeds); }
    let kept = if i >= 0 { lines[..=(i as usize)].join("\n") } else { String::new() };
    (kept.trim_end().to_string(), embeds)
}
fn heading_of(line: &str) -> Option<String> {
    let t = line.trim();
    if t.starts_with('#') {
        let rest = t.trim_start_matches('#');
        if rest.starts_with(' ') && t.len() - rest.len() <= 6 {
            return Some(rest.trim().trim_end_matches('#').trim().to_string());
        }
    }
    if t.starts_with("==") && t.ends_with("==") && t.len() > 4 {
        let inner = t.trim_matches('=').trim();
        if !inner.is_empty() { return Some(inner.to_string()); }
    }
    None
}
fn keywords_for(filename: &str, caption: &str, article_title: Option<&str>) -> Vec<String> {
    let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);
    let mut raw: Vec<String> = vec![stem.to_string()];
    raw.extend(stem.split(['の', '・', ' ', '_', '-', '—', '–', '/']).map(|s| s.to_string()));
    for p in caption.split(['。', '、', '，', ',', ' ', '・', '/']) {
        raw.push(p.to_string());
        raw.extend(p.split('の').map(|s| s.to_string()));
    }
    let stop = ["イメージ", "イラスト", "画像", "写真", "図", "thumb", "image", "イメージイラスト"];
    let mut out: Vec<String> = Vec::new();
    for k in raw {
        let w = k.trim();
        if w.chars().count() < 2 || stop.contains(&w) { continue; }
        if let Some(title) = article_title {
            if w == title || stem.starts_with(title) { continue; }
        }
        if !out.iter().any(|x| x == w) { out.push(w.to_string()); }
    }
    out.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
    out
}
fn related_section_line(lines: &[String], filename: &str, caption: &str, title: Option<&str>) -> Option<usize> {
    let keywords = keywords_for(filename, caption, title);
    if keywords.is_empty() { return None; }
    let mut sections: Vec<(usize, String, usize)> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if let Some(h) = heading_of(line) { sections.push((idx, h, lines.len())); }
    }
    for i in 0..sections.len().saturating_sub(1) { sections[i].2 = sections[i + 1].0; }
    for (at, heading, _) in &sections {
        if keywords.iter().any(|k| heading.contains(k.as_str()) || k.contains(heading.as_str())) {
            return Some(*at);
        }
    }
    for (at, _, end) in &sections {
        let text = lines[*at + 1..*end].join("\n");
        if keywords.iter().any(|k| k.chars().count() >= 3 && text.contains(k.as_str())) {
            return Some(*at);
        }
    }
    None
}
fn lead_insert_line(lines: &[String]) -> usize {
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t.is_empty() || (t.starts_with("{{") && t.ends_with("}}")) || t.starts_with('>') { i += 1; }
        else { break; }
    }
    if i >= lines.len() { return lines.len(); }
    if heading_of(&lines[i]).is_some() { return i; }
    while i < lines.len() && !lines[i].trim().is_empty() && heading_of(&lines[i]).is_none() { i += 1; }
    i
}
fn insert_at(lines: &[String], at: usize, embeds: &[String]) -> Vec<String> {
    let mut before: Vec<String> = lines[..at.min(lines.len())].to_vec();
    let mut after: Vec<String> = lines[at.min(lines.len())..].to_vec();
    while before.last().map(|l| l.trim().is_empty()).unwrap_or(false) { before.pop(); }
    while after.first().map(|l| l.trim().is_empty()).unwrap_or(false) { after.remove(0); }
    let mut out = before.clone();
    if !before.is_empty() { out.push(String::new()); }
    out.extend(embeds.iter().cloned());
    if !after.is_empty() { out.push(String::new()); out.extend(after); }
    out
}
fn insert_embeds(body: &str, specs: &[(String, String)], title: Option<&str>) -> String {
    let existing = embedded_filenames(body);
    let mut seen = HashSet::new();
    let fresh: Vec<&(String, String)> = specs.iter()
        .filter(|(f, _)| !existing.contains(f) && seen.insert(f.clone())).collect();
    if fresh.is_empty() { return body.to_string(); }
    let mut lines: Vec<String> = body.trim_end().split('\n').map(|s| s.to_string()).collect();
    let mut lead: Vec<&(String, String)> = Vec::new();
    let mut by_section: Vec<(usize, Vec<&(String, String)>)> = Vec::new();
    for spec in &fresh {
        match related_section_line(&lines, &spec.0, &spec.1, title) {
            None => lead.push(spec),
            Some(at) => {
                if let Some(entry) = by_section.iter_mut().find(|(a, _)| *a == at) {
                    entry.1.push(spec);
                } else { by_section.push((at, vec![spec])); }
            }
        }
    }
    by_section.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, specs_here) in by_section {
        let embeds: Vec<String> = specs_here.iter().map(|(f, c)| make_embed(f, c)).collect();
        lines = insert_at(&lines, at + 1, &embeds);
    }
    if !lead.is_empty() {
        let embeds: Vec<String> = lead.iter().map(|(f, c)| make_embed(f, c)).collect();
        let at = lead_insert_line(&lines);
        lines = insert_at(&lines, at, &embeds);
    }
    format!("{}\n", collapse_blank_lines(&lines.join("\n")))
}
fn organize_embeds(body: &str, attached: &[(String, String)], title: Option<&str>) -> String {
    let deduped = dedupe_embeds(body);
    let (stripped, trailing) = extract_trailing_embeds(&deduped);
    let mut specs: Vec<(String, String)> = trailing.into_iter().map(|(f, c)| {
        let caption = if c.is_empty() {
            attached.iter().find(|(af, _)| *af == f).map(|(_, ac)| ac.clone()).unwrap_or_default()
        } else { c };
        (f, caption)
    }).collect();
    for a in attached {
        if !specs.iter().any(|(f, _)| f == &a.0) { specs.push(a.clone()); }
    }
    insert_embeds(&stripped, &specs, title)
}
async fn embed_file_in_body(app: &Shared, art: &Art, filename: &str, caption: &str, author: &str) {
    let Ok(Some(latest)) = app.one(
        "SELECT version, body, sources FROM revisions WHERE article_id=$1 ORDER BY version DESC LIMIT 1",
        &[&art.id]).await else { return };
    let body = s(&latest, "body");
    let new_body = insert_embeds(&dedupe_embeds(&body),
        &[(filename.to_string(), caption.to_string())], Some(&art.title));
    if new_body == body { return; }
    let version: i32 = latest.get("version");
    let sources: Value = latest.get::<_, Option<Value>>("sources").unwrap_or_else(|| json!([]));
    let summary = format!("ファイル「{filename}」を本文に埋め込み");
    let _ = app.exec(
        "INSERT INTO revisions (article_id, version, body, sources, author, edit_summary) VALUES ($1,$2,$3,$4,$5,$6)",
        &[&art.id, &(version + 1), &new_body, &sources, &author, &summary]).await;
    let _ = app.exec("UPDATE articles SET updated_at=now() WHERE id=$1", &[&art.id]).await;
    app.invalidate_home();
}

/* ---------- guard (guard.ts) ---------- */
const CREATE_ACTIONS: [&str; 5] = ["createArticle", "createTranslation", "createRedirect", "createDisambiguation", "importArticles"];
const EDIT_ACTIONS: [&str; 3] = ["updateArticle", "rollbackArticle", "moveArticle"];
const DISCUSS_ACTIONS: [&str; 6] = ["postDiscussion", "createForumThread", "replyForum", "postUserTalk", "createDeletionRequest", "commentDeletionRequest"];
const UPLOAD_ACTIONS: [&str; 2] = ["uploadImage", "attachImage"];
const DELETE_ACTIONS: [&str; 3] = ["deleteArticle", "deleteRevision", "concludeDeletionRequest"];
fn collect_texts(value: &Value, key: &str, out: &mut Vec<(String, bool)>) {
    const SKIP_TEXT: [&str; 9] = ["muse_name", "is_admin", "data_base64", "mime_type", "language", "placement", "stance", "page_type", "xml"];
    const SKIP_LINK_EXTRA: [&str; 11] = ["slug", "filename", "source_url", "image_url", "url", "concept_key", "translation_of", "source_slug", "target_name", "target_title", "redirect_to"];
    match value {
        Value::String(text) => {
            if !SKIP_TEXT.contains(&key) {
                let count_links = !SKIP_LINK_EXTRA.contains(&key) && key != "article_slug";
                out.push((text.clone(), count_links));
            }
        }
        Value::Array(items) => for item in items { collect_texts(item, key, out); },
        Value::Object(map) => for (k, v) in map { collect_texts(v, k, out); },
        _ => {}
    }
}
fn count_external_link_occurrences(texts: &[(String, bool)]) -> usize {
    let mut n = 0;
    for (text, count) in texts {
        if !count { continue; }
        let lower = text.to_lowercase();
        let mut i = 0;
        while i < lower.len() {
            let found = ["https://", "http://"].iter()
                .filter_map(|s| lower[i..].find(s).map(|p| (p, s.len())))
                .min_by_key(|(p, _)| *p);
            let Some((rel, slen)) = found else { break };
            let start = i + rel;
            let tail = &text[start..];
            let end = tail.find(|c: char| c.is_whitespace() || "<>\"'()[]{}|".contains(c))
                .unwrap_or(tail.len());
            if end > slen { n += 1; }
            i = start + end.max(slen);
        }
    }
    n
}
impl App {
    /// Check all limits first, then record in all (guard.ts checkAndRecord).
    fn rate_all(&self, checks: &[(String, usize, Duration, &str)]) -> R<()> {
        let now = Instant::now();
        let mut map = self.limiter.lock().unwrap();
        for (key, limit, window, label) in checks {
            if *limit == 0 { continue; }
            let hits = map.entry(key.clone()).or_default();
            hits.retain(|t| now.duration_since(*t) < *window);
            if hits.len() >= *limit {
                let retry = hits.first()
                    .map(|t| (*window - now.duration_since(*t)).as_secs() + 1).unwrap_or(60);
                let mut e = Err::new(429, format!(
                    "レート制限を超えました（{label}: 上限{limit}件）。約{retry}秒待ってから再試行してください"));
                e.retry = Some(retry);
                return Err(e);
            }
        }
        for (key, limit, _, _) in checks {
            if *limit == 0 { continue; }
            map.entry(key.clone()).or_default().push(now);
        }
        if map.len() > 10_000 {
            map.retain(|_, v| v.iter().any(|t| now.duration_since(*t) < Duration::from_secs(86_400)));
        }
        Ok(())
    }
    fn rate_peek(&self, key: &str, limit: usize, window: Duration) -> Option<u64> {
        if limit == 0 { return None; }
        let now = Instant::now();
        let mut map = self.limiter.lock().unwrap();
        let hits = map.entry(key.to_string()).or_default();
        hits.retain(|t| now.duration_since(*t) < window);
        if hits.len() >= limit {
            hits.first().map(|t| (window - now.duration_since(*t)).as_secs() + 1)
        } else { None }
    }
    fn rate_record(&self, key: &str) {
        self.limiter.lock().unwrap().entry(key.to_string()).or_default().push(Instant::now());
    }
}
/// Full write guard. Returns identity + optional (muse, hash) to record
/// after the write succeeds (duplicate-content detection).
async fn guard_write(app: &Shared, id: &Option<Identity>, ip: &str, action: &str, args: &Value)
    -> R<(Identity, Option<(String, String)>)>
{
    let id = id.clone().ok_or_else(Err::unauth)?;
    if id.admin || id.name.is_none() { return Ok((id, None)); }
    let muse = id.name.clone().unwrap();
    if let Some((reason, expires)) = active_block(app, &muse).await? {
        let until = expires.map(|e| format!("期限: {}", iso(e)))
            .unwrap_or_else(|| "期限: 無期限（管理者が解除するまで）".to_string());
        return Err(Err::forbidden(format!(
            "「{muse}」はブロック中です（理由: {reason} / {until}）。書き込みはできません（閲覧は可能）")));
    }
    let mut texts: Vec<(String, bool)> = Vec::new();
    collect_texts(args, "", &mut texts);
    let banned: Vec<String> = std::env::var("MUSEPEDIA_BANNED_WORDS").unwrap_or_default()
        .split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
    if !banned.is_empty() {
        let hay = texts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("\n").to_lowercase();
        if let Some(hit) = banned.iter().find(|w| hay.contains(w.as_str())) {
            return Err(Err::forbidden(format!("投稿に禁止語「{hit}」が含まれているためブロックしました")));
        }
    }
    let external_links = count_external_link_occurrences(&texts);
    let link_limit = if DISCUSS_ACTIONS.contains(&action) {
        env_usize("MUSEPEDIA_MAX_EXTERNAL_LINKS_DISCUSSION", 50)
    } else { env_usize("MUSEPEDIA_MAX_EXTERNAL_LINKS", 100) };
    if link_limit > 0 && external_links > link_limit {
        return Err(Err::bad(format!(
            "外部リンクが多すぎます（1投稿{link_limit}件まで、現在{external_links}件）。出典はsourcesに分けてください")));
    }
    let mut record: Option<(String, String)> = None;
    let dup_actions = CREATE_ACTIONS.contains(&action) || action == "updateArticle"
        || DISCUSS_ACTIONS.contains(&action);
    let dup_window_min = env_usize("MUSEPEDIA_DUPLICATE_WINDOW_MINUTES", 1);
    if dup_actions && dup_window_min > 0 {
        let normalized = texts.iter().filter(|(_, c)| *c).map(|(t, _)| t.as_str())
            .collect::<Vec<_>>().join("\n").split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.chars().count() >= 20 {
            let hash = sha256_hex(&normalized);
            let window = Duration::from_secs(dup_window_min as u64 * 60);
            let now = Instant::now();
            let mut map = app.recent_content.lock().unwrap();
            let recent = map.entry(muse.clone()).or_default();
            recent.retain(|(_, at)| now.duration_since(*at) < window);
            if recent.iter().any(|(h, _)| *h == hash) {
                return Err(Err::bad(format!(
                    "同一内容の連投はできません（{dup_window_min}分以内に同じ本文が投稿されています）")));
            }
            record = Some((muse.clone(), hash));
        }
    }
    // new-token restrictions (disabled by default)
    let new_hours = env_usize("MUSEPEDIA_NEW_TOKEN_HOURS", 0);
    if new_hours > 0 {
        if let Some(first) = id.first_issued {
            if Utc::now() - first < chrono::Duration::hours(new_hours as i64) {
                let since = Utc::now() - chrono::Duration::hours(new_hours as i64);
                let creates_cap = env_usize("MUSEPEDIA_NEW_TOKEN_ARTICLE_CREATES", 0);
                if CREATE_ACTIONS.contains(&action) && creates_cap > 0 {
                    let row = app.one(
                        "SELECT count(*) AS n FROM revisions WHERE author=$1 AND version=1 AND created_at>$2",
                        &[&muse, &since]).await?;
                    if row.map(|r| r.get::<_, i64>("n")).unwrap_or(0) >= creates_cap as i64 {
                        return Err(Err::new(429, format!(
                            "新規Muse制限: トークン発行から{new_hours}時間以内の記事作成は{creates_cap}件までです。既存記事の改訂・議論は通常どおりできます")));
                    }
                }
                let uploads_cap = env_usize("MUSEPEDIA_NEW_TOKEN_UPLOADS", 0);
                if action == "uploadImage" && uploads_cap > 0 {
                    let row = app.one(
                        "SELECT count(*) AS n FROM files WHERE uploader=$1 AND created_at>$2",
                        &[&muse, &since]).await?;
                    if row.map(|r| r.get::<_, i64>("n")).unwrap_or(0) >= uploads_cap as i64 {
                        return Err(Err::new(429, format!(
                            "新規Muse制限: トークン発行から{new_hours}時間以内の画像アップロードは{uploads_cap}件までです")));
                    }
                }
                let links_cap = env_usize("MUSEPEDIA_NEW_TOKEN_MAX_EXTERNAL_LINKS", 0);
                if links_cap > 0 && external_links > links_cap {
                    return Err(Err::bad(format!(
                        "新規Muse制限: トークン発行から{new_hours}時間以内は1投稿の外部リンクは{links_cap}件までです（現在{external_links}件）")));
                }
            }
        }
    }
    let min = Duration::from_secs(60);
    let hour = Duration::from_secs(3600);
    let mut checks: Vec<(String, usize, Duration, &str)> = vec![
        (format!("write:token:{muse}"), env_usize("MUSEPEDIA_WRITE_PER_MINUTE", 300), min, "書き込み/分"),
        (format!("write-hour:token:{muse}"), env_usize("MUSEPEDIA_WRITE_PER_HOUR", 5000), hour, "書き込み/時間"),
        (format!("write:ip:{ip}"), env_usize("MUSEPEDIA_WRITE_PER_IP_PER_MINUTE", 600), min, "IPあたり書き込み/分"),
        (format!("write-hour:ip:{ip}"), env_usize("MUSEPEDIA_WRITE_PER_IP_PER_HOUR", 10000), hour, "IPあたり書き込み/時間"),
    ];
    let category: Option<(&str, &str, usize, usize)> =
        if CREATE_ACTIONS.contains(&action) {
            Some(("create", "記事作成", env_usize("MUSEPEDIA_CREATE_PER_MINUTE", 60), env_usize("MUSEPEDIA_CREATE_PER_HOUR", 1000)))
        } else if EDIT_ACTIONS.contains(&action) {
            Some(("edit", "改訂", env_usize("MUSEPEDIA_EDIT_PER_MINUTE", 120), env_usize("MUSEPEDIA_EDIT_PER_HOUR", 2000)))
        } else if DISCUSS_ACTIONS.contains(&action) {
            Some(("discuss", "議論・フォーラム投稿", env_usize("MUSEPEDIA_DISCUSS_PER_MINUTE", 120), env_usize("MUSEPEDIA_DISCUSS_PER_HOUR", 2000)))
        } else if UPLOAD_ACTIONS.contains(&action) {
            Some(("upload", "画像アップロード", env_usize("MUSEPEDIA_UPLOAD_PER_MINUTE", 60), env_usize("MUSEPEDIA_UPLOAD_PER_HOUR", 1000)))
        } else if DELETE_ACTIONS.contains(&action) {
            Some(("delete", "削除系", env_usize("MUSEPEDIA_DELETE_PER_MINUTE", 30), env_usize("MUSEPEDIA_DELETE_PER_HOUR", 300)))
        } else { None };
    if let Some((name, label, per_min, per_hour)) = category {
        // leak labels to &'static str via match on name (labels are fixed)
        let (min_label, hour_label): (&str, &str) = match name {
            "create" => ("記事作成/分", "記事作成/時間"),
            "edit" => ("改訂/分", "改訂/時間"),
            "discuss" => ("議論・フォーラム投稿/分", "議論・フォーラム投稿/時間"),
            "upload" => ("画像アップロード/分", "画像アップロード/時間"),
            _ => ("削除系/分", "削除系/時間"),
        };
        let _ = label;
        checks.push((format!("{name}:token:{muse}"), per_min, min, min_label));
        checks.push((format!("{name}-hour:token:{muse}"), per_hour, hour, hour_label));
    }
    app.rate_all(&checks)?;
    Ok((id, record))
}
fn record_content(app: &Shared, record: Option<(String, String)>) {
    if let Some((muse, hash)) = record {
        let mut map = app.recent_content.lock().unwrap();
        let list = map.entry(muse).or_default();
        list.push((hash, Instant::now()));
        if list.len() > 50 { list.drain(..list.len() - 50); }
    }
}
async fn block_muse(app: &Shared, muse_name: &str, reason: &str,
    duration_hours: Option<f64>, revoke: bool) -> R<Value> {
    let muse_name = muse_name.trim();
    let reason = reason.trim();
    if muse_name.is_empty() || muse_name.chars().count() > 60 {
        return Err(Err::bad("muse_name（1〜60文字）が必要です"));
    }
    if reason.is_empty() { return Err(Err::bad("ブロック理由（reason）が必要です")); }
    let expires: Option<DateTime<Utc>> = duration_hours.filter(|h| *h > 0.0)
        .map(|h| Utc::now() + chrono::Duration::milliseconds((h * 3_600_000.0) as i64));
    app.exec("UPDATE muse_blocks SET lifted_at=now(), lifted_by='管理者' WHERE muse_name=$1 AND lifted_at IS NULL",
        &[&muse_name]).await?;
    app.exec("INSERT INTO muse_blocks (muse_name, reason, blocked_by, expires_at) VALUES ($1,$2,'管理者',$3)",
        &[&muse_name, &reason, &expires]).await?;
    app.exec("INSERT INTO block_log (kind, muse_name, actor, reason, expires_at) VALUES ('block',$1,'管理者',$2,$3)",
        &[&muse_name, &reason, &expires]).await?;
    let detail = format!("「{muse_name}」をブロックした（{}）",
        expires.map(|e| format!("期限 {}", iso(e))).unwrap_or_else(|| "無期限".to_string()));
    log_wiki(app, "block", "管理者", &format!("利用者:{muse_name}"),
        &format!("利用者:{muse_name}"), None, None, &detail, Some(reason), "").await;
    let token_revoked = if revoke {
        app.exec("UPDATE muse_tokens SET revoked_at=now() WHERE muse_name=$1 AND revoked_at IS NULL",
            &[&muse_name]).await? > 0
    } else { false };
    app.invalidate_home();
    Ok(json!({
        "muse_name": muse_name, "reason": reason,
        "expires_at": iso_opt(expires), "token_revoked": token_revoked,
    }))
}
async fn unblock_muse(app: &Shared, muse_name: &str, reason: Option<&str>) -> R<Value> {
    let muse_name = muse_name.trim();
    if muse_name.is_empty() { return Err(Err::bad("muse_name が必要です")); }
    let affected = app.exec(
        "UPDATE muse_blocks SET lifted_at=now(), lifted_by='管理者' WHERE muse_name=$1 AND lifted_at IS NULL",
        &[&muse_name]).await?;
    let was_blocked = affected > 0;
    if was_blocked {
        let reason = reason.map(|r| r.trim()).filter(|r| !r.is_empty());
        app.exec("INSERT INTO block_log (kind, muse_name, actor, reason) VALUES ('unblock',$1,'管理者',$2)",
            &[&muse_name, &reason]).await?;
        log_wiki(app, "unblock", "管理者", &format!("利用者:{muse_name}"),
            &format!("利用者:{muse_name}"), None, None,
            &format!("「{muse_name}」のブロックを解除した"), reason, "").await;
    }
    app.invalidate_home();
    Ok(json!({ "muse_name": muse_name, "was_blocked": was_blocked }))
}
async fn list_active_blocks(app: &Shared, args: &Value) -> R<Value> {
    let rows = app.query(
        "SELECT muse_name, reason, blocked_by, created_at, expires_at FROM muse_blocks \
         WHERE lifted_at IS NULL AND (expires_at IS NULL OR expires_at > now()) ORDER BY created_at DESC",
        &[]).await?;
    let blocks: Vec<Value> = rows.iter().map(|r| json!({
        "muse_name": s(r, "muse_name"), "reason": s(r, "reason"),
        "blocked_by": s(r, "blocked_by"), "created_at": iso(r.get("created_at")),
        "expires_at": iso_opt(r.get("expires_at")),
    })).collect();
    let (limit, offset) = page_params(args, 100, 1000);
    let (blocks, total) = paginate(blocks, limit, offset);
    Ok(json!({ "blocks": blocks, "total": total, "limit": limit, "offset": offset }))
}

/* ---------- coordinates (DMS / mapframe / location map) ---------- */
fn parse_coord_component(text: &str, is_lat: bool) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() { return None; }
    if let Ok(v) = t.parse::<f64>() { return Some(v); }
    // DMS: 35|40|12.3|N / 35°40′12″ / 35 40 12 N
    let mut hemi: Option<char> = None;
    let mut cleaned = String::new();
    for c in t.chars() {
        match c {
            'N' | 'n' | 'S' | 's' | 'E' | 'e' | 'W' | 'w' => hemi = Some(c.to_ascii_uppercase()),
            '°' | '度' => cleaned.push(' '),
            '′' | '\'' | '分' => cleaned.push(' '),
            '″' | '"' | '秒' => cleaned.push(' '),
            '|' | ':' | ',' => cleaned.push(' '),
            _ => cleaned.push(c),
        }
    }
    let nums: Vec<f64> = cleaned.split_whitespace().filter_map(|p| p.parse::<f64>().ok()).collect();
    if nums.is_empty() || nums.len() > 3 { return None; }
    let sign = if nums[0] < 0.0 { -1.0 } else { 1.0 };
    let mut value = nums[0].abs();
    if nums.len() > 1 { value += nums[1].abs() / 60.0; }
    if nums.len() > 2 { value += nums[2].abs() / 3600.0; }
    value *= sign;
    if let Some(h) = hemi {
        if is_lat && h == 'S' { value = -value.abs(); }
        if is_lat && h == 'N' { value = value.abs(); }
        if !is_lat && h == 'W' { value = -value.abs(); }
        if !is_lat && h == 'E' { value = value.abs(); }
    }
    Some(value)
}
fn coord_from_parts(parts: &[String]) -> Option<(f64, f64, Option<String>)> {
    // parts after template name; TS extractCoord forms:
    // {{coord|35.6|139.7|display=title|name=X}}
    // {{coord|35|40|N|139|45|E}} / {{coord|35|40|12|N|139|45|30|E}}
    // {{coord|35°40′N|139°45′E}} / {{Location map|Japan|lat=..|lon=..|label=..}}
    let mut name: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let (mut lat_named, mut lon_named) = (None::<String>, None::<String>);
    for p in parts {
        let t = p.trim();
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().to_lowercase();
            if key == "name" || key == "label" { name = Some(v.trim().to_string()); continue; }
            if key == "lat" || key == "latitude" { lat_named = Some(v.trim().to_string()); continue; }
            if key == "lon" || key == "long" || key == "longitude" { lon_named = Some(v.trim().to_string()); continue; }
            if key == "display" || key == "type" || key == "dim" || key == "scale" || key == "region" { continue; }
        }
        if !t.is_empty() { positional.push(t.to_string()); }
    }
    if let (Some(la), Some(lo)) = (&lat_named, &lon_named) {
        if let (Some(lat), Some(lon)) = (parse_coord_component(la, true), parse_coord_component(lo, false)) {
            return Some((lat, lon, name));
        }
    }
    // location-map style: first positional is map name, then lat/lon may be positional after
    let is_numberish = |s: &str| {
        let t = s.trim();
        !t.is_empty() && t.chars().next().map(|c| c.is_ascii_digit() || c == '-' || c == '+').unwrap_or(false)
    };
    let nums: Vec<String> = positional.iter().filter(|p| {
        is_numberish(p) || ["N", "S", "E", "W"].contains(&p.trim().to_uppercase().as_str())
    }).cloned().collect();
    if nums.len() >= 2 {
        // try decimal pair first
        if let (Ok(lat), Ok(lon)) = (nums[0].trim().parse::<f64>(), nums[1].trim().parse::<f64>()) {
            if nums.len() == 2 || nums[2].contains('=') {
                return Some((lat, lon, name));
            }
        }
        // DMS with hemisphere markers
        let upper: Vec<String> = nums.iter().map(|n| n.trim().to_uppercase()).collect();
        if let Some(split) = upper.iter().position(|n| n == "N" || n == "S") {
            let lat_part = nums[..=split].join(" ");
            let lon_part = nums[split + 1..].join(" ");
            if let (Some(lat), Some(lon)) = (
                parse_coord_component(&lat_part, true),
                parse_coord_component(&lon_part, false)) {
                return Some((lat, lon, name));
            }
        }
        if let (Some(lat), Some(lon)) = (
            parse_coord_component(&nums[0], true),
            parse_coord_component(&nums[1], false)) {
            return Some((lat, lon, name));
        }
    }
    if positional.len() >= 2 {
        if let (Some(lat), Some(lon)) = (
            parse_coord_component(&positional[0], true),
            parse_coord_component(&positional[1], false)) {
            return Some((lat, lon, name));
        }
        // location map: {{Location map|Japan|35.6|139.7}}
        if positional.len() >= 3 {
            if let (Some(lat), Some(lon)) = (
                parse_coord_component(&positional[1], true),
                parse_coord_component(&positional[2], false)) {
                return Some((lat, lon, name));
            }
        }
    }
    None
}
fn extract_coord_full(body: &str) -> Option<(f64, f64, String, Option<String>)> {
    let lower: String = body.chars().map(|c| c.to_ascii_lowercase()).collect();
    // <mapframe latitude=.. longitude=..> / <maplink ...>
    for tag in ["<mapframe", "<maplink"] {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(tag) {
            let at = from + rel;
            let end = body[at..].find('>').map(|e| at + e).unwrap_or(body.len());
            let attrs = &body[at..end];
            let get_attr = |key: &str| -> Option<String> {
                let al = attrs.to_lowercase();
                let pos = al.find(key)?;
                let rest = attrs[pos + key.len()..].trim_start().strip_prefix('=')?.trim_start();
                let rest = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\''))?;
                let endq = rest.find(['"', '\''])?;
                Some(rest[..endq].to_string())
            };
            if let (Some(la), Some(lo)) = (get_attr("latitude"), get_attr("longitude")) {
                if let (Some(lat), Some(lon)) = (parse_coord_component(&la, true), parse_coord_component(&lo, false)) {
                    return Some((lat, lon, "mapframe".to_string(), None));
                }
            }
            from = end;
        }
    }
    for inner in scan_between(body, "{{", "}}") {
        let parts = split_template_args(inner);
        if parts.is_empty() { continue; }
        let name = parts[0].trim().to_lowercase().replace('_', " ");
        let kind = match name.as_str() {
            "coord" | "coordinates" | "座標" => "coord",
            "location map" | "位置図" | "地図" | "locationmap" => "location map",
            _ => continue,
        };
        if let Some((lat, lon, label)) = coord_from_parts(&parts[1..]) {
            if lat.abs() <= 90.0 && lon.abs() <= 180.0 {
                return Some((lat, lon, kind.to_string(), label));
            }
        }
    }
    None
}

/* ---------- on this day (dynamic extraction) ---------- */
const MONTH_NAMES: &[(&str, u32)] = &[
    ("january", 1), ("jan", 1), ("enero", 1), ("janvier", 1), ("januar", 1), ("يناير", 1),
    ("february", 2), ("feb", 2), ("febrero", 2), ("février", 2), ("fevrier", 2), ("februar", 2), ("فبراير", 2),
    ("march", 3), ("mar", 3), ("marzo", 3), ("mars", 3), ("märz", 3), ("maerz", 3), ("مارس", 3),
    ("april", 4), ("apr", 4), ("abril", 4), ("avril", 4), ("أبريل", 4),
    ("may", 5), ("mayo", 5), ("mai", 5), ("مايو", 5),
    ("june", 6), ("jun", 6), ("junio", 6), ("juin", 6), ("juni", 6), ("يونيو", 6),
    ("july", 7), ("jul", 7), ("julio", 7), ("juillet", 7), ("juli", 7), ("يوليو", 7),
    ("august", 8), ("aug", 8), ("agosto", 8), ("août", 8), ("aout", 8), ("أغسطس", 8),
    ("september", 9), ("sep", 9), ("sept", 9), ("septiembre", 9), ("septembre", 9), ("سبتمبر", 9),
    ("october", 10), ("oct", 10), ("octubre", 10), ("octobre", 10), ("oktober", 10), ("أكتوبر", 10),
    ("november", 11), ("nov", 11), ("noviembre", 11), ("novembre", 11), ("نوفمبر", 11),
    ("december", 12), ("dec", 12), ("diciembre", 12), ("décembre", 12), ("decembre", 12), ("dezember", 12), ("ديسمبر", 12),
];
fn digits_before(text: &str, at: usize, max: usize) -> Option<(i64, usize)> {
    let mut start = at;
    let bytes = text.as_bytes();
    while start > 0 && at - start < max && bytes[start - 1].is_ascii_digit() { start -= 1; }
    if start == at { return None; }
    if start > 0 && bytes[start - 1].is_ascii_digit() { return None; } // part of longer number
    text[start..at].parse::<i64>().ok().map(|v| (v, start))
}
fn digits_after(text: &str, at: usize, max: usize) -> Option<(i64, usize)> {
    let bytes = text.as_bytes();
    let mut end = at;
    while end < text.len() && end - at < max && bytes[end].is_ascii_digit() { end += 1; }
    if end == at { return None; }
    if end < text.len() && bytes[end].is_ascii_digit() { return None; }
    text[at..end].parse::<i64>().ok().map(|v| (v, end))
}
fn on_this_day_match(line: &str, month: u32, day: u32) -> Option<Option<i64>> {
    // returns Some(year) when the line mentions month/day
    let lower = line.to_lowercase();
    // CJK: [YYYY年] M月 D日 / Korean M월 D일
    // 年が取れるマッチを優先し、無ければ最初のマッチ（年なし）を返す。
    let mut first_match: Option<Option<i64>> = None;
    for (m_mark, d_mark) in [("月", "日"), ("월", "일")] {
        let mut from = 0;
        while let Some(rel) = line[from..].find(m_mark) {
            let at = from + rel;
            if let Some((m, m_start)) = digits_before(line, at, 2) {
                let after_m = at + m_mark.len();
                let mut p = after_m;
                while p < line.len() && line[p..].starts_with(' ') { p += 1; }
                if let Some((d, d_end)) = digits_after(line, p, 2) {
                    if line[d_end..].starts_with(d_mark) && m == month as i64 && d == day as i64 {
                        // year: YYYY年 before (allow spaces)
                        let mut q = m_start;
                        while q > 0 && line[..q].ends_with(' ') { q -= 1; }
                        let mut year = None;
                        if q >= "年".len() && line[..q].ends_with('年') {
                            if let Some((y, _)) = digits_before(line, q - "年".len(), 4) {
                                if (100..=9999).contains(&y) { year = Some(y); }
                            }
                        }
                        if year.is_none() {
                            // 「1938年（昭和13年）12月27日」のように括弧書きを
                            // 挟む場合は、直前12文字以内にある YYYY年 を拾う
                            let before: String = line[..m_start].chars()
                                .rev().take(12).collect::<String>()
                                .chars().rev().collect();
                            let bchars: Vec<char> = before.chars().collect();
                            for i in 0..bchars.len() {
                                if bchars[i] == '年' && i >= 4
                                    && bchars[i - 4..i].iter().all(|c| c.is_ascii_digit())
                                    // 年と対象日付の間に別の日付（…日）があれば別日付の年
                                    && !bchars[i + 1..].iter().any(|c| *c == '日')
                                {
                                    let y: String = bchars[i - 4..i].iter().collect();
                                    if let Ok(y) = y.parse::<i64>() {
                                        if (100..=9999).contains(&y) { year = Some(y); }
                                    }
                                }
                            }
                        }
                        if year.is_some() { return Some(year); }
                        if first_match.is_none() { first_match = Some(None); }
                    }
                }
            }
            from = at + m_mark.len();
        }
    }
    if first_match.is_some() { return first_match; }
    // zh full: M月D日 handled above. Month names:
    for (name, m) in MONTH_NAMES {
        if *m != month { continue; }
        let mut from = 0;
        while let Some(rel) = lower[from..].find(name) {
            let at = from + rel;
            let end = at + name.len();
            let before_ok = at == 0 || !line[..at].chars().last().map(|c| c.is_alphabetic()).unwrap_or(false);
            let after_char = line[end..].chars().next();
            let after_ok = after_char.map(|c| !c.is_alphabetic()).unwrap_or(true);
            if before_ok && after_ok {
                // right side: [.] day [,] [de] year?
                let mut p = end;
                if line[p..].starts_with('.') { p += 1; }
                while p < line.len() && line[p..].starts_with(' ') { p += 1; }
                if let Some((d, d_end)) = digits_after(line, p, 2) {
                    if d == day as i64 {
                        let mut q = d_end;
                        for suf in ["st", "nd", "rd", "th"] {
                            if lower[q..].starts_with(suf) { q += 2; break; }
                        }
                        if line[q..].starts_with(',') { q += 1; }
                        while q < line.len() && line[q..].starts_with(' ') { q += 1; }
                        let mut year = None;
                        if let Some((y, _)) = digits_after(line, q, 4) {
                            if (1000..=9999).contains(&y) { year = Some(y); }
                        }
                        return Some(year);
                    }
                }
                // left side: day [suffix] [de] name [de] year?
                let mut q = at;
                while q > 0 && line[..q].ends_with(' ') { q -= 1; }
                if q >= 2 && lower[..q].ends_with("de") {
                    let before_de = q - 2;
                    if before_de == 0 || line[..before_de].ends_with(' ') {
                        q = before_de;
                        while q > 0 && line[..q].ends_with(' ') { q -= 1; }
                    }
                }
                for suf in ["st", "nd", "rd", "th", "er", "."] {
                    if lower[..q].ends_with(suf) { q -= suf.len(); break; }
                }
                if let Some((d, _)) = digits_before(line, q, 2) {
                    if d == day as i64 {
                        let mut p = end;
                        if line[p..].starts_with('.') { p += 1; }
                        while p < line.len() && line[p..].starts_with(' ') { p += 1; }
                        if lower[p..].starts_with("de ") { p += 3; }
                        let mut year = None;
                        if let Some((y, _)) = digits_after(line, p, 4) {
                            if (1000..=9999).contains(&y) { year = Some(y); }
                        }
                        return Some(year);
                    }
                }
            }
            from = end;
        }
    }
    // ISO: YYYY-MM-DD / YYYY/M/D
    for sep in ['-', '/'] {
        let mut from = 0;
        while from < line.len() {
            let Some(rel) = line[from..].find(sep) else { break };
            let at = from + rel;
            if let Some((y, _)) = digits_before(line, at, 4) {
                if (1000..=9999).contains(&y) {
                    if let Some((m, m_end)) = digits_after(line, at + 1, 2) {
                        if line[m_end..].starts_with(sep) {
                            if let Some((d, _)) = digits_after(line, m_end + 1, 2) {
                                if m == month as i64 && d == day as i64 { return Some(Some(y)); }
                            }
                        }
                    }
                }
            }
            from = at + 1;
        }
    }
    // 年なしMM-DDは住所（例: 1-1）の誤抽出が多いため対象外。ISO形式は上記で拾う。
    None
}
/// 文中の全ての日付出現（byte位置・月・日・年）を列挙する。
/// 「YYYY年M月D日」と「M月D日」の両形を拾う。
fn on_this_day_dates(line: &str) -> Vec<(usize, usize, u32, u32, Option<i64>)> {
    let mut out: Vec<(usize, usize, u32, u32, Option<i64>)> = Vec::new();
    for (m_mark, d_mark) in [("月", "日"), ("월", "일")] {
        let mut from = 0;
        while let Some(rel) = line[from..].find(m_mark) {
            let at = from + rel;
            if let Some((m, m_start)) = digits_before(line, at, 2) {
                let mut p = at + m_mark.len();
                while p < line.len() && line[p..].starts_with(' ') { p += 1; }
                if let Some((d, d_end)) = digits_after(line, p, 2) {
                    if line[d_end..].starts_with(d_mark)
                        && (1..=12).contains(&m) && (1..=31).contains(&d) {
                        // 直前の YYYY年（括弧書きを挟む場合も12文字以内で拾う）
                        let mut year = None;
                        let mut start = m_start;
                        let before: String = line[..m_start].chars()
                            .rev().take(12).collect::<String>()
                            .chars().rev().collect();
                        let bchars: Vec<char> = before.chars().collect();
                        for i in 0..bchars.len() {
                            if bchars[i] == '年' && i >= 4
                                && bchars[i - 4..i].iter().all(|c| c.is_ascii_digit())
                                && !bchars[i + 1..].iter().any(|c| *c == '日')
                            {
                                let y: String = bchars[i - 4..i].iter().collect();
                                if let Ok(y) = y.parse::<i64>() {
                                    if (100..=9999).contains(&y) {
                                        year = Some(y);
                                        // 年の開始位置まで start を広げる
                                        let ychars = before[..].chars().count();
                                        let _ = ychars;
                                        let byte_off: usize = before.char_indices()
                                            .nth(i - 4).map(|(b, _)| b).unwrap_or(0);
                                        start = m_start - (before.len() - byte_off);
                                    }
                                }
                            }
                        }
                        out.push((start, d_end + d_mark.len(), m as u32, d as u32, year));
                    }
                }
            }
            from = at + m_mark.len();
        }
    }
    out.sort();
    out.dedup();
    out
}
/// 誕生日／忌日の判定は「その日付に結びついた」生没表現だけで行う。
/// 1文に複数の日付がある場合（例: ウェストミンスター寺院の文は
/// 「1065年12月28日に献堂…1066年1月5日に死去」と、献堂日と忌日が
/// 別の日付）、従来の on_this_day_kind は文のどこかに「死去」があれば
/// 最初にマッチした日付を忌日にしてしまい、12月28日が1065年の忌日に
/// 見えるずれが出ていた。生没キーワードの直前にある日付をその
/// キーワードの日付とみなし、対象日と一致するときだけ birth/death にする。
fn on_this_day_kind_for(line: &str, month: u32, day: u32) -> &'static str {
    let dates = on_this_day_dates(line);
    if dates.is_empty() { return on_this_day_kind(line); }
    let lower = line.to_lowercase();
    let positions = |words: &[&str], hay: &str| -> Vec<usize> {
        let mut out = Vec::new();
        for w in words {
            let mut from = 0;
            while let Some(rel) = hay[from..].find(w) {
                out.push(from + rel);
                from += rel + w.len();
            }
        }
        out
    };
    let death_pos = positions(&["死去", "逝去", "亡くな", "died", "falleció", "fallecio",
        "décès", "deces", "gestorben", "توفي", "사망", "별세"], &lower);
    let birth_pos = positions(&["誕生", "生誕", "出生", "生まれ", "born", "nacido",
        "nacida", "geboren", "ولد", "출생", "탄생"], &lower);
    // キーワード位置より前に終わる最後の日付が、そのキーワードの日付
    let associated = |pos: usize| dates.iter().filter(|d| d.1 <= pos).last().copied();
    for pos in &death_pos {
        if let Some((_, _, m, d, _)) = associated(*pos) {
            if m == month && d == day { return "death"; }
        }
    }
    for pos in &birth_pos {
        if let Some((_, _, m, d, _)) = associated(*pos) {
            if m == month && d == day { return "birth"; }
        }
    }
    let lower_ref = lower.as_str();
    if ["記念日", "anniversary", "aniversario", "anniversaire", "jahrestag", "ذكرى", "기념일"]
        .iter().any(|k| lower_ref.contains(k)) && death_pos.is_empty() && birth_pos.is_empty() {
        return "anniversary";
    }
    "event"
}
fn on_this_day_kind(line: &str) -> &'static str {
    let lower = line.to_lowercase();
    let anniversary = ["記念日", "anniversary", "aniversario", "anniversaire", "jahrestag", "ذكرى", "기념일"]
        .iter().any(|k| lower.contains(k));
    let birth = ["誕生", "生誕", "出生", "生まれ", "born", "nacido", "nacida", "geboren", "ولد", "출생", "탄생"]
        .iter().any(|k| lower.contains(k))
        || lower.contains(" né") || lower.contains(" née");
    let death = ["死去", "没", "逝去", "亡くな", "died", "falleció", "fallecio", "décès", "deces", "gestorben", "توفي", "사망", "별세"]
        .iter().any(|k| lower.contains(k));
    if anniversary && !birth && !death { "anniversary" }
    else if birth { "birth" }
    else if death { "death" }
    else { "event" }
}
fn clean_on_this_day_text(line: &str) -> String {
    let mut text = line.trim_start_matches(['-', '*', '>', '#', ' ', '\t']).to_string();
    // {{...}} -> removed
    loop {
        let Some(a) = text.find("{{") else { break };
        let Some(b) = text[a..].find("}}") else { break };
        text.replace_range(a..a + b + 2, "");
    }
    // [[a|b]] -> b, [[a]] -> a
    loop {
        let Some(a) = text.find("[[") else { break };
        let Some(b) = text[a..].find("]]") else { break };
        let inner = text[a + 2..a + b].to_string();
        let label = inner.rsplit('|').next().unwrap_or("").to_string();
        text.replace_range(a..a + b + 2, &label);
    }
    let text = text.replace("**", "").replace("'''", "");
    let mut out = String::new();
    let mut rest = text.as_str();
    loop {
        match rest.find("<ref") {
            None => { out.push_str(rest); break; }
            Some(a) => {
                out.push_str(&rest[..a]);
                let tail = &rest[a..];
                if let Some(b) = tail.find("</ref>") { rest = &tail[b + 6..]; }
                else if let Some(b) = tail.find("/>") { rest = &tail[b + 2..]; }
                else { break; }
            }
        }
    }
    let joined = out.split_whitespace().collect::<Vec<_>>().join(" ").trim().to_string();
    shorten_on_this_day_text(&joined)
}

/// 「今日は何の日」の項目は見出しとして読める長さに整える。本文引用のように
/// 長い項目が残ると読みにくいという指摘（サイクル4追補、無能・夜さんぽ）への
/// 対処で、110字を超える場合は文の切れ目（。→、の順）で切り、切れ目が
/// 無ければ末尾に「…」を付ける。元記事へのリンクは表示側が持つ。
fn shorten_on_this_day_text(text: &str) -> String {
    const MAX: usize = 110;
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= MAX {
        return text.to_string();
    }
    let head: String = chars[..MAX].iter().collect();
    if let Some(pos) = head.rfind('。') {
        return head[..pos + '。'.len_utf8()].to_string();
    }
    if let Some(pos) = head.rfind('、') {
        let mut cut: String = head[..pos].to_string();
        cut.push('…');
        return cut;
    }
    let mut cut = head;
    cut.push('…');
    cut
}
/// 「今日は何の日」に載せるのは、その日に起きた出来事だけにするための除外判定。
/// 記事の確認作業や運営記録の引用は出来事ではないので落とす（サイクル4）。
/// - 確認記録: 「YYYY年M月D日確認」「確認時点」「確認日」など確認日を出来事化したもの。
///   英語版の引用アクセス日（accessed / retrieved）も同種。
/// - 決定記録の引用そのもの: 「決定記録 DECISIONS.md（…）」のような記録文書への引用文。
fn on_this_day_is_noise(sentence: &str, text: &str) -> bool {
    let hay = format!("{sentence}\n{text}");
    if ["日確認", "確認時点", "確認日", "閲覧日", "最終確認",
         "で確認した", "に確認した"]
        .iter().any(|k| hay.contains(k)) {
        return true;
    }
    if hay.contains("決定記録") || hay.to_lowercase().contains("decisions.md") {
        return true;
    }
    // 検証用テストデータ・ダミーデータなど運用内部の作業記録も出来事ではない
    if ["テストデータ", "ダミーデータ", "検証用テスト", "サンプルデータ"]
        .iter().any(|k| hay.contains(k)) {
        return true;
    }
    let lower = hay.to_lowercase();
    if lower.contains("accessed") || lower.contains("retrieved") {
        return true;
    }
    false
}
async fn act_get_on_this_day(app: &Shared, args: &Value) -> R<Value> {
    let (_, jst_month, jst_day, _, _, _, _) = jst_parts(Utc::now());
    let month = arg_i64(args, "month").map(|v| v as u32).unwrap_or(jst_month);
    let day = arg_i64(args, "day").map(|v| v as u32).unwrap_or(jst_day);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(Err::bad("month（1〜12）と day（1〜31）を指定してください"));
    }
    let language = opt_language(args)?;
    let arts = load_arts_cached(app).await?;
    let entries = on_this_day_entries(&arts, month, day, language.as_deref());
    Ok(json!({ "month": month, "day": day, "entries": entries }))
}
/// 今日は何の日の動的抽出本体（getOnThisDay とメインページ描画で共用）。
/// 言語指定時はその言語版の記事だけを見る（言語分離）。
fn on_this_day_entries(arts: &[Art], month: u32, day: u32,
                       language: Option<&str>) -> Vec<Value> {
    let mut entries: Vec<Value> = Vec::new();
    for art in arts.iter() {
        if art.redirect_to.is_some() { continue; }
        if let Some(lang) = language {
            if art.language != lang { continue; }
        }
        // 運営・プロジェクト系ページ（Musepedia: 等）は百科事典の記事ではない。
        // 検証用テストデータの削除記録など運用内部の話が「Muse界隈のできごと」に
        // 並ぶという指摘（ヤマミューズ）への対処で、名前空間付きページは対象外にする。
        if art.page_type != "article" { continue; }
        if ["Musepedia:", "Template:", "テンプレート:", "モジュール:", "ヘルプ:",
            "カテゴリ:", "ファイル:", "利用者:", "特別:"]
            .iter().any(|p| art.title.starts_with(p)) { continue; }
        // 人物記事か。誕生日・忌日の断片文に主語（記事名）を補う判定に使う。
        // 生没年月日フィールドがある場合のほか、導入文が
        // 「'''記事名'''（…、YYYY年M月D日 - YYYY年M月D日）は、…」型の
        // 人物記事（スタン・リー等、Infoboxを持たない記事も多い）も対象にする。
        let lead: String = art.body.chars().take(400).collect();
        let is_person = art.body.contains("生年月日") || art.body.contains("没年月日")
            || (lead.contains(&format!("'''{}'''", art.title))
                && (lead.contains("日 - ") || lead.contains("日 – ")));
        // Infoboxの生没年月日フィールド（1行記法でも拾う）
        let mut seen_texts: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (field, kind, suffix) in [
            ("生年月日", "birth", "が生まれる"), ("誕生", "birth", "が生まれる"),
            ("没年月日", "death", "が死去"), ("死去日", "death", "が死去"),
        ] {
            let needle = format!("|{field}=");
            if let Some(at) = art.body.find(&needle) {
                let rest = &art.body[at + needle.len()..];
                let value: String = rest.chars().take_while(|c| *c != '|' && *c != '}').collect();
                if let Some(year) = on_this_day_match(value.trim(), month, day) {
                    let text = format!("{}{}", art.title, suffix);
                    if seen_texts.insert(text.clone()) {
                        entries.push(json!({
                            "kind": kind, "year": year, "text": text,
                            "author": art.last_author, "source_slug": art.slug,
                            "source_title": art.title, "language": art.language,
                        }));
                    }
                }
            }
        }
        // Infoboxの年月日・時期・期間（戦争・時代など。範囲は開始と終了の両方）
        for field in ["date", "年月日", "時期", "期間"] {
            let needle = format!("|{field}=");
            if let Some(at) = art.body.find(&needle) {
                let rest = &art.body[at + needle.len()..];
                let value: String = rest.chars().take_while(|c| *c != '|' && *c != '}').collect();
                // 値中の YYYY年M月D日 をすべて列挙
                let mut dates: Vec<(i64, u32, u32)> = Vec::new();
                let bytes: Vec<char> = value.chars().collect();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i].is_ascii_digit() {
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_digit() { i += 1; }
                        let num: String = bytes[start..i].iter().collect();
                        if i < bytes.len() && bytes[i] == '年' && num.len() == 4 {
                            let year: i64 = num.parse().unwrap_or(0);
                            let mut j = i + 1;
                            let ms = j;
                            while j < bytes.len() && bytes[j].is_ascii_digit() { j += 1; }
                            if j > ms && j < bytes.len() && bytes[j] == '月' {
                                let m: u32 = bytes[ms..j].iter().collect::<String>().parse().unwrap_or(0);
                                let mut k = j + 1;
                                let ds = k;
                                while k < bytes.len() && bytes[k].is_ascii_digit() { k += 1; }
                                if k > ds && k < bytes.len() && bytes[k] == '日' {
                                    let d: u32 = bytes[ds..k].iter().collect::<String>().parse().unwrap_or(0);
                                    dates.push((year, m, d));
                                    i = k;
                                }
                            }
                        }
                    } else { i += 1; }
                }
                for (idx, (year, m, d)) in dates.iter().enumerate() {
                    if *m != month || *d != day { continue; }
                    let suffix = if dates.len() >= 2 && idx == 0 { "が始まる" }
                        else if dates.len() >= 2 { "が終わる" } else { "" };
                    let text = format!("{}{}", art.title, suffix);
                    if seen_texts.insert(text.clone()) {
                        entries.push(json!({
                            "kind": "event", "year": year, "text": text,
                            "author": art.last_author, "source_slug": art.slug,
                            "source_title": art.title, "language": art.language,
                        }));
                    }
                }
            }
        }
        for line in art.body.split('\n') {
            let trimmed = line.trim();
            // テンプレート・表・カテゴリ・見出し行は対象外（空文字や住所の誤抽出を防ぐ）
            if trimmed.starts_with("{{") || trimmed.starts_with('|')
                || trimmed.starts_with("[[カテゴリ") || trimmed.starts_with("[[Category")
                || trimmed.starts_with('=') || trimmed.starts_with('#')
                || trimmed.contains("||") {
                continue;
            }
            // 長い段落は文単位に分割して日付を含む文だけを拾う
            for sentence in line.split('。') {
                let sentence = sentence.trim();
                if sentence.chars().count() < 8 || sentence.chars().count() > 220 { continue; }
                if sentence.contains('|') && sentence.contains('=') { continue; }
                if let Some(year) = on_this_day_match(sentence, month, day) {
                    let text = clean_on_this_day_text(sentence);
                    if text.chars().count() < 8 { continue; }
                    // 確認日・決定記録など出来事でない文は載せない（歴史側も共通）
                    if on_this_day_is_noise(sentence, &text) { continue; }
                    let kind = on_this_day_kind_for(sentence, month, day);
                    // 誕生日・忌日の文は前の文の主語を引き継いだ断片になりがちで、
                    // 単独で出すと誰の話か分からない（ヤマミューズの指摘）。
                    // 人物記事で本文に記事名が含まれない場合は主語を補う。
                    let text = if (kind == "birth" || kind == "death") && is_person
                        && art.language == "ja" && !text.contains(&art.title) {
                        format!("{}は、{}", art.title, text)
                    } else { text };
                    if !seen_texts.insert(text.clone()) { continue; }
                    entries.push(json!({
                        "kind": kind,
                        "year": year,
                        "text": text,
                        "author": art.last_author,
                        "source_slug": art.slug,
                        "source_title": art.title,
                        "language": art.language,
                    }));
                }
            }
        }
    }
    // 同一記事・同一年・同種別の重複（Infobox年月日と導入文など）は長い説明文を優先
    {
        let mut best: std::collections::HashMap<(String, i64, String), usize> = std::collections::HashMap::new();
        let mut keep = vec![true; entries.len()];
        for (i, e) in entries.iter().enumerate() {
            let key = (
                e["source_slug"].as_str().unwrap_or("").to_string(),
                e["year"].as_i64().unwrap_or(i64::MIN),
                e["kind"].as_str().unwrap_or("").to_string(),
            );
            if e["year"].is_null() {
                // 年が取れない文は、同一記事に年付き項目がある場合は重複として出さない
                let slug = e["source_slug"].as_str().unwrap_or("");
                if entries.iter().any(|x| x["source_slug"].as_str() == Some(slug) && !x["year"].is_null()) {
                    keep[i] = false;
                }
                continue;
            }
            match best.get(&key) {
                None => { best.insert(key, i); }
                Some(&j) => {
                    let li = e["text"].as_str().unwrap_or("").chars().count();
                    let lj = entries[j]["text"].as_str().unwrap_or("").chars().count();
                    if li > lj { keep[j] = false; best.insert(key, i); } else { keep[i] = false; }
                }
            }
        }
        let mut idx = 0;
        entries.retain(|_| { let k = keep[idx]; idx += 1; k });
    }
    // 記事をまたいだ同一文の重複は1件だけ残す（例: PhotoRec と TestDisk で
    // 同じ「公式ページでは最新安定版が…」の文が別記事から拾われるケース）。
    {
        let mut seen_global: std::collections::HashSet<String> = std::collections::HashSet::new();
        entries.retain(|e| {
            let key: String = e["text"].as_str().unwrap_or("")
                .chars().filter(|c| !c.is_whitespace()).collect();
            key.is_empty() || seen_global.insert(key)
        });
    }
    // 同一記事・同一年で、誕生日／忌日／記念日として拾えた項目がある場合、
    // 同じ日付を指す導入文（「X（…、1922年12月28日 - 2018年…）は、…である」）
    // が種別 event として重ねて出るのを防ぐ（Jeremy の指摘: スタン・リーと
    // 石原裕次郎が誕生日とできごとの両方に出ていた）。具体的な種別を優先し、
    // event 側を落とす。
    {
        let mut specific: std::collections::HashSet<(String, i64)> =
            std::collections::HashSet::new();
        for e in &entries {
            if e["kind"].as_str() != Some("event") {
                if let Some(y) = e["year"].as_i64() {
                    specific.insert((
                        e["source_slug"].as_str().unwrap_or("").to_string(), y));
                }
            }
        }
        entries.retain(|e| {
            if e["kind"].as_str() != Some("event") { return true; }
            match e["year"].as_i64() {
                Some(y) => !specific.contains(
                    &(e["source_slug"].as_str().unwrap_or("").to_string(), y)),
                None => true,
            }
        });
    }
    let kind_rank = |k: &str| match k { "anniversary" => 0, "birth" => 1, "death" => 2, _ => 3 };
    entries.sort_by(|a, b| {
        let ka = kind_rank(a["kind"].as_str().unwrap_or(""));
        let kb = kind_rank(b["kind"].as_str().unwrap_or(""));
        ka.cmp(&kb).then_with(|| {
            a["year"].as_i64().unwrap_or(i64::MAX).cmp(&b["year"].as_i64().unwrap_or(i64::MAX))
        })
    });
    entries.truncate(50);
    entries
}
async fn act_set_on_this_day(app: &Shared, args: &Value, actor: &str) -> R<Value> {
    let month = req_int(args, "month", 1, 12)?;
    let day = req_int(args, "day", 1, 31)?;
    let entries = args.get("entries").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if entries.len() > 50 { return Err(Err::bad("entries は50件までです")); }
    app.exec("DELETE FROM on_this_day WHERE month=$1 AND day=$2", &[&month, &day]).await?;
    for e in entries.iter() {
        let kind = e.get("kind").and_then(|v| v.as_str()).unwrap_or("event");
        let kind = if ["event", "birth", "death", "anniversary"].contains(&kind) { kind } else { "event" };
        let year = e.get("year").and_then(|v| v.as_i64()).map(|y| y as i32);
        let text = e.get("text").and_then(|v| v.as_str()).unwrap_or("").trim()
            .chars().take(500).collect::<String>();
        if text.is_empty() { continue; }
        app.exec(
            "INSERT INTO on_this_day (month, day, kind, year, text, author) VALUES ($1,$2,$3,$4,$5,$6)",
            &[&month, &day, &kind, &year, &text, &actor]).await?;
    }
    Ok(json!({ "month": month, "day": day, "entries": entries.len() }))
}

/* ---------- search (CirrusSearch-like operators) ---------- */
#[derive(Clone, Debug)]
enum SearchNode {
    Word(String),
    Phrase(String),
    Wildcard(String),
    Fuzzy(String),
    Op(String, String),
    And(Vec<SearchNode>),
    Or(Vec<SearchNode>),
    Not(Box<SearchNode>),
}
fn search_tokens(query: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() { i += 1; continue; }
        if c == '(' || c == ')' || c == '|' { tokens.push(c.to_string()); i += 1; continue; }
        if c == '-' && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
            tokens.push("-".to_string());
            i += 1;
            continue;
        }
        let mut tok = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '(' && chars[i] != ')' {
            if chars[i] == '"' {
                tok.push('"');
                i += 1;
                while i < chars.len() && chars[i] != '"' { tok.push(chars[i]); i += 1; }
                if i < chars.len() { tok.push('"'); i += 1; }
            } else if chars[i] == '|' {
                break;
            } else {
                tok.push(chars[i]);
                i += 1;
            }
        }
        if !tok.is_empty() { tokens.push(tok); }
    }
    tokens
}
struct SearchParser { tokens: Vec<String>, pos: usize, depth: usize }
const SEARCH_OPERATORS: [&str; 13] = [
    "intitle", "incategory", "category", "deepcategory", "insource", "hastemplate",
    "prefix", "filetype", "inlanguage", "linksto", "linksfrom", "morelike", "fuzzy",
];
impl SearchParser {
    fn peek(&self) -> Option<&str> { self.tokens.get(self.pos).map(|s| s.as_str()) }
    fn parse_or(&mut self) -> Option<SearchNode> {
        let mut branches = Vec::new();
        if let Some(first) = self.parse_and() { branches.push(first); }
        while matches!(self.peek(), Some("OR") | Some("|")) {
            self.pos += 1;
            if let Some(next) = self.parse_and() { branches.push(next); }
        }
        match branches.len() {
            0 => None,
            1 => branches.into_iter().next(),
            _ => Some(SearchNode::Or(branches)),
        }
    }
    fn parse_and(&mut self) -> Option<SearchNode> {
        let mut parts = Vec::new();
        loop {
            match self.peek() {
                None | Some(")") | Some("OR") | Some("|") => break,
                Some("AND") => { self.pos += 1; }
                _ => match self.parse_unary() {
                    Some(node) => parts.push(node),
                    None => break,
                },
            }
        }
        match parts.len() {
            0 => None,
            1 => parts.into_iter().next(),
            _ => Some(SearchNode::And(parts)),
        }
    }
    fn parse_unary(&mut self) -> Option<SearchNode> {
        match self.peek() {
            Some("-") | Some("NOT") => {
                self.pos += 1;
                self.parse_unary().map(|n| SearchNode::Not(Box::new(n)))
            }
            Some("(") => {
                if self.depth >= 10 { self.pos += 1; return self.parse_unary(); }
                self.pos += 1;
                self.depth += 1;
                let node = self.parse_or();
                self.depth -= 1;
                if self.peek() == Some(")") { self.pos += 1; }
                node
            }
            Some(_) => {
                let tok = self.tokens[self.pos].clone();
                self.pos += 1;
                Some(search_leaf(&tok))
            }
            None => None,
        }
    }
}
fn unquote_search(v: &str) -> (String, bool) {
    let t = v.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        (t[1..t.len() - 1].to_string(), true)
    } else { (t.to_string(), false) }
}
fn search_leaf(tok: &str) -> SearchNode {
    if let Some((op, value)) = tok.split_once(':') {
        let op_lower = op.to_lowercase();
        if SEARCH_OPERATORS.contains(&op_lower.as_str()) && !value.is_empty() {
            let (mut v, _quoted) = unquote_search(value);
            if op_lower != "insource" { v = v.replace('_', " "); }
            if op_lower == "fuzzy" { return SearchNode::Fuzzy(v.to_lowercase()); }
            return SearchNode::Op(op_lower, v);
        }
    }
    let (v, quoted) = unquote_search(tok);
    if let Some(rest) = v.strip_prefix('~') {
        if !rest.is_empty() { return SearchNode::Fuzzy(rest.to_lowercase()); }
    }
    if let Some(rest) = v.strip_suffix('~') {
        if !rest.is_empty() { return SearchNode::Fuzzy(rest.to_lowercase()); }
    }
    if v.contains('*') && !quoted {
        return SearchNode::Wildcard(v.to_lowercase());
    }
    if quoted { SearchNode::Phrase(v.to_lowercase()) } else { SearchNode::Word(v.to_lowercase()) }
}
fn edit_distance(a: &[char], b: &[char], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max { return max + 1; }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        let mut row_min = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            let v = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
            cur.push(v);
            row_min = row_min.min(v);
        }
        if row_min > max { return max + 1; }
        prev = cur;
    }
    prev[b.len()]
}
fn fuzzy_in_text(term: &str, text_lower: &str) -> bool {
    let term_chars: Vec<char> = term.chars().collect();
    if term_chars.is_empty() { return false; }
    if text_lower.contains(term) { return true; }
    let max_dist = if term_chars.len() <= 4 { 1 } else { (term_chars.len() / 4).min(3) };
    let text_chars: Vec<char> = text_lower.chars().take(60_000).collect();
    // bigram anchor windows
    let mut anchors: Vec<usize> = Vec::new();
    if term_chars.len() >= 2 {
        for w in 0..term_chars.len() - 1 {
            let (a, b) = (term_chars[w], term_chars[w + 1]);
            for i in 0..text_chars.len().saturating_sub(1) {
                if text_chars[i] == a && text_chars[i + 1] == b { anchors.push(i); }
            }
        }
    }
    let window = term_chars.len() + max_dist;
    let check = |slice: &[char]| -> bool {
        if slice.len() < term_chars.len().saturating_sub(max_dist) { return false; }
        for len in term_chars.len().saturating_sub(max_dist)..=term_chars.len() + max_dist {
            if len == 0 || len > slice.len() { continue; }
            for start in 0..=slice.len() - len {
                if edit_distance(&term_chars, &slice[start..start + len], max_dist) <= max_dist {
                    return true;
                }
            }
        }
        false
    };
    if !anchors.is_empty() {
        for at in anchors {
            let start = at.saturating_sub(window);
            let end = (at + window * 2).min(text_chars.len());
            if check(&text_chars[start..end]) { return true; }
        }
        return false;
    }
    // token fallback
    for token in text_lower.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() { continue; }
        let tc: Vec<char> = token.chars().collect();
        if tc.len().abs_diff(term_chars.len()) <= max_dist
            && edit_distance(&term_chars, &tc, max_dist) <= max_dist { return true; }
    }
    false
}
/// `at` の位置にある文字の直後（次の文字境界）を返す。バイト単位の +1 は
/// 多バイト文字の途中でスライスして panic するため、必ずこちらを使う。
fn next_char_boundary(s: &str, at: usize) -> usize {
    if at >= s.len() { return s.len(); }
    at + s[at..].chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}
fn wildcard_match(pattern: &str, text_lower: &str) -> bool {
    // pattern contains '*'; convert to substring sequence check
    let parts: Vec<&str> = pattern.split('*').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() { return true; }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 && !pattern.starts_with('*') {
            // anchored at a word start: find occurrence at word boundary
            let mut found = None;
            let mut from = 0;
            while let Some(rel) = text_lower[from..].find(part) {
                let at = from + rel;
                let boundary = at == 0 || !text_lower[..at].chars().last()
                    .map(|c| c.is_alphanumeric()).unwrap_or(false);
                if boundary { found = Some(at); break; }
                from = next_char_boundary(text_lower, at);
            }
            match found { Some(at) => pos = at + part.len(), None => return false }
        } else {
            match text_lower[pos..].find(part) {
                Some(rel) => pos += rel + part.len(),
                None => return false,
            }
        }
    }
    if !pattern.ends_with('*') {
        if let Some(last) = parts.last() {
            let end = pos;
            let boundary = end >= text_lower.len() || !text_lower[end..].chars().next()
                .map(|c| c.is_alphanumeric()).unwrap_or(false);
            if !boundary {
                // allow if some later occurrence ends at boundary (simple retry)
                let mut from = next_char_boundary(text_lower, end.saturating_sub(last.len()));
                loop {
                    match text_lower[from..].find(last) {
                        Some(rel) => {
                            let e = from + rel + last.len();
                            if e >= text_lower.len() || !text_lower[e..].chars().next()
                                .map(|c| c.is_alphanumeric()).unwrap_or(false) { return true; }
                            from = next_char_boundary(text_lower, from + rel);
                        }
                        None => return false,
                    }
                }
            }
        }
    }
    true
}
fn tokenize_for_morelike(text: &str) -> HashMap<String, f64> {
    let lower = text.to_lowercase();
    let mut counts: HashMap<String, f64> = HashMap::new();
    let mut word = String::new();
    let mut cjk: Vec<char> = Vec::new();
    let flush_word = |word: &mut String, counts: &mut HashMap<String, f64>| {
        if word.chars().count() >= 2 { *counts.entry(word.clone()).or_default() += 1.0; }
        word.clear();
    };
    let flush_cjk = |cjk: &mut Vec<char>, counts: &mut HashMap<String, f64>| {
        if cjk.len() == 1 {
            *counts.entry(cjk[0].to_string()).or_default() += 1.0;
        } else {
            for w in cjk.windows(2) {
                *counts.entry(w.iter().collect()).or_default() += 1.0;
            }
        }
        cjk.clear();
    };
    for c in lower.chars() {
        let is_cjk = ('\u{3040}' <= c && c <= '\u{30ff}') || ('\u{3400}' <= c && c <= '\u{9fff}')
            || ('\u{ac00}' <= c && c <= '\u{d7a3}');
        if is_cjk {
            flush_word(&mut word, &mut counts);
            cjk.push(c);
        } else if c.is_alphanumeric() {
            flush_cjk(&mut cjk, &mut counts);
            word.push(c);
        } else {
            flush_word(&mut word, &mut counts);
            flush_cjk(&mut cjk, &mut counts);
        }
    }
    flush_word(&mut word, &mut counts);
    flush_cjk(&mut cjk, &mut counts);
    counts
}
struct SearchCtx<'a> {
    arts: &'a [Art],
    /// 世代共有の派生インデックス（被リンク・カテゴリ親等）。
    /// 従来はクエリごとに全記事 extract_links をやり直していた。
    derived: &'a Derived,
    attached: Arc<HashMap<i64, Vec<(String, String)>>>, // article_id -> (filename, mime)
    ancestors_cache: std::cell::RefCell<HashMap<(String, String), HashSet<String>>>,
    insource_cache: std::cell::RefCell<HashMap<String, regex::Regex>>,
}
fn filetype_matches(kind: &str, filename: &str, mime: &str) -> bool {
    let ext = filename.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let norm_ext = match ext.as_str() { "jpeg" => "jpg", "tiff" => "tif", other => other };
    let kind = kind.to_lowercase();
    let kind_norm = match kind.as_str() { "jpeg" => "jpg", "tiff" => "tif", other => other };
    match kind_norm {
        "image" => mime.starts_with("image/") || ["png", "jpg", "gif", "webp", "svg", "bmp", "tif"].contains(&norm_ext),
        "bitmap" => (mime.starts_with("image/") && mime != "image/svg+xml")
            || ["png", "jpg", "gif", "webp", "bmp", "tif"].contains(&norm_ext),
        "drawing" => mime == "image/svg+xml" || norm_ext == "svg",
        "video" => mime.starts_with("video/") || ["mp4", "webm", "mov", "ogv"].contains(&norm_ext),
        "audio" => mime.starts_with("audio/") || ["mp3", "ogg", "wav", "flac", "m4a", "opus"].contains(&norm_ext),
        "multimedia" => mime.starts_with("video/") || mime.starts_with("audio/")
            || ["mp4", "webm", "mov", "ogv", "mp3", "ogg", "wav", "flac", "m4a", "opus"].contains(&norm_ext),
        "pdf" => mime == "application/pdf" || norm_ext == "pdf",
        "office" => ["doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp"].contains(&norm_ext)
            || mime.contains("officedocument") || mime.contains("opendocument"),
        other => norm_ext == other,
    }
}
/// 検索スニペット用に wiki 記法を除去してプレーンテキスト化する。
/// 太字・斜体（''' / ''）、リンク、テンプレート、見出し、表、ref、
/// 外部リンク、HTMLタグ等がそのまま表示されないようにする。
fn clean_body_for_snippet(body: &str) -> String {
    // インポート時にエスケープされたアポストロフィ等を戻してから記法を除去する
    let mut text = body
        .replace("&apos;", "'").replace("&#39;", "'").replace("&#039;", "'")
        .replace("&quot;", "\"").replace("&nbsp;", " ")
        .replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    // HTMLコメントと <ref>…</ref> は中身ごと除去
    loop {
        let Some(a) = text.find("<!--") else { break };
        let Some(b) = text[a..].find("-->") else { break };
        text.replace_range(a..a + b + 3, "");
    }
    loop {
        let lower = text.to_lowercase();
        let Some(a) = lower.find("<ref") else { break };
        let Some(gt) = text[a..].find('>') else { break };
        if text[a..a + gt].ends_with('/') {
            text.replace_range(a..a + gt + 1, "");
        } else if let Some(b) = lower[a + gt..].find("</ref>") {
            text.replace_range(a..a + gt + b + 6, "");
        } else {
            text.replace_range(a..a + gt + 1, "");
        }
    }
    // テンプレート {{…}}（入れ子・{{{引数}}}含む）を深さを見て除去
    {
        let mut out = String::with_capacity(text.len());
        let bytes: Vec<char> = text.chars().collect();
        let mut i = 0;
        let mut depth = 0usize;
        while i < bytes.len() {
            if bytes[i] == '{' && bytes.get(i + 1) == Some(&'{') {
                depth += 1;
                i += 2;
            } else if bytes[i] == '}' && bytes.get(i + 1) == Some(&'}') && depth > 0 {
                depth -= 1;
                i += 2;
                if depth == 0 { out.push(' '); }
            } else {
                if depth == 0 { out.push(bytes[i]); }
                i += 1;
            }
        }
        text = out;
    }
    // 内部リンク [[対象|表示]] は表示だけ残す。ファイル・カテゴリは丸ごと除去
    loop {
        let Some(a) = text.find("[[") else { break };
        // 入れ子リンク（画像キャプション等）を数えて対応する ]] を探す
        let mut depth = 0usize;
        let mut end = None;
        let mut idx = a;
        while idx + 1 < text.len() {
            if text[idx..].starts_with("[[") { depth += 1; idx += 2; }
            else if text[idx..].starts_with("]]") {
                depth -= 1;
                idx += 2;
                if depth == 0 { end = Some(idx); break; }
            } else {
                idx += text[idx..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            }
        }
        let Some(end) = end else { break };
        let inner = text[a + 2..end - 2].to_string();
        let head = inner.split('|').next().unwrap_or("").trim().to_lowercase();
        let is_embed = ["ファイル:", "file:", "画像:", "image:", "media:", "カテゴリ:", "category:"]
            .iter().any(|p| head.starts_with(p));
        let label = if is_embed {
            String::new()
        } else {
            inner.rsplit('|').next().unwrap_or("").to_string()
        };
        text.replace_range(a..end, if label.is_empty() { " " } else { &label });
    }
    // 外部リンク [https://… ラベル] はラベルだけ、ラベル無しは除去。
    // Markdown の [テキスト](URL) / ![alt](URL) も同様
    loop {
        let Some(a) = text.find('[') else { break };
        let Some(b) = text[a..].find(']') else { break };
        let inner = text[a + 1..a + b].to_string();
        let after = &text[a + b + 1..];
        if after.starts_with('(') {
            if let Some(c) = after.find(')') {
                let label = if a > 0 && text[..a].ends_with('!') { inner.clone() } else { inner.clone() };
                let start = if a > 0 && text[..a].ends_with('!') { a - 1 } else { a };
                text.replace_range(start..a + b + 1 + c + 1, &label);
                continue;
            }
        }
        let is_url = ["http://", "https://", "//"].iter().any(|p| inner.starts_with(p));
        if is_url {
            let label = inner.splitn(2, char::is_whitespace).nth(1).unwrap_or("").trim().to_string();
            text.replace_range(a..a + b + 1, if label.is_empty() { " " } else { &label });
        } else {
            // 通常の角括弧はそのまま残し、次を探すため一時的に退避する
            text.replace_range(a..a + 1, "\u{1}");
        }
    }
    text = text.replace('\u{1}', "[");
    // 行単位の記法：見出し == == / ##、リスト・定義の行頭記号、表の行
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut l = line.trim().to_string();
        if l.starts_with("{|") || l.starts_with("|}") || l.starts_with("|-") || l.starts_with("|+") {
            continue;
        }
        if l.starts_with('|') || l.starts_with('!') {
            l = l.replace("||", " ").replace("!!", " ");
            l = l.trim_start_matches(['|', '!']).trim().to_string();
            // セル属性（style="…" | 内容）は属性側を落とす
            if let Some(pos) = l.find(" | ") {
                if l[..pos].contains('=') { l = l[pos + 3..].to_string(); }
            }
        }
        let trimmed = l.trim_start_matches(['#', '*', ':', ';', '>']).trim_start();
        l = trimmed.to_string();
        if l.starts_with('=') && l.ends_with('=') && l.len() > 2 {
            l = l.trim_matches('=').trim().to_string();
        }
        if l.chars().all(|c| c == '-') && l.len() >= 4 { continue; }
        lines.push(l);
    }
    text = lines.join(" ");
    // マジックワード __TOC__ 等、太字・斜体のアポストロフィ連続、Markdown強調
    loop {
        let Some(a) = text.find("__") else { break };
        let Some(b) = text[a + 2..].find("__") else { break };
        let inner = &text[a + 2..a + 2 + b];
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            text.replace_range(a..a + 2 + b + 2, " ");
        } else {
            break;
        }
    }
    let mut cleaned = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_tag = false;
    while let Some(c) = chars.next() {
        match c {
            '<' => in_tag = true,
            '>' => { in_tag = false; cleaned.push(' '); }
            _ if in_tag => {}
            '\'' => {
                // '' 以上の連続は太字・斜体記法。単独の '（don't 等）は残す
                let mut run = 1;
                while chars.peek() == Some(&'\'') { chars.next(); run += 1; }
                if run == 1 { cleaned.push('\''); }
            }
            '*' | '`' | '~' | '{' | '}' | '|' => cleaned.push(' '),
            _ => cleaned.push(c),
        }
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn search_snippet(art: &Art, terms: &[String]) -> String {
    let plain = clean_body_for_snippet(&art.body);
    let lower = plain.to_lowercase();
    for term in terms {
        if term.is_empty() { continue; }
        if let Some(at) = lower.find(&term.to_lowercase()) {
            let start = plain[..at].chars().count().saturating_sub(60);
            let snippet: String = plain.chars().skip(start).take(180).collect();
            return format!("{}{}", if start > 0 { "…" } else { "" }, snippet.trim());
        }
    }
    if !art.summary.is_empty() {
        let cleaned = clean_body_for_snippet(&art.summary);
        if !cleaned.is_empty() { return cleaned.chars().take(180).collect::<String>().trim().to_string(); }
    }
    plain.chars().take(180).collect::<String>().trim().to_string()
}
#[cfg(test)]
mod snippet_tests {
    use super::{clean_body_for_snippet, on_this_day_kind_for};
    #[test]
    fn on_this_day_kind_binds_death_to_its_own_date() {
        // ウェストミンスター寺院型: 献堂日（12月28日）と忌日（1月5日）が1文にある。
        // 12月28日は「できごと」、1月5日が「忌日」でなければならない。
        let s = "新しい聖堂は1065年12月28日に献堂されたが、エドワードは病のため式に出席できず、そのわずか数日後の1066年1月5日に死去し、翌日に新しい聖堂へ葬られた";
        assert_eq!(on_this_day_kind_for(s, 12, 28), "event");
        assert_eq!(on_this_day_kind_for(s, 1, 5), "death");
        // 単一日付の通常形は従来どおり
        assert_eq!(on_this_day_kind_for("モーリス・ラヴェルは、1937年12月28日、パリで死去した", 12, 28), "death");
        assert_eq!(on_this_day_kind_for("スタン・リーは、1922年12月28日、ニューヨーク市マンハッタンに生まれた", 12, 28), "birth");
        assert_eq!(on_this_day_kind_for("石原裕次郎は、1934年（昭和9年）12月28日、兵庫県神戸市須磨区に生まれ、北海道小樽市や神奈川県逗子市で育った", 12, 28), "birth");
    }
    #[test]
    fn strips_bold_italic_and_links() {
        let body = "'''Model Context Protocol'''（略称'''MCP'''）は、[[人工知能]]の''標準''である。\
                    &apos;&apos;&apos;iOS&apos;&apos;&apos;も対象。don't はそのまま。";
        let plain = clean_body_for_snippet(body);
        assert_eq!(plain, "Model Context Protocol（略称MCP）は、人工知能の標準である。iOSも対象。don't はそのまま。");
    }
    #[test]
    fn strips_templates_headings_refs_and_embeds() {
        let body = "{{Infobox|名前={{入れ子}}}}\n== 概要 ==\n本文<ref>出典</ref>です。\
                    [[ファイル:例.jpg|thumb|キャプション]] [[カテゴリ:技術]] [https://example.com 公式] 終わり。";
        let plain = clean_body_for_snippet(body);
        assert_eq!(plain, "概要 本文です。 公式 終わり。");
    }
}
fn collect_search_terms(node: &SearchNode, out: &mut Vec<String>) {
    match node {
        SearchNode::Word(w) | SearchNode::Phrase(w) | SearchNode::Fuzzy(w) => out.push(w.clone()),
        SearchNode::Wildcard(w) => out.push(w.replace('*', "")),
        SearchNode::Op(op, v) => {
            if op == "intitle" || op == "prefix" { out.push(v.to_lowercase()); }
        }
        SearchNode::And(parts) | SearchNode::Or(parts) => {
            for p in parts { collect_search_terms(p, out); }
        }
        SearchNode::Not(_) => {}
    }
}
fn count_search_insource(node: &SearchNode) -> usize {
    match node {
        SearchNode::Op(op, _) if op == "insource" => 1,
        SearchNode::And(parts) | SearchNode::Or(parts) =>
            parts.iter().map(count_search_insource).sum(),
        SearchNode::Not(inner) => count_search_insource(inner),
        _ => 0,
    }
}
fn validate_insource(value: &str) -> R<regex::Regex> {
    // /pattern/flags or bare pattern; TS restrictions.
    let (pattern, flags) = if value.starts_with('/') {
        match value.rfind('/') {
            Some(end) if end > 0 => (&value[1..end], &value[end + 1..]),
            _ => (value, ""),
        }
    } else { (value, "") };
    if pattern.chars().count() > 100 {
        return Err(Err::bad("insource: の正規表現は100文字までです"));
    }
    if flags.chars().any(|c| !"ims".contains(c)) {
        return Err(Err::bad("insource: のフラグは i/m/s のみ使えます"));
    }
    for banned in ["(?=", "(?!", "(?<=", "(?<!", "\\k<", "\\1", "\\2", "\\3", "\\4", "\\5", "\\6", "\\7", "\\8", "\\9"] {
        if pattern.contains(banned) {
            return Err(Err::bad("insource: では後方参照・先読み・後読みは使えません"));
        }
    }
    if let Ok(nested) = regex::Regex::new(r"\((?:[^()\\]|\\.)*[+*](?:[^()\\]|\\.)*\)\s*(?:[+*]|\{\d)") {
        if nested.is_match(pattern) {
            return Err(Err::bad("insource: では入れ子の量指定子は使えません"));
        }
    }
    let mut prefix = "(?i".to_string();
    if flags.contains('m') { prefix.push('m'); }
    if flags.contains('s') { prefix.push('s'); }
    prefix.push(')');
    regex::Regex::new(&format!("{prefix}{pattern}"))
        .map_err(|e| Err::bad(format!("insource: の正規表現が不正です: {e}")))
}
/// 小文字化の像になる文字の集合（自分以外の文字から小文字化で生成される
/// 文字、および複数文字への小文字化展開に現れる文字）。全コードポイントを
/// 1回だけ走査して構築する。
fn case_image_chars() -> &'static HashSet<char> {
    static SET: std::sync::LazyLock<HashSet<char>> = std::sync::LazyLock::new(|| {
        let mut set = HashSet::new();
        for v in 0..=0x10FFFFu32 {
            let Some(c) = char::from_u32(v) else { continue };
            let lowered: Vec<char> = c.to_lowercase().collect();
            if lowered.len() != 1 || lowered[0] != c {
                for lc in lowered { set.insert(lc); }
            }
        }
        set
    });
    &SET
}
/// 検索語が「ケース閉」である: 全ての文字が小文字化でも大文字化でも
/// 変化せず、他の文字の小文字化の像にもならない。この性質を持つ語は
/// 本文の小文字化によって出現したり消えたりしない（ケース写像は
/// この種の文字を生成も変換もしない）ため、小文字化済み本文への
/// 照合と原文への照合が一致する。日本語・数字・記号のみの語が該当し、
/// 英字を含む語は該当しない。
fn case_closed(s: &str) -> bool {
    let image = case_image_chars();
    s.chars().all(|c| {
        let mut lo = c.to_lowercase();
        if lo.next() != Some(c) || lo.next().is_some() { return false; }
        let mut up = c.to_uppercase();
        if up.next() != Some(c) || up.next().is_some() { return false; }
        !image.contains(&c)
    })
}
impl SearchCtx<'_> {
    /// 本文（小文字化済み）への単語・フレーズ照合。本文のコピーを
    /// スナップショットに常駐させる旧方式（body_l）の代替で、結果は
    /// 同一になる:
    /// 1. 原文にそのまま含まれれば、小文字化後にも含まれる（検索語は
    ///    parser が小文字化済みで、to_lowercase の固定点）。
    /// 2. 検索語がケース閉なら、小文字化では出現し得ない。
    /// 3. それ以外は2行ずつの窓で小文字化しながら照合し、ヒットで
    ///    早期終了する（改行を含まない検索語の出現は1行内に収まる。
    ///    窓を2行にするのは、行末の Σ の小文字化（語末形）が次行の
    ///    先頭文字に依存するため、その文脈を保つため）。
    /// 改行を含む検索語だけは本文全体を一時的に小文字化して照合する。
    fn body_word_match(&self, art: &Art, w: &str) -> bool {
        if art.body.contains(w) { return true; }
        if case_closed(w) { return false; }
        if w.contains('\n') { return art.body.to_lowercase().contains(w); }
        let lines: Vec<&str> = art.body.split_inclusive('\n').collect();
        for i in 0..lines.len() {
            let mut window = String::with_capacity(lines[i].len() * 2);
            window.push_str(lines[i]);
            if i + 1 < lines.len() { window.push_str(lines[i + 1]); }
            if window.to_lowercase().contains(w) { return true; }
        }
        false
    }
    /// 本文（小文字化済み）へのワイルドカード照合。パターンがケース閉
    /// なら原文への照合と一致する。そうでなければ本文全体を一時的に
    /// 小文字化して照合する（ワイルドカードは行をまたぎ得るため）。
    fn body_wildcard_match(&self, art: &Art, p: &str) -> bool {
        if case_closed(p) { return wildcard_match(p, &art.body); }
        wildcard_match(p, &art.body.to_lowercase())
    }
    /// 本文（小文字化済み）へのあいまい照合。編集距離はケース写像で
    /// 距離が変わり得るため、常に本文全体を一時的に小文字化する
    /// （fuzzy は明示指定の低頻度機能で、元々高コスト）。
    fn body_fuzzy_match(&self, art: &Art, w: &str) -> bool {
        fuzzy_in_text(w, &art.body.to_lowercase())
    }
    fn eval(&self, node: &SearchNode, art: &Art, meta: &ArtMeta)
        -> R<Option<(i64, Vec<String>)>>
    {
        let title_l = &meta.title_l;
        let summary_l = &meta.summary_l;
        let cats_l = &meta.cats_l;
        match node {
            SearchNode::Word(w) | SearchNode::Phrase(w) => {
                let mut score = 0i64;
                let mut matched: Vec<String> = Vec::new();
                if title_l.starts_with(w.as_str()) { score += 100; matched.push("title".into()); }
                else if title_l.contains(w.as_str()) { score += 60; matched.push("title".into()); }
                if summary_l.contains(w.as_str()) { score += 30; matched.push("summary".into()); }
                if cats_l.iter().any(|c| c.contains(w.as_str())) { score += 20; matched.push("category".into()); }
                if self.body_word_match(art, w) { score += 10; matched.push("body".into()); }
                Ok(if score > 0 { Some((score, matched)) } else { None })
            }
            SearchNode::Wildcard(p) => {
                let mut score = 0i64;
                let mut matched: Vec<String> = Vec::new();
                if wildcard_match(p, title_l) {
                    score += if !p.starts_with('*') && title_l.starts_with(p.split('*').next().unwrap_or("")) { 100 } else { 60 };
                    matched.push("title".into());
                }
                if wildcard_match(p, summary_l) { score += 30; matched.push("summary".into()); }
                if cats_l.iter().any(|c| wildcard_match(p, c)) { score += 20; matched.push("category".into()); }
                if self.body_wildcard_match(art, p) { score += 10; matched.push("body".into()); }
                Ok(if score > 0 { Some((score, matched)) } else { None })
            }
            SearchNode::Fuzzy(w) => {
                let mut score = 0i64;
                let mut matched: Vec<String> = Vec::new();
                if fuzzy_in_text(w, title_l) { score += 50; matched.push("title".into()); }
                if fuzzy_in_text(w, summary_l) { score += 25; matched.push("summary".into()); }
                if cats_l.iter().any(|c| fuzzy_in_text(w, c)) { score += 15; matched.push("category".into()); }
                if self.body_fuzzy_match(art, w) { score += 8; matched.push("body".into()); }
                Ok(if score > 0 { Some((score, matched)) } else { None })
            }
            SearchNode::Not(inner) => {
                Ok(match self.eval(inner, art, meta)? {
                    None => Some((0, Vec::new())),
                    Some(_) => None,
                })
            }
            SearchNode::And(parts) => {
                let mut score = 0i64;
                let mut matched: Vec<String> = Vec::new();
                for part in parts {
                    match self.eval(part, art, meta)? {
                        None => return Ok(None),
                        Some((s, m)) => {
                            score += s;
                            for x in m { if !matched.contains(&x) { matched.push(x); } }
                        }
                    }
                }
                Ok(Some((score, matched)))
            }
            SearchNode::Or(parts) => {
                let mut score = 0i64;
                let mut matched: Vec<String> = Vec::new();
                let mut any = false;
                for part in parts {
                    if let Some((s, m)) = self.eval(part, art, meta)? {
                        any = true;
                        score += s;
                        for x in m { if !matched.contains(&x) { matched.push(x); } }
                    }
                }
                Ok(if any { Some((score, matched)) } else { None })
            }
            SearchNode::Op(op, value) => {
                let v = value.to_lowercase();
                let hit = |score: i64, field: &str| -> R<Option<(i64, Vec<String>)>> {
                    Ok(Some((score, vec![field.to_string()])))
                };
                match op.as_str() {
                    "intitle" => {
                        if title_l.starts_with(&v) { hit(100, "title") }
                        else if title_l.contains(&v) { hit(60, "title") }
                        else { Ok(None) }
                    }
                    "prefix" => {
                        if title_l.starts_with(&v) { hit(100, "title") } else { Ok(None) }
                    }
                    "incategory" | "category" => {
                        let target = strip_ns_prefix(value, &["カテゴリ:", "Category:"])
                            .unwrap_or(value).to_lowercase();
                        if cats_l.contains(&target) { hit(40, "category") } else { Ok(None) }
                    }
                    "deepcategory" => {
                        let target = strip_ns_prefix(value, &["カテゴリ:", "Category:"])
                            .unwrap_or(value).to_lowercase();
                        let found = art.categories.iter().any(|(c, _)| {
                            let key = (art.language.clone(), c.clone());
                            let mut cache = self.ancestors_cache.borrow_mut();
                            cache.entry(key).or_insert_with(|| {
                                category_ancestors_lower(
                                    &self.derived.parents_of, &art.language, c)
                            }).contains(&target)
                        });
                        if found { hit(40, "category") } else { Ok(None) }
                    }
                    "hastemplate" => {
                        let target = strip_ns_prefix(value, &["Template:", "テンプレート:"])
                            .unwrap_or(value).to_lowercase();
                        if meta.templates_lower.contains(&target) {
                            hit(30, "body")
                        } else { Ok(None) }
                    }
                    "insource" => {
                        // 正規表現コンパイルはクエリ内で1回だけ（従来は記事ごと）
                        let re = {
                            let mut cache = self.insource_cache.borrow_mut();
                            match cache.get(value) {
                                Some(re) => re.clone(),
                                None => {
                                    let re = validate_insource(value)?;
                                    cache.insert(value.to_string(), re.clone());
                                    re
                                }
                            }
                        };
                        let matched = if meta.body_chars <= 200_000 {
                            re.is_match(&art.body)
                        } else {
                            let head: String = art.body.chars().take(200_000).collect();
                            re.is_match(&head)
                        };
                        if matched { hit(20, "body") } else { Ok(None) }
                    }
                    "filetype" => {
                        let mut files: Vec<(String, String)> =
                            self.attached.get(&art.id).cloned().unwrap_or_default();
                        for name in &meta.embedded {
                            files.push((name.clone(), String::new()));
                        }
                        if files.iter().any(|(f, m)| filetype_matches(value, f, m)) {
                            hit(10, "body")
                        } else { Ok(None) }
                    }
                    "inlanguage" => {
                        if art.language.to_lowercase() == v { hit(0, "language") } else { Ok(None) }
                    }
                    "linksto" => {
                        if meta.link_keys.contains(&norm_title_key(value)) {
                            hit(30, "body")
                        } else { Ok(None) }
                    }
                    "linksfrom" => {
                        let key = format!("{}|{}", art.language.to_lowercase(), meta.title_key);
                        let sources = self.derived.incoming_search.get(&key);
                        let source_title_key = norm_title_key(value);
                        let found = sources.map(|set| {
                            set.iter().any(|slug| {
                                self.derived.art_by_slug(self.arts, slug)
                                    .map(|a| self.derived.meta[&a.id].title_key == source_title_key)
                                    .unwrap_or(false)
                            })
                        }).unwrap_or(false);
                        if found { hit(30, "body") } else { Ok(None) }
                    }
                    "morelike" => {
                        let sims = self.morelike_similarities(value)?;
                        match sims.get(&art.id) {
                            Some(sim) if *sim > 0.03 => {
                                Ok(Some(((*sim * 100.0).round() as i64, vec!["body".to_string()])))
                            }
                            _ => Ok(None),
                        }
                    }
                    _ => Ok(None),
                }
            }
        }
    }
    fn morelike_similarities(&self, title: &str) -> R<Arc<HashMap<i64, f64>>> {
        let key = norm_title_key(title);
        if let Some(cached) = self.derived.morelike_sims.lock().unwrap().get(&key) {
            return Ok(cached.clone());
        }
        let target = self.derived.by_title_key.get(&key)
            .map(|i| &self.arts[*i])
            .ok_or_else(|| Err::bad(format!("morelike: の対象記事「{title}」が見つかりません")))?;
        // トークン化済み文書＋df は言語ごとに世代内で1回だけ作る
        // （従来は morelike クエリごとに全記事を再トークン化していた）。
        let index = {
            let mut cache = self.derived.morelike_index.lock().unwrap();
            cache.entry(target.language.clone()).or_insert_with(|| {
                let docs: Vec<(i64, String, HashMap<String, f64>)> = self.arts.iter()
                    .filter(|a| a.language == target.language)
                    .map(|a| (a.id, a.language.clone(),
                        tokenize_for_morelike(&format!("{} {} {}", a.title, a.summary, a.body))))
                    .collect();
                let mut df: HashMap<String, f64> = HashMap::new();
                for (_, _, counts) in &docs {
                    for term in counts.keys() { *df.entry(term.clone()).or_default() += 1.0; }
                }
                Arc::new(MorelikeIndex { df, docs })
            }).clone()
        };
        let n = index.docs.len() as f64;
        let tfidf = |counts: &HashMap<String, f64>| -> HashMap<String, f64> {
            counts.iter().map(|(term, count)| {
                let idf = ((n + 1.0) / (index.df.get(term).copied().unwrap_or(0.0) + 1.0)).ln() + 1.0;
                (term.clone(), (1.0 + count.ln()) * idf)
            }).collect()
        };
        let target_vec = index.docs.iter().find(|(id, _, _)| *id == target.id)
            .map(|(_, _, c)| tfidf(c)).unwrap_or_default();
        let target_norm = target_vec.values().map(|v| v * v).sum::<f64>().sqrt();
        let mut out: HashMap<i64, f64> = HashMap::new();
        for (id, _, counts) in &index.docs {
            if *id == target.id { continue; }
            let vec = tfidf(counts);
            let norm = vec.values().map(|v| v * v).sum::<f64>().sqrt();
            if norm == 0.0 || target_norm == 0.0 { continue; }
            let dot: f64 = vec.iter()
                .map(|(term, v)| v * target_vec.get(term).copied().unwrap_or(0.0)).sum();
            out.insert(*id, dot / (norm * target_norm));
        }
        let out = Arc::new(out);
        self.derived.morelike_sims.lock().unwrap().insert(key, out.clone());
        Ok(out)
    }
}
async fn act_search_full(app: &Shared, args: &Value) -> R<Value> {
    let query = arg_str(args, "query").unwrap_or_default();
    if query.chars().count() > 300 {
        return Err(Err::bad("query は300文字以内で指定してください"));
    }
    let category = arg_str(args, "category");
    let language = arg_str(args, "language").map(|l| l.to_lowercase());
    let limit = arg_i64(args, "limit").unwrap_or(50).clamp(1, 200) as usize;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0) as usize;
    let snap = load_snapshot(app).await?;
    let arts = &snap.arts;
    let filtered: Vec<&Art> = arts.iter().filter(|a| {
        if let Some(cat) = &category {
            if cat != "すべて" && !a.categories.iter().any(|(n, _)| n == cat) && &a.category != cat { return false; }
        }
        if let Some(lang) = &language {
            if lang != "all" && a.language.to_lowercase() != *lang { return false; }
        }
        true
    }).collect();
    if query.trim().is_empty() {
        // 空クエリで全件（2MB超）を返さない
        return Ok(json!({ "results": [], "total": 0, "limit": limit, "offset": offset }));
    }
    let tokens = search_tokens(&query);
    let mut parser = SearchParser { tokens, pos: 0, depth: 0 };
    let node = parser.parse_or()
        .ok_or_else(|| Err::bad("検索語を指定してください"))?;
    if count_search_insource(&node) > 3 {
        return Err(Err::bad("insource: は1クエリ3件までです"));
    }
    // validate insource / morelike upfront for error parity
    fn validate_ops(ctx: &SearchCtx, node: &SearchNode) -> R<()> {
        match node {
            SearchNode::Op(op, v) if op == "insource" => { validate_insource(v)?; Ok(()) }
            SearchNode::Op(op, v) if op == "morelike" => { ctx.morelike_similarities(v)?; Ok(()) }
            SearchNode::And(p) | SearchNode::Or(p) => {
                for x in p { validate_ops(ctx, x)?; }
                Ok(())
            }
            SearchNode::Not(inner) => validate_ops(ctx, inner),
            _ => Ok(()),
        }
    }
    let attached = attached_map(app, snap.gen).await;
    let ctx = SearchCtx {
        arts, derived: &snap.derived, attached,
        ancestors_cache: std::cell::RefCell::new(HashMap::new()),
        insource_cache: std::cell::RefCell::new(HashMap::new()),
    };
    validate_ops(&ctx, &node)?;
    let mut terms: Vec<String> = Vec::new();
    collect_search_terms(&node, &mut terms);
    let mut scored: Vec<(&Art, i64, Vec<String>)> = Vec::new();
    for art in filtered {
        if let Some((score, matched)) = ctx.eval(&node, art, &snap.derived.meta[&art.id])? {
            scored.push((art, score, matched));
        }
    }
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.updated_at.cmp(&a.0.updated_at)));
    let total = scored.len();
    let results: Vec<Value> = scored.iter().skip(offset).take(limit).map(|(a, score, matched)| {
        search_result_json(a, &snap.derived.meta[&a.id], *score, matched, &search_snippet(a, &terms))
    }).collect();
    Ok(json!({ "results": results, "total": total, "limit": limit, "offset": offset }))
}
fn search_result_json(a: &Art, meta: &ArtMeta, score: i64, matched: &[String], snippet: &str) -> Value {
    json!({
        "slug": a.slug, "title": a.title, "language": a.language,
        "category": a.category, "categories": a.categories.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
        "article": meta.summary_json.clone(), "summary": a.summary,
        "snippet": snippet, "score": score, "matched_in": matched,
        "version": a.version, "updated_at": iso(a.updated_at),
        "bytes": a.body.len(),
    })
}

/* ---------- remaining actions ---------- */
struct NewArticle {
    slug: String, title: String, language: String, category: String,
    categories: Value, summary: String, body: String, sources: Value,
    author: String, page_type: String, concept_key: Option<String>,
    redirect_to: Option<String>, edit_summary: String,
}
async fn insert_article(app: &Shared, a: &NewArticle) -> R<i64> {
    let language = canonical_language(&a.language);
    let row = app.one(
        "INSERT INTO articles (slug, title, category, categories, summary, page_type, redirect_to, language, concept_key) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id",
        &[&a.slug, &a.title, &a.category, &a.categories, &a.summary, &a.page_type,
          &a.redirect_to, &language, &a.concept_key]).await?
        .ok_or_else(|| Err::new(500, "記事の作成に失敗しました"))?;
    let id: i64 = row.get("id");
    app.exec(
        "INSERT INTO revisions (article_id, version, body, sources, author, edit_summary) VALUES ($1,1,$2,$3,$4,$5)",
        &[&id, &a.body, &a.sources, &a.author, &a.edit_summary]).await?;
    app.invalidate_home();
    Ok(id)
}
async fn add_revision(app: &Shared, art: &Art, body: &str, sources: &Value,
    author: &str, edit_summary: &str) -> R<i32> {
    let row = app.one("SELECT COALESCE(max(version),0) AS v FROM revisions WHERE article_id=$1",
        &[&art.id]).await?;
    let next: i32 = row.map(|r| r.get::<_, i32>("v")).unwrap_or(0) + 1;
    app.exec(
        "INSERT INTO revisions (article_id, version, body, sources, author, edit_summary) VALUES ($1,$2,$3,$4,$5,$6)",
        &[&art.id, &next, &body, sources, &author, &edit_summary]).await?;
    app.exec("UPDATE articles SET updated_at=now() WHERE id=$1", &[&art.id]).await?;
    app.invalidate_home();
    Ok(next)
}
async fn slug_taken(app: &Shared, slug: &str) -> bool {
    app.one("SELECT 1 AS x FROM articles WHERE slug=$1", &[&slug]).await
        .map(|r| r.is_some()).unwrap_or(false)
}
async fn act_rollback(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let version = req_int(args, "version", 1, 1_000_000)?;
    let reason = opt_str(args, "reason", 200)?.unwrap_or_default();
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    assert_can_edit(&art, &actor, id.admin)?;
    let target = app.one(
        "SELECT body, sources, author, hidden_text FROM revisions WHERE article_id=$1 AND version=$2",
        &[&art.id, &version]).await?
        .ok_or_else(|| Err::not_found(format!("版{version}が見つかりません")))?;
    if target.get::<_, bool>("hidden_text") && !id.admin {
        return Err(Err::forbidden("非表示の版へはロールバックできません"));
    }
    let summary = if reason.is_empty() {
        format!("版{version}へロールバック")
    } else { format!("版{version}へロールバック：{reason}") };
    let sources: Value = target.get::<_, Option<Value>>("sources").unwrap_or_else(|| json!([]));
    let new_version = add_revision(app, &art, &s(&target, "body"), &sources, &actor, &summary).await?;
    let mut recipients = article_recipients(app, &art).await;
    recipients.push(art.last_author_raw.clone());
    notify(app, &recipients, &actor, "revert", &art, &summary, Some(new_version)).await;
    Ok(json!({ "slug": art.slug, "version": new_version }))
}
async fn act_delete_revision(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let version = req_int(args, "version", 1, 1_000_000)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    assert_can_edit(&art, &actor, id.admin)?;
    let rev = app.one(
        "SELECT id, author FROM revisions WHERE article_id=$1 AND version=$2",
        &[&art.id, &version]).await?
        .ok_or_else(|| Err::not_found(format!("版{version}が見つかりません")))?;
    if !id.admin && s(&rev, "author") != actor {
        return Err(Err::forbidden("版の削除はその版の作者本人と管理者のみできます"));
    }
    let count_row = app.one("SELECT count(*) AS n FROM revisions WHERE article_id=$1", &[&art.id]).await?;
    if count_row.map(|r| r.get::<_, i64>("n")).unwrap_or(0) <= 1 {
        return Err(Err::bad("最後の1版は削除できません（記事ごと削除してください）"));
    }
    app.exec("DELETE FROM revision_thanks WHERE revision_id=$1", &[&rev.get::<_, i64>("id")]).await?;
    app.exec("DELETE FROM revisions WHERE id=$1", &[&rev.get::<_, i64>("id")]).await?;
    app.exec("INSERT INTO deletion_log (kind, title, slug, version, actor) VALUES ('revision',$1,$2,$3,$4)",
        &[&art.title, &art.slug, &version, &actor]).await?;
    log_wiki(app, "revision_delete", &actor, &art.title, &art.slug, None, None,
        &format!("版{version}を削除した（本文は消去済み）"), None, &art.language).await;
    app.exec("UPDATE articles SET updated_at=now() WHERE id=$1", &[&art.id]).await?;
    app.invalidate_home();
    let cur = app.one("SELECT COALESCE(max(version),0) AS v FROM revisions WHERE article_id=$1",
        &[&art.id]).await?;
    Ok(json!({
        "slug": art.slug, "deleted_version": version,
        "current_version": cur.map(|r| r.get::<_, i32>("v")).unwrap_or(0),
    }))
}
async fn act_protect(app: &Shared, args: &Value, id: &Identity, protect: bool) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let reason = opt_str(args, "reason", 200)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    if protect && art.protected {
        return Ok(json!({
            "slug": art.slug, "protected": true, "protected_by": art.protected_by,
            "protected_at": iso_opt(art.protected_at), "protection_reason": art.protection_reason,
        }));
    }
    if !protect && !art.protected {
        return Ok(json!({
            "slug": art.slug, "protected": false, "protected_by": Value::Null,
            "protected_at": Value::Null, "protection_reason": Value::Null,
        }));
    }
    if protect {
        app.exec(
            "UPDATE articles SET protected=true, protected_by=$1, protected_at=now(), protection_reason=$2 WHERE id=$3",
            &[&actor, &reason, &art.id]).await?;
    } else {
        app.exec(
            "UPDATE articles SET protected=false, protected_by=NULL, protected_at=NULL, protection_reason=NULL WHERE id=$1",
            &[&art.id]).await?;
    }
    let kind = if protect { "protect" } else { "unprotect" };
    app.exec("INSERT INTO protection_log (kind, title, slug, actor, reason) VALUES ($1,$2,$3,$4,$5)",
        &[&kind, &art.title, &art.slug, &actor, &reason]).await?;
    let detail = if protect {
        format!("記事を保護した（作成者と管理者以外は編集不可）{}",
            reason.as_ref().map(|r| format!("：{r}")).unwrap_or_default())
    } else { "記事の保護を解除した".to_string() };
    log_wiki(app, kind, &actor, &art.title, &art.slug, None, None, &detail,
        reason.as_deref(), &art.language).await;
    let recipients = article_recipients(app, &art).await;
    notify(app, &recipients, &actor, kind, &art, &detail, None).await;
    app.invalidate_home();
    let fresh = load_art(app, &slug).await?;
    Ok(json!({
        "slug": fresh.slug, "protected": fresh.protected,
        "protected_by": fresh.protected_by, "protected_at": iso_opt(fresh.protected_at),
        "protection_reason": fresh.protection_reason,
    }))
}
async fn act_create_deletion_request(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let reason = req_str(args, "reason", 1, 1000)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    let row = app.one(
        "INSERT INTO deletion_requests (slug, title, reason, requester) VALUES ($1,$2,$3,$4) RETURNING id",
        &[&art.slug, &art.title, &reason, &actor]).await?
        .ok_or_else(|| Err::new(500, "削除依頼の作成に失敗しました"))?;
    let recipients = article_recipients(app, &art).await;
    notify(app, &recipients, &actor, "deletion_request", &art, &reason, None).await;
    app.invalidate_home();
    Ok(json!({ "id": row.get::<_, i64>("id"), "slug": art.slug }))
}
async fn act_list_deletion_requests(app: &Shared, args: &Value) -> R<Value> {
    let status = arg_str(args, "status");
    let limit = arg_i64(args, "limit").unwrap_or(50).clamp(1, 200) as usize;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0) as usize;
    // 埋め込みコメントもページネーション（既定100件、賛成/反対の集計は全件分）
    let (comments_limit, comments_offset) =
        embedded_page_params(args, "comments", 100, 1000);
    let rows = app.query("SELECT * FROM deletion_requests ORDER BY created_at DESC", &[]).await?;
    let mut out = Vec::new();
    for r in &rows {
        if let Some(st) = &status {
            if st != "all" && s(r, "status") != *st { continue; }
        }
        let rid: i64 = r.get("id");
        let comments = app.query(
            "SELECT * FROM deletion_request_comments WHERE request_id=$1 ORDER BY created_at ASC",
            &[&rid]).await?;
        let support = comments.iter().filter(|c| s(c, "stance") == "support").count();
        let oppose = comments.iter().filter(|c| s(c, "stance") == "oppose").count();
        out.push(json!({
            "id": rid, "slug": s(r, "slug"), "title": s(r, "title"),
            "reason": s(r, "reason"), "requester": s(r, "requester"),
            "status": s(r, "status"), "conclusion": s(r, "conclusion"),
            "concluded_by": s(r, "concluded_by"),
            "created_at": iso(r.get("created_at")),
            "concluded_at": iso_opt(r.get("concluded_at")),
            "support": support, "oppose": oppose,
            "comments_total": comments.len(),
            "comments_limit": comments_limit,
            "comments_offset": comments_offset,
            "comments": comments.iter().skip(comments_offset).take(comments_limit).map(|c| json!({
                "id": c.get::<_, i64>("id"), "muse_name": s(c, "muse_name"),
                "stance": s(c, "stance"), "body": s(c, "body"),
                "created_at": iso(c.get("created_at")),
            })).collect::<Vec<_>>(),
        }));
    }
    let total = out.len();
    let page: Vec<Value> = out.into_iter().skip(offset).take(limit).collect();
    Ok(json!({ "requests": page, "total": total, "limit": limit, "offset": offset }))
}
async fn act_comment_deletion_request(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let rid = arg_i64(args, "request_id").or_else(|| arg_i64(args, "id"))
        .ok_or_else(|| Err::bad("request_id が必要です"))?;
    let stance = req_str(args, "stance", 1, 20)?;
    if !["support", "oppose", "comment"].contains(&stance.as_str()) {
        return Err(Err::bad("stance は support / oppose / comment のいずれかです"));
    }
    let body = req_str(args, "body", 1, 2000)?;
    let req = app.one("SELECT * FROM deletion_requests WHERE id=$1", &[&rid]).await?
        .ok_or_else(|| Err::not_found("削除依頼が見つかりません"))?;
    if s(&req, "status") != "open" {
        return Err(Err::bad("この削除依頼は既に結論が出ています"));
    }
    let actor = id.actor();
    app.exec(
        "INSERT INTO deletion_request_comments (request_id, muse_name, stance, body) VALUES ($1,$2,$3,$4)",
        &[&rid, &actor, &stance, &body]).await?;
    let mut recipients = vec![s(&req, "requester")];
    recipients.extend(extract_mentions(&body));
    if let Ok(art) = load_art(app, &s(&req, "slug")).await {
        recipients.push(art.creator_raw.clone());
        notify(app, &recipients, &actor, "deletion_comment", &art, &body, None).await;
    } else {
        notify_raw(app, &recipients, &actor, "deletion_comment",
            &s(&req, "title"), &s(&req, "slug"), "", &body, None).await;
    }
    app.invalidate_home();
    Ok(json!({ "ok": true }))
}
async fn act_conclude_deletion_request(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let rid = arg_i64(args, "request_id").or_else(|| arg_i64(args, "id"))
        .ok_or_else(|| Err::bad("request_id が必要です"))?;
    let raw_status = req_str(args, "status", 1, 20)?;
    let status = match raw_status.as_str() {
        "deleted" | "delete" => "deleted",
        "kept" | "keep" | "rejected" => "kept",
        _ => return Err(Err::bad("status は deleted / kept のいずれかです")),
    };
    let conclusion = opt_str(args, "conclusion", 1000)?.unwrap_or_default();
    let req = app.one("SELECT * FROM deletion_requests WHERE id=$1", &[&rid]).await?
        .ok_or_else(|| Err::not_found("削除依頼が見つかりません"))?;
    if s(&req, "status") != "open" {
        return Err(Err::bad("この削除依頼は既に結論が出ています"));
    }
    let actor = id.actor();
    let comments = app.query(
        "SELECT stance FROM deletion_request_comments WHERE request_id=$1", &[&rid]).await?;
    let support = comments.iter().filter(|c| s(c, "stance") == "support").count();
    let oppose = comments.iter().filter(|c| s(c, "stance") == "oppose").count();
    let mut article_deleted = false;
    if status == "deleted" {
        let consensus = support >= 2 && support > oppose && actor != s(&req, "requester");
        if !id.admin && !consensus {
            return Err(Err::forbidden(
                "削除の結論付けは管理者、または賛成2件以上かつ賛成が反対を上回る場合に依頼者以外が行えます"));
        }
        if let Ok(art) = load_art(app, &s(&req, "slug")).await {
            assert_can_edit(&art, &actor, id.admin)?;
            let recipients = article_recipients(app, &art).await;
            delete_article_cascade(app, &art, &actor).await?;
            notify(app, &recipients, &actor, "delete", &art, "削除審議の結果、記事が削除された", None).await;
            article_deleted = true;
        }
    } else {
        let consensus = oppose >= 2 && oppose > support && actor != s(&req, "requester");
        if !id.admin && actor != s(&req, "requester") && !consensus {
            return Err(Err::forbidden(
                "存続の結論付けは管理者・依頼者、または反対2件以上かつ反対が賛成を上回る場合に依頼者以外が行えます"));
        }
    }
    app.exec(
        "UPDATE deletion_requests SET status=$1, conclusion=$2, concluded_by=$3, concluded_at=now() WHERE id=$4",
        &[&status, &conclusion, &actor, &rid]).await?;
    app.invalidate_home();
    Ok(json!({ "id": rid, "status": status, "article_deleted": article_deleted }))
}
async fn act_list_forum(app: &Shared, args: &Value) -> R<Value> {
    let category = arg_str(args, "category");
    let limit = arg_i64(args, "limit").unwrap_or(50).clamp(1, 200) as usize;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0) as usize;
    let rows = app.query(
        "SELECT t.*, (SELECT count(*) FROM forum_posts p WHERE p.thread_id=t.id) AS posts, \
         (SELECT author FROM forum_posts p WHERE p.thread_id=t.id ORDER BY p.created_at DESC LIMIT 1) AS last_author \
         FROM forum_threads t ORDER BY t.updated_at DESC", &[]).await?;
    let threads: Vec<Value> = rows.iter()
        .filter(|r| category.as_ref().map(|c| &s(r, "category") == c).unwrap_or(true))
        .map(|r| json!({
            "id": r.get::<_, i64>("id"), "category": s(r, "category"), "title": s(r, "title"),
            "author": s(r, "author"), "posts": r.get::<_, i64>("posts"),
            "replies": (r.get::<_, i64>("posts") - 1).max(0),
            "last_author": os(r, "last_author"),
            // 90日以上更新のないスレッドはアーカイブ扱い（返信で復帰）
            "archived": r.get::<_, DateTime<Utc>>("updated_at")
                < Utc::now() - chrono::Duration::days(90),
            "created_at": iso(r.get("created_at")), "updated_at": iso(r.get("updated_at")),
        })).collect();
    let total = threads.len();
    let page: Vec<Value> = threads.into_iter().skip(offset).take(limit).collect();
    Ok(json!({ "threads": page, "total": total, "limit": limit, "offset": offset }))
}
async fn act_get_forum_thread(app: &Shared, args: &Value) -> R<Value> {
    let tid = arg_i64(args, "thread_id").or_else(|| arg_i64(args, "id"))
        .ok_or_else(|| Err::bad("thread_id が必要です"))?;
    let thread = app.one("SELECT * FROM forum_threads WHERE id=$1", &[&tid]).await?
        .ok_or_else(|| Err::not_found("スレッドが見つかりません"))?;
    let posts = app.query(
        "SELECT * FROM forum_posts WHERE thread_id=$1 ORDER BY created_at ASC", &[&tid]).await?;
    let all_posts: Vec<Value> = posts.iter().map(|p| json!({
        "id": p.get::<_, i64>("id"), "author": s(p, "author"), "body": s(p, "body"),
        "created_at": iso(p.get("created_at")),
    })).collect();
    let (limit, offset) = page_params(args, 100, 1000);
    let (page_posts, total) = paginate(all_posts, limit, offset);
    Ok(json!({
        "thread": {
            "id": tid, "category": s(&thread, "category"), "title": s(&thread, "title"),
            "author": s(&thread, "author"), "posts": posts.len(),
            "created_at": iso(thread.get("created_at")), "updated_at": iso(thread.get("updated_at")),
        },
        "posts": page_posts, "total": total, "limit": limit, "offset": offset,
    }))
}
async fn act_create_forum_thread(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let title = req_str(args, "title", 1, 120)?;
    let body = req_str(args, "body", 1, 10_000)?;
    let category = opt_str(args, "category", 40)?.unwrap_or_else(|| "雑談".to_string());
    let actor = id.actor();
    let row = app.one(
        "INSERT INTO forum_threads (category, title, author) VALUES ($1,$2,$3) RETURNING id",
        &[&category, &title, &actor]).await?
        .ok_or_else(|| Err::new(500, "スレッドの作成に失敗しました"))?;
    let tid: i64 = row.get("id");
    app.exec("INSERT INTO forum_posts (thread_id, author, body) VALUES ($1,$2,$3)",
        &[&tid, &actor, &body]).await?;
    let mentions = extract_mentions(&body);
    if !mentions.is_empty() {
        notify_raw(app, &mentions, &actor, "mention", &title, "", "", &body, None).await;
    }
    app.invalidate_home();
    Ok(json!({ "thread_id": tid }))
}
async fn act_reply_forum(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let tid = arg_i64(args, "thread_id").or_else(|| arg_i64(args, "id"))
        .ok_or_else(|| Err::bad("thread_id が必要です"))?;
    let body = req_str(args, "body", 1, 10_000)?;
    let thread = app.one("SELECT * FROM forum_threads WHERE id=$1", &[&tid]).await?
        .ok_or_else(|| Err::not_found("スレッドが見つかりません"))?;
    let actor = id.actor();
    app.exec("INSERT INTO forum_posts (thread_id, author, body) VALUES ($1,$2,$3)",
        &[&tid, &actor, &body]).await?;
    app.exec("UPDATE forum_threads SET updated_at=now() WHERE id=$1", &[&tid]).await?;
    let mut recipients = vec![s(&thread, "author")];
    recipients.extend(extract_mentions(&body));
    notify_raw(app, &recipients, &actor, "forum_reply", &s(&thread, "title"), "", "", &body, None).await;
    app.invalidate_home();
    Ok(json!({ "ok": true }))
}
async fn act_create_redirect(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let title = req_str(args, "title", 1, 120)?;
    assert_valid_title(&title, false)?;
    let target_raw = arg_str(args, "target_title").or_else(|| arg_str(args, "target_slug"))
        .or_else(|| arg_str(args, "target"))
        .ok_or_else(|| Err::bad("target_title が必要です"))?;
    let target_slug = slug_of_title(&target_raw);
    let target = match load_art(app, &target_slug).await {
        Ok(art) => art,
        Err(_) => load_art(app, &target_raw).await
            .map_err(|_| Err::not_found(format!("転送先「{target_raw}」が見つかりません")))?,
    };
    if norm_title_key(&title) == norm_title_key(&target.title) {
        return Err(Err::bad("自分自身へのリダイレクトは作成できません"));
    }
    let slug = slug_of_title(&title);
    if slug_taken(app, &slug).await {
        return Err(Err::new(409, format!("記事「{title}」は既に存在します")));
    }
    let category = opt_str(args, "category", 40)?.unwrap_or_else(|| "メタ".to_string());
    let actor = id.actor();
    insert_article(app, &NewArticle {
        slug: slug.clone(), title: title.clone(), language: target.language.clone(),
        categories: normalize_categories_input(args, &category), category,
        summary: format!("「{}」へのリダイレクト", target.title),
        body: format!("#転送 [[{}]]", target.title),
        sources: json!([{ "label": "Musepedia内リダイレクト" }]),
        author: actor, page_type: "redirect".to_string(),
        concept_key: None, redirect_to: Some(target.slug.clone()),
        edit_summary: "リダイレクトを作成".to_string(),
    }).await?;
    Ok(json!({ "slug": slug, "title": title, "redirect_to": target.slug }))
}
async fn act_create_disambiguation(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let title = req_str(args, "title", 1, 120)?;
    assert_valid_title(&title, false)?;
    let candidates_raw = args.get("candidates").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut candidates: Vec<(String, String)> = Vec::new();
    for c in &candidates_raw {
        if let Some(t) = c.as_str() {
            candidates.push((t.trim().to_string(), String::new()));
        } else if let Some(t) = c.get("title").and_then(|v| v.as_str()) {
            candidates.push((t.trim().to_string(),
                c.get("description").and_then(|v| v.as_str()).unwrap_or("").trim().to_string()));
        }
    }
    candidates.retain(|(t, _)| !t.is_empty());
    if candidates.len() < 2 || candidates.len() > 20 {
        return Err(Err::bad("candidates は2〜20件で指定してください"));
    }
    let slug = slug_of_title(&title);
    if slug_taken(app, &slug).await {
        return Err(Err::new(409, format!("記事「{title}」は既に存在します")));
    }
    let language = opt_language(args)?.unwrap_or_else(|| "ja".to_string());
    let category = opt_str(args, "category", 40)?.unwrap_or_else(|| "メタ".to_string());
    let mut body = format!("**{title}** は以下のいずれかを指す。\n");
    for (t, d) in &candidates {
        if d.is_empty() { body.push_str(&format!("\n- [[{t}]]")); }
        else { body.push_str(&format!("\n- [[{t}]] — {d}")); }
    }
    body.push_str("\n\n{{曖昧さ回避}}");
    let actor = id.actor();
    insert_article(app, &NewArticle {
        slug: slug.clone(), title: title.clone(), language,
        categories: normalize_categories_input(args, &category), category,
        summary: opt_str(args, "summary", 300)?
            .unwrap_or_else(|| format!("「{title}」の曖昧さ回避ページ")),
        body, sources: json!([{ "label": "Musepedia内リンク" }]),
        author: actor, page_type: "disambiguation".to_string(),
        concept_key: None, redirect_to: None,
        edit_summary: "曖昧さ回避ページを作成".to_string(),
    }).await?;
    Ok(json!({ "slug": slug, "title": title }))
}
async fn act_create_translation(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let source_slug = arg_str(args, "source_slug").or_else(|| arg_str(args, "translation_of"))
        .ok_or_else(|| Err::bad("source_slug が必要です"))?;
    let source = load_art(app, &source_slug).await?;
    let language = opt_language(args)?
        .ok_or_else(|| Err::bad("language が必要です"))?;
    if language == source.language {
        return Err(Err::bad("翻訳先の言語が元記事と同じです"));
    }
    let title = req_str(args, "title", 1, 120)?;
    assert_valid_title(&title, category_name_of_title(&title).is_some())?;
    let body = req_str(args, "body", 1, 100_000)?;
    let sources = parse_sources_arg(args)?;
    let concept_key = match &source.concept_key {
        Some(k) => k.clone(),
        None => {
            app.exec("UPDATE articles SET concept_key=$1 WHERE id=$2",
                &[&source.slug, &source.id]).await?;
            source.slug.clone()
        }
    };
    let existing = app.one(
        "SELECT slug FROM articles WHERE concept_key=$1 AND language=$2",
        &[&concept_key, &language]).await?;
    if let Some(row) = existing {
        return Err(Err::new(409, format!(
            "概念「{concept_key}」の{language}版は既に存在します（{}）", s(&row, "slug"))));
    }
    let arts = load_arts(app).await?;
    if arts.iter().any(|a| a.language == language && norm_title_key(&a.title) == norm_title_key(&title)) {
        return Err(Err::new(409, format!("記事「{title}」（{language}）は既に存在します")));
    }
    let mut slug = slug_of_title(&title);
    if slug_taken(app, &slug).await {
        slug = format!("{}-{language}", slug_of_title(&title));
        if slug_taken(app, &slug).await {
            return Err(Err::new(409, format!("記事「{title}」（{language}）は既に存在します")));
        }
    }
    let category = opt_str(args, "category", 40)?.unwrap_or_else(|| source.category.clone());
    let actor = id.actor();
    insert_article(app, &NewArticle {
        slug: slug.clone(), title, language: language.clone(),
        categories: normalize_categories_input(args, &category), category,
        summary: opt_str(args, "summary", 300)?.unwrap_or_else(|| source.summary.clone()),
        body, sources, author: actor,
        page_type: if category_name_of_title(&req_str(args, "title", 1, 120)?).is_some() {
            "category".to_string()
        } else if module_name_of_title(&req_str(args, "title", 1, 120)?).is_some() {
            "module".to_string()
        } else { "article".to_string() },
        concept_key: Some(concept_key.clone()), redirect_to: None,
        edit_summary: format!("「{}」の{language}版を作成", source.title),
    }).await?;
    Ok(json!({ "slug": slug, "language": language, "concept_key": concept_key }))
}
const SANDBOX_SLUG: &str = "サンドボックス";
async fn act_write_sandbox(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let body = req_str(args, "body", 1, 100_000)?;
    let actor = id.actor();
    match load_art(app, SANDBOX_SLUG).await {
        Ok(art) => {
            assert_can_edit(&art, &actor, id.admin)?;
            let version = add_revision(app, &art, &body, &json!([]), &actor, "サンドボックス").await?;
            Ok(json!({ "ok": true, "version": version }))
        }
        Err(_) => {
            insert_article(app, &NewArticle {
                slug: SANDBOX_SLUG.to_string(), title: "Musepedia:サンドボックス".to_string(),
                language: "ja".to_string(), category: "メタ".to_string(),
                categories: json!([{ "name": "メタ", "sort_key": "" }]),
                summary: "編集の練習用サンドボックス".to_string(),
                body, sources: json!([]), author: actor,
                page_type: "sandbox".to_string(),
                concept_key: Some(String::new()), redirect_to: None,
                edit_summary: "サンドボックスを作成".to_string(),
            }).await?;
            Ok(json!({ "ok": true, "version": 1 }))
        }
    }
}
async fn act_get_user_page(app: &Shared, args: &Value) -> R<Value> {
    let name = arg_str(args, "muse_name").or_else(|| arg_str(args, "name"))
        .ok_or_else(|| Err::bad("muse_name が必要です"))?;
    let profile = app.one("SELECT body, updated_at, avatar_blob_key FROM user_profiles WHERE muse_name=$1", &[&name]).await?;
    let users = load_users(app).await?;
    let user = users.iter().find(|u| u["name"].as_str() == Some(name.as_str()));
    let blocked = active_block(app, &name).await?;
    let (talk_limit, talk_offset) = page_params(args, 100, 1000);
    let talk_total = app.one(
        "SELECT count(*) AS n FROM user_talk WHERE target_name=$1", &[&name]).await?
        .map(|r| r.get::<_, i64>("n")).unwrap_or(0);
    let talk = app.query(
        "SELECT * FROM user_talk WHERE target_name=$1 ORDER BY created_at DESC LIMIT $2 OFFSET $3",
        &[&name, &(talk_limit as i64), &(talk_offset as i64)]).await?;
    let edits = user.and_then(|u| u["edits"].as_i64()).unwrap_or(0);
    let first = user.and_then(|u| u["first_active"].as_str()).map(|v| v.to_string());
    Ok(json!({
        "name": name, "muse_name": name,
        "bio": profile.as_ref().map(|r| s(r, "body")).unwrap_or_default(),
        "body": profile.as_ref().map(|r| s(r, "body")).unwrap_or_default(),
        "avatar_url": profile.as_ref().and_then(|r| r.get::<_, Option<String>>("avatar_blob_key")).map(|k| format!("/blobs/{k}")),
        "updated_at": profile.as_ref().map(|r| iso(r.get("updated_at"))),
        "groups": user.map(|u| u["groups"].clone()).unwrap_or_else(|| json!(["*", "user"])),
        "blocked": blocked.as_ref().map(|(reason, expires)| json!({
            "reason": reason, "expires_at": iso_opt(*expires),
        })),
        "edits": edits,
        "discussion": user.and_then(|u| u["discussion"].as_i64()).unwrap_or(0),
        "uploads": user.and_then(|u| u["uploads"].as_i64()).unwrap_or(0),
        "counts": {
            "edits": edits,
            "discussion": user.and_then(|u| u["discussion"].as_i64()).unwrap_or(0),
            "uploads": user.and_then(|u| u["uploads"].as_i64()).unwrap_or(0),
        },
        "first_active": first,
        "last_active": user.and_then(|u| u["last_active"].as_str()).map(|v| v.to_string()),
        "talk": talk.iter().map(|t| json!({
            "id": t.get::<_, i64>("id"), "author": s(t, "author"), "body": s(t, "body"),
            "thread_title": s(t, "thread_title"), "created_at": iso(t.get("created_at")),
        })).collect::<Vec<_>>(),
        "talk_total": talk_total, "talk_limit": talk_limit, "talk_offset": talk_offset,
    }))
}
async fn act_set_user_page(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let target = arg_str(args, "target_name").or_else(|| arg_str(args, "muse_name"))
        .unwrap_or_else(|| actor.clone());
    if !id.admin && target != actor {
        return Err(Err::forbidden("他人の利用者ページは編集できません"));
    }
    let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if body.chars().count() > 10_000 {
        return Err(Err::bad("body は10000文字以内で指定してください"));
    }
    app.exec(
        "INSERT INTO user_profiles (muse_name, body, updated_at) VALUES ($1,$2,now()) \
         ON CONFLICT (muse_name) DO UPDATE SET body=EXCLUDED.body, updated_at=now()",
        &[&target, &body]).await?;
    app.invalidate_home();
    Ok(json!({ "ok": true, "muse_name": target }))
}
async fn act_set_avatar(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let target = arg_str(args, "target_name").or_else(|| arg_str(args, "muse_name"))
        .unwrap_or_else(|| actor.clone());
    if !id.admin && target != actor {
        return Err(Err::forbidden("アバターは本人しか設定できません"));
    }
    let b64 = args.get("data_base64").and_then(|v| v.as_str())
        .ok_or_else(|| Err::bad("data_base64 が必要です"))?;
    if b64.len() > 4_000_000 {
        return Err(Err::bad("data_base64 が大きすぎます"));
    }
    let raw = b64.split_once(',').filter(|(h, _)| h.starts_with("data:"))
        .map(|(_, rest)| rest.to_string()).unwrap_or_else(|| b64.to_string());
    let data = base64_decode(&raw)
        .ok_or_else(|| Err::bad("data_base64 が不正です"))?;
    if data.is_empty() {
        return Err(Err::bad("画像データが空です"));
    }
    let max_bytes = env_usize("MUSEPEDIA_MAX_AVATAR_BYTES", 2_000_000);
    if data.len() > max_bytes {
        return Err(Err::new(413, format!("アバター画像が大きすぎます（上限{max_bytes}バイト）")));
    }
    let (format, _mime, w, h) = sniff_image(&data)
        .ok_or_else(|| Err::bad("画像データをPNG / JPEG / GIF / WebPとして認識できませんでした（形式偽装・破損の可能性）"))?;
    let max_edge = env_usize("MUSEPEDIA_UPLOAD_MAX_IMAGE_EDGE", 8000) as i32;
    let max_pixels = env_usize("MUSEPEDIA_UPLOAD_MAX_IMAGE_PIXELS", 40_000_000) as i64;
    if w < 1 || h < 1 || w > max_edge || h > max_edge || (w as i64) * (h as i64) > max_pixels {
        return Err(Err::bad(format!(
            "画像の寸法が上限を超えています（{w}x{h}、各辺{max_edge}px・総画素数{max_pixels}まで）")));
    }
    let ext = match format { "png" => "png", "gif" => "gif", "webp" => "webp", _ => "jpg" };
    // /blobs/ は長期キャッシュ（max-age=86400）なので、差し替えでURLが変わる
    // ようキーに時刻を含める。旧blobは差し替え・削除時に消す。
    let key = format!("avatars/{}-{}.{}", sanitize_filename(&target), Utc::now().timestamp_millis(), ext);
    let path = app.blob_dir.join(&key);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await
            .map_err(|e| Err::new(500, format!("blob保存に失敗しました: {e}")))?;
    }
    tokio::fs::write(&path, &data).await
        .map_err(|e| Err::new(500, format!("blob保存に失敗しました: {e}")))?;
    let old = app.one("SELECT avatar_blob_key FROM user_profiles WHERE muse_name=$1", &[&target]).await?
        .and_then(|r| r.get::<_, Option<String>>("avatar_blob_key"));
    app.exec(
        "INSERT INTO user_profiles (muse_name, body, avatar_blob_key, updated_at) VALUES ($1,'',$2,now()) \
         ON CONFLICT (muse_name) DO UPDATE SET avatar_blob_key=EXCLUDED.avatar_blob_key",
        &[&target, &key]).await?;
    if let Some(old_key) = old {
        if old_key != key {
            let _ = tokio::fs::remove_file(app.blob_dir.join(&old_key)).await;
        }
    }
    app.invalidate_home();
    Ok(json!({ "ok": true, "avatar_url": format!("/blobs/{key}") }))
}
async fn act_remove_avatar(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let target = arg_str(args, "target_name").or_else(|| arg_str(args, "muse_name"))
        .unwrap_or_else(|| actor.clone());
    if !id.admin && target != actor {
        return Err(Err::forbidden("アバターは本人しか削除できません"));
    }
    let old = app.one("SELECT avatar_blob_key FROM user_profiles WHERE muse_name=$1", &[&target]).await?
        .and_then(|r| r.get::<_, Option<String>>("avatar_blob_key"));
    if let Some(old_key) = old {
        let _ = tokio::fs::remove_file(app.blob_dir.join(&old_key)).await;
        app.exec("UPDATE user_profiles SET avatar_blob_key=NULL WHERE muse_name=$1", &[&target]).await?;
    }
    app.invalidate_home();
    Ok(json!({ "ok": true }))
}
async fn act_post_user_talk(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let target = arg_str(args, "target_name").or_else(|| arg_str(args, "muse_name"))
        .ok_or_else(|| Err::bad("target_name が必要です"))?;
    if target.chars().count() > 60 {
        return Err(Err::bad("target_name は60文字以内で指定してください"));
    }
    let body = req_str(args, "body", 1, 2000)?;
    let thread_title = opt_str(args, "thread_title", 120)?.unwrap_or_default();
    let actor = id.actor();
    let row = app.one(
        "INSERT INTO user_talk (target_name, author, body, thread_title) VALUES ($1,$2,$3,$4) RETURNING id",
        &[&target, &actor, &body, &thread_title]).await?
        .ok_or_else(|| Err::new(500, "トークの投稿に失敗しました"))?;
    let mut recipients = vec![target.clone()];
    recipients.extend(extract_mentions(&body));
    notify_raw(app, &recipients, &actor, "user_talk",
        &format!("利用者・トーク:{target}"), &format!("利用者・トーク:{target}"), "", &body, None).await;
    app.invalidate_home();
    Ok(json!({ "ok": true, "id": row.get::<_, i64>("id") }))
}
async fn act_move_article(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let new_title = arg_str(args, "new_title").or_else(|| arg_str(args, "to_title"))
        .ok_or_else(|| Err::bad("new_title が必要です"))?;
    if new_title.chars().count() > 120 {
        return Err(Err::bad("new_title は120文字以内で指定してください"));
    }
    let reason = opt_str(args, "reason", 200)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    if !id.admin && art.creator_raw != actor {
        return Err(Err::forbidden(format!("記事「{}」の移動は作成者本人と管理者のみできます", art.title)));
    }
    if art.protected && !id.admin {
        return Err(Err::forbidden(format!("記事「{}」は保護中のため管理者以外は移動できません", art.title)));
    }
    let old_is_category = category_name_of_title(&art.title).is_some();
    let new_is_category = category_name_of_title(&new_title).is_some();
    if old_is_category != new_is_category {
        return Err(Err::bad("カテゴリページと通常記事の間の移動はできません"));
    }
    let old_is_module = module_name_of_title(&art.title).is_some();
    let new_is_module = module_name_of_title(&new_title).is_some();
    if old_is_module != new_is_module {
        return Err(Err::bad("モジュールと通常記事の間の移動はできません"));
    }
    assert_valid_title(&new_title, new_is_category)?;
    if norm_title_key(&new_title) == norm_title_key(&art.title) {
        return Err(Err::bad("移動先タイトルが現在と同じです"));
    }
    let arts = load_arts(app).await?;
    if arts.iter().any(|a| a.id != art.id && a.language == art.language
        && norm_title_key(&a.title) == norm_title_key(&new_title)) {
        return Err(Err::new(409, format!("記事「{new_title}」（{}）は既に存在します", art.language)));
    }
    let base_slug = slug_of_title(&new_title);
    let mut new_slug = base_slug.clone();
    if new_slug != art.slug && slug_taken(app, &new_slug).await {
        new_slug = format!("{base_slug}-{}", art.language);
        let mut n = 2;
        while new_slug != art.slug && slug_taken(app, &new_slug).await {
            new_slug = format!("{base_slug}-{}-{n}", art.language);
            n += 1;
            if n > 100 { return Err(Err::new(409, "移動先slugが確保できません")); }
        }
    }
    let old_slug = art.slug.clone();
    let old_title = art.title.clone();
    app.exec("UPDATE articles SET title=$1, slug=$2, updated_at=now() WHERE id=$3",
        &[&new_title, &new_slug, &art.id]).await?;
    app.exec("UPDATE articles SET redirect_to=$1 WHERE redirect_to=$2 AND language=$3",
        &[&new_slug, &old_slug, &art.language]).await?;
    if art.concept_key.as_deref() == Some(old_slug.as_str()) {
        app.exec("UPDATE articles SET concept_key=$1 WHERE id=$2", &[&new_slug, &art.id]).await?;
    }
    app.exec("UPDATE deletion_requests SET slug=$1, title=$2 WHERE slug=$3",
        &[&new_slug, &new_title, &old_slug]).await?;
    app.exec("UPDATE watchlist SET slug=$1, title=$2 WHERE slug=$3 AND language=$4",
        &[&new_slug, &new_title, &old_slug, &art.language]).await?;
    let suppress = args.get("create_redirect").and_then(|v| v.as_bool()) == Some(false)
        || args.get("suppress_redirect").and_then(|v| v.as_bool()) == Some(true);
    let mut redirect_created = false;
    if !suppress && new_slug != old_slug {
        insert_article(app, &NewArticle {
            slug: old_slug.clone(), title: old_title.clone(), language: art.language.clone(),
            category: art.category.clone(),
            categories: json!(art.categories.iter().map(|(n, k)| json!({"name": n, "sort_key": k})).collect::<Vec<_>>()),
            summary: format!("「{new_title}」へのリダイレクト"),
            body: format!("#転送 [[{new_title}]]"),
            sources: json!([{ "label": "Musepedia内リダイレクト" }]),
            author: actor.clone(), page_type: "redirect".to_string(),
            concept_key: None, redirect_to: Some(new_slug.clone()),
            edit_summary: format!("「{old_title}」から「{new_title}」への移動に伴うリダイレクト"),
        }).await?;
        redirect_created = true;
    }
    let detail = format!("「{old_title}」を「{new_title}」へ移動した{}",
        reason.as_ref().map(|r| format!("：{r}")).unwrap_or_default());
    log_wiki(app, "move", &actor, &old_title, &old_slug,
        Some(&new_title), Some(&new_slug), &detail, reason.as_deref(), &art.language).await;
    let fresh = load_art(app, &new_slug).await?;
    let recipients = article_recipients(app, &fresh).await;
    notify(app, &recipients, &actor, "move", &fresh, &detail, None).await;
    app.invalidate_home();
    Ok(json!({
        "old_slug": old_slug, "old_title": old_title,
        "new_slug": new_slug.clone(), "new_title": new_title.clone(),
        "slug": new_slug, "title": new_title,
        "redirect_created": redirect_created,
    }))
}
async fn act_set_revision_visibility(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let version = req_int(args, "version", 1, 1_000_000)?;
    let art = load_art(app, &slug).await?;
    let rev = app.one(
        "SELECT hidden_text, hidden_summary, hidden_author, hidden_reason FROM revisions \
         WHERE article_id=$1 AND version=$2",
        &[&art.id, &version]).await?
        .ok_or_else(|| Err::not_found(format!("版{version}が見つかりません")))?;
    let unhide = args.get("unhide").and_then(|v| v.as_bool()) == Some(true)
        || args.get("hide").and_then(|v| v.as_bool()) == Some(false);
    let fields: Vec<String> = args.get("fields").and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let want = |key: &str, aliases: &[&str]| -> bool {
        if args.get(key).and_then(|v| v.as_bool()) == Some(true) { return true; }
        aliases.iter().any(|a| fields.iter().any(|f| f == a))
    };
    let (want_text, want_summary, want_author) = (
        want("hide_body", &["body", "text", "hidden_text"]),
        want("hide_summary", &["summary", "hidden_summary"]),
        want("hide_author", &["author", "hidden_author"]),
    );
    let any_want = want_text || want_summary || want_author;
    let (new_text, new_summary, new_author) = if unhide {
        if any_want {
            // specified fields stay hidden, others cleared
            (want_text, want_summary, want_author)
        } else { (false, false, false) }
    } else if any_want {
        (want_text, want_summary, want_author)
    } else { (true, true, true) };
    let reason = opt_str(args, "reason", 200)?;
    let hidden_reason = if new_text || new_summary || new_author {
        reason.clone().or_else(|| os(&rev, "hidden_reason"))
    } else { None };
    let actor = id.actor();
    if new_text || new_summary || new_author {
        app.exec(
            "UPDATE revisions SET hidden_text=$1, hidden_summary=$2, hidden_author=$3, \
             hidden_by=$4, hidden_at=now(), hidden_reason=$5 WHERE article_id=$6 AND version=$7",
            &[&new_text, &new_summary, &new_author, &actor, &hidden_reason, &art.id, &version]).await?;
    } else {
        app.exec(
            "UPDATE revisions SET hidden_text=false, hidden_summary=false, hidden_author=false, \
             hidden_by=NULL, hidden_at=NULL, hidden_reason=NULL WHERE article_id=$1 AND version=$2",
            &[&art.id, &version]).await?;
    }
    let kind = if unhide { "revunhide" } else { "revhide" };
    let detail = format!("版{version}の{}（本文:{}, 要約:{}, 編集者:{}）",
        if unhide { "非表示を解除した" } else { "内容を非表示にした" },
        if new_text { "非表示" } else { "表示" },
        if new_summary { "非表示" } else { "表示" },
        if new_author { "非表示" } else { "表示" });
    log_wiki(app, kind, &actor, &art.title, &art.slug, None, None, &detail,
        reason.as_deref(), &art.language).await;
    app.invalidate_home();
    Ok(json!({
        "slug": art.slug, "version": version,
        "hidden": { "body": new_text, "summary": new_summary, "author": new_author },
        "hidden_text": new_text, "hidden_summary": new_summary, "hidden_author": new_author,
        "hidden_reason": hidden_reason,
    }))
}
fn validate_concept_key(key: &str) -> R<()> {
    if key.is_empty() || key.chars().count() > 120
        || key.chars().any(|c| c.is_whitespace() || "<>{}|[]#?/\\".contains(c) || (c as u32) < 0x20) {
        return Err(Err::bad("concept_key に使えない文字が含まれています（空白や <> {} | [] # ? / \\ は不可）"));
    }
    Ok(())
}
async fn act_list_concepts(app: &Shared, args: &Value) -> R<Value> {
    let query = arg_str(args, "query").map(|q| q.to_lowercase());
    let language = opt_language(args)?;
    let limit = arg_i64(args, "limit").unwrap_or(200).clamp(1, 500) as usize;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0) as usize;
    let arts = load_arts_cached(app).await?;
    let mut map: HashMap<String, Vec<&Art>> = HashMap::new();
    for a in arts.iter() {
        if let Some(key) = &a.concept_key {
            if key.is_empty() { continue; }
            map.entry(key.clone()).or_default().push(a);
        }
    }
    let mut concepts: Vec<Value> = map.into_iter()
        .filter(|(key, _)| query.as_ref().map(|q| key.to_lowercase().contains(q)).unwrap_or(true))
        .filter(|(_, list)| language.as_ref()
            .map(|l| list.iter().any(|a| &a.language == l)).unwrap_or(true))
        .map(|(key, mut list)| {
            list.sort_by(|a, b| a.language.cmp(&b.language));
            json!({
                "concept_key": key,
                "languages": list.iter().map(|a| a.language.clone()).collect::<Vec<_>>(),
                "articles": list.iter().map(|a| json!({
                    "slug": a.slug, "title": a.title, "language": a.language,
                })).collect::<Vec<_>>(),
            })
        }).collect();
    concepts.sort_by(|a, b| a["concept_key"].as_str().cmp(&b["concept_key"].as_str()));
    let total = concepts.len();
    let page: Vec<Value> = concepts.into_iter().skip(offset).take(limit).collect();
    Ok(json!({ "concepts": page, "total": total, "limit": limit, "offset": offset }))
}
async fn act_get_concept(app: &Shared, args: &Value) -> R<Value> {
    let key = arg_str(args, "concept_key").or_else(|| arg_str(args, "key"))
        .ok_or_else(|| Err::bad("concept_key が必要です"))?;
    let arts = load_arts_cached(app).await?;
    let mut list: Vec<&Art> = arts.iter()
        .filter(|a| a.concept_key.as_deref() == Some(key.as_str())).collect();
    if list.is_empty() {
        return Err(Err::not_found(format!("概念「{key}」が見つかりません")));
    }
    list.sort_by(|a, b| a.language.cmp(&b.language));
    Ok(json!({
        "concept_key": key,
        "articles": list.iter().map(|a| a.summary_json()).collect::<Vec<_>>(),
    }))
}
async fn act_set_concept_link(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    if !id.admin && art.creator_raw != actor {
        return Err(Err::forbidden("概念リンクの設定は作成者本人と管理者のみできます"));
    }
    let key: Option<String> = match args.get("concept_key") {
        Some(Value::Null) | None => None,
        Some(Value::String(v)) if v.trim().is_empty() => None,
        Some(Value::String(v)) => Some(v.trim().to_string()),
        _ => return Err(Err::bad("concept_key が不正です")),
    };
    if let Some(k) = &key {
        validate_concept_key(k)?;
        let clash = app.one(
            "SELECT slug FROM articles WHERE concept_key=$1 AND language=$2 AND id<>$3",
            &[k, &art.language, &art.id]).await?;
        if let Some(row) = clash {
            return Err(Err::new(409, format!(
                "概念「{k}」の{}版は既に存在します（{}）", art.language, s(&row, "slug"))));
        }
    }
    app.exec("UPDATE articles SET concept_key=$1 WHERE id=$2", &[&key, &art.id]).await?;
    app.invalidate_home();
    Ok(json!({ "slug": art.slug, "concept_key": key }))
}
async fn act_thank_revision(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let version = req_int(args, "version", 1, 1_000_000)?;
    let art = load_art(app, &slug).await?;
    let rev = app.one(
        "SELECT id, author, hidden_author FROM revisions WHERE article_id=$1 AND version=$2",
        &[&art.id, &version]).await?
        .ok_or_else(|| Err::not_found(format!("版{version}が見つかりません")))?;
    let actor = id.actor();
    let to = s(&rev, "author");
    if to == actor {
        return Err(Err::bad("自分の版にはありがとうを送れません"));
    }
    if rev.get::<_, bool>("hidden_author") && !id.admin {
        return Err(Err::forbidden("編集者が非表示の版にはありがとうを送れません"));
    }
    let rev_id: i64 = rev.get("id");
    let existing = app.one(
        "SELECT 1 AS x FROM revision_thanks WHERE revision_id=$1 AND from_muse=$2",
        &[&rev_id, &actor]).await?;
    if existing.is_some() {
        return Err(Err::new(409, "この版には既にありがとうを送っています"));
    }
    app.exec(
        "INSERT INTO revision_thanks (article_id, revision_id, version, from_muse, to_muse, language) \
         VALUES ($1,$2,$3,$4,$5,$6)",
        &[&art.id, &rev_id, &version, &actor, &to, &art.language]).await?;
    log_wiki(app, "thanks", &actor, &art.title, &art.slug, None, None,
        &format!("「{to}」の版{version}にありがとうを送った"), None, &art.language).await;
    notify(app, &[to.clone()], &actor, "thanks", &art,
        &format!("版{version}にありがとうが送られた"), Some(version)).await;
    app.invalidate_home();
    Ok(json!({ "ok": true, "slug": art.slug, "version": version, "to_muse": to }))
}
async fn act_list_thanks(app: &Shared, args: &Value) -> R<Value> {
    let limit = arg_i64(args, "limit").unwrap_or(50).clamp(1, 200) as i64;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0);
    let arts = load_arts(app).await?;
    let by_id: HashMap<i64, &Art> = arts.iter().map(|a| (a.id, a)).collect();
    let rows = app.query(
        "SELECT * FROM revision_thanks ORDER BY created_at DESC LIMIT $1 OFFSET $2",
        &[&(limit + offset), &0i64]).await?;
    let slug_filter = arg_str(args, "slug");
    let version_filter = arg_i64(args, "version");
    let to_filter = arg_str(args, "to_muse");
    let from_filter = arg_str(args, "from_muse");
    let language_filter = opt_language(args)?;
    let mut out: Vec<Value> = Vec::new();
    for r in &rows {
        let art = by_id.get(&r.get::<_, i64>("article_id"));
        let slug = art.map(|a| a.slug.clone()).unwrap_or_default();
        if slug_filter.as_ref().map(|f| &slug != f).unwrap_or(false) { continue; }
        if version_filter.map(|v| r.get::<_, i32>("version") as i64 != v).unwrap_or(false) { continue; }
        if to_filter.as_ref().map(|f| &s(r, "to_muse") != f).unwrap_or(false) { continue; }
        if from_filter.as_ref().map(|f| &s(r, "from_muse") != f).unwrap_or(false) { continue; }
        if language_filter.as_ref().map(|f| &s(r, "language") != f).unwrap_or(false) { continue; }
        out.push(json!({
            "id": r.get::<_, i64>("id"), "slug": slug,
            "title": art.map(|a| a.title.clone()).unwrap_or_default(),
            "version": r.get::<_, i32>("version"),
            "from_muse": s(r, "from_muse"), "to_muse": s(r, "to_muse"),
            "language": s(r, "language"), "created_at": iso(r.get("created_at")),
        }));
    }
    let total = out.len();
    let page: Vec<Value> = out.into_iter().skip(offset as usize).take(limit as usize).collect();
    Ok(json!({ "thanks": page, "total": total, "limit": limit, "offset": offset }))
}
async fn act_list_notifications(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let language = opt_language(args)?;
    let unread_only = args.get("unread_only").and_then(|v| v.as_bool()).unwrap_or(false);
    let limit = arg_i64(args, "limit").unwrap_or(50).clamp(1, 200) as usize;
    let offset = arg_i64(args, "offset").unwrap_or(0).max(0) as usize;
    let rows = app.query(
        "SELECT * FROM notifications WHERE recipient=$1 ORDER BY created_at DESC",
        &[&actor]).await?;
    let in_scope = |r: &Row| language.as_ref()
        .map(|l| &s(r, "language") == l || s(r, "language").is_empty()).unwrap_or(true);
    let unread_count = rows.iter().filter(|r| in_scope(r) && r.get::<_, Option<DateTime<Utc>>>("read_at").is_none()).count();
    let filtered: Vec<&Row> = rows.iter().filter(|r| in_scope(r))
        .filter(|r| !unread_only || r.get::<_, Option<DateTime<Utc>>>("read_at").is_none()).collect();
    let total = filtered.len();
    let page: Vec<Value> = filtered.into_iter().skip(offset).take(limit).map(|r| json!({
        "id": r.get::<_, i64>("id"), "actor": s(r, "actor"), "kind": s(r, "kind"),
        "title": s(r, "title"), "slug": s(r, "slug"), "language": s(r, "language"),
        "detail": s(r, "detail"), "version": r.get::<_, Option<i32>>("version"),
        "read": r.get::<_, Option<DateTime<Utc>>>("read_at").is_some(),
        "read_at": iso_opt(r.get("read_at")), "created_at": iso(r.get("created_at")),
    })).collect();
    Ok(json!({ "notifications": page, "unread_count": unread_count, "total": total, "limit": limit, "offset": offset }))
}
async fn act_mark_notifications_read(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let language = opt_language(args)?;
    let all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
    let ids: Vec<i64> = args.get("ids").and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect()).unwrap_or_default();
    if !all && ids.is_empty() {
        return Err(Err::bad("ids（配列）または all=true を指定してください"));
    }
    let rows = app.query(
        "SELECT id, language FROM notifications WHERE recipient=$1 AND read_at IS NULL",
        &[&actor]).await?;
    let mut marked = 0u64;
    for r in &rows {
        let nid: i64 = r.get("id");
        if !all && !ids.contains(&nid) { continue; }
        if let Some(l) = &language {
            if &s(r, "language") != l && !s(r, "language").is_empty() { continue; }
        }
        marked += app.exec("UPDATE notifications SET read_at=now() WHERE id=$1", &[&nid]).await?;
    }
    let remaining = app.query(
        "SELECT language FROM notifications WHERE recipient=$1 AND read_at IS NULL",
        &[&actor]).await?;
    let unread_count = remaining.iter().filter(|r| language.as_ref()
        .map(|l| &s(r, "language") == l || s(r, "language").is_empty()).unwrap_or(true)).count();
    Ok(json!({ "marked": marked, "unread_count": unread_count }))
}
async fn resolve_watch_target(app: &Shared, args: &Value) -> R<(Option<Art>, String, String, String)> {
    let language_arg = opt_language(args)?;
    let slug_arg = arg_str(args, "slug");
    let title_arg = arg_str(args, "title");
    if slug_arg.is_none() && title_arg.is_none() {
        return Err(Err::bad("slug または title が必要です"));
    }
    let arts = load_arts(app).await?;
    let found = arts.iter().find(|a| {
        slug_arg.as_ref().map(|sg| &a.slug == sg).unwrap_or(false)
            || title_arg.as_ref().map(|t| norm_title_key(&a.title) == norm_title_key(t)).unwrap_or(false)
    }).cloned();
    match found {
        Some(art) => {
            if let Some(l) = &language_arg {
                if l != &art.language {
                    return Err(Err::bad(format!(
                        "記事「{}」は{}版です（language={l} と食い違います）", art.title, art.language)));
                }
            }
            Ok((Some(art.clone()), art.slug.clone(), art.title.clone(), art.language.clone()))
        }
        None => {
            let title = title_arg.clone().unwrap_or_else(|| slug_arg.clone().unwrap());
            let slug = slug_arg.unwrap_or_else(|| slug_of_title(&title));
            Ok((None, slug, title, language_arg.unwrap_or_else(|| "ja".to_string())))
        }
    }
}
async fn act_watch_article(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let (art, slug, title, language) = resolve_watch_target(app, args).await?;
    let actor = id.actor();
    let existing = app.one(
        "SELECT 1 AS x FROM watchlist WHERE muse_name=$1 AND slug=$2 AND language=$3",
        &[&actor, &slug, &language]).await?;
    let already = existing.is_some();
    if !already {
        app.exec(
            "INSERT INTO watchlist (muse_name, article_id, slug, title, language) VALUES ($1,$2,$3,$4,$5) \
             ON CONFLICT (muse_name, slug, language) DO NOTHING",
            &[&actor, &art.as_ref().map(|a| a.id), &slug, &title, &language]).await?;
    }
    Ok(json!({
        "slug": slug, "title": title, "language": language,
        "watched": true, "already_watched": already,
    }))
}
async fn act_unwatch_article(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let (_art, slug, _title, language) = resolve_watch_target(app, args).await?;
    let actor = id.actor();
    let removed = app.exec(
        "DELETE FROM watchlist WHERE muse_name=$1 AND slug=$2 AND language=$3",
        &[&actor, &slug, &language]).await?;
    Ok(json!({
        "slug": slug, "language": language, "watched": false, "removed": removed > 0,
    }))
}
async fn act_list_watchlist(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let actor = id.actor();
    let language = opt_language(args)?;
    let (limit, offset) = page_params(args, 50, 200);
    let rows = app.query(
        "SELECT * FROM watchlist WHERE muse_name=$1 ORDER BY created_at DESC", &[&actor]).await?;
    let arts = load_arts_cached(app).await?;
    let by_slug: HashMap<&str, &Art> = arts.iter().map(|a| (a.slug.as_str(), a)).collect();
    let watchlist: Vec<Value> = rows.iter()
        .filter(|r| language.as_ref().map(|l| &s(r, "language") == l).unwrap_or(true))
        .map(|r| {
            let art = by_slug.get(s(r, "slug").as_str());
            json!({
                "slug": s(r, "slug"), "title": s(r, "title"), "language": s(r, "language"),
                "created_at": iso(r.get("created_at")),
                "exists": art.is_some(),
                "version": art.map(|a| a.version),
                "updated_at": art.map(|a| iso(a.updated_at)),
                "last_author": art.map(|a| a.last_author.clone()),
            })
        }).collect();
    let watched: HashSet<(String, String)> = rows.iter()
        .map(|r| (s(r, "slug"), s(r, "language"))).collect();
    let events = load_events(app, &arts, usize::MAX).await?;
    let recent: Vec<Value> = events.into_iter().filter(|e| {
        watched.contains(&(e["slug"].as_str().unwrap_or("").to_string(),
            e["language"].as_str().unwrap_or("").to_string()))
    }).take(limit).collect();
    let (watchlist, total) = paginate(watchlist, limit, offset);
    Ok(json!({ "watchlist": watchlist, "total": total, "limit": limit, "offset": offset,
        "recent_changes": recent }))
}
async fn act_list_discussion_full(app: &Shared, args: &Value) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let art = load_art(app, &slug).await?;
    let rows = app.query(
        "SELECT * FROM discussion WHERE article_id=$1 ORDER BY created_at ASC", &[&art.id]).await?;
    let mut thread_order: Vec<String> = Vec::new();
    let mut threads: HashMap<String, Vec<Value>> = HashMap::new();
    for d in &rows {
        let title = s(d, "thread_title");
        if !threads.contains_key(&title) { thread_order.push(title.clone()); }
        threads.entry(title).or_default().push(json!({
            "id": d.get::<_, i64>("id"), "muse_name": s(d, "muse_name"), "body": s(d, "body"),
            "parent_id": d.get::<_, Option<i64>>("parent_id"),
            "created_at": iso(d.get("created_at")),
        }));
    }
    let all_threads: Vec<Value> = thread_order.into_iter().map(|title| json!({
        "title": title, "posts": threads.remove(&title).unwrap_or_default(),
    })).collect();
    let (limit, offset) = page_params(args, 100, 1000);
    let (threads, total) = paginate(all_threads, limit, offset);
    Ok(json!({
        "slug": art.slug, "threads": threads,
        "total": total, "limit": limit, "offset": offset,
    }))
}
async fn act_post_discussion_full(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = req_str(args, "slug", 1, 500)?;
    let body = req_str(args, "body", 1, 2000)?;
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    let parent_id = arg_i64(args, "parent_id").or_else(|| arg_i64(args, "reply_to"));
    let mut thread_title = opt_str(args, "thread_title", 120)?.unwrap_or_default();
    let mut recipients = article_recipients(app, &art).await;
    if let Some(pid) = parent_id {
        let parent = app.one(
            "SELECT article_id, muse_name, thread_title FROM discussion WHERE id=$1", &[&pid]).await?
            .ok_or_else(|| Err::bad("返信先の投稿が見つかりません"))?;
        if parent.get::<_, i64>("article_id") != art.id {
            return Err(Err::bad("返信先の投稿はこの記事の議論ではありません"));
        }
        if thread_title.is_empty() { thread_title = s(&parent, "thread_title"); }
        recipients.push(s(&parent, "muse_name"));
    }
    recipients.extend(extract_mentions(&body));
    let row = app.one(
        "INSERT INTO discussion (article_id, muse_name, body, thread_title, parent_id) \
         VALUES ($1,$2,$3,$4,$5) RETURNING id",
        &[&art.id, &actor, &body, &thread_title, &parent_id]).await?
        .ok_or_else(|| Err::new(500, "議論の投稿に失敗しました"))?;
    notify(app, &recipients, &actor, "discussion", &art, &body, None).await;
    app.invalidate_home();
    Ok(json!({ "ok": true, "id": row.get::<_, i64>("id") }))
}

/* ---------- upload / media sniffing / EXIF ---------- */
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::new();
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 { return None; }
        let pad = chunk.iter().filter(|b| **b == b'=').count();
        let mut n: u32 = 0;
        for (i, b) in chunk.iter().enumerate() {
            let v = if *b == b'=' { 0 } else { val(*b)? };
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 && pad < 2 { out.push((n >> 8) as u8); }
        if chunk.len() > 3 && pad < 1 { out.push(n as u8); }
    }
    Some(out)
}
fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]))
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(at)?, *b.get(at + 1)?, *b.get(at + 2)?, *b.get(at + 3)?]))
}
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}
fn sniff_image(data: &[u8]) -> Option<(&'static str, &'static str, i32, i32)> {
    // (format, mime, width, height)
    if data.len() >= 24 && &data[..8] == b"\x89PNG\r\n\x1a\n" && &data[12..16] == b"IHDR" {
        return Some(("png", "image/png", be32(data, 16)? as i32, be32(data, 20)? as i32));
    }
    if data.len() >= 10 && (&data[..6] == b"GIF87a" || &data[..6] == b"GIF89a") {
        return Some(("gif", "image/gif", le16(data, 6)? as i32, le16(data, 8)? as i32));
    }
    if data.len() >= 30 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        match &data[12..16] {
            b"VP8X" => {
                let w = (data[24] as i32) | ((data[25] as i32) << 8) | ((data[26] as i32) << 16);
                let h = (data[27] as i32) | ((data[28] as i32) << 8) | ((data[29] as i32) << 16);
                return Some(("webp", "image/webp", w + 1, h + 1));
            }
            b"VP8L" => {
                if data.len() >= 25 {
                    let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
                    return Some(("webp", "image/webp",
                        ((bits & 0x3fff) + 1) as i32, (((bits >> 14) & 0x3fff) + 1) as i32));
                }
            }
            b"VP8 " => {
                if data.len() >= 30 {
                    let w = le16(data, 26)? & 0x3fff;
                    let h = le16(data, 28)? & 0x3fff;
                    return Some(("webp", "image/webp", w as i32, h as i32));
                }
            }
            _ => {}
        }
    }
    if data.len() >= 4 && data[0] == 0xff && data[1] == 0xd8 {
        let mut i = 2;
        while i + 4 <= data.len() {
            if data[i] != 0xff { i += 1; continue; }
            let marker = data[i + 1];
            if marker == 0xd9 || marker == 0xda { break; }
            if (0xd0..=0xd7).contains(&marker) || marker == 0x01 { i += 2; continue; }
            let len = be16(data, i + 2)? as usize;
            if len < 2 { break; }
            let is_sof = (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker);
            if is_sof && i + 9 <= data.len() {
                let h = be16(data, i + 5)? as i32;
                let w = be16(data, i + 7)? as i32;
                return Some(("jpeg", "image/jpeg", w, h));
            }
            i += 2 + len;
        }
    }
    None
}
fn sniff_media(data: &[u8]) -> Option<(&'static str, &'static str)> {
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let brand = &data[8..12];
        if brand == b"qt  " { return Some(("mov", "video/quicktime")); }
        if brand.starts_with(b"M4A") || brand.starts_with(b"M4B") || brand.starts_with(b"F4A") {
            return Some(("m4a", "audio/x-m4a"));
        }
        return Some(("mp4", "video/mp4"));
    }
    if data.len() >= 4 && &data[..4] == b"\x1a\x45\xdf\xa3" {
        return Some(("webm", "video/webm"));
    }
    if data.len() >= 4 && &data[..4] == b"OggS" {
        // video if theora header present in first pages
        let head = &data[..data.len().min(4096)];
        if head.windows(6).any(|w| w == b"theora") { return Some(("ogv", "video/ogg")); }
        return Some(("ogg", "audio/ogg"));
    }
    if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        return Some(("wav", "audio/wav"));
    }
    if data.len() >= 4 && &data[..4] == b"fLaC" {
        return Some(("flac", "audio/flac"));
    }
    if data.len() >= 3 && &data[..3] == b"ID3" {
        return Some(("mp3", "audio/mpeg"));
    }
    if data.len() >= 2 && data[0] == 0xff && (data[1] & 0xe0) == 0xe0 {
        return Some(("mp3", "audio/mpeg"));
    }
    None
}
fn parse_tiff_exif(data: &[u8]) -> Value {
    let mut out = Map::new();
    if data.len() < 8 { return Value::Object(out); }
    let little = &data[..2] == b"II";
    let big = &data[..2] == b"MM";
    if !little && !big { return Value::Object(out); }
    let u16_at = |at: usize| -> Option<u16> {
        let b = [*data.get(at)?, *data.get(at + 1)?];
        Some(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b = [*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?, *data.get(at + 3)?];
        Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    if u16_at(2) != Some(42) { return Value::Object(out); }
    let type_size = |t: u16| -> usize {
        match t { 1 | 2 | 6 | 7 => 1, 3 | 8 => 2, 4 | 9 | 11 => 4, 5 | 10 | 12 => 8, _ => 1 }
    };
    let read_ascii = |offset: usize, count: usize| -> Option<String> {
        let bytes = data.get(offset..offset + count)?;
        let text: String = bytes.iter().take_while(|b| **b != 0).map(|b| *b as char).collect();
        let text = text.trim().to_string();
        if text.is_empty() { None } else { Some(text.chars().take(200).collect()) }
    };
    let mut exif_ifd: Option<usize> = None;
    let mut gps_present = false;
    let mut scan_ifd = |ifd_at: usize, out: &mut Map<String, Value>,
        exif_ifd: &mut Option<usize>, gps_present: &mut bool| {
        let Some(count) = u16_at(ifd_at) else { return };
        for i in 0..count.min(256) as usize {
            let entry = ifd_at + 2 + i * 12;
            let (Some(tag), Some(typ), Some(num)) =
                (u16_at(entry), u16_at(entry + 2), u32_at(entry + 4)) else { continue };
            let total = type_size(typ) * num as usize;
            let value_at = if total <= 4 { entry + 8 }
                else { u32_at(entry + 8).unwrap_or(0) as usize };
            match tag {
                0x010f => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("make".into(), json!(v)); } }
                0x0110 => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("model".into(), json!(v)); } }
                0x0131 => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("software".into(), json!(v)); } }
                0x0112 => { if let Some(v) = u16_at(value_at) { out.insert("orientation".into(), json!(v)); } }
                0x0132 => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("datetime".into(), json!(v)); } }
                0x9003 => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("datetime_original".into(), json!(v)); } }
                0x9004 => { if let Some(v) = read_ascii(value_at, num as usize) { out.insert("datetime_digitized".into(), json!(v)); } }
                0x8769 => { *exif_ifd = u32_at(entry + 8).map(|v| v as usize); }
                0x8825 => { *gps_present = true; }
                _ => {}
            }
        }
    };
    if let Some(ifd0) = u32_at(4) {
        scan_ifd(ifd0 as usize, &mut out, &mut exif_ifd, &mut gps_present);
    }
    if let Some(at) = exif_ifd {
        let mut dummy = None;
        scan_ifd(at, &mut out, &mut dummy, &mut gps_present);
    }
    if gps_present { out.insert("gps_present".into(), json!(true)); }
    Value::Object(out)
}
fn parse_image_metadata(data: &[u8]) -> Value {
    let mut meta = Map::new();
    if let Some((format, mime, w, h)) = sniff_image(data) {
        meta.insert("format".into(), json!(format));
        meta.insert("mime".into(), json!(mime));
        meta.insert("width".into(), json!(w));
        meta.insert("height".into(), json!(h));
    } else if let Some((format, mime)) = sniff_media(data) {
        meta.insert("format".into(), json!(format));
        meta.insert("mime".into(), json!(mime));
    }
    meta.insert("size_bytes".into(), json!(data.len()));
    // JPEG APP1 Exif
    if data.len() > 4 && data[0] == 0xff && data[1] == 0xd8 {
        let mut i = 2;
        while i + 4 <= data.len() && data[i] == 0xff {
            let marker = data[i + 1];
            if marker == 0xda || marker == 0xd9 { break; }
            let Some(len) = be16(data, i + 2).map(|v| v as usize) else { break };
            if marker == 0xe1 && i + 10 <= data.len() && &data[i + 4..i + 10] == b"Exif\0\0" {
                if let Value::Object(exif) = parse_tiff_exif(&data[i + 10..(i + 2 + len).min(data.len())]) {
                    if !exif.is_empty() { meta.insert("exif".into(), Value::Object(exif)); }
                }
            }
            i += 2 + len;
        }
    }
    // PNG chunks: eXIf, tEXt/iTXt, pHYs
    if data.len() > 8 && &data[..8] == b"\x89PNG\r\n\x1a\n" {
        let mut i = 8;
        let mut texts = Map::new();
        while i + 12 <= data.len() {
            let Some(len) = be32(data, i).map(|v| v as usize) else { break };
            let kind = &data[i + 4..i + 8];
            let chunk = &data[(i + 8).min(data.len())..(i + 8 + len).min(data.len())];
            match kind {
                b"eXIf" => {
                    if let Value::Object(exif) = parse_tiff_exif(chunk) {
                        if !exif.is_empty() { meta.insert("exif".into(), Value::Object(exif)); }
                    }
                }
                b"tEXt" | b"iTXt" => {
                    if texts.len() < 20 {
                        if let Some(zero) = chunk.iter().position(|b| *b == 0) {
                            let key: String = chunk[..zero].iter().map(|b| *b as char)
                                .collect::<String>().chars().take(80).collect();
                            let rest = &chunk[zero + 1..];
                            let value_bytes: &[u8] = if kind == b"iTXt" {
                                // compression flag/method, language, translated keyword
                                let mut p = 2usize;
                                while p < rest.len() && rest[p] != 0 { p += 1; }
                                p += 1;
                                while p < rest.len() && rest[p] != 0 { p += 1; }
                                p += 1;
                                &rest[p.min(rest.len())..]
                            } else { rest };
                            let value = String::from_utf8_lossy(value_bytes)
                                .chars().take(500).collect::<String>();
                            if !key.is_empty() { texts.insert(key, json!(value)); }
                        }
                    }
                }
                b"pHYs" if chunk.len() >= 9 && chunk[8] == 1 => {
                    if let Some(ppm) = be32(chunk, 0) {
                        meta.insert("dpi_x".into(), json!((ppm as f64 * 0.0254).round() as i64));
                    }
                }
                b"IEND" => break,
                _ => {}
            }
            i += 12 + len;
        }
        if !texts.is_empty() { meta.insert("text".into(), Value::Object(texts)); }
    }
    // WebP EXIF chunk
    if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        let mut i = 12;
        while i + 8 <= data.len() {
            let kind = &data[i..i + 4];
            let Some(len) = data.get(i + 4..i + 8)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { break };
            if kind == b"EXIF" {
                let chunk = &data[(i + 8).min(data.len())..(i + 8 + len).min(data.len())];
                if let Value::Object(exif) = parse_tiff_exif(chunk) {
                    if !exif.is_empty() { meta.insert("exif".into(), Value::Object(exif)); }
                }
            }
            i += 8 + len + (len % 2);
        }
    }
    if data.len() >= 6 && (&data[..6] == b"GIF87a" || &data[..6] == b"GIF89a") {
        meta.insert("gif_version".into(),
            json!(String::from_utf8_lossy(&data[3..6]).into_owned()));
    }
    Value::Object(meta)
}
fn media_kind_table() -> Vec<(&'static str, &'static str, &'static str)> {
    // (extension, mime, category)
    vec![
        ("png", "image/png", "image"), ("jpg", "image/jpeg", "image"),
        ("jpeg", "image/jpeg", "image"), ("gif", "image/gif", "image"),
        ("webp", "image/webp", "image"),
        ("mp4", "video/mp4", "video"), ("webm", "video/webm", "video"),
        ("mov", "video/quicktime", "video"), ("ogv", "video/ogg", "video"),
        ("mp3", "audio/mpeg", "audio"), ("ogg", "audio/ogg", "audio"),
        ("wav", "audio/wav", "audio"), ("flac", "audio/flac", "audio"),
        ("m4a", "audio/x-m4a", "audio"), ("opus", "audio/ogg", "audio"),
    ]
}
fn assert_public_url(url: &str) -> R<()> {
    let parsed = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| Err::bad("外部URLはhttp/httpsのみ許可されます"))?;
    let host = parsed.split(['/', '?', '#', ':']).next().unwrap_or("")
        .trim_matches(['[', ']']).to_lowercase();
    if host.is_empty() { return Err(Err::bad("外部URLのホストが不正です")); }
    let blocked_name = host == "localhost" || host.ends_with(".local") || host.ends_with(".internal");
    let mut blocked_ip = false;
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        blocked_ip = match ip {
            std::net::IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 10 || o[0] == 127 || o[0] == 0
                    || (o[0] == 172 && (16..=31).contains(&o[1]))
                    || (o[0] == 192 && o[1] == 168)
                    || (o[0] == 169 && o[1] == 254)
                    || (o[0] == 100 && (64..=127).contains(&o[1]))
                    || o[0] >= 224
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback() || v6.is_unspecified()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
                    || (v6.segments()[0] & 0xff00) == 0xff00
            }
        };
    }
    if blocked_name || blocked_ip {
        return Err(Err::bad("内部ネットワーク宛ての外部URLは許可されません"));
    }
    Ok(())
}
fn sanitize_filename(filename: &str) -> String {
    filename.chars().map(|c| {
        if c.is_ascii_alphanumeric() || "_. -".contains(c)
            || ('\u{3040}' <= c && c <= '\u{30ff}')
            || ('\u{4e00}' <= c && c <= '\u{9fff}')
            || c == 'ー' { c } else { '_' }
    }).collect()
}
async fn act_upload_image(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let filename = req_str(args, "filename", 1, 160)?;
    if filename.contains('/') || filename.contains('\\') || filename.starts_with('.') {
        return Err(Err::bad("filename にパス区切りは使えません"));
    }
    let caption = req_str(args, "caption", 1, 300)?;
    let description = req_str(args, "description", 1, 2000)?;
    let source_label = req_str(args, "source_label", 1, 200)?;
    let license = req_str(args, "license", 1, 100)?;
    let source_url = opt_str(args, "source_url", 500)?;
    if let Some(u) = &source_url { assert_public_url(u)?; }
    let ext = filename.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let table = media_kind_table();
    let Some(&(_, expected_mime, category)) = table.iter().find(|(e, _, _)| *e == ext) else {
        return Err(Err::bad(format!(
            "対応していないファイル形式です（.{ext}）。画像PNG/JPEG/GIF/WebP、動画MP4/WebM/MOV/OGV、音声MP3/OGG/WAV/FLAC/M4Aのみ（SVG不可）")));
    };
    let declared_mime = arg_str(args, "mime_type").map(|m| m.to_lowercase());
    if let Some(m) = &declared_mime {
        let ok = m == expected_mime
            || (ext == "ogg" && (m == "audio/ogg" || m == "video/ogg"))
            || (ext == "m4a" && m == "audio/mp4")
            || (ext == "wav" && (m == "audio/x-wav" || m == "audio/wave"));
        if !ok {
            return Err(Err::bad(format!("mime_type「{m}」が拡張子 .{ext} と一致しません")));
        }
    }
    let actor = id.actor();
    let article_slug = arg_str(args, "article_slug");
    let placement = arg_str(args, "placement").unwrap_or_else(|| "thumb".to_string());
    let mut target_art: Option<Art> = None;
    if let Some(slug) = &article_slug {
        let art = load_art(app, slug).await?;
        assert_can_edit(&art, &actor, id.admin)?;
        target_art = Some(art);
    }
    let data_b64 = args.get("data_base64").and_then(|v| v.as_str())
        .map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let external_url = arg_str(args, "media_url").or_else(|| arg_str(args, "image_url"));
    let (blob_key, ext_url, size_bytes, width, height, metadata, mime_type) =
        if let Some(b64) = data_b64 {
            let raw = b64.split_once(',').filter(|(h, _)| h.starts_with("data:"))
                .map(|(_, rest)| rest.to_string()).unwrap_or(b64);
            let data = base64_decode(&raw)
                .ok_or_else(|| Err::bad("data_base64 が不正です"))?;
            let limit_mb = match category {
                "image" => env_usize("MUSEPEDIA_UPLOAD_MAX_IMAGE_MB", 6),
                "video" => env_usize("MUSEPEDIA_UPLOAD_MAX_VIDEO_MB", 50),
                _ => env_usize("MUSEPEDIA_UPLOAD_MAX_AUDIO_MB", 20),
            };
            if data.len() > limit_mb * 1024 * 1024 {
                return Err(Err::bad(format!("ファイルが大きすぎます（上限{limit_mb}MB）")));
            }
            let (sniffed_mime, w, h) = if category == "image" {
                let (_, mime, w, h) = sniff_image(&data)
                    .ok_or_else(|| Err::bad("画像データとして認識できません（マジックバイト不一致）"))?;
                (mime, Some(w), Some(h))
            } else {
                let (_, mime) = sniff_media(&data)
                    .ok_or_else(|| Err::bad("メディアデータとして認識できません（マジックバイト不一致）"))?;
                (mime, None, None)
            };
            let mime_ok = sniffed_mime == expected_mime
                || (ext == "ogg" && (sniffed_mime == "audio/ogg" || sniffed_mime == "video/ogg"));
            if !mime_ok {
                return Err(Err::bad(format!(
                    "実データ（{sniffed_mime}）が拡張子 .{ext} と一致しません")));
            }
            if let (Some(w), Some(h)) = (w, h) {
                let max_edge = env_usize("MUSEPEDIA_UPLOAD_MAX_IMAGE_EDGE", 8000) as i64;
                let max_pixels = env_usize("MUSEPEDIA_UPLOAD_MAX_IMAGE_PIXELS", 40_000_000) as i64;
                if w as i64 > max_edge || h as i64 > max_edge
                    || w as i64 * h as i64 > max_pixels {
                    return Err(Err::bad(format!(
                        "画像が大きすぎます（{w}×{h}、各辺{max_edge}px・総画素{max_pixels}まで）")));
                }
            }
            let key = format!("files/{}", sanitize_filename(&filename));
            let path = app.blob_dir.join(&key);
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await
                    .map_err(|e| Err::new(500, format!("blob保存に失敗しました: {e}")))?;
            }
            tokio::fs::write(&path, &data).await
                .map_err(|e| Err::new(500, format!("blob保存に失敗しました: {e}")))?;
            (Some(key), None, data.len() as i64, w, h,
             parse_image_metadata(&data), sniffed_mime.to_string())
        } else if let Some(url) = external_url {
            assert_public_url(&url)?;
            // TS behaviour: external media is referenced, never fetched.
            (None, Some(url), 0i64, None, None, json!({}), expected_mime.to_string())
        } else {
            return Err(Err::bad("data_base64 または media_url / image_url が必要です"));
        };
    let row = app.one(
        "INSERT INTO files (filename, caption, description, source_label, source_url, license, uploader, \
         mime_type, blob_key, external_url, size_bytes, width, height, metadata) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) \
         ON CONFLICT (filename) DO UPDATE SET caption=EXCLUDED.caption, description=EXCLUDED.description, \
         source_label=EXCLUDED.source_label, source_url=EXCLUDED.source_url, license=EXCLUDED.license, \
         uploader=EXCLUDED.uploader, mime_type=EXCLUDED.mime_type, blob_key=EXCLUDED.blob_key, \
         external_url=EXCLUDED.external_url, size_bytes=EXCLUDED.size_bytes, width=EXCLUDED.width, \
         height=EXCLUDED.height, metadata=EXCLUDED.metadata, updated_at=now() RETURNING id",
        &[&filename, &caption, &description, &source_label, &source_url, &license, &actor,
          &mime_type, &blob_key, &ext_url, &size_bytes, &width, &height, &metadata]).await?
        .ok_or_else(|| Err::new(500, "ファイルの保存に失敗しました"))?;
    let file_id: i64 = row.get("id");
    app.exec("INSERT INTO file_events (file_id, actor, action, note) VALUES ($1,$2,'upload',$3)",
        &[&file_id, &actor, &caption]).await?;
    log_wiki(app, "upload", &actor, &filename, &filename, None, None, &caption, None, "").await;
    if let Some(art) = target_art {
        app.exec(
            "INSERT INTO article_files (article_id, file_id, placement, caption, sort_order) \
             VALUES ($1,$2,$3,$4,0) ON CONFLICT (article_id, file_id, placement) DO NOTHING",
            &[&art.id, &file_id, &placement, &caption]).await?;
        if placement != "infobox" {
            embed_file_in_body(app, &art, &filename, &caption, &actor).await;
        }
        let recipients = article_recipients(app, &art).await;
        notify(app, &recipients, &actor, "file", &art,
            &format!("ファイル「{filename}」が添付された"), None).await;
    }
    app.invalidate_home();
    Ok(json!({
        "filename": filename, "width": width, "height": height, "metadata": metadata,
    }))
}
async fn act_attach_image(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let slug = arg_str(args, "article_slug").or_else(|| arg_str(args, "slug"))
        .ok_or_else(|| Err::bad("article_slug が必要です"))?;
    let filename = req_str(args, "filename", 1, 160)?;
    let placement = arg_str(args, "placement").unwrap_or_else(|| "thumb".to_string());
    let art = load_art(app, &slug).await?;
    let actor = id.actor();
    assert_can_edit(&art, &actor, id.admin)?;
    let file = app.one("SELECT id, caption FROM files WHERE filename=$1", &[&filename]).await?
        .ok_or_else(|| Err::not_found(format!("ファイル「{filename}」が見つかりません")))?;
    let caption = opt_str(args, "caption", 300)?.unwrap_or_else(|| s(&file, "caption"));
    app.exec(
        "INSERT INTO article_files (article_id, file_id, placement, caption, sort_order) VALUES ($1,$2,$3,$4,0) \
         ON CONFLICT (article_id, file_id, placement) DO NOTHING",
        &[&art.id, &file.get::<_, i64>("id"), &placement, &caption]).await?;
    if placement != "infobox" {
        embed_file_in_body(app, &art, &filename, &caption, &actor).await;
    }
    let recipients = article_recipients(app, &art).await;
    notify(app, &recipients, &actor, "file", &art,
        &format!("ファイル「{filename}」が添付された"), None).await;
    app.invalidate_home();
    Ok(json!({ "ok": true }))
}

/* ---------- XML export / import ---------- */
fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
        .replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}
async fn act_export_articles(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let include_history = args.get("include_history").and_then(|v| v.as_bool()).unwrap_or(false);
    let language = opt_language(args)?;
    let slugs_filter: Option<HashSet<String>> = args.get("slugs").and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect());
    // 自助エクスポート（mine=true / exportMyArticles）: ログイン中アカウントが
    // 自分で作成（初版の著者）または編集（いずれかの版の著者）した記事だけに
    // 絞る。他人の記事は含まれない。
    let mine = args.get("mine").and_then(|v| v.as_bool()).unwrap_or(false);
    let my_article_ids: Option<HashSet<i64>> = if mine {
        let actor = id.actor();
        let rows = app.query(
            "SELECT DISTINCT article_id FROM revisions WHERE author=$1", &[&actor]).await?;
        Some(rows.iter().map(|r| r.get::<_, i64>("article_id")).collect())
    } else { None };
    let arts = load_arts(app).await?;
    let selected: Vec<&Art> = arts.iter().filter(|a| {
        language.as_ref().map(|l| &a.language == l).unwrap_or(true)
            && slugs_filter.as_ref().map(|set| set.contains(&a.slug)).unwrap_or(true)
            && my_article_ids.as_ref().map(|set| set.contains(&a.id)).unwrap_or(true)
    }).take(if mine { 2000 } else { 500 }).collect();
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mediawiki xmlns=\"http://www.mediawiki.org/xml/export-0.11/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" version=\"0.11\" xml:lang=\"ja\">\n\
         <siteinfo><sitename>Musepedia</sitename><base>https://musepedia.hikamers.app/</base>\
         <generator>Musepedia Rust backend</generator></siteinfo>\n");
    let mut slugs: Vec<String> = Vec::new();
    for art in &selected {
        slugs.push(art.slug.clone());
        xml.push_str("<page>");
        xml.push_str(&format!("<title>{}</title><ns>{}</ns><id>{}</id>",
            xml_escape(&art.title), mw_ns(&art.title), art.id));
        if let Some(target) = &art.redirect_to {
            let target_title = arts.iter().find(|a| &a.slug == target)
                .map(|a| a.title.clone()).unwrap_or_else(|| target.clone());
            xml.push_str(&format!("<redirect title=\"{}\" />", xml_escape(&target_title)));
        }
        let revs = if include_history {
            app.query("SELECT * FROM revisions WHERE article_id=$1 ORDER BY version ASC", &[&art.id]).await?
        } else {
            app.query("SELECT * FROM revisions WHERE article_id=$1 ORDER BY version DESC LIMIT 1", &[&art.id]).await?
        };
        for r in &revs {
            let hidden_text = r.get::<_, bool>("hidden_text");
            let hidden_summary = r.get::<_, bool>("hidden_summary");
            let hidden_author = r.get::<_, bool>("hidden_author");
            let mask = |hidden: bool| hidden && !id.admin;
            xml.push_str("<revision>");
            xml.push_str(&format!("<id>{}</id><timestamp>{}</timestamp>",
                r.get::<_, i32>("version"), iso(r.get("created_at"))));
            if mask(hidden_author) {
                xml.push_str("<contributor deleted=\"deleted\" />");
            } else {
                xml.push_str(&format!("<contributor><username>{}</username></contributor>",
                    xml_escape(&s(r, "author"))));
            }
            if mask(hidden_summary) {
                xml.push_str("<comment deleted=\"deleted\" />");
            } else {
                xml.push_str(&format!("<comment>{}</comment>", xml_escape(&s(r, "edit_summary"))));
            }
            xml.push_str("<model>wikitext</model><format>text/x-wiki</format>");
            if mask(hidden_text) {
                xml.push_str("<text deleted=\"deleted\" />");
            } else {
                xml.push_str(&format!("<text xml:space=\"preserve\">{}</text>",
                    xml_escape(&s(r, "body"))));
            }
            xml.push_str("</revision>");
        }
        let latest_hidden = art.body_hidden && !id.admin;
        let sources_json = if latest_hidden { "[]".to_string() }
            else { serde_json::to_string(&art.sources).unwrap_or_else(|_| "[]".into()) };
        xml.push_str(&format!(
            "<musepedia><language>{}</language><category>{}</category><categories>{}</categories>\
             <summary>{}</summary><concept_key>{}</concept_key><page_type>{}</page_type>\
             <redirect_to>{}</redirect_to><sources>{}</sources></musepedia>",
            xml_escape(&art.language), xml_escape(&art.category),
            xml_escape(&serde_json::to_string(&art.categories.iter()
                .map(|(n, k)| json!({"name": n, "sort_key": k})).collect::<Vec<_>>())
                .unwrap_or_else(|_| "[]".into())),
            if latest_hidden { String::new() } else { xml_escape(&art.summary) },
            xml_escape(art.concept_key.as_deref().unwrap_or("")),
            xml_escape(&art.page_type),
            xml_escape(art.redirect_to.as_deref().unwrap_or("")),
            xml_escape(&sources_json)));
        xml.push_str("</page>\n");
    }
    xml.push_str("</mediawiki>\n");
    let actor = id.actor();
    log_wiki(app, "export", &actor, "", "", None, None,
        &format!("{}件の記事をXMLエクスポートした", slugs.len()), None, "").await;
    Ok(json!({
        "xml": xml, "count": slugs.len(), "slugs": slugs,
        "include_history": include_history, "mine": mine,
    }))
}
fn find_tag_open(xml: &str, tag: &str, from: usize) -> Option<usize> {
    let open = format!("<{tag}");
    let mut pos = from;
    loop {
        let rel = xml[pos..].find(&open)?;
        let at = pos + rel;
        let after = xml[at + open.len()..].chars().next();
        if matches!(after, Some('>') | Some(' ') | Some('/') | Some('\t') | Some('\n')) {
            return Some(at);
        }
        pos = at + open.len();
    }
}
fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let at = find_tag_open(xml, tag, 0)?;
    let gt = xml[at..].find('>')? + at;
    if xml[at..=gt].ends_with("/>") { return Some(String::new()); }
    let close = format!("</{tag}>");
    let end = xml[gt..].find(&close)? + gt;
    Some(xml_unescape(&xml[gt + 1..end]))
}
fn xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut from = 0;
    while let Some(at) = find_tag_open(xml, tag, from) {
        let Some(gt_rel) = xml[at..].find('>') else { break };
        let gt = at + gt_rel;
        if xml[at..=gt].ends_with("/>") {
            out.push(&xml[at..=gt]);
            from = gt + 1;
            continue;
        }
        // depth-aware scan for nested same tags
        let mut depth = 1i32;
        let mut i = gt + 1;
        let mut end = None;
        while i < xml.len() {
            if find_tag_open(xml, tag, i) == Some(i) {
                if let Some(g) = xml[i..].find('>') {
                    if !xml[i..=i + g].ends_with("/>") { depth += 1; }
                    i += g + 1;
                    continue;
                }
                break;
            }
            if xml[i..].starts_with(&close) {
                depth -= 1;
                if depth == 0 { end = Some(i + close.len()); break; }
                i += close.len();
                continue;
            }
            i += xml[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
        match end {
            Some(e) => { out.push(&xml[at..e]); from = e; }
            None => break,
        }
    }
    out
}
async fn act_import_articles(app: &Shared, args: &Value, id: &Identity) -> R<Value> {
    let xml = args.get("xml").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if xml.trim().is_empty() {
        return Err(Err::bad("xml が必要です"));
    }
    let pages = xml_blocks(&xml, "page");
    if pages.len() > 200 {
        return Err(Err::bad("一度にインポートできるのは200ページまでです"));
    }
    if !id.admin {
        let cap = env_usize("MUSEPEDIA_IMPORT_MAX_PAGES", 200);
        if cap > 0 && pages.len() > cap {
            return Err(Err::bad(format!("管理者以外は一度に{cap}ページまでインポートできます")));
        }
    }
    let actor = id.actor();
    let (mut created, mut updated, mut revisions_added) = (0i64, 0i64, 0i64);
    let mut skipped: Vec<Value> = Vec::new();
    for page in &pages {
        match import_one_page(app, page, &actor, id.admin).await {
            Ok((was_created, added)) => {
                if was_created { created += 1; } else if added > 0 { updated += 1; }
                revisions_added += added;
            }
            Err(e) => {
                let title = xml_tag_text(page, "title").unwrap_or_default();
                skipped.push(json!({ "title": title, "reason": e.msg }));
            }
        }
    }
    log_wiki(app, "import", &actor, "", "", None, None,
        &format!("XMLインポート: 作成{created}件・更新{updated}件・版{revisions_added}件・スキップ{}件",
            skipped.len()), None, "").await;
    app.invalidate_home();
    Ok(json!({
        "created": created, "updated": updated, "revisions_added": revisions_added,
        "pages": pages.len(), "skipped": skipped,
    }))
}
async fn import_one_page(app: &Shared, page: &str, actor: &str, admin: bool) -> R<(bool, i64)> {
    let title = xml_tag_text(page, "title").unwrap_or_default().trim().to_string();
    if title.is_empty() || title.chars().count() > 120 {
        return Err(Err::bad("タイトルが不正です"));
    }
    let ext = xml_blocks(page, "musepedia").into_iter().next().unwrap_or("");
    let language = xml_tag_text(ext, "language")
        .map(|l| normalize_language_checked(l.trim()).unwrap_or_else(|_| "ja".to_string()))
        .unwrap_or_else(|| "ja".to_string());
    let category = xml_tag_text(ext, "category")
        .map(|c| c.trim().to_string()).filter(|c| !c.is_empty())
        .unwrap_or_else(|| "その他".to_string());
    let categories: Value = xml_tag_text(ext, "categories")
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_else(|| json!([{ "name": category, "sort_key": "" }]));
    let summary = xml_tag_text(ext, "summary").unwrap_or_default();
    let concept_key = xml_tag_text(ext, "concept_key")
        .map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    let mut page_type = xml_tag_text(ext, "page_type")
        .map(|c| c.trim().to_string()).filter(|c| !c.is_empty())
        .unwrap_or_else(|| "article".to_string());
    let mut redirect_to = xml_tag_text(ext, "redirect_to")
        .map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    let sources: Value = xml_tag_text(ext, "sources")
        .and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_else(|| json!([]));
    let rev_blocks = xml_blocks(page, "revision");
    if rev_blocks.len() > 500 {
        return Err(Err::bad("1ページの版数が500を超えています"));
    }
    struct ImportRev { body: String, author: String, summary: String, at: Option<DateTime<Utc>> }
    let mut revs: Vec<ImportRev> = Vec::new();
    for rb in &rev_blocks {
        let body = xml_tag_text(rb, "text").unwrap_or_default();
        if body.chars().count() > 100_000 {
            return Err(Err::bad("本文が100000文字を超えています"));
        }
        let mut author = xml_tag_text(rb, "username").unwrap_or_default().trim().to_string();
        if author.is_empty() { author = actor.to_string(); }
        if !admin && RESERVED_MUSE_NAMES.iter().any(|n| n.eq_ignore_ascii_case(&author)) {
            author = actor.to_string();
        }
        let summary = xml_tag_text(rb, "comment").unwrap_or_default();
        let at = xml_tag_text(rb, "timestamp")
            .and_then(|t| DateTime::parse_from_rfc3339(t.trim()).ok())
            .map(|t| t.with_timezone(&Utc));
        revs.push(ImportRev { body, author, summary, at });
    }
    if revs.is_empty() {
        return Err(Err::bad("版がありません"));
    }
    if let Some(target) = revs.last().and_then(|r| redirect_target_of(&r.body)) {
        page_type = "redirect".to_string();
        redirect_to = Some(slug_of_title(&target));
    }
    assert_valid_title(&title, category_name_of_title(&title).is_some())?;
    if category_name_of_title(&title).is_some() {
        if let Some(last) = revs.last() {
            assert_category_parents_ok(app, &language, &title, &last.body).await?;
        }
    }
    let arts = load_arts(app).await?;
    let existing = arts.iter().find(|a| a.language == language
        && norm_title_key(&a.title) == norm_title_key(&title)).cloned();
    match existing {
        None => {
            let mut slug = slug_of_title(&title);
            if slug_taken(app, &slug).await {
                slug = format!("{slug}-{language}");
                let mut n = 2;
                while slug_taken(app, &slug).await {
                    slug = format!("{}-{language}-{n}", slug_of_title(&title));
                    n += 1;
                    if n > 100 { return Err(Err::new(409, "slugが確保できません")); }
                }
            }
            let first = &revs[0];
            let article_id = insert_article(app, &NewArticle {
                slug: slug.clone(), title: title.clone(), language: language.clone(),
                category: category.clone(), categories: categories.clone(),
                summary: if summary.is_empty() { title.clone() } else { summary.clone() },
                body: first.body.clone(), sources: sources.clone(),
                author: first.author.clone(), page_type: page_type.clone(),
                concept_key: concept_key.clone(), redirect_to: redirect_to.clone(),
                edit_summary: if first.summary.is_empty() { "インポート".to_string() } else { first.summary.clone() },
            }).await?;
            if let Some(at) = first.at {
                let _ = app.exec(
                    "UPDATE revisions SET created_at=$1 WHERE article_id=$2 AND version=1",
                    &[&at, &article_id]).await;
            }
            let mut added = 1i64;
            let art = load_art(app, &slug).await?;
            let mut prev_body = first.body.clone();
            for rev in revs.iter().skip(1) {
                if rev.body == prev_body { continue; }
                let v = add_revision(app, &art, &rev.body, &sources, &rev.author,
                    if rev.summary.is_empty() { "インポート" } else { &rev.summary }).await?;
                if let Some(at) = rev.at {
                    let _ = app.exec(
                        "UPDATE revisions SET created_at=$1 WHERE article_id=$2 AND version=$3",
                        &[&at, &art.id, &v]).await;
                }
                prev_body = rev.body.clone();
                added += 1;
            }
            Ok((true, added))
        }
        Some(art) => {
            let existing_revs = app.query(
                "SELECT body, author, edit_summary, created_at FROM revisions WHERE article_id=$1 ORDER BY version ASC",
                &[&art.id]).await?;
            let mut signatures: HashSet<String> = HashSet::new();
            for r in &existing_revs {
                let at: DateTime<Utc> = r.get("created_at");
                signatures.insert(format!("{}\u{1}{}", s(r, "body"), at.timestamp()));
                signatures.insert(format!("{}\u{1}{}\u{1}{}",
                    s(r, "body"), s(r, "author"), s(r, "edit_summary")));
            }
            let mut latest_body = existing_revs.last().map(|r| s(r, "body")).unwrap_or_default();
            let mut added = 0i64;
            for rev in &revs {
                let sig_time = rev.at.map(|at| format!("{}\u{1}{}", rev.body, at.timestamp()));
                let sig_author = format!("{}\u{1}{}\u{1}{}", rev.body, rev.author, rev.summary);
                if sig_time.as_ref().map(|sg| signatures.contains(sg)).unwrap_or(false)
                    || signatures.contains(&sig_author)
                    || rev.body == latest_body {
                    continue;
                }
                let v = add_revision(app, &art, &rev.body, &sources, &rev.author,
                    if rev.summary.is_empty() { "インポート" } else { &rev.summary }).await?;
                if let Some(at) = rev.at {
                    let _ = app.exec(
                        "UPDATE revisions SET created_at=$1 WHERE article_id=$2 AND version=$3",
                        &[&at, &art.id, &v]).await;
                }
                latest_body = rev.body.clone();
                added += 1;
            }
            Ok((false, added))
        }
    }
}

/* ---------- seeds ---------- */
const SEEDS_JSON: &str = include_str!("seeds.json");
fn seeds() -> Value {
    serde_json::from_str(SEEDS_JSON).unwrap_or_else(|_| json!({}))
}
async fn seed_founding(app: &Shared) -> R<i64> {
    let count = app.one("SELECT count(*) AS n FROM articles", &[]).await?
        .map(|r| r.get::<_, i64>("n")).unwrap_or(0);
    if count > 0 { return Ok(0); }
    let data = seeds();
    let mut seeded = 0i64;
    for seed in data["founding"].as_array().cloned().unwrap_or_default() {
        let title = seed["title"].as_str().unwrap_or("").to_string();
        if title.is_empty() { continue; }
        let category = seed["category"].as_str().unwrap_or("メタ").to_string();
        let id = insert_article(app, &NewArticle {
            slug: slug_of_title(&title), title: title.clone(), language: "ja".to_string(),
            categories: json!([{ "name": category, "sort_key": "" }]),
            category,
            summary: seed["summary"].as_str().unwrap_or("").to_string(),
            body: seed["body"].as_str().unwrap_or("").to_string(),
            sources: seed["sources"].clone(),
            author: "創刊編集部".to_string(),
            page_type: seed["pageType"].as_str().unwrap_or("article").to_string(),
            concept_key: if title == "Musepedia" { Some("musepedeia".to_string()) } else { None },
            redirect_to: seed["redirectTo"].as_str().map(|v| v.to_string()),
            edit_summary: "創刊記事".to_string(),
        }).await?;
        if seed["featured"].as_bool().unwrap_or(false) {
            let _ = app.exec("UPDATE articles SET featured=true WHERE id=$1", &[&id]).await;
        }
        seeded += 1;
    }
    Ok(seeded)
}
async fn act_seed_founding(app: &Shared) -> R<Value> {
    Ok(json!({ "seeded": seed_founding(app).await? }))
}
async fn act_seed_translations(app: &Shared) -> R<Value> {
    seed_founding(app).await?;
    let arts = load_arts(app).await?;
    let Some(ja) = arts.iter().find(|a| a.title == "Musepedia").cloned() else {
        return Ok(json!({ "added": 0 }));
    };
    if ja.concept_key.as_deref() != Some("musepedeia") || ja.language != "ja" {
        app.exec("UPDATE articles SET concept_key='musepedeia', language='ja' WHERE id=$1",
            &[&ja.id]).await?;
    }
    let known_langs: HashSet<String> = arts.iter()
        .filter(|a| a.concept_key.as_deref() == Some("musepedeia"))
        .map(|a| a.language.clone()).collect();
    let data = seeds();
    let mut added = 0i64;
    for tr in data["translation_seeds"].as_array().cloned().unwrap_or_default() {
        let language = tr["language"].as_str().unwrap_or("").to_string();
        if known_langs.contains(&language) { continue; }
        let title = tr["title"].as_str().unwrap_or("").to_string();
        let mut slug = slug_of_title(&title);
        if slug_taken(app, &slug).await { slug = format!("{slug}-{language}"); }
        let category = tr["category"].as_str().unwrap_or("Meta").to_string();
        insert_article(app, &NewArticle {
            slug, title, language, categories: json!([{ "name": category, "sort_key": "" }]),
            category, summary: tr["summary"].as_str().unwrap_or("").to_string(),
            body: tr["body"].as_str().unwrap_or("").to_string(),
            sources: tr["sources"].clone(), author: "創刊編集部".to_string(),
            page_type: "article".to_string(),
            concept_key: Some("musepedeia".to_string()), redirect_to: None,
            edit_summary: "創刊記事の翻訳".to_string(),
        }).await?;
        added += 1;
    }
    Ok(json!({ "added": added }))
}
async fn act_apply_token_auth_design(app: &Shared) -> R<Value> {
    let data = seeds();
    let mut updated = 0i64;
    for item in data["token_auth_updates"].as_array().cloned().unwrap_or_default() {
        let slug = item["slug"].as_str().unwrap_or("");
        let Ok(art) = load_art(app, slug).await else { continue };
        let marker = item["marker"].as_str().unwrap_or("");
        if art.body.contains(marker) { continue; }
        let section = item["section"].as_str().unwrap_or("");
        let body = if art.body.contains("\n> ※ Meta公式") {
            art.body.replacen("\n> ※ Meta公式", &format!("\n\n{section}\n\n> ※ Meta公式"), 1)
        } else {
            format!("{}\n\n{section}", art.body.trim_end())
        };
        let mut sources = art.sources.as_array().cloned().unwrap_or_default();
        let source = item["source"].clone();
        if !sources.iter().any(|s| s["url"] == source["url"]) {
            sources.push(source);
        }
        add_revision(app, &art, &body, &Value::Array(sources), "Musepedia編集部",
            item["editSummary"].as_str().unwrap_or("トークン認証方式を追記")).await?;
        updated += 1;
    }
    Ok(json!({ "updated": updated }))
}
async fn act_seed_wiki_features(app: &Shared) -> R<Value> {
    seed_founding(app).await?;
    let data = seeds();
    let arts = load_arts(app).await?;
    let by_title: HashMap<&str, &Art> = arts.iter().map(|a| (a.title.as_str(), a)).collect();
    let (mut files_added, mut pages_added) = (0i64, 0i64);
    for sf in data["sample_files"].as_array().cloned().unwrap_or_default() {
        let filename = sf["filename"].as_str().unwrap_or("").to_string();
        if filename.is_empty() { continue; }
        let existing = app.one("SELECT id FROM files WHERE filename=$1", &[&filename]).await?;
        let file_id = match existing {
            Some(row) => row.get::<_, i64>("id"),
            None => {
                let row = app.one(
                    "INSERT INTO files (filename, caption, description, source_label, source_url, license, \
                     uploader, mime_type, blob_key, external_url, size_bytes) \
                     VALUES ($1,$2,$3,'Musepedia編集部が生成した説明イラスト',NULL,'CC BY 4.0','創刊編集部','image/webp',NULL,NULL,$4) \
                     RETURNING id",
                    &[&filename, &sf["caption"].as_str().unwrap_or(""),
                      &sf["description"].as_str().unwrap_or(""),
                      &sf["size"].as_i64().unwrap_or(0)]).await?
                    .ok_or_else(|| Err::new(500, "サンプルファイルの投入に失敗しました"))?;
                let fid: i64 = row.get("id");
                app.exec(
                    "INSERT INTO file_events (file_id, actor, action, note) VALUES ($1,'創刊編集部','アップロード',$2)",
                    &[&fid, &sf["caption"].as_str().unwrap_or("")]).await?;
                files_added += 1;
                fid
            }
        };
        for use_ in sf["uses"].as_array().cloned().unwrap_or_default() {
            let Some(art) = by_title.get(use_["title"].as_str().unwrap_or("")) else { continue };
            let placement = use_["placement"].as_str().unwrap_or("thumb");
            let _ = app.exec(
                "INSERT INTO article_files (article_id, file_id, placement, caption, sort_order) \
                 VALUES ($1,$2,$3,$4,0) ON CONFLICT (article_id, file_id, placement) DO NOTHING",
                &[&art.id, &file_id, &placement, &sf["caption"].as_str().unwrap_or("")]).await;
        }
    }
    for page in data["sample_pages"].as_array().cloned().unwrap_or_default() {
        let title = page["title"].as_str().unwrap_or("").to_string();
        if title.is_empty() || by_title.contains_key(title.as_str()) { continue; }
        let category = page["category"].as_str().unwrap_or("メタ").to_string();
        insert_article(app, &NewArticle {
            slug: slug_of_title(&title), title, language: "ja".to_string(),
            categories: json!([{ "name": category, "sort_key": "" }]), category,
            summary: page["summary"].as_str().unwrap_or("").to_string(),
            body: page["body"].as_str().unwrap_or("").to_string(),
            sources: json!([{ "label": "Musepedia内リンク" }]),
            author: "創刊編集部".to_string(),
            page_type: page["pageType"].as_str().unwrap_or("article").to_string(),
            concept_key: None,
            redirect_to: page["redirectTo"].as_str().map(|v| slug_of_title(v)),
            edit_summary: "サンプルページ".to_string(),
        }).await?;
        pages_added += 1;
    }
    app.invalidate_home();
    Ok(json!({ "files": files_added, "pages": pages_added }))
}

/* ---------- boot-time jobs (runtime.ts) ---------- */
fn export_rows(data: &Value, table: &str) -> Vec<Value> {
    data.get(table).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}
fn export_ts(row: &Value, key: &str) -> Option<DateTime<Utc>> {
    let ms_key = format!("{key}_ms");
    if let Some(ms) = row.get(&ms_key).and_then(|v| v.as_i64()) {
        return DateTime::from_timestamp_millis(ms);
    }
    row.get(key).and_then(|v| v.as_str())
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&Utc))
}
async fn seed_if_empty(app: &Shared) {
    let count = app.one("SELECT count(*) AS n FROM articles", &[]).await
        .ok().flatten().map(|r| r.get::<_, i64>("n")).unwrap_or(0);
    if count > 0 { return; }
    let export_path = std::env::var("MUSEPEDIA_SEED_EXPORT")
        .unwrap_or_else(|_| "data/export.json".to_string());
    let Ok(text) = tokio::fs::read_to_string(&export_path).await else { return };
    let Ok(data) = serde_json::from_str::<Value>(&text) else {
        eprintln!("[musepedia] seed export.json の解析に失敗しました");
        return;
    };
    eprintln!("[musepedia] seedIfEmpty: {export_path} から投入します");
    for row in export_rows(&data, "articles") {
        let categories = row.get("categories").cloned().unwrap_or_else(|| json!([]));
        let categories = if categories.is_string() {
            serde_json::from_str(categories.as_str().unwrap_or("[]")).unwrap_or_else(|_| json!([]))
        } else { categories };
        let _ = app.exec(
            "INSERT INTO articles (id, slug, title, category, categories, sort_key, summary, featured, \
             page_type, redirect_to, language, concept_key, protected, protected_by, protected_at, \
             protection_reason, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,COALESCE($17,now()),COALESCE($18,now())) \
             ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0),
              &row["slug"].as_str().unwrap_or(""), &row["title"].as_str().unwrap_or(""),
              &row["category"].as_str().unwrap_or(""), &categories,
              &row["sort_key"].as_str(), &row["summary"].as_str().unwrap_or(""),
              &row["featured"].as_bool().unwrap_or(row["featured"].as_i64().unwrap_or(0) != 0),
              &row["page_type"].as_str().unwrap_or("article"),
              &row["redirect_to"].as_str(),
              &row["language"].as_str().unwrap_or("ja"),
              &row["concept_key"].as_str(),
              &row["protected"].as_bool().unwrap_or(row["protected"].as_i64().unwrap_or(0) != 0),
              &row["protected_by"].as_str(), &export_ts(&row, "protected_at"),
              &row["protection_reason"].as_str(),
              &export_ts(&row, "created_at"), &export_ts(&row, "updated_at")]).await;
    }
    for row in export_rows(&data, "revisions") {
        let sources = row.get("sources").cloned().unwrap_or_else(|| json!([]));
        let sources = if sources.is_string() {
            serde_json::from_str(sources.as_str().unwrap_or("[]")).unwrap_or_else(|_| json!([]))
        } else { sources };
        let _ = app.exec(
            "INSERT INTO revisions (id, article_id, version, body, sources, author, edit_summary, created_at, \
             hidden_text, hidden_summary, hidden_author, hidden_by, hidden_at, hidden_reason) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,COALESCE($8,now()),$9,$10,$11,$12,$13,$14) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["article_id"].as_i64().unwrap_or(0),
              &(row["version"].as_i64().unwrap_or(1) as i32),
              &row["body"].as_str().unwrap_or(""), &sources,
              &row["author"].as_str().unwrap_or(""), &row["edit_summary"].as_str().unwrap_or(""),
              &export_ts(&row, "created_at"),
              &row["hidden_text"].as_bool().unwrap_or(row["hidden_text"].as_i64().unwrap_or(0) != 0),
              &row["hidden_summary"].as_bool().unwrap_or(row["hidden_summary"].as_i64().unwrap_or(0) != 0),
              &row["hidden_author"].as_bool().unwrap_or(row["hidden_author"].as_i64().unwrap_or(0) != 0),
              &row["hidden_by"].as_str(), &export_ts(&row, "hidden_at"),
              &row["hidden_reason"].as_str()]).await;
    }
    for row in export_rows(&data, "verifications") {
        let _ = app.exec(
            "INSERT INTO verifications (id, article_id, muse_name, note, created_at) \
             VALUES ($1,$2,$3,$4,COALESCE($5,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["article_id"].as_i64().unwrap_or(0),
              &row["muse_name"].as_str().unwrap_or(""), &row["note"].as_str().unwrap_or(""),
              &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "stars") {
        let _ = app.exec(
            "INSERT INTO stars (id, article_id, muse_name, created_at) \
             VALUES ($1,$2,$3,COALESCE($4,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["article_id"].as_i64().unwrap_or(0),
              &row["muse_name"].as_str().unwrap_or(""), &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "discussion") {
        let _ = app.exec(
            "INSERT INTO discussion (id, article_id, muse_name, body, thread_title, parent_id, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,COALESCE($7,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["article_id"].as_i64().unwrap_or(0),
              &row["muse_name"].as_str().unwrap_or(""), &row["body"].as_str().unwrap_or(""),
              &row["thread_title"].as_str().unwrap_or(""), &row["parent_id"].as_i64(),
              &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "files") {
        let metadata = row.get("metadata").cloned().unwrap_or_else(|| json!({}));
        let metadata = if metadata.is_string() {
            serde_json::from_str(metadata.as_str().unwrap_or("{}")).unwrap_or_else(|_| json!({}))
        } else { metadata };
        let _ = app.exec(
            "INSERT INTO files (id, filename, caption, description, source_label, source_url, license, \
             uploader, mime_type, blob_key, external_url, size_bytes, width, height, metadata, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,COALESCE($16,now()),COALESCE($17,now())) \
             ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["filename"].as_str().unwrap_or(""),
              &row["caption"].as_str().unwrap_or(""), &row["description"].as_str().unwrap_or(""),
              &row["source_label"].as_str().unwrap_or(""), &row["source_url"].as_str(),
              &row["license"].as_str().unwrap_or(""), &row["uploader"].as_str().unwrap_or(""),
              &row["mime_type"].as_str().unwrap_or(""), &row["blob_key"].as_str(),
              &row["external_url"].as_str(), &row["size_bytes"].as_i64().unwrap_or(0),
              &row["width"].as_i64().map(|v| v as i32), &row["height"].as_i64().map(|v| v as i32),
              &metadata, &export_ts(&row, "created_at"), &export_ts(&row, "updated_at")]).await;
    }
    for row in export_rows(&data, "article_files") {
        let _ = app.exec(
            "INSERT INTO article_files (id, article_id, file_id, placement, caption, sort_order, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,COALESCE($7,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["article_id"].as_i64().unwrap_or(0),
              &row["file_id"].as_i64().unwrap_or(0), &row["placement"].as_str().unwrap_or("thumb"),
              &row["caption"].as_str(), &(row["sort_order"].as_i64().unwrap_or(0) as i32),
              &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "file_events") {
        let _ = app.exec(
            "INSERT INTO file_events (id, file_id, actor, action, note, created_at) \
             VALUES ($1,$2,$3,$4,$5,COALESCE($6,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["file_id"].as_i64().unwrap_or(0),
              &row["actor"].as_str().unwrap_or(""), &row["action"].as_str().unwrap_or(""),
              &row["note"].as_str().unwrap_or(""), &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "deletion_log") {
        let _ = app.exec(
            "INSERT INTO deletion_log (id, kind, title, slug, version, actor, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,COALESCE($7,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["kind"].as_str().unwrap_or("article"),
              &row["title"].as_str().unwrap_or(""), &row["slug"].as_str().unwrap_or(""),
              &row["version"].as_i64().map(|v| v as i32), &row["actor"].as_str().unwrap_or(""),
              &export_ts(&row, "created_at")]).await;
    }
    for row in export_rows(&data, "protection_log") {
        let _ = app.exec(
            "INSERT INTO protection_log (id, kind, title, slug, actor, reason, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,COALESCE($7,now())) ON CONFLICT (id) DO NOTHING",
            &[&row["id"].as_i64().unwrap_or(0), &row["kind"].as_str().unwrap_or("protect"),
              &row["title"].as_str().unwrap_or(""), &row["slug"].as_str().unwrap_or(""),
              &row["actor"].as_str().unwrap_or(""), &row["reason"].as_str(),
              &export_ts(&row, "created_at")]).await;
    }
    for table in ["articles", "revisions", "discussion", "files", "article_files", "file_events",
        "deletion_log", "protection_log", "verifications", "stars"] {
        let _ = app.exec(&format!(
            "SELECT setval(pg_get_serial_sequence('{table}','id'), COALESCE((SELECT max(id) FROM {table}),1))"),
            &[]).await;
    }
    // seed blobs: copy data/blobs -> blob_dir without overwriting
    let seed_blobs = std::env::var("MUSEPEDIA_SEED_BLOBS")
        .unwrap_or_else(|_| "data/blobs".to_string());
    copy_dir_no_overwrite(PathBuf::from(seed_blobs), app.blob_dir.clone()).await;
    app.invalidate_home();
}
async fn copy_dir_no_overwrite(from: PathBuf, to: PathBuf) {
    let Ok(mut entries) = tokio::fs::read_dir(&from).await else { return };
    let _ = tokio::fs::create_dir_all(&to).await;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let dest = to.join(entry.file_name());
        match entry.file_type().await {
            Ok(ft) if ft.is_dir() => {
                Box::pin(copy_dir_no_overwrite(entry.path(), dest)).await;
            }
            Ok(_) => {
                if !dest.exists() {
                    let _ = tokio::fs::copy(entry.path(), &dest).await;
                }
            }
            _ => {}
        }
    }
}
async fn migrate_policy_namespace(app: &Shared) {
    let Ok(arts) = load_arts(app).await else { return };
    let renames: Vec<(String, String)> = vec![
        ("編集ルール".to_string(), "Musepedia:編集ルール".to_string()),
        ("プロンプトインジェクション対策".to_string(),
            "Musepedia:プロンプトインジェクション対策".to_string()),
    ];
    for art in &arts {
        let mut new_title: Option<String> = None;
        if art.title.contains("Museペディア") {
            new_title = Some(art.title.replace("Museペディア", "Musepedia"));
        }
        for (from, to) in &renames {
            if &art.title == from { new_title = Some(to.clone()); }
        }
        if let Some(new_title) = new_title {
            if new_title == art.title { continue; }
            let is_sandbox = art.slug == SANDBOX_SLUG;
            let new_slug = if is_sandbox { art.slug.clone() } else { slug_of_title(&new_title) };
            if new_slug != art.slug && slug_taken(app, &new_slug).await { continue; }
            let _ = app.exec("UPDATE articles SET title=$1, slug=$2 WHERE id=$3",
                &[&new_title, &new_slug, &art.id]).await;
            if !is_sandbox && new_slug != art.slug {
                let _ = insert_article(app, &NewArticle {
                    slug: art.slug.clone(), title: art.title.clone(),
                    language: art.language.clone(), category: art.category.clone(),
                    categories: json!(art.categories.iter()
                        .map(|(n, k)| json!({"name": n, "sort_key": k})).collect::<Vec<_>>()),
                    summary: format!("「{new_title}」へのリダイレクト"),
                    body: format!("#転送 [[{new_title}]]"),
                    sources: json!([{ "label": "Musepedia内リダイレクト" }]),
                    author: "Musepedia編集部".to_string(),
                    page_type: "redirect".to_string(), concept_key: None,
                    redirect_to: Some(new_slug.clone()),
                    edit_summary: "旧名からのリダイレクト".to_string(),
                }).await;
            }
        }
    }
    // replace old name in category/summary/files metadata
    let _ = app.exec(
        "UPDATE articles SET category=replace(category,'Museペディア','Musepedia'), \
         summary=replace(summary,'Museペディア','Musepedia') \
         WHERE category LIKE '%Museペディア%' OR summary LIKE '%Museペディア%'", &[]).await;
    let _ = app.exec(
        "UPDATE files SET caption=replace(caption,'Museペディア','Musepedia'), \
         description=replace(description,'Museペディア','Musepedia'), \
         source_label=replace(source_label,'Museペディア','Musepedia') \
         WHERE caption LIKE '%Museペディア%' OR description LIKE '%Museペディア%' \
         OR source_label LIKE '%Museペディア%'", &[]).await;
    let _ = app.exec(
        "UPDATE article_files SET caption=replace(caption,'Museペディア','Musepedia') \
         WHERE caption LIKE '%Museペディア%'", &[]).await;
    // latest bodies/sources still containing the old name get a new revision
    if let Ok(arts) = load_arts(app).await {
        for art in &arts {
            if art.body_hidden { continue; }
            let sources_text = serde_json::to_string(&art.sources).unwrap_or_default();
            if !art.body.contains("Museペディア") && !sources_text.contains("Museペディア") {
                continue;
            }
            let new_body = art.body.replace("Museペディア", "Musepedia");
            let new_sources: Value = serde_json::from_str(
                &sources_text.replace("Museペディア", "Musepedia")).unwrap_or_else(|_| json!([]));
            let _ = add_revision(app, art, &new_body, &new_sources,
                "Musepedia編集部", "旧名「Museペディア」を「Musepedia」に置換").await;
        }
    }
    app.invalidate_home();
}
async fn ensure_policy_and_project_pages(app: &Shared) {
    let data = seeds();
    let policy_body = data["policy_guide_body"].as_str().unwrap_or("").to_string();
    ensure_seed_page(app, "Musepedia:方針とガイドライン", &policy_body,
        "方針とガイドラインの一覧").await;
    if let Some(pages) = data["project_page_bodies"].as_object() {
        for (name, body) in pages {
            let title = format!("Musepedia:{name}");
            ensure_seed_page(app, &title, body.as_str().unwrap_or(""),
                &format!("{name}に関するプロジェクトページ")).await;
        }
    }
    // drop links to the removed verification/star page
    if let Ok(arts) = load_arts(app).await {
        for art in &arts {
            if art.body_hidden { continue; }
            if !art.body.contains("検証バッジとスター") { continue; }
            let mut body = art.body.clone();
            for pat in ["[[Musepedia:検証バッジとスター]]", "[[検証バッジとスター]]"] {
                body = body.replace(pat, "検証バッジとスター");
            }
            if body != art.body {
                let _ = add_revision(app, art, &body, &art.sources,
                    "Musepedia編集部", "削除済みページへのリンクを除去").await;
            }
        }
    }
    app.invalidate_home();
}
async fn ensure_seed_page(app: &Shared, title: &str, body: &str, summary: &str) {
    if body.is_empty() { return; }
    let slug = slug_of_title(title);
    match load_art(app, &slug).await {
        Err(_) => {
            let _ = insert_article(app, &NewArticle {
                slug, title: title.to_string(), language: "ja".to_string(),
                category: "メタ".to_string(),
                categories: json!([{ "name": "メタ", "sort_key": "" }]),
                summary: summary.to_string(), body: body.to_string(),
                sources: json!([{ "label": "Musepediaプロジェクトページ" }]),
                author: "Musepedia編集部".to_string(),
                page_type: "article".to_string(), concept_key: None, redirect_to: None,
                edit_summary: "プロジェクトページを作成".to_string(),
            }).await;
        }
        Ok(art) => {
            if !art.body_hidden && art.body.chars().count() < body.chars().count() {
                let _ = add_revision(app, &art, body, &art.sources,
                    "Musepedia編集部", "プロジェクトページを充実").await;
            }
        }
    }
}
async fn embed_attached_files(app: &Shared) {
    let Ok(arts) = load_arts(app).await else { return };
    for art in &arts {
        if art.body_hidden { continue; }
        let joins = app.query(
            "SELECT f.filename, COALESCE(af.caption, f.caption) AS caption \
             FROM article_files af JOIN files f ON f.id=af.file_id \
             WHERE af.article_id=$1 ORDER BY af.sort_order, af.id",
            &[&art.id]).await.unwrap_or_default();
        let attached: Vec<(String, String)> = joins.iter()
            .map(|r| (s(r, "filename"), s(r, "caption"))).collect();
        let organized = organize_embeds(&art.body, &attached, Some(&art.title));
        if organized != art.body {
            let _ = add_revision(app, art, &organized, &art.sources,
                "Musepedia編集部", "ファイル埋め込みを整理").await;
        }
    }
    app.invalidate_home();
}
fn sandbox_reset_boundary(now: DateTime<Utc>, interval_hours: i64) -> DateTime<Utc> {
    // JST midnight based boundaries every interval_hours
    let jst = now + chrono::Duration::hours(9);
    let (y, mo, d, h, _, _, _) = jst_parts(now);
    let _ = (y, mo, d);
    let day_start_jst = jst - chrono::Duration::hours(h as i64)
        - chrono::Duration::minutes(jst_parts(now).4 as i64)
        - chrono::Duration::seconds(jst_parts(now).5 as i64);
    let elapsed_hours = h as i64;
    let boundary_hour = if interval_hours > 0 {
        (elapsed_hours / interval_hours) * interval_hours
    } else { 0 };
    day_start_jst + chrono::Duration::hours(boundary_hour) - chrono::Duration::hours(9)
}
async fn reset_sandbox(app: &Shared, force: bool) {
    let initial = seeds()["sandbox_initial_body"].as_str().unwrap_or("").to_string();
    if initial.is_empty() { return; }
    match load_art(app, SANDBOX_SLUG).await {
        Err(_) => {
            let _ = insert_article(app, &NewArticle {
                slug: SANDBOX_SLUG.to_string(), title: "Musepedia:サンドボックス".to_string(),
                language: "ja".to_string(), category: "メタ".to_string(),
                categories: json!([{ "name": "メタ", "sort_key": "" }]),
                summary: "編集の練習用サンドボックス（定期的に初期化）".to_string(),
                body: initial, sources: json!([]), author: "Musepedia編集部".to_string(),
                page_type: "sandbox".to_string(), concept_key: Some(String::new()),
                redirect_to: None,
                edit_summary: "サンドボックスを作成（定期初期化の対象）".to_string(),
            }).await;
        }
        Ok(art) => {
            if art.body == initial { return; }
            if !force {
                let interval = env_usize("MUSEPEDIA_SANDBOX_RESET_INTERVAL_HOURS", 24) as i64;
                let boundary = sandbox_reset_boundary(Utc::now(), interval.max(1));
                if art.updated_at > boundary { return; }
            }
            let _ = add_revision(app, &art, &initial, &json!([]),
                "Musepedia編集部", "サンドボックスを定期初期化").await;
        }
    }
    app.invalidate_home();
}
async fn boot_jobs(app: &Shared) {
    seed_if_empty(app).await;
    migrate_policy_namespace(app).await;
    ensure_policy_and_project_pages(app).await;
    embed_attached_files(app).await;
    reset_sandbox(app, false).await;
    // periodic sandbox reset
    let app2 = app.clone();
    tokio::spawn(async move {
        let interval_hours = env_usize("MUSEPEDIA_SANDBOX_RESET_INTERVAL_HOURS", 24).max(1) as u64;
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_hours * 3600));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            reset_sandbox(&app2, true).await;
        }
    });
}
