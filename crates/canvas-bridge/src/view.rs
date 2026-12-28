use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::gpui::{
    App, Bounds, ContentMask, Context, Corners, CursorStyle, EventEmitter, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollEvent, Styled, Subscription, Task, Window, canvas, div, fill, point, px, rgb, rgba, size,
};

use crate::overlay::paint_overlay;
use crate::pixel::GpuImageSlot;
use crate::protocol::{
    AlphaMode, CanvasCursorHint, CanvasMode, CanvasPointerEvent, CanvasViewEvent, FrameSource,
    RectF, RenderBackground, RenderJob, RenderQuality, SessionPort, ViewportState,
};
use crate::viewport::{
    SETTLE_FULL_RENDER_MS, compute_reprojection_rect, resolve_canvas_backdrop_rgb,
    should_submit_interactive_pan, should_submit_interactive_zoom,
};
use crate::worker::RenderWorkerHandle;

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 32.0;
const DEFAULT_LIGHT_BACKDROP_RGB: u32 = 0xF3F4F6;

#[derive(Debug, Clone, Copy)]
struct PanDragState {
    start_screen: [f32; 2],
    start_origin_world: [f32; 2],
    from_right_button: bool,
    moved: bool,
}

pub struct FigCanvasView {
    mode: CanvasMode,
    alpha: AlphaMode,
    background: RenderBackground,
    fallback_backdrop_rgb: u32,
    page_backdrop_rgba: Option<[u8; 4]>,
    debug_bar: bool,
    dark: bool,
    forward_pointer_to_session: bool,
    /// 分层截图模式：保留常驻 GPU 截屏底图，仅把透明矢量标注层作为轻量 `EngineFrame` 局部光栅化叠加。
    layered_capture_mode: bool,
    render_crop_world: Option<RectF>,
    base_capture: Option<Arc<RenderImage>>,
    error: Option<String>,
    session: Arc<dyn SessionPort>,
    worker: Option<RenderWorkerHandle>,
    image_slot: GpuImageSlot,

    viewport: ViewportState,
    last_bounds: Bounds<Pixels>,
    next_generation: u64,
    last_applied_generation: u64,
    last_interactive_submit: Option<Instant>,

    space_pressed: bool,
    zoom_target: Option<(f32, [f32; 2])>,
    drag_needs_full_render: bool,
    pan_drag: Option<PanDragState>,

    focus_handle: FocusHandle,
    settle_task: Option<Task<()>>,
    _frame_rx_task: Task<()>,
    _release_sub: Subscription,
}

impl EventEmitter<CanvasViewEvent> for FigCanvasView {}

