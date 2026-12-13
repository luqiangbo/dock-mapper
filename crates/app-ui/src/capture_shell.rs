use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, OcrRecognizedBlock, RecordLaunchRequest, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasPointerEvent, CanvasViewEvent, FrameSource, OcrOverlayBlock, RectF,
    RenderBackground, SessionPort,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use core_session::capture_doc::ocr_physical_px_to_world_rect;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Selectable as _, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex,
    notification::Notification, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use platform_win32::capture::capture::ActiveScreen;
use platform_win32::capture::element_detection::{ElementDetectMeta, query_elements_meta_blocking};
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
    Rectangle,
    Arrow,
    Text,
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
const CAPTURE_TOOLBAR_BUTTONS: usize = 15;
const CAPTURE_TOOLBAR_SEPARATORS: usize = 2;

/// 根据实际图标按钮数量、间距与当前视口逻辑尺寸计算受控工具栏盒尺寸，
/// 按「选区下方 → 选区上方 → 选区内底部」顺序定位并严格钳制在目标显示器工作区内。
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
        let two_row_w = ((natural_w * 0.56).max(240.0)).min(avail_w);
        (two_row_w, HUD_TWO_ROW_H, true)
    };

    let max_left = (vw - width - HUD_MARGIN).max(HUD_MARGIN);
    let left = (crop.x + crop.w - width).clamp(HUD_MARGIN, max_left);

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

