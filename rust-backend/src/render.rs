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
        "sister project" | "sisterproject" | "sister project links" | "sisterlinks"
        | "sisterlinksn" | "interwiki" => Some("sister project"),
        "commons" | "commons category" => Some("Commons"),
        "wiktionary" => Some("Wiktionary"), "wikiquote" => Some("Wikiquote"),
        "wikisource" => Some("Wikisource"), "wikibooks" => Some("Wikibooks"),
        "wikinews" => Some("Wikinews"), "wikiversity" => Some("Wikiversity"),
        "wikivoyage" => Some("Wikivoyage"), "wikispecies" => Some("Wikispecies"),
        "flagcountry" | "flag country" | "flagcountry2" | "flag" => Some("flagcountry"),
        "flagicon" | "flagicon2" => Some("flagicon"),
        "統合提案" => Some("要統合"), "現在編集中" => Some("編集中"),
        "blp" => Some("存命人物"), "pp" => Some("保護"),
        "s-start" | "s-end" | "s-bef" | "s-ttl" | "s-aft" | "s-new" | "s-non"
        | "s-inc" | "s-vac" | "s-tul" | "s-pre" | "s-break" | "s-ref" | "s-hou"
        | "s-reg" | "s-roy" | "s-pol" | "s-off" | "s-gov" | "s-edu" | "s-ach"
        | "s-civ" | "s-cul" | "s-rel" | "s-sports" | "s-awd" | "s-award"
            => Some(match lower.as_str() {
                "s-start" => "s-start", "s-end" => "s-end", "s-bef" => "s-bef",
                "s-ttl" => "s-ttl", "s-aft" => "s-aft", "s-new" => "s-new",
                "s-non" => "s-non", "s-inc" => "s-inc", "s-vac" => "s-vac",
                "s-tul" => "s-tul", "s-pre" => "s-pre", "s-break" => "s-break",
                "s-ref" => "s-ref", "s-hou" => "s-hou", "s-reg" => "s-reg",
                "s-roy" => "s-roy", "s-pol" => "s-pol", "s-off" => "s-off",
                "s-gov" => "s-gov", "s-edu" => "s-edu", "s-ach" => "s-ach",
                "s-civ" => "s-civ", "s-cul" => "s-cul", "s-rel" => "s-rel",
                "s-sports" => "s-sports", "s-awd" => "s-awd", _ => "s-award",
            }),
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
        "生物分類表" => Some("Infobox生物"), "スポーツ" => Some("Infoboxスポーツ競技"),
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
            "sister project", "Commons", "Wiktionary", "Wikiquote", "Wikisource",
            "Wikibooks", "Wikinews", "Wikiversity", "Wikivoyage", "Wikispecies",
            "s-start", "s-end", "s-bef", "s-ttl", "s-aft", "s-new", "s-non",
            "s-inc", "s-vac", "s-tul", "s-pre", "s-break", "s-ref", "s-hou",
            "s-reg", "s-roy", "s-pol", "s-off", "s-gov", "s-edu", "s-ach",
            "s-civ", "s-cul", "s-rel", "s-sports", "s-awd", "s-award",
            "Authority control", "hidden begin", "election box candidate",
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

