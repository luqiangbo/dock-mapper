use gpui_kit::gpui::{
    BorderStyle, Bounds, Corners, Edges, Hsla, PathBuilder, Pixels, Window, fill, point, px, quad,
    rgba, size, transparent_black,
};

use crate::protocol::{DraftPreview, OverlaySnapshot, RectF, ViewportState};

const MASK_DIM_COLOR: u32 = 0x0000_008C; // 选区外暗色蒙版 (~55% alpha)
const ACCENT_BLUE: u32 = 0x1677_FFFF; // 选中框 / 选区主色
const MARQUEE_FILL: u32 = 0x1677_FF22; // 框选多选半透明填充
const HOVER_BLUE: u32 = 0x1677_FFAA; // 悬停探测高亮
const SNAP_GUIDE_RED: u32 = 0xFF4D_4FFF; // 对齐吸附与测距参考线
const OCR_FILL_IDLE: u32 = 0x1677_FF1A; // OCR 静默浅蓝底
const OCR_FILL_HOVER: u32 = 0x1677_FF40; // OCR 悬停底色
const OCR_FILL_SELECTED: u32 = 0x1677_FF66; // OCR 选中底色

pub fn paint_overlay(
    window: &mut Window,
    canvas_bounds: Bounds<Pixels>,
    viewport: ViewportState,
    snapshot: &OverlaySnapshot,
) {
    // 1. 截图模式：4 块矩形暗色蒙版 + 选区框 + 8 手柄（或未落框前的窗口探测框）
    if let Some(crop) = snapshot.capture_crop {
        let crop_screen = logical_rect_to_bounds(canvas_bounds, crop);
        paint_four_quad_dim_mask(window, canvas_bounds, crop_screen);
        paint_box_outline(window, crop_screen, rgba(ACCENT_BLUE).into(), 1.5);
        if snapshot.show_resize_handles {
            paint_eight_handles(window, crop_screen);
        }
    } else if let Some(win_rect) = snapshot.detected_window_rect {
        let win_bounds = logical_rect_to_bounds(canvas_bounds, win_rect);
        paint_box_outline(window, win_bounds, rgba(ACCENT_BLUE).into(), 2.0);
    }

    // 2. 只读 OCR 文本高亮覆盖层（与 figcraft-doc 完全隔离）
    for block in &snapshot.ocr_blocks {
        let b = world_rect_to_bounds(canvas_bounds, viewport, block.bounds_world);
        let bg = if block.selected {
            rgba(OCR_FILL_SELECTED)
        } else if block.hovered {
            rgba(OCR_FILL_HOVER)
        } else {
            rgba(OCR_FILL_IDLE)
        };
        window.paint_quad(fill(b, bg));
        if block.hovered || block.selected {
            paint_box_outline(window, b, rgba(ACCENT_BLUE).into(), 1.0);
        }
    }

    // 3. 节点悬停框
    if let Some(hover) = snapshot.hover_bounds {
        let b = world_rect_to_bounds(canvas_bounds, viewport, hover);
        paint_box_outline(window, b, rgba(HOVER_BLUE).into(), 1.0);
    }

    // 3.5. Alt 测距目标轮廓框
    if let Some(measure) = snapshot.measure_box {
        let b = world_rect_to_bounds(canvas_bounds, viewport, measure);
        paint_box_outline(window, b, rgba(SNAP_GUIDE_RED).into(), 1.0);
    }

    // 4. 当前选中节点包围盒 + 8 向手柄（或箭头/线段双端点圆形控制柄）
    if let Some((start_w, end_w)) = snapshot.endpoint_handles {
        let sx0 = world_x_to_screen(canvas_bounds, viewport, start_w[0]);
        let sy0 = world_y_to_screen(canvas_bounds, viewport, start_w[1]);
        let sx1 = world_x_to_screen(canvas_bounds, viewport, end_w[0]);
        let sy1 = world_y_to_screen(canvas_bounds, viewport, end_w[1]);
        let mut pb = PathBuilder::stroke(px(1.0));
        pb.move_to(point(px(sx0), px(sy0)));
        pb.line_to(point(px(sx1), px(sy1)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, rgba(0x1677_FF88));
        }
        for (cx, cy) in [(sx0, sy0), (sx1, sy1)] {
            let d = 10.0_f32;
            let half = d * 0.5;
            let handle_bounds = Bounds::new(point(px(cx - half), px(cy - half)), size(px(d), px(d)));
            window.paint_quad(quad(
                handle_bounds,
                Corners::all(px(half)),
                rgba(0xFFFF_FFFF),
                Edges::all(px(1.8)),
                rgba(ACCENT_BLUE),
                BorderStyle::Solid,
            ));
        }
    } else if let Some(sel) = snapshot.selection_bounds {
        let b = world_rect_to_bounds(canvas_bounds, viewport, sel);
        paint_box_outline(window, b, rgba(ACCENT_BLUE).into(), 1.5);
        if snapshot.show_resize_handles {
            paint_eight_handles(window, b);
        }
    }

    // 4.5. Studio 框选多选矩形
    if let Some(marquee) = snapshot.marquee_rect {
        let b = world_rect_to_bounds(canvas_bounds, viewport, marquee);
        window.paint_quad(quad(
            b,
            Corners::default(),
            rgba(MARQUEE_FILL),
            Edges::all(px(1.0)),
            rgba(ACCENT_BLUE),
            BorderStyle::Solid,
        ));
    }

    // 5. 智能对齐辅助线与 Alt 间距测距红线
    for guide in &snapshot.snap_guides {
        let x1 = world_x_to_screen(canvas_bounds, viewport, guide.start[0]);
        let y1 = world_y_to_screen(canvas_bounds, viewport, guide.start[1]);
        let x2 = world_x_to_screen(canvas_bounds, viewport, guide.end[0]);
        let y2 = world_y_to_screen(canvas_bounds, viewport, guide.end[1]);

        if guide.dashed {
            paint_dashed_guide(window, x1, y1, x2, y2, rgba(SNAP_GUIDE_RED));
        } else {
            let min_x = x1.min(x2);
            let min_y = y1.min(y2);
            let w = (x2 - x1).abs();
            let h = (y2 - y1).abs();
            if w <= 1.5 || h <= 1.5 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(min_x), px(min_y)),
                        size(px(w.max(1.0)), px(h.max(1.0))),
                    ),
                    rgba(SNAP_GUIDE_RED),
                ));
            } else {
                let mut pb = PathBuilder::stroke(px(1.0));
                pb.move_to(point(px(x1), px(y1)));
                pb.line_to(point(px(x2), px(y2)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgba(SNAP_GUIDE_RED));
                }
            }
        }
    }

    // 6. 交互期轻量几何预览（纯 GPU 路径/矩形，拖动期间 0 CPU 光栅化）
    if let Some(preview) = &snapshot.draft_preview {
        paint_draft_preview(window, canvas_bounds, viewport, preview);
    }

    // 6.5. 水彩橡皮擦渐隐拖尾（多层半透明羽化水彩层次，500ms 平滑淡出）
    for &(pt_w, radius, alpha) in &snapshot.eraser_trail {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.005 {
            continue;
        }
        let cx = world_x_to_screen(canvas_bounds, viewport, pt_w[0]);
        let cy = world_y_to_screen(canvas_bounds, viewport, pt_w[1]);
        let base_r = (radius * viewport.zoom).clamp(4.0, 96.0);
        let layers: [(f32, u32, f32); 3] = [
            (base_r * 1.38, 0xFB7185, 0.14 * a), // 外层柔和浅玫红水彩扩散
            (base_r * 1.05, 0xF43F5E, 0.24 * a), // 中层主水彩笔触
            (base_r * 0.68, 0xFFE4E6, 0.28 * a), // 内层柔光核心
        ];
        for (r, hex, layer_a) in layers {
            let alpha_u8 = (layer_a * 255.0).round().clamp(0.0, 255.0) as u32;
            if alpha_u8 == 0 {
                continue;
            }
            let color = rgba((hex << 8) | alpha_u8);
            let b = Bounds::new(point(px(cx - r), px(cy - r)), size(px(r * 2.0), px(r * 2.0)));
            window.paint_quad(quad(
                b,
                Corners::all(px(r)),
                color,
                Edges::all(px(0.0)),
                rgba(0x0000_0000),
                BorderStyle::Solid,
            ));
        }
    }

    // 7. 滑动橡皮擦圆形预览光标
    if let Some((center_w, radius)) = snapshot.eraser_cursor {
        let cx = world_x_to_screen(canvas_bounds, viewport, center_w[0]);
        let cy = world_y_to_screen(canvas_bounds, viewport, center_w[1]);
        let r = (radius * viewport.zoom).clamp(4.0, 96.0);
        let outer = Bounds::new(point(px(cx - r), px(cy - r)), size(px(r * 2.0), px(r * 2.0)));
        window.paint_quad(quad(
            outer,
            Corners::all(px(r)),
            rgba(0xFFFF_FF24),
            Edges::all(px(1.5)),
            rgba(0xEF44_44EE),
            BorderStyle::Solid,
        ));
    }
}

