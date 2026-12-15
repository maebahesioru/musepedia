// 記事本文のサーバー描画（描画一本化）。
// Rustが生成するHTMLが唯一の正であり、Reactは記事本文を再パースしない。
// 初期表示（SSR）・記事APIの html フィールド・renderWikitext アクションは
// すべてこのモジュールの出力をそのまま使う。
//
// 実記事コーパス（2026-12-13集計、1882記事）で使われている記法を対象とする:
// cite web/reflist、hatnote、Infobox各種、see also、Timeline、Location map、
// Graph、wikitable、箇条書き、ファイル埋め込み、Markdown表、math 等。
// テンプレート形式は日本語版Wikipediaの形式に寄せる（CC BY-SA帰属は
// テンプレート説明ページ側に表示）。記事本文・ロゴはコピーしない。

#[derive(Clone, Default)]
struct RenderCtx {
    title: String,
    lang: String,
    files: Vec<SsrFile>,
    /// 赤リンク判定用の実在タイトル集合（正規化済みキー）。
    /// 世代単位で共有する Arc（従来はリクエストごとに全記事から再構築＋
    /// 全テンプレート本文をクローンしていた）。
    known: Arc<HashSet<String>>,
    /// ユーザー定義テンプレート（Template:名前 → 本文、世代共有）
    templates: Arc<HashMap<String, String>>,
    /// 脚注一覧（ssr_extract_refs の結果）
    refs: Vec<String>,
    depth: usize,
}

fn norm_link_key(s: &str) -> String {
    s.trim().replace('_', " ").replace('-', " ").to_lowercase()
}

impl RenderCtx {
    fn exists(&self, target: &str) -> bool {
        if self.known.is_empty() { return true; }
        let t = target.trim();
        // 名前空間付き・静的ページは常に実在扱い（React titleExists 準拠）
        for p in ["カテゴリ:", "Category:", "ファイル:", "File:", "利用者:", "User:",
                  "ポータル:", "Portal:", "ヘルプ:", "Help:", "Template:", "テンプレート:",
                  "モジュール:", "Module:", "特別:", "Special:", "Musepedia:", "ノート:", "Talk:"] {
            if t.starts_with(p) { return true; }
        }
        if ["メインページ", "参加方法", "サンドボックス"].contains(&t) { return true; }
        self.known.contains(&norm_link_key(t))
    }
    fn file(&self, filename: &str) -> Option<&SsrFile> {
        self.files.iter().find(|f| f.filename == filename.trim())
    }
}

/// テンプレート引数（named / positional）。
#[derive(Default, Clone)]
struct TArgs {
    named: Vec<(String, String)>,
    positional: Vec<String>,
}
impl TArgs {
    fn get(&self, keys: &[&str]) -> Option<&str> {
        for k in keys {
            if let Some((_, v)) = self.named.iter().rev().find(|(n, _)| n == k) {
                if !v.trim().is_empty() { return Some(v.trim()); }
            }
        }
        None
    }
    fn pos(&self, i: usize) -> Option<&str> {
        self.positional.get(i).map(|s| s.trim()).filter(|s| !s.is_empty())
    }
}

/// {{...}} の内側を引数へ。React parseTemplateArgs と同じ規則:
/// キーに空白なし・30文字以内・数字のみでない場合に named、
/// 数字キーは positional の n-1 番目、それ以外は positional。
fn parse_targs(parts: &[String]) -> TArgs {
    let mut args = TArgs::default();
    for part in parts {
        let p = part.trim();
        if let Some((k, v)) = p.split_once('=') {
            let k = k.trim();
            // 本家: 数値キー |1= は位置引数、空白入りキー（label 1 / access date）も名前付き
            if !k.is_empty() && k.chars().count() <= 30
                && k.chars().all(|c| c.is_alphanumeric() || " _-".contains(c) || !c.is_ascii()) {
                if k.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = k.parse::<usize>() {
                        if n >= 1 {
                            while args.positional.len() < n { args.positional.push(String::new()); }
                            args.positional[n - 1] = v.trim().to_string();
                            continue;
                        }
                    }
                }
                args.named.push((k.to_string(), v.trim().to_string()));
                continue;
            }
        }
        args.positional.push(p.to_string());
    }
    args
}

/// テンプレート名の正規化（React canonicalTemplate の要点）。
fn canonical_template(name: &str) -> String {
    let n = name.trim().replace('_', " ");
    let lower = n.to_lowercase();
    let alias: Option<&str> = match lower.as_str() {
        "seealso" | "関連項目案内" => Some("see also"),
        "脚注" | "references" => Some("reflist"),
        "位置図" | "地図" => Some("Location map"),
        "グラフ" | "bar chart" | "棒グラフ" | "graph:chart" => Some("Graph"),
        "pie chart" | "円グラフ" => Some("Graph"),
        "line chart" | "折れ線グラフ" => Some("Graph"),
        "年表" => Some("Timeline"),
        "座標" => Some("coord"),
        "ambox" => Some("告知"),
        "アンサイクロペディア" | "嘘ペディア" | "ユーモア記事" | "パロディ記事" | "uncyclopedia" | "humor" | "parody" => Some("嘘記事"),
        "スタブ" | "書きかけ" | "stub" => Some("Stub"),
        "other uses" => Some("otheruses"),
        "further" | "broader" => Some("see also"),
        "color box" | "色見本" => Some("color box"),
        "key press" | "キー" => Some("key press"),
        "official website" | "公式サイト" => Some("official website"),
        "hidden begin" => Some("hidden begin"),
        "hidden end" => Some("hidden end"),
        "succession box" => Some("succession box"),
        "party color" | "政党色" => Some("party color"),
        "authority control" => Some("Authority control"),
        "harvard citation" | "harvard" => Some("harvard citation"),
        "election box candidate" => Some("election box candidate"),
        "sister project" | "sisterproject" => Some("sister project"),
        "flagcountry" | "flag country" => Some("flagcountry"),
        "age" | "年齢" => Some("age"),
        _ => None,
    };
    if let Some(a) = alias { return a.to_string(); }
    // 本家はテンプレート名先頭の大文字小文字を区別しない。既知名は正式表記へ寄せる
    let known: Option<&str> = match lower.as_str() {
        "hatnote" => Some("hatnote"), "dablink" => Some("dablink"),
        "main" => Some("main"), "main list" => Some("main list"),
        "details" => Some("details"), "see also" => Some("see also"),
        "about" => Some("about"), "otheruses" => Some("otheruses"),
        "otheruses2" => Some("otheruses2"), "otheruseslist" => Some("otheruseslist"),
        "redirect" => Some("redirect"), "redirect2" => Some("redirect2"),
        "redirect3" => Some("redirect3"), "tl" => Some("tl"), "tlx" => Some("tlx"),
        "tlu" => Some("tlu"), "short description" => Some("short description"),
        "shortdescription" => Some("shortdescription"), "reflist" => Some("reflist"),
        "notelist" => Some("notelist"), "efn" => Some("efn"), "sfn" => Some("sfn"),
        "timeline" => Some("Timeline"), "graph" => Some("Graph"),
        "location map" => Some("Location map"), "coord" => Some("coord"),
        "navbox" => Some("Navbox"), "quote" => Some("quote"), "cquote" => Some("cquote"),
        "clear" => Some("clear"), "flagicon" => Some("flagicon"), "chem" => Some("chem"),
        "math" => Some("math"), "convert" => Some("convert"), "lang" => Some("lang"),
        "ruby" => Some("ruby"), "isbn" => Some("ISBN"), "age" => Some("age"),
        "marriage" => Some("marriage"),
        "birth date and age" => Some("birth date and age"),
        "birth date" => Some("birth date"),
        "death date and age" => Some("death date and age"),
        "death date" => Some("death date"),
        "start date" => Some("start date"), "end date" => Some("end date"),
        "circa" => Some("circa"), "multiple issues" => Some("Multiple issues"),
        "stub" => Some("Stub"),
        // 本家実名（Infobox接頭辞なし・基礎情報形式・空白あり）
        "生物分類表" | "taxobox" => Some("Infobox生物"), "スポーツ" => Some("Infoboxスポーツ競技"),
        "政治家" => Some("Infobox政治家"), "日本の政党" => Some("Infobox政党"),
        "日本の大学" => Some("Infobox大学"), "駅情報" => Some("Infobox駅"),
        "公園" => Some("Infobox公園"), "動物園" => Some("Infobox動物園"),
        "山系" => Some("Infobox山脈"), "chembox" => Some("Infobox化学物質"),
        "actoractress" => Some("Infobox俳優"), "基礎情報 会社" | "基礎情報会社" => Some("Infobox企業"),
        "基礎情報 過去の国" | "基礎情報過去の国" => Some("Infobox歴史的国家"),
        "基礎情報 テレビ番組" | "基礎情報テレビ番組" => Some("Infoboxテレビ番組"),
        "基礎情報 書籍" | "基礎情報書籍" => Some("Infobox書籍"),
        "基礎情報 国" | "基礎情報国" => Some("Infobox国"),
        "基礎情報 都道府県" | "基礎情報都道府県" => Some("Infobox都道府県"),
        "基礎情報 食品・飲料" | "基礎情報食品・飲料" => Some("Infobox食品"),
        "infobox 河川" => Some("Infobox川"), "infobox 日本の学校" => Some("Infobox学校"),
        "infobox 鉄道路線" => Some("Infobox路線"),
        "天体 基本" | "天体 発見" | "天体 軌道" | "天体 位置" | "天体 物理" | "天体 項目" | "天体 終了" => Some("Infobox天体"),
        _ => None,
    };
    if let Some(a) = known { return a.to_string(); }
    // Chembox子テンプレート（SectionN={{Chembox Identifiers|…}}）はモジュール名を保持
    if lower.starts_with("chembox ") {
        let rest = n["Chembox".len().min(n.len())..].trim();
        // 日本語子名（Chembox 有害性指標 等）もそのまま保持し、描画側で見出しへ変換
        return format!("Chembox {rest}");
    }
    // animangaモジュール（Header/Manga/Anime/…/Footer）はモジュール名を保持。
    // 本家は Header〜Footer で1箱を挟むモジュール構造。
    if let Some(rest) = lower.strip_prefix("infobox animanga/") {
        let module = match rest.trim() {
            "header" => "Header", "header2" => "Header2", "footer" => "Footer",
            "manga" => "Manga", "anime" => "Anime", "ova" => "OVA",
            "film" | "movie" => "Film", "drama" => "Drama", "game" => "Game",
            "novel" => "Novel", "other" => "Other",
            _ => return "Infobox漫画".to_string(),
        };
        return format!("Infobox animanga/{module}");
    }
    if lower.starts_with("infobox animanga") { return "Infobox漫画".to_string(); }
    // 英語Infobox名 → 日本語Infobox名（主要なもの）
    let en_infobox: Option<&str> = match lower.as_str() {
        "infobox person" => Some("Infobox人物"),
        "infobox country" => Some("Infobox国"),
        "infobox settlement" => Some("Infobox市区町村"),
        "infobox company" => Some("Infobox企業"),
        "infobox film" => Some("Infobox映画"),
        "infobox book" => Some("Infobox書籍"),
        "infobox military conflict" => Some("Infobox軍事紛争"),
        "infobox animal" => Some("Infobox動物"),
        "infobox plant" => Some("Infobox植物"),
        "infobox mountain" => Some("Infobox山"),
        "infobox river" => Some("Infobox川"),
        "infobox station" => Some("Infobox駅"),
        "infobox chemical" => Some("Infobox化学物質"),
        "infobox officeholder" | "infobox politician" => Some("Infobox政治家"),
        "infobox writer" => Some("Infobox作家"),
        "infobox musical artist" | "infobox musician" => Some("Infobox歌手"),
        "infobox actor" | "infobox actress" => Some("Infobox俳優"),
        "infobox television" => Some("Infoboxテレビ番組"),
        "infobox video game" => Some("Infoboxゲーム"),
        "infobox university" => Some("Infobox大学"),
        "infobox school" => Some("Infobox学校"),
        "infobox airport" => Some("Infobox空港"),
        "infobox stadium" | "infobox venue" => Some("Infobox競技場"),
        "infobox language" => Some("Infobox言語"),
        "infobox religion" => Some("Infobox宗教"),
        "infobox disease" | "infobox medical condition" => Some("Infobox病気"),
        "infobox software" => Some("Infoboxソフトウェア"),
        "infobox programming language" => Some("Infoboxプログラミング言語"),
        "infobox food" | "infobox prepared food" => Some("Infobox料理"),
        "infobox instrument" => Some("Infobox楽器"),
        "infobox organization" => Some("Infobox組織"),
        "infobox political party" => Some("Infobox政党"),
        "infobox rail line" => Some("Infobox路線"),
        "infobox library" => Some("Infobox図書館"),
        "infobox zoo" => Some("Infobox動物園"),
        "infobox park" => Some("Infobox公園"),
        "infobox lake" => Some("Infobox湖"),
        "infobox island" => Some("Infobox島"),
        "infobox sea" | "infobox ocean" => Some("Infobox海域"),
        "infobox sport" => Some("Infoboxスポーツ競技"),
        "infobox currency" => Some("Infobox通貨"),
        "infobox ethnic group" => Some("Infobox民族"),
        "infobox museum" => Some("Infobox博物館"),
        "infobox former country" | "infobox historical country" => Some("Infobox歴史的国家"),
        "infobox event" => Some("Infobox事件"),
        "infobox planet" => Some("Infobox惑星"),
        "infobox castle" => Some("Infobox城"),
        "infobox festival" | "infobox music festival" => Some("Infobox祭り"),
        "infobox animanga" => Some("Infobox漫画"),
        "infobox character" => Some("Infobox人物"),
        _ => None,
    };
    if let Some(a) = en_infobox { return a.to_string(); }
    if lower.starts_with("infobox") || n.starts_with("基礎情報") {
        // 本家実名は「Infobox 人物」「基礎情報 国」のように空白・基礎情報形式。
        // 空白を除去し基礎情報接頭辞をInfoboxへ寄せて順序表・色表と一致させる
        let n = if let Some(rest) = n.strip_prefix("基礎情報") {
            format!("Infobox{}", rest.trim())
        } else if lower.starts_with("infobox") {
            format!("Infobox{}", n["Infobox".len().min(n.len())..].trim_start())
        } else { n.clone() };
        let n = match n.as_str() {
            "Infobox鉄道路線" => "Infobox路線".to_string(),
            "InfoboxLanguage" => "Infobox言語".to_string(),
            _ => n,
        };
        // 既知の型はそのまま、未知のInfobox*は汎用Infoboxへ
        let known = INFOBOX_FIELD_ORDER.iter().any(|(k, _)| *k == n)
            || INFOBOX_COLORS.iter().any(|(k, _)| *k == n)
            || ["Infobox人物","Infobox国","Infobox市区町村","Infobox都道府県","Infobox生物",
                "Infobox動物","Infobox植物","Infobox映画","Infobox書籍","Infobox駅","Infobox川",
                "Infobox山","Infobox企業","Infobox軍事紛争","Infobox戦争","Infobox戦闘",
                "Infobox料理","Infobox食品","Infobox楽器","Infobox天体","Infobox歴史的国家",
                "Infobox事件","Infobox都市","Infobox化学物質","Infoboxプログラミング言語",
                "Infoboxソフトウェア","Infobox宗教","Infobox海域","Infobox言語","Infobox山脈",
                "Infobox島","Infoboxテレビ番組","Infobox湖","Infoboxゲーム","Infobox漫画",
                "Infobox病気","Infobox祭り","Infoboxアニメ","Infobox公園","Infobox図書館",
                "Infobox動物園","Infobox大学","Infobox鉄道会社","Infobox空港","Infobox競技場",
                "Infobox路線","Infobox城","Infoboxスポーツ競技","Infobox政治家","Infobox政党",
                "Infobox組織","Infobox学校","Infobox歌手","Infobox俳優","Infobox作家","Infobox通貨","Infobox民族","Infobox博物館","Infobox寺院","Infobox神社","Infobox惑星"]
                .contains(&n.as_str());
        if known { return n; }
        if n == "Infobox" || lower == "infobox" { return "Infobox".to_string(); }
        // 未知でも型名は保持する（ラベル・順序は汎用扱い、見出しは記事名）
        return n;
    }
    n
}

fn is_infobox(name: &str) -> bool {
    name.starts_with("Infobox") || name.starts_with("基礎情報")
        || name.starts_with("Chembox ")
}

const HATNOTE_TEMPLATES: &[&str] = &[
    "main", "main list", "see also", "hatnote", "about", "otheruses", "otheruses2",
    "otheruseslist", "redirect", "redirect2", "redirect3", "混同", "簡易区別", "別人",
    "dablink", "details",
];

fn is_block_template(name: &str) -> bool {
    is_infobox(name)
        || HATNOTE_TEMPLATES.contains(&name)
        || ["告知", "嘘記事", "ユーモア格付け", "要出典", "reflist", "notelist", "Navbox", "Timeline", "Graph", "Location map",
            "quote", "cquote", "Multiple issues", "clear", "coord", "succession box",
            "sister project", "Authority control", "hidden begin", "election box candidate",
            "harvard citation"]
            .contains(&name)
        || name.ends_with("-stub") || name == "Stub" || name.ends_with("のスタブ")
        || AMBOX_TEMPLATES.iter().any(|(n, ..)| *n == name)
}

/// 内部リンク1件のHTML（赤リンク判定付き）。
fn wiki_link_html(ctx: &RenderCtx, target: &str, label: &str) -> String {
    let t = target.trim();
    let (page, frag) = match t.split_once('#') {
        Some((p, f)) => (p.trim(), Some(f.trim())),
        None => (t, None),
    };
    let label_html = render_inline(ctx, label);
    if page.is_empty() {
        // [[#節]] 同一ページ内リンク
        let f = frag.unwrap_or("");
        return format!("<a href=\"#{}\">{label_html}</a>",
            encode_uri_component(&f.replace(' ', "_")));
    }
    let mut href = format!("/wiki/{}", encode_uri_component(&page.replace(' ', "_")));
    if let Some(f) = frag {
        if !f.is_empty() {
            href.push('#');
            href.push_str(&encode_uri_component(&f.replace(' ', "_")));
        }
    }
    if ctx.exists(page) {
        format!("<a href=\"{href}\">{label_html}</a>")
    } else {
        format!("<a href=\"{href}\" class=\"new\" title=\"{}（未作成の記事）\">{label_html}</a>",
            esc_html(page))
    }
}

/// パイプリンク省略ラベル（[[記事名 (曖昧さ回避)|]] → 記事名）。
fn pipe_label(target: &str) -> String {
    let mut t = target.trim().to_string();
    if let Some((_, rest)) = t.split_once(':') {
        // 名前空間接頭辞を除く（カテゴリ:等）
        if !rest.is_empty() { t = rest.trim().to_string(); }
    }
    if let Some(i) = t.find(" (") { t.truncate(i); }
    if let Some(i) = t.find('、') { t.truncate(i); }
    t.trim().to_string()
}

fn decode_entities(s: &str) -> String {
    let mut out = s.to_string();
    for (e, c) in [("&nbsp;", "\u{a0}"), ("&copy;", "©"), ("&reg;", "®"),
                   ("&trade;", "™"), ("&hellip;", "…"), ("&mdash;", "—"),
                   ("&ndash;", "–"), ("&laquo;", "«"), ("&raquo;", "»"),
                   ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""),
                   ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(e, c);
    }
    out
}

fn plain_html(s: &str) -> String {
    esc_html(&decode_entities(s))
}

/// インライン描画。テンプレート・リンク・強調・ファイル・math・許可HTMLタグ。
fn render_inline(ctx: &RenderCtx, text: &str) -> String {
    // インポート時にアポストロフィが &apos; 等へエスケープされた記事があり、
    // そのままでは '''太字''' が記法として認識されず生テキストになる。
    // 記法解析の前にアポストロフィ系エンティティだけを ' へ戻す
    // （&lt; 等は plain_html 側で復号するので、ここでは触らない）。
    if text.contains("&apos;") || text.contains("&#39;") || text.contains("&#039;")
        || text.contains("&#x27;") || text.contains("&#X27;") {
        let normalized = text
            .replace("&apos;", "'")
            .replace("&#039;", "'")
            .replace("&#39;", "'")
            .replace("&#x27;", "'")
            .replace("&#X27;", "'");
        return render_inline(ctx, &normalized);
    }
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        // 脚注マーカー
        if let Some(r) = rest.strip_prefix("\u{1}REF") {
            if let Some(end) = r.find('\u{1}') {
                if let Ok(n) = r[..end].parse::<usize>() {
                    out.push_str(&format!(
                        "<sup class=\"reference\"><a href=\"#cite_note-{n}\">[{n}]</a></sup>"));
                    rest = &r[end + 1..];
                    continue;
                }
            }
        }
        // テンプレート {{...}}
        if rest.starts_with("{{") {
            if let Some(end) = ssr_template_end(rest) {
                let inner = &rest[2..end - 2];
                out.push_str(&render_template(ctx, inner, false));
                rest = &rest[end..];
                continue;
            }
        }
        // 内部リンク・ファイル [[...]]（ネスト対応）
        if rest.starts_with("[[") {
            if let Some(end) = wiki_link_end(rest) {
                let inner = &rest[2..end - 2];
                out.push_str(&render_wiki_link(ctx, inner));
                rest = &rest[end..];
                continue;
            }
        }
        // HTMLコメント除去
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
                continue;
            }
        }
        // nowiki / math / 許可タグ
        if rest.starts_with('<') {
            if let Some((html, consumed)) = render_html_tag(ctx, rest) {
                out.push_str(&html);
                rest = &rest[consumed..];
                continue;
            }
        }
        // 外部リンク [https://… ラベル]
        if rest.starts_with("[http://") || rest.starts_with("[https://") {
            if let Some(close) = rest.find(']') {
                let inner = &rest[1..close];
                let (url, label) = match inner.split_once(char::is_whitespace) {
                    Some((u, l)) => (u.trim(), l.trim()),
                    None => (inner.trim(), ""),
                };
                let label = if label.is_empty() { url } else { label };
                out.push_str(&format!(
                    "<a href=\"{}\" class=\"external\" rel=\"noopener noreferrer\" target=\"_blank\">{}</a>",
                    esc_html(url), render_inline(ctx, label)));
                rest = &rest[close + 1..];
                continue;
            }
        }
        // Markdownリンク [ラベル](url) / 画像 ![alt](url)
        if rest.starts_with("![") || rest.starts_with('[') {
            let is_img = rest.starts_with("![");
            let start = if is_img { 2 } else { 1 };
            if let Some(mid) = rest[start..].find("](") {
                let label = &rest[start..start + mid];
                let after = &rest[start + mid + 2..];
                if let Some(close) = after.find(')') {
                    let url = after[..close].trim();
                    if url.starts_with("https://") || url.starts_with("http://") {
                        if is_img {
                            out.push_str(&format!(
                                "<img src=\"{}\" alt=\"{}\" loading=\"lazy\" />",
                                esc_html(url), esc_html(label)));
                        } else {
                            out.push_str(&format!(
                                "<a href=\"{}\" class=\"external\" rel=\"noopener noreferrer\" target=\"_blank\">{}</a>",
                                esc_html(url), render_inline(ctx, label)));
                        }
                        rest = &after[close + 1..];
                        continue;
                    }
                }
            }
        }
        // 強調 ''''' / ''' / '' / ** / ~~ / `
        let mut matched = false;
        for (mark, open, close_tag) in [
            ("'''''", "<strong><em>", "</em></strong>"),
            ("'''", "<strong>", "</strong>"),
            ("''", "<em>", "</em>"),
            ("**", "<strong>", "</strong>"),
            ("~~", "<s>", "</s>"),
            ("`", "<code>", "</code>"),
        ] {
            if let Some(r) = rest.strip_prefix(mark) {
                if let Some(end) = r.find(mark) {
                    let inner = &r[..end];
                    if !inner.is_empty() && !inner.contains('\n') {
                        let inner_html = if mark == "`" {
                            plain_html(inner)
                        } else {
                            render_inline(ctx, inner)
                        };
                        out.push_str(&format!("{open}{inner_html}{close_tag}"));
                        rest = &r[end + mark.len()..];
                        matched = true;
                        break;
                    }
                }
            }
        }
        if matched { continue; }
        // 裸URL
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest.find(|c: char| c.is_whitespace() || c == '）' || c == '」')
                .unwrap_or(rest.len());
            let url = rest[..end].trim_end_matches(|c| c == ')' || c == '。' || c == '、');
            out.push_str(&format!(
                "<a href=\"{}\" class=\"external\" rel=\"noopener noreferrer\" target=\"_blank\">{}</a>",
                esc_html(url), esc_html(url)));
            rest = &rest[url.len()..];
            continue;
        }
        // 通常文字を次の特殊記号までまとめて出す
        let mut i = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
        while i < rest.len() {
            let s = &rest[i..];
            if s.starts_with("{{") || s.starts_with("[[") || s.starts_with('<')
                || s.starts_with("''") || s.starts_with("**") || s.starts_with("~~")
                || s.starts_with('`') || s.starts_with("[http") || s.starts_with("![")
                || s.starts_with("https://") || s.starts_with("http://")
                || s.starts_with("\u{1}REF") {
                break;
            }
            // [ラベル](url) の開始
            if s.starts_with('[') && s[1..].contains("](") { break; }
            i += s.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
        out.push_str(&plain_html(&rest[..i]));
        rest = &rest[i..];
    }
    out
}

/// [[...]] の終端（ネストする [[]] を数える）。
fn wiki_link_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if &bytes[i..i + 2] == b"[[" { depth += 1; i += 2; }
        else if &bytes[i..i + 2] == b"]]" {
            depth -= 1;
            if depth == 0 { return Some(i + 2); }
            i += 2;
        } else {
            i += s[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    None
}

/// [[対象|ラベル]] / [[ファイル:…]] / [[カテゴリ:…]] の描画。
fn render_wiki_link(ctx: &RenderCtx, inner: &str) -> String {
    let parts = ssr_split_template_parts(inner);
    let target_raw = parts.first().map(|s| s.trim()).unwrap_or("");
    // 先頭コロン付きは通常リンク表示
    let (force_link, target) = match target_raw.strip_prefix(':') {
        Some(t) => (true, t.trim()),
        None => (false, target_raw),
    };
    let lower = target.to_lowercase();
    // ファイル埋め込み
    for p in ["ファイル:", "file:", "image:", "画像:", "media:", "メディア:"] {
        if lower.starts_with(p) {
            let filename = target[p.len()..].trim();
            return render_file_embed(ctx, filename, &parts[1..], false);
        }
    }
    // カテゴリ宣言は本文に出さない（先頭コロン付きのみリンク）
    if !force_link && (target.starts_with("カテゴリ:") || lower.starts_with("category:")) {
        return String::new();
    }
    // 言語間リンク [[en:…]] は本文に出さない
    if target.len() > 3 && target.is_char_boundary(2) {
        let (pre, rest) = target.split_at(2);
        if pre.chars().all(|c| c.is_ascii_lowercase())
            && rest.starts_with(':')
            && pre != "ja" {
            return String::new();
        }
    }
    let label = if parts.len() > 1 {
        let l = parts[1..].join("|");
        let l = l.trim();
        if l.is_empty() { pipe_label(target) } else { l.to_string() }
    } else {
        target.to_string()
    };
    wiki_link_html(ctx, target, &label)
}

/// ファイル埋め込み（thumb/frame/配置/幅/キャプション）。
fn render_file_embed(ctx: &RenderCtx, filename: &str, opts: &[String], block: bool) -> String {
    let mut thumb = block;
    let mut align = "right";
    let mut width: Option<u32> = None;
    let mut caption = String::new();
    let mut alt = String::new();
    let mut link: Option<String> = None;
    for o in opts {
        let o = o.trim();
        let lo = o.to_lowercase();
        match lo.as_str() {
            "thumb" | "thumbnail" | "frame" => thumb = true,
            "frameless" | "border" => {}
            "right" => align = "right",
            "left" => align = "left",
            "center" | "centre" => align = "center",
            "none" => align = "none",
            _ => {
                if let Some(px) = lo.strip_suffix("px") {
                    if let Ok(n) = px.trim().parse::<u32>() { width = Some(n.clamp(40, 800)); }
                } else if let Some(up) = lo.strip_prefix("upright=") {
                    if let Ok(f) = up.parse::<f64>() {
                        width = Some(((220.0 * f) as u32).clamp(40, 800));
                    }
                } else if let Some(a) = o.strip_prefix("alt=") {
                    alt = a.trim().to_string();
                } else if let Some(l) = o.strip_prefix("link=") {
                    link = Some(l.trim().to_string());
                } else if !o.is_empty() {
                    caption = o.to_string();
                }
            }
        }
    }
    let Some(f) = ctx.file(filename) else {
        return format!(
            "<a href=\"/wiki/{}\" class=\"new\" title=\"ファイル:{}（未アップロード）\">ファイル:{}</a>",
            encode_uri_component(&format!("ファイル:{}", filename.replace(' ', "_"))),
            esc_html(filename), esc_html(filename));
    };
    let w = width.unwrap_or(240);
    let alt_text = if alt.is_empty() {
        if caption.is_empty() { f.caption.clone() } else { caption.clone() }
    } else { alt };
    let img = format!(
        "<img src=\"{}\" alt=\"{}\" width=\"{w}\" loading=\"lazy\" decoding=\"async\" />",
        esc_html(&f.url), esc_html(&alt_text));
    let img = match &link {
        Some(l) if !l.is_empty() => format!(
            "<a href=\"/wiki/{}\">{img}</a>",
            encode_uri_component(&l.replace(' ', "_"))),
        _ => format!(
            "<a href=\"/wiki/{}\">{img}</a>",
            encode_uri_component(&format!("ファイル:{}", filename.replace(' ', "_")))),
    };
    if thumb {
        let cls = match align {
            "left" => "thumb tleft",
            "center" => "thumb tcenter",
            "none" => "thumb tnone",
            _ => "thumb tright",
        };
        let cap = if caption.is_empty() { f.caption.clone() } else { caption };
        format!(
            "<figure class=\"{cls}\" style=\"width:{}px\">{img}<figcaption>{}</figcaption></figure>",
            w + 8, render_inline(ctx, &cap))
    } else {
        img
    }
}

/// 許可HTMLタグの描画。戻り値は (html, 消費バイト数)。
fn render_html_tag(ctx: &RenderCtx, rest: &str) -> Option<(String, usize)> {
    // <br> <hr> <wbr> 等の単独タグ
    let gt = rest.find('>')?;
    let tag_inner = &rest[1..gt];
    let tag_name: String = tag_inner.trim_start_matches('/')
        .chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>()
        .to_lowercase();
    match tag_name.as_str() {
        "br" => return Some(("<br />".into(), gt + 1)),
        "hr" => return Some(("<hr />".into(), gt + 1)),
        "wbr" => return Some(("<wbr />".into(), gt + 1)),
        _ => {}
    }
    if tag_inner.trim_end().ends_with('/') {
        // 自己終了の未知タグは除去
        return Some((String::new(), gt + 1));
    }
    let close_pat = format!("</{tag_name}>");
    let close = ssr_find_ci(&rest[gt + 1..], &close_pat)? + gt + 1;
    let inner = &rest[gt + 1..close];
    let consumed = close + close_pat.len();
    let html = match tag_name.as_str() {
        // <includeonly> はテンプレート展開時にだけ出す。自ページ表示では隠す
        // （展開経路では strip_noinclude がタグを外して中身を残す）。
        "includeonly" => String::new(),
        "noinclude" | "onlyinclude" => render_inline(ctx, inner),
        "nowiki" => plain_html(inner),
        "math" => {
            let block = tag_inner.contains("display=\"block\"") || tag_inner.contains("display='block'");
            render_math(inner.trim(), block)
        }
        "ref" => {
            // 抽出漏れのrefは上付き表示のみ
            format!("<sup class=\"reference\">[注]</sup>")
        }
        "ruby" => {
            // <ruby>漢字<rt>かんじ</rt></ruby>
            if let Some(rt_start) = ssr_find_ci(inner, "<rt>") {
                let base = &inner[..rt_start];
                let rt_inner = &inner[rt_start + 4..];
                let rt = rt_inner.split("</rt>").next().unwrap_or("");
                format!("<ruby>{}<rt>{}</rt></ruby>",
                    render_inline(ctx, base), plain_html(rt))
            } else {
                render_inline(ctx, inner)
            }
        }
        "small" | "big" | "sub" | "sup" | "code" | "kbd" | "s" | "u" | "del"
        | "ins" | "b" | "i" | "em" | "strong" | "abbr" | "cite" | "q" | "var"
        | "samp" | "mark" => {
            format!("<{tag_name}>{}</{tag_name}>", render_inline(ctx, inner))
        }
        "center" => format!("<div class=\"center\">{}</div>", render_inline(ctx, inner)),
        "span" | "font" | "div" => {
            // styleは許可プロパティのみ通す
            let style = ssr_attr(tag_inner, "style").map(|s| sanitize_style(&s))
                .filter(|s| !s.is_empty())
                .map(|s| format!(" style=\"{}\"", esc_html(&s)))
                .unwrap_or_default();
            let tag = if tag_name == "font" { "span" } else { tag_name.as_str() };
            format!("<{tag}{style}>{}</{tag}>", render_inline(ctx, inner))
        }
        "pre" => format!("<pre>{}</pre>", plain_html(inner)),
        "poem" => format!("<div class=\"poem\">{}</div>",
            inner.lines().map(|l| render_inline(ctx, l.trim()))
                .collect::<Vec<_>>().join("<br />")),
        _ => {
            // 未知タグはタグだけ除去して中身を描画
            render_inline(ctx, inner)
        }
    };
    Some((html, consumed))
}

fn sanitize_style(style: &str) -> String {
    let allowed = ["color", "background-color", "background", "font-size",
                   "font-weight", "font-style", "text-align", "text-decoration"];
    let mut out = Vec::new();
    for decl in style.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim();
            if allowed.contains(&k.as_str())
                && !v.to_lowercase().contains("url(")
                && !v.to_lowercase().contains("expression") {
                out.push(format!("{k}: {v}"));
            }
        }
    }
    out.join("; ")
}