/// 国旗ファイル名（Wikimedia Commons、多くはPublic domain）。
/// 入力は3レターコード・2レターコード・日本語国名・英語国名のいずれか。
fn flag_commons_file(input: &str) -> Option<&'static str> {
    let key = input.trim();
    let upper = key.to_uppercase();
    Some(match upper.as_str() {
        "JPN" | "JP" | "JAPAN" => "Flag_of_Japan.svg",
        "USA" | "US" | "UNITED STATES" | "AMERICA" => "Flag_of_the_United_States.svg",
        "GBR" | "UK" | "GB" | "UNITED KINGDOM" => "Flag_of_the_United_Kingdom.svg",
        "FRA" | "FR" | "FRANCE" => "Flag_of_France.svg",
        "DEU" | "DE" | "GERMANY" => "Flag_of_Germany.svg",
        "ITA" | "IT" | "ITALY" => "Flag_of_Italy.svg",
        "ESP" | "ES" | "SPAIN" => "Flag_of_Spain.svg",
        "CHN" | "CN" | "CHINA" => "Flag_of_the_People%27s_Republic_of_China.svg",
        "KOR" | "KR" | "SOUTH KOREA" | "KOREA" => "Flag_of_South_Korea.svg",
        "PRK" | "KP" | "NORTH KOREA" => "Flag_of_North_Korea.svg",
        "RUS" | "RU" | "RUSSIA" => "Flag_of_Russia.svg",
        "IND" | "IN" | "INDIA" => "Flag_of_India.svg",
        "AUS" | "AU" | "AUSTRALIA" => "Flag_of_Australia.svg",
        "CAN" | "CA" | "CANADA" => "Flag_of_Canada.svg",
        "BRA" | "BR" | "BRAZIL" => "Flag_of_Brazil.svg",
        "MEX" | "MX" | "MEXICO" => "Flag_of_Mexico.svg",
        "TWN" | "TW" | "TAIWAN" => "Flag_of_the_Republic_of_China.svg",
        "HKG" | "HK" | "HONG KONG" => "Flag_of_Hong_Kong.svg",
        "THA" | "TH" | "THAILAND" => "Flag_of_Thailand.svg",
        "VNM" | "VN" | "VIETNAM" => "Flag_of_Vietnam.svg",
        "IDN" | "ID" | "INDONESIA" => "Flag_of_Indonesia.svg",
        "PHL" | "PH" | "PHILIPPINES" => "Flag_of_the_Philippines.svg",
        "MYS" | "MY" | "MALAYSIA" => "Flag_of_Malaysia.svg",
        "SGP" | "SG" | "SINGAPORE" => "Flag_of_Singapore.svg",
        "NZL" | "NZ" | "NEW ZEALAND" => "Flag_of_New_Zealand.svg",
        "CHE" | "CH" | "SWITZERLAND" => "Flag_of_Switzerland.svg",
        "NLD" | "NL" | "NETHERLANDS" => "Flag_of_the_Netherlands.svg",
        "SWE" | "SE" | "SWEDEN" => "Flag_of_Sweden.svg",
        "NOR" | "NO" | "NORWAY" => "Flag_of_Norway.svg",
        "DNK" | "DK" | "DENMARK" => "Flag_of_Denmark.svg",
        "FIN" | "FI" | "FINLAND" => "Flag_of_Finland.svg",
        "POL" | "PL" | "POLAND" => "Flag_of_Poland.svg",
        "UKR" | "UA" | "UKRAINE" => "Flag_of_Ukraine.svg",
        "TUR" | "TR" | "TURKEY" | "TÜRKIYE" => "Flag_of_Turkey.svg",
        "IRN" | "IR" | "IRAN" => "Flag_of_Iran.svg",
        "IRQ" | "IQ" | "IRAQ" => "Flag_of_Iraq.svg",
        "ISR" | "IL" | "ISRAEL" => "Flag_of_Israel.svg",
        "EGY" | "EG" | "EGYPT" => "Flag_of_Egypt.svg",
        "ZAF" | "ZA" | "SOUTH AFRICA" => "Flag_of_South_Africa.svg",
        "ARG" | "AR" | "ARGENTINA" => "Flag_of_Argentina.svg",
        "CHL" | "CL" | "CHILE" => "Flag_of_Chile.svg",
        "PER" | "PE" | "PERU" => "Flag_of_Peru.svg",
        "MNG" | "MN" | "MONGOLIA" => "Flag_of_Mongolia.svg",
        "KAZ" | "KZ" | "KAZAKHSTAN" => "Flag_of_Kazakhstan.svg",
        "AUT" | "AT" | "AUSTRIA" => "Flag_of_Austria.svg",
        "BEL" | "BE" | "BELGIUM" => "Flag_of_Belgium.svg",
        "GRC" | "GR" | "GREECE" => "Flag_of_Greece.svg",
        "PRT" | "PT" | "PORTUGAL" => "Flag_of_Portugal.svg",
        "IRL" | "IE" | "IRELAND" => "Flag_of_Ireland.svg",
        "CZE" | "CZ" | "CZECH REPUBLIC" | "CZECHIA" => "Flag_of_the_Czech_Republic.svg",
        "HUN" | "HU" | "HUNGARY" => "Flag_of_Hungary.svg",
        "ROU" | "RO" | "ROMANIA" => "Flag_of_Romania.svg",
        "BGR" | "BG" | "BULGARIA" => "Flag_of_Bulgaria.svg",
        "HRV" | "HR" | "CROATIA" => "Flag_of_Croatia.svg",
        "SRB" | "RS" | "SERBIA" => "Flag_of_Serbia.svg",
        "SVK" | "SK" | "SLOVAKIA" => "Flag_of_Slovakia.svg",
        "SVN" | "SI" | "SLOVENIA" => "Flag_of_Slovenia.svg",
        "LTU" | "LT" | "LITHUANIA" => "Flag_of_Lithuania.svg",
        "LVA" | "LV" | "LATVIA" => "Flag_of_Latvia.svg",
        "EST" | "EE" | "ESTONIA" => "Flag_of_Estonia.svg",
        "ISL" | "IS" | "ICELAND" => "Flag_of_Iceland.svg",
        "PAK" | "PK" | "PAKISTAN" => "Flag_of_Pakistan.svg",
        "BGD" | "BD" | "BANGLADESH" => "Flag_of_Bangladesh.svg",
        "LKA" | "LK" | "SRI LANKA" => "Flag_of_Sri_Lanka.svg",
        "NPL" | "NP" | "NEPAL" => "Flag_of_Nepal.svg",
        "MMR" | "MM" | "MYANMAR" => "Flag_of_Myanmar.svg",
        "KHM" | "KH" | "CAMBODIA" => "Flag_of_Cambodia.svg",
        "LAO" | "LA" | "LAOS" => "Flag_of_Laos.svg",
        "SAU" | "SA" | "SAUDI ARABIA" => "Flag_of_Saudi_Arabia.svg",
        "ARE" | "AE" | "UNITED ARAB EMIRATES" => "Flag_of_the_United_Arab_Emirates.svg",
        "QAT" | "QA" | "QATAR" => "Flag_of_Qatar.svg",
        "KWT" | "KW" | "KUWAIT" => "Flag_of_Kuwait.svg",
        "JOR" | "JO" | "JORDAN" => "Flag_of_Jordan.svg",
        "LBN" | "LB" | "LEBANON" => "Flag_of_Lebanon.svg",
        "NGA" | "NG" | "NIGERIA" => "Flag_of_Nigeria.svg",
        "KEN" | "KE" | "KENYA" => "Flag_of_Kenya.svg",
        "ETH" | "ET" | "ETHIOPIA" => "Flag_of_Ethiopia.svg",
        "COL" | "CO" | "COLOMBIA" => "Flag_of_Colombia.svg",
        "VEN" | "VE" | "VENEZUELA" => "Flag_of_Venezuela.svg",
        "CUB" | "CU" | "CUBA" => "Flag_of_Cuba.svg",
        "PAN" | "PA" | "PANAMA" => "Flag_of_Panama.svg",
        _ => match key {
            "日本" => "Flag_of_Japan.svg",
            "アメリカ合衆国" | "アメリカ" | "米国" => "Flag_of_the_United_States.svg",
            "イギリス" | "英国" => "Flag_of_the_United_Kingdom.svg",
            "フランス" => "Flag_of_France.svg",
            "ドイツ" => "Flag_of_Germany.svg",
            "イタリア" => "Flag_of_Italy.svg",
            "スペイン" => "Flag_of_Spain.svg",
            "中華人民共和国" | "中国" => "Flag_of_the_People%27s_Republic_of_China.svg",
            "大韓民国" | "韓国" => "Flag_of_South_Korea.svg",
            "朝鮮民主主義人民共和国" | "北朝鮮" => "Flag_of_North_Korea.svg",
            "ロシア" => "Flag_of_Russia.svg",
            "インド" => "Flag_of_India.svg",
            "オーストラリア" => "Flag_of_Australia.svg",
            "カナダ" => "Flag_of_Canada.svg",
            "ブラジル" => "Flag_of_Brazil.svg",
            "メキシコ" => "Flag_of_Mexico.svg",
            "台湾" => "Flag_of_the_Republic_of_China.svg",
            "香港" => "Flag_of_Hong_Kong.svg",
            "タイ" => "Flag_of_Thailand.svg",
            "ベトナム" => "Flag_of_Vietnam.svg",
            "インドネシア" => "Flag_of_Indonesia.svg",
            "フィリピン" => "Flag_of_the_Philippines.svg",
            "マレーシア" => "Flag_of_Malaysia.svg",
            "シンガポール" => "Flag_of_Singapore.svg",
            "ニュージーランド" => "Flag_of_New_Zealand.svg",
            "スイス" => "Flag_of_Switzerland.svg",
            "オランダ" => "Flag_of_the_Netherlands.svg",
            "スウェーデン" => "Flag_of_Sweden.svg",
            "ノルウェー" => "Flag_of_Norway.svg",
            "デンマーク" => "Flag_of_Denmark.svg",
            "フィンランド" => "Flag_of_Finland.svg",
            "ポーランド" => "Flag_of_Poland.svg",
            "ウクライナ" => "Flag_of_Ukraine.svg",
            "トルコ" => "Flag_of_Turkey.svg",
            "イラン" => "Flag_of_Iran.svg",
            "イラク" => "Flag_of_Iraq.svg",
            "イスラエル" => "Flag_of_Israel.svg",
            "エジプト" => "Flag_of_Egypt.svg",
            "南アフリカ共和国" | "南アフリカ" => "Flag_of_South_Africa.svg",
            "アルゼンチン" => "Flag_of_Argentina.svg",
            "チリ" => "Flag_of_Chile.svg",
            "ペルー" => "Flag_of_Peru.svg",
            "モンゴル" => "Flag_of_Mongolia.svg",
            "カザフスタン" => "Flag_of_Kazakhstan.svg",
            "オーストリア" => "Flag_of_Austria.svg",
            "ベルギー" => "Flag_of_Belgium.svg",
            "ギリシャ" | "ギリシア" => "Flag_of_Greece.svg",
            "ポルトガル" => "Flag_of_Portugal.svg",
            "アイルランド" => "Flag_of_Ireland.svg",
            "チェコ" => "Flag_of_the_Czech_Republic.svg",
            "ハンガリー" => "Flag_of_Hungary.svg",
            "ルーマニア" => "Flag_of_Romania.svg",
            "ブルガリア" => "Flag_of_Bulgaria.svg",
            "クロアチア" => "Flag_of_Croatia.svg",
            "セルビア" => "Flag_of_Serbia.svg",
            "スロバキア" => "Flag_of_Slovakia.svg",
            "スロベニア" => "Flag_of_Slovenia.svg",
            "リトアニア" => "Flag_of_Lithuania.svg",
            "ラトビア" => "Flag_of_Latvia.svg",
            "エストニア" => "Flag_of_Estonia.svg",
            "アイスランド" => "Flag_of_Iceland.svg",
            "パキスタン" => "Flag_of_Pakistan.svg",
            "バングラデシュ" => "Flag_of_Bangladesh.svg",
            "スリランカ" => "Flag_of_Sri_Lanka.svg",
            "ネパール" => "Flag_of_Nepal.svg",
            "ミャンマー" => "Flag_of_Myanmar.svg",
            "カンボジア" => "Flag_of_Cambodia.svg",
            "ラオス" => "Flag_of_Laos.svg",
            "サウジアラビア" => "Flag_of_Saudi_Arabia.svg",
            "アラブ首長国連邦" => "Flag_of_the_United_Arab_Emirates.svg",
            "カタール" => "Flag_of_Qatar.svg",
            "クウェート" => "Flag_of_Kuwait.svg",
            "ヨルダン" => "Flag_of_Jordan.svg",
            "レバノン" => "Flag_of_Lebanon.svg",
            "ナイジェリア" => "Flag_of_Nigeria.svg",
            "ケニア" => "Flag_of_Kenya.svg",
            "エチオピア" => "Flag_of_Ethiopia.svg",
            "コロンビア" => "Flag_of_Colombia.svg",
            "ベネズエラ" => "Flag_of_Venezuela.svg",
            "キューバ" => "Flag_of_Cuba.svg",
            "パナマ" => "Flag_of_Panama.svg",
            _ => return None,
        },
    })
}

