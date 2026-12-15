//! 从 `gpui_kit::assets::AllAssets` 直接读取 Lucide 24×24 SVG（Cpu / MemoryStick / Gpu），
//! 按目标 DPI 缩放比光栅化为抗锯齿单色 Alpha 蒙版（零新增第三方依赖、零 `Cargo.lock` 改动）。

use gpui_kit::assets::{AllAssets, IconName};
use platform_win32::taskbar_widget::{
    MonochromeGlyphMask, TaskbarWidgetIconMasks, TaskbarWidgetIconProvider, TaskbarWidgetIconSet,
};
use std::sync::Arc;

const SINGLE_ROW_ICON_LOGICAL_PX: f64 = 15.5;
const DOUBLE_ROW_ICON_LOGICAL_PX: f64 = 12.5;
const LUCIDE_VIEWBOX: f64 = 24.0;
const BOLD_LUCIDE_STROKE_WIDTH: f64 = 2.65;

/// 构建按 DPI 动态光栅化 `gpui-kit` 同源 8 项加粗单色图标的提供器。
pub fn build_taskbar_icon_provider() -> TaskbarWidgetIconProvider {
    Arc::new(|scale: f64| rasterize_taskbar_icon_set(scale))
}

fn rasterize_masks_for_size(px_size: u32) -> TaskbarWidgetIconMasks {
    TaskbarWidgetIconMasks {
        upload: rasterize_lucide_icon(IconName::ArrowUp, px_size),
        download: rasterize_lucide_icon(IconName::ArrowDown, px_size),
        cpu: rasterize_lucide_icon(IconName::Cpu, px_size),
        memory: rasterize_lucide_icon(IconName::MemoryStick, px_size),
        gpu: rasterize_lucide_icon(IconName::Gpu, px_size),
        vram: rasterize_lucide_icon(IconName::Layers, px_size),
        disk_read: rasterize_lucide_icon(IconName::FileInput, px_size),
        disk_write: rasterize_lucide_icon(IconName::FileOutput, px_size),
    }
}

/// 按指定 DPI 缩放比生成 8 项单行与双行加粗单色抗锯齿 Alpha 蒙版。
pub fn rasterize_taskbar_icon_set(scale: f64) -> TaskbarWidgetIconSet {
    let clamped = scale.clamp(1.0, 4.0);
    let single_px = (SINGLE_ROW_ICON_LOGICAL_PX * clamped)
        .round()
        .clamp(13.0, 64.0) as u32;
    let double_px = (DOUBLE_ROW_ICON_LOGICAL_PX * clamped)
        .round()
        .clamp(11.0, 56.0) as u32;
    TaskbarWidgetIconSet {
        single_row: rasterize_masks_for_size(single_px),
        double_row: rasterize_masks_for_size(double_px),
    }
}

/// 按指定像素尺寸光栅化贴图工具栏全部 `gpui-kit` Lucide 图标蒙版。
pub fn rasterize_pin_toolbar_icons(px_size: u32) -> platform_win32::pin::native_pin::PinToolbarIconSet {
    let size = px_size.clamp(12, 48);
    platform_win32::pin::native_pin::PinToolbarIconSet {
        thumbnail: rasterize_lucide_icon(IconName::Minimize2, size),
        opacity: rasterize_lucide_icon(IconName::Sun, size),
        lock: rasterize_lucide_icon(IconName::Lock, size),
        unlock: rasterize_lucide_icon(IconName::LockOpen, size),
        passthrough: rasterize_lucide_icon(IconName::MousePointerClick, size),
        copy: rasterize_lucide_icon(IconName::Copy, size),
        ocr: rasterize_lucide_icon(IconName::ScanText, size),
        close: rasterize_lucide_icon(IconName::X, size),
    }
}

/// 从 `gpui-kit` 光栅化橡皮擦指针蒙版（供高 DPI 橡皮擦鼠标指针使用）。
#[cfg(test)]
pub fn rasterize_eraser_cursor_mask(px_size: u32) -> Option<MonochromeGlyphMask> {
    rasterize_lucide_icon(IconName::Eraser, px_size.clamp(16, 64))
}