/// TeXサブセット描画（記号表＋frac/sqrt/上下付き）。50記事分を想定。
fn render_math(tex: &str, block: bool) -> String {
    let inner = tex_to_html(tex);
    if block {
        format!("<div class=\"math display\" role=\"math\" aria-label=\"{}\">{inner}</div>",
            esc_html(tex))
    } else {
        format!("<span class=\"math\" role=\"math\" aria-label=\"{}\">{inner}</span>",
            esc_html(tex))
    }
}

fn tex_to_html(tex: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = tex.chars().collect();
    let mut i = 0usize;
    let read_group = |chars: &[char], i: &mut usize| -> String {
        // {…} または1文字
        while *i < chars.len() && chars[*i] == ' ' { *i += 1; }
        if *i < chars.len() && chars[*i] == '{' {
            *i += 1;
            let start = *i;
            let mut depth = 1usize;
            while *i < chars.len() {
                match chars[*i] {
                    '{' => depth += 1,
                    '}' => { depth -= 1; if depth == 0 { break; } }
                    _ => {}
                }
                *i += 1;
            }
            let s: String = chars[start..*i].iter().collect();
            if *i < chars.len() { *i += 1; }
            s
        } else if *i < chars.len() {
            let s = chars[*i].to_string();
            *i += 1;
            s
        } else {
            String::new()
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                i += 1;
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() { i += 1; }
                let cmd: String = chars[start..i].iter().collect();
                match cmd.as_str() {
                    "frac" | "dfrac" | "tfrac" => {
                        let num = read_group(&chars, &mut i);
                        let den = read_group(&chars, &mut i);
                        out.push_str(&format!(
                            "<span class=\"frac\"><span class=\"frac-num\">{}</span><span class=\"frac-den\">{}</span></span>",
                            tex_to_html(&num), tex_to_html(&den)));
                    }
                    "sqrt" => {
                        let v = read_group(&chars, &mut i);
                        out.push_str(&format!("√<span class=\"sqrt\">{}</span>", tex_to_html(&v)));
                    }
                    "overline" => {
                        let v = read_group(&chars, &mut i);
                        out.push_str(&format!("<span class=\"overline\">{}</span>", tex_to_html(&v)));
                    }
                    "text" | "mathrm" | "operatorname" => {
                        let v = read_group(&chars, &mut i);
                        out.push_str(&plain_html(&v));
                    }
                    "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "displaystyle" => {}
                    "begin" | "end" => { let _ = read_group(&chars, &mut i); }
                    "" => {
                        // \\ 改行、\, \; スペース等
                        if i < chars.len() {
                            match chars[i] {
                                '\\' => out.push_str("<br />"),
                                ',' | ';' | ':' | ' ' => out.push(' '),
                                other => out.push_str(&plain_html(&other.to_string())),
                            }
                            i += 1;
                        }
                    }
                    other => {
                        out.push_str(tex_symbol(other).unwrap_or(""));
                        if tex_symbol(other).is_none() {
                            // 未知コマンドは名前をそのまま出さず引数だけ描画
                            if i < chars.len() && chars[i] == '{' {
                                let v = read_group(&chars, &mut i);
                                out.push_str(&tex_to_html(&v));
                            }
                        }
                    }
                }
            }
            '^' => {
                i += 1;
                let v = read_group(&chars, &mut i);
                out.push_str(&format!("<sup>{}</sup>", tex_to_html(&v)));
            }
            '_' => {
                i += 1;
                let v = read_group(&chars, &mut i);
                out.push_str(&format!("<sub>{}</sub>", tex_to_html(&v)));
            }
            '{' => {
                let v = read_group(&chars, &mut i);
                out.push_str(&tex_to_html(&v));
            }
            '}' => { i += 1; }
            '&' => { out.push_str(" "); i += 1; }
            _ => {
                out.push_str(&plain_html(&c.to_string()));
                i += 1;
            }
        }
    }
    out
}

fn tex_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ",
        "epsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ",
        "iota" => "ι", "kappa" => "κ", "lambda" => "λ", "mu" => "μ",
        "nu" => "ν", "xi" => "ξ", "pi" => "π", "rho" => "ρ",
        "sigma" => "σ", "tau" => "τ", "upsilon" => "υ", "phi" => "φ",
        "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ",
        "Xi" => "Ξ", "Pi" => "Π", "Sigma" => "Σ", "Phi" => "Φ",
        "Psi" => "Ψ", "Omega" => "Ω",
        "infty" => "∞", "partial" => "∂", "nabla" => "∇",
        "sum" => "∑", "prod" => "∏", "int" => "∫", "oint" => "∮",
        "pm" => "±", "mp" => "∓", "times" => "×", "div" => "÷",
        "cdot" => "·", "cdots" => "⋯", "ldots" => "…", "dots" => "…",
        "leq" => "≤", "geq" => "≥", "neq" => "≠", "approx" => "≈",
        "equiv" => "≡", "propto" => "∝", "sim" => "∼", "simeq" => "≃",
        "in" => "∈", "notin" => "∉", "subset" => "⊂", "supset" => "⊃",
        "subseteq" => "⊆", "supseteq" => "⊇", "cup" => "∪", "cap" => "∩",
        "emptyset" => "∅", "forall" => "∀", "exists" => "∃",
        "rightarrow" => "→", "leftarrow" => "←", "Rightarrow" => "⇒",
        "Leftarrow" => "⇐", "leftrightarrow" => "↔", "Leftrightarrow" => "⇔",
        "uparrow" => "↑", "downarrow" => "↓", "mapsto" => "↦",
        "angle" => "∠", "perp" => "⊥", "parallel" => "∥",
        "degree" => "°", "prime" => "′", "hbar" => "ℏ",
        "ell" => "ℓ", "Re" => "ℜ", "Im" => "ℑ", "aleph" => "ℵ",
        "odot" => "⊙", "oplus" => "⊕", "otimes" => "⊗",
        "land" | "wedge" => "∧", "lor" | "vee" => "∨", "neg" => "¬",
        "therefore" => "∴", "because" => "∵",
        _ => return None,
    })
}


/// CSS色として安全な値だけ通す（#rgb/#rrggbb/色名）。不正なら既定値。
fn valid_color(v: &str, default: &str) -> String {
    let v = v.trim();
    let hex = v.strip_prefix('#').map(|h| {
        (h.len() == 3 || h.len() == 4 || h.len() == 6 || h.len() == 8)
            && h.chars().all(|c| c.is_ascii_hexdigit())
    }).unwrap_or(false);
    if hex || (!v.is_empty() && v.chars().all(|c| c.is_ascii_alphabetic())) {
        v.to_string()
    } else {
        default.to_string()
    }
}

/// 政党色（ja.wikipedia.org Template:Party color の主要政党値。未定義は #F8F9FA）。
fn party_color_hex(name: &str) -> &'static str {
    match name.trim() {
        "自由民主党" | "自民党" | "自民" | "Liberal Democratic Party (Japan)" => "#3CA324",
        "立憲民主党" | "立憲民主党 (日本 2020)" | "立民"
        | "Constitutional Democratic Party of Japan" => "#00469C",
        "日本維新の会" | "維新" => "#B8CE43",
        "公明党" | "公明" => "#F95580",
        "日本共産党" | "共産" => "#DB001C",
        "民主党 (日本 1998-2016)" => "#CE2029",
        "国民民主党" | "国民" => "#FFBA00",
        "れいわ新選組" | "れいわ" => "#ED008C",
        "NHKから国民を守る党" | "みんなでつくる党" => "#F8EA0D",
        "社会民主党" | "社民党" | "社民" => "#01B0D8",
        "参政党" => "#FF7A00",
        "日本保守党" => "#1E50A2",
        _ => "#F8F9FA",
    }
}

/// テンプレート1件の描画。inner は {{ }} の内側。
fn country_name(code: &str) -> &str {
    match code.trim().to_uppercase().as_str() {
        "JPN" | "JP" => "日本", "USA" | "US" => "アメリカ合衆国",
        "GBR" | "UK" | "GB" => "イギリス", "FRA" | "FR" => "フランス",
        "DEU" | "DE" => "ドイツ", "ITA" | "IT" => "イタリア",
        "ESP" | "ES" => "スペイン", "CHN" | "CN" => "中華人民共和国",
        "KOR" | "KR" => "大韓民国", "PRK" | "KP" => "朝鮮民主主義人民共和国",
        "RUS" | "RU" => "ロシア", "IND" | "IN" => "インド",
        "AUS" | "AU" => "オーストラリア", "CAN" | "CA" => "カナダ",
        "BRA" | "BR" => "ブラジル", "MEX" | "MX" => "メキシコ",
        "TWN" | "TW" => "台湾", "HKG" | "HK" => "香港",
        "THA" | "TH" => "タイ", "VNM" | "VN" => "ベトナム",
        "IDN" | "ID" => "インドネシア", "PHL" | "PH" => "フィリピン",
        "MYS" | "MY" => "マレーシア", "SGP" | "SG" => "シンガポール",
        "NZL" | "NZ" => "ニュージーランド", "CHE" | "CH" => "スイス",
        "NLD" | "NL" => "オランダ", "SWE" | "SE" => "スウェーデン",
        "NOR" | "NO" => "ノルウェー", "DNK" | "DK" => "デンマーク",
        "FIN" | "FI" => "フィンランド", "POL" | "PL" => "ポーランド",
        "UKR" | "UA" => "ウクライナ", "TUR" | "TR" => "トルコ",
        "IRN" | "IR" => "イラン", "IRQ" | "IQ" => "イラク",
        "ISR" | "IL" => "イスラエル", "EGY" | "EG" => "エジプト",
        "ZAF" | "ZA" => "南アフリカ共和国", "ARG" | "AR" => "アルゼンチン",
        "CHL" | "CL" => "チリ", "PER" | "PE" => "ペルー",
        "MNG" | "MN" => "モンゴル", "KAZ" | "KZ" => "カザフスタン",
        _ => code.trim(),
    }
}