/// 本番ファイル資産の国旗候補名（「○○国旗.png」形式で18件実在、2026-12-15確認）。
fn flag_local_candidates(input: &str) -> Vec<String> {
    let ja = country_name(input);
    let mut out = vec![format!("{ja}国旗.png")];
    // 実在ファイル名が正式国名と異なるもの
    let alias = match ja {
        "大韓民国" => Some("韓国国旗.png"),
        "中華人民共和国" => Some("中国国旗.png"),
        "アメリカ合衆国" => Some("アメリカ国旗.png"),
        _ => None,
    };
    if let Some(a) = alias { out.push(a.to_string()); }
    if input.trim() != ja { out.push(format!("{}国旗.png", input.trim())); }
    out
}

/// {{flagicon|JPN}} / {{flagicon|日本|size=40px|name=日の丸}}。
/// 本家既定は25x20px・枠付き。画像は本番ファイル資産を優先し、
/// 無ければWikimedia Commonsの公式Special:FilePath（安定URL）を使う。
fn flagicon_html(ctx: &RenderCtx, args: &TArgs, link_country: bool) -> String {
    let code = args.pos(0).unwrap_or("");
    let ja = country_name(code);
    let alt = args.get(&["name"]).map(|s| s.to_string())
        .unwrap_or_else(|| if ctx.lang == "ja" { format!("{ja}の旗") } else { format!("Flag of {ja}") });
    let size: u32 = args.get(&["size"])
        .and_then(|s| s.trim().trim_end_matches("px").split('x').next()
            .and_then(|n| n.trim().parse().ok()))
        .unwrap_or(25).clamp(10, 100);
    let local = flag_local_candidates(code).iter()
        .find_map(|name| ctx.file(name).map(|f| f.url.clone()));
    let src = match (local, flag_commons_file(code)) {
        (Some(url), _) => Some(url),
        // Special:FilePathは公式の安定したリダイレクトURL（widthでサムネイル）
        (None, Some(file)) => Some(format!(
            "https://commons.wikimedia.org/wiki/Special:FilePath/{file}?width={}",
            size * 2)),
        (None, None) => None,
    };
    match src {
        Some(src) => {
            let img = format!(
                "<span class=\"flagicon\"><img src=\"{}\" alt=\"{}\" title=\"{}\" width=\"{size}\" loading=\"lazy\" /></span>",
                esc_html(&src), esc_html(&alt), esc_html(&alt));
            if link_country && args.get(&["nolink"]).is_none() {
                format!("<a href=\"/wiki/{}\" title=\"{}\">{img}</a>",
                    encode_uri_component(&ja.replace(' ', "_")), esc_html(ja))
            } else { img }
        }
        // 未知の国・組織は壊れた画像にせずコード表示へ落とす
        None => format!("<span class=\"flagicon flagicon-fallback\" title=\"{}\">{}</span>",
            esc_html(&alt), esc_html(code)),
    }
}

