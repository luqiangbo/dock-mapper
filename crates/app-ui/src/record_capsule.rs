use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, RecordLaunchRequest, RecordOutputFormat, UserNoticeLevel, adaptive_mp4_bitrate_bps,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Icon, Selectable as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, Styled, Task, Window, WindowControlArea, div, px,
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

pub const RECORD_CAPSULE_LOGICAL_WIDTH: f32 = 460.0;
pub const RECORD_CAPSULE_LOGICAL_HEIGHT: f32 = 66.0;

pub const RECORD_FPS_PRESETS: &[u32] = &[60, 90, 120];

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
    /// 剪辑模式：结束自动进入简易视频剪辑器。
    Normal,
}

enum CapsulePhase {
    /// 已锁定录屏区域，显示 4 条预览红框。
    Armed {
        _preview_border: Option<BorderOverlay>,
    },
    /// 正在后台创建输出目录并启动录屏会话。
    Starting,
    /// 正在录制中。
    Recording {
        handle: RecorderHandle,
        active_elapsed: Duration,
        last_tick: Instant,
        paused: bool,
        normal_session_dir: Option<PathBuf>,
    },
    /// 正在后台落盘。
    Finalizing,
    /// 已保存或报错。
    Done {
        summary: String,
        detail: String,
        saved_path: Option<PathBuf>,
        is_error: bool,
    },
}

/// 精简区域录屏控制胶囊浮窗：
/// - 顶部内置无遮挡悬停提示栏（悬停任意按钮时在按钮顶部清晰显示说明，绝不遮挡按钮）；
/// - 帧率（60/90/120Hz）、录制光标、工具栏防捕获等默认参数收口至「截图设置 → 区域录屏」；
/// - 高对比实心高亮态，仅保留高频控制（格式、剪辑模式、双轨音频、录制、关闭）。
pub struct RecordCapsuleView {
    cat_pause: Option<platform_win32::desktop_pet::Suspension>,
    req: RecordLaunchRequest,
    services: AppServices,
    format: RecordOutputFormat,
    mode: RecordingWorkflowMode,
    fps: u32,
    include_cursor: bool,
    audio_cfg: AudioCaptureConfig,
    audio_avail: AudioDeviceAvailability,
    recoverable_session: Option<PathBuf>,
    hover_hint: Option<SharedString>,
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
        let exclude_toolbar = services.settings.load_settings().record_exclude_toolbar;
        if let Some(h) = hwnd {
            if let Err(err) = set_window_exclude_from_capture(h, exclude_toolbar) {
                tracing::debug!("应用录屏工具栏防捕获设置失败：{err}");
            }
        }
        let audio_avail = probe_audio_devices();
        let cache_root = services.storage.root.join("recordings_cache");
        let recoverable_session = find_recoverable_sessions(&cache_root).into_iter().last();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            cat_pause: Some(cat_pause),
            req: aligned_req,
            services,
            format,
            mode: RecordingWorkflowMode::Quick,
            fps,
            include_cursor,
            audio_cfg: AudioCaptureConfig::default(),
            audio_avail,
            recoverable_session,
            hover_hint: None,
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

