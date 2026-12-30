//! 全新纯 Rust 长截图实时侧边预览与控制浮窗（模块 L：L01–L04）。
//!
//! 职责：
//! - 持有 4 条 2px 外扩 `WDA_EXCLUDEFROMCAPTURE` Win32 镂空边框窗（鼠标穿透，用户自由滚动目标窗口）；
//! - 后台线程以局部 DXGI 显存裁剪持续喂入 `IncrementalStitcher`，零阻塞 GPUI 主线程；
//! - 实时展示带绿框/橙框当前视口指示的侧边总图缩略图（严格 `cx.drop_image` 释放旧纹理）；
//! - 支持手动滚动、纵向/横向切换、`WDA_EXCLUDEFROMCAPTURE` 实时开关、
//!   `L` 清空重截，以及常规后置操作（`E` 编辑 / `Ctrl+T` 自适应贴图 / `Ctrl+C` 复制 / `Ctrl+S` 保存）
//!   与 >29,000px 超长流式分块保存（PNG / JPG）。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, LongCaptureLaunchRequest, UserNoticeLevel, make_valid_pin_id,
};
use canvas_bridge::pixel::bgra_to_render_image;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyledExt as _, h_flex,
};
use gpui_kit::gpui::{
    Bounds, Context, Corners, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement, Render, RenderImage, Styled, Task, Window, WindowControlArea, canvas, div, prelude::FluentBuilder as _, px,
    size,
};
use platform_win32::capture::long_stitch::{
    IncrementalStitcher, LocalCropSampler, LongCropRect, LongPreviewSnapshot, MatchStatus,
    SUPER_LONG_THRESHOLD_PX, StitchDirection,
};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use platform_win32::window_style::{WorkArea, clamp_popup_rect, monitor_work_area_at};
use recorder::border_window::BorderOverlay;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

pub const LONG_CAPTURE_PANEL_WIDTH: f32 = 264.0;
pub const LONG_CAPTURE_PANEL_HEIGHT: f32 = 352.0;

static LONG_PIN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
enum LongCaptureOutput {
    Copy,
    Pin,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LongCaptureKeyAction {
    None,
    Reset,
    EditInStudio,
    PinResult,
    CopyResult,
    SavePng,
    QuickSavePng,
    Cancel,
}

/// 长截图窗口按键路由（超长模式 >29,000px 自动拦截编辑/贴图/复制，引导使用流式保存，L04）。
pub(crate) fn decide_long_capture_key_action(
    key: &str,
    ctrl: bool,
    shift: bool,
    is_super_long: bool,
) -> LongCaptureKeyAction {
    if key == "escape" {
        return LongCaptureKeyAction::Cancel;
    }
    if ctrl {
        return match key {
            "s" | "S" if shift => LongCaptureKeyAction::QuickSavePng,
            "s" | "S" => LongCaptureKeyAction::SavePng,
            "c" | "C" if !is_super_long => LongCaptureKeyAction::CopyResult,
            "t" | "T" if !is_super_long => LongCaptureKeyAction::PinResult,
            _ => LongCaptureKeyAction::None,
        };
    }
    if shift {
        return LongCaptureKeyAction::None;
    }
    match key {
        "l" | "L" => LongCaptureKeyAction::Reset,
        "e" | "E" if !is_super_long => LongCaptureKeyAction::EditInStudio,
        _ => LongCaptureKeyAction::None,
    }
}

/// 计算长截图侧边预览浮窗的物理屏幕位置：优先贴近选区右侧，其次左侧，保证绝不遮挡选区内部。
pub fn compute_long_capture_window_rect(
    req: &LongCaptureLaunchRequest,
    logical_w: f32,
    logical_h: f32,
    area: WorkArea,
) -> (i32, i32, i32, i32) {
    let scale = area.scale_factor.max(0.5);
    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;
    let margin = (10.0 * scale).round() as i32;
    let gap = (14.0 * scale).round() as i32;

    let crop_left = req.monitor.x.saturating_add(req.crop.x as i32);
    let crop_top = req.monitor.y.saturating_add(req.crop.y as i32);
    let crop_right = crop_left.saturating_add(req.crop.width as i32);

    let desired_y = crop_top.clamp(
        area.top + margin,
        (area.bottom - margin - phys_h).max(area.top + margin),
    );
    let desired_x = if crop_right + gap + phys_w <= area.right - margin {
        crop_right + gap
    } else if crop_left - gap - phys_w >= area.left + margin {
        crop_left - gap - phys_w
    } else {
        (area.right - margin - phys_w).max(area.left + margin)
    };
    clamp_popup_rect(desired_x, desired_y, phys_w, phys_h, area)
}

enum WorkerCmd {
    SetDirection(StitchDirection),
    Reset,
    Materialize(mpsc::Sender<Result<image::RgbaImage, String>>),
    SaveStreaming {
        path: PathBuf,
        as_jpeg: bool,
        reply: mpsc::Sender<Result<(u32, u32), String>>,
    },
    Stop,
}

struct SharedWorkerState {
    latest_preview: Mutex<Option<LongPreviewSnapshot>>,
    preview_rev: AtomicU64,
    notice: Mutex<Option<String>>,
    stop: AtomicBool,
}

/// 极速增量长截图侧边预览与控制浮窗。
pub struct LongCaptureView {
    req: LongCaptureLaunchRequest,
    services: AppServices,
    _hwnd: Option<isize>,
    _border: Option<BorderOverlay>,
    cmd_tx: mpsc::Sender<WorkerCmd>,
    shared: Arc<SharedWorkerState>,
    worker_join: Option<std::thread::JoinHandle<()>>,

