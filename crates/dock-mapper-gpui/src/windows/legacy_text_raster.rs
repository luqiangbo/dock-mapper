use image::{Pixel, Rgba, RgbaImage};
use super::annotations::is_light_color;

fn resolve_dwrite_font(family: &str) -> &str {
    match family.trim() {
        "" | "microsoft-yahei" | "sans" => "Microsoft YaHei UI",
        "mono" | "cascadia" => "Cascadia Mono",
        "serif" => "Georgia",
        other => other,
    }
}

fn rasterize_centered_text(
    img: &mut RgbaImage,
    cx: i32,
    cy: i32,
    text: &str,
    font_size: f32,
    color: [u8; 4],
) {
    if text.trim().is_empty() {
        return;
    }
    let Ok(d2d) = dock_mapper_native_win::d2d_layered::D2dContext::new() else {
        return;
    };
    let Ok(fmt) = d2d.create_text_format(
        "Segoe UI Variable Text",
        font_size,
        windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_BOLD,
        windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER,
        windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        return;
    };
    let (mw, mh) = d2d.measure_text(text, &fmt);
    let bw = (mw.ceil() as i32 + 12).clamp(16, 256);
    let bh = (mh.ceil() as i32 + 12).clamp(16, 256);
    let Ok(mut surf) = dock_mapper_native_win::d2d_layered::LayeredSurface::create(bw, bh) else {
        return;
    };
    let _ = surf.draw_only(&d2d, |d2d| {
        if let Ok(fg) = d2d.brush(
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
            color[3] as f32 / 255.0,
        ) {
            let rect = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: bw as f32,
                bottom: bh as f32,
            };
            d2d.draw_text(text, &fmt, rect, &fg);
        }
    });
    blit_premultiplied_surface(img, &mut surf, cx - bw / 2, cy - bh / 2);
}

fn rasterize_unicode_text(
    img: &mut RgbaImage,
    x: i32,
    y: i32,
    text: &str,
    font_size: f32,
    font_family: &str,
    bold: bool,
    color: [u8; 4],
    backdrop: bool,
    annotation_padding: Option<(i32, i32)>,
) {
    if text.trim().is_empty() {
        return;
    }
    let Ok(d2d) = dock_mapper_native_win::d2d_layered::D2dContext::new() else {
        return;
    };
    let weight = if bold {
        windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_BOLD
    } else {
        dock_mapper_native_win::d2d_layered::weight_semibold()
    };
    let Ok(fmt) = d2d.create_text_format(
        resolve_dwrite_font(font_family),
        font_size,
        weight,
        windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING,
        windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    ) else {
        return;
    };
    let (mw, mh) = d2d.measure_text(text, &fmt);
    let (pad_x, pad_y) = annotation_padding.unwrap_or((2,2));
    let bw = (mw.ceil() as i32 + if annotation_padding.is_some() { pad_x * 2 + 2 } else { 16 }).clamp(16, 2048);
    let bh = (mh.ceil() as i32 + if annotation_padding.is_some() { pad_y * 2 + 2 } else { 12 }).clamp(16, 512);
    if backdrop {
        let bg = if is_light_color(color) {
            Rgba([15, 23, 42, 185])
        } else {
            Rgba([255, 255, 255, 210])
        };
        let (left, top) = if annotation_padding.is_some() { (x,y) } else { (x-4,y-2) };
        fill_rect_blend(img, left, top, x + bw, y + bh, bg);
    }
    let Ok(mut surf) = dock_mapper_native_win::d2d_layered::LayeredSurface::create(bw, bh) else {
        return;
    };
    let _ = surf.draw_only(&d2d, |d2d| {
        let Ok(fg) = d2d.brush(
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
            color[3] as f32 / 255.0,
        ) else {
            return;
        };
        let Ok(shadow) = d2d.brush(0.0, 0.0, 0.0, 0.50) else {
            return;
        };
        let r_shadow = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: 3.0,
            top: 3.0,
            right: surf.width as f32,
            bottom: surf.height as f32,
        };
        let r_main = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: pad_x as f32,
            top: pad_y as f32,
            right: surf.width as f32,
            bottom: surf.height as f32,
        };
        if !backdrop && annotation_padding.is_none() {
            d2d.draw_text(text, &fmt, r_shadow, &shadow);
        }
        d2d.draw_text(text, &fmt, r_main, &fg);
    });
    blit_premultiplied_surface(img, &mut surf, x, y);
}

fn blit_premultiplied_surface(
    img: &mut RgbaImage,
    surf: &mut dock_mapper_native_win::d2d_layered::LayeredSurface,
    x: i32,
    y: i32,
) {
    let bw = surf.width;
    let bh = surf.height;
    if let Some(buf) = surf.pixels_mut() {
        for sy in 0..bh {
            for sx in 0..bw {
                let off = ((sy * bw + sx) * 4) as usize;
                let a = buf[off + 3];
                if a == 0 {
                    continue;
                }
                let af = a as f32 / 255.0;
                let r = ((buf[off + 2] as f32 / af).min(255.0)) as u8;
                let g = ((buf[off + 1] as f32 / af).min(255.0)) as u8;
                let b = ((buf[off] as f32 / af).min(255.0)) as u8;
                blend_safe(img, x + sx, y + sy, Rgba([r, g, b, a]));
            }
        }
    }
}

fn fill_rect_blend(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for y in y0.max(0)..=y1.min(h - 1) {
        for x in x0.max(0)..=x1.min(w - 1) {
            blend_safe(img, x, y, color);
        }
    }
}

fn blend_safe(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x < 0 || y < 0 || (x as u32) >= img.width() || (y as u32) >= img.height() {
        return;
    }
    // image handles straight-alpha source-over, including transparent destinations.
    img.get_pixel_mut(x as u32, y as u32).blend(&color);
}

pub fn install(legacy: bool) {
    dock_mapper_capture_engine::platform_text::install(dock_mapper_capture_engine::platform_text::Renderer { centered: rasterize_centered_text, unicode: rasterize_unicode_text }, legacy);
}
