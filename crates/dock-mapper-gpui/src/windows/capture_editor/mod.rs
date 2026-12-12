//! Opt-in community screenshot editor. The legacy overlay remains the default.
pub mod backend;
mod canvas;
mod export;
mod session;
mod text;
mod text_buffer;
mod toolbar;

use crate::{state::DockMapperGlobal, windows::annotations::OutputDecoration};
use dock_mapper_core::{
    events::DomainEvent,
    screenshot::{clipboard, CaptureData},
    AppContext as CoreContext,
};
use gpui_kit::{prelude::FluentBuilder, *};
use image::ImageFormat;
use session::{Session, TextRequest, Tool};
use snow_draw_engine as draw;
use std::{
    ops::Range,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use text::{Draft, TextLayout};
use text_buffer::TextBuffer;

pub struct CommunityCaptureView {
    ctx: Arc<CoreContext>,
    capture: CaptureData,
    background: Arc<RenderImage>,
    bgra: Arc<[u8]>,
    session: Session,
    focus: FocusHandle,
    edit: Option<Draft>,
    pointer: [f64; 2],
    canvas_origin: Point<Pixels>,
    space_pan: bool,
    palette: bool,
    busy: bool,
    alive: Arc<AtomicBool>,
    status: String,
    pending_history: Option<Vec<u8>>,
    _activation: Subscription,
}
impl CommunityCaptureView {
    pub fn prepare_session(capture: &CaptureData) -> Result<Session, String> {
        let mut s = Session::new(
            capture.image_width,
            capture.image_height,
            capture.scale_factor,
        )?;
        s.candidates = capture
            .window_candidates
            .iter()
            .map(|c| {
                [
                    (c.x * s.scale).round() as i32,
                    (c.y * s.scale).round() as i32,
                    ((c.x + c.width) * s.scale).round() as i32,
                    ((c.y + c.height) * s.scale).round() as i32,
                ]
            })
            .collect();
        Ok(s)
    }
    pub fn from_prepared(
        ctx: Arc<CoreContext>,
        capture: CaptureData,
        background: Arc<RenderImage>,
        bgra: Vec<u8>,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("DockMapper - 社区截图原型");
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                if let Err(e) = this.session.lost_focus() {
                    this.status = e;
                }
                window.release_pointer();
                this.space_pan = false;
                if let Some(edit) = &mut this.edit {
                    edit.selecting = false;
                }
                cx.notify();
            }
        });
        Self {
            ctx,
            capture,
            background,
            bgra: bgra.into(),
            session,
            focus,
            edit: None,
            pointer: [0., 0.],
            canvas_origin: point(px(0.), px(0.)),
            space_pan: false,
            palette: false,
            busy: false,
            alive: Arc::new(AtomicBool::new(true)),
            status: String::new(),
            pending_history: None,
            _activation: activation,
        }
    }
    fn feedback(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.status = error;
        }
        cx.notify();
    }
    fn local(&self, p: Point<Pixels>) -> [f64; 2] {
        [
            f32::from(p.x - self.canvas_origin.x) as f64,
            f32::from(p.y - self.canvas_origin.y) as f64,
        ]
    }
    fn pointer_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_history.is_some() {
            return;
        }
        self.palette = false;
        self.focus.focus(window, cx);
        if let Some(edit) = &mut self.edit {
            if edit.contains(ev.position) {
                let byte = edit.layout.index(ev.position - edit.window_origin);
                if ev.click_count >= 2 {
                    edit.buffer.anchor = 0;
                    edit.buffer.caret = edit.buffer.text.len();
                } else {
                    edit.buffer.select(byte, ev.modifiers.shift);
                }
                edit.selecting = true;
                window.notify_text_selection_changed(&self.focus);
                cx.notify();
                return;
            }
            if !self.commit_text(window, cx) {
                return;
            }
        }
        self.pointer = self.local(ev.position);
        self.session.double_click = ev.click_count >= 2;
        self.session.modifiers = draw::Modifiers {
            ctrl: ev.modifiers.control,
            shift: ev.modifiers.shift,
            alt: ev.modifiers.alt,
            meta: ev.modifiers.platform,
        };
        let result = self.session.down(self.pointer);
        self.feedback(result, cx);
        if let Some(request) = self.session.take_text_request() {
            self.begin_text(request, window, cx);
        }
    }
    fn pointer_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_history.is_some() {
            return;
        }
        self.pointer = self.local(ev.position);
        if let Some(edit) = &mut self.edit {
            if edit.selecting {
                let byte = edit.layout.index(ev.position - edit.window_origin);
                edit.buffer.select(byte, true);
                window.notify_text_selection_changed(&self.focus);
                cx.notify();
            }
            return;
        }
        self.session.modifiers = draw::Modifiers {
            ctrl: ev.modifiers.control,
            shift: ev.modifiers.shift,
            alt: ev.modifiers.alt,
            meta: ev.modifiers.platform,
        };
        let result = self
            .session
            .moved(self.pointer, self.space_pan, ev.modifiers.shift);
        self.feedback(result, cx);
    }
    fn pointer_up(&mut self, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.edit {
            edit.selecting = false;
            cx.notify();
            return;
        }
        if self.busy || self.pending_history.is_some() {
            return;
        }
        self.pointer = self.local(ev.position);
        let result = self
            .session
            .moved(self.pointer, self.space_pan, ev.modifiers.shift)
            .and_then(|_| self.session.up(self.pointer));
        self.feedback(result, cx);
    }
    fn begin_text(&mut self, request: TextRequest, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| {
            let (target, origin, contents, style) = match request {
                TextRequest::New(origin) => {
                    let mut style = self.session.text_style()?;
                    let c = self.session.color;
                    style.color = draw::ColorRgba8 {
                        r: c[0],
                        g: c[1],
                        b: c[2],
                        a: c[3],
                    };
                    (draw::TextCommitTarget::New, origin, String::new(), style)
                }
                TextRequest::Existing(id) => {
                    let info = self
                        .session
                        .engine
                        .text_element_info(id)
                        .map_err(|e| format!("读取文字失败：{e:?}"))?;
                    (
                        draw::TextCommitTarget::Existing(id),
                        [
                            info.center.x - info.width / 2.,
                            info.center.y - info.height / 2.,
                        ],
                        info.text,
                        self.session.text_style()?,
                    )
                }
            };
            let layout = TextLayout::new(&contents, &style, self.session.scale, window);
            let window_origin = self.canvas_origin
                + point(
                    px((origin[0] / self.session.scale) as f32),
                    px((origin[1] / self.session.scale) as f32),
                );
            self.edit = Some(Draft {
                target,
                origin,
                style,
                buffer: TextBuffer::new(contents),
                layout,
                window_origin,
                selecting: false,
            });
            Ok(())
        })();
        self.feedback(result, cx);
        self.focus.focus(window, cx);
        window.notify_text_input_changed(&self.focus);
    }
    fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.edit.as_ref() else {
            return true;
        };
        if edit.buffer.marked.is_some() {
            self.status = "请先确认输入法候选，再结束编辑".into();
            cx.notify();
            return false;
        }
        let scale = self.session.scale;
        let layout = draw::TextLayoutSize::with_content(
            edit.layout.width as f64 * scale,
            edit.layout.height as f64 * scale,
            edit.layout.width as f64 * scale,
            edit.layout.height as f64 * scale,
        );
        let result = self.session.commit_text(
            edit.target,
            edit.origin,
            edit.buffer.text.clone(),
            layout,
            edit.style.clone(),
        );
        match result {
            Ok(()) => {
                self.edit = None;
                window.notify_text_input_changed(&self.focus);
                cx.notify();
                true
            }
            Err(e) => {
                self.status = e;
                cx.notify();
                false
            }
        }
    }
    fn replace_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if let Some(edit) = &mut self.edit {
            if edit.buffer.replace(range, text, composing, selection) {
                edit.refresh(self.session.scale, window);
            } else {
                self.status = "文字不能超过 64 KiB，且不能包含空字符；原内容已保留".into();
            }
            window.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }
    fn change_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.pending_history.is_some() || !self.commit_text(window, cx) {
            return;
        }
        window.release_pointer();
        self.palette = false;
        let result = self.session.set_tool(tool);
        self.feedback(result, cx);
        self.focus.focus(window, cx);
    }
    fn cancel_or_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "正在完成复制，请稍候".into();
            cx.notify();
            return;
        }
        if self
            .edit
            .as_ref()
            .is_some_and(|e| e.buffer.marked.is_some())
        {
            return;
        }
        if self.edit.take().is_some() {
            window.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        match self.session.cancel() {
            Ok(true) => {
                window.release_pointer();
                cx.notify();
                return;
            }
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
            _ => {}
        }
        if self.palette {
            self.palette = false;
            cx.notify();
            return;
        }
        self.close(window, cx);
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.release_pointer();
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut slot) = global.overlay_window.lock() {
                if *slot == Some(window.window_handle()) {
                    *slot = None;
                }
            }
        }
        window.remove_window();
    }
    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let modifiers = ev.keystroke.modifiers;
        let ctrl = modifiers.control;
        if self.busy {
            if key == "escape" {
                self.status = "正在完成复制，请稍候".into();
                cx.notify();
            }
            return;
        }
        if let Some(edit) = &mut self.edit {
            if edit.buffer.marked.is_some() {
                return;
            }
            let mut handled = true;
            match key {
                "enter" if !modifiers.shift => {
                    self.commit_text(window, cx);
                }
                "enter" => {
                    self.replace_text(None, "\n", false, None, window, cx);
                }
                "escape" => {
                    self.edit = None;
                    window.notify_text_input_changed(&self.focus);
                }
                "backspace" => edit.buffer.delete(false),
                "delete" => edit.buffer.delete(true),
                "left" | "right" => {
                    if ctrl {
                        edit.buffer.move_word(key == "right", modifiers.shift);
                    } else {
                        edit.buffer.move_horizontal(key == "right", modifiers.shift);
                    }
                }
                "up" | "down" => {
                    let p = edit.layout.position(edit.buffer.caret);
                    let p = p + point(
                        px(0.),
                        px(if key == "up" {
                            -edit.layout.line_height
                        } else {
                            edit.layout.line_height
                        }),
                    );
                    edit.buffer.select(edit.layout.index(p), modifiers.shift);
                }
                "home" | "end" => {
                    let p = edit.layout.position(edit.buffer.caret);
                    let p = point(px(if key == "home" { -1. } else { f32::MAX }), p.y);
                    let at = if ctrl {
                        if key == "home" {
                            0
                        } else {
                            edit.buffer.text.len()
                        }
                    } else {
                        edit.layout.index(p)
                    };
                    edit.buffer.select(at, modifiers.shift);
                }
                "a" if ctrl => {
                    edit.buffer.anchor = 0;
                    edit.buffer.caret = edit.buffer.text.len();
                }
                "z" if ctrl => edit.buffer.undo(modifiers.shift),
                "y" if ctrl => edit.buffer.undo(true),
                "c" | "x" if ctrl => {
                    let range = edit.buffer.selection();
                    if !range.is_empty() {
                        match clipboard::write_text(edit.buffer.text[range].to_owned()) {
                            Ok(()) => {
                                if key == "x" {
                                    edit.buffer.replace(None, "", false, None);
                                }
                            }
                            Err(e) => self.status = format!("复制文字失败：{e}"),
                        }
                    }
                }
                "v" if ctrl => match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    Ok(text) => {
                        self.replace_text(None, &text, false, None, window, cx);
                    }
                    Err(e) => self.status = format!("读取剪贴板失败：{e}"),
                },
                _ => handled = false,
            }
            if handled {
                if let Some(edit) = &mut self.edit {
                    edit.refresh(self.session.scale, window);
                }
                window.notify_text_input_changed(&self.focus);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if key == "escape" {
            self.cancel_or_close(window, cx);
            return;
        }
        if self.pending_history.is_some() {
            return;
        }
        if self.session.active() {
            if key == "space" {
                self.space_pan = true;
            }
            return;
        }
        let result = match key {
            "enter" => {
                self.copy(window, cx);
                return;
            }
            "c" if ctrl => {
                self.copy(window, cx);
                return;
            }
            "z" if ctrl => {
                if modifiers.shift {
                    self.session
                        .engine
                        .redo_with_viewport_changes()
                        .map(|_| ())
                        .map_err(|e| format!("重做失败：{e:?}"))
                } else {
                    self.session
                        .engine
                        .undo_with_viewport_changes()
                        .map(|_| ())
                        .map_err(|e| format!("撤销失败：{e:?}"))
                }
            }
            "y" if ctrl => self
                .session
                .engine
                .redo_with_viewport_changes()
                .map(|_| ())
                .map_err(|e| format!("重做失败：{e:?}")),
            "delete" | "backspace" => self
                .session
                .engine
                .delete_selected_with_viewport_changes(self.session.viewport)
                .map(|_| ())
                .map_err(|e| format!("删除失败：{e:?}")),
            "left" | "right" | "up" | "down" => self.session.nudge_crop(key, modifiers.shift),
            "space" => {
                self.space_pan = true;
                Ok(())
            }
            "v" | "r" | "a" | "t" if !ctrl && !modifiers.alt => {
                let tool = match key {
                    "r" => Tool::Rect,
                    "a" => Tool::Arrow,
                    "t" => Tool::Text,
                    _ => Tool::Select,
                };
                self.change_tool(tool, window, cx);
                return;
            }
            _ => return,
        };
        self.feedback(result, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.session.active() || !self.commit_text(window, cx) {
            return;
        }
        if self.pending_history.is_some() {
            self.status = "图片已经复制；请仅重试历史或点击完成".into();
            cx.notify();
            return;
        }
        let Some(crop) = self.session.crop else {
            self.status = "请先框选截图区域".into();
            cx.notify();
            return;
        };
        let scene = match self
            .session
            .scene()
            .and_then(|s| export::annotations(&s, self.session.scale, None))
        {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        let decoration = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| {
                let e = &c.screenshot_config.experience;
                OutputDecoration {
                    radius: e.radius,
                    border: e.border,
                    shadow: e.shadow,
                }
            })
            .unwrap_or_default();
        let (width, height, scale) = (
            self.capture.image_width,
            self.capture.image_height,
            self.session.scale,
        );
        let alive = self.alive.clone();
        let capture_generation = self.capture.generation;
        let capture_session = cx
            .try_global::<DockMapperGlobal>()
            .map(|g| g.capture_session.clone());
        let bgra = self.bgra.clone();
        let ctx = self.ctx.clone();
        self.busy = true;
        self.status = "正在复制…".into();
        cx.notify();
        let job = self.ctx.tokio_rt.spawn_blocking(move || {
            let pixels = export::pixels(&bgra, width, height, crop, scale, &scene, decoration)?;
            let mut encoded = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(pixels.clone())
                .write_to(&mut encoded, ImageFormat::Png)
                .map_err(|e| format!("编码截图失败：{e}"))?;
            let png = encoded.into_inner();
            let current = || {
                alive.load(Ordering::Acquire)
                    && capture_session.as_ref().is_none_or(|s| {
                        s.capture_generation.load(Ordering::Acquire) == capture_generation
                    })
            };
            let history_error = export::deliver_if_current(
                current,
                || {
                    clipboard::write_rgba(pixels.width(), pixels.height(), pixels.as_raw())
                        .map_err(|e| format!("复制失败：{e}"))
                },
                || ctx.state.history.create(&png).map(|_| ()),
            )?;

            Ok::<_, String>((png, history_error))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok((png, None))) => {
                        let _ = png;
                        this.ctx.events.publish(DomainEvent::HistoryUpdated);
                        this.close(window, cx);
                    }
                    Ok(Ok((png, Some(error)))) => {
                        this.pending_history = Some(png);
                        this.status =
                            format!("图片已复制，但历史保存失败：{error}。可仅重试历史或完成退出");
                        cx.notify();
                    }
                    Ok(Err(error)) => {
                        this.status = format!("{error}；选区和标注已保留，可重试");
                        cx.notify();
                    }
                    Err(error) => {
                        this.status = format!("复制任务异常：{error}；编辑内容已保留");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    fn retry_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(png) = self.pending_history.as_ref() else {
            return;
        };
        match self.ctx.state.history.create(png) {
            Ok(_) => {
                self.ctx.events.publish(DomainEvent::HistoryUpdated);
                self.pending_history = None;
                self.close(window, cx);
            }
            Err(e) => {
                self.status = format!("历史重试失败：{e}；图片已复制，无需重新复制");
                cx.notify();
            }
        }
    }
}
impl Render for CommunityCaptureView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.toolbar(cx);
        div()
            .id("community-capture-root")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .cursor(self.cursor_style())
            .capture_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| {
                if ev.keystroke.key.as_str() == "space" {
                    this.space_pan = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(img(self.background.clone()).size_full()),
            )
            .child(canvas::EditorCanvas { view: cx.entity() })
            .when(self.session.crop.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(12.))
                        .left(px(12.))
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgba(0x202328ed))
                        .text_color(rgb(0xffffff))
                        .text_sm()
                        .child("拖动框选或单击选择窗口 · Esc 退出"),
                )
            })
            .when(!self.status.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .top(px(48.))
                        .max_w(px(640.))
                        .p_2()
                        .rounded_md()
                        .bg(rgba(0x202328ed))
                        .text_color(rgb(0xffffff))
                        .text_sm()
                        .child(self.status.clone()),
                )
            })
            .when_some(toolbar, |d, bar| d.child(bar))
    }
}

impl Drop for CommunityCaptureView {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}