    direction: StitchDirection,
    pending_restart: Option<StitchDirection>,
    busy: bool,
    status_text: String,
    status_is_error: bool,

    rendered_rev: u64,
    preview_image: Option<Arc<RenderImage>>,
    preview_meta: Option<(u32, u32, u32, u32, bool, MatchStatus, u32)>,
    focus_handle: FocusHandle,
    _poller: Option<Task<()>>,
}

impl LongCaptureView {
    pub fn create_preview_border(req: &LongCaptureLaunchRequest) -> Option<BorderOverlay> {
        let sx = req.monitor.x.saturating_add(req.crop.x as i32);
        let sy = req.monitor.y.saturating_add(req.crop.y as i32);
        match BorderOverlay::create(sx, sy, req.crop.width, req.crop.height) {
            Ok(b) => Some(b),
            Err(e) => {
                tracing::warn!("创建长截图外框失败：{e}");
                None
            }
        }
    }

    pub fn new(
        req: LongCaptureLaunchRequest,
        hwnd: Option<isize>,
        border: Option<BorderOverlay>,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(h) = hwnd {
            platform_win32::window_style::round_capture_tool(h);
        }
        let lc_defaults = services.settings.load_settings().capture_behavior.long_capture;
        let init_dir = if lc_defaults.horizontal {
            StitchDirection::Horizontal
        } else {
            StitchDirection::Vertical
        };

        let shared = Arc::new(SharedWorkerState {
            latest_preview: Mutex::new(None),
            preview_rev: AtomicU64::new(0),
            notice: Mutex::new(None),
            stop: AtomicBool::new(false),
        });
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let worker_shared = shared.clone();
        let worker_req = req.clone();
        let worker_join = std::thread::Builder::new()
            .name("long-stitch-worker".into())
            .spawn(move || {
                run_stitch_worker(
                    worker_req,
                    init_dir,
                    cmd_rx,
                    worker_shared,
                )
            })
            .ok();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        // 退出销毁时释放 GPU Sprite Atlas 纹理与 4 条红框窗口，防止残留与显存泄漏
        cx.on_release(|view: &mut LongCaptureView, cx| {
            view.cleanup_resources();
            if let Some(old) = view.preview_image.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();

        let mut view = Self {
            req,
            services,
            _hwnd: hwnd,
            _border: border,
            cmd_tx,
            shared,
            worker_join,
            direction: init_dir,
            pending_restart: None,
            busy: false,
            status_text: "在选区内缓慢滚动，内容加载后再继续".into(),
            status_is_error: false,
            rendered_rev: 0,
            preview_image: None,
            preview_meta: None,
            focus_handle,
            _poller: None,
        };
        view.start_poller(window, cx);
        view
    }

    fn start_poller(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shared = self.shared.clone();
        let task = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(70))
                .await;
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            let rev = shared.preview_rev.load(Ordering::Acquire);
            let pending_notice = shared.notice.lock().ok().and_then(|mut g| g.take());
            let still_alive = this
                .update_in(cx, |view, window, cx| {
                    let mut dirty = false;
                    if view.busy { return; }
                    if let Some(msg) = pending_notice {
                        view.status_is_error = false;
                        view.status_text = msg;
                        dirty = true;
                    }
                    if rev != view.rendered_rev {
                        let snap = view
                            .shared
                            .latest_preview
                            .lock()
                            .ok()
                            .and_then(|g| g.clone());
                        if let Some(snap) = snap {
                            if let Ok(img) = bgra_to_render_image(snap.width, snap.height, snap.bgra)
                            {
                                if let Some(old) = view.preview_image.replace(img) {
                                    cx.drop_image(old, Some(window));
                                }
                            }
                            if snap.status == MatchStatus::Mismatch {
                                view.status_is_error = true;
                                view.status_text = "拼接中断 · 请回滚至绿框处".into();
                            } else if snap.is_super_long {
                                view.status_is_error = false;
                                view.status_text = format!(
                                    "超 {}px，已切流式保存",
                                    SUPER_LONG_THRESHOLD_PX
                                );
                            } else if snap.status == MatchStatus::Refreshed {
                                view.status_is_error = false;
                                view.status_text = "内容已更新，可继续滚动".into();
                            } else if matches!(snap.status, MatchStatus::Advanced(_)) {
                                view.status_is_error = false;
                                view.status_text = "继续滚动拼接  ·  Ctrl+C 复制".into();
                            } else if matches!(snap.status, MatchStatus::RolledBack { .. }) {
                                view.status_is_error = false;
                                view.status_text = "已回滚，已拼内容保留".into();
                            }
                            view.preview_meta = Some((
                                snap.width,
                                snap.height,
                                snap.total_width,
                                snap.total_height,
                                snap.is_super_long,
                                snap.status,
                                snap.frame_count,
                            ));
                            view.rendered_rev = rev;
                            dirty = true;
                        }
                    }
                    if dirty {
                        cx.notify();
                    }
                })
                .is_ok();
            if !still_alive {
                break;
            }
        });
        self._poller = Some(task);
    }

