//! Region capture controls. Pixel work belongs to the Core session/encoding workers.
pub use dock_mapper_core::screenshot::region_session::SessionMode as RegionCaptureMode;
use dock_mapper_core::{
    events::DomainEvent,
    screenshot::{
        capture, clipboard,
        region_session::{Phase, RegionSession},
    },
    AppContext as CoreContext,
};
use dock_mapper_native_win::{native_pin, pin_request::PinRequestControl};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonGroup, ButtonVariants},
    theme::ActiveTheme,
    Disableable, Sizable,
};
use gpui_kit::*;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
#[derive(Clone, Copy, Debug)]
pub struct PhysicalRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputAction {
    Save,
    Copy,
    Pin,
}
pub struct RegionCaptureBarView {
    ctx: Arc<CoreContext>,
    mode: RegionCaptureMode,
    region: PhysicalRegion,
    session: Option<Arc<RegionSession>>,
    blocked: Option<String>,
    notice: String,
    closed: Arc<AtomicBool>,
    output_busy: bool,
    pending_pin: Option<PinRequestControl>,
    pending_history: Option<Arc<Vec<u8>>>,
    generation: u64,
}
impl RegionCaptureBarView {
    pub fn new(
        ctx: Arc<CoreContext>,
        mode: RegionCaptureMode,
        region: PhysicalRegion,
        blocked: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let closed = Arc::new(AtomicBool::new(false));
        let stop = closed.clone();
        let rt = ctx.tokio_rt.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            while !stop.load(Ordering::Acquire) {
                let _ = rt
                    .spawn(async {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                    })
                    .await;
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut view = Self {
            ctx,
            mode,
            region,
            session: None,
            notice: blocked.clone().unwrap_or_default(),
            blocked,
            closed,
            output_busy: false,
            pending_pin: None,
            pending_history: None,
            generation: 0,
        };
        if view.blocked.is_none() {
            view.start_session();
        }
        view
    }
    fn start_session(&mut self) {
        let region = self.region;
        match RegionSession::spawn(self.mode, region.width, region.height, move || {
            capture::capture_region_rgba(region.x, region.y, region.width, region.height)
        }) {
            Ok(session) => {
                self.session = Some(session);
                self.notice.clear();
            }
            Err(error) => self.notice = format!("{error}；可重试启动或关闭后重新选区"),
        }
    }
    fn close_bar(&mut self, window: &mut Window) {
        self.closed.store(true, Ordering::Release);
        self.pending_pin = None;
        self.generation = self.generation.wrapping_add(1);
        if let Some(session) = &self.session {
            session.close();
        }
        window.remove_window();
    }
    fn finish(&mut self, action: OutputAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy || self.pending_history.is_some() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if let Some(bytes) = session.cached() {
            self.perform_output(bytes, action, window, cx);
            return;
        }
        let work = match session.prepare_export() {
            Ok(work) => work,
            Err(e) => {
                self.notice = e;
                cx.notify();
                return;
            }
        };
        self.output_busy = true;
        self.notice.clear();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let rt = self.ctx.tokio_rt.clone();
        let handle = window.window_handle();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = rt
                .spawn_blocking(move || {
                    let result = work.encode();
                    session.publish_export(&work, result)
                })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.closed.load(Ordering::Acquire) || this.generation != generation {
                        return;
                    }
                    this.output_busy = false;
                    match result {
                        Ok(Ok(bytes)) => this.perform_output(bytes, action, window, cx),
                        Ok(Err(e)) => {
                            this.notice = format!("{e}；已有内容保留，可重试");
                            cx.notify();
                        }
                        Err(_) => {
                            if let Some(s) = &this.session {
                                s.encoding_failed();
                            }
                            this.notice = "编码任务异常，已有内容保留；可重试编码".into();
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }
    fn perform_output(
        &mut self,
        bytes: Arc<Vec<u8>>,
        action: OutputAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if action == OutputAction::Pin {
            let (control, reply) = match native_pin::pin_png_bytes_confirmed(
                bytes.as_ref().clone(),
                self.region.x,
                self.region.y,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.notice = format!("创建贴图失败：{e}；长图保留，可重试");
                    cx.notify();
                    return;
                }
            };
            self.pending_pin = Some(control);
            self.output_busy = true;
            self.notice = "等待原生贴图首帧确认；可关闭取消".into();
            self.generation = self.generation.wrapping_add(1);
            let generation = self.generation;
            let handle = window.window_handle();
            let budget = self.session.as_ref().map(|s| s.hold_budget());
            cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                let _budget = budget;
                let result = reply
                    .await
                    .unwrap_or_else(|_| Err("贴图确认通道关闭".into()));
                let _ = cx.update_window(handle, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.closed.load(Ordering::Acquire)
                            || this.generation != generation
                            || this.pending_pin.is_none()
                        {
                            return;
                        }
                        this.output_busy = false;
                        match result {
                            Ok(created) => {
                                created.accept();
                                this.pending_pin = None;
                                this.after_primary(bytes, window, cx);
                            }
                            Err(e) => {
                                this.pending_pin = None;
                                this.notice = format!("贴图失败：{e}；长图保留，可重试");
                                cx.notify();
                            }
                        }
                    });
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.output_busy = true;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let handle = window.window_handle();
        let rt = self.ctx.tokio_rt.clone();
        let closed = self.closed.clone();
        let gif = self.mode == RegionCaptureMode::GifRecord;
        let save_dir = self
            .ctx
            .state
            .config
            .lock()
            .ok()
            .and_then(|c| c.screenshot_config.save_directory.clone());
        let payload = bytes.clone();
        let budget = self.session.as_ref().map(|s| s.hold_budget());
        self.notice = if action == OutputAction::Save {
            "请选择保存路径；取消会保留编码结果".into()
        } else {
            "正在复制已完成长图…".into()
        };
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = rt
                .spawn_blocking(move || {
                    let _budget = budget;
                    if closed.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    if action == OutputAction::Copy {
                        clipboard::write_png(&payload)?;
                        return Ok(true);
                    }
                    let mut dialog = if gif {
                        rfd::FileDialog::new()
                            .set_file_name("dockmapper-recording.gif")
                            .add_filter("GIF 动画", &["gif"])
                    } else {
                        rfd::FileDialog::new()
                            .set_file_name("dockmapper-long-screenshot.png")
                            .add_filter("PNG", &["png"])
                    };
                    if let Some(dir) = save_dir.filter(|s| !s.trim().is_empty()) {
                        dialog = dialog.set_directory(dir);
                    }
                    if closed.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    let Some(path) = dialog.save_file() else {
                        return Ok(false);
                    };
                    if closed.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    dock_mapper_core::config::write_atomic_file(&path, &payload)?;
                    Ok::<bool, String>(true)
                })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.closed.load(Ordering::Acquire) || this.generation != generation {
                        return;
                    }
                    this.output_busy = false;
                    match result {
                        Ok(Ok(true)) => {
                            if this.mode == RegionCaptureMode::GifRecord {
                                this.close_bar(window);
                            } else {
                                this.after_primary(bytes, window, cx);
                            }
                        }
                        Ok(Ok(false)) => {
                            this.notice =
                                "已取消保存；编码结果保留，可再次保存（GIF 已停止，不能继续收帧）"
                                    .into();
                            cx.notify();
                        }
                        Ok(Err(e)) => {
                            this.notice = format!("{e}；结果保留，可重试输出");
                            cx.notify();
                        }
                        Err(_) => {
                            this.notice = "输出任务异常；结果保留，可重试".into();
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }
    fn after_primary(&mut self, bytes: Arc<Vec<u8>>, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_history = Some(bytes);
        self.retry_history(window, cx);
    }
    fn retry_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bytes) = self.pending_history.clone() else {
            return;
        };
        if self.output_busy {
            return;
        }
        self.output_busy = true;
        self.notice = "主输出已完成，正在保存截图历史…".into();
        let handle = window.window_handle();
        let budget = self.session.as_ref().map(|s| s.hold_budget());
        let ctx = self.ctx.clone();
        let closed = self.closed.clone();
        let rt = ctx.tokio_rt.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = rt
                .spawn_blocking(move || {
                    let _budget = budget;
                    if closed.load(Ordering::Acquire) {
                        return Err("已关闭，不再写入历史".to_string());
                    }
                    ctx.state.history.create(&bytes).map(|_| {
                        ctx.events.publish(DomainEvent::HistoryUpdated);
                    })
                })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.closed.load(Ordering::Acquire) {
                        return;
                    }
                    this.output_busy = false;
                    match result {
                        Ok(Ok(())) => {
                            this.pending_history = None;
                            this.close_bar(window);
                            return;
                        }
                        Ok(Err(e)) => {
                            this.notice =
                                format!("主输出已成功，但历史失败：{e}；仅重试历史或完成退出")
                        }
                        Err(_) => {
                            this.notice =
                                "主输出已成功，但历史任务异常；仅重试历史或完成退出".into()
                        }
                    };
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}
impl Drop for RegionCaptureBarView {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.pending_pin = None;
        if let Some(session) = self.session.take() {
            session.close();
            self.ctx.tokio_rt.spawn_blocking(move||{session.wait_for_worker();tracing::info!(target:"dock_mapper::capture","Region capture worker joined after close");});
        }
    }
}
impl Render for RegionCaptureBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let state = self.session.as_ref().map(|s| s.status());
        let phase = state.as_ref().map(|s| s.phase).unwrap_or(Phase::Ready);
        let running = phase == Phase::Running;
        let unavailable =
            self.session.is_none() || self.output_busy || self.pending_history.is_some();
        let fps = state.as_ref().map(|s| s.fps).unwrap_or(10);
        let frozen = state.as_ref().is_some_and(|s| s.fps_frozen);
        let message = if !self.notice.is_empty() {
            self.notice.clone()
        } else {
            state
                .as_ref()
                .map(|s| s.message.clone())
                .unwrap_or_default()
        };
        let mut actions = div().flex().flex_wrap().items_center().gap_2();
        if self.session.is_none() {
            actions = actions.child(
                Button::new("rc-retry-start")
                    .label("重试启动")
                    .disabled(self.blocked.is_some())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_session();
                        cx.notify();
                    })),
            );
        }
        if self.session.is_some() {
            match self.mode {
                RegionCaptureMode::ScrollStitch => {
                    actions = actions
                        .child(
                            Button::new("rc-toggle")
                                .label(if running {
                                    "暂停自动"
                                } else {
                                    "继续自动 / 重试"
                                })
                                .disabled(unavailable)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(s) = &this.session {
                                        s.toggle();
                                        this.notice.clear();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rc-step")
                                .label("手动采帧")
                                .disabled(
                                    unavailable || !matches!(phase, Phase::Running | Phase::Paused),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(s) = &this.session {
                                        s.manual_step();
                                        this.notice.clear();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rc-pin")
                                .label("贴图")
                                .disabled(unavailable)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.finish(OutputAction::Pin, w, cx)
                                })),
                        )
                        .child(
                            Button::new("rc-save")
                                .label("保存")
                                .disabled(unavailable)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.finish(OutputAction::Save, w, cx)
                                })),
                        )
                        .child(
                            Button::new("rc-copy")
                                .primary()
                                .label("完成并复制")
                                .disabled(unavailable)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.finish(OutputAction::Copy, w, cx)
                                })),
                        );
                }
                RegionCaptureMode::GifRecord => {
                    let mut group = ButtonGroup::new("rc-fps").small();
                    for opt in [5_u16, 10, 15] {
                        let mut b = Button::new(("rc-fps", opt as usize))
                            .label(format!("{opt} FPS"))
                            .tooltip("第一次开始后锁定帧率；暂停不解锁")
                            .disabled(unavailable || frozen);
                        if fps == opt {
                            b = b.primary();
                        }
                        group = group.child(b.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = &this.session {
                                s.set_fps(opt);
                            }
                            cx.notify();
                        })));
                    }
                    actions = actions
                        .child(group)
                        .child(
                            Button::new("rc-rec")
                                .label(if running {
                                    "暂停录制"
                                } else {
                                    "开始 / 继续"
                                })
                                .disabled(
                                    unavailable
                                        || matches!(
                                            phase,
                                            Phase::Stopped | Phase::Encoding | Phase::ReadyToSave
                                        ),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(s) = &this.session {
                                        s.toggle();
                                        this.notice.clear();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rc-gif-save")
                                .label("停止并保存 GIF / 重试")
                                .disabled(unavailable)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.finish(OutputAction::Save, w, cx)
                                })),
                        );
                }
            }
        }
        if phase == Phase::Encoding {
            actions = actions.child(Button::new("rc-cancel-encode").label("取消编码").on_click(
                cx.listener(|this, _, _, cx| {
                    if let Some(s) = &this.session {
                        s.cancel_encoding();
                        this.notice.clear();
                    }
                    cx.notify();
                }),
            ));
        }
        if self.pending_history.is_some() {
            actions = actions.child(
                Button::new("rc-history-retry")
                    .label("仅重试历史")
                    .disabled(self.output_busy)
                    .on_click(cx.listener(|this, _, w, cx| this.retry_history(w, cx))),
            );
        }
        actions = actions.child(
            Button::new("rc-close")
                .icon(IconName::X)
                .label("完成 / 关闭")
                .on_click(cx.listener(|this, _, w, _| this.close_bar(w))),
        );
        let title = if self.mode == RegionCaptureMode::ScrollStitch {
            "滚动长截图 · 仅向下"
        } else {
            "区域 GIF · 不含光标 / 音频 · 最多 300 帧 / 96 MiB"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .px_4()
            .py_2()
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.border)
            .rounded_lg()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(title))
            .child(div().text_xs().child(format!(
                    "源区域 {}×{} · 输出 {}×{} · {} 帧 · {:.1} MiB · {}",
                    self.region.width,
                    self.region.height,
                    state.as_ref().map(|s| s.dimensions.0).unwrap_or(0),
                    state.as_ref().map(|s| s.dimensions.1).unwrap_or(0),
                    state.as_ref().map(|s| s.frames).unwrap_or(0),
                    state
                        .as_ref()
                        .map(|s| s.retained_bytes as f64 / (1024. * 1024.))
                        .unwrap_or(0.),
                    phase.label()
                )))
            .child(div().text_xs().child(message))
            .child(actions)
    }
}
