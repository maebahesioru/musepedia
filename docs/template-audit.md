# テンプレート本家形式化 監査メモ

2026-12-13 監査。方針: テンプレートは1から似せて作らず、日本語版Wikipediaの
実際のテンプレート形式（フィールド名・順序・表示ラベル・レイアウト）を再現する。
英語版記事では英語版Wikipediaの対応テンプレートを正とし、ja/enを混同しない。

ライセンス: Wikipediaのテンプレート形式は CC BY-SA。各テンプレートの説明
（特別:テンプレート一覧）に原典（ja.wikipedia.org の該当テンプレート）と
CC BY-SA帰属を表示する。記事本文のコピー、Wikipediaのロゴ/ワードマークは使わない。
アイコンは自前描画のシルエット（AI生成画像・AI生成アイコンは使わない）。

## 現状の全件リスト（2026-12-13 時点、HEAD 7a96db6）

組み込み展開は `client/src/App.tsx` の `renderTemplate` が担う。

| 区分 | 件数 | 実装場所 | 判定 |
| --- | ---: | --- | --- |
| Infobox型 | 75 | `INFOBOX_TYPES` | 似せた独自形式（引数名が生キー表示、順序・ラベル定義なし） |
| 告知系（ambox） | 130 | `AMBOX` | 文面は本家寄りだが引数（date/section/talk）無視、アイコンは汎用 |
| インライン保守タグ | 40 | `INLINE_TAGS` | 本家形式に近い（上付き表示） |
| エイリアス | 71行 | `TEMPLATE_ALIASES` | 英語名→日本語名の対応表 |
| switchケース | 約90種 | `renderTemplate` | Hatnote系・Convert・CS1等。Convertは限定、CS1は4種に集約 |
| テンプレート説明 | 52種→拡充対象 | `templateDocs()` | 原典・帰属表示なし |
| Template:名前空間の記事 | 0 | DB | ユーザーテンプレート展開機構はあるが記事なし |

本番記事での使用実態（2026-12-13、記事1,221件）:
cite web 1,099 / reflist 1,099 / hatnote 1,054 / 汎用Infobox 620 /
Timeline 332 / see also 317 / Location map 167 / Graph 161 /
Infobox料理 60 / Infobox人物 50 / Infobox都道府県 47 / Infobox食品 37 /
Infobox生物 37 / Infobox動物 35 / Infobox天体 33 / Infobox楽器 22 /
Infobox国 20 / Infobox市区町村 20 / Infobox戦争 18 / Infobox書籍 17 /
Infobox植物 16 / Infobox川 12 / Infobox化学物質 12 / その他少数。
使用されているテンプレート名は37種のみ。

## 問題点（監査確認済み）

- Infobox引数名が生キー（birth_date等）で表示。ラベル変換・順序・書式なし。
  child/subbox、複数画像、caption/alt/imagesizeの細部なし。
- 戦争Infoboxが「期間/場所/結果/交戦勢力/指揮官/戦力/損害」の素朴な行。
  本家 {{Infobox military conflict}}（ja版にも存在）は conflict/partof/
  image/caption/date/place/result/combatant1/combatant2/commander1/
  commander2/strength1/strength2/casualties1/casualties2 等の正式
  フィールド＋交戦勢力・指揮官・戦力・損害の2列対比レイアウト。
- Navbox: subgroup/collapsible/listclass/even-odd/image/navbar
  「表・話・編・歴」不足（「表示・編集」のみ、リンク先固定）。
- Convert極端に限定（温度+14組）。範囲・分数・abbr・disp・sigfigなし。
- CS1は4種に集約、種別固有書式なし。要出典等の告知は引数無視。
  Stub種別版なし＋自動スタブ二重。__DISAMBIG__なし。
  succession box、marriage、ライセンス系（PD-*/CC-BY-SA/GFDL/self）、
  姉妹プロジェクト系、flagcountry、party color、election box欠落。
  Authority controlがリンクにならない。
