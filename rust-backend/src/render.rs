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
    refs: Vec<RefEntry>,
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
    /// 空値も区別する取得（group= の明示指定用）
    fn get_raw(&self, keys: &[&str]) -> Option<String> {
        for k in keys {
            if let Some((_, v)) = self.named.iter().rev().find(|(n, _)| n == k) {
                return Some(v.trim().to_string());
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
                && k.chars().all(|c| c.is_alphanumeric() || " _-$".contains(c) || !c.is_ascii()) {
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
        "hidden begin" | "hidden" => Some("hidden begin"),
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
        "efn2" => Some("efn2"), "efn3" => Some("efn3"), "efn-la" => Some("efn-la"),
        "efn-ua" => Some("efn-ua"), "efn-lr" => Some("efn-lr"),
        "efn-ur" => Some("efn-ur"), "efn-lg" => Some("efn-lg"), "refn" => Some("refn"),
        "notelist2" => Some("notelist2"), "notelist3" => Some("notelist3"),
        "notelist-la" => Some("notelist-la"), "notelist-ua" => Some("notelist-ua"),
        "notelist-lr" => Some("notelist-lr"), "notelist-ur" => Some("notelist-ur"),
        "notelist-lg" => Some("notelist-lg"), "sfnp" => Some("sfnp"),
        "harv" => Some("harv"), "harvnb" => Some("harvnb"), "harvp" => Some("harvp"),
        "harvid" => Some("harvid"), "rp" => Some("rp"),
        "timeline" => Some("Timeline"), "graph" => Some("Graph"),
        "location map" => Some("Location map"), "coord" => Some("coord"),
        "navbox" => Some("Navbox"), "quote" => Some("quote"), "cquote" => Some("cquote"),
        "clear" => Some("clear"), "flagicon" => Some("flagicon"), "chem" => Some("chem"),
        "math" => Some("math"), "convert" => Some("convert"), "cvt" => Some("cvt"),
        "lang" => Some("lang"),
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
        "水族館" | "植物園" | "基礎情報 テーマパーク" | "基礎情報テーマパーク" => Some("Infobox施設/ja-facility"),
        "地震" => Some("Infobox自然現象"),
        "基礎情報 雑誌" | "基礎情報雑誌" => Some("Infoboxメディア/ja-magazine"),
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
            // 本家現行モジュール
            "print" => "Print", "video" => "Video", "audio" => "Audio",
            "video game" => "Video game", "other" => "Other",
            // 旧モジュール名（Print/Video分割前）も受ける
            "manga" => "Manga", "anime" => "Anime", "ova" => "OVA",
            "film" | "movie" => "Film", "drama" => "Drama", "game" => "Game",
            "novel" => "Novel",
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
        // 時代・学問分野等の新規型（英語版の対応テンプレート名。
        // ja/en本家に実在する名前だけを正名とし、実在しない旧名は
        // 後方互換エイリアスとしてのみ残す）
        "infobox historical era" | "infobox era" => Some("Infobox時代"),
        // 学問分野: ja/en本家に専用Infoboxは無い（enはSidebar系、jaも同様）。
        // 正名は日本語名 Infobox学問分野（英語版でもそのまま使う）。
        // "infobox academic discipline" は本家に実在しない旧名で、
        // 既存記事の後方互換のためだけに残す
        "infobox academic discipline" => Some("Infobox学問分野"),
        "infobox landform" => Some("Infobox地形"),
        "infobox tunnel" => Some("Infoboxトンネル"),
        // 宇宙機: 本家実名は en Infobox spaceflight（ミッション）/
        // Infobox spacecraft class（機種）/ Infobox space station（宇宙ステーション）、
        // ja Template:宇宙機。"infobox spacecraft" は本家に実在しない旧名で、
        // 既存記事の後方互換のためだけに残す
        // 細分型は順序競合解消のため保持する（Infobox宇宙機/spaceflight 等。
        // 統合型名で書かれた記事は引数から細分型を推定する）
        "infobox spaceflight" => Some("Infobox宇宙機/spaceflight"),
        "infobox spacecraft class" => Some("Infobox宇宙機/spacecraft-class"),
        "infobox space station" => Some("Infobox宇宙機/space-station"),
        "宇宙機" => Some("Infobox宇宙機/ja-spacecraft"),
        "infobox spacecraft" => Some("Infobox宇宙機"),
        "infobox drug" | "drugbox" => Some("Infobox医薬品"),
        "infobox writing system" | "infobox ws" => Some("Infobox文字"),
        // メディア細分型: 雑誌・新聞・学術雑誌・テレビ/ラジオ局・チャンネル
        "infobox magazine" => Some("Infoboxメディア/magazine"),
        "infobox newspaper" => Some("Infoboxメディア/newspaper"),
        "infobox journal" => Some("Infoboxメディア/journal"),
        "infobox television channel" | "infobox television station"
            => Some("Infoboxメディア/tv-channel"),
        "infobox radio station" => Some("Infoboxメディア/radio"),
        // 施設細分型: 劇場・水族館・植物園・庭園・テーマパーク。
        // en Infobox venue は競技場と共用のため既存の競技場対応を維持し、
        // 劇場（venueへ統合済み）は施設として受ける
        "infobox theatre" | "infobox amusement park"
            => Some("Infobox施設/venue"),
        "infobox aquarium" => Some("Infobox施設/zoo"),
        "infobox botanical garden" | "infobox garden"
            => Some("Infobox施設/garden"),
        "infobox automobile" => Some("Infobox自動車"),
        "infobox aircraft" => Some("Infobox航空機"),
        "infobox ship" => Some("Infobox船舶"),
        "infobox bridge" => Some("Infobox橋"),
        "infobox dam" => Some("Infoboxダム"),
                "infobox art movement" => Some("Infobox文化/art-movement"),
        "infobox dance" => Some("Infobox文化/dance"),
        "infobox music genre" => Some("Infobox文化/music-genre"),
        // 汎用専用型が無い型の細分型エイリアス（自然現象・技術・社会制度）
        "infobox earthquake" | "infobox flood" | "infobox storm"
            | "infobox tropical cyclone" | "infobox wildfire"
            | "infobox tornado" => Some("Infobox自然現象"),
        "infobox electronic component" | "infobox computer hardware"
            => Some("Infobox技術"),
        "infobox legislation" => Some("Infobox社会制度"),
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
                "Infobox組織","Infobox学校","Infobox歌手","Infobox俳優","Infobox作家","Infobox通貨","Infobox民族","Infobox博物館","Infobox寺院","Infobox神社","Infobox惑星","Infobox時代","Infobox学問分野","Infobox自然現象","Infobox技術","Infobox文化","Infobox社会制度","Infobox地形","Infobox施設","Infoboxメディア","Infobox思想","Infoboxトンネル","Infobox宇宙機","Infobox医薬品","Infobox文字","Infobox自動車","Infobox航空機","Infobox船舶","Infobox橋","Infoboxダム"]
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

/// 統合型Infoboxの基底型名。細分型名で書かれた場合 canonical_template は
/// "Infoboxメディア/magazine" のように細分型IDを保持する（表示順の競合
/// 解消用）。色・ラベル・統合順は基底型で引く。animangaモジュール
/// （Infobox animanga/Print）は対象外。
fn infobox_base(name: &str) -> &str {
    match name.split_once('/') {
        Some((base, _)) if ["Infobox文化", "Infobox施設", "Infoboxメディア",
                             "Infobox宇宙機"].contains(&base) => base,
        _ => name,
    }
}

/// 明示された細分型ID（無ければ None。統合型名の場合は引数から推定する）。
fn infobox_subtype(name: &str) -> Option<&str> {
    match name.split_once('/') {
        Some((base, sub)) if infobox_base(name) == base && base != name
            => Some(sub),
        _ => None,
    }
}

/// 統合型名で書かれた記事の細分型推定。引数の組み合わせが細分型固有の
/// ものだけを判定し、曖昧な場合は None（統合順のまま）にする。
fn infobox_infer_subtype(base: &str, args: &TArgs) -> Option<&'static str> {
    let has = |keys: &[&str]| args.get(keys).is_some();
    match base {
        "Infobox文化" => {
            if has(&["signature", "tempo", "related_dances", "拍子", "テンポ",
                     "関連する踊り"]) {
                Some("dance")
            } else if has(&["stylistic_origins", "cultural_origins", "様式的起源",
                            "文化的起源", "derivatives", "subgenres",
                            "fusiongenres", "派生ジャンル", "サブジャンル",
                            "融合ジャンル"]) {
                Some("music-genre")
            } else if has(&["branch", "majorfigures", "yearsactive",
                            "主要人物"]) {
                Some("art-movement")
            } else { None }
        }
        "Infobox施設" => {
            if has(&["専門分野", "事業主体", "管理運営", "頭数",
                     "主な飼育動物"]) {
                Some("ja-facility")
            } else if has(&["largest_tank_vol", "total_tank_vol",
                            "num_animals", "最大水槽容量", "水槽総容量"]) {
                Some("zoo")
            } else if has(&["capacity", "seating_type", "suites",
                            "record_attendance", "収容人員", "座席形式"]) {
                Some("venue")
            } else if has(&["plants", "collections", "植物"])
                && has(&["visitors", "visitation_num", "来園者数"]) {
                Some("garden")
            } else { None }
        }
        "Infoboxメディア" => {
            if has(&["callsign", "sister_stations", "airdate",
                     "コールサイン", "姉妹局"]) {
                Some("radio")
            } else if has(&["network", "picture_format", "sister_channels",
                            "subchannels", "tv_stations", "ネットワーク",
                            "映像形式", "姉妹チャンネル", "サブチャンネル"]) {
                Some("tv-channel")
            } else if has(&["英文誌名", "編集部名", "編集人1氏名",
                            "編集人2氏名", "雑誌名コード"]) {
                Some("ja-magazine")
            } else if has(&["discipline", "impact", "openaccess"]) {
                Some("journal")
            } else if has(&["chief_editor", "chiefeditor", "news_editor"])
                || (has(&["owner", "owners", "所有者"])
                    && has(&["headquarters", "本社所在地"])) {
                Some("newspaper")
            } else if has(&["editor", "editor_title", "previous_editor",
                            "staff_writer"])
                || (has(&["category", "分類"])
                    && has(&["frequency", "刊行頻度", "発行頻度"])) {
                Some("magazine")
            } else { None }
        }
        "Infobox宇宙機" => {
            if has(&["station", "space_station", "宇宙ステーション"])
                || (has(&["crew", "乗員"]) && has(&["sign", "carrier_rocket",
                                                  "launch_pad", "発射台"])) {
                Some("space-station")
            } else if has(&["constellation", "payload_capacity",
                            "applications", "コンステレーション", "搭載能力"]) {
                Some("spacecraft-class")
            } else if has(&["mission_type", "COSPAR_ID", "SATCAT",
                            "launch_mass", "ミッション種別", "打上げ時質量"]) {
                Some("spaceflight")
            } else if has(&["所属", "主製造業者", "打上げ日時", "観測対象",
                            "設計寿命"]) {
                Some("ja-spacecraft")
            } else { None }
        }
        _ => None,
    }
}

/// Infoboxラベル（ja/en分離）。日本語版は本家jaラベル表、英語版は
/// en本家ラベル上書き表＋キー名の機械変換（文頭大文字・空白区切り・
/// 略語は大文字）。英語版で日本語ラベルを出さないための分離。
fn infobox_label(ctx: &RenderCtx, name: &str, key: &str) -> String {
    let base = infobox_base(name);
    if ctx.lang == "ja" {
        return INFOBOX_TYPE_LABELS.iter()
            .find(|(t, k, _)| *t == base && *k == key)
            .map(|(_, _, l)| l.to_string())
            .or_else(|| INFOBOX_LABELS.iter().find(|(k, _)| *k == key)
                .map(|(_, l)| l.to_string()))
            .unwrap_or_else(|| key.to_string());
    }
    if let Some((_, _, l)) = INFOBOX_TYPE_LABELS_EN.iter()
        .find(|(t, k, _)| *t == base && *k == key) {
        return l.to_string();
    }
    if let Some((_, l)) = INFOBOX_LABELS_EN.iter().find(|(k, _)| *k == key) {
        return l.to_string();
    }
    // 日本語キーのうち訳表に無いものはそのまま（値側の言語と揃うため。
    // 主要キーは INFOBOX_LABELS_EN に訳を用意済み）
    if !key.is_ascii() {
        return key.to_string();
    }
    // 英語キーの機械変換: birth_place→Birth place、ISSN→ISSN、
    // editor2→Editor、area_km2→Area km² 等。本家ラベルと異なる主要な
    // ものは上書き表で吸収済み。
    const ACRONYMS: &[&str] = &["issn", "eissn", "isbn", "url", "id", "gdp",
        "iso", "iata", "icao", "cas", "atc", "iupac", "smiles", "inchi",
        "inchikey", "unii", "einecs", "kegg", "chebi", "chembl", "pubchem",
        "chemspider", "drugbank", "nfpa", "ghs", "cospar", "satcat", "os",
        "tv", "ai", "ph", "ld50", "lc50", "icd10", "cctld", "utc"];
    let mut words: Vec<String> = Vec::new();
    for w in key.split(['_', ' ', '-']) {
        if w.is_empty() { continue; }
        let lower = w.to_lowercase();
        // editor2 / label1 の末尾数字はラベルに出さない
        let stem = lower.trim_end_matches(|c: char| c.is_ascii_digit());
        if stem.is_empty() { continue; }
        if ACRONYMS.contains(&stem) {
            words.push(match stem {
                "eissn" => "eISSN".to_string(),
                "cctld" => "ccTLD".to_string(),
                "ph" => "pH".to_string(),
                other => other.to_uppercase(),
            });
        } else if stem == "km2" {
            words.push("km²".to_string());
        } else if stem == "mi2" {
            words.push("sq mi".to_string());
        } else {
            words.push(stem.to_string());
        }
    }
    if words.is_empty() { return key.to_string(); }
    let mut label = words.join(" ");
    // 文頭大文字（本家enラベルは sentence case）。略語始まりはそのまま
    let first = label.chars().next().unwrap_or(' ');
    if first.is_ascii_lowercase() {
        label.replace_range(..1, &first.to_ascii_uppercase().to_string());
    }
    label
}

const HATNOTE_TEMPLATES: &[&str] = &[
    "main", "main list", "see also", "hatnote", "about", "otheruses", "otheruses2",
    "otheruseslist", "redirect", "redirect2", "redirect3", "混同", "簡易区別", "別人",
    "dablink", "details",
];

fn is_block_template(name: &str) -> bool {
    is_infobox(name)
        || HATNOTE_TEMPLATES.contains(&name)
        || name.starts_with("notelist")
        || ["告知", "嘘記事", "ユーモア格付け", "要出典", "reflist", "Navbox", "Timeline", "Graph", "Location map",
            "quote", "cquote", "Multiple issues", "clear", "coord", "succession box",
            "sister project", "Commons", "Wiktionary", "Wikiquote", "Wikisource",
            "Wikibooks", "Wikinews", "Wikiversity", "Wikivoyage", "Wikispecies",
            "s-start", "s-end", "s-bef", "s-ttl", "s-aft", "s-new", "s-non",
            "s-inc", "s-vac", "s-tul", "s-pre", "s-break", "s-ref", "s-hou",
            "s-reg", "s-roy", "s-pol", "s-off", "s-gov", "s-edu", "s-ach",
            "s-civ", "s-cul", "s-rel", "s-sports", "s-awd", "s-award",
            "Authority control", "hidden begin", "hidden end", "election box candidate",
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
                    // マーカー番号は脚注エントリ番号。表示ラベルは
                    // グループ内通し番号（[1] / [注釈 1] / [a] 等）
                    let (label, anchor) = if n >= 1 && n <= ctx.refs.len() {
                        (ref_label(&ctx.refs, n - 1), ref_anchor(&ctx.refs, n - 1))
                    } else {
                        (format!("{n}"), format!("cite_note-{n}"))
                    };
                    out.push_str(&format!(
                        "<sup class=\"reference\"><a href=\"#{anchor}\">[{label}]</a></sup>"));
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
            // styleは許可プロパティのみ通す。id/class は安全な文字だけ通す
            // （CS1 ref=harv の CITEREF アンカー等に必要）
            let style = ssr_attr(tag_inner, "style").map(|s| sanitize_style(&s))
                .filter(|s| !s.is_empty())
                .map(|s| format!(" style=\"{}\"", esc_html(&s)))
                .unwrap_or_default();
            let id = ssr_attr(tag_inner, "id")
                .filter(|v| !v.is_empty() && v.chars().all(|c| {
                    c.is_alphanumeric() || c == '_' || c == '-' || c == '.'
                }))
                .map(|v| format!(" id=\"{}\"", esc_html(&v)))
                .unwrap_or_default();
            let class = ssr_attr(tag_inner, "class")
                .map(|v| v.split_whitespace()
                    .filter(|t| t.chars().all(|c| {
                        c.is_ascii_alphanumeric() || c == '-' || c == '_'
                    }))
                    .collect::<Vec<_>>().join(" "))
                .filter(|v| !v.is_empty())
                .map(|v| format!(" class=\"{v}\""))
                .unwrap_or_default();
            // title は COinS（Z3988）メタデータ等に必要。値全体をエスケープする
            let title = ssr_attr(tag_inner, "title")
                .map(|v| format!(" title=\"{}\"", esc_html(&v)))
                .unwrap_or_default();
            let tag = if tag_name == "font" { "span" } else { tag_name.as_str() };
            format!("<{tag}{id}{class}{style}{title}>{}</{tag}>", render_inline(ctx, inner))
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
        "日本国" => "日本",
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
            "日本" | "日本国" => "Flag_of_Japan.svg",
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
    if code.trim().is_empty() { return String::new(); }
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
    // {{GHS01}}〜{{GHS09}} 単体ピクトグラム、{{NFPA 704|H=|F=|R=|S=}}
    if name.len() == 5 && name.starts_with("GHS")
        && name[3..].chars().all(|c| c.is_ascii_digit()) {
        if let Ok(code) = name[3..].parse::<u8>() {
            if (1..=9).contains(&code) {
                return ghs_pictogram_html(code, &ctx.lang);
            }
        }
    }
    if name.eq_ignore_ascii_case("NFPA 704") || name.eq_ignore_ascii_case("NFPA704") {
        return nfpa_diamond_html(
            args.get(&["H", "health", "NFPA-H"]).unwrap_or(""),
            args.get(&["F", "fire", "flammability", "NFPA-F"]).unwrap_or(""),
            args.get(&["R", "reactivity", "NFPA-R"]).unwrap_or(""),
            args.get(&["S", "special", "NFPA-S"]).unwrap_or(""),
            &ctx.lang);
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
                "reflist" => {
            // {{reflist|列数 or 列幅|group=…|liststyle=…|refs=…}}
            // refs= の定義は抽出段階で登録済み
            let group = args.get_raw(&["group"]).unwrap_or_default();
            references_html(ctx, &group,
                args.get(&["colwidth"]).or_else(|| args.pos(0)),
                args.get(&["liststyle"]))
        }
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
        "convert" | "cvt" | "変換" => convert_html(ctx, &args, name == "cvt"),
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
            // 本家 Template:Hidden begin: {{hidden begin|title=題名}}
            // …内容… {{hidden end}} の対で使い、初期状態は折りたたみ。
            // expand / expanded に値があるときだけ初期展開する。
            // 従来の Musepedia 形式 {{hidden begin|題名|内容}}（第2引数に
            // 内容を入れる単体形式）と header/content 名前付きも受ける。
            let title = args.get(&["title", "header", "題名"])
                .or_else(|| args.pos(0)).unwrap_or("");
            let expanded = args.get(&["expand", "expanded"])
                .map(|v| !matches!(v.trim().to_lowercase().as_str(),
                                    "" | "no" | "false" | "0"))
                .unwrap_or(false);
            let open = if expanded { " open" } else { "" };
            let toggle_left = matches!(
                args.get(&["toggle", "showhide"]),
                Some(v) if v.trim().eq_ignore_ascii_case("left"));
            let class = if toggle_left {
                "hidden-begin hidden-begin-toggle-left"
            } else { "hidden-begin" };
            let summary = format!("<summary>{}</summary>",
                render_inline(ctx, title));
            match args.get(&["content", "contents", "text", "内容"])
                .or_else(|| args.pos(1)) {
                // 単体形式: 内容まで含めて1つの details で閉じる
                Some(body) => format!(
                    "<details class=\"{class}\"{open}>{summary}{}</details>",
                    render_inline(ctx, body)),
                // 対形式: 開きタグだけ出し、{{hidden end}} で閉じる。
                // 間のブロック（段落・リスト・表）はそのまま details の
                // 中に入るため、初期状態で折りたたまれる。
                None => format!("<details class=\"{class}\"{open}>{summary}"),
            }
        }
        "hidden end" => "</details>".to_string(),
        _ if efn_default_group(&name, &ctx.lang).is_some() => {
            // 通常は ssr_extract_refs が脚注として抽出する。抽出されなかった
            // 場合（ユーザー定義テンプレート内・表示例等）は注釈マーカーとして出す。
            let note = args.pos(0).unwrap_or("");
            let group = args.get(&["group"])
                .unwrap_or_else(|| efn_default_group(&name, &ctx.lang).unwrap_or(""));
            let label = match group {
                "" => "注".to_string(),
                "lower-alpha" | "upper-alpha" | "lower-roman" | "upper-roman"
                | "lower-greek" | "decimal" => "注".to_string(),
                g => g.to_string(),
            };
            format!("<sup class=\"reference\" title=\"{}\">[{label}]</sup>",
                esc_html(note))
        }
        _ if notelist_default_group(&name, &ctx.lang).is_some() => {
            let group = args.get_raw(&["group"])
                .unwrap_or_else(|| notelist_default_group(&name, &ctx.lang)
                    .unwrap_or("").to_string());
            references_html(ctx, &group,
                args.get(&["colwidth"]).or_else(|| args.pos(0)),
                args.get(&["liststyle"]))
        }
        "sfn" | "sfnp" => {
            // 通常は脚注化される。抽出されなかった場合は
            // CITEREFへの上付きリンクとして出す（本家の脚注内表示相当）
            let parts = ssr_split_template_parts(inner);
            match sfn_label(&parts, &ctx.lang, name == "sfnp") {
                Some((label, id, _)) => format!(
                    "<sup class=\"reference\"><a href=\"#{id}\">[{}]</a></sup>",
                    esc_html(&label)),
                None => String::new(),
            }
        }
        "harv" | "harvnb" | "harvp" => {
            // {{harv|著者|年|p=…}} インライン著者・年引用（括弧付き）
            let parts = ssr_split_template_parts(inner);
            match sfn_label(&parts, &ctx.lang, name == "harvp") {
                Some((label, id, _)) => {
                    if name == "harvnb" {
                        format!("<a href=\"#{id}\">{}</a>", esc_html(&label))
                    } else {
                        format!("(<a href=\"#{id}\">{}</a>)", esc_html(&label))
                    }
                }
                None => String::new(),
            }
        }
        "harvid" => {
            // {{harvid|ID|表示文}} CITEREFアンカー付き表示
            let id = args.pos(0).unwrap_or("");
            let text = args.pos(1).unwrap_or(id);
            format!("<span class=\"citation\" id=\"{}\">{}</span>",
                esc_html(id), render_inline(ctx, text))
        }
        "rp" => {
            // {{rp|ページ}} 脚注直後のページ位置指定（本家 Template:Rp）
            let page = args.pos(0).unwrap_or("");
            if page.is_empty() { String::new() }
            else { format!("<sup class=\"reference\">:{}</sup>", esc_html(page)) }
        }
        "harvard citation" => {
            // {{harvard citation|著者…|年|title=書名|publisher=出版社|isbn=…}}
            // sfn/harv のリンク先（id=CITEREF著者年）
            let parts = ssr_split_template_parts(inner);
            let (label, id, _) = sfn_label(&parts, &ctx.lang, false)
                .unwrap_or_default();
            let title = args.get(&["title", "題名"]).unwrap_or("");
            let publisher = args.get(&["publisher", "出版社"]).unwrap_or("");
            let location = args.get(&["location", "出版地"]).unwrap_or("");
            let isbn = args.get(&["isbn", "ISBN"]).unwrap_or("");
            let mut s = format!("<span class=\"citation\" id=\"{}\">",
                esc_html(&id));
            if !label.is_empty() {
                // ラベル末尾の p. 等は参考文献側では出さない
                let head = label.split(", p.").next().unwrap_or(&label);
                let head = head.split(", pp.").next().unwrap_or(head);
                s.push_str(&format!("{} ", esc_html(head.trim())));
            }
            if !title.is_empty() {
                s.push_str(&format!("『{}』", render_inline(ctx, title)));
            }
            if !location.is_empty() {
                s.push_str(&format!("、{}", render_inline(ctx, location)));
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
        "youtube" => {
            // {{#youtube:VIDEO_ID}} YouTube埋め込み（下記 youtube_embed_html）
            youtube_embed_html(&arg(0))
        }
        "ev" => {
            // {{#ev:youtube|VIDEO_ID|…}} EmbedVideo互換。対応サービスはYouTubeのみ
            if arg(0).eq_ignore_ascii_case("youtube") {
                youtube_embed_html(&arg(1))
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

/// YouTube埋め込みHTML（{{#youtube:VIDEO_ID}} / {{#ev:youtube|VIDEO_ID}}）。
/// セキュリティ: 動画IDは [A-Za-z0-9_-]{11} の厳密一致を通ったものだけを使い、
/// URLは www.youtube-nocookie.com/embed/ 固定で組み立てる。
/// 任意URL・任意HTMLは一切通さない（不一致なら空文字＝何も描画しない）。
fn youtube_embed_html(id: &str) -> String {
    let id = id.trim();
    let valid = id.len() == 11
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !valid {
        return String::new();
    }
    format!(
        "<div class=\"youtube-embed\" style=\"position:relative;width:100%;\
         aspect-ratio:16/9;margin:0.5em 0\">\
         <iframe src=\"https://www.youtube-nocookie.com/embed/{id}\" \
         style=\"position:absolute;inset:0;width:100%;height:100%;border:0\" \
         loading=\"lazy\" title=\"YouTube video player\" \
         allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; \
         gyroscope; picture-in-picture; web-share\" allowfullscreen \
         referrerpolicy=\"strict-origin-when-cross-origin\"></iframe></div>"
    )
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

/// Convert単位表（code, 次元, 基準単位への係数, 記号, 日本語名, 英語名単数, 英語名複数）。
/// recip=true は燃費等の逆数単位（基準値 = factor / 値）。
/// prefix_symbol は通貨等で値の前に付く記号（symbol は値の後ろに付く部分）。
struct ConvertUnitDef {
    code: &'static str, dim: &'static str, factor: f64,
    symbol: &'static str, ja: &'static str,
    en: &'static str, en_pl: &'static str,
    recip: bool, prefix_symbol: &'static str,
}
const CU: ConvertUnitDef = ConvertUnitDef {
    code: "", dim: "", factor: 1.0, symbol: "", ja: "", en: "", en_pl: "",
    recip: false, prefix_symbol: "",
};
/// 実行時単位（接頭辞生成・per単位・通貨/面積等の合成単位を含む）。
#[derive(Clone)]
struct ConvertUnit {
    code: String, dim: String, factor: f64,
    symbol: String, ja: String, en: String, en_pl: String,
    recip: bool, prefix_symbol: String,
}
impl From<&ConvertUnitDef> for ConvertUnit {
    fn from(d: &ConvertUnitDef) -> Self {
        ConvertUnit {
            code: d.code.into(), dim: d.dim.into(), factor: d.factor,
            symbol: d.symbol.into(), ja: d.ja.into(), en: d.en.into(),
            en_pl: d.en_pl.into(), recip: d.recip,
            prefix_symbol: d.prefix_symbol.into(),
        }
    }
}
const CONVERT_UNITS: &[ConvertUnitDef] = &[
    // 長さ（基準 m）
    ConvertUnitDef { code: "nm", dim: "length", factor: 1e-9, symbol: "nm", ja: "ナノメートル", en: "nanometre", en_pl: "nanometres", ..CU },
    ConvertUnitDef { code: "um", dim: "length", factor: 1e-6, symbol: "µm", ja: "マイクロメートル", en: "micrometre", en_pl: "micrometres", ..CU },
    ConvertUnitDef { code: "mm", dim: "length", factor: 0.001, symbol: "mm", ja: "ミリメートル", en: "millimetre", en_pl: "millimetres", ..CU },
    ConvertUnitDef { code: "cm", dim: "length", factor: 0.01, symbol: "cm", ja: "センチメートル", en: "centimetre", en_pl: "centimetres", ..CU },
    ConvertUnitDef { code: "m", dim: "length", factor: 1.0, symbol: "m", ja: "メートル", en: "metre", en_pl: "metres", ..CU },
    ConvertUnitDef { code: "km", dim: "length", factor: 1000.0, symbol: "km", ja: "キロメートル", en: "kilometre", en_pl: "kilometres", ..CU },
    ConvertUnitDef { code: "in", dim: "length", factor: 0.0254, symbol: "in", ja: "インチ", en: "inch", en_pl: "inches", ..CU },
    ConvertUnitDef { code: "ft", dim: "length", factor: 0.3048, symbol: "ft", ja: "フィート", en: "foot", en_pl: "feet", ..CU },
    ConvertUnitDef { code: "yd", dim: "length", factor: 0.9144, symbol: "yd", ja: "ヤード", en: "yard", en_pl: "yards", ..CU },
    ConvertUnitDef { code: "mi", dim: "length", factor: 1609.344, symbol: "mi", ja: "マイル", en: "mile", en_pl: "miles", ..CU },
    ConvertUnitDef { code: "nmi", dim: "length", factor: 1852.0, symbol: "nmi", ja: "海里", en: "nautical mile", en_pl: "nautical miles", ..CU },
    ConvertUnitDef { code: "寸", dim: "length", factor: 0.030303, symbol: "寸", ja: "寸", en: "sun", en_pl: "sun", ..CU },
    ConvertUnitDef { code: "尺", dim: "length", factor: 0.30303, symbol: "尺", ja: "尺", en: "shaku", en_pl: "shaku", ..CU },
    ConvertUnitDef { code: "間", dim: "length", factor: 1.81818, symbol: "間", ja: "間", en: "ken", en_pl: "ken", ..CU },
    ConvertUnitDef { code: "町", dim: "length", factor: 109.0909, symbol: "町", ja: "町", en: "chō", en_pl: "chō", ..CU },
    ConvertUnitDef { code: "里", dim: "length", factor: 3927.2727, symbol: "里", ja: "里", en: "ri", en_pl: "ri", ..CU },
    // 質量（基準 kg）
    ConvertUnitDef { code: "mg", dim: "mass", factor: 1e-6, symbol: "mg", ja: "ミリグラム", en: "milligram", en_pl: "milligrams", ..CU },
    ConvertUnitDef { code: "g", dim: "mass", factor: 0.001, symbol: "g", ja: "グラム", en: "gram", en_pl: "grams", ..CU },
    ConvertUnitDef { code: "kg", dim: "mass", factor: 1.0, symbol: "kg", ja: "キログラム", en: "kilogram", en_pl: "kilograms", ..CU },
    ConvertUnitDef { code: "t", dim: "mass", factor: 1000.0, symbol: "t", ja: "トン", en: "tonne", en_pl: "tonnes", ..CU },
    ConvertUnitDef { code: "ton", dim: "mass", factor: 907.18474, symbol: "ton", ja: "ショートトン", en: "short ton", en_pl: "short tons", ..CU },
    ConvertUnitDef { code: "oz", dim: "mass", factor: 0.028349523125, symbol: "oz", ja: "オンス", en: "ounce", en_pl: "ounces", ..CU },
    ConvertUnitDef { code: "lb", dim: "mass", factor: 0.45359237, symbol: "lb", ja: "ポンド", en: "pound", en_pl: "pounds", ..CU },
    ConvertUnitDef { code: "st", dim: "mass", factor: 6.35029318, symbol: "st", ja: "ストーン", en: "stone", en_pl: "stone", ..CU },
    ConvertUnitDef { code: "gr", dim: "mass", factor: 0.00006479891, symbol: "gr", ja: "グレーン", en: "grain", en_pl: "grains", ..CU },
    ConvertUnitDef { code: "貫", dim: "mass", factor: 3.75, symbol: "貫", ja: "貫", en: "kan", en_pl: "kan", ..CU },
    ConvertUnitDef { code: "斤", dim: "mass", factor: 0.6, symbol: "斤", ja: "斤", en: "kin", en_pl: "kin", ..CU },
    // 面積（基準 m2）
    ConvertUnitDef { code: "mm2", dim: "area", factor: 1e-6, symbol: "mm²", ja: "平方ミリメートル", en: "square millimetre", en_pl: "square millimetres", ..CU },
    ConvertUnitDef { code: "cm2", dim: "area", factor: 0.0001, symbol: "cm²", ja: "平方センチメートル", en: "square centimetre", en_pl: "square centimetres", ..CU },
    ConvertUnitDef { code: "m2", dim: "area", factor: 1.0, symbol: "m²", ja: "平方メートル", en: "square metre", en_pl: "square metres", ..CU },
    ConvertUnitDef { code: "km2", dim: "area", factor: 1e6, symbol: "km²", ja: "平方キロメートル", en: "square kilometre", en_pl: "square kilometres", ..CU },
    ConvertUnitDef { code: "ha", dim: "area", factor: 10000.0, symbol: "ha", ja: "ヘクタール", en: "hectare", en_pl: "hectares", ..CU },
    ConvertUnitDef { code: "sqin", dim: "area", factor: 0.00064516, symbol: "sq in", ja: "平方インチ", en: "square inch", en_pl: "square inches", ..CU },
    ConvertUnitDef { code: "sqft", dim: "area", factor: 0.09290304, symbol: "sq ft", ja: "平方フィート", en: "square foot", en_pl: "square feet", ..CU },
    ConvertUnitDef { code: "sqyd", dim: "area", factor: 0.83612736, symbol: "sq yd", ja: "平方ヤード", en: "square yard", en_pl: "square yards", ..CU },
    ConvertUnitDef { code: "acre", dim: "area", factor: 4046.8564224, symbol: "acre", ja: "エーカー", en: "acre", en_pl: "acres", ..CU },
    ConvertUnitDef { code: "sqmi", dim: "area", factor: 2589988.110336, symbol: "sq mi", ja: "平方マイル", en: "square mile", en_pl: "square miles", ..CU },
    ConvertUnitDef { code: "坪", dim: "area", factor: 3.305785, symbol: "坪", ja: "坪", en: "tsubo", en_pl: "tsubo", ..CU },
    ConvertUnitDef { code: "畝", dim: "area", factor: 99.17355, symbol: "畝", ja: "畝", en: "se", en_pl: "se", ..CU },
    ConvertUnitDef { code: "反", dim: "area", factor: 991.7355, symbol: "反", ja: "反", en: "tan", en_pl: "tan", ..CU },
    // 体積（基準 L）
    ConvertUnitDef { code: "ml", dim: "volume", factor: 0.001, symbol: "ml", ja: "ミリリットル", en: "millilitre", en_pl: "millilitres", ..CU },
    ConvertUnitDef { code: "cl", dim: "volume", factor: 0.01, symbol: "cl", ja: "センチリットル", en: "centilitre", en_pl: "centilitres", ..CU },
    ConvertUnitDef { code: "dl", dim: "volume", factor: 0.1, symbol: "dl", ja: "デシリットル", en: "decilitre", en_pl: "decilitres", ..CU },
    ConvertUnitDef { code: "L", dim: "volume", factor: 1.0, symbol: "L", ja: "リットル", en: "litre", en_pl: "litres", ..CU },
    ConvertUnitDef { code: "m3", dim: "volume", factor: 1000.0, symbol: "m³", ja: "立方メートル", en: "cubic metre", en_pl: "cubic metres", ..CU },
    ConvertUnitDef { code: "cm3", dim: "volume", factor: 0.001, symbol: "cm³", ja: "立方センチメートル", en: "cubic centimetre", en_pl: "cubic centimetres", ..CU },
    ConvertUnitDef { code: "mm3", dim: "volume", factor: 1e-6, symbol: "mm³", ja: "立方ミリメートル", en: "cubic millimetre", en_pl: "cubic millimetres", ..CU },
    ConvertUnitDef { code: "gal", dim: "volume", factor: 3.785411784, symbol: "gal", ja: "ガロン", en: "gallon", en_pl: "gallons", ..CU },
    ConvertUnitDef { code: "impgal", dim: "volume", factor: 4.54609, symbol: "imp gal", ja: "英ガロン", en: "imperial gallon", en_pl: "imperial gallons", ..CU },
    ConvertUnitDef { code: "floz", dim: "volume", factor: 0.0295735295625, symbol: "fl oz", ja: "液量オンス", en: "fluid ounce", en_pl: "fluid ounces", ..CU },
    ConvertUnitDef { code: "pt", dim: "volume", factor: 0.473176473, symbol: "pt", ja: "パイント", en: "pint", en_pl: "pints", ..CU },
    ConvertUnitDef { code: "qt", dim: "volume", factor: 0.946352946, symbol: "qt", ja: "クォート", en: "quart", en_pl: "quarts", ..CU },
    ConvertUnitDef { code: "cuin", dim: "volume", factor: 0.016387064, symbol: "cu in", ja: "立方インチ", en: "cubic inch", en_pl: "cubic inches", ..CU },
    ConvertUnitDef { code: "cuft", dim: "volume", factor: 28.316846592, symbol: "cu ft", ja: "立方フィート", en: "cubic foot", en_pl: "cubic feet", ..CU },
    ConvertUnitDef { code: "cuyd", dim: "volume", factor: 764.554857984, symbol: "cu yd", ja: "立方ヤード", en: "cubic yard", en_pl: "cubic yards", ..CU },
    ConvertUnitDef { code: "合", dim: "volume", factor: 0.18039, symbol: "合", ja: "合", en: "gō", en_pl: "gō", ..CU },
    ConvertUnitDef { code: "升", dim: "volume", factor: 1.8039, symbol: "升", ja: "升", en: "shō", en_pl: "shō", ..CU },
    ConvertUnitDef { code: "斗", dim: "volume", factor: 18.039, symbol: "斗", ja: "斗", en: "to", en_pl: "to", ..CU },
    // 速度（基準 km/h）
    ConvertUnitDef { code: "km/h", dim: "speed", factor: 1.0, symbol: "km/h", ja: "キロメートル毎時", en: "kilometre per hour", en_pl: "kilometres per hour", ..CU },
    ConvertUnitDef { code: "mph", dim: "speed", factor: 1.609344, symbol: "mph", ja: "マイル毎時", en: "mile per hour", en_pl: "miles per hour", ..CU },
    ConvertUnitDef { code: "m/s", dim: "speed", factor: 3.6, symbol: "m/s", ja: "メートル毎秒", en: "metre per second", en_pl: "metres per second", ..CU },
    ConvertUnitDef { code: "kn", dim: "speed", factor: 1.852, symbol: "kn", ja: "ノット", en: "knot", en_pl: "knots", ..CU },
    ConvertUnitDef { code: "ft/s", dim: "speed", factor: 1.09728, symbol: "ft/s", ja: "フィート毎秒", en: "foot per second", en_pl: "feet per second", ..CU },
    // 圧力（基準 Pa）
    ConvertUnitDef { code: "Pa", dim: "pressure", factor: 1.0, symbol: "Pa", ja: "パスカル", en: "pascal", en_pl: "pascals", ..CU },
    ConvertUnitDef { code: "hPa", dim: "pressure", factor: 100.0, symbol: "hPa", ja: "ヘクトパスカル", en: "hectopascal", en_pl: "hectopascals", ..CU },
    ConvertUnitDef { code: "kPa", dim: "pressure", factor: 1000.0, symbol: "kPa", ja: "キロパスカル", en: "kilopascal", en_pl: "kilopascals", ..CU },
    ConvertUnitDef { code: "MPa", dim: "pressure", factor: 1e6, symbol: "MPa", ja: "メガパスカル", en: "megapascal", en_pl: "megapascals", ..CU },
    ConvertUnitDef { code: "GPa", dim: "pressure", factor: 1e9, symbol: "GPa", ja: "ギガパスカル", en: "gigapascal", en_pl: "gigapascals", ..CU },
    ConvertUnitDef { code: "bar", dim: "pressure", factor: 100000.0, symbol: "bar", ja: "バール", en: "bar", en_pl: "bars", ..CU },
    ConvertUnitDef { code: "mbar", dim: "pressure", factor: 100.0, symbol: "mbar", ja: "ミリバール", en: "millibar", en_pl: "millibars", ..CU },
    ConvertUnitDef { code: "atm", dim: "pressure", factor: 101325.0, symbol: "atm", ja: "気圧", en: "atmosphere", en_pl: "atmospheres", ..CU },
    ConvertUnitDef { code: "psi", dim: "pressure", factor: 6894.757, symbol: "psi", ja: "psi", en: "pound per square inch", en_pl: "pounds per square inch", ..CU },
    ConvertUnitDef { code: "mmHg", dim: "pressure", factor: 133.322, symbol: "mmHg", ja: "水銀柱ミリメートル", en: "millimetre of mercury", en_pl: "millimetres of mercury", ..CU },
    ConvertUnitDef { code: "inHg", dim: "pressure", factor: 3386.389, symbol: "inHg", ja: "水銀柱インチ", en: "inch of mercury", en_pl: "inches of mercury", ..CU },
    // エネルギー（基準 J）・電力（基準 W）・力（基準 N）・トルク（基準 N·m）
    ConvertUnitDef { code: "J", dim: "energy", factor: 1.0, symbol: "J", ja: "ジュール", en: "joule", en_pl: "joules", ..CU },
    ConvertUnitDef { code: "kJ", dim: "energy", factor: 1000.0, symbol: "kJ", ja: "キロジュール", en: "kilojoule", en_pl: "kilojoules", ..CU },
    ConvertUnitDef { code: "MJ", dim: "energy", factor: 1e6, symbol: "MJ", ja: "メガジュール", en: "megajoule", en_pl: "megajoules", ..CU },
    ConvertUnitDef { code: "cal", dim: "energy", factor: 4.184, symbol: "cal", ja: "カロリー", en: "calorie", en_pl: "calories", ..CU },
    ConvertUnitDef { code: "kcal", dim: "energy", factor: 4184.0, symbol: "kcal", ja: "キロカロリー", en: "kilocalorie", en_pl: "kilocalories", ..CU },
    ConvertUnitDef { code: "Wh", dim: "energy", factor: 3600.0, symbol: "Wh", ja: "ワット時", en: "watt-hour", en_pl: "watt-hours", ..CU },
    ConvertUnitDef { code: "kWh", dim: "energy", factor: 3.6e6, symbol: "kWh", ja: "キロワット時", en: "kilowatt-hour", en_pl: "kilowatt-hours", ..CU },
    ConvertUnitDef { code: "BTU", dim: "energy", factor: 1055.056, symbol: "BTU", ja: "英国熱量単位", en: "British thermal unit", en_pl: "British thermal units", ..CU },
    ConvertUnitDef { code: "W", dim: "power", factor: 1.0, symbol: "W", ja: "ワット", en: "watt", en_pl: "watts", ..CU },
    ConvertUnitDef { code: "kW", dim: "power", factor: 1000.0, symbol: "kW", ja: "キロワット", en: "kilowatt", en_pl: "kilowatts", ..CU },
    ConvertUnitDef { code: "MW", dim: "power", factor: 1e6, symbol: "MW", ja: "メガワット", en: "megawatt", en_pl: "megawatts", ..CU },
    ConvertUnitDef { code: "hp", dim: "power", factor: 745.699872, symbol: "hp", ja: "馬力", en: "horsepower", en_pl: "horsepower", ..CU },
    ConvertUnitDef { code: "PS", dim: "power", factor: 735.49875, symbol: "PS", ja: "仏馬力", en: "metric horsepower", en_pl: "metric horsepower", ..CU },
    ConvertUnitDef { code: "N", dim: "force", factor: 1.0, symbol: "N", ja: "ニュートン", en: "newton", en_pl: "newtons", ..CU },
    ConvertUnitDef { code: "kN", dim: "force", factor: 1000.0, symbol: "kN", ja: "キロニュートン", en: "kilonewton", en_pl: "kilonewtons", ..CU },
    ConvertUnitDef { code: "lbf", dim: "force", factor: 4.448222, symbol: "lbf", ja: "重量ポンド", en: "pound-force", en_pl: "pounds-force", ..CU },
    ConvertUnitDef { code: "kgf", dim: "force", factor: 9.80665, symbol: "kgf", ja: "重量キログラム", en: "kilogram-force", en_pl: "kilograms-force", ..CU },
    ConvertUnitDef { code: "Nm", dim: "torque", factor: 1.0, symbol: "N·m", ja: "ニュートンメートル", en: "newton-metre", en_pl: "newton-metres", ..CU },
    ConvertUnitDef { code: "lbft", dim: "torque", factor: 1.355818, symbol: "lb·ft", ja: "重量ポンドフィート", en: "pound-foot", en_pl: "pound-feet", ..CU },
    ConvertUnitDef { code: "kgfm", dim: "torque", factor: 9.80665, symbol: "kgf·m", ja: "重量キログラムメートル", en: "kilogram-force metre", en_pl: "kilogram-force metres", ..CU },
    // 時間・周波数・データ量・密度
    ConvertUnitDef { code: "ms", dim: "time", factor: 0.001, symbol: "ms", ja: "ミリ秒", en: "millisecond", en_pl: "milliseconds", ..CU },
    ConvertUnitDef { code: "s", dim: "time", factor: 1.0, symbol: "s", ja: "秒", en: "second", en_pl: "seconds", ..CU },
    ConvertUnitDef { code: "min", dim: "time", factor: 60.0, symbol: "min", ja: "分", en: "minute", en_pl: "minutes", ..CU },
    ConvertUnitDef { code: "h", dim: "time", factor: 3600.0, symbol: "h", ja: "時間", en: "hour", en_pl: "hours", ..CU },
    ConvertUnitDef { code: "day", dim: "time", factor: 86400.0, symbol: "day", ja: "日", en: "day", en_pl: "days", ..CU },
    ConvertUnitDef { code: "Hz", dim: "frequency", factor: 1.0, symbol: "Hz", ja: "ヘルツ", en: "hertz", en_pl: "hertz", ..CU },
    ConvertUnitDef { code: "kHz", dim: "frequency", factor: 1000.0, symbol: "kHz", ja: "キロヘルツ", en: "kilohertz", en_pl: "kilohertz", ..CU },
    ConvertUnitDef { code: "MHz", dim: "frequency", factor: 1e6, symbol: "MHz", ja: "メガヘルツ", en: "megahertz", en_pl: "megahertz", ..CU },
    ConvertUnitDef { code: "GHz", dim: "frequency", factor: 1e9, symbol: "GHz", ja: "ギガヘルツ", en: "gigahertz", en_pl: "gigahertz", ..CU },
    ConvertUnitDef { code: "bit", dim: "data", factor: 1.0, symbol: "bit", ja: "ビット", en: "bit", en_pl: "bits", ..CU },
    ConvertUnitDef { code: "B", dim: "data", factor: 8.0, symbol: "B", ja: "バイト", en: "byte", en_pl: "bytes", ..CU },
    ConvertUnitDef { code: "KB", dim: "data", factor: 8000.0, symbol: "KB", ja: "キロバイト", en: "kilobyte", en_pl: "kilobytes", ..CU },
    ConvertUnitDef { code: "MB", dim: "data", factor: 8e6, symbol: "MB", ja: "メガバイト", en: "megabyte", en_pl: "megabytes", ..CU },
    ConvertUnitDef { code: "GB", dim: "data", factor: 8e9, symbol: "GB", ja: "ギガバイト", en: "gigabyte", en_pl: "gigabytes", ..CU },
    ConvertUnitDef { code: "TB", dim: "data", factor: 8e12, symbol: "TB", ja: "テラバイト", en: "terabyte", en_pl: "terabytes", ..CU },
    ConvertUnitDef { code: "KiB", dim: "data", factor: 8192.0, symbol: "KiB", ja: "キビバイト", en: "kibibyte", en_pl: "kibibytes", ..CU },
    ConvertUnitDef { code: "MiB", dim: "data", factor: 8388608.0, symbol: "MiB", ja: "メビバイト", en: "mebibyte", en_pl: "mebibytes", ..CU },
    ConvertUnitDef { code: "GiB", dim: "data", factor: 8589934592.0, symbol: "GiB", ja: "ギビバイト", en: "gibibyte", en_pl: "gibibytes", ..CU },
    ConvertUnitDef { code: "kg/m3", dim: "density", factor: 1.0, symbol: "kg/m³", ja: "キログラム毎立方メートル", en: "kilogram per cubic metre", en_pl: "kilograms per cubic metre", ..CU },
    ConvertUnitDef { code: "g/cm3", dim: "density", factor: 1000.0, symbol: "g/cm³", ja: "グラム毎立方センチメートル", en: "gram per cubic centimetre", en_pl: "grams per cubic centimetre", ..CU },
    ConvertUnitDef { code: "lb/cuft", dim: "density", factor: 16.018463, symbol: "lb/cu ft", ja: "ポンド毎立方フィート", en: "pound per cubic foot", en_pl: "pounds per cubic foot", ..CU },
    // 追加単位（電気・角度・放射線・流量・データ速度・伝統単位等）
    ConvertUnitDef { code: "pm", dim: "length", factor: 1e-12, symbol: "pm", ja: "ピコメートル", en: "picometre", en_pl: "picometres", ..CU },
    ConvertUnitDef { code: "Å", dim: "length", factor: 1e-10, symbol: "Å", ja: "オングストローム", en: "angstrom", en_pl: "angstroms", ..CU },
    ConvertUnitDef { code: "dam", dim: "length", factor: 10.0, symbol: "dam", ja: "デカメートル", en: "decametre", en_pl: "decametres", ..CU },
    ConvertUnitDef { code: "hm", dim: "length", factor: 100.0, symbol: "hm", ja: "ヘクトメートル", en: "hectometre", en_pl: "hectometres", ..CU },
    ConvertUnitDef { code: "dm", dim: "length", factor: 0.1, symbol: "dm", ja: "デシメートル", en: "decimetre", en_pl: "decimetres", ..CU },
    ConvertUnitDef { code: "AU", dim: "length", factor: 149597870700.0, symbol: "AU", ja: "天文単位", en: "astronomical unit", en_pl: "astronomical units", ..CU },
    ConvertUnitDef { code: "ly", dim: "length", factor: 9460730472580800.0, symbol: "ly", ja: "光年", en: "light-year", en_pl: "light-years", ..CU },
    ConvertUnitDef { code: "pc", dim: "length", factor: 3.08567758149137e+16, symbol: "pc", ja: "パーセク", en: "parsec", en_pl: "parsecs", ..CU },
    ConvertUnitDef { code: "hand", dim: "length", factor: 0.1016, symbol: "hand", ja: "ハンド", en: "hand", en_pl: "hands", ..CU },
    ConvertUnitDef { code: "fathom", dim: "length", factor: 1.8288, symbol: "fathom", ja: "ファゾム", en: "fathom", en_pl: "fathoms", ..CU },
    ConvertUnitDef { code: "chain", dim: "length", factor: 20.1168, symbol: "ch", ja: "チェーン", en: "chain", en_pl: "chains", ..CU },
    ConvertUnitDef { code: "furlong", dim: "length", factor: 201.168, symbol: "fur", ja: "ハロン", en: "furlong", en_pl: "furlongs", ..CU },
    ConvertUnitDef { code: "league", dim: "length", factor: 4828.032, symbol: "lea", ja: "リーグ", en: "league", en_pl: "leagues", ..CU },
    ConvertUnitDef { code: "thou", dim: "length", factor: 2.54e-05, symbol: "thou", ja: "サウ", en: "thou", en_pl: "thou", ..CU },
    ConvertUnitDef { code: "point", dim: "length", factor: 0.0003527778, symbol: "pt", ja: "ポイント", en: "point", en_pl: "points", ..CU },
    ConvertUnitDef { code: "pica", dim: "length", factor: 0.0042333333, symbol: "pica", ja: "パイカ", en: "pica", en_pl: "picas", ..CU },
    ConvertUnitDef { code: "cubit", dim: "length", factor: 0.4572, symbol: "cubit", ja: "キュビット", en: "cubit", en_pl: "cubits", ..CU },
    ConvertUnitDef { code: "分", dim: "length", factor: 0.0030303, symbol: "分", ja: "分", en: "bu", en_pl: "bu", ..CU },
    ConvertUnitDef { code: "厘", dim: "length", factor: 0.00030303, symbol: "厘", ja: "厘", en: "rin", en_pl: "rin", ..CU },
    ConvertUnitDef { code: "尋", dim: "length", factor: 1.51515, symbol: "尋", ja: "尋", en: "hiro", en_pl: "hiro", ..CU },
    ConvertUnitDef { code: "ug", dim: "mass", factor: 1e-09, symbol: "µg", ja: "マイクログラム", en: "microgram", en_pl: "micrograms", ..CU },
    ConvertUnitDef { code: "ct", dim: "mass", factor: 0.0002, symbol: "ct", ja: "カラット", en: "carat", en_pl: "carats", ..CU },
    ConvertUnitDef { code: "ozt", dim: "mass", factor: 0.0311034768, symbol: "ozt", ja: "トロイオンス", en: "troy ounce", en_pl: "troy ounces", ..CU },
    ConvertUnitDef { code: "dwt", dim: "mass", factor: 0.00155517384, symbol: "dwt", ja: "ペニーウェイト", en: "pennyweight", en_pl: "pennyweights", ..CU },
    ConvertUnitDef { code: "dr", dim: "mass", factor: 0.0017718451953125, symbol: "dr", ja: "ドラム", en: "dram", en_pl: "drams", ..CU },
    ConvertUnitDef { code: "cwt", dim: "mass", factor: 50.80234544, symbol: "cwt", ja: "英ハンドレッドウェイト", en: "long hundredweight", en_pl: "long hundredweights", ..CU },
    ConvertUnitDef { code: "LT", dim: "mass", factor: 1016.0469088, symbol: "LT", ja: "ロングトン", en: "long ton", en_pl: "long tons", ..CU },
    ConvertUnitDef { code: "slug", dim: "mass", factor: 14.59390294, symbol: "slug", ja: "スラグ", en: "slug", en_pl: "slugs", ..CU },
    ConvertUnitDef { code: "匁", dim: "mass", factor: 0.00375, symbol: "匁", ja: "匁", en: "momme", en_pl: "momme", ..CU },
    ConvertUnitDef { code: "石-mass", dim: "mass", factor: 180.0, symbol: "石", ja: "石", en: "koku", en_pl: "koku", ..CU },
    ConvertUnitDef { code: "a", dim: "area", factor: 100.0, symbol: "a", ja: "アール", en: "are", en_pl: "ares", ..CU },
    ConvertUnitDef { code: "rood", dim: "area", factor: 1011.7141056, symbol: "rood", ja: "ルード", en: "rood", en_pl: "roods", ..CU },
    ConvertUnitDef { code: "dunam", dim: "area", factor: 1000.0, symbol: "dunam", ja: "ドゥナム", en: "dunam", en_pl: "dunams", ..CU },
    ConvertUnitDef { code: "歩", dim: "area", factor: 3.305785, symbol: "歩", ja: "歩", en: "bu", en_pl: "bu", ..CU },
    ConvertUnitDef { code: "町歩", dim: "area", factor: 9917.355, symbol: "町歩", ja: "町歩", en: "chōbu", en_pl: "chōbu", ..CU },
    ConvertUnitDef { code: "ul", dim: "volume", factor: 1e-06, symbol: "µl", ja: "マイクロリットル", en: "microlitre", en_pl: "microlitres", ..CU },
    ConvertUnitDef { code: "hl", dim: "volume", factor: 100.0, symbol: "hl", ja: "ヘクトリットル", en: "hectolitre", en_pl: "hectolitres", ..CU },
    ConvertUnitDef { code: "USgal", dim: "volume", factor: 3.785411784, symbol: "US gal", ja: "米ガロン", en: "US gallon", en_pl: "US gallons", ..CU },
    ConvertUnitDef { code: "impfloz", dim: "volume", factor: 0.0284130625, symbol: "imp fl oz", ja: "英液量オンス", en: "imperial fluid ounce", en_pl: "imperial fluid ounces", ..CU },
    ConvertUnitDef { code: "imppt", dim: "volume", factor: 0.56826125, symbol: "imp pt", ja: "英パイント", en: "imperial pint", en_pl: "imperial pints", ..CU },
    ConvertUnitDef { code: "impqt", dim: "volume", factor: 1.1365225, symbol: "imp qt", ja: "英クォート", en: "imperial quart", en_pl: "imperial quarts", ..CU },
    ConvertUnitDef { code: "gi", dim: "volume", factor: 0.11829411825, symbol: "gi", ja: "ジル", en: "gill", en_pl: "gills", ..CU },
    ConvertUnitDef { code: "bbl", dim: "volume", factor: 158.987294928, symbol: "bbl", ja: "バレル", en: "barrel", en_pl: "barrels", ..CU },
    ConvertUnitDef { code: "bu", dim: "volume", factor: 35.23907016688, symbol: "bu", ja: "ブッシェル", en: "bushel", en_pl: "bushels", ..CU },
    ConvertUnitDef { code: "cup", dim: "volume", factor: 0.2365882365, symbol: "cup", ja: "カップ", en: "cup", en_pl: "cups", ..CU },
    ConvertUnitDef { code: "tbsp", dim: "volume", factor: 0.01478676478125, symbol: "tbsp", ja: "大さじ", en: "tablespoon", en_pl: "tablespoons", ..CU },
    ConvertUnitDef { code: "tsp", dim: "volume", factor: 0.00492892159375, symbol: "tsp", ja: "小さじ", en: "teaspoon", en_pl: "teaspoons", ..CU },
    ConvertUnitDef { code: "石", dim: "volume", factor: 180.39, symbol: "石", ja: "石", en: "koku", en_pl: "koku", ..CU },
    ConvertUnitDef { code: "Mach", dim: "speed", factor: 1225.044, symbol: "Mach", ja: "マッハ", en: "Mach", en_pl: "Mach", ..CU },
    ConvertUnitDef { code: "c", dim: "speed", factor: 1079252848.8, symbol: "c", ja: "光速", en: "speed of light", en_pl: "speed of light", ..CU },
    ConvertUnitDef { code: "km/s", dim: "speed", factor: 3600.0, symbol: "km/s", ja: "キロメートル毎秒", en: "kilometre per second", en_pl: "kilometres per second", ..CU },
    ConvertUnitDef { code: "cm/s", dim: "speed", factor: 0.036, symbol: "cm/s", ja: "センチメートル毎秒", en: "centimetre per second", en_pl: "centimetres per second", ..CU },
    ConvertUnitDef { code: "m/s2", dim: "acceleration", factor: 1.0, symbol: "m/s²", ja: "メートル毎秒毎秒", en: "metre per second squared", en_pl: "metres per second squared", ..CU },
    ConvertUnitDef { code: "ft/s2", dim: "acceleration", factor: 0.3048, symbol: "ft/s²", ja: "フィート毎秒毎秒", en: "foot per second squared", en_pl: "feet per second squared", ..CU },
    ConvertUnitDef { code: "cm/s2", dim: "acceleration", factor: 0.01, symbol: "cm/s²", ja: "センチメートル毎秒毎秒", en: "centimetre per second squared", en_pl: "centimetres per second squared", ..CU },
    ConvertUnitDef { code: "Gal", dim: "acceleration", factor: 0.01, symbol: "Gal", ja: "ガル", en: "gal", en_pl: "gals", ..CU },
    ConvertUnitDef { code: "cmHg", dim: "pressure", factor: 1333.22, symbol: "cmHg", ja: "水銀柱センチメートル", en: "centimetre of mercury", en_pl: "centimetres of mercury", ..CU },
    ConvertUnitDef { code: "cmH2O", dim: "pressure", factor: 98.0665, symbol: "cmH₂O", ja: "水柱センチメートル", en: "centimetre of water", en_pl: "centimetres of water", ..CU },
    ConvertUnitDef { code: "mmH2O", dim: "pressure", factor: 9.80665, symbol: "mmH₂O", ja: "水柱ミリメートル", en: "millimetre of water", en_pl: "millimetres of water", ..CU },
    ConvertUnitDef { code: "Ba", dim: "pressure", factor: 0.1, symbol: "Ba", ja: "バリ", en: "barye", en_pl: "baryes", ..CU },
    ConvertUnitDef { code: "GJ", dim: "energy", factor: 1000000000.0, symbol: "GJ", ja: "ギガジュール", en: "gigajoule", en_pl: "gigajoules", ..CU },
    ConvertUnitDef { code: "TJ", dim: "energy", factor: 1000000000000.0, symbol: "TJ", ja: "テラジュール", en: "terajoule", en_pl: "terajoules", ..CU },
    ConvertUnitDef { code: "MWh", dim: "energy", factor: 3600000000.0, symbol: "MWh", ja: "メガワット時", en: "megawatt-hour", en_pl: "megawatt-hours", ..CU },
    ConvertUnitDef { code: "GWh", dim: "energy", factor: 3600000000000.0, symbol: "GWh", ja: "ギガワット時", en: "gigawatt-hour", en_pl: "gigawatt-hours", ..CU },
    ConvertUnitDef { code: "eV", dim: "energy", factor: 1.602176634e-19, symbol: "eV", ja: "電子ボルト", en: "electronvolt", en_pl: "electronvolts", ..CU },
    ConvertUnitDef { code: "erg", dim: "energy", factor: 1e-07, symbol: "erg", ja: "エルグ", en: "erg", en_pl: "ergs", ..CU },
    ConvertUnitDef { code: "ftlbf", dim: "energy", factor: 1.3558179483314, symbol: "ft·lbf", ja: "フィート重量ポンド", en: "foot-pound force", en_pl: "foot-pounds force", ..CU },
    ConvertUnitDef { code: "therm", dim: "energy", factor: 105505600.0, symbol: "thm", ja: "サーム", en: "therm", en_pl: "therms", ..CU },
    ConvertUnitDef { code: "toe", dim: "energy", factor: 41868000000.0, symbol: "toe", ja: "石油換算トン", en: "tonne of oil equivalent", en_pl: "tonnes of oil equivalent", ..CU },
    ConvertUnitDef { code: "GW", dim: "power", factor: 1000000000.0, symbol: "GW", ja: "ギガワット", en: "gigawatt", en_pl: "gigawatts", ..CU },
    ConvertUnitDef { code: "TW", dim: "power", factor: 1000000000000.0, symbol: "TW", ja: "テラワット", en: "terawatt", en_pl: "terawatts", ..CU },
    ConvertUnitDef { code: "mW", dim: "power", factor: 0.001, symbol: "mW", ja: "ミリワット", en: "milliwatt", en_pl: "milliwatts", ..CU },
    ConvertUnitDef { code: "dyn", dim: "force", factor: 1e-05, symbol: "dyn", ja: "ダイン", en: "dyne", en_pl: "dynes", ..CU },
    ConvertUnitDef { code: "MN", dim: "force", factor: 1000000.0, symbol: "MN", ja: "メガニュートン", en: "meganewton", en_pl: "meganewtons", ..CU },
    ConvertUnitDef { code: "ozf", dim: "force", factor: 0.2780139, symbol: "ozf", ja: "重量オンス", en: "ounce-force", en_pl: "ounces-force", ..CU },
    ConvertUnitDef { code: "inlb", dim: "torque", factor: 0.1129848, symbol: "in·lb", ja: "重量ポンドインチ", en: "pound-inch", en_pl: "pound-inches", ..CU },
    ConvertUnitDef { code: "kNm", dim: "torque", factor: 1000.0, symbol: "kN·m", ja: "キロニュートンメートル", en: "kilonewton-metre", en_pl: "kilonewton-metres", ..CU },
    ConvertUnitDef { code: "us", dim: "time", factor: 1e-06, symbol: "µs", ja: "マイクロ秒", en: "microsecond", en_pl: "microseconds", ..CU },
    ConvertUnitDef { code: "ns", dim: "time", factor: 1e-09, symbol: "ns", ja: "ナノ秒", en: "nanosecond", en_pl: "nanoseconds", ..CU },
    ConvertUnitDef { code: "ps", dim: "time", factor: 1e-12, symbol: "ps", ja: "ピコ秒", en: "picosecond", en_pl: "picoseconds", ..CU },
    ConvertUnitDef { code: "wk", dim: "time", factor: 604800.0, symbol: "wk", ja: "週", en: "week", en_pl: "weeks", ..CU },
    ConvertUnitDef { code: "yr", dim: "time", factor: 31557600.0, symbol: "yr", ja: "年", en: "year", en_pl: "years", ..CU },
    ConvertUnitDef { code: "fortnight", dim: "time", factor: 1209600.0, symbol: "fortnight", ja: "2週間", en: "fortnight", en_pl: "fortnights", ..CU },
    ConvertUnitDef { code: "THz", dim: "frequency", factor: 1000000000000.0, symbol: "THz", ja: "テラヘルツ", en: "terahertz", en_pl: "terahertz", ..CU },
    ConvertUnitDef { code: "rpm", dim: "frequency", factor: 0.016666666666666666, symbol: "rpm", ja: "回転毎分", en: "revolution per minute", en_pl: "revolutions per minute", ..CU },
    ConvertUnitDef { code: "PB", dim: "data", factor: 8000000000000000.0, symbol: "PB", ja: "ペタバイト", en: "petabyte", en_pl: "petabytes", ..CU },
    ConvertUnitDef { code: "EB", dim: "data", factor: 8e+18, symbol: "EB", ja: "エクサバイト", en: "exabyte", en_pl: "exabytes", ..CU },
    ConvertUnitDef { code: "TiB", dim: "data", factor: 8796093022208.0, symbol: "TiB", ja: "テビバイト", en: "tebibyte", en_pl: "tebibytes", ..CU },
    ConvertUnitDef { code: "PiB", dim: "data", factor: 9007199254740992.0, symbol: "PiB", ja: "ペビバイト", en: "pebibyte", en_pl: "pebibytes", ..CU },
    ConvertUnitDef { code: "kbit", dim: "data", factor: 1000.0, symbol: "kbit", ja: "キロビット", en: "kilobit", en_pl: "kilobits", ..CU },
    ConvertUnitDef { code: "Mbit", dim: "data", factor: 1000000.0, symbol: "Mbit", ja: "メガビット", en: "megabit", en_pl: "megabits", ..CU },
    ConvertUnitDef { code: "Gbit", dim: "data", factor: 1000000000.0, symbol: "Gbit", ja: "ギガビット", en: "gigabit", en_pl: "gigabits", ..CU },
    ConvertUnitDef { code: "bit/s", dim: "datarate", factor: 1.0, symbol: "bit/s", ja: "ビット毎秒", en: "bit per second", en_pl: "bits per second", ..CU },
    ConvertUnitDef { code: "kbit/s", dim: "datarate", factor: 1000.0, symbol: "kbit/s", ja: "キロビット毎秒", en: "kilobit per second", en_pl: "kilobits per second", ..CU },
    ConvertUnitDef { code: "Mbit/s", dim: "datarate", factor: 1000000.0, symbol: "Mbit/s", ja: "メガビット毎秒", en: "megabit per second", en_pl: "megabits per second", ..CU },
    ConvertUnitDef { code: "Gbit/s", dim: "datarate", factor: 1000000000.0, symbol: "Gbit/s", ja: "ギガビット毎秒", en: "gigabit per second", en_pl: "gigabits per second", ..CU },
    ConvertUnitDef { code: "MB/s", dim: "datarate", factor: 8000000.0, symbol: "MB/s", ja: "メガバイト毎秒", en: "megabyte per second", en_pl: "megabytes per second", ..CU },
    ConvertUnitDef { code: "GB/s", dim: "datarate", factor: 8000000000.0, symbol: "GB/s", ja: "ギガバイト毎秒", en: "gigabyte per second", en_pl: "gigabytes per second", ..CU },
    ConvertUnitDef { code: "kg/L", dim: "density", factor: 1000.0, symbol: "kg/L", ja: "キログラム毎リットル", en: "kilogram per litre", en_pl: "kilograms per litre", ..CU },
    ConvertUnitDef { code: "g/L", dim: "density", factor: 1.0, symbol: "g/L", ja: "グラム毎リットル", en: "gram per litre", en_pl: "grams per litre", ..CU },
    ConvertUnitDef { code: "g/ml", dim: "density", factor: 1000.0, symbol: "g/ml", ja: "グラム毎ミリリットル", en: "gram per millilitre", en_pl: "grams per millilitre", ..CU },
    ConvertUnitDef { code: "lb/gal", dim: "density", factor: 119.826427, symbol: "lb/gal", ja: "ポンド毎ガロン", en: "pound per gallon", en_pl: "pounds per gallon", ..CU },
    ConvertUnitDef { code: "V", dim: "voltage", factor: 1.0, symbol: "V", ja: "ボルト", en: "volt", en_pl: "volts", ..CU },
    ConvertUnitDef { code: "mV", dim: "voltage", factor: 0.001, symbol: "mV", ja: "ミリボルト", en: "millivolt", en_pl: "millivolts", ..CU },
    ConvertUnitDef { code: "kV", dim: "voltage", factor: 1000.0, symbol: "kV", ja: "キロボルト", en: "kilovolt", en_pl: "kilovolts", ..CU },
    ConvertUnitDef { code: "MV", dim: "voltage", factor: 1000000.0, symbol: "MV", ja: "メガボルト", en: "megavolt", en_pl: "megavolts", ..CU },
    ConvertUnitDef { code: "A", dim: "current", factor: 1.0, symbol: "A", ja: "アンペア", en: "ampere", en_pl: "amperes", ..CU },
    ConvertUnitDef { code: "mA", dim: "current", factor: 0.001, symbol: "mA", ja: "ミリアンペア", en: "milliampere", en_pl: "milliamperes", ..CU },
    ConvertUnitDef { code: "kA", dim: "current", factor: 1000.0, symbol: "kA", ja: "キロアンペア", en: "kiloampere", en_pl: "kiloamperes", ..CU },
    ConvertUnitDef { code: "ohm", dim: "resistance", factor: 1.0, symbol: "Ω", ja: "オーム", en: "ohm", en_pl: "ohms", ..CU },
    ConvertUnitDef { code: "kohm", dim: "resistance", factor: 1000.0, symbol: "kΩ", ja: "キロオーム", en: "kiloohm", en_pl: "kiloohms", ..CU },
    ConvertUnitDef { code: "Mohm", dim: "resistance", factor: 1000000.0, symbol: "MΩ", ja: "メガオーム", en: "megaohm", en_pl: "megaohms", ..CU },
    ConvertUnitDef { code: "farad", dim: "capacitance", factor: 1.0, symbol: "F", ja: "ファラド", en: "farad", en_pl: "farads", ..CU },
    ConvertUnitDef { code: "uF", dim: "capacitance", factor: 1e-06, symbol: "µF", ja: "マイクロファラド", en: "microfarad", en_pl: "microfarads", ..CU },
    ConvertUnitDef { code: "nF", dim: "capacitance", factor: 1e-09, symbol: "nF", ja: "ナノファラド", en: "nanofarad", en_pl: "nanofarads", ..CU },
    ConvertUnitDef { code: "pF", dim: "capacitance", factor: 1e-12, symbol: "pF", ja: "ピコファラド", en: "picofarad", en_pl: "picofarads", ..CU },
    ConvertUnitDef { code: "H", dim: "inductance", factor: 1.0, symbol: "H", ja: "ヘンリー", en: "henry", en_pl: "henries", ..CU },
    ConvertUnitDef { code: "mH", dim: "inductance", factor: 0.001, symbol: "mH", ja: "ミリヘンリー", en: "millihenry", en_pl: "millihenries", ..CU },
    ConvertUnitDef { code: "C-charge", dim: "charge", factor: 1.0, symbol: "C", ja: "クーロン", en: "coulomb", en_pl: "coulombs", ..CU },
    ConvertUnitDef { code: "Ah", dim: "charge", factor: 3600.0, symbol: "Ah", ja: "アンペア時", en: "ampere-hour", en_pl: "ampere-hours", ..CU },
    ConvertUnitDef { code: "mAh", dim: "charge", factor: 3.6, symbol: "mAh", ja: "ミリアンペア時", en: "milliampere-hour", en_pl: "milliampere-hours", ..CU },
    ConvertUnitDef { code: "S", dim: "conductance", factor: 1.0, symbol: "S", ja: "ジーメンス", en: "siemens", en_pl: "siemens", ..CU },
    ConvertUnitDef { code: "Wb", dim: "magneticflux", factor: 1.0, symbol: "Wb", ja: "ウェーバ", en: "weber", en_pl: "webers", ..CU },
    ConvertUnitDef { code: "T", dim: "fluxdensity", factor: 1.0, symbol: "T", ja: "テスラ", en: "tesla", en_pl: "teslas", ..CU },
    ConvertUnitDef { code: "mT", dim: "fluxdensity", factor: 0.001, symbol: "mT", ja: "ミリテスラ", en: "millitesla", en_pl: "milliteslas", ..CU },
    ConvertUnitDef { code: "G", dim: "fluxdensity", factor: 0.0001, symbol: "G", ja: "ガウス", en: "gauss", en_pl: "gauss", ..CU },
    ConvertUnitDef { code: "cd", dim: "luminous", factor: 1.0, symbol: "cd", ja: "カンデラ", en: "candela", en_pl: "candelas", ..CU },
    ConvertUnitDef { code: "lm", dim: "luminousflux", factor: 1.0, symbol: "lm", ja: "ルーメン", en: "lumen", en_pl: "lumens", ..CU },
    ConvertUnitDef { code: "lx", dim: "illuminance", factor: 1.0, symbol: "lx", ja: "ルクス", en: "lux", en_pl: "lux", ..CU },
    ConvertUnitDef { code: "Bq", dim: "activity", factor: 1.0, symbol: "Bq", ja: "ベクレル", en: "becquerel", en_pl: "becquerels", ..CU },
    ConvertUnitDef { code: "Ci", dim: "activity", factor: 37000000000.0, symbol: "Ci", ja: "キュリー", en: "curie", en_pl: "curies", ..CU },
    ConvertUnitDef { code: "Gy", dim: "dose", factor: 1.0, symbol: "Gy", ja: "グレイ", en: "gray", en_pl: "grays", ..CU },
    ConvertUnitDef { code: "rad", dim: "dose", factor: 0.01, symbol: "rad", ja: "ラド", en: "rad", en_pl: "rads", ..CU },
    ConvertUnitDef { code: "Sv", dim: "doseequiv", factor: 1.0, symbol: "Sv", ja: "シーベルト", en: "sievert", en_pl: "sieverts", ..CU },
    ConvertUnitDef { code: "rem", dim: "doseequiv", factor: 0.01, symbol: "rem", ja: "レム", en: "rem", en_pl: "rems", ..CU },
    ConvertUnitDef { code: "mol", dim: "amount", factor: 1.0, symbol: "mol", ja: "モル", en: "mole", en_pl: "moles", ..CU },
    ConvertUnitDef { code: "mmol", dim: "amount", factor: 0.001, symbol: "mmol", ja: "ミリモル", en: "millimole", en_pl: "millimoles", ..CU },
    ConvertUnitDef { code: "kmol", dim: "amount", factor: 1000.0, symbol: "kmol", ja: "キロモル", en: "kilomole", en_pl: "kilomoles", ..CU },
    ConvertUnitDef { code: "kat", dim: "catalytic", factor: 1.0, symbol: "kat", ja: "カタール", en: "katal", en_pl: "katals", ..CU },
    ConvertUnitDef { code: "deg", dim: "angle", factor: 1.0, symbol: "°", ja: "度", en: "degree", en_pl: "degrees", ..CU },
    ConvertUnitDef { code: "rad-angle", dim: "angle", factor: 57.29577951308232, symbol: "rad", ja: "ラジアン", en: "radian", en_pl: "radians", ..CU },
    ConvertUnitDef { code: "grad", dim: "angle", factor: 0.9, symbol: "gon", ja: "グラード", en: "gradian", en_pl: "gradians", ..CU },
    ConvertUnitDef { code: "arcmin", dim: "angle", factor: 0.016666666666666666, symbol: "′", ja: "分", en: "arcminute", en_pl: "arcminutes", ..CU },
    ConvertUnitDef { code: "arcsec", dim: "angle", factor: 0.0002777777777777778, symbol: "″", ja: "秒", en: "arcsecond", en_pl: "arcseconds", ..CU },
    ConvertUnitDef { code: "sr", dim: "solidangle", factor: 1.0, symbol: "sr", ja: "ステラジアン", en: "steradian", en_pl: "steradians", ..CU },
    ConvertUnitDef { code: "%", dim: "ratio", factor: 0.01, symbol: "%", ja: "パーセント", en: "percent", en_pl: "percent", ..CU },
    ConvertUnitDef { code: "permille", dim: "ratio", factor: 0.001, symbol: "‰", ja: "パーミル", en: "per mille", en_pl: "per mille", ..CU },
    ConvertUnitDef { code: "ppm", dim: "ratio", factor: 1e-06, symbol: "ppm", ja: "ppm", en: "part per million", en_pl: "parts per million", ..CU },
    ConvertUnitDef { code: "ppb", dim: "ratio", factor: 1e-09, symbol: "ppb", ja: "ppb", en: "part per billion", en_pl: "parts per billion", ..CU },
    ConvertUnitDef { code: "ppt", dim: "ratio", factor: 1e-12, symbol: "ppt", ja: "ppt", en: "part per trillion", en_pl: "parts per trillion", ..CU },
    ConvertUnitDef { code: "L/s", dim: "flow", factor: 1.0, symbol: "L/s", ja: "リットル毎秒", en: "litre per second", en_pl: "litres per second", ..CU },
    ConvertUnitDef { code: "L/min", dim: "flow", factor: 0.016666666666666666, symbol: "L/min", ja: "リットル毎分", en: "litre per minute", en_pl: "litres per minute", ..CU },
    ConvertUnitDef { code: "m3/s", dim: "flow", factor: 1000.0, symbol: "m³/s", ja: "立方メートル毎秒", en: "cubic metre per second", en_pl: "cubic metres per second", ..CU },
    ConvertUnitDef { code: "m3/h", dim: "flow", factor: 0.2777777777777778, symbol: "m³/h", ja: "立方メートル毎時", en: "cubic metre per hour", en_pl: "cubic metres per hour", ..CU },
    ConvertUnitDef { code: "gal/min", dim: "flow", factor: 0.06309019639999999, symbol: "gal/min", ja: "ガロン毎分", en: "gallon per minute", en_pl: "gallons per minute", ..CU },
    ConvertUnitDef { code: "cuft/s", dim: "flow", factor: 28.316846592, symbol: "cu ft/s", ja: "立方フィート毎秒", en: "cubic foot per second", en_pl: "cubic feet per second", ..CU },
    ConvertUnitDef { code: "C-change", dim: "tempdiff", factor: 1.0, symbol: "°C", ja: "°C", en: "°C", en_pl: "°C", ..CU },
    ConvertUnitDef { code: "F-change", dim: "tempdiff", factor: 0.5555555555555556, symbol: "°F", ja: "°F", en: "°F", en_pl: "°F", ..CU },
    ConvertUnitDef { code: "K-change", dim: "tempdiff", factor: 1.0, symbol: "K", ja: "ケルビン", en: "kelvin", en_pl: "kelvins", ..CU },
    // 燃費（基準 L/km、mpg/km/L は逆数単位）
    ConvertUnitDef { code: "L/100km", dim: "fuel", factor: 0.01, symbol: "L/100 km", ja: "リットル毎100キロメートル", en: "litre per 100 kilometres", en_pl: "litres per 100 kilometres", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "L/km", dim: "fuel", factor: 1.0, symbol: "L/km", ja: "リットル毎キロメートル", en: "litre per kilometre", en_pl: "litres per kilometre", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "mpgus", dim: "fuel", factor: 2.352145833333333, symbol: "mpg‑US", ja: "マイル毎米ガロン", en: "mile per US gallon", en_pl: "miles per US gallon", recip: true, prefix_symbol: "" },
    ConvertUnitDef { code: "mpgimp", dim: "fuel", factor: 2.824809363318222, symbol: "mpg‑imp", ja: "マイル毎英ガロン", en: "mile per imperial gallon", en_pl: "miles per imperial gallon", recip: true, prefix_symbol: "" },
    ConvertUnitDef { code: "km/L", dim: "fuel", factor: 1.0, symbol: "km/L", ja: "キロメートル毎リットル", en: "kilometre per litre", en_pl: "kilometres per litre", recip: true, prefix_symbol: "" },
    ConvertUnitDef { code: "mi/USqt", dim: "fuel", factor: 0.5880364583333333, symbol: "mi/US qt", ja: "マイル毎米クォート", en: "mile per US quart", en_pl: "miles per US quart", recip: true, prefix_symbol: "" },
    ConvertUnitDef { code: "mi/impqt", dim: "fuel", factor: 0.7062023408295555, symbol: "mi/imp qt", ja: "マイル毎英クォート", en: "mile per imperial quart", en_pl: "miles per imperial quart", recip: true, prefix_symbol: "" },
    ConvertUnitDef { code: "USgal/mi", dim: "fuel", factor: 2.352145833333333, symbol: "US gal/mi", ja: "米ガロン毎マイル", en: "US gallon per mile", en_pl: "US gallons per mile", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "impgal/mi", dim: "fuel", factor: 2.824809363318222, symbol: "imp gal/mi", ja: "英ガロン毎マイル", en: "imperial gallon per mile", en_pl: "imperial gallons per mile", recip: false, prefix_symbol: "" },
    // 通貨（次元は通貨ごと。為替レート換算は本家Convert同様行わない）
    ConvertUnitDef { code: "$", dim: "currency:USD", factor: 1.0, symbol: "", ja: "ドル", en: "dollar", en_pl: "dollars", recip: false, prefix_symbol: "$" },
    ConvertUnitDef { code: "USD", dim: "currency:USD", factor: 1.0, symbol: "", ja: "米ドル", en: "US dollar", en_pl: "US dollars", recip: false, prefix_symbol: "$" },
    ConvertUnitDef { code: "¢", dim: "currency:USD", factor: 0.01, symbol: "¢", ja: "セント", en: "cent", en_pl: "cents", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "cent", dim: "currency:USD", factor: 0.01, symbol: "¢", ja: "セント", en: "cent", en_pl: "cents", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "€", dim: "currency:EUR", factor: 1.0, symbol: "", ja: "ユーロ", en: "euro", en_pl: "euros", recip: false, prefix_symbol: "€" },
    ConvertUnitDef { code: "EUR", dim: "currency:EUR", factor: 1.0, symbol: "", ja: "ユーロ", en: "euro", en_pl: "euros", recip: false, prefix_symbol: "€" },
    ConvertUnitDef { code: "£", dim: "currency:GBP", factor: 1.0, symbol: "", ja: "ポンド", en: "pound sterling", en_pl: "pounds sterling", recip: false, prefix_symbol: "£" },
    ConvertUnitDef { code: "GBP", dim: "currency:GBP", factor: 1.0, symbol: "", ja: "英ポンド", en: "pound sterling", en_pl: "pounds sterling", recip: false, prefix_symbol: "£" },
    ConvertUnitDef { code: "¥", dim: "currency:JPY", factor: 1.0, symbol: "", ja: "円", en: "yen", en_pl: "yen", recip: false, prefix_symbol: "¥" },
    ConvertUnitDef { code: "JPY", dim: "currency:JPY", factor: 1.0, symbol: "", ja: "円", en: "yen", en_pl: "yen", recip: false, prefix_symbol: "¥" },
    ConvertUnitDef { code: "銭", dim: "currency:JPY", factor: 0.01, symbol: "銭", ja: "銭", en: "sen", en_pl: "sen", recip: false, prefix_symbol: "" },
    ConvertUnitDef { code: "CNY", dim: "currency:CNY", factor: 1.0, symbol: "", ja: "人民元", en: "Chinese yuan", en_pl: "Chinese yuan", recip: false, prefix_symbol: "¥" },
    ConvertUnitDef { code: "KRW", dim: "currency:KRW", factor: 1.0, symbol: "", ja: "ウォン", en: "South Korean won", en_pl: "South Korean won", recip: false, prefix_symbol: "₩" },
    ConvertUnitDef { code: "INR", dim: "currency:INR", factor: 1.0, symbol: "", ja: "ルピー", en: "Indian rupee", en_pl: "Indian rupees", recip: false, prefix_symbol: "₹" },
    ConvertUnitDef { code: "RUB", dim: "currency:RUB", factor: 1.0, symbol: "", ja: "ルーブル", en: "Russian ruble", en_pl: "Russian rubles", recip: false, prefix_symbol: "₽" },
    ConvertUnitDef { code: "AUD", dim: "currency:AUD", factor: 1.0, symbol: "", ja: "豪ドル", en: "Australian dollar", en_pl: "Australian dollars", recip: false, prefix_symbol: "A$" },
    ConvertUnitDef { code: "CAD", dim: "currency:CAD", factor: 1.0, symbol: "", ja: "加ドル", en: "Canadian dollar", en_pl: "Canadian dollars", recip: false, prefix_symbol: "C$" },
    ConvertUnitDef { code: "CHF", dim: "currency:CHF", factor: 1.0, symbol: "", ja: "スイスフラン", en: "Swiss franc", en_pl: "Swiss francs", recip: false, prefix_symbol: "CHF " },
    ConvertUnitDef { code: "HKD", dim: "currency:HKD", factor: 1.0, symbol: "", ja: "香港ドル", en: "Hong Kong dollar", en_pl: "Hong Kong dollars", recip: false, prefix_symbol: "HK$" },
    ConvertUnitDef { code: "TWD", dim: "currency:TWD", factor: 1.0, symbol: "", ja: "台湾ドル", en: "New Taiwan dollar", en_pl: "New Taiwan dollars", recip: false, prefix_symbol: "NT$" },
    ConvertUnitDef { code: "NZD", dim: "currency:NZD", factor: 1.0, symbol: "", ja: "NZドル", en: "New Zealand dollar", en_pl: "New Zealand dollars", recip: false, prefix_symbol: "NZ$" },
    ConvertUnitDef { code: "SGD", dim: "currency:SGD", factor: 1.0, symbol: "", ja: "シンガポールドル", en: "Singapore dollar", en_pl: "Singapore dollars", recip: false, prefix_symbol: "S$" },
    ConvertUnitDef { code: "THB", dim: "currency:THB", factor: 1.0, symbol: "", ja: "バーツ", en: "Thai baht", en_pl: "Thai baht", recip: false, prefix_symbol: "฿" },
    ConvertUnitDef { code: "BRL", dim: "currency:BRL", factor: 1.0, symbol: "", ja: "レアル", en: "Brazilian real", en_pl: "Brazilian reais", recip: false, prefix_symbol: "R$" },
    ConvertUnitDef { code: "MXN", dim: "currency:MXN", factor: 1.0, symbol: "", ja: "ペソ", en: "Mexican peso", en_pl: "Mexican pesos", recip: false, prefix_symbol: "MX$" },
    ConvertUnitDef { code: "ZAR", dim: "currency:ZAR", factor: 1.0, symbol: "", ja: "ランド", en: "South African rand", en_pl: "South African rand", recip: false, prefix_symbol: "R" },
    ConvertUnitDef { code: "SEK", dim: "currency:SEK", factor: 1.0, symbol: "", ja: "クローナ", en: "Swedish krona", en_pl: "Swedish kronor", recip: false, prefix_symbol: "kr " },
    ConvertUnitDef { code: "PLN", dim: "currency:PLN", factor: 1.0, symbol: "", ja: "ズウォティ", en: "Polish złoty", en_pl: "Polish złoty", recip: false, prefix_symbol: "zł " },
    ConvertUnitDef { code: "TRY", dim: "currency:TRY", factor: 1.0, symbol: "", ja: "リラ", en: "Turkish lira", en_pl: "Turkish lira", recip: false, prefix_symbol: "₺" },
    // 温度（アフィン変換、factorは摂氏への微分係数）
    ConvertUnitDef { code: "C", dim: "temp", factor: 1.0, symbol: "°C", ja: "°C", en: "°C", en_pl: "°C", ..CU },
    ConvertUnitDef { code: "F", dim: "temp", factor: 0.5555555556, symbol: "°F", ja: "°F", en: "°F", en_pl: "°F", ..CU },
    ConvertUnitDef { code: "K", dim: "temp", factor: 1.0, symbol: "K", ja: "ケルビン", en: "kelvin", en_pl: "kelvins", ..CU },
    ConvertUnitDef { code: "R", dim: "temp", factor: 0.5555555556, symbol: "°R", ja: "°R", en: "°R", en_pl: "°R", ..CU },
];

/// 単位コードの別名（英語名・日本語名・表記揺れ）を正規コードへ。
fn convert_alias(code: &str) -> &str {
    match code {
        "µm" => "um", "mL" => "ml", "l" => "L",
        "°C" | "degC" | "Celsius" => "C", "°F" | "degF" => "F", "°R" => "R",
        "mi2" => "sqmi", "ft2" => "sqft", "in2" => "sqin", "yd2" => "sqyd",
        "ft3" => "cuft", "in3" => "cuin", "yd3" => "cuyd",
        "kmh" | "kph" => "km/h", "mps" => "m/s",
        "Torr" | "torr" => "mmHg", "N.m" | "N·m" | "N-m" => "Nm",
        "mpgUS" | "mpgU.S." | "mpg-US" | "mpg-U.S." => "mpgus",
        "mpg-imp" | "mpgUK" | "mpg-UK" => "mpgimp",
        "l/100km" | "L/100 km" | "l/100 km" => "L/100km",
        "km/l" | "kmpl" => "km/L",
        "USgal/mi" | "U.S.gal/mi" => "USgal/mi",
        "angstrom" => "Å", "au" => "AU", "lightyear" | "light-year" => "ly",
        "parsec" => "pc", "carat" => "ct", "mach" => "Mach",
        "radian" | "radians" => "rad-angle",
        "coulomb" => "C-charge", "farad" | "farads" => "farad",
        "ohm" | "ohms" | "Ω" => "ohm", "kΩ" => "kohm", "MΩ" => "Mohm",
        "µF" => "uF", "µl" | "µL" => "ul", "µg" => "ug", "µs" => "us",
        "metre" | "metres" | "meter" | "meters" => "m",
        "kilometre" | "kilometres" | "kilometer" | "kilometers" => "km",
        "centimetre" | "centimetres" | "centimeter" | "centimeters" => "cm",
        "millimetre" | "millimetres" | "millimeter" | "millimeters" => "mm",
        "gram" | "grams" => "g", "kilogram" | "kilograms" => "kg",
        "litre" | "litres" | "liter" | "liters" => "L",
        "second" | "seconds" => "s", "minute" | "minutes" => "min",
        "hour" | "hours" => "h", "day" | "days" => "day",
        "week" | "weeks" => "wk", "year" | "years" => "yr",
        "inch" | "inches" => "in", "foot" | "feet" => "ft",
        "yard" | "yards" => "yd", "mile" | "miles" => "mi",
        "pound" | "pounds" => "lb", "ounce" | "ounces" => "oz",
        "gallon" | "gallons" => "gal", "acre" | "acres" => "acre",
        "hectare" | "hectares" => "ha", "tonne" | "tonnes" => "t",
        "watt" | "watts" => "W", "kilowatt" | "kilowatts" => "kW",
        "volt" | "volts" => "V", "ampere" | "amperes" | "amp" | "amps" => "A",
        "hertz" => "Hz", "byte" | "bytes" => "B", "bit" | "bits" => "bit",
        "joule" | "joules" => "J", "newton" | "newtons" => "N",
        "pascal" | "pascals" => "Pa", "kelvin" | "kelvins" => "K",
        // 日本語名
        "メートル" => "m", "キロメートル" => "km", "センチメートル" => "cm",
        "ミリメートル" => "mm", "グラム" => "g", "キログラム" => "kg",
        "ミリグラム" => "mg", "リットル" => "L", "ミリリットル" => "ml",
        "秒" => "s", "時間" => "h", "日" => "day", "週" => "wk", "年" => "yr",
        "インチ" => "in", "フィート" => "ft", "ヤード" => "yd",
        "マイル" => "mi", "海里" => "nmi", "ノット" => "kn",
        "ポンド" => "lb", "オンス" => "oz", "ガロン" => "gal",
        "トン" => "t", "ヘクタール" => "ha", "エーカー" => "acre",
        "アール" => "a", "平方メートル" => "m2", "平方キロメートル" => "km2",
        "立方メートル" => "m3", "ワット" => "W", "キロワット" => "kW",
        "馬力" => "PS", "気圧" => "atm", "ヘクトパスカル" => "hPa",
        "カロリー" => "cal", "キロカロリー" => "kcal", "ジュール" => "J",
        "ニュートン" => "N", "ボルト" => "V", "アンペア" => "A",
        "オーム" => "ohm", "ヘルツ" => "Hz", "バイト" => "B",
        "キロバイト" => "KB", "メガバイト" => "MB", "ギガバイト" => "GB",
        "光年" => "ly", "天文単位" => "AU", "パーセク" => "pc",
        "カラット" => "ct", "ドル" => "USD", "ユーロ" => "EUR",
        "ポンド-sterling" => "GBP", "円" => "JPY", "元" => "CNY",
        "ウォン" => "KRW", "ルピー" => "INR", "ルーブル" => "RUB",
        "キロメートル毎時" => "km/h", "メートル毎秒" => "m/s",
        "キロメートル毎リットル" => "km/L",
        other => other,
    }
}

/// SI接頭辞表（記号, 係数, 日本語, 英語）。
const SI_PREFIXES: &[(&str, f64, &str, &str)] = &[
    ("Q", 1e30, "クエタ", "quetta"), ("R", 1e27, "ロナ", "ronna"),
    ("Y", 1e24, "ヨタ", "yotta"), ("Z", 1e21, "ゼタ", "zetta"),
    ("E", 1e18, "エクサ", "exa"), ("P", 1e15, "ペタ", "peta"),
    ("T", 1e12, "テラ", "tera"), ("G", 1e9, "ギガ", "giga"),
    ("M", 1e6, "メガ", "mega"), ("k", 1e3, "キロ", "kilo"),
    ("h", 1e2, "ヘクト", "hecto"), ("da", 1e1, "デカ", "deca"),
    ("d", 1e-1, "デシ", "deci"), ("c", 1e-2, "センチ", "centi"),
    ("m", 1e-3, "ミリ", "milli"), ("µ", 1e-6, "マイクロ", "micro"),
    ("n", 1e-9, "ナノ", "nano"), ("p", 1e-12, "ピコ", "pico"),
    ("f", 1e-15, "フェムト", "femto"), ("a", 1e-18, "アト", "atto"),
    ("z", 1e-21, "ゼプト", "zepto"), ("y", 1e-24, "ヨクト", "yocto"),
    ("r", 1e-27, "ロント", "ronto"), ("q", 1e-30, "クエクト", "quecto"),
];

/// 接頭辞を付けられる基本単位コード（m2/m3 は二乗・三乗で係数が冪になる）。
const PREFIXABLE: &[&str] = &[
    "m", "g", "L", "s", "Hz", "W", "J", "Pa", "N", "V", "A", "ohm",
    "farad", "H", "mol", "cd", "B", "bit", "eV", "cal", "bar", "Wh",
    "pc", "Gy", "Sv", "Bq", "lm", "lx", "Wb", "T", "S", "kat",
    "m2", "m3", "sr", "t", "yr", "AU", "ly",
];

fn convert_unit_static(code: &str) -> Option<ConvertUnit> {
    CONVERT_UNITS.iter().find(|u| u.code == code).map(ConvertUnit::from)
}

/// 接頭辞付き単位（km2 の二乗・cm3 の三乗・KiB 等の二進接頭辞含む）を生成する。
fn convert_unit_prefixed(code: &str) -> Option<ConvertUnit> {
    // 二進接頭辞 Ki/Mi/Gi/Ti/Pi/Ei + B/bit
    for (sym, factor, ja, en) in [
        ("Ki", 1024f64, "キビ", "kibi"), ("Mi", 1024f64.powi(2), "メビ", "mebi"),
        ("Gi", 1024f64.powi(3), "ギビ", "gibi"), ("Ti", 1024f64.powi(4), "テビ", "tebi"),
        ("Pi", 1024f64.powi(5), "ペビ", "pebi"), ("Ei", 1024f64.powi(6), "エクスビ", "exbi"),
    ] {
        if let Some(base_code) = code.strip_prefix(sym) {
            if base_code == "B" || base_code == "bit" {
                let base = convert_unit_static(base_code)?;
                return Some(ConvertUnit {
                    code: code.to_string(), dim: base.dim,
                    factor: base.factor * factor,
                    symbol: format!("{sym}{}", base.symbol),
                    ja: format!("{ja}{}", base.ja),
                    en: format!("{en}{}", base.en),
                    en_pl: format!("{en}{}", base.en_pl),
                    recip: false, prefix_symbol: String::new(),
                });
            }
        }
    }
    // SI接頭辞（da を先に試すため長い順、µ/u 両対応）
    let mut prefixes: Vec<(&str, f64, &str, &str)> = SI_PREFIXES.to_vec();
    prefixes.sort_by_key(|(sym, ..)| std::cmp::Reverse(sym.len()));
    for (sym, factor, ja_pre, en_pre) in prefixes {
        for code_sym in [sym, if sym == "µ" { "u" } else { sym }] {
            let Some(base_code) = code.strip_prefix(code_sym) else { continue };
            if !PREFIXABLE.contains(&base_code) { continue; }
            let base = convert_unit_static(base_code)?;
            // 面積・体積は接頭辞の冪（km2 = (km)²、cm3 = (cm)³）
            let (power, ja, en, en_pl) = match base_code {
                "m2" => (2, format!("平方{ja_pre}メートル"),
                         format!("square {en_pre}metre"),
                         format!("square {en_pre}metres")),
                "m3" => (3, format!("立方{ja_pre}メートル"),
                         format!("cubic {en_pre}metre"),
                         format!("cubic {en_pre}metres")),
                _ => (1, format!("{ja_pre}{}", base.ja),
                      format!("{en_pre}{}", base.en),
                      format!("{en_pre}{}", base.en_pl)),
            };
            return Some(ConvertUnit {
                code: code.to_string(), dim: base.dim,
                factor: base.factor * factor.powi(power),
                symbol: format!("{sym}{}", base.symbol),
                ja, en, en_pl, recip: false, prefix_symbol: String::new(),
            });
        }
    }
    None
}

/// per単位（$/acre、kg/m2、/km2 等）を分子・分母の合成で生成する。
/// 通貨/面積・質量/面積・人口密度など本家の per 単位全般に対応する。
fn convert_unit_per(code: &str) -> Option<ConvertUnit> {
    let (num_code, den_code) = code.split_once('/')?;
    let den = convert_unit_basic(den_code.trim())?;
    if den.recip || den.dim == "temp" { return None; }
    if num_code.trim().is_empty() {
        // /km2 等（人口密度）
        return Some(ConvertUnit {
            code: code.to_string(), dim: format!("1/{}", den.dim),
            factor: 1.0 / den.factor,
            symbol: format!("/{}", den.symbol),
            ja: format!("/{}", den.ja),
            en: format!("per {}", den.en),
            en_pl: format!("per {}", den.en_pl),
            recip: false, prefix_symbol: String::new(),
        });
    }
    let num = convert_unit_basic(num_code.trim())?;
    if num.recip || num.dim == "temp" { return None; }
    // 通貨が分子なら記号は値の前（$120/acre）、名前は「ドル/エーカー」
    let (symbol, prefix_symbol) = if !num.prefix_symbol.is_empty() {
        (format!("/{}", den.symbol), num.prefix_symbol.clone())
    } else {
        (format!("{}/{}", num.symbol, den.symbol), String::new())
    };
    Some(ConvertUnit {
        code: code.to_string(),
        dim: format!("{}/{}", num.dim, den.dim),
        factor: num.factor / den.factor,
        symbol, prefix_symbol,
        ja: format!("{}/{}", num.ja, den.ja),
        en: format!("{} per {}", num.en, den.en),
        en_pl: format!("{} per {}", num.en_pl, den.en_pl),
        recip: false,
    })
}

/// 静的表・接頭辞生成のみ（per単位の分子分母用。再帰しない）。
fn convert_unit_basic(code: &str) -> Option<ConvertUnit> {
    let code = convert_alias(code.trim());
    convert_unit_static(code).or_else(|| convert_unit_prefixed(code))
}

/// 工学表記接頭辞（e3=thousand、e6=million、e9=billion、e12=trillion、
/// e15=quadrillion。本家 Module:Convert の engineering notation）。
/// 例: e3m2 = 123.4 thousand square metres、e6acre = million acres。
/// 温度・逆数単位には付けられない（本家仕様）。
fn convert_unit_eng(code: &str) -> Option<ConvertUnit> {
    for (prefix, exp, en_scale, ja_scale) in [
        ("e15", 15, "quadrillion", "千兆"),
        ("e12", 12, "trillion", "兆"),
        ("e9", 9, "billion", "十億"),
        ("e6", 6, "million", "百万"),
        ("e3", 3, "thousand", "千"),
    ] {
        let Some(base_code) = code.strip_prefix(prefix) else { continue };
        if base_code.is_empty() { return None; }
        let base = convert_unit_basic(base_code)
            .or_else(|| convert_unit_per(base_code))?;
        if base.dim == "temp" || base.recip { return None; }
        let sup: String = exp.to_string().chars().map(|c| match c {
            '0' => '⁰', '1' => '¹', '2' => '²', '3' => '³', '4' => '⁴',
            '5' => '⁵', '6' => '⁶', '7' => '⁷', '8' => '⁸', _ => '⁹',
        }).collect();
        // 通貨（前置記号のみ）は記号側を空のまま名前で規模を示す
        let symbol = if base.symbol.is_empty() {
            String::new()
        } else {
            format!("×10{sup} {}", base.symbol)
        };
        return Some(ConvertUnit {
            code: code.to_string(), dim: base.dim,
            factor: base.factor * 10f64.powi(exp),
            symbol,
            ja: format!("{ja_scale}{}", base.ja),
            en: format!("{en_scale} {}", base.en_pl),
            en_pl: format!("{en_scale} {}", base.en_pl),
            recip: false, prefix_symbol: base.prefix_symbol,
        });
    }
    None
}

fn convert_unit(code: &str) -> Option<ConvertUnit> {
    let code = convert_alias(code.trim());
    convert_unit_static(code)
        .or_else(|| convert_unit_prefixed(code))
        .or_else(|| convert_unit_per(code))
        .or_else(|| convert_unit_eng(code))
}

fn convert_default_to(from: &ConvertUnit) -> Option<String> {
    let fixed = match from.code.as_str() {
        "km" => "mi", "mi" => "km", "m" => "ft", "ft" => "m",
        "cm" => "in", "in" => "cm", "mm" => "in", "yd" => "m",
        "nmi" => "km", "kg" => "lb", "lb" => "kg", "g" => "oz",
        "oz" => "g", "t" => "LT", "LT" => "t", "ton" => "t",
        "ha" => "acre", "acre" => "ha",
        "km2" => "sqmi", "sqmi" => "km2", "m2" => "sqft", "sqft" => "m2",
        "L" => "gal", "gal" => "L", "ml" => "floz", "m3" => "cuft",
        "cuft" => "m3", "km/h" => "mph", "mph" => "km/h",
        "m/s" => "ft/s", "kn" => "km/h", "C" => "F", "F" => "C",
        "K" => "C", "kPa" => "psi", "psi" => "kPa", "bar" => "psi",
        "kW" => "hp", "hp" => "kW", "坪" => "m2",
        // 燃費は本家同様 L/100km と mpg の併記が既定
        "mpgus" => "L/100km mpgimp", "mpgimp" => "L/100km mpgus",
        "km/L" => "mpgimp mpgus", "L/100km" => "mpgimp mpgus",
        "L/km" => "mpgimp mpgus",
        "AU" => "km", "ly" => "pc", "pc" => "ly",
        "ct" => "g", "ozt" => "g", "bbl" => "L",
        "Mach" => "km/h", "eV" => "J", "kWh" => "MJ",
        "rpm" => "Hz", "deg" => "rad-angle", "rad-angle" => "deg",
        _ => "",
    };
    if !fixed.is_empty() { return Some(fixed.to_string()); }
    // 工学表記は本家 conversion data の既定出力表に従う
    let eng_fixed = match from.code.as_str() {
        "e3acre" | "e6acre" => "km2",
        "e3m2" | "e6m2" => "e6sqft",
        "e6km2" => "e6sqmi",
        "e6sqmi" => "e6km2",
        "e3km2" => "e3sqmi",
        "e3sqmi" => "e3km2",
        _ => "",
    };
    if !eng_fixed.is_empty() { return Some(eng_fixed.to_string()); }
    for prefix in ["e15", "e12", "e9", "e6", "e3"] {
        if let Some(base_code) = from.code.strip_prefix(prefix) {
            if let Some(base) = convert_unit_basic(base_code)
                .or_else(|| convert_unit_per(base_code)) {
                if let Some(def) = convert_default_to(&base) {
                    // 既定出力にも同じ規模を付ける（e6km→e6mi）。
                    // ただし通貨・温度等の複合既定はそのまま使う
                    let scaled: Vec<String> = def.split_whitespace()
                        .map(|t| if t.contains('/') || t.starts_with('e') {
                            t.to_string()
                        } else {
                            format!("{prefix}{t}")
                        }).collect();
                    return Some(scaled.join(" "));
                }
            }
            break;
        }
    }
    // per単位は分子・分母を英米⇔メートルで入れ替える（$/acre→$/ha、lb/sqft→kg/m2）
    if let Some((num, den)) = from.code.split_once('/') {
        fn swap(code: &str) -> Option<&str> {
            Some(match code {
                "acre" => "ha", "ha" => "acre", "sqmi" => "km2",
                "km2" => "sqmi", "sqft" => "m2", "m2" => "sqft",
                "lb" => "kg", "kg" => "lb", "oz" => "g", "g" => "oz",
                "mi" => "km", "km" => "mi", "ft" => "m", "m" => "ft",
                "in" => "cm", "cm" => "in", "gal" => "L", "L" => "gal",
                "ton" => "t", "t" => "ton", "cuft" => "m3", "m3" => "cuft",
                _ => return None,
            })
        }
        let new_num = if num.is_empty() { Some("") } else { swap(num).or(Some(num)) };
        let new_den = swap(den).or(Some(den));
        if let (Some(n), Some(d)) = (new_num, new_den) {
            if n != num || d != den {
                return Some(format!("{n}/{d}"));
            }
        }
    }
    // 接頭辞付き電力・エネルギー等は次元既定へ
    match from.dim.as_str() {
        "power" => Some("hp".to_string()),
        "voltage" => Some("V".to_string()),
        "current" => Some("A".to_string()),
        _ => None,
    }
}

/// 数値トークン解析。返り値: (値, 表示文字列, 入力小数桁)。
/// 分数（1/2）、帯分数（5+3/4）、小数・カンマ区切りに対応。
fn convert_parse_value(tok: &str) -> Option<(f64, String, i32)> {
    let t = tok.trim().replace(',', "");
    if t.is_empty() { return None; }
    // 帯分数 a+b/c
    if let Some((whole, frac)) = t.split_once('+') {
        if let (Ok(w), Some((n, d))) = (whole.trim().parse::<f64>(),
            frac.trim().split_once('/').and_then(|(a, b)| {
                Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
            })) {
            if d != 0.0 {
                let sign = if w < 0.0 { -1.0 } else { 1.0 };
                let v = w + sign * n / d;
                let disp = format!("{}+ {}", convert_fmt_plain(w, 0),
                    convert_fraction_str(n, d));
                let dp = (d.log10().ceil() as i32).max(1);
                return Some((v, disp, dp));
            }
        }
    }
    // 分数 a/b
    if let Some((a, b)) = t.split_once('/') {
        if let (Ok(n), Ok(d)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            if d != 0.0 {
                let dp = (d.abs().log10().ceil() as i32).max(1);
                return Some((n / d, convert_fraction_str(n, d), dp));
            }
        }
        return None;
    }
    let v: f64 = t.parse().ok()?;
    let dp = t.split_once('.').map(|(_, f)| {
        f.trim_end_matches(|c: char| !c.is_ascii_digit()).len() as i32
    }).unwrap_or(0);
    Some((v, convert_fmt_plain(v, dp), dp))
}

fn convert_fraction_str(n: f64, d: f64) -> String {
    let (mut n, mut d) = (n as i64, d as i64);
    if d < 0 { n = -n; d = -d; }
    let g = gcd_i64(n.abs(), d.abs()).max(1);
    n /= g; d /= g;
    if d == 1 { return format!("{n}"); }
    let sign = if n < 0 { "−" } else { "" };
    format!("{sign}{}⁄{}", n.abs(), d)
}

fn gcd_i64(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd_i64(b, a % b) }
}

/// 桁区切り付き固定小数表示（末尾ゼロ保持）。
fn convert_fmt_plain(v: f64, dp: i32) -> String {
    convert_fmt_comma(v, dp, "default", true)
}

fn convert_fmt_comma(v: f64, dp: i32, comma: &str, keep_zeros: bool) -> String {
    let scale = 10f64.powi(dp);
    let rounded = (v * scale).round() / scale;
    let raw = if dp > 0 {
        format!("{:.*}", dp as usize, rounded.abs())
    } else {
        format!("{}", rounded.abs().round() as i64)
    };
    let raw = if keep_zeros { raw } else if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.').to_string()
    } else { raw };
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (raw, None),
    };
    let grouped = match comma {
        "off" => int_part.clone(),
        "gaps" => group_digits(&int_part, ' '),
        "5" if int_part.len() < 5 => int_part.clone(),
        _ => group_digits(&int_part, ','),
    };
    let sign = if rounded < 0.0 { "−" } else { "" };
    match frac_part {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

fn group_digits(int_part: &str, sep: char) -> String {
    let digits: Vec<char> = int_part.chars().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 { out.push(sep); }
        out.push(*c);
    }
    out
}

/// 有効数字表示（末尾ゼロ保持）。
fn convert_fmt_sigfig(v: f64, sigfig: usize, comma: &str) -> String {
    if v == 0.0 { return "0".to_string(); }
    let exp = v.abs().log10().floor() as i32;
    let dp = sigfig as i32 - 1 - exp;
    let scale = 10f64.powi(dp);
    let rounded = (v * scale).round() / scale;
    // 繰り上がりで桁が増えた場合（9.99→10）は小数桁を1つ減らす
    let exp2 = rounded.abs().log10().floor() as i32;
    let dp = if exp2 > exp { dp - 1 } else { dp };
    convert_fmt_comma(rounded, dp, comma, true)
}

/// 分数表示（frac=N / frac=-N）。
fn convert_fmt_fraction(v: f64, denom: i64) -> String {
    let horizontal = denom < 0;
    let denom = denom.abs().max(1);
    let sign = if v < 0.0 { "−" } else { "" };
    let abs = v.abs();
    let mut whole = abs.floor() as i64;
    let mut num = ((abs - whole as f64) * denom as f64).round() as i64;
    if num >= denom { whole += 1; num = 0; }
    if num == 0 { return format!("{sign}{whole}"); }
    let g = gcd_i64(num, denom).max(1);
    let (num, den) = (num / g, denom / g);
    let frac = if horizontal {
        format!("<span class=\"frac\"><sup>{num}</sup>/<sub>{den}</sub></span>")
    } else {
        format!("{num}⁄{den}")
    };
    if whole == 0 {
        format!("{sign}{frac}")
    } else {
        format!("{sign}{whole} {frac}")
    }
}

/// 英語の数詞（spell=in/on）。
fn convert_spell(v: f64) -> String {
    const ONES: &[&str] = &["zero", "one", "two", "three", "four", "five",
        "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
        "thirteen", "fourteen", "fifteen", "sixteen", "seventeen",
        "eighteen", "nineteen"];
    const TENS: &[&str] = &["", "", "twenty", "thirty", "forty", "fifty",
        "sixty", "seventy", "eighty", "ninety"];
    fn under1000(n: i64) -> String {
        let mut parts: Vec<String> = Vec::new();
        if n >= 100 {
            parts.push(format!("{} hundred", ONES[(n / 100) as usize]));
        }
        let rest = n % 100;
        if rest >= 20 {
            let mut s = TENS[(rest / 10) as usize].to_string();
            if rest % 10 > 0 {
                s.push('-');
                s.push_str(ONES[(rest % 10) as usize]);
            }
            parts.push(s);
        } else if rest > 0 || parts.is_empty() {
            parts.push(ONES[rest as usize].to_string());
        }
        parts.join(" ")
    }
    let sign = if v < 0.0 { "minus " } else { "" };
    let abs = v.abs();
    let int = abs.floor() as i64;
    let mut s = if int >= 1_000_000 {
        format!("{} million {}", under1000(int / 1_000_000),
            if int % 1_000_000 > 0 {
                convert_spell((int % 1_000_000) as f64)
            } else { String::new() })
            .trim().to_string()
    } else if int >= 1000 {
        let rest = int % 1000;
        if rest > 0 {
            format!("{} thousand {}", under1000(int / 1000), under1000(rest))
        } else {
            format!("{} thousand", under1000(int / 1000))
        }
    } else {
        under1000(int)
    };
    let frac = abs - int as f64;
    if frac > 1e-9 {
        let digits = format!("{frac:.6}");
        let digits = digits.trim_start_matches("0.")
            .trim_end_matches('0');
        if !digits.is_empty() {
            let words: Vec<&str> = digits.chars()
                .map(|c| ONES[c as usize - '0' as usize]).collect();
            s.push_str(&format!(" point {}", words.join(" ")));
        }
    }
    format!("{sign}{s}")
}

/// {{convert}} 本体。範囲・分数・abbr/disp/sigfig/round/frac・
/// 複数出力単位・複合入力（6 ft 3 in）・ftin出力に対応する。
fn convert_html(ctx: &RenderCtx, args: &TArgs, abbr_on_default: bool) -> String {
    let error_text = args.get(&["error"]).map(|s| s.to_string());
    let fail = |fallback: String| -> String {
        match &error_text {
            Some(e) => render_inline(ctx, e),
            None => fallback,
        }
    };
    let tokens: Vec<String> = args.positional.iter()
        .map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    if tokens.is_empty() { return fail(String::new()); }

    const SEPS: &[&str] = &["-", "–", "to", "and", "or", "x", "by", "xx",
        "×", "+/-", "±", "and(-)"];
    // 値・区切り・単位の切り分け
    let mut values: Vec<(f64, String, i32)> = Vec::new();
    let mut seps: Vec<String> = Vec::new();
    let mut compound: Option<Vec<(f64, String, ConvertUnit)>> = None;
    let mut rest: &[String] = &tokens;
    // 帯分数 1|1/2|in|cm
    if tokens.len() >= 3
        && tokens[0].parse::<i64>().is_ok()
        && tokens[1].contains('/')
        && convert_unit(&tokens[2]).is_some()
    {
        if let Some((fv, fdisp, fdp)) = convert_parse_value(&tokens[1]) {
            let whole: f64 = tokens[0].parse().unwrap_or(0.0);
            let sign = if whole < 0.0 { -1.0 } else { 1.0 };
            values.push((whole + sign * fv,
                format!("{} {}", convert_fmt_plain(whole, 0), fdisp), fdp));
            rest = &tokens[2..];
        }
    }
    if values.is_empty() {
        // 複合入力 6|ft|3|in|m
        let is_compound = tokens.len() >= 4
            && convert_parse_value(&tokens[0]).is_some()
            && convert_unit(&tokens[1]).is_some()
            && convert_parse_value(&tokens[2]).is_some()
            && convert_unit(&tokens[3]).is_some()
            && convert_unit(&tokens[1]).map(|u| u.dim)
                == convert_unit(&tokens[3]).map(|u| u.dim)
            && !SEPS.contains(&tokens[2].as_str());
        if is_compound {
            let (v1, d1, _) = convert_parse_value(&tokens[0]).unwrap();
            let (v2, d2, dp2) = convert_parse_value(&tokens[2]).unwrap();
            let u1 = convert_unit(&tokens[1]).unwrap();
            let u2 = convert_unit(&tokens[3]).unwrap();
            values.push((v1 + v2 * u2.factor / u1.factor, String::new(), dp2));
            compound = Some(vec![(v1, d1, u1.clone()), (v2, d2, u2)]);
            rest = &tokens[4..];
            // from単位は複合の先頭単位として扱う（rest先頭はto単位）
            let to_tokens: Vec<String> = rest.to_vec();
            return convert_finish(ctx, args, abbr_on_default, values, seps,
                compound, u1, to_tokens, &fail);
        }
        // 範囲・単一値
        let Some(first) = convert_parse_value(&tokens[0]) else {
            return fail(esc_html(&tokens.join(" ")));
        };
        values.push(first);
        rest = &tokens[1..];
        while rest.len() >= 2 && SEPS.contains(&rest[0].as_str()) {
            let Some(v) = convert_parse_value(&rest[1]) else { break };
            seps.push(rest[0].clone());
            values.push(v);
            rest = &rest[2..];
        }
    }
    if rest.is_empty() {
        return fail(esc_html(&tokens.join(" ")));
    }
    let Some(from) = convert_unit(&rest[0]) else {
        return fail(esc_html(&tokens.join(" ")));
    };
    let to_tokens: Vec<String> = rest[1..].to_vec();
    convert_finish(ctx, args, abbr_on_default, values, seps, compound,
        from, to_tokens, &fail)
}

#[allow(clippy::too_many_arguments)]
fn convert_finish(ctx: &RenderCtx, args: &TArgs, abbr_on_default: bool,
                  values: Vec<(f64, String, i32)>, seps: Vec<String>,
                  compound: Option<Vec<(f64, String, ConvertUnit)>>,
                  mut from: ConvertUnit, mut to_tokens: Vec<String>,
                  fail: &dyn Fn(String) -> String) -> String {
    let lang = ctx.lang.as_str();
    // 精度指定（位置引数）を取り出す
    let mut precision: Option<i32> = args.get(&["precision"])
        .and_then(|v| v.parse().ok());
    // to単位は to_tokens[0]、その次が整数なら精度、残りはdisp/adj用追加引数
    let to_spec = if to_tokens.is_empty() {
        convert_default_to(&from)
    } else {
        Some(to_tokens.remove(0))
    };
    if precision.is_none() {
        if let Some(first) = to_tokens.first() {
            if let Ok(p) = first.parse::<i32>() {
                if (-6..=10).contains(&p) {
                    precision = Some(p);
                    to_tokens.remove(0);
                }
            }
        }
    }
    let extra = to_tokens;
    let Some(to_spec) = to_spec else {
        let v = &values[0];
        return fail(format!("{} {}", esc_html(&v.1), esc_html(&from.symbol)));
    };
    // 出力単位（空白区切りで複数、ftinは複合出力）
    let mut outputs: Vec<Option<ConvertUnit>> = Vec::new();
    let mut ftin = false;
    // 複合出力 e6km+e6mi は空白区切りの複数出力と同じ扱い（本家 combinations）
    for code in to_spec.split_whitespace().flat_map(|t| t.split('+')) {
        if code == "ftin" {
            ftin = true;
            outputs.push(convert_unit("ft"));
        } else {
            outputs.push(convert_unit(code));
        }
    }
    if outputs.is_empty() || outputs.iter().any(|o| o.is_none()) {
        let v = &values[0];
        return fail(format!("{} {}", esc_html(&v.1), esc_html(&from.symbol)));
    }
    let mut out_units: Vec<ConvertUnit> =
        outputs.into_iter().map(|o| o.unwrap()).collect();
    if args.get(&["order"]) == Some("out") {
        out_units.retain(|u| u.code != from.code);
        if out_units.is_empty() { out_units.push(from.clone()); }
    }
    if out_units.iter().any(|u| u.dim != from.dim) {
        let v = &values[0];
        return fail(format!("{} {}", esc_html(&v.1), esc_html(&from.symbol)));
    }
    // |$=€ 通貨記号の置換（換算はしない。本家 currency per unit）
    if let Some(sign) = args.get(&["$"]) {
        if !from.prefix_symbol.is_empty() {
            from.prefix_symbol = sign.to_string();
        }
        for u in out_units.iter_mut() {
            if !u.prefix_symbol.is_empty() {
                u.prefix_symbol = sign.to_string();
            }
        }
    }

    let abbr = args.get(&["abbr"])
        .unwrap_or(if abbr_on_default { "on" } else { "out" });
    let (symbol_in, symbol_out, values_only, both_in) = match abbr {
        "on" | "unit" | "none" => (true, true, false, false),
        "off" => (false, false, false, false),
        "in" => (true, false, false, false),
        "values" => (true, true, true, false),
        "~" => (false, true, false, true),
        _ => (false, true, false, false),
    };
    let disp = args.get(&["disp"]).unwrap_or("b");
    let order_flip = args.get(&["order"]) == Some("flip") || disp == "flip";
    let sp_us = args.get(&["sp"]) == Some("us");
    let comma = args.get(&["comma"]).unwrap_or("default");
    let lk = args.get(&["lk"]).unwrap_or("off");
    let adj = args.get(&["adj"]).unwrap_or("");
    let adj_on = adj == "on" || adj == "mid" || adj == "pre";
    let sigfig: Option<usize> = args.get(&["sigfig"])
        .and_then(|v| v.parse().ok()).filter(|n| *n >= 1);
    let frac: Option<i64> = args.get(&["frac"]).and_then(|v| v.parse().ok());
    let round_each = args.get(&["round"]) == Some("each");
    let round_step: Option<f64> = args.get(&["round"])
        .and_then(|v| v.parse().ok()).filter(|n: &f64| *n > 0.0);
    let spell = args.get(&["spell"]).unwrap_or("");
    let spell_in = ["in", "In", "on", "On"].contains(&spell);
    let spell_out = ["on", "On"].contains(&spell);
    let spell_cap = spell == "In" || spell == "On";

    let unit_text = |unit: &ConvertUnit, symbol: bool, plural: bool,
                     link: bool| -> String {
        let text = if symbol {
            unit.symbol.to_string()
        } else if lang == "ja" {
            unit.ja.to_string()
        } else {
            let name = if plural && !adj_on { &unit.en_pl } else { &unit.en };
            if sp_us {
                name.replace("metres", "meters").replace("metre", "meter")
                    .replace("litres", "liters").replace("litre", "liter")
                    .replace("tonnes", "metric tons")
                    .replace("tonne", "metric ton")
            } else {
                name.to_string()
            }
        };
        if link {
            let article = if lang == "ja" { &unit.ja } else { &unit.en };
            wiki_link_html(ctx, article, &text)
        } else {
            esc_html(&text)
        }
    };
    // 値と単位の結合（日本語名は空白なし、adjはハイフン）
    let join_unit = |value: &str, unit_html: &str, symbol: bool,
                     unit: &ConvertUnit, hyphen: bool| -> String {
        if symbol && !unit.prefix_symbol.is_empty() {
            // 通貨等は記号が値の前（$120、$120/acre）
            format!("{}{value}{unit_html}", esc_html(&unit.prefix_symbol))
        } else if symbol && (["¢", "%", "‰", "°"].contains(&unit.symbol.as_str())
            || unit.symbol.starts_with('/')) {
            // セント・パーセント・人口密度等は値に密着させる（本家形式）
            format!("{value}{unit_html}")
        } else if unit_html.is_empty() {
            value.to_string()
        } else if hyphen {
            format!("{value}-{unit_html}")
        } else if lang == "ja" && !symbol
            && unit.ja.chars().any(|c| {
                ('\u{3040}'..='\u{30ff}').contains(&c)
                    || ('\u{4e00}'..='\u{9fff}').contains(&c)
            }) {
            format!("{value}{unit_html}")
        } else {
            format!("{value} {unit_html}")
        }
    };

    let is_dimension = seps.iter().any(|s| ["x", "by", "xx", "×"].contains(&s.as_str()));
    let sep_display = |sep: &str, input: bool| -> String {
        match sep {
            "-" | "–" => "–".to_string(),
            "to" => if lang == "ja" { " – ".to_string() } else { " to ".to_string() },
            "and" | "and(-)" => if lang == "ja" { "、".to_string() } else { " and ".to_string() },
            "or" => if lang == "ja" { " または ".to_string() } else { " or ".to_string() },
            "x" => if input { " by ".to_string() } else { " × ".to_string() },
            "by" => " by ".to_string(),
            "xx" | "×" => " × ".to_string(),
            "+/-" | "±" => " ± ".to_string(),
            other => format!(" {other} "),
        }
    };

    // 入力側文字列
    let input_values: Vec<String> = values.iter().map(|(v, disp_str, dp)| {
        if spell_in {
            let mut s = convert_spell(*v);
            if spell_cap {
                let mut chars = s.chars();
                if let Some(c) = chars.next() {
                    s = c.to_uppercase().collect::<String>() + chars.as_str();
                }
            }
            s
        } else if let Some(ri) = adj.strip_prefix("ri")
            .and_then(|n| n.parse::<i32>().ok()) {
            convert_fmt_comma(*v, ri, comma, false)
        } else if disp_str.is_empty() {
            convert_fmt_comma(*v, *dp, comma, true)
        } else {
            // 入力表示は桁区切りだけ付け直す（分数表示はそのまま）
            if disp_str.contains('⁄') || disp_str.contains('+') {
                esc_html(disp_str)
            } else {
                convert_fmt_comma(*v, *dp, comma, true)
            }
        }
    }).collect();
    let plural_in = values.iter().any(|(v, _, _)| v.abs() != 1.0);
    let preunit: Option<(String, Option<String>)> = if disp == "preunit" {
        extra.first().map(|t| (t.clone(), extra.get(1).cloned()))
    } else { None };
    let build_side = |value_strs: &[String], unit: &ConvertUnit,
                      symbol: bool, plural: bool, link: bool,
                      input: bool, pre: Option<&str>| -> String {
        if values_only {
            let mut s = value_strs[0].clone();
            for (i, sep) in seps.iter().enumerate() {
                s.push_str(&sep_display(sep, input));
                s.push_str(&value_strs[i + 1]);
            }
            return s;
        }
        let unit_html = if both_in && input {
            format!("{} ({})",
                unit_text(unit, false, plural, link),
                esc_html(&unit.symbol))
        } else {
            unit_text(unit, symbol, plural, link)
        };
        if is_dimension && symbol {
            // 寸法表示で記号の場合は各値に単位を付ける
            let mut s = join_unit(&value_strs[0], &unit_html, symbol, unit, adj_on && input);
            for (i, sep) in seps.iter().enumerate() {
                s.push_str(&sep_display(sep, input));
                s.push_str(&join_unit(&value_strs[i + 1], &unit_html, symbol, unit, adj_on && input));
            }
            return s;
        }
        let mut s = value_strs[0].clone();
        for (i, sep) in seps.iter().enumerate() {
            s.push_str(&sep_display(sep, input));
            s.push_str(&value_strs[i + 1]);
        }
        if let Some(pre) = pre {
            s = format!("{s} {}", render_inline(ctx, pre));
            return format!("{s} {unit_html}");
        }
        if adj == "pre" && input {
            if let Some(text) = extra.first() {
                return format!("{s} {} {unit_html}", render_inline(ctx, text));
            }
        }
        let joined = join_unit(&s, &unit_html, symbol, unit, adj_on && input);
        if adj == "mid" && input {
            if let Some(text) = extra.first() {
                return format!("{joined}{}", render_inline(ctx, text));
            }
        }
        joined
    };
    let input_str = if let Some(parts) = &compound {
        // 複合入力: 6 ft 3 in / 6フィート3インチ
        parts.iter().map(|(v, d, u)| {
            let vs = if spell_in { convert_spell(*v) } else { esc_html(d) };
            let uh = unit_text(u, symbol_in, v.abs() != 1.0,
                lk == "on" || lk == "in");
            if values_only { vs } else { join_unit(&vs, &uh, symbol_in, u, adj_on) }
        }).collect::<Vec<_>>().join(" ")
    } else {
        build_side(&input_values, &from, symbol_in, plural_in,
            lk == "on" || lk == "in", true,
            preunit.as_ref().map(|(a, _)| a.as_str()))
    };

    // 出力側（単位ごと）
    let convert_value = |v: f64, to: &ConvertUnit, uncertainty: bool| -> f64 {
        if from.dim == "temp" {
            if uncertainty {
                v * from.factor / to.factor
            } else {
                let celsius = match from.code.as_str() {
                    "C" => v,
                    "F" => (v - 32.0) * 5.0 / 9.0,
                    "K" => v - 273.15,
                    "R" => (v - 491.67) * 5.0 / 9.0,
                    _ => v,
                };
                match to.code.as_str() {
                    "C" => celsius,
                    "F" => celsius * 9.0 / 5.0 + 32.0,
                    "K" => celsius + 273.15,
                    "R" => (celsius + 273.15) * 9.0 / 5.0,
                    _ => celsius,
                }
            }
        } else if from.recip || to.recip {
            // 燃費等の逆数単位: 基準値 = factor / 値（mpg ⇔ L/100km）
            if uncertainty {
                // ± は主値まわりの微分で換算する
                let main = values[0].0;
                let f = |x: f64| {
                    let base = if from.recip { from.factor / x }
                               else { x * from.factor };
                    if to.recip { to.factor / base } else { base / to.factor }
                };
                (f(main + v) - f(main)).abs()
            } else {
                let base = if from.recip { from.factor / v }
                           else { v * from.factor };
                if to.recip { to.factor / base } else { base / to.factor }
            }
        } else {
            v * from.factor / to.factor
        }
    };
    let format_output = |out_v: f64, dp: i32| -> String {
        if spell_out {
            let scale = 10f64.powi(dp);
            let mut s = convert_spell((out_v * scale).round() / scale);
            if spell_cap {
                let mut chars = s.chars();
                if let Some(c) = chars.next() {
                    s = c.to_uppercase().collect::<String>() + chars.as_str();
                }
            }
            return s;
        }
        if let Some(f) = frac {
            return convert_fmt_fraction(out_v, f);
        }
        if let Some(sf) = sigfig {
            return convert_fmt_sigfig(out_v, sf, comma);
        }
        if let Some(step) = round_step {
            let rounded = (out_v / step).round() * step;
            let dp = if step < 1.0 {
                (-step.log10().ceil() as i32).max(0)
            } else { 0 };
            return convert_fmt_comma(rounded, dp, comma, false);
        }
        convert_fmt_comma(out_v, dp, comma, false)
    };
    // 既定精度: 入力精度に見合う桁、ただし最低2有効数字
    let default_dp = |to: &ConvertUnit, outs: &[f64]| -> i32 {
        let factor = if from.recip || to.recip {
            let main = values[0].0;
            if main != 0.0 {
                ((convert_value(main * 1.001, to, false)
                    - convert_value(main, to, false)) / (main * 0.001)).abs()
            } else { from.factor / to.factor }
        } else {
            from.factor / to.factor
        };
        let min_input_dp = values.iter().map(|(_, _, dp)| *dp).min().unwrap_or(0);
        let uncertainty = factor.abs() * 10f64.powi(-min_input_dp);
        let unc_dp = if uncertainty > 0.0 {
            (-uncertainty.log10()).floor() as i32
        } else { 2 };
        let min_abs = outs.iter().map(|v| v.abs())
            .filter(|v| *v > 0.0).fold(f64::INFINITY, f64::min);
        let sf_dp = if min_abs.is_finite() && min_abs > 0.0 {
            1 - min_abs.log10().floor() as i32
        } else { 0 };
        // 入力の有効数字に合わせる（123.4 e3m2 → 1.328 e6sqft）。
        // 小数点のない整数の末尾ゼロは有効数字に数えない（100 km → 62 mi）
        let in_sf = values.iter()
            .filter(|(_, disp_str, _)| {
                !disp_str.contains('⁄') && !disp_str.contains('+')
            })
            .map(|(_, disp_str, _)| {
            let s = disp_str.replace(',', "");
            let digits: String = s.chars()
                .filter(|c| c.is_ascii_digit()).collect();
            let digits = digits.trim_start_matches('0');
            let digits = if s.contains('.') {
                digits
            } else {
                digits.trim_end_matches('0')
            };
            digits.len() as i32
        }).filter(|n| *n > 0).min().unwrap_or(0);
        let in_sf_dp = if in_sf >= 2 && min_abs.is_finite() && min_abs > 0.0 {
            in_sf - 1 - min_abs.log10().floor() as i32
        } else { i32::MIN / 2 };
        unc_dp.max(sf_dp).max(in_sf_dp).clamp(-6, 10)
    };

    let mut output_strs: Vec<String> = Vec::new();
    let mut output_numbers: Vec<String> = Vec::new();
    for to in &out_units {
        if ftin && to.code == "ft" && from.dim == "length" {
            // ftin複合出力: 6 ft 1 in
            let mut parts_out: Vec<String> = Vec::new();
            for (i, (v, _, _)) in values.iter().enumerate() {
                let total_ft = convert_value(*v, to, false);
                let sign = if total_ft < 0.0 { -1.0 } else { 1.0 };
                let abs_ft = total_ft.abs();
                let mut whole_ft = abs_ft.floor();
                let mut inches = (abs_ft - whole_ft) * 12.0;
                if let Some(f) = frac {
                    let denom = f.abs().max(1) as f64;
                    inches = (inches * denom).round() / denom;
                } else if let Some(p) = precision {
                    let scale = 10f64.powi(p);
                    inches = (inches * scale).round() / scale;
                } else {
                    inches = inches.round();
                }
                if inches >= 12.0 { whole_ft += 1.0; inches -= 12.0; }
                let ft_str = convert_fmt_comma(sign * whole_ft, 0, comma, false);
                let in_str = if let Some(f) = frac {
                    let whole_in = inches.floor();
                    let frac_part = inches - whole_in;
                    if frac_part > 1e-9 && whole_in > 0.0 {
                        format!("{}+ {}", whole_in as i64,
                            convert_fmt_fraction(frac_part, f))
                    } else {
                        convert_fmt_fraction(inches, f)
                    }
                } else {
                    convert_fmt_comma(inches, precision.unwrap_or(0), comma, false)
                };
                let ft_unit = convert_unit("ft").unwrap();
                let in_unit = convert_unit("in").unwrap();
                let ft_html = unit_text(&ft_unit, symbol_out, whole_ft != 1.0,
                    lk == "on" || lk == "out");
                let in_html = unit_text(&in_unit, symbol_out, inches != 1.0,
                    lk == "on" || lk == "out");
                let _ = i;
                parts_out.push(format!("{} {}",
                    join_unit(&ft_str, &ft_html, symbol_out, &ft_unit, false),
                    join_unit(&in_str, &in_html, symbol_out, &in_unit, false)));
            }
            let mut s = parts_out[0].clone();
            for (i, sep) in seps.iter().enumerate() {
                s.push_str(&sep_display(sep, false));
                s.push_str(&parts_out[i + 1]);
            }
            output_numbers.push(s.clone());
            output_strs.push(s);
            continue;
        }
        let outs: Vec<f64> = values.iter().enumerate().map(|(i, (v, _, _))| {
            let uncertainty = i > 0
                && seps.get(i - 1).map(|s| s == "+/-" || s == "±").unwrap_or(false);
            convert_value(*v, to, uncertainty)
        }).collect();
        let dp = precision.unwrap_or_else(|| default_dp(to, &outs));
        let out_strs: Vec<String> = outs.iter().map(|ov| {
            if round_each && precision.is_none() && sigfig.is_none()
                && frac.is_none() && round_step.is_none() {
                format_output(*ov, default_dp(to, &[*ov]))
            } else {
                format_output(*ov, dp)
            }
        }).collect();
        output_numbers.push(out_strs.join(
            &seps.first().map(|s| sep_display(s, false)).unwrap_or_default()));
        let plural_out = outs.iter().any(|v| v.abs() != 1.0);
        output_strs.push(build_side(&out_strs, to, symbol_out, plural_out,
            lk == "on" || lk == "out", false,
            preunit.as_ref().and_then(|(a, b)| b.as_deref().or(Some(a.as_str())))));
    }
    let output_joined = if disp == "(or)" {
        output_strs.join(if lang == "ja" { " または " } else { " or " })
    } else {
        output_strs.join("; ")
    };
    let (left, right) = if order_flip {
        (output_joined.clone(), input_str.clone())
    } else {
        (input_str.clone(), output_joined.clone())
    };
    let result = match disp {
        "out" | "output only" => output_joined.clone(),
        "number" | "output number only" => output_numbers.join("; "),
        // disp=unit/unit2 は単位のみ表示。通貨は前置記号も含める
        // （$/acre、$、€/ha。本家 parts only）
        "unit" => {
            let t = unit_text(&from, symbol_in, plural_in,
                lk == "on" || lk == "in");
            if symbol_in && !from.prefix_symbol.is_empty() {
                format!("{}{t}", esc_html(from.prefix_symbol.trim_end()))
            } else { t }
        }
        "unit2" => {
            let t = unit_text(&out_units[0], symbol_out, true,
                lk == "on" || lk == "out");
            if symbol_out && !out_units[0].prefix_symbol.is_empty() {
                format!("{}{t}",
                    esc_html(out_units[0].prefix_symbol.trim_end()))
            } else { t }
        }
        "sqbr" => format!("{left} [{right}]"),
        "br" => format!("{left}<br />{right}"),
        "br()" => format!("{left}<br />({right})"),
        "comma" => format!("{left}, {right}"),
        "semicolon" => format!("{left}; {right}"),
        "or" => format!("{left}{} {right}",
            if lang == "ja" { " または" } else { " or" }),
        "x" => {
            let before = extra.first().cloned().unwrap_or_default();
            let after = extra.get(1).cloned().unwrap_or_default();
            format!("{left}{}{right}{}",
                render_inline(ctx, &before), render_inline(ctx, &after))
        }
        "table" => format!("{left}</td><td style=\"text-align:right\">{right}"),
        "tablecen" => format!("{left}</td><td style=\"text-align:center\">{right}"),
        _ => format!("{left} ({right})"),
    };
    if args.get(&["sortable"]) == Some("on") {
        format!("<span style=\"display:none\">{:.6}</span>{result}",
            values[0].0 * from.factor)
    } else {
        result
    }
}

/// 参考文献リスト（{{reflist}} / {{notelist}} / 末尾自動追加 共通）。
/// group で対象脚注を絞り、col は列数（"2"）または列幅（"30em"）、
/// liststyle は ol のマーカー様式（本家 reflist 引数）。
/// 出典エントリの冗長化: 描画済みエントリに含まれる最初の外部リンクの
/// ホスト名を返す（可視テキストに既にホスト名が含まれていれば None）。
/// リンクだけの出典エントリは、リンクを落とす抽出経路（trafilatura /
/// Readability 等）で出典ごと消えるため、サイト名相当のプレーンテキストを
/// 併記して出典がテキストとして残るようにする。
/// 描画済みエントリに含まれる最初の外部リンクの href を返す。
fn ref_first_href(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        let pos = rest.find("href=\"")?;
        let after = &rest[pos + 6..];
        let end = after.find('"')?;
        let v = &after[..end];
        if v.starts_with("http://") || v.starts_with("https://") {
            return Some(v.to_string());
        }
        rest = &after[end..];
    }
}

/// タグを除いた可視テキスト部分だけを取り出す。
fn ref_visible_text(text: &str) -> String {
    let mut visible = String::new();
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => visible.push(c),
            _ => {}
        }
    }
    visible
}

/// 出典エントリの冗長化（URL平文）: 最初の外部リンクの URL そのものを
/// 平文で返す（可視テキストに既に含まれていれば None）。リンクの href は
/// テキスト抽出で落ちるため、URL を平文で併記しないとテキストで読む
/// Muse には出典の飛び先が無いも同然になる（2026-12-29 の参加者指摘）。
fn ref_url_note(text: &str) -> Option<String> {
    let href = ref_first_href(text)?;
    if ref_visible_text(text).contains(&href) { return None; }
    Some(href)
}

fn ref_host_note(text: &str) -> Option<String> {
    let href = ref_first_href(text)?;
    let authority = href.split("://").nth(1)?;
    let hostport = authority.split(['/', '?', '#']).next()?;
    let host = hostport.rsplit('@').next()?.split(':').next()?;
    if host.is_empty() || !host.contains('.') { return None; }
    // タグを除いた可視テキストにホスト名が既出なら付けない
    // （URLそのものが見出しになっているエントリ等）
    if ref_visible_text(text).contains(host) { return None; }
    Some(host.to_string())
}

fn references_html(ctx: &RenderCtx, group: &str, col: Option<&str>,
                   liststyle: Option<&str>) -> String {
    let mut entries: Vec<usize> = ctx.refs.iter().enumerate()
        .filter(|(_, r)| r.used && r.group == group)
        .map(|(i, _)| i)
        .collect();
    if entries.is_empty() { return String::new(); }
    entries.sort_by_key(|&i| ctx.refs[i].order);
    let liststyle = liststyle.map(|v| v.trim().to_lowercase())
        .filter(|v| ["decimal", "lower-alpha", "upper-alpha", "lower-roman",
                     "upper-roman", "lower-greek", "disc", "none"]
            .contains(&v.as_str()));
    let styled = liststyle.as_deref().map(|v| v != "decimal").unwrap_or(false);
    let mut s = String::new();
    // 列組みは本家同様 div.reflist で包む
    let col_style = col.map(|c| c.trim()).filter(|c| !c.is_empty())
        .and_then(|c| {
            if let Ok(n) = c.parse::<usize>() {
                if n >= 2 {
                    // 列幅が20em未満にならないよう本家と同じ下限を付ける
                    return Some(format!(
                        "column-count:{};column-width:20em", n.min(6)));
                }
                return None;
            }
            // "30em" / "20em" / "300px" 等の列幅指定
            let (num, unit) = c.split_at(
                c.find(|ch: char| ch.is_ascii_alphabetic()).unwrap_or(c.len()));
            if num.parse::<f64>().is_ok()
                && ["em", "rem", "px", "ch"].contains(&unit) {
                return Some(format!("column-width:{c}"));
            }
            None
        });
    if let Some(style) = &col_style {
        s.push_str(&format!(
            "<div class=\"reflist\" style=\"{style}\">"));
    }
    let class = if styled { "references reflist-liststyle" } else { "references" };
    let style_attr = match &liststyle {
        Some(v) if styled => format!(" style=\"list-style-type:{v}\""),
        _ => String::new(),
    };
    s.push_str(&format!(
        "<ol class=\"{class}\" data-ref-group=\"{}\"{style_attr}>",
        esc_html(group)));
    for &i in &entries {
        let r = &ctx.refs[i];
        let mut text = if r.text.trim().is_empty() {
            "（出典の詳細は未定義）".to_string()
        } else {
            render_inline(ctx, r.text.trim())
        };
        // 出典エントリには URL そのものをプレーンテキストで併記する
        // （href はテキスト抽出で落ちるため。URL が取れない場合のみ
        // 従来どおりサイト名（ホスト名）を併記する）
        if let Some(url) = ref_url_note(&text) {
            text.push_str(&format!("（{url}）"));
        } else if let Some(host) = ref_host_note(&text) {
            text.push_str(&format!("（{host}）"));
        }
        if styled {
            // liststyle指定時はolマーカーが番号になるため span は出さない
            s.push_str(&format!(
                "<li id=\"{}\">{text}</li>", ref_anchor(&ctx.refs, i)));
        } else {
            s.push_str(&format!(
                "<li id=\"{}\"><span class=\"reference-number\">[{}]</span> {text}</li>",
                ref_anchor(&ctx.refs, i), esc_html(&ref_label(&ctx.refs, i))));
        }
    }
    s.push_str("</ol>");
    if col_style.is_some() { s.push_str("</div>"); }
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
    // 本家familycolorは "Niger–Congo" のようにenダッシュ表記もある
    let p = probe.to_lowercase().replace(['\u{2013}', '\u{2014}'], "-");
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

/// 言語Infoboxの語族色（本家 Infobox language/family-color のキルト表全41件）。
/// familycolor の英語名・日本語語族名の両方を受ける。
fn language_family_color(args: &TArgs) -> Option<&'static str> {
    let probe = ["familycolor", "語族", "family", "fam1", "言語系統"]
        .iter().filter_map(|k| args.get(&[k]))
        .map(plain_field_text).collect::<Vec<_>>().join(" ");
    // 本家familycolorは "Niger–Congo" のようにenダッシュ表記もある
    let p = probe.to_lowercase().replace(['\u{2013}', '\u{2014}'], "-");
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
    if has(&["hokan", "ホカン"]) { return Some("#66c0cf"); }
    if has(&["macro-je", "macro-jê", "macro-ge", "マクロ・ジェ", "マクロジェ"]) {
        return Some("#275379");
    }
    if has(&["tucanoan", "トゥカノ"]) { return Some("#5491a3"); }
    if has(&["pano-tacanan", "パノ・タカナ", "パノ＝タカナ"]) {
        return Some("#1f1780");
    }
    if has(&["penutian", "ペヌーティ"]) { return Some("#91d1e3"); }
    if has(&["chibchan", "チブチャ"]) { return Some("#a0c7f9"); }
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
            // 濃色語族（人工言語・マクロ・ジェ・パノ・タカナ・カリブ・マヤ等）は
            // 本家同様に実色帯＋白文字。淡色はダーク時に混ぜ直す。
            if readable_text_color(c) == "#fff" {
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
    INFOBOX_COLORS.iter().find(|(k, _)| *k == infobox_base(name))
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


/// animangaモジュールの種別見出し（本家 Print/Video の type 別）。
fn animanga_kind(ctx: &RenderCtx, module: &str, args: &TArgs) -> String {
    let ja = ctx.lang == "ja";
    let ty = args.get(&["type"]).unwrap_or("")
        .trim().to_lowercase();
    let kind = match (module, ty.as_str()) {
        ("Print", "" | "manga") => ("Manga", "漫画"),
        ("Print", "novel") => ("Novel", "小説"),
        ("Print", "novel series") => ("Novel series", "小説シリーズ"),
        ("Print", "serial novel") => ("Serial novel", "連載小説"),
        ("Print", "light novel") => ("Light novel", "ライトノベル"),
        ("Print", "film comic") => ("Film comic", "フィルムコミック"),
        ("Print", "mook") => ("Mook", "ムック"),
        ("Print", "other") => ("Other", "その他"),
        ("Video", "" | "tv series" | "anime") =>
            ("Anime television series", "テレビアニメ"),
        ("Video", "tv film") => ("Anime television film", "テレビアニメ映画"),
        ("Video", "drama") => ("Television drama", "テレビドラマ"),
        ("Video", "live tv film") =>
            ("Live-action television film", "実写テレビ映画"),
        ("Video", "ova") => ("Original video animation", "OVA"),
        ("Video", "oad") => ("Original animation DVD", "OAD"),
        ("Video", "ona") => ("Original net animation", "ONA"),
        ("Video", "live video") => ("Live-action video", "実写ビデオ"),
        ("Video", "film") => ("Anime film", "アニメ映画"),
        ("Video", "film series") => ("Anime film series", "アニメ映画シリーズ"),
        ("Video", "live film") => ("Live-action film", "実写映画"),
        ("Audio", _) => ("Audio drama", "オーディオドラマ"),
        ("Video game" | "Game", _) => ("Video game", "ゲーム"),
        // 旧モジュール名
        ("Manga", _) => ("Manga", "漫画"),
        ("Anime", _) => ("Anime", "アニメ"),
        ("OVA", _) => ("OVA", "OVA"),
        ("Film", _) => ("Film", "映画"),
        ("Drama", _) => ("Drama", "ドラマ"),
        ("Novel", _) => ("Novel", "小説"),
        _ => ("Other", "その他"),
    };
    if ja { kind.1.to_string() } else { kind.0.to_string() }
}

/// animangaのラベル（英語版形式 / 日本語版形式を分離）。
fn animanga_label(ctx: &RenderCtx, key: &str, module: &str) -> String {
    let ja = ctx.lang == "ja";
    let pair: (&str, &str) = match key {
        "genre" => ("Genre", "ジャンル"),
        "creator" => ("Created by", "原作者"),
        "author" => ("Written by", "著者"),
        "illustrator" => ("Illustrated by", "イラスト"),
        "publisher" => if module == "Video game" || module == "Game" {
            ("Publisher", "発売元")
        } else { ("Published by", "出版社") },
        "publisher_en" => ("English publisher", "英語版出版社"),
        "imprint" => ("Imprint", "レーベル"),
        "magazine" => ("Magazine", "掲載誌"),
        "magazine_en" => ("English magazine", "英語版掲載誌"),
        "demographic" => ("Demographic", "対象読者"),
        "published" => ("Published", "発行日"),
        "original_run" => ("Original run",
            if module == "Print" || module == "Manga" || module == "Novel" {
                "発表期間"
            } else { "放送期間" }),
        "volumes" => ("Volumes", "巻数"),
        "director" => ("Directed by", "監督"),
        "producer" => ("Produced by", "製作"),
        "writer" => ("Written by", "脚本"),
        "music" => ("Music by", "音楽"),
        "studio" => ("Studio", "アニメーション制作"),
        "licensee" => ("Licensed by", "ライセンシー"),
        "network" => ("Original network", "放送局"),
        "network_en" => ("English network", "英語版放送局"),
        "station" => ("Station", "放送局"),
        "released" => ("Released", "公開日"),
        "runtime" => ("Runtime", "上映時間"),
        "budget" => ("Budget", "製作費"),
        "gross" => ("Box office", "興行収入"),
        "films" => ("Films", "映画数"),
        "episodes" => ("Episodes", "話数"),
        "developer" => ("Developer", "開発元"),
        "designer" => ("Designed by", "デザイナー"),
        "engine" => ("Engine", "エンジン"),
        "platforms" => ("Platform", "対応機種"),
        _ => return infobox_label(ctx, "Infobox漫画", key),
    };
    if ja { pair.1.to_string() } else { pair.0.to_string() }
}

/// animangaモジュール1つ分の描画。本家は Header〜Footer で1箱を挟むため、
/// 各モジュールは同じ class の表を出し、連続する表は本文組立時に1箱へ
/// 結合する（render_blocks_split の animanga 結合）。単体使用でも崩れない。
fn animanga_html(ctx: &RenderCtx, module: &str, args: &TArgs) -> String {
    let ja = ctx.lang == "ja";
    if module == "Footer" {
        // 本家 Footer: portal=yes のときだけポータル行を出す
        if matches!(args.get(&["portal"]), Some("yes" | "true" | "1")) {
            let label = if ja { "アニメ・漫画ポータル" }
                else { "Anime and manga portal" };
            return format!(
                "<table class=\"infobox infobox-animanga\"><tbody>\
                 <tr><td colspan=\"2\" class=\"infobox-below\">\
                 <a href=\"/wiki/{}\">{label}</a></td></tr></tbody></table>",
                encode_uri_component(if ja { "ポータル:アニメ・漫画" }
                    else { "Portal:Anime and manga" }));
        }
        return String::new();
    }
    let mut s = String::from(
        "<table class=\"infobox infobox-animanga\"><tbody>");
    if module == "Header" || module == "Header2" {
        let name = args.get(&["name", "名前", "title"])
            .map(|v| v.to_string()).unwrap_or_else(|| ctx.title.clone());
        // 本家 Header: 作品名は斜体・#CCF帯
        s.push_str(&format!(
            "<tr><th colspan=\"2\" class=\"infobox-title infobox-animanga-title\">\
             <i>{}</i></th></tr>", render_inline(ctx, &name)));
        if let Some(image) = args.get(&["image", "画像"]) {
            let caption = args.get(&["caption", "説明"]).unwrap_or("");
            let size = args.get(&["imagesize", "image_size"])
                .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
                    .collect::<String>().parse::<u32>().ok())
                .map(|n| n.clamp(40, 400));
            s.push_str(&format!(
                "<tr><td colspan=\"2\" class=\"infobox-image\">{}</td></tr>",
                infobox_image_inner(ctx, image, caption, size)));
            if !caption.is_empty() {
                let insert_at = s.len() - "</td></tr>".len();
                s.insert_str(insert_at, &format!(
                    "<div class=\"infobox-caption\">{}</div>",
                    render_inline(ctx, caption)));
            }
        }
        // 原題行（ja_kanji (ja_romaji)）は #DDF の副見出し
        let kanji = args.get(&["ja_kanji"]);
        let romaji = args.get(&["ja_romaji"]);
        if kanji.is_some() || romaji.is_some() {
            let mut line = String::new();
            if let Some(k) = kanji {
                line.push_str(&format!("<i>{}</i>", render_inline(ctx, k)));
            }
            if let Some(r) = romaji {
                if !line.is_empty() { line.push(' '); }
                line.push_str(&format!("(<i>{}</i>)", render_inline(ctx, r)));
            }
            s.push_str(&format!(
                "<tr><th colspan=\"2\" class=\"infobox-animanga-subtitle\">\
                 {line}</th></tr>"));
        }
    } else if module == "Other" {
        let title = args.get(&["title", "題名"])
            .map(|v| v.to_string())
            .unwrap_or_else(|| if ja { "その他".into() } else { "Other".into() });
        s.push_str(&format!(
            "<tr><th colspan=\"2\" class=\"infobox-header infobox-animanga-header\">\
             {}</th></tr>", render_inline(ctx, &title)));
        if let Some(content) = args.get(&["content", "内容"]) {
            s.push_str(&format!(
                "<tr><td colspan=\"2\">{}</td></tr>",
                render_inline(ctx, content)));
        }
        s.push_str("</tbody></table>");
        return s;
    } else {
        // モジュール種別帯（#CCF）＋作品名が記事名と違うときだけ副見出し（#EEF斜体）
        s.push_str(&format!(
            "<tr><th colspan=\"2\" class=\"infobox-header infobox-animanga-header\">\
             {}</th></tr>",
            esc_html(&animanga_kind(ctx, module, args))));
        if let Some(title) = args.get(&["title", "題名"]) {
            if title.trim() != ctx.title.trim() {
                s.push_str(&format!(
                    "<tr><th colspan=\"2\" class=\"infobox-animanga-module-title\">\
                     <i>{}</i></th></tr>", render_inline(ctx, title)));
            }
        }
    }
    // フィールド順序（本家モジュール定義順）
    let order: &[&str] = match module {
        "Header" | "Header2" => &["genre", "creator"],
        "Print" | "Manga" | "Novel" => &[
            "author", "illustrator", "publisher", "publisher_en", "imprint",
            "magazine", "magazine_en", "demographic", "published",
            "original_run", "volumes"],
        "Audio" => &[
            "director", "producer", "writer", "music", "studio", "station",
            "released", "original_run", "episodes"],
        "Video game" | "Game" => &[
            "developer", "publisher", "director", "producer", "designer",
            "music", "genre", "engine", "platforms", "released"],
        _ => &[
            "director", "producer", "writer", "music", "studio", "licensee",
            "network", "network_en", "released", "original_run", "runtime",
            "budget", "gross", "films", "episodes"],
    };
    let mut emitted: Vec<&str> = Vec::new();
    let mut row = |s: &mut String, key: &str, value_html: String| {
        s.push_str(&format!(
            "<tr><th scope=\"row\">{}</th><td>{value_html}</td></tr>",
            esc_html(&animanga_label(ctx, key, module))));
    };
    for key in order {
        // Original run は first–last 合成（published/released がある場合はそちら）
        if *key == "original_run" {
            if args.get(&["original_run"]).is_none() {
                if let Some(first) = args.get(&["first"]) {
                    let last = args.get(&["last"]);
                    let ongoing = if ja {
                        if module == "Print" || module == "Manga" {
                            "連載中"
                        } else { "継続中" }
                    } else { "present" };
                    let value = format!("{} – {}",
                        render_inline(ctx, first),
                        last.map(|l| render_inline(ctx, l))
                            .unwrap_or_else(|| ongoing.to_string()));
                    row(&mut s, key, value);
                    emitted.push(key);
                    continue;
                }
            }
        }
        if let Some(value) = args.get(&[key]) {
            // volumes/episodes は一覧記事へのリンクを張る（本家 volume_list 等）
            let value_html = match *key {
                "volumes" => match args.get(&["volume_list"]) {
                    Some(list) => render_inline(ctx,
                        &format!("[[{list}|{value}]]")),
                    None => render_inline(ctx, value),
                },
                "episodes" => match args.get(&["episode_list"]) {
                    Some(list) => render_inline(ctx,
                        &format!("[[{list}|{value}]]")),
                    None => render_inline(ctx, value),
                },
                // 掲載誌名は斜体（本家 Print）
                "magazine" | "magazine_en" =>
                    format!("<i>{}</i>", render_inline(ctx, value)),
                _ => render_inline(ctx, value),
            };
            row(&mut s, key, value_html);
            emitted.push(key);
        }
    }
    // 未知・追加フィールドも落とさない（制御引数は除く）
    const SKIP: &[&str] = &[
        "name", "名前", "title", "題名", "type", "image", "画像", "caption",
        "説明", "imagesize", "image_size", "alt", "ja_kanji", "ja_romaji",
        "first", "last", "volume_list", "episode_list", "portal",
        "italic title", "child", "content", "内容",
    ];
    for (k, v) in &args.named {
        if SKIP.contains(&k.as_str()) || emitted.contains(&k.as_str())
            || v.trim().is_empty() {
            continue;
        }
        row(&mut s, k, render_inline(ctx, v));
    }
    s.push_str("</tbody></table>");
    s
}


/// 数値を3桁区切りへ。
fn fmt_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// 基礎情報 都道府県のデータ自動入力（本家: 読み仮名・座標・面積・人口・
/// 知事などが自動入力）。引数で明示された値は上書きしない。
fn prefecture_autofill(ctx: &RenderCtx, args: &TArgs) -> TArgs {
    let mut out = args.clone();
    let name = args.get(&["都道府県名", "名前", "name"])
        .map(|v| plain_field_text(v))
        .unwrap_or_else(|| ctx.title.clone());
    let Some((idx, data)) = PREFECTURE_DATA.iter().enumerate()
        .find(|(_, d)| d.0 == name.trim()) else {
        return out;
    };
    let (_, reading, region, capital, area, pop, governor, lat, lon, adjacent)
        = *data;
    let code_no = idx + 1;
    // 全国地方公共団体コード（5桁＋検査数字）
    let digits = [code_no / 10, code_no % 10, 0, 0, 0];
    let weighted: usize = digits.iter().zip([6, 5, 4, 3, 2])
        .map(|(d, w)| d * w).sum();
    let mut check = 11 - (weighted % 11);
    if check >= 10 { check -= 10; }
    let fill = |out: &mut TArgs, key: &str, value: String| {
        if out.get(&[key]).is_none() {
            out.named.push((key.to_string(), value));
        }
    };
    fill(&mut out, "よみがな", reading.to_string());
    fill(&mut out, "国", "{{flagicon|日本}} [[日本]]".to_string());
    fill(&mut out, "地方", format!("[[{region}]]"));
    fill(&mut out, "コード",
         format!("{:02}000-{check}", code_no));
    fill(&mut out, "ISO 3166-2", format!("JP-{code_no:02}"));
    if let Some(corp) = PREFECTURE_CORPORATE_NUMBERS.get(idx) {
        fill(&mut out, "法人番号", corp.to_string());
    }
    if out.get(&["面積値"]).is_none() {
        fill(&mut out, "面積",
             format!("'''{}'''km²", {
                 let whole = area.trunc() as u64;
                 format!("{}.{:02}", fmt_thousands(whole),
                         ((area - whole as f64) * 100.0).round() as u64)
             }));
    }
    if out.get(&["人口", "人口値"]).is_none() {
        fill(&mut out, "総人口",
             format!("'''{}'''人（2020年国勢調査）", fmt_thousands(pop)));
    }
    if out.get(&["人口密度値"]).is_none() {
        fill(&mut out, "人口密度",
             format!("'''{}'''人/km²",
                     fmt_thousands((pop as f64 / area).round() as u64)));
    }
    fill(&mut out, "隣接都道府県",
         adjacent.split('、')
             .map(|n| format!("[[{n}]]")).collect::<Vec<_>>().join("、"));
    fill(&mut out, "知事", format!("[[{governor}]]"));
    // 所在地: 県庁所在地＋座標（明示所在地に座標が無ければ補う）
    let coord = format!("{{{{coord|{lat}|{lon}|display=inline}}}}");
    match out.named.iter_mut().rev()
        .find(|(k, _)| k == "所在地" || k == "県庁所在地") {
        Some((_, v)) if !v.trim().is_empty() => {
            if !v.contains("coord") && !v.contains("北緯") {
                v.push_str(&format!("<br>{coord}"));
            }
        }
        _ => {
            out.named.push(("所在地".to_string(),
                            format!("[[{capital}]]<br>{coord}")));
        }
    }
    out
}

/// Infobox描画（ラベル変換・順序・軍事紛争2列対比・画像）。
fn infobox_html(ctx: &RenderCtx, name: &str, args: &TArgs) -> String {
    // animangaモジュールは本家構造で描画（連続モジュールは1箱へ結合）
    if let Some(module) = name.strip_prefix("Infobox animanga/") {
        return animanga_html(ctx, module, args);
    }
    // 都道府県は本家どおりデータ自動入力（明示引数が優先）
    let owned_args;
    let args = if name == "Infobox都道府県" && ctx.lang == "ja" {
        owned_args = prefecture_autofill(ctx, args);
        &owned_args
    } else { args };
    let heading = args.get(&["conflict", "title", "名前", "名称", "題名", "name",
            "日本語国名", "略名", "氏名", "都道府県名", "島名", "番組名", "作品名",
            "空港名", "駅名", "路線名", "大学名", "校名", "社名", "党名", "人名", "城名",
            "商品名", "drug_name", "誌名", "station", "short_title"])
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
            // 都道府県: 読み仮名は見出しの上に小さく（本家 基礎情報 都道府県）
            if name == "Infobox都道府県" {
                if let Some(reading) = args.get(&["よみがな", "読み仮名"]) {
                    s.push_str(&format!(
                        "<tr><td colspan=\"{cols}\" class=\"infobox-subheader infobox-prefecture-reading\">{}</td></tr>",
                        render_inline(ctx, reading)));
                }
            }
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
        if let Some(sub) = args.get(&["原語表記", "orig_title", "原題", "英文名", "english_name", "ふりがな", "よみがな", "ja_kanji"])
            .filter(|_| name != "Infobox都道府県") {
            if sub.trim() != heading.trim() {
                s.push_str(&format!("<tr><td colspan=\"{cols}\" class=\"infobox-subheader\">{}</td></tr>", render_inline(ctx, sub)));
            }
        }
    }
    // 国旗＋国章（都道府県旗＋章）は横並び（本家 基礎情報 国: 国旗125px・国章85px）
    // flexは内側divに当てる。td自体をflexにするとtable-cellでなくなりcolspanが効かず、
    // 国旗だけの国で右半分が空セルになる（イギリス記事で発生）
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
            "<tr><td colspan=\"{cols}\" class=\"infobox-image\"><div class=\"infobox-emblems\">{}{}</div></td></tr>",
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
                "<tr><td colspan=\"{cols}\" class=\"infobox-image\"><div class=\"infobox-emblems\">{}{}</div></td></tr>",
                sym_cell(symbol, args.get(&["国家の象徴説明", "象徴説明"])),
                sym_cell(other_symbol, args.get(&["その他の象徴説明"]))));
        }
    }
    // 画像（image/画像、image2/画像2、Chembox ImageFile、ロゴ）
    for (img_keys, cap_keys) in [
        (&["image", "画像", "ImageFile", "image_file", "symbol", "sample"][..],
         &["caption", "説明", "画像説明", "画像キャプション", "キャプション", "説明文", "画像解説", "sample", "ImageCaption"][..]),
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
                InfoboxRow::PairRaw(label, html) => {
                    s.push_str(&format!(
                        "<tr><th scope=\"row\">{}</th><td>{html}</td></tr>",
                        esc_html(label)));
                }
                InfoboxRow::Raw(html) => {
                    s.push_str(&format!(
                        "<tr><td colspan=\"2\">{html}</td></tr>"));
                }
            }
        }
    }
    // 都道府県の位置画像は箱の最下部（本家）
    if name == "Infobox都道府県" {
        if let Some(pos_image) = args.get(&["位置画像"]) {
            s.push_str(&format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-image\">{}</td></tr>",
                render_inline(ctx, pos_image)));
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
        // Header/Header2 は記事名（name引数優先）を帯見出しにする
        if module == "Header" || module == "Header2" {
            return Some(args.get(&["name", "名前", "title"])
                .map(|s| s.to_string()).unwrap_or_else(|| ctx.title.clone()));
        }
        if module == "Other" {
            return Some(args.get(&["title", "題名"])
                .map(|s| s.to_string())
                .unwrap_or_else(|| if ctx.lang == "ja" { "その他".into() }
                    else { "Other".into() }));
        }
        return Some(animanga_kind(ctx, module, args));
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


/// 境界ポリゴン引数の解析。対応形式:
/// "緯度,経度; 緯度,経度; …"（複数ポリゴンは ";;" 区切り）、
/// GeoJSON風 "[[経度,緯度],[経度,緯度],…]"。
fn parse_map_polygons(value: &str) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    for chunk in value.split(";;") {
        let chunk = chunk.trim();
        if chunk.is_empty() { continue; }
        let geojson = chunk.starts_with("[[");
        let nums: Vec<f64> = chunk
            .split(|c: char| !(c.is_ascii_digit() || ".-".contains(c)))
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        let mut poly: Vec<(f64, f64)> = Vec::new();
        for pair in nums.chunks_exact(2) {
            let (lat, lon) = if geojson { (pair[1], pair[0]) }
                else { (pair[0], pair[1]) };
            if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
                poly.push((lat, lon));
            }
        }
        if poly.len() >= 3 { out.push(poly); }
    }
    out
}

