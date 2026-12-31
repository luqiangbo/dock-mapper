//! L3 纯 Rust 局部视觉边缘 / 矩形吸附检测器（零额外依赖，运行耗时 ~1ms）。
//!
//! 用于补齐 UIA 无法探测的自绘界面（微信/QQ、未开无障碍树的 Electron、游戏、远程桌面、
//! 网页图片/卡片/按钮等）：直接在已抓取的静态 BGRA 底图上，于当前窗口或最小 UIA 容器边界内，
//! 结合「纯色块边界扩张」与「四边直线梯度投影校验」识别光标所在的视觉矩形框。

const MIN_BOX_DIM: i32 = 12;
const MAX_ROI_HALF_W: i32 = 420;
const MAX_ROI_HALF_H: i32 = 320;
// 三通道差值合计，浅色输入框常只有每通道 6 级的边界反差。
const EDGE_DIFF_THRESH: i32 = 18;
const FLAT_TOLERANCE: i32 = 18;

#[inline]
fn pixel_bgr(bgra: &[u8], w: usize, x: i32, y: i32) -> (i32, i32, i32) {
    let off = (y as usize * w + x as usize) * 4;
    (bgra[off] as i32, bgra[off + 1] as i32, bgra[off + 2] as i32)
}

#[inline]
fn color_diff(a: (i32, i32, i32), b: (i32, i32, i32)) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs()
}

/// 在静态 BGRA 底图中，于 `bounds = (left, top, right, bottom)` 内检测包含 `(px, py)` 的视觉矩形框。
///
/// 仅返回**严格小于** `bounds`（面积 < 85% 且宽高均 >= 12px）的高置信度视觉边界。
pub fn detect_visual_box_bgra(
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    px: i32,
    py: i32,
    bounds: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let iw = img_w as i32;
    let ih = img_h as i32;
    if iw < MIN_BOX_DIM || ih < MIN_BOX_DIM || bgra.len() < (iw as usize) * (ih as usize) * 4 {
        return None;
    }
    let bl = bounds.0.clamp(0, iw);
    let bt = bounds.1.clamp(0, ih);
    let br = bounds.2.clamp(bl, iw);
    let bb = bounds.3.clamp(bt, ih);
    let bw = br - bl;
    let bh = bb - bt;
    if bw < MIN_BOX_DIM * 2 || bh < MIN_BOX_DIM * 2 {
        return None;
    }
    if px <= bl + 1 || px >= br - 2 || py <= bt + 1 || py >= bb - 2 {
        return None;
    }

    let bounds_area = (bw as i64) * (bh as i64);
    let mut best: Option<((i32, i32, i32, i32), i64)> = None;
    let mut consider = |rect: (i32, i32, i32, i32)| {
        let rw = rect.2 - rect.0;
        let rh = rect.3 - rect.1;
        if rw < MIN_BOX_DIM || rh < MIN_BOX_DIM {
            return;
        }
        let area = (rw as i64) * (rh as i64);
        if area * 100 >= bounds_area * 85 {
            return;
        }
        if best.is_none_or(|(_, best_area)| area < best_area) {
            best = Some((rect, area));
        }
    };

    if let Some(flat_rect) = detect_flat_region_box(bgra, iw as usize, px, py, (bl, bt, br, bb)) {
        consider(flat_rect);
    }
    if let Some(edge_rect) = detect_edge_frame_box(bgra, iw as usize, px, py, (bl, bt, br, bb)) {
        consider(edge_rect);
    }

    best.map(|(r, _)| r)
}

