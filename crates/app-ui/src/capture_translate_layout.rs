use core_session::protocol::{RectF, TranslationOverlayBlock};
use image::RgbaImage;

use crate::services::{OcrRecognizedBlock, TranslatedBlockItem};

/// 当前选区专属的只读译文覆盖层状态（与 `selection_generation` 绑定缓存，支持零延迟来回切换）。
#[derive(Debug, Clone, Default)]
pub struct TranslationOverlayState {
    pub selection_generation: u64,
    pub visible: bool,
    pub blocks: Vec<TranslationOverlayBlock>,
}

impl TranslationOverlayState {
    /// 当选区代际变化（用户拖动/缩放选区）时清空旧译文缓存。
    pub fn invalidate_if_generation_changed(&mut self, current_gen: u64) {
        if self.selection_generation != current_gen {
            self.selection_generation = current_gen;
            self.visible = false;
            self.blocks.clear();
        }
    }

    /// 已有当前选区代际的有效缓存。
    pub fn has_valid_cache(&self, current_gen: u64) -> bool {
        self.selection_generation == current_gen && !self.blocks.is_empty()
    }

    /// 点击「原位译图」按钮时的状态切换：
    /// - 若已有当前选区缓存：直接翻转 `visible` 并返回 `true`（零网络延迟秒切）；
    /// - 否则返回 `false`，由调用方发起 OCR/翻译请求。
    pub fn try_toggle_cached(&mut self, current_gen: u64) -> bool {
        self.invalidate_if_generation_changed(current_gen);
        if !self.blocks.is_empty() {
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
        self.visible = !self.blocks.is_empty();
    }

    /// 仅在当前处于显示状态时返回只读译文块切片（用于屏幕绘制与导出合成）。
    pub fn active_blocks(&self) -> &[TranslationOverlayBlock] {
        if self.visible {
            &self.blocks
        } else {
            &[]
        }
    }

    pub fn clear(&mut self) {
        self.visible = false;
        self.blocks.clear();
    }
}

/// 将 OCR 碎行按行间距、水平重叠与行高相近度聚合成合理段落/文本块。
pub fn cluster_ocr_blocks(raw: &[OcrRecognizedBlock]) -> Vec<OcrRecognizedBlock> {
    let mut items: Vec<OcrRecognizedBlock> = raw
        .iter()
        .filter(|b| !b.text.trim().is_empty() && b.width > 1.0 && b.height > 1.0)
        .cloned()
        .collect();
    if items.len() <= 1 {
        return items;
    }

    // 按阅读顺序（自上而下，同行自左向右）排序
    items.sort_by(|a, b| {
        let ay = a.y;
        let by = b.y;
        let same_row = (ay - by).abs() < a.height.min(b.height) * 0.45;
        if same_row {
            a.x.total_cmp(&b.x)
        } else {
            ay.total_cmp(&by)
        }
    });

    let mut clusters: Vec<(OcrRecognizedBlock, f32, usize)> = Vec::new();
    for item in items {
        let ix = item.x;
        let iy = item.y;
        let iw = item.width;
        let ih = item.height;
        let ir = ix + iw;

        let mut merged = false;
        for (cluster, avg_line_h, line_count) in clusters.iter_mut().rev() {
            let cx = cluster.x;
            let cy = cluster.y;
            let cw = cluster.width;
            let ch = cluster.height;
            let cr = cx + cw;
            let cb = cy + ch;

            // 行高相近度检查（避免把大标题和正文合并）
            let h_ratio = ih.max(*avg_line_h) / ih.min(*avg_line_h).max(1.0);
            if h_ratio > 1.35 {
                continue;
            }

            // 垂直间距检查：紧邻下一行
            let v_gap = iy - cb;
            let max_v_gap = (*avg_line_h * 0.78).max(10.0);
            if v_gap < -ih * 0.35 || v_gap > max_v_gap {
                continue;
            }

            // 水平重叠或左边缘对齐检查
            let overlap_x = (ir.min(cr) - ix.max(cx)).max(0.0);
            let min_w = iw.min(cw).max(1.0);
            let left_aligned = (ix - cx).abs() <= (*avg_line_h * 1.6).max(24.0);
            if overlap_x / min_w < 0.25 && !left_aligned {
                continue;
            }

            // 合并到当前段落
            let new_x = cx.min(ix);
            let new_y = cy.min(iy);
            let new_r = cr.max(ir);
            let new_b = cb.max(iy + ih);
            cluster.x = new_x;
            cluster.y = new_y;
            cluster.width = new_r - new_x;
            cluster.height = new_b - new_y;
            let sep = if cluster
                .text
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric())
                && item
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
            {
                " "
            } else {
                ""
            };
            cluster.text.push_str(sep);
            cluster.text.push_str(item.text.trim());
            cluster.confidence = (cluster.confidence + item.confidence) * 0.5;
            *line_count += 1;
            *avg_line_h = (*avg_line_h * (*line_count - 1) as f32 + ih) / *line_count as f32;
            merged = true;
            break;
        }
        if !merged {
            clusters.push((item, ih, 1));
        }
    }