/// 从 `gpui_kit::assets::AllAssets` 加载指定 `IconName` 的 SVG 并光栅化为 `size × size` 单色 Alpha 蒙版。
pub fn rasterize_lucide_icon(icon: IconName, size: u32) -> Option<MonochromeGlyphMask> {
    let path = icon.path();
    let asset = AllAssets::get(path.as_ref())?;
    let svg = std::str::from_utf8(asset.data.as_ref()).ok()?;
    Some(rasterize_svg_strokes(svg, size))
}

#[derive(Clone, Copy)]
struct Seg {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

fn rasterize_svg_strokes(svg: &str, size: u32) -> MonochromeGlyphMask {
    let w = size.max(1);
    let h = size.max(1);
    let mut segments = Vec::<Seg>::new();

    // 扫描所有自闭合或开始标签：<path ...>, <rect ...>, <circle ...>, <line ...>, <polyline ...>, <polygon ...>
    let mut rest = svg;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = rest[..gt].trim();
        rest = &rest[gt + 1..];
        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let mut parts = tag.splitn(2, |c: char| c.is_ascii_whitespace() || c == '/');
        let name = parts.next().unwrap_or("");
        let attrs = parts.next().unwrap_or("");
        match name {
            "path" => {
                if let Some(d) = extract_attr(attrs, "d") {
                    parse_path_d(&d, &mut segments);
                }
            }
            "rect" => {
                let x = extract_f32(attrs, "x").unwrap_or(0.0);
                let y = extract_f32(attrs, "y").unwrap_or(0.0);
                let rw = extract_f32(attrs, "width").unwrap_or(0.0);
                let rh = extract_f32(attrs, "height").unwrap_or(0.0);
                let rx = extract_f32(attrs, "rx")
                    .or_else(|| extract_f32(attrs, "ry"))
                    .unwrap_or(0.0);
                if rw > 0.0 && rh > 0.0 {
                    emit_rounded_rect(x, y, rw, rh, rx, &mut segments);
                }
            }
            "circle" => {
                let cx = extract_f32(attrs, "cx").unwrap_or(0.0);
                let cy = extract_f32(attrs, "cy").unwrap_or(0.0);
                let r = extract_f32(attrs, "r").unwrap_or(0.0);
                if r > 0.0 {
                    emit_circle(cx, cy, r, &mut segments);
                }
            }
            "line" => {
                let x1 = extract_f32(attrs, "x1").unwrap_or(0.0);
                let y1 = extract_f32(attrs, "y1").unwrap_or(0.0);
                let x2 = extract_f32(attrs, "x2").unwrap_or(0.0);
                let y2 = extract_f32(attrs, "y2").unwrap_or(0.0);
                segments.push(Seg {
                    x0: x1,
                    y0: y1,
                    x1: x2,
                    y1: y2,
                });
            }
            "polyline" | "polygon" => {
                if let Some(pts) = extract_attr(attrs, "points") {
                    emit_poly(&pts, name == "polygon", &mut segments);
                }
            }
            _ => {}
        }
    }

    let scale = (w as f32) / (LUCIDE_VIEWBOX as f32);
    // 增强描边线宽并保证最小物理描边 >= 1.35px（半宽 >= 0.68px），解决 100%/125% DPI 发细发虚问题。
    let half_stroke = ((BOLD_LUCIDE_STROKE_WIDTH as f32) * scale * 0.5).max(0.68);

    // 将线段统一缩放到目标像素坐标系，直接用精确胶囊 SDF 计算亚像素抗锯齿覆盖率（天然支持 round cap/join）。
    for seg in &mut segments {
        seg.x0 *= scale;
        seg.y0 *= scale;
        seg.x1 *= scale;
        seg.y1 *= scale;
    }

    let mut alpha = vec![0u8; (w * h) as usize];
    for py in 0..h {
        let fy = py as f32 + 0.5;
        let row = (py * w) as usize;
        for px in 0..w {
            let fx = px as f32 + 0.5;
            let mut min_d2 = f32::INFINITY;
            for seg in &segments {
                let d2 = point_to_segment_dist_sq(fx, fy, *seg);
                if d2 < min_d2 {
                    min_d2 = d2;
                }
            }
            let dist = min_d2.sqrt();
            let raw_cov = (half_stroke + 0.5 - dist).clamp(0.0, 1.0);
            let cov = if raw_cov > 0.0 {
                raw_cov.powf(0.85)
            } else {
                0.0
            };
            alpha[row + px as usize] = (cov * 255.0).round() as u8;
        }
    }