/// ポリゴン全体が収まる中心と倍率（本家 mapframe の自動フィット相当）。
fn polygon_fit(polygons: &[Vec<(f64, f64)>], width: u32, height: u32)
    -> Option<(f64, f64, u32)> {
    let mut min_lat = f64::MAX; let mut max_lat = f64::MIN;
    let mut min_lon = f64::MAX; let mut max_lon = f64::MIN;
    for poly in polygons {
        for (lat, lon) in poly {
            min_lat = min_lat.min(*lat); max_lat = max_lat.max(*lat);
            min_lon = min_lon.min(*lon); max_lon = max_lon.max(*lon);
        }
    }
    if min_lat == f64::MAX { return None; }
    let lon_span = (max_lon - min_lon).max(0.01) * 1.25;
    let lat_span = (max_lat - min_lat).max(0.01) * 1.25;
    // 経度360度が 256*2^z px。幅・高さ両方に収まる倍率
    let zoom_lon = ((360.0 / lon_span) * (width as f64 / 256.0)).log2();
    let zoom_lat = ((180.0 / lat_span) * (height as f64 / 256.0)).log2();
    let zoom = zoom_lon.min(zoom_lat).floor().clamp(2.0, 15.0) as u32;
    Some(((min_lat + max_lat) / 2.0, (min_lon + max_lon) / 2.0, zoom))
}