fn paint_dashed_guide(
    window: &mut Window,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color: gpui_kit::gpui::Rgba,
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let dash = 4.0_f32;
    let gap = 3.0_f32;
    let mut t = 0.0_f32;
    while t < len {
        let end_t = (t + dash).min(len);
        let ax = x1 + ux * t;
        let ay = y1 + uy * t;
        let bx = x1 + ux * end_t;
        let by = y1 + uy * end_t;
        let min_x = ax.min(bx);
        let min_y = ay.min(by);
        window.paint_quad(fill(
            Bounds::new(
                point(px(min_x), px(min_y)),
                size(px((bx - ax).abs().max(1.0)), px((by - ay).abs().max(1.0))),
            ),
            color,
        ));
        t += dash + gap;
    }
}

fn paint_draft_preview(
    window: &mut Window,
    canvas_bounds: Bounds<Pixels>,
    viewport: ViewportState,
    preview: &DraftPreview,
) {
    match preview {
        DraftPreview::Rect {
            rect,
            color_rgba,
            stroke_width,
            filled,
            corner_radius,
        } => {
            let b = world_rect_to_bounds(canvas_bounds, viewport, *rect);
            let max_r = f32::from(b.size.width).min(f32::from(b.size.height)) * 0.5;
            let r = (corner_radius.max(0.0) * viewport.zoom).min(max_r.max(0.0));
            if *filled {
                window.paint_quad(quad(
                    b,
                    Corners::all(px(r)),
                    rgba(*color_rgba),
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            } else {
                window.paint_quad(quad(
                    b,
                    Corners::all(px(r)),
                    transparent_black(),
                    Edges::all(px(stroke_width.max(1.0))),
                    rgba(*color_rgba),
                    BorderStyle::Solid,
                ));
            }
        }
        DraftPreview::Ellipse {
            rect,
            color_rgba,
            stroke_width,
            filled,
        } => {
            let b = world_rect_to_bounds(canvas_bounds, viewport, *rect);
            paint_ellipse_preview(
                window,
                b,
                *color_rgba,
                (stroke_width * viewport.zoom).max(1.0),
                *filled,
            );
        }
        DraftPreview::Line {
            start,
            end,
            color_rgba,
            stroke_width,
        } => {
            let p0 = point(
                px(world_x_to_screen(canvas_bounds, viewport, start[0])),
                px(world_y_to_screen(canvas_bounds, viewport, start[1])),
            );
            let p1 = point(
                px(world_x_to_screen(canvas_bounds, viewport, end[0])),
                px(world_y_to_screen(canvas_bounds, viewport, end[1])),
            );
            let mut pb = PathBuilder::stroke(px(stroke_width.max(1.5)));
            pb.move_to(p0);
            pb.line_to(p1);
            if let Ok(path) = pb.build() {
                window.paint_path(path, rgba(*color_rgba));
            }
        }
        DraftPreview::Arrow {
            start,
            end,
            color_rgba,
            stroke_width,
        } => {
            let s0 = [
                world_x_to_screen(canvas_bounds, viewport, start[0]),
                world_y_to_screen(canvas_bounds, viewport, start[1]),
            ];
            let s1 = [
                world_x_to_screen(canvas_bounds, viewport, end[0]),
                world_y_to_screen(canvas_bounds, viewport, end[1]),
            ];
            if let Some(poly) =
                core_session::capture_doc::compute_arrow_polygon(s0, s1, stroke_width * viewport.zoom)
            {
                let mut pb = PathBuilder::fill();
                pb.move_to(point(px(poly[0][0]), px(poly[0][1])));
                for pt in &poly[1..] {
                    pb.line_to(point(px(pt[0]), px(pt[1])));
                }
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgba(*color_rgba));
                }
            }
        }
        DraftPreview::Freehand {
            points,
            color_rgba,
            stroke_width,
        } => {
            if points.len() >= 2 {
                let mut pb = PathBuilder::stroke(px(stroke_width.max(1.5)));
                let p0 = point(
                    px(world_x_to_screen(canvas_bounds, viewport, points[0][0])),
                    px(world_y_to_screen(canvas_bounds, viewport, points[0][1])),
                );
                pb.move_to(p0);
                for pt in &points[1..] {
                    pb.line_to(point(
                        px(world_x_to_screen(canvas_bounds, viewport, pt[0])),
                        px(world_y_to_screen(canvas_bounds, viewport, pt[1])),
                    ));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgba(*color_rgba));
                }
            }
        }
        DraftPreview::Blur { rect } => {
            let b = world_rect_to_bounds(canvas_bounds, viewport, *rect);
            window.paint_quad(quad(
                b,
                Corners::all(px(4.0)),
                rgba(0x1E29_3B66),
                Edges::all(px(1.5)),
                rgba(0x94A3_B8EE),
                BorderStyle::Dashed,
            ));
        }
    }
}