    MonochromeGlyphMask {
        width: w,
        height: h,
        alpha,
    }
}

fn point_to_segment_dist_sq(px: f32, py: f32, s: Seg) -> f32 {
    let dx = s.x1 - s.x0;
    let dy = s.y1 - s.y0;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-8 {
        let ex = px - s.x0;
        let ey = py - s.y0;
        return ex * ex + ey * ey;
    }
    let t = (((px - s.x0) * dx + (py - s.y0) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = s.x0 + t * dx;
    let proj_y = s.y0 + t * dy;
    let ex = px - proj_x;
    let ey = py - proj_y;
    ex * ex + ey * ey
}

fn extract_attr(attrs: &str, key: &str) -> Option<String> {
    let pattern = format!("{key}=");
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i + pattern.len() < bytes.len() {
        if attrs[i..].starts_with(&pattern)
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            let after = &attrs[i + pattern.len()..];
            let quote = after.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &after[1..];
                let end = body.find(quote)?;
                return Some(body[..end].to_string());
            }
        }
        i += 1;
    }
    None
}

fn extract_f32(attrs: &str, key: &str) -> Option<f32> {
    extract_attr(attrs, key)?.trim().parse::<f32>().ok()
}

fn emit_circle(cx: f32, cy: f32, r: f32, out: &mut Vec<Seg>) {
    let steps = 24usize;
    let mut prev_x = cx + r;
    let mut prev_y = cy;
    for i in 1..=steps {
        let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
        let nx = cx + r * ang.cos();
        let ny = cy + r * ang.sin();
        out.push(Seg {
            x0: prev_x,
            y0: prev_y,
            x1: nx,
            y1: ny,
        });
        prev_x = nx;
        prev_y = ny;
    }
}

fn emit_rounded_rect(x: f32, y: f32, w: f32, h: f32, rx: f32, out: &mut Vec<Seg>) {
    let r = rx.clamp(0.0, (w * 0.5).min(h * 0.5));
    if r <= 1e-4 {
        let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
        for i in 0..4 {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % 4];
            out.push(Seg { x0, y0, x1, y1 });
        }
        return;
    }
    let mut poly = Vec::new();
    let corners = [
        (x + w - r, y + r, -std::f32::consts::FRAC_PI_2, 0.0),
        (x + w - r, y + h - r, 0.0, std::f32::consts::FRAC_PI_2),
        (
            x + r,
            y + h - r,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            x + r,
            y + r,
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];
    let steps = 6usize;
    for (cx, cy, a0, a1) in corners {
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let a = a0 + (a1 - a0) * t;
            poly.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    for i in 0..poly.len() {
        let (x0, y0) = poly[i];
        let (x1, y1) = poly[(i + 1) % poly.len()];
        out.push(Seg { x0, y0, x1, y1 });
    }
}

fn emit_poly(points: &str, closed: bool, out: &mut Vec<Seg>) {
    let nums: Vec<f32> = points
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() < 4 {
        return;
    }
    let mut prev = (nums[0], nums[1]);
    let first = prev;
    let mut idx = 2;
    while idx + 1 < nums.len() {
        let cur = (nums[idx], nums[idx + 1]);
        out.push(Seg {
            x0: prev.0,
            y0: prev.1,
            x1: cur.0,
            y1: cur.1,
        });
        prev = cur;
        idx += 2;
    }
    if closed {
        out.push(Seg {
            x0: prev.0,
            y0: prev.1,
            x1: first.0,
            y1: first.1,
        });
    }
}

struct PathScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathScanner<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_sep(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        self.bytes
            .get(self.pos)
            .copied()
            .filter(|b| b.is_ascii_alphabetic())
    }

    fn next_num(&mut self) -> Option<f32> {
        self.skip_sep();
        if self.pos >= self.bytes.len() {
            return None;
        }
        let start = self.pos;
        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut has_digit = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            has_digit = true;
            self.pos += 1;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                has_digit = true;
                self.pos += 1;
            }
        }
        if !has_digit {
            self.pos = start;
            return None;
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            let exp_start = self.pos;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_start;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f32>()
            .ok()
    }

    fn next_flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let b = *self.bytes.get(self.pos)?;
        if b == b'0' || b == b'1' {
            self.pos += 1;
            Some(b == b'1')
        } else {
            None
        }
    }
}

