use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, RecordLaunchRequest, RecordOutputFormat, UserNoticeLevel, adaptive_mp4_bitrate_bps,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, Styled, Task, Window, WindowControlArea, div, px,
};
use platform_win32::window_style::{WorkArea, clamp_popup_rect, set_window_exclude_from_capture};
use recorder::border_window::BorderOverlay;
use recorder::replay_editor::find_recoverable_sessions;
use recorder::wasapi_audio::{AudioCaptureConfig, AudioDeviceAvailability, probe_audio_devices};
use recorder::{
    CropRect, MonitorRect, RecordConfig, RecordFormat, RecorderHandle, start_recording_on_monitor,
};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const RECORD_CAPSULE_LOGICAL_WIDTH: f32 = 580.0;
pub const RECORD_CAPSULE_LOGICAL_HEIGHT: f32 = 74.0;

pub const RECORD_FPS_PRESETS: &[u32] = &[5, 16, 24, 30, 60];
pub const RECORD_DELAY_PRESETS_SECS: &[u32] = &[0, 1, 2, 3, 5, 10];

/// 计算录屏胶囊在目标显示器工作区内的物理像素位置与尺寸：
/// 优先置于选区下方居中，其次上方居中，再次左右外侧，避开选区内部并经 `clamp_popup_rect` 钳制。
pub fn compute_record_capsule_rect(
    monitor: MonitorRect,
    crop: CropRect,
    logical_w: f32,
    logical_h: f32,
    area: WorkArea,
) -> (i32, i32, i32, i32) {
    let scale = area.scale_factor.max(0.5);
    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;
    let margin = (8.0 * scale).round() as i32;
    let gap = (12.0 * scale).round() as i32;

    let crop_left = monitor.x.saturating_add(crop.x as i32);
    let crop_top = monitor.y.saturating_add(crop.y as i32);
    let crop_right = crop_left.saturating_add(crop.width as i32);
    let crop_bottom = crop_top.saturating_add(crop.height as i32);

    let avail_w = area.width().saturating_sub(margin * 2).max(1);
    let avail_h = area.height().saturating_sub(margin * 2).max(1);
    let eff_w = phys_w.max(1).min(avail_w);
    let eff_h = phys_h.max(1).min(avail_h);

    let min_x = area.left + margin;
    let max_x = (area.right - margin - eff_w).max(min_x);
    let min_y = area.top + margin;
    let max_y = (area.bottom - margin - eff_h).max(min_y);

    let center_x = crop_left
        .saturating_add((crop.width as i32 - eff_w) / 2)
        .clamp(min_x, max_x);

    let (desired_x, desired_y) =
        if crop_bottom.saturating_add(gap).saturating_add(eff_h) <= area.bottom - margin {
            (center_x, crop_bottom.saturating_add(gap))
        } else if crop_top.saturating_sub(gap).saturating_sub(eff_h) >= area.top + margin {
            (center_x, crop_top.saturating_sub(gap).saturating_sub(eff_h))
        } else if crop_right.saturating_add(gap).saturating_add(eff_w) <= area.right - margin {
            (crop_right.saturating_add(gap), crop_top.clamp(min_y, max_y))
        } else if crop_left.saturating_sub(gap).saturating_sub(eff_w) >= area.left + margin {
            (
                crop_left.saturating_sub(gap).saturating_sub(eff_w),
                crop_top.clamp(min_y, max_y),
            )
        } else {
            (
                area.left
                    .saturating_add((area.width() - eff_w) / 2)
                    .clamp(min_x, max_x),
                min_y,
            )
        };

    clamp_popup_rect(desired_x, desired_y, phys_w, phys_h, area)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingWorkflowMode {
    /// 快速录制：直出 MP4 / WebP / GIF 文件。
    Quick,
    /// 普通录制：结束自动进入回放剪辑窗（裁剪/裁边/倍速/独立音轨）。
    Normal,
}

enum CapsulePhase {
    /// 已锁定录屏区域，显示 4 条预览红框，可配置格式/FPS/延迟/光标/双轨音频/捕获排除/录制模式。
    Armed {
        _preview_border: Option<BorderOverlay>,
    },
    /// 延迟倒计时（1/2/3/5/10s，R01）。
    Countdown {
        remaining_secs: u32,
        _preview_border: Option<BorderOverlay>,
    },
    /// 正在后台创建输出目录并启动硬件/WebP/GIF/普通缓存录屏会话。
    Starting,
    /// 正在录制中（`RecorderHandle` 内部维护 4 条外框与编码线程）。
    Recording {
        handle: RecorderHandle,
        active_elapsed: Duration,
        last_tick: Instant,
        paused: bool,
        normal_session_dir: Option<PathBuf>,
    },
    /// 正在后台落盘（调用 `stop_and_finish`）。
    Finalizing,
    /// 已保存或报错。
    Done {
        summary: String,
        detail: String,
        saved_path: Option<PathBuf>,
        is_error: bool,
    },
}

/// 极简区域录屏控制胶囊浮窗（R01 / R02 / R03 / R04 全量增强）：
/// - R01：帧率（5/16/24/30/60 FPS）、延迟倒计时（0/1/2/3/5/10s）、光标显隐、重新录制、工具栏捕获排除；
/// - R02：MP4 / WebP / 无 FFmpeg 纯 Rust GIF 三格式切换；
/// - R03：WASAPI 系统声音 + 麦克风独立开关（无设备时友好提示不阻断）；
/// - R04：快速直出 vs 普通回放剪辑模式、意外中断自动恢复提示、复制导出文件（`CF_HDROP`）。
pub struct RecordCapsuleView {
    cat_pause: Option<platform_win32::desktop_pet::Suspension>,
    req: RecordLaunchRequest,
    hwnd: Option<isize>,
    services: AppServices,
    format: RecordOutputFormat,
    mode: RecordingWorkflowMode,
    fps: u32,
    delay_secs: u32,
    include_cursor: bool,
    exclude_from_capture: bool,
    audio_cfg: AudioCaptureConfig,
    audio_avail: AudioDeviceAvailability,
    recoverable_session: Option<PathBuf>,
    phase: CapsulePhase,
    focus_handle: FocusHandle,
    _ticker: Option<Task<()>>,
}

impl RecordCapsuleView {
    pub fn new(
        req: RecordLaunchRequest,
        hwnd: Option<isize>,
        preview_border: Option<BorderOverlay>,
        cat_pause: platform_win32::desktop_pet::Suspension,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let aligned = req.crop.aligned_even();
        let format = req.format;
        let fps = nearest_preset_fps(req.fps);
        let include_cursor = req.include_cursor;
        let aligned_req = RecordLaunchRequest {
            crop: aligned,
            ..req
        };
        let audio_avail = probe_audio_devices();
        let cache_root = services.storage.root.join("recordings_cache");
        let recoverable_session = find_recoverable_sessions(&cache_root).into_iter().last();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            cat_pause: Some(cat_pause),
            req: aligned_req,
            hwnd,
            services,
            format,
            mode: RecordingWorkflowMode::Quick,
            fps,
            delay_secs: 0,
            include_cursor,
            exclude_from_capture: true,
            audio_cfg: AudioCaptureConfig::default(),
            audio_avail,
            recoverable_session,
            phase: CapsulePhase::Armed {
                _preview_border: preview_border,
            },
            focus_handle,
            _ticker: None,
        }
    }

    pub fn create_preview_border(req: &RecordLaunchRequest) -> Option<BorderOverlay> {
        let screen_x = req.monitor.x.saturating_add(req.crop.x as i32);
        let screen_y = req.monitor.y.saturating_add(req.crop.y as i32);
        match BorderOverlay::create(screen_x, screen_y, req.crop.width, req.crop.height) {
            Ok(b) => Some(b),
            Err(e) => {
                tracing::warn!("创建录屏预览边框失败：{e}");
                None
            }
        }
    }

    pub fn active_session(&self) -> bool {
        matches!(
            self.phase,
            CapsulePhase::Armed { .. }
                | CapsulePhase::Countdown { .. }
                | CapsulePhase::Starting
                | CapsulePhase::Recording { .. }
                | CapsulePhase::Finalizing
        )
    }

    pub fn can_close(&self) -> bool {
        !matches!(
            self.phase,
            CapsulePhase::Starting | CapsulePhase::Recording { .. } | CapsulePhase::Finalizing
        )
    }

    fn bitrate_bps(&self) -> u32 {
        adaptive_mp4_bitrate_bps(self.req.crop.width, self.req.crop.height, self.fps)
    }

    fn cycle_fps(&mut self, cx: &mut Context<Self>) {
        let idx = RECORD_FPS_PRESETS
            .iter()
            .position(|&f| f == self.fps)
            .map(|i| (i + 1) % RECORD_FPS_PRESETS.len())
            .unwrap_or(3);
        self.fps = RECORD_FPS_PRESETS[idx];
        cx.notify();
    }

    fn cycle_delay(&mut self, cx: &mut Context<Self>) {
        let idx = RECORD_DELAY_PRESETS_SECS
            .iter()
            .position(|&d| d == self.delay_secs)
            .map(|i| (i + 1) % RECORD_DELAY_PRESETS_SECS.len())
            .unwrap_or(0);
        self.delay_secs = RECORD_DELAY_PRESETS_SECS[idx];
        cx.notify();
    }

    fn toggle_system_audio(&mut self, cx: &mut Context<Self>) {
        if !self.audio_cfg.capture_system && !self.audio_avail.has_system_output {
            self.services.router.notify_user(
                UserNoticeLevel::Warning,
                "未检测到可用扬声器输出设备，无法录制系统声音".into(),
            );
            return;
        }
        self.audio_cfg.capture_system = !self.audio_cfg.capture_system;
        cx.notify();
    }

    fn toggle_mic_audio(&mut self, cx: &mut Context<Self>) {
        if !self.audio_cfg.capture_mic && !self.audio_avail.has_microphone {
            self.services.router.notify_user(
                UserNoticeLevel::Warning,
                "未检测到可用麦克风设备，无法录制麦克风声音".into(),
            );
            return;
        }
        self.audio_cfg.capture_mic = !self.audio_cfg.capture_mic;
        cx.notify();
    }

    fn toggle_exclude_from_capture(&mut self, cx: &mut Context<Self>) {
        let next = !self.exclude_from_capture;
        if let Some(hwnd) = self.hwnd {
            if let Err(err) = set_window_exclude_from_capture(hwnd, next) {
                self.services
                    .router
                    .notify_user(UserNoticeLevel::Warning, err);
                return;
            }
        }
        self.exclude_from_capture = next;
        cx.notify();
    }

    fn begin_start_flow(&mut self, cx: &mut Context<Self>) {
        if self.delay_secs == 0 {
            self.start_recording_now(cx);
            return;
        }
        let old = std::mem::replace(
            &mut self.phase,
            CapsulePhase::Countdown {
                remaining_secs: self.delay_secs,
                _preview_border: None,
            },
        );
        let border = match old {
            CapsulePhase::Armed { _preview_border } => _preview_border,
            _ => None,
        };
        self.phase = CapsulePhase::Countdown {
            remaining_secs: self.delay_secs,
            _preview_border: border,
        };
        cx.notify();

        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let action = this
                    .update(cx, |view, cx| {
                        if let CapsulePhase::Countdown { remaining_secs, .. } = &mut view.phase {
                            if *remaining_secs <= 1 {
                                return 2u8; // start now
                            }
                            *remaining_secs -= 1;
                            cx.notify();
                            return 1u8; // keep ticking
                        }
                        0u8 // cancelled
                    })
                    .unwrap_or(0);
                if action == 2 {
                    let _ = this.update(cx, |view, cx| {
                        view._ticker = None;
                        view.start_recording_now(cx);
                    });
                    break;
                } else if action == 0 {
                    break;
                }
            }
        }));
    }

    fn start_recording_now(&mut self, cx: &mut Context<Self>) {
        let hide_pet = self
            .services
            .desktop_pet
            .snapshot()
            .map(|s| s.config.hide_on_capture)
            .unwrap_or(false);
        if hide_pet && self.cat_pause.is_none() {
            match self.services.desktop_pet.suspend("区域录屏") {
                Ok(token) => self.cat_pause = Some(token),
                Err(err) => {
                    self.services
                        .router
                        .notify_user(UserNoticeLevel::Error, format!("无法暂停桌面宠物：{err}"));
                    return;
                }
            }
        }
        self.phase = CapsulePhase::Starting;
        cx.notify();

        let is_normal_mode = self.mode == RecordingWorkflowMode::Normal;
        let output_dir = self.req.save_dir.clone();
        let naming = self.services.current_file_naming_pattern();
        let (target_path, record_format, fmt_label, normal_dir): (
            PathBuf,
            RecordFormat,
            &'static str,
            Option<PathBuf>,
        ) = if is_normal_mode {
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let sess_dir = self
                .services
                .storage
                .root
                .join("recordings_cache")
                .join(format!("rec-{millis}"));
            (
                sess_dir.clone(),
                RecordFormat::NormalBundle,
                "普通录制(剪辑)",
                Some(sess_dir),
            )
        } else {
            let filename = storage::config::ensure_unique_output_path(
                &output_dir,
                naming,
                self.format.extension(),
            )
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| storage::config::generate_filename(naming, self.format.extension()));
            let format = match self.format {
                RecordOutputFormat::Mp4H264 => RecordFormat::Mp4H264 {
                    bitrate_bps: self.bitrate_bps(),
                },
                RecordOutputFormat::AnimatedWebp => RecordFormat::AnimatedWebp {
                    quality: self.req.quality.clamp(10.0, 100.0),
                },
                RecordOutputFormat::AnimatedGif => RecordFormat::AnimatedGif {
                    quality: self.req.quality.clamp(10.0, 100.0),
                },
            };
            (output_dir.join(filename), format, self.format.label(), None)
        };

        let crop = self.req.crop;
        let fps = self.fps.clamp(5, 60);
        let include_cursor = self.include_cursor;
        let audio_cfg = self.audio_cfg;
        let monitor = self.req.monitor;
        let services = self.services.clone();

        services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "启动区域录屏：格式={fmt_label}，帧率={fps}fps，音频=(sys={}, mic={})，选区=({}, {}, {}×{})",
                audio_cfg.capture_system,
                audio_cfg.capture_mic,
                crop.x,
                crop.y,
                crop.width,
                crop.height,
            ),
        );

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(parent) = target_path.parent() {
                        std::fs::create_dir_all(parent).map_err(|err| {
                            format!("创建目录失败（{}）：{err}", parent.display())
                        })?;
                    }
                    let config = RecordConfig {
                        rect: crop,
                        fps,
                        format: record_format,
                        output_path: target_path.clone(),
                        include_cursor,
                        audio: audio_cfg,
                    };
                    start_recording_on_monitor(config, monitor).map_err(|err| {
                        format!(
                            "启动录屏失败（{fmt_label}, {}×{} @ {fps}fps）：{err}",
                            crop.width, crop.height
                        )
                    })
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                match result {
                    Ok(handle) => {
                        view.phase = CapsulePhase::Recording {
                            handle,
                            active_elapsed: Duration::ZERO,
                            last_tick: Instant::now(),
                            paused: false,
                            normal_session_dir: normal_dir,
                        };
                        view.start_ticker(cx);
                    }
                    Err(err_msg) => {
                        view.cat_pause = None;
                        services.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            storage::runtime_logs::LogSource::Screenshot,
                            &err_msg,
                        );
                        services
                            .router
                            .notify_user(UserNoticeLevel::Error, err_msg.clone());
                        view.phase = CapsulePhase::Done {
                            summary: err_msg.clone(),
                            detail: err_msg,
                            saved_path: None,
                            is_error: true,
                        };
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("录屏启动完成时胶囊已关闭：{err}");
            }
        })
        .detach();
    }

    /// 重新录制（R01）：丢弃当前会话并回到准备态（若正在录制则先后台停止并清理临时文件）。
    fn restart_recording(&mut self, cx: &mut Context<Self>) {
        self._ticker = None;
        let old = std::mem::replace(
            &mut self.phase,
            CapsulePhase::Armed {
                _preview_border: None,
            },
        );
        if let CapsulePhase::Recording {
            handle,
            normal_session_dir,
            ..
        } = old
        {
            std::thread::spawn(move || {
                if let Ok(path) = handle.stop_and_finish() {
                    if path.is_dir() {
                        let _ = std::fs::remove_dir_all(&path);
                    } else {
                        let _ = std::fs::remove_file(&path);
                    }
                }
                if let Some(dir) = normal_session_dir {
                    let _ = std::fs::remove_dir_all(&dir);
                }
            });
        }
        self.retry_arm(cx);
    }

    fn retry_arm(&mut self, cx: &mut Context<Self>) {
        let preview_border = Self::create_preview_border(&self.req);
        self.phase = CapsulePhase::Armed {
            _preview_border: preview_border,
        };
        cx.notify();
    }

    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if let CapsulePhase::Recording {
                            active_elapsed,
                            last_tick,
                            paused,
                            ..
                        } = &mut view.phase
                        {
                            let now = Instant::now();
                            if *paused {
                                return false;
                            }
                            *active_elapsed += now.saturating_duration_since(*last_tick);
                            *last_tick = now;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let CapsulePhase::Recording {
            handle,
            active_elapsed,
            last_tick,
            paused,
            ..
        } = &mut self.phase
        {
            let now = Instant::now();
            if !*paused {
                *active_elapsed += now.saturating_duration_since(*last_tick);
            }
            *last_tick = now;
            *paused = !*paused;
            handle.set_paused(*paused);
            if *paused {
                self._ticker = None;
            } else {
                self.start_ticker(cx);
            }
            cx.notify();
        }
    }

    fn stop_and_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.phase, CapsulePhase::Finalizing);
        self._ticker = None;
        let CapsulePhase::Recording {
            handle,
            normal_session_dir,
            ..
        } = old
        else {
            self.phase = old;
            return;
        };
        cx.notify();
        let services = self.services.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { handle.stop_and_finish() })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.cat_pause = None;
                match result {
                    Ok(path) => {
                        if let Some(sess_dir) = normal_session_dir {
                            // 普通录制模式：自动打开回放剪辑窗并关闭控制胶囊（R04）
                            services.router.open_record_replay(sess_dir);
                            window.remove_window();
                            return;
                        }
                        let name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("录屏文件")
                            .to_string();
                        let full = path.display().to_string();
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("区域录屏已保存：{full}"),
                        );
                        services
                            .router
                            .notify_user(UserNoticeLevel::Info, format!("录屏已保存：{full}"));
                        view.phase = CapsulePhase::Done {
                            summary: format!("已保存：{name}"),
                            detail: format!("已保存到：{full}"),
                            saved_path: Some(path),
                            is_error: false,
                        };
                    }
                    Err(e) => {
                        let msg = format!("保存失败：{e}");
                        services.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("区域录屏停止/封装失败：{e}"),
                        );
                        services
                            .router
                            .notify_user(UserNoticeLevel::Error, msg.clone());
                        view.phase = CapsulePhase::Done {
                            summary: msg.clone(),
                            detail: msg,
                            saved_path: None,
                            is_error: true,
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_saved_location(&self, path: PathBuf) {
        let router = self.services.router.clone();
        std::thread::spawn(move || {
            if let Err(err) = platform_win32::pin::file_card::reveal_in_explorer(&path) {
                router.notify_user(UserNoticeLevel::Error, format!("打开文件位置失败：{err}"));
            }
        });
    }

    fn copy_saved_file(&self, path: PathBuf) {
        match platform_win32::capture::clipboard::write_files(&[path]) {
            Ok(()) => self
                .services
                .router
                .notify_user(UserNoticeLevel::Info, "已复制录屏文件到剪贴板".into()),
            Err(err) => self
                .services
                .router
                .notify_user(UserNoticeLevel::Error, format!("复制文件失败：{err}")),
        }
    }

    pub fn cancel_preparation(&mut self) {
        self.cat_pause = None;
        self._ticker = None;
        self.phase = CapsulePhase::Done {
            summary: "已取消录屏".into(),
            detail: String::new(),
            saved_path: None,
            is_error: false,
        };
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match (&self.phase, ev.keystroke.key.as_str()) {
            (
                CapsulePhase::Armed { .. }
                | CapsulePhase::Countdown { .. }
                | CapsulePhase::Done { .. },
                "escape",
            ) => {
                cx.stop_propagation();
                self.cancel_preparation();
                window.remove_window();
            }
            (CapsulePhase::Recording { .. }, "space") => {
                cx.stop_propagation();
                self.toggle_pause(cx);
            }
            _ => {}
        }
    }

    fn format_elapsed(d: Duration) -> String {
        let secs = d.as_secs();
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

pub fn nearest_preset_fps(fps: u32) -> u32 {
    RECORD_FPS_PRESETS
        .iter()
        .copied()
        .min_by_key(|&p| p.abs_diff(fps))
        .unwrap_or(30)
}

impl Render for RecordCapsuleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let region_text = format!("{}×{}", self.req.crop.width, self.req.crop.height);
        let bitrate_mbps = self.bitrate_bps() as f32 / 1_000_000.0;
        let btn_neutral = hud_theme::button_variant(cx);
        let btn_active = hud_theme::active_button_variant(cx);
        let btn_ghost = hud_theme::ghost_button_variant(cx);
        let btn_danger = hud_theme::danger_button_variant(cx);

        let drag_grip = h_flex()
            .px_1()
            .py_1()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .text_color(hud_theme::secondary_text())
            .window_control_area(WindowControlArea::Drag)
            .child(Icon::new(icon(ActionIcon::DragHandle)).xsmall());

        let mut container = v_flex()
            .size_full()
            .min_w_0()
            .px_2p5()
            .py_1p5()
            .gap_1()
            .justify_center()
            .bg(hud_theme::surface())
            .text_color(hud_theme::text())
            .border_1()
            .border_color(hud_theme::border())
            .rounded(px(12.0))
            .shadow_lg()
            .text_xs()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down));

        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(2.0))
                .color(hud_theme::separator())
        };

        match &self.phase {
            CapsulePhase::Armed { .. } => {
                let is_mp4 = self.format == RecordOutputFormat::Mp4H264;
                let is_webp = self.format == RecordOutputFormat::AnimatedWebp;
                let is_gif = self.format == RecordOutputFormat::AnimatedGif;
                let is_normal = self.mode == RecordingWorkflowMode::Normal;
                let rec_session = self.recoverable_session.clone();

                let row1 = h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(drag_grip)
                    .child(
                        div()
                            .size(px(8.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(hud_theme::warning()),
                    )
                    .child(
                        div()
                            .font_semibold()
                            .font_family("Consolas")
                            .flex_shrink_0()
                            .child(region_text),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("rec-fmt-mp4")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if !is_normal && is_mp4 { btn_active } else { btn_neutral })
                            .label("MP4")
                            .tooltip(format!(
                                "MP4 H.264 硬件编码（自适应码率 {bitrate_mbps:.1} Mbps，支持 AAC 音频）"
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = RecordingWorkflowMode::Quick;
                                this.format = RecordOutputFormat::Mp4H264;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-fmt-webp")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if !is_normal && is_webp { btn_active } else { btn_neutral })
                            .label("WebP")
                            .tooltip("无 FFmpeg 动态 WebP 编码")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = RecordingWorkflowMode::Quick;
                                this.format = RecordOutputFormat::AnimatedWebp;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-fmt-gif")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(if !is_normal && is_gif { btn_active } else { btn_neutral })
                            .label("GIF")
                            .tooltip("无 FFmpeg 纯 Rust GIF 动图编码")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = RecordingWorkflowMode::Quick;
                                this.format = RecordOutputFormat::AnimatedGif;
                                cx.notify();
                            })),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("rec-mode-normal")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if is_normal { btn_active } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::Film)).size(px(14.0)))
                            .tooltip(if is_normal {
                                "已开启普通剪辑模式：停止后进入回放剪辑窗（裁剪/裁边/倍速/双轨调音）"
                            } else {
                                "点击切换普通剪辑模式（停止后可裁剪、裁边、调倍速与独立音轨）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = if this.mode == RecordingWorkflowMode::Normal {
                                    RecordingWorkflowMode::Quick
                                } else {
                                    RecordingWorkflowMode::Normal
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(
                        Button::new("rec-start")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_danger)
                            .icon(icon(ActionIcon::Record))
                            .label(if self.delay_secs > 0 {
                                format!("{}s 后开始", self.delay_secs)
                            } else {
                                "录制".into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.begin_start_flow(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-cancel")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::Close)).size(px(13.0)))
                            .tooltip("取消录屏 (Esc)")
                            .on_click(cx.listener(|this, _, window, _| {
                                this.cancel_preparation();
                                window.remove_window();
                            })),
                    );

                let mut row2 = h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("rec-fps")
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::Gauge)).size(px(13.0)))
                            .label(format!("{}", self.fps))
                            .tooltip(format!(
                                "帧率：{} FPS（点击切换 5 / 16 / 24 / 30 / 60）",
                                self.fps
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_fps(cx))),
                    )
                    .child(
                        Button::new("rec-delay")
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .custom(if self.delay_secs > 0 {
                                btn_active
                            } else {
                                btn_ghost
                            })
                            .icon(Icon::new(icon(ActionIcon::Timer)).size(px(13.0)))
                            .label(format!("{}s", self.delay_secs))
                            .tooltip(format!(
                                "延迟倒计时：{}s（点击切换 0 / 1 / 2 / 3 / 5 / 10s）",
                                self.delay_secs
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_delay(cx))),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("rec-cursor")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if self.include_cursor {
                                btn_active
                            } else {
                                btn_ghost
                            })
                            .icon(Icon::new(icon(ActionIcon::Cursor)).size(px(14.0)))
                            .tooltip(if self.include_cursor {
                                "录制鼠标光标：开启"
                            } else {
                                "录制鼠标光标：关闭"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.include_cursor = !this.include_cursor;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-sys-audio")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if self.audio_cfg.capture_system {
                                btn_active
                            } else {
                                btn_ghost
                            })
                            .icon(
                                Icon::new(icon(if self.audio_cfg.capture_system {
                                    ActionIcon::VolumeOn
                                } else {
                                    ActionIcon::VolumeOff
                                }))
                                .size(px(14.0)),
                            )
                            .tooltip(if self.audio_cfg.capture_system {
                                "WASAPI 系统声音内录：开启（仅 MP4 / 剪辑模式生效）"
                            } else {
                                "WASAPI 系统声音内录：关闭"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_system_audio(cx))),
                    )
                    .child(
                        Button::new("rec-mic-audio")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if self.audio_cfg.capture_mic {
                                btn_active
                            } else {
                                btn_ghost
                            })
                            .icon(
                                Icon::new(icon(if self.audio_cfg.capture_mic {
                                    ActionIcon::MicOn
                                } else {
                                    ActionIcon::MicOff
                                }))
                                .size(px(14.0)),
                            )
                            .tooltip(if self.audio_cfg.capture_mic {
                                "WASAPI 麦克风采集：开启（仅 MP4 / 剪辑模式生效）"
                            } else {
                                "WASAPI 麦克风采集：关闭"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_mic_audio(cx))),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("rec-exclude-cap")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if self.exclude_from_capture {
                                btn_active
                            } else {
                                btn_ghost
                            })
                            .icon(
                                Icon::new(icon(if self.exclude_from_capture {
                                    ActionIcon::EyeOff
                                } else {
                                    ActionIcon::Eye
                                }))
                                .size(px(14.0)),
                            )
                            .tooltip(if self.exclude_from_capture {
                                "工具栏防捕获已开启（录屏画面自动排除此控制条）"
                            } else {
                                "工具栏允许被捕获（点击开启防捕获）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_exclude_from_capture(cx);
                            })),
                    );

                if let Some(sess_dir) = rec_session {
                    row2 = row2.child(div().flex_1()).child(
                        Button::new("rec-recover")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_danger)
                            .icon(Icon::new(icon(ActionIcon::Retry)).size(px(12.0)))
                            .label("恢复中断录制")
                            .tooltip("检测到上次意外中断的普通录制会话，点击恢复剪辑")
                            .on_click(cx.listener(move |this, _, window, _| {
                                this.services.router.open_record_replay(sess_dir.clone());
                                this.cancel_preparation();
                                window.remove_window();
                            })),
                    );
                }

                container = container.child(row1).child(row2);
            }
            CapsulePhase::Countdown { remaining_secs, .. } => {
                let secs = *remaining_secs;
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(drag_grip)
                        .child(
                            div()
                                .font_semibold()
                                .text_color(hud_theme::warning())
                                .child(format!("即将开始录制：{secs} 秒…")),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("rec-cd-cancel")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_ghost)
                                .label("取消 (Esc)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this._ticker = None;
                                    this.retry_arm(cx);
                                })),
                        ),
                );
            }
            CapsulePhase::Starting => {
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(drag_grip)
                        .child(Spinner::new().xsmall().color(hud_theme::text()))
                        .child(
                            div()
                                .flex_1()
                                .text_color(hud_theme::secondary_text())
                                .child("正在准备输出目录与音频/编码管线…"),
                        ),
                );
            }
            CapsulePhase::Recording {
                active_elapsed,
                paused,
                normal_session_dir,
                ..
            } => {
                let is_paused = *paused;
                let elapsed_str = Self::format_elapsed(*active_elapsed);
                let label = if normal_session_dir.is_some() {
                    "普通剪辑模式"
                } else {
                    self.format.label()
                };
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(drag_grip)
                        .child(div().size(px(8.0)).flex_shrink_0().rounded_full().bg(
                            if is_paused {
                                hud_theme::warning()
                            } else {
                                hud_theme::danger_solid()
                            },
                        ))
                        .child(
                            div()
                                .font_semibold()
                                .font_family("Consolas")
                                .flex_shrink_0()
                                .child(elapsed_str),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(hud_theme::secondary_text())
                                .window_control_area(WindowControlArea::Drag)
                                .child(format!("{label} · {}fps · {region_text}", self.fps)),
                        )
                        .child(
                            Button::new("rec-restart")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_ghost)
                                .icon(icon(ActionIcon::Retry))
                                .label("重录")
                                .tooltip("放弃当前录制并返回准备态重新录制 (R01)")
                                .on_click(cx.listener(|this, _, _, cx| this.restart_recording(cx))),
                        )
                        .child(
                            Button::new("rec-pause")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_neutral)
                                .icon(icon(if is_paused {
                                    ActionIcon::Resume
                                } else {
                                    ActionIcon::Pause
                                }))
                                .label(if is_paused { "继续" } else { "暂停" })
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                        )
                        .child(
                            Button::new("rec-stop")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_danger)
                                .icon(icon(ActionIcon::Stop))
                                .label("停止")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.stop_and_save(window, cx);
                                })),
                        ),
                );
            }
            CapsulePhase::Finalizing => {
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(drag_grip)
                        .child(Spinner::new().xsmall().color(hud_theme::text()))
                        .child(
                            div()
                                .flex_1()
                                .text_color(hud_theme::secondary_text())
                                .child("正在编码并写入文件…"),
                        ),
                );
            }
            CapsulePhase::Done {
                summary,
                detail,
                saved_path,
                is_error,
            } => {
                let status_color = if *is_error {
                    hud_theme::danger()
                } else {
                    hud_theme::success()
                };
                let summary_text = summary.clone();
                let detail_text = detail.clone();
                let saved_open = saved_path.clone();
                let saved_copy = saved_path.clone();
                let is_err = *is_error;

                let mut row = h_flex()
                    .w_full()
                    .gap_1p5()
                    .items_center()
                    .child(drag_grip)
                    .child(
                        Button::new("rec-done-msg")
                            .with_size(Size::XSmall)
                            .custom(
                                hud_theme::ghost_button_variant(cx)
                                    .foreground(status_color)
                                    .hover_foreground(status_color),
                            )
                            .flex_1()
                            .min_w_0()
                            .tooltip(detail_text)
                            .child(div().flex_1().min_w_0().truncate().child(summary_text)),
                    );

                if is_err {
                    row = row.child(
                        Button::new("rec-retry")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_active)
                            .icon(icon(ActionIcon::Retry))
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                } else {
                    if let Some(path) = saved_copy {
                        row = row.child(
                            Button::new("rec-copy-file")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_neutral)
                                .icon(icon(ActionIcon::Copy))
                                .label("复制文件")
                                .tooltip("将录屏文件复制到剪贴板（可直接粘贴发送）")
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.copy_saved_file(path.clone());
                                })),
                        );
                    }
                    if let Some(path) = saved_open {
                        row = row.child(
                            Button::new("rec-open-folder")
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(btn_neutral)
                                .icon(icon(ActionIcon::FolderOpen))
                                .label("定位")
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.open_saved_location(path.clone());
                                })),
                        );
                    }
                    row = row.child(
                        Button::new("rec-again")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("重录")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                }

                row = row.child(
                    Button::new("rec-close")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(btn_ghost)
                        .icon(icon(ActionIcon::Close))
                        .tooltip("关闭胶囊 (Esc)")
                        .on_click(|_, window, _| window.remove_window()),
                );
                container = container.child(row);
            }
        }

        container
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_positions_below_crop_when_space_allows() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let crop = CropRect {
            x: 400,
            y: 200,
            width: 600,
            height: 400,
        };
        let area = WorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
            scale_factor: 1.0,
        };
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 540.0, 48.0, area);
        assert_eq!((w, h), (540, 48));
        assert!(y >= 600, "expected below crop bottom 600, got y={y}");
        assert_eq!(x, 430);
    }

    #[test]
    fn capsule_flips_above_crop_on_secondary_negative_monitor_near_bottom() {
        let monitor = MonitorRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let crop = CropRect {
            x: 500,
            y: 700,
            width: 600,
            height: 320,
        };
        let area = WorkArea {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
            scale_factor: 1.0,
        };
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 540.0, 48.0, area);
        assert!(x >= area.left && x + w <= area.right);
        assert!(
            y + h <= 700,
            "expected above crop top 700, got y={y}, h={h}"
        );
    }

    #[test]
    fn capsule_clamps_to_tiny_work_area_on_high_dpi() {
        let monitor = MonitorRect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        let crop = CropRect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        let area = WorkArea {
            left: 0,
            top: 0,
            right: 480,
            bottom: 320,
            scale_factor: 1.5,
        };
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 540.0, 48.0, area);
        assert!(x >= area.left && x + w <= area.right);
        assert!(y >= area.top && y + h <= area.bottom);
    }

    #[test]
    fn fps_presets_snap_to_nearest_r01_values() {
        assert_eq!(nearest_preset_fps(5), 5);
        assert_eq!(nearest_preset_fps(15), 16);
        assert_eq!(nearest_preset_fps(24), 24);
        assert_eq!(nearest_preset_fps(30), 30);
        assert_eq!(nearest_preset_fps(60), 60);
    }
}
