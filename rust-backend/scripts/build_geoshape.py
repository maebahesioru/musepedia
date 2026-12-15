#!/usr/bin/env python3
"""geoshape 同梱データ (assets/geoshape/) の生成スクリプト。

出典: Natural Earth (パブリックドメイン) https://www.naturalearthdata.com/
  - 国境: ne_110m_admin_0_countries (1:110m)
  - 行政区画1級 (都道府県・州・省など): ne_10m_admin_1_states_provinces (1:10m)
GeoJSON 配布元: https://github.com/nvkelso/natural-earth-vector (geojson/)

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

使い方: python3 build_geoshape.py [--countries <geojson>] [--admin1 <geojson>]
  引数なしでは上記配布元からダウンロードする。
"""
import argparse
import json
import math
import sys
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


def feature_rings(geometry, tol_scale):
    rings = []
    for ring in rings_of(geometry):
        xs = [c[0] for c in ring]
        ys = [c[1] for c in ring]
        diag = math.hypot(max(xs) - min(xs), max(ys) - min(ys))
        tol = (min(0.02, diag / 40) if diag > 0 else 0.02) * tol_scale
        simplified = dp_simplify([(c[0], c[1]) for c in ring], tol)
        deduped = []
        for x, y in simplified:
            pt = (round(x, 2), round(y, 2))
            if not deduped or deduped[-1] != pt:
                deduped.append(pt)
        if len(deduped) >= 4:
            rings.append((ring_area(deduped), deduped))
    if not rings:
        return []
    rings.sort(key=lambda t: -t[0])
    return [rings[0][1]] + [r for area, r in rings[1:40]
                             if area >= rings[0][0] * 0.001]


def encode_ring(ring):
    flat = []
    px = py = 0
    for x, y in ring:
        ix, iy = round(x * 100), round(y * 100)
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


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--countries", default=BASE + "ne_110m_admin_0_countries.geojson")
    ap.add_argument("--admin1", default=BASE + "ne_10m_admin_1_states_provinces.geojson")
    args = ap.parse_args()
    country_qids = build_countries(load_geojson(args.countries))
    build_admin1(load_geojson(args.admin1), country_qids)


if __name__ == "__main__":
    main()
