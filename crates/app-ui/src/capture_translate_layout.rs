use core_session::protocol::{RectF, TranslationOverlayBlock};
use image::RgbaImage;

use crate::services::{OcrRecognizedBlock, TranslatedBlockItem};

/// 当前选区专属的只读译文覆盖层状态（与 `selection_generation` 绑定缓存，支持零延迟来回切换）。
#[derive(Debug, Clone, Default)]
pub struct TranslationOverlayState {
    pub selection_generation: u64,
    pub visible: bool,
    pub ready: bool,
    pub peeking_original: bool,
    pub blocks: Vec<TranslationOverlayBlock>,
}

impl TranslationOverlayState {
    /// 当选区代际变化（用户拖动/缩放选区）时清空旧译文缓存。
    pub fn invalidate_if_generation_changed(&mut self, current_gen: u64) {
        if self.selection_generation != current_gen {
            self.selection_generation = current_gen;
            self.clear();
        }
    }

    /// 已有当前选区代际的有效缓存。
    pub fn has_valid_cache(&self, current_gen: u64) -> bool {
        self.selection_generation == current_gen && self.ready
    }

    /// 点击「原位译图」按钮时的状态切换：
    /// - 若已有当前选区缓存：直接翻转 `visible` 并返回 `true`（零网络延迟秒切）；
    /// - 否则返回 `false`，由调用方发起 OCR/翻译请求。
    pub fn try_toggle_cached(&mut self, current_gen: u64) -> bool {
        self.invalidate_if_generation_changed(current_gen);
        if self.ready {
            self.peeking_original = false;
            self.visible = !self.visible;
            true
        } else {
            false
        }
    }

    /// 写入新翻译结果并立即显示。
    pub fn store_and_show(&mut self, current_gen: u64, blocks: Vec<TranslationOverlayBlock>) {
        self.selection_generation = current_gen;
        self.blocks = blocks;
        self.ready = true;
        self.peeking_original = false;
        self.visible = true;
    }

    /// 仅在当前处于显示状态时返回只读译文块切片（用于屏幕绘制与导出合成）。
    pub fn active_blocks(&self) -> &[TranslationOverlayBlock] {
        if self.visible && !self.peeking_original {
            &self.blocks
        } else {
            &[]
        }
    }

    pub fn export_blocks(&self) -> &[TranslationOverlayBlock] {
        if self.visible { &self.blocks } else { &[] }
    }

    pub fn clear(&mut self) {
        self.ready = false;
        self.peeking_original = false;
        self.visible = false;
        self.blocks.clear();
    }
}