/// 姉妹プロジェクト表（本家 Template:Sisterlinks / Sister project links）。
/// (引数キー, 日本語名, 英語名, 日本語版ベース, 英語版ベース)
const SISTER_PROJECTS: &[(&[&str], &str, &str, &str, &str)] = &[
    (&["wiktionary", "wikt"], "ウィクショナリー", "Wiktionary",
     "https://ja.wiktionary.org/wiki/", "https://en.wiktionary.org/wiki/"),
    (&["wikibooks", "b"], "ウィキブックス", "Wikibooks",
     "https://ja.wikibooks.org/wiki/", "https://en.wikibooks.org/wiki/"),
    (&["wikiquote", "q"], "ウィキクォート", "Wikiquote",
     "https://ja.wikiquote.org/wiki/", "https://en.wikiquote.org/wiki/"),
    (&["wikisource", "s"], "ウィキソース", "Wikisource",
     "https://ja.wikisource.org/wiki/", "https://en.wikisource.org/wiki/"),
    (&["wikinews", "n"], "ウィキニュース", "Wikinews",
     "https://ja.wikinews.org/wiki/", "https://en.wikinews.org/wiki/"),
    (&["wikiversity", "v"], "ウィキバーシティ", "Wikiversity",
     "https://ja.wikiversity.org/wiki/", "https://en.wikiversity.org/wiki/"),
    (&["wikivoyage", "voy"], "ウィキボヤージュ", "Wikivoyage",
     "https://ja.wikivoyage.org/wiki/", "https://en.wikivoyage.org/wiki/"),
    (&["commons", "c"], "ウィキメディア・コモンズ", "Wikimedia Commons",
     "https://commons.wikimedia.org/wiki/", "https://commons.wikimedia.org/wiki/"),
    (&["species"], "ウィキスピーシーズ", "Wikispecies",
     "https://species.wikimedia.org/wiki/", "https://species.wikimedia.org/wiki/"),
    (&["wikidata", "d"], "ウィキデータ", "Wikidata",
     "https://www.wikidata.org/wiki/", "https://www.wikidata.org/wiki/"),
    (&["wikifunctions", "f"], "ウィキファンクションズ", "Wikifunctions",
     "https://www.wikifunctions.org/wiki/", "https://www.wikifunctions.org/wiki/"),
    (&["meta", "m"], "メタウィキ", "Meta-Wiki",
     "https://meta.wikimedia.org/wiki/", "https://meta.wikimedia.org/wiki/"),
    (&["mediawiki", "mw"], "MediaWiki", "MediaWiki",
     "https://www.mediawiki.org/wiki/", "https://www.mediawiki.org/wiki/"),
];

/// {{sister project|検索語|wikt=項目|commons=カテゴリ|d=Q123}} 等の引数展開。
/// 引数なしは主要プロジェクト全部へ記事名でリンク、個別指定時は指定分だけ。
/// 値が yes/空 は検索語、no/NO は非表示（本家 Sisterlinks 準拠）。
fn sister_project_html(ctx: &RenderCtx, args: &TArgs, raw_name: &str) -> String {
    let search = args.pos(0).unwrap_or(&ctx.title).to_string();
    let display = args.get(&["display"]).unwrap_or(&search).to_string();
    // 個別テンプレート {{Commons|ページ}} 等は該当プロジェクトだけ
    let preset: Option<&str> = match raw_name.trim().to_lowercase().as_str() {
        "commons" | "commons category" => Some("commons"),
        "wiktionary" => Some("wiktionary"),
        "wikiquote" => Some("wikiquote"),
        "wikisource" => Some("wikisource"),
        "wikibooks" => Some("wikibooks"),
        "wikinews" => Some("wikinews"),
        "wikiversity" => Some("wikiversity"),
        "wikivoyage" => Some("wikivoyage"),
        "wikispecies" => Some("species"),
        _ => None,
    };
    let raw_named = |keys: &[&str]| -> Option<String> {
        args.named.iter().rev()
            .find(|(n, _)| keys.contains(&n.as_str()))
            .map(|(_, v)| v.trim().to_string())
    };
    let any_specified = SISTER_PROJECTS.iter()
        .any(|(keys, ..)| raw_named(keys).is_some())
        || raw_named(&["commonscat"]).is_some();
    let mut items = String::new();
    for (keys, ja_label, en_label, ja_base, en_base) in SISTER_PROJECTS {
        if let Some(p) = preset {
            if !keys.contains(&p) { continue; }
        }
        let specified = raw_named(keys);
        // コモンズは commonscat= だけでも表示する
        let commonscat = if keys.contains(&"commons") {
            raw_named(&["commonscat"])
        } else { None };
        if preset.is_none() && any_specified && specified.is_none() && commonscat.is_none() {
            continue;
        }
        let page = match (&specified, &commonscat) {
            (Some(v), _) if v.eq_ignore_ascii_case("no") => continue,
            (Some(v), _) if !v.is_empty() && !v.eq_ignore_ascii_case("yes") => v.clone(),
            (None, Some(cat)) if !cat.is_empty() => {
                if cat.starts_with("Category:") { cat.clone() }
                else { format!("Category:{cat}") }
            }
            _ => {
                if preset.is_some() { search.clone() }
                else if any_specified && specified.is_none() { continue; }
                else { search.clone() }
            }
        };
        let page = if keys.contains(&"commons") {
            match &commonscat {
                Some(cat) if specified.is_some() && !cat.is_empty() => page.clone(),
                _ => page.clone(),
            }
        } else { page };
        let label = if ctx.lang == "ja" { ja_label } else { en_label };
        let base = if ctx.lang == "ja" { ja_base } else { en_base };
        let href = format!("{base}{}", encode_uri_component(&page.replace(' ', "_")));
        items.push_str(&format!(
            "<li><a class=\"external\" href=\"{href}\" rel=\"noopener noreferrer\">{label}</a>「{}</li>",
            esc_html(&display)));
        // commons= と commonscat= 両指定時はカテゴリ行も出す（本家）
        if keys.contains(&"commons") {
            if let (Some(_), Some(cat)) = (&specified, &commonscat) {
                if !cat.is_empty() {
                    let cat_page = if cat.starts_with("Category:") { cat.clone() }
                        else { format!("Category:{cat}") };
                    items.push_str(&format!(
                        "<li><a class=\"external\" href=\"{base}{}\" rel=\"noopener noreferrer\">{label}（カテゴリ）</a>「{}</li>",
                        encode_uri_component(&cat_page.replace(' ', "_")),
                        esc_html(cat.trim_start_matches("Category:"))));
                }
            }
        }
    }
    if items.is_empty() { return String::new(); }
    let heading = if ctx.lang == "ja" { "姉妹プロジェクト" } else { "Sister projects" };
    let horizontal = raw_name.trim().eq_ignore_ascii_case("SisterlinksN")
        || matches!(args.get(&["position"]), Some("left" | "center"));
    let class = if horizontal {
        "sister-project sister-project-horizontal"
    } else { "sister-project" };
    format!("<aside class=\"{class}\"><p class=\"sister-project-head\"><strong>{heading}</strong></p><ul>{items}</ul></aside>")
}