    fn is_super_long(&self) -> bool {
        self.preview_meta.is_some_and(|m| m.4)
    }

    fn request_restart(&mut self, dir: StitchDirection, cx: &mut Context<Self>) {
        if self.busy { return; }
        if self.preview_meta.is_some_and(|m| m.6 > 1) {
            self.pending_restart = Some(dir);
            cx.notify();
        } else if dir == self.direction {
            self.reset_capture(cx);
        } else {
            self.toggle_direction(dir, cx);
        }
    }

    fn toggle_direction(&mut self, dir: StitchDirection, cx: &mut Context<Self>) {
        if self.direction == dir || self.busy {
            return;
        }
        self.direction = dir;
        let _ = self.cmd_tx.send(WorkerCmd::SetDirection(dir));
        self.status_is_error = false;
        self.status_text = format!("已切换为{}，已重新开始采样", dir.label());
        cx.notify();
    }

    fn reset_capture(&mut self, cx: &mut Context<Self>) {
        let _ = self.cmd_tx.send(WorkerCmd::Reset);
        self.status_is_error = false;
        self.status_text = "已清空重截（L）".into();
        cx.notify();
    }

    /// 在创建红框的同一主线程上立即释放 4 条 Win32 红框窗口并停止后台采样线程，彻底杜绝红框残留。
    pub fn cleanup_resources(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self._poller = None;
        self._border = None;
        let _ = self.cmd_tx.send(WorkerCmd::Stop);
    }

    fn stop_worker_and_close(&mut self, window: &mut Window) {
        self.cleanup_resources();
        window.remove_window();
    }

