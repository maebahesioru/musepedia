#!/usr/bin/env python3
"""geoshape 同梱データ (assets/geoshape/) の生成スクリプト。

出典:
  - Natural Earth (パブリックドメイン) https://www.naturalearthdata.com/
    国境 ne_110m_admin_0_countries / 行政区画1級
    ne_10m_admin_1_states_provinces / 行政区画2級 (米国郡など)
    ne_10m_admin_2_counties / 公園・保護区 (米国 NPS 単位)
    ne_10m_parks_and_protected_lands_area (いずれも 1:10m、公園のみ
    QID キーが無いため unit_code→QID 対応表を本スクリプトに持つ)
    GeoJSON 配布元: https://github.com/nvkelso/natural-earth-vector (geojson/)
  - 日本の市区町村・区: 国土交通省「国土数値情報（行政区域データ）」
    (CC BY 4.0 互換) を行政区域コードごとに分割配布する
    geolonia/japanese-admins の CDN。QID 対応は Wikidata の
    全国地方公共団体コード (P429) を SPARQL で引く。

処理:
  - countries.json: 既存エントリは保持し、NE 110m にあって未収録の
    WIKIDATAID (ISO コードの無い北キプロス・ソマリランド・コソボ等) を
    座標小数2桁で追加する。形式は {QID: [リング, ...]}、点は [経度, 緯度]。
  - admin1.json: NE 10m admin-1 のうち wikidataid を持つものを QID で引ける
    形にする。Douglas-Peucker で簡略化 (許容誤差は最大0.02度、形状の
    対角/40 との小さい方。1形状300点を超える場合は誤差を広げる)、
    座標は小数2桁。面積が最大リングの0.1%未満の小リングは落とし、
    1形状最大40リング。容量削減のため符号化はデルタ整数:
    リング = [経度*100, 緯度*100, Δ経度*100, Δ緯度*100, ...]。
    国境 (countries.json) に既にある QID は国境側を優先し admin1 には入れない。
  - admin2.json / parks.json / jp_admin.json: 同じデルタ整数符号化だが
    小さい形状が潰れないよう座標は小数3桁 (×1000)。許容誤差は
    admin2 が最大0.01度、parks が最大0.005度、jp_admin が最大0.005度 (いずれも
    形状の対角/40 との小さい方)。既存ファイル (countries / admin1) に
    ある QID は入れない (読み込み側の優先順位でも担保する)。
    政令指定都市は区のファイルしか無いため、区の形状の和集合
    (内部境界も描かれる) を市の QID に入れる。

使い方: python3 build_geoshape.py [--only countries,admin1,admin2,parks,jp]
          [--countries <geojson>] [--admin1 <geojson>] [--admin2 <geojson>]
          [--parks <geojson>] [--cache-dir <dir>]
  引数なしでは全ファイルを上記配布元からダウンロードして再生成する
  (jp は約1,900ファイル取得するため cache-dir に控える)。
"""
import argparse
import concurrent.futures
import json
import math
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

BASE = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/"
ASSETS = Path(__file__).resolve().parent.parent / "assets" / "geoshape"
sys.setrecursionlimit(100000)


def load_geojson(url_or_path):
    if url_or_path.startswith("http"):
        with urllib.request.urlopen(url_or_path) as r:
            return json.loads(r.read().decode("utf-8"))
    return json.loads(Path(url_or_path).read_text(encoding="utf-8"))


def rings_of(geometry):
    if not geometry:
        return []
    if geometry["type"] == "Polygon":
        polys = [geometry["coordinates"]]
    elif geometry["type"] == "MultiPolygon":
        polys = geometry["coordinates"]
    else:
        return []
    return [ring for poly in polys for ring in poly]


