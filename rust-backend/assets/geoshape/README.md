# Geoshape boundaries

本家 geoshape（Wikidata QID → 境界ポリゴン）の代替として同梱する形状データ。
maps.wikimedia.org/geoshape は外部利用が承認制のため使わない。

## 出典・ライセンス

- 形状・QID対応とも Natural Earth（パブリックドメイン）
  https://www.naturalearthdata.com/
  GeoJSON 配布元: https://github.com/nvkelso/natural-earth-vector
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

## 未収録（理由）

- 公園・保護区: Natural Earth の Parks and Protected Lands は米国 NPS
  単位のみで QID キーが無く、日本の国立公園等を引けるパブリックドメイン
  データが無い（WDPA は利用制限付き）。そのため未対応。
- 市区町村など行政区画2級以下: NE admin-2 は対象国が限られ
  （主に米国郡など）QID 網羅性も無いため未対応。
- NE admin-1 のうち wikidataid の無い264件は QID で引けないため未収録。
  形状が小数2桁で潰れる極小5件（モルディブ環礁2件、マルタ3件）も未収録。
- 180度経線を跨ぐ形状（フィジー、チュコトカ等）は NE 原データ通り
  経度が跳ぶため、自動フィットが世界全体に広がる場合がある。