fn paint_four_quad_dim_mask(window: &mut Window, outer: Bounds<Pixels>, inner: Bounds<Pixels>) {
    let dim = rgba(MASK_DIM_COLOR);
    let ox = f32::from(outer.origin.x);
    let oy = f32::from(outer.origin.y);
    let ow = f32::from(outer.size.width);
    let oh = f32::from(outer.size.height);

    let ix = f32::from(inner.origin.x).clamp(ox, ox + ow);
    let iy = f32::from(inner.origin.y).clamp(oy, oy + oh);
    let ir = (f32::from(inner.origin.x) + f32::from(inner.size.width)).clamp(ox, ox + ow);
    let ib = (f32::from(inner.origin.y) + f32::from(inner.size.height)).clamp(oy, oy + oh);

    if iy > oy {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(oy)), size(px(ow), px(iy - oy))),
            dim,
        ));
    }
    if ib < oy + oh {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(ib)), size(px(ow), px(oy + oh - ib))),
            dim,
        ));
    }
    if ix > ox && ib > iy {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(iy)), size(px(ix - ox), px(ib - iy))),
            dim,
        ));
    }
    if ir < ox + ow && ib > iy {
        window.paint_quad(fill(
            Bounds::new(point(px(ir), px(iy)), size(px(ox + ow - ir), px(ib - iy))),
            dim,
        ));
    }
}