    fn finish_streaming_save(&mut self, as_jpeg: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_is_error = false;
        self.status_text = if as_jpeg {
            "正在流式保存 JPG…".into()
        } else {
            "正在流式保存 PNG…".into()
        };
        cx.notify();

        let ext = if as_jpeg { "jpg" } else { "png" };
        let save_dir = self.services.current_save_dir();
        let pattern = self.services.current_file_naming_pattern();
        let cmd_tx = self.cmd_tx.clone();
        let services = self.services.clone();
        let services_bg = services.clone();
        let thumb_snap = self
            .shared
            .latest_preview
            .lock()
            .ok()
            .and_then(|g| g.clone());

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let path =
                        storage::config::ensure_unique_output_path(&save_dir, pattern, ext)?;
                    let (reply_tx, reply_rx) = mpsc::channel();
                    cmd_tx
                        .send(WorkerCmd::SaveStreaming {
                            path: path.clone(),
                            as_jpeg,
                            reply: reply_tx,
                        })
                        .map_err(|_| "长截图后台线程已停止".to_string())?;
                    let (w, h) = reply_rx
                        .recv()
                        .map_err(|_| "等待流式保存结果失败".to_string())??;
                    let thumb_arg = thumb_snap
                        .as_ref()
                        .map(|s| (s.width, s.height, s.bgra.as_slice()));
                    if let Err(err) = services_bg.storage.history.create_external_file(
                        &path, w, h, thumb_arg, "长截图",
                    ) {
                        tracing::warn!("长截图写入历史记录失败：{err}");
                    } else {
                        services_bg.live.bump_history();
                    }
                    Ok::<(PathBuf, u32, u32), String>((path, w, h))
                })
                .await;

            let _ = this.update_in(cx, |view, window, cx| {
                view.busy = false;
                match res {
                    Ok((path, w, h)) => {
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!(
                                "长截图流式保存成功：{}（{w}×{h}）",
                                path.display()
                            ),
                        );
                        services.router.show_save_toast("长截图已保存".into(), path);
                        view.stop_worker_and_close(window);
                    }
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_text = format!("保存失败：{err}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn finish_normal_action(&mut self, action: LongCaptureOutput, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.is_super_long() {
            return;
        }
        self.busy = true;
        self.status_is_error = false;
        self.status_text = match action {
            LongCaptureOutput::Copy => "正在复制到剪贴板…".into(),
            LongCaptureOutput::Pin => "正在创建自适应长贴图…".into(),
            LongCaptureOutput::Edit => "正在转入 Studio 编辑…".into(),
        };
        cx.notify();

        let cmd_tx = self.cmd_tx.clone();
        let services = self.services.clone();
        let services_bg = services.clone();
        let monitor = self.req.monitor;
        let crop = self.req.crop;

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let services = services_bg;
                    let (reply_tx, reply_rx) = mpsc::channel();
                    cmd_tx
                        .send(WorkerCmd::Materialize(reply_tx))
                        .map_err(|_| "长截图后台线程已停止".to_string())?;
                    let img = reply_rx
                        .recv()
                        .map_err(|_| "获取长截图图像失败".to_string())??;
                    let (w, h) = img.dimensions();
                    match action {
                        LongCaptureOutput::Copy => {
                            platform_win32::capture::clipboard::write_rgba(
                                w,
                                h,
                                img.as_raw(),
                            )?;
                            Ok::<String, String>(format!("已复制长截图到剪贴板（{w}×{h}）"))
                        }
                        LongCaptureOutput::Pin => {
                            let mut png = std::io::Cursor::new(Vec::new());
                            img.write_to(&mut png, image::ImageFormat::Png)
                                .map_err(|e| format!("编码长贴图 PNG 失败：{e}"))?;
                            let center_x = monitor.x + (crop.x + crop.width / 2) as i32;
                            let center_y = monitor.y + (crop.y + crop.height / 2) as i32;
                            let area = monitor_work_area_at(center_x, center_y);
                            let max_w = ((area.width() as f64) * 0.82).max(160.0);
                            let max_h = ((area.height() as f64) * 0.82).max(160.0);
                            let fit = (max_w / w as f64).min(max_h / h as f64).min(1.0);
                            let pw = ((w as f64 * fit).round() as u32).max(48);
                            let ph = ((h as f64 * fit).round() as u32).max(48);
                            let px_x = (area.left + (area.width() - pw as i32) / 2)
                                .clamp(area.left, (area.right - pw as i32).max(area.left));
                            let px_y = (area.top + (area.height() - ph as i32) / 2)
                                .clamp(area.top, (area.bottom - ph as i32).max(area.top));
                            let seq = LONG_PIN_SEQ.fetch_add(1, Ordering::Relaxed);
                            let pin_id = make_valid_pin_id("long", seq);
                            services.pins.create(
                                pin_id,
                                Arc::from(png.into_inner()),
                                PinWindowGeometry {
                                    x: px_x,
                                    y: px_y,
                                    width: pw,
                                    height: ph,
                                    scale: fit,
                                    sequence: seq,
                                },
                                PinOptions::default(),
                            )?;
                            Ok(format!("已贴出长截图（原尺寸 {w}×{h}，已自动适配 {pw}×{ph}）"))
                        }
                        LongCaptureOutput::Edit => {
                            let save_dir = services.current_save_dir();
                            let pattern = services.current_file_naming_pattern();
                            let path = storage::config::ensure_unique_output_path(
                                &save_dir, pattern, "png",
                            )?;
                            if let Some(parent) = path.parent() {
                                std::fs::create_dir_all(parent)
                                    .map_err(|e| format!("创建保存目录失败：{e}"))?;
                            }
                            img.save(&path)
                                .map_err(|e| format!("保存编辑用长截图失败：{e}"))?;
                            services
                                .router
                                .open_image_in_studio(format!("长截图 {w}×{h}"), path);
                            Ok(format!("已转入 Studio 编辑（{w}×{h}）"))
                        }
                    }
                })
                .await;

            let _ = this.update_in(cx, |view, window, cx| {
                view.busy = false;
                match res {
                    Ok(msg) => {
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            &msg,
                        );
                        services.router.notify_user(UserNoticeLevel::Info, msg);
                        view.stop_worker_and_close(window);
                    }
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_text = err;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || event.is_held { return; }
        let key = event.keystroke.key.as_str();
        if self.pending_restart.is_some() {
            if key == "escape" {
                cx.stop_propagation();
                self.pending_restart = None;
                cx.notify();
            }
            return;
        }
        let ctrl = event.keystroke.modifiers.control;
        let shift = event.keystroke.modifiers.shift;
        match decide_long_capture_key_action(key, ctrl, shift, self.is_super_long()) {
            LongCaptureKeyAction::None => {}
            LongCaptureKeyAction::Reset => {
                cx.stop_propagation();
                self.request_restart(self.direction, cx);
            }
            LongCaptureKeyAction::EditInStudio => {
                cx.stop_propagation();
                self.finish_normal_action(LongCaptureOutput::Edit, window, cx);
            }
            LongCaptureKeyAction::PinResult => {
                cx.stop_propagation();
                self.finish_normal_action(LongCaptureOutput::Pin, window, cx);
            }
            LongCaptureKeyAction::CopyResult => {
                cx.stop_propagation();
                self.finish_normal_action(LongCaptureOutput::Copy, window, cx);
            }
            LongCaptureKeyAction::SavePng | LongCaptureKeyAction::QuickSavePng => {
                cx.stop_propagation();
                self.finish_streaming_save(false, window, cx);
            }
            LongCaptureKeyAction::Cancel => {
                cx.stop_propagation();
                self.stop_worker_and_close(window);
            }
        }
    }
}