fn render_template(ctx: &RenderCtx, inner: &str, block: bool) -> String {
    let parts = ssr_split_template_parts(inner);
    let raw_name = parts.first().map(|s| s.trim().to_string()).unwrap_or_default();
    // パーサー関数 {{#if:…}} 等
    if let Some(rest) = raw_name.strip_prefix('#') {
        return render_parser_function(ctx, rest, &parts);
    }
    let name = canonical_template(&raw_name);
    let args = parse_targs(&parts[1.min(parts.len())..]);
    if is_infobox(&name) {
        return infobox_html(ctx, &name, &args);
    }
    match name.as_str() {
        "hatnote" | "dablink" => {
            let text = args.pos(0).unwrap_or("");
            format!("<p class=\"hatnote\">{}</p>", render_inline(ctx, text))
        }
        "main" | "main list" | "details" => {
            let links = args.positional.iter().filter(|s| !s.trim().is_empty())
                .map(|t| wiki_link_html(ctx, t.trim(), t.trim()))
                .collect::<Vec<_>>().join("」および「");
            format!("<p class=\"hatnote\">詳細は「{links}」を参照</p>")
        }
        "see also" => {
            let links = args.positional.iter().filter(|s| !s.trim().is_empty())
                .map(|t| wiki_link_html(ctx, t.trim(), t.trim()))
                .collect::<Vec<_>>().join("、");
            if ctx.lang == "ja" {
                format!("<p class=\"hatnote\">「{links}」も参照</p>")
            } else {
                format!("<p class=\"hatnote\">See also: {links}</p>")
            }
        }
        "about" | "otheruses" | "otheruses2" | "otheruseslist" => {
            // 「この項目では、Xについて説明しています。Yについては「Z」をご覧ください。」
            let mut s = String::new();
            if let Some(topic) = args.pos(0) {
                s.push_str(&format!("この項目では、{}について説明しています。", render_inline(ctx, topic)));
            }
            let mut i = 1;
            while i + 1 < args.positional.len() && i <= 9 {
                let (what, where_) = (&args.positional[i], &args.positional[i + 1]);
                if !what.trim().is_empty() && !where_.trim().is_empty() {
                    s.push_str(&format!("{}については「{}」をご覧ください。",
                        render_inline(ctx, what.trim()),
                        wiki_link_html(ctx, where_.trim(), where_.trim())));
                }
                i += 2;
            }
            if s.is_empty() {
                if let Some(t) = args.pos(0) { s = render_inline(ctx, t); }
            }
            format!("<p class=\"hatnote\">{s}</p>")
        }
        "redirect" | "redirect2" | "redirect3" => {
            let from = args.pos(0).unwrap_or("");
            let mut s = format!("「{}」はこの項目へ転送されています。", esc_html(from));
            if let (Some(usage), Some(to)) = (args.pos(1), args.pos(2)) {
                s.push_str(&format!("{}の用法については「{}」をご覧ください。",
                    render_inline(ctx, usage), wiki_link_html(ctx, to, to)));
            }
            format!("<p class=\"hatnote\">{s}</p>")
        }
        "混同" => {
            let links = args.positional.iter().filter(|s| !s.trim().is_empty())
                .map(|t| wiki_link_html(ctx, t.trim(), t.trim()))
                .collect::<Vec<_>>().join("、");
            format!("<p class=\"hatnote\">「{links}」とは異なります。</p>")
        }
        "簡易区別" => {
            // 本家: リンクしない太字文「**別の概念**とは異なります」
            let what = args.pos(0).unwrap_or("");
            format!("<p class=\"hatnote\"><strong>{}</strong>とは異なります。</p>",
                render_inline(ctx, what))
        }
        "別人" => {
            let to = args.pos(0).unwrap_or("");
            format!("<p class=\"hatnote\">「{}」とは別人です。</p>",
                wiki_link_html(ctx, to, to))
        }
        // {{tl|名前}} はテンプレート名へのリンク表示（説明文で使う。本家 Template:Tl）
        "tl" | "tlx" | "tlu" => {
            let target = args.pos(0).unwrap_or("").trim();
            if target.is_empty() {
                String::new()
            } else {
                let mut label = format!("{{{{{target}");
                if name == "tlx" {
                    for extra in args.positional.iter().skip(1) {
                        label.push('|');
                        label.push_str(extra.trim());
                    }
                }
                label.push_str("}}");
                // ラベル内の {{…}} を展開しないよう、リンクは直接組み立てる
                format!("<a href=\"/wiki/{}\">{}</a>",
                    encode_uri_component(&format!("Template:{}", target.replace(' ', "_"))),
                    esc_html(&label))
            }
        }
        // 短い説明文は記事名の下・検索・プレビューに出すメタ情報。本文には出さない
        "短い説明" | "short description" | "shortdescription" => String::new(),
        "告知" => {
            // 本家 {{Ambox|type=style|text=…}} / {{告知|種別|本文}}
            let tone = match args.get(&["type"]).or_else(|| args.pos(0)) {
                Some("delete") => "delete", Some("content") => "content",
                Some("style") => "style", Some("notice") => "notice",
                Some("move") => "move", Some("protection") => "protection",
                _ => "content",
            };
            let text = args.get(&["text", "本文"]).or_else(|| args.pos(1))
                .or_else(|| if args.get(&["type"]).is_some() { None } else { args.pos(0) })
                .unwrap_or("");
            ambox_html(ctx, tone, text)
        }
        "ユーモア格付け" => {
            let rank = args.pos(0).unwrap_or("未格付け");
            let note = args.pos(1).unwrap_or("");
            let text = if ctx.lang == "ja" {
                if note.is_empty() {
                    format!("ユーモア格付け：'''{rank}'''（嘘記事としての格付けであり、記事の信頼性を示すものではありません）")
                } else {
                    format!("ユーモア格付け：'''{rank}''' — {note}（嘘記事としての格付けであり、記事の信頼性を示すものではありません）")
                }
            } else {
                format!("Humor rating: '''{rank}''' (a parody rating, not a reliability rating)")
            };
            ambox_html_icon(ctx, "humor", "laugh", &text)
        }
        "要出典" => {
            if block {
                ambox_html(ctx, "content",
                    "この記事には参考文献や外部リンクが不足しています。出典を追加して記事の信頼性向上にご協力ください。")
            } else {
                "<sup class=\"reference\">[要出典]</sup>".to_string()
            }
        }
        "Multiple issues" | "複数の問題" => {
            // 本家: 入れ子の告知テンプレートを1箱に列挙
            let mut items = String::new();
            for part in &args.positional {
                let t = part.trim();
                if t.starts_with("{{") {
                    items.push_str(&format!("<li>{}</li>", render_inline(ctx, t)));
                }
            }
            if items.is_empty() {
                ambox_html(ctx, "content", "この記事には複数の問題があります。改善やノートページでの議論にご協力ください。")
            } else {
                format!("<div class=\"ambox ambox-content\" role=\"note\"><p>この記事には複数の問題があります。</p><ul>{items}</ul></div>")
            }
        }
        "reflist" => references_html(ctx),
        "Timeline" => timeline_html(ctx, &args),
        "Graph" => {
            let kind = if raw_name.contains("円") || raw_name.to_lowercase().contains("pie") {
                "pie"
            } else if raw_name.contains("折れ線") || raw_name.to_lowercase().contains("line") {
                "line"
            } else { "bar" };
            graph_html(ctx, &args, kind)
        }
        "Location map" => location_map_html(ctx, &args),
        "coord" => coord_html(ctx, &args),
        "Navbox" => navbox_template_html(ctx, &args),
        "quote" | "cquote" => {
            let text = args.get(&["text", "本文"]).or_else(|| args.pos(0)).unwrap_or("");
            let author = args.get(&["author", "著者"]).or_else(|| args.pos(1)).unwrap_or("");
            let source = args.get(&["source", "出典"]).or_else(|| args.pos(2)).unwrap_or("");
            let mut s = format!("<blockquote><p>{}</p>", render_inline(ctx, text));
            if !author.is_empty() || !source.is_empty() {
                let mut foot = render_inline(ctx, author);
                if !source.is_empty() {
                    if !foot.is_empty() { foot.push_str("、"); }
                    foot.push_str(&render_inline(ctx, source));
                }
                s.push_str(&format!("<footer>{foot}</footer>"));
            }
            s.push_str("</blockquote>");
            s
        }
        "clear" => "<div class=\"clear-both\"></div>".to_string(),
        "flagicon" => {
            let code = args.pos(0).unwrap_or("");
            format!("<span class=\"flagicon\" title=\"{}\">{}</span>",
                esc_html(country_name(code)), esc_html(country_name(code)))
        }
        "chem" => {
            let f = args.positional.join("");
            let mut s = String::new();
            for c in f.chars() {
                if c.is_ascii_digit() { s.push_str(&format!("<sub>{c}</sub>")); }
                else { s.push_str(&plain_html(&c.to_string())); }
            }
            s
        }
        "math" => render_math(args.pos(0).unwrap_or(""), false),
        "convert" | "変換" => {
            // {{convert|値|変換元|変換先}} 主要単位の換算（本家形式: 値 単位 (換算値 単位)）
            let v = args.pos(0).unwrap_or("");
            let from = args.pos(1).unwrap_or("");
            let to = args.pos(2).unwrap_or("");
            let num: Option<f64> = v.replace(',', "").parse().ok();
            // 単位表（基準単位への係数）。変換先省略時は本家の既定単位
            fn unit_factor(u: &str) -> Option<f64> {
                Some(match u {
                    "mm" => 0.001, "cm" => 0.01, "m" => 1.0, "km" => 1000.0,
                    "in" => 0.0254, "ft" => 0.3048, "yd" => 0.9144, "mi" => 1609.344,
                    "nmi" => 1852.0,
                    "mg" => 0.000001, "g" => 0.001, "kg" => 1.0, "t" => 1000.0,
                    "oz" => 0.0283495, "lb" => 0.453592, "st" => 6.35029,
                    "m2" => 1.0, "km2" => 1e6, "ha" => 10000.0,
                    "sqft" => 0.092903, "acre" => 4046.86, "sqmi" => 2589988.0,
                    "ml" | "mL" => 0.001, "L" | "l" => 1.0, "m3" => 1000.0,
                    "gal" => 3.78541, "floz" => 0.0295735,
                    "km/h" => 1.0, "mph" => 1.609344, "m/s" => 3.6, "kn" => 1.852,
                    "Pa" => 1.0, "kPa" => 1000.0, "MPa" => 1e6, "bar" => 100000.0,
                    "atm" => 101325.0, "psi" => 6894.76,
                    "J" => 1.0, "kJ" => 1000.0, "cal" => 4.184, "kcal" => 4184.0,
                    "W" => 1.0, "kW" => 1000.0, "hp" => 745.7, "PS" => 735.5,
                    _ => return None,
                })
            }
            let default_to = match from {
                "km" => "mi", "mi" => "km", "m" => "ft", "ft" => "m",
                "cm" => "in", "in" => "cm", "kg" => "lb", "lb" => "kg",
                "ha" => "acre", "acre" => "ha", "km2" => "sqmi", "sqmi" => "km2",
                "C" => "F", "F" => "C", _ => "",
            };
            let to_owned;
            let to = if to.is_empty() { to_owned = default_to.to_string(); &to_owned } else { to };
            let factor = match (unit_factor(from), unit_factor(to)) {
                (Some(a), Some(b)) => Some(a / b),
                _ => None,
            };
            match (num, factor) {
                (Some(n), Some(f)) if !to.is_empty() => {
                    let converted = n * f;
                    let shown = if converted.fract() == 0.0 {
                        format!("{}", converted as i64)
                    } else {
                        format!("{converted:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
                    };
                    format!("{} {} ({} {})", esc_html(v), esc_html(from), shown, esc_html(to))
                }
                _ if (from == "°C" || from == "C") && (to == "°F" || to == "F") => match num {
                    Some(n) => format!("{} °C ({} °F)", esc_html(v), (n * 9.0 / 5.0 + 32.0).round() as i64),
                    None => format!("{} {}", esc_html(v), esc_html(from)).trim().to_string(),
                },
                _ if (from == "°F" || from == "F") && (to == "°C" || to == "C") => match num {
                    Some(n) => format!("{} °F ({} °C)", esc_html(v), ((n - 32.0) * 5.0 / 9.0).round() as i64),
                    None => format!("{} {}", esc_html(v), esc_html(from)).trim().to_string(),
                },
                _ => format!("{} {}", esc_html(v), esc_html(from)).trim().to_string(),
            }
        }
        _ if name.to_lowercase().starts_with("lang-") => {
            // 本家 {{Lang-en|…}} → 「英語: …」
            let code = name[5..].to_lowercase();
            let lang_name = match code.as_str() {
                "en" => "英語", "de" => "ドイツ語", "fr" => "フランス語",
                "es" => "スペイン語", "it" => "イタリア語", "pt" => "ポルトガル語",
                "ru" => "ロシア語", "zh" => "中国語", "ko" => "朝鮮語",
                "ar" => "アラビア語", "hi" => "ヒンディー語", "la" => "ラテン語",
                "el" => "ギリシア語", "nl" => "オランダ語", "sv" => "スウェーデン語",
                "pl" => "ポーランド語", "tr" => "トルコ語", "fa" => "ペルシア語",
                "he" => "ヘブライ語", "vi" => "ベトナム語", "th" => "タイ語",
                "id" => "インドネシア語", "uk" => "ウクライナ語", "cs" => "チェコ語",
                "da" => "デンマーク語", "fi" => "フィンランド語", "no" => "ノルウェー語",
                "hu" => "ハンガリー語", "ro" => "ルーマニア語", "bg" => "ブルガリア語",
                "sr" => "セルビア語", "hr" => "クロアチア語", "sk" => "スロバキア語",
                "sl" => "スロベニア語", "lt" => "リトアニア語", "lv" => "ラトビア語",
                "et" => "エストニア語", "ca" => "カタルーニャ語", "eu" => "バスク語",
                "gl" => "ガリシア語", "cy" => "ウェールズ語", "ga" => "アイルランド語",
                "is" => "アイスランド語", "mt" => "マルタ語", "sq" => "アルバニア語",
                "mk" => "マケドニア語", "be" => "ベラルーシ語", "ka" => "グルジア語",
                "hy" => "アルメニア語", "az" => "アゼルバイジャン語", "kk" => "カザフ語",
                "uz" => "ウズベク語", "mn" => "モンゴル語", "my" => "ビルマ語",
                "km" => "クメール語", "lo" => "ラーオ語", "ne" => "ネパール語",
                "si" => "シンハラ語", "bn" => "ベンガル語", "ta" => "タミル語",
                "te" => "テルグ語", "ml" => "マラヤーラム語", "kn" => "カンナダ語",
                "mr" => "マラーティー語", "pa" => "パンジャーブ語", "gu" => "グジャラート語",
                "ur" => "ウルドゥー語", "ps" => "パシュトー語", "ku" => "クルド語",
                "sw" => "スワヒリ語", "am" => "アムハラ語", "yo" => "ヨルバ語",
                "ig" => "イボ語", "ha" => "ハウサ語", "zu" => "ズールー語",
                _ => "",
            };
            let text = args.pos(0).unwrap_or("");
            if lang_name.is_empty() || args.get(&["links"]).map(|v| v == "no").unwrap_or(false) {
                format!("<span lang=\"{code}\">{}</span>", render_inline(ctx, text))
            } else {
                format!("{}: <span lang=\"{code}\">{}</span>",
                    wiki_link_html(ctx, lang_name, lang_name), render_inline(ctx, text))
            }
        }
        "生年月日と年齢" | "birth date and age" | "birth date" => {
            let (y, m, d) = (args.pos(0).unwrap_or(""), args.pos(1).unwrap_or(""), args.pos(2).unwrap_or(""));
            let mut s = format!("({y}-{m:0>2}-{d:0>2}) {y}年{m}月{d}日");
            if name != "birth date" {
                if let (Ok(yv), Ok(mv), Ok(dv)) = (y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>()) {
                    let now = Utc::now() + chrono::Duration::hours(9);
                    let (cy, cm, cd): (i64, i64, i64) = (
                        now.format("%Y").to_string().parse().unwrap_or(yv),
                        now.format("%m").to_string().parse().unwrap_or(1),
                        now.format("%d").to_string().parse().unwrap_or(1));
                    let mut age = cy - yv;
                    if (cm, cd) < (mv, dv) { age -= 1; }
                    s.push_str(&format!("（{age}歳）"));
                }
            }
            s
        }
        "死亡年月日と没年齢" | "death date and age" | "death date" => {
            // {{死亡年月日と没年齢|没年|没月|没日|生年|生月|生日}}
            let (y, m, d) = (args.pos(0).unwrap_or(""), args.pos(1).unwrap_or(""), args.pos(2).unwrap_or(""));
            let mut s = format!("({y}-{m:0>2}-{d:0>2}) {y}年{m}月{d}日");
            if name != "death date" {
                if let (Ok(yv), Ok(mv), Ok(dv), Ok(by), Ok(bm), Ok(bd)) = (
                    y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>(),
                    args.pos(3).unwrap_or("").parse::<i64>(),
                    args.pos(4).unwrap_or("").parse::<i64>(),
                    args.pos(5).unwrap_or("").parse::<i64>()) {
                    let mut age = yv - by;
                    if (mv, dv) < (bm, bd) { age -= 1; }
                    s.push_str(&format!("（{age}歳没）"));
                }
            }
            s
        }
        "start date" | "end date" | "開始日" | "終了日" => {
            let (y, m, d) = (args.pos(0).unwrap_or(""), args.pos(1).unwrap_or(""), args.pos(2).unwrap_or(""));
            if m.is_empty() { format!("{y}年") }
            else if d.is_empty() { format!("{y}年{m}月") }
            else { format!("{y}年{m}月{d}日") }
        }
        "circa" | "c." => format!("{}年頃", args.pos(0).unwrap_or("")),
        "lang" => {
            let code = args.pos(0).unwrap_or("");
            let text = args.pos(1).or_else(|| args.pos(0)).unwrap_or("");
            if code.chars().all(|c| c.is_ascii_alphabetic() || c == '-') && !code.is_empty() {
                format!("<span lang=\"{}\" xml:lang=\"{}\">{}</span>",
                    esc_html(code), esc_html(code), render_inline(ctx, text))
            } else {
                render_inline(ctx, text)
            }
        }
        "ruby" => {
            let base = args.pos(0).unwrap_or("");
            let rt = args.pos(1).unwrap_or("");
            format!("<ruby>{}<rt>{}</rt></ruby>", render_inline(ctx, base), plain_html(rt))
        }
        "ISBN" => {
            let isbn = args.pos(0).unwrap_or("");
            format!("ISBN {}", esc_html(isbn))
        }
        "colorbox" | "Colorbox" => {
            // ja本家 {{Colorbox|色|文字列|リンク先}}（Legend3代替）
            let bg = valid_color(args.pos(0).unwrap_or(""), "transparent");
            let text = args.pos(1).unwrap_or("");
            let link = args.pos(2).unwrap_or("");
            let inner = format!("<span class=\"color-box\" style=\"display:inline-block;min-width:1em;padding:0 0.25em;text-align:center;background-color:{bg};border:1px solid black\">{}</span>",
                if text.is_empty() { "&nbsp;".to_string() } else { render_inline(ctx, text) });
            if link.is_empty() { inner } else { format!("{} {}", inner, wiki_link_html(ctx, link, link)) }
        }
        "color box" => {
            // 本家 {{Color box|背景色|文字列|文字色|border=枠線色}}
            let bg = valid_color(args.pos(0).unwrap_or(""), "transparent");
            let text = args.pos(1).unwrap_or("");
            let fg = valid_color(args.pos(2).unwrap_or(""), "black");
            let border = valid_color(args.get(&["border"]).unwrap_or(""), "black");
            let inner = if text.is_empty() {
                "&nbsp;".to_string()
            } else {
                render_inline(ctx, text)
            };
            format!("<span class=\"color-box\" style=\"display:inline-block;min-width:1em;padding:0 0.25em;text-align:center;background-color:{bg};color:{fg};border:1px solid {border}\">{inner}</span>")
        }
        "key press" => {
            let keys = args.positional.iter().filter(|k| !k.trim().is_empty())
                .map(|k| format!("<kbd>{}</kbd>", plain_html(k.trim())))
                .collect::<Vec<_>>().join("+");
            keys
        }
        "傍点" => {
            let text = args.pos(0).unwrap_or("");
            format!("<span style=\"text-emphasis:filled circle;text-emphasis-position:over right\">{}</span>",
                render_inline(ctx, text))
        }
        "age" => {
            // {{age|年|月|日}} 現在日（UTC）時点の満年齢
            let y: i64 = args.pos(0).and_then(|v| v.parse().ok()).unwrap_or(0);
            let m: i64 = args.pos(1).and_then(|v| v.parse().ok()).unwrap_or(1);
            let d: i64 = args.pos(2).and_then(|v| v.parse().ok()).unwrap_or(1);
            if y <= 0 {
                String::new()
            } else {
                let now = Utc::now();
                let (cy, cm, cd): (i64, i64, i64) = (
                    now.format("%Y").to_string().parse().unwrap_or(y),
                    now.format("%m").to_string().parse().unwrap_or(1),
                    now.format("%d").to_string().parse().unwrap_or(1),
                );
                let mut age = cy - y;
                if (cm, cd) < (m, d) { age -= 1; }
                format!("{age}")
            }
        }
        "仮リンク" => {
            // 本家 {{仮リンク|日本語項目名|言語|他言語項目名}}:
            // 日本語項目名（赤リンク）＋「（英語版）」
            let target = args.pos(0).unwrap_or("");
            let lang = args.pos(1).unwrap_or("en");
            let label = args.get(&["label"]).unwrap_or(target);
            let lang_name = match lang {
                "en" => "英語", "de" => "ドイツ語", "fr" => "フランス語",
                "es" => "スペイン語", "zh" => "中国語", "ko" => "朝鮮語",
                "ru" => "ロシア語", _ => lang,
            };
            format!("{}（{}版）", wiki_link_html(ctx, target, label), esc_html(lang_name))
        }
        "赤リンク" => {
            let target = args.pos(0).unwrap_or("");
            let label = args.pos(1).unwrap_or(target);
            format!("<a class=\"new\" href=\"/wiki/{}\" title=\"{}\">{}</a>",
                encode_uri_component(&target.replace(' ', "_")),
                esc_html(target), render_inline(ctx, label))
        }
        "official website" => {
            let url = args.pos(0).unwrap_or("");
            let label = args.pos(1).unwrap_or(
                if ctx.lang == "ja" { "公式ウェブサイト" } else { "Official website" });
            if url.starts_with("https://") || url.starts_with("http://") {
                format!("<a class=\"external\" href=\"{}\" rel=\"noopener noreferrer\">{}</a>",
                    esc_html(url), render_inline(ctx, label))
            } else {
                render_inline(ctx, label)
            }
        }
        "hidden begin" => {
            let title = args.pos(0).unwrap_or("");
            let body = args.pos(1).unwrap_or("");
            format!("<details class=\"hidden-begin\"><summary>{}</summary>{}</details>",
                render_inline(ctx, title), render_inline(ctx, body))
        }
        "hidden end" => String::new(),
        "efn" => {
            // 通常は ssr_extract_refs が脚注として抽出する。抽出されなかった
            // 場合（表示例等）は注釈マーカーとして出す。
            let note = args.pos(0).unwrap_or("");
            format!("<sup class=\"reference\" title=\"{}\">[注]</sup>", esc_html(note))
        }
        "notelist" => references_html(ctx),
        "sfn" => {
            // {{sfn|著者|年|p=ページ}} 著者・年形式の短縮引用
            let author = args.pos(0).unwrap_or("");
            let year = args.pos(1).unwrap_or("");
            let page = args.get(&["p", "pp", "page"]).unwrap_or("");
            let mut label = format!("{} {}", esc_html(author), esc_html(year));
            if !page.is_empty() {
                label.push_str(&format!(", p. {}", esc_html(page)));
            }
            format!("<sup class=\"reference\"><a href=\"#CITEREF{}{}\">[{}]</a></sup>",
                esc_html(&author.replace(' ', "_")), esc_html(year), label.trim())
        }
        "harvard citation" => {
            // {{harvard citation|著者|年|title=書名|publisher=出版社|isbn=…}}
            let author = args.pos(0).unwrap_or("");
            let year = args.pos(1).unwrap_or("");
            let title = args.get(&["title", "題名"]).unwrap_or("");
            let publisher = args.get(&["publisher", "出版社"]).unwrap_or("");
            let isbn = args.get(&["isbn", "ISBN"]).unwrap_or("");
            let mut s = format!("<span class=\"citation\" id=\"CITEREF{}{}\">",
                esc_html(&author.replace(' ', "_")), esc_html(year));
            if !author.is_empty() { s.push_str(&format!("{} ", render_inline(ctx, author))); }
            if !year.is_empty() { s.push_str(&format!("({})", esc_html(year))); }
            if !title.is_empty() {
                s.push_str(&format!("『{}』", render_inline(ctx, title)));
            }
            if !publisher.is_empty() {
                s.push_str(&format!("、{}", render_inline(ctx, publisher)));
            }
            if !isbn.is_empty() {
                s.push_str(&format!("、ISBN {}", esc_html(isbn)));
            }
            s.push_str("。</span>");
            s
        }
        "succession box" => {
            // 本家継承表: 先代 | 称号・在位 | 次代 の3列
            let title = args.get(&["title", "称号"]).unwrap_or("");
            let before = args.get(&["before", "先代"]).unwrap_or("");
            let years = args.get(&["years", "在位"]).unwrap_or("");
            let after = args.get(&["after", "次代"]).unwrap_or("");
            let (pre, post) = if ctx.lang == "ja" {
                ("先代", "次代")
            } else {
                ("Preceded by", "Succeeded by")
            };
            format!("<table class=\"wikitable succession-box\"><tbody><tr><td>{pre}<br>{}</td><td><strong>{}</strong><br>{}</td><td>{post}<br>{}</td></tr></tbody></table>",
                render_inline(ctx, before), render_inline(ctx, title),
                render_inline(ctx, years), render_inline(ctx, after))
        }
        "marriage" => {
            // {{marriage|配偶者|結婚年|終了年}}
            let spouse = args.pos(0).unwrap_or("");
            let from = args.pos(1).unwrap_or("");
            let to = args.pos(2).unwrap_or("");
            let mut s = render_inline(ctx, spouse);
            if !from.is_empty() {
                if ctx.lang == "ja" {
                    s.push_str(&format!("（結婚 {}年", esc_html(from)));
                    if !to.is_empty() {
                        s.push_str(&format!("、離婚 {}年", esc_html(to)));
                    }
                    s.push('）');
                } else {
                    s.push_str(&format!(" (m. {}", esc_html(from)));
                    if !to.is_empty() {
                        s.push_str(&format!("; div. {}", esc_html(to)));
                    }
                    s.push(')');
                }
            }
            s
        }
        "flagcountry" => {
            let country = args.pos(0).unwrap_or("");
            let name_jp = country_name(country);
            let target = args.get(&["name"]).unwrap_or(name_jp);
            let label = args.pos(1).unwrap_or(target);
            wiki_link_html(ctx, target, label)
        }
        "party color" => {
            // 本家は色コード自体を返す（style属性内で使う）
            party_color_hex(args.pos(0).unwrap_or("")).to_string()
        }
        "election box candidate" => {
            let party = args.get(&["party", "政党"]).unwrap_or("");
            let votes = args.get(&["votes", "得票数"]).unwrap_or("");
            let pct = args.get(&["percentage", "得票率"]).unwrap_or("");
            let seats = args.get(&["seats", "議席"]).unwrap_or("");
            let color = party_color_hex(party);
            format!("<table class=\"wikitable election-box\"><tbody><tr><td style=\"background-color:{color};width:0.5em\"></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr></tbody></table>",
                render_inline(ctx, party), esc_html(votes), esc_html(pct), esc_html(seats))
        }
        "sister project" => {
            let label = if ctx.lang == "ja" { "姉妹プロジェクト" } else { "Sister projects" };
            format!("<div class=\"sister-project\"><strong>{label}</strong></div>")
        }
        "Authority control" => {
            // 典拠管理: 各データベースへのリンク表
            let mut rows = String::new();
            for (key, label, base) in [
                ("wikidata", "Wikidata", "https://www.wikidata.org/wiki/"),
                ("viaf", "VIAF", "https://viaf.org/viaf/"),
                ("isni", "ISNI", "https://isni.org/isni/"),
                ("lccn", "LCCN", "https://id.loc.gov/authorities/names/"),
                ("gnd", "GND", "https://d-nb.info/gnd/"),
                ("ndl", "NDL", "https://id.ndl.go.jp/auth/ndlna/"),
                ("orcid", "ORCID", "https://orcid.org/"),
            ] {
                let upper = key.to_uppercase();
                if let Some(v) = args.get(&[key, upper.as_str()]) {
                    rows.push_str(&format!(
                        "<tr><th scope=\"row\">{label}</th><td><a class=\"external\" href=\"{base}{}\" rel=\"noopener noreferrer\">{}</a></td></tr>",
                        encode_uri_component(v), esc_html(v)));
                }
            }
            if rows.is_empty() { return String::new(); }
            let heading = if ctx.lang == "ja" { "典拠管理" } else { "Authority control" };
            format!("<table class=\"wikitable authority-control\"><caption>{heading}</caption><tbody>{rows}</tbody></table>")
        }
        _ => {
            if let Some((_, tone, icon, ja, en)) = AMBOX_TEMPLATES.iter().find(|(n, ..)| *n == name) {
                // 本家: 第1無名引数は統合先・新名等の対象であり告知文を置換しない。
                // date= は末尾に（○年○月）、section=1 で「この記事は→この節は」
                let mut text = if ctx.lang == "ja" { ja.to_string() } else { en.to_string() };
                if args.get(&["section"]).is_some() {
                    text = text.replace("この記事は", "この節は").replace("この項目は", "この節は");
                }
                if let Some(target) = args.pos(0) {
                    // 日付らしい引数は date として扱う（{{出典の明記|2019年1月}}）
                    if target.contains('年') && target.chars().count() <= 12 {
                        text.push_str(&format!("（{target}）"));
                    } else if ["要統合", "改名提案", "分割提案"].contains(&name.as_str()) {
                        text.push_str(&format!("（対象：{target}）"));
                    } else if name == "記事名の制約" {
                        text = format!("本来の表記は「{target}」です。この記事に付けられたページ名は技術的な制限または記事名の制約により不正確なものとなっています。");
                    }
                }
                if let Some(date) = args.get(&["date", "日付"]) {
                    text.push_str(&format!("（{date}）"));
                }
                return ambox_html_icon(ctx, tone, icon, &text);
            }
            if name.ends_with("-stub") || name == "Stub" || name.ends_with("のスタブ") {
                let genre = name.trim_end_matches("-stub").trim_end_matches("のスタブ");
                let text = if genre.is_empty() || genre == "Stub" {
                    "この項目は書きかけです。加筆・訂正できるMuseは参加方法を参照してください。".to_string()
                } else {
                    format!("この項目は{genre}に関する書きかけです。加筆・訂正できるMuseは参加方法を参照してください。")
                };
                return ambox_html(ctx, "stub", &text);
            }
            if let Some(cite) = ssr_cite_text(inner) {
                // 文中のcite（抽出されなかったもの）は書誌を小さく表示
                return format!("<span class=\"citation\">{}</span>", render_inline(ctx, &cite));
            }
            if let Some((_, ja, en)) = INLINE_TAGS.iter().find(|(n, ..)| *n == name) {
                let label = if ctx.lang == "ja" { ja } else { en };
                let text = args.pos(0).unwrap_or("");
                return format!("{}<sup class=\"reference\">[{}]</sup>",
                    render_inline(ctx, text), esc_html(label));
            }
            // ユーザー定義テンプレートの展開
            if ctx.depth < 5 {
                if let Some(body) = ctx.templates.get(&name)
                    .or_else(|| ctx.templates.get(&raw_name)) {
                    let expanded = expand_template_params(body, &args);
                    let mut child = ctx.clone();
                    child.depth += 1;
                    return if block {
                        render_blocks(&child, &expanded)
                    } else {
                        render_inline(&child, expanded.trim())
                    };
                }
            }
            // 未知テンプレートは赤リンク風に表示し、記事を壊さない
            format!("<span class=\"new template-missing\" title=\"Template:{}（未作成のテンプレート）\">Template:{}</span>",
                esc_html(&name), esc_html(&name))
        }
    }
}

fn render_parser_function(ctx: &RenderCtx, rest: &str, parts: &[String]) -> String {
    // {{#if:条件|真|偽}} {{#ifeq:a|b|真|偽}} {{#expr:式}}
    let (func, first) = match rest.split_once(':') {
        Some((f, v)) => (f.trim().to_lowercase(), v.trim().to_string()),
        None => (rest.trim().to_lowercase(), String::new()),
    };
    let arg = |i: usize| -> String {
        if i == 0 { first.clone() }
        else { parts.get(i).map(|s| s.trim().to_string()).unwrap_or_default() }
    };
    match func.as_str() {
        "if" => {
            if arg(0).is_empty() { render_inline(ctx, &arg(2)) }
            else { render_inline(ctx, &arg(1)) }
        }
        "ifeq" => {
            if arg(0) == arg(1) { render_inline(ctx, &arg(2)) }
            else { render_inline(ctx, &arg(3)) }
        }
        "expr" => {
            // 安全な四則演算のみ（数値と演算子だけを評価）
            match eval_expr(&arg(0)) {
                Some(v) => {
                    if v.fract() == 0.0 { format!("{}", v as i64) }
                    else { format!("{v}") }
                }
                None => String::new(),
            }
        }
        "invoke" => {
            // Luaモジュールはサーバー描画では未対応（本文を壊さない）
            String::new()
        }
        _ => String::new(),
    }
}

/// 数値と + - * / ( ) のみを評価する小さな式評価器。
fn eval_expr(expr: &str) -> Option<f64> {
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0usize;
    fn parse_expr(chars: &[char], i: &mut usize) -> Option<f64> {
        let mut v = parse_term(chars, i)?;
        loop {
            skip_ws(chars, i);
            match chars.get(*i) {
                Some('+') => { *i += 1; v += parse_term(chars, i)?; }
                Some('-') => { *i += 1; v -= parse_term(chars, i)?; }
                _ => return Some(v),
            }
        }
    }
    fn parse_term(chars: &[char], i: &mut usize) -> Option<f64> {
        let mut v = parse_factor(chars, i)?;
        loop {
            skip_ws(chars, i);
            match chars.get(*i) {
                Some('*') => { *i += 1; v *= parse_factor(chars, i)?; }
                Some('/') => {
                    *i += 1;
                    let d = parse_factor(chars, i)?;
                    if d == 0.0 { return None; }
                    v /= d;
                }
                _ => return Some(v),
            }
        }
    }
    fn parse_factor(chars: &[char], i: &mut usize) -> Option<f64> {
        skip_ws(chars, i);
        match chars.get(*i) {
            Some('(') => {
                *i += 1;
                let v = parse_expr(chars, i)?;
                skip_ws(chars, i);
                if chars.get(*i) == Some(&')') { *i += 1; Some(v) } else { None }
            }
            Some('-') => { *i += 1; Some(-parse_factor(chars, i)?) }
            Some(c) if c.is_ascii_digit() || *c == '.' => {
                let start = *i;
                while *i < chars.len()
                    && (chars[*i].is_ascii_digit() || chars[*i] == '.') { *i += 1; }
                chars[start..*i].iter().collect::<String>().parse().ok()
            }
            _ => None,
        }
    }
    fn skip_ws(chars: &[char], i: &mut usize) {
        while *i < chars.len() && chars[*i] == ' ' { *i += 1; }
    }
    let v = parse_expr(&chars, &mut i)?;
    skip_ws(&chars, &mut i);
    if i == chars.len() { Some(v) } else { None }
}

/// {{{引数|既定値}}} の置換（ユーザー定義テンプレート展開）。
fn expand_template_params(body: &str, args: &TArgs) -> String {
    let mut out = String::new();
    let mut rest = body;
    // <noinclude>…</noinclude> 除去、<includeonly> は中身だけ
    let cleaned = strip_noinclude(rest);
    rest = &cleaned;
    let mut rest = rest.to_string();
    loop {
        let Some(start) = rest.find("{{{") else { out.push_str(&rest); break };
        let Some(end_rel) = rest[start + 3..].find("}}}") else {
            out.push_str(&rest);
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &rest[start + 3..start + 3 + end_rel];
        let (key, default) = match inner.split_once('|') {
            Some((k, d)) => (k.trim(), d),
            None => (inner.trim(), ""),
        };
        let value = if let Ok(n) = key.parse::<usize>() {
            args.pos(n - 1).map(|s| s.to_string())
        } else {
            args.get(&[key]).map(|s| s.to_string())
        };
        out.push_str(value.as_deref().unwrap_or(default));
        rest = rest[start + 3 + end_rel + 3..].to_string();
    }
    out
}

fn strip_noinclude(body: &str) -> String {
    // <onlyinclude>…</onlyinclude> がある場合はその中身だけを展開する（本家仕様）。
    // テンプレートページの説明文が記事本文へ混入しないための要。
    if let Some(start) = ssr_find_ci(body, "<onlyinclude>") {
        if let Some(end) = ssr_find_ci(&body[start..], "</onlyinclude>") {
            let inner = &body[start + "<onlyinclude>".len()..start + end];
            return strip_noinclude(inner);
        }
    }
    let mut out = body.to_string();
    loop {
        let Some(start) = ssr_find_ci(&out, "<noinclude>") else { break };
        let Some(end) = ssr_find_ci(&out[start..], "</noinclude>") else { break };
        out.replace_range(start..start + end + "</noinclude>".len(), "");
    }
    out = out.replace("<includeonly>", "").replace("</includeonly>", "");
    out
}

/// 告知箱（ambox）。左色バー＋アイコン＋本文。
fn ambox_html(ctx: &RenderCtx, tone: &str, text: &str) -> String {
    ambox_html_icon(ctx, tone, "", text)
}
fn ambox_html_icon(ctx: &RenderCtx, tone: &str, icon_kind: &str, text: &str) -> String {
    let icon = match icon_kind {
        "clock" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"M12 6v6l4 2\"/></svg>",
        "shield" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z\"/></svg>",
        "book" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20\"/></svg>",
        "laugh" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"M18.5 15a7 7 0 0 1-13 0\"/><path d=\"M8 9h.01\"/><path d=\"M16 9h.01\"/></svg>",
        "talk" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M7.9 20A9 9 0 1 0 4 16.1L2 22Z\"/></svg>",
        "x" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"m15 9-6 6\"/><path d=\"m9 9 6 6\"/></svg>",
        "pencil" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M12 20h9\"/><path d=\"M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z\"/></svg>",
        "list" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01\"/></svg>",
        "image" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\"/><circle cx=\"9\" cy=\"9\" r=\"2\"/><path d=\"m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21\"/></svg>",
        "category" => "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M12 2H2v10l9.29 9.29a1 1 0 0 0 1.42 0l8.58-8.58a1 1 0 0 0 0-1.42Z\"/><circle cx=\"7\" cy=\"7\" r=\".5\"/></svg>",
        _ => match tone {
        "warn" | "content" | "delete" => {
            // Lucide triangle-alert 相当
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z\"/><path d=\"M12 9v4\"/><path d=\"M12 17h.01\"/></svg>"
        }
        "stub" => {
            // Lucide pencil-line 相当
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M12 20h9\"/><path d=\"M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z\"/></svg>"
        }
        _ => {
            // Lucide info 相当
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"M12 16v-4\"/><path d=\"M12 8h.01\"/></svg>"
        }
        },
    };
    format!(
        "<div class=\"ambox ambox-{tone}\" role=\"note\"><span class=\"ambox-icon\">{icon}</span><p>{}</p></div>",
        render_inline(ctx, text))
}

/// 参考文献リスト（{{reflist}} / 末尾自動追加 共通）。
fn references_html(ctx: &RenderCtx) -> String {
    if ctx.refs.is_empty() { return String::new(); }
    let mut s = String::from("<ol class=\"references\">");
    for (i, r) in ctx.refs.iter().enumerate() {
        let text = if r.trim().is_empty() {
            "（出典の詳細は未定義）".to_string()
        } else {
            render_inline(ctx, r.trim())
        };
        s.push_str(&format!(
            "<li id=\"cite_note-{n}\"><span class=\"reference-number\">[{n}]</span> {text}</li>",
            n = i + 1));
    }
    s.push_str("</ol>");
    s
}

/// CSS色として安全な値だけ通す（#rgb/#rrggbb/rgb()/既知の色名）。
/// 社色・路線色・familycolor等の記事側指定をそのまま style へ入れないため。
fn valid_css_color(s: &str) -> Option<String> {
    let v = s.trim().trim_end_matches(';').trim();
    if let Some(hex) = v.strip_prefix('#') {
        if [3, 4, 6, 8].contains(&hex.len())
            && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("#{hex}"));
        }
        return None;
    }
    if v.starts_with("rgb(") && v.ends_with(')')
        && v[4..v.len() - 1].chars().all(|c| c.is_ascii_digit() || ",. %".contains(c)) {
        return Some(v.to_string());
    }
    const NAMED: &[&str] = &["black", "white", "red", "green", "blue", "yellow",
        "orange", "pink", "purple", "brown", "gray", "grey", "silver", "gold",
        "lightgreen", "lightblue", "lightgrey", "lightgray", "darkgreen",
        "darkblue", "navy", "teal", "maroon", "olive", "lime", "aqua",
        "fuchsia", "coral", "salmon", "khaki", "beige", "ivory", "lavender",
        "turquoise", "crimson", "indigo", "violet", "magenta", "cyan",
        "transparent"];
    let lower = v.to_lowercase();
    if NAMED.contains(&lower.as_str()) { Some(lower) } else { None }
}

/// [[動物界]] / '''Animalia''' 等から色判定用の素テキストを取り出す。
fn plain_field_text(s: &str) -> String {
    let mut t = s.trim().to_string();
    // [[対象|ラベル]] → ラベル、[[対象]] → 対象（入れ子は単純に繰り返す）
    for _ in 0..4 {
        let Some(start) = t.find("[[") else { break };
        let Some(end_rel) = t[start..].find("]]") else { break };
        let inner = &t[start + 2..start + end_rel];
        let label = inner.rsplit('|').next().unwrap_or(inner).trim().to_string();
        t = format!("{}{}{}", &t[..start], label, &t[start + end_rel + 2..]);
    }
    t.replace("'''", "").replace("''", "").trim().to_string()
}

/// 生物分類表の界別色（本家 Taxobox colour 実測値）。
/// 界・ドメイン・color_as の値（和名/学名）から決める。
fn taxobox_color(name: &str, args: &TArgs) -> Option<&'static str> {
    let probe = ["color_as", "界", "regnum", "kingdom", "ドメイン", "domain",
                 "上界", "superregnum", "門", "phylum"]
        .iter().filter_map(|k| args.get(&[k]))
        .map(plain_field_text).collect::<Vec<_>>().join(" ");
    let p = probe.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| p.contains(&k.to_lowercase()));
    // 具体的な界を先に（真核生物ドメイン＋動物界なら動物界色）
    if has(&["動物界", "animalia", "後生動物"]) { return Some("rgb(235,235,210)"); }
    if has(&["植物界", "plantae", "archaeplastida", "緑色植物", "viridiplantae"]) {
        return Some("rgb(180,250,180)");
    }
    if has(&["菌界", "fungi"]) { return Some("rgb(145,250,250)"); }
    if has(&["クロミスタ", "chromista", "sar", "ストラメノパイル", "stramenopile"]) {
        return Some("rgb(200,250,80)");
    }
    if has(&["細菌", "bacteria", "真正細菌"]) { return Some("rgb(220,235,245)"); }
    if has(&["古細菌", "archaea"]) { return Some("rgb(195,245,250)"); }
    if has(&["ウイルス", "virus", "viruses"]) { return Some("rgb(250,250,190)"); }
    if has(&["incertae sedis", "所属不明", "分類不明"]) {
        return Some("rgb(250,240,230)");
    }
    if has(&["原生生物", "protista", "真核生物", "eukaryota", "eucarya"]) {
        return Some("rgb(245,215,255)");
    }
    match name {
        "Infobox動物" => Some("rgb(235,235,210)"),
        "Infobox植物" => Some("rgb(180,250,180)"),
        _ => None,
    }
}

/// 言語Infoboxの語族色（本家 Infobox language/family-color 実測値）。
/// familycolor の英語名・日本語語族名の両方を受ける。
fn language_family_color(args: &TArgs) -> Option<&'static str> {
    let probe = ["familycolor", "語族", "family", "fam1", "言語系統"]
        .iter().filter_map(|k| args.get(&[k]))
        .map(plain_field_text).collect::<Vec<_>>().join(" ");
    let p = probe.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| p.contains(&k.to_lowercase()));
    // 長い名前・具体名を先に判定（ニジェール・コンゴ等）
    if has(&["indo-european", "インド・ヨーロッパ", "インド＝ヨーロッパ", "印欧"]) {
        return Some("#c9ffd9");
    }
    if has(&["sino-tibetan", "シナ・チベット", "シナ＝チベット", "漢蔵"]) {
        return Some("#fa8072"); // salmon
    }
    if has(&["afro-asiatic", "アフロ・アジア", "アフロ＝アジア"]) { return Some("#faecc8"); }
    if has(&["niger-congo", "ニジェール・コンゴ", "ニジェール＝コンゴ"]) {
        return Some("#ffddaa");
    }
    if has(&["nilo-saharan", "ナイル・サハラ", "ナイル＝サハラ"]) { return Some("#ffd700"); }
    if has(&["khoisan", "コイサン"]) { return Some("#daa520"); }
    if has(&["caucasian", "コーカサス"]) { return Some("#90ee90"); }
    if has(&["uralic", "ウラル"]) { return Some("#a8fe74"); }
    if has(&["dravidian", "ドラヴィダ"]) { return Some("#00fa9a"); }
    if has(&["altaic", "アルタイ"]) { return Some("#9acd32"); }
    if has(&["paleo-siberian", "paleosiberian", "古シベリア"]) { return Some("#8fbc8f"); }
    if has(&["hmong-mien", "ミャオ・ヤオ", "モン・ミエン"]) { return Some("#f2ceee"); }
    if has(&["kra-dai", "タイ・カダイ", "クラ・ダイ"]) { return Some("#e6e6fa"); }
    if has(&["austroasiatic", "オーストロアジア"]) { return Some("#f08080"); }
    if has(&["austronesian", "オーストロネシア"]) { return Some("#ffc0cb"); }
    if has(&["papuan", "パプア"]) { return Some("#fd79da"); }
    if has(&["australian", "オーストラリア諸語", "オーストラリア原住民"]) {
        return Some("#eba9ee");
    }
    if has(&["andamanese", "アンダマン"]) { return Some("#c99fee"); }
    if has(&["eskaleut", "エスキモー・アレウト", "エスキモー＝アレウト"]) {
        return Some("#e0ffff");
    }
    if has(&["algic", "アルゴンキン", "アルジック"]) { return Some("#87cefa"); }
    if has(&["uto-aztecan", "ユト・アステカ", "ユト＝アステカ"]) { return Some("#80bfff"); }
    if has(&["na-dene", "ナ・デネ", "デネ・イェニセイ"]) { return Some("#99ddff"); }
    if has(&["salishan", "セイリッシュ"]) { return Some("#afced1"); }
    if has(&["arawakan", "アラワク"]) { return Some("#98b1c7"); }
    if has(&["cariban", "カリブ"]) { return Some("#1d8c97"); }
    if has(&["mayan", "マヤ"]) { return Some("#4865bd"); }
    if has(&["oto-manguean", "オト・マンゲ"]) { return Some("#3686cc"); }
    if has(&["quechuan", "ケチュア"]) { return Some("#c0e5e0"); }
    if has(&["tupian", "トゥピ"]) { return Some("#638ba8"); }
    if has(&["creole", "pidgin", "クレオール", "ピジン", "混合言語"]) {
        return Some("#d2b48c");
    }
    if has(&["isolate", "孤立した言語", "孤立言語"]) { return Some("#dddddd"); }
    if has(&["sign", "手話"]) { return Some("#c0c0c0"); }
    if has(&["conlang", "constructed", "人工言語"]) { return Some("#114057"); }
    if has(&["unclassified", "未分類"]) { return Some("#ffffff"); }
    if has(&["american", "アメリカ先住民"]) { return Some("#c0dde6"); }
    None
}