/// 将 OCR 碎行按行间距、水平重叠与行高相近度聚合成合理段落/文本块。
pub fn cluster_ocr_blocks(raw: &[OcrRecognizedBlock]) -> Vec<OcrRecognizedBlock> {
    let mut items: Vec<_> = raw
        .iter()
        .filter(|b| !b.text.trim().is_empty() && b.width > 1.0 && b.height > 1.0)
        .flat_map(|block| {
            for delimiter in [" · ", " | ", " • "] {
                let parts: Vec<_> = block.text.split(delimiter).collect();
                if (2..=3).contains(&parts.len()) && parts.iter().all(|p| !p.trim().is_empty()) {
                    let total = block.text.chars().count().max(1) as f32;
                    let mut consumed = 0;
                    return parts
                        .iter()
                        .map(|text| {
                            let mut part = block.clone();
                            part.x += block.width * consumed as f32 / total;
                            part.width = block.width * text.chars().count() as f32 / total;
                            part.text = text.trim().to_owned();
                            consumed += text.chars().count() + delimiter.chars().count();
                            part
                        })
                        .collect::<Vec<_>>();
                }
            }
            vec![block.clone()]
        })
        .collect();
    // 全序排序，避免基于同行容差的比较器不满足传递性。
    items.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut result: Vec<OcrRecognizedBlock> = Vec::new();
    let mut last_line: Option<OcrRecognizedBlock> = None;
    for item in &items {
        let has_peer = |line: &OcrRecognizedBlock| {
            items.iter().any(|other| {
                (other.x - line.x).abs() > 1.0
                    && (other.y + other.height / 2.0 - line.y - line.height / 2.0).abs()
                        < line.height.max(other.height) * 0.55
                    && (other.x >= line.x + line.width || line.x >= other.x + other.width)
            })
        };
        let continuation = last_line
            .as_ref()
            .zip(result.last_mut())
            .filter(|(prev, paragraph)| {
                let h = prev.height;
                let gap = item.y - prev.y - h;
                let overlap =
                    ((prev.x + prev.width).min(item.x + item.width) - prev.x.max(item.x)).max(0.0);
                let words = prev.text.split_whitespace().count();
                let short_label = prev.text.chars().count() < 22 && words <= 3;
                let list = item
                    .text
                    .trim_start()
                    .starts_with(['•', '·', '-', '▪', '✓', '☐', '□'])
                    || item.text.split_once('.').is_some_and(|(n, rest)| {
                        !n.is_empty()
                            && n.chars().all(|c| c.is_ascii_digit())
                            && rest.starts_with(' ')
                    });
                !has_peer(prev)
                    && !has_peer(item)
                    && !short_label
                    && !list
                    && prev.height.max(item.height) / prev.height.min(item.height) <= 1.38
                    && gap >= -h * 0.35
                    && gap <= h * 0.85
                    && overlap / prev.width.min(item.width) >= 0.25
                    && (item.x - paragraph.x).abs() <= (h * 1.5).max(18.0)
                    && (prev.width >= paragraph.width.max(item.width) * 0.8
                        || prev.text.ends_with(['-', ',']))
            });
        if let Some((prev, paragraph)) = continuation {
            if paragraph.text.ends_with('-')
                && item.text.starts_with(|c: char| c.is_ascii_lowercase())
            {
                paragraph.text.pop();
            } else if prev
                .text
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric())
                || item.text.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                paragraph.text.push(' ');
            }
            paragraph.text.push_str(item.text.trim());
            let right = (paragraph.x + paragraph.width).max(item.x + item.width);
            paragraph.x = paragraph.x.min(item.x);
            paragraph.width = right - paragraph.x;
            paragraph.height = item.y + item.height - paragraph.y;
            paragraph.confidence = paragraph.confidence.min(item.confidence);
        } else {
            result.push(item.clone());
        }
        last_line = Some(item.clone());
    }
    result
}

/// 计算选区内所有文本行的中位数行高（逻辑像素），用于正文统一基准字号归一化。
pub fn compute_median_line_height(heights: &[f32]) -> f32 {
    let mut sorted: Vec<f32> = heights
        .iter()
        .copied()
        .filter(|h| h.is_finite() && *h > 1.0)
        .collect();
    if sorted.is_empty() {
        return 18.0;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) * 0.5
    }
}