- 帽子（Hatnote）がInfoboxの後など冒頭先頭にない記事が多い
  （例: 釣り・中国・大豆・周期律はInfobox→hatnoteの順）。
- ポータル一覧に運営系カテゴリ「Musepediaの方針」が混入し、配下件数が
  記事総数を超える（学問2,054 > 1,221）。原因は配下件数を子カテゴリの
  ページ数の単純合計で数え、複数カテゴリ所属記事を重複計上していたこと。
  Portal:名前空間とMusepedia:名前空間（運営）の取り違えも一因。

## 本家形式化の対応表（今回バッチ）

| 本家（ja.wikipedia.org） | Musepedia側 | 状態 |
| --- | --- | --- |
| Template:Infobox military conflict | Infobox戦争/Infobox戦闘/Infobox軍事紛争 | 正式フィールド＋2列対比、旧形式データ自動分解 |
| Template:基礎情報 人物 ほかInfobox系 | Infobox人物・国・市区町村・生物・映画・書籍・駅・川・山等 | ラベル変換・本家順序・空欄非表示 |
| Template:Hatnote / Main / See also / About / Otheruses | hatnote/main/see also/about/otheruses | 冒頭先頭へ自動整列、アイコン付き |
| Template:Navbox | Navbox | subgroup/collapsible/navbar表・話・編・歴/image/listclass |
| Template:Cite web/book/news/journal ほかCS1 | cite web/book/news/journal/encyclopedia/conference/thesis/report/map/episode等 | 種別固有書式 |
| Template:要出典 ほか告知系 | AMBOX 130種 | date/section/talk引数、種別アイコン |
| Template:Stub / ○○-stub | Stub / *-stub | 種別版、自動スタブと二重表示しない |
| Template:Convert | convert | 単位表拡充、範囲・分数・abbr・disp・sigfig |
| Template:Succession box | succession box | 新規 |
| Template:Marriage | marriage | 新規 |
| Template:PD-self / CC-BY-SA / GFDL 等 | PD-*/CC-BY-SA/GFDL/self | 新規（ライセンス告知） |
| Template:姉妹プロジェクト | sister project links等 | 新規 |
| Template:Flagcountry / Party color / Election box | flagcountry/party color/election box | 新規 |
| Template:Authority control | Authority control | 典拠IDを外部リンク化 |
| __DISAMBIG__ | 曖昧さ回避告知 | 新規 |

## 残り（優先順位順、次バッチ）

1. Infobox全75型の本家フィールド完全定義（今回は使用頻度の高い型＋汎用
   ラベル辞書。残り型は汎用ラベル変換で表示し、型別定義は未完）。
2. 汎用Infobox 620件の記事側をジャンル別Infoboxへ移行（記事ごとに内容
   確認が必要なため一括変換しない。表示側はラベル変換で対応済み）。
3. CS1の全パラメータ検証（author-link、url-status、quote細部等）と
   ja版 {{Cite}} 系の和書/洋書分岐。
4. Navboxのchild/subgroup入れ子描画の完全再現、Sidebar系の本家形式化。
5. Convertの単位データ完全版（本家Module:Convert相当）と
   {{convert}} の全オプション（sp=us、order=flip等）。
6. 告知系130種の文面を本家と逐語照合、アイコンをCommons自由ライセンス
   画像へ置換（出典・ライセンス明記が前提）。
7. テンプレート説明を全種（約300種）へ拡充し、各説明に原典リンクと
   CC BY-SA帰属を個別表示。
8. ポータル実ページ（Portal:名前空間記事）の整備。現状はカテゴリ由来の
   自動生成ポータルで、運営カテゴリ除外と実数表示まで対応。
9. 英語版記事向けに英語版Wikipedia形式のラベル・文面を分離実装
   （現状はUI言語で切替、記事言語との完全分離は未完）。

## 今回バッチの結果（2026-12-13）

