//! 取色放大镜与颜色贴图共用的多色域换算、颜色解析与自定义模板渲染引擎。
//!
//! 兼容 PixPin 颜色格式占位符语法：
//! - `%Re` / `%Gr` / `%Bl` / `%Al`：红/绿/蓝/透明度，可选后缀：
//!   `b`（0–255 整数，默认）、`x`/`X`（两位小写/大写十六进制）、
//!   `h`/`H`（一位小写/大写十六进制）、`f`/`F`（0–1 小数，带/不带前导零）
//! - `%Hu`（色相 0–360）、`%Sb`（HSV 饱和度 0–100）、`%Va`（HSV 明度 0–100）
//! - `%Sl`（HSL 饱和度 0–100）、`%Li`（HSL 亮度 0–100）
//! - `%Cy` / `%Ma` / `%Ye` / `%Ke`（CMYK 0–100）
//! - `%LabL` / `%LabA` / `%LabB`（CIE Lab）、`%OkL` / `%OkA` / `%OkB`（Oklab）、`%OkC` / `%OkH`（Oklch）
//! - `%XyzX` / `%XyzY` / `%XyzZ`（CIE XYZ）
//! - `%Na`（最接近的 CSS 标准颜色名称）

use serde::{Deserialize, Serialize};

/// 单条可持久化的取色颜色格式条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorFormatEntry {
    pub id: String,
    pub name: String,
    pub template: String,
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
}

impl ColorFormatEntry {
    pub fn format_rgb(&self, rgb: [u8; 3]) -> String {
        format_color_template(&self.template, [rgb[0], rgb[1], rgb[2], 255])
    }

    pub fn format_rgba(&self, rgba: [u8; 4]) -> String {
        format_color_template(&self.template, rgba)
    }
}

/// PixPin 风格的内置颜色格式列表（默认启用 `#HEX` 与 `RGB`）。
pub fn default_color_formats() -> Vec<ColorFormatEntry> {
    vec![
        ColorFormatEntry {
            id: "builtin-hash-hex".into(),
            name: "#HEX".into(),
            template: "#%ReX%GrX%BlX".into(),
            enabled: true,
            builtin: true,
        },
        ColorFormatEntry {
            id: "builtin-rgb".into(),
            name: "RGB".into(),
            template: "rgb(%Re, %Gr, %Bl)".into(),
            enabled: true,
            builtin: true,
        },
        ColorFormatEntry {
            id: "builtin-hex".into(),
            name: "HEX".into(),
            template: "%Rex%Grx%Blx".into(),
            enabled: false,
            builtin: true,
        },
        ColorFormatEntry {
            id: "builtin-bgr".into(),
            name: "BGR".into(),
            template: "bgr(%Bl, %Gr, %Re)".into(),
            enabled: false,
            builtin: true,
        },
        ColorFormatEntry {
            id: "builtin-hsv".into(),
            name: "HSV".into(),
            template: "hsv(%Hu, %Sb%, %Va%)".into(),
            enabled: false,
            builtin: true,
        },
        ColorFormatEntry {
            id: "builtin-hsl".into(),
            name: "HSL".into(),
            template: "hsl(%Hu, %Sl%, %Li%)".into(),
            enabled: false,
            builtin: true,
        },
    ]
}

/// 确保格式列表非空且至少启用一条格式。
pub fn normalize_color_formats(formats: &mut Vec<ColorFormatEntry>) {
    if formats.is_empty() {
        *formats = default_color_formats();
        return;
    }
    formats.retain(|f| !f.name.trim().is_empty() && !f.template.trim().is_empty());
    if formats.is_empty() {
        *formats = default_color_formats();
        return;
    }
    if !formats.iter().any(|f| f.enabled) {
        formats[0].enabled = true;
    }
}