fn paint_box_outline(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla, width: f32) {
    window.paint_quad(quad(
        bounds,
        Corners::default(),
        transparent_black(),
        Edges::all(px(width)),
        color,
        BorderStyle::Solid,
    ));
}

fn paint_eight_handles(window: &mut Window, b: Bounds<Pixels>) {
    let x = f32::from(b.origin.x);
    let y = f32::from(b.origin.y);
    let w = f32::from(b.size.width);
    let h = f32::from(b.size.height);
    let hs = 7.0_f32;
    let half = hs * 0.5;

    let points = [
        (x, y),
        (x + w * 0.5, y),
        (x + w, y),
        (x + w, y + h * 0.5),
        (x + w, y + h),
        (x + w * 0.5, y + h),
        (x, y + h),
        (x, y + h * 0.5),
    ];

    for (cx, cy) in points {
        let handle_bounds = Bounds::new(point(px(cx - half), px(cy - half)), size(px(hs), px(hs)));
        window.paint_quad(quad(
            handle_bounds,
            Corners::all(px(1.5)),
            rgba(0xFFFF_FFFF),
            Edges::all(px(1.2)),
            rgba(ACCENT_BLUE),
            BorderStyle::Solid,
        ));
    }
}

fn logical_rect_to_bounds(canvas: Bounds<Pixels>, r: RectF) -> Bounds<Pixels> {
    Bounds::new(
        point(canvas.origin.x + px(r.x), canvas.origin.y + px(r.y)),
        size(px(r.w), px(r.h)),
    )
}