    clusters.into_iter().map(|(b, _, _)| b).collect()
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
    let bg = [rs[mid], gs[mid], bs[mid], 244];
    let luma = 0.299 * bg[0] as f32 + 0.587 * bg[1] as f32 + 0.114 * bg[2] as f32;
    let fg = if luma > 140.0 {
        [17, 24, 39, 255] // 深色文字 (#111827)
    } else {
        [249, 250, 251, 255] // 浅色文字 (#F9FAFB)
    };
    (bg, fg)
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
    lines as f32 * line_h + 6.0
}

/// 构建统一字号 + 边缘背景采样 + 安全延展与温和缩小的只读译文覆盖块列表。
pub fn build_translation_overlay_blocks(
    translated: &[TranslatedBlockItem],
    raw_line_heights_px: &[f32],
    origin_world: [f32; 2],
    crop_world: RectF,
    scale_factor: f32,
    crop_rgba: Option<&RgbaImage>,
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

    translated
        .iter()
        .filter(|t| !t.translated.trim().is_empty())
        .map(|t| {
            let x_w = origin_world[0] + t.rect_px[0] / scale;
            let y_w = origin_world[1] + t.rect_px[1] / scale;
            let w_w = (t.rect_px[2] / scale).max(24.0);
            let h_w = (t.rect_px[3] / scale).max(16.0);

            // 仅当块高度显著高于中位数（> 1.4x）且文本较短时归入标题档
            let is_heading = h_w > median_h * 1.4 && t.original.chars().count() <= 48;
            let mut font_size = if is_heading {
                (h_w * 0.72).clamp(base_font * 1.2, 36.0)
            } else {
                base_font
            };

            let mut final_w = w_w;
            let mut final_h = h_w;
            let mut needed_h = estimate_wrapped_height(&t.translated, final_w, font_size);

            // 轻微溢出时先向右侧和下方空白安全延展（不超过选区边界）
            if needed_h > final_h {
                let avail_w = (crop_right - x_w).max(final_w);
                let expand_w = (final_w * 1.25).min(avail_w);
                final_w = expand_w;
                needed_h = estimate_wrapped_height(&t.translated, final_w, font_size);
            }
            if needed_h > final_h {
                let avail_h = (crop_bottom - y_w).max(final_h);
                final_h = needed_h.min(avail_h);
            }
            // 若仍放不下，温和缩小字号并保留 11px 最小可读下限
            while needed_h > final_h && font_size > 11.0 {
                font_size = (font_size - 1.0).max(11.0);
                needed_h = estimate_wrapped_height(&t.translated, final_w, font_size);
            }

            let (bg_rgba, text_rgba) = sample_edge_background_and_contrast(crop_rgba, t.rect_px);

            TranslationOverlayBlock {
                bounds_world: RectF {
                    x: (x_w - 2.0).max(crop_world.x),
                    y: (y_w - 1.0).max(crop_world.y),
                    w: (final_w + 4.0).min((crop_right - x_w).max(final_w)),
                    h: (final_h + 2.0).min((crop_bottom - y_w).max(final_h)),
                },
                translated: t.translated.trim().to_string(),
                original: t.original.trim().to_string(),
                font_size_px: font_size,
                is_heading,
                bg_rgba,
                text_rgba,
            }
        })
        .collect()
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
    fn cluster_ocr_blocks_merges_adjacent_body_lines_but_keeps_heading_separate() {
        let raw = vec![
            mk_ocr(20.0, 10.0, 200.0, 36.0, "Main Title"),
            mk_ocr(20.0, 56.0, 260.0, 18.0, "First body line"),
            mk_ocr(20.0, 78.0, 240.0, 18.0, "second body line"),
            mk_ocr(20.0, 140.0, 200.0, 18.0, "Far paragraph"),
        ];
        let clustered = cluster_ocr_blocks(&raw);
        assert_eq!(clustered.len(), 3);
        assert_eq!(clustered[0].text, "Main Title");
        assert_eq!(clustered[1].text, "First body line second body line");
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
        );
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0].is_heading);
        assert!(!blocks[1].is_heading);
        assert!(!blocks[2].is_heading);
        assert!(blocks[0].font_size_px > blocks[1].font_size_px);
        assert!((blocks[1].font_size_px - blocks[2].font_size_px).abs() < 0.01);
        assert!(blocks.iter().all(|b| b.font_size_px >= 11.0));
    }

    #[test]
    fn translation_overlay_state_toggles_cached_and_invalidates_on_generation_change() {
        let mut state = TranslationOverlayState::default();
        assert!(!state.try_toggle_cached(1));

        let blk = TranslationOverlayBlock {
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
            text_rgba: [17, 24, 39, 255],
        };
        state.store_and_show(1, vec![blk]);
        assert!(state.visible);
        assert_eq!(state.active_blocks().len(), 1);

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
}
