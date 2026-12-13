use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, OcrRecognizedBlock, RecordLaunchRequest, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasPointerEvent, CanvasViewEvent, DraftPreview, FrameSource, OcrOverlayBlock,
    RectF, SessionPort, ViewportState,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use core_session::capture_doc::{
    DEFAULT_ANNOTATION_COLOR, ocr_physical_px_to_world_rect, snap_endpoint_angle,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Colorize as _, Selectable as _, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex,
    notification::Notification, v_flex,
};
use gpui_kit::gpui::{
    Anchor, AppContext as _, Context, CursorStyle, Div, Entity, FocusHandle, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    Styled, Subscription, Window, div, prelude::FluentBuilder as _, px, rgb, rgba,
    transparent_black,
};
use platform_win32::capture::capture::ActiveScreen;
use platform_win32::capture::element_detection::{ElementDetectMeta, query_elements_meta_blocking};
use platform_win32::capture::window_candidates;
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use recorder::{CropRect, MonitorRect};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static PIN_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureIntent {
    Normal,
    QuickOcr,
    RecordRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTool {
    Crop,
    Select,
    Brush,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Text,
    Mosaic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineTextKeyAction {
    PassToIme,
    Commit,
    Cancel,
    NewlineOrEdit,
}

/// PS 式原位文字输入按键状态机（中文 IME 组合态优先放行，防止拼写选词时误提交/误取消）。
pub(crate) fn decide_inline_text_key_action(
    key: &str,
    ctrl: bool,
    is_composing: bool,
) -> InlineTextKeyAction {
    if is_composing {
        return InlineTextKeyAction::PassToIme;
    }
    match key {
        "escape" => InlineTextKeyAction::Cancel,
        "enter" if ctrl => InlineTextKeyAction::Commit,
        _ => InlineTextKeyAction::NewlineOrEdit,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MosaicMode {
    Pixelate,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BeautifyPreset {
    None,
    Soft,
    Dark,
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureAsyncOp {
    Copy,
    Save,
    Pin,
    Ocr,
    Translate,
    Qr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarPlacement {
    Below,
    Above,
    InsideBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CropDragKind {
    Create,
    Move,
    ResizeNW,
    ResizeN,
    ResizeNE,
    ResizeE,
    ResizeSE,
    ResizeS,
    ResizeSW,
    ResizeW,
}

#[derive(Debug, Clone, Copy)]
struct CropInteraction {
    kind: CropDragKind,
    start_screen: [f32; 2],
    initial_crop: RectF,
}

#[derive(Debug, Clone)]
enum AnnotationDrag {
    Shape {
        tool: CaptureTool,
        start_world: [f32; 2],
        last_world: [f32; 2],
    },
    Freehand {
        points: Vec<[f32; 2]>,
    },
}

#[derive(Debug, Clone, Copy)]
struct PendingTextAnchor {
    screen_pos: [f32; 2],
    world_pos: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CaptureToolbarLayout {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    wrapped: bool,
    placement: ToolbarPlacement,
}

const HUD_MARGIN: f32 = 8.0;
const HUD_GAP: f32 = 8.0;
const HUD_BTN_W: f32 = 28.0;
const HUD_BTN_GAP: f32 = 4.0;
const HUD_SEP_W: f32 = 9.0;
const HUD_PAD_X: f32 = 16.0;
const HUD_SINGLE_ROW_H: f32 = 38.0;
const HUD_TWO_ROW_H: f32 = 72.0;
const CAPTURE_TOOLBAR_BUTTONS: usize = 20;
const CAPTURE_TOOLBAR_SEPARATORS: usize = 3;
const HANDLE_HIT_RADIUS: f32 = 10.0;

const STROKE_WIDTH_PRESETS: &[(f32, &str)] = &[(2.0, "细"), (4.0, "中"), (7.0, "粗")];
const RECT_RADIUS_PRESETS: &[(f32, &str)] = &[(0.0, "0"), (4.0, "4"), (8.0, "8"), (16.0, "16")];
const FONT_SIZE_PRESETS: &[(f32, &str)] = &[(14.0, "小"), (20.0, "中"), (28.0, "大")];
const MOSAIC_SIZE_PRESETS: &[(f32, &str)] = &[(8.0, "细"), (14.0, "中"), (22.0, "粗")];

fn capture_featured_colors() -> Vec<Hsla> {
    [
        0xEF4444u32, // 默认红
        0xF59E0B,    // 琥珀黄
        0x3B82F6,    // 亮蓝
        0x22C55E,    // 翠绿
        0x111827,    // 墨黑
        0xFFFFFF,    // 纯白
        0xA855F7,    // 紫色
        0x06B6D4,    // 青色
    ]
    .into_iter()
    .map(|hex| rgb(hex).into())
    .collect()
}

fn beautify_featured_colors() -> Vec<Hsla> {
    [
        0xE8EDF5u32,
        0x171B24,
        0xFFFFFF,
        0xDCE7FE,
        0xFDE8E8,
        0xDCFCE7,
        0xFEF3C7,
        0x1E293B,
    ]
    .into_iter()
    .map(|hex| rgb(hex).into())
    .collect()
}

fn parse_hex_u32_rgba(hex: &str) -> u32 {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return (v << 8) | 0xFF;
        }
    } else if s.len() == 8 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return v;
        }
    }
    0xEF44_44FF
}

fn parse_hex_to_hsla(hex: &str) -> Hsla {
    let rgba = parse_hex_u32_rgba(hex);
    rgb(rgba >> 8).into()
}

/// 根据选区水平中线居中定位主工具栏，按「选区下方 → 选区上方 → 选区内底部」自动翻转并钳制在工作区内。
fn compute_capture_toolbar_layout(
    crop: RectF,
    viewport_w: f32,
    viewport_h: f32,
    button_count: usize,
    separator_count: usize,
) -> CaptureToolbarLayout {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let avail_w = (vw - HUD_MARGIN * 2.0).max(160.0);

    let natural_w = HUD_PAD_X
        + (button_count as f32) * HUD_BTN_W
        + (button_count.saturating_sub(1) as f32) * HUD_BTN_GAP
        + (separator_count as f32) * HUD_SEP_W;

    let (width, height, wrapped) = if natural_w <= avail_w {
        (natural_w, HUD_SINGLE_ROW_H, false)
    } else {
        let two_row_w = ((natural_w * 0.56).max(260.0)).min(avail_w);
        (two_row_w, HUD_TWO_ROW_H, true)
    };

    let max_left = (vw - width - HUD_MARGIN).max(HUD_MARGIN);
    let crop_center_x = crop.x + crop.w * 0.5;
    let left = (crop_center_x - width * 0.5).clamp(HUD_MARGIN, max_left);

    let max_top = (vh - height - HUD_MARGIN).max(HUD_MARGIN);
    let below = crop.y + crop.h + HUD_GAP;
    let above = crop.y - height - HUD_GAP;

    let (top, placement) = if below + height + HUD_MARGIN <= vh {
        (below.clamp(HUD_MARGIN, max_top), ToolbarPlacement::Below)
    } else if above >= HUD_MARGIN {
        (above.clamp(HUD_MARGIN, max_top), ToolbarPlacement::Above)
    } else {
        let inside = (crop.y + crop.h - height - HUD_GAP).clamp(HUD_MARGIN, max_top);
        (inside, ToolbarPlacement::InsideBottom)
    };

    CaptureToolbarLayout {
        left,
        top,
        width,
        height,
        wrapped,
        placement,
    }
}

/// 为二级属性栏 / 二维码浮层计算以选区中线居中、紧邻主工具栏且不重叠、不越界的位置。
fn compute_secondary_hud_pos(
    crop: RectF,
    toolbar: &CaptureToolbarLayout,
    panel_w: f32,
    panel_h: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let clamped_w = panel_w.min((vw - HUD_MARGIN * 2.0).max(120.0));
    let crop_center_x = crop.x + crop.w * 0.5;
    let left = (crop_center_x - clamped_w * 0.5)
        .clamp(HUD_MARGIN, (vw - clamped_w - HUD_MARGIN).max(HUD_MARGIN));

    let below_bar = toolbar.top + toolbar.height + HUD_GAP;
    let above_bar = toolbar.top - panel_h - HUD_GAP;
    let max_top = (vh - panel_h - HUD_MARGIN).max(HUD_MARGIN);

    let top = match toolbar.placement {
        ToolbarPlacement::Below => {
            if below_bar + panel_h + HUD_MARGIN <= vh {
                below_bar
            } else if above_bar >= HUD_MARGIN {
                above_bar
            } else {
                max_top
            }
        }
        ToolbarPlacement::Above | ToolbarPlacement::InsideBottom => {
            if above_bar >= HUD_MARGIN {
                above_bar
            } else if below_bar + panel_h + HUD_MARGIN <= vh {
                below_bar
            } else {
                HUD_MARGIN
            }
        }
    };

    (left, top.clamp(HUD_MARGIN, max_top))
}

/// 计算状态提示胶囊位置：跟随选区框右上角，与左上角尺寸徽章左右呼应且互不遮挡；
/// 贴顶/贴右时自动向选区内侧或下方避让钳制。
fn compute_status_pill_pos(
    crop: Option<RectF>,
    size_badge_rect: Option<(f32, f32, f32, f32)>,
    pill_w: f32,
    pill_h: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let clamped_w = pill_w.min((vw - HUD_MARGIN * 2.0).max(140.0));
    let max_left = (vw - clamped_w - HUD_MARGIN).max(HUD_MARGIN);
    let max_top = (vh - pill_h - HUD_MARGIN).max(HUD_MARGIN);

    let Some(c) = crop else {
        return (HUD_MARGIN + 4.0, HUD_MARGIN + 4.0);
    };

    let mut left = (c.x + c.w - clamped_w).clamp(HUD_MARGIN, max_left);
    let mut top = if c.y >= pill_h + HUD_MARGIN + 4.0 {
        c.y - pill_h - 6.0
    } else {
        (c.y + 6.0).clamp(HUD_MARGIN, max_top)
    };

    // 若与左上角尺寸徽章发生碰撞，优先向右避让，再向下移入选区内侧右上角。
    if let Some((bx, by, bw, bh)) = size_badge_rect {
        let overlaps_x = left < bx + bw + 6.0 && left + clamped_w > bx - 6.0;
        let overlaps_y = top < by + bh + 4.0 && top + pill_h > by - 4.0;
        if overlaps_x && overlaps_y {
            let shifted_right = bx + bw + 8.0;
            if shifted_right + clamped_w + HUD_MARGIN <= vw {
                left = shifted_right;
            } else {
                top = (by + bh + 6.0).clamp(HUD_MARGIN, max_top);
            }
        }
    }

    (left.clamp(HUD_MARGIN, max_left), top.clamp(HUD_MARGIN, max_top))
}

fn hit_test_crop_drag(crop: RectF, pos: [f32; 2]) -> Option<CropDragKind> {
    let x0 = crop.x;
    let y0 = crop.y;
    let x1 = crop.x + crop.w;
    let y1 = crop.y + crop.h;
    let xm = crop.x + crop.w * 0.5;
    let ym = crop.y + crop.h * 0.5;
    let handles = [
        (CropDragKind::ResizeNW, x0, y0),
        (CropDragKind::ResizeN, xm, y0),
        (CropDragKind::ResizeNE, x1, y0),
        (CropDragKind::ResizeE, x1, ym),
        (CropDragKind::ResizeSE, x1, y1),
        (CropDragKind::ResizeS, xm, y1),
        (CropDragKind::ResizeSW, x0, y1),
        (CropDragKind::ResizeW, x0, ym),
    ];
    for (kind, hx, hy) in handles {
        if (pos[0] - hx).abs() <= HANDLE_HIT_RADIUS && (pos[1] - hy).abs() <= HANDLE_HIT_RADIUS {
            return Some(kind);
        }
    }
    if pos[0] >= x0 && pos[0] <= x1 && pos[1] >= y0 && pos[1] <= y1 {
        return Some(CropDragKind::Move);
    }
    None
}

fn apply_crop_interaction(
    inter: CropInteraction,
    cur: [f32; 2],
    viewport_w: f32,
    viewport_h: f32,
) -> RectF {
    let vw = viewport_w.max(16.0);
    let vh = viewport_h.max(16.0);
    let dx = cur[0] - inter.start_screen[0];
    let dy = cur[1] - inter.start_screen[1];
    let init = inter.initial_crop;

    match inter.kind {
        CropDragKind::Create => {
            let x0 = inter.start_screen[0].clamp(0.0, vw);
            let y0 = inter.start_screen[1].clamp(0.0, vh);
            let x1 = cur[0].clamp(0.0, vw);
            let y1 = cur[1].clamp(0.0, vh);
            RectF {
                x: x0.min(x1),
                y: y0.min(y1),
                w: (x1 - x0).abs(),
                h: (y1 - y0).abs(),
            }
        }
        CropDragKind::Move => {
            let nx = (init.x + dx).clamp(0.0, (vw - init.w).max(0.0));
            let ny = (init.y + dy).clamp(0.0, (vh - init.h).max(0.0));
            RectF {
                x: nx,
                y: ny,
                w: init.w,
                h: init.h,
            }
        }
        kind => {
            let mut l = init.x;
            let mut t = init.y;
            let mut r = init.x + init.w;
            let mut b = init.y + init.h;
            match kind {
                CropDragKind::ResizeNW => {
                    l += dx;
                    t += dy;
                }
                CropDragKind::ResizeN => t += dy,
                CropDragKind::ResizeNE => {
                    r += dx;
                    t += dy;
                }
                CropDragKind::ResizeE => r += dx,
                CropDragKind::ResizeSE => {
                    r += dx;
                    b += dy;
                }
                CropDragKind::ResizeS => b += dy,
                CropDragKind::ResizeSW => {
                    l += dx;
                    b += dy;
                }
                CropDragKind::ResizeW => l += dx,
                _ => {}
            }
            let x0 = l.min(r).clamp(0.0, vw);
            let x1 = l.max(r).clamp(0.0, vw);
            let y0 = t.min(b).clamp(0.0, vh);
            let y1 = t.max(b).clamp(0.0, vh);
            RectF {
                x: x0,
                y: y0,
                w: (x1 - x0).max(8.0),
                h: (y1 - y0).max(8.0),
            }
        }
    }
}

fn isolate_hud_events(el: Div) -> Div {
    el.occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

/// 全屏极速截图遮罩窗：
/// 下层为 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，
/// 上层以 `absolute()` 叠放居中浮动主/二级标注栏与选区右上角紧凑状态胶囊。
pub struct CaptureShell {
    services: AppServices,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    screen: ActiveScreen,
    scale_factor: f32,
    detect_meta: ElementDetectMeta,
    intent: CaptureIntent,

    active_tool: CaptureTool,
    annotation_color: String,
    stroke_width: f32,
    rect_corner_radius: f32,
    shape_filled: bool,
    text_font_size: f32,
    mosaic_mode: MosaicMode,
    mosaic_block_size: f32,

    beautify: BeautifyPreset,
    beautify_bg_hex: String,
    beautify_bar_open: bool,

    color_picker: Entity<ColorPickerState>,
    beautify_bg_picker: Entity<ColorPickerState>,
    text_input: Entity<TextareaState>,
    pending_text: Option<PendingTextAnchor>,

    crop_rect: Option<RectF>,
    crop_interaction: Option<CropInteraction>,
    hover_crop_handle: Option<CropDragKind>,
    annotation_drag: Option<AnnotationDrag>,
    crop_confirmed: bool,
    engine_active: bool,

    ocr_enabled: bool,
    ocr_busy: bool,
    ocr_origin_world: [f32; 2],
    ocr_blocks: Vec<OcrRecognizedBlock>,
    selected_ocr: HashSet<usize>,
    hovered_ocr: Option<usize>,

    qr_results: Vec<String>,
    status_message: Option<String>,
    uia_probe_seq: u64,
    uia_busy: bool,
    uia_pending: Option<(f64, f64)>,
    request_generation: RequestGeneration,
    export_busy: bool,
    active_async_op: Option<CaptureAsyncOp>,
    retryable_op: Option<CaptureAsyncOp>,

    focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl CaptureShell {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        services: AppServices,
        session: Arc<CoreSession>,
        initial_raw_capture: FrameSource,
        screen: ActiveScreen,
        scale_factor: f32,
        detect_meta: ElementDetectMeta,
        intent: CaptureIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_port: Arc<dyn SessionPort> = session.clone();
        let canvas = cx.new(|cx| {
            FigCanvasView::new(
                CanvasMode::QuickCapture,
                session_port,
                Some(initial_raw_capture),
                window,
                cx,
            )
        });

        let color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx)
                .default_value(parse_hex_to_hsla(DEFAULT_ANNOTATION_COLOR))
        });
        let beautify_bg_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(parse_hex_to_hsla("#E8EDF5"))
        });
        let text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .submit_on_enter(false)
                .soft_wrap(true)
        });

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&canvas, window, |this, _, event, window, cx| {
                if let CanvasViewEvent::Pointer { event, viewport } = event {
                    this.handle_overlay_pointer(event.clone(), *viewport, window, cx);
                }
            }),
        );
        subs.push(cx.subscribe_in(
            &color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, _, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    this.annotation_color = color.to_hex();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &beautify_bg_picker,
            window,
            |this, _, ev: &ColorPickerEvent, _, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    this.beautify_bg_hex = color.to_hex();
                    let preset = if this.beautify == BeautifyPreset::None {
                        BeautifyPreset::Soft
                    } else {
                        this.beautify
                    };
                    this.apply_beautify(preset, cx);
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&text_input, window, |this, state, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary: true, .. } = ev {
                    if !state.read(cx).is_composing() {
                        this.commit_pending_text(window, cx);
                    }
                }
            }),
        );

        // 首帧已可见后再后台异步扫描窗口候选，不拖慢点击截图到上屏的首帧延迟。
        if detect_meta.window_candidates.is_empty() {
            let origin_x = screen.physical_origin_x;
            let origin_y = screen.physical_origin_y;
            let phys_w = screen.physical_width;
            let phys_h = screen.physical_height;
            let scale_f64 = scale_factor.max(0.5) as f64;
            cx.spawn(async move |this, cx| {
                let t0 = std::time::Instant::now();
                let candidates = cx
                    .background_executor()
                    .spawn(async move {
                        window_candidates::candidates_for_monitor(
                            origin_x, origin_y, phys_w, phys_h, scale_f64,
                        )
                    })
                    .await;
                tracing::debug!(
                    target: "dock_mapper::capture_perf",
                    candidates = candidates.len(),
                    elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
                    "首帧上屏后异步窗口候选扫描完成"
                );
                let _ = this.update(cx, |view, _| {
                    view.detect_meta.window_candidates = candidates;
                });
            })
            .detach();
        }

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let initial_hint = match intent {
            CaptureIntent::Normal => "拖动框选或单击窗口 · Esc 退出",
            CaptureIntent::QuickOcr => "框选区域后自动执行离线 OCR · Esc 退出",
            CaptureIntent::RecordRegion => "框选区域后进入区域录屏 · Esc 退出",
        };

        Self {
            services,
            session,
            canvas,
            screen,
            scale_factor: scale_factor.max(0.5),
            detect_meta,
            intent,
            active_tool: CaptureTool::Crop,
            annotation_color: DEFAULT_ANNOTATION_COLOR.to_string(),
            stroke_width: 4.0,
            rect_corner_radius: 4.0,
            shape_filled: false,
            text_font_size: 20.0,
            mosaic_mode: MosaicMode::Pixelate,
            mosaic_block_size: 14.0,
            beautify: BeautifyPreset::None,
            beautify_bg_hex: "#E8EDF5".to_string(),
            beautify_bar_open: false,
            color_picker,
            beautify_bg_picker,
            text_input,
            pending_text: None,
            crop_rect: None,
            crop_interaction: None,
            hover_crop_handle: None,
            annotation_drag: None,
            crop_confirmed: false,
            engine_active: false,
            ocr_enabled: false,
            ocr_busy: false,
            ocr_origin_world: [0.0, 0.0],
            ocr_blocks: Vec::new(),
            selected_ocr: HashSet::new(),
            hovered_ocr: None,
            qr_results: Vec::new(),
            status_message: Some(initial_hint.into()),
            uia_probe_seq: 0,
            uia_busy: false,
            uia_pending: None,
            request_generation: RequestGeneration::default(),
            export_busy: false,
            active_async_op: None,
            retryable_op: None,
            focus_handle,
            _subs: subs,
        }
    }

    fn effective_crop_logical(&self) -> RectF {
        self.crop_rect.unwrap_or(RectF {
            x: 0.0,
            y: 0.0,
            w: (self.screen.physical_width as f32 / self.scale_factor).max(1.0),
            h: (self.screen.physical_height as f32 / self.scale_factor).max(1.0),
        })
    }

    fn enter_engine_if_needed(&mut self, cx: &mut Context<Self>) {
        if !self.engine_active {
            self.engine_active = true;
            self.canvas.update(cx, |canvas, cx| {
                canvas.enter_engine_rendering(cx);
            });
        }
    }

    fn cancel_uia_probe(&mut self) {
        self.uia_pending = None;
        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
    }

    fn clear_draft_preview(&mut self, cx: &mut Context<Self>) {
        self.annotation_drag = None;
        if let Err(err) = self.session.update_overlay(|o| {
            o.draft_preview = None;
        }) {
            tracing::warn!("清除交互预览失败：{err}");
        }
        self.canvas.update(cx, |_, cx| cx.notify());
    }

    fn annotation_rgba_u32(&self) -> u32 {
        parse_hex_u32_rgba(&self.annotation_color)
    }

    fn commit_pending_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor) = self.pending_text.take() else {
            return;
        };
        let text = self.text_input.read(cx).value().trim().to_string();
        self.text_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        window.focus(&self.focus_handle, cx);
        if text.is_empty() {
            cx.notify();
            return;
        }
        self.enter_engine_if_needed(cx);
        match self.session.run_command(
            "capture.addText",
            &json!({
                "x": anchor.world_pos[0],
                "y": anchor.world_pos[1],
                "text": text,
                "color": self.annotation_color,
                "fontSize": self.text_font_size,
            })
            .to_string(),
        ) {
            Ok(()) => {
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
                self.status_message = Some("已添加文字标注".into());
            }
            Err(err) => {
                self.status_message = Some(format!("添加文字失败：{err}"));
            }
        }
        cx.notify();
    }

    fn commit_active_annotation_drag(
        &mut self,
        end_world: [f32; 2],
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.annotation_drag.take() else {
            return;
        };
        let t0 = std::time::Instant::now();
        if let Err(err) = self.session.update_overlay(|o| o.draft_preview = None) {
            tracing::warn!("清除交互预览失败：{err}");
        }

        let color = self.annotation_color.clone();
        let sw = self.stroke_width;
        let corner_radius = self.rect_corner_radius;
        let filled = self.shape_filled;

        let res = match drag {
            AnnotationDrag::Freehand { mut points } => {
                if points
                    .last()
                    .is_none_or(|p| (p[0] - end_world[0]).hypot(p[1] - end_world[1]) > 0.5)
                {
                    points.push(end_world);
                }
                if points.len() < 2 {
                    self.canvas.update(cx, |_, cx| cx.notify());
                    return;
                }
                self.enter_engine_if_needed(cx);
                let json_pts: Vec<[f32; 2]> = points;
                self.session.run_command(
                    "capture.addFreehand",
                    &json!({
                        "points": json_pts,
                        "color": color,
                        "strokeWidth": sw,
                    })
                    .to_string(),
                )
            }
            AnnotationDrag::Shape {
                tool, start_world, ..
            } => {
                let effective_end = if matches!(tool, CaptureTool::Line | CaptureTool::Arrow) {
                    snap_endpoint_angle(start_world, end_world, shift)
                } else {
                    end_world
                };
                let dx = (effective_end[0] - start_world[0]).abs();
                let dy = (effective_end[1] - start_world[1]).abs();
                if tool != CaptureTool::Mosaic && dx < 2.0 && dy < 2.0 {
                    self.canvas.update(cx, |_, cx| cx.notify());
                    return;
                }
                self.enter_engine_if_needed(cx);
                match tool {
                    CaptureTool::Rectangle | CaptureTool::Ellipse => {
                        let cmd = if tool == CaptureTool::Ellipse {
                            "capture.addEllipse"
                        } else {
                            "capture.addRect"
                        };
                        self.session.run_command(
                            cmd,
                            &json!({
                                "x": start_world[0].min(effective_end[0]),
                                "y": start_world[1].min(effective_end[1]),
                                "width": dx.max(2.0),
                                "height": dy.max(2.0),
                                "color": color,
                                "strokeWidth": sw,
                                "filled": filled,
                                "cornerRadius": corner_radius,
                            })
                            .to_string(),
                        )
                    }
                    CaptureTool::Line => self.session.run_command(
                        "capture.addLine",
                        &json!({
                            "start": start_world,
                            "end": effective_end,
                            "color": color,
                            "strokeWidth": sw,
                        })
                        .to_string(),
                    ),
                    CaptureTool::Arrow => self.session.run_command(
                        "capture.addArrow",
                        &json!({
                            "start": start_world,
                            "end": effective_end,
                            "color": color,
                            "strokeWidth": sw,
                        })
                        .to_string(),
                    ),
                    CaptureTool::Mosaic => {
                        let (bx, by, bw, bh) = if dx >= 6.0 && dy >= 6.0 {
                            (
                                start_world[0].min(effective_end[0]),
                                start_world[1].min(effective_end[1]),
                                dx,
                                dy,
                            )
                        } else {
                            let crop = self.effective_crop_logical();
                            let bw = (crop.w * 0.3).clamp(48.0, 220.0);
                            let bh = (crop.h * 0.16).clamp(28.0, 100.0);
                            (
                                effective_end[0] - bw * 0.5,
                                effective_end[1] - bh * 0.5,
                                bw,
                                bh,
                            )
                        };
                        let mode = match self.mosaic_mode {
                            MosaicMode::Pixelate => "mosaic",
                            MosaicMode::Blur => "blur",
                        };
                        self.session.run_command(
                            "capture.addMosaic",
                            &json!({
                                "x": bx,
                                "y": by,
                                "width": bw,
                                "height": bh,
                                "blockSize": self.mosaic_block_size,
                                "radius": self.mosaic_block_size * 1.4,
                                "mode": mode,
                            })
                            .to_string(),
                        )
                    }
                    _ => Ok(()),
                }
            }
        };

        tracing::debug!(
            target: "dock_mapper::capture_perf",
            elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
            ok = res.is_ok(),
            "松手提交标注命令耗时"
        );
        match res {
            Ok(()) => {
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => {
                self.status_message = Some(format!("提交标注失败：{err}"));
            }
        }
        cx.notify();
    }

    fn handle_annotation_draft_pointer(
        &mut self,
        tool: CaptureTool,
        event: CanvasPointerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tool == CaptureTool::Text {
            match event {
                CanvasPointerEvent::Down {
                    screen_pos,
                    world_pos,
                    button: 0,
                    ..
                }
                | CanvasPointerEvent::DoubleClick {
                    screen_pos,
                    world_pos,
                    ..
                } => {
                    if self.pending_text.is_some() {
                        if self.text_input.read(cx).is_composing() {
                            return;
                        }
                        let has_text = !self.text_input.read(cx).value().trim().is_empty();
                        if has_text {
                            // PS 习惯：点击画布他处无缝提交当前文字并退出编辑态
                            self.commit_pending_text(window, cx);
                            return;
                        }
                    }
                    self.pending_text = Some(PendingTextAnchor {
                        screen_pos,
                        world_pos,
                    });
                    self.text_input.update(cx, |i, cx| {
                        i.set_value("", window, cx);
                        i.focus(window, cx);
                    });
                    cx.notify();
                }
                CanvasPointerEvent::Down { button: 1, .. } => {
                    if self.pending_text.is_some() && !self.text_input.read(cx).is_composing() {
                        self.pending_text = None;
                        window.focus(&self.focus_handle, cx);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }

        match event {
            CanvasPointerEvent::Down {
                world_pos,
                button: 0,
                ..
            }
            | CanvasPointerEvent::DoubleClick { world_pos, .. } => {
                self.cancel_uia_probe();
                let color_rgba = self.annotation_rgba_u32();
                if tool == CaptureTool::Brush {
                    let pts = vec![world_pos];
                    self.annotation_drag = Some(AnnotationDrag::Freehand { points: pts.clone() });
                    let preview = Some(DraftPreview::Freehand {
                        points: pts,
                        color_rgba,
                        stroke_width: self.stroke_width,
                    });
                    if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                        tracing::warn!("更新手绘预览失败：{err}");
                    }
                } else {
                    self.annotation_drag = Some(AnnotationDrag::Shape {
                        tool,
                        start_world: world_pos,
                        last_world: world_pos,
                    });
                    let preview = build_draft_preview(
                        tool,
                        world_pos,
                        world_pos,
                        color_rgba,
                        self.stroke_width,
                        self.shape_filled,
                        self.rect_corner_radius,
                    );
                    if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                        tracing::warn!("更新交互预览失败：{err}");
                    }
                }
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Move {
                world_pos, shift, ..
            } => {
                let color_rgba = self.annotation_rgba_u32();
                let sw = self.stroke_width;
                let filled = self.shape_filled;
                let corner_radius = self.rect_corner_radius;
                let preview = match self.annotation_drag.as_mut() {
                    Some(AnnotationDrag::Freehand { points }) => {
                        let should_push = points.last().is_none_or(|last| {
                            (world_pos[0] - last[0]).hypot(world_pos[1] - last[1]) >= 2.0
                        });
                        if should_push {
                            points.push(world_pos);
                        }
                        Some(DraftPreview::Freehand {
                            points: points.clone(),
                            color_rgba,
                            stroke_width: sw,
                        })
                    }
                    Some(AnnotationDrag::Shape {
                        tool: drag_tool,
                        start_world,
                        last_world,
                    }) => {
                        let effective_end =
                            if matches!(*drag_tool, CaptureTool::Line | CaptureTool::Arrow) {
                                snap_endpoint_angle(*start_world, world_pos, shift)
                            } else {
                                world_pos
                            };
                        *last_world = effective_end;
                        build_draft_preview(
                            *drag_tool,
                            *start_world,
                            effective_end,
                            color_rgba,
                            sw,
                            filled,
                            corner_radius,
                        )
                    }
                    None => return,
                };
                if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                    tracing::warn!("更新交互预览失败：{err}");
                }
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Up {
                world_pos,
                button: 0,
                shift,
                ..
            } => {
                self.commit_active_annotation_drag(world_pos, shift, cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.annotation_drag.is_some() {
                    self.clear_draft_preview(cx);
                }
            }
            _ => {}
        }
    }

    fn handle_overlay_pointer(
        &mut self,
        event: CanvasPointerEvent,
        _viewport: ViewportState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_busy {
            return;
        }
        if self.ocr_enabled && self.crop_confirmed {
            self.handle_ocr_pointer(event, cx);
            return;
        }
        if uses_lightweight_draft_preview(self.active_tool) || self.active_tool == CaptureTool::Text
        {
            self.handle_annotation_draft_pointer(self.active_tool, event, window, cx);
            return;
        }

        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);

        match event {
            CanvasPointerEvent::Hover { screen_pos, .. } => {
                if self.crop_confirmed {
                    let next_handle = self
                        .crop_rect
                        .and_then(|c| hit_test_crop_drag(c, screen_pos));
                    if next_handle != self.hover_crop_handle {
                        self.hover_crop_handle = next_handle;
                        cx.notify();
                    }
                } else if should_probe_uia(
                    self.active_tool,
                    self.crop_confirmed,
                    self.crop_interaction.is_some(),
                ) {
                    self.probe_element_under_cursor(screen_pos[0] as f64, screen_pos[1] as f64, cx);
                }
            }
            CanvasPointerEvent::Down {
                screen_pos,
                button: 0,
                ..
            }
            | CanvasPointerEvent::DoubleClick { screen_pos, .. } => {
                self.cancel_uia_probe();
                if self.crop_confirmed {
                    if let Some(crop) = self.crop_rect {
                        if let Some(kind) = hit_test_crop_drag(crop, screen_pos) {
                            self.invalidate_results();
                            self.crop_interaction = Some(CropInteraction {
                                kind,
                                start_screen: screen_pos,
                                initial_crop: crop,
                            });
                            cx.notify();
                            return;
                        }
                    }
                }
                self.invalidate_results();
                self.crop_confirmed = false;
                let init = RectF {
                    x: screen_pos[0],
                    y: screen_pos[1],
                    w: 0.0,
                    h: 0.0,
                };
                self.crop_rect = Some(init);
                self.crop_interaction = Some(CropInteraction {
                    kind: CropDragKind::Create,
                    start_screen: screen_pos,
                    initial_crop: init,
                });
                self.sync_crop_overlay(cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.crop_confirmed || self.crop_rect.is_some() {
                    self.invalidate_results();
                    self.crop_rect = None;
                    self.crop_confirmed = false;
                    self.crop_interaction = None;
                    self.hover_crop_handle = None;
                    self.ocr_enabled = false;
                    self.ocr_blocks.clear();
                    self.selected_ocr.clear();
                    self.sync_crop_overlay(cx);
                } else {
                    window.remove_window();
                }
            }
            CanvasPointerEvent::Move { screen_pos, .. } => {
                if let Some(inter) = self.crop_interaction {
                    self.crop_rect = Some(apply_crop_interaction(inter, screen_pos, vw, vh));
                    self.sync_crop_overlay(cx);
                }
            }
            CanvasPointerEvent::Up {
                screen_pos,
                button: 0,
                ..
            } => {
                let Some(inter) = self.crop_interaction.take() else {
                    return;
                };
                let next = apply_crop_interaction(inter, screen_pos, vw, vh);
                if inter.kind != CropDragKind::Create {
                    self.crop_rect = Some(next);
                    self.crop_confirmed = true;
                    self.sync_crop_overlay(cx);
                    return;
                }
                if next.w >= 8.0 && next.h >= 8.0 {
                    self.crop_rect = Some(next);
                    self.confirm_crop(window, cx);
                } else if let Ok(overlay) = self.session.overlay_snapshot() {
                    if let Some(detected) = overlay.detected_window_rect {
                        self.crop_rect = Some(detected);
                        self.confirm_crop(window, cx);
                    } else {
                        self.crop_rect = None;
                        self.sync_crop_overlay(cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn confirm_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_uia_probe();
        self.crop_confirmed = true;
        self.sync_crop_overlay(cx);
        if self.intent == CaptureIntent::RecordRegion {
            self.switch_to_region_record(window, cx);
            return;
        }
        self.status_message = Some("选区已就绪".into());
        if self.intent == CaptureIntent::QuickOcr {
            self.run_ocr(cx);
        }
        cx.notify();
    }

    fn probe_element_under_cursor(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        if let Some(candidate) = self.detect_meta.hit_window_candidate(x, y) {
            let immediate = RectF {
                x: candidate.x as f32,
                y: candidate.y as f32,
                w: candidate.width as f32,
                h: candidate.height as f32,
            };
            if let Err(err) = self.session.update_overlay(|o| {
                o.detected_window_rect = Some(immediate);
            }) {
                tracing::warn!("更新窗口吸附框失败：{err}");
            }
            self.canvas.update(cx, |_, cx| cx.notify());
        }

        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
        self.uia_pending = Some((x, y));
        if self.uia_busy {
            return;
        }
        self.uia_busy = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                let next = this.update(cx, |view, _| {
                    if view.crop_confirmed || view.crop_interaction.is_some() {
                        view.uia_pending = None;
                    }
                    view.uia_pending
                        .take()
                        .map(|(x, y)| (view.uia_probe_seq, view.detect_meta.clone(), x, y))
                });
                let Ok(Some((seq, meta, x, y))) = next else {
                    if let Err(err) = this.update(cx, |view, _| view.uia_busy = false) {
                        tracing::debug!("探测窗口已关闭：{err}");
                    }
                    break;
                };
                let found = cx
                    .background_executor()
                    .spawn(async move { query_elements_meta_blocking(&meta, x, y) })
                    .await;
                if this
                    .update(cx, |view, cx| {
                        if seq != view.uia_probe_seq
                            || view.crop_confirmed
                            || view.crop_interaction.is_some()
                        {
                            return;
                        }
                        match found {
                            Ok(items) => {
                                if let Some(item) = items.first() {
                                    let rect = RectF {
                                        x: item.x as f32,
                                        y: item.y as f32,
                                        w: item.width as f32,
                                        h: item.height as f32,
                                    };
                                    if let Err(err) = view
                                        .session
                                        .update_overlay(|o| o.detected_window_rect = Some(rect))
                                    {
                                        tracing::warn!("更新 UIA 探测框失败：{err}");
                                    }
                                    view.canvas.update(cx, |_, cx| cx.notify());
                                }
                            }
                            Err(err) => tracing::debug!("UIA 探测失败，保留窗口候选框：{err}"),
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn invalidate_results(&mut self) {
        self.request_generation.advance();
        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
        self.ocr_busy = false;
        self.ocr_enabled = false;
        self.ocr_blocks.clear();
        self.selected_ocr.clear();
        self.hovered_ocr = None;
        self.qr_results.clear();
        self.retryable_op = None;
        if matches!(
            self.active_async_op,
            Some(CaptureAsyncOp::Ocr | CaptureAsyncOp::Translate | CaptureAsyncOp::Qr)
        ) {
            self.active_async_op = None;
        }
    }

    fn sync_crop_overlay(&mut self, cx: &mut Context<Self>) {
        let crop = self.crop_rect;
        let show_handles = self.crop_confirmed && self.active_tool == CaptureTool::Crop;
        if let Err(err) = self.session.update_overlay(|o| {
            o.capture_crop = crop;
            o.show_resize_handles = show_handles;
            if crop.is_some() {
                o.detected_window_rect = None;
            }
            if !self.ocr_enabled {
                o.ocr_blocks.clear();
            }
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |c, cx| {
            c.set_render_crop_world(crop);
            cx.notify();
        });
        cx.notify();
    }

    fn sync_ocr_overlay(&mut self, cx: &mut Context<Self>) {
        let scale = self.scale_factor;
        let origin = self.ocr_origin_world;
        let blocks: Vec<OcrOverlayBlock> = if self.ocr_enabled {
            self.ocr_blocks
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let [x, y, w, h] =
                        ocr_physical_px_to_world_rect(b.x, b.y, b.width, b.height, scale, origin);
                    OcrOverlayBlock {
                        id: i as u64,
                        bounds_world: RectF { x, y, w, h },
                        hovered: self.hovered_ocr == Some(i),
                        selected: self.selected_ocr.contains(&i),
                        inline_translation: None,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        if let Err(err) = self.session.update_overlay(|o| {
            o.ocr_blocks = blocks;
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn handle_ocr_pointer(&mut self, event: CanvasPointerEvent, cx: &mut Context<Self>) {
        let hit_at = |world: [f32; 2]| -> Option<usize> {
            let scale = self.scale_factor;
            let origin = self.ocr_origin_world;
            self.ocr_blocks.iter().enumerate().find_map(|(i, b)| {
                let [x, y, w, h] =
                    ocr_physical_px_to_world_rect(b.x, b.y, b.width, b.height, scale, origin);
                if world[0] >= x && world[1] >= y && world[0] <= x + w && world[1] <= y + h {
                    Some(i)
                } else {
                    None
                }
            })
        };

        match event {
            CanvasPointerEvent::Hover { world_pos, .. } => {
                let next = hit_at(world_pos);
                if next != self.hovered_ocr {
                    self.hovered_ocr = next;
                    self.sync_ocr_overlay(cx);
                }
            }
            CanvasPointerEvent::Down {
                world_pos,
                button: 0,
                ..
            } => {
                if let Some(idx) = hit_at(world_pos) {
                    if !self.selected_ocr.remove(&idx) {
                        self.selected_ocr.insert(idx);
                    }
                    self.sync_ocr_overlay(cx);
                    self.copy_selected_ocr_text(cx);
                }
            }
            _ => {}
        }
    }

    fn copy_selected_ocr_text(&mut self, cx: &mut Context<Self>) {
        let mut indices: Vec<usize> = if self.selected_ocr.is_empty() {
            (0..self.ocr_blocks.len()).collect()
        } else {
            self.selected_ocr.iter().copied().collect()
        };
        indices.sort_unstable();
        let text = indices
            .into_iter()
            .filter_map(|i| self.ocr_blocks.get(i).map(|b| b.text.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return;
        }
        match platform_win32::capture::clipboard::write_text(text) {
            Ok(()) => {
                self.status_message = Some("已复制 OCR 文本".into());
            }
            Err(err) => {
                self.status_message = Some(format!("复制失败：{err}"));
            }
        }
        cx.notify();
    }

    fn select_tool(&mut self, tool: CaptureTool, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
        }
        self.invalidate_results();
        self.cancel_uia_probe();
        self.clear_draft_preview(cx);
        self.beautify_bar_open = false;
        self.active_tool = tool;
        self.ocr_enabled = false;
        self.sync_ocr_overlay(cx);
        self.sync_crop_overlay(cx);

        if tool == CaptureTool::Crop {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some("可拖动边框调整选区".into());
            cx.notify();
            return;
        }

        if uses_lightweight_draft_preview(tool) || tool == CaptureTool::Text {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some(match tool {
                CaptureTool::Brush => "画笔模式".into(),
                CaptureTool::Rectangle => "矩形标注".into(),
                CaptureTool::Ellipse => "椭圆标注".into(),
                CaptureTool::Line => "直线标注（按住 Shift 吸附角度）".into(),
                CaptureTool::Arrow => "箭头标注（按住 Shift 吸附角度）".into(),
                CaptureTool::Text => "点击画面直接输入文字（Ctrl+Enter 提交）".into(),
                CaptureTool::Mosaic => "拖动涂抹马赛克".into(),
                _ => "绘制标注".into(),
            });
            cx.notify();
            return;
        }

        // CaptureTool::Select — 直接进入引擎交互选择/移动标注
        self.enter_engine_if_needed(cx);
        if let Err(err) = self.session.run_command("tool.move", "{}") {
            self.status_message = Some(format!("切换工具失败：{err}"));
        } else {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(true));
            self.status_message = Some("选择并调整标注".into());
        }
        cx.notify();
    }

    fn run_undo_redo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        let cmd = if redo { "edit.redo" } else { "edit.undo" };
        self.enter_engine_if_needed(cx);
        if let Err(err) = self.session.run_command(cmd, "{}") {
            self.status_message = Some(format!("{}失败：{err}", if redo { "重做" } else { "撤销" }));
        } else {
            self.canvas
                .update(cx, |c, cx| c.notify_document_changed(cx));
            self.status_message = Some(if redo { "已重做" } else { "已撤销" }.into());
        }
        cx.notify();
    }

    fn apply_beautify(&mut self, preset: BeautifyPreset, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        let frame_id = match self.session.ensure_screenshot_injected() {
            Ok(id) => id,
            Err(err) => {
                self.status_message = Some(format!("加载底图失败：{err}"));
                cx.notify();
                return;
            }
        };
        // 截图美化需要整体页面背景色与圆角阴影，切换为完整引擎帧渲染。
        self.engine_active = true;
        self.canvas
            .update(cx, |c, cx| c.set_layered_capture_mode(false, cx));
        let preset_name = match preset {
            BeautifyPreset::Soft => "soft",
            BeautifyPreset::Dark => "dark",
            BeautifyPreset::Flat | BeautifyPreset::None => "flat",
        };
        let payload = json!({
            "frame": frame_id,
            "preset": preset_name,
            "background": self.beautify_bg_hex,
        });
        match self
            .session
            .run_command("capture.beautify", &payload.to_string())
        {
            Ok(()) => {
                self.beautify = preset;
                self.status_message = Some("已应用截图美化".into());
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => self.status_message = Some(format!("美化失败：{err}")),
        }
        cx.notify();
    }

    fn run_ocr(&mut self, cx: &mut Context<Self>) {
        if self.ocr_busy || self.export_busy {
            return;
        }
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        let scale = self.scale_factor as f64;
        self.ocr_busy = true;
        self.active_async_op = Some(CaptureAsyncOp::Ocr);
        self.retryable_op = None;
        self.ocr_origin_world = [crop.x, crop.y];
        self.status_message = Some("正在识别文字…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = session.export_crop_png_bytes(crop, scale)?;
                    ocr.recognize_png(png)
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                view.ocr_busy = false;
                if view.active_async_op == Some(CaptureAsyncOp::Ocr) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(out) => {
                        let count = out.blocks.len();
                        view.ocr_blocks = out.blocks;
                        view.selected_ocr.clear();
                        view.hovered_ocr = None;
                        view.ocr_enabled = true;
                        view.retryable_op = None;
                        view.canvas
                            .update(cx, |c, _| c.set_forward_pointer_to_session(false));
                        view.sync_ocr_overlay(cx);
                        view.status_message = Some(if count == 0 {
                            "未识别到文字".into()
                        } else {
                            format!("识别到 {count} 处文本，点击复制")
                        });
                    }
                    Err(e) => {
                        view.retryable_op = Some(CaptureAsyncOp::Ocr);
                        view.status_message = Some(format!("OCR 失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("OCR 回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn run_inline_translate(&mut self, cx: &mut Context<Self>) {
        if self.ocr_busy || self.export_busy {
            return;
        }
        self.enter_engine_if_needed(cx);
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let existing_blocks = self.ocr_blocks.clone();
        let existing_origin = self.ocr_origin_world;
        let scale = self.scale_factor;
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        self.ocr_busy = true;
        self.active_async_op = Some(CaptureAsyncOp::Translate);
        self.retryable_op = None;
        self.status_message = Some("正在翻译…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let frame_id = session.ensure_screenshot_injected()?;
                    let (blocks, origin_world) = if existing_blocks.is_empty() {
                        let png = session.export_crop_png_bytes(crop, scale as f64)?;
                        (ocr.recognize_png(png)?.blocks, [crop.x, crop.y])
                    } else {
                        (existing_blocks, existing_origin)
                    };
                    if blocks.is_empty() {
                        return Err("未识别到可翻译文本".into());
                    }
                    let translated = ocr.translate_blocks(blocks)?;
                    let offset_px_x = origin_world[0] * scale;
                    let offset_px_y = origin_world[1] * scale;
                    let payload_blocks: Vec<serde_json::Value> = translated
                        .into_iter()
                        .map(|t| {
                            json!({
                                "rect_px": [
                                    (t.rect_px[0] + offset_px_x).max(0.0),
                                    (t.rect_px[1] + offset_px_y).max(0.0),
                                    t.rect_px[2],
                                    t.rect_px[3]
                                ],
                                "original": t.original,
                                "translated": t.translated
                            })
                        })
                        .collect();
                    Ok::<_, String>(
                        json!({ "frame": frame_id, "scale_factor": scale, "blocks": payload_blocks }),
                    )
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                view.ocr_busy = false;
                if view.active_async_op == Some(CaptureAsyncOp::Translate) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(payload) => {
                        let count = payload["blocks"].as_array().map_or(0, Vec::len);
                        if let Err(err) = view
                            .session
                            .run_command("capture.translate", &payload.to_string())
                        {
                            view.retryable_op = Some(CaptureAsyncOp::Translate);
                            view.status_message = Some(format!("原位翻译失败：{err}"));
                            cx.notify();
                            return;
                        }
                        view.retryable_op = None;
                        view.ocr_enabled = false;
                        view.sync_ocr_overlay(cx);
                        view.canvas.update(cx, |c, cx| {
                            c.set_forward_pointer_to_session(true);
                            c.notify_document_changed(cx);
                        });
                        view.status_message = Some(format!("已生成 {count} 个译文图层"));
                    }
                    Err(e) => {
                        view.retryable_op = Some(CaptureAsyncOp::Translate);
                        view.status_message = Some(format!("原位翻译失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("翻译回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn decode_qr(&mut self, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.ocr_busy = false;
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        let scale = self.scale_factor as f64;
        self.active_async_op = Some(CaptureAsyncOp::Qr);
        self.retryable_op = None;
        self.status_message = Some("正在扫描二维码…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = session.export_crop_png_bytes(crop, scale)?;
                    ocr.decode_qr_png(&png)
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                if view.active_async_op == Some(CaptureAsyncOp::Qr) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(items) if items.is_empty() => {
                        view.qr_results.clear();
                        view.retryable_op = None;
                        view.status_message = Some("未检测到二维码".into());
                    }
                    Ok(items) => {
                        view.qr_results = items.into_iter().map(|i| i.content).collect();
                        view.status_message = Some(match view.qr_results.first() {
                            Some(first) => {
                                match platform_win32::capture::clipboard::write_text(first.clone())
                                {
                                    Ok(()) => {
                                        view.retryable_op = None;
                                        format!("解码 {} 个二维码并已复制", view.qr_results.len())
                                    }
                                    Err(err) => {
                                        view.retryable_op = Some(CaptureAsyncOp::Qr);
                                        format!("解码成功但复制失败：{err}")
                                    }
                                }
                            }
                            None => "未检测到二维码".into(),
                        });
                    }
                    Err(e) => {
                        view.retryable_op = Some(CaptureAsyncOp::Qr);
                        view.status_message = Some(format!("二维码解码失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("二维码回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn copy_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(0, window, cx);
    }
    fn save_capture_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(1, window, cx);
    }
    fn pin_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(2, window, cx);
    }

    fn export_capture(&mut self, action: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
        }
        let op = match action {
            0 => CaptureAsyncOp::Copy,
            1 => CaptureAsyncOp::Save,
            _ => CaptureAsyncOp::Pin,
        };
        self.export_busy = true;
        self.active_async_op = Some(op);
        self.retryable_op = None;
        self.status_message = Some(match op {
            CaptureAsyncOp::Copy => "正在复制…".into(),
            CaptureAsyncOp::Save => "正在保存 PNG…".into(),
            _ => "正在贴图…".into(),
        });
        let crop = self.effective_crop_logical();
        let scale = self.scale_factor;
        let session = self.session.clone();
        let services = self.services.clone();
        let origin = (self.screen.physical_origin_x, self.screen.physical_origin_y);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        0 => {
                            let img = session.export_crop_rgba(crop, scale as f64)?;
                            platform_win32::capture::clipboard::write_rgba(
                                img.width(),
                                img.height(),
                                img.as_raw(),
                            )?;
                        }
                        1 => {
                            let png = session.export_crop_png_bytes(crop, scale as f64)?;
                            let cfg = services.settings.load_settings();
                            let target = cfg
                                .save_directory
                                .join(timestamped_filename(&cfg.filename_prefix, "png"));
                            storage::paths::write_atomic(&target, &png)?;
                            if let Err(err) = services.storage.history.create(&png) {
                                return Ok(Some(format!(
                                    "已保存至 {}，历史写入失败：{err}",
                                    target.display()
                                )));
                            }
                            services.live.bump_history();
                        }
                        _ => {
                            let png = session.export_crop_png_bytes(crop, scale as f64)?;
                            let seq = PIN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                            let id =
                                format!("pin-{}-{seq}", timestamped_filename("capture", "png"));
                            let geometry = PinWindowGeometry {
                                x: origin.0 + (crop.x * scale).round() as i32,
                                y: origin.1 + (crop.y * scale).round() as i32,
                                width: (crop.w * scale).round().max(16.0) as u32,
                                height: (crop.h * scale).round().max(16.0) as u32,
                                scale: 1.0,
                                sequence: seq,
                            };
                            services.pins.create(
                                id,
                                Arc::from(png),
                                geometry,
                                PinOptions::default(),
                            )?;
                        }
                    }
                    Ok::<Option<String>, String>(None)
                })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                if view.active_async_op == Some(op) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(None) => window.remove_window(),
                    Ok(Some(warning)) => {
                        view.retryable_op = None;
                        view.status_message = Some(warning.clone());
                        window.push_notification(Notification::warning(warning), cx);
                    }
                    Err(err) => {
                        let msg = format!("操作失败：{err}");
                        view.retryable_op = Some(op);
                        view.status_message = Some(msg.clone());
                        window.push_notification(Notification::error(msg), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("截图处理完成时窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn retry_last_failed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(op) = self.retryable_op else {
            return;
        };
        match op {
            CaptureAsyncOp::Copy => self.copy_capture(window, cx),
            CaptureAsyncOp::Save => self.save_capture_png(window, cx),
            CaptureAsyncOp::Pin => self.pin_capture(window, cx),
            CaptureAsyncOp::Ocr => self.run_ocr(cx),
            CaptureAsyncOp::Translate => self.run_inline_translate(cx),
            CaptureAsyncOp::Qr => self.decode_qr(cx),
        }
    }

    fn open_in_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
        }
        self.invalidate_results();
        self.export_busy = true;
        self.status_message = Some("正在转入工作台…".into());
        let session = self.session.clone();
        let router = self.services.router.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    session.ensure_screenshot_injected()?;
                    session.update_overlay(|o| {
                        o.capture_crop = None;
                        o.detected_window_rect = None;
                        o.show_resize_handles = true;
                        o.ocr_blocks.clear();
                        o.draft_preview = None;
                    })?;
                    Ok::<Arc<CoreSession>, String>(session)
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                match res {
                    Ok(session) => {
                        router.open_session_in_studio("截图编辑".into(), session);
                        window.remove_window();
                    }
                    Err(err) => {
                        view.status_message = Some(format!("转入工作台失败：{err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn switch_to_region_record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.invalidate_results();
        let crop = self.effective_crop_logical();
        let max_w = self.screen.physical_width.max(2);
        let max_h = self.screen.physical_height.max(2);
        let rx = (crop.x * self.scale_factor)
            .round()
            .clamp(0.0, (max_w - 2) as f32) as u32;
        let ry = (crop.y * self.scale_factor)
            .round()
            .clamp(0.0, (max_h - 2) as f32) as u32;
        let rw = (crop.w * self.scale_factor)
            .round()
            .clamp(2.0, (max_w - rx) as f32) as u32;
        let rh = (crop.h * self.scale_factor)
            .round()
            .clamp(2.0, (max_h - ry) as f32) as u32;

        let cfg = self.services.settings.load_settings();
        let req = RecordLaunchRequest {
            monitor: MonitorRect {
                x: self.screen.physical_origin_x,
                y: self.screen.physical_origin_y,
                width: max_w,
                height: max_h,
            },
            crop: CropRect {
                x: rx,
                y: ry,
                width: rw,
                height: rh,
            }
            .aligned_even(),
            save_dir: cfg.save_directory,
            fps: cfg.record_fps,
            quality: cfg.record_quality,
            format: cfg.record_format,
            include_cursor: cfg.record_include_cursor,
        };
        if let Err(err) = req.crop.validate_within(max_w, max_h) {
            self.status_message = Some(format!("录屏区域无效：{err}"));
            cx.notify();
            return;
        }
        self.services.router.start_region_recording(req);
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_text.is_some() && self.text_input.focus_handle(cx).is_focused(window) {
            let composing = self.text_input.read(cx).is_composing();
            match decide_inline_text_key_action(
                event.keystroke.key.as_str(),
                event.keystroke.modifiers.control,
                composing,
            ) {
                InlineTextKeyAction::PassToIme | InlineTextKeyAction::NewlineOrEdit => return,
                InlineTextKeyAction::Commit => {
                    cx.stop_propagation();
                    self.commit_pending_text(window, cx);
                    return;
                }
                InlineTextKeyAction::Cancel => {
                    cx.stop_propagation();
                    self.pending_text = None;
                    self.text_input
                        .update(cx, |i, cx| i.set_value("", window, cx));
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                    return;
                }
            }
        }
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            if self.export_busy {
                return;
            }
            if self.pending_text.is_some() {
                self.pending_text = None;
                window.focus(&self.focus_handle, cx);
                cx.notify();
                return;
            }
            if self.ocr_enabled
                || !self.qr_results.is_empty()
                || self.ocr_busy
                || self.beautify_bar_open
            {
                self.beautify_bar_open = false;
                self.invalidate_results();
                self.sync_ocr_overlay(cx);
            } else if self.active_tool != CaptureTool::Crop {
                self.select_tool(CaptureTool::Crop, window, cx);
            } else if self.crop_rect.is_some() || self.crop_interaction.is_some() {
                self.invalidate_results();
                self.crop_rect = None;
                self.crop_confirmed = false;
                self.crop_interaction = None;
                self.hover_crop_handle = None;
                self.sync_crop_overlay(cx);
            } else {
                window.remove_window();
            }
            return;
        }
        if self.text_input.focus_handle(cx).is_focused(window) {
            return;
        }
        if event.keystroke.modifiers.control {
            match event.keystroke.key.as_str() {
                "c" => self.copy_capture(window, cx),
                "s" => self.save_capture_png(window, cx),
                "z" if event.keystroke.modifiers.shift => self.run_undo_redo(true, cx),
                "z" => self.run_undo_redo(false, cx),
                "y" => self.run_undo_redo(true, cx),
                _ => {}
            }
        }
    }

    fn current_cursor_style(&self) -> CursorStyle {
        match self.active_tool {
            CaptureTool::Crop => match self.hover_crop_handle {
                Some(CropDragKind::Move) => CursorStyle::OpenHand,
                Some(CropDragKind::ResizeN | CropDragKind::ResizeS) => CursorStyle::ResizeUpDown,
                Some(CropDragKind::ResizeE | CropDragKind::ResizeW) => CursorStyle::ResizeLeftRight,
                Some(CropDragKind::ResizeNW | CropDragKind::ResizeSE) => {
                    CursorStyle::ResizeUpLeftDownRight
                }
                Some(CropDragKind::ResizeNE | CropDragKind::ResizeSW) => {
                    CursorStyle::ResizeUpRightDownLeft
                }
                _ => CursorStyle::Crosshair,
            },
            CaptureTool::Select => CursorStyle::Arrow,
            CaptureTool::Text => CursorStyle::IBeam,
            CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow
            | CaptureTool::Mosaic => CursorStyle::Crosshair,
        }
    }

    fn has_secondary_property_bar(&self) -> bool {
        self.beautify_bar_open
            || matches!(
                self.active_tool,
                CaptureTool::Brush
                    | CaptureTool::Rectangle
                    | CaptureTool::Ellipse
                    | CaptureTool::Line
                    | CaptureTool::Arrow
                    | CaptureTool::Text
                    | CaptureTool::Mosaic
            )
    }

    fn render_secondary_bar(
        &mut self,
        crop: RectF,
        layout: &CaptureToolbarLayout,
        win_w: f32,
        win_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.has_secondary_property_bar() {
            return None;
        }
        let is_busy = self.export_busy;
        let hud_btn = hud_theme::button_variant(cx);
        let hud_active = hud_theme::active_button_variant(cx);
        let hud_surface = hud_theme::surface();
        let hud_border = hud_theme::border();
        let hud_sep = hud_theme::separator();
        let hud_text = hud_theme::text();

        let (sub_w, sub_h) = if self.beautify_bar_open {
            (256.0_f32, 36.0_f32)
        } else {
            match self.active_tool {
                CaptureTool::Rectangle => (376.0, 36.0),
                CaptureTool::Ellipse => (256.0, 36.0),
                CaptureTool::Brush | CaptureTool::Line | CaptureTool::Arrow => (214.0, 36.0),
                CaptureTool::Text => (206.0, 36.0),
                CaptureTool::Mosaic => (224.0, 36.0),
                _ => (220.0, 36.0),
            }
        };
        let (sub_left, sub_top) = compute_secondary_hud_pos(crop, layout, sub_w, sub_h, win_w, win_h);
        let mut bar = isolate_hud_events(
            h_flex()
                .absolute()
                .left(px(sub_left))
                .top(px(sub_top))
                .px_2()
                .py_1()
                .gap_1p5()
                .items_center()
                .rounded(px(9.0))
                .bg(hud_surface)
                .border_1()
                .border_color(hud_border)
                .text_xs()
                .text_color(hud_text),
        );

        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(1.0))
                .color(hud_sep)
        };

        if self.beautify_bar_open {
            for (id, preset, label) in [
                ("cap-beauty-soft", BeautifyPreset::Soft, "柔和"),
                ("cap-beauty-dark", BeautifyPreset::Dark, "暗色"),
                ("cap-beauty-flat", BeautifyPreset::Flat, "平铺"),
            ] {
                let selected = self.beautify == preset;
                bar = bar.child(
                    Button::new(id)
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(if selected { hud_active } else { hud_btn })
                        .selected(selected)
                        .disabled(is_busy)
                        .label(label)
                        .tooltip(format!("应用{label}美化预设"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_beautify(preset, cx);
                        })),
                );
            }
            bar = bar.child(make_sep()).child(
                ColorPicker::new(&self.beautify_bg_picker)
                    .with_size(Size::XSmall)
                    .anchor(Anchor::TopLeft)
                    .featured_colors(beautify_featured_colors())
                    .accessibility_label("选择美化背景色"),
            );
            return Some(bar);
        }

        match self.active_tool {
            CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow => {
                bar = bar
                    .child(
                        ColorPicker::new(&self.color_picker)
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("选择标注颜色"),
                    )
                    .child(make_sep());

                for (idx, &(w, name)) in STROKE_WIDTH_PRESETS.iter().enumerate() {
                    let active = (self.stroke_width - w).abs() < 0.5;
                    let dot_sz = (4.0 + (idx as f32) * 3.0).clamp(4.0, 11.0);
                    bar = bar.child(
                        Button::new(("cap-sw", idx))
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if active { hud_active } else { hud_btn })
                            .selected(active)
                            .tooltip(format!("线宽：{name} ({w:.0}px)"))
                            .child(
                                div()
                                    .w(px(dot_sz))
                                    .h(px(dot_sz))
                                    .rounded_full()
                                    .bg(hud_text),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stroke_width = w;
                                cx.notify();
                            })),
                    );
                }

                if matches!(self.active_tool, CaptureTool::Rectangle | CaptureTool::Ellipse) {
                    bar = bar.child(make_sep()).child(
                        Button::new("cap-fill-toggle")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if self.shape_filled {
                                hud_active
                            } else {
                                hud_btn
                            })
                            .selected(self.shape_filled)
                            .icon(icon(ActionIcon::Fill))
                            .tooltip(if self.shape_filled {
                                "实心填充（点击切换描边）"
                            } else {
                                "空心描边（点击切换填充）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shape_filled = !this.shape_filled;
                                cx.notify();
                            })),
                    );
                }

                if self.active_tool == CaptureTool::Rectangle {
                    bar = bar
                        .child(make_sep())
                        .child(
                            div()
                                .text_xs()
                                .text_color(hud_theme::secondary_text())
                                .child("圆角"),
                        );
                    for (idx, &(r, name)) in RECT_RADIUS_PRESETS.iter().enumerate() {
                        let active = (self.rect_corner_radius - r).abs() < 0.5;
                        bar = bar.child(
                            Button::new(("cap-radius", idx))
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(if active { hud_active } else { hud_btn })
                                .selected(active)
                                .label(name)
                                .tooltip(format!("矩形圆角：{r:.0}px"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.rect_corner_radius = r;
                                    cx.notify();
                                })),
                        );
                    }
                }
            }
            CaptureTool::Text => {
                bar = bar
                    .child(
                        ColorPicker::new(&self.color_picker)
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("选择文字颜色"),
                    )
                    .child(make_sep());
                for (idx, &(sz, name)) in FONT_SIZE_PRESETS.iter().enumerate() {
                    let active = (self.text_font_size - sz).abs() < 0.5;
                    bar = bar.child(
                        Button::new(("cap-fs", idx))
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if active { hud_active } else { hud_btn })
                            .selected(active)
                            .label(name)
                            .tooltip(format!("字号：{sz:.0}px"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.text_font_size = sz;
                                cx.notify();
                            })),
                    );
                }
            }
            CaptureTool::Mosaic => {
                bar = bar
                    .child(
                        Button::new("cap-mosaic-pixel")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if self.mosaic_mode == MosaicMode::Pixelate {
                                hud_active
                            } else {
                                hud_btn
                            })
                            .selected(self.mosaic_mode == MosaicMode::Pixelate)
                            .icon(icon(ActionIcon::ToolBlur))
                            .tooltip("像素马赛克（置底不遮挡标注）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mosaic_mode = MosaicMode::Pixelate;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-mosaic-blur")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if self.mosaic_mode == MosaicMode::Blur {
                                hud_active
                            } else {
                                hud_btn
                            })
                            .selected(self.mosaic_mode == MosaicMode::Blur)
                            .icon(icon(ActionIcon::BlurSoft))
                            .tooltip("高斯模糊（置底不遮挡标注）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mosaic_mode = MosaicMode::Blur;
                                cx.notify();
                            })),
                    )
                    .child(make_sep());
                for (idx, &(sz, name)) in MOSAIC_SIZE_PRESETS.iter().enumerate() {
                    let active = (self.mosaic_block_size - sz).abs() < 0.5;
                    bar = bar.child(
                        Button::new(("cap-msz", idx))
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if active { hud_active } else { hud_btn })
                            .selected(active)
                            .label(name)
                            .tooltip(format!("粒度：{name} ({sz:.0}px)"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mosaic_block_size = sz;
                                cx.notify();
                            })),
                    );
                }
            }
            _ => return None,
        }

        Some(bar)
    }
}

impl Render for CaptureShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_size = window.viewport_size();
        let win_w = f32::from(viewport_size.width).max(320.0);
        let win_h = f32::from(viewport_size.height).max(240.0);
        let is_busy = self.export_busy;

        let hud_ghost = hud_theme::ghost_button_variant(cx);
        let hud_btn = hud_theme::button_variant(cx);
        let hud_active = hud_theme::active_button_variant(cx);
        let hud_surface = hud_theme::surface();
        let hud_elevated = hud_theme::elevated();
        let hud_border = hud_theme::border();
        let hud_subtle = hud_theme::subtle_border();
        let hud_sep = hud_theme::separator();
        let hud_text = hud_theme::text();
        let hud_secondary = hud_theme::secondary_text();
        let hud_muted = hud_theme::muted_text();

        let crop = self.crop_rect;
        let size_badge = crop.map(|c| {
            let pw = (c.w * self.scale_factor).round() as u32;
            let ph = (c.h * self.scale_factor).round() as u32;
            let badge_w = 136.0_f32;
            let badge_h = 24.0_f32;
            let top = if c.y >= badge_h + HUD_MARGIN + 4.0 {
                c.y - badge_h - 6.0
            } else {
                (c.y + 6.0).clamp(HUD_MARGIN, (win_h - badge_h - HUD_MARGIN).max(HUD_MARGIN))
            };
            let left = c
                .x
                .clamp(HUD_MARGIN, (win_w - badge_w - HUD_MARGIN).max(HUD_MARGIN));
            (left, top, badge_w, badge_h, format!("{pw} × {ph} px"))
        });

        let toolbar_layout = crop.filter(|_| self.crop_confirmed).map(|c| {
            compute_capture_toolbar_layout(
                c,
                win_w,
                win_h,
                CAPTURE_TOOLBAR_BUTTONS,
                CAPTURE_TOOLBAR_SEPARATORS,
            )
        });

        let mut root = div()
            .id("capture-shell-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(self.current_cursor_style())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui_kit::gpui::MouseUpEvent, window, cx| {
                    // 若拖动划过 HUD 浮层后在浮层上松手，兜底收尾提交，绝不粘连。
                    let sx = f32::from(ev.position.x);
                    let sy = f32::from(ev.position.y);
                    if this.annotation_drag.is_some() {
                        let vp = this.canvas.read(cx).viewport();
                        let wx = vp.origin_world[0] + sx / vp.zoom;
                        let wy = vp.origin_world[1] + sy / vp.zoom;
                        this.commit_active_annotation_drag([wx, wy], ev.modifiers.shift, cx);
                    } else if let Some(inter) = this.crop_interaction.take() {
                        let vp_sz = window.viewport_size();
                        let next = apply_crop_interaction(
                            inter,
                            [sx, sy],
                            f32::from(vp_sz.width).max(320.0),
                            f32::from(vp_sz.height).max(240.0),
                        );
                        if next.w >= 8.0 && next.h >= 8.0 {
                            this.crop_rect = Some(next);
                            this.crop_confirmed = true;
                            this.sync_crop_overlay(cx);
                        }
                    }
                }),
            )
            .child(self.canvas.clone());

        // 选区左上角实时尺寸等宽徽章
        if let Some((left, top, _, _, ref label)) = size_badge {
            root = root.child(
                isolate_hud_events(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(hud_surface)
                        .border_1()
                        .border_color(hud_subtle)
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(hud_text),
                )
                .child(label.clone()),
            );
        }

        // 紧凑状态胶囊：动态跟随选区右上角，与左上角尺寸徽章对称且互不遮挡
        if let Some(status) = &self.status_message {
            let has_retry = self.retryable_op.is_some();
            let any_async_busy = self.active_async_op.is_some();
            let est_w = ((status.chars().count() as f32) * 11.5
                + if has_retry { 78.0 } else { 28.0 }
                + if any_async_busy { 22.0 } else { 0.0 })
            .clamp(112.0, (win_w - HUD_MARGIN * 2.0).min(360.0));
            let pill_h = 26.0_f32;
            let badge_rect = size_badge.as_ref().map(|(l, t, w, h, _)| (*l, *t, *w, *h));
            let (pill_left, pill_top) =
                compute_status_pill_pos(crop, badge_rect, est_w, pill_h, win_w, win_h);

            let status_pill = isolate_hud_events(
                h_flex()
                    .absolute()
                    .left(px(pill_left))
                    .top(px(pill_top))
                    .max_w(px(est_w))
                    .px_2p5()
                    .py(px(3.0))
                    .gap_1p5()
                    .items_center()
                    .rounded(px(6.0))
                    .bg(hud_surface)
                    .border_1()
                    .border_color(if has_retry {
                        hud_theme::danger()
                    } else {
                        hud_subtle
                    })
                    .text_xs()
                    .text_color(if has_retry {
                        hud_theme::danger()
                    } else {
                        hud_text
                    }),
            )
            .when(any_async_busy, |this| {
                this.child(
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(hud_theme::accent_border()),
                )
            })
            .child(div().min_w_0().truncate().child(status.clone()))
            .when(has_retry && !any_async_busy, |this| {
                this.child(
                    Button::new("cap-status-retry")
                        .with_size(Size::XSmall)
                        .custom(hud_btn)
                        .compact()
                        .icon(icon(ActionIcon::Retry))
                        .label("重试")
                        .tooltip("重试上次失败的操作")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.retry_last_failed(window, cx);
                        })),
                )
            });
            root = root.child(status_pill);
        }

        // PS 式无边框原位文字直输（透明无框底，即时按选中色与字号渲染，Enter 换行、Ctrl+Enter 或点画布他处提交、Esc 取消）
        if let Some(anchor) = self.pending_text {
            let max_w = (win_w - anchor.screen_pos[0] - HUD_MARGIN).clamp(160.0, 560.0);
            // 补偿 XSmall Textarea 的 4px 水平内边距 + 1px 极轻参考虚线，确保提交落盘零跳变。
            let left = (anchor.screen_pos[0] - 5.0)
                .clamp(HUD_MARGIN, (win_w - 160.0 - HUD_MARGIN).max(HUD_MARGIN));
            let top = (anchor.screen_pos[1] - 1.0)
                .clamp(HUD_MARGIN, (win_h - self.text_font_size - 16.0).max(HUD_MARGIN));
            let text_color = parse_hex_to_hsla(&self.annotation_color);
            root = root.child(
                isolate_hud_events(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .min_w(px(120.0))
                        .max_w(px(max_w))
                        .bg(transparent_black())
                        .border_1()
                        .border_dashed()
                        .border_color(rgba(0xFFFF_FF55))
                        .rounded(px(2.0)),
                )
                .child(
                    Textarea::new(&self.text_input)
                        .appearance(false)
                        .bordered(false)
                        .with_size(Size::XSmall)
                        .bg(transparent_black())
                        .text_color(text_color)
                        .text_size(px(self.text_font_size))
                        .font_family("Microsoft YaHei UI"),
                ),
            );
        }

        // 二维码结果浮层
        if !self.qr_results.is_empty() {
            let panel_w = 360.0_f32.min((win_w - HUD_MARGIN * 2.0).max(200.0));
            let panel_h = (52.0 + (self.qr_results.len().min(5) as f32) * 30.0).min(220.0);
            let (qr_left, qr_top) = match (crop, &toolbar_layout) {
                (Some(c), Some(layout)) => {
                    compute_secondary_hud_pos(c, layout, panel_w, panel_h, win_w, win_h)
                }
                _ => (12.0, 52.0),
            };
            let mut qr_box = isolate_hud_events(
                v_flex()
                    .absolute()
                    .left(px(qr_left))
                    .top(px(qr_top))
                    .w(px(panel_w))
                    .p_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(hud_surface)
                    .border_1()
                    .border_color(hud_theme::accent_border())
                    .text_xs()
                    .text_color(hud_text),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().font_semibold().child("二维码解码结果"))
                    .child(
                        Button::new("qr-close")
                            .with_size(Size::XSmall)
                            .custom(hud_ghost)
                            .compact()
                            .icon(icon(ActionIcon::Close))
                            .tooltip("关闭 (Esc)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.qr_results.clear();
                                cx.notify();
                            })),
                    ),
            );
            for (idx, content) in self.qr_results.iter().enumerate() {
                qr_box = qr_box.child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .items_center()
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .bg(hud_elevated)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(hud_secondary)
                                .child(content.clone()),
                        )
                        .child(
                            Clipboard::new(("qr-copy", idx))
                                .with_size(Size::XSmall)
                                .tooltip("复制二维码内容")
                                .value(content.clone()),
                        ),
                );
            }
            root = root.child(qr_box);
        }

        // 主浮动工具栏（按选区居中，仅当前激活绘制工具/美化面板高亮；复制为普通中性按钮）
        if let (Some(c), Some(layout)) = (crop, toolbar_layout) {
            let make_tool_btn = |id: &'static str,
                                 ic: ActionIcon,
                                 tip: &'static str,
                                 selected: bool,
                                 loading: bool| {
                Button::new(id)
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(if selected { hud_active } else { hud_ghost })
                    .selected(selected)
                    .loading(loading)
                    .disabled(is_busy && !loading)
                    .when(is_busy && !loading, |b| b.text_color(hud_muted))
                    .icon(icon(ic))
                    .tooltip(tip)
            };

            let make_sep = || {
                Separator::vertical()
                    .h(px(16.0))
                    .mx(px(2.0))
                    .color(hud_sep)
            };

            let toolbar = isolate_hud_events(
                h_flex()
                    .absolute()
                    .left(px(layout.left))
                    .top(px(layout.top))
                    .max_w(px(layout.width))
                    .px_2()
                    .py_1()
                    .gap_1()
                    .when(layout.wrapped, |el| el.flex_wrap())
                    .items_center()
                    .rounded(px(10.0))
                    .bg(hud_surface)
                    .border_1()
                    .border_color(hud_border)
                    .text_color(hud_text),
            )
            // 标注工具组
            .child(
                make_tool_btn(
                    "cap-tool-select",
                    ActionIcon::ToolSelect,
                    "选择与移动标注",
                    self.active_tool == CaptureTool::Select,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Select, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-brush",
                    ActionIcon::ToolBrush,
                    "自由画笔",
                    self.active_tool == CaptureTool::Brush,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Brush, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-rect",
                    ActionIcon::ToolRect,
                    "矩形标注",
                    self.active_tool == CaptureTool::Rectangle,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Rectangle, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-ellipse",
                    ActionIcon::ToolEllipse,
                    "椭圆标注",
                    self.active_tool == CaptureTool::Ellipse,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Ellipse, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-line",
                    ActionIcon::ToolLine,
                    "直线标注 (按住 Shift 吸附角度)",
                    self.active_tool == CaptureTool::Line,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Line, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-arrow",
                    ActionIcon::ToolArrow,
                    "箭头标注 (按住 Shift 吸附角度)",
                    self.active_tool == CaptureTool::Arrow,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Arrow, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-text",
                    ActionIcon::ToolText,
                    "文字标注",
                    self.active_tool == CaptureTool::Text,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Text, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-blur",
                    ActionIcon::ToolBlur,
                    "马赛克 / 模糊",
                    self.active_tool == CaptureTool::Mosaic,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Mosaic, window, cx);
                })),
            )
            .child(make_sep())
            // 撤销 / 重做
            .child(
                make_tool_btn("cap-undo", ActionIcon::Undo, "撤销 (Ctrl+Z)", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.run_undo_redo(false, cx))),
            )
            .child(
                make_tool_btn("cap-redo", ActionIcon::Redo, "重做 (Ctrl+Y)", false, false)
                    .on_click(cx.listener(|this, _, _, cx| this.run_undo_redo(true, cx))),
            )
            .child(make_sep())
            // 美化 / OCR / 译图 / 二维码
            .child(
                make_tool_btn(
                    "cap-beautify-toggle",
                    ActionIcon::Beautify,
                    "截图美化",
                    self.beautify_bar_open,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.beautify_bar_open = !this.beautify_bar_open;
                    cx.notify();
                })),
            )
            .child(
                make_tool_btn(
                    "cap-ocr",
                    ActionIcon::Ocr,
                    "离线 OCR 识别",
                    self.ocr_enabled,
                    self.active_async_op == Some(CaptureAsyncOp::Ocr),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.ocr_enabled {
                        this.ocr_enabled = false;
                        this.sync_ocr_overlay(cx);
                    } else {
                        this.run_ocr(cx);
                    }
                })),
            )
            .child(
                make_tool_btn(
                    "cap-translate",
                    ActionIcon::Translation,
                    "原位译图",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Translate),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.run_inline_translate(cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-qr",
                    ActionIcon::Qr,
                    "扫描二维码",
                    !self.qr_results.is_empty(),
                    self.active_async_op == Some(CaptureAsyncOp::Qr),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.decode_qr(cx);
                })),
            )
            .child(make_sep())
            // 输出动作组（均采用中性按钮样式）
            .child(
                make_tool_btn("cap-record", ActionIcon::Record, "区域录屏", false, false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_to_region_record(window, cx);
                    })),
            )
            .child(
                make_tool_btn("cap-studio", ActionIcon::Studio, "转入工作台编辑", false, false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_in_studio(window, cx);
                    })),
            )
            .child(
                make_tool_btn(
                    "cap-pin",
                    ActionIcon::Pin,
                    "置顶贴图",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Pin),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.pin_capture(window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-save",
                    ActionIcon::Save,
                    "保存 PNG (Ctrl+S)",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Save),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.save_capture_png(window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-copy",
                    ActionIcon::Copy,
                    "复制到剪贴板 (Ctrl+C)",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Copy),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.copy_capture(window, cx);
                })),
            )
            .child(
                make_tool_btn("cap-close", ActionIcon::Close, "退出 (Esc)", false, false)
                    .on_click(|_, window, _| {
                        window.remove_window();
                    }),
            );

            root = root.child(toolbar);

            if let Some(secondary) = self.render_secondary_bar(c, &layout, win_w, win_h, cx) {
                root = root.child(secondary);
            }
        }

        root
    }
}