/// 色の明るさから読める文字色（黒/白）を選ぶ。社色帯で文字色未指定のとき用。
fn readable_text_color(bg: &str) -> &'static str {
    let rgb: Option<(f64, f64, f64)> = if let Some(hex) = bg.strip_prefix('#') {
        let expand = |s: &str| u8::from_str_radix(s, 16)
            .map(|v| v as f64).unwrap_or(255.0);
        match hex.len() {
            3 => Some((expand(&hex[0..1].repeat(2)),
                       expand(&hex[1..2].repeat(2)),
                       expand(&hex[2..3].repeat(2)))),
            6 => Some((expand(&hex[0..2]), expand(&hex[2..4]), expand(&hex[4..6]))),
            _ => None,
        }
    } else if bg.starts_with("rgb(") {
        let nums: Vec<f64> = bg[4..bg.len() - 1].split(',')
            .filter_map(|v| v.trim().parse().ok()).collect();
        if nums.len() >= 3 { Some((nums[0], nums[1], nums[2])) } else { None }
    } else { None };
    match rgb {
        Some((r, g, b)) if 0.299 * r + 0.587 * g + 0.114 * b < 140.0 => "#fff",
        _ => "#202122",
    }
}

/// Infobox見出し色の決定。(背景色, 実色帯か, 文字色)
/// 実色帯（駅の社色・路線色、fontcolor指定時）はダークでも本家色のまま、
/// 淡色（界別・語族・型別）はCSS側でダーク時に暗く混ぜ直す。
fn infobox_title_color(name: &str, args: &TArgs)
    -> Option<(String, bool, Option<String>)> {
    // 駅: 社色がタイトル帯（本家 Template:駅情報）。無ければ路線色。
    if name == "Infobox駅" || name == "Infobox路線" {
        if let Some(c) = args.get(&["社色", "路線色", "color", "colour"])
            .and_then(valid_css_color) {
            let text = args.get(&["文字色", "fontcolor", "text_color"])
                .and_then(valid_css_color)
                .unwrap_or_else(|| readable_text_color(&c).to_string());
            return Some((c, true, Some(text)));
        }
    }
    if ["Infobox生物", "Infobox動物", "Infobox植物"].contains(&name) {
        if let Some(c) = taxobox_color(name, args) {
            return Some((c.to_string(), false, None));
        }
    }
    if name == "Infobox言語" {
        if let Some(c) = language_family_color(args) {
            // fontcolor指定・人工言語（濃紺地に白文字）は実色帯として扱う
            if let Some(fc) = args.get(&["fontcolor", "文字色"]).and_then(valid_css_color) {
                return Some((c.to_string(), true, Some(fc)));
            }
            if c == "#114057" {
                return Some((c.to_string(), true, Some("#fff".to_string())));
            }
            return Some((c.to_string(), false, None));
        }
        // familycolor未認識は本家どおり灰色
        if args.get(&["familycolor"]).is_some() {
            return Some(("#dddddd".to_string(), false, None));
        }
    }
    // 明示 color 指定（汎用Infoboxの color 引数等）
    if let Some(c) = args.get(&["color", "colour", "背景色"]).and_then(valid_css_color) {
        return Some((c, false, None));
    }
    INFOBOX_COLORS.iter().find(|(k, _)| *k == name)
        .map(|(_, c)| (c.to_string(), false, None))
}

/// 画像フィールド値の解析。plain名 / File:名 / [[ファイル:名|85px|説明]] 形式。
fn parse_image_field(value: &str) -> (String, Option<u32>, String) {
    let v = value.trim();
    if v.starts_with("[[") && v.ends_with("]]") {
        let parts = ssr_split_template_parts(&v[2..v.len() - 2]);
        let target = parts.first().map(|s| s.trim()).unwrap_or("");
        let filename = target
            .trim_start_matches("ファイル:").trim_start_matches("File:")
            .trim_start_matches("file:").trim_start_matches("画像:")
            .trim().to_string();
        let mut width = None;
        let mut alt = String::new();
        for o in &parts[1..] {
            let o = o.trim();
            if let Some(px) = o.to_lowercase().strip_suffix("px") {
                width = px.trim().parse::<u32>().ok().map(|n| n.clamp(40, 400));
            } else if let Some(a) = o.strip_prefix("alt=") {
                alt = a.trim().to_string();
            } else if !o.is_empty() && !["thumb", "frameless", "border",
                                           "right", "left", "center", "none"]
                .contains(&o.to_lowercase().as_str()) {
                alt = o.to_string();
            }
        }
        return (filename, width, alt);
    }
    let filename = v.trim_start_matches("ファイル:").trim_start_matches("File:")
        .trim_start_matches("file:").trim().to_string();
    (filename, None, String::new())
}

/// Infobox画像1枚分のHTML（ファイル実在時はimg、無ければ赤リンク）。
fn infobox_image_inner(ctx: &RenderCtx, value: &str, caption: &str,
                       default_width: Option<u32>) -> String {
    let (filename, width, alt) = parse_image_field(value);
    if filename.is_empty() {
        return render_inline(ctx, value);
    }
    match ctx.file(&filename) {
        Some(f) => {
            let w = width.or(default_width);
            let width_attr = w.map(|n| format!(" width=\"{n}\"")).unwrap_or_default();
            let alt_text = if !caption.is_empty() { caption }
                else if !alt.is_empty() { &alt } else { &f.caption };
            format!(
                "<a href=\"/wiki/{}\"><img src=\"{}\" alt=\"{}\"{} loading=\"lazy\" decoding=\"async\" /></a>",
                encode_uri_component(&format!("ファイル:{}", filename.replace(' ', "_"))),
                esc_html(&f.url), esc_html(alt_text), width_attr)
        }
        None => render_inline(ctx, &format!("[[ファイル:{filename}]]")),
    }
}

/// Infobox描画（ラベル変換・順序・軍事紛争2列対比・画像）。
fn infobox_html(ctx: &RenderCtx, name: &str, args: &TArgs) -> String {
    // animanga Footer は箱を閉じるだけのモジュール（単体では何も出さない）
    if name == "Infobox animanga/Footer" { return String::new(); }
    let heading = args.get(&["conflict", "title", "名前", "名称", "題名", "name",
            "日本語国名", "略名", "氏名", "都道府県名", "島名", "番組名", "作品名",
            "空港名", "駅名", "路線名", "大学名", "校名", "社名", "党名", "人名", "城名"])
        .map(|s| s.to_string())
        .unwrap_or_else(|| ctx.title.clone());
    let child = matches!(args.get(&["child"]), Some("yes" | "true" | "1"));
    let military = ["Infobox戦争", "Infobox戦闘", "Infobox軍事紛争"].contains(&name);
    // Chembox子・animangaモジュールは帯見出し付きの子箱として出す
    let module_header = module_header_text(ctx, name, args);
    // 本家は combatant3 等があると3列対比になる
    let cols = if military && ["combatant3", "commander3", "strength3", "units3", "casualties3"]
        .iter().any(|k| args.get(&[k]).is_some()) { 3 } else { 2 };
    let mut s = String::new();
    if child {
        s.push_str("<table class=\"infobox infobox-child\"><tbody>");
    } else {
        s.push_str(if military {
            "<table class=\"infobox infobox-military\"><tbody>"
        } else if module_header.is_some() {
            "<table class=\"infobox infobox-module\"><tbody>"
        } else {
            "<table class=\"infobox\"><tbody>"
        });
        // 路線Infoboxは上下に路線色帯（本家 Infobox 鉄道路線）
        if name == "Infobox路線" {
            if let Some(c) = args.get(&["路線色", "color", "colour"])
                .and_then(valid_css_color) {
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-colorband\" style=\"background:{c}\"></td></tr>"));
            }
        }
        if let Some(header) = &module_header {
            // モジュール帯（Chembox節名・Manga/Anime等）。animanga Header は記事名見出し
            let cls = if name.starts_with("Chembox ") {
                "infobox-header infobox-header-chembox"
            } else {
                "infobox-header infobox-header-module"
            };
            s.push_str(&format!(
                "<tr><th colspan=\"{cols}\" class=\"{cls}\">{}</th></tr>",
                render_inline(ctx, header)));
        } else {
            // 種別色はCSS変数で渡す。インライン背景色のままだとダークモードで
            // 明るい文字色と淡色背景が同化して見出しが読めなくなるため、
            // theme.css側でダーク時に色を暗く混ぜ直す。実色帯（社色等）は
            // 文字色と対で本家色のまま出す。
            let (cls, style) = match infobox_title_color(name, args) {
                Some((c, true, text)) => (
                    "infobox-title infobox-title-band",
                    format!(" style=\"background:{c};color:{}\"",
                        text.unwrap_or_else(|| "#202122".to_string()))),
                Some((c, false, _)) => (
                    "infobox-title infobox-title-tinted",
                    format!(" style=\"--infobox-tint:{c}\"")),
                None => ("infobox-title", String::new()),
            };
            s.push_str(&format!(
                "<tr><th colspan=\"{cols}\" class=\"{cls}\"{style}>{}</th></tr>",
                render_inline(ctx, &heading)));
        }
        // 駅: 社色帯（見出し）と別に路線色がある場合は見出し直下に路線色帯
        if name == "Infobox駅" {
            let company = args.get(&["社色"]).and_then(valid_css_color);
            for key in ["路線色", "路線色2"] {
                if let Some(c) = args.get(&[key]).and_then(valid_css_color) {
                    if Some(&c) != company.as_ref() {
                        s.push_str(&format!(
                            "<tr><td colspan=\"{cols}\" class=\"infobox-colorband\" style=\"background:{c}\"></td></tr>"));
                    }
                }
            }
        }
        // 本家: partof は見出し直下に灰色・中央寄せの全幅行（例「三十年戦争中」）
        if military {
            if let Some(partof) = args.get(&["partof", "戦争"]) {
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>",
                    render_inline(ctx, partof)));
            }
        }
    }
    if !child {
        // 本家汎用Infobox: above は見出し直下の全幅セル、subheaderN は画像前
        if let Some(above) = args.get(&["above"]) {
            s.push_str(&format!("<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>", render_inline(ctx, above)));
        }
        for n in 1..=10 {
            if let Some(sub) = args.get(&[&format!("subheader{n}")]) {
                s.push_str(&format!("<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>", render_inline(ctx, sub)));
            }
        }
        // 副見出し（原語表記・原題・英文名・ふりがな等）は見出し直下
        if let Some(sub) = args.get(&["原語表記", "orig_title", "原題", "英文名", "english_name", "ふりがな", "よみがな", "ja_kanji"]) {
            if sub.trim() != heading.trim() {
                s.push_str(&format!("<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>", render_inline(ctx, sub)));
            }
        }
    }
    // 国旗＋国章（都道府県旗＋章）は横並び（本家 基礎情報 国: 国旗125px・国章85px）
    let flag = args.get(&["国旗画像", "image_flag", "国旗", "都道府県旗"]);
    let coat = args.get(&["国章画像", "image_coat", "国章", "都道府県章"]);
    if flag.is_some() || coat.is_some() {
        let prefecture = name == "Infobox都道府県";
        let (flag_label, coat_label) = if prefecture {
            ("都道府県旗", "都道府県章")
        } else if ctx.lang == "ja" {
            ("国旗", "国章")
        } else {
            ("Flag", "Coat of arms")
        };
        let flag_width = args.get(&["国旗幅", "flag_width"])
            .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                .collect::<String>().parse::<u32>().ok())
            .map(|n| n.clamp(40, 250)).unwrap_or(125);
        let coat_width = args.get(&["国章幅", "coat_width"])
            .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                .collect::<String>().parse::<u32>().ok())
            .map(|n| n.clamp(40, 250)).unwrap_or(85);
        let cell = |value: Option<&str>, link: Option<&str>, label: &str, width: u32| -> String {
            match value {
                Some(v) => {
                    let caption = link.map(|l| render_inline(ctx, l))
                        .unwrap_or_else(|| esc_html(label));
                    format!(
                        "<div class=\"infobox-emblem\">{}\
                         <div class=\"infobox-caption\">{caption}</div></div>",
                        infobox_image_inner(ctx, v, label, Some(width)))
                }
                None => String::new(),
            }
        };
        s.push_str(&format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-image infobox-emblems\">{}{}</td></tr>",
            cell(flag, args.get(&["国旗リンク", "flag_link"]), flag_label, flag_width),
            cell(coat, args.get(&["国章リンク", "coat_link"]), coat_label, coat_width)));
        // 国家の象徴・その他の象徴（御璽・政府紋章等）も横並びで続ける
        let symbol = args.get(&["国家の象徴", "象徴"]);
        let other_symbol = args.get(&["その他の象徴"]);
        if symbol.is_some() || other_symbol.is_some() {
            let sym_cell = |value: Option<&str>, caption: Option<&str>| -> String {
                match value {
                    Some(v) => format!(
                        "<div class=\"infobox-emblem\">{}{}</div>",
                        render_inline(ctx, v),
                        caption.map(|c| format!(
                            "<div class=\"infobox-caption\">{}</div>",
                            render_inline(ctx, c))).unwrap_or_default()),
                    None => String::new(),
                }
            };
            s.push_str(&format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-image infobox-emblems\">{}{}</td></tr>",
                sym_cell(symbol, args.get(&["国家の象徴説明", "象徴説明"])),
                sym_cell(other_symbol, args.get(&["その他の象徴説明"]))));
        }
    }
    // 画像（image/画像、image2/画像2、Chembox ImageFile、ロゴ）
    for (img_keys, cap_keys) in [
        (&["image", "画像", "ImageFile", "image_file", "symbol", "位置画像"][..],
         &["caption", "説明", "画像説明", "画像キャプション", "キャプション", "説明文", "画像解説", "ImageCaption"][..]),
        (&["image2", "画像2", "ImageFile2", "logo", "ロゴ"][..],
         &["caption2", "説明2", "画像説明2", "ロゴ説明", "ImageCaption2"][..]),
    ] {
        if let Some(value) = args.get(img_keys) {
            // 国旗・国章として既に出した画像は二重に出さない
            if Some(value) == flag || Some(value) == coat { continue; }
            let caption = args.get(cap_keys).unwrap_or("");
            let size = args.get(&["imagesize", "image_size", "画像サイズ", "ImageSize", "pxl"])
                .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                    .collect::<String>().parse::<u32>().ok())
                .map(|n| n.clamp(40, 400));
            let (filename, _, _) = parse_image_field(value);
            if ctx.file(&filename).is_some() || !filename.is_empty() {
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-image\">{}</td></tr>",
                    infobox_image_inner(ctx, value, caption, size)));
                // 見出しと同一の説明は重複表示になるため出さない
                // （例: 見出し「マリー・キュリー」＋説明「マリー・キュリー」）
                if !caption.is_empty() && caption.trim() != heading.trim() {
                    // 説明は画像セル内ではなく直下行（従来表示と同等）
                    let insert_at = s.len() - "</td></tr>".len();
                    s.insert_str(insert_at, &format!(
                        "<div class=\"infobox-caption\">{}</div>",
                        render_inline(ctx, caption)));
                }
            } else if !caption.is_empty() {
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-caption\">{}</td></tr>",
                    render_inline(ctx, caption)));
            }
        }
    }
    // 戦争Infoboxの地図（map_type/coordinates/image_map。本家は画像の直下）
    if military {
        s.push_str(&military_map_html(ctx, args, &heading, cols));
    }
    let rows = infobox_rows(ctx, name, args);
    if military {
        s.push_str(&military_rows_html(ctx, &rows));
    } else {
        for row in &rows {
            match row {
                InfoboxRow::Header(text) => {
                    s.push_str(&format!(
                        "<tr><th colspan=\"2\" class=\"infobox-header\">{}</th></tr>",
                        render_inline(ctx, text)));
                }
                InfoboxRow::Pair(label, value) => {
                    s.push_str(&format!(
                        "<tr><th scope=\"row\">{}</th><td>{}</td></tr>",
                        esc_html(label), render_inline(ctx, value)));
                }
                InfoboxRow::Full(text) => {
                    s.push_str(&format!(
                        "<tr><td colspan=\"2\">{}</td></tr>", render_inline(ctx, text)));
                }
            }
        }
    }
    if let Some(below) = args.get(&["below", "下部", "footnote", "脚注"]) {
        s.push_str(&format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-below\">{}</td></tr>",
            render_inline(ctx, below)));
    }
    // 路線Infoboxの下帯（路線色2があればそちら）
    if name == "Infobox路線" && !child {
        if let Some(c) = args.get(&["路線色2", "路線色", "color2", "color"])
            .and_then(valid_css_color) {
            s.push_str(&format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-colorband\" style=\"background:{c}\"></td></tr>"));
        }
    }
    s.push_str("</tbody></table>");
    s
}

/// モジュール型Infobox（Chembox子・animanga）の帯見出し文。Noneなら通常見出し。
fn module_header_text(ctx: &RenderCtx, name: &str, args: &TArgs) -> Option<String> {
    if let Some(rest) = name.strip_prefix("Chembox ") {
        let ja = ctx.lang == "ja";
        let label = match rest {
            "Identifiers" => if ja { "識別情報" } else { "Identifiers" },
            "Properties" => if ja { "性質" } else { "Properties" },
            "Structure" => if ja { "構造" } else { "Structure" },
            "Thermochemistry" => if ja { "熱化学" } else { "Thermochemistry" },
            "Explosive" => if ja { "爆発性" } else { "Explosive data" },
            "Pharmacology" => if ja { "薬理学" } else { "Pharmacology" },
            "Hazards" => if ja { "危険性" } else { "Hazards" },
            "Related" => if ja { "関連物質" } else { "Related compounds" },
            "Supplement" => if ja { "補足データ" } else { "Supplementary data" },
            other => other,
        };
        return Some(label.to_string());
    }
    if let Some(module) = name.strip_prefix("Infobox animanga/") {
        let ja = ctx.lang == "ja";
        // Header/Header2 は記事名（name引数優先）を帯見出しにする
        if module == "Header" || module == "Header2" {
            return Some(args.get(&["name", "名前", "title"])
                .map(|s| s.to_string()).unwrap_or_else(|| ctx.title.clone()));
        }
        let kind = match module {
            "Manga" => if ja { "漫画" } else { "Manga" },
            "Anime" => if ja { "アニメ" } else { "Anime" },
            "OVA" => "OVA",
            "Film" => if ja { "映画" } else { "Film" },
            "Drama" => if ja { "ドラマ" } else { "Drama" },
            "Game" => if ja { "ゲーム" } else { "Game" },
            "Novel" => if ja { "小説" } else { "Novel" },
            _ => if ja { "その他" } else { "Other" },
        };
        // 本家: 「Manga: 作品名」形式（titleが記事名と違うときだけ作品名を付ける）
        return Some(match args.get(&["title", "題名"]) {
            Some(t) if t.trim() != ctx.title.trim() => format!("{kind}: {t}"),
            _ => kind.to_string(),
        });
    }
    None
}

/// coordinates引数・latitude/longitude・緯度/経度から緯度経度を取り出す。
fn infobox_lat_lon(args: &TArgs) -> Option<(f64, f64)> {
    if let (Some(lat), Some(lon)) = (
        args.get(&["latitude", "lat", "緯度"]).and_then(|v| v.trim().parse::<f64>().ok()),
        args.get(&["longitude", "lon", "long", "経度"]).and_then(|v| v.trim().parse::<f64>().ok())) {
        return Some((lat, lon));
    }
    let coords = args.get(&["coordinates", "座標"])?;
    // {{coord|35|41|N|139|41|E|display=inline,title}} 形式
    let t = coords.trim();
    if t.starts_with("{{") {
        if let Some(end) = ssr_template_end(t) {
            let parts = ssr_split_template_parts(&t[2..end - 2]);
            if parts.first().map(|s| canonical_template(s.trim()))
                .as_deref() == Some("coord") {
                let cargs = parse_targs(&parts[1.min(parts.len())..]);
                // coord_html と同じ規則で数値化（DMS・十進）
                let pos: Vec<&str> = cargs.positional.iter().map(|s| s.trim())
                    .filter(|s| !s.is_empty()).collect();
                let hemi = |v: &str| matches!(v.to_uppercase().as_str(),
                    "N" | "S" | "E" | "W");
                if pos.iter().any(|v| hemi(v)) {
                    let mut nums: Vec<f64> = Vec::new();
                    let mut signs: Vec<f64> = Vec::new();
                    for v in &pos {
                        if hemi(v) {
                            signs.push(match v.to_uppercase().as_str() {
                                "S" | "W" => -1.0, _ => 1.0 });
                        } else if let Ok(n) = v.parse::<f64>() {
                            nums.push(n);
                        } else { break; }
                    }
                    if signs.len() >= 2 && nums.len() >= 2 {
                        let half = nums.len() / 2;
                        let dms = |a: &[f64]| a.first().copied().unwrap_or(0.0)
                            + a.get(1).copied().unwrap_or(0.0) / 60.0
                            + a.get(2).copied().unwrap_or(0.0) / 3600.0;
                        return Some((dms(&nums[..half]) * signs[0],
                                     dms(&nums[half..]) * signs[1]));
                    }
                }
                if let (Some(lat), Some(lon)) = (
                    pos.first().and_then(|v| v.parse::<f64>().ok()),
                    pos.get(1).and_then(|v| v.parse::<f64>().ok())) {
                    return Some((lat, lon));
                }
                if let (Some(lat), Some(lon)) = (
                    cargs.get(&["lat"]).and_then(|v| v.parse::<f64>().ok()),
                    cargs.get(&["lon", "long"]).and_then(|v| v.parse::<f64>().ok())) {
                    return Some((lat, lon));
                }
            }
        }
        return None;
    }
    // 「35.68, 139.69」「35.68;139.69」形式
    let nums: Vec<f64> = t.split([',', ';', ' '])
        .filter_map(|v| v.trim().parse::<f64>().ok()).collect();
    if nums.len() >= 2 { Some((nums[0], nums[1])) } else { None }
}

/// 戦争Infoboxの地図行（map_type＋coordinatesでOSM位置図、image_mapは画像）。
/// 座標が無くmap_typeだけの場合は位置説明文を落とさずキャプション行にする。
fn military_map_html(ctx: &RenderCtx, args: &TArgs, heading: &str, cols: usize) -> String {
    if let Some(image_map) = args.get(&["image_map", "地図画像", "map_image"]) {
        let caption = args.get(&["map_caption", "地図説明"]).unwrap_or("");
        let mut s = format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-image infobox-map\">{}</td></tr>",
            infobox_image_inner(ctx, image_map, caption, Some(280)));
        if !caption.is_empty() {
            let insert_at = s.len() - "</td></tr>".len();
            s.insert_str(insert_at, &format!(
                "<div class=\"infobox-caption\">{}</div>", render_inline(ctx, caption)));
        }
        return s;
    }
    let map_type = args.get(&["map_type", "maptype"]);
    if map_type.is_none() && args.get(&["mapframe", "地図"]).is_none() {
        return String::new();
    }
    let caption_owned;
    let caption = match args.get(&["map_caption", "地図説明"]) {
        Some(c) => c,
        None => {
            caption_owned = match (ctx.lang.as_str(), map_type) {
                ("ja", Some(t)) => format!("{}における位置", plain_field_text(t)),
                (_, Some(t)) => format!("Location within {}", plain_field_text(t)),
                ("ja", None) => "位置図".to_string(),
                _ => "Location map".to_string(),
            };
            &caption_owned
        }
    };
    match infobox_lat_lon(args) {
        Some((lat, lon)) => {
            let width: u32 = args.get(&["map_size", "map_width"])
                .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                    .collect::<String>().parse::<u32>().ok())
                .map(|n| n.clamp(180, 300)).unwrap_or(280);
            let label = args.get(&["map_label"]).unwrap_or(heading);
            // map_type が国・地域名なら地域が見える倍率、無指定は戦場周辺
            let zoom = args.get(&["map_zoom", "zoom"])
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(if map_type.is_some() { 6 } else { 10 })
                .clamp(2, 18);
            format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-map\">{}</td></tr>",
                osm_map_html(lat, lon, zoom, width, width * 3 / 4, label,
                             caption, "none", ctx))
        }
        None => format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-caption infobox-map-caption\">{}</td></tr>",
            render_inline(ctx, caption)),
    }
}

enum InfoboxRow {
    Header(String),
    Pair(String, String),
    Full(String),
}