/// 为次级属性条 / 浮层计算相对主工具栏不遮挡且不越界的位置。
fn compute_secondary_hud_pos(
    toolbar: &CaptureToolbarLayout,
    panel_w: f32,
    panel_h: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let clamped_w = panel_w.min((vw - HUD_MARGIN * 2.0).max(120.0));
    let left = toolbar
        .left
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

fn isolate_hud_events(el: Div) -> Div {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_mouse_move(|_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

/// 全屏极速截图遮罩窗：
/// 下层为 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，
/// 上层以 `absolute()` 叠放 `gpui-kit` 浮动标注栏并阻止点击穿透。
pub struct CaptureShell {
    services: AppServices,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    screen: ActiveScreen,
    scale_factor: f32,
    detect_meta: ElementDetectMeta,
    intent: CaptureIntent,

    active_tool: CaptureTool,
    beautify: BeautifyPreset,
    beautify_bar_open: bool,
    crop_rect: Option<RectF>,
    drag_start: Option<[f32; 2]>,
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
    _canvas_sub: Subscription,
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
            .with_background(RenderBackground::PageDefault)
        });

        let canvas_sub = cx.subscribe_in(&canvas, window, |this, _, event, window, cx| {
            if let CanvasViewEvent::Pointer { event, .. } = event {
                this.handle_overlay_pointer(event.clone(), window, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let initial_hint = match intent {
            CaptureIntent::Normal => "拖动框选区域或单击高亮窗口 · Esc 退出",
            CaptureIntent::QuickOcr => "框选区域后自动执行离线 PP-OCRv6 识别 · Esc 退出",
            CaptureIntent::RecordRegion => "框选区域后立即进入区域录屏模式 · Esc 退出",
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
            beautify: BeautifyPreset::None,
            beautify_bar_open: false,
            crop_rect: None,
            drag_start: None,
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
            _canvas_sub: canvas_sub,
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

    fn handle_overlay_pointer(
        &mut self,
        event: CanvasPointerEvent,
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

        match event {
            CanvasPointerEvent::Hover { screen_pos, .. } => {
                if !self.crop_confirmed {
                    self.probe_element_under_cursor(screen_pos[0] as f64, screen_pos[1] as f64, cx);
                }
            }
            CanvasPointerEvent::Down {
                screen_pos,
                button: 0,
                ..
            } => {
                self.invalidate_results();
                self.drag_start = Some(screen_pos);
                self.crop_confirmed = false;
                self.crop_rect = Some(RectF {
                    x: screen_pos[0],
                    y: screen_pos[1],
                    w: 0.0,
                    h: 0.0,
                });
                self.sync_crop_overlay(cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.crop_confirmed || self.crop_rect.is_some() {
                    self.invalidate_results();
                    self.crop_rect = None;
                    self.crop_confirmed = false;
                    self.drag_start = None;
                    self.ocr_enabled = false;
                    self.ocr_blocks.clear();
                    self.selected_ocr.clear();
                    self.sync_crop_overlay(cx);
                } else {
                    window.remove_window();
                }
            }
            CanvasPointerEvent::Move { screen_pos, .. } => {
                if let Some(start) = self.drag_start {
                    let x = start[0].min(screen_pos[0]);
                    let y = start[1].min(screen_pos[1]);
                    let w = (screen_pos[0] - start[0]).abs();
                    let h = (screen_pos[1] - start[1]).abs();
                    self.crop_rect = Some(RectF { x, y, w, h });
                    self.sync_crop_overlay(cx);
                }
            }
            CanvasPointerEvent::Up {
                screen_pos,
                button: 0,
                ..
            } => {
                let Some(start) = self.drag_start.take() else {
                    return;
                };
                let x = start[0].min(screen_pos[0]);
                let y = start[1].min(screen_pos[1]);
                let w = (screen_pos[0] - start[0]).abs();
                let h = (screen_pos[1] - start[1]).abs();

                if w >= 8.0 && h >= 8.0 {
                    self.crop_rect = Some(RectF { x, y, w, h });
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
        self.crop_confirmed = true;
        self.sync_crop_overlay(cx);
        if self.intent == CaptureIntent::RecordRegion {
            self.switch_to_region_record(window, cx);
            return;
        }
        self.enter_engine_if_needed(cx);
        self.status_message = Some("选区已确认：可标注、美化、OCR、贴图、转工作台或录屏".into());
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
                // Single flight, latest coordinate wins; at most one probe per 60ms.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                let next = this.update(cx, |view, _| {
                    if view.crop_confirmed || view.drag_start.is_some() {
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
                            || view.drag_start.is_some()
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
        let show_handles = self.crop_confirmed;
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
        self.canvas.update(cx, |_, cx| cx.notify());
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
                self.status_message = Some("已复制选中 OCR 文本到剪贴板".into());
            }
            Err(err) => {
                self.status_message = Some(format!("复制 OCR 文本失败：{err}"));
            }
        }
        cx.notify();
    }

    fn select_tool(&mut self, tool: CaptureTool, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.invalidate_results();
        self.active_tool = tool;
        self.ocr_enabled = false;
        self.sync_ocr_overlay(cx);

        if tool == CaptureTool::Crop {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            cx.notify();
            return;
        }

        self.enter_engine_if_needed(cx);

        if tool == CaptureTool::Blur {
            let crop = self.effective_crop_logical();
            let bw = (crop.w * 0.35).clamp(48.0, 260.0);
            let bh = (crop.h * 0.18).clamp(28.0, 120.0);
            let bx = crop.x + (crop.w - bw) * 0.5;
            let by = crop.y + (crop.h - bh) * 0.5;
            match self.session.run_command(
                "capture.addBlur",
                &json!({"x": bx, "y": by, "width": bw, "height": bh, "radius": 18.0}).to_string(),
            ) {
                Ok(()) => {
                    if let Err(err) = self.session.run_command("tool.move", "{}") {
                        self.status_message = Some(err);
                    } else {
                        self.status_message =
                            Some("已插入模糊马赛克块：可直接拖动调整位置与尺寸".into());
                    }
                    self.active_tool = CaptureTool::Select;
                    self.canvas.update(cx, |c, cx| {
                        c.set_forward_pointer_to_session(true);
                        c.notify_document_changed(cx);
                    });
                }
                Err(err) => self.status_message = Some(format!("插入模糊块失败：{err}")),
            }
            cx.notify();
            return;
        }

        let cmd = match tool {
            CaptureTool::Select => "tool.move",
            CaptureTool::Rectangle => "tool.rectangle",
            CaptureTool::Arrow => "tool.arrow",
            CaptureTool::Text => "tool.text",
            CaptureTool::Crop | CaptureTool::Blur => "tool.move",
        };
        if let Err(err) = self.session.run_command(cmd, "{}") {
            self.status_message = Some(format!("切换标注工具失败：{err}"));
        } else {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(true));
        }
        cx.notify();
    }

    fn apply_beautify(&mut self, preset: BeautifyPreset, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.enter_engine_if_needed(cx);
        let Ok(Some(frame_id)) = self.session.primary_frame_id() else {
            self.status_message = Some("未找到截图底图 Frame".into());
            cx.notify();
            return;
        };
        let preset_name = match preset {
            BeautifyPreset::Soft => "soft",
            BeautifyPreset::Dark => "dark",
            BeautifyPreset::Flat | BeautifyPreset::None => "flat",
        };
        match self.session.run_command(
            "capture.beautify",
            &json!({"frame": frame_id, "preset": preset_name}).to_string(),
        ) {
            Ok(()) => {
                self.beautify = preset;
                self.status_message = Some(format!("已应用截图美化预设：{preset_name}"));
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => self.status_message = Some(format!("应用美化失败：{err}")),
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
        self.status_message = Some("正在运行本地 PP-OCRv6 识别…".into());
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
                            format!("识别到 {count} 处文本：单击高亮块复制，或点击「原位译图」")
                        });
                    }
                    Err(e) => {
                        view.retryable_op = Some(CaptureAsyncOp::Ocr);
                        view.status_message = Some(format!("OCR 识别失败：{e}"));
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
        let Ok(Some(frame_id)) = self.session.primary_frame_id() else {
            self.status_message = Some("未找到截图底图 Frame".into());
            cx.notify();
            return;
        };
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
        self.status_message = Some("正在执行块级翻译并生成原位可编辑图层…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (blocks, origin_world) = if existing_blocks.is_empty() {
                        let png = session.export_crop_png_bytes(crop, scale as f64)?;
                        (ocr.recognize_png(png)?.blocks, [crop.x, crop.y])
                    } else {
                        (existing_blocks, existing_origin)
                    };
                    if blocks.is_empty() {
                        return Err("未识别到可翻译的文本块".into());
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
                    Ok::<_, String>(json!({ "frame": frame_id, "scale_factor": scale, "blocks": payload_blocks }))
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) { return; }
                view.ocr_busy = false;
                if view.active_async_op == Some(CaptureAsyncOp::Translate) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(payload) => {
                        let count = payload["blocks"].as_array().map_or(0, Vec::len);
                        if let Err(err) = view.session.run_command("capture.translate", &payload.to_string()) {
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
                        view.status_message =
                            Some(format!("已生成 {count} 个原位译文图层（Ctrl+Z 可单步撤销）"));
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
                        view.status_message = Some("选区内未检测到二维码".into());
                    }
                    Ok(items) => {
                        view.qr_results = items.into_iter().map(|i| i.content).collect();
                        view.status_message = Some(match view.qr_results.first() {
                            Some(first) => {
                                match platform_win32::capture::clipboard::write_text(first.clone())
                                {
                                    Ok(()) => {
                                        view.retryable_op = None;
                                        format!(
                                            "解码 {} 个二维码，首条已复制到剪贴板",
                                            view.qr_results.len()
                                        )
                                    }
                                    Err(err) => {
                                        view.retryable_op = Some(CaptureAsyncOp::Qr);
                                        format!(
                                            "已解码二维码，复制失败：{err}；可点击重试或单条复制"
                                        )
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
        let op = match action {
            0 => CaptureAsyncOp::Copy,
            1 => CaptureAsyncOp::Save,
            _ => CaptureAsyncOp::Pin,
        };
        self.export_busy = true;
        self.active_async_op = Some(op);
        self.retryable_op = None;
        self.status_message = Some(match op {
            CaptureAsyncOp::Copy => "正在复制截图到剪贴板…".into(),
            CaptureAsyncOp::Save => "正在保存截图 PNG…".into(),
            _ => "正在创建置顶贴图…".into(),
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
                            // A history failure must not disguise successful file saving as a retryable save failure.
                            if let Err(err) = services.storage.history.create(&png) {
                                return Ok(Some(format!(
                                    "截图已保存至 {}，但历史记录写入失败：{err}",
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
                        let msg = format!("截图操作失败：{err}；请点击重试");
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
        self.invalidate_results();
        // 清理只读截图蒙版后无缝将同一份 CoreSession 移交 Studio 标签页。
        if let Err(err) = self.session.update_overlay(|o| {
            o.capture_crop = None;
            o.detected_window_rect = None;
            o.show_resize_handles = true;
            o.ocr_blocks.clear();
        }) {
            self.status_message = Some(err);
            cx.notify();
            return;
        }
        self.services
            .router
            .open_session_in_studio("截图编辑".into(), self.session.clone());
        window.remove_window();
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
            save_dir: {
                let cfg = self.services.settings.load_settings();
                cfg.save_directory
            },
            fps: self.services.settings.load_settings().record_fps,
            quality: self.services.settings.load_settings().record_quality,
            format: self.services.settings.load_settings().record_format,
            include_cursor: self.services.settings.load_settings().record_include_cursor,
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
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            if self.export_busy {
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
                self.select_tool(CaptureTool::Crop, cx);
            } else if self.crop_rect.is_some() || self.drag_start.is_some() {
                self.invalidate_results();
                self.crop_rect = None;
                self.crop_confirmed = false;
                self.drag_start = None;
                self.sync_crop_overlay(cx);
            } else {
                window.remove_window();
            }
            return;
        }
        if event.keystroke.modifiers.control {
            match event.keystroke.key.as_str() {
                "c" => self.copy_capture(window, cx),
                "s" => self.save_capture_png(window, cx),
                _ => {}
            }
        }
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
            (left, top, format!("{pw} × {ph} px"))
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
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.canvas.clone());

        // 顶部深色高对比提示/状态条（支持忙碌 Spinner 与失败一键重试，彻底阻断事件穿透）
        if let Some(status) = &self.status_message {
            let has_retry = self.retryable_op.is_some();
            let any_async_busy = self.active_async_op.is_some();
            let status_pill = isolate_hud_events(
                h_flex()
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .max_w(px((win_w - 24.0).max(200.0)))
                    .px_3()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .rounded(px(8.0))
                    .bg(hud_surface)
                    .border_1()
                    .border_color(if has_retry {
                        hud_theme::danger()
                    } else {
                        hud_border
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

        // 选区实时尺寸等宽徽章
        if let Some((left, top, label)) = size_badge {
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
                .child(label),
            );
        }

        // 二维码结果浮层（钳制在工作区内，与工具栏互不遮挡）
        if !self.qr_results.is_empty() {
            let panel_w = 360.0_f32.min((win_w - HUD_MARGIN * 2.0).max(200.0));
            let panel_h = (52.0 + (self.qr_results.len().min(5) as f32) * 30.0).min(220.0);
            let (qr_left, qr_top) = if let Some(layout) = &toolbar_layout {
                compute_secondary_hud_pos(layout, panel_w, panel_h, win_w, win_h)
            } else {
                (12.0, 52.0)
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
                            .tooltip("关闭结果 (Esc)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.qr_results.clear();
                                cx.notify();
                            })),
                    ),
            );
            for (idx, content) in self.qr_results.iter().enumerate() {
                let text_copy = content.clone();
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
                            Button::new(("qr-copy", idx))
                                .with_size(Size::XSmall)
                                .custom(hud_btn)
                                .compact()
                                .icon(icon(ActionIcon::Copy))
                                .label("复制")
                                .tooltip("复制此条二维码内容")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match platform_win32::capture::clipboard::write_text(
                                        text_copy.clone(),
                                    ) {
                                        Ok(()) => {
                                            this.retryable_op = None;
                                            this.status_message = Some("已复制二维码文本".into())
                                        }
                                        Err(e) => {
                                            this.status_message = Some(format!("复制失败：{e}"))
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
            root = root.child(qr_box);
        }

        // 浮动标注与动作栏（图标化 + 受控真实宽度 + 边缘翻转与工作区钳制）
        if let Some(layout) = toolbar_layout {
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_tool(CaptureTool::Select, cx);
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_tool(CaptureTool::Rectangle, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-arrow",
                    ActionIcon::ToolArrow,
                    "箭头标注",
                    self.active_tool == CaptureTool::Arrow,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_tool(CaptureTool::Arrow, cx);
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_tool(CaptureTool::Text, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-blur",
                    ActionIcon::ToolBlur,
                    "插入马赛克模糊块",
                    false,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.select_tool(CaptureTool::Blur, cx);
                })),
            )
            .child(make_sep())
            // 美化 / OCR / 译图 / 二维码组
            .child(
                make_tool_btn(
                    "cap-beautify-toggle",
                    ActionIcon::Beautify,
                    "截图美化预设",
                    self.beautify_bar_open || self.beautify != BeautifyPreset::None,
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
                    "离线 OCR 文字识别",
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
                    "原位译图（生成可编辑译文图层）",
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
            // 输出动作组
            .child(
                make_tool_btn(
                    "cap-record",
                    ActionIcon::Record,
                    "转为区域录屏",
                    false,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.switch_to_region_record(window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-studio",
                    ActionIcon::Studio,
                    "在工作台打开继续编辑",
                    false,
                    false,
                )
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
                Button::new("cap-copy")
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(hud_active)
                    .selected(true)
                    .loading(self.active_async_op == Some(CaptureAsyncOp::Copy))
                    .disabled(is_busy && self.active_async_op != Some(CaptureAsyncOp::Copy))
                    .icon(icon(ActionIcon::Copy))
                    .tooltip("复制到剪贴板 (Ctrl+C)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.copy_capture(window, cx);
                    })),
            )
            .child(
                make_tool_btn(
                    "cap-close",
                    ActionIcon::Close,
                    "取消退出 (Esc)",
                    false,
                    false,
                )
                .on_click(|_, window, _| {
                    window.remove_window();
                }),
            );

            root = root.child(toolbar);

            // 次级美化预设属性条（仅点击美化图标后展开，钳制且不遮挡主工具栏）
            if self.beautify_bar_open {
                let sub_w = 216.0_f32;
                let sub_h = 34.0_f32;
                let (sub_left, sub_top) =
                    compute_secondary_hud_pos(&layout, sub_w, sub_h, win_w, win_h);
                let beautify_bar = isolate_hud_events(
                    h_flex()
                        .absolute()
                        .left(px(sub_left))
                        .top(px(sub_top))
                        .px_2()
                        .py_1()
                        .gap_1()
                        .items_center()
                        .rounded(px(8.0))
                        .bg(hud_surface)
                        .border_1()
                        .border_color(hud_border)
                        .text_xs()
                        .text_color(hud_secondary),
                )
                .child(div().px_1().child("美化"))
                .child(
                    Button::new("cap-beauty-soft")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(if self.beautify == BeautifyPreset::Soft {
                            hud_active
                        } else {
                            hud_btn
                        })
                        .selected(self.beautify == BeautifyPreset::Soft)
                        .disabled(is_busy)
                        .label("柔和")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Soft, cx);
                        })),
                )
                .child(
                    Button::new("cap-beauty-dark")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(if self.beautify == BeautifyPreset::Dark {
                            hud_active
                        } else {
                            hud_btn
                        })
                        .selected(self.beautify == BeautifyPreset::Dark)
                        .disabled(is_busy)
                        .label("暗色")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Dark, cx);
                        })),
                )
                .child(
                    Button::new("cap-beauty-flat")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(if self.beautify == BeautifyPreset::Flat {
                            hud_active
                        } else {
                            hud_btn
                        })
                        .selected(self.beautify == BeautifyPreset::Flat)
                        .disabled(is_busy)
                        .label("平铺")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Flat, cx);
                        })),
                );
                root = root.child(beautify_bar);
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
    fn toolbar_places_below_and_flips_above_or_inside_near_edges() {
        // Normal mid-screen crop -> below crop, single row.
        let mid = RectF {
            x: 300.0,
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
        assert!(layout.left >= HUD_MARGIN && layout.left + layout.width <= 1920.0 - HUD_MARGIN);
        assert!(layout.top >= mid.y + mid.h);

        // Near bottom edge -> flips above crop.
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

        // Full-screen crop -> falls back inside bottom of crop without overflowing viewport.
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
    fn toolbar_wraps_and_clamps_on_narrow_or_high_dpi_viewport() {
        // e.g. 1280px physical @ 250% DPI -> 512px logical width, crop at far left edge.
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

        // Secondary HUD panel never overlaps the toolbar vertically and stays inside viewport.
        let (sub_left, sub_top) = compute_secondary_hud_pos(&layout, 216.0, 34.0, 460.0, 360.0);
        assert!(sub_left >= HUD_MARGIN && sub_left + 216.0 <= 460.0 - HUD_MARGIN + 0.5);
        assert!(sub_top >= HUD_MARGIN && sub_top + 34.0 <= 360.0 - HUD_MARGIN + 0.5);
        let overlaps_y = sub_top < layout.top + layout.height && sub_top + 34.0 > layout.top;
        assert!(!overlaps_y);
    }
}