#[derive(Default)]
struct RequestGeneration(u64);
impl RequestGeneration {
    fn advance(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }
    fn accepts(&self, generation: u64) -> bool {
        self.0 == generation
    }
}

fn uses_lightweight_draft_preview(tool: CaptureTool) -> bool {
    matches!(
        tool,
        CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow
            | CaptureTool::Mosaic
    )
}

fn should_probe_uia(tool: CaptureTool, crop_confirmed: bool, dragging_crop: bool) -> bool {
    tool == CaptureTool::Crop && !crop_confirmed && !dragging_crop
}

fn build_draft_preview(
    tool: CaptureTool,
    start: [f32; 2],
    end: [f32; 2],
    color_rgba: u32,
    stroke_width: f32,
    filled: bool,
    corner_radius: f32,
) -> Option<DraftPreview> {
    let rect = RectF {
        x: start[0].min(end[0]),
        y: start[1].min(end[1]),
        w: (end[0] - start[0]).abs(),
        h: (end[1] - start[1]).abs(),
    };
    match tool {
        CaptureTool::Rectangle => Some(DraftPreview::Rect {
            rect,
            color_rgba,
            stroke_width,
            filled,
            corner_radius,
        }),
        CaptureTool::Ellipse => Some(DraftPreview::Ellipse {
            rect,
            color_rgba,
            stroke_width,
            filled,
        }),
        CaptureTool::Line => Some(DraftPreview::Line {
            start,
            end,
            color_rgba,
            stroke_width,
        }),
        CaptureTool::Arrow => Some(DraftPreview::Arrow {
            start,
            end,
            color_rgba,
            stroke_width,
        }),
        CaptureTool::Mosaic => Some(DraftPreview::Blur { rect }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_selection_or_request_rejects_old_results() {
        let mut requests = RequestGeneration::default();
        requests.advance();
        let old = requests.0;
        assert!(requests.accepts(old));
        requests.advance();
        assert!(!requests.accepts(old));
        assert!(requests.accepts(requests.0));
        requests.0 = u64::MAX;
        requests.advance();
        assert!(!requests.accepts(u64::MAX));
    }

    #[test]
    fn toolbar_centers_on_crop_and_flips_near_edges() {
        let mid = RectF {
            x: 500.0,
            y: 200.0,
            w: 600.0,
            h: 300.0,
        };
        let layout = compute_capture_toolbar_layout(
            mid,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
        );
        assert_eq!(layout.placement, ToolbarPlacement::Below);
        assert!(!layout.wrapped);
        // 水平居中对齐选区中线 (500 + 300 = 800)
        let center_x = layout.left + layout.width * 0.5;
        assert!((center_x - 800.0).abs() < 1.0);
        assert!(layout.top >= mid.y + mid.h);

        // 二级工具栏也居中于选区且不与主工具栏垂直重叠
        let (sub_left, sub_top) = compute_secondary_hud_pos(mid, &layout, 240.0, 36.0, 1920.0, 1080.0);
        assert!(((sub_left + 120.0) - 800.0).abs() < 1.0);
        assert!(sub_top >= layout.top + layout.height);

        // 贴底自动翻到选区上方
        let bottom = RectF {
            x: 400.0,
            y: 780.0,
            w: 500.0,
            h: 280.0,
        };
        let layout = compute_capture_toolbar_layout(
            bottom,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
        );
        assert_eq!(layout.placement, ToolbarPlacement::Above);
        assert!(layout.top + layout.height <= bottom.y);

        // 全屏选区落入选区内底部
        let full = RectF {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let layout = compute_capture_toolbar_layout(
            full,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
        );
        assert_eq!(layout.placement, ToolbarPlacement::InsideBottom);
        assert!(layout.top >= HUD_MARGIN && layout.top + layout.height <= 1080.0 - HUD_MARGIN);
    }

    #[test]
    fn status_pill_follows_crop_top_right_and_avoids_size_badge() {
        let crop = RectF {
            x: 300.0,
            y: 120.0,
            w: 600.0,
            h: 320.0,
        };
        let badge = Some((300.0, 90.0, 136.0, 24.0));
        let (left, top) = compute_status_pill_pos(Some(crop), badge, 180.0, 26.0, 1920.0, 1080.0);
        // 与选区右缘 900 对齐，位于选区顶部上方
        assert!(((left + 180.0) - 900.0).abs() < 1.0);
        assert!(top + 26.0 <= crop.y);

        // 选区贴顶贴右且极窄时，自动避让尺寸徽章并严格钳制在视口内
        let tiny_top = RectF {
            x: 1800.0,
            y: 4.0,
            w: 100.0,
            h: 80.0,
        };
        let badge2 = Some((1776.0, 10.0, 136.0, 24.0));
        let (l2, t2) = compute_status_pill_pos(Some(tiny_top), badge2, 180.0, 26.0, 1920.0, 1080.0);
        assert!(l2 >= HUD_MARGIN && l2 + 180.0 <= 1920.0 - HUD_MARGIN + 0.5);
        assert!(t2 >= HUD_MARGIN && t2 + 26.0 <= 1080.0 - HUD_MARGIN + 0.5);
        assert!(t2 >= 10.0 + 24.0, "窄选区下状态胶囊应避让尺寸徽章");
    }

    #[test]
    fn toolbar_wraps_and_clamps_on_narrow_viewport() {
        let left_edge = RectF {
            x: 0.0,
            y: 40.0,
            w: 80.0,
            h: 200.0,
        };
        let layout = compute_capture_toolbar_layout(
            left_edge,
            460.0,
            360.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
        );
        assert!(layout.wrapped);
        assert!(layout.left >= HUD_MARGIN);
        assert!(layout.left + layout.width <= 460.0 - HUD_MARGIN + 0.5);
        assert!(layout.top >= HUD_MARGIN && layout.top + layout.height <= 360.0 - HUD_MARGIN);

        let (sub_left, sub_top) =
            compute_secondary_hud_pos(left_edge, &layout, 240.0, 36.0, 460.0, 360.0);
        assert!(sub_left >= HUD_MARGIN && sub_left + 240.0 <= 460.0 - HUD_MARGIN + 0.5);
        assert!(sub_top >= HUD_MARGIN && sub_top + 36.0 <= 360.0 - HUD_MARGIN + 0.5);
        let overlaps_y = sub_top < layout.top + layout.height && sub_top + 36.0 > layout.top;
        assert!(!overlaps_y);
    }

    #[test]
    fn draft_preview_and_crop_handles_work_reliably() {
        assert!(uses_lightweight_draft_preview(CaptureTool::Brush));
        assert!(uses_lightweight_draft_preview(CaptureTool::Rectangle));
        assert!(uses_lightweight_draft_preview(CaptureTool::Ellipse));
        assert!(uses_lightweight_draft_preview(CaptureTool::Line));
        assert!(uses_lightweight_draft_preview(CaptureTool::Arrow));
        assert!(uses_lightweight_draft_preview(CaptureTool::Mosaic));
        assert!(!uses_lightweight_draft_preview(CaptureTool::Crop));
        assert!(!uses_lightweight_draft_preview(CaptureTool::Select));

        assert_eq!(parse_hex_u32_rgba(DEFAULT_ANNOTATION_COLOR), 0xEF44_44FF);
        assert_eq!(
            build_draft_preview(
                CaptureTool::Rectangle,
                [120.0, 90.0],
                [40.0, 30.0],
                0xEF44_44FF,
                4.0,
                false,
                16.0
            ),
            Some(DraftPreview::Rect {
                rect: RectF {
                    x: 40.0,
                    y: 30.0,
                    w: 80.0,
                    h: 60.0,
                },
                color_rgba: 0xEF44_44FF,
                stroke_width: 4.0,
                filled: false,
                corner_radius: 16.0,
            })
        );

        let crop = RectF {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 150.0,
        };
        assert_eq!(hit_test_crop_drag(crop, [100.0, 100.0]), Some(CropDragKind::ResizeNW));
        assert_eq!(hit_test_crop_drag(crop, [300.0, 250.0]), Some(CropDragKind::ResizeSE));
        assert_eq!(hit_test_crop_drag(crop, [200.0, 175.0]), Some(CropDragKind::Move));
        assert_eq!(hit_test_crop_drag(crop, [20.0, 20.0]), None);

        let moved = apply_crop_interaction(
            CropInteraction {
                kind: CropDragKind::Move,
                start_screen: [200.0, 175.0],
                initial_crop: crop,
            },
            [250.0, 205.0],
            1920.0,
            1080.0,
        );
        assert_eq!(moved.x, 150.0);
        assert_eq!(moved.y, 130.0);
        assert_eq!(moved.w, 200.0);
        assert_eq!(moved.h, 150.0);
    }

    #[test]
    fn batch8_default_red_line_arrow_corner_radius_and_ime_text_state_machine() {
        assert_eq!(DEFAULT_ANNOTATION_COLOR, "#EF4444");
        let red = parse_hex_u32_rgba(DEFAULT_ANNOTATION_COLOR);
        assert_eq!(red, 0xEF44_44FF);

        // Line & Arrow preview preserve default red color and endpoints
        assert_eq!(
            build_draft_preview(
                CaptureTool::Line,
                [10.0, 20.0],
                [110.0, 20.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Line {
                start: [10.0, 20.0],
                end: [110.0, 20.0],
                color_rgba: red,
                stroke_width: 3.0,
            })
        );
        assert_eq!(
            build_draft_preview(
                CaptureTool::Arrow,
                [10.0, 20.0],
                [110.0, 120.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Arrow {
                start: [10.0, 20.0],
                end: [110.0, 120.0],
                color_rgba: red,
                stroke_width: 3.0,
            })
        );
        assert_eq!(
            build_draft_preview(
                CaptureTool::Ellipse,
                [0.0, 0.0],
                [80.0, 40.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Ellipse {
                rect: RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 80.0,
                    h: 40.0,
                },
                color_rgba: red,
                stroke_width: 3.0,
                filled: false,
            })
        );

        // PS-style inline text key state machine + IME composition guard
        assert_eq!(
            decide_inline_text_key_action("enter", false, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("enter", true, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("escape", false, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("enter", false, false),
            InlineTextKeyAction::NewlineOrEdit
        );
        assert_eq!(
            decide_inline_text_key_action("enter", true, false),
            InlineTextKeyAction::Commit
        );
        assert_eq!(
            decide_inline_text_key_action("escape", false, false),
            InlineTextKeyAction::Cancel
        );
    }
}