/// Pass 1：纯色/柔和按钮、标签、输入框、卡片的快速十字扩张 + 四边反差校验。
fn detect_flat_region_box(
    bgra: &[u8],
    stride_px: usize,
    px: i32,
    py: i32,
    bounds: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (bl, bt, br, bb) = bounds;
    let seed = pixel_bgr(bgra, stride_px, px, py);

    // 若光标正落在文字笔画或强噪点上，跳过纯色扩张，交给 Pass 2 边缘框检测
    let mut rough = 0;
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        if color_diff(seed, pixel_bgr(bgra, stride_px, px + dx, py + dy)) > FLAT_TOLERANCE {
            rough += 1;
        }
    }
    if rough >= 2 {
        return None;
    }

    let roi_l = (px - MAX_ROI_HALF_W).max(bl);
    let roi_r = (px + MAX_ROI_HALF_W).min(br - 1);
    let roi_t = (py - MAX_ROI_HALF_H).max(bt);
    let roi_b = (py + MAX_ROI_HALF_H).min(bb - 1);

    // 沿水平/垂直射线找同色边界（允许跨过最多 2px 文字笔画微扰，但不跨越真实外框）
    let mut left = px;
    let mut skip = 0;
    let mut x = px - 1;
    while x >= roi_l {
        if color_diff(seed, pixel_bgr(bgra, stride_px, x, py)) <= FLAT_TOLERANCE {
            left = x;
            skip = 0;
        } else {
            skip += 1;
            if skip > 2 {
                break;
            }
        }
        x -= 1;
    }

    let mut right = px;
    skip = 0;
    x = px + 1;
    while x <= roi_r {
        if color_diff(seed, pixel_bgr(bgra, stride_px, x, py)) <= FLAT_TOLERANCE {
            right = x;
            skip = 0;
        } else {
            skip += 1;
            if skip > 2 {
                break;
            }
        }
        x += 1;
    }

    let mut top = py;
    skip = 0;
    let mut y = py - 1;
    while y >= roi_t {
        if color_diff(seed, pixel_bgr(bgra, stride_px, px, y)) <= FLAT_TOLERANCE {
            top = y;
            skip = 0;
        } else {
            skip += 1;
            if skip > 2 {
                break;
            }
        }
        y -= 1;
    }

    let mut bottom = py;
    skip = 0;
    y = py + 1;
    while y <= roi_b {
        if color_diff(seed, pixel_bgr(bgra, stride_px, px, y)) <= FLAT_TOLERANCE {
            bottom = y;
            skip = 0;
        } else {
            skip += 1;
            if skip > 2 {
                break;
            }
        }
        y += 1;
    }

    // 多采样线微调外包矩形（适应圆角或内部居中文案阻挡）
    let mid_y1 = top + (bottom - top) / 4;
    let mid_y2 = bottom - (bottom - top) / 4;
    for sy in [mid_y1, mid_y2] {
        if sy > bt && sy < bb - 1 && color_diff(seed, pixel_bgr(bgra, stride_px, px, sy)) <= FLAT_TOLERANCE {
            let mut lx = px;
            while lx > roi_l && color_diff(seed, pixel_bgr(bgra, stride_px, lx - 1, sy)) <= FLAT_TOLERANCE {
                lx -= 1;
            }
            let mut rx = px;
            while rx < roi_r && color_diff(seed, pixel_bgr(bgra, stride_px, rx + 1, sy)) <= FLAT_TOLERANCE {
                rx += 1;
            }
            if lx < left && (left - lx) <= 120 {
                left = lx;
            }
            if rx > right && (rx - right) <= 120 {
                right = rx;
            }
        }
    }

    let rect = (left, top, right + 1, bottom + 1);
    if rect.2 - rect.0 < MIN_BOX_DIM || rect.3 - rect.1 < MIN_BOX_DIM {
        return None;
    }
    if verify_perimeter_edges(bgra, stride_px, rect, bounds, 0.80, 0.72) {
        Some(rect)
    } else {
        None
    }
}

