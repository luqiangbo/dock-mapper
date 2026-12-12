use std::sync::Arc;
use std::time::Duration;

use gpui_kit::gpui::{
    App, Bounds, ContentMask, Context, Corners, EventEmitter, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent, Styled,
    Subscription, Task, Window, canvas, div, point, px, size,
};

use crate::overlay::paint_overlay;
use crate::pixel::GpuImageSlot;
use crate::protocol::{
    AlphaMode, CanvasMode, CanvasPointerEvent, CanvasViewEvent, FrameSource, RectF,
    RenderBackground, RenderJob, RenderQuality, SessionPort, ViewportState,
};
use crate::viewport::compute_reprojection_rect;
use crate::worker::RenderWorkerHandle;

const SETTLE_FULL_RENDER_MS: u64 = 120;
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 32.0;

#[derive(Debug, Clone, Copy)]
struct PanDragState {
    start_screen: [f32; 2],
    start_origin_world: [f32; 2],
}

pub struct FigCanvasView {
    mode: CanvasMode,
    alpha: AlphaMode,
    background: RenderBackground,
    debug_bar: bool,
    dark: bool,
    forward_pointer_to_session: bool,
    error: Option<String>,
    session: Arc<dyn SessionPort>,
    worker: Option<RenderWorkerHandle>,
    image_slot: GpuImageSlot,

    viewport: ViewportState,
    last_bounds: Bounds<Pixels>,
    next_generation: u64,
    last_applied_generation: u64,