impl FigCanvasView {
    pub fn new(
        mode: CanvasMode,
        session: Arc<dyn SessionPort>,
        initial_raw_capture: Option<FrameSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (notify_tx, notify_rx) = async_channel::bounded::<()>(1);
        let mut startup_error = None;
        let worker = RenderWorkerHandle::spawn(move || {
            // 容量 1 的通知仅作唤醒，满表示已有唤醒；关闭表示视图已销毁。
            match notify_tx.try_send(()) {
                Ok(())
                | Err(async_channel::TrySendError::Full(()))
                | Err(async_channel::TrySendError::Closed(())) => {}
            }
        })
        .map_err(|e| startup_error = Some(e))
        .ok();

        let frame_rx_task = cx.spawn_in(window, async move |this, cx| {
            while notify_rx.recv().await.is_ok() {
                let updated = this.update_in(cx, |view, window, cx| {
                    match view
                        .worker
                        .as_ref()
                        .map_or(Ok(None), |w| w.take_ready_frame())
                    {
                        Ok(Some(Ok(frame))) => {
                            if crate::viewport::accept_generation(
                                frame.generation,
                                view.next_generation,
                                view.last_applied_generation,
                            ) {
                                view.last_applied_generation = frame.generation;
                                view.image_slot.replace(
                                    FrameSource::EngineFrame(frame),
                                    window,
                                    cx,
                                );
                                view.error = None;
                                cx.emit(CanvasViewEvent::FrameCommitted);
                            }
                        }
                        Ok(Some(Err(e))) | Err(e) => view.error = Some(e),
                        Ok(None) => {}
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let release_sub = cx.on_release(|view: &mut Self, cx: &mut App| {
            view.image_slot.clear(None, cx);
            if let Some(base) = view.base_capture.take() {
                cx.drop_image(base, None);
            }
        });

        let mut image_slot = GpuImageSlot::default();
        let mut base_capture = None;
        let mut layered_capture_mode = false;
        if let Some(raw) = initial_raw_capture {
            if mode == CanvasMode::QuickCapture {
                if let FrameSource::RawCapture { image, .. } = raw {
                    base_capture = Some(image);
                    layered_capture_mode = true;
                } else {
                    image_slot.replace(raw, window, cx);
                }
            } else {
                image_slot.replace(raw, window, cx);
            }
        }

        let viewport = ViewportState {
            origin_world: [0.0, 0.0],
            zoom: 1.0,
            viewport_px: [0, 0],
            scale_factor: window.scale_factor(),
        };
        let focus_handle = cx.focus_handle();
        if mode == CanvasMode::Studio {
            window.focus(&focus_handle, cx);
        }

        let page_backdrop_rgba = read_page_backdrop_rgba(session.as_ref());

        Self {
            mode,
            alpha: AlphaMode::Straight,
            background: if layered_capture_mode {
                RenderBackground::Transparent
            } else {
                RenderBackground::PageDefault
            },
            fallback_backdrop_rgb: DEFAULT_LIGHT_BACKDROP_RGB,
            page_backdrop_rgba,
            debug_bar: false,
            dark: false,
            forward_pointer_to_session: mode == CanvasMode::Studio,
            layered_capture_mode,
            render_crop_world: None,
            base_capture,
            error: startup_error,
            session,
            worker,
            image_slot,
            viewport,
            last_bounds: Bounds::default(),
            next_generation: 0,
            last_applied_generation: 0,
            last_interactive_submit: None,
            space_pressed: false,
            zoom_target: None,
            drag_needs_full_render: false,
            pan_drag: None,
            focus_handle,
            settle_task: None,
            _frame_rx_task: frame_rx_task,
            _release_sub: release_sub,
        }
    }

    pub fn with_background(mut self, background: RenderBackground) -> Self {
        self.background = background;
        self
    }

    pub fn with_fallback_backdrop_rgb(mut self, rgb_hex: u32) -> Self {
        self.fallback_backdrop_rgb = rgb_hex;
        self
    }

    pub fn set_fallback_backdrop_rgb(&mut self, rgb_hex: u32, cx: &mut Context<Self>) {
        if self.fallback_backdrop_rgb != rgb_hex {
            self.fallback_backdrop_rgb = rgb_hex;
            cx.notify();
        }
    }

    /// 复用同一张原始纹理，仅更新截图会话的逻辑到物理像素映射。
    pub fn capture_source_at_scale(
        &self,
        scale: f32,
    ) -> Result<Arc<dyn core_session::CaptureBgraSource>, String> {
        let image = self.base_capture.as_ref().ok_or("截图底图已释放")?;
        Ok(Self::source_for_image(image, scale))
    }

    pub fn capture_image(&self) -> Option<Arc<RenderImage>> {
        self.base_capture.clone()
    }

    pub fn source_for_image(
        image: &Arc<RenderImage>,
        scale: f32,
    ) -> Arc<dyn core_session::CaptureBgraSource> {
        let size = image.size(0);
        Arc::new(crate::RenderImageBgraSource {
            image: Arc::clone(image),
            width: size.width.0 as u32,
            height: size.height.0 as u32,
            scale,
        })
    }

    /// 原子替换极速截图底层 GPU 纹理（严格调用 `cx.drop_image` 释放旧 Sprite Atlas 显存，防止显存泄漏）。
    pub fn replace_base_capture(
        &mut self,
        new_image: Arc<RenderImage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.base_capture.replace(new_image) {
            cx.drop_image(old, Some(window));
        }
        cx.notify();
    }

    fn refresh_page_backdrop(&mut self) {
        self.page_backdrop_rgba = read_page_backdrop_rgba(self.session.as_ref());
    }

    fn effective_backdrop_rgb(&self) -> u32 {
        resolve_canvas_backdrop_rgb(
            self.background,
            self.page_backdrop_rgba,
            self.fallback_backdrop_rgb,
        )
    }

    fn current_rendered_zoom(&self) -> Option<f32> {
        match self.image_slot.current() {
            Some(FrameSource::EngineFrame(frame)) => {
                let scale_factor = self.viewport.scale_factor.max(0.5) as f64;
                Some((frame.actual_view.scale / scale_factor) as f32)
            }
            _ => None,
        }
    }

    pub fn with_debug_bar(mut self, enabled: bool) -> Self {
        self.debug_bar = enabled;
        self
    }

    pub fn with_initial_viewport(mut self, origin_world: [f32; 2], zoom: f32) -> Self {
        self.viewport.origin_world = origin_world;
        self.viewport.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self
    }

    pub fn set_background(&mut self, background: RenderBackground, cx: &mut Context<Self>) {
        if self.background != background {
            self.background = background;
            self.request_render(RenderQuality::Full, cx);
            cx.notify();
        }
    }

    pub fn set_forward_pointer_to_session(&mut self, enabled: bool) {
        self.forward_pointer_to_session = enabled;
    }

    pub fn set_layered_capture_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.layered_capture_mode != enabled {
            self.layered_capture_mode = enabled;
            self.background = if enabled {
                RenderBackground::Transparent
            } else {
                RenderBackground::PageDefault
            };
            self.request_render(RenderQuality::Full, cx);
            cx.notify();
        }
    }

    pub fn set_render_crop_world(&mut self, crop: Option<RectF>) {
        self.render_crop_world = crop;
    }

    pub fn is_raw_capture(&self) -> bool {
        self.layered_capture_mode && self.image_slot.current().is_none()
            || matches!(
                self.image_slot.current(),
                Some(FrameSource::RawCapture { .. })
            )
    }

    pub fn viewport(&self) -> ViewportState {
        self.viewport
    }

    pub fn zoom_percent(&self) -> f32 {
        self.viewport.zoom * 100.0
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_viewport(&mut self, origin_world: [f32; 2], zoom: f32, cx: &mut Context<Self>) {
        self.viewport.origin_world = origin_world;
        self.viewport.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        cx.emit(CanvasViewEvent::ViewportChanged {
            zoom: self.viewport.zoom,
        });
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let w = f32::from(self.last_bounds.size.width).max(1.0);
        let h = f32::from(self.last_bounds.size.height).max(1.0);
        let cx_screen = w * 0.5;
        let cy_screen = h * 0.5;
        let world_center = [
            self.viewport.origin_world[0] + cx_screen / self.viewport.zoom,
            self.viewport.origin_world[1] + cy_screen / self.viewport.zoom,
        ];
        let next_zoom = (self.viewport.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.viewport.zoom = next_zoom;
        self.viewport.origin_world = [
            world_center[0] - cx_screen / next_zoom,
            world_center[1] - cy_screen / next_zoom,
        ];
        cx.emit(CanvasViewEvent::ViewportChanged { zoom: next_zoom });
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn fit_rect(&mut self, rect: RectF, padding: f32, cx: &mut Context<Self>) {
        let vw = f32::from(self.last_bounds.size.width);
        let vh = f32::from(self.last_bounds.size.height);
        if vw <= 1.0 || vh <= 1.0 || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let avail_w = (vw - padding * 2.0).max(32.0);
        let avail_h = (vh - padding * 2.0).max(32.0);
        let zoom = (avail_w / rect.w)
            .min(avail_h / rect.h)
            .clamp(MIN_ZOOM, 2.0);
        let center_x = rect.x + rect.w * 0.5;
        let center_y = rect.y + rect.h * 0.5;
        self.viewport.zoom = zoom;
        self.viewport.origin_world = [center_x - vw * 0.5 / zoom, center_y - vh * 0.5 / zoom];
        cx.emit(CanvasViewEvent::ViewportChanged { zoom });
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn enter_engine_rendering(&mut self, cx: &mut Context<Self>) {
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn notify_document_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_page_backdrop();
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn request_render(&mut self, quality: RenderQuality, cx: &mut Context<Self>) {
        if self.viewport.viewport_px[0] == 0 || self.viewport.viewport_px[1] == 0 {
            return;
        }
        let input = match self.session.current_render_input() {
            Ok(i) => i,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        self.next_generation += 1;
        let Some(worker) = &self.worker else {
            cx.notify();
            return;
        };
        let region_world = if self.layered_capture_mode {
            self.render_crop_world
        } else {
            None
        };
        let skip_nodes = self.session.skip_render_nodes().unwrap_or_default();
        if let Err(e) = worker.submit(RenderJob {
            generation: self.next_generation,
            input,
            viewport: self.viewport,
            region_world,
            skip_nodes,
            quality,
            alpha: self.alpha,
            background: self.background,
        }) {
            self.error = Some(e);
        }

        if quality == RenderQuality::InteractiveLod && !self.drag_needs_full_render {
            self.schedule_settle_full_render(cx);
        } else {
            self.settle_task = None;
        }
    }

    fn schedule_settle_full_render(&mut self, cx: &mut Context<Self>) {
        self.settle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SETTLE_FULL_RENDER_MS))
                .await;
            if let Err(e) = this.update(cx, |view, cx| {
                view.request_render(RenderQuality::Full, cx);
            }) {
                tracing::debug!("settle cancelled: {e}");
            }
        }));
    }

    fn sync_viewport_metrics(
        &mut self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) {
        let width_px = (f32::from(bounds.size.width) * scale_factor)
            .round()
            .max(1.0) as u32;
        let height_px = (f32::from(bounds.size.height) * scale_factor)
            .round()
            .max(1.0) as u32;

        let changed = self.last_bounds != bounds
            || self.viewport.viewport_px != [width_px, height_px]
            || (self.viewport.scale_factor - scale_factor).abs() > f32::EPSILON;

        if !changed {
            return;
        }

        self.last_bounds = bounds;
        self.viewport.viewport_px = [width_px, height_px];
        self.viewport.scale_factor = scale_factor;
        if self.next_generation == 0 && self.mode == CanvasMode::Studio {
            if self.debug_bar {
                self.fit_poc_view();
            } else if let Ok(overview) = self.session.document_overview() {
                if let Some(content) = overview.content_bounds {
                    let vw = f32::from(bounds.size.width).max(1.0);
                    let vh = f32::from(bounds.size.height).max(1.0);
                    let avail_w = (vw - 80.0).max(32.0);
                    let avail_h = (vh - 80.0).max(32.0);
                    let zoom = (avail_w / content.w.max(1.0))
                        .min(avail_h / content.h.max(1.0))
                        .clamp(MIN_ZOOM, 1.0);
                    let cx_w = content.x + content.w * 0.5;
                    let cy_w = content.y + content.h * 0.5;
                    self.viewport.zoom = zoom;
                    self.viewport.origin_world = [cx_w - vw * 0.5 / zoom, cy_w - vh * 0.5 / zoom];
                } else {
                    self.viewport.zoom = 1.0;
                    self.viewport.origin_world = [-60.0, -60.0];
                }
            }
        }

        if !self.is_raw_capture() {
            self.request_render(RenderQuality::Full, cx);
        }
    }

    pub fn world_to_local(&self, world_pos: [f32; 2]) -> [f32; 2] {
        [
            (world_pos[0] - self.viewport.origin_world[0]) * self.viewport.zoom,
            (world_pos[1] - self.viewport.origin_world[1]) * self.viewport.zoom,
        ]
    }

    pub fn last_logical_size(&self) -> [f32; 2] {
        [
            f32::from(self.last_bounds.size.width),
            f32::from(self.last_bounds.size.height),
        ]
    }

    fn to_local_and_world(&self, pos: Point<Pixels>) -> ([f32; 2], [f32; 2]) {
        let sx = f32::from(pos.x - self.last_bounds.origin.x);
        let sy = f32::from(pos.y - self.last_bounds.origin.y);
        let wx = self.viewport.origin_world[0] + sx / self.viewport.zoom;
        let wy = self.viewport.origin_world[1] + sy / self.viewport.zoom;
        ([sx, sy], [wx, wy])
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == CanvasMode::Studio {
            window.focus(&self.focus_handle, cx);
        }
        self.zoom_target = None;
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);
        if screen_pos[1] < 0.0 {
            return;
        }

        if self.mode == CanvasMode::Studio && event.button == MouseButton::Right {
            if let Ok(changed) = self.session.hit_select_at_world(world_pos) {
                if changed {
                    cx.emit(CanvasViewEvent::DocumentChanged);
                    cx.notify();
                }
            }
            cx.emit(CanvasViewEvent::ContextMenuRequested {
                screen_pos,
                world_pos,
            });
            // 不 stop_propagation，交由外层 canvas_pane 的 gpui-kit ContextMenu 接管右键菜单弹出
            return;
        }

        let wants_pan = self.mode == CanvasMode::Studio
            && (event.button == MouseButton::Middle
                || (event.button == MouseButton::Left && self.space_pressed));

        if wants_pan {
            self.pan_drag = Some(PanDragState {
                start_screen: screen_pos,
                start_origin_world: self.viewport.origin_world,
                from_right_button: event.button == MouseButton::Right,
                moved: false,
            });
            return;
        }

        let button = map_mouse_button(event.button);
        let pointer_ev = if event.click_count >= 2 && event.button == MouseButton::Left {
            CanvasPointerEvent::DoubleClick {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
                alt: event.modifiers.alt,
                ctrl: event.modifiers.control,
            }
        } else {
            CanvasPointerEvent::Down {
                world_pos,
                screen_pos,
                button,
                shift: event.modifiers.shift,
                alt: event.modifiers.alt,
                ctrl: event.modifiers.control,
            }
        };

        if !self.forward_pointer_to_session {
            cx.emit(CanvasViewEvent::Pointer {
                event: pointer_ev,
                viewport: self.viewport,
            });
            cx.notify();
            return;
        }

        if event.button != MouseButton::Left {
            return;
        }
        if self.mode == CanvasMode::Studio {
            cx.emit(CanvasViewEvent::CanvasLeftDown {
                screen_pos,
                world_pos,
            });
            let active_tool = self
                .session
                .document_overview()
                .ok()
                .map(|o| o.active_tool)
                .unwrap_or_default();
            if active_tool == "text" {
                let existing = self.session.text_node_at_world(world_pos).ok().flatten();
                cx.emit(CanvasViewEvent::TextEditRequested {
                    screen_pos,
                    world_pos,
                    existing,
                });
                cx.notify();
                return;
            }
            if event.click_count >= 2 {
                if let Ok(Some(existing)) = self.session.text_node_at_world(world_pos) {
                    cx.emit(CanvasViewEvent::TextEditRequested {
                        screen_pos,
                        world_pos,
                        existing: Some(existing),
                    });
                    cx.notify();
                    return;
                }
            }
        }
        let dirty = self.session.handle_pointer(pointer_ev, self.viewport);
        if self.pointer_result(dirty) {
            self.request_render(RenderQuality::InteractiveLod, cx);
        }
        cx.emit(CanvasViewEvent::DocumentChanged);
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);

        if let Some(drag) = self.pan_drag.as_mut() {
            let raw_dx = screen_pos[0] - drag.start_screen[0];
            let raw_dy = screen_pos[1] - drag.start_screen[1];
            if raw_dx.hypot(raw_dy) > 4.0 {
                drag.moved = true;
            }
            if !drag.from_right_button || drag.moved {
                let dx = raw_dx / self.viewport.zoom;
                let dy = raw_dy / self.viewport.zoom;
                self.viewport.origin_world = [
                    drag.start_origin_world[0] - dx,
                    drag.start_origin_world[1] - dy,
                ];
                let elapsed_ms = self
                    .last_interactive_submit
                    .map(|t| t.elapsed().as_millis() as u64);
                if should_submit_interactive_pan(self.image_slot.current().is_some(), elapsed_ms) {
                    self.last_interactive_submit = Some(Instant::now());
                    self.request_render(RenderQuality::InteractiveLod, cx);
                } else {
                    self.schedule_settle_full_render(cx);
                }
                cx.notify();
            }
            return;
        }

        let pointer_ev = if event.dragging() {
            CanvasPointerEvent::Move {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
                alt: event.modifiers.alt,
                ctrl: event.modifiers.control,
            }
        } else {
            CanvasPointerEvent::Hover {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
                alt: event.modifiers.alt,
                ctrl: event.modifiers.control,
            }
        };

        if !self.forward_pointer_to_session {
            cx.emit(CanvasViewEvent::Pointer {
                event: pointer_ev,
                viewport: self.viewport,
            });
            cx.notify();
            return;
        }

        if event.pressed_button.is_some() && event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let dirty = self.session.handle_pointer(pointer_ev, self.viewport);
        if self.pointer_result(dirty) {
            // Submit immediately; the worker already coalesces pending frames.
            self.drag_needs_full_render = event.dragging();
            self.request_render(RenderQuality::InteractiveLod, cx);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);
        if let Some(drag) = self.pan_drag.take() {
            if drag.from_right_button && !drag.moved && self.mode == CanvasMode::Studio {
                cx.emit(CanvasViewEvent::ContextMenuRequested {
                    screen_pos,
                    world_pos,
                });
            } else {
                self.request_render(RenderQuality::Full, cx);
            }
            cx.notify();
            return;
        }

        let pointer_ev = CanvasPointerEvent::Up {
            world_pos,
            screen_pos,
            button: map_mouse_button(event.button),
            shift: event.modifiers.shift,
            alt: event.modifiers.alt,
            ctrl: event.modifiers.control,
        };

        if !self.forward_pointer_to_session {
            cx.emit(CanvasViewEvent::Pointer {
                event: pointer_ev,
                viewport: self.viewport,
            });
            cx.notify();
            return;
        }

        if event.button != MouseButton::Left {
            return;
        }
        if self.mode == CanvasMode::Studio {
            cx.emit(CanvasViewEvent::CanvasLeftDown {
                screen_pos,
                world_pos,
            });
            let active_tool = self
                .session
                .document_overview()
                .ok()
                .map(|o| o.active_tool)
                .unwrap_or_default();
            if active_tool == "text" {
                let existing = self.session.text_node_at_world(world_pos).ok().flatten();
                cx.emit(CanvasViewEvent::TextEditRequested {
                    screen_pos,
                    world_pos,
                    existing,
                });
                cx.notify();
                return;
            }
            if event.click_count >= 2 {
                if let Ok(Some(existing)) = self.session.text_node_at_world(world_pos) {
                    cx.emit(CanvasViewEvent::TextEditRequested {
                        screen_pos,
                        world_pos,
                        existing: Some(existing),
                    });
                    cx.notify();
                    return;
                }
            }
        }
        let dirty = self.session.handle_pointer(pointer_ev, self.viewport);
        let pending = std::mem::take(&mut self.drag_needs_full_render);
        if self.pointer_result(dirty) || pending {
            self.request_render(RenderQuality::Full, cx);
        }
        cx.emit(CanvasViewEvent::DocumentChanged);
        cx.notify();
    }

    fn animate_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((target, screen_pos)) = self.zoom_target else {
            return;
        };
        let elapsed_ms = self
            .last_interactive_submit
            .map(|t| t.elapsed().as_millis() as u64);
        let world_before = [
            self.viewport.origin_world[0] + screen_pos[0] / self.viewport.zoom,
            self.viewport.origin_world[1] + screen_pos[1] / self.viewport.zoom,
        ];
        let remaining = (target / self.viewport.zoom).ln();
        let next_zoom = if remaining.abs() < 0.001 {
            self.zoom_target = None;
            target
        } else {
            cx.on_next_frame(window, Self::animate_zoom);
            self.viewport.zoom * (remaining * 0.38).exp()
        };
        self.viewport.zoom = next_zoom;
        self.viewport.origin_world = [
            world_before[0] - screen_pos[0] / next_zoom,
            world_before[1] - screen_pos[1] / next_zoom,
        ];
        cx.emit(CanvasViewEvent::ViewportChanged { zoom: next_zoom });
        // 保留上一帧 GPU 纹理即时重投影；高频滚轮期间跳过冗余全量光栅化，停手 80ms 后清晰重绘。
        if should_submit_interactive_zoom(self.current_rendered_zoom(), next_zoom, elapsed_ms) {
            self.last_interactive_submit = Some(Instant::now());
            self.request_render(RenderQuality::InteractiveLod, cx);
        } else {
            self.schedule_settle_full_render(cx);
        }
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != CanvasMode::Studio {
            return;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
        };

        let elapsed_ms = self
            .last_interactive_submit
            .map(|t| t.elapsed().as_millis() as u64);
        if event.modifiers.control {
            let (screen_pos, _) = self.to_local_and_world(event.position);
            let base = self.zoom_target.map_or(self.viewport.zoom, |z| z.0);
            let target = (base * (dy * 0.0025).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
            if self.zoom_target.replace((target, screen_pos)).is_none() {
                self.animate_zoom(window, cx);
            }
        } else {
            self.viewport.origin_world[0] -= dx / self.viewport.zoom;
            self.viewport.origin_world[1] -= dy / self.viewport.zoom;
            if should_submit_interactive_pan(self.image_slot.current().is_some(), elapsed_ms) {
                self.last_interactive_submit = Some(Instant::now());
                self.request_render(RenderQuality::InteractiveLod, cx);
            } else {
                self.schedule_settle_full_render(cx);
            }
        }

        cx.notify();
    }

    fn pointer_result(&mut self, result: Result<bool, String>) -> bool {
        match result {
            Ok(dirty) => dirty,
            Err(e) => {
                tracing::warn!("pointer: {e}");
                self.error = Some(e);
                false
            }
        }
    }

    fn fit_poc_view(&mut self) {
        self.viewport.zoom = (f32::from(self.last_bounds.size.width) / 4300.0)
            .min(f32::from(self.last_bounds.size.height) / 2700.0)
            .clamp(MIN_ZOOM, 1.0);
        self.viewport.origin_world = [-100.0, -100.0];
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.control {
            let command = match key {
                "z" if event.keystroke.modifiers.shift => Some("edit.redo"),
                "z" => Some("edit.undo"),
                "y" => Some("edit.redo"),
                "d" if self.mode == CanvasMode::Studio => Some("edit.duplicate"),
                "c" if self.mode == CanvasMode::Studio => Some("edit.copy"),
                "v" if self.mode == CanvasMode::Studio => Some("edit.paste"),
                "g" if self.mode == CanvasMode::Studio && event.keystroke.modifiers.shift => {
                    Some("object.ungroup")
                }
                "g" if self.mode == CanvasMode::Studio => Some("object.group"),
                _ => None,
            };
            if let Some(command) = command {
                match self.session.run_command(command, "{}") {
                    Ok(()) => {
                        self.request_render(RenderQuality::Full, cx);
                        cx.emit(CanvasViewEvent::DocumentChanged);
                    }
                    Err(e) => tracing::debug!("canvas shortcut {command} ignored: {e}"),
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if self.mode == CanvasMode::Studio {
            let step = if event.keystroke.modifiers.shift {
                10.0_f64
            } else {
                1.0_f64
            };
            let nudge = match key {
                "up" | "arrowup" => Some((0.0, -step)),
                "down" | "arrowdown" => Some((0.0, step)),
                "left" | "arrowleft" => Some((-step, 0.0)),
                "right" | "arrowright" => Some((step, 0.0)),
                _ => None,
            };
            if let Some((dx, dy)) = nudge {
                let params = format!(r#"{{"dx":{dx},"dy":{dy}}}"#);
                match self.session.run_command("transform.move", &params) {
                    Ok(()) => {
                        self.request_render(RenderQuality::Full, cx);
                        cx.emit(CanvasViewEvent::DocumentChanged);
                    }
                    Err(e) => tracing::debug!("transform.move ignored: {e}"),
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }

            if matches!(key, "delete" | "backspace") {
                match self.session.run_command("edit.delete", "{}") {
                    Ok(()) => {
                        self.request_render(RenderQuality::Full, cx);
                        cx.emit(CanvasViewEvent::DocumentChanged);
                    }
                    Err(e) => tracing::debug!("edit.delete ignored: {e}"),
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }

            let tool_cmd = match key {
                "v" => Some("tool.move"),
                "f" => Some("tool.frame"),
                "r" if !self.debug_bar => Some("tool.rectangle"),
                "o" => Some("tool.ellipse"),
                "l" if event.keystroke.modifiers.shift => Some("tool.arrow"),
                "l" => Some("tool.line"),
                "t" => Some("tool.text"),
                _ => None,
            };
            if let Some(cmd) = tool_cmd {
                if let Err(e) = self.session.run_command(cmd, "{}") {
                    tracing::debug!("tool shortcut {cmd} ignored: {e}");
                } else {
                    cx.emit(CanvasViewEvent::DocumentChanged);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }

        if self.debug_bar {
            match event.keystroke.key.as_str() {
                "b" => {
                    self.dark = !self.dark;
                    cx.notify();
                }
                "p" => {
                    self.alpha = if self.alpha == AlphaMode::Premultiplied {
                        AlphaMode::Straight
                    } else {
                        AlphaMode::Premultiplied
                    };
                    self.request_render(RenderQuality::Full, cx);
                    cx.notify();
                }
                "r" => {
                    self.fit_poc_view();
                    self.request_render(RenderQuality::Full, cx);
                    cx.notify();
                }
                _ => {}
            }
        }
        if event.keystroke.key == "space" {
            self.space_pressed = true;
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.space_pressed = false;
        }
    }
}

fn map_mouse_button(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        _ => 3,
    }
}

impl Render for FigCanvasView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().clone();
        let frame_source = self.image_slot.current().cloned();
        let base_capture = if self.layered_capture_mode {
            self.base_capture.clone()
        } else {
            None
        };
        let viewport = self.viewport;
        let overlay_snapshot = self.session.overlay_snapshot().unwrap_or_else(|e| {
            self.error = Some(e);
            Default::default()
        });
        let guide_badges: Vec<(f32, f32, String)> = if self.mode == CanvasMode::Studio {
            overlay_snapshot
                .snap_guides
                .iter()
                .filter_map(|g| {
                    let label = g.label.as_ref()?.clone();
                    let mx =
                        ((g.start[0] + g.end[0]) * 0.5 - viewport.origin_world[0]) * viewport.zoom;
                    let my =
                        ((g.start[1] + g.end[1]) * 0.5 - viewport.origin_world[1]) * viewport.zoom;
                    Some((mx, my, label))
                })
                .collect()
        } else {
            Vec::new()
        };
        let canvas_w = f32::from(self.last_bounds.size.width).max(1.0);
        let canvas_h = f32::from(self.last_bounds.size.height).max(1.0);
        let size_badge_ui: Option<(f32, f32, String)> = if self.mode == CanvasMode::Studio {
            overlay_snapshot.size_badge.map(|sb| {
                let label = format!("{} × {}", sb.width.round() as i64, sb.height.round() as i64);
                let est_w = (label.chars().count() as f32 * 6.8 + 14.0).clamp(44.0, 140.0);
                let cx_screen = (sb.bounds_world.x + sb.bounds_world.w * 0.5
                    - viewport.origin_world[0])
                    * viewport.zoom;
                let bottom_screen = (sb.bounds_world.y + sb.bounds_world.h
                    - viewport.origin_world[1])
                    * viewport.zoom;
                let left = (cx_screen - est_w * 0.5).clamp(4.0, (canvas_w - est_w - 4.0).max(4.0));
                let top = (bottom_screen + 8.0).clamp(4.0, (canvas_h - 24.0).max(4.0));
                (left, top, label)
            })
        } else {
            None
        };
        let rotation_badge_ui: Option<(f32, f32, String)> = if self.mode == CanvasMode::Studio {
            overlay_snapshot.rotation_badge.map(|rb| {
                let label = format!("{:.0}°", rb.angle_deg);
                let ax = (rb.anchor_world[0] - viewport.origin_world[0]) * viewport.zoom + 10.0;
                let ay = (rb.anchor_world[1] - viewport.origin_world[1]) * viewport.zoom - 12.0;
                (
                    ax.clamp(4.0, (canvas_w - 48.0).max(4.0)),
                    ay.clamp(4.0, (canvas_h - 24.0).max(4.0)),
                    label,
                )
            })
        } else {
            None
        };
        let shape_badge_ui: Option<(f32, f32, String)> = if self.mode == CanvasMode::Studio {
            overlay_snapshot.shape_badge.as_ref().map(|sb| {
                let ax = (sb.anchor_world[0] - viewport.origin_world[0]) * viewport.zoom + 12.0;
                let ay = (sb.anchor_world[1] - viewport.origin_world[1]) * viewport.zoom + 12.0;
                (
                    ax.clamp(4.0, (canvas_w - 84.0).max(4.0)),
                    ay.clamp(4.0, (canvas_h - 24.0).max(4.0)),
                    sb.label.clone(),
                )
            })
        } else {
            None
        };
        let frame_labels_ui: Vec<(f32, f32, String, bool)> = if self.mode == CanvasMode::Studio {
            overlay_snapshot
                .frame_labels
                .iter()
                .filter_map(|fl| {
                    let left = (fl.anchor_world[0] - viewport.origin_world[0]) * viewport.zoom;
                    let top =
                        (fl.anchor_world[1] - viewport.origin_world[1]) * viewport.zoom - 22.0;
                    if left < -240.0
                        || left > canvas_w + 20.0
                        || top < -32.0
                        || top > canvas_h + 20.0
                    {
                        return None;
                    }
                    Some((left, top, fl.name.clone(), fl.selected))
                })
                .collect()
        } else {
            Vec::new()
        };
        let studio_cursor = if self.mode == CanvasMode::Studio {
            Some(map_cursor_hint(overlay_snapshot.cursor_hint))
        } else {
            None
        };

        let mut root = div()
            .id("fig-canvas-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            // 边界外松开也结束拖拽，避免粘手。
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up));
        if let Some(cursor) = studio_cursor {
            root = root.cursor(cursor);
        }

        let studio_backdrop_rgb = if self.mode == CanvasMode::Studio && !self.debug_bar {
            Some(self.effective_backdrop_rgb())
        } else {
            None
        };

        if self.debug_bar {
            let status = format!(
                "M2 4K | B: {}背景 | P: {:?} | R: 复位 | 帧 {}/{} | {:.0}% | 右/中键平移 · Ctrl+滚轮缩放 | {}",
                if self.dark { "黑" } else { "白" },
                self.alpha,
                self.last_applied_generation,
                self.next_generation,
                self.viewport.zoom * 100.0,
                self.error.as_deref().unwrap_or(
                    if self.last_applied_generation < self.next_generation {
                        "渲染中…"
                    } else {
                        "就绪"
                    }
                )
            );
            root = root
                .bg(gpui_kit::gpui::rgb(if self.dark {
                    0x000000
                } else {
                    0xFFFFFF
                }))
                .child(
                    div()
                        .h(px(44.0))
                        .flex_shrink_0()
                        .px_3()
                        .flex()
                        .items_center()
                        .text_color(gpui_kit::gpui::rgb(0xFFFFFF))
                        .bg(gpui_kit::gpui::rgb(0x202631))
                        .child(status),
                );
        } else if let Some(backdrop_rgb) = studio_backdrop_rgb {
            root = root.bg(rgb(backdrop_rgb));
        }

        root.child(
            canvas(
                move |bounds, window, cx| {
                    let scale = window.scale_factor();
                    entity.update(cx, |view, cx| {
                        view.sync_viewport_metrics(bounds, scale, cx);
                    });
                },
                move |bounds, _state, window, _cx| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        // 工作台缩放/平移露出纹理外缘时，始终铺满与页面/主题一致的底色，绝不闪现纯黑底。
                        if let Some(backdrop_rgb) = studio_backdrop_rgb {
                            window.paint_quad(fill(bounds, rgb(backdrop_rgb)));
                        }
                        // 分层截图模式：常驻 GPU 截屏底图（0 CPU 重绘、0 GPU 重传），其上叠加透明标注层。
                        if let Some(base) = &base_capture {
                            if let Err(e) = window.paint_image(
                                bounds,
                                bounds,
                                Corners::default(),
                                Arc::clone(base),
                                0,
                                false,
                            ) {
                                tracing::warn!("paint_image(base_capture): {e}");
                            }
                        }
                        if let Some(source) = &frame_source {
                            match source {
                                FrameSource::RawCapture { image, .. } => {
                                    if let Err(e) = window.paint_image(
                                        bounds,
                                        bounds,
                                        Corners::default(),
                                        Arc::clone(image),
                                        0,
                                        false,
                                    ) {
                                        tracing::warn!("paint_image: {e}");
                                    }
                                }
                                FrameSource::EngineFrame(frame) => {
                                    let reproj =
                                        compute_reprojection_rect(&frame.actual_view, viewport);
                                    if reproj.x.is_finite()
                                        && reproj.y.is_finite()
                                        && reproj.w.is_finite()
                                        && reproj.h.is_finite()
                                        && reproj.w > 0.5
                                        && reproj.h > 0.5
                                    {
                                        let draw_bounds = Bounds::new(
                                            point(
                                                bounds.origin.x + px(reproj.x),
                                                bounds.origin.y + px(reproj.y),
                                            ),
                                            size(px(reproj.w), px(reproj.h)),
                                        );
                                        if let Err(e) = window.paint_image(
                                            bounds,
                                            draw_bounds,
                                            Corners::default(),
                                            Arc::clone(&frame.image),
                                            0,
                                            false,
                                        ) {
                                            tracing::warn!("paint_image: {e}");
                                        }
                                    }
                                }
                            }
                        }
                        paint_overlay(window, bounds, viewport, &overlay_snapshot);
                    });
                },
            )
            .w_full()
            .flex_1(),
        )
        .children(
            frame_labels_ui
                .into_iter()
                .map(|(left, top, name, selected)| {
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .text_size(px(11.5))
                        .text_color(if selected {
                            rgb(0x059669)
                        } else {
                            rgb(0x64748B)
                        })
                        .child(name)
                }),
        )
        .children(guide_badges.into_iter().map(|(mx, my, label)| {
            div()
                .absolute()
                .left(px((mx - 14.0).max(2.0)))
                .top(px((my - 9.0).max(2.0)))
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(rgba(0xFF4D_4FFF))
                .text_color(rgb(0xFFFFFF))
                .font_family("Consolas")
                .text_size(px(10.5))
                .child(label)
        }))
        .children(size_badge_ui.into_iter().map(|(left, top, label)| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(rgba(0x057A_55FF))
                .text_color(rgb(0xFFFFFF))
                .font_family("Consolas")
                .text_size(px(11.0))
                .child(label)
        }))
        .children(shape_badge_ui.into_iter().map(|(left, top, label)| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(rgba(0x057A_55FF))
                .text_color(rgb(0xFFFFFF))
                .text_size(px(11.0))
                .child(label)
        }))
        .children(rotation_badge_ui.into_iter().map(|(left, top, label)| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(rgba(0x057A_55FF))
                .text_color(rgb(0xFFFFFF))
                .font_family("Consolas")
                .text_size(px(11.0))
                .child(label)
        }))
    }
}

fn read_page_backdrop_rgba(session: &dyn SessionPort) -> Option<[u8; 4]> {
    let ov = session.document_overview().ok()?;
    let raw = ov.page_background_hex.trim().trim_start_matches('#');
    if raw.len() == 6 {
        let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
        let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
        let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
        Some([r, g, b, 255])
    } else if raw.len() == 8 {
        let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
        let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
        let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
        let a = u8::from_str_radix(&raw[6..8], 16).ok()?;
        Some([r, g, b, a])
    } else {
        None
    }
}

fn map_cursor_hint(hint: CanvasCursorHint) -> CursorStyle {
    match hint {
        CanvasCursorHint::Default => CursorStyle::Arrow,
        CanvasCursorHint::Crosshair => CursorStyle::Crosshair,
        CanvasCursorHint::Move => CursorStyle::Arrow,
        CanvasCursorHint::ResizeH => CursorStyle::ResizeLeftRight,
        CanvasCursorHint::ResizeV => CursorStyle::ResizeUpDown,
        CanvasCursorHint::ResizeNwSe => CursorStyle::ResizeUpLeftDownRight,
        CanvasCursorHint::ResizeNeSw => CursorStyle::ResizeUpRightDownLeft,
        CanvasCursorHint::Rotate => CursorStyle::PointingHand,
        CanvasCursorHint::Grab => CursorStyle::OpenHand,
        CanvasCursorHint::Grabbing => CursorStyle::ClosedHand,
        CanvasCursorHint::Text => CursorStyle::IBeam,
        CanvasCursorHint::Copy => CursorStyle::OperationNotAllowed,
    }
}