/// 継承表 s-* 系（本家 Template:S-start 一式）。
/// s-start が表を開き、s-bef/s-ttl/s-aft が1行3セルを組み、s-end が閉じる。
fn succession_html(ctx: &RenderCtx, name: &str, args: &TArgs) -> Option<String> {
    let ja = ctx.lang == "ja";
    let rows_attr = |args: &TArgs| -> String {
        match args.get(&["rows"]).and_then(|v| v.parse::<u32>().ok()) {
            Some(n) if n > 1 => format!(" rowspan=\"{}\"", n.min(10)),
            _ => String::new(),
        }
    };
    let cell = |label: &str, body: &str, args: &TArgs| -> String {
        let mut s = format!("<td{}>", rows_attr(args));
        if !label.is_empty() {
            s.push_str(&format!("<span class=\"succession-label\">{label}</span><br>"));
        }
        s.push_str(&render_inline(ctx, body));
        s.push_str("</td>");
        s
    };
    Some(match name {
        "s-start" => "<table class=\"wikitable succession-box\"><tbody>".to_string(),
        "s-end" => "</tbody></table>".to_string(),
        "s-break" => "<tr class=\"succession-break\"><td colspan=\"3\"></td></tr>".to_string(),
        "s-ref" => format!(
            "<tr><td colspan=\"3\" class=\"succession-ref\">{}</td></tr></tbody></table>",
            render_inline(ctx, args.pos(0).unwrap_or(""))),
        "s-bef" => format!("<tr>{}",
            cell(if ja { "先代" } else { "Preceded by" },
                 args.get(&["before", "先代"]).or_else(|| args.pos(0)).unwrap_or(""), args)),
        "s-ttl" | "s-tul" | "s-pre" => {
            let title = args.get(&["title", "称号"]).or_else(|| args.pos(0)).unwrap_or("");
            let years = args.get(&["years", "在位"]).or_else(|| args.pos(1)).unwrap_or("");
            let mut body = format!("<strong>{}</strong>", render_inline(ctx, title));
            if !years.is_empty() {
                body.push_str(&format!("<br>{}", render_inline(ctx, years)));
            }
            format!("<td class=\"succession-title\"{}>{body}</td>", rows_attr(args))
        }
        "s-aft" => format!("{}</tr>",
            cell(if ja { "次代" } else { "Succeeded by" },
                 args.get(&["after", "次代"]).or_else(|| args.pos(0)).unwrap_or(""), args)),
        "s-new" => format!("<tr>{}",
            cell("", if ja { "新設" } else { "New title" }, args)),
        "s-non" => {
            let reason = args.pos(0).unwrap_or("");
            let body = if reason.is_empty() {
                if ja { "廃止".to_string() } else { "Abolished".to_string() }
            } else { reason.to_string() };
            format!("{}</tr>", cell("", &body, args))
        }
        "s-inc" => format!("{}</tr>",
            cell("", if ja { "現職" } else { "Incumbent" }, args)),
        "s-vac" => {
            let reason = args.pos(0).unwrap_or("");
            let label = if ja { "空位" } else { "Vacant" };
            let body = if reason.is_empty() { label.to_string() }
                else { format!("{label}（{reason}）") };
            if let Some(next) = args.get(&["next"]) {
                format!("{}</tr>", cell("", &format!("{body}<br>{next}"), args))
            } else if let Some(last) = args.get(&["last"]) {
                format!("<tr>{}", cell("", &format!("{body}<br>{last}"), args))
            } else {
                format!("<tr>{}", cell("", &body, args))
            }
        }
        // 見出し系: s-hou（家）/s-reg（王朝）/s-roy/s-pol（政党）/s-off/s-gov（官職）等
        "s-hou" | "s-reg" | "s-roy" | "s-pol" | "s-off" | "s-gov" | "s-edu"
        | "s-ach" | "s-civ" | "s-cul" | "s-rel" | "s-sports" | "s-awd" | "s-award" => {
            let label = match (name, ja) {
                ("s-hou", true) => "家", ("s-hou", false) => "House",
                ("s-reg", true) => "王朝", ("s-reg", false) => "Regnal titles",
                ("s-roy", true) => "王族", ("s-roy", false) => "Royalty",
                ("s-pol", true) => "政党", ("s-pol", false) => "Political party offices",
                ("s-off", true) | ("s-gov", true) => "官職",
                ("s-off", false) | ("s-gov", false) => "Government offices",
                ("s-edu", true) => "学術", ("s-edu", false) => "Academic offices",
                ("s-ach", true) => "業績", ("s-ach", false) => "Achievements",
                ("s-civ", true) => "市民", ("s-civ", false) => "Civic offices",
                ("s-cul", true) => "文化", ("s-cul", false) => "Cultural offices",
                ("s-rel", true) => "宗教", ("s-rel", false) => "Religious titles",
                ("s-sports", true) => "スポーツ", ("s-sports", false) => "Sporting positions",
                (_, true) => "受賞", (_, false) => "Awards",
            };
            let arg = args.get(&["name", "title"]).or_else(|| args.pos(0)).unwrap_or("");
            let head = if arg.is_empty() {
                label.to_string()
            } else {
                format!("{label}：{}", render_inline(ctx, arg))
            };
            format!("<tr><th colspan=\"3\" class=\"succession-head\">{head}</th></tr>")
        }
        _ => return None,
    })
}

