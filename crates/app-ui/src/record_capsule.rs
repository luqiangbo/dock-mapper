use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, RecordLaunchRequest, RecordOutputFormat, UserNoticeLevel, adaptive_mp4_bitrate_bps,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyledExt as _, h_flex,
};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Task, Window, WindowControlArea,
    div, prelude::FluentBuilder as _, px,
};
use platform_win32::window_style::{WorkArea, clamp_popup_rect, set_window_exclude_from_capture};
use recorder::border_window::BorderOverlay;
use recorder::wasapi_audio::{AudioCaptureConfig, AudioDeviceAvailability, probe_audio_devices};
use recorder::{
    CropRect, MonitorRect, RecordConfig, RecordFormat, RecorderHandle, start_recording_on_monitor,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const RECORD_CAPSULE_LOGICAL_WIDTH: f32 = 304.0;
pub const RECORD_CAPSULE_LOGICAL_HEIGHT: f32 = 64.0;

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

enum CapsulePhase {
    /// 已锁定录屏区域，显示 4 条预览黄框。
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
/// - 固定尺寸 `304×64`，全程不改窗、无白闪；
/// - 顶部内置无遮挡悬停提示栏，按钮行纯图标展示（MP4 / WebP / GIF 格式切换、双轨音频、录制、关闭）。
pub struct RecordCapsuleView {
    cat_pause: Option<platform_win32::desktop_pet::Suspension>,
    req: RecordLaunchRequest,
    services: AppServices,
    format: RecordOutputFormat,
    fps: u32,
    include_cursor: bool,
    audio_cfg: AudioCaptureConfig,
    audio_avail: AudioDeviceAvailability,
    meter: Option<Task<()>>,
    hover_hint: Option<SharedString>,
    hovered: bool,
    countdown: u8,
    remaining: u8,
    peaks: [f32; 2],
    confirm_restart: bool,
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
        let fps = match format {
            RecordOutputFormat::Mp4H264 => nearest_preset_fps(req.fps),
            RecordOutputFormat::AnimatedWebp => req.fps.clamp(15, 60),
            RecordOutputFormat::AnimatedGif => req.fps.clamp(10, 24),
        };
        let countdown = req.countdown_secs;
        let include_cursor = req.include_cursor;
        let aligned_req = RecordLaunchRequest {
            crop: aligned,
            ..req
        };
        let exclude_toolbar = services.settings.load_settings().record_exclude_toolbar;
        if let Some(h) = hwnd {
            platform_win32::window_style::round_capture_tool(h);
            if let Err(err) = set_window_exclude_from_capture(h, exclude_toolbar) {
                tracing::debug!("应用录屏工具栏防捕获设置失败：{err}");
            }
        }
        let audio_avail = probe_audio_devices();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            cat_pause: Some(cat_pause),
            req: aligned_req,
            services,
            format,
            fps,
            include_cursor,
            audio_cfg: AudioCaptureConfig::default(),
            audio_avail,
            meter: None,
            hover_hint: None,
            hovered: false,
            countdown,
            remaining: 0,
            peaks: [0.; 2],
            confirm_restart: false,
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
        let base = adaptive_mp4_bitrate_bps(self.req.crop.width, self.req.crop.height, self.fps);
        (base as f32 * (self.req.quality / 80.).clamp(0.55, 1.25)) as u32
    }

    fn set_hint(&mut self, hint: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hover_hint != hint {
            self.hover_hint = hint;
            cx.notify();
        }
    }

    fn select_format(&mut self, fmt: RecordOutputFormat, cx: &mut Context<Self>) {
        if self.format == fmt {
            return;
        }
        self.format = fmt;
        let cfg = self.services.settings.load_settings();
        let profile = match fmt {
            RecordOutputFormat::Mp4H264 => cfg.record_mp4,
            RecordOutputFormat::AnimatedWebp => cfg.record_webp,
            RecordOutputFormat::AnimatedGif => cfg.record_gif,
        };
        self.fps = match fmt {
            RecordOutputFormat::Mp4H264 => nearest_preset_fps(profile.fps),
            RecordOutputFormat::AnimatedWebp => profile.fps.clamp(15, 60),
            RecordOutputFormat::AnimatedGif => profile.fps.clamp(10, 24),
        };
        self.req.quality = profile.quality;
        self.countdown = profile.countdown_secs;
        self.monitor_inputs(cx);
        cx.notify();
    }

    // 仅用户显式启用的设备参与试音，电平采样不写入录制文件。
    fn monitor_inputs(&mut self, cx: &mut Context<Self>) {
        self.meter = None;
        self.peaks = [0.; 2];
        if self.format != RecordOutputFormat::Mp4H264 {
            return;
        }
        let enabled=[self.audio_cfg.capture_system,self.audio_cfg.capture_mic];
        if !enabled.contains(&true){return}
        self.meter=Some(cx.spawn(async move|this,cx|{
            let tracks=cx.background_executor().spawn(async move{
                std::array::from_fn::<_,2,_>(|i|{
                    if !enabled[i]{return None}
                    match recorder::wasapi_audio::WasapiTrackHandle::start(i==0,std::sync::Arc::default()){
                        Ok(track)=>Some(track),
                        Err(e)=>{tracing::warn!(%e,"音频试音失败");None}
                    }
                })
            }).await;
            if enabled.iter().zip(&tracks).any(|(on,t)|*on&&t.is_none()){
                if this.update(cx,|v,_|v.services.router.notify_user(UserNoticeLevel::Warning,"部分音频设备无法试音，请检查设备或权限".into())).is_err(){return}
            }
            loop{
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let peaks=tracks.each_ref().map(|t|t.as_ref().map(|track|{
                    let peak=track.drain_samples().into_iter().map(i16::unsigned_abs).max().unwrap_or(0);
                    (peak as f32/32768.).sqrt()
                }).unwrap_or(0.));
                if this.update(cx,|v,cx|{if v.peaks!=peaks{v.peaks=peaks;cx.notify();}}).is_err(){break}
            }
        }));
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
        self.monitor_inputs(cx);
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
        self.monitor_inputs(cx);
        cx.notify();
    }

    fn start_recording_now(&mut self, cx: &mut Context<Self>) {
        if self.remaining != 0 || !matches!(self.phase, CapsulePhase::Armed { .. }) {
            return;
        }
        if self.countdown == 0 {
            self.begin(cx);
            return;
        }
        self.remaining = self.countdown;
        cx.notify();
        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if !this
                    .update(cx, |v, cx| {
                        if v.remaining == 0 {
                            return false;
                        }
                        v.remaining -= 1;
                        if v.remaining == 0 {
                            v.begin(cx);
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
    }

    fn cancel_countdown(&mut self, cx: &mut Context<Self>) {
        self.remaining = 0;
        self._ticker = None;
        cx.notify();
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        self.meter=None;self.peaks=[0.;2];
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

        let output_dir = self.req.save_dir.clone();
        let naming = self.services.current_file_naming_pattern();
        let filename = storage::config::ensure_unique_output_path(
            &output_dir,
            naming,
            self.format.extension(),
        )
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| storage::config::generate_filename(naming, self.format.extension()));
        let record_format = match self.format {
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
        let target_path = output_dir.join(filename);
        let fmt_label = self.format.label();

        let crop = self.req.crop;
        let fps = if self.format == RecordOutputFormat::Mp4H264 {
            nearest_preset_fps(self.fps)
        } else {
            self.fps
        };
        let include_cursor = self.include_cursor;
        let mut audio_cfg = self.audio_cfg;
        if self.format != RecordOutputFormat::Mp4H264 {
            audio_cfg.capture_system = false;
            audio_cfg.capture_mic = false;
        }
        self.hover_hint = None;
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
                        if (audio_cfg.capture_system&&!handle.track_live(false))||(audio_cfg.capture_mic&&!handle.track_live(true)){
                            services.router.notify_user(UserNoticeLevel::Warning,"部分音轨未启动，请检查录制条上的音轨图标".into());
                        }
                        view.audio_cfg.capture_system = handle.track_live(false);
                        view.audio_cfg.capture_mic = handle.track_live(true);
                        view.phase = CapsulePhase::Recording {
                            handle,
                            active_elapsed: Duration::ZERO,
                            last_tick: Instant::now(),
                            paused: false,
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
        if !self.confirm_restart {
            return;
        }
        self.confirm_restart = false;
        self.hover_hint = None;
        self._ticker = None;
        let old = std::mem::replace(
            &mut self.phase,
            CapsulePhase::Armed {
                _preview_border: None,
            },
        );
        if let CapsulePhase::Recording { handle, .. } = old {
            std::thread::spawn(move || {
                if let Ok(path) = handle.stop_and_finish() {
                    if path.is_dir() {
                        let _ = std::fs::remove_dir_all(&path);
                    } else {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            });
        }
        self.retry_arm(cx);
    }

    fn retry_arm(&mut self, cx: &mut Context<Self>) {
        let preview_border = Self::create_preview_border(&self.req);
        self.hover_hint = None;
        self.monitor_inputs(cx);
        self.phase = CapsulePhase::Armed {
            _preview_border: preview_border,
        };
        cx.notify();
    }

    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if let CapsulePhase::Recording {
                            handle,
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
                            view.peaks = [handle.take_peak(false), handle.take_peak(true)];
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
        self.confirm_restart = false;
        self.hover_hint = None;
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
        self.confirm_restart = false;
        self.hover_hint = None;
        let old = std::mem::replace(&mut self.phase, CapsulePhase::Finalizing);
        self._ticker = None;
        let CapsulePhase::Recording {
            handle,
            active_elapsed,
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
            let _ = this.update_in(cx, |view, _window, cx| {
                view.cat_pause = None;
                match result {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("录屏文件")
                            .to_string();
                        let full = path.display().to_string();
                        if let Err(err) = services
                            .storage
                            .history
                            .create_external_file(&path, rec_w, rec_h, None, "录屏")
                        {
                            tracing::warn!("录屏写入历史记录失败：{err}");
                        } else {
                            services.live.bump_history();
                        }
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("区域录屏已保存：{full}"),
                        );
                        services
                            .router
                            .show_save_toast("录屏已保存".into(), path.clone());
                        view.phase = CapsulePhase::Done {
                            summary: format!("已保存：{name}"),
                            detail: format!(
                                "{}    ·    {rec_w} × {rec_h}    ·    {:.1} MB",
                                Self::format_elapsed(active_elapsed),
                                path.metadata().map(|m| m.len()).unwrap_or(0) as f64 / 1e6
                            ),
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
        self.meter=None;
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
        if ev.is_held || ev.keystroke.modifiers.control || ev.keystroke.modifiers.alt {
            return;
        }
        if ev.keystroke.key == "escape" && self.remaining > 0 && !self.confirm_restart {
            self.cancel_countdown(cx);
            cx.stop_propagation();
            return;
        }
        match (&self.phase, ev.keystroke.key.as_str()) {
            (CapsulePhase::Armed { .. }, "enter") => {
                cx.stop_propagation();
                self.start_recording_now(cx);
            }
            (CapsulePhase::Recording { .. }, "escape") if self.confirm_restart => {
                cx.stop_propagation();
                self.confirm_restart = false;
                cx.notify();
            }
            (CapsulePhase::Recording { .. }, "enter") => {
                cx.stop_propagation();
                self.stop_and_save(window, cx);
            }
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
        if secs >= 3600 {
            format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
        } else {
            format!("{:02}:{:02}", secs / 60, secs % 60)
        }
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
        let prepared = matches!(self.phase, CapsulePhase::Armed { .. });
        let region_text = format!("{}×{}", self.req.crop.width, self.req.crop.height);
        let bitrate_mbps = self.bitrate_bps() as f32 / 1_000_000.0;
        let (
            panel_bg,
            theme_border,
            theme_fg,
            theme_muted,
            theme_green,
            theme_warning,
            theme_danger,
            theme_primary,
        ) = {
            let t = cx.theme();
            (
                t.popover,
                t.border,
                t.foreground,
                t.muted_foreground,
                t.green,
                t.warning,
                t.danger,
                t.primary,
            )
        };

        let (phase_label, tint) = match &self.phase {
            CapsulePhase::Armed { .. } => ("准备录制", theme_green),
            CapsulePhase::Starting => ("启动中", theme_primary),
            CapsulePhase::Recording { paused: true, .. } => ("已暂停", theme_warning),
            CapsulePhase::Recording { .. } => ("录制中", theme_danger),
            CapsulePhase::Finalizing => ("保存中", theme_primary),
            CapsulePhase::Done { is_error: true, .. } => ("录制失败", theme_danger),
            CapsulePhase::Done { .. } => ("已保存", theme_green),
        };
        let top_hint_text: SharedString = if self.confirm_restart {
            "重录将丢弃当前视频 · Esc 取消".into()
        } else if let Some(hint) = &self.hover_hint {
            hint.clone()
        } else if let CapsulePhase::Done { detail, .. } = &self.phase {
            detail.clone().into()
        } else {
            let cd = if self.countdown > 0 {
                format!(" · {}s", self.countdown)
            } else {
                String::new()
            };
            let extra = if self.format == RecordOutputFormat::Mp4H264 {
                format!("MP4 {bitrate_mbps:.1}Mbps{cd}")
            } else {
                format!("{}{cd}", self.format.label())
            };
            format!("{region_text} · {}fps · {extra}", self.fps).into()
        };
        let top_hint_is_hover = self.hover_hint.is_some() || self.confirm_restart;

        let sep_color = theme_border;
        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(1.5))
                .color(sep_color)
        };

        let btn_sz = px(hud_theme::HUD_BTN_SIZE);
        let icon_sz = px(hud_theme::HUD_ICON_SIZE);
        let btn_r = crate::themes::tokens::small_radius(cx);
        let mut container = hud_theme::tool_panel(cx)
            .px(px(8.0))
            .py(px(7.0))
            .gap(px(5.0))
            .justify_between()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(16.0))
                    .items_center()
                    .gap(px(6.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().size(px(6.)).rounded_full().bg(tint))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_semibold()
                            .text_color(tint)
                            .child(phase_label),
                    )
                    .child(make_sep())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(if top_hint_is_hover {
                                theme_fg
                            } else {
                                theme_muted
                            })
                            .child(top_hint_text),
                    )
                    .when(prepared && self.meter.is_some(), |mut row| {
                        for (i, peak) in self.peaks.iter().enumerate() {
                            if [self.audio_cfg.capture_system, self.audio_cfg.capture_mic][i] {
                                row = row
                                    .child(
                                        Icon::new(icon(if i == 0 {
                                            ActionIcon::VolumeOn
                                        } else {
                                            ActionIcon::MicOn
                                        }))
                                        .size(px(10.5)),
                                    )
                                    .child(
                                        div()
                                            .w(px(22.))
                                            .h(px(4.))
                                            .rounded_full()
                                            .bg(theme_border)
                                            .child(
                                                div()
                                                    .rounded_full()
                                                    .h_full()
                                                    .w(px(22. * peak))
                                                    .bg(theme_green),
                                            ),
                                    );
                            }
                        }
                        row
                    }),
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
                let format_idx = match self.format {
                    RecordOutputFormat::Mp4H264 => 0,
                    RecordOutputFormat::AnimatedWebp => 1,
                    RecordOutputFormat::AnimatedGif => 2,
                };
                let audio_supported = is_mp4;
                if self.remaining > 0 {
                    container = container.child(
                        h_flex()
                            .flex_shrink_0()
                            .h(px(26.0))
                            .gap_1p5()
                            .items_center()
                            .child(
                                Icon::new(icon(ActionIcon::Timer))
                                    .size(px(13.0))
                                    .text_color(theme_warning),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.5))
                                    .font_semibold()
                                    .child(format!("{} 秒后开始录制", self.remaining)),
                            )
                            .child(
                                Button::new("cancel-timer").cursor_pointer()
                                    .xsmall()
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::Close)).size(icon_sz))
                                    .on_hover(bind_hint("取消倒计时 (Esc)", cx))
                                    .on_click(cx.listener(|v, _, _, cx| v.cancel_countdown(cx))),
                            ),
                    );
                    return hud_theme::tool_window(panel_bg, container);
                }
                let row = h_flex()
                    .flex_shrink_0()
                    .h(px(26.0))
                    .w_full()
                    .gap(px(4.))
                    .items_center()
                    .child(
                        crate::components::antd::segmented::Segmented::new("rec-fmt")
                            .small()
                            .options(["MP4", "WebP", "GIF"])
                            .selected(format_idx)
                            .on_change(cx.listener(|v, idx: &usize, _, cx| {
                                let next = match *idx {
                                    1 => RecordOutputFormat::AnimatedWebp,
                                    2 => RecordOutputFormat::AnimatedGif,
                                    _ => RecordOutputFormat::Mp4H264,
                                };
                                v.select_format(next, cx);
                            })),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("rec-sys-audio").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .disabled(!audio_supported)
                            .map(|b| {
                                if audio_supported && self.audio_cfg.capture_system {
                                    b.primary()
                                } else {
                                    b.ghost()
                                }
                            })
                            .icon(
                                Icon::new(icon(
                                    if audio_supported && self.audio_cfg.capture_system {
                                        ActionIcon::VolumeOn
                                    } else {
                                        ActionIcon::VolumeOff
                                    },
                                ))
                                .size(icon_sz),
                            )
                            .on_hover(bind_hint(
                                if !audio_supported {
                                    "当前动图格式不支持录音（切回 MP4 可录双轨音频）"
                                } else if self.audio_cfg.capture_system {
                                    "系统声音内录：已开启"
                                } else {
                                    "系统声音内录：已关闭（点击开启）"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_system_audio(cx))),
                    )
                    .child(
                        Button::new("rec-mic-audio").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .disabled(!audio_supported)
                            .map(|b| {
                                if audio_supported && self.audio_cfg.capture_mic {
                                    b.primary()
                                } else {
                                    b.ghost()
                                }
                            })
                            .icon(
                                Icon::new(icon(if audio_supported && self.audio_cfg.capture_mic {
                                    ActionIcon::MicOn
                                } else {
                                    ActionIcon::MicOff
                                }))
                                .size(icon_sz),
                            )
                            .on_hover(bind_hint(
                                if !audio_supported {
                                    "当前动图格式不支持录音（切回 MP4 可录双轨音频）"
                                } else if self.audio_cfg.capture_mic {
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
                    )
                    .child(
                        Button::new("rec-start").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .danger()
                            .icon(Icon::new(icon(ActionIcon::RecordStart)).size(icon_sz))
                            .on_hover(bind_hint("开始录制 · Enter（帧率/画质/倒计时在截图设置配置）", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_recording_now(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-cancel").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .ghost()
                            .icon(Icon::new(icon(ActionIcon::Close)).size(icon_sz))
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
                        .child(Spinner::new().xsmall().color(theme_fg))
                        .child(
                            div()
                                .flex_1()
                                .text_color(theme_muted)
                                .child("正在准备录制…"),
                        ),
                );
            }
            CapsulePhase::Recording {
                handle,
                active_elapsed,
                paused,
                ..
            } => {
                let paused = *paused;
                if self.confirm_restart {
                    container = container.child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.0))
                                    .text_color(theme_danger)
                                    .child("丢弃本次录制并重录？"),
                            )
                            .child(
                                Button::new("restart-ok").cursor_pointer()
                                    .xsmall()
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .danger()
                                    .icon(Icon::new(icon(ActionIcon::Check)).size(icon_sz))
                                    .on_hover(bind_hint("确认丢弃当前录制并重录", cx))
                                    .on_click(cx.listener(|v, _, _, cx| v.restart_recording(cx))),
                            )
                            .child(
                                Button::new("restart-cancel").cursor_pointer()
                                    .xsmall()
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::Close)).size(icon_sz))
                                    .on_hover(bind_hint("取消重录 (Esc)", cx))
                                    .on_click(cx.listener(|v, _, _, cx| {
                                        v.confirm_restart = false;
                                        cx.notify();
                                    })),
                            ),
                    );
                    return hud_theme::tool_window(panel_bg, container);
                }
                let pulse = if paused {
                    1.
                } else {
                    0.75 + 0.25 * (active_elapsed.as_secs_f32() * 4.).cos()
                };
                let mut row = h_flex()
                    .w_full()
                    .gap(px(4.))
                    .items_center()
                    .id("live-controls")
                    .opacity(if self.hovered || paused { 1. } else { 0.86 })
                    .on_hover(cx.listener(|v, on: &bool, _, cx| {
                        v.hovered = *on;
                        cx.notify();
                    }))
                    .child(div().size(px(7.)).rounded_full().bg(tint).opacity(pulse))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(14.))
                            .font_semibold()
                            .text_color(if paused {
                                theme_warning
                            } else {
                                theme_fg
                            })
                            .child(Self::format_elapsed(*active_elapsed)),
                    );
                for mic in [false, true] {
                    if !handle.track_live(mic) {
                        continue;
                    }
                    let on = if mic {
                        self.audio_cfg.capture_mic
                    } else {
                        self.audio_cfg.capture_system
                    };
                    let peak = if paused || !on {
                        0.
                    } else {
                        self.peaks[mic as usize]
                    };
                    let ic = match (mic, on) {
                        (true, true) => ActionIcon::MicOn,
                        (true, false) => ActionIcon::MicOff,
                        (false, true) => ActionIcon::VolumeOn,
                        _ => ActionIcon::VolumeOff,
                    };
                    row = row
                        .child(
                            Button::new(if mic { "live-mic" } else { "live-system" }).cursor_pointer()
                                .xsmall()
                                .compact()
                                .w(btn_sz)
                                .h(btn_sz)
                                .p_0()
                                .rounded(btn_r)
                                .map(|b| if on { b.primary() } else { b.ghost() })
                                .icon(Icon::new(icon(ic)).size(icon_sz))
                                .on_hover(bind_hint(
                                    if mic {
                                        "麦克风静音 / 恢复"
                                    } else {
                                        "系统音静音 / 恢复"
                                    },
                                    cx,
                                ))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if let CapsulePhase::Recording { handle, .. } = &v.phase {
                                        let enabled = if mic {
                                            &mut v.audio_cfg.capture_mic
                                        } else {
                                            &mut v.audio_cfg.capture_system
                                        };
                                        *enabled = !*enabled;
                                        handle.mute_track(mic, !*enabled);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .w(px(3.))
                                .h(px(14.))
                                .flex()
                                .flex_col()
                                .justify_end()
                                .rounded_full()
                                .bg(theme_border)
                                .child(
                                    div()
                                        .w_full()
                                        .rounded_full()
                                        .bg(theme_green)
                                        .h(px(peak * 14.)),
                                ),
                        );
                }
                row = row
                    .child(div().flex_1().window_control_area(WindowControlArea::Drag))
                    .child(
                        Button::new("pause").cursor_pointer()
                            .xsmall()
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .map(|b| if paused { b.primary() } else { b.ghost() })
                            .icon(
                                Icon::new(icon(if paused {
                                    ActionIcon::Resume
                                } else {
                                    ActionIcon::Pause
                                }))
                                .size(icon_sz),
                            )
                            .on_hover(bind_hint(
                                if paused {
                                    "继续录制 (Space)"
                                } else {
                                    "暂停录制 (Space)"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_pause(cx))),
                    )
                    .child(
                        Button::new("finish").cursor_pointer()
                            .xsmall()
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .danger()
                            .icon(Icon::new(icon(ActionIcon::Stop)).size(icon_sz))
                            .on_hover(bind_hint("停止并保存 (Enter)", cx))
                            .on_click(cx.listener(|v, _, w, cx| v.stop_and_save(w, cx))),
                    )
                    .child(
                        Button::new("restart-req").cursor_pointer()
                            .xsmall()
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .ghost()
                            .icon(Icon::new(icon(ActionIcon::Retry)).size(icon_sz))
                            .on_hover(bind_hint("放弃当前录制并重录", cx))
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.confirm_restart = true;
                                cx.notify();
                            })),
                    );
                container = container.child(row);
            }
            CapsulePhase::Finalizing => {
                container = container.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(Spinner::new().xsmall().color(theme_fg))
                        .child(
                            div()
                                .flex_1()
                                .text_color(theme_muted)
                                .child("正在完成录制，请稍候…"),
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
                    theme_danger
                } else {
                    theme_green
                };
                let summary_text = summary.clone();
                let saved_open = saved_path.clone();
                let is_err = *is_error;

                let mut row = h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(status_color)
                            .child(summary_text),
                    );

                if is_err {
                    row = row.child(
                        Button::new("rec-retry").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .primary()
                            .icon(Icon::new(icon(ActionIcon::Retry)).size(icon_sz))
                            .on_hover(bind_hint("返回准备态重试录制", cx))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                } else {
                    if let Some(path) = saved_open {
                        let play = path.clone();
                        let copy = path.clone();
                        row = row
                            .child(
                                Button::new("play").cursor_pointer()
                                    .xsmall()
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .primary()
                                    .icon(Icon::new(icon(ActionIcon::Resume)).size(icon_sz))
                                    .on_hover(bind_hint("用默认播放器打开视频", cx))
                                    .on_click(move |_, _, cx| cx.open_with_system(&play)),
                            )
                            .child(
                                Button::new("copy").cursor_pointer()
                                    .xsmall()
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::Copy)).size(icon_sz))
                                    .on_hover(bind_hint("复制视频文件到剪贴板", cx))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        let msg =
                                            match platform_win32::capture::clipboard::write_files(
                                                std::slice::from_ref(&copy),
                                            ) {
                                                Ok(()) => "已复制文件".to_string(),
                                                Err(e) => format!("复制失败：{e}"),
                                            };
                                        if let CapsulePhase::Done { summary, .. } = &mut v.phase {
                                            *summary = msg;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("rec-open-folder").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(btn_sz)
                                    .h(btn_sz)
                                    .p_0()
                                    .rounded(btn_r)
                                    .ghost()
                                    .icon(Icon::new(icon(ActionIcon::FolderOpen)).size(icon_sz))
                                    .on_hover(bind_hint(
                                        "在资源管理器中定位并选中该视频文件",
                                        cx,
                                    ))
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        this.open_saved_location(path.clone());
                                    })),
                            );
                    }
                    row = row.child(
                        Button::new("rec-again").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(btn_sz)
                            .h(btn_sz)
                            .p_0()
                            .rounded(btn_r)
                            .ghost()
                            .icon(Icon::new(icon(ActionIcon::Retry)).size(icon_sz))
                            .on_hover(bind_hint("返回准备态重新录制", cx))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_arm(cx))),
                    );
                }

                row = row.child(
                    Button::new("rec-close").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(btn_sz)
                        .h(btn_sz)
                        .p_0()
                        .rounded(btn_r)
                        .ghost()
                        .icon(Icon::new(icon(ActionIcon::Close)).size(icon_sz))
                        .on_hover(bind_hint("关闭胶囊 (Esc)", cx))
                        .on_click(|_, window, _| window.remove_window()),
                );
                container = container.child(row);
            }
        }

        hud_theme::tool_window(panel_bg, container)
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
    fn elapsed_time_displays_hours_without_wrapping() {
        assert_eq!(
            RecordCapsuleView::format_elapsed(Duration::from_secs(59)),
            "00:59"
        );
        assert_eq!(
            RecordCapsuleView::format_elapsed(Duration::from_secs(3601)),
            "01:00:01"
        );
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