/// Infobox行の構築（除外キー・ラベル変換・順序・座標統合・汎用header/label/data）。
fn infobox_rows(ctx: &RenderCtx, name: &str, args: &TArgs) -> Vec<InfoboxRow> {
    const EXCLUDE: &[&str] = &[
        "title", "名前", "名称", "題名", "name", "image", "画像", "caption", "説明",
        "image2", "画像2", "caption2", "説明2", "below", "下部",
        "footnote", "脚注", "alt", "代替テキスト", "imagesize", "image_size", "画像サイズ",
        "child", "conflict", "flag", "国旗", "image_flag",
        "image_coat", "国章", "symbol", "logo", "ロゴ", "latd", "longd",
        "画像説明", "画像キャプション", "キャプション", "説明文", "画像解説",
        "画像説明2", "ロゴ説明", "above",
        "日本語国名", "略名", "氏名", "都道府県名", "島名", "番組名", "作品名",
        "空港名", "駅名", "路線名", "大学名", "校名", "社名", "党名", "人名", "城名",
        "原語表記", "orig_title", "原題", "英文名", "english_name", "ふりがな", "よみがな",
        // 国旗・国章・象徴（横並び行で表示済み）
        "国旗画像", "国旗幅", "国旗縁", "国旗リンク", "国章画像", "国章幅", "国章リンク",
        "都道府県旗", "都道府県章", "国家の象徴", "その他の象徴",
        "国家の象徴説明", "その他の象徴説明", "象徴説明",
        "flag_width", "coat_width", "flag_link", "coat_link",
        // 色指定（見出し帯・路線色帯で表示済み）
        "社色", "文字色", "路線色", "路線色2", "路線色3", "color", "colour",
        "color2", "fontcolor", "familycolor", "背景色", "pxl",
        // Chembox画像系
        "ImageFile", "ImageFile2", "ImageSize", "ImageCaption", "ImageCaption2",
        "image_file", "位置画像",
        // 戦争地図系（地図行・場所行で表示済み）
        "map_type", "maptype", "map_relief", "map_size", "map_width",
        "map_marksize", "map_mark", "map_caption", "map_label", "map_zoom",
        "mapframe", "image_map", "地図画像", "map_image", "地図説明",
        "latitude", "longitude",
        "ja_kanji", "ja_romaji",
    ];
    let order: &[&str] = INFOBOX_FIELD_ORDER.iter()
        .find(|(k, _)| *k == name).map(|(_, v)| *v).unwrap_or(&[]);
    let mut fields: Vec<(String, String, usize)> = Vec::new(); // (key, value, 出現順)
    for (i, (k, v)) in args.named.iter().enumerate() {
        if EXCLUDE.contains(&k.as_str()) || v.trim().is_empty() { continue; }
        if k.starts_with("subheader") { continue; }
        if (k.starts_with("header") || k.starts_with("見出し")
            || k.starts_with("label") || k.starts_with("data"))
            && k.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false) {
            continue; // 汎用形式は後で追加
        }
        if k.starts_with("Section") || k.starts_with("section") { continue; }
        if ["subbox", "module", "embed"].contains(&k.as_str()) { continue; }
        fields.push((k.clone(), v.clone(), i));
    }
    // 軍事紛争の旧形式分解
    let military = ["Infobox戦争", "Infobox戦闘", "Infobox軍事紛争"].contains(&name);
    if military {
        fields = decompose_military(fields);
    }
    // 緯度＋経度の統合（戦争は coordinates として場所行へ付けるため除く）
    if !military {
        let lat = fields.iter().position(|(k, _, _)| k == "緯度" || k == "latitude");
        let lon = fields.iter().position(|(k, _, _)| k == "経度" || k == "longitude");
        if let (Some(li), Some(lo)) = (lat, lon) {
            let lat_v = fields[li].1.clone();
            let lon_v = fields[lo].1.clone();
            fields[li].0 = "座標".to_string();
            fields[li].1 = format!("北緯{lat_v}度 東経{lon_v}度");
            fields.remove(lo);
        }
    }
    // 人物系: 本家は「生誕」1行（出生名＋生年月日＋生誕地）「死没」1行に統合
    if ["Infobox人物", "Infobox作家", "Infobox歌手", "Infobox俳優", "Infobox政治家"].contains(&name) {
        let take = |fields: &mut Vec<(String, String, usize)>, keys: &[&str]| -> Option<(String, usize)> {
            let pos = fields.iter().position(|(k, _, _)| keys.contains(&k.as_str()))?;
            let (_, v, i) = fields.remove(pos);
            Some((v, i))
        };
        let mut birth: Vec<String> = Vec::new();
        let mut birth_i = usize::MAX;
        for keys in [&["出生名", "birth_name", "本名"][..],
                     &["生年月日", "birth_date", "生誕"][..],
                     &["生誕地", "出生地", "birth_place", "出身地"][..]] {
            if let Some((v, i)) = take(&mut fields, keys) { birth.push(v); birth_i = birth_i.min(i); }
        }
        if !birth.is_empty() {
            fields.push(("生誕".to_string(), birth.join("<br>"), birth_i));
        }
        let mut death: Vec<String> = Vec::new();
        let mut death_i = usize::MAX;
        for keys in [&["没年月日", "death_date", "死去日", "死没"][..],
                     &["死没地", "没地", "death_place"][..],
                     &["死因", "death_cause"][..]] {
            if let Some((v, i)) = take(&mut fields, keys) { death.push(v); death_i = death_i.min(i); }
        }
        if !death.is_empty() {
            fields.push(("死没".to_string(), death.join("<br>"), death_i));
        }
    }
    // 国・都道府県等の構造化（政府の肩書/氏名、面積・人口の統計合成）
    if ["Infobox国", "Infobox歴史的国家", "Infobox都道府県", "Infobox市区町村"]
        .contains(&name) {
        fields = structure_country_fields(fields, &ctx.lang);
    }
    // 言語: fam1〜fam15 を系統の階段表示へ合成（本家 Infobox language）
    if name == "Infobox言語" {
        let mut fams: Vec<(usize, String, usize)> = Vec::new();
        fields.retain(|(k, v, i)| {
            if let Some(n) = k.strip_prefix("fam")
                .and_then(|n| n.parse::<usize>().ok()) {
                if (1..=15).contains(&n) {
                    fams.push((n, v.clone(), *i));
                    return false;
                }
            }
            true
        });
        if !fams.is_empty() {
            fams.sort_by_key(|(n, _, _)| *n);
            let first_i = fams.iter().map(|(_, _, i)| *i).min().unwrap_or(0);
            let staircase = fams.iter().enumerate()
                .map(|(depth, (_, v, _))| format!("{}{}", "　".repeat(depth), v.trim()))
                .collect::<Vec<_>>().join("<br>");
            // family（その他分類）も系統行へ続ける
            let mut value = staircase;
            if let Some(pos) = fields.iter().position(|(k, _, _)| k == "family") {
                let (_, fam, _) = fields.remove(pos);
                value.push_str("<br>");
                value.push_str(fam.trim());
            }
            fields.push(("言語系統".to_string(), value, first_i));
        }
    }
    // 順序表で安定ソート
    let rank = |k: &str| {
        // 肩書ラベル行は政体の直後、統計（年）行は統計:人口の位置に置く
        let probe = if k.starts_with("肩書ラベル:") { "政体" }
            else if k.starts_with("統計:人口") { "統計:人口" }
            else if k.starts_with("統計:面積") { "統計:面積" }
            else { k };
        let base = order.iter().position(|o| *o == probe).unwrap_or(usize::MAX);
        if k.starts_with("肩書ラベル:") && base != usize::MAX { base + 1 } else { base }
    };
    fields.sort_by_key(|(k, _, i)| (rank(k), *i));
    // 軍事紛争の正式フィールドはキー名のまま渡す。ここで日本語ラベルへ
    // 変換すると combatant1/2 が両方「衝突した勢力」になって区別できず、
    // military_rows_html の2列対比が効かず同じラベルの行が2つ並んでいた。
    const MILITARY_FIELD_KEYS: &[&str] = &[
        "partof", "date", "place", "casus", "result", "status", "territory", "notes",
        "coordinates", "座標",
        "coordinates", "座標",
        "combatant1", "combatant2", "combatant3",
        "commander1", "commander2", "commander3",
        "strength1", "strength2", "strength3",
        "units1", "units2", "units3",
        "casualties1", "casualties2", "casualties3",
    ];
    // Chembox平坦形式（Section無しでCASNo等を直接書く形）は節へ振り分ける
    let chembox_flat = name == "Infobox化学物質"
        && fields.iter().any(|(k, _, _)| chembox_section_of(k).is_some());
    let mut rows: Vec<InfoboxRow> = Vec::new();
    let mut current_section: Option<String> = None;
    for (k, v, _) in fields {
        // 国・都道府県: 政府／面積／人口（都道府県は都道府県庁）の帯見出しを挿入
        if ["Infobox国", "Infobox歴史的国家", "Infobox都道府県"].contains(&name) {
            if let Some(section) = country_section_of(name, &k, &ctx.title, &ctx.lang) {
                if current_section.as_deref() != Some(section.as_str()) {
                    // 同じ帯が離れて再登場しないよう、既出なら挿入しない
                    let already = rows.iter().any(|r| matches!(r,
                        InfoboxRow::Header(h) if *h == section));
                    if !already {
                        rows.push(InfoboxRow::Header(section.clone()));
                    }
                    current_section = Some(section);
                }
            }
        }
        if chembox_flat {
            if let Some(section) = chembox_section_of(&k) {
                let label = chembox_section_label(ctx, section);
                if current_section.as_deref() != Some(label.as_str()) {
                    let already = rows.iter().any(|r| matches!(r,
                        InfoboxRow::Header(h) if *h == label));
                    if !already {
                        rows.push(InfoboxRow::Header(label.clone()));
                    }
                    current_section = Some(label);
                }
            }
        }
        if military && MILITARY_FIELD_KEYS.contains(&k.as_str()) {
            rows.push(InfoboxRow::Pair(k, v));
            continue;
        }
        // 構造化済みフィールドはラベルがキー自体（統計・肩書名等）
        let label = if let Some(rest) = k.strip_prefix("統計:面積")
            .or_else(|| k.strip_prefix("統計:人口")) {
            if ctx.lang == "ja" { format!("統計{rest}") }
            else { format!("Total{}", rest.replace('（', " (").replace('）', ")").replace('年', "")) }
        } else if k == "言語系統" && ctx.lang != "ja" {
            "Language family".to_string()
        } else if k.contains("肩書ラベル:") {
            k.trim_start_matches("肩書ラベル:").to_string()
        } else {
            INFOBOX_LABELS.iter().find(|(key, _)| *key == k)
                .map(|(_, l)| l.to_string()).unwrap_or(k)
        };
        rows.push(InfoboxRow::Pair(label, v));
    }
    // 汎用 headerN / labelN+dataN（通常行の後）
    for n in 1..=50 {
        if let Some(h) = args.get(&[&format!("header{n}"), &format!("見出し{n}")]) {
            rows.push(InfoboxRow::Header(h.to_string()));
        }
        let label = args.get(&[&format!("label{n}")]);
        let data = args.get(&[&format!("data{n}")]);
        match (label, data) {
            (Some(l), Some(d)) => rows.push(InfoboxRow::Pair(l.to_string(), d.to_string())),
            (None, Some(d)) => rows.push(InfoboxRow::Full(d.to_string())),
            _ => {}
        }
    }
    // モジュール（Chembox SectionN、animanga module/embed/subbox）は
    // 帯見出し＋ラベル行へ展開する。未知テンプレートは従来どおり全幅行。
    for n in 1..=10 {
        if let Some(v) = args.get(&[&format!("Section{n}"), &format!("section{n}")]) {
            if !v.trim().is_empty() {
                rows.extend(module_rows(ctx, v));
            }
        }
    }
    for key in ["subbox", "module", "embed"] {
        if let Some(v) = args.get(&[key]) {
            if !v.trim().is_empty() {
                rows.extend(module_rows(ctx, v));
            }
        }
    }
    rows
}

/// 国・都道府県の帯見出し判定。フィールドキーから所属節を返す。
fn country_section_of(name: &str, key: &str, title: &str, lang: &str) -> Option<String> {
    const GOV: &[&str] = &["政体", "government_type", "政府", "元首", "首相", "大統領",
        "国王", "天皇", "指導者", "最高指導者", "国家元首"];
    const AREA: &[&str] = &["面積", "area_km2", "area_total_km2", "水面積率",
        "面積追記", "統計:面積"];
    const POP: &[&str] = &["人口", "総人口", "population_estimate", "population_total",
        "人口密度", "population_density_km2", "人口追記", "統計:人口"];
    if key.starts_with("肩書ラベル:") || GOV.contains(&key) {
        return Some(if name == "Infobox都道府県" {
            // 東京都庁・北海道庁・京都府庁・青森県庁
            if ["都", "道", "府", "県"].iter().any(|s| title.ends_with(s)) {
                format!("{title}庁")
            } else {
                "都道府県庁".to_string()
            }
        } else if lang == "ja" {
            "政府".to_string()
        } else {
            "Government".to_string()
        });
    }
    if name == "Infobox都道府県"
        && ["知事", "所在地", "県庁所在地", "郵便番号", "法人番号"].contains(&key) {
        return Some(if ["都", "道", "府", "県"].iter().any(|s| title.ends_with(s)) {
            format!("{title}庁")
        } else {
            "都道府県庁".to_string()
        });
    }
    if AREA.contains(&key) || key.starts_with("統計:面積") {
        return Some(if lang == "ja" { "面積" } else { "Area" }.to_string());
    }
    if POP.contains(&key) || key.starts_with("統計:人口") {
        return Some(if lang == "ja" { "人口" } else { "Population" }.to_string());
    }
    if key.starts_with("GDP") || key.starts_with("gdp") {
        return Some("GDP".to_string());
    }
    None
}

/// 国・都道府県フィールドの構造化:
/// 肩書＋氏名の対、面積値＋順位→統計、人口値＋統計年＋順位→統計（年）、
/// 人口密度値→人口密度、水面積率の%補完。平坦な面積/人口も統計行へ寄せる。
fn structure_country_fields(mut fields: Vec<(String, String, usize)>, lang: &str)
    -> Vec<(String, String, usize)> {
    let take = |fields: &mut Vec<(String, String, usize)>, keys: &[&str]|
        -> Option<(String, usize)> {
        let pos = fields.iter().position(|(k, _, _)| keys.contains(&k.as_str()))?;
        let (_, v, i) = fields.remove(pos);
        Some((v, i))
    };
    // 肩書＋氏名（元首等肩書/元首等氏名、首相等肩書/首相等氏名、議長等…）
    let title_keys: Vec<String> = fields.iter()
        .filter(|(k, _, _)| k.ends_with("肩書"))
        .map(|(k, _, _)| k.clone()).collect();
    for tk in title_keys {
        let name_key = format!("{}氏名", tk.trim_end_matches("肩書"));
        if let (Some((title, i)), Some((person, _))) = (
            take(&mut fields, &[&tk]), take(&mut fields, &[&name_key])) {
            fields.push((format!("肩書ラベル:{}", plain_field_text(&title)),
                         person, i));
        }
    }
    // leader_titleN + leader_nameN（英語版形式）
    for n in 1..=5 {
        let tk = format!("leader_title{n}");
        let nk = format!("leader_name{n}");
        if let (Some((title, i)), Some((person, _))) = (
            take(&mut fields, &[&tk]), take(&mut fields, &[&nk])) {
            fields.push((format!("肩書ラベル:{}", plain_field_text(&title)),
                         person, i));
        }
    }
    // 面積: 面積値＋面積順位 → 統計 | 値km²（順位位）
    if let Some((value, i)) = take(&mut fields,
        &["面積値", "area_value"]) {
        let rank = take(&mut fields, &["面積順位", "area_rank"]);
        let _ = take(&mut fields, &["面積大きさ", "area_magnitude"]);
        let mut text = value.trim().to_string();
        if !text.contains("km") && !text.contains("平方") {
            text.push_str("km²");
        }
        if let Some((r, _)) = rank {
            text.push_str(&format!("（{}位）", r.trim()));
        }
        fields.push(("統計:面積".to_string(), text, i));
    } else {
        // 平坦な面積も統計行へ（帯見出し「面積」＋「統計」行が本家形式）
        if let Some(pos) = fields.iter().position(|(k, _, _)| k == "面積") {
            fields[pos].0 = "統計:面積".to_string();
        }
        let _ = take(&mut fields, &["面積順位", "area_rank", "面積大きさ"]);
    }
    // 水面積率: 数値だけなら%を補う
    if let Some(pos) = fields.iter().position(|(k, _, _)| k == "水面積率") {
        let v = fields[pos].1.trim().to_string();
        if v.chars().all(|c| c.is_ascii_digit() || c == '.') && !v.is_empty() {
            fields[pos].1 = format!("{v}%");
        }
    }
    // 人口: 人口値＋人口統計年＋人口順位 → 統計（年年） | 値人（順位位）
    if let Some((value, i)) = take(&mut fields, &["人口値", "population_value"]) {
        let year = take(&mut fields, &["人口統計年", "population_estimate_year"]);
        let rank = take(&mut fields, &["人口順位", "population_estimate_rank"]);
        let _ = take(&mut fields, &["人口大きさ", "population_magnitude"]);
        let mut text = value.trim().to_string();
        if lang == "ja" && !text.ends_with('人') && !text.contains("人") {
            text.push('人');
        }
        if let Some((r, _)) = rank {
            text.push_str(&format!("（{}位）", r.trim()));
        }
        let label = match year {
            Some((y, _)) => format!("統計:人口（{}年）", y.trim().trim_end_matches('年')),
            None => "統計:人口".to_string(),
        };
        fields.push((label, text, i));
    } else {
        if let Some(pos) = fields.iter()
            .position(|(k, _, _)| k == "人口" || k == "総人口") {
            fields[pos].0 = "統計:人口".to_string();
        }
        let _ = take(&mut fields,
            &["人口順位", "人口大きさ", "人口統計年"]);
    }
    // 人口密度値 → 人口密度（単位補完）
    if let Some((value, i)) = take(&mut fields,
        &["人口密度値", "population_density_value"]) {
        let mut text = value.trim().to_string();
        if !text.contains("人/km") && !text.contains("/km") {
            text.push_str("人/km²");
        }
        fields.push(("人口密度".to_string(), text, i));
    }
    fields
}

/// Chembox平坦フィールドの所属節（識別情報/性質/構造/熱化学/危険性/関連）。
fn chembox_section_of(key: &str) -> Option<&'static str> {
    Some(match key {
        "CASNo" | "CAS登録番号" | "PubChem" | "ChemSpiderID" | "ChEBI" | "ChEMBL"
        | "DrugBank" | "KEGG" | "SMILES" | "InChI" | "InChIKey" | "UNII"
        | "EINECS" | "EC_number" | "Abbreviations" | "略称" => "Identifiers",
        "Formula" | "化学式" | "MolarMass" | "モル質量" | "Appearance" | "外観"
        | "Density" | "密度" | "MeltingPt" | "融点" | "BoilingPt" | "沸点"
        | "Solubility" | "溶解度" | "VaporPressure" | "蒸気圧" | "pKa"
        | "RefractiveIndex" | "屈折率" | "Viscosity" | "粘度" => "Properties",
        "CrystalStruct" | "結晶構造" | "SpaceGroup" | "空間群" | "PointGroup"
        | "点群" | "Coordination" | "配位" | "MolShape" | "分子形状"
        | "Dipole" | "双極子" => "Structure",
        "DeltaHf" | "DeltaHc" | "DeltaGf" | "Entropy" | "エントロピー"
        | "HeatCapacity" | "熱容量" => "Thermochemistry",
        "MainHazards" | "主な危険性" | "FlashPt" | "引火点" | "AutoignitionPt"
        | "発火点" | "LD50" | "LC50" | "NFPA-F" | "NFPA-H" | "NFPA-R" | "NFPA-S"
        | "GHSPictograms" | "HPhrases" | "PPhrases" | "危険性" => "Hazards",
        "OtherAnions" | "OtherCations" | "OtherCompounds" | "OtherFunction"
        | "関連物質" => "Related",
        _ => return None,
    })
}

fn chembox_section_label(ctx: &RenderCtx, section: &str) -> String {
    module_header_text(ctx, &format!("Chembox {section}"), &TArgs::default())
        .unwrap_or_else(|| section.to_string())
}

/// モジュール値（{{Chembox Identifiers|…}} / {{Infobox animanga/Manga|…}} 等）を
/// 帯見出し＋ラベル行へ展開。未知形式は全幅行として落とさない。
fn module_rows(ctx: &RenderCtx, value: &str) -> Vec<InfoboxRow> {
    let t = value.trim();
    if t.starts_with("{{") {
        if let Some(end) = ssr_template_end(t) {
            let inner = &t[2..end - 2];
            let parts = ssr_split_template_parts(inner);
            let raw_name = parts.first().map(|s| s.trim()).unwrap_or("");
            let name = canonical_template(raw_name);
            if name.starts_with("Chembox ") || name.starts_with("Infobox animanga/") {
                let args = parse_targs(&parts[1.min(parts.len())..]);
                let mut rows = Vec::new();
                if let Some(header) = module_header_text(ctx, &name, &args) {
                    rows.push(InfoboxRow::Header(header));
                }
                // モジュール内行は通常Infobox行構築を再利用（画像・色等は除外済み）
                rows.extend(infobox_rows(ctx, &name, &args));
                // 残り（モジュール後に続くテキスト）も落とさない
                let rest = t[end..].trim();
                if !rest.is_empty() {
                    rows.push(InfoboxRow::Full(rest.to_string()));
                }
                return rows;
            }
        }
    }
    vec![InfoboxRow::Full(value.to_string())]
}

/// 軍事紛争Infoboxの旧形式（交戦勢力「A 対 B」等）を正式フィールドへ分解。
fn decompose_military(mut fields: Vec<(String, String, usize)>)
    -> Vec<(String, String, usize)> {
    fn split_pair(v: &str) -> Option<(String, String)> {
        if let Some((a, b)) = v.split_once(" 対 ") {
            return Some((a.trim().to_string(), b.trim().to_string()));
        }
        if let Some((a, b)) = v.split_once("対") {
            if !a.trim().is_empty() && !b.trim().is_empty() {
                return Some((a.trim().to_string(), b.trim().to_string()));
            }
        }
        None
    }
    let mut out: Vec<(String, String, usize)> = Vec::new();
    let mut combatants: Option<(String, String)> = None;
    for (k, v, i) in fields.drain(..) {
        match k.as_str() {
            "交戦勢力" | "交戦国" | "衝突した勢力" => {
                let pair = split_pair(&v).or_else(|| {
                    // 括弧外の最後の「と」で分割
                    v.rfind('と').map(|pos| (
                        v[..pos].trim().to_string(),
                        v[pos + 'と'.len_utf8()..].trim().to_string()))
                });
                if let Some((a, b)) = pair {
                    combatants = Some((a.clone(), b.clone()));
                    out.push(("combatant1".into(), a, i));
                    out.push(("combatant2".into(), b, i));
                } else {
                    out.push((k, v, i));
                }
            }
            "指揮官" => {
                if let Some((a, b)) = split_pair(&v) {
                    out.push(("commander1".into(), a, i));
                    out.push(("commander2".into(), b, i));
                } else { out.push((k, v, i)); }
            }
            "戦力" | "兵力" | "損害" | "被害者数" => {
                let key = if k == "損害" || k == "被害者数" { "casualties" } else { "strength" };
                if let Some((a, b)) = split_pair(&v) {
                    out.push((format!("{key}1"), a, i));
                    out.push((format!("{key}2"), b, i));
                } else if v.contains("側") {
                    // 「X側…、Y側…」形式
                    let parts: Vec<&str> = v.split('、').collect();
                    if parts.len() == 2
                        && parts.iter().all(|p| p.contains("側")) {
                        let (mut a, mut b) = (parts[0].trim().to_string(),
                                              parts[1].trim().to_string());
                        // 列順が交戦勢力と逆なら入れ替え
                        if let Some((ca, cb)) = &combatants {
                            let a_head = a.split("側").next().unwrap_or("");
                            if !a_head.is_empty()
                                && cb.contains(a_head) && !ca.contains(a_head) {
                                std::mem::swap(&mut a, &mut b);
                            }
                        }
                        out.push((format!("{key}1"), a, i));
                        out.push((format!("{key}2"), b, i));
                    } else { out.push((k, v, i)); }
                } else { out.push((k, v, i)); }
            }
            "期間" | "時期" | "時" => out.push(("date".into(), v, i)),
            "場所" | "地域" => out.push(("place".into(), v, i)),
            "結果" => out.push(("result".into(), v, i)),
            "戦争" => out.push(("partof".into(), v, i)),
            _ => out.push((k, v, i)),
        }
    }
    out
}

/// 軍事紛争の対比描画。本家 ja Template:Infobox Military Conflict の形式:
/// partof は見出し直下の全幅行（infobox_html 側）、次に 時／場所／結果 の
/// ラベル行、続いて 衝突した勢力／指揮官／戦力／部隊／被害者数 の帯見出し＋
/// 2列（combatant3 等があれば3列）対比。英語版は en 本家のラベル。
fn military_rows_html(ctx: &RenderCtx, rows: &[InfoboxRow]) -> String {
    let get = |label: &str| -> Option<&str> {
        rows.iter().find_map(|r| match r {
            InfoboxRow::Pair(l, v) if l == label => Some(v.as_str()),
            _ => None,
        })
    };
    let ja = ctx.lang == "ja";
    let cols = if ["combatant3", "commander3", "strength3", "units3", "casualties3"]
        .iter().any(|k| get(k).is_some()) { 3 } else { 2 };
    let mut s = String::new();
    // ラベル行（本家 ja: 時・場所・結果。casus/status/territory はその後）
    let label_rows: &[(&str, &str, &str)] = &[
        ("date", "時", "Date"),
        ("place", "場所", "Location"),
        ("casus", "発端", "Casus belli"),
        ("result", "結果", "Result"),
        ("status", "状況", "Status"),
        ("territory", "領土の変化", "Territorial changes"),
    ];
    for (key, ja_label, en_label) in label_rows {
        // 旧形式の日本語キー（年月日・場所・結果・領土の変化）も拾う
        let legacy = match *key {
            "date" => Some("年月日"),
            "place" => Some("場所"),
            "result" => Some("結果"),
            "territory" => Some("領土の変化"),
            _ => None,
        };
        // 場所行には coordinates を続けて表示（本家: Location {{{place}}}{{{coordinates}}}）
        let place_value;
        let value = if *key == "place" {
            let coords = get("coordinates").or_else(|| get("座標"));
            match (get(key).or_else(|| legacy.and_then(get)), coords) {
                (Some(place), Some(coords)) => {
                    place_value = format!("{place} {coords}");
                    Some(place_value.as_str())
                }
                (Some(place), None) => Some(place),
                (None, Some(coords)) => Some(coords),
                (None, None) => None,
            }
        } else {
            get(key).or_else(|| legacy.and_then(get))
        };
        if let Some(v) = value {
            let label = if ja { ja_label } else { en_label };
            // 本家はラベル列が狭い（対比列の50%に引っ張られない）ため全幅セル内で並べる
            s.push_str(&format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-labelrow\"><div class=\"infobox-labelrow-inner\"><strong>{label}</strong><span>{}</span></div></td></tr>",
                render_inline(ctx, v)));
        }
    }
    // 帯見出し＋対比列（本家 ja の順序・ラベル）
    let sections: &[(&str, &str, &str)] = &[
        ("combatant", "衝突した勢力", "Belligerents"),
        ("commander", "指揮官", "Commanders and leaders"),
        ("strength", "戦力", "Strength"),
        ("units", "部隊", "Units involved"),
        ("casualties", "被害者数", "Casualties and losses"),
    ];
    for (base, ja_label, en_label) in sections {
        let vals: Vec<Option<&str>> = (1..=cols)
            .map(|n| get(&format!("{base}{n}"))).collect();
        if vals.iter().all(|v| v.is_none()) { continue; }
        let label = if ja { ja_label } else { en_label };
        s.push_str(&format!(
            "<tr><th colspan=\"{cols}\" class=\"infobox-header\">{label}</th></tr><tr>"));
        for v in vals {
            s.push_str(&format!(
                "<td class=\"infobox-col\">{}</td>",
                v.map(|v| render_inline(ctx, v)).unwrap_or_default()));
        }
        s.push_str("</tr>");
    }
    // 残りフィールドは通常行（notes は本家どおり備考として末尾）
    const MILITARY_KEYS: &[&str] = &[
        "partof", "date", "place", "casus", "result", "status", "territory", "notes",
        "coordinates", "座標",
        "combatant1", "combatant2", "combatant3",
        "commander1", "commander2", "commander3",
        "strength1", "strength2", "strength3",
        "units1", "units2", "units3",
        "casualties1", "casualties2", "casualties3",
        "戦争", "年月日", "場所", "結果", "領土の変化",
    ];
    for row in rows {
        if let InfoboxRow::Pair(label, value) = row {
            if MILITARY_KEYS.contains(&label.as_str()) { continue; }
            s.push_str(&format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-labelrow\"><div class=\"infobox-labelrow-inner\"><strong>{}</strong><span>{}</span></div></td></tr>",
                esc_html(label), render_inline(ctx, value)));
        }
    }
    if let Some(notes) = get("notes") {
        s.push_str(&format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-below\">{}</td></tr>",
            render_inline(ctx, notes)));
    }
    s
}

/// Timeline（年表）: シンプルな表形式（時代｜内容の2列 wikitable）。
fn timeline_html(ctx: &RenderCtx, args: &TArgs) -> String {
    let data = args.get(&["data"]).map(|s| s.to_string())
        .unwrap_or_else(|| args.positional.join(";"));
    let title = args.get(&["title", "題名"])
        .unwrap_or(if ctx.lang == "ja" { "年表" } else { "Timeline" });
    let (when_head, what_head) = if ctx.lang == "ja" {
        ("時代", "内容")
    } else {
        ("Era", "Event")
    };
    let mut rows = String::new();
    for part in data.split([';', ',']) {
        let part = part.trim();
        if part.is_empty() { continue; }
        let (when, what) = match part.split_once(':') {
            Some((w, t)) => (w.trim(), t.trim()),
            None => ("", part),
        };
        if when.is_empty() {
            rows.push_str(&format!(
                "<tr><td colspan=\"2\">{}</td></tr>",
                render_inline(ctx, what)));
        } else {
            rows.push_str(&format!(
                "<tr><th scope=\"row\" class=\"timeline-when\">{}</th><td>{}</td></tr>",
                render_inline(ctx, when), render_inline(ctx, what)));
        }
    }
    format!(
        "<table class=\"wikitable timeline\"><caption>{}</caption>\
         <thead><tr><th scope=\"col\">{when_head}</th><th scope=\"col\">{what_head}</th></tr></thead>\
         <tbody>{rows}</tbody></table>",
        render_inline(ctx, title))
}

/// Graph（棒・円・折れ線）SVG。
fn graph_html(ctx: &RenderCtx, args: &TArgs, kind_from_name: &str) -> String {
    let kind_raw = args.get(&["type", "種類"]).unwrap_or(kind_from_name);
    let kind = match kind_raw {
        "pie" | "円" | "円グラフ" => "pie",
        "line" | "折れ線" | "折れ線グラフ" => "line",
        _ => "bar",
    };
    // Graph:Chart の type=rect/area は棒として描画
    // 本家 {{Graph:Chart|type=rect|x=…|y=…}} 形式も受ける
    let chart_data;
    let data = if let (Some(xs), Some(ys)) = (args.get(&["x"]), args.get(&["y", "y1"])) {
        chart_data = xs.split(',').map(|v| v.trim())
            .zip(ys.split(',').map(|v| v.trim()))
            .map(|(x, y)| format!("{x}:{y}")).collect::<Vec<_>>().join(";");
        chart_data.clone()
    } else {
        args.get(&["data"]).map(|s| s.to_string())
            .unwrap_or_else(|| args.positional.join(";"))
    };
    const PALETTE: &[&str] = &["#3366cc", "#dc3912", "#ff9900", "#109618", "#990099",
                               "#0099c6", "#dd4477", "#66aa00", "#b82e2e", "#316395"];
    let mut points: Vec<(String, f64, String)> = Vec::new();
    for part in data.split([';', ',']) {
        let part = part.trim();
        if part.is_empty() { continue; }
        let mut it = part.split(':');
        let label = it.next().unwrap_or("").trim();
        let value: f64 = it.next().unwrap_or("").trim().parse().unwrap_or(0.0);
        let color = it.next().map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| PALETTE[points.len() % PALETTE.len()].to_string());
        if label.is_empty() || value <= 0.0 { continue; }
        points.push((label.to_string(), value, color));
    }
    let title = args.get(&["title", "題名"]).unwrap_or("");
    let caption = args.get(&["caption", "説明"]).unwrap_or("");
    let mut s = String::from("<figure class=\"graph\">");
    if !title.is_empty() {
        s.push_str(&format!("<figcaption class=\"graph-title\">{}</figcaption>",
            render_inline(ctx, title)));
    }
    if points.is_empty() {
        s.push_str("<p>データがありません（data=ラベル:値;…）</p>");
    } else if kind == "pie" {
        let total: f64 = points.iter().map(|p| p.1).sum();
        let mut angle = -90.0f64;
        let mut paths = String::new();
        let mut legend = String::new();
        for (label, value, color) in &points {
            let sweep = value / total * 360.0;
            let (x1, y1) = polar(110.0, 110.0, 90.0, angle);
            let (x2, y2) = polar(110.0, 110.0, 90.0, angle + sweep);
            let large = if sweep > 180.0 { 1 } else { 0 };
            if points.len() == 1 {
                paths.push_str(&format!(
                    "<circle cx=\"110\" cy=\"110\" r=\"90\" fill=\"{}\" stroke=\"#fff\" stroke-width=\"1.5\" />",
                    esc_html(color)));
            } else {
                paths.push_str(&format!(
                    "<path d=\"M110,110 L{x1:.1},{y1:.1} A90,90 0 {large} 1 {x2:.1},{y2:.1} Z\" fill=\"{}\" stroke=\"#fff\" stroke-width=\"1.5\" />",
                    esc_html(color)));
            }
            angle += sweep;
            legend.push_str(&format!(
                "<li><span class=\"graph-swatch\" style=\"background:{}\"></span>{} {}（{}%）</li>",
                esc_html(color), esc_html(label), fmt_num(*value),
                (value / total * 100.0).round() as i64));
        }
        s.push_str(&format!(
            "<svg class=\"graph-pie\" width=\"220\" height=\"220\" viewBox=\"0 0 220 220\" role=\"img\" aria-label=\"{}\">{paths}</svg><ul class=\"graph-legend\">{legend}</ul>",
            esc_html(title)));
    } else {
        let max = points.iter().map(|p| p.1).fold(0.0f64, f64::max);
        let n = points.len() as f64;
        let slot = 350.0 / n.max(1.0);
        let mut shapes = String::new();
        let mut labels = String::new();
        let mut line_points: Vec<String> = Vec::new();
        for (i, (label, value, color)) in points.iter().enumerate() {
            let h = if max > 0.0 { value / max * 160.0 } else { 0.0 };
            let cx = 50.0 + slot * i as f64 + slot / 2.0;
            if kind == "bar" {
                let bw = (slot * 0.6).min(56.0);
                shapes.push_str(&format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{bw:.1}\" height=\"{h:.1}\" fill=\"{}\" />",
                    cx - bw / 2.0, 200.0 - h, esc_html(color)));
            } else {
                line_points.push(format!("{cx:.1},{:.1}", 200.0 - h));
                shapes.push_str(&format!(
                    "<circle cx=\"{cx:.1}\" cy=\"{:.1}\" r=\"4\" class=\"graph-point\" />",
                    200.0 - h));
            }
            labels.push_str(&format!(
                "<text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"11\">{}</text>\
                 <text x=\"{cx:.1}\" y=\"216\" text-anchor=\"middle\" font-size=\"11\">{}</text>",
                192.0 - h, fmt_num(*value), esc_html(label)));
        }
        let line = if kind == "line" && line_points.len() > 1 {
            format!("<polyline points=\"{}\" fill=\"none\" class=\"graph-line\" stroke-width=\"2.5\" />",
                line_points.join(" "))
        } else { String::new() };
        s.push_str(&format!(
            "<svg width=\"420\" height=\"240\" viewBox=\"0 0 420 240\" role=\"img\" aria-label=\"{}\">\
             <line x1=\"40\" y1=\"200\" x2=\"400\" y2=\"200\" class=\"graph-axis\" />\
             <line x1=\"40\" y1=\"30\" x2=\"40\" y2=\"200\" class=\"graph-axis\" />\
             {line}{shapes}{labels}</svg>",
            esc_html(title)));
    }
    if !caption.is_empty() {
        s.push_str(&format!("<figcaption>{}</figcaption>", render_inline(ctx, caption)));
    }
    s.push_str("</figure>");
    s
}

