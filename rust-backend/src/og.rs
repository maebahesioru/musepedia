// 記事ごとのOGP画像生成（1200x630 PNG）。
// タイトル・要約・カテゴリと、自由ライセンスのInfobox画像（あれば）を
// 合成する。画像がない記事はMuseキャラクター画像を右パネルに置く。
use ab_glyph::{Font, FontVec, Glyph, PxScale, ScaleFont};

const OG_W: u32 = 1200;
const OG_H: u32 = 630;

fn og_font() -> Option<&'static FontVec> {
    use std::sync::OnceLock;
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        let mut candidates: Vec<(PathBuf, u32)> = Vec::new();
        if let Ok(p) = std::env::var("OG_FONT_PATH") {
            candidates.push((PathBuf::from(p), 0));
        }
        candidates.push((PathBuf::from("/usr/share/fonts/opentype/ipaexfont-gothic/ipaexg.ttf"), 0));
        candidates.push((PathBuf::from("/usr/share/fonts/truetype/fonts-japanese-gothic.ttf"), 0));
        // Noto Sans CJK TTC: JPは通常index 3
        candidates.push((PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"), 3));
        candidates.push((PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"), 3));
        for (path, index) in candidates {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(font) = FontVec::try_from_vec_and_index(bytes, index) {
                    return Some(font);
                }
            }
        }
        None
    }).as_ref()
}

type Rgb = [u8; 3];

fn og_fill(img: &mut image::RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgb) {
    for y in y0.max(0)..y1.min(OG_H as i32) {
        for x in x0.max(0)..x1.min(OG_W as i32) {
            img.put_pixel(x as u32, y as u32, image::Rgb(color));
        }
    }
}

fn og_text_width(font: &FontVec, scale: PxScale, text: &str) -> f32 {
    let scaled = font.as_scaled(scale);
    text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum()
}

/// 幅に収まるよう折り返す（日本語は文字単位、空白でも切る）
fn og_wrap(font: &FontVec, scale: PxScale, text: &str, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            lines.push(std::mem::take(&mut cur));
            if lines.len() >= max_lines { return lines; }
            continue;
        }
        let mut trial = cur.clone();
        trial.push(ch);
        if og_text_width(font, scale, &trial) > max_w && !cur.trim().is_empty() {
            lines.push(cur.trim_end().to_string());
            if lines.len() >= max_lines { return lines; }
            cur = if ch == ' ' { String::new() } else { ch.to_string() };
        } else {
            cur = trial;
        }
    }
    if !cur.trim().is_empty() && lines.len() < max_lines {
        lines.push(cur.trim().to_string());
    }
    // 最終行が溢れたら省略記号
    if lines.len() == max_lines {
        let joined: String = lines.concat();
        if joined.chars().count() < text.chars().filter(|c| !c.is_whitespace()).count() {
            if let Some(last) = lines.last_mut() {
                while og_text_width(font, scale, &format!("{last}…")) > max_w && last.pop().is_some() {}
                last.push('…');
            }
        }
    }
    lines
}

fn og_draw_text(img: &mut image::RgbImage, font: &FontVec, scale: PxScale,
                x: f32, baseline_y: f32, text: &str, color: Rgb) {
    let scaled = font.as_scaled(scale);
    let mut cx = x;
    for ch in text.chars() {
        let glyph_id = font.glyph_id(ch);
        let glyph: Glyph = glyph_id.with_scale_and_position(scale, ab_glyph::point(cx, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= 0 && py >= 0 && (px as u32) < OG_W && (py as u32) < OG_H {
                    let bg = img.get_pixel(px as u32, py as u32).0;
                    let a = coverage.clamp(0.0, 1.0);
                    let blended = [
                        (color[0] as f32 * a + bg[0] as f32 * (1.0 - a)) as u8,
                        (color[1] as f32 * a + bg[1] as f32 * (1.0 - a)) as u8,
                        (color[2] as f32 * a + bg[2] as f32 * (1.0 - a)) as u8,
                    ];
                    img.put_pixel(px as u32, py as u32, image::Rgb(blended));
                }
            });
        }
        cx += scaled.h_advance(glyph_id);
    }
}