/// 完整色彩空间分解结果（供模板引擎与颜色贴图共用）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorComponents {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
    /// 色相 `[0, 360)`
    pub hue: f64,
    /// HSV 饱和度 `[0, 100]`
    pub hsv_s: f64,
    /// HSV 明度 `[0, 100]`
    pub hsv_v: f64,
    /// HSL 饱和度 `[0, 100]`
    pub hsl_s: f64,
    /// HSL 亮度 `[0, 100]`
    pub hsl_l: f64,
    /// CMYK `[0, 100]`
    pub cmyk: [f64; 4],
    /// CIE XYZ (D65, Y=0..100)
    pub xyz: [f64; 3],
    /// CIE Lab (D65)
    pub lab: [f64; 3],
    /// Oklab `(L, a, b)`
    pub oklab: [f64; 3],
    /// Oklch `(L, C, h_deg)`
    pub oklch: [f64; 3],
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 计算 sRGB RGBA8 的全色域分量。
pub fn decompose_rgba(rgba: [u8; 4]) -> ColorComponents {
    let rf = rgba[0] as f64 / 255.0;
    let gf = rgba[1] as f64 / 255.0;
    let bf = rgba[2] as f64 / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let hue = if delta <= 1e-9 {
        0.0
    } else if (max - rf).abs() <= 1e-9 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() <= 1e-9 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };

    let hsv_s = if max <= 1e-9 { 0.0 } else { (delta / max) * 100.0 };
    let hsv_v = max * 100.0;

    let l = (max + min) * 0.5;
    let hsl_s = if delta <= 1e-9 {
        0.0
    } else {
        (delta / (1.0 - (2.0 * l - 1.0).abs())) * 100.0
    };
    let hsl_l = l * 100.0;

    let k = 1.0 - max;
    let (c, m, y) = if k >= 1.0 - 1e-9 {
        (0.0, 0.0, 0.0)
    } else {
        (
            (1.0 - rf - k) / (1.0 - k),
            (1.0 - gf - k) / (1.0 - k),
            (1.0 - bf - k) / (1.0 - k),
        )
    };

    let lr = srgb_to_linear(rf);
    let lg = srgb_to_linear(gf);
    let lb = srgb_to_linear(bf);

    // sRGB -> CIE XYZ (D65)
    let x = (lr * 0.4124564 + lg * 0.3575761 + lb * 0.1804375) * 100.0;
    let y_xyz = (lr * 0.2126729 + lg * 0.7151522 + lb * 0.0721750) * 100.0;
    let z = (lr * 0.0193339 + lg * 0.1191920 + lb * 0.9503041) * 100.0;

    // CIE XYZ -> CIE Lab (D65 reference white)
    let f_lab = |t: f64| -> f64 {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let fx = f_lab(x / 95.047);
    let fy = f_lab(y_xyz / 100.0);
    let fz = f_lab(z / 108.883);
    let lab_l = (116.0 * fy - 16.0).max(0.0);
    let lab_a = 500.0 * (fx - fy);
    let lab_b = 200.0 * (fy - fz);

    // Linear sRGB -> Oklab -> Oklch
    let l_lms = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m_lms = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
    let s_lms = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();

    let ok_l = 0.2104542553 * l_lms + 0.7936177850 * m_lms - 0.0040720468 * s_lms;
    let ok_a = 1.9779984951 * l_lms - 2.4285922050 * m_lms + 0.4505937099 * s_lms;
    let ok_b = 0.0259040371 * l_lms + 0.7827717662 * m_lms - 0.8086757660 * s_lms;
    let ok_c = ok_a.hypot(ok_b);
    let ok_h = if ok_c <= 1e-6 {
        0.0
    } else {
        ok_b.atan2(ok_a).to_degrees().rem_euclid(360.0)
    };

    ColorComponents {
        r: rgba[0],
        g: rgba[1],
        b: rgba[2],
        a: rgba[3],
        hue: hue.rem_euclid(360.0),
        hsv_s,
        hsv_v,
        hsl_s,
        hsl_l,
        cmyk: [c * 100.0, m * 100.0, y * 100.0, k * 100.0],
        xyz: [x, y_xyz, z],
        lab: [lab_l, lab_a, lab_b],
        oklab: [ok_l, ok_a, ok_b],
        oklch: [ok_l, ok_c, ok_h],
    }
}

fn format_channel(val: u8, modifier: Option<char>) -> (String, usize) {
    match modifier {
        Some('b') => (format!("{val}"), 1),
        Some('x') => (format!("{val:02x}"), 1),
        Some('X') => (format!("{val:02X}"), 1),
        Some('h') => (format!("{:x}", val >> 4), 1),
        Some('H') => (format!("{:X}", val >> 4), 1),
        Some('f') => {
            let s = format!("{:.3}", val as f64 / 255.0);
            (trim_float_zeros(&s, false), 1)
        }
        Some('F') => {
            let s = format!("{:.3}", val as f64 / 255.0);
            (trim_float_zeros(&s, true), 1)
        }
        _ => (format!("{val}"), 0),
    }
}