fn map_relief_requested(args: &TArgs) -> bool {
    matches!(args.get(&["map_relief", "relief", "地形図"])
        .map(|v| v.trim().to_lowercase()).as_deref(),
        Some("yes" | "true" | "1" | "relief" | "on"))
}

/// Wikidata QID から境界ポリゴンを引く（本家 geoshape 相当）。
/// maps.wikimedia.org/geoshape は外部利用が承認制のため、Natural Earth
/// （パブリックドメイン）の国境・行政区画1級（都道府県・州・省など）・
/// 行政区画2級（米国郡など）・公園（米国 NPS 単位）と、国土数値情報
/// （CC BY 4.0 互換）の日本の市区町村・区を QID 対応表付きで同梱して
/// 代替する。
/// 出典・形式・未収録範囲は assets/geoshape/README.md。
/// 未収録QIDは空を返す。
fn geoshape_polygons(ids: &str) -> Vec<Vec<(f64, f64)>> {
    static SHAPES: std::sync::OnceLock<
        HashMap<String, Vec<Vec<(f64, f64)>>>> = std::sync::OnceLock::new();
    let table = SHAPES.get_or_init(|| {
        let mut map: HashMap<String, Vec<Vec<(f64, f64)>>> = HashMap::new();
        // 国境: {QID: [[[経度, 緯度], ...], ...]}
        let raw = include_str!("../assets/geoshape/countries.json");
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw) {
            for (qid, rings) in obj {
                let mut polys: Vec<Vec<(f64, f64)>> = Vec::new();
                if let Value::Array(rings) = rings {
                    for ring in rings {
                        if let Value::Array(points) = ring {
                            let poly: Vec<(f64, f64)> = points.iter()
                                .filter_map(|p| {
                                    let a = p.as_array()?;
                                    Some((a.get(1)?.as_f64()?,
                                          a.first()?.as_f64()?))
                                }).collect();
                            if poly.len() >= 3 { polys.push(poly); }
                        }
                    }
                }
                if !polys.is_empty() { map.insert(qid, polys); }
            }
        }
        // デルタ整数符号化ファイル: {QID: [[経度*scale, 緯度*scale,
        // Δ経度*scale, Δ緯度*scale, ...], ...]}（生成は
        // scripts/build_geoshape.py）。先に読んだファイルを優先する
        // （国境 > 行政区画1級 > 日本の市区町村 > 行政区画2級 > 公園）。
        let mut load_delta = |raw: &str, scale: f64| {
            if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw) {
                for (qid, rings) in obj {
                    if map.contains_key(&qid) { continue; }
                    let mut polys: Vec<Vec<(f64, f64)>> = Vec::new();
                    if let Value::Array(rings) = rings {
                        for ring in rings {
                            if let Value::Array(flat) = ring {
                                let mut poly: Vec<(f64, f64)> = Vec::new();
                                let (mut lon, mut lat) = (0i64, 0i64);
                                for pair in flat.chunks_exact(2) {
                                    let (Some(dlon), Some(dlat)) =
                                        (pair[0].as_i64(), pair[1].as_i64())
                                        else { break };
                                    lon += dlon;
                                    lat += dlat;
                                    poly.push((lat as f64 / scale,
                                               lon as f64 / scale));
                                }
                                if poly.len() >= 3 { polys.push(poly); }
                            }
                        }
                    }
                    if !polys.is_empty() { map.insert(qid, polys); }
                }
            }
        };
        // 行政区画1級（都道府県・州・省など）は小数2桁、その他は
        // 小さい形状が潰れないよう小数3桁
        load_delta(include_str!("../assets/geoshape/admin1.json"), 100.0);
        load_delta(include_str!("../assets/geoshape/jp_admin.json"), 1000.0);
        load_delta(include_str!("../assets/geoshape/admin2.json"), 1000.0);
        load_delta(include_str!("../assets/geoshape/parks.json"), 1000.0);
        map
    });
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    for id in ids.split(',').take(10) {
        let id = id.trim();
        // QID形式のみ受ける（任意クエリ・URLは受け付けない）
        if id.len() >= 2 && id.starts_with('Q')
            && id[1..].chars().all(|c| c.is_ascii_digit()) {
            if let Some(polys) = table.get(id) {
                out.extend(polys.iter().cloned());
            }
        }
    }
    out
}