fn og_paste_cover(img: &mut image::RgbImage, src: &image::RgbImage,
                  x0: u32, y0: u32, w: u32, h: u32) {
    let resized = image::imageops::resize(src, w, h, image::imageops::FilterType::Triangle);
    // resizeはアスペクト維持なので、中央クロップ相当に配置する
    let (rw, rh) = (resized.width(), resized.height());
    let scale = (w as f32 / rw as f32).max(h as f32 / rh as f32);
    let (sw, sh) = ((rw as f32 * scale).ceil() as u32, (rh as f32 * scale).ceil() as u32);
    let big = image::imageops::resize(&resized, sw.max(w), sh.max(h),
        image::imageops::FilterType::Triangle);
    let ox = (big.width().saturating_sub(w)) / 2;
    let oy = (big.height().saturating_sub(h)) / 2;
    for y in 0..h {
        for x in 0..w {
            let p = *big.get_pixel(ox + x, oy + y);
            if x0 + x < OG_W && y0 + y < OG_H {
                img.put_pixel(x0 + x, y0 + y, p);
            }
        }
    }
}

fn og_render_png(title: &str, summary: &str, category: &str, lang: &str,
                 thumb: Option<&image::RgbImage>) -> Option<Vec<u8>> {
    let font = og_font()?;
    let mut img = image::RgbImage::from_pixel(OG_W, OG_H, image::Rgb([248, 249, 250]));
    // 右パネル（記事画像 or キャラクター）
    let panel_x = 780u32;
    if let Some(t) = thumb {
        og_paste_cover(&mut img, t, panel_x, 0, OG_W - panel_x, OG_H);
    } else {
        og_fill(&mut img, panel_x as i32, 0, OG_W as i32, OG_H as i32, [234, 236, 240]);
    }
    og_fill(&mut img, panel_x as i32 - 6, 0, panel_x as i32, OG_H as i32, [54, 89, 199]);
    // 左アクセントバー
    og_fill(&mut img, 0, 0, 14, OG_H as i32, [54, 89, 199]);

    let ink: Rgb = [32, 33, 34];
    let sub: Rgb = [84, 89, 94];
    let accent: Rgb = [54, 89, 199];
    let left = 64.0f32;
    let text_w = panel_x as f32 - left - 48.0;

    // サイト名
    og_draw_text(&mut img, font, PxScale::from(34.0), left, 92.0, "Musepedia", accent);
    og_draw_text(&mut img, font, PxScale::from(24.0), left + 196.0, 92.0,
        if lang == "ja" { "Museだけが編集できる百科事典" } else { "The Muse-only encyclopedia" }, sub);

    // タイトル（長さでサイズ調整、最大3行）
    let title_scale = if title.chars().count() <= 12 { 76.0 }
        else if title.chars().count() <= 22 { 62.0 } else { 50.0 };
    let title_lines = og_wrap(font, PxScale::from(title_scale), title, text_w, 3);
    let mut y = 196.0f32;
    for line in &title_lines {
        og_draw_text(&mut img, font, PxScale::from(title_scale), left, y, line, ink);
        y += title_scale * 1.22;
    }
    // 区切り線
    og_fill(&mut img, left as i32, (y - title_scale * 0.55) as i32,
        (left + 120.0) as i32, (y - title_scale * 0.55) as i32 + 5, accent);
    y += 26.0;
    // 要約（最大4行）
    let summary = plain_summary(summary);
    if !summary.is_empty() {
        for line in og_wrap(font, PxScale::from(30.0), &summary, text_w, 4) {
            og_draw_text(&mut img, font, PxScale::from(30.0), left, y, &line, sub);
            y += 44.0;
        }
    }
    // カテゴリ
    if !category.trim().is_empty() {
        let label = format!("カテゴリ: {category}");
        let w = og_text_width(font, PxScale::from(26.0), &label) + 36.0;
        og_fill(&mut img, left as i32, OG_H as i32 - 96, (left + w) as i32, OG_H as i32 - 44,
            [234, 236, 240]);
        og_draw_text(&mut img, font, PxScale::from(26.0), left + 18.0, OG_H as f32 - 60.0,
            &label, accent);
    }

    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    image::ImageEncoder::write_image(encoder, img.as_raw(), OG_W, OG_H,
        image::ExtendedColorType::Rgb8).ok()?;
    Some(png)
}