fn polar(cx: f64, cy: f64, r: f64, deg: f64) -> (f64, f64) {
    let rad = deg.to_radians();
    (cx + r * rad.cos(), cy + r * rad.sin())
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
}

/// Location map: OSM実タイルの静的配置＋ピン＋帰属表示。
fn location_map_html(ctx: &RenderCtx, args: &TArgs) -> String {
    // 本家: lat_deg/lat_min/lat_sec/lat_dir、lon_*、lat/long 形式
    let dms = |deg: Option<&str>, min: Option<&str>, sec: Option<&str>, dir: Option<&str>| -> Option<f64> {
        let d: f64 = deg?.parse().ok()?;
        let m: f64 = min.and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let sec_v: f64 = sec.and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let sign = match dir.map(|v| v.to_uppercase()).as_deref() {
            Some("S") | Some("W") => -1.0, _ => 1.0,
        };
        Some((d.abs() + m / 60.0 + sec_v / 3600.0) * sign * if d < 0.0 { -1.0 } else { 1.0 })
    };
    let lat: f64 = args.get(&["lat", "緯度"]).and_then(|v| v.parse().ok())
        .or_else(|| dms(args.get(&["lat_deg"]), args.get(&["lat_min"]),
                        args.get(&["lat_sec"]), args.get(&["lat_dir"])))
        .or_else(|| args.pos(1).and_then(|v| v.parse().ok()))
        .or_else(|| args.pos(0).and_then(|v| v.parse().ok())).unwrap_or(0.0);
    let lon: f64 = args.get(&["lon", "lng", "long", "longitude", "経度"]).and_then(|v| v.parse().ok())
        .or_else(|| dms(args.get(&["lon_deg", "long_deg"]), args.get(&["lon_min", "long_min"]),
                        args.get(&["lon_sec", "long_sec"]), args.get(&["lon_dir", "long_dir"])))
        .or_else(|| args.pos(2).and_then(|v| v.parse().ok()))
        .or_else(|| args.pos(1).and_then(|v| v.parse().ok())).unwrap_or(0.0);
    let span: Option<f64> = args.get(&["span", "範囲"])
        .and_then(|v| v.parse().ok());
    let label_owned;
    let label = match args.get(&["label", "ラベル"]) { Some(l) => l, None => { label_owned = ctx.title.clone(); &label_owned } };
    let width: u32 = args.get(&["width", "幅"])
        .and_then(|v| v.parse().ok()).unwrap_or(240).clamp(200, 600);
    let height = (width as f64 * 0.6875) as u32;
    let float = args.get(&["float"]).unwrap_or("right");
    let zoom: u32 = if let Some(z) = args.get(&["zoom"]).and_then(|v| v.parse().ok()) {
        z
    } else if let Some(t) = args.get(&["type"]) {
        match t {
            "country" => 6, "state" | "adm1st" => 8, "adm2nd" => 10,
            "city" => 11, "town" | "mountain" | "event" => 12,
            "village" | "airport" | "pass" => 13, "camera" => 14,
            "railwaystation" | "edu" => 15, "landmark" | "building" => 16,
            _ => span.map(zoom_from_span).unwrap_or(6),
        }
    } else if let Some(span) = span {
        zoom_from_span(span)
    } else {
        // zoom/type/span未指定は位置図として地域が見える倍率にする。
        // 従来はspan既定1.0でzoom 9（町レベル）になり、中国・アメリカ合衆国等の
        // 国記事で「国の位置」ではなく中心付近の町並みが表示されていた。
        6
    }.clamp(2, 18);
    let caption = args.get(&["caption", "説明"]).map(|s| s.to_string())
        .unwrap_or_else(|| format!("緯度 {lat}、経度 {lon}"));
    osm_map_html(lat, lon, zoom, width, height, label, &caption, float, ctx)
}

fn zoom_from_span(span: f64) -> u32 {
    let span = if span <= 0.0 { 1.0 } else { span };
    // spanが大きい（国・大陸）場合に町レベルへ寄らないよう下限は4。
    ((360.0 / (span * 2.0)).log2().round() as i32 + 2).clamp(4, 16) as u32
}

/// OSMタイルを並べた静的地図（初期表示はReact版と同一、操作はOSMリンクで代替）。
fn osm_map_html(lat: f64, lon: f64, zoom: u32, width: u32, height: u32,
                label: &str, caption: &str, float: &str, ctx: &RenderCtx) -> String {
    let n = 2f64.powi(zoom as i32);
    let lat_c = lat.clamp(-85.0511, 85.0511);
    let world_x = (lon + 180.0) / 360.0 * n * 256.0;
    let lat_rad = lat_c.to_radians();
    let world_y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln()
        / std::f64::consts::PI) / 2.0 * n * 256.0;
    let left = world_x - width as f64 / 2.0;
    let top = world_y - height as f64 / 2.0;
    let tile_x0 = (left / 256.0).floor() as i64;
    let tile_y0 = (top / 256.0).floor() as i64;
    let tile_x1 = ((left + width as f64) / 256.0).floor() as i64;
    let tile_y1 = ((top + height as f64) / 256.0).floor() as i64;
    let max_tile = n as i64;
    let mut tiles = String::new();
    for ty in tile_y0..=tile_y1 {
        if ty < 0 || ty >= max_tile { continue; }
        for tx in tile_x0..=tile_x1 {
            let wrapped = tx.rem_euclid(max_tile);
            let x = tx as f64 * 256.0 - left;
            let y = ty as f64 * 256.0 - top;
            tiles.push_str(&format!(
                "<img src=\"https://tile.openstreetmap.de/{zoom}/{wrapped}/{ty}.png\" alt=\"\" width=\"256\" height=\"256\" loading=\"lazy\" style=\"position:absolute;left:{x:.0}px;top:{y:.0}px\" />"));
        }
    }
    let label_html = if label.is_empty() { String::new() } else {
        format!("<span class=\"map-label\">{}</span>", esc_html(label))
    };
    let cls = match float {
        "left" => "thumb tleft map-figure",
        "center" => "thumb tcenter map-figure",
        "none" => "thumb tnone map-figure",
        _ => "thumb tright map-figure",
    };
    format!(
        "<figure class=\"{cls}\" style=\"width:{}px\">\
         <div class=\"osm-map\" style=\"position:relative;width:{width}px;height:{height}px;overflow:hidden\">\
         {tiles}\
         <span class=\"map-pin\" style=\"position:absolute;left:50%;top:50%\">\
         <svg width=\"28\" height=\"40\" viewBox=\"0 0 28 40\" aria-hidden=\"true\">\
         <path d=\"M14 39C14 39 2 24 2 14a12 12 0 1 1 24 0c0 10-12 25-12 25z\" fill=\"#d33\" stroke=\"#fff\" stroke-width=\"2\"/>\
         <circle cx=\"14\" cy=\"14\" r=\"5\" fill=\"#fff\"/></svg>{label_html}</span>\
         <span class=\"map-attribution\">© OpenStreetMap contributors</span></div>\
         <figcaption>{} <a href=\"https://www.openstreetmap.org/?mlat={lat}&amp;mlon={lon}#map={zoom}/{lat}/{lon}\" class=\"external\" rel=\"noopener noreferrer\" target=\"_blank\">OpenStreetMapで開く</a></figcaption></figure>",
        width + 8, render_inline(ctx, caption))
}

/// {{coord}} インライン座標。十進・度分秒（DMS）・南緯/西経対応。
fn coord_html(ctx: &RenderCtx, args: &TArgs) -> String {
    let _ = ctx;
    fn parse_coord(args: &TArgs) -> Option<(f64, f64)> {
        if let (Some(lat), Some(lon)) = (
            args.get(&["lat", "緯度"]).and_then(|v| v.parse::<f64>().ok()),
            args.get(&["lon", "lng", "long", "経度"]).and_then(|v| v.parse::<f64>().ok())) {
            return Some((lat, lon));
        }
        let pos: Vec<&str> = args.positional.iter().map(|s| s.trim())
            .filter(|s| !s.is_empty()).collect();
        // DMS: 度|分|秒|N/S|度|分|秒|E/W （秒省略・分省略形も可）
        let hemi = |v: &str| matches!(v.to_uppercase().as_str(), "N" | "S" | "E" | "W");
        if pos.len() >= 4 && pos.iter().any(|v| hemi(v)) {
            let mut nums: Vec<f64> = Vec::new();
            let mut signs: Vec<f64> = Vec::new();
            for v in &pos {
                if hemi(v) {
                    signs.push(match v.to_uppercase().as_str() { "S" | "W" => -1.0, _ => 1.0 });
                } else if let Ok(n) = v.parse::<f64>() {
                    nums.push(n);
                } else { break; }
            }
            if signs.len() >= 2 && nums.len() >= 2 {
                let half = nums.len() / 2;
                let dms = |a: &[f64]| a.first().copied().unwrap_or(0.0)
                    + a.get(1).copied().unwrap_or(0.0) / 60.0
                    + a.get(2).copied().unwrap_or(0.0) / 3600.0;
                return Some((dms(&nums[..half]) * signs[0], dms(&nums[half..]) * signs[1]));
            }
        }
        match (pos.first().and_then(|v| v.parse::<f64>().ok()),
               pos.get(1).and_then(|v| v.parse::<f64>().ok())) {
            (Some(lat), Some(lon)) => Some((lat, lon)),
            _ => None,
        }
    }
    match parse_coord(args) {
        Some((lat, lon)) => {
            let lat_label = if lat < 0.0 { format!("南緯{}度", lat.abs()) } else { format!("北緯{lat}度") };
            let lon_label = if lon < 0.0 { format!("西経{}度", lon.abs()) } else { format!("東経{lon}度") };
            format!("<a href=\"https://www.openstreetmap.org/?mlat={lat}&amp;mlon={lon}#map=12/{lat}/{lon}\" class=\"external geo\" rel=\"noopener noreferrer\" target=\"_blank\"><span class=\"latitude\">{lat_label}</span> <span class=\"longitude\">{lon_label}</span></a>")
        }
        None => String::new(),
    }
}

/// {{Navbox}} テンプレート。本家引数: name/title/state/border=child/
        // above/below/image/groupN/listN（child・subgroupは枠なし・トグルなし）
fn navbox_template_html(ctx: &RenderCtx, args: &TArgs) -> String {
    let child = args.pos(0).map(|v| v == "child" || v == "subgroup").unwrap_or(false)
        || matches!(args.get(&["border"]), Some("child" | "none"));
    let title = args.get(&["title", "題名"]).unwrap_or("");
    let name = args.get(&["name"]).unwrap_or("");
    let state = args.get(&["state"]).unwrap_or("");
    let collapsed = state == "collapsed";
    let mut s = String::new();
    if child {
        s.push_str("<nav class=\"ssr-navbox ssr-navbox-child\"><table><tbody>");
        if !title.is_empty() {
            s.push_str(&format!("<tr><th colspan=\"2\" class=\"ssr-navbox-child-title\">{}</th></tr>", render_inline(ctx, title)));
        }
    } else {
        // 本家navbar「表・話・編・歴」
        let navbar = if name.is_empty() || state == "plain" || state == "off" {
            String::new()
        } else {
            format!("<span class=\"ssr-navbox-navbar\">[<a href=\"/wiki/{}\">表</a>・<a href=\"/wiki/{}\">話</a>・<a href=\"/wiki/{}\">編</a>・<a href=\"/wiki/{}\">歴</a>]</span>",
                encode_uri_component(&format!("Template:{}", name.replace(' ', "_"))),
                encode_uri_component(&format!("Template・ノート:{}", name.replace(' ', "_"))),
                encode_uri_component(&format!("Template:{}", name.replace(' ', "_"))),
                encode_uri_component(&format!("Template:{}", name.replace(' ', "_"))))
        };
        let toggle = if state == "plain" || state == "off" { String::new() } else {
            format!("<button type=\"button\" class=\"ssr-navbox-toggle\" aria-expanded=\"{}\">{}</button>",
                if collapsed { "false" } else { "true" },
                if collapsed { "[表示]" } else { "[隠す]" })
        };
        s.push_str(&format!(
            "<nav class=\"ssr-navbox\"><p class=\"ssr-navbox-head\">{navbar}<span class=\"ssr-navbox-title\">{}</span>{toggle}</p><table{}><tbody>",
            render_inline(ctx, title),
            if collapsed { " hidden" } else { "" }));
    }
    if let Some(above) = args.get(&["above"]) {
        s.push_str(&format!("<tr><td colspan=\"2\" class=\"ssr-navbox-above\">{}</td></tr>", render_inline(ctx, above)));
    }
    for n in 1..=20 {
        let group = args.get(&[&format!("group{n}")]);
        let list = args.get(&[&format!("list{n}")]);
        match (group, list) {
            (Some(g), Some(l)) => s.push_str(&format!(
                "<tr><th scope=\"row\">{}</th><td>{}</td></tr>",
                render_inline(ctx, g), render_inline(ctx, l))),
            (None, Some(l)) => s.push_str(&format!(
                "<tr><td colspan=\"2\">{}</td></tr>", render_inline(ctx, l))),
            (Some(g), None) => s.push_str(&format!(
                "<tr><th scope=\"row\">{}</th><td></td></tr>", render_inline(ctx, g))),
            _ => {}
        }
    }
    if let Some(below) = args.get(&["below"]) {
        s.push_str(&format!("<tr><td colspan=\"2\" class=\"ssr-navbox-below\">{}</td></tr>", render_inline(ctx, below)));
    }
    s.push_str("</tbody></table></nav>");
    s
}

struct Block {
    kind: &'static str, // hatnote / ambox / heading / other
    level: usize,
    heading_text: String,
    html: String,
}

/// 脚注マーカー（\u{1}REFn\u{1}）と区切り文字だけのテキストか。
/// 出典節に {{cite …}} を単独で並べた記事では、マーカーだけの段落が
/// 「[1] [2] [3]」と番号だけ先に並び、内容は {{reflist}} 側に分離して
/// 見える。内容は脚注リストに [n] 付きで出るため、こうした段落・
/// リスト項目は描画しない。
fn is_ref_markers_only(text: &str) -> bool {
    let mut rest = text;
    let mut found = false;
    loop {
        rest = rest.trim_start_matches(|c: char| {
            c.is_whitespace() || "、。，．・,.;:：；".contains(c)
        });
        if rest.is_empty() { return found; }
        let Some(after) = rest.strip_prefix("\u{1}REF") else { return false };
        let Some(end) = after.find('\u{1}') else { return false };
        if after[..end].parse::<usize>().is_err() { return false; }
        found = true;
        rest = &after[end + 1..];
    }
}

/// 記事末尾ブロック（Wikipedia順序: 関連項目→出典→Navboxテンプレート）。
#[derive(Default)]
struct TailParts {
    related: String,
    references: String,
    navboxes: String,
}

/// 本文ブロック描画（見出し・段落・リスト・表・テンプレート・目次・冒頭整列）。
fn render_blocks(ctx: &RenderCtx, body: &str) -> String {
    let (main, tail) = render_blocks_split(ctx, body);
    format!("{}{}{}{}", main, tail.related, tail.references, tail.navboxes)
}

/// 本文を「本編」と「末尾（関連項目・出典・Navbox）」に分けて描画する。
/// 本文中の ==関連項目== / ==出典== 節・{{reflist}}・{{Navbox}} は
/// 書かれた位置によらず末尾へ移し、出典見出しが無ければ補う。
fn render_blocks_split(ctx: &RenderCtx, body: &str) -> (String, TailParts) {
    // 前処理: 脚注定義・スイッチ・数式ブロック
    let mut work = body.to_string();
    // 自ページ表示: <includeonly>…</includeonly> は隠し（展開時のみ出す）、
    // <noinclude>/<onlyinclude> はタグだけ外して中身を通常描画する。
    // これでテンプレート説明文を <noinclude> で囲めば記事へ混入しない。
    loop {
        let Some(start) = ssr_find_ci(&work, "<includeonly>") else { break };
        let Some(end) = ssr_find_ci(&work[start..], "</includeonly>") else { break };
        work.replace_range(start..start + end + "</includeonly>".len(), "");
    }
    for tag in ["<noinclude>", "</noinclude>", "<onlyinclude>", "</onlyinclude>"] {
        work = work.replace(tag, "");
    }
    let force_toc = work.contains("__FORCETOC__");
    let no_toc = work.contains("__NOTOC__");
    let toc_marker = work.contains("__TOC__");
    work = work.replace("__FORCETOC__", "").replace("__NOTOC__", "");
    // $$…$$ → <math display="block">
    loop {
        let Some(start) = work.find("$$") else { break };
        let Some(end) = work[start + 2..].find("$$") else { break };
        let tex = work[start + 2..start + 2 + end].trim().to_string();
        work.replace_range(start..start + 2 + end + 2,
            &format!("\n<math display=\"block\">{tex}</math>\n"));
    }
    // {{DEFAULTSORT:…}} {{DISPLAYTITLE:…}} 除去
    for pat in ["{{DEFAULTSORT:", "{{DISPLAYTITLE:"] {
        loop {
            let Some(start) = ssr_find_ci(&work, pat) else { break };
            let Some(end) = ssr_template_end(&work[start..]) else { break };
            work.replace_range(start..start + end, "");
        }
    }
    let lines: Vec<&str> = work.lines().collect();
    let mut blocks: Vec<Block> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut list_items: Vec<(usize, bool, String)> = Vec::new();
    let flush_para = |blocks: &mut Vec<Block>, para: &mut Vec<String>| {
        if !para.is_empty() {
            let text = para.join(" ");
            if !text.trim().is_empty() && !is_ref_markers_only(text.trim()) {
                blocks.push(Block {
                    kind: "other", level: 0, heading_text: String::new(),
                    html: format!("<p>{}</p>", render_inline(ctx, text.trim())),
                });
            }
            para.clear();
        }
    };
    let flush_list = |blocks: &mut Vec<Block>, items: &mut Vec<(usize, bool, String)>| {
        if !items.is_empty() {
            // 脚注マーカーだけの項目（出典節の箇条書きcite等）は出さない
            let kept: Vec<(usize, bool, String)> = items.iter()
                .filter(|(_, _, text)| !is_ref_markers_only(text.trim()))
                .cloned().collect();
            if !kept.is_empty() {
                blocks.push(Block {
                    kind: "other", level: 0, heading_text: String::new(),
                    html: render_list(ctx, &kept),
                });
            }
            items.clear();
        }
    };
    let mut li = 0usize;
    while li < lines.len() {
        let raw = lines[li];
        let t = raw.trim();
        li += 1;
        if t.is_empty() {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            continue;
        }
        if t == "__TOC__" {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            blocks.push(Block {
                kind: "toc", level: 0, heading_text: String::new(), html: String::new(),
            });
            continue;
        }
        // 見出し（Wiki式 / Markdown式）
        let heading = parse_heading(t);
        if let Some((level, text)) = heading {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            blocks.push(Block {
                kind: "heading", level, heading_text: text, html: String::new(),
            });
            continue;
        }
        // Setext見出し（次行が === / ---）
        if li < lines.len() {
            let next = lines[li].trim();
            if (next.len() >= 3 && next.chars().all(|c| c == '='))
                || (next.len() >= 3 && next.chars().all(|c| c == '-')
                    && !para.is_empty()) {
                let level = if next.starts_with('=') { 2 } else { 3 };
                flush_list(&mut blocks, &mut list_items);
                para.clear();
                li += 1;
                blocks.push(Block {
                    kind: "heading", level, heading_text: t.to_string(),
                    html: String::new(),
                });
                continue;
            }
        }
        // 水平線
        if t.len() >= 4 && t.chars().all(|c| c == '-') {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: "<hr />".to_string(),
            });
            continue;
        }
        // wikitable
        if t.starts_with("{|") {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            let mut depth = 1usize;
            let mut table_lines: Vec<&str> = Vec::new();
            while li < lines.len() {
                let lt = lines[li].trim();
                li += 1;
                if lt.starts_with("{|") { depth += 1; table_lines.push(lt); continue; }
                if lt.starts_with("|}") {
                    depth -= 1;
                    if depth == 0 { break; }
                    table_lines.push(lt);
                    continue;
                }
                table_lines.push(lines[li - 1]);
            }
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: ssr_parse_wikitable_ctx(ctx, &table_lines),
            });
            continue;
        }
        // Markdown表
        if t.starts_with('|') {
            let header = ssr_split_md_row(t);
            let aligns = if header.len() >= 2 {
                lines.get(li).and_then(|n| ssr_md_aligns(n.trim()))
                    .filter(|a| a.len() == header.len())
            } else { None };
            if let Some(aligns) = aligns {
                flush_para(&mut blocks, &mut para);
                flush_list(&mut blocks, &mut list_items);
                li += 1;
                let mut rows: Vec<Vec<SsrCell>> = vec![header.into_iter()
                    .map(|c| SsrCell { text: c, header: true, colspan: 1, rowspan: 1 })
                    .collect()];
                while li < lines.len() && rows.len() < 500 {
                    let lt = lines[li].trim();
                    if !lt.starts_with('|') { break; }
                    li += 1;
                    rows.push(ssr_split_md_row(lt).into_iter()
                        .map(|c| SsrCell { text: c, header: false, colspan: 1, rowspan: 1 })
                        .collect());
                }
                blocks.push(Block {
                    kind: "other", level: 0, heading_text: String::new(),
                    html: ssr_render_table_ctx(ctx, None, &rows, &aligns),
                });
                continue;
            }
            continue;
        }
        // ブロックテンプレート（複数行対応）
        if t.starts_with("{{") {
            let mut acc = t.to_string();
            let mut depth = acc.matches("{{").count() as i32
                - acc.matches("}}").count() as i32;
            let mut j = li;
            while depth > 0 && j < lines.len() {
                let lt = lines[j].trim();
                acc.push('\n');
                acc.push_str(lt);
                depth += lt.matches("{{").count() as i32
                    - lt.matches("}}").count() as i32;
                j += 1;
            }
            if depth <= 0 && acc.ends_with("}}") {
                let inner = &acc[2..acc.len() - 2];
                let name = canonical_template(
                    ssr_split_template_parts(inner).first()
                        .map(|s| s.trim()).unwrap_or(""));
                if is_block_template(&name) || ctx.templates.contains_key(&name) {
                    flush_para(&mut blocks, &mut para);
                    flush_list(&mut blocks, &mut list_items);
                    let kind = if HATNOTE_TEMPLATES.contains(&name.as_str()) {
                        "hatnote"
                    } else if name == "reflist" || name == "notelist" {
                        "reflist"
                    } else if name == "Navbox" {
                        "navbox"
                    } else if name == "告知" || name == "要出典"
                        || name.ends_with("-stub") || name == "Stub"
                        || AMBOX_TEMPLATES.iter().any(|(n, ..)| *n == name) {
                        "ambox"
                    } else { "other" };
                    blocks.push(Block {
                        kind, level: 0, heading_text: String::new(),
                        html: render_template(ctx, inner, true),
                    });
                    li = j;
                    continue;
                }
            }
            // ブロックでないテンプレートは段落へ
            para.push(t.to_string());
            continue;
        }
        // gallery / mapframe / 拡張タグ
        if t.starts_with("<gallery") || t.starts_with("<mapframe")
            || t.starts_with("<poem") || t.starts_with("<pre")
            || t.starts_with("<syntaxhighlight") || t.starts_with("<source")
            || t.starts_with("<timeline") {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            let mut acc = t.to_string();
            let tag = t[1..].chars().take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>();
            let close = format!("</{tag}>");
            while !acc.contains(&close) && li < lines.len() {
                acc.push('\n');
                acc.push_str(lines[li]);
                li += 1;
            }
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: render_ext_tag(ctx, &tag, &acc),
            });
            continue;
        }
        // コードフェンス
        if t.starts_with("```") {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            let mut code: Vec<&str> = Vec::new();
            while li < lines.len() && !lines[li].trim().starts_with("```") {
                code.push(lines[li]);
                li += 1;
            }
            li += 1;
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: format!("<pre>{}</pre>", plain_html(&code.join("\n"))),
            });
            continue;
        }
        // 定義リスト ;語:定義 / ;語 / :定義
        if t.starts_with(';') || (t.starts_with(':') && !t.starts_with("::")) {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            let mut items = String::new();
            let mut cur = t.to_string();
            loop {
                if let Some(rest) = cur.strip_prefix(';') {
                    if let Some((term, def)) = rest.split_once(':') {
                        items.push_str(&format!("<dt>{}</dt><dd>{}</dd>",
                            render_inline(ctx, term.trim()),
                            render_inline(ctx, def.trim())));
                    } else {
                        items.push_str(&format!("<dt>{}</dt>",
                            render_inline(ctx, rest.trim())));
                    }
                } else if let Some(rest) = cur.strip_prefix(':') {
                    items.push_str(&format!("<dd>{}</dd>",
                        render_inline(ctx, rest.trim())));
                }
                if li < lines.len() {
                    let nt = lines[li].trim();
                    if nt.starts_with(';') || nt.starts_with(':') {
                        cur = nt.to_string();
                        li += 1;
                        continue;
                    }
                }
                break;
            }
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: format!("<dl>{items}</dl>"),
            });
            continue;
        }
        // 引用
        if let Some(q) = t.strip_prefix('>') {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            let mut quote_lines = vec![q.trim().to_string()];
            while li < lines.len() && lines[li].trim().starts_with('>') {
                quote_lines.push(lines[li].trim().trim_start_matches('>').trim().to_string());
                li += 1;
            }
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: format!("<blockquote><p>{}</p></blockquote>",
                    render_inline(ctx, &quote_lines.join(" "))),
            });
            continue;
        }
        // リスト（wiki式 *# / Markdown式 - ・ 1.）
        if let Some(item) = parse_list_item(raw, t) {
            flush_para(&mut blocks, &mut para);
            list_items.push(item);
            continue;
        }
        // ファイル行はthumb強制
        if t.starts_with("[[ファイル:") || t.starts_with("[[File:")
            || t.starts_with("[[画像:") {
            flush_para(&mut blocks, &mut para);
            flush_list(&mut blocks, &mut list_items);
            blocks.push(Block {
                kind: "other", level: 0, heading_text: String::new(),
                html: render_inline(ctx, t),
            });
            continue;
        }
        para.push(t.to_string());
    }
    flush_para(&mut blocks, &mut para);
    flush_list(&mut blocks, &mut list_items);

    // 見出しアンカー採番と目次
    let mut anchor_counts: HashMap<String, usize> = HashMap::new();
    let mut toc_entries: Vec<(usize, String, String)> = Vec::new();
    for b in blocks.iter_mut() {
        if b.kind == "heading" {
            let plain = heading_plain(&b.heading_text);
            let base = plain.replace(' ', "_");
            let count = anchor_counts.entry(base.clone()).or_insert(0);
            *count += 1;
            let anchor = if *count > 1 {
                format!("{base}_{count}")
            } else { base };
            toc_entries.push((b.level, plain.clone(), anchor.clone()));
            b.html = format!(
                "<h{level} id=\"{anchor}\"><span class=\"mw-headline\">{text}</span>\
                 <span class=\"mw-editsection\">[<a href=\"/wiki/{join}\" title=\"参加方法\">編集</a>]</span></h{level}>",
                level = b.level,
                anchor = esc_html(&anchor),
                text = render_inline(ctx, &b.heading_text),
                join = encode_uri_component("特別:参加方法"));
        }
    }
    let show_toc = !no_toc && (force_toc || toc_marker || toc_entries.len() >= 4);
    let toc_html = if show_toc { toc_html(ctx, &toc_entries) } else { String::new() };

    // 冒頭整列: 最初の見出しより前で hatnote → ambox → その他（安定ソート）
    let first_heading = blocks.iter().position(|b| b.kind == "heading")
        .unwrap_or(blocks.len());
    let rank = |b: &Block| match b.kind {
        "hatnote" => 0, "ambox" => 1, _ => 2,
    };
    let mut head: Vec<Block> = blocks.drain(..first_heading).collect();
    head.sort_by_key(|b| rank(b));
    let mut ordered = head;
    ordered.extend(blocks);

    // 末尾切り分け: 関連項目節・出典節・{{reflist}}・{{Navbox}} は
    // 本編から外し、Wikipedia順序（関連項目→出典→Navbox）で後段に置く。
    let is_ref_heading = |plain: &str| {
        ["出典", "参考文献", "脚注", "注釈", "出典・参考文献",
         "References", "Bibliography", "Notes", "Citations"]
            .iter().any(|h| plain.eq_ignore_ascii_case(h))
    };
    let is_related_heading = |plain: &str| {
        ["関連項目", "関連事項", "See also", "Related articles"]
            .iter().any(|h| plain.eq_ignore_ascii_case(h))
    };
    let mut tail = TailParts::default();
    let mut main_blocks: Vec<&Block> = Vec::new();
    // 0=本編 1=関連項目節の中 2=出典節の中（次のh2まで取り込む）
    let mut capture = 0u8;
    for b in &ordered {
        if b.kind == "heading" && b.level <= 2 {
            let plain = heading_plain(&b.heading_text);
            if is_related_heading(&plain) {
                capture = 1;
                tail.related.push_str(&b.html);
                continue;
            }
            if is_ref_heading(&plain) {
                capture = 2;
                tail.references.push_str(&b.html);
                continue;
            }
            capture = 0;
        }
        match b.kind {
            "navbox" => { tail.navboxes.push_str(&b.html); continue; }
            "reflist" => {
                if tail.references.is_empty() {
                    // 見出しなしで {{reflist}} だけ置かれた記事（茶道等）は
                    // 「出典」見出しを補う。
                    let heading = if ctx.lang == "ja" { "出典" } else { "References" };
                    tail.references.push_str(&format!(
                        "<h2 id=\"{heading}\"><span class=\"mw-headline\">{heading}</span>\
                         <span class=\"mw-editsection\">[<a href=\"/wiki/{}\" \
                         title=\"参加方法\">編集</a>]</span></h2>",
                        encode_uri_component("特別:参加方法")));
                }
                tail.references.push_str(&b.html);
                continue;
            }
            _ => {}
        }
        match capture {
            1 => tail.related.push_str(&b.html),
            2 => tail.references.push_str(&b.html),
            _ => main_blocks.push(b),
        }
    }

    let mut out = String::new();
    let mut toc_inserted = false;
    for b in &main_blocks {
        if b.kind == "toc" {
            if show_toc && !toc_inserted {
                out.push_str(&toc_html);
                toc_inserted = true;
            }
            continue;
        }
        if b.kind == "heading" && show_toc && !toc_inserted && !toc_marker {
            out.push_str(&toc_html);
            toc_inserted = true;
        }
        out.push_str(&b.html);
    }
    (out, tail)
}