/// 采样原框四条边缘主色（中位数 RGB），并自动决定高对比深/浅字色。
pub fn sample_edge_background_and_contrast(
    img: Option<&RgbaImage>,
    rect_px: [f32; 4],
) -> ([u8; 4], [u8; 4]) {
    let Some(img) = img else {
        return ([255, 255, 255, 242], [17, 24, 39, 255]);
    };
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return ([255, 255, 255, 242], [17, 24, 39, 255]);
    }
    let x0 = (rect_px[0].floor() as i32 - 2).clamp(0, w as i32 - 1) as u32;
    let y0 = (rect_px[1].floor() as i32 - 2).clamp(0, h as i32 - 1) as u32;
    let x1 = ((rect_px[0] + rect_px[2]).ceil() as i32 + 1).clamp(0, w as i32 - 1) as u32;
    let y1 = ((rect_px[1] + rect_px[3]).ceil() as i32 + 1).clamp(0, h as i32 - 1) as u32;

    let mut rs = Vec::with_capacity(64);
    let mut gs = Vec::with_capacity(64);
    let mut bs = Vec::with_capacity(64);

    let step_x = ((x1.saturating_sub(x0)) / 12).max(1);
    let step_y = ((y1.saturating_sub(y0)) / 8).max(1);

    let mut x = x0;
    while x <= x1 {
        let p_top = img.get_pixel(x, y0);
        rs.push(p_top[0]);
        gs.push(p_top[1]);
        bs.push(p_top[2]);
        let p_bot = img.get_pixel(x, y1);
        rs.push(p_bot[0]);
        gs.push(p_bot[1]);
        bs.push(p_bot[2]);
        x = x.saturating_add(step_x);
    }
    let mut y = y0;
    while y <= y1 {
        let p_left = img.get_pixel(x0, y);
        rs.push(p_left[0]);
        gs.push(p_left[1]);
        bs.push(p_left[2]);
        let p_right = img.get_pixel(x1, y);
        rs.push(p_right[0]);
        gs.push(p_right[1]);
        bs.push(p_right[2]);
        y = y.saturating_add(step_y);
    }

    if rs.is_empty() {
        return ([255, 255, 255, 242], [17, 24, 39, 255]);
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = rs.len() / 2;
    let mut bg = [rs[mid], gs[mid], bs[mid], 255];
    let luma = 0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32;
    let mut fg = if luma > 140.0 {
        [17, 24, 39, 255] // 深色文字 (#111827)
    } else {
        [249, 250, 251, 255] // 浅色文字 (#F9FAFB)
    };
    // 花纹背景回退为半透明高对比底板；纯色背景保留笔画核心色。
    let dispersion = rs
        .iter()
        .zip(&gs)
        .zip(&bs)
        .map(|((&r, &g), &b)| {
            (r.abs_diff(bg[0]) as u32 + g.abs_diff(bg[1]) as u32 + b.abs_diff(bg[2]) as u32) as f32
                / 3.0
        })
        .sum::<f32>()
        / rs.len() as f32;
    if dispersion > 28.0 {
        bg = if luma > 140.0 {
            [255, 255, 255, 220]
        } else {
            [18, 22, 28, 230]
        };
    } else {
        let left = rect_px[0].max(0.0) as u32;
        let top = rect_px[1].max(0.0) as u32;
        let right = (rect_px[0] + rect_px[2]).max(0.0).min(w as f32) as u32;
        let bottom = (rect_px[1] + rect_px[3]).max(0.0).min(h as f32) as u32;
        let mut colors = std::collections::HashMap::<[u8; 3], usize>::new();
        for y in (top..bottom).step_by(2) {
            for x in (left..right).step_by(2) {
                let p = img.get_pixel(x, y);
                let candidate = [p[0], p[1], p[2]];
                if contrast(candidate, [bg[0], bg[1], bg[2]]) >= 4.5 {
                    let key = candidate.map(|c| c / 16 * 16);
                    *colors.entry(key).or_default() += 1;
                }
            }
        }
        if let Some((color, _)) = colors.into_iter().max_by_key(|(color, n)| (*n, *color)) {
            if contrast(color, [bg[0], bg[1], bg[2]]) >= 4.5 {
                fg = [color[0], color[1], color[2], 255];
            }
        }
    }
    (bg, fg)
}

