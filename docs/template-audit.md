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