- Infobox軍事紛争: 正式フィールド＋2列対比を実装し、戦争記事18件すべてを
  記事側も正式フィールドへ変換（開始18件→変換18件、残り0件）。
  ボーア戦争は conflict/date/place/result/combatant1・2/commander1・2/
  strength1・2/casualties1・2 形式で本番確認済み。
- Infobox全般: 英語キー→本家ラベル変換、人物・国・市区町村・生物・映画・
  書籍・駅・川・山・企業の本家表示順、緯度/経度→座標統合、child/subbox/
  module、labelN/dataN、imagesize、caption/alt（alt2含む）対応。
- 帽子: 冒頭ブロックを hatnote→告知→本文 の順に自動整列（全記事対象）。
  告知の date/section/talk 引数、Stub種別版（○○-stub）、自動スタブとの
  二重表示防止、__DISAMBIG__ 対応。
- Navbox: subgroup/collapsible/listclass/evenodd/image/navbar
  「表・話・編・歴」（テンプレート名 name= 対応）。
- Convert: 単位表拡充（長さ・質量・面積・体積・速度・圧力・エネルギー・
  電力・時間・温度）、範囲・分数・abbr・disp・sigfig・精度対応。
- CS1: encyclopedia/conference/thesis/report/map/episode/AV media/
  magazine/press release/arxiv/patent/podcast/mailing list/newsgroup/
  sign/speech/interview を種別として分離し固有書式を追加。
- 欠落追加: succession box、marriage、ライセンス系（PD-*/CC-BY-SA/
  GFDL/self）、姉妹プロジェクト、flagcountry、party color、
  election box、legend、nowrap、sup/sub。Authority control を
  Wikidata/VIAF/ISNI/LCCN/GND/NDL/ORCID等へリンク化。
- ポータル: 配下件数を実数（重複なし）に修正（学問: 旧2,054→実数1,005、
  ja記事総数1,221以下）。運営系カテゴリ（Musepediaの方針等）を
  ポータル一覧とメインページのポータル欄から除外。「上位だけ表示＋
  もっと見る」は維持。運営ページは左サイドバー導線から辿れる。
- テンプレート説明: 新規分を追加し、各説明ページに原典
  （ja.wikipedia.org Template:…）とCC BY-SA帰属を表示。

## 最終監査バッチ（2026-12-13、データ品質＋残差切り分け）

開始時点: 記事1,226件（標準名前空間1,110件）・ファイル295件・HEAD eab6a1b。
終了時点: 記事1,893件（カテゴリページ589件新規含む）・ファイル319件。

### データ（本番APIで実施・検証済み）
- 汎用Infobox 622件 → 414件。ジャンル別へ208件変換
  （スポーツ競技64・国39・歴史的国家24・都市17・事件22・プログラミング言語9・
  海域7・山脈4・島4・ソフトウェア2・病気2・祭り2・山2・公園2・図書館/動物園/
  空港/言語/競技場/路線/駅/城各1）。国記事には首都フィールドを本文から補完。
  残414件は概念・学問分野・時代・文化現象等で、本家でも専用Infoboxが無い/汎用が
  妥当なもの（技術52・物理学33・数学19・自然17・文化16・日本の歴史16ほか）。
  誤変換回避のため残置し、理由分類を報告済み。
- 赤リンク 1,055種/6,843参照 → 969種/3,136参照（名前空間系偽陽性19種は
  集計除外をコード修正）。被リンク上位ハブ記事78件をオリジナル本文で新規作成
  （歴史261参照・文化239・技術156・日本149ほか）。TCP/IPはタイトル文字制限で
  作成不能のためリンク解除。残りは参照10回未満が大半（1回のみ321種）。
- 孤立記事 214件 → 4件（うち3件はリダイレクトで実質1件→導線追加済み）。
  同カテゴリ記事の関連項目から明示リンク95件編集。see also引数をリンク集計に
  含めるよう extract_links も修正。