/// 告知テンプレートの引数展開（本家形式）。base は表の告知文。
fn ambox_arg_text(ctx: &RenderCtx, name: &str, args: &TArgs, base: &str) -> String {
    if ctx.lang != "ja" {
        let mut text = base.to_string();
        if let Some(date) = args.get(&["date", "日付"]) {
            text.push_str(&format!(" ({date})"));
        }
        return text;
    }
    let mut text = base.to_string();
    let targets: Vec<&str> = args.positional.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !(s.contains('年') && s.chars().count() <= 12))
        .collect();
    match name {
        "要統合" if !targets.is_empty() => {
            text = format!("このページは「{}」との統合が提案されています。議論はノートを参照してください。",
                targets.join("」、「"));
        }
        "分割提案" if !targets.is_empty() => {
            text = format!("このページの一部を「{}」に分割することが提案されています。議論はこのページのノートを参照してください。なお、分割を行う際には履歴不継承にならないように注意してください。",
                targets.join("」、「"));
        }
        "改名提案" if !targets.is_empty() => {
            text = format!("このページの名前に関して「{}」への改名が提案されています。議論はこのページのノートを参照してください。",
                targets.join("」、「"));
        }
        "暫定記事名" => {
            text = format!("このページ名「{}」は暫定的なものです。議論はノートを参照してください。",
                ctx.title);
        }
        "記事名の制約" => {
            if let Some(t) = args.get(&["title"]).or_else(|| args.pos(0)) {
                text = format!("本来の表記は「{t}」です。この記事に付けられたページ名は技術的な制限または記事名の制約により不正確なものとなっています。");
            }
        }
        "音楽著作権有効" | "URAA音楽著作権存続" => {
            if let Some(subject) = args.pos(0) {
                text = text.replacen("本作は", &format!("本作の{subject}は"), 1);
            }
        }
        "実名" => match args.pos(0) {
            Some("可") => {
                let reason = args.pos(1).unwrap_or("所定の理由");
                text = format!("本記事の実名は、{reason}のため、実名を掲載しています。");
            }
            Some("否") => {
                text = "この項目では、この事件の容疑者の実名は記述しないでください。記述した場合、緊急削除の対象となります。出典に実名が含まれている場合は、その部分を伏字（○○）などに差し替えてください。".to_string();
            }
            _ => {}
        },
        "スポーツ選手の出典明記" => {
            if let (Some(a), Some(b)) = (args.pos(0), args.pos(1)) {
                text = format!("この{a}の{b}に関する文献や情報源が必要です。出典を明記するためにご協力をお願いします。");
            }
        }
        "精度" => {
            if let Some(point) = targets.first() {
                text = format!("この記事の出典は、信頼できる情報源の基準に合致していないおそれがあります。特に「{point}」との指摘を受けています。そのガイドラインに合致しているか確認し、必要であれば改善して下さい。");
            }
        }
        "実施予定の選挙" => {
            if let (Some(y), Some(m), Some(d)) = (args.pos(0), args.pos(1), args.pos(2)) {
                if y.chars().all(|c| c.is_ascii_digit()) {
                    text = format!("この項目は、{y}年{m}月{d}日（まで）に実施が予定されている投票および選挙候補者・候補予定者・政党等について扱っています。投稿者は特に選挙期間中の投稿には細心の注意を払い、推測や予想、候補者や政党に対する主観的評価を加えないようにしてください。");
                }
            }
        }
        "翻訳直後" => {
            text = format!("この項目「{}」は翻訳されたばかりのものです。不自然あるいは曖昧な表現などが含まれる可能性があり、このままでは読みづらいかもしれません。{}修正、加筆に協力し、現在の表現をより自然な表現にして下さる方を求めています。",
                ctx.title,
                args.pos(0).map(|s| format!("（原文：{s}）")).unwrap_or_default());
        }
        "翻訳中途" => {
            text = format!("この項目「{}」は途中まで翻訳されたものです。{}翻訳作業に協力して下さる方を求めています。ノートページや履歴、翻訳のガイドラインも参照してください。",
                ctx.title,
                args.pos(0).map(|s| format!("（原文：{s}）")).unwrap_or_default());
        }
        "Rough translation" => {
            if let Some(lang) = args.pos(0) {
                text = format!("この記事は{lang}から大ざっぱに翻訳されたものであり、場合によっては不慣れな翻訳者や機械翻訳によって翻訳されたものかもしれません。翻訳を改善してくださる方を募集しています。");
            }
        }
        _ => {
            // 日付らしい第1引数は date として扱う（{{出典の明記|2019年1月}}）
            if let Some(target) = args.pos(0) {
                if target.contains('年') && target.chars().count() <= 12 {
                    text.push_str(&format!("（{target}）"));
                }
            }
        }
    }
    if args.get(&["section"]).is_some() {
        text = text
            .replace("この記事は", "この節は")
            .replace("この項目は", "この節は")
            .replace("この記事には", "この節には")
            .replace("この項目には", "この節には")
            .replace("この項目では", "この節では")
            .replace("この記事の", "この節の");
    }
    if let Some(date) = args.get(&["date", "日付"]) {
        text.push_str(&format!("（{date}）"));
    }
    text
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
        "flagicon" => flagicon_html(ctx, &args,
            raw_name.trim().eq_ignore_ascii_case("flagicon2")),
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
            // 本家 {{flagcountry|JPN}}: 旗アイコン＋国名リンク
            let country = args.pos(0).unwrap_or("");
            let name_jp = country_name(country);
            let target = args.get(&["name"]).unwrap_or(name_jp);
            let label = args.pos(1).unwrap_or(target);
            format!("{}&nbsp;{}", flagicon_html(ctx, &args, false),
                wiki_link_html(ctx, target, label))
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
        "sister project" | "Commons" | "Wiktionary" | "Wikiquote" | "Wikisource"
        | "Wikibooks" | "Wikinews" | "Wikiversity" | "Wikivoyage" | "Wikispecies" => {
            sister_project_html(ctx, &args, &raw_name)
        }
        _ if name.starts_with("s-") => {
            succession_html(ctx, &name, &args).unwrap_or_default()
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
                let base = if ctx.lang == "ja" { *ja } else { *en };
                let text = ambox_arg_text(ctx, &name, &args, base);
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

/// Infobox描画（ラベル変換・順序・軍事紛争2列対比・画像）。
fn infobox_html(ctx: &RenderCtx, name: &str, args: &TArgs) -> String {
    let heading = args.get(&["conflict", "title", "名前", "名称", "題名", "name",
            "日本語国名", "略名", "氏名", "都道府県名", "島名", "番組名", "作品名",
            "空港名", "駅名", "路線名", "大学名", "校名", "社名", "党名", "人名", "城名"])
        .map(|s| s.to_string())
        .unwrap_or_else(|| ctx.title.clone());
    let color = INFOBOX_COLORS.iter().find(|(k, _)| *k == name)
        .map(|(_, c)| *c);
    let child = matches!(args.get(&["child"]), Some("yes" | "true" | "1"));
    let military = ["Infobox戦争", "Infobox戦闘", "Infobox軍事紛争"].contains(&name);
    // 本家は combatant3 等があると3列対比になる
    let cols = if military && ["combatant3", "commander3", "strength3", "units3", "casualties3"]
        .iter().any(|k| args.get(&[k]).is_some()) { 3 } else { 2 };
    let mut s = String::new();
    if child {
        s.push_str("<table class=\"infobox infobox-child\"><tbody>");
    } else {
        s.push_str(if military {
            "<table class=\"infobox infobox-military\"><tbody>"
        } else {
            "<table class=\"infobox\"><tbody>"
        });
        // 種別色はCSS変数で渡す。インライン背景色のままだとダークモードで
        // 明るい文字色と淡色背景が同化して見出しが読めなくなるため、
        // theme.css側でダーク時に色を暗く混ぜ直す。
        let (cls, style) = match color {
            Some(c) => ("infobox-title infobox-title-tinted", format!(" style=\"--infobox-tint:{c}\"")),
            None => ("infobox-title", String::new()),
        };
        s.push_str(&format!(
            "<tr><th colspan=\"{cols}\" class=\"{cls}\"{style}>{}</th></tr>",
            render_inline(ctx, &heading)));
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
        if let Some(sub) = args.get(&["原語表記", "orig_title", "原題", "英文名", "english_name", "ふりがな", "よみがな"]) {
            if sub.trim() != heading.trim() {
                s.push_str(&format!("<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>", render_inline(ctx, sub)));
            }
        }
    }
    // 画像（image/画像/国旗、image2/画像2、国章・ロゴも消さず画像スロットで出す）
    for (img_keys, cap_keys) in [
        (&["image", "画像", "image_flag", "国旗", "flag", "symbol"][..],
         &["caption", "説明", "画像説明", "画像キャプション", "キャプション", "説明文", "画像解説"][..]),
        (&["image2", "画像2", "image_coat", "国章", "logo", "ロゴ"][..],
         &["caption2", "説明2", "画像説明2", "ロゴ説明"][..]),
    ] {
        if let Some(filename) = args.get(img_keys) {
            let caption = args.get(cap_keys).unwrap_or("");
            if let Some(f) = ctx.file(filename) {
                let size = args.get(&["imagesize", "image_size", "画像サイズ"])
                    .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                        .collect::<String>().parse::<u32>().ok())
                    .map(|n| n.clamp(40, 400));
                let width_attr = size.map(|n| format!(" width=\"{n}\"")).unwrap_or_default();
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-image\"><a href=\"/wiki/{}\"><img src=\"{}\" alt=\"{}\"{} loading=\"lazy\" decoding=\"async\" /></a>",
                    encode_uri_component(&format!("ファイル:{}", filename.replace(' ', "_"))),
                    esc_html(&f.url), esc_html(caption), width_attr));
                // 見出しと同一の説明は重複表示になるため出さない
                // （例: 見出し「マリー・キュリー」＋説明「マリー・キュリー」）
                if !caption.is_empty() && caption.trim() != heading.trim() {
                    s.push_str(&format!(
                        "<div class=\"infobox-caption\">{}</div>", render_inline(ctx, caption)));
                }
                s.push_str("</td></tr>");
            } else if !caption.is_empty() {
                s.push_str(&format!(
                    "<tr><td colspan=\"{cols}\" class=\"infobox-caption\">{}</td></tr>",
                    render_inline(ctx, caption)));
            }
        }
    }
    let rows = infobox_rows(name, args);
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
    s.push_str("</tbody></table>");
    s
}