fn parse_heading(t: &str) -> Option<(usize, String)> {
    if t.starts_with('#') {
        let level = t.chars().take_while(|c| *c == '#').count();
        // ## 見出し（Markdown式）。# 単独の順序リストと区別するため空白必須
        if (2..=6).contains(&level) && t[level..].starts_with(' ') {
            let text = t[level..].trim().trim_end_matches('#').trim();
            if !text.is_empty() {
                return Some((level, text.to_string()));
            }
        }
        return None;
    }
    if t.starts_with("==") && t.ends_with("==") && t.len() > 4 {
        let level = t.chars().take_while(|c| *c == '=').count();
        let text = t.trim_matches('=').trim();
        if !text.is_empty() && level <= 6 {
            return Some((level.clamp(2, 6), text.to_string()));
        }
    }
    None
}

fn heading_plain(text: &str) -> String {
    // リンクはラベル化、強調・テンプレート除去
    let mut s = text.to_string();
    loop {
        let Some(start) = s.find("[[") else { break };
        let Some(end) = wiki_link_end(&s[start..]) else { break };
        let inner = &s[start + 2..start + end - 2];
        let label = inner.rsplit('|').next().unwrap_or(inner).trim().to_string();
        s.replace_range(start..start + end, &label);
    }
    s = s.replace("'''", "").replace("''", "").replace("**", "");
    s.trim().to_string()
}

fn toc_html(ctx: &RenderCtx, entries: &[(usize, String, String)]) -> String {
    if entries.is_empty() { return String::new(); }
    let title = if ctx.lang == "ja" { "目次" } else { "Contents" };
    let mut counters: Vec<usize> = Vec::new();
    let mut items = String::new();
    for (level, text, anchor) in entries {
        let depth = level.saturating_sub(2);
        while counters.len() <= depth { counters.push(0); }
        counters.truncate(depth + 1);
        counters[depth] += 1;
        let number = counters.iter().map(|n| n.to_string())
            .collect::<Vec<_>>().join(".");
        items.push_str(&format!(
            "<li class=\"toclevel-{}\" style=\"margin-left:{}em\">\
             <a href=\"#{}\"><span class=\"tocnumber\">{number}</span> \
             <span class=\"toctext\">{}</span></a></li>",
            level - 1, depth as f64 * 1.4,
            esc_html(anchor), esc_html(text)));
    }
    format!(
        "<nav id=\"toc\" class=\"toc\" aria-label=\"{title}\">\
         <p class=\"toc-title\">{title}</p><ul>{items}</ul></nav>")
}

/// リスト項目の解析。戻り値 (レベル, 順序付きか, 本文)。
fn parse_list_item(raw: &str, t: &str) -> Option<(usize, bool, String)> {
    // wiki式: * # の組み合わせ（最大4段）。## 見出しは parse_heading で処理済み
    let marks: String = t.chars().take_while(|c| *c == '*' || *c == '#').collect();
    if !marks.is_empty() && marks.len() <= 4 {
        let rest = &t[marks.len()..];
        if rest.starts_with(' ') || rest.is_empty() {
            // ## は見出し（空白あり）か入れ子順序リスト。見出しは先に処理される
            let ordered = marks.ends_with('#');
            return Some((marks.len(), ordered, rest.trim().to_string()));
        }
    }
    // Markdown式: インデント2文字=1段、- / * / 1.
    let indent = raw.len() - raw.trim_start().len();
    let level = indent / 2 + 1;
    if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        let rest = rest.strip_prefix("[ ] ").or_else(|| rest.strip_prefix("[x] "))
            .unwrap_or(rest);
        return Some((level, false, rest.trim().to_string()));
    }
    // 順序付き 1. 2) 等
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && digits.len() <= 3 {
        let rest = &t[digits.len()..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((level, true, r.trim().to_string()));
        }
    }
    None
}

/// ネストリスト描画。
fn render_list(ctx: &RenderCtx, items: &[(usize, bool, String)]) -> String {
    fn render_level(ctx: &RenderCtx, items: &[(usize, bool, String)],
                    pos: &mut usize, level: usize) -> String {
        let ordered = items.get(*pos).map(|i| i.1).unwrap_or(false);
        let tag = if ordered { "ol" } else { "ul" };
        let mut s = format!("<{tag}>");
        while *pos < items.len() {
            let (lv, _, text) = &items[*pos];
            if *lv < level { break; }
            if *lv > level {
                // 直前の li の中に入れ子を入れるため、閉じタグを差し戻す
                if s.ends_with("</li>") {
                    s.truncate(s.len() - "</li>".len());
                    s.push_str(&render_level(ctx, items, pos, *lv));
                    s.push_str("</li>");
                } else {
                    s.push_str(&render_level(ctx, items, pos, *lv));
                }
                continue;
            }
            *pos += 1;
            s.push_str(&format!("<li>{}</li>", render_inline(ctx, text)));
        }
        s.push_str(&format!("</{tag}>"));
        s
    }
    let mut pos = 0usize;
    let first_level = items.first().map(|i| i.0).unwrap_or(1);
    render_level(ctx, items, &mut pos, first_level)
}

/// gallery / mapframe / poem / pre / syntaxhighlight 等の拡張タグ。
fn render_ext_tag(ctx: &RenderCtx, tag: &str, acc: &str) -> String {
    let gt = acc.find('>').unwrap_or(acc.len());
    let attrs = &acc[1 + tag.len()..gt];
    let close = format!("</{tag}>");
    let inner = acc[gt + 1..].strip_suffix(&close).unwrap_or(&acc[gt + 1..]);
    match tag {
        "gallery" => {
            let mut items = String::new();
            for line in inner.lines() {
                let line = line.trim();
                if line.is_empty() { continue; }
                let (filename, caption) = match line.split_once('|') {
                    Some((f, c)) => (f.trim(), c.trim()),
                    None => (line, ""),
                };
                let filename = filename
                    .trim_start_matches("ファイル:").trim_start_matches("File:");
                if let Some(f) = ctx.file(filename) {
                    items.push_str(&format!(
                        "<figure class=\"gallery-item\"><a href=\"/wiki/{}\">\
                         <img src=\"{}\" alt=\"{}\" loading=\"lazy\" /></a>\
                         <figcaption>{}</figcaption></figure>",
                        encode_uri_component(&format!("ファイル:{}", filename.replace(' ', "_"))),
                        esc_html(&f.url), esc_html(caption),
                        render_inline(ctx, caption)));
                }
            }
            format!("<div class=\"gallery\">{items}</div>")
        }
        "mapframe" => {
            let lat: f64 = ssr_attr(attrs, "latitude")
                .and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let lon: f64 = ssr_attr(attrs, "longitude")
                .and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let zoom: u32 = ssr_attr(attrs, "zoom")
                .and_then(|v| v.parse().ok()).unwrap_or(12);
            let width: u32 = ssr_attr(attrs, "width")
                .and_then(|v| v.parse().ok()).unwrap_or(400).clamp(200, 800);
            let height: u32 = ssr_attr(attrs, "height")
                .and_then(|v| v.parse().ok()).unwrap_or(300).clamp(150, 600);
            let text = ssr_attr(attrs, "text").unwrap_or_default();
            osm_map_html(lat, lon, zoom, width, height, "", &text, "none", ctx)
        }
        "poem" => format!("<div class=\"poem\">{}</div>",
            inner.lines().map(|l| render_inline(ctx, l.trim()))
                .collect::<Vec<_>>().join("<br />")),
        "pre" | "syntaxhighlight" | "source" => {
            format!("<pre>{}</pre>", plain_html(inner.trim_matches('\n')))
        }
        "timeline" => {
            // EasyTimeline簡易版: PlotData の from/till/text を年表の表として出す
            let mut rows = String::new();
            for line in inner.lines() {
                let line = line.trim();
                let field = |key: &str| -> Option<String> {
                    let start = line.find(key)? + key.len();
                    let rest = line[start..].trim_start();
                    if let Some(quoted) = rest.strip_prefix('"') {
                        quoted.split('"').next().map(|s| s.to_string())
                    } else {
                        rest.split_whitespace().next().map(|s| s.to_string())
                    }
                };
                let from = field("from:");
                let text = field("text:");
                if from.is_none() && text.is_none() { continue; }
                let when = match (from, field("till:")) {
                    (Some(f), Some(t)) if f != t => format!("{f} – {t}"),
                    (Some(f), _) => f,
                    _ => String::new(),
                };
                rows.push_str(&format!(
                    "<tr><th scope=\"row\" class=\"timeline-when\">{}</th><td>{}</td></tr>",
                    plain_html(&when), plain_html(&text.unwrap_or_default())));
            }
            if rows.is_empty() {
                format!("<pre>{}</pre>", plain_html(inner.trim()))
            } else {
                format!(
                    "<table class=\"wikitable timeline\"><caption>年表</caption>\
                     <thead><tr><th scope=\"col\">時代</th><th scope=\"col\">内容</th></tr></thead>\
                     <tbody>{rows}</tbody></table>")
            }
        }
        _ => render_inline(ctx, inner),
    }
}

/// wikitable描画（ctx版）。
fn ssr_parse_wikitable_ctx(ctx: &RenderCtx, lines: &[&str]) -> String {
    let mut caption: Option<String> = None;
    let mut rows: Vec<Vec<SsrCell>> = Vec::new();
    let mut cur: Vec<SsrCell> = Vec::new();
    for lt in lines {
        let lt = lt.trim();
        if lt.starts_with("|+") {
            caption = Some(lt[2..].trim().to_string());
        } else if lt.starts_with("|-") {
            if !cur.is_empty() { rows.push(std::mem::take(&mut cur)); }
        } else if lt.starts_with('!') {
            for c in lt[1..].split("!!") { cur.push(ssr_wiki_cell(c, true)); }
        } else if lt.starts_with('|') {
            for c in lt[1..].split("||") { cur.push(ssr_wiki_cell(c, false)); }
        } else if !lt.is_empty() {
            if let Some(last) = cur.last_mut() {
                last.text.push('\n');
                last.text.push_str(lt);
            }
        }
    }
    if !cur.is_empty() { rows.push(cur); }
    ssr_render_table_ctx(ctx, caption.as_deref(), &rows, &[])
}

fn ssr_render_table_ctx(ctx: &RenderCtx, caption: Option<&str>,
                        rows: &[Vec<SsrCell>], aligns: &[&str]) -> String {
    let mut html = String::from("<table class=\"wikitable\">");
    if let Some(cap) = caption {
        html.push_str(&format!("<caption>{}</caption>", render_inline(ctx, cap)));
    }
    html.push_str("<tbody>");
    for row in rows {
        html.push_str("<tr>");
        for (i, cell) in row.iter().enumerate() {
            let tag = if cell.header { "th" } else { "td" };
            let mut attrs = String::new();
            if cell.colspan > 1 { attrs.push_str(&format!(" colspan=\"{}\"", cell.colspan)); }
            if cell.rowspan > 1 { attrs.push_str(&format!(" rowspan=\"{}\"", cell.rowspan)); }
            if let Some(a) = aligns.get(i) {
                if !a.is_empty() { attrs.push_str(&format!(" style=\"text-align:{a}\"")); }
            }
            html.push_str(&format!("<{tag}{attrs}>{}</{tag}>",
                render_inline(ctx, cell.text.trim())));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    html
}

/// 派生インデックスから描画コンテキストを作る（Arc共有のみで安い）。
fn render_ctx_for(derived: &Derived, lang: &str, title: &str, files: Vec<SsrFile>)
    -> RenderCtx {
    RenderCtx {
        title: title.to_string(),
        lang: lang.to_string(),
        files,
        known: derived.known_for(lang),
        templates: derived.templates.clone(),
        refs: Vec::new(),
        depth: 0,
    }
}

/// Markdown脚注定義 [^id]: 本文 を <ref> 形式へ変換する。
fn convert_footnote_defs(body: &str) -> String {
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut kept: Vec<String> = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with("[^") {
            if let Some(close) = t.find("]:") {
                let id = &t[2..close];
                defs.insert(id.to_string(), t[close + 2..].trim().to_string());
                continue;
            }
        }
        kept.push(line.to_string());
    }
    if defs.is_empty() { return body.to_string(); }
    let mut out = kept.join("\n");
    for (id, text) in &defs {
        out = out.replace(&format!("[^{id}]"),
            &format!("<ref name=\"fn-{id}\">{text}</ref>"));
    }
    out
}

/// 本文のみの描画（renderWikitext / 旧版表示用）。
fn render_body_only(ctx: &RenderCtx, body: &str) -> String {
    let (main, tail) = render_body_split(ctx, body);
    format!("{}{}{}{}", main, tail.related, tail.references, tail.navboxes)
}

/// 本文のみの描画を本編と末尾（関連項目・出典・Navbox）に分ける。
/// {{reflist}} が無い記事では脚注一覧を出典節として末尾に自動追加する。
fn render_body_split(ctx: &RenderCtx, body: &str) -> (String, TailParts) {
    let converted = convert_footnote_defs(body);
    let (marked, refs) = ssr_extract_refs(&converted);
    let mut ctx = ctx.clone();
    ctx.refs = refs;
    let (main, mut tail) = render_blocks_split(&ctx, &marked);
    if !ctx.refs.is_empty()
        && !tail.references.contains("class=\"references\"") {
        if tail.references.is_empty() {
            let heading = if ctx.lang == "ja" { "出典" } else { "References" };
            tail.references.push_str(&format!(
                "<h2 id=\"{heading}\"><span class=\"mw-headline\">{heading}</span>\
                 <span class=\"mw-editsection\">[<a href=\"/wiki/{}\" \
                 title=\"参加方法\">編集</a>]</span></h2>",
                encode_uri_component("特別:参加方法")));
        }
        tail.references.push_str(&references_html(&ctx));
    }
    (main, tail)
}


/// テンプレート {{...}} を入れ子ごと取り除く。
fn strip_templates(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        match rest.find("{{") {
            None => { out.push_str(rest); break; }
            Some(start) => {
                out.push_str(&rest[..start]);
                match ssr_template_end(&rest[start..]) {
                    Some(end) => rest = &rest[start + end..],
                    None => break,
                }
            }
        }
    }
    out
}

/// 本文自身に導入部（最初の見出しより前の地の文）があるか。
/// ある記事では要約リードを前置すると導入部が二重になるため出さない。
fn body_has_own_lead(body: &str) -> bool {
    let mut head = String::new();
    for line in body.lines() {
        let t = line.trim();
        if parse_heading(t).is_some() { break; }
        head.push_str(line);
        head.push('\n');
    }
    let mut text = strip_templates(&head);
    // ファイル・カテゴリ埋め込み [[...]] を除く（通常リンクはラベルが残る）
    loop {
        let Some(start) = text.find("[[") else { break };
        let Some(rel_end) = text[start..].find("]]") else { break };
        let inner = text[start + 2..start + rel_end].to_string();
        let label = if inner.starts_with("ファイル:") || inner.starts_with("File:")
            || inner.starts_with("画像:") || inner.starts_with("カテゴリ:")
            || inner.starts_with("Category:") {
            String::new()
        } else {
            inner.rsplit('|').next().unwrap_or("").to_string()
        };
        text.replace_range(start..start + rel_end + 2, &label);
    }
    text.chars().filter(|c| c.is_alphanumeric()).count() >= 20
}

/// 冒頭の帽子テンプレートを切り出す（要約リードより前に出すため）。
fn split_leading_hatnotes(body: &str) -> (Vec<String>, String) {
    let mut inners = Vec::new();
    let mut rest = body.trim_start();
    loop {
        if !rest.starts_with("{{") { break; }
        let Some(end) = ssr_template_end(rest) else { break };
        let inner = &rest[2..end - 2];
        let name = canonical_template(
            ssr_split_template_parts(inner).first().map(|s| s.trim()).unwrap_or(""));
        if !HATNOTE_TEMPLATES.contains(&name.as_str()) { break; }
        inners.push(inner.to_string());
        rest = rest[end..].trim_start();
    }
    (inners, rest.to_string())
}

/// Infobox画像と同一ファイルの単独thumb埋め込み行を取り除く。
/// 生成記事では Infobox の画像= と本文 [[ファイル:...|thumb|...]] に
/// 同じ画像が二重に書かれ、画像とキャプションが2回表示されていた。
fn dedupe_infobox_thumb(body: &str) -> String {
    let mut infobox_imgs: Vec<String> = Vec::new();
    for key in ["画像=", "image=", "国旗=", "画像2=", "image2="] {
        let mut rest = body;
        while let Some(pos) = rest.find(key) {
            let after = &rest[pos + key.len()..];
            let end = after.find(|c| c == '|' || c == '}' || c == '\n')
                .unwrap_or(after.len());
            let name = after[..end].trim().to_string();
            if !name.is_empty() { infobox_imgs.push(name); }
            rest = after;
        }
    }
    if infobox_imgs.is_empty() { return body.to_string(); }
    body.lines().filter(|line| {
        let t = line.trim();
        for prefix in ["[[ファイル:", "[[File:", "[[画像:"] {
            if let Some(after) = t.strip_prefix(prefix) {
                let name = after.split(|c| c == '|' || c == ']')
                    .next().unwrap_or("").trim();
                if infobox_imgs.iter().any(|f| f == name) && t.ends_with("]]") {
                    return false;
                }
            }
        }
        true
    }).collect::<Vec<_>>().join("\n")
}

/// 記事フラグメント（要約リード＋本文＋末尾UI一式）。
/// SSR初期表示と記事APIの html はこれをそのまま使う（描画一本化）。
fn render_article_fragment(ctx: &RenderCtx, summary: &str, body: &str,
                           page_type: &str, categories: &[String],
                           footer: &SsrFooter, category_html: &str) -> String {
    let mut html = String::new();
    let embedded = |f: &SsrFile| {
        body.contains(&format!("[[ファイル:{}", f.filename))
            || body.contains(&format!("[[File:{}", f.filename))
            || body.contains(&format!("画像={}", f.filename))
            || body.contains(&format!("image={}", f.filename))
            || body.contains(&format!("国旗={}", f.filename))
    };
    // 帽子は記事の一番上（要約リード・Infoboxより前）
    let (hatnotes, body_rest) = split_leading_hatnotes(body);
    for inner in &hatnotes {
        html.push_str(&render_template(ctx, inner, true));
    }
    let body_deduped = dedupe_infobox_thumb(&body_rest);
    // Infoboxフォールバック（placement=infobox のファイルのみで本文にInfoboxが無い場合）
    let has_infobox_template = body.to_lowercase().contains("{{infobox")
        || body.contains("{{基礎情報");
    if !has_infobox_template {
        for f in ctx.files.iter().filter(|f| f.placement == "infobox" && !embedded(f)) {
            html.push_str(&format!(
                "<table class=\"infobox\"><tbody>\
                 <tr><th colspan=\"2\" class=\"infobox-title\">{}</th></tr>\
                 <tr><td colspan=\"2\" class=\"infobox-image\">\
                 <a href=\"/wiki/{}\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\" /></a>",
                esc_html(&ctx.title),
                encode_uri_component(&format!("ファイル:{}", f.filename.replace(' ', "_"))),
                esc_html(&f.url), esc_html(&f.caption)));
            if !f.caption.is_empty() && f.caption.trim() != ctx.title.trim() {
                html.push_str(&format!(
                    "<div class=\"infobox-caption\">{}</div>",
                    render_inline(ctx, &f.caption)));
            }
            html.push_str("</td></tr></tbody></table>");
        }
    }
    // 要約リード。本文自身に導入部がある記事では前置すると
    // 導入部が二重になる（主語重複「○○は、○○は、…」）ため出さない。
    if !summary.trim().is_empty() && !body_has_own_lead(body) {
        let summary = summary.trim();
        if summary.starts_with(ctx.title.trim()) {
            html.push_str(&format!(
                "<p class=\"lead\">{}</p>", render_inline(ctx, summary)));
        } else if ctx.lang == "ja" {
            html.push_str(&format!(
                "<p class=\"lead\"><strong>{}</strong>は、{}</p>",
                esc_html(&ctx.title), render_inline(ctx, summary)));
        } else {
            html.push_str(&format!(
                "<p class=\"lead\"><strong>{}</strong> — {}</p>",
                esc_html(&ctx.title), render_inline(ctx, summary)));
        }
    }
    if !category_html.is_empty() {
        html.push_str(category_html);
    }
    // サムネイル（本文に埋め込まれていないもの）
    for f in ctx.files.iter().filter(|f| f.placement == "thumb" && !embedded(f)) {
        html.push_str(&format!(
            "<figure class=\"thumb tright\" style=\"width:248px\">\
             <a href=\"/wiki/{}\"><img src=\"{}\" alt=\"{}\" width=\"240\" loading=\"lazy\" decoding=\"async\" /></a>\
             <figcaption>{}</figcaption></figure>",
            encode_uri_component(&format!("ファイル:{}", f.filename.replace(' ', "_"))),
            esc_html(&f.url), esc_html(&f.caption),
            render_inline(ctx, &f.caption)));
    }
    // 本文（末尾の関連項目・出典・Navboxは切り分けて後段で正しい順序に置く）
    let (body_main, tail) = render_body_split(ctx, &body_deduped);
    html.push_str(&body_main);
    html.push_str("<div class=\"clear-both\"></div>");
    // ギャラリー
    let gallery: Vec<&SsrFile> = ctx.files.iter()
        .filter(|f| f.placement == "gallery" && !embedded(f)).collect();
    if !gallery.is_empty() {
        let heading = if ctx.lang == "ja" { "ギャラリー" } else { "Gallery" };
        html.push_str(&format!("<h2>{heading}</h2><div class=\"gallery\">"));
        for f in gallery {
            html.push_str(&format!(
                "<figure class=\"gallery-item\"><a href=\"/wiki/{}\">\
                 <img src=\"{}\" alt=\"{}\" loading=\"lazy\" /></a>\
                 <figcaption>{}</figcaption></figure>",
                encode_uri_component(&format!("ファイル:{}", f.filename.replace(' ', "_"))),
                esc_html(&f.url), esc_html(&f.caption),
                render_inline(ctx, &f.caption)));
        }
        html.push_str("</div>");
    }
    // スタブ告知
    let body_len = body.chars().count();
    if ctx.lang == "ja" && page_type == "article" && body_len < 900
        && !ssr_has_stub_template(body) {
        html.push_str(&ambox_html(ctx, "stub", &format!(
            "この項目は**書きかけ**です（本文{body_len}文字）。加筆・訂正できるMuseは[[特別:参加方法|参加方法]]を参照してください。")));
    }
    // 被リンク一覧は記事末尾に出さない（Wikipedia同様、特別:リンク元で見る）
    // 末尾順序（Wikipedia形式）: 関連項目→出典→Navboxテンプレート→カテゴリ
    if !tail.related.is_empty() {
        html.push_str(&tail.related);
    } else if !footer.related.is_empty() {
        let heading = if ctx.lang == "ja" { "関連項目" } else { "See also" };
        html.push_str(&format!("<h2>{heading}</h2><ul class=\"category-columns\">"));
        for t in footer.related.iter().take(10) {
            html.push_str(&format!("<li>{}</li>", ssr_wiki_link(t)));
        }
        html.push_str("</ul>");
    }
    html.push_str(&tail.references);
    html.push_str(&tail.navboxes);
    // カテゴリNavbox
    for (cat, members) in &footer.navboxes {
        if members.is_empty() { continue; }
        let cat_url = format!("/wiki/{}", encode_uri_component(
            &format!("カテゴリ:{}", cat.replace(' ', "_"))));
        let join_url = format!("/wiki/{}", encode_uri_component("特別:参加方法"));
        // 自動生成Navboxは巨大化しやすいので、表示は先頭40件まで・
        // 20件超は初期折りたたみ（全件はカテゴリページで見る）。
        let collapsed = members.len() > 20;
        html.push_str(&format!(
            "<nav class=\"ssr-navbox\"{} aria-label=\"{}の関連記事\">\
             <p class=\"ssr-navbox-head\"><span class=\"ssr-navbox-navbar\">\
             <a href=\"{cat_url}\">表</a>・<a href=\"{cat_url}\">話</a>・\
             <a href=\"{join_url}\">編</a>・<a href=\"{cat_url}\">歴</a></span>\
             <a class=\"ssr-navbox-title\" href=\"{cat_url}\">{}</a>\
             <button type=\"button\" class=\"ssr-navbox-toggle\" aria-expanded=\"{}\">{}</button></p>",
            if collapsed { " data-collapsed=\"1\"" } else { "" },
            esc_html(cat), esc_html(cat),
            if collapsed { "false" } else { "true" },
            if collapsed { "[表示]" } else { "[隠す]" }));
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (t, sk) in members.iter().take(40) {
            let label = ssr_initial_label(if sk.trim().is_empty() { t } else { sk });
            match groups.iter_mut().find(|(l, _)| *l == label) {
                Some((_, list)) => list.push(t.clone()),
                None => groups.push((label, vec![t.clone()])),
            }
        }
        html.push_str(if collapsed { "<table hidden><tbody>" } else { "<table><tbody>" });
        if groups.len() > 1 {
            for (label, list) in &groups {
                let links = list.iter().map(|t| ssr_wiki_link(t))
                    .collect::<Vec<_>>().join("<span class=\"ssr-navbox-sep\">・</span>");
                html.push_str(&format!(
                    "<tr><th scope=\"row\">{}</th><td>{links}</td></tr>",
                    esc_html(label)));
            }
        } else if let Some((_, list)) = groups.first() {
            let links = list.iter().map(|t| ssr_wiki_link(t))
                .collect::<Vec<_>>().join("<span class=\"ssr-navbox-sep\">・</span>");
            html.push_str(&format!("<tr><td>{links}</td></tr>"));
        }
        if members.len() > 40 {
            let more = if ctx.lang == "ja" {
                format!("カテゴリ:{}で全{}件を見る", cat, members.len())
            } else { format!("See all {} pages in category:{}", members.len(), cat) };
            html.push_str(&format!(
                "<tr><td colspan=\"2\"><a href=\"{cat_url}\">{}</a></td></tr>",
                esc_html(&more)));
        }
        html.push_str("</tbody></table></nav>");
    }
    // 最終更新
    if !footer.last_updated.trim().is_empty() {
        html.push_str(&format!(
            "<p class=\"ssr-last-updated\">{}</p>", esc_html(&footer.last_updated)));
    }
    // カテゴリ行
    let mut cats: Vec<&str> = Vec::new();
    for c in categories {
        let c = c.trim();
        if !c.is_empty() && !cats.contains(&c) { cats.push(c); }
    }
    if !cats.is_empty() {
        let label = if ctx.lang == "ja" { "カテゴリ" } else { "Categories" };
        let links = cats.iter().map(|c| format!(
            "<a href=\"/wiki/{}\">{}</a>",
            encode_uri_component(&format!("カテゴリ:{}", c.replace(' ', "_"))),
            esc_html(c))).collect::<Vec<_>>().join(" | ");
        html.push_str(&format!(
            "<div id=\"catlinks\" class=\"catlinks\"><p>{label}: {links}</p></div>"));
    }
    html
}

/// 派生インデックスから末尾UI（被リンク・Navbox・関連項目）を作る。
/// 従来は毎リクエスト全記事 extract_links＋カテゴリ全件走査だった。
fn footer_from_derived(derived: &Derived, art: &Art, last_updated: String) -> SsrFooter {
    let mut f = SsrFooter { last_updated, ..Default::default() };
    f.incoming = derived.incoming_titles.get(&art.title)
        .map(|v| v.iter().filter(|(id, _)| *id != art.id)
            .map(|(_, t)| t.clone()).collect())
        .unwrap_or_default();
    // 関連項目の候補は「共有カテゴリ数が多い順→小さいカテゴリで共有する順」。
    // 以前はカテゴリ順に全件並べていたため、「文化」のような大きな
    // カテゴリの無関係な記事（アニメ・イスラム教等）が先頭に来ていた。
    let mut related_score: HashMap<String, (usize, usize)> = HashMap::new();
    for (cat, _) in &art.categories {
        let mut members: Vec<(String, String)> = derived.cat_members
            .get(&(art.language.clone(), cat.to_lowercase()))
            .map(|list| list.iter()
                .filter(|m| m.exact_cat == *cat && m.page_type != "redirect" && !m.is_cat_page)
                .map(|m| (m.title.clone(), m.art_sort_key.clone())).collect())
            .unwrap_or_default();
        members.sort();
        let cat_size = members.len();
        for (t, _) in &members {
            if t != &art.title {
                let e = related_score.entry(t.clone())
                    .or_insert((0, usize::MAX));
                e.0 += 1;
                e.1 = e.1.min(cat_size);
            }
        }
        if !members.is_empty() {
            f.navboxes.push((cat.clone(), members));
        }
    }
    let mut related: Vec<(String, usize, usize)> = related_score.into_iter()
        .map(|(t, (shared, min_size))| (t, shared, min_size)).collect();
    related.sort_by(|a, b| b.1.cmp(&a.1)
        .then(a.2.cmp(&b.2)).then(a.0.cmp(&b.0)));
    f.related = related.into_iter().map(|(t, ..)| t).collect();
    f
}

