//! 将纯文本渲染为高 DPI 圆角卡片 PNG（供 `Ctrl+2` 贴剪贴板文本与剪贴板历史「置顶贴图」使用）。

use image::RgbaImage;
use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_NORMAL,
    HGDIOBJ, OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};

pub const TEXT_CARD_MAX_LOGICAL_WIDTH: u32 = 560;
pub const TEXT_CARD_MAX_LOGICAL_HEIGHT: u32 = 720;
const TEXT_CARD_MIN_LOGICAL_WIDTH: u32 = 160;
const TEXT_CARD_MIN_LOGICAL_HEIGHT: u32 = 52;
const TEXT_CARD_MAX_CHARS: usize = 2400;

#[derive(Debug, Clone, Copy)]
struct CardPalette {
    bg: [u8; 3],
    border: [u8; 3],
    text: [u8; 3],
}

fn palette_for(dark: bool) -> CardPalette {
    if dark {
        CardPalette {
            bg: [0x16, 0x1B, 0x22],
            border: [0x30, 0x36, 0x3D],
            text: [0xE6, 0xED, 0xF3],
        }
    } else {
        CardPalette {
            bg: [0xFF, 0xFF, 0xFF],
            border: [0xD0, 0xD7, 0xDE],
            text: [0x1F, 0x23, 0x28],
        }
    }
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF((rgb[0] as u32) | ((rgb[1] as u32) << 8) | ((rgb[2] as u32) << 16))
}

/// 预处理文本：统一换行符并在超长时截断附带省略提示，防止极端大文本耗尽显存。
pub fn prepare_card_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    let count = trimmed.chars().count();
    if count <= TEXT_CARD_MAX_CHARS {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(TEXT_CARD_MAX_CHARS).collect();
        out.push_str("\n…（内容过长已截断）");
        out
    }
}