- カテゴリ階層: 親を持つカテゴリ 82/669 → 668/669（最上位は学問のみ）。
  カテゴリページ589件新規作成、循環なし検証済み。日本の文化→日本文化へ統合（9件）。
  単独記事カテゴリは親付けで階層化し、統合は同義のもののみ実施。
- 人物Infobox写真 50/50維持。料理24件に自由ライセンス実在写真をInfobox記法内へ
  追加（Wikimedia Commons、出典・ライセンス明記）。食品・楽器・書籍・化学物質は残。
- 記事品質: 水増し定型文26,740文・重複文2,088文を除去（1,077記事編集）。
  導入部リンク→太字47件、reflist欠落5件補完、周期律は導入部を書き直し
  不適切なInfobox化学物質を除去。頻出定型文マーカーは0件化。
  ただし固有の準定型文（頻度20未満）や短くなった記事の加筆は残課題。

### コード（2026-12-13 push・Coolifyデプロイ済み）
当初はGitHub Appの書き込み権限が無く（push 403）、mainpcへも到達できなかったため
未コミットで残置されていたが、同日SSH回復後に機能別コミットでpushしデプロイした。
- Infobox新9型（スポーツ競技/プログラミング言語/歴史的国家/都市/海域/山脈/
  病気/祭り/動物園）＋表示順定義を全43型へ拡充。型総数76→85。
- 特別:必要なページの名前空間偽陽性（特別:/ヘルプ:/Musepedia:等）除外。
- MW API action=protect/block/unblock/watch/unwatch/thank/upload 追加。
- extract_links が see also/main/about 等の引数を数えるよう修正。
- テンプレート説明に新9型追加（説明総数 約74種）。
- READMEの冗談文面を是正。

### 残差（理由付き）
- Infobox全85型の本家フィールド完全定義: 使用中の43型は表示順定義済み。
  未使用型（政治家・俳優等）は定義のみで実データ検証未了。
- CS1全パラメータ、Navbox child入れ子完全再現、Convert完全版、
  告知130種の文面逐語照合とCommonsアイコン、英語版形式分離: 未完。
- 特別:通知/個人設定の本家形式、ウォッチリスト実データ、保護多段階
  （現状は単段階）、名前空間欠落分、最近の更新フィルタ: 一部未完。
- 赤リンク残969種・汎用Infobox残414件・食品/楽器等の画像: 上記の理由で残置。

## 汎用Infobox残343件の新型移行（2026-12-15）

開始時点: 本番API全件集計で汎用 `{{Infobox}}` 343件（全て日本語版）。
内訳は技術45・物理学33・数学19・地球科学15・文化14・自然14・歴史12・
日本の歴史12・気象学12・舞台芸術9・芸術8・学問8・絵画7・工芸7ほか。

### コード（push済み、デプロイは親がまとめて実施）
- 新規型を実装: Infobox時代（本家 Infobox historical era の
  location/start/end/duration/before/including/after/monarch/leaders/
  presidents/primeministers/key_events＋政権・首都・天皇・文化・終結等）、
  Infobox学問分野、Infobox自然現象、Infobox技術、Infobox文化
  （本家 Infobox art movement / dance の並びを基礎）、Infobox社会制度、
  Infobox地形（本家 Infobox landform）、Infobox施設、Infoboxメディア
  （本家 Infobox magazine / newspaper）、Infobox思想、Infoboxトンネル、
  Infobox宇宙機、Infobox医薬品、Infobox文字。
  学問分野・自然現象・技術・文化・社会制度・思想は本家に専用Infoboxが
  無い（Sidebar等が担う）ため、本家形式（見出しは記事名、フィールド順・
  ラベル定義、空欄非表示、型別色）に沿って新規定義した。
- 既存client型 Infobox自動車・航空機・船舶・橋・ダム のRust側
  フィールド順を定義。Infobox組織・学校・博物館の順序も拡充。