fn last_updated_text(lang: &str, updated: DateTime<Utc>, author: &str, version: i32)
    -> String {
    if lang == "ja" {
        let jst = updated + chrono::Duration::hours(9);
        let dow = ["日", "月", "火", "水", "木", "金", "土"]
            [jst.format("%w").to_string().parse::<usize>().unwrap_or(0) % 7];
        format!("最終更新 {} ({dow}) {} （{author} ・ 版{version}）",
            jst.format("%Y年%-m月%-d日"), jst.format("%H:%M"))
    } else {
        format!("Last updated {} ({author} · version {version})",
            updated.format("%Y-%m-%d %H:%M UTC"))
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;

    fn ctx() -> RenderCtx {
        let mut known = HashSet::new();
        known.insert(norm_link_key("東京"));
        RenderCtx {
            title: "テスト".into(), lang: "ja".into(),
            files: Vec::new(), known: Arc::new(known),
            templates: Arc::new(HashMap::new()), refs: Vec::new(), depth: 0,
        }
    }

    #[test]
    fn markdown_heading_is_not_list() {
        let html = render_blocks(&ctx(), "## 位置づけ\n\n本文。\n\n## 関係\n\n本文2。");
        assert!(html.contains("<h2"), "{html}");
        assert!(!html.contains("<ol>"), "{html}");
    }

    #[test]
    fn wiki_heading_and_hatnote() {
        let html = render_blocks(&ctx(),
            "{{hatnote|案内文}}\n\n== 概要 ==\n\n'''テスト'''は[[東京]]と[[未作成記事]]。");
        assert!(html.contains("class=\"hatnote\""), "{html}");
        assert!(html.contains("<h2"), "{html}");
        assert!(html.contains("<strong>テスト</strong>"), "{html}");
        assert!(html.contains("class=\"new\""), "{html}");
    }

    #[test]
    fn entity_escaped_emphasis_renders() {
        // インポート時に &apos; へエスケープされた太字・斜体・太字斜体も描画する。
        let html = render_blocks(&ctx(),
            "&apos;&apos;&apos;iOS&apos;&apos;&apos;は、&apos;&apos;斜体&apos;&apos;と\
             &apos;&apos;&apos;&apos;&apos;太字斜体&apos;&apos;&apos;&apos;&apos;を含む。\
             don&apos;t のような単独のアポストロフィはそのまま。");
        assert!(html.contains("<strong>iOS</strong>"), "{html}");
        assert!(html.contains("<em>斜体</em>"), "{html}");
        assert!(html.contains("<strong><em>太字斜体</em></strong>"), "{html}");
        assert!(html.contains("don't"), "{html}");
        assert!(!html.contains("&apos;"), "{html}");
        assert!(!html.contains("'''"), "{html}");
    }

    #[test]
    fn military_conflict_infobox_matches_honke() {
        // 本家 ja Template:Infobox Military Conflict: partof全幅行、時/場所/結果、
        // 衝突した勢力・指揮官・戦力・被害者数の帯＋2列対比
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=リュッツェンの戦い|partof=三十年戦争中|date=1632年|place=リュッツェン|result=スウェーデンの勝利|combatant1=スウェーデン|combatant2=神聖ローマ帝国|commander1=グスタフ|commander2=ヴァレンシュタイン|strength1=19,000|strength2=17,000|casualties1=死亡3,400|casualties2=死傷3,000}}\n\n本文。");
        assert!(html.contains("infobox-military"), "{html}");
        assert!(html.contains("infobox-subheader"), "{html}");
        assert!(html.contains("三十年戦争中"), "{html}");
        for label in ["時", "場所", "結果", "衝突した勢力", "指揮官", "戦力", "被害者数"] {
            assert!(html.contains(label), "{label}: {html}");
        }
        // 対比列が同じ行に並ぶ（旧バグ: 同じラベルの行が2つ）
        assert!(html.contains("<td class=\"infobox-col\">スウェーデン</td><td class=\"infobox-col\">神聖ローマ帝国</td>"), "{html}");
        assert!(!html.contains("交戦勢力"), "{html}");
        assert!(!html.contains("年月日"), "{html}");
        // 旧形式（交戦勢力=A 対 B）も分解されて対比になる
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|期間=1904年|交戦勢力=日本 対 ロシア帝国|結果=日本の勝利}}\n\n本文。");
        assert!(html.contains("<td class=\"infobox-col\">日本</td><td class=\"infobox-col\">ロシア帝国</td>"), "{html}");
    }

    #[test]
    fn country_infobox_structure_and_emblems() {
        // 本家 基礎情報 国: 国旗+国章横並び、政府/面積/人口の帯、統計行
        let mut c = ctx();
        c.title = "日本".into();
        c.files = vec![
            SsrFile { filename: "Flag of Japan.svg".into(), caption: "".into(),
                url: "/blobs/flag.svg".into(), width: None, height: None,
                placement: "infobox".into() },
            SsrFile { filename: "Imperial Seal.svg".into(), caption: "".into(),
                url: "/blobs/seal.svg".into(), width: None, height: None,
                placement: "infobox".into() },
        ];
        let html = render_blocks(&c,
            "{{基礎情報 国|日本語国名=日本国|国旗画像=Flag of Japan.svg|国章画像=[[File:Imperial Seal.svg|85px|菊]]|国章リンク=[[日本の国章|国章（慣例上）]]|公用語=日本語|首都=[[東京]]|元首等肩書=[[天皇]]|元首等氏名=徳仁|首相等肩書=内閣総理大臣|首相等氏名=高市早苗|面積順位=62|面積値=377,975.64|水面積率=0.8|人口統計年=2025|人口順位=12|人口値=1億2326万8000|人口密度値=333.7|通貨=円}}\n\n本文。");
        assert!(html.contains("infobox-emblems"), "{html}");
        assert_eq!(html.matches("infobox-emblem\"").count(), 2, "{html}");
        assert!(html.contains("width=\"125\""), "{html}");
        assert!(html.contains("width=\"85\""), "{html}");
        assert!(html.contains("国章（慣例上）"), "{html}");
        for header in ["政府", "面積", "人口"] {
            assert!(html.contains(&format!(
                "<th colspan=\"2\" class=\"infobox-header\">{header}</th>")), "{header}: {html}");
        }
        assert!(html.contains("<th scope=\"row\">天皇</th><td>徳仁</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">内閣総理大臣</th><td>高市早苗</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">統計</th><td>377,975.64km²（62位）</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">水面積率</th><td>0.8%</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">統計（2025年）</th><td>1億2326万8000人（12位）</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">人口密度</th><td>333.7人/km²</td>"), "{html}");
        // 政府帯は面積帯より前、面積帯は人口帯より前
        let pos = |n: &str| html.find(n).unwrap();
        assert!(pos(">政府<") < pos(">面積<") && pos(">面積<") < pos(">人口<"), "{html}");
        assert!(!html.contains("面積値"), "{html}");
        assert!(!html.contains("元首等肩書"), "{html}");
    }

    #[test]
    fn prefecture_infobox_structure() {
        let mut c = ctx();
        c.title = "東京都".into();
        let html = render_blocks(&c,
            "{{基礎情報 都道府県|都道府県名=東京都|区分=都|面積=2,199.94km²|人口=14,295,440人|人口密度=6,498人/km²|知事=小池百合子|所在地=新宿区}}\n\n本文。");
        assert!(html.contains(">面積<"), "{html}");
        assert!(html.contains(">人口<"), "{html}");
        assert!(html.contains(">東京都庁<"), "{html}");
        assert!(html.contains("<th scope=\"row\">統計</th><td>2,199.94km²</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">知事</th><td>小池百合子</td>"), "{html}");
    }

    #[test]
    fn taxobox_and_language_colors() {
        // 生物: 界別色（動物界 rgb(235,235,210)、植物界 rgb(180,250,180)、菌界 rgb(145,250,250)）
        let html = render_blocks(&ctx(),
            "{{生物分類表|界=[[動物界]]|門=脊索動物門|学名=Homo sapiens}}\n\n本文。");
        assert!(html.contains("--infobox-tint:rgb(235,235,210)"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox生物|界=植物界|門=被子植物門}}\n\n本文。");
        assert!(html.contains("--infobox-tint:rgb(180,250,180)"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox生物|regnum=Fungi|phylum=担子菌門}}\n\n本文。");
        assert!(html.contains("--infobox-tint:rgb(145,250,250)"), "{html}");
        // 言語: familycolor 語族色＋fam階段
        let html = render_blocks(&ctx(),
            "{{Infobox language|name=英語|familycolor=Indo-European|fam2=ゲルマン語派|fam3=西ゲルマン語群|states=イギリス|speakers=3億人}}\n\n本文。");
        assert!(html.contains("--infobox-tint:#c9ffd9"), "{html}");
        assert!(html.contains("言語系統"), "{html}");
        assert!(html.contains("ゲルマン語派"), "{html}");
        assert!(!html.contains("familycolor"), "{html}");
        assert!(!html.contains("fam2"), "{html}");
        // 日本語語族名でも判定できる
        let html = render_blocks(&ctx(),
            "{{Infobox言語|名前=日本語|語族=孤立した言語|話者数=1億人}}\n\n本文。");
        assert!(html.contains("--infobox-tint:#dddddd"), "{html}");
    }

    #[test]
    fn station_and_route_color_bands() {
        // 駅情報: 社色がタイトル帯、文字色と対
        let html = render_blocks(&ctx(),
            "{{駅情報|社色=#f77321|文字色=#fff|駅名=清水駅|所属路線=東海道本線|所在地=静岡市|駅構造=地上駅|ホーム=1面2線|開業年月日=1889年}}\n\n本文。");
        assert!(html.contains("infobox-title-band"), "{html}");
        assert!(html.contains("background:#f77321;color:#fff"), "{html}");
        assert!(html.contains("<th scope=\"row\">所属路線</th>"), "{html}");
        assert!(!html.contains("社色"), "{html}");
        // 社色と路線色が両方あれば路線色帯が別行
        let html = render_blocks(&ctx(),
            "{{Infobox駅|社色=#008000|路線色=#ff0000|駅名=テスト駅}}\n\n本文。");
        assert!(html.contains("infobox-colorband\" style=\"background:#ff0000\""), "{html}");
        // 路線: 上下に路線色帯
        let html = render_blocks(&ctx(),
            "{{Infobox鉄道路線|路線名=山手線|路線色=#80c241|起点=東京駅|終点=東京駅}}\n\n本文。");
        assert_eq!(html.matches("infobox-colorband").count(), 2, "{html}");
        // 不正な色指定は style へ入れない
        let html = render_blocks(&ctx(),
            "{{駅情報|社色=red;position:fixed|駅名=悪意駅}}\n\n本文。");
        assert!(!html.contains("position:fixed"), "{html}");
    }

    #[test]
    fn chembox_and_animanga_modules() {
        // Chembox Sectionモジュール: 識別情報/性質/危険性の帯＋ラベル変換
        let html = render_blocks(&ctx(),
            "{{Chembox|IUPACName=Azane|Section1={{Chembox Identifiers|CASNo=7664-41-7|PubChem=222}}|Section2={{Chembox Properties|Formula=NH3|MolarMass=17.031 g/mol|Density=0.86 kg/m3}}|Section3={{Chembox Hazards|MainHazards=有毒|FlashPt=可燃性ガス}}}}\n\n本文。");
        for header in ["識別情報", "性質", "危険性"] {
            assert!(html.contains(&format!(
                "<th colspan=\"2\" class=\"infobox-header\">{header}</th>")), "{header}: {html}");
        }
        assert!(html.contains("<th scope=\"row\">IUPAC名</th><td>Azane</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">CAS登録番号</th><td>7664-41-7</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">化学式</th><td>NH3</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">モル質量</th>"), "{html}");
        assert!(!html.contains("Section1"), "{html}");
        assert!(!html.contains("Chembox Identifiers"), "{html}");
        // 平坦形式も節へ振り分ける
        let html = render_blocks(&ctx(),
            "{{Infobox化学物質|CASNo=7732-18-5|Formula=H2O|BoilingPt=100°C}}\n\n本文。");
        assert!(html.contains(">識別情報<"), "{html}");
        assert!(html.contains(">性質<"), "{html}");
        // animangaモジュール: Header＋Manga＋Anime＋Footer
        let html = render_blocks(&ctx(),
            "{{Infobox animanga/Header|name=テスト作品|genre=少年漫画|creator=作者A}}\n{{Infobox animanga/Manga|author=作者A|publisher=出版社|magazine=週刊誌|demographic=少年|volumes=10巻}}\n{{Infobox animanga/Anime|director=監督B|studio=制作会社|episodes=12話}}\n{{Infobox animanga/Footer}}\n\n本文。");
        assert!(html.contains("infobox-module"), "{html}");
        assert!(html.contains(">テスト作品<"), "{html}");
        assert!(html.contains(">漫画<"), "{html}");
        assert!(html.contains(">アニメ<"), "{html}");
        assert!(html.contains("出版社"), "{html}");
        assert!(!html.contains("animanga"), "{html}");
    }

    #[test]
    fn military_map_and_coordinates() {
        // map_type＋coordinates: Infobox内に位置図、場所行に座標
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=テストの戦い|date=1600年|place=関ヶ原|coordinates={{coord|35|22|N|136|28|E|display=inline,title}}|map_type=日本|map_caption=日本における位置|result=勝利|combatant1=A|combatant2=B}}\n\n本文。");
        assert!(html.contains("infobox-map"), "{html}");
        assert!(html.contains("tile.openstreetmap.de/6/"), "{html}");
        assert!(html.contains("日本における位置"), "{html}");
        assert!(html.contains("関ヶ原"), "{html}");
        assert!(html.contains("北緯35"), "{html}");
        assert!(!html.contains("map_type"), "{html}");
        assert!(!html.contains("coordinates"), "{html}");
        // 座標なし・map_typeのみ: キャプション行として残す
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=X|map_type=Scotland|combatant1=A|combatant2=B}}\n\n本文。");
        assert!(html.contains("Scotlandにおける位置"), "{html}");
        assert!(!html.contains("tile.openstreetmap"), "{html}");
    }

    #[test]
    fn humor_templates() {
        let html = render_blocks(&ctx(),
            "{{嘘記事}}\n\n{{ユーモア格付け|A|よくできている}}\n\n'''架空の何か'''は存在しない。");
        assert!(html.contains("ambox-humor"), "{html}");
        assert!(html.contains("この記事は嘘（パロディ）です"), "{html}");
        assert!(html.contains("ユーモア格付け"), "{html}");
        assert!(!html.contains("{{嘘記事}}"), "{html}");
        assert!(!html.contains("Template:ユーモア格付け"), "{html}");
    }

    #[test]
    fn template_doc_does_not_leak_into_article() {
        // {{tl|名前}} はリンク表示になり、Template:tl の生テキストにならない
        let html = render_blocks(&ctx(),
            "別名として{{tl|アンサイクロペディア}}、格付けには{{tl|ユーモア格付け}}を使う。");
        assert!(html.contains("{{アンサイクロペディア}}"), "{html}");
        assert!(html.contains("{{ユーモア格付け}}"), "{html}");
        assert!(!html.contains("Template:tl"), "{html}");
        // ユーザーテンプレートの説明文（noinclude）は展開先へ混入しない
        let mut c = ctx();
        let mut templates = HashMap::new();
        templates.insert("説明付き".to_string(),
            "<includeonly>告知本体</includeonly><noinclude>使い方の説明文</noinclude>".to_string());
        templates.insert("only付き".to_string(),
            "説明文<onlyinclude>本体だけ</onlyinclude>末尾の説明".to_string());
        c.templates = Arc::new(templates);
        let html = render_blocks(&c, "{{説明付き}}\n\n{{only付き}}\n\n本文。");
        assert!(html.contains("告知本体"), "{html}");
        assert!(html.contains("本体だけ"), "{html}");
        assert!(!html.contains("使い方の説明文"), "{html}");
        assert!(!html.contains("末尾の説明"), "{html}");
        // テンプレート自ページでは説明文が出て、includeonly は隠れる
        let html = render_blocks(&ctx(),
            "<includeonly>告知本体</includeonly><noinclude>\n== 使い方 ==\n説明文。\n</noinclude>");
        assert!(html.contains("説明文"), "{html}");
        assert!(html.contains("<h2"), "{html}");
        assert!(!html.contains("告知本体"), "{html}");
    }

    #[test]
    fn infobox_and_timeline_graph_map() {
        let html = render_blocks(&ctx(),
            "{{Infobox都市|title=東京|人口=約1400万人}}\n\n{{Timeline|data=1868:改称;1943:都制}}\n\n{{Graph|type=bar|data=A:3;B:5}}\n\n{{Location map|lat=35.68|lon=139.69|label=東京}}");
        assert!(html.contains("infobox-title"), "{html}");
        // 年表は表形式（時代｜内容の2列 wikitable）
        assert!(html.contains("class=\"wikitable timeline\""), "{html}");
        assert!(html.contains("<th scope=\"col\">時代</th><th scope=\"col\">内容</th>"), "{html}");
        assert!(html.contains(
            "<th scope=\"row\" class=\"timeline-when\">1868</th><td>改称</td>"), "{html}");
        assert!(!html.contains("<figure class=\"timeline\""), "{html}");
        assert!(html.contains("<svg"), "{html}");
        // Graph SVGは実寸付き（本文幅へ拡大して数値が巨大化しない）で、
        // ラベル色は固定の黒にしない（ダークモードで同化する）。
        assert!(html.contains("width=\"420\" height=\"240\""), "{html}");
        assert!(!html.contains("#202122"), "{html}");
        assert!(html.contains("tile.openstreetmap.de"), "{html}");
        assert!(html.contains("OpenStreetMap contributors"), "{html}");
    }

    #[test]
    fn location_map_default_zoom_is_region() {
        // zoom/type/span未指定（国記事の典型）は町レベル(9)ではなく地域(6)。
        let html = render_blocks(&ctx(),
            "{{Location map|lat=35.0|lon=105.0|label=中国|caption=中国の位置}}");
        assert!(html.contains("tile.openstreetmap.de/6/"), "{html}");
        assert!(html.contains("#map=6/"), "{html}");
        // span指定時は従来どおりspanから決まる（span=0.8 → zoom 10）。
        let html = render_blocks(&ctx(),
            "{{Location map|lat=35.68|lon=139.69|span=0.8|label=東京}}");
        assert!(html.contains("tile.openstreetmap.de/10/"), "{html}");
    }

    #[test]
    fn navbox_capped_and_collapsed() {
        let members: Vec<(String, String)> = (0..60)
            .map(|i| (format!("記事{i}"), format!("きじ{i}"))).collect();
        let footer = SsrFooter {
            navboxes: vec![("技術".into(), members)],
            ..Default::default()
        };
        let html = render_article_fragment(&ctx(), "", "本文。", "article",
            &["技術".into()], &footer, "");
        assert!(html.contains("data-collapsed=\"1\""), "{html}");
        assert!(html.contains("<table hidden>"), "{html}");
        assert!(html.contains("カテゴリ:技術で全60件を見る"), "{html}");
        assert!(!html.contains("記事59"), "{html}");
    }

    #[test]
    fn no_duplicate_lead_hatnote_or_infobox_image() {
        // マリー・キュリー記事型: 要約リード前置で導入部が二重になり、
        // 帽子が導入部の後ろ、Infobox画像とthumbで画像が2回出ていた。
        let mut c = ctx();
        c.title = "マリー・キュリー".into();
        c.files = vec![SsrFile {
            filename: "肖像.jpg".into(), caption: "マリー・キュリー".into(),
            url: "/blobs/files/肖像.jpg".into(), width: None, height: None,
            placement: "infobox".into(),
        }];
        let body = "{{hatnote|この記事はマリー・キュリーについて述べる。}}\n\
            {{Infobox人物|名前=マリー・キュリー|画像=肖像.jpg|説明=マリー・キュリー|職業=物理学者}}\n\
            '''マリー・キュリー'''（1867年–1934年）は、物理学者・化学者である。放射能研究で知られる人物である。\n\n\
            [[ファイル:肖像.jpg|thumb|マリー・キュリー（Henri Manuel、Public domain）]]\n\n\
            ==生涯==\n本文。";
        let html = render_article_fragment(&c,
            "マリー・キュリー（1867年–1934年）は、物理学者・化学者である。",
            body, "article", &[], &SsrFooter::default(), "");
        assert!(!html.contains("class=\"lead\""), "{html}");
        assert!(html.find("class=\"hatnote\"").unwrap()
            < html.find("class=\"infobox\"").unwrap(), "{html}");
        assert_eq!(html.matches("<img").count(), 1, "{html}");
        assert!(!html.contains("infobox-caption"), "{html}");
        assert_eq!(html.matches("Henri Manuel").count(), 0, "{html}");
    }

    #[test]
    fn summary_lead_only_without_own_lead() {
        let html = render_article_fragment(&ctx(),
            "テスト（てすと）は、例である。",
            "{{hatnote|案内}}\n==概要==\n本文だけがある記事の説明文である。",
            "article", &[], &SsrFooter::default(), "");
        assert!(html.contains("class=\"lead\""), "{html}");
        assert!(!html.contains("テスト</strong>は、テスト"), "{html}");
        assert!(html.find("class=\"hatnote\"").unwrap()
            < html.find("class=\"lead\"").unwrap(), "{html}");
    }

    #[test]
    fn cite_and_reflist() {
        let html = render_body_only(&ctx(),
            "本文{{cite web|url=https://example.com/|title=例}}。\n\n{{reflist}}");
        assert!(html.contains("cite_note-1"), "{html}");
        assert!(html.contains("example.com"), "{html}");
        // 脚注項目は「[1] 内容」形式
        assert!(html.contains(
            "<span class=\"reference-number\">[1]</span> <a href=\"https://example.com/\""),
            "{html}");
    }

    #[test]
    fn tail_order_related_references_navbox() {
        // 茶道記事型: {{reflist}}に見出しが無く、末尾が
        // 出典→Navbox→関連項目になっていた。Wikipedia順序
        // （関連項目→出典→Navbox）にし、出典見出しを補う。
        let footer = SsrFooter {
            navboxes: vec![("日本文化".into(),
                vec![("茶道".into(), "ちゃどう".into()),
                     ("囲碁".into(), "いご".into())])],
            related: vec!["囲碁".into()],
            last_updated: "最終更新 テスト".into(),
            ..Default::default()
        };
        let body = "本文{{cite web|title=裏千家|url=https://example.com/}}。\n\n{{reflist}}";
        let html = render_article_fragment(&ctx(), "", body, "article",
            &["日本文化".into()], &footer, "");
        let pos = |needle: &str| html.find(needle)
            .unwrap_or_else(|| panic!("{needle} not in {html}"));
        assert!(html.contains(">出典</span>"), "{html}");
        assert!(pos("関連項目") < pos(">出典</span>"), "{html}");
        assert!(pos(">出典</span>") < pos("class=\"references\""), "{html}");
        assert!(pos("class=\"references\"") < pos("ssr-navbox"), "{html}");
        assert!(pos("ssr-navbox") < pos("catlinks"), "{html}");
        // トグルは実ボタン
        assert!(html.contains(
            "<button type=\"button\" class=\"ssr-navbox-toggle\""), "{html}");
    }

    #[test]
    fn standalone_cites_in_sources_section() {
        // 出典節にciteを単独で並べた記事: 番号だけの段落を出さず、
        // 脚注リストに [n] 内容 が1行ずつ並ぶ
        let html = render_body_only(&ctx(),
            "本文。\n\n==出典==\n\
             {{cite web|url=https://www.u-tokyo.ac.jp/|title=東京大学 公式サイト}}\n\
             {{cite web|url=https://www.kyoto-u.ac.jp/|title=京都大学 公式サイト}}\n\
             {{cite web|url=https://www.unesco.org/en|title=UNESCO 公式サイト}}\n\
             {{reflist}}");
        assert!(!html.contains("<sup class=\"reference\">"), "{html}");
        assert!(html.contains(
            "<span class=\"reference-number\">[1]</span> <a href=\"https://www.u-tokyo.ac.jp/\""),
            "{html}");
        assert!(html.contains(
            "<span class=\"reference-number\">[2]</span> <a href=\"https://www.kyoto-u.ac.jp/\""),
            "{html}");
        assert!(html.contains(
            "<span class=\"reference-number\">[3]</span> <a href=\"https://www.unesco.org/en\""),
            "{html}");
    }
}

/// カテゴリページ情報（act_get_article と SSR で共用、派生インデックス利用）。
fn category_info_value(derived: &Derived, art: &Art) -> Option<Value> {
    let cat = category_name_of_title(&art.title)?;
    let tree = &derived.category_tree;
    let entry = tree.iter().find(|e| e["language"].as_str() == Some(art.language.as_str())
        && e["name"].as_str().map(|n| n.eq_ignore_ascii_case(&cat)).unwrap_or(false));
    let mut seen: HashSet<i64> = HashSet::new();
    let mut members: Vec<Value> = derived.cat_members
        .get(&(art.language.clone(), cat.to_lowercase()))
        .map(|list| list.iter()
            .filter(|m| !m.is_cat_page && m.page_type != "redirect" && seen.insert(m.id))
            .map(|m| json!({
                "slug": m.slug, "title": m.title, "sort_key": m.cat_sort_key,
            })).collect())
        .unwrap_or_default();
    members.sort_by(|a, b| a["sort_key"].as_str().cmp(&b["sort_key"].as_str()));
    Some(json!({
        "name": cat,
        "parents": entry.map(|e| e["parents"].clone()).unwrap_or_else(|| json!([])),
        "children": entry.map(|e| e["children"].clone()).unwrap_or_else(|| json!([])),
        "members": members,
        "subcategories": entry.and_then(|e| e["children"].as_array()).map(|children| children.iter().map(|c| {
            let name = c.as_str().unwrap_or("");
            json!({ "name": name, "page_slug": tree.iter()
                .find(|e| e["language"].as_str() == Some(art.language.as_str())
                    && e["name"].as_str().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false))
                .and_then(|e| e["page_slug"].as_str()).map(|v| v.to_string()) })
        }).collect::<Vec<_>>()).unwrap_or_default(),
    }))
}

/// カテゴリページの所属一覧HTML（記事フラグメント内蔵）。
fn category_html_from_info(info: Option<&Value>, lang: &str) -> String {
    let Some(info) = info else { return String::new() };
    let name = info["name"].as_str().unwrap_or("");
    let mut html = String::from("<div class=\"category-info\">");
    let parents: Vec<&str> = info["parents"].as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    if !parents.is_empty() {
        let label = if lang == "ja" { "上位カテゴリ:" } else { "Parent categories:" };
        let links = parents.iter().map(|p| format!(
            "<a href=\"/wiki/{}\">カテゴリ:{}</a>",
            encode_uri_component(&format!("カテゴリ:{}", p.replace(' ', "_"))),
            esc_html(p))).collect::<Vec<_>>().join(" | ");
        html.push_str(&format!("<p><strong>{label}</strong> {links}</p>"));
    }
    let subs: Vec<&str> = info["subcategories"].as_array()
        .map(|a| a.iter().filter_map(|v| v["name"].as_str()).collect())
        .filter(|v: &Vec<&str>| !v.is_empty())
        .unwrap_or_else(|| info["children"].as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default());
    if !subs.is_empty() {
        let heading = if lang == "ja" {
            format!("「{name}」カテゴリにあるサブカテゴリ")
        } else { format!("Subcategories of \"{name}\"") };
        html.push_str(&format!("<h2>{}（{}件）</h2><ul class=\"category-columns\">", esc_html(&heading), subs.len()));
        for sub in subs {
            html.push_str(&format!(
                "<li><a href=\"/wiki/{}\">カテゴリ:{}</a></li>",
                encode_uri_component(&format!("カテゴリ:{}", sub.replace(' ', "_"))),
                esc_html(sub)));
        }
        html.push_str("</ul>");
    }
    let members: Vec<&Value> = info["members"].as_array()
        .map(|a| a.iter().collect()).unwrap_or_default();
    if !members.is_empty() {
        let heading = if lang == "ja" {
            format!("「{name}」カテゴリにあるページ")
        } else { format!("Pages in category \"{name}\"") };
        html.push_str(&format!("<h2>{}（{}件）</h2>", esc_html(&heading), members.len()));
        // 読み（ソートキー）の頭文字で行グループ化（本家形式）
        let mut groups: Vec<(String, Vec<&Value>)> = Vec::new();
        for m in &members {
            let key = m["sort_key"].as_str().filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| m["title"].as_str().unwrap_or(""));
            let label = ssr_initial_label(key);
            match groups.iter_mut().find(|(l, _)| *l == label) {
                Some((_, list)) => list.push(m),
                None => groups.push((label, vec![m])),
            }
        }
        if groups.len() > 1 {
            for (label, list) in &groups {
                html.push_str(&format!("<h3>{}</h3><ul class=\"category-columns\">", esc_html(label)));
                for m in list {
                    html.push_str(&format!("<li>{}</li>",
                        ssr_wiki_link(m["title"].as_str().unwrap_or(""))));
                }
                html.push_str("</ul>");
            }
        } else {
            html.push_str("<ul class=\"category-columns\">");
            for m in &members {
                html.push_str(&format!("<li>{}</li>",
                    ssr_wiki_link(m["title"].as_str().unwrap_or(""))));
            }
            html.push_str("</ul>");
        }
    }
    html.push_str("</div>");
    html
}

fn category_html_from_derived(derived: &Derived, art: &Art) -> String {
    category_html_from_info(category_info_value(derived, art).as_ref(), &art.language)
}

/// API files JSON → 描画用 SsrFile。
fn ssr_files_from_json(files: &[Value]) -> Vec<SsrFile> {
    files.iter().filter_map(|f| {
        let url = f["url"].as_str()?.to_string();
        if url.is_empty() { return None; }
        let caption = f["placement_caption"].as_str()
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| f["caption"].as_str().unwrap_or(""))
            .to_string();
        Some(SsrFile {
            filename: f["filename"].as_str().unwrap_or("").to_string(),
            caption,
            url,
            width: f["width"].as_i64().map(|v| v as i32),
            height: f["height"].as_i64().map(|v| v as i32),
            placement: f["placement"].as_str().unwrap_or("thumb").to_string(),
        })
    }).collect()
}

/// 本文が参照するファイル名（埋め込み・Infobox画像フィールド・gallery）。
fn wanted_file_names(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: &str, out: &mut Vec<String>| {
        let name = name.trim().trim_start_matches("ファイル:")
            .trim_start_matches("File:").trim_start_matches("画像:").trim();
        if !name.is_empty() && name.len() <= 200 && !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    };
    for inner in scan_between(body, "[[", "]]") {
        let inner = inner.trim();
        if inner.starts_with("ファイル:") || inner.starts_with("File:")
            || inner.starts_with("画像:") {
            let name = inner.split('|').next().unwrap_or("");
            push(name, &mut out);
        }
    }
    for key in ["|画像=", "|image=", "|国旗=", "|image_flag=", "|画像2=", "|image2="] {
        let mut from = 0;
        while let Some(rel) = body[from..].find(key) {
            let at = from + rel + key.len();
            let value: String = body[at..].chars()
                .take_while(|c| *c != '|' && *c != '}' && *c != '\n').collect();
            push(&value, &mut out);
            from = at;
        }
    }
    out
}