/// Pass 2：基于局部直线边缘投影的封闭矩形框检测（适用于带图片/文字/复杂内容的卡片、弹窗、输入框）。
fn detect_edge_frame_box(
    bgra: &[u8],
    stride_px: usize,
    px: i32,
    py: i32,
    bounds: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (bl, bt, br, bb) = bounds;
    let roi_l = (px - MAX_ROI_HALF_W).max(bl + 1);
    let roi_r = (px + MAX_ROI_HALF_W).min(br - 2);
    let roi_t = (py - MAX_ROI_HALF_H).max(bt + 1);
    let roi_b = (py + MAX_ROI_HALF_H).min(bb - 2);
    if roi_r - roi_l < MIN_BOX_DIM || roi_b - roi_t < MIN_BOX_DIM {
        return None;
    }

    // 1. 从 (px, py) 向上/下扫描，找跨过 px 的最强连续水平边缘线（最多取前 12 条候选，越过内部文字行）
    let mut tops = Vec::with_capacity(12);
    let mut y = py - 4;
    while y >= roi_t && tops.len() < 12 {
        if let Some((xl, xr)) = horizontal_edge_span(bgra, stride_px, px, y, roi_l, roi_r) {
            if xr - xl >= MIN_BOX_DIM {
                tops.push((y, xl, xr));
                y -= 6;
                continue;
            }
        }
        y -= 1;
    }

    let mut bottoms = Vec::with_capacity(12);
    let mut y = py + 4;
    while y <= roi_b && bottoms.len() < 12 {
        if let Some((xl, xr)) = horizontal_edge_span(bgra, stride_px, px, y, roi_l, roi_r) {
            if xr - xl >= MIN_BOX_DIM {
                bottoms.push((y, xl, xr));
                y += 6;
                continue;
            }
        }
        y += 1;
    }

    // 2. 尝试将上/下水平边与左/右垂直边配对，并用四边梯度覆盖率打分（完整封闭外框优先于内部散碎边）
    let mut best: Option<((i32, i32, i32, i32), u8, i64)> = None;
    for &(yt, tl, tr) in &tops {
        for &(yb, bl_x, br_x) in &bottoms {
            if yb - yt < MIN_BOX_DIM {
                continue;
            }
            // 真实矩形的上下水平边左右端点应对齐（允许圆角 8px 误差）；不对齐则扫描垂直边确认
            let aligned_lr = (tl - bl_x).abs() <= 8 && (tr - br_x).abs() <= 8;
            let cand_l = tl.min(bl_x);
            let cand_r = tr.max(br_x);
            let (xl, xr) = if aligned_lr && cand_r - cand_l >= MIN_BOX_DIM && px > cand_l && px < cand_r {
                // 圆角的上下直边会比实际宽度短，从端点向外找两侧直边。
                let left = scan_vertical_edge(
                    bgra, stride_px, cand_l, yt, yb, (cand_l - 12).max(roi_l), -1,
                );
                let right = scan_vertical_edge(
                    bgra, stride_px, cand_r, yt, yb, (cand_r + 12).min(roi_r), 1,
                );
                (left.unwrap_or(cand_l), right.unwrap_or(cand_r))
            } else {
                let Some(vl) = scan_vertical_edge(bgra, stride_px, px - 4, yt, yb, roi_l, -1)
                else {
                    continue;
                };
                let Some(vr) = scan_vertical_edge(bgra, stride_px, px + 4, yt, yb, roi_r, 1)
                else {
                    continue;
                };
                (vl, vr)
            };
            if xr - xl < MIN_BOX_DIM || px <= xl || px >= xr {
                continue;
            }
            // 细描边有内外两条梯度，保留外沿。
            let outer_edge = |y: i32, step: i32| {
                if y + step <= bt || y + step >= bb - 1 {
                    return y;
                }
                let outer = y + step;
                if color_diff(
                    pixel_bgr(bgra, stride_px, px, outer),
                    pixel_bgr(bgra, stride_px, px, outer + step),
                ) >= EDGE_DIFF_THRESH {
                    outer
                } else {
                    y
                }
            };
            let rect = (xl, outer_edge(yt, -1), xr + 1, outer_edge(yb, 1) + 1);
            if let Some((avg, min_side)) = perimeter_edge_scores(bgra, stride_px, rect, bounds) {
                if min_side >= 0.72 && avg >= 0.78 {
                    let tier = if min_side >= 0.88 && avg >= 0.92 { 0 } else { 1 };
                    let area = (rect.2 - rect.0) as i64 * (rect.3 - rect.1) as i64;
                    if best.is_none_or(|(_, bt, ba)| (tier, area) < (bt, ba)) {
                        best = Some((rect, tier, area));
                    }
                }
            }
        }
    }

    best.map(|(r, _, _)| r)
}

/// 检查行 `y` 上是否有一条跨过 `px` 的连续水平边缘（上下像素存在明显色差），返回 `(x_left, x_right)`。
fn horizontal_edge_span(
    bgra: &[u8],
    stride_px: usize,
    px: i32,
    y: i32,
    roi_l: i32,
    roi_r: i32,
) -> Option<(i32, i32)> {
    let is_h_edge = |x: i32| -> bool {
        color_diff(
            pixel_bgr(bgra, stride_px, x, y - 1),
            pixel_bgr(bgra, stride_px, x, y),
        ) >= EDGE_DIFF_THRESH
            || color_diff(
                pixel_bgr(bgra, stride_px, x, y),
                pixel_bgr(bgra, stride_px, x, y + 1),
            ) >= EDGE_DIFF_THRESH
    };
    if !is_h_edge(px) && !is_h_edge((px - 1).max(roi_l)) && !is_h_edge((px + 1).min(roi_r)) {
        return None;
    }

    let mut xl = px;
    let mut gap = 0;
    let mut x = px - 1;
    while x >= roi_l {
        if is_h_edge(x) {
            xl = x;
            gap = 0;
        } else {
            gap += 1;
            if gap > 3 {
                break;
            }
        }
        x -= 1;
    }

    let mut xr = px;
    gap = 0;
    x = px + 1;
    while x <= roi_r {
        if is_h_edge(x) {
            xr = x;
            gap = 0;
        } else {
            gap += 1;
            if gap > 3 {
                break;
            }
        }
        x += 1;
    }

    (xr - xl >= MIN_BOX_DIM).then_some((xl, xr))
}

