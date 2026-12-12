//! Craft CPU text rendering. The legacy Win32 renderer is an explicit process-local adapter.
use image::{Pixel, Rgba, RgbaImage};
use std::sync::{Once, OnceLock};

pub struct Renderer {
    pub centered: fn(&mut RgbaImage, i32, i32, &str, f32, [u8; 4]),
    pub unicode: fn(&mut RgbaImage, i32, i32, &str, f32, &str, bool, [u8; 4], bool, Option<(i32, i32)>),
}
struct Adapter { renderer: Renderer, legacy: bool }
static ADAPTER: OnceLock<Adapter> = OnceLock::new();
static FONTS: Once = Once::new();

/// Process-local platform adapter: legacy forces native text; Craft only falls back
/// for missing or colour glyphs. The CLI selects the mode once for the process.
pub fn install(renderer: Renderer, legacy: bool) { let _ = ADAPTER.set(Adapter { renderer, legacy }); }

fn layout(text: &str, size: f32, family: &str, bold: bool) -> crate::text::TextLayout {
    FONTS.call_once(|| { crate::text::scan_system_fonts(); });
    let mut data = crate::document::TextData::new(text);
    data.style.font_family = match family.trim() {
        "" | "microsoft-yahei" | "sans" => "Microsoft YaHei UI",
        "mono" | "cascadia" => "Cascadia Mono",
        "serif" => "Georgia",
        other => other,
    }.into();
    data.style.font_size = size.max(1.) as f64;
    data.style.font_style = if bold { "Bold" } else { "Regular" }.into();
    crate::text::layout(&data, None, None)
}

fn blit(img: &mut RgbaImage, source: &RgbaImage, x: i32, y: i32) {
    for (sx, sy, pixel) in source.enumerate_pixels() {
        let (px, py) = (i64::from(x) + i64::from(sx), i64::from(y) + i64::from(sy));
        if px >= 0 && py >= 0 && px < i64::from(img.width()) && py < i64::from(img.height()) {
            img.get_pixel_mut(px as u32, py as u32).blend(pixel);
        }
    }
}

fn draw(img: &mut RgbaImage, x: i32, y: i32, text: &str, size: f32, family: &str, bold: bool, color: [u8; 4], backdrop: bool, padding: (i32, i32)) {
    if text.trim().is_empty() { return; }
    let layout = layout(text, size, family, bold);
    // Preserve Windows colour/bitmap glyphs and missing-font behaviour through the
    // platform adapter; ordinary outlines continue through Craft shaping/rasterization.
    if layout.glyphs.iter().any(|g| g.gid == 0 || g.color(1.).is_some()) {
        if let Some(adapter) = ADAPTER.get() {
            (adapter.renderer.unicode)(img, x, y, text, size, family, bold, color, backdrop, Some(padding));
            return;
        }
    }
    let width = (layout.width.ceil() as i32 + padding.0 * 2 + 2).clamp(16, 2048) as u32;
    let height = (layout.height.ceil() as i32 + padding.1 * 2 + 2).clamp(16, 512) as u32;
    let offset = crate::geometry::Affine::translate((padding.0 as f64, padding.1 as f64));
    let paths: Vec<_> = layout.glyphs.iter().map(|g| (offset * g.path(), color))
        .filter(|(path, _)| !path.elements().is_empty()).collect();
    if paths.is_empty() {
        tracing::warn!("Craft text produced no drawable glyph outlines");
        return;
    }
    let raster = match crate::raster::rgba(width, height, &paths) {
        Ok(raster) => raster,
        Err(error) => { tracing::error!(%error, "Craft text rasterization failed"); return; }
    };
    if backdrop {
        let bg = if crate::annotations::is_light_color(color) { [15, 23, 42, 185] } else { [255, 255, 255, 210] };
        blit(img, &RgbaImage::from_pixel(width, height, Rgba(bg)), x, y);
    }
    blit(img, &raster, x, y);
}

pub fn centered(img: &mut RgbaImage, x: i32, y: i32, text: &str, size: f32, color: [u8; 4]) {
    if let Some(adapter) = ADAPTER.get().filter(|adapter| adapter.legacy) { (adapter.renderer.centered)(img, x, y, text, size, color); return; }
    let metrics = layout(text, size, "Segoe UI Variable Text", true);
    draw(img, x - metrics.width.ceil() as i32 / 2 - 2, y - metrics.height.ceil() as i32 / 2 - 2,
        text, size, "Segoe UI Variable Text", true, color, false, (2, 2));
}

pub fn unicode(img: &mut RgbaImage, x: i32, y: i32, text: &str, size: f32, family: &str, bold: bool, color: [u8; 4], backdrop: bool, padding: Option<(i32, i32)>) {
    if let Some(adapter) = ADAPTER.get().filter(|adapter| adapter.legacy) { (adapter.renderer.unicode)(img, x, y, text, size, family, bold, color, backdrop, padding); return; }
    draw(img, x, y, text, size, family, bold, color, backdrop, padding.unwrap_or((2, 2)));
}