fn trim_float_zeros(s: &str, strip_leading_zero: bool) -> String {
    let trimmed = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    };
    let normalized = if trimmed.is_empty() { "0" } else { trimmed };
    if strip_leading_zero {
        if let Some(rest) = normalized.strip_prefix("0.") {
            return format!(".{rest}");
        }
    }
    normalized.to_string()
}

/// 按模板渲染颜色字符串（兼容 PixPin `%Re/%Gr/%Bl/%Al/%Hu/%Sl/%Li/%Sb/%Va/%Na` 及扩展色域）。
pub fn format_color_template(template: &str, rgba: [u8; 4]) -> String {
    let c = decompose_rgba(rgba);
    let mut out = String::with_capacity(template.len() + 16);
    let bytes = template.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let rest = &template[i..];
            if let Some(token) = rest.strip_prefix("%%") {
                let _ = token;
                out.push('%');
                i += 2;
                continue;
            }
            // 先匹配长占位符（4~5 字符），再匹配 2 字符占位符
            if let Some(after) = rest.strip_prefix("%LabL") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.lab[0]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%LabA") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.lab[1]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%LabB") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.lab[2]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%XyzX") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.xyz[0]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%XyzY") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.xyz[1]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%XyzZ") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.xyz[2]));
                i += 5;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%OkL") {
                let _ = after;
                out.push_str(&format!("{:.3}", c.oklab[0]));
                i += 4;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%OkA") {
                let _ = after;
                out.push_str(&format!("{:.3}", c.oklab[1]));
                i += 4;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%OkB") {
                let _ = after;
                out.push_str(&format!("{:.3}", c.oklab[2]));
                i += 4;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%OkC") {
                let _ = after;
                out.push_str(&format!("{:.3}", c.oklch[1]));
                i += 4;
                continue;
            }
            if let Some(after) = rest.strip_prefix("%OkH") {
                let _ = after;
                out.push_str(&format!("{:.1}", c.oklch[2]));
                i += 4;
                continue;
            }

            if rest.len() >= 3 {
                let code = &rest[1..3];
                let next_mod = rest[3..].chars().next();
                match code {
                    "Re" => {
                        let (s, consumed) = format_channel(c.r, next_mod);
                        out.push_str(&s);
                        i += 3 + consumed;
                        continue;
                    }
                    "Gr" => {
                        let (s, consumed) = format_channel(c.g, next_mod);
                        out.push_str(&s);
                        i += 3 + consumed;
                        continue;
                    }
                    "Bl" => {
                        let (s, consumed) = format_channel(c.b, next_mod);
                        out.push_str(&s);
                        i += 3 + consumed;
                        continue;
                    }
                    "Al" => {
                        let (s, consumed) = format_channel(c.a, next_mod);
                        out.push_str(&s);
                        i += 3 + consumed;
                        continue;
                    }
                    "Hu" => {
                        out.push_str(&format!("{}", c.hue.round() as i32 % 360));
                        i += 3;
                        continue;
                    }
                    "Sb" => {
                        out.push_str(&format!("{}", c.hsv_s.round() as i32));
                        i += 3;
                        continue;
                    }
                    "Va" => {
                        out.push_str(&format!("{}", c.hsv_v.round() as i32));
                        i += 3;
                        continue;
                    }
                    "Sl" => {
                        out.push_str(&format!("{}", c.hsl_s.round() as i32));
                        i += 3;
                        continue;
                    }
                    "Li" => {
                        out.push_str(&format!("{}", c.hsl_l.round() as i32));
                        i += 3;
                        continue;
                    }
                    "Cy" => {
                        out.push_str(&format!("{}", c.cmyk[0].round() as i32));
                        i += 3;
                        continue;
                    }
                    "Ma" => {
                        out.push_str(&format!("{}", c.cmyk[1].round() as i32));
                        i += 3;
                        continue;
                    }
                    "Ye" => {
                        out.push_str(&format!("{}", c.cmyk[2].round() as i32));
                        i += 3;
                        continue;
                    }
                    "Ke" => {
                        out.push_str(&format!("{}", c.cmyk[3].round() as i32));
                        i += 3;
                        continue;
                    }
                    "Na" => {
                        out.push_str(nearest_css_color_name([c.r, c.g, c.b]));
                        i += 3;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        let ch = template[i..].chars().next().unwrap_or('%');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 常用 CSS 标准命名色表（用于 `%Na` 反查与颜色贴图解析）。
const CSS_NAMED_COLORS: &[(&str, [u8; 3])] = &[
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [255, 0, 0]),
    ("lime", [0, 255, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("silver", [192, 192, 192]),
    ("gray", [128, 128, 128]),
    ("maroon", [128, 0, 0]),
    ("olive", [128, 128, 0]),
    ("green", [0, 128, 0]),
    ("purple", [128, 0, 128]),
    ("teal", [0, 128, 128]),
    ("navy", [0, 0, 128]),
    ("orange", [255, 165, 0]),
    ("orangered", [255, 69, 0]),
    ("tomato", [255, 99, 71]),
    ("coral", [255, 127, 80]),
    ("salmon", [250, 128, 114]),
    ("crimson", [220, 20, 60]),
    ("firebrick", [178, 34, 34]),
    ("darkred", [139, 0, 0]),
    ("pink", [255, 192, 203]),
    ("hotpink", [255, 105, 180]),
    ("deeppink", [255, 20, 147]),
    ("gold", [255, 215, 0]),
    ("khaki", [240, 230, 140]),
    ("lavender", [230, 230, 250]),
    ("violet", [238, 130, 238]),
    ("orchid", [218, 112, 214]),
    ("indigo", [75, 0, 130]),
    ("slateblue", [106, 90, 205]),
    ("royalblue", [65, 105, 225]),
    ("dodgerblue", [30, 144, 255]),
    ("deepskyblue", [0, 191, 255]),
    ("skyblue", [135, 206, 235]),
    ("lightskyblue", [135, 206, 250]),
    ("steelblue", [70, 130, 180]),
    ("cornflowerblue", [100, 149, 237]),
    ("turquoise", [64, 224, 208]),
    ("aquamarine", [127, 255, 212]),
    ("springgreen", [0, 255, 127]),
    ("mediumseagreen", [60, 179, 113]),
    ("seagreen", [46, 139, 87]),
    ("forestgreen", [34, 139, 34]),
    ("limegreen", [50, 205, 50]),
    ("yellowgreen", [154, 205, 50]),
    ("chocolate", [210, 105, 30]),
    ("sienna", [160, 82, 45]),
    ("brown", [165, 42, 42]),
    ("peru", [205, 133, 63]),
    ("tan", [210, 180, 140]),
    ("beige", [245, 245, 220]),
    ("ivory", [255, 255, 240]),
    ("snow", [255, 250, 250]),
    ("whitesmoke", [245, 245, 245]),
    ("lightgray", [211, 211, 211]),
    ("darkgray", [169, 169, 169]),
    ("dimgray", [105, 105, 105]),
    ("slategray", [112, 128, 144]),
    ("darkslategray", [47, 79, 79]),
];

pub fn nearest_css_color_name(rgb: [u8; 3]) -> &'static str {
    let mut best_name = "black";
    let mut best_dist = u32::MAX;
    for &(name, c) in CSS_NAMED_COLORS {
        let dr = rgb[0] as i32 - c[0] as i32;
        let dg = rgb[1] as i32 - c[1] as i32;
        let db = rgb[2] as i32 - c[2] as i32;
        let dist = (dr * dr + dg * dg + db * db) as u32;
        if dist < best_dist {
            best_dist = dist;
            best_name = name;
            if dist == 0 {
                break;
            }
        }
    }
    best_name
}

/// 解析常见颜色字符串（HEX / `#RGB` / `rgb()` / `rgba()` / `hsl()` / CSS 颜色名 / 逗号分隔数值）。
pub fn parse_color_text(raw: &str) -> Option<[u8; 4]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();

    // 1. #RGB / #RGBA / #RRGGBB / #RRGGBBAA
    if let Some(hex) = lower.strip_prefix('#') {
        return parse_hex_digits(hex);
    }

    // 2. CSS 命名色
    if let Some((_, rgb)) = CSS_NAMED_COLORS.iter().find(|&&(name, _)| name == lower) {
        return Some([rgb[0], rgb[1], rgb[2], 255]);
    }

    // 3. rgb(...) / rgba(...)
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_rgb_tuple(inner);
    }

    // 4. hsl(...) / hsla(...)
    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_hsl_tuple(inner);
    }

    // 5. 逗号分隔 3 或 4 个 0..255 数值（如 `4,133,247` 或 `4, 133, 247, 128`）
    if lower.contains(',') && !lower.contains('(') {
        let parts: Vec<&str> = lower.split(',').map(str::trim).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r: u8 = parts[0].parse().ok()?;
            let g: u8 = parts[1].parse().ok()?;
            let b: u8 = parts[2].parse().ok()?;
            let a: u8 = if parts.len() == 4 {
                parts[3].parse().ok()?
            } else {
                255
            };
            return Some([r, g, b, a]);
        }
    }

    None
}

