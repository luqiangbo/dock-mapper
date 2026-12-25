//! 全新纯 Rust 长截图实时侧边预览与控制浮窗（模块 L：L01–L04）。
//!
//! 职责：
//! - 持有 4 条 2px 外扩 `WDA_EXCLUDEFROMCAPTURE` Win32 镂空边框窗（鼠标穿透，用户自由滚动目标窗口）；
//! - 后台线程以局部 DXGI 显存裁剪持续喂入 `IncrementalStitcher`，零阻塞 GPUI 主线程；
//! - 实时展示带绿框/橙框当前视口指示的侧边总图缩略图（严格 `cx.drop_image` 释放旧纹理）；
//! - 支持纵向/横向切换、`A` 自动滚动、`J`/`K` 头尾裁剪、回滚自动裁剪、`WDA_EXCLUDEFROMCAPTURE` 实时开关、
//!   `L` 清空重截，以及常规后置操作（`E` 编辑 / `Shift+C` OCR / `Ctrl+T` 自适应贴图 / `Ctrl+C` 复制 / `Ctrl+S` 保存）
//!   与 >29,000px 超长流式分块保存（PNG / JPG）。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, LongCaptureLaunchRequest, UserNoticeLevel, make_valid_pin_id,
};
use canvas_bridge::pixel::bgra_to_render_image;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    Bounds, Context, Corners, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement, Render, RenderImage, Styled, Task, Window, WindowControlArea, canvas, div, px,
    rgb, rgba, size,
};
use platform_win32::capture::long_stitch::{
    IncrementalStitcher, LocalCropSampler, LongCropRect, LongPreviewSnapshot, MatchStatus,
    SUPER_LONG_THRESHOLD_PX, StitchDirection, inject_adaptive_scroll,
};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use platform_win32::window_style::{WorkArea, clamp_popup_rect, monitor_work_area_at};
use recorder::border_window::BorderOverlay;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

pub const LONG_CAPTURE_PANEL_WIDTH: f32 = 256.0;
pub const LONG_CAPTURE_PANEL_HEIGHT: f32 = 428.0;

static LONG_PIN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LongCaptureKeyAction {
    None,
    ToggleAutoScroll,
    TrimBefore,
    TrimAfter,
    Reset,
    EditInStudio,
    OcrCopy,
    PinResult,
    CopyResult,
    SavePng,
    QuickSavePng,
    Cancel,
}