/// 分别采样文字框外围上/下/左/右四条边的中位色，用于检测渐变背景并构造平滑线性渐变擦除。
fn sample_edge_background_gradient_and_contrast(
    crop_rgba: Option<&RgbaImage>,
    rect_px: [f32; 4],
) -> ([u8; 4], Option<[u8; 4]>, f32, [u8; 4]) {
    let (bg, fg) = sample_edge_background_and_contrast(crop_rgba, rect_px);
    let Some(img) = crop_rgba else {
        return (bg, None, 180.0, fg);
    };
    let (w, h) = img.dimensions();
    if w < 4 || h < 4 {
        return (bg, None, 180.0, fg);
    }
    let x0 = (rect_px[0].floor() as i32 - 2).clamp(0, w as i32 - 1) as u32;
    let y0 = (rect_px[1].floor() as i32 - 2).clamp(0, h as i32 - 1) as u32;
    let x1 = ((rect_px[0] + rect_px[2]).ceil() as i32 + 1).clamp(0, w as i32 - 1) as u32;
    let y1 = ((rect_px[1] + rect_px[3]).ceil() as i32 + 1).clamp(0, h as i32 - 1) as u32;

    let median_rgb = |mut rs: Vec<u8>, mut gs: Vec<u8>, mut bs: Vec<u8>| -> Option<[u8; 3]> {
        if rs.is_empty() {
            return None;
        }
        rs.sort_unstable();
        gs.sort_unstable();
        bs.sort_unstable();
        let m = rs.len() / 2;
        Some([rs[m], gs[m], bs[m]])
    };

    let sample_h = |y: u32| -> Option<[u8; 3]> {
        let step = ((x1.saturating_sub(x0)) / 12).max(1);
        let (mut rs, mut gs, mut bs) = (Vec::new(), Vec::new(), Vec::new());
        let mut x = x0;
        while x <= x1 {
            let p = img.get_pixel(x, y);
            rs.push(p[0]);
            gs.push(p[1]);
            bs.push(p[2]);
            x = x.saturating_add(step);
        }
        median_rgb(rs, gs, bs)
    };
    let sample_v = |x: u32| -> Option<[u8; 3]> {
        let step = ((y1.saturating_sub(y0)) / 10).max(1);
        let (mut rs, mut gs, mut bs) = (Vec::new(), Vec::new(), Vec::new());
        let mut y = y0;
        while y <= y1 {
            let p = img.get_pixel(x, y);
            rs.push(p[0]);
            gs.push(p[1]);
            bs.push(p[2]);
            y = y.saturating_add(step);
        }
        median_rgb(rs, gs, bs)
    };

    let rgb_dist = |a: [u8; 3], b: [u8; 3]| -> u32 {
        a[0].abs_diff(b[0]) as u32 + a[1].abs_diff(b[1]) as u32 + a[2].abs_diff(b[2]) as u32
    };
    let (Some(top), Some(bot), Some(left), Some(right)) =
        (sample_h(y0), sample_h(y1), sample_v(x0), sample_v(x1))
    else {
        return (bg, None, 180.0, fg);
    };

    let dv = rgb_dist(top, bot);
    let dh = rgb_dist(left, right);
    // 仅当存在平滑渐变（14..=420 RGB 累积色差）时启用线性渐变擦除，避免极端黑白跳变产生刺眼色块
    if dv >= dh && (14..=420).contains(&dv) {
        let start = [top[0], top[1], top[2], 250];
        let end = [bot[0], bot[1], bot[2], 250];
        return (start, Some(end), 180.0, fg);
    }
    if dh > dv && (14..=420).contains(&dh) {
        let start = [left[0], left[1], left[2], 250];
        let end = [right[0], right[1], right[2], 250];
        return (start, Some(end), 90.0, fg);
    }
    (bg, None, 180.0, fg)
}