fn parse_hex_digits(hex: &str) -> Option<[u8; 4]> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some([r, g, b, 255])
        }
        4 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            let a = u8::from_str_radix(&hex[3..4], 16).ok()? * 17;
            Some([r, g, b, a])
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some([r, g, b, a])
        }
        _ => None,
    }
}

fn parse_rgb_tuple(inner: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let r: u8 = parts[0].parse().ok()?;
    let g: u8 = parts[1].parse().ok()?;
    let b: u8 = parts[2].parse().ok()?;
    let a = if parts.len() == 4 {
        let af: f64 = parts[3].parse().ok()?;
        if !af.is_finite() {
            return None;
        }
        if af <= 1.0 {
            (af.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            af.clamp(0.0, 255.0).round() as u8
        }
    } else {
        255
    };
    Some([r, g, b, a])
}

fn parse_hsl_tuple(inner: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let h: f64 = parts[0].trim_end_matches("deg").trim().parse().ok()?;
    let s: f64 = parts[1].strip_suffix('%')?.trim().parse().ok()?;
    let l: f64 = parts[2].strip_suffix('%')?.trim().parse().ok()?;
    if !h.is_finite() || !s.is_finite() || !l.is_finite() {
        return None;
    }
    let h = h.rem_euclid(360.0);
    let s = (s / 100.0).clamp(0.0, 1.0);
    let l = (l / 100.0).clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let a = if parts.len() == 4 {
        let af: f64 = parts[3].parse().ok()?;
        (af.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        255
    };
    Some([
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        a,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_builtin_and_custom_templates_accurately() {
        let rgb = [4, 133, 247];
        assert_eq!(
            format_color_template("rgb(%Re, %Gr, %Bl)", [rgb[0], rgb[1], rgb[2], 255]),
            "rgb(4, 133, 247)"
        );
        assert_eq!(
            format_color_template("#%Rex%Grx%Blx", [rgb[0], rgb[1], rgb[2], 255]),
            "#0485f7"
        );
        assert_eq!(
            format_color_template(
                "--brand: #%ReX%GrX%BlX;",
                [rgb[0], rgb[1], rgb[2], 255]
            ),
            "--brand: #0485F7;"
        );
        assert_eq!(
            format_color_template("hsv(%Hu, %Sb%, %Va%)", [rgb[0], rgb[1], rgb[2], 255]),
            "hsv(208, 98%, 97%)"
        );
        assert_eq!(
            format_color_template("hsl(%Hu, %Sl%, %Li%)", [rgb[0], rgb[1], rgb[2], 255]),
            "hsl(208, 97%, 49%)"
        );
        assert_eq!(
            format_color_template("%Ref,%GrF,%Blh,%BlH", [0, 128, 255, 255]),
            "0,.502,f,F"
        );
        assert_eq!(
            format_color_template("%Na", [255, 0, 0, 255]),
            "red"
        );
    }

    #[test]
    fn parses_hex_css_and_comma_colors() {
        assert_eq!(parse_color_text("#0485F7"), Some([4, 133, 247, 255]));
        assert_eq!(parse_color_text("#08F"), Some([0, 136, 255, 255]));
        assert_eq!(
            parse_color_text("rgba(4, 133, 247, 0.5)"),
            Some([4, 133, 247, 128])
        );
        assert_eq!(parse_color_text("skyblue"), Some([135, 206, 235, 255]));
        assert_eq!(parse_color_text("4,133,247"), Some([4, 133, 247, 255]));
        assert_eq!(
            parse_color_text("4, 133, 247, 128"),
            Some([4, 133, 247, 128])
        );
        assert_eq!(parse_color_text("hsl(208, 97%, 49%)"), Some([4, 133, 246, 255]));
        assert_eq!(parse_color_text("not a color"), None);
    }

    #[test]
    fn normalize_keeps_at_least_one_enabled_format() {
        let mut formats = default_color_formats();
        for f in &mut formats {
            f.enabled = false;
        }
        normalize_color_formats(&mut formats);
        assert!(formats[0].enabled);
    }
}