fn parse_path_d(d: &str, out: &mut Vec<Seg>) {
    let mut sc = PathScanner::new(d);
    let mut cmd = 0u8;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;

    while sc.pos < sc.bytes.len() {
        if let Some(c) = sc.peek_cmd() {
            cmd = c;
            sc.pos += 1;
        } else if cmd == 0 {
            break;
        }

        match cmd {
            b'M' | b'm' => {
                let Some(x) = sc.next_num() else { break };
                let Some(y) = sc.next_num() else { break };
                if cmd == b'm' {
                    cx += x;
                    cy += y;
                } else {
                    cx = x;
                    cy = y;
                }
                sx = cx;
                sy = cy;
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let Some(x) = sc.next_num() else { break };
                let Some(y) = sc.next_num() else { break };
                let (nx, ny) = if cmd == b'l' { (cx + x, cy + y) } else { (x, y) };
                out.push(Seg {
                    x0: cx,
                    y0: cy,
                    x1: nx,
                    y1: ny,
                });
                cx = nx;
                cy = ny;
            }
            b'H' | b'h' => {
                let Some(x) = sc.next_num() else { break };
                let nx = if cmd == b'h' { cx + x } else { x };
                out.push(Seg {
                    x0: cx,
                    y0: cy,
                    x1: nx,
                    y1: cy,
                });
                cx = nx;
            }
            b'V' | b'v' => {
                let Some(y) = sc.next_num() else { break };
                let ny = if cmd == b'v' { cy + y } else { y };
                out.push(Seg {
                    x0: cx,
                    y0: cy,
                    x1: cx,
                    y1: ny,
                });
                cy = ny;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_num(),
                ) else {
                    break;
                };
                let (p1x, p1y, p2x, p2y, p3x, p3y) = if cmd == b'c' {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                emit_cubic(cx, cy, p1x, p1y, p2x, p2y, p3x, p3y, out);
                cx = p3x;
                cy = p3y;
            }
            b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) =
                    (sc.next_num(), sc.next_num(), sc.next_num(), sc.next_num())
                else {
                    break;
                };
                let (p1x, p1y, p2x, p2y) = if cmd == b'q' {
                    (cx + x1, cy + y1, cx + x, cy + y)
                } else {
                    (x1, y1, x, y)
                };
                emit_quad(cx, cy, p1x, p1y, p2x, p2y, out);
                cx = p2x;
                cy = p2y;
            }
            b'A' | b'a' => {
                let (
                    Some(rx),
                    Some(ry),
                    Some(x_rot),
                    Some(large_arc),
                    Some(sweep),
                    Some(x),
                    Some(y),
                ) = (
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_num(),
                    sc.next_flag(),
                    sc.next_flag(),
                    sc.next_num(),
                    sc.next_num(),
                )
                else {
                    break;
                };
                let (nx, ny) = if cmd == b'a' { (cx + x, cy + y) } else { (x, y) };
                emit_arc(cx, cy, rx, ry, x_rot, large_arc, sweep, nx, ny, out);
                cx = nx;
                cy = ny;
            }
            b'Z' | b'z' => {
                if (cx - sx).abs() > 1e-4 || (cy - sy).abs() > 1e-4 {
                    out.push(Seg {
                        x0: cx,
                        y0: cy,
                        x1: sx,
                        y1: sy,
                    });
                }
                cx = sx;
                cy = sy;
                cmd = 0;
            }
            _ => break,
        }
    }
}

fn emit_cubic(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x3: f32,
    y3: f32,
    out: &mut Vec<Seg>,
) {
    let steps = 10usize;
    let mut px = x0;
    let mut py = y0;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let nx = u * u * u * x0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x3;
        let ny = u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y3;
        out.push(Seg {
            x0: px,
            y0: py,
            x1: nx,
            y1: ny,
        });
        px = nx;
        py = ny;
    }
}

