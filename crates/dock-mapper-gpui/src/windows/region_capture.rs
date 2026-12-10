//! Floating GPUI control bar for Scroll Stitch (long screenshot) and Region GIF Recording.
//!
//! Positioned outside the selected screen region so it never intrudes on captured pixels,
//! running all screen capture, vertical stitching (`stitch_vertical`), and parallel GIF89a
//! quantization (`encode_gif_frames`) off the UI thread.

use dock_mapper_core::{
    events::DomainEvent,
    screenshot::{capture, gif_recorder, stitch},
    AppContext as CoreContext,
};
use dock_mapper_native_win::native_pin;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonGroup, ButtonVariants},
    theme::ActiveTheme,
    Disableable, Sizable,
};
use gpui_kit::*;
use image::{ImageFormat, RgbaImage};
use std::io::Cursor;
use std::sync::{
    atomic::{AtomicBool, AtomicU16, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionCaptureMode {
    ScrollStitch,
    GifRecord,
}

#[derive(Clone, Copy, Debug)]
pub struct PhysicalRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

struct SharedCaptureData {
    stitched: Option<RgbaImage>,
    stitch_frames: usize,
    gif_frames: Vec<RgbaImage>,
    encoded_gif: Option<Vec<u8>>,
    status: String,
    encoding: bool,
}

pub struct RegionCaptureBarView {
    ctx: Arc<CoreContext>,
    mode: RegionCaptureMode,
    region: PhysicalRegion,
    running: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    fps: Arc<AtomicU16>,
    shared: Arc<Mutex<SharedCaptureData>>,
}

impl RegionCaptureBarView {
    pub fn new(
        ctx: Arc<CoreContext>,
        mode: RegionCaptureMode,
        region: PhysicalRegion,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_frame = capture::capture_region_rgba(
            region.x,
            region.y,
            region.width,
            region.height,
        )
        .ok();
        let initial_status = match mode {
            RegionCaptureMode::ScrollStitch => {
                if initial_frame.is_some() {
                    "请向下滚动目标窗口，自动拼接中…".into()
                } else {
                    "首帧捕获失败，请点击重试".into()
                }
            }
            RegionCaptureMode::GifRecord => "就绪：点击「开始录制」录制选定区域".into(),
        };
        let running = Arc::new(AtomicBool::new(mode == RegionCaptureMode::ScrollStitch));
        let stopped = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(SharedCaptureData {
            stitched: if mode == RegionCaptureMode::ScrollStitch {
                initial_frame
            } else {
                None
            },
            stitch_frames: if mode == RegionCaptureMode::ScrollStitch { 1 } else { 0 },
            gif_frames: Vec::new(),
            encoded_gif: None,
            status: initial_status,
            encoding: false,
        }));

        // Background capture loop
        let run_flag = running.clone();
        let stop_flag = stopped.clone();
        let sh = shared.clone();
        let fps_atomic = Arc::new(AtomicU16::new(10));
        let fps_bg = fps_atomic.clone();
        std::thread::Builder::new()
            .name("dockmapper-region-capture".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Acquire) {
                    if !run_flag.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(60));
                        continue;
                    }
                    match mode {
                        RegionCaptureMode::ScrollStitch => {
                            if let Ok(frame) = capture::capture_region_rgba(
                                region.x,
                                region.y,
                                region.width,
                                region.height,
                            ) {
                                if let Ok(mut g) = sh.lock() {
                                    if let Some(acc) = &g.stitched {
                                        if let Some(merged) = stitch::stitch_vertical(acc, &frame) {
                                            let h = merged.height();
                                            let w = merged.width();
                                            g.stitched = Some(merged);
                                            g.stitch_frames += 1;
                                            g.status = format!(
                                                "已拼接 {} 帧 · {}×{} px",
                                                g.stitch_frames, w, h
                                            );
                                        }
                                    } else {
                                        let h = frame.height();
                                        let w = frame.width();
                                        g.stitched = Some(frame);
                                        g.stitch_frames = 1;
                                        g.status = format!("首帧已捕获 · {w}×{h} px");
                                    }
                                }
                            }
                            std::thread::sleep(Duration::from_millis(320));
                        }
                        RegionCaptureMode::GifRecord => {
                            let fps_now = fps_bg.load(Ordering::Acquire).clamp(5, 15);
                            let cap_reached = sh
                                .lock()
                                .map(|g| g.gif_frames.len() >= 300)
                                .unwrap_or(true);
                            if cap_reached {
                                run_flag.store(false, Ordering::Release);
                                if let Ok(mut g) = sh.lock() {
                                    g.status = "已达最大帧数上限（300 帧），请保存 GIF".into();
                                }
                                continue;
                            }
                            if let Ok(mut frame) = capture::capture_region_rgba(
                                region.x,
                                region.y,
                                region.width,
                                region.height,
                            ) {
                                // Downscale wide frames to max 720px width to bound GIF memory
                                if frame.width() > 720 {
                                    let new_w = 720u32;
                                    let new_h = ((frame.height() as f64 * 720.0) / frame.width() as f64)
                                        .round()
                                        .max(1.0) as u32;
                                    frame = image::imageops::resize(
                                        &frame,
                                        new_w,
                                        new_h,
                                        image::imageops::FilterType::Triangle,
                                    );
                                }
                                if let Ok(mut g) = sh.lock() {
                                    g.gif_frames.push(frame);
                                    g.encoded_gif = None;
                                    let count = g.gif_frames.len();
                                    let secs = count as f32 / fps_now as f32;
                                    g.status = format!("录制中 · {count}/300 帧 ({secs:.1}s · {fps_now} FPS)");
                                }
                            }
                            std::thread::sleep(Duration::from_millis(1000 / u64::from(fps_now)));
                        }
                    }
                }
            })
            .ok();

        // Periodic UI refresh timer while bar is open
        let stop_ui = stopped.clone();
        let rt = ctx.tokio_rt.clone();
        cx.spawn(async move |this: WeakEntity<RegionCaptureBarView>, cx: &mut AsyncApp| {
            while !stop_ui.load(Ordering::Acquire) {
                let _ = rt
                    .spawn(async {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                    })
                    .await;
                let ok = this.update(cx, |_, cx| cx.notify()).is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        Self {
            ctx,
            mode,
            region,
            running,
            stopped,
            fps: fps_atomic,
            shared,
        }
    }

    fn close_bar(&self, window: &mut Window) {
        self.running.store(false, Ordering::Release);
        self.stopped.store(true, Ordering::Release);
        window.remove_window();
    }

    fn encode_png(rgba: &RgbaImage) -> Result<Vec<u8>, String> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba.clone())
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| format!("编码 PNG 失败：{e}"))?;
        Ok(out.into_inner())
    }

    fn finish_stitch_copy(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.running.store(false, Ordering::Release);
        let Some(rgba) = self.shared.lock().ok().and_then(|g| g.stitched.clone()) else {
            if let Ok(mut g) = self.shared.lock() {
                g.status = "尚无已拼接图像，请先采帧".into();
            }
            cx.notify();
            return;
        };
        let png_res = Self::encode_png(&rgba);
        let (w, h) = rgba.dimensions();
        let copy_res = arboard::Clipboard::new()
            .map_err(|e| format!("无法访问剪贴板：{e}"))
            .and_then(|mut cb| {
                cb.set_image(arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: std::borrow::Cow::Owned(rgba.into_raw()),
                })
                .map_err(|e| format!("写入剪贴板失败：{e}"))
            });
        if let Err(e) = copy_res {
            if let Ok(mut g) = self.shared.lock() {
                g.status = format!("{e}（长图已保留，可重试）");
            }
            cx.notify();
            return;
        }
        match png_res.and_then(|png| self.ctx.state.history.create(&png)) {
            Ok(_) => self.ctx.events.publish(DomainEvent::HistoryUpdated),
            Err(e) => tracing::warn!(%e, "长截图复制成功，但写入历史失败"),
        }
        self.close_bar(window);
    }

    fn finish_stitch_pin(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.running.store(false, Ordering::Release);
        let Some(rgba) = self.shared.lock().ok().and_then(|g| g.stitched.clone()) else {
            if let Ok(mut g) = self.shared.lock() {
                g.status = "尚无已拼接图像，请先采帧".into();
            }
            cx.notify();
            return;
        };
        let png = match Self::encode_png(&rgba) {
            Ok(p) => p,
            Err(e) => {
                if let Ok(mut g) = self.shared.lock() {
                    g.status = e;
                }
                cx.notify();
                return;
            }
        };
        if let Err(e) = native_pin::pin_png_bytes(&png, Some(self.region.x), Some(self.region.y)) {
            if let Ok(mut g) = self.shared.lock() {
                g.status = format!("创建贴图失败：{e}（长图已保留，可重试）");
            }
            cx.notify();
            return;
        }
        match self.ctx.state.history.create(&png) {
            Ok(_) => self.ctx.events.publish(DomainEvent::HistoryUpdated),
            Err(e) => tracing::warn!(%e, "长截图贴图成功，但写入历史失败"),
        }
        self.close_bar(window);
    }

    fn finish_stitch_save(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.running.store(false, Ordering::Release);
        let img = {
            let Ok(mut g) = self.shared.lock() else { return };
            if g.encoding {
                return;
            }
            let Some(rgba) = g.stitched.clone() else {
                g.status = "尚无已拼接图像，请先采帧".into();
                cx.notify();
                return;
            };
            g.encoding = true;
            g.status = "请选择长图保存路径…".into();
            rgba
        };
        cx.notify();

        let png = match Self::encode_png(&img) {
            Ok(p) => p,
            Err(e) => {
                if let Ok(mut g) = self.shared.lock() {
                    g.encoding = false;
                    g.status = e;
                }
                cx.notify();
                return;
            }
        };
        let save_dir = self
            .ctx
            .state
            .config
            .lock()
            .ok()
            .and_then(|c| c.screenshot_config.save_directory.clone());
        let ctx = self.ctx.clone();
        let shared = self.shared.clone();
        let stopped = self.stopped.clone();
        let win_handle = window.window_handle();
        let rt = ctx.tokio_rt.clone();
        cx.spawn(async move |this: WeakEntity<RegionCaptureBarView>, cx: &mut AsyncApp| {
            let res = rt
                .spawn_blocking(move || {
                    let mut dlg = rfd::FileDialog::new()
                        .set_file_name("dockmapper-long-screenshot.png")
                        .add_filter("PNG", &["png"]);
                    if let Some(d) = save_dir.filter(|s| !s.trim().is_empty()) {
                        dlg = dlg.set_directory(d);
                    }
                    let Some(path) = dlg.save_file() else {
                        return Ok(None);
                    };
                    std::fs::write(&path, &png)
                        .map_err(|e| format!("写入长图失败：{e}"))?;
                    Ok::<Option<Vec<u8>>, String>(Some(png))
                })
                .await;
            match res {
                Ok(Ok(Some(saved_png))) => {
                    match ctx.state.history.create(&saved_png) {
                        Ok(_) => ctx.events.publish(DomainEvent::HistoryUpdated),
                        Err(e) => tracing::warn!(%e, "长截图保存成功，但写入历史失败"),
                    }
                    stopped.store(true, Ordering::Release);
                    let _ = cx.update_window(win_handle, |_, w, _| w.remove_window());
                }
                Ok(Ok(None)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = "已取消保存，长图仍可继续拼接或重新保存".into();
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                Ok(Err(e)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("{e}（长图已保留，可重试保存）");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                Err(e) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("保存任务异常：{e}");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }

    fn manual_stitch_step(&self, cx: &mut Context<Self>) {
        if let Ok(frame) = capture::capture_region_rgba(
            self.region.x,
            self.region.y,
            self.region.width,
            self.region.height,
        ) {
            if let Ok(mut g) = self.shared.lock() {
                if let Some(acc) = &g.stitched {
                    if let Some(merged) = stitch::stitch_vertical(acc, &frame) {
                        let h = merged.height();
                        let w = merged.width();
                        g.stitched = Some(merged);
                        g.stitch_frames += 1;
                        g.status = format!("已手动拼接 {} 帧 · {}×{} px", g.stitch_frames, w, h);
                    } else {
                        g.status = "画面变化不足，请继续滚动后再试".into();
                    }
                } else {
                    g.stitched = Some(frame);
                    g.stitch_frames = 1;
                    g.status = "首帧已捕获".into();
                }
            }
        }
        cx.notify();
    }

    fn finish_gif_save(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.running.store(false, Ordering::Release);
        let (cached_bytes, frames_to_encode) = {
            let Ok(mut g) = self.shared.lock() else {
                return;
            };
            if g.encoding {
                return;
            }
            if let Some(bytes) = g.encoded_gif.clone() {
                g.encoding = true;
                g.status = "请选择 GIF 保存路径…".into();
                (Some(bytes), Vec::new())
            } else if g.gif_frames.is_empty() {
                g.status = "请先录制至少 1 帧".into();
                cx.notify();
                return;
            } else {
                g.encoding = true;
                g.status = format!("正在并行编码 GIF（{} 帧）…", g.gif_frames.len());
                // Clone instead of take so frames are preserved if encoding or saving fails
                (None, g.gif_frames.clone())
            }
        };
        cx.notify();

        let delay_cs = (100 / self.fps.load(Ordering::Acquire).clamp(5, 15)).max(2);
        let save_dir = self
            .ctx
            .state
            .config
            .lock()
            .ok()
            .and_then(|c| c.screenshot_config.save_directory.clone());
        let shared = self.shared.clone();
        let stopped = self.stopped.clone();
        let win_handle = window.window_handle();

        let rt = self.ctx.tokio_rt.clone();
        cx.spawn(async move |this: WeakEntity<RegionCaptureBarView>, cx: &mut AsyncApp| {
            let encoded_res = if let Some(bytes) = cached_bytes {
                Ok(Ok(bytes))
            } else {
                rt.spawn_blocking(move || gif_recorder::encode_gif_frames(&frames_to_encode, delay_cs))
                    .await
            };
            let bytes = match encoded_res {
                Ok(Ok(b)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoded_gif = Some(b.clone());
                        g.status = "GIF 编码完成，请选择保存路径…".into();
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                    b
                }
                Ok(Err(e)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("GIF 编码失败：{e}（已保留录制帧，可重试）");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                    return;
                }
                Err(e) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("GIF 编码任务异常：{e}（已保留录制帧，可重试）");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                    return;
                }
            };

            let write_res = rt
                .spawn_blocking(move || {
                    let mut dlg = rfd::FileDialog::new()
                        .set_file_name("dockmapper-recording.gif")
                        .add_filter("GIF 动画", &["gif"]);
                    if let Some(d) = save_dir.filter(|s| !s.trim().is_empty()) {
                        dlg = dlg.set_directory(d);
                    }
                    let Some(path) = dlg.save_file() else {
                        return Ok(false);
                    };
                    std::fs::write(&path, &bytes).map_err(|e| format!("写入 GIF 失败：{e}"))?;
                    Ok::<bool, String>(true)
                })
                .await;

            match write_res {
                Ok(Ok(true)) => {
                    stopped.store(true, Ordering::Release);
                    let _ = cx.update_window(win_handle, |_, w, _| w.remove_window());
                }
                Ok(Ok(false)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = "已取消保存，GIF 结果已保留，可再次保存".into();
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                Ok(Err(e)) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("{e}（已保留编码结果，可重试保存）");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                Err(e) => {
                    if let Ok(mut g) = shared.lock() {
                        g.encoding = false;
                        g.status = format!("保存任务异常：{e}");
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }
}

impl Drop for RegionCaptureBarView {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.stopped.store(true, Ordering::Release);
    }
}

impl Render for RegionCaptureBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_running = self.running.load(Ordering::Acquire);
        let (status, encoding) = self
            .shared
            .lock()
            .map(|g| (g.status.clone(), g.encoding))
            .unwrap_or_else(|_| (String::new(), false));

        let title = match self.mode {
            RegionCaptureMode::ScrollStitch => "滚动长截图",
            RegionCaptureMode::GifRecord => "区域 GIF 录屏",
        };

        let mut actions = div().flex().items_center().gap_2();
        match self.mode {
            RegionCaptureMode::ScrollStitch => {
                actions = actions
                    .child(
                        Button::new("rc-toggle")
                            .icon(if is_running { IconName::Pause } else { IconName::Play })
                            .label(if is_running { "暂停自动" } else { "继续自动" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.running.load(Ordering::Acquire);
                                this.running.store(next, Ordering::Release);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rc-step")
                            .icon(IconName::Plus)
                            .label("手动采帧")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.manual_stitch_step(cx);
                            })),
                    )
                    .child(
                        Button::new("rc-pin")
                            .icon(IconName::Pin)
                            .label("贴图")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_stitch_pin(window, cx);
                            })),
                    )
                    .child(
                        Button::new("rc-save")
                            .icon(IconName::Save)
                            .label("保存")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_stitch_save(window, cx);
                            })),
                    )
                    .child(
                        Button::new("rc-copy")
                            .primary()
                            .icon(IconName::Check)
                            .label("完成并复制")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_stitch_copy(window, cx);
                            })),
                    );
            }
            RegionCaptureMode::GifRecord => {
                let cur_fps = self.fps.load(Ordering::Acquire).clamp(5, 15);
                let is_recording = self.running.load(Ordering::Acquire);
                let mut fps_group = ButtonGroup::new("rc-fps-group").small();
                for opt in [5_u16, 10, 15] {
                    let mut b = Button::new(("rc-fps", opt as usize))
                        .label(format!("{opt} FPS"))
                        .disabled(is_recording);
                    if cur_fps == opt {
                        b = b.primary();
                    }
                    fps_group = fps_group.child(b.on_click(cx.listener(move |this, _, _, cx| {
                        if !this.running.load(Ordering::Acquire) {
                            this.fps.store(opt, Ordering::Release);
                            cx.notify();
                        }
                    })));
                }
                actions = actions
                    .child(fps_group)
                    .child(
                        Button::new("rc-rec")
                            .primary()
                            .icon(if is_running { IconName::Pause } else { IconName::Play })
                            .label(if is_running { "暂停录制" } else { "开始录制" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.running.load(Ordering::Acquire);
                                this.running.store(next, Ordering::Release);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rc-gif-save")
                            .icon(IconName::Save)
                            .label(if encoding { "编码中…" } else { "停止并保存 GIF" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_gif_save(window, cx);
                            })),
                    );
            }
        }
        actions = actions.child(
            Button::new("rc-cancel")
                .icon(IconName::X)
                .label("取消")
                .on_click(cx.listener(|this, _, window, _| {
                    this.close_bar(window);
                })),
        );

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
            .border_color(rgb(0x38bdf8))
            .rounded_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(if is_running { rgb(0xef4444) } else { rgb(0x38bdf8) }),
                            )
                            .child(div().text_sm().font_weight(FontWeight::BOLD).child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "区域 {}×{}",
                                        self.region.width, self.region.height
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x38bdf8))
                            .child(status),
                    ),
            )
            .child(actions)
    }
}
