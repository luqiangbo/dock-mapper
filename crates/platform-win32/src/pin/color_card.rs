//! 颜色贴图卡片渲染与 7 种纯数值格式导出（P11）。

use image::RgbaImage;
use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HGDIOBJ,
    OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};

/// 颜色贴图元数据（支持右键 7+ 种纯数值一键复制）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorPinMeta {
    pub rgba: [u8; 4],
    pub raw_text: String,
}

impl ColorPinMeta {
    /// 计算 RGB -> HSV (`h: 0..360, s: 0..100, v: 0..100`)。
    pub fn to_hsv(&self) -> (u16, u8, u8) {
        let r = self.rgba[0] as f32 / 255.0;
        let g = self.rgba[1] as f32 / 255.0;
        let b = self.rgba[2] as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d < 1e-6 {
            0.0
        } else if (max - r).abs() < 1e-6 {
            60.0 * (((g - b) / d).rem_euclid(6.0))
        } else if (max - g).abs() < 1e-6 {
            60.0 * (((b - r) / d) + 2.0)
        } else {
            60.0 * (((r - g) / d) + 4.0)
        };
        let s = if max < 1e-6 { 0.0 } else { d / max };
        (h.round() as u16 % 360, (s * 100.0).round() as u8, (max * 100.0).round() as u8)
    }

    /// 计算 RGB -> HSL (`h: 0..360, s: 0..100, l: 0..100`)。
    pub fn to_hsl(&self) -> (u16, u8, u8) {
        let r = self.rgba[0] as f32 / 255.0;
        let g = self.rgba[1] as f32 / 255.0;
        let b = self.rgba[2] as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        let (h, s) = if d < 1e-6 {
            (0.0, 0.0)
        } else {
            let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
            let h = if (max - r).abs() < 1e-6 {
                60.0 * (((g - b) / d).rem_euclid(6.0))
            } else if (max - g).abs() < 1e-6 {
                60.0 * (((b - r) / d) + 2.0)
            } else {
                60.0 * (((r - g) / d) + 4.0)
            };
            (h, s)
        };
        (
            h.round() as u16 % 360,
            (s * 100.0).round().clamp(0.0, 100.0) as u8,
            (l * 100.0).round().clamp(0.0, 100.0) as u8,
        )
    }

    /// 计算 RGB -> CMYK (`0..=100`)。
    pub fn to_cmyk(&self) -> (u8, u8, u8, u8) {
        let r = self.rgba[0] as f32 / 255.0;
        let g = self.rgba[1] as f32 / 255.0;
        let b = self.rgba[2] as f32 / 255.0;
        let k = 1.0 - r.max(g).max(b);
        if k >= 0.999 {
            return (0, 0, 0, 100);
        }
        let inv = 1.0 - k;
        let c = ((1.0 - r - k) / inv * 100.0).round() as u8;
        let m = ((1.0 - g - k) / inv * 100.0).round() as u8;
        let y = ((1.0 - b - k) / inv * 100.0).round() as u8;
        (c, m, y, (k * 100.0).round() as u8)
    }