/// 在 `[yt, yb]` 纵向范围内向左或向右扫描满足高边缘覆盖率的垂直边。
fn scan_vertical_edge(
    bgra: &[u8],
    stride_px: usize,
    px: i32,
    yt: i32,
    yb: i32,
    limit_x: i32,
    step: i32,
) -> Option<i32> {
    let h = (yb - yt).max(1);
    let sample_step = (h / 24).max(1);
    let mut x = px;
    while (step < 0 && x >= limit_x) || (step > 0 && x <= limit_x) {
        let mut hits = 0;
        let mut total = 0;
        let mut y = yt + 2;
        while y <= yb - 2 {
            total += 1;
            let contrast = color_diff(
                pixel_bgr(bgra, stride_px, x, y),
                pixel_bgr(bgra, stride_px, x + step, y),
            );
            if contrast >= EDGE_DIFF_THRESH {
                hits += 1;
            }
            y += sample_step;
        }
        if total > 0 && (hits as f32 / total as f32) >= 0.55 {
            let outer = x + step;
            let mid = (yt + yb) / 2;
            if x != limit_x
                && color_diff(
                    pixel_bgr(bgra, stride_px, outer, mid),
                    pixel_bgr(bgra, stride_px, outer + step, mid),
                ) >= EDGE_DIFF_THRESH
            {
                return Some(outer);
            }
            return Some(x);
        }
        x += step;
    }
    None
}

/// 校验矩形四条边的梯度覆盖率，过滤虚假纹理/文字行间空隙误检。
fn verify_perimeter_edges(
    bgra: &[u8],
    stride_px: usize,
    rect: (i32, i32, i32, i32),
    bounds: (i32, i32, i32, i32),
    min_avg: f32,
    min_each: f32,
) -> bool {
    perimeter_edge_scores(bgra, stride_px, rect, bounds)
        .is_some_and(|(avg, min_side)| avg >= min_avg && min_side >= min_each)
}