impl Drop for LongCaptureView {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::Stop);
        if let Some(join) = self.worker_join.take() {
            let _ = join.join();
        }
    }
}

fn run_stitch_worker(
    req: LongCaptureLaunchRequest,
    init_dir: StitchDirection,
    cmd_rx: mpsc::Receiver<WorkerCmd>,
    shared: Arc<SharedWorkerState>,
) {
    let crop = LongCropRect {
        x: req.crop.x,
        y: req.crop.y,
        width: req.crop.width,
        height: req.crop.height,
    };
    let mut sampler = LocalCropSampler::new(req.monitor, crop);
    let mut stitcher = IncrementalStitcher::new(init_dir);
    let mut has_first = false;
    let mut was_mismatch = false;
    let mut last_preview_at = Instant::now() - Duration::from_secs(1);
    let mut preview_dirty = false;

    let publish_preview = |stitcher: &IncrementalStitcher, shared: &SharedWorkerState| {
        let (max_w, max_h) = match stitcher.direction() {
            StitchDirection::Vertical => (264, 340),
            StitchDirection::Horizontal => (264, 220),
        };
        if let Some(snap) = stitcher.render_preview_bgra(max_w, max_h) {
            if let Ok(mut guard) = shared.latest_preview.lock() {
                *guard = Some(snap);
            }
            shared.preview_rev.fetch_add(1, Ordering::Release);
        }
    };

    while !shared.stop.load(Ordering::Acquire) {
        // 1. 排空控制指令
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                WorkerCmd::SetDirection(dir) => {
                    stitcher.set_direction(dir);
                    has_first = false;
                    was_mismatch = false;
                }
                WorkerCmd::Reset => {
                    stitcher.reset();
                    has_first = false;
                    was_mismatch = false;
                }
                WorkerCmd::Materialize(reply) => {
                    let _ = reply.send(stitcher.materialize_rgba());
                }
                WorkerCmd::SaveStreaming {
                    path,
                    as_jpeg,
                    reply,
                } => {
                    let _ = reply.send(stitcher.save_streaming(&path, as_jpeg));
                }
                WorkerCmd::Stop => {
                    shared.stop.store(true, Ordering::Release);
                    return;
                }
            }
        }

        // 2. 局部 DXGI 事件驱动全速采样（有新帧立刻衔接不休眠，跟住 60–120Hz 高刷屏快速滚轮）
        let mut got_motion = false;
        match sampler.sample_rgba(16, !has_first) {
            Ok(Some(frame)) => {
                let prog = stitcher.feed_frame(&frame);
                has_first = true;
                match prog.status {
                    MatchStatus::Unchanged => {
                        // 从失配状态回滚对齐回绿框后，立刻刷新预览并恢复正常绿框状态
                        if was_mismatch {
                            was_mismatch = false;
                            preview_dirty = false;
                            last_preview_at = Instant::now();
                            publish_preview(&stitcher, &shared);
                            if let Ok(mut g) = shared.notice.lock() {
                                *g = Some("已对齐，可继续滚动".into());
                            }
                        } else if preview_dirty {
                            preview_dirty = false;
                            last_preview_at = Instant::now();
                            publish_preview(&stitcher, &shared);
                        }
                    }
                    MatchStatus::Mismatch => {
                        let first_mismatch = !was_mismatch;
                        was_mismatch = true;
                        if first_mismatch || last_preview_at.elapsed() >= Duration::from_millis(60)
                        {
                            preview_dirty = false;
                            last_preview_at = Instant::now();
                            publish_preview(&stitcher, &shared);
                        } else {
                            preview_dirty = true;
                        }
                    }
                    _ => {
                        got_motion = true;
                        let recovered = was_mismatch;
                        was_mismatch = false;
                        // 预览缩略图 50ms 节流，把 100% 算力留给 60–120Hz 全速拼接
                        if recovered || last_preview_at.elapsed() >= Duration::from_millis(50) {
                            preview_dirty = false;
                            last_preview_at = Instant::now();
                            publish_preview(&stitcher, &shared);
                        } else {
                            preview_dirty = true;
                        }
                    }
                }
            }
            Ok(None) => {
                if preview_dirty {
                    preview_dirty = false;
                    last_preview_at = Instant::now();
                    publish_preview(&stitcher, &shared);
                }
            }
            Err(err) => {
                tracing::debug!("长截图采样跳过：{err}");
            }
        }

        // 仅在静止/无运动时微睡 6ms 省电；滚动中直接全速衔接下一 DXGI 帧
        if !got_motion {
            std::thread::sleep(Duration::from_millis(6));
        }
    }

    // 退出长截图时释放局部 DXGI 显存资源，遵守常驻内存预算
    drop(sampler);
    if let Ok(mut mgr) = platform_win32::capture::dxgi_capture::shared_capture_manager().lock() {
        mgr.clear();
    }
}