- 英語名エイリアス（infobox historical era 等）、KNOWN_TEMPLATES、
  client INFOBOX_TYPES（テンプレート説明へ自動反映）へ追加。
- cargo test: 新規テスト era_and_discipline_infobox_types 追加。

### データ（本番APIで実施）
- 343件全件を新型へ移行（テンプレート名のみ差し替え、フィールド・画像・
  出典・本文は保持。編集競合回避に base_version 指定）。
  内訳: 文化72・技術71・自然現象66・学問分野43・時代22・施設14・
  社会制度12・地形12・メディア6・組織4・学校3・思想3・航空機2・
  自動車2・船舶2・医薬品2・宇宙機2・トンネル1・博物館1・文字1・橋1・
  ダム1。汎用Infobox 343件 → 0件（移行対象分）。
- デプロイ前でも旧コードが未知型名を保持して汎用描画するため表示は
  崩れない（江戸時代で確認）。型別色・フィールド順はデプロイ後に反映。

## 新型9型の本家形式化（2026-12-15）

新型14型中5型（時代・地形・トンネル・医薬品・文字）の本家形式化に続き、
残る9型を本家Wikipedia（ja/en）の細分型・関連テンプレートにコード単位で
照合し、フィールド名・表示順・ラベルを可能な限り本家に寄せた。
既存記事の引数は全て順序表に後方互換として残し、記事編集は行っていない。

### 本家に細分型のみある4型（統合型として定義）
- 文化: en Infobox art movement（branch→yearsactive→location→
  majorfigures→influences→influenced）・dance（genre→signature→tempo→
  instruments→inventor→year→origin→related_dances）・music genre
  （jaも英語名。stylistic_origins様式的起源→cultural_origins文化的起源→
  instruments使用楽器→derivatives派生ジャンル→subgenres→fusiongenres）
  を統合。`infobox music genre` エイリアス追加。
- 施設: ja水族館・動物園・植物園・基礎情報テーマパーク（「施設情報」
  正式名称→専門分野→事業主体→管理運営→頭数/種数→開館→所在地→
  アクセス→公式サイト）と en venue/zoo/garden/park（owner/operator/
  capacity/opened/architect等）を統合。所在地はja順（開館の後）を優先。
  en Infobox venue は競技場と共用のため既存対応を維持し、劇場
  （infobox theatre）は施設で受ける。`水族館`/`植物園`/
  `基礎情報 テーマパーク`/`infobox garden`/`infobox amusement park`
  エイリアス追加。
- メディア: en magazine（editor→category→frequency→format→circulation→
  publisher→founder→founded→country→language→issn）・newspaper
  （jaも英語名。type→owner→publisher→chief_editor→founded→
  headquarters→circulation→ISSN）・television channel/radio stationと
  ja基礎情報雑誌（誌名が見出し、ジャンル→刊行頻度→出版社→編集長→
  ISSN→刊行期間→発行部数）を統合。所有者〜発行人は新聞・ja雑誌の順を
  優先（magazineのeditor先行とは競合）。`基礎情報 雑誌`/
  `infobox journal`/`infobox television channel`/`infobox radio station`/
  `infobox television station` エイリアス追加。
- 宇宙機: ja Template:宇宙機（所属→主製造業者→状態→目的→打上げ場所→
  打上げ機→打上げ日時→本体寸法→質量→軌道要素）と en spaceflight
  （mission_type/operator/COSPAR_ID/SATCAT/manufacturer/launch_mass/
  periapsis/inclination等）・spacecraft class・space station
  （stationが見出し、crew/launch/mass）を統合。主製造業者・質量の位置は
  ja順を優先。

### 本家に汎用専用型が無い5型（関連型に寄せた新規定義）
- 学問分野: ja/enとも専用型なし（Sidebar系が担い、en Infobox academic
  は人物用）。academicの discipline/sub_discipline/school_tradition/era
  の項目名・ラベルに寄せ、研究対象・主要概念・研究方法・代表的人物・
  関連学問は新規定義のまま。