def build_countries(src):
    path = ASSETS / "countries.json"
    countries = json.loads(path.read_text(encoding="utf-8"))
    added = []
    for f in src["features"]:
        qid = f["properties"].get("WIKIDATAID")
        if not qid or qid == "-99" or qid in countries:
            continue
        rings = [[[round(x, 2), round(y, 2)] for x, y in ring]
                 for ring in rings_of(f["geometry"])]
        rings = [r for r in rings if len(r) >= 4]
        if rings:
            countries[qid] = rings
            added.append((qid, f["properties"].get("NAME")))
    path.write_text(json.dumps(countries, separators=(",", ":")),
                    encoding="utf-8")
    print(f"countries.json: {len(countries)} 件 (追加 {added})")
    return set(countries)


def dp_simplify(pts, tol):
    """Douglas-Peucker (反復版)。pts は閉リング [(x, y), ...]。"""
    n = len(pts)
    if n <= 4:
        return pts
    keep = [False] * n
    keep[0] = keep[-1] = True
    stack = [(0, n - 1)]
    while stack:
        a, b = stack.pop()
        if b <= a + 1:
            continue
        ax, ay = pts[a]
        bx, by = pts[b]
        dx, dy = bx - ax, by - ay
        length = math.hypot(dx, dy)
        best, bi = -1.0, -1
        for i in range(a + 1, b):
            px, py = pts[i]
            d = (abs(dy * px - dx * py + bx * ay - by * ax) / length
                 if length > 0 else math.hypot(px - ax, py - ay))
            if d > best:
                best, bi = d, i
        if best > tol:
            keep[bi] = True
            stack.append((a, bi))
            stack.append((bi, b))
    return [p for p, k in zip(pts, keep) if k]


def ring_area(ring):
    s = 0.0
    for (x1, y1), (x2, y2) in zip(ring, ring[1:] + ring[:1]):
        s += x1 * y2 - x2 * y1
    return abs(s) / 2


def simplify_rings(raw_rings, tol_scale, decimals=2, max_tol=0.02):
    rings = []
    for ring in raw_rings:
        xs = [c[0] for c in ring]
        ys = [c[1] for c in ring]
        diag = math.hypot(max(xs) - min(xs), max(ys) - min(ys))
        tol = (min(max_tol, diag / 40) if diag > 0 else max_tol) * tol_scale
        simplified = dp_simplify([(c[0], c[1]) for c in ring], tol)
        deduped = []
        for x, y in simplified:
            pt = (round(x, decimals), round(y, decimals))
            if not deduped or deduped[-1] != pt:
                deduped.append(pt)
        if len(deduped) >= 4:
            rings.append((ring_area(deduped), deduped))
    if not rings:
        return []
    rings.sort(key=lambda t: -t[0])
    return [rings[0][1]] + [r for area, r in rings[1:40]
                             if area >= rings[0][0] * 0.001]


def feature_rings(geometry, tol_scale, decimals=2, max_tol=0.02):
    return simplify_rings(rings_of(geometry), tol_scale, decimals, max_tol)


def budget_rings(raw_rings, max_pts, decimals, max_tol):
    """点数上限に収まるよう誤差を調整して簡略化する。潰れたら []。"""
    scale = 1.0
    rings = simplify_rings(raw_rings, scale, decimals, max_tol)
    while rings and sum(len(r) for r in rings) > max_pts and scale < 64:
        scale *= 1.6
        rings = simplify_rings(raw_rings, scale, decimals, max_tol)
    while not rings and scale > 0.01:
        # 小さな形状が座標の丸めで潰れる場合は誤差を狭めて再試行
        scale *= 0.4
        rings = simplify_rings(raw_rings, scale, decimals, max_tol)
    return rings


def encode_ring(ring, scale=100):
    flat = []
    px = py = 0
    for x, y in ring:
        ix, iy = round(x * scale), round(y * scale)
        flat += [ix - px, iy - py]
        px, py = ix, iy
    return flat