/// 将非空纯文本渲染为高 DPI 圆角卡片 PNG 字节，返回 `(png_bytes, logical_w, logical_h)`。
pub fn render_text_card_png(
    raw_text: &str,
    dark: bool,
    scale_factor: f32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let text = prepare_card_text(raw_text);
    if text.is_empty() {
        return Err("文本为空，无法生成文字贴图".into());
    }

    let scale = scale_factor.clamp(1.0, 2.5);
    let pad_x = (18.0 * scale).round() as i32;
    let pad_y = (14.0 * scale).round() as i32;
    let max_w_px = ((TEXT_CARD_MAX_LOGICAL_WIDTH as f32) * scale).round() as i32;
    let max_h_px = ((TEXT_CARD_MAX_LOGICAL_HEIGHT as f32) * scale).round() as i32;
    let min_w_px = ((TEXT_CARD_MIN_LOGICAL_WIDTH as f32) * scale).round() as i32;
    let min_h_px = ((TEXT_CARD_MIN_LOGICAL_HEIGHT as f32) * scale).round() as i32;
    let max_text_w = (max_w_px - pad_x * 2).max(64);
    let max_text_h = (max_h_px - pad_y * 2).max(24);
    let font_h = -((15.0 * scale).round() as i32).max(12);
    let corner_r = ((10.0 * scale).round() as i32).max(6);
    let palette = palette_for(dark);

    let mut wide_text: Vec<u16> = OsStr::new(&text).encode_wide().collect();
    if wide_text.is_empty() {
        return Err("文本编码为空".into());
    }
    let font_face: Vec<u16> = OsStr::new("Microsoft YaHei UI")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("创建 GDI 内存 DC 失败".into());
        }

        let font = CreateFontW(
            font_h,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            windows::core::PCWSTR(font_face.as_ptr()),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));

        let mut measure = RECT {
            left: 0,
            top: 0,
            right: max_text_w,
            bottom: 0,
        };
        let _ = DrawTextW(
            dc,
            &mut wide_text,
            &mut measure,
            DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
        );

        let text_w = (measure.right - measure.left).clamp(1, max_text_w);
        let text_h = (measure.bottom - measure.top).clamp(1, max_text_h);
        let card_w = (text_w + pad_x * 2).clamp(min_w_px, max_w_px) as u32;
        let card_h = (text_h + pad_y * 2).clamp(min_h_px, max_h_px) as u32;

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: card_w as i32,
                biHeight: -(card_h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| {
                let _ = SelectObject(dc, old_font);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteDC(dc);
                format!("创建文字贴图 DIB 失败：{e}")
            })?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(dib.0));
            let _ = SelectObject(dc, old_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(dc);
            return Err("创建文字贴图 DIB 像素指针为空".into());
        }

        let old_bmp = SelectObject(dc, HGDIOBJ(dib.0));
        let pixel_count = (card_w as usize) * (card_h as usize);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4);
        // 预先填充不透明背景色
        for px in slice.chunks_exact_mut(4) {
            px[0] = palette.bg[2];
            px[1] = palette.bg[1];
            px[2] = palette.bg[0];
            px[3] = 255;
        }

        // 绘制圆角卡片底与 1px 描边
        let brush = CreateSolidBrush(colorref(palette.bg));
        let pen = CreatePen(PS_SOLID, (1.0 * scale).round().max(1.0) as i32, colorref(palette.border));
        let old_brush = SelectObject(dc, HGDIOBJ(brush.0));
        let old_pen = SelectObject(dc, HGDIOBJ(pen.0));
        let _ = RoundRect(
            dc,
            0,
            0,
            card_w as i32,
            card_h as i32,
            corner_r * 2,
            corner_r * 2,
        );
        let _ = SelectObject(dc, old_brush);
        let _ = SelectObject(dc, old_pen);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        let _ = DeleteObject(HGDIOBJ(pen.0));

        // 绘制自动换行与末尾省略文本
        let _ = SetBkMode(dc, TRANSPARENT);
        let _ = SetTextColor(dc, colorref(palette.text));
        let mut draw_rect = RECT {
            left: pad_x,
            top: pad_y,
            right: (card_w as i32 - pad_x).max(pad_x + 1),
            bottom: (card_h as i32 - pad_y).max(pad_y + 1),
        };
        let _ = DrawTextW(
            dc,
            &mut wide_text,
            &mut draw_rect,
            DT_WORDBREAK | DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS,
        );

        // 将 BGRA 转为不透明 RGBA 并编码 PNG
        let mut rgba = vec![0u8; pixel_count * 4];
        for (dst, src) in rgba.chunks_exact_mut(4).zip(slice.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }

        let _ = SelectObject(dc, old_bmp);
        let _ = SelectObject(dc, old_font);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);

        let img = RgbaImage::from_raw(card_w, card_h, rgba)
            .ok_or_else(|| "文字贴图像素长度无效".to_string())?;
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("编码文字贴图 PNG 失败：{e}"))?;

        let logical_w = ((card_w as f32) / scale)
            .round()
            .clamp(TEXT_CARD_MIN_LOGICAL_WIDTH as f32, TEXT_CARD_MAX_LOGICAL_WIDTH as f32)
            as u32;
        let logical_h = ((card_h as f32) / scale)
            .round()
            .clamp(TEXT_CARD_MIN_LOGICAL_HEIGHT as f32, TEXT_CARD_MAX_LOGICAL_HEIGHT as f32)
            as u32;
        Ok((png.into_inner(), logical_w, logical_h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_light_and_dark_text_card_within_bounds() {
        let (png_light, lw, lh) =
            render_text_card_png("Hello DockMapper\n多行中文自动换行卡片测试", false, 1.5)
                .expect("render light card");
        assert!(!png_light.is_empty());
        assert!(lw >= TEXT_CARD_MIN_LOGICAL_WIDTH && lw <= TEXT_CARD_MAX_LOGICAL_WIDTH);
        assert!(lh >= TEXT_CARD_MIN_LOGICAL_HEIGHT && lh <= TEXT_CARD_MAX_LOGICAL_HEIGHT);
        let decoded = image::load_from_memory(&png_light).expect("valid png");
        assert!(decoded.width() > 0 && decoded.height() > 0);

        let long_text = "这是一段很长的剪贴板纯文本内容，用于测试自动换行与最大宽高限制。".repeat(80);
        let (png_dark, dw, dh) =
            render_text_card_png(&long_text, true, 1.0).expect("render dark card");
        assert!(!png_dark.is_empty());
        assert!(dw <= TEXT_CARD_MAX_LOGICAL_WIDTH);
        assert!(dh <= TEXT_CARD_MAX_LOGICAL_HEIGHT);

        assert!(render_text_card_png("   \n\t ", false, 1.0).is_err());
    }
}