/// 计算矩形四条边的梯度覆盖率，返回 `(四边均值, 最弱边覆盖率)`。
pub(super) fn perimeter_edge_scores(
    bgra: &[u8],
    stride_px: usize,
    rect: (i32, i32, i32, i32),
    bounds: (i32, i32, i32, i32),
) -> Option<(f32, f32)> {
    let (l, t, r, b) = rect;
    let (bl, bt, br, bb) = bounds;
    let r_in = r - 1;
    let b_in = b - 1;
    let w = r - l;
    let h = b - t;
    if w < MIN_BOX_DIM || h < MIN_BOX_DIM {
        return None;
    }

    let sx = (w / 32).max(1);
    let sy = (h / 32).max(1);

    let edge_ratio_h = |y: i32| -> f32 {
        if y <= bt || y >= bb - 1 {
            return 0.6;
        }
        let mut hits = 0;
        let mut total = 0;
        let mut x = l + 2;
        while x <= r_in - 2 {
            total += 1;
            let d1 = color_diff(
                pixel_bgr(bgra, stride_px, x, y - 1),
                pixel_bgr(bgra, stride_px, x, y),
            );
            let d2 = color_diff(
                pixel_bgr(bgra, stride_px, x, y),
                pixel_bgr(bgra, stride_px, x, y + 1),
            );
            if d1.max(d2) >= EDGE_DIFF_THRESH {
                hits += 1;
            }
            x += sx;
        }
        if total == 0 {
            0.0
        } else {
            hits as f32 / total as f32
        }
    };

    let edge_ratio_v = |x: i32| -> f32 {
        if x <= bl || x >= br - 1 {
            return 0.6;
        }
        let mut hits = 0;
        let mut total = 0;
        let inset = (h / 5).clamp(2, 12);
        let mut y = t + inset;
        while y <= b_in - inset {
            total += 1;
            let d1 = color_diff(
                pixel_bgr(bgra, stride_px, x - 1, y),
                pixel_bgr(bgra, stride_px, x, y),
            );
            let d2 = color_diff(
                pixel_bgr(bgra, stride_px, x, y),
                pixel_bgr(bgra, stride_px, x + 1, y),
            );
            if d1.max(d2) >= EDGE_DIFF_THRESH {
                hits += 1;
            }
            y += sy;
        }
        if total == 0 {
            0.0
        } else {
            hits as f32 / total as f32
        }
    };

    let rt = edge_ratio_h(t);
    let rb = edge_ratio_h(b_in);
    let rl = edge_ratio_v(l);
    let rr = edge_ratio_v(r_in);
    let avg = (rt + rb + rl + rr) * 0.25;
    let min_side = rt.min(rb).min(rl).min(rr);
    Some((avg, min_side))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bgra(w: u32, h: u32, bg: (u8, u8, u8)) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for px in buf.chunks_exact_mut(4) {
            px[0] = bg.0;
            px[1] = bg.1;
            px[2] = bg.2;
            px[3] = 255;
        }
        buf
    }

    fn fill_rect(buf: &mut [u8], w: u32, rect: (u32, u32, u32, u32), color: (u8, u8, u8)) {
        for y in rect.1..rect.3 {
            for x in rect.0..rect.2 {
                let off = ((y * w + x) * 4) as usize;
                buf[off] = color.0;
                buf[off + 1] = color.1;
                buf[off + 2] = color.2;
                buf[off + 3] = 255;
            }
        }
    }

    #[test]
    fn detects_solid_button_inside_window() {
        let mut bgra = make_bgra(400, 300, (240, 240, 240));
        fill_rect(&mut bgra, 400, (100, 80, 220, 124), (235, 99, 37));
        let found = detect_visual_box_bgra(&bgra, 400, 300, 160, 102, (0, 0, 400, 300))
            .expect("should detect solid button");
        assert!((found.0 - 100).abs() <= 1);
        assert!((found.1 - 80).abs() <= 1);
        assert!((found.2 - 220).abs() <= 1);
        assert!((found.3 - 124).abs() <= 1);
    }

    #[test]
    fn detects_framed_card_with_internal_content() {
        let mut bgra = make_bgra(500, 400, (24, 27, 34));
        // 卡片底色
        fill_rect(&mut bgra, 500, (80, 60, 320, 220), (42, 48, 60));
        // 卡片内部模拟多行文字/图片杂色
        fill_rect(&mut bgra, 500, (100, 90, 290, 104), (220, 225, 235));
        fill_rect(&mut bgra, 500, (100, 120, 240, 134), (180, 190, 200));
        fill_rect(&mut bgra, 500, (100, 150, 270, 195), (90, 140, 200));

        let found = detect_visual_box_bgra(&bgra, 500, 400, 200, 142, (0, 0, 500, 400))
            .expect("should detect framed card");
        assert!((found.0 - 80).abs() <= 2, "left={}", found.0);
        assert!((found.1 - 60).abs() <= 2, "top={}", found.1);
        assert!((found.2 - 320).abs() <= 2, "right={}", found.2);
        assert!((found.3 - 220).abs() <= 2, "bottom={}", found.3);
    }

    #[test]
    fn finds_rounded_button_over_label_inside_large_panel() {
        let mut bgra = make_bgra(400, 300, (255, 255, 255));
        fill_rect(&mut bgra, 400, (40, 40, 360, 260), (200, 200, 200));
        for y in 100..140 {
            let dy = (119.5 - y as f32).abs() - 10.;
            let inset = (10. - (100. - dy.max(0.).powi(2)).sqrt()).round() as u32;
            fill_rect(&mut bgra, 400, (120 + inset, y, 280 - inset, y + 1), (30, 90, 160));
        }
        // 光标落在文字笔画上，不能依赖纯色扩张。
        fill_rect(&mut bgra, 400, (200, 114, 201, 126), (255, 255, 255));
        let found = detect_visual_box_bgra(&bgra, 400, 300, 200, 120, (0, 0, 400, 300));
        assert_eq!(found, Some((120, 100, 280, 140)));
    }

    #[test]
    fn detects_subtle_input_border_without_selecting_the_whole_panel() {
        let mut bgra = make_bgra(400, 300, (250, 250, 250));
        fill_rect(&mut bgra, 400, (60, 80, 340, 124), (244, 244, 244));
        fill_rect(&mut bgra, 400, (61, 81, 339, 123), (250, 250, 250));
        assert_eq!(
            detect_visual_box_bgra(&bgra, 400, 300, 190, 100, (0, 0, 400, 300)),
            Some((60, 80, 340, 124))
        );
    }

    #[test]
    fn returns_none_on_uniform_background() {
        let bgra = make_bgra(400, 300, (30, 30, 30));
        assert!(detect_visual_box_bgra(&bgra, 400, 300, 200, 150, (0, 0, 400, 300)).is_none());
    }
}