- 自然現象: 汎用型なし、個別事象の細分型のみ。ja Template:地震
  （発生日→発生時刻→持続時間→震央→座標→震源の深さ→規模→最大震度→
  津波→地滑り→死傷者数→被害総額→被害地域）・en earthquake/flood/
  storm/tropical cyclone/wildfire/tornadoをエイリアス化し事象項目を
  追加。概念項目（主な原因→仕組み→影響→対策）は新規定義のまま。
- 技術: 汎用型なし。en electronic component（type→working_principle→
  inventor→invention_year→first_produced→first_produced_by→
  manufacturer）・computer hardware（invent-date/invent-name/designfirm/
  introduced/discontinued/cost）に寄せ、原理・用途・応用・課題は
  新規定義のまま。
- 社会制度: 汎用型なし。en Infobox legislation（long_title/citation→
  territorial_extent→administered_by→date_effective等、short_titleが
  見出し）に寄せ、目的・対象・仕組み・財源・給付・課題は新規定義のまま。
- 思想: 汎用型なし（en Infobox ideology/philosophy は実在しない）。
  人物用 philosopher の era/region/school_tradition/main_interests/
  notable_ideas/notable_works と political party の ideology/position
  に寄せ、主張・中心概念・転機・終結は新規定義のまま。

### 寄せられなかった部分と理由
- 統合型ゆえ細分型同士で表示順が競合する箇所（danceの起源・考案者位置、
  施設の所在地、メディアの編集者位置、宇宙機の主製造業者・質量・乗員
  位置）は、当初ja本家と既存記事の順を優先して統合していた。
  → 2026-12-16 解消: 細分型名（Infobox magazine/dance/theatre/
  spaceflight等・水族館・基礎情報 雑誌・宇宙機）で書かれた場合は細分型を
  保持し、統合型名（Infoboxメディア等）で書かれた場合は引数の組み合わせ
  から細分型を推定して、細分型ごとの本家順（INFOBOX_SUBTYPE_ORDER）を
  優先する。細分型順に無い引数は統合順で後段に続くため既存引数は落ちない。
  推定できない組み合わせ（細分型固有引数が無い場合）は従来の統合順のまま。
- magazineの editor_title（ラベル自体が引数値になる本家仕様）は動的
  ラベル未対応のため「編集者の肩書」行として表示していた。
  → 2026-12-16 解消: editor_title〜6がeditor〜6行のラベル自体になり、
  editorが無ければ行も出ない。ja形式の編集者の肩書、時代の
  monarch title / leader title も同様に動的ラベル化した。
- 英語版ラベル分離（英語版でenラベル表示）は既存残件のままだった。
  → 2026-12-16 解消: 英語版ではen本家ラベル上書き表＋主要日本語キーの
  訳表＋英語キーの機械変換（文頭大文字・略語大文字）で英語ラベルを出す。
  訳表に無い日本語キー（統合型の独自項目の一部等）はそのまま表示される
  ため、完全な英語化は記事側の引数名が英語形式であることが前提。
- {{hidden begin}} は単体形式のみで、対形式
  （{{hidden begin|title=…}}…{{hidden end}}）の間の内容が折りたたまれず
  表示されていた。→ 2026-12-16 解消: 対形式を <details> で囲み初期状態は
  折りたたみ、expand/expanded指定で初期展開。単体形式・{{hidden}}も互換維持。
- 記事側の移行は行っていない（既存引数を全て順序表に残し表示互換を
  維持。順序表に無い引数も末尾に出現順で表示される）。

### テスト
- 新規: culture_facility_media_spacecraft_home_fields、
  discipline_phenomenon_technology_system_thought_home_fields
- cargo test 全体: 53 passed / 0 failed / 1 ignored
- client型チェック（tsc --noEmit）通過。編集UI候補フィールドも同期。