fn world_rect_to_bounds(canvas: Bounds<Pixels>, vp: ViewportState, r: RectF) -> Bounds<Pixels> {
    let sx = (r.x - vp.origin_world[0]) * vp.zoom;
    let sy = (r.y - vp.origin_world[1]) * vp.zoom;
    Bounds::new(
        point(canvas.origin.x + px(sx), canvas.origin.y + px(sy)),
        size(px(r.w * vp.zoom), px(r.h * vp.zoom)),
    )
}

#[inline]
fn world_x_to_screen(canvas: Bounds<Pixels>, vp: ViewportState, wx: f32) -> f32 {
    f32::from(canvas.origin.x) + (wx - vp.origin_world[0]) * vp.zoom
}

#[inline]
fn world_y_to_screen(canvas: Bounds<Pixels>, vp: ViewportState, wy: f32) -> f32 {
    f32::from(canvas.origin.y) + (wy - vp.origin_world[1]) * vp.zoom
}

/// 4 段三次贝塞尔近似单位圆/椭圆的标准控制点系数：4 * (sqrt(2) - 1) / 3。
const ELLIPSE_KAPPA: f32 = 0.552_284_75;

/// 一段三次贝塞尔曲线：`(control_a, control_b, to)`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipseCubicSegment {
    pub control_a: [f32; 2],
    pub control_b: [f32; 2],
    pub to: [f32; 2],
}

/// 数学椭圆的 4 段闭环三次贝塞尔几何描述（用于 GPUI `PathBuilder` 描边与填充）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipseBezierPath {
    pub start: [f32; 2],
    pub segments: [EllipseCubicSegment; 4],
}

/// 构造严格贴合 `[x, y, w, h]` 外接框的 4 段三次贝塞尔闭环椭圆路径。
pub fn build_ellipse_bezier_path(x: f32, y: f32, w: f32, h: f32) -> Option<EllipseBezierPath> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let rx = w * 0.5;
    let ry = h * 0.5;
    if rx < 0.25 || ry < 0.25 {
        return None;
    }
    let cx = x + rx;
    let cy = y + ry;
    let kx = rx * ELLIPSE_KAPPA;
    let ky = ry * ELLIPSE_KAPPA;

    let top = [cx, cy - ry];
    let right = [cx + rx, cy];
    let bottom = [cx, cy + ry];
    let left = [cx - rx, cy];

    Some(EllipseBezierPath {
        start: top,
        segments: [
            EllipseCubicSegment {
                control_a: [cx + kx, cy - ry],
                control_b: [cx + rx, cy - ky],
                to: right,
            },
            EllipseCubicSegment {
                control_a: [cx + rx, cy + ky],
                control_b: [cx + kx, cy + ry],
                to: bottom,
            },
            EllipseCubicSegment {
                control_a: [cx - kx, cy + ry],
                control_b: [cx - rx, cy + ky],
                to: left,
            },
            EllipseCubicSegment {
                control_a: [cx - rx, cy - ky],
                control_b: [cx - kx, cy - ry],
                to: top,
            },
        ],
    })
}

fn paint_ellipse_preview(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    color_rgba: u32,
    stroke_width: f32,
    filled: bool,
) {
    let x = f32::from(bounds.origin.x);
    let y = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let Some(ellipse) = build_ellipse_bezier_path(x, y, w, h) else {
        return;
    };

    let mut pb = if filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(stroke_width.max(1.0)))
    };
    pb.move_to(point(px(ellipse.start[0]), px(ellipse.start[1])));
    for seg in ellipse.segments {
        // GPUI `PathBuilder::cubic_bezier_to` 参数顺序为 `(to, control_a, control_b)`。
        pb.cubic_bezier_to(
            point(px(seg.to[0]), px(seg.to[1])),
            point(px(seg.control_a[0]), px(seg.control_a[1])),
            point(px(seg.control_b[0]), px(seg.control_b[1])),
        );
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, rgba(color_rgba));
    }
}