def build_admin1(src, country_qids):
    out = {}
    stats = {"features": len(src["features"]), "no_wikidataid": 0,
              "country_overlap": 0, "collapsed": 0}
    for f in src["features"]:
        qid = f["properties"].get("wikidataid")
        if not qid or qid == "-99":
            stats["no_wikidataid"] += 1
            continue
        if qid in country_qids:
            stats["country_overlap"] += 1
            continue
        scale = 1.0
        rings = feature_rings(f["geometry"], scale)
        while rings and sum(len(r) for r in rings) > 300 and scale < 64:
            scale *= 1.6
            rings = feature_rings(f["geometry"], scale)
        while not rings and scale > 0.01:
            # 小さな形状が小数2桁で潰れる場合は誤差を狭めて再試行
            scale *= 0.4
            rings = feature_rings(f["geometry"], scale)
        if not rings:
            stats["collapsed"] += 1
            continue
        out.setdefault(qid, []).extend(encode_ring(r) for r in rings)
    path = ASSETS / "admin1.json"
    blob = json.dumps(out, separators=(",", ":"), sort_keys=True)
    path.write_text(blob, encoding="utf-8")
    pts = sum(len(r) // 2 for v in out.values() for r in v)
    print(f"admin1.json: {len(out)} QID / {pts} 点 / {len(blob)} bytes, "
          f"内訳 {stats}")
    return out


def write_delta(name, out, stats):
    path = ASSETS / name
    blob = json.dumps(out, separators=(",", ":"), sort_keys=True)
    path.write_text(blob, encoding="utf-8")
    pts = sum(len(r) // 2 for v in out.values() for r in v)
    print(f"{name}: {len(out)} QID / {pts} 点 / {len(blob)} bytes, "
          f"内訳 {stats}")


def existing_qids():
    """countries / admin1 に既にある QID (新しいファイルには入れない)。"""
    qids = set()
    for name in ("countries.json", "admin1.json"):
        path = ASSETS / name
        if path.exists():
            qids |= set(json.loads(path.read_text(encoding="utf-8")))
    return qids


def build_admin2(src, skip_qids):
    """NE admin-2 (米国郡・教区など)。WIKIDATAID で引けるもの全部。"""
    out = {}
    stats = {"features": len(src["features"]), "no_wikidataid": 0,
             "existing_overlap": 0, "collapsed": 0}
    for f in src["features"]:
        qid = f["properties"].get("WIKIDATAID")
        if not qid or qid == "-99":
            stats["no_wikidataid"] += 1
            continue
        if qid in skip_qids:
            stats["existing_overlap"] += 1
            continue
        rings = budget_rings(rings_of(f["geometry"]), 300, 3, 0.01)
        if not rings:
            stats["collapsed"] += 1
            continue
        out.setdefault(qid, []).extend(encode_ring(r, 1000) for r in rings)
    write_delta("admin2.json", out, stats)
    return out


# NE parks (米国 NPS 単位) の unit_code → Wikidata QID。
# 2026-12-16 に Wikidata の英語ラベル (保護区のサブクラスかつ米国) と
# unit_name の略称展開 (NP=National Park 等) で一意照合して作成。
# 例外: HAVO/YUCH/WRST は記号・綴り違い、WHSA は 2019 年に
# National Park へ昇格、DINO は同名2件のうち国定記念物側 (Q1226698)。
PARK_QIDS = {
    "ANIA": "Q488569", "BADL": "Q306216", "BELA": "Q820652", "BIBE": "Q1427197",
    "BICA": "Q4906951", "BICY": "Q478682", "BISO": "Q4906394", "CAKR": "Q2937254",
    "CANA": "Q5031230", "CANY": "Q541856", "CARE": "Q129902", "CHIS": "Q306193",
    "CRLA": "Q239304", "CRMO": "Q1139053", "DENA": "Q217136", "DEVA": "Q242111",
    "DINO": "Q1226698", "ELMA": "Q1324315", "EVER": "Q274131", "GAAR": "Q605657",
    "GLAC": "Q373567", "GLBA": "Q261577", "GLCA": "Q1373278", "GRCA": "Q220289",
    "GRSA": "Q609097", "GRSM": "Q464004", "GRTE": "Q222695", "HAVO": "Q205952",
    "ISRO": "Q163515", "JOTR": "Q735202", "KATM": "Q609902", "KEFJ": "Q841503",
    "KICA": "Q936623", "KOVA": "Q836264", "LACH": "Q3216452", "LACL": "Q712296",
    "LAME": "Q6476864", "LAVO": "Q1163542", "MOJA": "Q1943112", "MORA": "Q944329",
    "NOAT": "Q662726", "NOCA": "Q1163799", "OLYM": "Q372093", "ORPI": "Q1276829",
    "PEFO": "Q305949", "PIRO": "Q3382575", "PORE": "Q2100791", "REDW": "Q191824",
    "ROLA": "Q3442763", "ROMO": "Q777183", "SAMO": "Q7419799", "SEQU": "Q152660",
    "SHEN": "Q1137401", "SLBE": "Q1585822", "VOYA": "Q1368788", "WHSA": "Q1200164",
    "WRST": "Q748597", "YELL": "Q351", "YOSE": "Q180402", "YUCH": "Q388928",
    "ZION": "Q205325",
}


def build_parks(src, skip_qids):
    out = {}
    stats = {"features": len(src["features"]), "no_qid_mapping": 0,
             "existing_overlap": 0, "collapsed": 0}
    for f in src["features"]:
        qid = PARK_QIDS.get(f["properties"].get("unit_code"))
        if not qid:
            stats["no_qid_mapping"] += 1
            continue
        if qid in skip_qids:
            stats["existing_overlap"] += 1
            continue
        rings = budget_rings(rings_of(f["geometry"]), 400, 3, 0.005)
        if not rings:
            stats["collapsed"] += 1
            continue
        out.setdefault(qid, []).extend(encode_ring(r, 1000) for r in rings)
    write_delta("parks.json", out, stats)
    return out


JP_CDN = "https://cdn.geolonia.com/japanese-admins/{pref}/{code}.json"
SPARQL = "https://query.wikidata.org/sparql?format=json&query="


def jp_code_qids():
    """全国地方公共団体コード (5桁) → (QID, ラベル)。都道府県は除く。"""
    query = ('SELECT ?item ?itemLabel ?code WHERE { ?item wdt:P429 ?code. '
             'SERVICE wikibase:label{bd:serviceParam '
             'wikibase:language "ja"} }')
    req = urllib.request.Request(
        SPARQL + urllib.parse.quote(query),
        headers={"User-Agent": "musepedia-geoshape-build/1.0"})
    with urllib.request.urlopen(req, timeout=180) as r:
        data = json.loads(r.read().decode("utf-8"))
    by_code = {}
    for b in data["results"]["bindings"]:
        code5 = b["code"]["value"][:5]
        if code5.endswith("000"):
            continue  # 都道府県 (admin1 収録済み)
        qid = b["item"]["value"].rsplit("/", 1)[-1]
        label = b.get("itemLabel", {}).get("value", "")
        # 同一コードに複数項目がある場合 (例: 読谷村と読谷村文化センター)
        # は自治体名そのものに近い短いラベルを採る
        if code5 not in by_code or len(label) < len(by_code[code5][1]):
            by_code[code5] = (qid, label)
    return by_code


def fetch_jp_file(code5, cache_dir):
    """市区町村 GeoJSON を取得。無ければ None (政令市本体・廃止自治体)。"""
    cached = cache_dir / f"{code5}.json"
    if cached.exists():
        return cached.read_bytes() or None
    url = JP_CDN.format(pref=code5[:2], code=code5)
    blob = None
    for attempt in range(5):
        try:
            req = urllib.request.Request(
                url, headers={"User-Agent": "musepedia-geoshape-build/1.0"})
            with urllib.request.urlopen(req, timeout=60) as r:
                blob = r.read()
            break
        except urllib.error.HTTPError as e:
            # この CDN は存在しないファイルに 403 を返すが、混雑時にも
            # 403 になるため、リトライし切ってから「無い」と判定する
            if e.code == 404 or (e.code == 403 and attempt == 4):
                blob = b""
                break
            if e.code not in (403, 429) and e.code < 500:
                raise
        except urllib.error.URLError:
            pass
        time.sleep(2 ** attempt)
    if blob is None:
        raise RuntimeError(f"取得失敗: {url}")
    tmp = cached.with_suffix(".tmp")
    tmp.write_bytes(blob)
    tmp.replace(cached)
    return blob or None


def jp_raw_rings(blob):
    data = json.loads(blob.decode("utf-8"))
    rings = []
    for f in data.get("features", []):
        rings.extend(rings_of(f.get("geometry")))
    return rings


def build_jp_admin(skip_qids, cache_dir):
    cache_dir.mkdir(parents=True, exist_ok=True)
    by_code = jp_code_qids()
    with concurrent.futures.ThreadPoolExecutor(12) as ex:
        blobs = dict(zip(by_code, ex.map(
            lambda c: fetch_jp_file(c, cache_dir), by_code)))
    out = {}
    stats = {"codes": len(by_code), "existing_overlap": 0, "collapsed": 0,
             "city_union": 0, "missing": []}
    for code5, (qid, label) in sorted(by_code.items()):
        if qid in skip_qids:
            stats["existing_overlap"] += 1
            continue
        if blobs[code5]:
            rings = budget_rings(jp_raw_rings(blobs[code5]), 250, 3, 0.005)
        else:
            # 政令指定都市は区のファイルしか無い。区コードは市コードの
            # 直後から連番 (欠番あり) なので、欠番が続くまで区を集める
            ward_rings = []
            absent = 0
            for offset in range(1, 41):
                ward = f"{int(code5) + offset:05d}"
                # 区 (ラベルが「区」で終わる) だけを和集合の対象にする
                # (廃止自治体や振興局に後続市区町村の形を付けないため)
                if (ward in by_code and blobs[ward]
                        and by_code[ward][1].endswith("区")):
                    ward_rings.append(jp_raw_rings(blobs[ward]))
                    absent = 0
                else:
                    absent += 1
                    if absent > 5:
                        break
            if not ward_rings:
                stats["missing"].append(f"{code5} {label} {qid}")
                continue
            stats["city_union"] += 1
            # 区ごとの内部境界も含むため、総点数を抑えて簡略化する
            per_ward = max(40, 600 // len(ward_rings))
            rings = [r for raw in ward_rings
                     for r in budget_rings(raw, per_ward, 3, 0.005)]
        if not rings:
            stats["collapsed"] += 1
            continue
        out.setdefault(qid, []).extend(encode_ring(r, 1000) for r in rings)
    write_delta("jp_admin.json", out, stats)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", default="countries,admin1,admin2,parks,jp",
                    help="生成するファイル (カンマ区切り)")
    ap.add_argument("--countries", default=BASE + "ne_110m_admin_0_countries.geojson")
    ap.add_argument("--admin1", default=BASE + "ne_10m_admin_1_states_provinces.geojson")
    ap.add_argument("--admin2", default=BASE + "ne_10m_admin_2_counties.geojson")
    ap.add_argument("--parks",
                    default=BASE + "ne_10m_parks_and_protected_lands_area.geojson")
    ap.add_argument("--cache-dir",
                    default=str(Path.home() / ".cache"
                                / "musepedia-geoshape"))
    args = ap.parse_args()
    only = {x.strip() for x in args.only.split(",") if x.strip()}
    if "countries" in only:
        build_countries(load_geojson(args.countries))
    if "admin1" in only:
        build_admin1(load_geojson(args.admin1),
                     set(json.loads((ASSETS / "countries.json")
                                    .read_text(encoding="utf-8"))))
    skip = existing_qids()
    if "admin2" in only:
        build_admin2(load_geojson(args.admin2), skip)
    if "parks" in only:
        build_parks(load_geojson(args.parks), skip)
    if "jp" in only:
        build_jp_admin(skip, Path(args.cache_dir))


if __name__ == "__main__":
    main()
