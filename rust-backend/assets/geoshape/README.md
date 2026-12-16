# Geoshape boundaries

本家 geoshape（Wikidata QID → 境界ポリゴン）の代替として同梱する形状データ。
maps.wikimedia.org/geoshape は外部利用が承認制のため使わない。

## 出典・ライセンス

- Natural Earth（パブリックドメイン）https://www.naturalearthdata.com/
  GeoJSON 配布元: https://github.com/nvkelso/natural-earth-vector
  （countries / admin1 / admin2 / parks。parks の QID 対応は
  Wikidata の英語ラベル照合で作成し生成スクリプトに表を持つ）
- 日本の市区町村・区（jp_admin）: 国土交通省「国土数値情報
  （行政区域データ）」（CC BY 4.0 互換、
  https://nlftp.mlit.go.jp/ksj/gml/datalist/KsjTmplt-N03-2026.html ）
  を加工したもの。加工内容: 行政区域コードごとに分割配布する
  geolonia/japanese-admins（https://github.com/geolonia/japanese-admins ）
  の GeoJSON を、Wikidata の全国地方公共団体コード（P429）で QID に
  対応付け、Douglas-Peucker 簡略化・座標小数3桁丸め・デルタ整数
  符号化した。政令指定都市は区の形状の和集合。
- 生成スクリプト: `rust-backend/scripts/build_geoshape.py`
- 既存の国境174件は world-atlas countries-110m（Natural Earth 110m 由来、
  パブリックドメイン）から ISO コード経由で QID 対応したもの。

## 収録範囲

- `countries.json`（179件）: Natural Earth 110m 国境
  （ne_110m_admin_0_countries）。ISO コードの無い北キプロス（Q23681）・
  ソマリランド（Q34754）・コソボ（Q1246）も NE の WIKIDATAID で収録。
  形式は `{QID: [リング, ...]}`、点は `[経度, 緯度]`、小数2桁。
- `admin1.json`（4,276 QID）: Natural Earth 10m 行政区画1級
  （ne_10m_admin_1_states_provinces）。都道府県（47件全件）・州・省など。
  Douglas-Peucker 簡略化（最大誤差0.02度、1形状最大300点・40リング、
  小数2桁）。形式は容量削減のためデルタ整数符号化:
  リング = `[経度*100, 緯度*100, Δ経度*100, Δ緯度*100, ...]`。
- 以下3ファイルは同じデルタ整数符号化だが小数3桁（`*1000`）。
  読み込み優先順位は countries > admin1 > jp_admin > admin2 > parks。
- `jp_admin.json`（1,924 QID）: 日本の市区町村・東京23区・
  政令指定都市の区（2026-01-01 時点の行政区域）。政令指定都市
  本体は区の和集合のため内部境界も描かれる。簡略化は最大誤差
  0.005度、1形状最大250点（市の和集合は総点数約600点まで）。
- `admin2.json`（3,223 QID）: Natural Earth 10m 行政区画2級
  （ne_10m_admin_2_counties）。対象は米国の郡・教区・独立市など
  3,224件で、admin1 と重なるワシントンD.C.（Q61）を除く全件。
  簡略化は最大誤差0.01度、1形状最大300点。
- `parks.json`（61 QID）: Natural Earth 10m 公園・保護区
  （ne_10m_parks_and_protected_lands_area）。米国 NPS 単位
  （国立公園・国定記念物・国立保養地など）61件全件。
  簡略化は最大誤差0.005度、1形状最大400点。

## 未収録（理由）

- 日本の国立公園・国定公園など米国以外の公園・保護区: QID で引ける
  自由な形状データが無い。WDPA（Protected Planet）は利用制限付き。
  国土数値情報「自然公園地域データ」（A10）は最新が2015年度版で
  岡山県のみ非商用制限があり、2次メッシュ分割シェープファイルの
  ため未収録。OSM の boundary=protected_area + wikidata タグは
  ODbL で取得経路（Overpass）も不安定なため未収録。
- 行政区画2級以下のうち米国郡と日本の市区町村以外: Natural Earth
  admin-2 は米国以外を収録しておらず、他国分は国ごとに QID 対応
  できる公開データの確認から必要なため未収録。
- NE admin-1 のうち wikidataid の無い264件は QID で引けないため未収録。
  形状が小数2桁で潰れる極小5件（モルディブ環礁2件、マルタ3件）も未収録。
- 180度経線を跨ぐ形状（フィジー、チュコトカ等）は NE 原データ通り
  経度が跳ぶため、自動フィットが世界全体に広がる場合がある。