/// 纯 Rust 四边双线性插值背景擦除：用文字框外围 1px 上下左右像素做双线性插值填补内部区域。
pub fn erase_rect_bilinear_rgba(img: &mut RgbaImage, rect: [u32; 4]) {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 || rect[2] == 0 || rect[3] == 0 {
        return;
    }
    let x0 = rect[0].min(w - 1);
    let y0 = rect[1].min(h - 1);
    let x1 = rect[0].saturating_add(rect[2]).min(w);
    let y1 = rect[1].saturating_add(rect[3]).min(h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let bx0 = x0.saturating_sub(1);
    let bx1 = x1.min(w - 1);
    let by0 = y0.saturating_sub(1);
    let by1 = y1.min(h - 1);
    let top_row: Vec<[u8; 4]> = (x0..x1).map(|x| img.get_pixel(x, by0).0).collect();
    let bot_row: Vec<[u8; 4]> = (x0..x1).map(|x| img.get_pixel(x, by1).0).collect();
    let left_col: Vec<[u8; 4]> = (y0..y1).map(|y| img.get_pixel(bx0, y).0).collect();
    let right_col: Vec<[u8; 4]> = (y0..y1).map(|y| img.get_pixel(bx1, y).0).collect();
    let rw = (x1 - x0).max(1) as f32;
    let rh = (y1 - y0).max(1) as f32;

    for (iy, y) in (y0..y1).enumerate() {
        let v = (iy as f32 + 0.5) / rh;
        let lc = left_col[iy];
        let rc = right_col[iy];
        for (ix, x) in (x0..x1).enumerate() {
            let u = (ix as f32 + 0.5) / rw;
            let tc = top_row[ix];
            let bc = bot_row[ix];
            let mut out = [0u8; 4];
            for ch in 0..3 {
                let horiz = lc[ch] as f32 * (1.0 - u) + rc[ch] as f32 * u;
                let vert = tc[ch] as f32 * (1.0 - v) + bc[ch] as f32 * v;
                out[ch] = ((horiz + vert) * 0.5).round().clamp(0.0, 255.0) as u8;
            }
            out[3] = 255;
            img.put_pixel(x, y, image::Rgba(out));
        }
    }
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let luminance = |rgb: [u8; 3]| {
        let linear = rgb.map(|c| {
            let c = c as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722
    };
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// 估算一段译文在给定宽度与字号下所需的逻辑像素高度（支持中英文混排估算）。
fn estimate_wrapped_height(text: &str, width_logical: f32, font_size: f32) -> f32 {
    let inner_w = (width_logical - 8.0).max(font_size * 1.5);
    let mut lines = 1_usize;
    let mut cur_w = 0.0_f32;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
            cur_w = 0.0;
            continue;
        }
        let ch_w = if ch.is_ascii() {
            font_size * 0.56
        } else {
            font_size * 1.02
        };
        if cur_w + ch_w > inner_w && cur_w > 0.0 {
            lines += 1;
            cur_w = ch_w;
        } else {
            cur_w += ch_w;
        }
    }
    let line_h = font_size * 1.32;
    lines as f32 * line_h + 4.0
}

/// 构建同级字号、背景与字色采样、原框内拟合的只读译文。
pub fn build_translation_overlay_blocks(
    translated: &[TranslatedBlockItem],
    raw_line_heights_px: &[f32],
    origin_world: [f32; 2],
    crop_world: RectF,
    scale_factor: f32,
    crop_rgba: Option<&RgbaImage>,
    raw_blocks: &[OcrRecognizedBlock],
) -> Vec<TranslationOverlayBlock> {
    let scale = scale_factor.max(0.5);
    let raw_heights_logical: Vec<f32> = if raw_line_heights_px.is_empty() {
        translated.iter().map(|t| t.rect_px[3] / scale).collect()
    } else {
        raw_line_heights_px.iter().map(|h| *h / scale).collect()
    };
    let median_h = compute_median_line_height(&raw_heights_logical);
    let base_font = (median_h * 0.78).clamp(12.0, 24.0);

    let crop_right = crop_world.x + crop_world.w;
    let crop_bottom = crop_world.y + crop_world.h;

    let mut output: Vec<TranslationOverlayBlock> = translated
        .iter()
        .filter(|t| {
            !t.translated.trim().is_empty()
                && t.original
                    .split_whitespace()
                    .collect::<String>()
                    .to_lowercase()
                    != t.translated
                        .split_whitespace()
                        .collect::<String>()
                        .to_lowercase()
        })
        .map(|t| {
            let x_w = origin_world[0] + t.rect_px[0] / scale;
            let y_w = origin_world[1] + t.rect_px[1] / scale;
            let w_w = (t.rect_px[2] / scale).max(4.0);
            let h_w = (t.rect_px[3] / scale).max(4.0);

            // 仅当块高度显著高于中位数（> 1.4x）且文本较短时归入标题档
            let single_source_line = raw_heights_logical.iter().any(|h| (*h - h_w).abs() <= 1.0);
            let is_heading =
                single_source_line && h_w > median_h * 1.4 && t.original.chars().count() <= 48;
            let mut font_size = if is_heading {
                (h_w * 0.72).clamp(base_font * 1.2, 36.0)
            } else if h_w < median_h * 0.72 {
                (h_w * 0.78).clamp(4.0, base_font)
            } else {
                base_font
            };

            let mut final_w = w_w;
            let mut final_h = h_w;
            let mut needed_h = estimate_wrapped_height(&t.translated, final_w, font_size);

            // 原框内拟合；不以覆盖相邻控件为代价增加排版空间。
            final_w = final_w.min((crop_right - x_w).max(1.0));
            final_h = final_h.min((crop_bottom - y_w).max(1.0));
            while needed_h > final_h && font_size > 4.0 {
                font_size = (font_size - 0.25).max(4.0);
                needed_h = estimate_wrapped_height(&t.translated, final_w, font_size);
            }

            let (bg_rgba, bg_gradient_end_rgba, bg_gradient_angle_deg, text_rgba) =
                sample_edge_background_gradient_and_contrast(crop_rgba, t.rect_px);

            TranslationOverlayBlock {
                masks_world: {
                    let members: Vec<_> = raw_blocks
                        .iter()
                        .filter(|b| {
                            b.x >= t.rect_px[0] - 1.0
                                && b.y >= t.rect_px[1] - 1.0
                                && b.x + b.width <= t.rect_px[0] + t.rect_px[2] + 1.0
                                && b.y + b.height <= t.rect_px[1] + t.rect_px[3] + 1.0
                        })
                        .map(|b| RectF {
                            x: origin_world[0] + b.x / scale,
                            y: origin_world[1] + b.y / scale,
                            w: b.width / scale,
                            h: b.height / scale,
                        })
                        .collect();
                    if members.is_empty() {
                        vec![RectF {
                            x: x_w,
                            y: y_w,
                            w: final_w,
                            h: final_h,
                        }]
                    } else {
                        members
                    }
                },
                bounds_world: RectF {
                    x: x_w.max(crop_world.x),
                    y: y_w.max(crop_world.y),
                    w: final_w,
                    h: final_h,
                },
                translated: t.translated.trim().to_string(),
                original: t.original.trim().to_string(),
                font_size_px: font_size,
                is_heading,
                bg_rgba,
                bg_gradient_end_rgba,
                bg_gradient_angle_deg,
                text_rgba,
            }
        })
        .collect();
    // 同级相邻正文/菜单共用能容纳所有成员的最小字号；极窄块独立处理。
    let mut parents: Vec<usize> = (0..output.len()).collect();
    fn root(parents: &[usize], mut index: usize) -> usize {
        while parents[index] != index {
            index = parents[index];
        }
        index
    }
    for i in 0..output.len() {
        for j in i + 1..output.len() {
            let a = &output[i];
            let b = &output[j];
            let ar = a.bounds_world;
            let br = b.bounds_world;
            let h = ar.h.max(br.h);
            let vertical_gap = ar.y.max(br.y) - (ar.y + ar.h).min(br.y + br.h);
            let column = (ar.x - br.x).abs() <= h * 0.85
                && vertical_gap >= -h * 0.15
                && vertical_gap <= h * 2.4;
            let horizontal_gap = ar.x.max(br.x) - (ar.x + ar.w).min(br.x + br.w);
            let row = (ar.y + ar.h / 2.0 - br.y - br.h / 2.0).abs() <= h * 0.35
                && horizontal_gap >= -h * 0.15
                && horizontal_gap <= h * 4.0;
            if a.is_heading == b.is_heading
                && ar.h.min(br.h) >= h * 0.85
                && (column || row)
                && a.font_size_px >= base_font * 0.65
                && b.font_size_px >= base_font * 0.65
            {
                let ai = root(&parents, i);
                let bi = root(&parents, j);
                parents[bi] = ai;
            }
        }
    }
    let mut sizes = vec![f32::INFINITY; output.len()];
    for (i, block) in output.iter().enumerate() {
        let group = root(&parents, i);
        sizes[group] = sizes[group].min(block.font_size_px);
    }
    for (i, block) in output.iter_mut().enumerate() {
        block.font_size_px = sizes[root(&parents, i)];
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ocr(x: f32, y: f32, w: f32, h: f32, text: &str) -> OcrRecognizedBlock {
        OcrRecognizedBlock {
            text: text.into(),
            x,
            y,
            width: w,
            height: h,
            confidence: 0.95,
        }
    }

    #[test]
    fn menus_and_parallel_columns_are_not_merged_as_prose() {
        let menu = vec![
            mk_ocr(0.0, 0.0, 80.0, 16.0, "New File"),
            mk_ocr(0.0, 20.0, 82.0, 16.0, "Open Folder"),
        ];
        assert_eq!(cluster_ocr_blocks(&menu).len(), 2);
        let columns = vec![
            mk_ocr(0.0, 0.0, 200.0, 16.0, "This is a long standalone label"),
            mk_ocr(250.0, 0.0, 200.0, 16.0, "This is another long label"),
            mk_ocr(0.0, 20.0, 200.0, 16.0, "the next row of the table"),
        ];
        assert_eq!(cluster_ocr_blocks(&columns).len(), 3);
    }

    #[test]
    fn peeking_never_changes_export_and_empty_visual_cache_is_valid() {
        let mut state = TranslationOverlayState::default();
        state.store_and_show(7, vec![]);
        assert!(state.has_valid_cache(7));
        assert!(state.try_toggle_cached(7));
        assert!(!state.visible);
        assert!(state.try_toggle_cached(7));
        state.peeking_original = true;
        assert!(state.visible);
        assert!(state.active_blocks().is_empty());
        state.invalidate_if_generation_changed(8);
        assert!(!state.ready);
        assert!(!state.peeking_original);
    }

    #[test]
    fn long_translation_keeps_original_bounds_and_dpi_origin() {
        let translated = [TranslatedBlockItem {
            rect_px: [20.0, 40.0, 100.0, 30.0],
            original: "Source".into(),
            translated: "很长的译文需要缩小而不是覆盖右侧按钮".into(),
        }];
        let out = build_translation_overlay_blocks(
            &translated,
            &[30.0],
            [100.0, 200.0],
            RectF {
                x: 100.0,
                y: 200.0,
                w: 300.0,
                h: 200.0,
            },
            2.0,
            None,
            &[],
        );
        assert_eq!(
            out[0].bounds_world,
            RectF {
                x: 110.0,
                y: 220.0,
                w: 50.0,
                h: 15.0
            }
        );
    }

    #[test]
    fn cluster_ocr_blocks_merges_adjacent_body_lines_but_keeps_heading_separate() {
        let raw = vec![
            mk_ocr(20.0, 10.0, 200.0, 36.0, "Main Title"),
            mk_ocr(
                20.0,
                56.0,
                260.0,
                18.0,
                "This is the first sentence of a document",
            ),
            mk_ocr(20.0, 78.0, 240.0, 18.0, "second body line"),
            mk_ocr(20.0, 140.0, 200.0, 18.0, "Far paragraph"),
        ];
        let clustered = cluster_ocr_blocks(&raw);
        assert_eq!(clustered.len(), 3);
        assert_eq!(clustered[0].text, "Main Title");
        assert_eq!(
            clustered[1].text,
            "This is the first sentence of a document second body line"
        );
        assert_eq!(clustered[2].text, "Far paragraph");
    }

    #[test]
    fn median_base_font_normalizes_body_and_promotes_heading() {
        let translated = vec![
            TranslatedBlockItem {
                rect_px: [10.0, 10.0, 200.0, 34.0],
                original: "Heading".into(),
                translated: "主标题".into(),
            },
            TranslatedBlockItem {
                rect_px: [10.0, 60.0, 220.0, 18.0],
                original: "Body A".into(),
                translated: "正文段落一".into(),
            },
            TranslatedBlockItem {
                rect_px: [10.0, 86.0, 220.0, 19.0],
                original: "Body B".into(),
                translated: "正文段落二".into(),
            },
        ];
        let raw_heights = vec![34.0, 18.0, 19.0, 18.0];
        let blocks = build_translation_overlay_blocks(
            &translated,
            &raw_heights,
            [0.0, 0.0],
            RectF {
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 300.0,
            },
            1.0,
            None,
            &[],
        );
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0].is_heading);
        assert!(!blocks[1].is_heading);
        assert!(!blocks[2].is_heading);
        assert!(blocks[0].font_size_px > blocks[1].font_size_px);
        assert!((blocks[1].font_size_px - blocks[2].font_size_px).abs() < 0.01);
        assert!(
            blocks
                .iter()
                .all(|b| b.font_size_px.is_finite() && b.font_size_px >= 4.0)
        );
    }

    #[test]
    fn translation_overlay_state_toggles_cached_and_invalidates_on_generation_change() {
        let mut state = TranslationOverlayState::default();
        assert!(!state.try_toggle_cached(1));

        let blk = TranslationOverlayBlock {
            masks_world: vec![],
            bounds_world: RectF {
                x: 10.0,
                y: 10.0,
                w: 100.0,
                h: 24.0,
            },
            translated: "你好".into(),
            original: "Hello".into(),
            font_size_px: 14.0,
            is_heading: false,
            bg_rgba: [255, 255, 255, 244],
            bg_gradient_end_rgba: None,
            bg_gradient_angle_deg: 180.0,
            text_rgba: [17, 24, 39, 255],
        };
        state.store_and_show(1, vec![blk]);
        assert!(state.visible);
        assert_eq!(state.active_blocks().len(), 1);
        state.peeking_original = true;
        assert!(state.active_blocks().is_empty());
        assert_eq!(
            state.export_blocks().len(),
            1,
            "临时透视不能改变图片导出内容"
        );
        state.peeking_original = false;

        // 再次点击：隐藏译文、恢复原图（保留缓存）
        assert!(state.try_toggle_cached(1));
        assert!(!state.visible);
        assert!(state.active_blocks().is_empty());
        assert!(state.has_valid_cache(1));

        // 再次点击：零延迟秒切显示
        assert!(state.try_toggle_cached(1));
        assert!(state.visible);
        assert_eq!(state.active_blocks().len(), 1);

        // 选区变化（generation 递增）：自动清空旧缓存
        state.invalidate_if_generation_changed(2);
        assert!(!state.visible);
        assert!(!state.has_valid_cache(2));
        assert!(state.blocks.is_empty());
    }

    #[test]
    fn gradient_background_sampling_and_bilinear_erasure_preserve_smooth_transitions() {
        let mut img = RgbaImage::new(80, 40);
        for y in 0..40 {
            let v = (40 + y * 4) as u8;
            for x in 0..80 {
                img.put_pixel(x, y, image::Rgba([v, v, 200, 255]));
            }
        }
        let (start, end, angle, _fg) =
            sample_edge_background_gradient_and_contrast(Some(&img), [10.0, 8.0, 60.0, 24.0]);
        assert!(end.is_some(), "vertical gradient should produce gradient end color");
        assert!((angle - 180.0).abs() < 1e-3);
        assert!(end.unwrap()[0] > start[0] + 40);

        // 写入黑色模拟文字后用双线性插值擦除，中心像素应恢复接近原渐变值
        for y in 14..26 {
            for x in 20..60 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        erase_rect_bilinear_rgba(&mut img, [20, 14, 40, 12]);
        let mid = img.get_pixel(40, 20).0;
        let expected = (40 + 20 * 4) as i32;
        assert!((mid[0] as i32 - expected).abs() <= 4, "mid={mid:?}, expected={expected}");
        assert!((mid[2] as i32 - 200).abs() <= 2);
    }
}
