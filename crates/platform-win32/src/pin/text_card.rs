//! 交互式文本 / `CF_HTML` 富文本卡片渲染与逐行精准选区映射（P12）。

use super::pin_text_overlay::PinOcrBlock;
use image::RgbaImage;
use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_BOLD, FW_NORMAL,
    HGDIOBJ, OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};

pub const TEXT_CARD_MAX_LOGICAL_WIDTH: u32 = 560;
pub const TEXT_CARD_MAX_LOGICAL_HEIGHT: u32 = 720;
const TEXT_CARD_MIN_LOGICAL_WIDTH: u32 = 160;
const TEXT_CARD_MIN_LOGICAL_HEIGHT: u32 = 52;
pub const TEXT_CARD_WARN_CHARS: usize = 2048;
const TEXT_CARD_MAX_CHARS: usize = 4096;

/// 交互式文本贴图元数据（支持 `F` 切换富文本/纯文本、`Ctrl+Shift+C` 纯文本、`Ctrl+Alt+C` HTML）。
#[derive(Clone, Debug)]
pub struct TextPinMeta {
    pub plain: String,
    pub html: Option<String>,
    pub use_html: bool,
    pub dark: bool,
    pub scale_factor: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichTextLine {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub heading: bool,
    pub color: Option<[u8; 3]>,
}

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
        out.push_str("\n…（内容超过 4096 字符，已折叠预览；Ctrl+Shift+C 可复制完整原文）");
        out
    }
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn parse_inline_hex_color(tag: &str) -> Option<[u8; 3]> {
    let lower = tag.to_ascii_lowercase();
    let idx = lower.find("color:")?;
    let rest = lower[idx + 6..].trim_start();
    if let Some(hex) = rest.strip_prefix('#') {
        let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        if digits.len() == 6 {
            let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
            let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
            let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
            return Some([r, g, b]);
        }
    }
    None
}

/// 从 Windows `CF_HTML` 片段中提取带轻量样式的行列表（标题、粗体、斜体、颜色、段落与列表，P12）。
pub fn parse_cf_html_lines(raw_html: &str) -> Vec<RichTextLine> {
    let fragment = if let (Some(s), Some(e)) = (
        raw_html.find("<!--StartFragment-->"),
        raw_html.find("<!--EndFragment-->"),
    ) {
        if e > s + 20 {
            &raw_html[s + 20..e]
        } else {
            raw_html
        }
    } else {
        raw_html
    };

    let mut lines = Vec::new();
    let mut cur_text = String::new();
    let mut bold = false;
    let mut italic = false;
    let mut heading = false;
    let mut color: Option<[u8; 3]> = None;

    let flush = |lines: &mut Vec<RichTextLine>,
                 cur: &mut String,
                 bold: bool,
                 italic: bool,
                 heading: bool,
                 color: Option<[u8; 3]>| {
        let decoded = decode_html_entities(cur);
        let trimmed = decoded.trim();
        if !trimmed.is_empty() {
            lines.push(RichTextLine {
                text: trimmed.to_string(),
                bold,
                italic,
                heading,
                color,
            });
        }
        cur.clear();
    };

    let mut chars = fragment.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                tag.push(tc);
            }
            let lower = tag.trim().to_ascii_lowercase();
            let name = lower.split_whitespace().next().unwrap_or("");
            match name {
                "br" | "br/" | "/p" | "/div" | "/li" | "/tr" => {
                    flush(&mut lines, &mut cur_text, bold, italic, heading, color);
                }
                "li" => {
                    flush(&mut lines, &mut cur_text, bold, italic, heading, color);
                    cur_text.push_str("• ");
                }
                "b" | "strong" => bold = true,
                "/b" | "/strong" => bold = false,
                "i" | "em" => italic = true,
                "/i" | "/em" => italic = false,
                "h1" | "h2" | "h3" | "h4" => {
                    flush(&mut lines, &mut cur_text, bold, italic, heading, color);
                    heading = true;
                    bold = true;
                }
                "/h1" | "/h2" | "/h3" | "/h4" => {
                    flush(&mut lines, &mut cur_text, bold, italic, heading, color);
                    heading = false;
                    bold = false;
                }
                "span" | "font" | "p" | "div" => {
                    if let Some(c) = parse_inline_hex_color(&tag) {
                        color = Some(c);
                    }
                }
                "/span" | "/font" => {
                    color = None;
                }
                _ => {}
            }
        } else if ch == '\r' || ch == '\n' {
            if !cur_text.ends_with(' ') && !cur_text.is_empty() {
                cur_text.push(' ');
            }
        } else {
            cur_text.push(ch);
        }
    }
    flush(&mut lines, &mut cur_text, bold, italic, heading, color);
    lines
}