    fn set_hint(&mut self, hint: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hover_hint != hint {
            self.hover_hint = hint;
            cx.notify();
        }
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
        self.hover_hint = None;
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
                "剪辑模式",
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
        let fps = nearest_preset_fps(self.fps);
        let include_cursor = self.include_cursor;
        let audio_cfg = self.audio_cfg;
        let monitor = self.req.monitor;
        let services = self.services.clone();

        services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "启动区域录屏：格式={fmt_label}，帧率={fps}Hz，音频=(sys={}, mic={})，选区=({}, {}, {}×{})",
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
                            "启动录屏失败（{fmt_label}, {}×{} @ {fps}Hz）：{err}",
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
        self.hover_hint = None;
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
        let rec_w = self.req.crop.width;
        let rec_h = self.req.crop.height;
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
                        if let Err(err) = services.storage.history.create_external_file(
                            &path, rec_w, rec_h, None, "录屏",
                        ) {
                            tracing::warn!("录屏写入历史记录失败：{err}");
                        } else {
                            services.live.bump_history();
                        }
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("区域录屏已保存：{full}"),
                        );
                        services.router.show_save_toast("录屏已保存".into(), path.clone());
                        view.phase = CapsulePhase::Done {
                            summary: format!("已保存：{name}"),
                            detail: format!("保存路径：{full}"),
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
            (CapsulePhase::Armed { .. } | CapsulePhase::Done { .. }, "escape") => {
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
        .unwrap_or(60)
}

impl Render for RecordCapsuleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let region_text = format!("{}×{}", self.req.crop.width, self.req.crop.height);
        let bitrate_mbps = self.bitrate_bps() as f32 / 1_000_000.0;
        let btn_neutral = hud_theme::button_variant(cx);
        let btn_active = hud_theme::active_button_variant(cx);
        let btn_ghost = hud_theme::ghost_button_variant(cx);
        let btn_danger = hud_theme::danger_button_variant(cx);

        let default_top_text: SharedString = match &self.phase {
            CapsulePhase::Armed { .. } => format!("{region_text} · {}Hz", self.fps).into(),
            CapsulePhase::Starting => "正在启动录屏…".into(),
            CapsulePhase::Recording {
                normal_session_dir, ..
            } => {
                let lbl = if normal_session_dir.is_some() {
                    "剪辑模式"
                } else {
                    self.format.label()
                };
                format!("{lbl} · {}Hz · {region_text}", self.fps).into()
            }
            CapsulePhase::Finalizing => "正在封装视频…".into(),
            CapsulePhase::Done { detail, .. } => detail.clone().into(),
        };
        let top_hint_text = self.hover_hint.clone().unwrap_or(default_top_text);
        let top_hint_is_hover = self.hover_hint.is_some();

        let drag_grip = h_flex()
            .px_1()
            .py_1()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .text_color(hud_theme::secondary_text())
            .window_control_area(WindowControlArea::Drag)
            .child(Icon::new(icon(ActionIcon::DragHandle)).xsmall());

        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(1.5))
                .color(hud_theme::separator())
        };

        let mut container = v_flex()
            .size_full()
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
            .on_key_down(cx.listener(Self::on_key_down))
            // 按钮顶部专属提示条：悬停任意图标时在顶部清晰展示，永不遮挡按钮
            .child(
                h_flex()
                    .w_full()
                    .h(px(16.0))
                    .items_center()
                    .px_1()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(if top_hint_is_hover {
                                hud_theme::text()
                            } else {
                                hud_theme::muted_text()
                            })
                            .child(top_hint_text),
                    ),
            );

        fn bind_hint(
            hint: &'static str,
            cx: &mut Context<RecordCapsuleView>,
        ) -> impl Fn(&bool, &mut Window, &mut gpui_kit::gpui::App) + 'static {
            cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hint(hovered.then(|| SharedString::from(hint)), cx);
            })
        }

        match &self.phase {
            CapsulePhase::Armed { .. } => {
                let is_mp4 = self.format == RecordOutputFormat::Mp4H264;
                let is_webp = self.format == RecordOutputFormat::AnimatedWebp;
                let is_gif = self.format == RecordOutputFormat::AnimatedGif;
                let is_normal = self.mode == RecordingWorkflowMode::Normal;
                let rec_session = self.recoverable_session.clone();
                let mp4_hint: SharedString =
                    format!("MP4 高清硬编（{}Hz · {bitrate_mbps:.1} Mbps）", self.fps).into();

                let mut row = h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(drag_grip)
                    .child(
                        Button::new("rec-fmt-mp4")
                            .with_size(Size::XSmall)
                            .compact()
                            .selected(!is_normal && is_mp4)
                            .custom(if !is_normal && is_mp4 {
                                btn_active
                            } else {
                                btn_neutral
                            })
                            .label("MP4")
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                this.set_hint(hovered.then(|| mp4_hint.clone()), cx);
                            }))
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
                            .selected(!is_normal && is_webp)
                            .custom(if !is_normal && is_webp {
                                btn_active
                            } else {
                                btn_neutral
                            })
                            .label("WebP")
                            .on_hover(bind_hint("无 FFmpeg 动态 WebP", cx))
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
                            .selected(!is_normal && is_gif)
                            .custom(if !is_normal && is_gif {
                                btn_active
                            } else {
                                btn_neutral
                            })
                            .label("GIF")
                            .on_hover(bind_hint("纯 Rust GIF 动图", cx))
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
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .selected(is_normal)
                            .custom(if is_normal { btn_active } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::Film)).size(px(14.0)))
                            .on_hover(bind_hint(
                                if is_normal {
                                    "剪辑模式：已开启（录完进入简易剪辑器）"
                                } else {
                                    "切换为剪辑模式（支持分割、删除片段与调音）"
                                },
                                cx,
                            ))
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
                        Button::new("rec-sys-audio")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .selected(self.audio_cfg.capture_system)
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
                            .on_hover(bind_hint(
                                if self.audio_cfg.capture_system {
                                    "系统声音内录：已开启"
                                } else {
                                    "系统声音内录：已关闭（点击开启）"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_system_audio(cx))),
                    )
                    .child(
                        Button::new("rec-mic-audio")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .selected(self.audio_cfg.capture_mic)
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
                            .on_hover(bind_hint(
                                if self.audio_cfg.capture_mic {
                                    "麦克风录音：已开启"
                                } else {
                                    "麦克风录音：已关闭（点击开启）"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_mic_audio(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .window_control_area(WindowControlArea::Drag),
                    );

                if let Some(sess_dir) = rec_session {
                    row = row.child(
                        Button::new("rec-recover")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .selected(true)
                            .custom(btn_danger)
                            .icon(Icon::new(icon(ActionIcon::Retry)).size(px(13.0)))
                            .on_hover(bind_hint("恢复上次意外中断的剪辑录制", cx))
                            .on_click(cx.listener(move |this, _, window, _| {
                                this.services.router.open_record_replay(sess_dir.clone());
                                this.cancel_preparation();
                                window.remove_window();
                            })),
                    );
                }

                row = row
                    .child(
                        Button::new("rec-start")
                            .with_size(Size::XSmall)
                            .compact()
                            .selected(true)
                            .custom(btn_danger)
                            .icon(icon(ActionIcon::Record))
                            .label("录制")
                            .on_hover(bind_hint("立即开始录制", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_recording_now(cx);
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
                            .on_hover(bind_hint("取消录屏 (Esc)", cx))
                            .on_click(cx.listener(|this, _, window, _| {
                                this.cancel_preparation();
                                window.remove_window();
                            })),
                    );

                container = container.child(row);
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
                                .child("正在准备硬件编码与音频管线…"),
                        ),
                );
            }
            CapsulePhase::Recording {
                active_elapsed,
                paused,
                ..
            } => {
                let is_paused = *paused;
                let elapsed_str = Self::format_elapsed(*active_elapsed);
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_1p5()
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
                                .window_control_area(WindowControlArea::Drag),
                        )
                        .child(
                            Button::new("rec-restart")
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(26.0))
                                .h(px(24.0))
                                .p_0()
                                .rounded(px(6.0))
                                .custom(btn_ghost)
                                .icon(Icon::new(icon(ActionIcon::Retry)).size(px(13.0)))
                                .on_hover(bind_hint("放弃当前录制并重新录制", cx))
                                .on_click(cx.listener(|this, _, _, cx| this.restart_recording(cx))),
                        )
                        .child(
                            Button::new("rec-pause")
                                .with_size(Size::XSmall)
                                .compact()
                                .selected(is_paused)
                                .custom(if is_paused { btn_active } else { btn_neutral })
                                .icon(icon(if is_paused {
                                    ActionIcon::Resume
                                } else {
                                    ActionIcon::Pause
                                }))
                                .label(if is_paused { "继续" } else { "暂停" })
                                .on_hover(bind_hint("暂停 / 继续 (Space)", cx))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                        )
                        .child(
                            Button::new("rec-stop")
                                .with_size(Size::XSmall)
                                .compact()
                                .selected(true)
                                .custom(btn_danger)
                                .icon(icon(ActionIcon::Stop))
                                .label("停止")
                                .on_hover(bind_hint("停止录制并保存", cx))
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
                saved_path,
                is_error,
                ..
            } => {
                let status_color = if *is_error {
                    hud_theme::danger()
                } else {
                    hud_theme::success()
                };
                let summary_text = summary.clone();
                let saved_open = saved_path.clone();
                let is_err = *is_error;

                let mut row = h_flex()
                    .w_full()
                    .gap_1p5()
                    .items_center()
                    .child(drag_grip)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(status_color)
                            .child(summary_text),
                    );

                if is_err {
                    row = row.child(
                        Button::new("rec-retry")
                            .with_size(Size::XSmall)
                            .compact()
                            .selected(true)
                            .custom(btn_active)
                            .icon(icon(ActionIcon::Retry))
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                } else {
                    if let Some(path) = saved_open {
                        row = row.child(
                            Button::new("rec-open-folder")
                                .with_size(Size::XSmall)
                                .compact()
                                .selected(true)
                                .custom(btn_active)
                                .icon(icon(ActionIcon::FolderOpen))
                                .label("打开位置")
                                .on_hover(bind_hint("在资源管理器中精准定位并选中该视频文件", cx))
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
                            .on_hover(bind_hint("返回准备态重新录制", cx))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                }

                row = row.child(
                    Button::new("rec-close")
                        .with_size(Size::XSmall)
                        .compact()
                        .w(px(24.0))
                        .h(px(24.0))
                        .p_0()
                        .rounded(px(6.0))
                        .custom(btn_ghost)
                        .icon(Icon::new(icon(ActionIcon::Close)).size(px(13.0)))
                        .on_hover(bind_hint("关闭胶囊 (Esc)", cx))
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
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 460.0, 66.0, area);
        assert_eq!((w, h), (460, 66));
        assert!(y >= 600, "expected below crop bottom 600, got y={y}");
        assert_eq!(x, 470);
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
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 460.0, 66.0, area);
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
        let (x, y, w, h) = compute_record_capsule_rect(monitor, crop, 460.0, 66.0, area);
        assert!(x >= area.left && x + w <= area.right);
        assert!(y >= area.top && y + h <= area.bottom);
    }

    #[test]
    fn fps_presets_snap_to_nearest_r01_values() {
        assert_eq!(nearest_preset_fps(30), 60);
        assert_eq!(nearest_preset_fps(60), 60);
        assert_eq!(nearest_preset_fps(85), 90);
        assert_eq!(nearest_preset_fps(90), 90);
        assert_eq!(nearest_preset_fps(120), 120);
    }
}