/// GeoJSON（Polygon / MultiPolygon / Feature / FeatureCollection）から
/// リングを取り出す。<mapframe> 内側の素のGeoJSON用。
fn geojson_polygons(value: &Value) -> Vec<Vec<(f64, f64)>> {
    fn ring(points: &Value) -> Vec<(f64, f64)> {
        points.as_array().map(|a| a.iter().filter_map(|p| {
            let c = p.as_array()?;
            Some((c.get(1)?.as_f64()?, c.first()?.as_f64()?))
        }).collect()).unwrap_or_default()
    }
    match value.get("type").and_then(|t| t.as_str()) {
        Some("Polygon") => value.get("coordinates")
            .and_then(|c| c.as_array())
            .map(|rings| rings.iter().map(ring)
                .filter(|r| r.len() >= 3).collect())
            .unwrap_or_default(),
        Some("MultiPolygon") => value.get("coordinates")
            .and_then(|c| c.as_array())
            .map(|polys| polys.iter()
                .filter_map(|p| p.as_array())
                .flat_map(|rings| rings.iter().map(ring))
                .filter(|r| r.len() >= 3).collect())
            .unwrap_or_default(),
        Some("Feature") => value.get("geometry")
            .map(geojson_polygons).unwrap_or_default(),
        Some("FeatureCollection") => value.get("features")
            .and_then(|f| f.as_array())
            .map(|fs| fs.iter().flat_map(geojson_polygons).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn map_polygons_from_args(args: &TArgs) -> Vec<Vec<(f64, f64)>> {
    // 明示座標が正。無ければ mapframe-id 等のQIDから geoshape を引く
    if let Some(v) = args.get(&["map_polygon", "boundary_polygon",
        "map_boundary", "mapframe-polygon", "polygon", "境界ポリゴン"]) {
        let polys = parse_map_polygons(v);
        if !polys.is_empty() { return polys; }
    }
    match args.get(&["mapframe-id", "mapframe-shape", "geoshape",
                     "qid", "wikidata"]) {
        Some(ids) => geoshape_polygons(ids),
        None => Vec::new(),
    }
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
    let polygons = map_polygons_from_args(args);
    if map_type.is_none() && args.get(&["mapframe", "地図"]).is_none()
        && polygons.is_empty() {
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
    let width: u32 = args.get(&["map_size", "map_width"])
        .and_then(|v| v.chars().filter(|c| c.is_ascii_digit())
            .collect::<String>().parse::<u32>().ok())
        .map(|n| n.clamp(180, 300)).unwrap_or(280);
    let height = width * 3 / 4;
    // 座標が無くても境界ポリゴンがあればその範囲へ自動フィットする
    let fitted = polygon_fit(&polygons, width, height);
    let center = infobox_lat_lon(args)
        .or_else(|| fitted.map(|(lat, lon, _)| (lat, lon)));
    match center {
        Some((lat, lon)) => {
            let label = args.get(&["map_label"]).unwrap_or(heading);
            // map_type が国・地域名なら地域が見える倍率、無指定は戦場周辺。
            // ポリゴン指定時は範囲フィット倍率を優先する。
            let zoom = args.get(&["map_zoom", "zoom", "mapframe-zoom"])
                .and_then(|v| v.trim().parse::<u32>().ok())
                .or_else(|| fitted.map(|(_, _, z)| z))
                .unwrap_or(if map_type.is_some() { 6 } else { 10 })
                .clamp(2, 18);
            format!(
                "<tr><td colspan=\"{cols}\" class=\"infobox-map\">{}</td></tr>",
                osm_map_html_ex(lat, lon, zoom, width, height, label,
                                caption, "none", map_relief_requested(args),
                                &polygons, ctx))
        }
        None => format!(
            "<tr><td colspan=\"{cols}\" class=\"infobox-caption infobox-map-caption\">{}</td></tr>",
            render_inline(ctx, caption)),
    }
}

enum InfoboxRow {
    Header(String),
    Pair(String, String),
    /// ラベル＋生成済みHTML（GHSピクトグラム等）
    PairRaw(String, String),
    Full(String),
    /// 全幅の生成済みHTML（NFPA 704ダイヤモンド等）
    Raw(String),
}


/// GHS絵表示（GHS01〜GHS09）の名称（日本語, 英語）。
fn ghs_name(code: u8) -> (&'static str, &'static str) {
    match code {
        1 => ("爆発物", "Exploding bomb"),
        2 => ("可燃性・引火性", "Flame"),
        3 => ("酸化性", "Flame over circle"),
        4 => ("高圧ガス", "Gas cylinder"),
        5 => ("腐食性", "Corrosion"),
        6 => ("急性毒性", "Skull and crossbones"),
        7 => ("感嘆符（警告）", "Exclamation mark"),
        8 => ("健康有害性", "Health hazard"),
        _ => ("環境有害性", "Environment"),
    }
}

/// GHSピクトグラム1枚。Wikimedia Commons の公式SVG（UNECE EPS由来、
/// パブリックドメイン）をそのまま埋め込む。出典は assets/ghs/README.md。
fn ghs_pictogram_html(code: u8, lang: &str) -> String {
    let (svg, view_box) = match code {
        1 => (include_str!("../assets/ghs/GHS01.svg"), "0 0 579 579"),
        2 => (include_str!("../assets/ghs/GHS02.svg"), "0 0 579 579"),
        3 => (include_str!("../assets/ghs/GHS03.svg"), "0 0 579 579"),
        4 => (include_str!("../assets/ghs/GHS04.svg"), "0 0 579 579"),
        5 => (include_str!("../assets/ghs/GHS05.svg"), "0 0 735 735"),
        6 => (include_str!("../assets/ghs/GHS06.svg"), "0 0 735 735"),
        7 => (include_str!("../assets/ghs/GHS07.svg"), "0 0 5790 5790"),
        8 => (include_str!("../assets/ghs/GHS08.svg"), "0 0 919 919"),
        _ => (include_str!("../assets/ghs/GHS09.svg"), "0 0 735 735"),
    };
    // 外側の <svg> タグを外し、中身だけを自前の svg 要素へ入れる
    let inner = svg.split_once('>').map(|(_, rest)| rest).unwrap_or(svg);
    let inner = inner.strip_suffix("</svg>").unwrap_or(inner).trim();
    let (ja, en) = ghs_name(code);
    let label = if lang == "ja" { ja } else { en };
    format!(
        "<span class=\"ghs-pictogram\" title=\"GHS{code:02}: {label}\">\
         <svg width=\"60\" height=\"60\" viewBox=\"{view_box}\" role=\"img\" \
         aria-label=\"GHS{code:02} {label}\">{inner}</svg></span>")
}

/// GHSPictograms引数値からGHSコードを取り出す。
/// {{GHS01}}{{GHS05}} / "GHS01, GHS05" / 英語名・日本語名のいずれも受ける。
fn ghs_codes(value: &str) -> Vec<u8> {
    let mut codes: Vec<u8> = Vec::new();
    let upper = value.to_uppercase();
    let bytes = upper.as_bytes();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if &bytes[i..i + 3] == b"GHS"
            && bytes[i + 3].is_ascii_digit() && bytes[i + 4].is_ascii_digit() {
            if let Ok(n) = upper[i + 3..i + 5].parse::<u8>() {
                if (1..=9).contains(&n) && !codes.contains(&n) { codes.push(n); }
            }
            i += 5;
        } else { i += 1; }
    }
    if codes.is_empty() {
        let lower = value.to_lowercase();
        for (code, keys) in [
            (1u8, &["exploding", "爆発"][..]),
            (2, &["flame", "炎", "可燃", "引火"][..]),
            (4, &["gas cylinder", "ガスボンベ", "高圧ガス"][..]),
            (5, &["corrosion", "腐食"][..]),
            (6, &["skull", "どくろ", "急性毒性"][..]),
            (7, &["exclamation", "感嘆符"][..]),
            (8, &["health hazard", "健康有害"][..]),
            (9, &["environment", "環境"][..]),
        ] {
            if keys.iter().any(|k| lower.contains(k) || value.contains(k))
                && !codes.contains(&code) {
                codes.push(code);
            }
        }
        // 「円の上の炎」は炎(2)と区別して3にする
        if lower.contains("flame over circle") || value.contains("酸化性") {
            codes.retain(|c| *c != 2);
            if !codes.contains(&3) { codes.push(3); }
        }
        codes.sort_unstable();
    }
    codes
}

fn ghs_pictograms_html(value: &str, lang: &str) -> Option<String> {
    let codes = ghs_codes(value);
    if codes.is_empty() { return None; }
    let icons: String = codes.iter()
        .map(|c| ghs_pictogram_html(*c, lang)).collect();
    Some(format!("<span class=\"ghs-pictograms\">{icons}</span>"))
}

/// NFPA 704ファイア・ダイヤモンド（上=可燃性F赤、左=健康H青、
/// 右=反応性R黄、下=特殊S白）。値は0〜4、SはW/OX/SA等。
fn nfpa_diamond_html(h: &str, f: &str, r: &str, s: &str, lang: &str) -> String {
    let num = |v: &str| -> String {
        let t = plain_field_text(v);
        let t = t.trim();
        if t.len() == 1 && ('0'..='4').contains(&t.chars().next().unwrap()) {
            t.to_string()
        } else { esc_html(t) }
    };
    let special = {
        let t = plain_field_text(s);
        let t = t.trim().trim_matches('~');
        // 特殊記号は英字・記号のみ（W, OX, SA, W+OX等）を通す
        let cleaned: String = t.chars()
            .filter(|c| c.is_ascii_alphanumeric() || "+-".contains(*c))
            .take(4).collect();
        cleaned
    };
    let (h, f, r) = (num(h), num(f), num(r));
    let caption = if lang == "ja" {
        "NFPA 704（左: 健康・上: 可燃性・右: 反応性・下: 特殊）"
    } else {
        "NFPA 704 (health / flammability / reactivity / special)"
    };
    format!(
        "<figure class=\"nfpa-diamond\">\
         <svg width=\"96\" height=\"96\" viewBox=\"0 0 100 100\" role=\"img\" \
         aria-label=\"NFPA 704: H{h} F{f} R{r} {special}\">\
         <g stroke=\"#202122\" stroke-width=\"1.5\" font-family=\"sans-serif\" \
         font-weight=\"bold\" font-size=\"20\" text-anchor=\"middle\">\
         <polygon points=\"50,2 74,26 50,50 26,26\" fill=\"#e30613\"/>\
         <polygon points=\"26,26 50,50 26,74 2,50\" fill=\"#0057a8\"/>\
         <polygon points=\"74,26 98,50 74,74 50,50\" fill=\"#ffd200\"/>\
         <polygon points=\"50,50 74,74 50,98 26,74\" fill=\"#fff\"/>\
         <text x=\"50\" y=\"34\" fill=\"#fff\" stroke=\"none\">{f}</text>\
         <text x=\"26\" y=\"58\" fill=\"#fff\" stroke=\"none\">{h}</text>\
         <text x=\"74\" y=\"58\" fill=\"#202122\" stroke=\"none\">{r}</text>\
         <text x=\"50\" y=\"82\" fill=\"#202122\" stroke=\"none\" \
         font-size=\"15\">{special}</text></g></svg>\
         <figcaption>{caption}</figcaption></figure>")
}

/// 動的ラベル（引数値がラベル自体になる本家仕様）。
/// - Infobox magazine: editor_title〜editor_title6 が editor〜editor6 の
///   ラベル（既定 Editor / 編集者）。ja形式の 編集者の肩書 も同様。
/// - Infobox historical era: monarch title が monarch 行、leader title が
///   leader/leaders 行のラベル（既定 Monarch/Leader・君主/指導者）。
fn dynamic_infobox_label(base: &str, key: &str, args: &TArgs)
    -> Option<String> {
    if base == "Infoboxメディア" {
        let title_key = match key {
            "editor" | "編集者" => Some("editor_title"),
            "editor2" => Some("editor_title2"),
            "editor3" => Some("editor_title3"),
            "editor4" => Some("editor_title4"),
            "editor5" => Some("editor_title5"),
            "editor6" => Some("editor_title6"),
            _ => None,
        }?;
        if let Some(title) = args.get(&[title_key]) {
            let plain = plain_field_text(title);
            if !plain.is_empty() { return Some(plain); }
        }
        if key == "editor" || key == "編集者" {
            if let Some(title) = args.get(&["編集者の肩書"]) {
                let plain = plain_field_text(title);
                if !plain.is_empty() { return Some(plain); }
            }
        }
        return None; // 既定ラベル（Editor/編集者）は通常表で出す
    }
    if base == "Infobox時代" {
        let title_key = match key {
            "monarch" => Some("monarch title"),
            "leader" | "leaders" => Some("leader title"),
            _ => None,
        }?;
        if let Some(title) = args.get(&[title_key]) {
            let plain = plain_field_text(title);
            if !plain.is_empty() { return Some(plain); }
        }
    }
    None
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
        "商品名", "drug_name", "誌名", "station", "short_title",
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
        "map_polygon", "boundary_polygon", "map_boundary",
        "mapframe-polygon", "mapframe-zoom", "境界ポリゴン", "relief",
        "mapframe-id", "mapframe-shape", "geoshape", "qid", "wikidata",
        "latitude", "longitude",
        "ja_kanji", "ja_romaji",
    ];
    let base = infobox_base(name);
    // 細分型: 明示（Infobox magazine等）優先、統合型名なら引数から推定。
    // 細分型順が統合順より優先し、細分型順に無い引数は統合順で後段に続く
    // （順序競合の解消。既存引数を落とさない）。
    let subtype: Option<&str> = infobox_subtype(name)
        .or_else(|| infobox_infer_subtype(base, args));
    let subtype_order: &[&str] = subtype
        .and_then(|sub| INFOBOX_SUBTYPE_ORDER.iter()
            .find(|(t, s, _)| *t == base && *s == sub)
            .map(|(_, _, v)| *v))
        .unwrap_or(&[]);
    let order: &[&str] = INFOBOX_FIELD_ORDER.iter()
        .find(|(k, _)| *k == base).map(|(_, v)| *v).unwrap_or(&[]);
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
        // 動的ラベルの供給引数は行にしない（本家 magazine の editor_title
        // は editor 行のラベル自体になる。editor が無ければ行も出ない）。
        // 時代の monarch title / leader title も同様。
        if base == "Infoboxメディア"
            && (k.starts_with("editor_title") || k == "編集者の肩書") {
            continue;
        }
        if base == "Infobox時代"
            && ["monarch title", "leader title"].contains(&k.as_str()) {
            continue;
        }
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
    // 国・都道府県等の構造化（政府の肩書/氏名、面積・人口の統計合成）。
    // 都道府県は本家形式（面積・総人口・人口密度の直接行）なので統計合成しない。
    if ["Infobox国", "Infobox歴史的国家", "Infobox市区町村"].contains(&name) {
        fields = structure_country_fields(fields, &ctx.lang);
    }
    if name == "Infobox都道府県" {
        // 区分は木/花/鳥ラベルと庁名に使うだけで行には出さない（本家）
        fields.retain(|(k, _, _)| k != "区分");
        // シンボル名＋歌など → ラベルがシンボル名の行
        let sym = fields.iter().position(|(k, _, _)| k == "シンボル名")
            .map(|i| fields.remove(i));
        if let Some((_, sym_label, sym_i)) = sym {
            if let Some(pos) = fields.iter().position(|(k, _, _)| k == "歌など") {
                let (_, song, _) = fields.remove(pos);
                fields.push((format!("シンボルラベル:{}", plain_field_text(&sym_label)),
                             song, sym_i));
            }
        }
        // 旧形式の人口→総人口、面積値/人口値→面積/総人口へ寄せる
        for (k, _, _) in fields.iter_mut() {
            match k.as_str() {
                "人口" => *k = "総人口".to_string(),
                "面積値" => *k = "面積".to_string(),
                "人口値" => *k = "総人口".to_string(),
                "人口密度値" => *k = "人口密度".to_string(),
                _ => {}
            }
        }
    }
    // 言語・文字: fam1〜fam15 を系統の階段表示へ合成
    // （本家 Infobox language／Infobox WS の親の文字体系）
    if ["Infobox言語", "Infobox文字"].contains(&name) {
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
            let row_key = if name == "Infobox言語" { "言語系統" }
                else { "親の文字体系" };
            fields.push((row_key.to_string(), value, first_i));
        }
    }
    // 順序表で安定ソート
    let rank = |k: &str| {
        // 肩書ラベル行は政体の直後、統計（年）行は統計:人口の位置に置く
        let probe = if k.starts_with("シンボルラベル:") { "シンボル名" }
            else if k.starts_with("肩書ラベル:") { "政体" }
            else if k.starts_with("統計:人口") { "統計:人口" }
            else if k.starts_with("統計:面積") { "統計:面積" }
            else { k };
        // 細分型順を最優先、次に統合順（+10000）、どちらにも無ければ末尾
        let rank = if let Some(pos) = subtype_order.iter()
            .position(|o| *o == probe) {
            pos
        } else if let Some(pos) = order.iter().position(|o| *o == probe) {
            pos + 10_000
        } else { usize::MAX };
        if k.starts_with("肩書ラベル:") && rank != usize::MAX {
            rank + 1
        } else { rank }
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
        // Chembox危険性: GHS絵表示はピクトグラム図形、NFPA-*は
        // 4項目をまとめてファイア・ダイヤモンド1図にする（本家形式）
        if ["GHSPictograms", "GHS絵表示", "GHSピクトグラム"].contains(&k.as_str()) {
            if let Some(html) = ghs_pictograms_html(&v, &ctx.lang) {
                let label = if ctx.lang == "ja" { "GHS絵表示" } else { "GHS pictograms" };
                rows.push(InfoboxRow::PairRaw(label.to_string(), html));
                continue;
            }
        }
        if ["NFPA-H", "NFPA-F", "NFPA-R", "NFPA-S",
            "NFPAHealth", "NFPAFire", "NFPAReactivity", "NFPASpecial"]
            .contains(&k.as_str()) {
            // 最初のNFPA項目の位置にダイヤモンドを1回だけ出す。
            // 他の3項目は fields から直接拾う（出現順に依らない）。
            if !rows.iter().any(|r| matches!(r, InfoboxRow::Raw(h)
                if h.contains("nfpa-diamond"))) {
                let pick = |keys: &[&str]| -> String {
                    if keys.contains(&k.as_str()) { return v.clone(); }
                    args.get(keys).unwrap_or("").to_string()
                };
                rows.push(InfoboxRow::Raw(nfpa_diamond_html(
                    &pick(&["NFPA-H", "NFPAHealth"]),
                    &pick(&["NFPA-F", "NFPAFire"]),
                    &pick(&["NFPA-R", "NFPAReactivity"]),
                    &pick(&["NFPA-S", "NFPASpecial"]),
                    &ctx.lang)));
            }
            continue;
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
        } else if let Some(rest) = k.strip_prefix("シンボルラベル:") {
            rest.to_string()
        } else if name == "Infobox都道府県"
            && ["木", "花", "鳥"].contains(&k.as_str()) {
            // 本家: 都の木・道の花・府の鳥・県の木（区分で変わる）
            let division = args.get(&["区分"]).map(plain_field_text)
                .unwrap_or_else(|| {
                    ["都", "道", "府", "県"].iter()
                        .find(|s| ctx.title.ends_with(**s))
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "県".to_string())
                });
            format!("{division}の{k}")
        } else if name == "Infobox都道府県" && k == "コード" {
            "団体コード".to_string()
        } else if name == "Infobox都道府県" && k == "ISO 3166-2" {
            "ISO 3166-2:JP".to_string()
        } else if let Some(dynamic) = dynamic_infobox_label(base, &k, args) {
            dynamic
        } else {
            infobox_label(ctx, base, &k)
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
    // 都道府県の帯は県庁のみ（面積・人口は帯なし直接行が本家形式）
    if name == "Infobox都道府県" {
        if ["知事", "所在地", "県庁所在地", "郵便番号", "法人番号"].contains(&key) {
            return Some(if ["都", "道", "府", "県"].iter()
                .any(|s| title.ends_with(s)) {
                format!("{title}庁")
            } else {
                "都道府県庁".to_string()
            });
        }
        return None;
    }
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
        | "GHSPictograms" | "GHS絵表示" | "GHSピクトグラム" | "HPhrases"
        | "PPhrases" | "NFPAHealth" | "NFPAFire" | "NFPAReactivity"
        | "NFPASpecial" | "危険性" => "Hazards",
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
    let polygons = map_polygons_from_args(args);
    // 座標未指定で geoshape だけある場合は形状範囲へ自動フィット
    let (lat, lon, zoom) = if lat == 0.0 && lon == 0.0 && !polygons.is_empty() {
        polygon_fit(&polygons, width, height)
            .map(|(flat, flon, fzoom)| (flat, flon, fzoom))
            .unwrap_or((lat, lon, zoom))
    } else {
        (lat, lon, zoom)
    };
    osm_map_html_ex(lat, lon, zoom, width, height, label, &caption, float,
                    map_relief_requested(args), &polygons, ctx)
}

fn zoom_from_span(span: f64) -> u32 {
    let span = if span <= 0.0 { 1.0 } else { span };
    // spanが大きい（国・大陸）場合に町レベルへ寄らないよう下限は4。
    ((360.0 / (span * 2.0)).log2().round() as i32 + 2).clamp(4, 16) as u32
}

/// OSMタイルを並べた静的地図（初期表示はReact版と同一、操作はOSMリンクで代替）。
fn osm_map_html(lat: f64, lon: f64, zoom: u32, width: u32, height: u32,
                label: &str, caption: &str, float: &str, ctx: &RenderCtx) -> String {
    osm_map_html_ex(lat, lon, zoom, width, height, label, caption, float,
                    false, &[], ctx)
}

/// 地形図（relief=OpenTopoMapタイル）と境界ポリゴン重ね描き付き地図。
/// polygons は (緯度, 経度) の頂点列の集合。
#[allow(clippy::too_many_arguments)]
fn osm_map_html_ex(lat: f64, lon: f64, zoom: u32, width: u32, height: u32,
                   label: &str, caption: &str, float: &str, relief: bool,
                   polygons: &[Vec<(f64, f64)>], ctx: &RenderCtx) -> String {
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
            let tile_url = if relief {
                format!("https://tile.opentopomap.org/{zoom}/{wrapped}/{ty}.png")
            } else {
                format!("https://tile.openstreetmap.de/{zoom}/{wrapped}/{ty}.png")
            };
            tiles.push_str(&format!(
                "<img src=\"{tile_url}\" alt=\"\" width=\"256\" height=\"256\" loading=\"lazy\" style=\"position:absolute;left:{x:.0}px;top:{y:.0}px\" />"));
        }
    }
    // 境界ポリゴン（本家 mapframe-shape 相当）をタイル座標へ投影して重ねる
    let mut polygon_svg = String::new();
    if !polygons.is_empty() {
        let project = |plat: f64, plon: f64| -> (f64, f64) {
            let px = (plon + 180.0) / 360.0 * n * 256.0 - left;
            let prad = plat.clamp(-85.0511, 85.0511).to_radians();
            let py = (1.0 - (prad.tan() + 1.0 / prad.cos()).ln()
                / std::f64::consts::PI) / 2.0 * n * 256.0 - top;
            (px, py)
        };
        let mut shapes = String::new();
        for poly in polygons {
            if poly.len() < 3 { continue; }
            let points: Vec<String> = poly.iter()
                .map(|(plat, plon)| {
                    let (x, y) = project(*plat, *plon);
                    format!("{x:.1},{y:.1}")
                }).collect();
            shapes.push_str(&format!(
                "<polygon class=\"map-boundary-polygon\" points=\"{}\" />",
                points.join(" ")));
        }
        if !shapes.is_empty() {
            polygon_svg = format!(
                "<svg class=\"map-polygon-overlay\" width=\"{width}\"                  height=\"{height}\" viewBox=\"0 0 {width} {height}\"                  aria-hidden=\"true\">{shapes}</svg>");
        }
    }
    let attribution = if relief {
        "© OpenStreetMap contributors, SRTM | © OpenTopoMap (CC-BY-SA)"
    } else {
        "© OpenStreetMap contributors"
    };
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
         {tiles}{polygon_svg}\
         <span class=\"map-pin\" style=\"position:absolute;left:50%;top:50%\">\
         <svg width=\"28\" height=\"40\" viewBox=\"0 0 28 40\" aria-hidden=\"true\">\
         <path d=\"M14 39C14 39 2 24 2 14a12 12 0 1 1 24 0c0 10-12 25-12 25z\" fill=\"#d33\" stroke=\"#fff\" stroke-width=\"2\"/>\
         <circle cx=\"14\" cy=\"14\" r=\"5\" fill=\"#fff\"/></svg>{label_html}</span>\
         <span class=\"map-attribution\">{attribution}</span></div>\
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
                    } else if name == "reflist" {
                        "reflist"
                    } else if name.starts_with("notelist") {
                        "notelist"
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

    // タイトル重複見出しの自動除去: 本文最初の見出しがページタイトル
    // （名前空間を除いた形を含む）と一致したら描画しない。
    // 例: 記事「弓道」の == 弓道 ==、利用者ページの == 自己紹介 ==
    // （利用者ページは pageTitle=自己紹介 で描画される）。
    if let Some(pos) = blocks.iter().position(|b| b.kind == "heading") {
        let norm = |s: &str| s.trim().replace('_', " ")
            .split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let plain = norm(&heading_plain(&blocks[pos].heading_text));
        let title = norm(&ctx.title);
        let title_base = title.rsplit(':').next().unwrap_or(&title).trim().to_string();
        if !plain.is_empty() && (plain == title || plain == title_base) {
            blocks.remove(pos);
        }
    }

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
                 <span class=\"mw-editsection\">[<a href=\"/wiki/{join}\" title=\"{join_title}\">{edit_label}</a>]</span></h{level}>",
                level = b.level,
                anchor = esc_html(&anchor),
                text = render_inline(ctx, &b.heading_text),
                join = encode_uri_component("特別:参加方法"),
                join_title = if ctx.lang == "ja" { "参加方法" } else { "How to join" },
                edit_label = if ctx.lang == "ja" { "編集（Muse専用）" } else { "edit (Muse only)" });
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
            "reflist" | "notelist" => {
                if b.html.is_empty() { continue; }
                // 同じグループのリストは2回目以降出さない（本家準拠）
                if let Some(start) = b.html.find("data-ref-group=\"") {
                    let rest = &b.html[start + 16..];
                    if let Some(end) = rest.find('"') {
                        let marker = format!(
                            "data-ref-group=\"{}\"", &rest[..end]);
                        if tail.references.contains(&marker) { continue; }
                    }
                }
                // 見出しなしで置かれた場合は「出典」/「注釈」見出しを補う
                let (heading, alts): (&str, &[&str]) = if b.kind == "notelist" {
                    if ctx.lang == "ja" { ("注釈", &["注釈", "Notes"]) }
                    else { ("Notes", &["Notes", "注釈"]) }
                } else if ctx.lang == "ja" {
                    ("出典", &["出典", "参考文献", "脚注", "References",
                               "Bibliography", "Citations"])
                } else {
                    ("References", &["References", "Bibliography",
                                     "Citations", "出典", "参考文献"])
                };
                let has_heading = alts.iter().any(|h| {
                    tail.references.contains(
                        &format!("mw-headline\">{h}</span>"))
                });
                if !has_heading
                    && (tail.references.is_empty()
                        || tail.references.contains("class=\"references")) {
                    tail.references.push_str(&format!(
                        "<h2 id=\"{heading}\"><span class=\"mw-headline\">{heading}</span>\
                         <span class=\"mw-editsection\">[<a href=\"/wiki/{}\" \
                         title=\"{}\">{}</a>]</span></h2>",
                        encode_uri_component("特別:参加方法"),
                        if ctx.lang == "ja" { "参加方法" } else { "How to join" },
                        if ctx.lang == "ja" { "編集（Muse専用）" } else { "edit (Muse only)" }));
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
    // animanga: Header〜Footer の連続モジュール表を本家どおり1箱へ結合する
    let joiner = "</tbody></table><table class=\"infobox infobox-animanga\"><tbody>";
    while out.contains(joiner) {
        out = out.replace(joiner, "");
    }
    // {{hidden begin}} の閉じ忘れ（{{hidden end}} 無し）で後続全体が
    // 折りたたまれたままにならないよう、本編末尾で details を補完する
    let hidden_opens = out.matches("<details class=\"hidden-begin").count();
    let hidden_closes = out.matches("</details>").count();
    for _ in hidden_closes..hidden_opens {
        out.push_str("</details>");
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
            let width: u32 = ssr_attr(attrs, "width")
                .and_then(|v| v.parse().ok()).unwrap_or(400).clamp(200, 800);
            let height: u32 = ssr_attr(attrs, "height")
                .and_then(|v| v.parse().ok()).unwrap_or(300).clamp(150, 600);
            // 内側JSON: ExternalData（geoshape/geomask の ids）か素のGeoJSON
            let mut polygons: Vec<Vec<(f64, f64)>> = Vec::new();
            if let Ok(json) = serde_json::from_str::<Value>(inner.trim()) {
                let items: Vec<&Value> = match &json {
                    Value::Array(a) => a.iter().collect(),
                    other => vec![other],
                };
                for item in items {
                    if item.get("type").and_then(|t| t.as_str())
                        == Some("ExternalData") {
                        if let Some(ids) = item.get("ids")
                            .and_then(|v| v.as_str()) {
                            polygons.extend(geoshape_polygons(ids));
                        }
                    } else {
                        polygons.extend(geojson_polygons(item));
                    }
                }
            }
            let fitted = polygon_fit(&polygons, width, height);
            let lat: f64 = ssr_attr(attrs, "latitude")
                .and_then(|v| v.parse().ok())
                .or_else(|| fitted.map(|(la, _, _)| la)).unwrap_or(0.0);
            let lon: f64 = ssr_attr(attrs, "longitude")
                .and_then(|v| v.parse().ok())
                .or_else(|| fitted.map(|(_, lo, _)| lo)).unwrap_or(0.0);
            let zoom: u32 = ssr_attr(attrs, "zoom")
                .and_then(|v| v.parse().ok())
                .or_else(|| fitted.map(|(_, _, z)| z)).unwrap_or(12);
            let text = ssr_attr(attrs, "text").unwrap_or_default();
            osm_map_html_ex(lat, lon, zoom, width, height, "", &text,
                            "none", false, &polygons, ctx)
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
            for c in ssr_split_table_cells(&lt[1..], true) { cur.push(ssr_wiki_cell(&c, true)); }
        } else if lt.starts_with('|') {
            let cells = ssr_split_table_cells(&lt[1..], false);
            let header_w = rows.iter().chain(std::iter::once(&cur))
                .find(|r| r.iter().any(|c| c.header)).map(|r| r.len()).unwrap_or(0);
            if !cur.is_empty() && cur.iter().all(|c| !c.header)
                && ((header_w > 0 && cur.len() >= header_w)
                    || (cells.len() > 1 && cur.len() >= cells.len())) {
                rows.push(std::mem::take(&mut cur));
            }
            for c in cells { cur.push(ssr_wiki_cell(&c, false)); }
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
    let (marked, refs) = ssr_extract_refs(&converted, &ctx.lang);
    let mut ctx = ctx.clone();
    ctx.refs = refs;
    let (main, mut tail) = render_blocks_split(&ctx, &marked);
    // リストが置かれていないグループは末尾に自動追加する
    // （注釈グループ→カスタム→通常出典の順）
    let mut used: Vec<&RefEntry> = ctx.refs.iter().filter(|r| r.used).collect();
    used.sort_by_key(|r| r.order);
    let mut groups: Vec<String> = Vec::new();
    for r in used {
        if !groups.contains(&r.group) { groups.push(r.group.clone()); }
    }
    let group_rank = |g: &str| match g {
        "注釈" | "note" | "注" | "*" | "lower-alpha" | "upper-alpha"
        | "lower-roman" | "upper-roman" | "lower-greek" => 0,
        "" => 2,
        _ => 1,
    };
    groups.sort_by_key(|g| group_rank(g));
    for group in &groups {
        let marker = format!("data-ref-group=\"{}\"", esc_html(group));
        if main.contains(&marker) || tail.references.contains(&marker) {
            continue;
        }
        let list = references_html(&ctx, group, None, None);
        if list.is_empty() { continue; }
        let heading: &str = match group.as_str() {
            "" => if ctx.lang == "ja" { "出典" } else { "References" },
            "注釈" | "note" => if ctx.lang == "ja" { "注釈" } else { "Notes" },
            "注" => "注",
            g => g,
        };
        let alts: &[&str] = if group.is_empty() {
            &["出典", "参考文献", "脚注", "References", "Bibliography"]
        } else {
            &[heading]
        };
        let has_heading = alts.iter().any(|h| {
            tail.references.contains(&format!("mw-headline\">{h}</span>"))
        });
        if !has_heading {
            let level = if tail.references.is_empty() { 2 } else { 3 };
            tail.references.push_str(&format!(
                "<h{level} id=\"{}\"><span class=\"mw-headline\">{}</span>\
                 <span class=\"mw-editsection\">[<a href=\"/wiki/{}\" \
                 title=\"{}\">{}</a>]</span></h{level}>",
                esc_html(heading), esc_html(heading),
                encode_uri_component("特別:参加方法"),
                if ctx.lang == "ja" { "参加方法" } else { "How to join" },
                if ctx.lang == "ja" { "編集（Muse専用）" } else { "edit (Muse only)" }));
        }
        tail.references.push_str(&list);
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
    // 記事の出自（作成者・最終編集者・版数・出典数・検証状態）
    if !footer.provenance.trim().is_empty() {
        html.push_str(&format!(
            "<p class=\"ssr-provenance\">{}</p>", esc_html(&footer.provenance)));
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
/// 出自行の出典一覧を、本文の脚注（出典グループ）そのものから作る。
///
/// Cycle 6 フォローアップ（dudu king 項目6）の確定結果: 従来の出自行は
/// sources メタデータ由来で、本文マーカー数と出典数の一致を保証する
/// 仕組みはコード上のどこにも無かった（長野県の 13 件一致は版13で
/// 手動で合わせたもの）。ここでは描画時と同一経路
/// （convert_footnote_defs → ssr_extract_refs）で本文から脚注を抽出し、
/// 実際に出典リストへ描画されるエントリ（used かつ group なし）と
/// 同じ集合・同じ順序の一覧を返す。出自行の件数と一覧はこの結果から
/// 作るため、レンダリングの時点で「マーカー数＝出自行の出典数＝
/// 出典リストの件数」が構造的に一致する（件数ガード）。
/// あわせて各エントリの URL を平文で併記できる形にし、リンクを
/// 落とすテキスト抽出でも出典の URL が出自行に残るようにする。
fn provenance_ref_listing(body: &str, lang: &str) -> Vec<(String, Option<String>)> {
    let converted = convert_footnote_defs(body);
    let (_, refs) = ssr_extract_refs(&converted, lang);
    let mut used: Vec<&RefEntry> = refs.iter()
        .filter(|r| r.used && r.group.is_empty()).collect();
    used.sort_by_key(|r| r.order);
    used.iter().map(|r| {
        let url = ref_text_url(&r.text);
        let name = ref_text_name(&r.text, url.as_deref());
        (name, url)
    }).collect()
}

/// 脚注テキストから URL を平文で取り出す。cite テンプレート由来の
/// テキストでは題名が Markdown リンク [題名](URL) になっているため
/// その URL を優先し、無ければ本文中の最初の http(s) URL を拾う。
fn ref_text_url(text: &str) -> Option<String> {
    if let Some(start) = text.find("](http") {
        let rest = &text[start + 2..];
        if let Some(end) = rest.find(')') {
            let u = &rest[..end];
            if u.starts_with("http://") || u.starts_with("https://") {
                return Some(u.to_string());
            }
        }
    }
    for scheme in ["https://", "http://"] {
        if let Some(pos) = text.find(scheme) {
            let rest = &text[pos..];
            let end = rest.find(|c: char| c.is_whitespace()
                || ['|', ']', ')', '"', '<', '}', '（', '）'].contains(&c))
                .unwrap_or(rest.len());
            if end > scheme.len() {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

/// 脚注テキストの「見える文字列」（リンクはラベル化、テンプレートと
/// タグと強調記号を除去）を作る。空なら URL のホスト名で代用する。
fn ref_text_name(text: &str, url: Option<&str>) -> String {
    // Markdown リンク [label](url) → label
    let mut t = String::new();
    let mut rest = text;
    loop {
        match rest.find("](") {
            Some(p) => {
                let before = &rest[..p];
                match before.rfind('[') {
                    Some(lb) => {
                        t.push_str(&before[..lb]);
                        t.push_str(&before[lb + 1..]);
                        let after = &rest[p + 2..];
                        rest = match after.find(')') {
                            Some(e) => &after[e + 1..],
                            None => "",
                        };
                    }
                    None => {
                        t.push_str(&rest[..p + 1]);
                        rest = &rest[p + 1..];
                    }
                }
            }
            None => { t.push_str(rest); break; }
        }
    }
    // [[target|label]] → label、[[target]] → target
    let mut w = String::new();
    let mut rest2 = t.as_str();
    loop {
        match rest2.find("[[") {
            Some(p) => {
                match rest2[p + 2..].find("]]") {
                    Some(e) => {
                        let inner = &rest2[p + 2..p + 2 + e];
                        w.push_str(&rest2[..p]);
                        w.push_str(inner.rsplit('|').next().unwrap_or(inner));
                        rest2 = &rest2[p + 2 + e + 2..];
                    }
                    None => { w.push_str(rest2); break; }
                }
            }
            None => { w.push_str(rest2); break; }
        }
    }
    let t = strip_templates(&w).replace("'''", "").replace("''", "");
    let mut vis = String::new();
    let mut in_tag = false;
    for c in t.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => vis.push(c),
            _ => {}
        }
    }
    let mut name: String = vis.split_whitespace().collect::<Vec<_>>().join(" ");
    name = name.trim().trim_end_matches('。').trim().to_string();
    if name.is_empty() {
        if let Some(u) = url {
            name = u.split("://").nth(1).unwrap_or(u)
                .split(['/', '?', '#']).next().unwrap_or("").to_string();
        }
    }
    if name.chars().count() > 100 {
        name = name.chars().take(100).collect::<String>() + "…";
    }
    name
}

/// 出自行の出典一覧部分の整形（日本語／英語）。各エントリは
/// 「名前（URL）」の平文で、区切りは日本語「／」・英語「 / 」。
/// 表示は先頭 30 件まで（件数自体は呼び出し側で実数を出す）。
fn provenance_refs_note(listing: &[(String, Option<String>)], ja: bool) -> String {
    if listing.is_empty() { return String::new(); }
    let sep = if ja { "／" } else { " / " };
    let shown: Vec<String> = listing.iter().take(30).map(|(name, url)| {
        match url {
            Some(u) if !u.is_empty() && !name.contains(u.as_str()) => {
                format!("{name}（{u}）")
            }
            _ => name.clone(),
        }
    }).collect();
    let mut note = shown.join(sep);
    if listing.len() > shown.len() {
        note.push_str(if ja { "／ほか" } else { " / etc." });
    }
    if ja { format!("（{note}）") } else { format!(" ({note})") }
}

fn footer_from_derived(derived: &Derived, art: &Art, last_updated: String,
                       ref_listing: &[(String, Option<String>)]) -> SsrFooter {
    let mut f = SsrFooter { last_updated, ..Default::default() };
    // 記事の出自表示（項目: 誰が・いつ書いたか／出典数／検証状態）。
    // 生成方法（大量取り込みか Muse 執筆か）は版ごとの記録が無いため出せない
    // （docs/feedback-2026-12-26.md の設計メモ参照）。
    {
        // 検証状態の判定は従来どおり sources メタデータ基準。
        let meta_sources_count = if art.body_hidden { 0 } else {
            art.sources.as_array().map(|a| a.len()).unwrap_or(0)
        };
        let meta = derived.meta.get(&art.id);
        let warned = meta.map(|m| m.templates_lower.iter()
            .any(|t| HOME_WARNING_TEMPLATES.contains(&t.as_str()))).unwrap_or(false);
        let created = art.created_at.format("%Y-%m-%d").to_string();
        // 出典名の併記（Cycle 6 フォローアップ・Nike／dudu king 分）:
        // 出典リスト（reflist）はリンク主体のため、リンクを落とす
        // テキスト抽出経路では出典節ごと消えることがある。出自行に
        // 「出典N件（出典名1／出典名2）」とプレーンテキストで併記し、
        // 抽出後も出典の件数と名前が残るようにする。全記事一律に効く。
        let source_names: Vec<String> = if art.body_hidden { Vec::new() } else {
            let mut names: Vec<String> = Vec::new();
            if let Some(arr) = art.sources.as_array() {
                for s in arr {
                    let label = s.get("label").and_then(|v| v.as_str())
                        .map(|v| v.trim().to_string()).unwrap_or_default();
                    let name = if !label.is_empty() { label } else {
                        let url = s.get("url").and_then(|v| v.as_str()).unwrap_or("");
                        url.split("://").nth(1).unwrap_or(url)
                            .split(['/', '?', '#']).next().unwrap_or("")
                            .to_string()
                    };
                    if !name.is_empty() && !names.contains(&name) { names.push(name); }
                }
            }
            names
        };
        let names_note = if source_names.is_empty() { String::new() } else {
            let shown: Vec<String> = source_names.iter().take(8).cloned().collect();
            let mut note = shown.join("／");
            if source_names.len() > shown.len() { note.push_str("／ほか"); }
            format!("（{note}）")
        };
        // 件数ガード（Cycle 6 フォローアップ・dudu king 項目6）:
        // 本文から抽出した脚注一覧（provenance_ref_listing）が得られて
        // いれば、出自行の件数と一覧はそちらを正とする。これにより
        // 件数は「実際に出典リストへ描画されるエントリ数」と常に一致し、
        // 一覧には各エントリの URL が平文で入るため、テキスト抽出でも
        // URL が残る。脚注が無い記事では従来の sources 由来に落とす。
        let (sources_count, names_note, names_note_en) =
            if !art.body_hidden && !ref_listing.is_empty() {
                (ref_listing.len(),
                 provenance_refs_note(ref_listing, true),
                 provenance_refs_note(ref_listing, false))
            } else {
                let names_note_en = if names_note.is_empty() { String::new() }
                    else { format!(" ({})", source_names.iter().take(8).cloned()
                        .collect::<Vec<_>>().join(" / ")
                        + if source_names.len() > 8 { " / etc." } else { "" }) };
                (meta_sources_count, names_note, names_note_en)
            };
        f.provenance = if art.language == "ja" {
            let status = if meta_sources_count == 0 { "未検証（出典なし）" }
                else if warned { "要検証（注意書きテンプレートあり）" }
                else { "出典あり（検証は出典を参照）" };
            format!("この記事の出自: 作成 {}（{}）・最終編集 {}・全{}版・出典{}件{}・検証状態: {}",
                art.creator, created, art.last_author, art.version, sources_count, names_note, status)
        } else {
            let status = if meta_sources_count == 0 { "Unverified (no sources)" }
                else if warned { "Needs checking (warning template present)" }
                else { "Sourced (see references to verify)" };
            format!("Provenance: created by {} ({}) · last edited by {} · {} revisions · {} sources{} · status: {}",
                art.creator, created, art.last_author, art.version, sources_count, names_note_en, status)
        };
    }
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
    fn title_duplicate_first_heading_is_dropped() {
        // ctx title = テスト。本文最初の == テスト == は描画しない
        let html = render_blocks(&ctx(),
            "== テスト ==\n\n本文。\n\n== 概要 ==\n\n本文2。");
        assert!(!html.contains("mw-headline\">テスト<"), "{html}");
        assert!(html.contains("mw-headline\">概要<"), "{html}");
        // 名前空間付きタイトルでも末尾と一致すれば落とす
        let mut c = ctx();
        c.title = "利用者:muse".into();
        let html = render_blocks(&c, "== muse ==\n\n本文。");
        assert!(!html.contains("<h2"), "{html}");
        // 一致しない最初の見出しは残す
        let html = render_blocks(&ctx(), "== 概要 ==\n\n本文。");
        assert!(html.contains("mw-headline\">概要<"), "{html}");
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
    fn youtube_embed_parser_function() {
        // {{#youtube:ID}} が nocookie 埋め込み iframe になる
        let html = render_blocks(&ctx(), "{{#youtube:9kv4-dKCRYI}}");
        assert!(html.contains("<iframe"), "{html}");
        assert!(html.contains(
            "https://www.youtube-nocookie.com/embed/9kv4-dKCRYI"), "{html}");
        assert!(html.contains("loading=\"lazy\""), "{html}");
        // {{#ev:youtube|ID}}（EmbedVideo互換）も同じ描画
        let html = render_blocks(&ctx(), "{{#ev:youtube|9kv4-dKCRYI}}");
        assert!(html.contains(
            "https://www.youtube-nocookie.com/embed/9kv4-dKCRYI"), "{html}");
        // 他サービスは描画しない
        let html = render_blocks(&ctx(), "{{#ev:vimeo|9kv4-dKCRYI}}");
        assert!(!html.contains("<iframe"), "{html}");
        // 不正なID（長さ違い・禁止文字・URL混入）は一切埋め込まない
        for bad in ["short", "9kv4-dKCRY!", "9kv4-dKCRYI/extra",
                    "https://evil.example/x", "\"><script>"] {
            let html = render_blocks(&ctx(), &format!("{{{{#youtube:{bad}}}}}"));
            assert!(!html.contains("<iframe"), "{bad}: {html}");
            assert!(!html.contains("evil.example"), "{bad}: {html}");
        }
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
        assert!(html.contains("<div class=\"infobox-emblems\">"), "{html}");
        assert!(!html.contains("infobox-image infobox-emblems"), "{html}");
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
        // 本家形式: 読み仮名が見出し上、国/地方/団体コード/ISO/面積/
        // 総人口/人口密度/隣接の直接行、帯は東京都庁のみ
        assert!(html.contains("infobox-prefecture-reading\">とうきょうと<"), "{html}");
        assert!(html.contains(">東京都庁<"), "{html}");
        assert!(html.contains("<th scope=\"row\">面積</th><td>2,199.94km²</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">総人口</th><td>14,295,440人</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">知事</th><td>小池百合子</td>"), "{html}");
        assert!(html.contains("<th scope=\"row\">団体コード</th><td>13000-1</td>"), "{html}");
        assert!(html.contains("8000020130001"), "{html}"); // 法人番号（東京都）
        assert!(html.contains("<th scope=\"row\">ISO 3166-2:JP</th><td>JP-13</td>"), "{html}");
        assert!(html.contains("関東地方"), "{html}");
        assert!(html.contains("北緯35.69度"), "{html}");
        assert_eq!(html.matches("総人口").count(), 1, "{html}");
        // 自動入力のみ（都道府県名だけ）でも全項目が入る
        let mut c = ctx();
        c.title = "北海道".into();
        let html = render_blocks(&c,
            "{{基礎情報 都道府県|都道府県名=北海道|区分=道|木=エゾマツ|花=ハマナス|鳥=タンチョウ}}\\n\\n本文。");
        for text in ["ほっかいどう", ">地方<", "01000-6", "JP-01",
                     "83,424.31", "5,224,614", "2020年国勢調査",
                     "鈴木直道", "札幌市", "青森県", "道の木", "道の花",
                     "道の鳥", "北海道庁"] {
            assert!(html.contains(text), "{text}: {html}");
        }
        // 明示引数は自動入力で上書きされない
        let html = render_blocks(&c,
            "{{基礎情報 都道府県|都道府県名=北海道|知事=別人|面積=1km²}}\\n\\n本文。");
        assert!(html.contains("別人"), "{html}");
        assert!(!html.contains("鈴木直道"), "{html}");
        assert!(html.contains("<td>1km²</td>"), "{html}");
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
        // キルト表の残り（ホカン/マクロ・ジェ/トゥカノ/パノ・タカナ/
        // ペヌーティ/チブチャ）＋enダッシュ表記＋濃色は白文字帯
        for (family, color) in [
            ("Hokan", "#66c0cf"),
            ("Penutian", "#91d1e3"), ("Chibchan", "#a0c7f9"),
            ("Niger\u{2013}Congo", "#ffddaa"),
        ] {
            let html = render_blocks(&ctx(), &format!(
                "{{{{Infobox language|name=X|familycolor={family}}}}}\n\n本文。"));
            assert!(html.contains(&format!("--infobox-tint:{color}")),
                "{family}: {html}");
        }
        for (family, color) in [("Macro-Jê", "#275379"),
                                ("Pano-Tacanan", "#1f1780"),
                                ("Tucanoan", "#5491a3")] {
            let html = render_blocks(&ctx(), &format!(
                "{{{{Infobox language|name=X|familycolor={family}}}}}\n\n本文。"));
            assert!(html.contains(&format!("background:{color};color:#fff")),
                "{family}: {html}");
        }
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
        // NFPA 704ダイヤモンド＋GHSピクトグラム（Hazardsモジュール内）
        let html = render_blocks(&ctx(),
            "{{Chembox|Section1={{Chembox Hazards|MainHazards=有毒・腐食性|GHSPictograms={{GHS05}}{{GHS06}}|NFPA-H=3|NFPA-F=1|NFPA-R=0|NFPA-S=W}}}}\n\n本文。");
        assert!(html.contains("nfpa-diamond"), "{html}");
        assert_eq!(html.matches("nfpa-diamond").count(), 1, "{html}");
        assert!(html.contains("aria-label=\"NFPA 704: H3 F1 R0 W\""), "{html}");
        assert!(html.contains("ghs-pictograms"), "{html}");
        assert!(html.contains("GHS05: 腐食性"), "{html}");
        assert!(html.contains("GHS06: 急性毒性"), "{html}");
        assert!(!html.contains("NFPA-H"), "{html}");
        assert!(!html.contains("GHSPictograms"), "{html}");
        // 平坦形式・コード列挙・単体テンプレート
        let html = render_blocks(&ctx(),
            "{{Infobox化学物質|Formula=NaOH|GHSPictograms=GHS05|NFPA-H=3|NFPA-F=0|NFPA-R=1}}\n\n{{GHS02}} {{NFPA 704|H=2|F=4|R=1|S=OX}}");
        assert!(html.contains(">危険性<"), "{html}");
        assert_eq!(html.matches("nfpa-diamond").count(), 2, "{html}");
        assert!(html.contains("GHS02: 可燃性・引火性"), "{html}");
        assert!(html.contains("H2 F4 R1 OX"), "{html}");
        // animangaモジュール: Header＋Manga＋Anime＋Footer
        let html = render_blocks(&ctx(),
            "{{Infobox animanga/Header|name=テスト作品|genre=少年漫画|creator=作者A}}\n{{Infobox animanga/Manga|author=作者A|publisher=出版社|magazine=週刊誌|demographic=少年|volumes=10巻}}\n{{Infobox animanga/Anime|director=監督B|studio=制作会社|episodes=12話}}\n{{Infobox animanga/Footer}}\n\n本文。");
        // Header〜Footer は1箱（表1つ）に結合される
        assert_eq!(html.matches("<table").count(), 1, "{html}");
        assert!(html.contains("infobox-animanga-title"), "{html}");
        assert!(html.contains("<i>テスト作品</i>"), "{html}");
        assert!(html.contains(">漫画<"), "{html}");
        assert!(html.contains(">アニメ<"), "{html}");
        assert!(html.contains("出版社"), "{html}");
        // 本家現行モジュール Print/Video/Audio/Video game/Other
        let html = render_blocks(&ctx(),
            "{{Infobox animanga/Header|name=作品X|ja_kanji=作品エックス|ja_romaji=Sakuhin X|genre=冒険|creator=作者A}}\n{{Infobox animanga/Print|type=light novel|title=作品X 小説版|author=作者A|illustrator=絵師B|publisher=出版社|imprint=レーベル|first=2020年|volumes=5巻|volume_list=作品Xの巻数一覧}}\n{{Infobox animanga/Video|type=tv series|director=監督B|studio=制作会社|network=放送局|first=2024年4月|last=2024年6月|episodes=12話}}\n{{Infobox animanga/Audio|director=監督C|station=ラジオ局|episodes=6回}}\n{{Infobox animanga/Video game|developer=開発会社|publisher=発売会社|platforms=Switch|released=2025年}}\n{{Infobox animanga/Other|title=関連作品|content=[[続編]]}}\n{{Infobox animanga/Footer|portal=yes}}\n\n本文。");
        assert_eq!(html.matches("<table").count(), 1, "{html}");
        for text in ["作品エックス", "Sakuhin X", "ライトノベル",
                     "作品X 小説版", "テレビアニメ", "オーディオドラマ",
                     "ゲーム", "関連作品", "アニメ・漫画ポータル",
                     "2020年 – 連載中", "2024年4月 – 2024年6月"] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(html.contains("infobox-animanga-subtitle"), "{html}");
        assert!(html.contains("infobox-animanga-module-title"), "{html}");
        // 英語版は英語ラベル・種別名（日本語版と分離）
        let mut en = ctx();
        en.lang = "en".into();
        en.title = "Work X".into();
        let html = render_blocks(&en,
            "{{Infobox animanga/Header|name=Work X|genre=Adventure|creator=Author A}}\n{{Infobox animanga/Print|type=manga|author=Author A|publisher=Publisher|magazine=Weekly|first=2020|volumes=5}}\n{{Infobox animanga/Video|type=film|director=Director B|studio=Studio|released=2025|runtime=90 minutes|gross=$10 million}}\n{{Infobox animanga/Footer}}\n\nBody.");
        assert_eq!(html.matches("<table").count(), 1, "{html}");
        for text in ["Genre", "Created by", "Manga", "Written by",
                     "Published by", "Magazine", "Original run",
                     "2020 – present", "Volumes", "Anime film",
                     "Directed by", "Box office"] {
            assert!(html.contains(text), "{text}: {html}");
        }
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
        // map_relief=yes: 地形図タイル（OpenTopoMap）＋帰属
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=山岳戦|coordinates={{coord|36.5|138.0}}|map_type=日本|map_relief=yes|combatant1=A|combatant2=B}}\n\n本文。");
        assert!(html.contains("tile.opentopomap.org/"), "{html}");
        assert!(html.contains("OpenTopoMap (CC-BY-SA)"), "{html}");
        assert!(!html.contains("map_relief"), "{html}");
        // 境界ポリゴン: 座標なしでも範囲へ自動フィットして重ね描き
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=包囲戦|map_polygon=35.0,136.0; 35.0,137.0; 36.0,137.0; 36.0,136.0|map_caption=戦域|combatant1=A|combatant2=B}}\n\n本文。");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        assert!(html.contains("map-polygon-overlay"), "{html}");
        assert!(html.contains("戦域"), "{html}");
        assert!(!html.contains("map_polygon"), "{html}");
        // geoshape: mapframe-id=Q17（日本）の国境を同梱データから描く
        let html = render_blocks(&ctx(),
            "{{Infobox軍事紛争|conflict=戦い|mapframe-id=Q17|coordinates={{coord|35|41|N|139|41|E}}|combatant1=A|combatant2=B}}\n\n本文。");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        assert!(!html.contains("mapframe-id"), "{html}");
        // <mapframe> 内側の ExternalData geoshape と素のGeoJSON
        let html = render_blocks(&ctx(),
            "<mapframe text=\"日本\">{\"type\":\"ExternalData\",\"service\":\"geoshape\",\"ids\":\"Q17\"}</mapframe>");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        let html = render_blocks(&ctx(),
            "<mapframe latitude=\"35.5\" longitude=\"136.5\" zoom=\"8\">{\"type\":\"Polygon\",\"coordinates\":[[[136.0,35.0],[137.0,35.0],[137.0,36.0],[136.0,35.0]]]}</mapframe>");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        // 未収録QID・不正IDは形状なしで地図だけ出る
        let html = render_blocks(&ctx(),
            "{{Location map|lat=35.5|lon=136.5|mapframe-id=Q999999999|label=地点}}");
        assert!(!html.contains("map-boundary-polygon"), "{html}");
        // ISOコードの無い国（北キプロス・ソマリランド・コソボ）もQIDで引ける
        for (qid, lat_range, lon_range) in [
            ("Q23681", (34.5, 36.0), (32.0, 35.0)),  // 北キプロス
            ("Q34754", (7.5, 12.0), (42.0, 49.5)),   // ソマリランド
            ("Q1246", (41.5, 43.5), (19.5, 22.0)),   // コソボ
        ] {
            let polys = geoshape_polygons(qid);
            assert!(!polys.is_empty(), "{qid}");
            for poly in &polys {
                for (lat, lon) in poly {
                    assert!(lat_range.0 <= *lat && *lat <= lat_range.1,
                        "{qid} lat {lat}");
                    assert!(lon_range.0 <= *lon && *lon <= lon_range.1,
                        "{qid} lon {lon}");
                }
            }
        }
        // 行政区画1級（都道府県・州）もQIDで引ける（admin1.json デルタ復号）
        for (qid, lat_range, lon_range) in [
            ("Q35581", (41.0, 46.0), (139.0, 146.5)), // 北海道
            ("Q99", (32.0, 42.5), (-125.0, -114.0)),  // カリフォルニア州
        ] {
            let polys = geoshape_polygons(qid);
            assert!(!polys.is_empty(), "{qid}");
            for poly in &polys {
                assert!(poly.len() >= 4, "{qid}");
                for (lat, lon) in poly {
                    assert!(lat_range.0 <= *lat && *lat <= lat_range.1,
                        "{qid} lat {lat}");
                    assert!(lon_range.0 <= *lon && *lon <= lon_range.1,
                        "{qid} lon {lon}");
                }
            }
        }
        // 日本の市区町村・区（jp_admin.json）、行政区画2級（米国郡）、
        // 公園（米国 NPS 単位）もQIDで引ける（小数3桁デルタ復号）
        for (qid, lat_range, lon_range) in [
            ("Q37951", (42.7, 43.3), (140.9, 141.6)),   // 札幌市（区の和集合）
            ("Q214051", (35.6, 35.8), (139.7, 139.9)),  // 千代田区
            ("Q156623", (48.5, 49.1), (-123.2, -120.5)), // ワットコム郡
            ("Q351", (44.0, 45.2), (-111.3, -109.7)),   // イエローストーン国立公園
        ] {
            let polys = geoshape_polygons(qid);
            assert!(!polys.is_empty(), "{qid}");
            for poly in &polys {
                assert!(poly.len() >= 4, "{qid}");
                for (lat, lon) in poly {
                    assert!(lat_range.0 <= *lat && *lat <= lat_range.1,
                        "{qid} lat {lat}");
                    assert!(lon_range.0 <= *lon && *lon <= lon_range.1,
                        "{qid} lon {lon}");
                }
            }
        }
        // 市区町村QIDの mapframe 描画（ExternalData geoshape）
        let html = render_blocks(&ctx(),
            "<mapframe text=\"札幌市\">{\"type\":\"ExternalData\",\"service\":\"geoshape\",\"ids\":\"Q37951\"}</mapframe>");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        // 都道府県QIDの mapframe 描画（ExternalData geoshape）
        let html = render_blocks(&ctx(),
            "<mapframe text=\"北海道\">{\"type\":\"ExternalData\",\"service\":\"geoshape\",\"ids\":\"Q35581\"}</mapframe>");
        assert!(html.contains("map-boundary-polygon"), "{html}");
        // GeoJSON風 [[経度,緯度],…] と地形図の併用（Location map）
        let html = render_blocks(&ctx(),
            "{{Location map|lat=35.5|lon=136.5|relief=yes|polygon=[[136.0,35.0],[137.0,35.0],[137.0,36.0]]|label=戦域}}");
        assert!(html.contains("tile.opentopomap.org/"), "{html}");
        assert!(html.contains("map-boundary-polygon"), "{html}");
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
    fn era_and_discipline_infobox_types() {
        // 時代（Infobox historical era）: 見出しは記事名、時期→地域→政権→
        // 主な出来事の順、空欄は行を出さない
        let mut c = ctx();
        c.title = "江戸時代".into();
        let html = render_blocks(&c,
            "{{Infobox時代|title=江戸時代|主な出来事=大政奉還|政権=徳川幕府|地域=日本|時期=1603年〜1868年|文化=町人文化}}\n\n本文。");
        assert!(html.contains(">江戸時代<"), "{html}");
        let pos = |needle: &str| html.find(needle).unwrap();
        assert!(pos("時期") < pos("地域") && pos("地域") < pos("政権")
            && pos("政権") < pos("文化") && pos("文化") < pos("主な出来事"), "{html}");
        assert!(html.contains("--infobox-tint:#e8dcc3"), "{html}");
        // 英語名でも同じ型へ寄せる（start/end/key_eventsのラベル変換）
        let html = render_blocks(&c,
            "{{Infobox historical era|name=Edo period|start=1603|end=1868|location=Japan|key_events=Meiji Restoration}}\n\n本文。");
        assert!(html.contains("<th scope=\"row\">開始</th>"), "{html}");
        assert!(html.contains("<th scope=\"row\">主要な出来事</th>"), "{html}");
        // 学問分野・自然現象・技術・文化・社会制度・地形・施設・メディア・思想
        for (tpl, label) in [
            ("{{Infobox学問分野|分野=数学|研究対象=数と図形|主な下位分野=代数学}}", "研究対象"),
            ("{{Infobox自然現象|分野=気象学|分類=大気現象|主な原因=水蒸気の凝結}}", "主な原因"),
            ("{{Infobox技術|分野=情報工学|原理=公開鍵暗号|課題=鍵管理}}", "原理"),
            ("{{Infobox文化|分類=伝統芸能|起源=江戸時代|流派=裏千家}}", "流派"),
            ("{{Infobox社会制度|分類=社会保険|目的=老後の生活保障|財源=保険料}}", "財源"),
            ("{{Infobox地形|位置=北海道|面積=約100平方キロメートル|最高峰=羅臼岳}}", "最高峰"),
            ("{{Infobox施設|分類=水族館|所在地=札幌市|運営者=市}}", "運営者"),
            ("{{Infoboxメディア|分類=雑誌|発行頻度=月刊|発行元=出版社}}", "発行頻度"),
            ("{{Infobox思想|分類=思想運動|主張=理性の重視|影響=近代民主主義}}", "主張"),
            ("{{Infoboxトンネル|所在地=青森県と北海道の間|全長=約53.85キロメートル|開通=1988年}}", "全長"),
            ("{{Infobox宇宙機|分類=宇宙ステーション|運用者=各国宇宙機関|打上げ=1998年}}", "打上げ"),
            ("{{Infobox医薬品|分類=抗菌薬|作用機序=細胞壁合成阻害|副作用=アレルギー}}", "作用機序"),
            ("{{Infobox文字|分類=表意文字|使用言語=日本語・中国語|起源=古代中国}}", "使用言語"),
        ] {
            let html = render_blocks(&ctx(), &format!("{tpl}\n\n本文。"));
            assert!(html.contains(&format!("<th scope=\"row\">{label}</th>")),
                "{tpl}: {html}");
            assert!(!html.contains("Infobox"), "{tpl}: {html}");
        }
    }


    #[test]
    fn era_landform_home_template_fields() {
        // 時代: 本家 Infobox historical era / Infobox era（enリダイレクト実名）。
        // duration→location→including→monarch→key_events→before/after の順、
        // ラベルは ja本家（期間・場所・含まれる領域・君主・主要な出来事・前代・次代）
        let html = render_blocks(&ctx(),
            "{{Infobox era|name=Edo|after=Meiji|key_events=大政奉還|monarch=孝明天皇|including=幕末|location=日本|duration=265年|before=安土桃山時代|start=1603年|end=1868年}}\n\n本文。");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("開始") < pos("終了") && pos("終了") < pos("期間")
            && pos("期間") < pos("場所") && pos("場所") < pos("含まれる領域")
            && pos("含まれる領域") < pos("君主") && pos("君主") < pos("主要な出来事")
            && pos("主要な出来事") < pos("前代") && pos("前代") < pos("次代"), "{html}");
        // 地形: 本家 ja/en Infobox landform。length は「時間」でなく「全長」、
        // range は「音域」でなく「範囲」、water_bodies は ja本家「沖合水域」
        let html = render_blocks(&ctx(),
            "{{Infobox landform|name=関東平野|designation=指定地|length=約200km|area=約17000km2|water_bodies=東京湾|range=関東地方|location=日本|coordinates=北緯36度|highest_point=筑波山|geology=沖積層}}\n\n本文。");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("場所") < pos("座標") && pos("座標") < pos("範囲")
            && pos("範囲") < pos("沖合水域") && pos("沖合水域") < pos("最高地点")
            && pos("最高地点") < pos("全長") && pos("全長") < pos("面積")
            && pos("面積") < pos("地質") && pos("地質") < pos("指定"), "{html}");
        assert!(!html.contains(">時間<") && !html.contains(">音域<"), "{html}");
        // 既存の日本語引数も従来どおり表示される（後方互換）
        let html = render_blocks(&ctx(),
            "{{Infobox地形|位置=北海道|面積=約100平方キロメートル|最高峰=羅臼岳|気候=冷帯}}\n\n本文。");
        assert!(html.contains("羅臼岳") && html.contains("冷帯"), "{html}");
    }


    #[test]
    fn tunnel_home_template_fields() {
        // トンネル: 本家 ja Infobox トンネル／ja・en Infobox tunnel。
        // 概要（路線・位置・現況・起点・終点）→運用（建設開始・開通・管理）→
        // 技術情報（全長・軌間・幅）の順。length は「時間」でなく「全長」、
        // operator は ja本家ラベル「管理」
        let html = render_blocks(&ctx(),
            "{{Infobox tunnel|name=青函トンネル|width=11.5m|length=53.85km|operator=JR北海道|opened=1988年|work_began=1971年|end=知内町|start=今別町|status=供用中|location=津軽海峡|line=海峡線|gauge=1067mm}}\n\n本文。");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("路線") < pos("位置") && pos("位置") < pos("現況")
            && pos("現況") < pos("起点") && pos("起点") < pos("終点")
            && pos("終点") < pos("建設開始") && pos("建設開始") < pos("開通")
            && pos("開通") < pos("管理") && pos("管理") < pos("全長")
            && pos("全長") < pos("軌間") && pos("軌間") < pos("幅"), "{html}");
        assert!(!html.contains(">時間<"), "{html}");
        // ja本家の日本語引数と既存引数（所在地・掘削方式）も表示される
        let html = render_blocks(&ctx(),
            "{{Infobox トンネル|名前=青函トンネル|国=日本|所在地=津軽海峡|全長=53.85km|掘削方式=発破|開通=1988年|管理=JR北海道}}\n\n本文。");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("国") < pos("所在地") && pos("開通") < pos("管理")
            && pos("管理") < pos("掘削方式") && pos("掘削方式") < pos("全長"), "{html}");
    }


    #[test]
    fn drug_home_template_fields() {
        // 医薬品: 本家 en Infobox drug／ja Drugbox。臨床（販売名・投与経路・
        // 薬物クラス・ATC）→薬物動態（生体利用率・消失半減期・排泄）→
        // 識別子（CAS・PubChem）→化学（化学式・分子量）の順、ja本家ラベル
        let html = render_blocks(&ctx(),
            "{{Drugbox|drug_name=アセチルサリチル酸|molecular_weight=180.16|chemical_formula=C9H8O4|PubChem=2244|CAS_number=50-78-2|excretion=腎臓|elimination_half-life=15分|bioavailability=80%|ATC_prefix=N02|ATC_suffix=BA01|class=NSAID|routes_of_administration=経口|tradename=アスピリン}}\n\n本文。");
        assert!(html.contains(">アセチルサリチル酸<"), "{html}");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("販売名") < pos("薬物クラス") && pos("薬物クラス") < pos("投与経路")
            && pos("投与経路") < pos("ATCコード") && pos("ATCコード") < pos("生体利用率")
            && pos("生体利用率") < pos("消失半減期") && pos("消失半減期") < pos("排泄")
            && pos("排泄") < pos("CAS登録番号") && pos("CAS登録番号") < pos("PubChem")
            && pos("PubChem") < pos("化学式") && pos("化学式") < pos("分子量"), "{html}");
        // ja 基礎情報 医薬品（製品）: 商品名が見出し、販売会社→種類→販売開始年→売上
        let html = render_blocks(&ctx(),
            "{{基礎情報 医薬品|商品名=バファリン|売上=100億円|販売開始年=1964年|種類=解熱鎮痛薬|販売会社=ライオン}}\n\n本文。");
        assert!(html.contains(">バファリン<"), "{html}");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("種類") < pos("販売会社") && pos("販売会社") < pos("販売開始年")
            && pos("販売開始年") < pos("売上"), "{html}");
        // 既存引数（分類・作用機序・副作用）も従来どおり
        let html = render_blocks(&ctx(),
            "{{Infobox医薬品|分類=抗菌薬|作用機序=細胞壁合成阻害|副作用=アレルギー}}\n\n本文。");
        assert!(html.contains("作用機序") && html.contains("副作用"), "{html}");
    }


    #[test]
    fn writing_system_home_template_fields() {
        // 文字: 本家 en Infobox writing system／ja Infobox WS。
        // type類型→languages言語→creator発明者→time時期→status状態→
        // fam親の文字体系（階段表示）→children子→sisters姉妹→unicode→iso15924
        let html = render_blocks(&ctx(),
            "{{Infobox WS|name=平仮名|iso15924=Hira|unicode=U+3040–U+309F|sisters=片仮名|children=変体仮名|fam2=万葉仮名|fam1=漢字|status=使用中|time=平安時代|creator=弘法大師|languages=日本語|type=syllabary|direction=左から右}}\n\n本文。");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("類型") < pos("言語") && pos("言語") < pos("発明者")
            && pos("発明者") < pos("時期") && pos("時期") < pos("状態")
            && pos("状態") < pos("書記方向") && pos("書記方向") < pos("親の文字体系")
            && pos("親の文字体系") < pos("子の文字体系")
            && pos("子の文字体系") < pos("姉妹の文字体系")
            && pos("姉妹の文字体系") < pos("Unicode範囲")
            && pos("Unicode範囲") < pos("ISO 15924"), "{html}");
        // fam1/fam2 は階段表示に合成され、生の引数名は出ない
        assert!(html.contains("漢字") && html.contains("万葉仮名")
            && !html.contains("fam1"), "{html}");
        // 既存引数（分類・使用言語・起源・文字数）も従来どおり
        let html = render_blocks(&ctx(),
            "{{Infobox文字|分類=表意文字|使用言語=日本語・中国語|起源=古代中国|文字数=約5万}}\n\n本文。");
        assert!(html.contains("使用言語") && html.contains("文字数"), "{html}");
    }


    #[test]
    fn spacecraft_academic_alias_real_names() {
        // 宇宙機: 本家実名（spaceflight/spacecraft class/space station/宇宙機）と
        // 旧名 spacecraft（後方互換）の全てが同じ型・色になる
        for tpl in ["Infobox spaceflight", "Infobox spacecraft class",
                    "Infobox space station", "宇宙機", "Infobox spacecraft"] {
            let html = render_blocks(&ctx(),
                &format!("{{{{{tpl}|運用者=JAXA|打上げ=2003年}}}}\n\n本文。"));
            assert!(html.contains("運用者") && html.contains("JAXA"),
                "{tpl}: {html}");
            assert!(!html.contains("Infobox"), "{tpl}: {html}");
        }
        // 学問分野: 正名は日本語名（英語版でもそのまま）。旧名も後方互換で使える
        for tpl in ["Infobox学問分野", "Infobox academic discipline"] {
            let html = render_blocks(&ctx(),
                &format!("{{{{{tpl}|分野=数学|研究対象=数と図形}}}}\n\n本文。"));
            assert!(html.contains("研究対象"), "{tpl}: {html}");
        }
    }

    #[test]
    fn culture_facility_media_spacecraft_home_fields() {
        let pos = |html: &str, n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        // 文化: art movement（branch→yearsactive→location→majorfigures→
        // influences→influenced）と music genre（様式的起源→文化的起源→
        // 使用楽器→派生ジャンル→サブジャンル）の本家順・jaラベル
        let html = render_blocks(&ctx(),
            "{{Infobox art movement|name=印象派|influenced=フォーヴィスム|influences=バルビゾン派|majorfigures=モネ|location=フランス|yearsactive=1860年代-1880年代|branch=絵画}}\n\n本文。");
        assert!(pos(&html, "分野") < pos(&html, "活動時期")
            && pos(&html, "活動時期") < pos(&html, "場所")
            && pos(&html, "場所") < pos(&html, "主要人物")
            && pos(&html, "主要人物") < pos(&html, "影響元")
            && pos(&html, "影響元") < pos(&html, "影響先"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox music genre|name=ファンク|subgenres=サブ|derivatives=ディスコ|instruments=ベース|cultural_origins=1960年代アメリカ|stylistic_origins=ソウル}}\n\n本文。");
        assert!(pos(&html, "様式的起源") < pos(&html, "文化的起源")
            && pos(&html, "文化的起源") < pos(&html, "使用楽器")
            && pos(&html, "使用楽器") < pos(&html, "派生ジャンル")
            && pos(&html, "派生ジャンル") < pos(&html, "サブジャンル"), "{html}");
        // dance: 本家順 genre→signature→tempo→instruments→inventor→
        // year→origin（細分型を保持し統合順に潰さない）
        let html = render_blocks(&ctx(),
            "{{Infobox dance|name=ワルツ|origin=ウィーン|year=18世紀|inventor=不明|instruments=管弦楽|tempo=アレグレット|signature=3/4|genre=社交ダンス}}\n\n本文。");
        assert!(pos(&html, "ジャンル") < pos(&html, "拍子")
            && pos(&html, "拍子") < pos(&html, "テンポ")
            && pos(&html, "テンポ") < pos(&html, "使用楽器")
            && pos(&html, "使用楽器") < pos(&html, "考案者")
            && pos(&html, "考案者") < pos(&html, "成立年")
            && pos(&html, "成立年") < pos(&html, "発祥地"), "{html}");
        // 既存引数（分類・起源・流派・国際的評価）も従来どおり
        let html = render_blocks(&ctx(),
            "{{Infobox文化|分類=伝統芸能|起源=江戸時代|流派=裏千家|国際的評価=ユネスコ登録}}\n\n本文。");
        assert!(html.contains("流派") && html.contains("国際的評価"), "{html}");
        // 施設: ja水族館（正式名称→専門分野→事業主体→管理運営→頭数→
        // 開館→所在地）と en venue系（owner→operator→capacity→opened→architect）
        let html = render_blocks(&ctx(),
            "{{水族館|名称=テスト水族館|所在地=札幌市|開館=2000年|頭数=約1000匹|管理運営=市|事業主体=市|専門分野=淡水魚|正式名称=テスト水族館正式}}\n\n本文。");
        assert!(html.contains(">テスト水族館<"), "{html}");
        assert!(pos(&html, "正式名称") < pos(&html, "専門分野")
            && pos(&html, "専門分野") < pos(&html, "事業主体")
            && pos(&html, "事業主体") < pos(&html, "管理運営")
            && pos(&html, "管理運営") < pos(&html, "頭数")
            && pos(&html, "頭数") < pos(&html, "開館")
            && pos(&html, "開館") < pos(&html, "所在地"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox theatre|name=劇場|architect=建築家|opened=1900年|capacity=1000席|operator=運営会社|owner=市|location=札幌市}}\n\n本文。");
        // venue本家順: location→owner→operator→capacity→opened→architect
        // （ja施設情報の所在地後置とは競合するが細分型順を優先）
        assert!(pos(&html, "所在地") < pos(&html, "所有者")
            && pos(&html, "所有者") < pos(&html, "運営者")
            && pos(&html, "運営者") < pos(&html, "収容人員")
            && pos(&html, "収容人員") < pos(&html, "開館・開園")
            && pos(&html, "開館・開園") < pos(&html, "設計者"), "{html}");
        // メディア: magazine（editor→category→frequency→format→
        // circulation→publisher→founder→founded→country→language→issn）と
        // ja基礎情報 雑誌（誌名が見出し、ジャンル→刊行頻度→出版社→編集長→
        // ISSN→刊行期間→発行部数）
        let html = render_blocks(&ctx(),
            "{{Infobox magazine|title=誌|issn=1234-5678|language=日本語|country=日本|founded=2000年|founder=創設者|publisher=発行者|circulation=1万部|format=A4|frequency=月刊|category=科学|editor=編集者名}}\n\n本文。");
        // magazine本家順: editor→category→frequency→format→circulation→
        // publisher→founder→founded→country→language→issn
        assert!(pos(&html, "編集者") < pos(&html, "分類")
            && pos(&html, "分類") < pos(&html, "刊行頻度")
            && pos(&html, "刊行頻度") < pos(&html, "判型・形式")
            && pos(&html, "判型・形式") < pos(&html, "発行部数")
            && pos(&html, "発行部数") < pos(&html, "発行者")
            && pos(&html, "発行者") < pos(&html, "創設者")
            && pos(&html, "創設者") < pos(&html, "創刊・設立")
            && pos(&html, "創刊・設立") < pos(&html, "発行国")
            && pos(&html, "発行国") < pos(&html, "言語")
            && pos(&html, "言語") < pos(&html, "ISSN"), "{html}");
        let html = render_blocks(&ctx(),
            "{{基礎情報 雑誌|誌名=テスト誌|発行部数=1万部|刊行期間=2000年 -|ISSN=1234-5678|編集人1氏名=編集長名|出版社=出版社名|刊行頻度=月刊|ジャンル=科学}}\n\n本文。");
        assert!(html.contains(">テスト誌<") && !html.contains(">誌名<"), "{html}");
        assert!(pos(&html, "ジャンル") < pos(&html, "刊行頻度")
            && pos(&html, "刊行頻度") < pos(&html, "出版社")
            && pos(&html, "出版社") < pos(&html, "編集人1氏名")
            && pos(&html, "編集人1氏名") < pos(&html, "ISSN")
            && pos(&html, "ISSN") < pos(&html, "刊行期間")
            && pos(&html, "刊行期間") < pos(&html, "発行部数"), "{html}");
        // newspaper: type→owner→publisher→chief_editor→founded→headquarters→circulation
        let html = render_blocks(&ctx(),
            "{{Infobox newspaper|name=紙|circulation=10万部|headquarters=札幌市|founded=1900年|chief_editor=編集長名|publisher=発行者|owner=所有社|type=日刊紙}}\n\n本文。");
        assert!(pos(&html, "種別") < pos(&html, "所有者")
            && pos(&html, "所有者") < pos(&html, "発行者")
            && pos(&html, "発行者") < pos(&html, "編集長")
            && pos(&html, "編集長") < pos(&html, "創刊・設立")
            && pos(&html, "創刊・設立") < pos(&html, "本社所在地")
            && pos(&html, "本社所在地") < pos(&html, "発行部数"), "{html}");
        // 宇宙機: ja宇宙機（所属→主製造業者→状態→目的→打上げ場所→
        // 打上げ機→打上げ日時→本体寸法→質量→周回対象→軌道→軌道傾斜角）と
        // en spaceflight（mission_type→operator→COSPAR_ID→manufacturer→
        // launch_mass→launch_date→periapsis→inclination）
        let html = render_blocks(&ctx(),
            "{{宇宙機|名称=テスト衛星|軌道傾斜角=97度|軌道=太陽同期軌道|周回対象=地球|質量=500kg|本体寸法=2m|打上げ日時=2020年|打上げ機=H3|打上げ場所=種子島|目的=地球観測|状態=運用中|主製造業者=メーカー|所属=JAXA}}\n\n本文。");
        assert!(pos(&html, "所属") < pos(&html, "主製造業者")
            && pos(&html, "主製造業者") < pos(&html, "状態")
            && pos(&html, "状態") < pos(&html, "目的")
            && pos(&html, "目的") < pos(&html, "打上げ場所")
            && pos(&html, "打上げ場所") < pos(&html, "打上げ機")
            && pos(&html, "打上げ機") < pos(&html, "打上げ日時")
            && pos(&html, "打上げ日時") < pos(&html, "本体寸法")
            && pos(&html, "本体寸法") < pos(&html, "質量")
            && pos(&html, "質量") < pos(&html, "周回対象")
            && pos(&html, "周回対象") < pos(&html, "軌道")
            && pos(&html, "軌道") < pos(&html, "軌道傾斜角"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox spaceflight|name=Sat|inclination=97度|periapsis=500km|launch_date=2020年|launch_mass=500kg|manufacturer=メーカー|COSPAR_ID=2020-001A|operator=JAXA|mission_type=地球観測}}\n\n本文。");
        // spaceflight本家順: mission_type→operator→COSPAR_ID→
        // manufacturer→launch_mass→launch_date→periapsis→inclination
        assert!(pos(&html, "ミッション種別") < pos(&html, "運用者")
            && pos(&html, "運用者") < pos(&html, "COSPAR ID")
            && pos(&html, "COSPAR ID") < pos(&html, "主製造業者")
            && pos(&html, "主製造業者") < pos(&html, "打上げ時質量")
            && pos(&html, "打上げ時質量") < pos(&html, "打上げ日時")
            && pos(&html, "打上げ日時") < pos(&html, "近点高度")
            && pos(&html, "近点高度") < pos(&html, "軌道傾斜角"), "{html}");
        // space station: stationが見出し、crew→launch→carrier_rocket→mass
        let html = render_blocks(&ctx(),
            "{{Infobox space station|station=テスト駅|mass=400t|carrier_rocket=ロケット|launch=1998年|crew=6人}}\n\n本文。");
        assert!(html.contains(">テスト駅<") && !html.contains(">station<"), "{html}");
        // space station本家順: crew→launch→carrier_rocket→mass
        assert!(pos(&html, ">乗員<") < pos(&html, ">打上げ<")
            && pos(&html, ">打上げ<") < pos(&html, ">打上げ機<")
            && pos(&html, ">打上げ機<") < pos(&html, ">質量<"), "{html}");
    }

    #[test]
    fn integrated_subtype_inference_dynamic_label_en_labels_hidden() {
        let pos = |html: &str, n: &str| html.find(n)
            .unwrap_or_else(|| panic!("{n}: {html}"));
        // 統合型名でも引数から細分型を推定して本家順にする
        // （magazine: editor先行。統合順の分類・頻度先行にならない）
        let html = render_blocks(&ctx(),
            "{{Infoboxメディア|title=誌|issn=1234-5678|frequency=月刊|category=科学|editor=編集者名|publisher=発行者}}\n\n本文。");
        assert!(pos(&html, "編集者") < pos(&html, "分類")
            && pos(&html, "分類") < pos(&html, "刊行頻度"), "{html}");
        // dance推定（signature/tempo）
        let html = render_blocks(&ctx(),
            "{{Infobox文化|name=ワルツ|origin=ウィーン|inventor=不明|tempo=アレグレット|signature=3/4|genre=社交ダンス}}\n\n本文。");
        assert!(pos(&html, "ジャンル") < pos(&html, "拍子")
            && pos(&html, "拍子") < pos(&html, "考案者")
            && pos(&html, "考案者") < pos(&html, "発祥地"), "{html}");
        // venue推定（capacity）: 所在地が所有者より前
        let html = render_blocks(&ctx(),
            "{{Infobox施設|name=劇場|opened=1900年|capacity=1000席|owner=市|location=札幌市}}\n\n本文。");
        assert!(pos(&html, "所在地") < pos(&html, "所有者")
            && pos(&html, "所有者") < pos(&html, "収容人員"), "{html}");
        // spaceflight推定（COSPAR_ID/launch_mass）
        let html = render_blocks(&ctx(),
            "{{Infobox宇宙機|name=Sat|launch_date=2020年|launch_mass=500kg|manufacturer=メーカー|COSPAR_ID=2020-001A|operator=JAXA}}\n\n本文。");
        assert!(pos(&html, "運用者") < pos(&html, "COSPAR ID")
            && pos(&html, "COSPAR ID") < pos(&html, "主製造業者")
            && pos(&html, "主製造業者") < pos(&html, "打上げ時質量")
            && pos(&html, "打上げ時質量") < pos(&html, "打上げ日時"), "{html}");
        // magazine動的ラベル: editor_title が editor 行のラベル自体になる。
        // editor_title 単独では行を出さない。
        let html = render_blocks(&ctx(),
            "{{Infobox magazine|title=誌|editor=山田|editor_title=編集長|editor2=佐藤|editor_title2=副編集長|category=科学}}\n\n本文。");
        assert!(html.contains(">編集長</th><td>山田</td>"), "{html}");
        assert!(html.contains(">副編集長</th><td>佐藤</td>"), "{html}");
        assert!(!html.contains("編集者の肩書"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox magazine|title=誌|editor_title=編集長|category=科学}}\n\n本文。");
        assert!(!html.contains("編集長"), "{html}");
        // ja形式 編集者の肩書 も動的ラベルになる
        let html = render_blocks(&ctx(),
            "{{Infoboxメディア|誌名=誌|編集者=山田|編集者の肩書=編集長|ジャンル=科学}}\n\n本文。");
        assert!(html.contains(">編集長</th><td>山田</td>"), "{html}");
        // 時代の monarch title 動的ラベル
        let html = render_blocks(&ctx(),
            "{{Infobox historical era|name=時代|monarch=天皇名|monarch title=天皇|start=2000年}}\n\n本文。");
        assert!(html.contains(">天皇</th><td>天皇名</td>"), "{html}");
        assert!(!html.contains("君主の肩書"), "{html}");
        // 英語版ラベル分離: en記事では英語ラベル（日本語ラベルを出さない）
        let mut en = ctx();
        en.lang = "en".into();
        en.title = "Magazine X".into();
        let html = render_blocks(&en,
            "{{Infobox magazine|title=Magazine X|editor=Jane|editor_title=Editor-in-chief|category=Science|frequency=Monthly|format=A4|circulation=10,000|publisher=Pub|founder=John|founded=2000|country=Japan|language=Japanese|issn=1234-5678}}\n\nBody.");
        for text in [">Editor-in-chief</th>", ">Categories</th>",
                     ">Frequency</th>", ">Format</th>", ">Circulation</th>",
                     ">Publisher</th>", ">Founder</th>", ">Founded</th>",
                     ">Country</th>", ">Language</th>", ">ISSN</th>"] {
            assert!(html.contains(text), "{text}: {html}");
        }
        for ja in ["編集者", "分類", "刊行頻度", "発行部数", "発行者",
                   "創設者", "創刊", "発行国", "言語"] {
            assert!(!html.contains(ja), "{ja}: {html}");
        }
        // 人物・映画・国も英語ラベル
        let html = render_blocks(&en,
            "{{Infobox person|name=Jane|birth_date=1990|birth_place=Tokyo|occupation=Writer|alma_mater=University|known_for=Books}}\n\nBody.");
        for text in [">Born</th>", ">Occupation</th>", ">Alma mater</th>",
                     ">Known for</th>"] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(!html.contains("生年月日") && !html.contains("職業"), "{html}");
        let html = render_blocks(&en,
            "{{Infobox film|name=Film|director=Dir|producer=Prod|starring=Star|music=Comp|studio=Studio|distributor=Dist|released=2020|runtime=90 minutes|budget=$1|gross=$2}}\n\nBody.");
        for text in [">Directed by</th>", ">Produced by</th>",
                     ">Starring</th>", ">Music by</th>",
                     ">Production company</th>", ">Distributed by</th>",
                     ">Release date</th>", ">Running time</th>",
                     ">Box office</th>"] {
            assert!(html.contains(text), "{text}: {html}");
        }
        // 日本語キーで書かれた英語版記事も主要ラベルは英語化する
        let html = render_blocks(&en,
            "{{Infoboxメディア|誌名=誌|編集者=山田|ジャンル=科学|刊行頻度=月刊|発行部数=1万部}}\n\nBody.");
        assert!(html.contains(">Editor</th>") && html.contains(">Genre</th>")
            && html.contains(">Frequency</th>")
            && html.contains(">Circulation</th>"), "{html}");
        // hidden begin/end 対形式: 初期状態は折りたたみ（openなし）、
        // 間の内容が details の中に入る
        let html = render_blocks(&ctx(),
            "前。\n\n{{hidden begin|title=詳細}}\n\n隠れる段落。\n\n* 項目1\n* 項目2\n\n{{hidden end}}\n\n後。");
        assert!(html.contains("<details class=\"hidden-begin\"><summary>詳細</summary>"),
            "{html}");
        assert!(pos(&html, "<details") < pos(&html, "隠れる段落")
            && pos(&html, "項目2") < pos(&html, "</details>")
            && pos(&html, "</details>") < pos(&html, "後。"), "{html}");
        assert!(!html.contains("open>"), "{html}");
        // expand 指定で初期展開
        let html = render_blocks(&ctx(),
            "{{hidden begin|title=詳細|expand=yes}}\n\n内容。\n\n{{hidden end}}");
        assert!(html.contains("<details class=\"hidden-begin\" open>"), "{html}");
        let html = render_blocks(&ctx(),
            "{{hidden begin|title=詳細|expanded=true}}\n\n内容。\n\n{{hidden end}}");
        assert!(html.contains(" open>"), "{html}");
        // 従来の単体形式 {{hidden begin|題名|内容}} も折りたたみで閉じる
        let html = render_blocks(&ctx(), "{{hidden begin|題名|内容}}\n\n本文。");
        assert!(html.contains(
            "<details class=\"hidden-begin\"><summary>題名</summary>内容</details>"),
            "{html}");
        // header/content 名前付き（{{hidden}}相当）
        let html = render_blocks(&ctx(),
            "{{hidden|header=題名|content=内容}}\n\n本文。");
        assert!(html.contains("<summary>題名</summary>内容</details>"), "{html}");
    }

    #[test]
    fn discipline_phenomenon_technology_system_thought_home_fields() {
        let pos = |html: &str, n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        // 学問分野: 本家専用型なし。academic人物用の discipline→
        // sub_discipline→school_tradition と既存項目（研究対象・主要概念・
        // 研究方法・代表的人物・関連学問）が両立する
        let html = render_blocks(&ctx(),
            "{{Infobox学問分野|関連学問=統計学|代表的人物=人物|研究方法=証明|主要概念=数|school_tradition=形式主義|sub_discipline=代数学|研究対象=数と図形|discipline=数学}}\n\n本文。");
        assert!(pos(&html, ">分野<") < pos(&html, "研究対象")
            && pos(&html, "研究対象") < pos(&html, ">下位分野<")
            && pos(&html, ">下位分野<") < pos(&html, "学派・伝統")
            && pos(&html, "学派・伝統") < pos(&html, "主要概念")
            && pos(&html, "主要概念") < pos(&html, "研究方法")
            && pos(&html, "研究方法") < pos(&html, "代表的人物")
            && pos(&html, "代表的人物") < pos(&html, "関連学問"), "{html}");
        // 自然現象: 概念項目（主な原因→仕組み→影響→対策）と事象細分型
        // （ja地震: 発生日→震央→規模→最大震度→死傷者数→被害地域）
        let html = render_blocks(&ctx(),
            "{{Infobox自然現象|対策=避難|影響=浸水|仕組み=凝結|主な原因=水蒸気}}\n\n本文。");
        assert!(pos(&html, "主な原因") < pos(&html, "仕組み")
            && pos(&html, "仕組み") < pos(&html, "影響")
            && pos(&html, "影響") < pos(&html, "対策"), "{html}");
        let html = render_blocks(&ctx(),
            "{{地震|name=テスト地震|area=北海道|deaths=死者1人|shindo=6強|scale=7.0|center=北海道胆振地方|date=2018年9月6日}}\n\n本文。");
        assert!(pos(&html, "発生日") < pos(&html, "震央")
            && pos(&html, "震央") < pos(&html, ">規模<")
            && pos(&html, ">規模<") < pos(&html, "最大震度")
            && pos(&html, "最大震度") < pos(&html, "死傷者数")
            && pos(&html, "死傷者数") < pos(&html, "被害地域"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox earthquake|name=Quake|casualties=10|magnitude=7.0|depth=10km}}\n\n本文。");
        assert!(pos(&html, "震源の深さ") < pos(&html, ">規模<")
            && pos(&html, ">規模<") < pos(&html, "死傷者数"), "{html}");
        // 技術: electronic component（type→working_principle→inventor→
        // invention_year→first_produced→manufacturer）と既存項目
        let html = render_blocks(&ctx(),
            "{{Infobox electronic component|name=LED|manufacturer=メーカー|first_produced=1962年|invention_year=1962年|inventor=ホロニアック|working_principle=電界発光|type=半導体素子}}\n\n本文。");
        assert!(pos(&html, ">種類<") < pos(&html, "動作原理")
            && pos(&html, "動作原理") < pos(&html, "発明者")
            && pos(&html, "発明者") < pos(&html, "発明年")
            && pos(&html, "発明年") < pos(&html, "最初の生産")
            && pos(&html, "最初の生産") < pos(&html, "製造会社"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox技術|分野=情報工学|原理=公開鍵暗号|用途=認証|課題=鍵管理}}\n\n本文。");
        assert!(pos(&html, "原理") < pos(&html, "用途")
            && pos(&html, "用途") < pos(&html, "課題"), "{html}");
        // 社会制度: legislation（citation→territorial_extent→
        // administered_by→date_effective）と既存項目（目的→仕組み→財源）
        let html = render_blocks(&ctx(),
            "{{Infobox legislation|short_title=テスト法|date_effective=2020年|administered_by=厚生労働省|territorial_extent=日本|citation=法律第1号}}\n\n本文。");
        assert!(pos(&html, "法令番号") < pos(&html, "適用地域")
            && pos(&html, "適用地域") < pos(&html, "実施機関")
            && pos(&html, "実施機関") < pos(&html, "施行日"), "{html}");
        let html = render_blocks(&ctx(),
            "{{Infobox社会制度|分類=社会保険|目的=老後の生活保障|仕組み=賦課方式|財源=保険料|課題=少子化}}\n\n本文。");
        assert!(pos(&html, "目的") < pos(&html, "仕組み")
            && pos(&html, "仕組み") < pos(&html, "財源")
            && pos(&html, "財源") < pos(&html, "課題"), "{html}");
        // 思想: philosopher系（era→region→school_tradition→
        // main_interests→notable_ideas）と既存項目（主張・代表的人物・影響）
        let html = render_blocks(&ctx(),
            "{{Infobox思想|影響=近代民主主義|代表的人物=人物|主張=理性の重視|notable_ideas=社会契約|main_interests=政治哲学|school_tradition=啓蒙思想|region=西欧|era=18世紀}}\n\n本文。");
        assert!(pos(&html, ">時代<") < pos(&html, ">地域<")
            && pos(&html, ">地域<") < pos(&html, "学派・伝統")
            && pos(&html, "学派・伝統") < pos(&html, "主張")
            && pos(&html, "主張") < pos(&html, "主要概念")
            && pos(&html, "主要概念") < pos(&html, "主な関心")
            && pos(&html, "主な関心") < pos(&html, "代表的人物")
            && pos(&html, "代表的人物") < pos(&html, ">影響<"), "{html}");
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
    fn reflist_entries_carry_plain_text_url() {
        // リンクだけの出典エントリには URL そのものがプレーンテキストで併記され、
        // リンクを落とす抽出でも出典 URL がテキストとして残る
        let html = render_body_only(&ctx(),
            "本文{{cite web|url=https://www.britannica.com/biography/X|title=項目名 - Britannica}}。\n\n{{reflist}}");
        assert!(html.contains(">項目名 - Britannica</a>"), "{html}");
        assert!(html.contains("（https://www.britannica.com/biography/X）</li>"), "{html}");
        // URL自体が見出しのエントリは二重に付けない
        let html = render_body_only(&ctx(),
            "本文{{cite web|url=https://example.com/a}}。\n\n{{reflist}}");
        assert!(!html.contains("（example.com）"), "{html}");
        // リンクの無い脚注には付けない
        let html = render_body_only(&ctx(),
            "本文<ref>山田太郎『書名』出版社、2020年</ref>。\n\n{{reflist}}");
        assert!(html.contains("山田太郎『書名』出版社、2020年</li>"), "{html}");
    }

    #[test]
    fn provenance_listing_count_matches_reflist() {
        // 件数ガード: 出自行用一覧の件数は、描画される出典リストの
        // エントリ数と必ず一致する（名前付き脚注の再利用は1件）
        let body = "本文{{cite web|url=https://example.com/a|title=資料A}}と\
            <ref name=\"b\">資料B</ref>と<ref name=\"b\"/>と\
            {{cite web|url=https://example.com/c|title=資料C}}。\n\n{{reflist}}";
        let listing = provenance_ref_listing(body, "ja");
        assert_eq!(listing.len(), 3, "{listing:?}");
        let html = render_body_only(&ctx(), body);
        let entries = html.matches("<li id=\"cite_note-").count();
        assert_eq!(entries, 3, "{html}");
        assert_eq!(listing.len(), entries);
    }

    #[test]
    fn provenance_listing_carries_plain_url() {
        // 出自行の一覧には各エントリの URL が平文で入り、名前は
        // リンクのラベル（題名）になる
        let body = "本文{{cite web|url=https://www.pref.nagano.lg.jp/tokei/x.pdf|title=令和7年国勢調査結果|author=長野県}}。\\n\\n{{reflist}}";
        let listing = provenance_ref_listing(body, "ja");
        assert_eq!(listing.len(), 1);
        let (name, url) = &listing[0];
        assert_eq!(url.as_deref(), Some("https://www.pref.nagano.lg.jp/tokei/x.pdf"));
        assert!(name.contains("令和7年国勢調査結果"), "{name}");
        assert!(name.contains("長野県"), "{name}");
        let note = provenance_refs_note(&listing, true);
        assert!(note.contains("https://www.pref.nagano.lg.jp/tokei/x.pdf"), "{note}");
        // URL の無い脚注は名前だけ
        let body2 = "本文<ref>山田太郎『書名』出版社、2020年</ref>。\\n\\n{{reflist}}";
        let listing2 = provenance_ref_listing(body2, "ja");
        assert_eq!(listing2.len(), 1);
        assert_eq!(listing2[0].1, None);
        assert!(listing2[0].0.contains("山田太郎"), "{:?}", listing2[0]);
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
    fn efn_notelist_separated_from_reflist() {
        // efnは[注釈 1]でnotelist側、citeは[1]でreflist側に分離する
        let html = render_body_only(&ctx(),
            "本文{{efn|注釈の内容}}と主張{{cite web|title=例|url=https://example.com/}}。\n\n\
             ==注釈==\n{{notelist}}\n\n==出典==\n{{reflist}}");
        assert!(html.contains("[注釈 1]"), "{html}");
        assert!(html.contains(">[1]</a>"), "{html}");
        assert!(html.contains("data-ref-group=\"注釈\""), "{html}");
        assert!(html.contains("data-ref-group=\"\""), "{html}");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("注釈の内容") < pos("mw-headline\">出典</span>"), "{html}");
        assert!(pos("mw-headline\">出典</span>") < pos("example.com"), "{html}");
        // efn2=[注 1]、efn-la=[a]、name再利用は同一番号
        let html = render_body_only(&ctx(),
            "A{{efn2|注の内容}}B{{efn-la|英字注}}C{{efn|説明|name=x}}D{{efn|name=x}}\n\n\
             {{notelist2}}\n\n{{notelist-la}}\n\n{{notelist}}");
        assert!(html.contains("[注 1]"), "{html}");
        assert!(html.contains("[a]"), "{html}");
        assert_eq!(html.matches("[注釈 1]").count(), 3, "{html}");
        assert_eq!(html.matches("説明</li>").count(), 1, "{html}");
        // efn内のsfnは通常脚注になり、notelist内から参照される
        let html = render_body_only(&ctx(),
            "本文{{efn|説明{{sfn|Smith|2009|p=2}}}}。\n\n             ==注釈==\n{{notelist}}\n\n==出典==\n{{reflist}}");
        assert!(html.contains("Smith 2009, p. 2"), "{html}");
        assert!(html.contains("[注釈 1]"), "{html}");
        // citeと<ref>が混在しても文書順に採番する
        let html = render_body_only(&ctx(),
            "先{{cite web|title=先行|url=https://example.com/a}}後<ref>後行</ref>\n\n{{reflist}}");
        let pos = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}: {html}"));
        assert!(pos("[1]</span> <a href=\"https://example.com/a\"")
            < pos("[2]</span> 後行"), "{html}");
    }

    #[test]
    fn reflist_args_columns_group_refs() {
        // 列数・列幅・group・refs=定義（未使用定義は出ない）
        let html = render_body_only(&ctx(),
            "A<ref name=\"a\"/>B<ref group=\"※\">記号注</ref>C{{efn|注釈文}}\n\n\
             {{reflist|2|refs=<ref name=\"a\">定義A</ref><ref name=\"unused\">未使用定義</ref>}}\n\n\
             {{reflist|group=※}}\n\n{{notelist|30em}}");
        assert!(html.contains("column-count:2"), "{html}");
        assert!(html.contains("column-width:30em"), "{html}");
        assert!(html.contains("[※ 1]"), "{html}");
        assert!(html.contains("[注釈 1]"), "{html}");
        assert!(html.contains("定義A"), "{html}");
        assert!(!html.contains("未使用定義"), "{html}");
        assert!(html.contains("記号注"), "{html}");
        // <references group> もグループ分離する
        let html = render_body_only(&ctx(),
            "A<ref group=\"注釈\">注の内容</ref>B<ref>出典の内容</ref>\n\n\
             <references group=\"注釈\" />\n\n{{reflist}}");
        assert!(html.contains("[注釈 1]"), "{html}");
        assert!(html.contains("data-ref-group=\"注釈\""), "{html}");
        assert!(html.contains("data-ref-group=\"\""), "{html}");
    }

    #[test]
    fn sfn_becomes_footnote() {
        // sfnは脚注化され、同一内容は統合、CITEREFへリンクする
        let html = render_body_only(&ctx(),
            "主張{{sfn|田中|佐藤|2020|p=10}}。再掲{{sfn|田中|佐藤|2020|p=10}}。\
             別頁{{sfn|田中|佐藤|2020|pp=20-21}}。\n\n\
             ==出典==\n{{reflist}}\n\n==参考文献==\n\
             *{{harvard citation|田中|佐藤|2020|title=書名|publisher=出版社}}");
        assert!(html.contains("田中・佐藤 2020, p. 10"), "{html}");
        assert!(html.contains("田中・佐藤 2020, pp. 20-21"), "{html}");
        assert!(html.contains("id=\"CITEREF田中佐藤2020\""), "{html}");
        assert_eq!(html.matches(">[1]</a>").count(), 2, "{html}");
        assert_eq!(html.matches(">[2]</a>").count(), 1, "{html}");
        // 英語版は & 区切り
        let mut en = ctx();
        en.lang = "en".into();
        let html = render_body_only(&en,
            "Claim{{sfn|Smith|Jones|2009|p=2}}.\n\n{{reflist}}");
        assert!(html.contains("Smith &amp; Jones 2009, p. 2"), "{html}");
        assert!(html.contains("[note 1]") == false, "{html}");
        let html = render_body_only(&en,
            "Text{{efn|a note}}.\n\n{{notelist}}");
        assert!(html.contains("[note 1]"), "{html}");
    }

    #[test]
    fn cs1_coins_url_status_display_etal() {
        // COinS（書籍・雑誌）
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite book|last=山田|first=太郎|title=書名|publisher=出版社|location=東京|year=2020|isbn=9784000000000|pages=10-20}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("class=\"Z3988\""), "{html}");
        assert!(html.contains("rft_val_fmt=info%3Aofi%2Ffmt%3Akev%3Amtx%3Abook"), "{html}");
        assert!(html.contains("rft.genre=book"), "{html}");
        assert!(html.contains("rft.isbn=9784000000000"), "{html}");
        assert!(html.contains("rft.spage=10"), "{html}");
        assert!(html.contains("rft.epage=20"), "{html}");
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite journal|last=Smith|title=Paper Title|journal=Journal of X|volume=3|issue=2|pages=1-9|year=2021|doi=10.1000/xyz}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("mtx%3Ajournal"), "{html}");
        assert!(html.contains("rft.genre=article"), "{html}");
        assert!(html.contains("rft.jtitle=Journal+of+X"), "{html}");
        assert!(html.contains("rft_id=info%3Adoi%2F10.1000%2Fxyz"), "{html}");
        // url-status=dead: 題名はアーカイブ、オリジナルはリンクで残る
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite web|title=題名|url=https://example.com/a|archive-url=https://web.archive.org/web/2020/https://example.com/a|archive-date=2020年1月1日|url-status=dead|access-date=2021年2月2日}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("href=\"https://web.archive.org/web/2020/https://example.com/a\""), "{html}");
        assert!(html.contains("2020年1月1日時点の"), "{html}");
        assert!(html.contains("オリジナル</a>よりアーカイブ"), "{html}");
        // url-status=unfit: オリジナルへのリンク抑制
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite web|title=題名|url=https://example.com/a|archive-url=https://web.archive.org/web/2020/https://example.com/a|archive-date=2020年1月1日|url-status=unfit}}</ref>。\n\n{{reflist}}");
        assert!(!html.contains("href=\"https://example.com/a\""), "{html}");
        // url-status=live: 題名はオリジナル、アーカイブ側リンク
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite web|title=題名|url=https://example.com/a|archive-url=https://web.archive.org/web/2020/https://example.com/a|archive-date=2020年1月1日|url-status=live}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("href=\"https://example.com/a\""), "{html}");
        assert!(html.contains("オリジナルより<a"), "{html}");
        // display-authors / name-list-style / postscript
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite book|last1=山田|last2=佐藤|last3=鈴木|last4=田中|display-authors=2|title=書名|year=2020|postscript=none}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("山田、佐藤 et al."), "{html}");
        // sfn et al.（著者4人・明示）
        let mut en = ctx();
        en.lang = "en".into();
        let html = render_body_only(&en,
            "Claim{{sfn|Smith|Jones|Brown|Lee|2020|p=5}}.\n\n{{reflist}}");
        assert!(html.contains("Smith et al. 2020, p. 5"), "{html}");
        assert!(html.contains("#CITEREFSmithJonesBrownLee2020"), "{html}");
        let html = render_body_only(&ctx(),
            "主張{{sfn|山田|佐藤|鈴木|田中|2020|p=5}}。\n\n{{reflist}}");
        assert!(html.contains("山田ほか 2020, p. 5"), "{html}");
        // ref={{sfnref|…}} アンカー
        let html = render_body_only(&ctx(),
            "主張<ref>{{cite book|last=山田|title=書名|year=2020|ref={{sfnref|山田|2020}}}}</ref>。\n\n{{reflist}}");
        assert!(html.contains("id=\"CITEREF山田2020\""), "{html}");
    }

    #[test]
    fn cs1_kind_specific_formats() {
        let cases: &[(&str, &str)] = &[
            ("{{cite encyclopedia|author=山田|title=項目|encyclopedia=事典|volume=3|publisher=出版社|year=2020|pages=10-12}}",
             "「項目」、『事典』、第3巻、出版社、2020、10-12頁"),
            ("{{cite conference|author=山田|title=論文|book-title=会議録|conference=国際会議|location=東京|publisher=学会|year=2021|pages=1-5}}",
             "「論文」、『会議録』、国際会議、東京、学会、2021、1-5頁"),
            ("{{cite thesis|author=山田|title=論文|type=博士論文|university=東京大学|year=2022}}",
             "『論文』、（博士論文）、東京大学、2022"),
            ("{{cite episode|title=始まり|series=番組|season=2|number=3|network=放送局|date=2023年1月1日|minutes=30}}",
             "「始まり」、『番組』、第2シーズン第3話、放送局、2023年1月1日、30分"),
            ("{{cite report|author=機関|title=報告書|series=調査報告|number=第5号|institution=研究所|year=2020}}",
             "『報告書』、〈調査報告〉、第5号、研究所、2020"),
            ("{{cite map|author=測量|title=地形図|scale=1:25000|publisher=地図院|year=2020}}",
             "『地形図』、（地図）、縮尺1:25000、地図院、2020"),
            ("{{cite magazine|author=山田|title=記事|magazine=週刊誌|issue=5|date=2020年1月1日|pages=10-12}}",
             "「記事」、『週刊誌』、第5号、2020年1月1日、10-12頁"),
            ("{{cite av media|author=監督|title=映画|type=映画|publisher=配給|year=2020|minutes=120}}",
             "『映画』、（映画）、配給、2020、120分"),
            ("{{cite arxiv|author=山田|title=論文|arxiv=2001.00001|year=2020}}",
             "arXiv 2001.00001"),
            ("{{cite patent|inventor=発明者|title=装置|country=日本|number=1234567|date=2020年1月1日}}",
             "日本特許1234567"),
            ("{{cite podcast|host=司会|title=回|series=番組|publisher=配信|date=2020年1月1日|minutes=45}}",
             "「回」、『番組』、配信、2020年1月1日、45分"),
            ("{{cite interview|author=対象|title=対談|interviewer=聞き手|work=雑誌|year=2020}}",
             "聞き手：聞き手"),
            ("{{cite book|author=山田|chapter=章題|title=書名|publisher=出版社|year=2020|ref=harv}}",
             "「章題」、『書名』"),
        ];
        for (body, expect) in cases {
            let html = render_body_only(&ctx(),
                &format!("主張{body}。\n\n{{{{reflist}}}}"));
            assert!(html.contains(expect), "{body}: {html}");
            assert!(!html.contains("template-missing"), "{body}: {html}");
        }
        // ref=harv は CITEREF アンカーが付く
        let html = render_body_only(&ctx(),
            "主張{{cite book|last=山田|title=書名|year=2020|ref=harv}}。\n\n{{reflist}}");
        assert!(html.contains("id=\"CITEREF山田2020\""), "{html}");
    }

    #[test]
    fn convert_ranges_fractions_options() {
        let cases: &[(&str, &str)] = &[
            ("{{convert|100|km|mi}}", "100キロメートル (62 mi)"),
            ("{{convert|100|km|mi|abbr=on}}", "100 km (62 mi)"),
            ("{{convert|100|km|mi|abbr=off}}", "100キロメートル (62マイル)"),
            ("{{convert|100|km|mi|abbr=in}}", "100 km (62マイル)"),
            ("{{convert|100|km|mi|abbr=values}}", "100 (62)"),
            ("{{convert|3|-|6|ft|m}}", "3–6フィート (0.91–1.83 m)"),
            ("{{convert|100|x|120|x|210|mm|in}}",
             "100 by 120 by 210ミリメートル (3.9 in × 4.7 in × 8.3 in)"),
            ("{{convert|1|1/2|in|cm}}", "1 1⁄2インチ (3.8 cm)"),
            ("{{convert|5+3/4|in|mm}}", "5+ 3⁄4インチ (150 mm)"),
            ("{{convert|5.56|cm|in|frac=16}}", "5.56センチメートル (2 3⁄16 in)"),
            ("{{convert|100|km|mi|sigfig=4}}", "(62.14 mi)"),
            ("{{convert|100|km|mi|2}}", "(62.14 mi)"),
            ("{{convert|100|km|mi|round=5}}", "(60 mi)"),
            ("{{convert|10|km|mi|disp=or}}", "10キロメートル または 6.2 mi"),
            ("{{convert|10|km|mi|disp=comma}}", "10キロメートル, 6.2 mi"),
            ("{{convert|10|km|mi|disp=sqbr}}", "10キロメートル [6.2 mi]"),
            ("{{convert|10|km|mi|disp=out}}", "6.2 mi"),
            ("{{convert|10|km|mi|disp=number}}", "6.2"),
            ("{{convert|10|km|mi|order=flip}}", "6.2 mi (10キロメートル)"),
            ("{{convert|10|C|F K}}", "10 °C (50 °F; 283 K)"),
            ("{{convert|1.85|m|ftin|abbr=on}}", "1.85 m (6 ft 1 in)"),
            ("{{convert|6|ft|3|in|m|2|abbr=on}}", "6 ft 3 in (1.91 m)"),
            ("{{convert|60|+/-|10|m|ft}}", "60 ± 10メートル (197 ± 33 ft)"),
            ("{{convert|2|坪|m2}}", "2坪 (6.6 m²)"),
            ("{{cvt|10|km|mi}}", "10 km (6.2 mi)"),
            ("{{convert|10|km|mi|disp=br}}", "10キロメートル<br />6.2 mi"),
            ("{{convert|10|km|mi|abbr=~}}", "10キロメートル (km) (6.2 mi)"),
            ("{{convert|12300|m2|ha|comma=off}}", "12300平方メートル (1.23 ha)"),
            ("{{convert|5.56|cm|in|frac=-16}}", "class=\"frac\""),
            ("{{convert|10|km|kg|error=変換不可}}", "変換不可"),
        ];
        for (body, expect) in cases {
            let html = render_body_only(&ctx(), &format!("値{body}。"));
            assert!(html.contains(expect), "{body}: {html}");
            assert!(!html.contains("template-missing"), "{body}: {html}");
        }
        // 英語版は英語単位名・sp=us
        let mut en = ctx();
        en.lang = "en".into();
        let html = render_body_only(&en, "{{convert|123.4|ft|m}}");
        // 入力123.4の有効数字4桁に合わせて37.61（本家形式）
        assert!(html.contains("123.4 feet (37.61 m)"), "{html}");
        let html = render_body_only(&en,
            "{{convert|1|m|ft|abbr=off|sp=us}}");
        assert!(html.contains("1 meter (3.3 feet)"), "{html}");
        let html = render_body_only(&en,
            "{{convert|3|to|6|ft|abbr=off|sp=us}}");
        assert!(html.contains("3 to 6 feet (0.91 to 1.83 meters)"), "{html}");
        let html = render_body_only(&en,
            "a {{convert|10|mi|km|adj=on}} distance");
        assert!(html.contains("10-mile (16 km)"), "{html}");
        let html = render_body_only(&en,
            "{{convert|10|mi|km|spell=in}}");
        assert!(html.contains("ten miles (16 km)"), "{html}");
    }

    #[test]
    fn convert_currency_fuel_prefix_per_units() {
        let cases: &[(&str, &str)] = &[
            ("{{convert|30|mpgus|L/100km|abbr=on}}", "30 mpg‑US (7.8 L/100 km)"),
            ("{{convert|7.8|L/100km|mpgus|abbr=on}}", "7.8 L/100 km (30 mpg‑US)"),
            ("{{convert|20|km/L|mpgus|abbr=on}}", "20 km/L (47 mpg‑US)"),
            ("{{convert|30|mpgimp|L/100km|abbr=on}}", "30 mpg‑imp (9.4 L/100 km)"),
            ("{{convert|100|cent|USD|abbr=on}}", "100¢ ($1)"),
            ("{{convert|120|$/acre|$/ha|abbr=on}}", "$120/acre ($300/ha)"),
            ("{{convert|120|$/acre|$/ha}}", "120ドル/エーカー ($300/ha)"),
            ("{{convert|5|€/kg|€/lb|abbr=on}}", "€5/kg (€2.3/lb)"),
            ("{{convert|5|MW|kW|abbr=on}}", "5 MW (5,000 kW)"),
            ("{{convert|2|Mm|km|abbr=on}}", "2 Mm (2,000 km)"),
            ("{{convert|3|km2|ha|abbr=on}}", "3 km² (300 ha)"),
            ("{{convert|1|cm3|ml|abbr=on}}", "1 cm³ (1 ml)"),
            ("{{convert|1|GiB|MB|abbr=on}}", "1 GiB (1,100 MB)"),
            ("{{convert|500|keV|MeV|abbr=on}}", "500 keV (0.5 MeV)"),
            ("{{convert|2|THz|GHz|abbr=on}}", "2 THz (2,000 GHz)"),
            ("{{convert|10|kg/m2|lb/sqft|abbr=on}}", "10 kg/m² (2 lb/sq ft)"),
            ("{{convert|100|/km2|/sqmi|abbr=on}}", "100/km² (260/sq mi)"),
            ("{{convert|230|V|kV|abbr=on}}", "230 V (0.23 kV)"),
            ("{{convert|180|deg|radian|abbr=on}}", "180° (3.1 rad)"),
            ("{{convert|60|rpm|Hz|abbr=on}}", "60 rpm (1 Hz)"),
            ("{{convert|10|C-change|F-change|abbr=on}}", "10 °C (18 °F)"),
            // 工学表記 e3/e6/e9/e12/e15（本家 engineering notation）
            ("{{convert|123.4|e3m2|e6sqft|abbr=off}}",
             "123.4千平方メートル (1.328百万平方フィート)"),
            ("{{convert|123.4|e3m2}}", "123.4千平方メートル (1.328 ×10⁶ sq ft)"),
            ("{{convert|120|e6acre}}", "120百万エーカー (490,000 km²)"),
            ("{{convert|120|e6acre|e3km2|abbr=on}}",
             "120 ×10⁶ acre (490 ×10³ km²)"),
            ("{{convert|1.2|AU|e6km+e6mi|abbr=on}}",
             "1.2 AU (180 ×10⁶ km; 110 ×10⁶ mi)"),
            ("{{convert|5|e9L|e6m3|abbr=on}}", "5 ×10⁹ L (5 ×10⁶ m³)"),
            ("{{convert|2|e12t|e9t|abbr=on}}", "2 ×10¹² t (2,000 ×10⁹ t)"),
            // disp=unit/unit2 の通貨前置記号
            ("{{convert|120|$/acre|$/ha|abbr=on|disp=unit}}", "$/acre"),
            ("{{convert|120|$/acre|$/ha|abbr=on|disp=unit2}}", "$/ha"),
            ("{{convert|5|USD|USD|abbr=on|disp=unit}}", "$"),
            ("{{convert|10|$/mi|$/km|$=€}}", "10ドル/マイル (€6.2/km)"),
        ];
        for (body, expect) in cases {
            let html = render_body_only(&ctx(), &format!("値{body}。"));
            assert!(html.contains(expect), "{body}: {html}");
        }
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
        // 都道府県Infoboxは自動入力の国行用に日本国旗候補を拾う
        let names = wanted_file_names("{{Infobox都道府県|都道府県名=北海道}}");
        assert!(names.iter().any(|n| n == "日本国旗.png"), "{names:?}");
        // 日本国別名・空引数は空枠を出さない
        let html = render_blocks(&ctx(), "{{flagicon|日本国}}");
        assert!(html.contains("Flag_of_Japan.svg"), "{html}");
        let html = render_blocks(&ctx(), "{{flagicon}}本文。");
        assert!(!html.contains("flagicon"), "{html}");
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
    // 都道府県Infoboxの国行は自動入力で {{flagicon|日本}} が注入されるため、
    // 本文に無くても日本国旗のローカル資産候補を読み込む（外部Commons依存回避）
    if body.contains("Infobox都道府県") || body.contains("基礎情報 都道府県")
        || body.contains("基礎情報都道府県") {
        for cand in flag_local_candidates("日本") {
            push(&cand, &mut out);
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