/// 渲染交互式文本 / 富文本贴图，并返回 `(png, logical_w, logical_h, selectable_blocks)`。
pub fn render_interactive_text_card(
    meta: &TextPinMeta,
) -> Result<(Vec<u8>, u32, u32, Vec<PinOcrBlock>), String> {
    let lines: Vec<RichTextLine> = if meta.use_html {
        if let Some(ref html) = meta.html {
            let parsed = parse_cf_html_lines(html);
            if parsed.is_empty() {
                prepare_card_text(&meta.plain)
                    .lines()
                    .map(|l| RichTextLine {
                        text: l.to_string(),
                        bold: false,
                        italic: false,
                        heading: false,
                        color: None,
                    })
                    .collect()
            } else {
                parsed
            }
        } else {
            prepare_card_text(&meta.plain)
                .lines()
                .map(|l| RichTextLine {
                    text: l.to_string(),
                    bold: false,
                    italic: false,
                    heading: false,
                    color: None,
                })
                .collect()
        }
    } else {
        prepare_card_text(&meta.plain)
            .lines()
            .map(|l| RichTextLine {
                text: l.to_string(),
                bold: false,
                italic: false,
                heading: false,
                color: None,
            })
            .collect()
    };

    if lines.is_empty() {
        return Err("文本为空，无法生成文字贴图".into());
    }

    let scale = meta.scale_factor.clamp(1.0, 2.5);
    let pad_x = (18.0 * scale).round() as i32;
    let pad_y = (14.0 * scale).round() as i32;
    let line_gap = (4.0 * scale).round() as i32;
    let max_w_px = ((TEXT_CARD_MAX_LOGICAL_WIDTH as f32) * scale).round() as i32;
    let max_h_px = ((TEXT_CARD_MAX_LOGICAL_HEIGHT as f32) * scale).round() as i32;
    let min_w_px = ((TEXT_CARD_MIN_LOGICAL_WIDTH as f32) * scale).round() as i32;
    let min_h_px = ((TEXT_CARD_MIN_LOGICAL_HEIGHT as f32) * scale).round() as i32;
    let max_text_w = (max_w_px - pad_x * 2).max(64);
    let max_text_h = (max_h_px - pad_y * 2).max(24);
    let corner_r = ((10.0 * scale).round() as i32).max(6);
    let palette = palette_for(meta.dark);

    let font_face: Vec<u16> = OsStr::new("Microsoft YaHei UI")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("创建 GDI 内存 DC 失败".into());
        }
        let make_font = |pt: f32, bold: bool, italic: bool| {
            CreateFontW(
                -((pt * scale).round() as i32).max(12),
                0,
                0,
                0,
                if bold { FW_BOLD.0 } else { FW_NORMAL.0 } as i32,
                u32::from(italic),
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                windows::core::PCWSTR(font_face.as_ptr()),
            )
        };
        let f_normal = make_font(15.0, false, false);
        let f_bold = make_font(15.0, true, false);
        let f_italic = make_font(15.0, false, true);
        let f_heading = make_font(18.0, true, false);

        // 逐行测量宽高
        let mut measured: Vec<(&RichTextLine, i32, i32)> = Vec::with_capacity(lines.len());
        let mut max_line_w = 1i32;
        let mut total_h = 0i32;
        for line in &lines {
            let font = if line.heading {
                f_heading
            } else if line.bold {
                f_bold
            } else if line.italic {
                f_italic
            } else {
                f_normal
            };
            let prev = SelectObject(dc, HGDIOBJ(font.0));
            let display_str = if line.text.is_empty() { " " } else { &line.text };
            let mut wide: Vec<u16> = OsStr::new(display_str).encode_wide().collect();
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: max_text_w,
                bottom: 0,
            };
            let _ = DrawTextW(
                dc,
                &mut wide,
                &mut rc,
                DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
            );
            SelectObject(dc, prev);
            let lw = (rc.right - rc.left).clamp(1, max_text_w);
            let lh = (rc.bottom - rc.top).max((18.0 * scale).round() as i32);
            if total_h + lh > max_text_h && !measured.is_empty() {
                break;
            }
            max_line_w = max_line_w.max(lw);
            measured.push((line, lw, lh));
            total_h += lh + line_gap;
        }
        let card_w = (max_line_w + pad_x * 2).clamp(min_w_px, max_w_px) as u32;
        let card_h = (total_h.saturating_sub(line_gap) + pad_y * 2).clamp(min_h_px, max_h_px) as u32;

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: card_w as i32,
                biHeight: -(card_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(
            |e| {
                for f in [f_normal, f_bold, f_italic, f_heading] {
                    let _ = DeleteObject(HGDIOBJ(f.0));
                }
                let _ = DeleteDC(dc);
                format!("创建文字贴图 DIB 失败：{e}")
            },
        )?;
        let old_bmp = SelectObject(dc, HGDIOBJ(dib.0));
        let pixel_count = (card_w as usize) * (card_h as usize);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4);
        for px in slice.chunks_exact_mut(4) {
            px[0] = palette.bg[2];
            px[1] = palette.bg[1];
            px[2] = palette.bg[0];
            px[3] = 255;
        }

        let brush = CreateSolidBrush(colorref(palette.bg));
        let pen = CreatePen(PS_SOLID, (1.0 * scale).round().max(1.0) as i32, colorref(palette.border));
        let ob = SelectObject(dc, HGDIOBJ(brush.0));
        let op = SelectObject(dc, HGDIOBJ(pen.0));
        let _ = RoundRect(dc, 0, 0, card_w as i32, card_h as i32, corner_r * 2, corner_r * 2);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        let _ = DeleteObject(HGDIOBJ(pen.0));

        let _ = SetBkMode(dc, TRANSPARENT);
        let mut cursor_y = pad_y;
        let mut blocks = Vec::with_capacity(measured.len());
        for (line, lw, lh) in measured {
            let font = if line.heading {
                f_heading
            } else if line.bold {
                f_bold
            } else if line.italic {
                f_italic
            } else {
                f_normal
            };
            let prev = SelectObject(dc, HGDIOBJ(font.0));
            let _ = SetTextColor(dc, colorref(line.color.unwrap_or(palette.text)));
            let mut draw_rect = RECT {
                left: pad_x,
                top: cursor_y,
                right: (card_w as i32 - pad_x).max(pad_x + 1),
                bottom: (cursor_y + lh).min(card_h as i32 - pad_y),
            };
            if !line.text.is_empty() {
                let mut wide: Vec<u16> = OsStr::new(&line.text).encode_wide().collect();
                let _ = DrawTextW(
                    dc,
                    &mut wide,
                    &mut draw_rect,
                    DT_WORDBREAK | DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
                blocks.push(PinOcrBlock {
                    x: pad_x as f32,
                    y: cursor_y as f32,
                    width: lw as f32,
                    height: lh as f32,
                    text: line.text.clone(),
                });
            }
            SelectObject(dc, prev);
            cursor_y += lh + line_gap;
        }

        let mut rgba = vec![0u8; pixel_count * 4];
        for (dst, src) in rgba.chunks_exact_mut(4).zip(slice.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        for f in [f_normal, f_bold, f_italic, f_heading] {
            let _ = DeleteObject(HGDIOBJ(f.0));
        }
        let _ = DeleteDC(dc);

        let img = RgbaImage::from_raw(card_w, card_h, rgba).ok_or("文字贴图像素长度无效")?;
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
        Ok((png.into_inner(), logical_w, logical_h, blocks))
    }
}

