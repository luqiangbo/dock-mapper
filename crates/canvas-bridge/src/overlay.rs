use gpui_kit::gpui::{
    BorderStyle, Bounds, Corners, Edges, Hsla, Pixels, Window, fill, point, px, quad, rgba, size,
    transparent_black,
};

use crate::protocol::{OverlaySnapshot, RectF, ViewportState};

const MASK_DIM_COLOR: u32 = 0x0000_008C; // 选区外暗色蒙版 (~55% alpha)
const ACCENT_BLUE: u32 = 0x1677_FFFF; // 选中框 / 选区主色
const HOVER_BLUE: u32 = 0x1677_FFAA; // 悬停探测高亮
const SNAP_GUIDE_RED: u32 = 0xFF4D_4FFF; // 对齐吸附参考线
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

    // 4. 当前选中节点包围盒 + 8 向手柄
    if let Some(sel) = snapshot.selection_bounds {
        let b = world_rect_to_bounds(canvas_bounds, viewport, sel);
        paint_box_outline(window, b, rgba(ACCENT_BLUE).into(), 1.5);
        if snapshot.show_resize_handles {
            paint_eight_handles(window, b);
        }
    }

    // 5. 对齐吸附参考线
    for guide in &snapshot.snap_guides {
        let x1 = world_x_to_screen(canvas_bounds, viewport, guide.start[0]);
        let y1 = world_y_to_screen(canvas_bounds, viewport, guide.start[1]);
        let x2 = world_x_to_screen(canvas_bounds, viewport, guide.end[0]);
        let y2 = world_y_to_screen(canvas_bounds, viewport, guide.end[1]);

        let min_x = x1.min(x2);
        let min_y = y1.min(y2);
        let w = (x2 - x1).abs().max(1.0);
        let h = (y2 - y1).abs().max(1.0);

        window.paint_quad(fill(
            Bounds::new(point(px(min_x), px(min_y)), size(px(w), px(h))),
            rgba(SNAP_GUIDE_RED),
        ));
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