    space_pressed: bool,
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
        });

        let mut image_slot = GpuImageSlot::default();
        if let Some(raw) = initial_raw_capture {
            image_slot.replace(raw, window, cx);
        }

        let viewport = ViewportState {
            origin_world: [0.0, 0.0],
            zoom: 1.0,
            viewport_px: [0, 0],
            scale_factor: window.scale_factor(),
        };
        let focus_handle = cx.focus_handle();
        if mode == CanvasMode::QuickCapture {
            window.focus(&focus_handle, cx);
        }

        Self {
            mode,
            alpha: AlphaMode::Straight,
            background: RenderBackground::PageDefault,
            debug_bar: false,
            dark: false,
            forward_pointer_to_session: mode == CanvasMode::Studio,
            error: startup_error,
            session,
            worker,
            image_slot,
            viewport,
            last_bounds: Bounds::default(),
            next_generation: 0,
            last_applied_generation: 0,
            space_pressed: false,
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

    pub fn is_raw_capture(&self) -> bool {
        matches!(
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

    pub fn set_viewport(
        &mut self,
        origin_world: [f32; 2],
        zoom: f32,
        cx: &mut Context<Self>,
    ) {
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
        self.viewport.origin_world = [
            center_x - vw * 0.5 / zoom,
            center_y - vh * 0.5 / zoom,
        ];
        cx.emit(CanvasViewEvent::ViewportChanged { zoom });
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn enter_engine_rendering(&mut self, cx: &mut Context<Self>) {
        self.request_render(RenderQuality::Full, cx);
        cx.notify();
    }

    pub fn notify_document_changed(&mut self, cx: &mut Context<Self>) {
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
        if let Err(e) = worker.submit(RenderJob {
            generation: self.next_generation,
            input,
            viewport: self.viewport,
            quality,
            alpha: self.alpha,
            background: self.background,
        }) {
            self.error = Some(e);
        }

        if quality == RenderQuality::InteractiveLod {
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
                    self.viewport.origin_world = [
                        cx_w - vw * 0.5 / zoom,
                        cy_w - vh * 0.5 / zoom,
                    ];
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
        window.focus(&self.focus_handle, cx);
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);
        if screen_pos[1] < 0.0 {
            return;
        }

        let wants_pan = self.mode == CanvasMode::Studio
            && (event.button == MouseButton::Right
                || event.button == MouseButton::Middle
                || (event.button == MouseButton::Left && self.space_pressed));

        if wants_pan {
            self.pan_drag = Some(PanDragState {
                start_screen: screen_pos,
                start_origin_world: self.viewport.origin_world,
            });
            return;
        }

        let button = map_mouse_button(event.button);
        let pointer_ev = if event.click_count >= 2 && event.button == MouseButton::Left {
            CanvasPointerEvent::DoubleClick {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
            }
        } else {
            CanvasPointerEvent::Down {
                world_pos,
                screen_pos,
                button,
                shift: event.modifiers.shift,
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

        if let Some(drag) = self.pan_drag {
            let dx = (screen_pos[0] - drag.start_screen[0]) / self.viewport.zoom;
            let dy = (screen_pos[1] - drag.start_screen[1]) / self.viewport.zoom;
            self.viewport.origin_world = [
                drag.start_origin_world[0] - dx,
                drag.start_origin_world[1] - dy,
            ];
            self.request_render(RenderQuality::InteractiveLod, cx);
            cx.notify();
            return;
        }

        let pointer_ev = if event.dragging() {
            CanvasPointerEvent::Move {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
            }
        } else {
            CanvasPointerEvent::Hover {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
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
            self.request_render(RenderQuality::InteractiveLod, cx);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.pan_drag.take().is_some() {
            self.request_render(RenderQuality::Full, cx);
            cx.notify();
            return;
        }

        let (screen_pos, world_pos) = self.to_local_and_world(event.position);
        let pointer_ev = CanvasPointerEvent::Up {
            world_pos,
            screen_pos,
            button: map_mouse_button(event.button),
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
        let dirty = self.session.handle_pointer(pointer_ev, self.viewport);
        if self.pointer_result(dirty) {
            self.request_render(RenderQuality::Full, cx);
        }
        cx.emit(CanvasViewEvent::DocumentChanged);
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != CanvasMode::Studio {
            return;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
        };

        if event.modifiers.control {
            let (screen_pos, world_before) = self.to_local_and_world(event.position);
            let factor = (1.0 + dy * 0.0025).clamp(0.5, 2.0);
            let next_zoom = (self.viewport.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            self.viewport.zoom = next_zoom;
            self.viewport.origin_world = [
                world_before[0] - screen_pos[0] / next_zoom,
                world_before[1] - screen_pos[1] / next_zoom,
            ];
            cx.emit(CanvasViewEvent::ViewportChanged { zoom: next_zoom });
        } else {
            self.viewport.origin_world[0] -= dx / self.viewport.zoom;
            self.viewport.origin_world[1] -= dy / self.viewport.zoom;
        }

        self.request_render(RenderQuality::InteractiveLod, cx);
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
        if event.keystroke.modifiers.control {
            let command = match event.keystroke.key.as_str() {
                "z" if event.keystroke.modifiers.shift => Some("edit.redo"),
                "z" => Some("edit.undo"),
                "y" => Some("edit.redo"),
                _ => None,
            };
            if let Some(command) = command {
                match self.session.run_command(command, "{}") {
                    Ok(()) => {
                        self.request_render(RenderQuality::Full, cx);
                        cx.emit(CanvasViewEvent::DocumentChanged);
                    }
                    Err(e) => self.error = Some(e),
                }
                cx.notify();
            }
            return;
        }

        if self.mode == CanvasMode::Studio
            && matches!(event.keystroke.key.as_str(), "delete" | "backspace")
        {
            match self.session.run_command("edit.delete", "{}") {
                Ok(()) => {
                    self.request_render(RenderQuality::Full, cx);
                    cx.emit(CanvasViewEvent::DocumentChanged);
                }
                Err(e) => tracing::debug!("edit.delete ignored: {e}"),
            }
            cx.notify();
            return;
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
        let viewport = self.viewport;
        let overlay_snapshot = self.session.overlay_snapshot().unwrap_or_else(|e| {
            self.error = Some(e);
            Default::default()
        });

        let mut root = div()
            .id("fig-canvas-root")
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
        } else {
            root = root.bg(gpui_kit::gpui::rgb(0x1E2026));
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
                        paint_overlay(window, bounds, viewport, &overlay_snapshot);
                    });
                },
            )
            .w_full()
            .flex_1(),
        )
    }
}