/// 将非空纯文本渲染为高 DPI 圆角卡片 PNG 字节，返回 `(png_bytes, logical_w, logical_h)`。
pub fn render_text_card_png(
    raw_text: &str,
    dark: bool,
    scale_factor: f32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let meta = TextPinMeta {
        plain: raw_text.to_string(),
        html: None,
        use_html: false,
        dark,
        scale_factor,
    };
    let (png, lw, lh, _) = render_interactive_text_card(&meta)?;
    Ok((png, lw, lh))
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

    #[test]
    fn parses_cf_html_fragment_and_emits_selectable_blocks() {
        let html = "Version:0.9\r\n<!--StartFragment--><h2>标题</h2><p><b>粗体</b>与<span style=\"color:#EF4444\">红字</span></p><!--EndFragment-->";
        let lines = parse_cf_html_lines(html);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].heading && lines[0].text == "标题");
        assert!(lines[1].text.contains("粗体"));

        let meta = TextPinMeta {
            plain: "标题\n粗体与红字".into(),
            html: Some(html.into()),
            use_html: true,
            dark: false,
            scale_factor: 1.0,
        };
        let (png, _, _, blocks) = render_interactive_text_card(&meta).expect("render rich text");
        assert!(!png.is_empty());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "标题");
    }
}