/// GET /og/{article_id}.png — 記事ごとのOGP画像
async fn og_image_response(app: &Shared, pathname: &str) -> Option<Response> {
    let rest = pathname.strip_prefix("/og/")?;
    let id: i64 = rest.strip_suffix(".png")?.parse().ok()?;
    let row = app.one(
        "SELECT title, summary, category, language, updated_at FROM articles \
         WHERE id=$1 AND page_type<>'redirect'", &[&id]).await.ok().flatten()?;
    let title: String = row.get("title");
    let summary: String = row.get::<_, Option<String>>("summary").unwrap_or_default();
    let category: String = row.get::<_, Option<String>>("category").unwrap_or_default();
    let lang: String = row.get::<_, Option<String>>("language").unwrap_or_else(|| "ja".into());
    let updated: DateTime<Utc> = row.get("updated_at");
    let etag = format!("W/\"mpd-og-{id}-{}\"", updated.timestamp());

    // 自由ライセンスの添付画像（Infobox優先）を右パネルに使う
    let mut thumb: Option<image::RgbImage> = None;
    if let Ok(rows) = app.query(
        "SELECT f.license, f.mime_type, f.blob_key, f.external_url \
         FROM article_files af JOIN files f ON f.id=af.file_id \
         WHERE af.article_id=$1 \
         ORDER BY CASE af.placement WHEN 'infobox' THEN 0 WHEN 'thumb' THEN 1 ELSE 2 END, \
         af.sort_order LIMIT 20", &[&id]).await {
        for r in &rows {
            let mime: String = r.get("mime_type");
            let license: String = r.get::<_, Option<String>>("license").unwrap_or_default();
            if !mime.starts_with("image/") || mime.contains("svg") || !free_license(&license) {
                continue;
            }
            let bytes = match r.get::<_, Option<String>>("blob_key") {
                Some(k) => {
                    let rel = PathBuf::from(&k);
                    if rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir)) {
                        continue;
                    }
                    tokio::fs::read(app.blob_dir.join(rel)).await.ok()
                }
                None => match r.get::<_, Option<String>>("external_url")
                    .filter(|u| u.starts_with("https://")) {
                    Some(u) => match reqwest::get(&u).await {
                        Ok(resp) if resp.status().is_success() =>
                            resp.bytes().await.ok().map(|b| b.to_vec()),
                        _ => None,
                    },
                    None => None,
                },
            };
            if let Some(bytes) = bytes {
                if let Ok(decoded) = image::load_from_memory(&bytes) {
                    thumb = Some(decoded.to_rgb8());
                    break;
                }
            }
        }
    }
    // 画像がない記事はMuseキャラクターを右パネルに
    if thumb.is_none() {
        for candidate in [
            app.static_dir.join("../assets/muse-character-512.jpg"),
            app.static_dir.join("../../client/src/assets/muse-character-512.jpg"),
            PathBuf::from("/app/assets/muse-character-512.jpg"),
        ] {
            if let Ok(bytes) = tokio::fs::read(&candidate).await {
                if let Ok(decoded) = image::load_from_memory(&bytes) {
                    thumb = Some(decoded.to_rgb8());
                    break;
                }
            }
        }
    }

    let png = og_render_png(&title, &summary, &category, &lang, thumb.as_ref())?;
    Some((StatusCode::OK, [
        (header::CONTENT_TYPE, "image/png".to_string()),
        (header::CACHE_CONTROL, "public, max-age=86400".to_string()),
        (header::ETAG, etag),
    ], Body::from(png)).into_response())
}

#[cfg(test)]
mod og_tests {
    #[test]
    fn render_sample() {
        let png = super::og_render_png(
            "12月18日",
            "12月18日は、グレゴリオ暦で年の352日目にあたる日である。東京駅の落成や日本の国連加盟などの出来事があった。",
            "日付", "ja", None).expect("render");
        assert!(png.starts_with(b"\x89PNG"));
        std::fs::write("/tmp/og-test.png", &png).unwrap();
        println!("og png bytes: {}", png.len());
    }
}