fn emit_quad(x0: f32, y0: f32, x1: f32, y1: f32, x2: f32, y2: f32, out: &mut Vec<Seg>) {
    let steps = 8usize;
    let mut px = x0;
    let mut py = y0;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let nx = u * u * x0 + 2.0 * u * t * x1 + t * t * x2;
        let ny = u * u * y0 + 2.0 * u * t * y1 + t * t * y2;
        out.push(Seg {
            x0: px,
            y0: py,
            x1: nx,
            y1: ny,
        });
        px = nx;
        py = ny;
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_arc(
    x0: f32,
    y0: f32,
    mut rx: f32,
    mut ry: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    x1: f32,
    y1: f32,
    out: &mut Vec<Seg>,
) {
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-4 || ry < 1e-4 || ((x0 - x1).abs() < 1e-4 && (y0 - y1).abs() < 1e-4) {
        out.push(Seg { x0, y0, x1, y1 });
        return;
    }

    let phi = x_rot_deg.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();
    let dx2 = (x0 - x1) * 0.5;
    let dy2 = (y0 - y1) * 0.5;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let lambda = x1p2 / rx2 + y1p2 / ry2;
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-8);
    let coef = (num / den).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);

    let cx = cos_p * cxp - sin_p * cyp + (x0 + x1) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (y0 + y1) * 0.5;

    let vec_angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt().max(1e-8);
        let a = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 { -a } else { a }
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }

    let steps = ((dtheta.abs() / (std::f32::consts::FRAC_PI_2 / 4.0)).ceil() as usize).clamp(4, 24);
    let mut px = x0;
    let mut py = y0;
    for i in 1..=steps {
        let ang = theta1 + dtheta * (i as f32 / steps as f32);
        let (sa, ca) = ang.sin_cos();
        let nx = cx + cos_p * rx * ca - sin_p * ry * sa;
        let ny = cy + sin_p * rx * ca + cos_p * ry * sa;
        out.push(Seg {
            x0: px,
            y0: py,
            x1: nx,
            y1: ny,
        });
        px = nx;
        py = ny;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lucide_all_eight_bold_icons_rasterize_to_non_empty_monochrome_masks() {
        for scale in [1.0_f64, 1.5_f64, 2.0_f64] {
            let set = rasterize_taskbar_icon_set(scale);
            for (row_label, masks) in [("single", &set.single_row), ("double", &set.double_row)] {
                for (name, mask) in [
                    ("upload", &masks.upload),
                    ("download", &masks.download),
                    ("cpu", &masks.cpu),
                    ("memory", &masks.memory),
                    ("gpu", &masks.gpu),
                    ("vram", &masks.vram),
                    ("disk_read", &masks.disk_read),
                    ("disk_write", &masks.disk_write),
                ] {
                    let mask = mask
                        .as_ref()
                        .unwrap_or_else(|| panic!("missing AllAssets SVG for {name}"));
                    assert_eq!(mask.width, mask.height);
                    assert_eq!(mask.alpha.len(), (mask.width * mask.height) as usize);
                    let lit_pixels = mask.alpha.iter().filter(|&&a| a > 32).count();
                    assert!(
                        lit_pixels > 8,
                        "{name} ({row_label}) at scale {scale} should have non-empty coverage, got {lit_pixels}"
                    );
                    let max_alpha = mask.alpha.iter().copied().max().unwrap_or(0);
                    assert!(
                        max_alpha >= 200,
                        "{name} ({row_label}) at scale {scale} should have crisp peak alpha, got {max_alpha}"
                    );
                }
            }
        }
    }

    #[test]
    fn pin_toolbar_and_eraser_icons_rasterize_from_gpui_kit_assets() {
        let pin_set = rasterize_pin_toolbar_icons(18);
        for (name, mask) in [
            ("thumbnail", &pin_set.thumbnail),
            ("opacity", &pin_set.opacity),
            ("lock", &pin_set.lock),
            ("unlock", &pin_set.unlock),
            ("passthrough", &pin_set.passthrough),
            ("copy", &pin_set.copy),
            ("ocr", &pin_set.ocr),
            ("close", &pin_set.close),
        ] {
            let m = mask
                .as_ref()
                .unwrap_or_else(|| panic!("missing pin icon {name}"));
            assert!(
                m.alpha.iter().filter(|&&a| a > 32).count() > 8,
                "pin icon {name} should have non-empty alpha coverage"
            );
        }

        let eraser = rasterize_eraser_cursor_mask(24).expect("missing Eraser icon");
        assert!(eraser.alpha.iter().filter(|&&a| a > 32).count() > 8);
    }
}