impl Render for LongCaptureView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel_bg = theme.popover;
        let hud_border = theme.border;
        let hud_muted = theme.muted_foreground;

        let super_long = self.is_super_long();
        let (total_w, total_h, frame_count, mismatch) = self
            .preview_meta
            .map(|m| (m.2, m.3, m.6, m.5 == MatchStatus::Mismatch))
            .unwrap_or((self.req.crop.width, self.req.crop.height, 0, false));

        let preview_img = self.preview_image.clone();
        let preview_dims = self.preview_meta.map(|m| (m.0 as f32, m.1 as f32));

        let preview_canvas = canvas(
            move |_bounds, _window, _cx| (),
            move |bounds, _, window, _cx| {
                if let (Some(img), Some((iw, ih))) = (&preview_img, preview_dims) {
                    let avail_w = f32::from(bounds.size.width).max(1.0);
                    let avail_h = f32::from(bounds.size.height).max(1.0);
                    let scale = (avail_w / iw.max(1.0)).min(avail_h / ih.max(1.0)).min(1.0);
                    let dw = (iw * scale).max(16.0);
                    let dh = (ih * scale).max(16.0);
                    let dx = f32::from(bounds.origin.x) + (avail_w - dw) * 0.5;
                    let dy = f32::from(bounds.origin.y) + (avail_h - dh) * 0.5;
                    let draw_bounds = Bounds::new(
                        gpui_kit::gpui::point(px(dx), px(dy)),
                        size(px(dw), px(dh)),
                    );
                    if let Err(err) = window.paint_image(
                        bounds,
                        draw_bounds,
                        Corners::default(),
                        Arc::clone(img),
                        0,
                        false,
                    ) {
                        tracing::debug!("绘制长截图预览失败：{err}");
                    }
                }
            },
        )
        .size_full();

        let is_vertical = self.direction == StitchDirection::Vertical;

        let controls_locked = self.busy || self.pending_restart.is_some();
        let unavailable = controls_locked || self.preview_meta.is_none();
        let mut root = hud_theme::tool_panel(cx)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .p(px(8.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        h_flex()
                            .window_control_area(WindowControlArea::Drag)
                            .items_center()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_semibold()
                                    .truncate()
                                    .child("长截图"),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(3.0))
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(2.0))
                                    .p(px(1.5))
                                    .rounded(crate::themes::tokens::small_radius(cx))
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(hud_border)
                                    .child(
                                        Button::new("stitch-axis-v").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .compact()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .p_0()
                                            .rounded(theme.radius * 0.5)
                                            .map(|b| if is_vertical { b.primary() } else { b.ghost() })
                                            .icon(Icon::new(icon(ActionIcon::TextAutoHeight)).size(px(12.0)))
                                            .tooltip("纵向拼接（上下滚动）")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.direction != StitchDirection::Vertical {
                                                    this.request_restart(StitchDirection::Vertical, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("stitch-axis-h").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .compact()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .p_0()
                                            .rounded(theme.radius * 0.5)
                                            .map(|b| if !is_vertical { b.primary() } else { b.ghost() })
                                            .icon(Icon::new(icon(ActionIcon::TextAutoWidth)).size(px(12.0)))
                                            .tooltip("横向拼接（左右滚动）")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.direction != StitchDirection::Horizontal {
                                                    this.request_restart(StitchDirection::Horizontal, cx);
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                Button::new("long-reset").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .p_0()
                                    .rounded(crate::themes::tokens::small_radius(cx))
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::Retry)).size(px(12.0)))
                                    .disabled(unavailable)
                                    .tooltip("清空并重新拼接 (L)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.request_restart(this.direction, cx)
                                    })),
                            )
                            .child(
                                Button::new("long-close").cursor_pointer()
                                    .disabled(self.busy)
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .p_0()
                                    .rounded(crate::themes::tokens::small_radius(cx))
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::Close)).size(px(12.0)))
                                    .tooltip("取消长截图 (Esc)")
                                    .on_click(cx.listener(|this, _, window, _| {
                                        this.stop_worker_and_close(window);
                                    })),
                            ),
                    ),
            )
            // 尺寸与帧数统计条
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(crate::themes::tokens::small_radius(cx))
                    .bg(theme.secondary)
                    .text_size(px(10.5))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_color(theme.muted_foreground)
                            .child(format!("{total_w}×{total_h} · {frame_count} 帧")),
                    )
                    .child(
                        div()
                            .text_color(if super_long || mismatch {
                                theme.warning
                            } else {
                                theme.green
                            })
                            .child(if super_long {
                                "超长"
                            } else if mismatch {
                                "待回滚"
                            } else if frame_count <= 1 {
                                "就绪"
                            } else {
                                "已拼接"
                            }),
                    ),
            )
            // 实时带绿框预览区（flex_1 自适应高度，绝不挤占底部状态栏）
            .child(
                div()
                    .flex_1()
                    .min_h(px(72.0))
                    .w_full()
                    .p_0p5()
                    .rounded(crate::themes::tokens::small_radius(cx))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(if mismatch {
                        theme.warning
                    } else {
                        hud_border
                    })
                    .child(preview_canvas),
            );

        let btn_sz = px(hud_theme::HUD_BTN_SIZE);
        let icon_sz = px(hud_theme::HUD_ICON_SIZE);
        let btn_r = crate::themes::tokens::small_radius(cx);
        let actions = h_flex().gap(px(6.0)).flex_shrink_0().items_center().justify_center();
        let actions = if let Some(next) = self.pending_restart {
            let prompt = if next == self.direction {
                "清空重截？"
            } else {
                "切换方向？"
            };
            actions.justify_center().child(
                crate::components::antd::popconfirm::InlinePopconfirm::new("stitch-confirm", true)
                    .prompt(prompt)
                    .on_confirm(cx.listener(|this, _, _, cx| {
                        if let Some(next) = this.pending_restart.take() {
                            if next == this.direction {
                                this.reset_capture(cx);
                            } else {
                                this.toggle_direction(next, cx);
                            }
                        }
                    }))
                    .on_cancel(cx.listener(|this, _, _, cx| {
                        this.pending_restart = None;
                        cx.notify();
                    })),
            )
        } else if super_long {
            actions
                .child(
                    Button::new("long-stream-png").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .primary()
                        .disabled(unavailable)
                        .icon(Icon::new(icon(ActionIcon::Save)).size(icon_sz))
                        .tooltip("流式保存 PNG (Ctrl+S)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_streaming_save(false, window, cx)
                        })),
                )
                .child(
                    Button::new("long-stream-jpg").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .ghost()
                        .disabled(unavailable)
                        .icon(Icon::new(icon(ActionIcon::FileImage)).size(icon_sz))
                        .tooltip("流式保存 JPG")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_streaming_save(true, window, cx)
                        })),
                )
        } else {
            actions
                .child(
                    Button::new("long-edit").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .ghost()
                        .icon(Icon::new(icon(ActionIcon::Studio)).size(icon_sz))
                        .disabled(unavailable)
                        .tooltip("转入画板 (E)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_normal_action(LongCaptureOutput::Edit, window, cx)
                        })),
                )
                .child(
                    Button::new("long-pin").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .ghost()
                        .icon(Icon::new(icon(ActionIcon::Pin)).size(icon_sz))
                        .disabled(unavailable)
                        .tooltip("贴图 (Ctrl+T)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_normal_action(LongCaptureOutput::Pin, window, cx)
                        })),
                )
                .child(
                    Button::new("long-save").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .ghost()
                        .icon(Icon::new(icon(ActionIcon::Save)).size(icon_sz))
                        .disabled(unavailable)
                        .tooltip("保存 PNG (Ctrl+S)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_streaming_save(false, window, cx)
                        })),
                )
                .child(
                    Button::new("long-copy").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .primary()
                        .icon(Icon::new(icon(ActionIcon::Copy)).size(icon_sz))
                        .disabled(unavailable)
                        .tooltip("复制长截图 (Ctrl+C)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_normal_action(LongCaptureOutput::Copy, window, cx)
                        })),
                )
        };
        // 状态/提示条置于底部动作图标上方，悬停或操作反馈紧贴图标顶部
        root = root
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_h(px(15.0))
                    .text_size(px(10.5))
                    .px_0p5()
                    .line_height(px(14.0))
                    .truncate()
                    .text_color(if self.status_is_error {
                        theme.danger
                    } else if mismatch {
                        theme.warning
                    } else {
                        hud_muted
                    })
                    .child(if self.pending_restart.is_some() {
                        "Esc 取消，保留当前拼接结果".to_string()
                    } else {
                        self.status_text.clone()
                    }),
            )
            .child(actions);

        hud_theme::tool_window(panel_bg, root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_capture_key_routing_respects_super_long_mode_gating() {
        for key in ["a", "A", "j", "J", "k", "K"] {
            assert_eq!(
                decide_long_capture_key_action(key, false, false, false),
                LongCaptureKeyAction::None
            );
        }
        assert_eq!(
            decide_long_capture_key_action("l", false, false, false),
            LongCaptureKeyAction::Reset
        );
        assert_eq!(
            decide_long_capture_key_action("e", false, false, false),
            LongCaptureKeyAction::EditInStudio
        );
        assert_eq!(
            decide_long_capture_key_action("c", false, true, false),
            LongCaptureKeyAction::None
        );
        assert_eq!(
            decide_long_capture_key_action("t", true, false, false),
            LongCaptureKeyAction::PinResult
        );
        assert_eq!(
            decide_long_capture_key_action("c", true, false, false),
            LongCaptureKeyAction::CopyResult
        );
        assert_eq!(
            decide_long_capture_key_action("s", true, false, false),
            LongCaptureKeyAction::SavePng
        );
        // 超长模式（>29,000px）禁用编辑/贴图/复制，保留保存
        assert_eq!(
            decide_long_capture_key_action("e", false, false, true),
            LongCaptureKeyAction::None
        );
        assert_eq!(
            decide_long_capture_key_action("c", true, false, true),
            LongCaptureKeyAction::None
        );
        assert_eq!(
            decide_long_capture_key_action("t", true, false, true),
            LongCaptureKeyAction::None
        );
        assert_eq!(
            decide_long_capture_key_action("s", true, false, true),
            LongCaptureKeyAction::SavePng
        );
        assert_eq!(
            decide_long_capture_key_action("escape", false, false, true),
            LongCaptureKeyAction::Cancel
        );
    }
}