enum InfoboxRow {
    Header(String),
    Pair(String, String),
    Full(String),
}

/// Infobox行の構築（除外キー・ラベル変換・順序・座標統合・汎用header/label/data）。
fn infobox_rows(name: &str, args: &TArgs) -> Vec<InfoboxRow> {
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
        fields.push((k.clone(), v.clone(), i));
    }
    // 軍事紛争の旧形式分解
    if ["Infobox戦争", "Infobox戦闘", "Infobox軍事紛争"].contains(&name) {
        fields = decompose_military(fields);
    }
    // 緯度＋経度の統合
    let lat = fields.iter().position(|(k, _, _)| k == "緯度" || k == "latitude");
    let lon = fields.iter().position(|(k, _, _)| k == "経度" || k == "longitude");
    if let (Some(li), Some(lo)) = (lat, lon) {
        let lat_v = fields[li].1.clone();
        let lon_v = fields[lo].1.clone();
        fields[li].0 = "座標".to_string();
        fields[li].1 = format!("北緯{lat_v}度 東経{lon_v}度");
        fields.remove(lo);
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
    // 順序表で安定ソート
    let rank = |k: &str| order.iter().position(|o| *o == k).unwrap_or(usize::MAX);
    fields.sort_by_key(|(k, _, i)| (rank(k), *i));
    // 軍事紛争の正式フィールドはキー名のまま渡す。ここで日本語ラベルへ
    // 変換すると combatant1/2 が両方「衝突した勢力」になって区別できず、
    // military_rows_html の2列対比が効かず同じラベルの行が2つ並んでいた。
    let military = ["Infobox戦争", "Infobox戦闘", "Infobox軍事紛争"].contains(&name);
    const MILITARY_FIELD_KEYS: &[&str] = &[
        "partof", "date", "place", "casus", "result", "status", "territory", "notes",
        "combatant1", "combatant2", "combatant3",
        "commander1", "commander2", "commander3",
        "strength1", "strength2", "strength3",
        "units1", "units2", "units3",
        "casualties1", "casualties2", "casualties3",
    ];
    let mut rows: Vec<InfoboxRow> = fields.into_iter().map(|(k, v, _)| {
        if military && MILITARY_FIELD_KEYS.contains(&k.as_str()) {
            return InfoboxRow::Pair(k, v);
        }
        let label = INFOBOX_LABELS.iter().find(|(key, _)| *key == k)
            .map(|(_, l)| l.to_string()).unwrap_or(k);
        InfoboxRow::Pair(label, v)
    }).collect();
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
    // subbox/module/embed は捨てず全幅行として出す（値がテンプレートなら展開される）
    for key in ["subbox", "module", "embed"] {
        if let Some(v) = args.get(&[key]) {
            if !v.trim().is_empty() { rows.push(InfoboxRow::Full(v.to_string())); }
        }
    }
    // Section1..10（Chembox等のモジュール節）も同様
    for n in 1..=10 {
        if let Some(v) = args.get(&[&format!("Section{n}"), &format!("section{n}")]) {
            if !v.trim().is_empty() { rows.push(InfoboxRow::Full(v.to_string())); }
        }
    }
    rows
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
        if let Some(v) = get(key).or_else(|| legacy.and_then(get)) {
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
            // 同一行に連結された複数ブロックテンプレート
            // （例: {{s-start}}{{s-bef|...}}{{s-ttl|...}}{{s-end}}）
            if depth <= 0 && acc.ends_with("}}") {
                let mut parts: Vec<&str> = Vec::new();
                let mut rest = acc.as_str();
                let mut ok = true;
                while !rest.trim().is_empty() {
                    let r = rest.trim_start();
                    match ssr_template_end(r) {
                        Some(end) if r.starts_with("{{") => {
                            parts.push(&r[2..end - 2]);
                            rest = &r[end..];
                        }
                        _ => { ok = false; break; }
                    }
                }
                if ok && parts.len() > 1 && parts.iter().all(|inner| {
                    let n = canonical_template(
                        ssr_split_template_parts(inner).first()
                            .map(|x| x.trim()).unwrap_or(""));
                    is_block_template(&n) || ctx.templates.contains_key(&n)
                }) {
                    flush_para(&mut blocks, &mut para);
                    flush_list(&mut blocks, &mut list_items);
                    let html: String = parts.iter()
                        .map(|inner| render_template(ctx, inner, true)).collect();
                    blocks.push(Block {
                        kind: "other", level: 0, heading_text: String::new(), html,
                    });
                    li = j;
                    continue;
                }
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
    #[test]
    fn sister_project_args_expand() {
        // 個別指定時は指定分だけ、値がページ名・commonscat・noを展開する
        let html = render_blocks(&ctx(),
            "{{Sisterlinks|東京|wikt=東京|commonscat=Tokyo|n=no}}\n\n本文。");
        assert!(html.contains("ja.wiktionary.org/wiki/%E6%9D%B1%E4%BA%AC"), "{html}");
        assert!(html.contains("commons.wikimedia.org/wiki/Category%3ATokyo"), "{html}");
        assert!(!html.contains("wikinews"), "{html}");
        assert!(html.contains("姉妹プロジェクト"), "{html}");
        // 引数なしは主要プロジェクトへ記事名でリンク
        let html = render_blocks(&ctx(), "{{sister project}}\n\n本文。");
        assert!(html.contains("ja.wikiquote.org"), "{html}");
        assert!(html.contains("wikidata.org"), "{html}");
        // 横長版と個別テンプレート
        let html = render_blocks(&ctx(), "{{SisterlinksN|東京}}\n\n本文。");
        assert!(html.contains("sister-project-horizontal"), "{html}");
        let html = render_blocks(&ctx(), "{{Commons|Category:Tokyo}}\n\n本文。");
        assert!(html.contains("commons.wikimedia.org"), "{html}");
        assert!(!html.contains("wiktionary"), "{html}");
    }

    #[test]
    fn succession_s_start_to_s_end_bundles() {
        let body = "{{s-start}}\n{{s-hou|徳川家}}\n{{s-bef|before=[[徳川家康]]}}\n\
            {{s-ttl|title=征夷大将軍|years=1603年–1605年}}\n{{s-aft|after=徳川秀忠}}\n\
            {{s-bef|新設}}\n{{s-ttl|title=内大臣|years=1603年}}\n{{s-inc}}\n{{s-end}}\n\n本文。";
        let html = render_blocks(&ctx(), body);
        assert!(html.contains("succession-box"), "{html}");
        assert!(html.contains("先代") && html.contains("次代"), "{html}");
        assert!(html.contains("征夷大将軍") && html.contains("1603年–1605年"), "{html}");
        assert!(html.contains("家：徳川家"), "{html}");
        assert!(html.contains("現職"), "{html}");
        assert_eq!(html.matches("<tr>").count() + html.matches("<tr ").count(), 3, "{html}");
        // 同一行連結でも束ねる
        let html = render_blocks(&ctx(),
            "{{s-start}}{{s-new}}{{s-ttl|title=称号|years=2000年}}{{s-non}}{{s-end}}\n\n本文。");
        assert!(html.contains("新設") && html.contains("廃止"), "{html}");
        assert!(!html.contains("template-missing"), "{html}");
    }

    #[test]
    fn flagicon_renders_flag_image() {
        // 本番ファイルが無ければCommons公式Special:FilePath
        let html = render_blocks(&ctx(), "{{flagicon|JPN}} 日本。");
        assert!(html.contains("Special:FilePath/Flag_of_Japan.svg"), "{html}");
        assert!(html.contains("alt=\"日本の旗\""), "{html}");
        // 本番国旗ファイルがあれば自前ホスト優先（韓国=韓国国旗.png）
        let mut c = ctx();
        c.files = vec![SsrFile {
            filename: "韓国国旗.png".into(), caption: String::new(),
            url: "/blobs/files/韓国国旗.png".into(), width: None, height: None,
            placement: String::new(),
        }];
        let html = render_blocks(&c, "{{flagicon|KOR}} 韓国。");
        assert!(html.contains("/blobs/files/韓国国旗.png"), "{html}");
        // flagcountryは旗＋国名リンク、未知コードは壊れた画像にしない
        let html = render_blocks(&ctx(), "{{flagcountry|FRA}}");
        assert!(html.contains("Flag_of_France.svg") && html.contains(">フランス</a>"), "{html}");
        let html = render_blocks(&ctx(), "{{flagicon|XXX}}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("flagicon-fallback"), "{html}");
        // wanted_file_namesが本番国旗候補を拾う
        let names = wanted_file_names("{{flagicon|KOR}}{{flagcountry|日本}}");
        assert!(names.iter().any(|n| n == "韓国国旗.png"), "{names:?}");
        assert!(names.iter().any(|n| n == "日本国旗.png"), "{names:?}");
    }

    #[test]
    fn ambox_args_match_honke_forms() {
        let html = render_blocks(&ctx(), "{{要統合|対象記事}}\n\n本文。");
        assert!(html.contains("「対象記事」との統合が提案されています"), "{html}");
        let html = render_blocks(&ctx(), "{{改名提案|新名称}}\n\n本文。");
        assert!(html.contains("「新名称」への改名が提案されています"), "{html}");
        let html = render_blocks(&ctx(), "{{暫定記事名}}\n\n本文。");
        assert!(html.contains("このページ名「テスト」は暫定的なもの"), "{html}");
        let html = render_blocks(&ctx(), "{{実名|否}}\n\n本文。");
        assert!(html.contains("実名は記述しないでください"), "{html}");
        let html = render_blocks(&ctx(), "{{出典の明記|section=1}}\n\n本文。");
        assert!(html.contains("この節は"), "{html}");
        // 本家照合済み文面の代表例
        let html = render_blocks(&ctx(), "{{中立的な観点}}\n\n本文。");
        assert!(html.contains("中立的な観点に基づく疑問が提出されているか、議論中です"), "{html}");
        let html = render_blocks(&ctx(), "{{削除依頼}}\n\n本文。");
        assert!(html.contains("削除の方針に従って"), "{html}");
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
    // {{flagicon|JPN}} / {{flagcountry|日本}} の本番国旗ファイル候補
    for pat in ["{{flagicon|", "{{flagicon2|", "{{flagcountry|", "{{flag|"] {
        let lower = body.to_lowercase();
        let mut from = 0;
        while let Some(rel) = lower[from..].find(pat) {
            let at = from + rel + pat.len();
            let value: String = body[at..].chars()
                .take_while(|c| *c != '|' && *c != '}' && *c != '\n').collect();
            for cand in flag_local_candidates(value.trim()) {
                push(&cand, &mut out);
            }
            from = at;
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