/// 水彩橡皮擦拖尾渐隐时长（毫秒）。
pub const ERASER_TRAIL_FADE_MS: f32 = 500.0;

/// 按采样点存活时间（毫秒）计算水彩拖尾归一化透明度（0.0..=1.0），在 500ms 内平滑衰减至 0。
pub fn watercolor_trail_alpha(age_ms: f32) -> f32 {
    if age_ms <= 0.0 {
        return 1.0;
    }
    if age_ms >= ERASER_TRAIL_FADE_MS {
        return 0.0;
    }
    let remaining = 1.0 - (age_ms / ERASER_TRAIL_FADE_MS);
    remaining * remaining
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_cubic(p0: [f32; 2], c1: [f32; 2], c2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
        let u = 1.0 - t;
        let b0 = u * u * u;
        let b1 = 3.0 * u * u * t;
        let b2 = 3.0 * u * t * t;
        let b3 = t * t * t;
        [
            b0 * p0[0] + b1 * c1[0] + b2 * c2[0] + b3 * p3[0],
            b0 * p0[1] + b1 * c1[1] + b2 * c2[1] + b3 * p3[1],
        ]
    }

    #[test]
    fn ellipse_bezier_matches_true_ellipse_not_rounded_rect() {
        // 扁长椭圆：圆角矩形（stadium）在 (cx + 0.5*rx, y) 处会有水平直边，
        // 而真正的数学椭圆每一点都满足 ((x-cx)/rx)^2 + ((y-cy)/ry)^2 ≈ 1。
        let (x, y, w, h) = (100.0_f32, 50.0_f32, 300.0_f32, 80.0_f32);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let rx = w * 0.5;
        let ry = h * 0.5;

        let path = build_ellipse_bezier_path(x, y, w, h).expect("valid ellipse");
        assert_eq!(path.start, [cx, y]);
        assert_eq!(path.segments[3].to, path.start, "ellipse path must be closed");

        let mut prev = path.start;
        for seg in path.segments {
            for step in 1..10 {
                let t = step as f32 / 10.0;
                let pt = eval_cubic(prev, seg.control_a, seg.control_b, seg.to, t);
                let nx = (pt[0] - cx) / rx;
                let ny = (pt[1] - cy) / ry;
                let r_sq = nx * nx + ny * ny;
                assert!(
                    (r_sq - 1.0).abs() < 0.002,
                    "point {pt:?} deviates from true ellipse equation (r^2={r_sq})"
                );
            }
            prev = seg.to;
        }

        // 在 t=0.5（第一象限中点）处，真正椭圆的 y 明显低于顶边 y=50（绝不是圆角矩形顶部的水平直段）
        let mid_q1 = eval_cubic(
            path.start,
            path.segments[0].control_a,
            path.segments[0].control_b,
            path.segments[0].to,
            0.5,
        );
        let expected_y = cy - ry * std::f32::consts::FRAC_1_SQRT_2;
        assert!((mid_q1[1] - expected_y).abs() < 0.2);
        assert!(mid_q1[1] > y + 8.0, "must curve downward rather than stay flat like a stadium");

        // 退化尺寸返回 None
        assert!(build_ellipse_bezier_path(0.0, 0.0, 0.0, 40.0).is_none());
        assert!(build_ellipse_bezier_path(0.0, 0.0, 40.0, 0.1).is_none());
    }

    #[test]
    fn watercolor_trail_alpha_fades_smoothly_over_500ms() {
        assert!((watercolor_trail_alpha(0.0) - 1.0).abs() < 1e-6);
        let mid = watercolor_trail_alpha(250.0);
        assert!(mid > 0.2 && mid < 0.3, "expected smooth quadratic decay at 250ms, got {mid}");
        assert!(watercolor_trail_alpha(499.0) > 0.0);
        assert_eq!(watercolor_trail_alpha(500.0), 0.0);
        assert_eq!(watercolor_trail_alpha(750.0), 0.0);
    }
}