/// 长截图窗口按键路由（超长模式 >29,000px 自动拦截编辑/OCR/贴图/复制，引导使用流式保存，L04）。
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
        return match key {
            "c" | "C" if !is_super_long => LongCaptureKeyAction::OcrCopy,
            _ => LongCaptureKeyAction::None,
        };
    }
    match key {
        "a" | "A" => LongCaptureKeyAction::ToggleAutoScroll,
        "j" | "J" => LongCaptureKeyAction::TrimBefore,
        "k" | "K" => LongCaptureKeyAction::TrimAfter,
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
    SetAutoScroll(bool),
    TrimBefore,
    TrimAfter,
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
    auto_scroll: AtomicBool,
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
        let lc_defaults = services.settings.load_settings().capture_behavior.long_capture;
        let init_dir = if lc_defaults.horizontal {
            StitchDirection::Horizontal
        } else {
            StitchDirection::Vertical
        };
        let init_interval_ms = lc_defaults.scroll_interval_ms.clamp(60, 300) as u64;
        let init_auto_trim = lc_defaults.auto_trim;

        let shared = Arc::new(SharedWorkerState {
            latest_preview: Mutex::new(None),
            preview_rev: AtomicU64::new(0),
            auto_scroll: AtomicBool::new(false),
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
                    init_auto_trim,
                    init_interval_ms,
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
            busy: false,
            status_text: "滚动选区开始拼接（A 自动滚）".into(),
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
                                view.status_text =
                                    "匹配失败：已保留内容，请往回滚至绿框重现即可续拼".into();
                            } else if snap.is_super_long {
                                view.status_is_error = false;
                                view.status_text = format!(
                                    "已超 {}px，自动切换超长流式保存模式",
                                    SUPER_LONG_THRESHOLD_PX
                                );
                            } else if view.shared.auto_scroll.load(Ordering::Acquire) {
                                view.status_is_error = false;
                                view.status_text = "自动滚动拼接中…（按 A 或移出选区停止）".into();
                            } else if matches!(snap.status, MatchStatus::Advanced(_)) {
                                view.status_is_error = false;
                                view.status_text = format!(
                                    "实时拼接中：{}×{} px（第 {} 帧）",
                                    snap.total_width, snap.total_height, snap.frame_count
                                );
                            } else if matches!(snap.status, MatchStatus::RolledBack { trimmed, .. } if trimmed)
                            {
                                view.status_is_error = false;
                                view.status_text = "回滚已自动裁掉多余尾部".into();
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

    fn toggle_direction(&mut self, dir: StitchDirection, cx: &mut Context<Self>) {
        if self.direction == dir || self.busy {
            return;
        }
        self.direction = dir;
        self.shared.auto_scroll.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::SetDirection(dir));
        self.status_is_error = false;
        self.status_text = format!("已切换为{}，已重新开始采样", dir.label());
        cx.notify();
    }

    fn toggle_auto_scroll(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let next = !self.shared.auto_scroll.load(Ordering::Acquire);
        self.shared.auto_scroll.store(next, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::SetAutoScroll(next));
        self.status_is_error = false;
        self.status_text = if next {
            "自动滚动已开启（请保持鼠标在选区内，按 A 停止）".into()
        } else {
            "自动滚动已暂停".into()
        };
        cx.notify();
    }

    fn trim_before(&mut self, cx: &mut Context<Self>) {
        let _ = self.cmd_tx.send(WorkerCmd::TrimBefore);
        self.status_is_error = false;
        self.status_text = "已裁掉当前画面之前的内容（J）".into();
        cx.notify();
    }

    fn trim_after(&mut self, cx: &mut Context<Self>) {
        let _ = self.cmd_tx.send(WorkerCmd::TrimAfter);
        self.status_is_error = false;
        self.status_text = "已裁掉当前画面之后的内容（K）".into();
        cx.notify();
    }

    fn reset_capture(&mut self, cx: &mut Context<Self>) {
        self.shared.auto_scroll.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::Reset);
        self.status_is_error = false;
        self.status_text = "已清空重截（L）".into();
        cx.notify();
    }

    /// 在创建红框的同一主线程上立即释放 4 条 Win32 红框窗口并停止后台采样线程，彻底杜绝红框残留。
    pub fn cleanup_resources(&mut self) {
        self.shared.auto_scroll.store(false, Ordering::Release);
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
        self.shared.auto_scroll.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::SetAutoScroll(false));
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
                        services.router.notify_user(
                            UserNoticeLevel::Info,
                            format!("长截图已保存（{w}×{h}）：{}", path.display()),
                        );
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

    fn finish_normal_action(&mut self, action: u8, window: &mut Window, cx: &mut Context<Self>) {
        // action: 0=Copy, 1=Pin(auto-fit), 2=EditInStudio, 3=OCR
        if self.busy || self.is_super_long() {
            return;
        }
        self.shared.auto_scroll.store(false, Ordering::Release);
        let _ = self.cmd_tx.send(WorkerCmd::SetAutoScroll(false));
        self.busy = true;
        self.status_is_error = false;
        self.status_text = match action {
            0 => "正在复制到剪贴板…".into(),
            1 => "正在创建自适应长贴图…".into(),
            2 => "正在转入 Studio 编辑…".into(),
            _ => "正在运行本地 PP-OCRv6 识别…".into(),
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
                        0 => {
                            platform_win32::capture::clipboard::write_rgba(
                                w,
                                h,
                                img.as_raw(),
                            )?;
                            Ok::<String, String>(format!("已复制长截图到剪贴板（{w}×{h}）"))
                        }
                        1 => {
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
                        2 => {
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
                        _ => {
                            let out = services.ocr.recognize_rgba(img)?;
                            if out.text.trim().is_empty() {
                                return Err("长截图中未识别到文字".into());
                            }
                            platform_win32::capture::clipboard::write_text(out.text)?;
                            Ok(format!(
                                "已识别长截图文字（{} 块）并复制到剪贴板",
                                out.blocks.len()
                            ))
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
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        let shift = event.keystroke.modifiers.shift;
        match decide_long_capture_key_action(key, ctrl, shift, self.is_super_long()) {
            LongCaptureKeyAction::None => {}
            LongCaptureKeyAction::ToggleAutoScroll => {
                cx.stop_propagation();
                self.toggle_auto_scroll(cx);
            }
            LongCaptureKeyAction::TrimBefore => {
                cx.stop_propagation();
                self.trim_before(cx);
            }
            LongCaptureKeyAction::TrimAfter => {
                cx.stop_propagation();
                self.trim_after(cx);
            }
            LongCaptureKeyAction::Reset => {
                cx.stop_propagation();
                self.reset_capture(cx);
            }
            LongCaptureKeyAction::EditInStudio => {
                cx.stop_propagation();
                self.finish_normal_action(2, window, cx);
            }
            LongCaptureKeyAction::OcrCopy => {
                cx.stop_propagation();
                self.finish_normal_action(3, window, cx);
            }
            LongCaptureKeyAction::PinResult => {
                cx.stop_propagation();
                self.finish_normal_action(1, window, cx);
            }
            LongCaptureKeyAction::CopyResult => {
                cx.stop_propagation();
                self.finish_normal_action(0, window, cx);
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
        self.shared.auto_scroll.store(false, Ordering::Release);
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
    init_auto_trim: bool,
    scroll_interval_ms: u64,
    cmd_rx: mpsc::Receiver<WorkerCmd>,
    shared: Arc<SharedWorkerState>,
) {
    let crop = LongCropRect {
        x: req.crop.x,
        y: req.crop.y,
        width: req.crop.width,
        height: req.crop.height,
    };
    let screen_left = req.monitor.x.saturating_add(crop.x as i32);
    let screen_top = req.monitor.y.saturating_add(crop.y as i32);
    let mut sampler = LocalCropSampler::new(req.monitor, crop);
    let mut stitcher = IncrementalStitcher::new(init_dir, init_auto_trim);
    let mut has_first = false;
    let mut unchanged_streak = 0u32;
    let mut last_scroll_at = Instant::now();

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
                    unchanged_streak = 0;
                }
                WorkerCmd::SetAutoScroll(on) => {
                    shared.auto_scroll.store(on, Ordering::Release);
                    unchanged_streak = 0;
                    last_scroll_at = Instant::now();
                }
                WorkerCmd::TrimBefore => {
                    stitcher.trim_before_current();
                    publish_preview(&stitcher, &shared);
                }
                WorkerCmd::TrimAfter => {
                    stitcher.trim_after_current();
                    publish_preview(&stitcher, &shared);
                }
                WorkerCmd::Reset => {
                    stitcher.reset();
                    has_first = false;
                    unchanged_streak = 0;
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

        // 2. 局部 DXGI 采样（首帧强制 GDI 兜底保证立刻出图，其余超时 35ms 零开销跳过）
        match sampler.sample_rgba(35, !has_first) {
            Ok(Some(frame)) => {
                let prog = stitcher.feed_frame(&frame);
                has_first = true;
                match prog.status {
                    MatchStatus::Unchanged => {
                        unchanged_streak = unchanged_streak.saturating_add(1);
                    }
                    _ => {
                        unchanged_streak = 0;
                        publish_preview(&stitcher, &shared);
                    }
                }
            }
            Ok(None) => {
                unchanged_streak = unchanged_streak.saturating_add(1);
            }
            Err(err) => {
                tracing::debug!("长截图采样跳过：{err}");
            }
        }

        // 3. 自动滚动（L02）：鼠标位于选区内时按选区尺寸自适应速率注入滚轮，触底自动停滚
        if shared.auto_scroll.load(Ordering::Acquire)
            && last_scroll_at.elapsed() >= Duration::from_millis(scroll_interval_ms)
        {
            last_scroll_at = Instant::now();
            if unchanged_streak >= 14 {
                shared.auto_scroll.store(false, Ordering::Release);
                if let Ok(mut g) = shared.notice.lock() {
                    *g = Some("已滚动至内容尽头，自动滚动已自动停止".into());
                }
            } else if !inject_adaptive_scroll(
                stitcher.direction(),
                screen_left,
                screen_top,
                crop.width,
                crop.height,
            ) {
                shared.auto_scroll.store(false, Ordering::Release);
                if let Ok(mut g) = shared.notice.lock() {
                    *g = Some("鼠标已移出选区，自动滚动已暂停".into());
                }
            }
        }

        std::thread::sleep(Duration::from_millis(16));
    }
}

impl Render for LongCaptureView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hud_bg = hud_theme::surface();
        let hud_border = hud_theme::border();
        let hud_text = hud_theme::text();
        let hud_muted = hud_theme::muted_text();
        let hud_ghost = hud_theme::ghost_button_variant(cx);
        let hud_active = hud_theme::active_button_variant(cx);
        let hud_primary = hud_theme::active_button_variant(cx);

        let auto_scroll = self.shared.auto_scroll.load(Ordering::Acquire);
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
        .w_full()
        .h(px(252.0));

        let mut root = v_flex()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .p_2p5()
            .gap_2()
            .rounded(px(12.0))
            .shadow_lg()
            .bg(hud_bg)
            .border_1()
            .border_color(if mismatch {
                rgb(0xF59E0B).into()
            } else {
                hud_border
            })
            .text_xs()
            .text_color(hud_text)
            // 顶部拖拽栏 + 方向切换 + 关闭
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        h_flex()
                            .window_control_area(WindowControlArea::Drag)
                            .items_center()
                            .gap_1p5()
                            .flex_1()
                            .child(
                                Icon::new(icon(ActionIcon::DragHandle))
                                    .size(px(12.0))
                                    .text_color(hud_muted),
                            )
                            .child(div().font_semibold().child("长截图实时预览")),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("long-dir-v")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .custom(if self.direction == StitchDirection::Vertical {
                                        hud_active
                                    } else {
                                        hud_ghost
                                    })
                                    .label("纵向")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_direction(StitchDirection::Vertical, cx);
                                    })),
                            )
                            .child(
                                Button::new("long-dir-h")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .custom(if self.direction == StitchDirection::Horizontal {
                                        hud_active
                                    } else {
                                        hud_ghost
                                    })
                                    .label("横向")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_direction(StitchDirection::Horizontal, cx);
                                    })),
                            )
                            .child(
                                Button::new("long-close")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .custom(hud_ghost)
                                    .icon(Icon::new(icon(ActionIcon::Close)).size(px(12.0)))
                                    .on_click(cx.listener(|this, _, window, _| {
                                        this.stop_worker_and_close(window);
                                    })),
                            ),
                    ),
            )
            // 尺寸与帧数统计条
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(rgba(0x0F172A99))
                    .child(
                        div()
                            .font_family("Consolas")
                            .child(format!("{total_w} × {total_h} px · {frame_count} 帧")),
                    )
                    .child(
                        div()
                            .text_color(if super_long {
                                rgb(0xF59E0B)
                            } else if mismatch {
                                rgb(0xFB923C)
                            } else {
                                rgb(0x4ADE80)
                            })
                            .child(if super_long {
                                "超长模式"
                            } else if mismatch {
                                "待回滚"
                            } else if auto_scroll {
                                "自动滚动"
                            } else {
                                "绿框同步"
                            }),
                    ),
            )
            // 实时带绿框预览区
            .child(
                div()
                    .w_full()
                    .h(px(256.0))
                    .p_0p5()
                    .rounded(px(8.0))
                    .bg(rgba(0x020617CC))
                    .border_1()
                    .border_color(hud_border)
                    .child(preview_canvas),
            )
            // 极简拼接控制行：自动滚(A) | 裁前(J) / 裁后(K) | 重截(L)（默认已开启回滚自动裁剪与防捕获）
            .child(
                h_flex()
                    .w_full()
                    .px_1()
                    .py_0p5()
                    .gap_1()
                    .items_center()
                    .justify_between()
                    .rounded(px(7.0))
                    .bg(rgba(0x0F172A88))
                    .child(
                        Button::new("long-auto-scroll")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if auto_scroll { hud_active } else { hud_ghost })
                            .icon(
                                Icon::new(icon(if auto_scroll {
                                    ActionIcon::Pause
                                } else {
                                    ActionIcon::Resume
                                }))
                                .size(px(13.0)),
                            )
                            .tooltip(if auto_scroll {
                                "暂停自动滚动 (A)"
                            } else {
                                "开始自动滚动 (A，鼠标需在选区内)"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_scroll(cx))),
                    )
                    .child(
                        Separator::vertical()
                            .h(px(12.0))
                            .color(hud_theme::separator()),
                    )
                    .child(
                        Button::new("long-trim-j")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .icon(Icon::new(icon(ActionIcon::TrimBefore)).size(px(13.0)))
                            .tooltip("裁掉当前画面之前的内容 (J)")
                            .on_click(cx.listener(|this, _, _, cx| this.trim_before(cx))),
                    )
                    .child(
                        Button::new("long-trim-k")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .icon(Icon::new(icon(ActionIcon::TrimAfter)).size(px(13.0)))
                            .tooltip("裁掉当前画面之后的内容 (K)")
                            .on_click(cx.listener(|this, _, _, cx| this.trim_after(cx))),
                    )
                    .child(
                        Separator::vertical()
                            .h(px(12.0))
                            .color(hud_theme::separator()),
                    )
                    .child(
                        Button::new("long-reset")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .icon(Icon::new(icon(ActionIcon::Refresh)).size(px(13.0)))
                            .tooltip("清空重截 (L)")
                            .on_click(cx.listener(|this, _, _, cx| this.reset_capture(cx))),
                    ),
            );

        // 后置操作区（常规模式同截图图标栏 vs >29,000px 超长流式保存模式，L04）
        if super_long {
            root = root.child(
                h_flex()
                    .gap_1p5()
                    .child(
                        Button::new("long-stream-png")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(hud_primary)
                            .flex_1()
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Save)).size(px(13.0)))
                            .label("流式 PNG")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_streaming_save(false, window, cx);
                            })),
                    )
                    .child(
                        Button::new("long-stream-jpg")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(hud_ghost)
                            .flex_1()
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Save)).size(px(13.0)))
                            .label("流式 JPG")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_streaming_save(true, window, cx);
                            })),
                    ),
            );
        } else {
            root = root.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("long-edit")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(26.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Studio)).size(px(15.0)))
                            .tooltip("转入 Studio 画板编辑 (E)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_normal_action(2, window, cx);
                            })),
                    )
                    .child(
                        Button::new("long-ocr")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(26.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Ocr)).size(px(15.0)))
                            .tooltip("本地 PP-OCRv6 识别文字并复制 (Shift+C)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_normal_action(3, window, cx);
                            })),
                    )
                    .child(
                        Button::new("long-pin")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(26.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Pin)).size(px(15.0)))
                            .tooltip("自适应缩放置顶贴图 (Ctrl+T)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_normal_action(1, window, cx);
                            })),
                    )
                    .child(
                        Button::new("long-copy")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(26.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(hud_ghost)
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Copy)).size(px(15.0)))
                            .tooltip("复制到剪贴板 (Ctrl+C)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_normal_action(0, window, cx);
                            })),
                    )
                    .child(
                        Button::new("long-save")
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(26.0))
                            .flex_1()
                            .rounded(px(6.0))
                            .custom(hud_primary)
                            .disabled(self.busy)
                            .icon(Icon::new(icon(ActionIcon::Save)).size(px(14.0)))
                            .label("保存")
                            .tooltip("保存 PNG (Ctrl+S)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_streaming_save(false, window, cx);
                            })),
                    ),
            );
        }

        // 状态提示栏
        root.child(
            div()
                .w_full()
                .px_1()
                .text_color(if self.status_is_error {
                    hud_theme::danger()
                } else {
                    hud_muted
                })
                .child(self.status_text.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_capture_key_routing_respects_super_long_mode_gating() {
        assert_eq!(
            decide_long_capture_key_action("a", false, false, false),
            LongCaptureKeyAction::ToggleAutoScroll
        );
        assert_eq!(
            decide_long_capture_key_action("j", false, false, false),
            LongCaptureKeyAction::TrimBefore
        );
        assert_eq!(
            decide_long_capture_key_action("k", false, false, false),
            LongCaptureKeyAction::TrimAfter
        );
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
            LongCaptureKeyAction::OcrCopy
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
        // 超长模式（>29,000px）禁用编辑/OCR/贴图/复制，保留保存与裁剪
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