    /// 返回右键菜单 7 种纯数值格式 `(菜单标签, 复制文本)`（含 0–1 小数与 CMYK）。
    pub fn copy_formats(&self) -> Vec<(&'static str, String)> {
        let [r, g, b, a] = self.rgba;
        let (hh, hs, hv) = self.to_hsv();
        let (lh, ls, ll) = self.to_hsl();
        let (cc, cm, cy, ck) = self.to_cmyk();
        let hex_val = if a == 255 {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        };
        let rgb_val = if a == 255 {
            format!("{r}, {g}, {b}")
        } else {
            format!("{r}, {g}, {b}, {a}")
        };
        let float_val = if a == 255 {
            format!("{:.3}, {:.3}, {:.3}", r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
        } else {
            format!(
                "{:.3}, {:.3}, {:.3}, {:.3}",
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0
            )
        };
        vec![
            ("HEX", hex_val),
            ("纯 HEX", format!("{r:02X}{g:02X}{b:02X}")),
            ("RGB(A)", rgb_val),
            ("0–1 小数", float_val),
            ("HSV", format!("{hh}, {hs}%, {hv}%")),
            ("HSL", format!("{lh}, {ls}%, {ll}%")),
            ("CMYK", format!("{cc}%, {cm}%, {cy}%, {ck}%")),
        ]
    }
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF((rgb[0] as u32) | ((rgb[1] as u32) << 8) | ((rgb[2] as u32) << 16))
}

/// 将颜色贴图渲染为高 DPI 卡片 PNG（色块 + 原始文本 + HEX/RGB/HSV/HSL/CMYK 信息）。
pub fn render_color_card_png(
    meta: &ColorPinMeta,
    dark: bool,
    scale_factor: f32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let scale = scale_factor.clamp(1.0, 2.5);
    let logical_w = 276u32;
    let logical_h = 186u32;
    let card_w = (logical_w as f32 * scale).round() as u32;
    let card_h = (logical_h as f32 * scale).round() as u32;
    let pad = (12.0 * scale).round() as i32;
    let swatch_h = (64.0 * scale).round() as i32;
    let corner_r = (10.0 * scale).round() as i32;

    let bg = if dark { [0x16u8, 0x1B, 0x22] } else { [0xFFu8, 0xFF, 0xFF] };
    let border = if dark { [0x30u8, 0x36, 0x3D] } else { [0xD0u8, 0xD7, 0xDE] };
    let fg = if dark { [0xE6u8, 0xED, 0xF3] } else { [0x1Fu8, 0x23, 0x28] };
    let muted = if dark { [0x8B, 0x94, 0x9E] } else { [0x57, 0x60, 0x6A] };

    let [cr, cg, cb, ca] = meta.rgba;
    let (hh, hs, hv) = meta.to_hsv();
    let (lh, ls, ll) = meta.to_hsl();
    let (cc, cm, cy, ck) = meta.to_cmyk();
    let hex_str = if ca == 255 {
        format!("#{cr:02X}{cg:02X}{cb:02X}")
    } else {
        format!("#{cr:02X}{cg:02X}{cb:02X}{ca:02X}")
    };
    let rgb_str = if ca == 255 {
        format!("RGB({cr}, {cg}, {cb})")
    } else {
        format!("RGBA({cr}, {cg}, {cb}, {:.2})", ca as f32 / 255.0)
    };
    let lines = [
        format!("HEX  {hex_str}   ·   {}", meta.raw_text.trim()),
        format!("RGB  {rgb_str}"),
        format!("HSV  {hh}° {hs}% {hv}%   ·   HSL {lh}° {ls}% {ll}%"),
        format!("CMYK {cc}% {cm}% {cy}% {ck}%"),
    ];

    let font_face: Vec<u16> = OsStr::new("Consolas")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("创建颜色卡片 GDI DC 失败".into());
        }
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
                let _ = DeleteDC(dc);
                format!("创建颜色卡片 DIB 失败：{e}")
            },
        )?;
        let old_bmp = SelectObject(dc, HGDIOBJ(dib.0));
        let px_count = (card_w as usize) * (card_h as usize);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, px_count * 4);
        for p in slice.chunks_exact_mut(4) {
            p[0] = bg[2];
            p[1] = bg[1];
            p[2] = bg[0];
            p[3] = 255;
        }

        // 外框圆角底
        let bg_brush = CreateSolidBrush(colorref(bg));
        let border_pen = CreatePen(PS_SOLID, (1.0 * scale).round().max(1.0) as i32, colorref(border));
        let ob = SelectObject(dc, HGDIOBJ(bg_brush.0));
        let op = SelectObject(dc, HGDIOBJ(border_pen.0));
        let _ = RoundRect(dc, 0, 0, card_w as i32, card_h as i32, corner_r * 2, corner_r * 2);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));
        let _ = DeleteObject(HGDIOBJ(border_pen.0));

        // 顶部大色块（若带透明度先合成为浅棋盘格）
        let sw_l = pad;
        let sw_t = pad;
        let sw_r = card_w as i32 - pad;
        let sw_b = pad + swatch_h;
        let a_f = ca as f32 / 255.0;
        for y in sw_t..sw_b.min(card_h as i32) {
            let cy_b = ((y - sw_t) / (8.0 * scale).round().max(4.0) as i32) & 1;
            for x in sw_l..sw_r.min(card_w as i32) {
                let is_l = (((x - sw_l) / (8.0 * scale).round().max(4.0) as i32) & 1) == cy_b;
                let chk = if is_l { 240.0 } else { 205.0 };
                let inv = 1.0 - a_f;
                let r = (cr as f32 * a_f + chk * inv).round().clamp(0.0, 255.0) as u8;
                let g = (cg as f32 * a_f + chk * inv).round().clamp(0.0, 255.0) as u8;
                let b = (cb as f32 * a_f + chk * inv).round().clamp(0.0, 255.0) as u8;
                let off = ((y as usize) * (card_w as usize) + (x as usize)) * 4;
                slice[off] = b;
                slice[off + 1] = g;
                slice[off + 2] = r;
                slice[off + 3] = 255;
            }
        }

        // 文字信息行
        let title_font = CreateFontW(
            -((13.0 * scale).round() as i32),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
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
        let body_font = CreateFontW(
            -((11.5 * scale).round() as i32),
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
        let _ = SetBkMode(dc, TRANSPARENT);
        let row_h = (22.0 * scale).round() as i32;
        let start_y = sw_b + (8.0 * scale).round() as i32;
        for (i, line) in lines.iter().enumerate() {
            let f = if i == 0 { title_font } else { body_font };
            let prev_f = SelectObject(dc, HGDIOBJ(f.0));
            let _ = SetTextColor(dc, colorref(if i == 0 { fg } else { muted }));
            let mut wline: Vec<u16> = OsStr::new(line).encode_wide().collect();
            let mut rc = RECT {
                left: pad,
                top: start_y + (i as i32) * row_h,
                right: card_w as i32 - pad,
                bottom: start_y + ((i as i32) + 1) * row_h,
            };
            let _ = DrawTextW(
                dc,
                &mut wline,
                &mut rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, prev_f);
        }

        let mut rgba = vec![0u8; px_count * 4];
        for (dst, src) in rgba.chunks_exact_mut(4).zip(slice.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(body_font.0));
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(dc);

        let img = RgbaImage::from_raw(card_w, card_h, rgba).ok_or("颜色卡片像素无效")?;
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("编码颜色卡片 PNG 失败：{e}"))?;
        Ok((png.into_inner(), logical_w, logical_h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_card_formats_all_seven_spaces_and_renders_png() {
        let meta = ColorPinMeta {
            rgba: [4, 133, 247, 255],
            raw_text: "#0485F7".into(),
        };
        let fmts = meta.copy_formats();
        assert_eq!(fmts.len(), 7);
        assert_eq!(fmts[0].1, "#0485F7");
        assert_eq!(fmts[2].1, "4, 133, 247");
        let (png, w, h) = render_color_card_png(&meta, true, 1.25).expect("render color card");
        assert!(!png.is_empty());
        assert_eq!((w, h), (276, 186));
    }
}
