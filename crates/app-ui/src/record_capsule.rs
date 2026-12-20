use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, RecordLaunchRequest, RecordOutputFormat, UserNoticeLevel, adaptive_mp4_bitrate_bps,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Icon, Sizable as _, Size, StyledExt as _, h_flex};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, Styled, Task, Window, WindowControlArea, div, px,
};
use platform_win32::window_style::{WorkArea, clamp_popup_rect};
use recorder::border_window::BorderOverlay;
use recorder::{
    CropRect, MonitorRect, RecordConfig, RecordFormat, RecorderHandle, start_recording_on_monitor,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const RECORD_CAPSULE_LOGICAL_WIDTH: f32 = 540.0;
pub const RECORD_CAPSULE_LOGICAL_HEIGHT: f32 = 48.0;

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
            // 优先贴近选区下方居中
            (center_x, crop_bottom.saturating_add(gap))
        } else if crop_top.saturating_sub(gap).saturating_sub(eff_h) >= area.top + margin {
            // 其次贴近选区上方居中
            (center_x, crop_top.saturating_sub(gap).saturating_sub(eff_h))
        } else if crop_right.saturating_add(gap).saturating_add(eff_w) <= area.right - margin {
            // 选区右侧外
            (crop_right.saturating_add(gap), crop_top.clamp(min_y, max_y))
        } else if crop_left.saturating_sub(gap).saturating_sub(eff_w) >= area.left + margin {
            // 选区左侧外
            (
                crop_left.saturating_sub(gap).saturating_sub(eff_w),
                crop_top.clamp(min_y, max_y),
            )
        } else {
            // 全屏选区兜底：工作区顶部居中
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
    /// 已锁定录屏区域，显示 4 条预览红框，可在开始前切换 MP4/WebP。
    Armed {
        _preview_border: Option<BorderOverlay>,
    },
    /// 正在后台创建输出目录并启动硬件/WebP 录屏会话。
    Starting,
    /// 正在录制中（`RecorderHandle` 内部维护 4 条外框与编码线程）。
    Recording {
        handle: RecorderHandle,
        active_elapsed: Duration,
        last_tick: Instant,
        paused: bool,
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

/// 极简区域录屏控制胶囊浮窗：
/// - 独立高对比深色 HUD 配色（不受主窗浅/深主题影响）；
/// - 计时等宽数字、拖拽把手、Spinner 忙碌态、键盘快捷键（Esc 取消 / Space 暂停继续）；
/// - 启动与编码全后台化，失败提供重试，完成提供打开文件位置与复制路径。
pub struct RecordCapsuleView {
    req: RecordLaunchRequest,
    services: AppServices,
    format: RecordOutputFormat,
    phase: CapsulePhase,
    focus_handle: FocusHandle,
    _ticker: Option<Task<()>>,
}

impl RecordCapsuleView {
    pub fn new(
        req: RecordLaunchRequest,
        preview_border: Option<BorderOverlay>,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let aligned = req.crop.aligned_even();
        let format = req.format;
        let aligned_req = RecordLaunchRequest {
            crop: aligned,
            ..req
        };
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            req: aligned_req,
            services,
            format,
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
        adaptive_mp4_bitrate_bps(self.req.crop.width, self.req.crop.height, self.req.fps)
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        // 先释放 Armed 阶段的预览边框，避免与录制线程的 4 条边框重叠。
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
        let format = match self.format {
            RecordOutputFormat::Mp4H264 => RecordFormat::Mp4H264 {
                bitrate_bps: self.bitrate_bps(),
            },
            RecordOutputFormat::AnimatedWebp => RecordFormat::AnimatedWebp {
                quality: self.req.quality.clamp(10.0, 100.0),
            },
        };
        let crop = self.req.crop;
        let fps = self.req.fps.max(10);
        let include_cursor = self.req.include_cursor;
        let monitor = self.req.monitor;
        let services = self.services.clone();
        let fmt_label = self.format.label();

        services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "启动区域录屏：格式={fmt_label}，帧率={fps}fps，选区=({}, {}, {}×{})，显示器=({}, {}, {}×{})，目录={}",
                crop.x,
                crop.y,
                crop.width,
                crop.height,
                monitor.x,
                monitor.y,
                monitor.width,
                monitor.height,
                output_dir.display()
            ),
        );

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    std::fs::create_dir_all(&output_dir).map_err(|err| {
                        format!("创建目录失败（{}）：{err}", output_dir.display())
                    })?;
                    let output_path: PathBuf = output_dir.join(filename);
                    let config = RecordConfig {
                        rect: crop,
                        fps,
                        format,
                        output_path: output_path.clone(),
                        include_cursor,
                    };
                    start_recording_on_monitor(config, monitor).map_err(|err| {
                        format!(
                            "启动录屏失败（{fmt_label}, {}×{} @ {fps}fps, 输出={}）：{err}",
                            crop.width,
                            crop.height,
                            output_path.display()
                        )
                    })
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                match result {
                    Ok(handle) => {
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("区域录屏已开始录制（{fmt_label}, {}×{}）", crop.width, crop.height),
                        );
                        view.phase = CapsulePhase::Recording {
                            handle,
                            active_elapsed: Duration::ZERO,
                            last_tick: Instant::now(),
                            paused: false,
                        };
                        view.start_ticker(cx);
                    }
                    Err(err_msg) => {
                        tracing::error!("{err_msg}");
                        services.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            storage::runtime_logs::LogSource::Screenshot,
                            &err_msg,
                        );
                        services.router.notify_user(UserNoticeLevel::Error, err_msg.clone());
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

    fn stop_and_save(&mut self, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.phase, CapsulePhase::Finalizing);
        self._ticker = None;
        let CapsulePhase::Recording { handle, .. } = old else {
            self.phase = old;
            return;
        };
        cx.notify();
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { handle.stop_and_finish() })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                view.phase = match result {
                    Ok(path) => {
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
                        CapsulePhase::Done {
                            summary: format!("已保存：{name}"),
                            detail: format!("已保存到：{full}"),
                            saved_path: Some(path),
                            is_error: false,
                        }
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
                        CapsulePhase::Done {
                            summary: msg.clone(),
                            detail: msg,
                            saved_path: None,
                            is_error: true,
                        }
                    }
                };
                cx.notify();
            }) {
                tracing::debug!("录屏胶囊在保存完成前已关闭：{err}");
            }
        })
        .detach();
    }

    fn open_saved_location(&self, path: PathBuf) {
        let router = self.services.router.clone();
        std::thread::spawn(move || {
            let arg = format!("/select,{}", path.display());
            let mut cmd = std::process::Command::new("explorer.exe");
            cmd.arg(arg);
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            if let Err(err) = cmd.spawn() {
                router.notify_user(UserNoticeLevel::Error, format!("打开文件位置失败：{err}"));
            }
        });
    }

    fn copy_saved_path(&self, path: PathBuf) {
        let text = path.display().to_string();
        match platform_win32::capture::clipboard::write_text(text) {
            Ok(()) => self
                .services
                .router
                .notify_user(UserNoticeLevel::Info, "已复制录屏文件路径到剪贴板".into()),
            Err(err) => self
                .services
                .router
                .notify_user(UserNoticeLevel::Error, format!("复制路径失败：{err}")),
        }
    }

    pub fn cancel_preparation(&mut self) {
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

        let mut bar = h_flex()
            .size_full()
            .min_w_0()
            .px_2p5()
            .gap_2()
            .items_center()
            .bg(hud_theme::surface())
            .text_color(hud_theme::text())
            .border_1()
            .border_color(hud_theme::border())
            .rounded(px(10.0))
            .text_xs()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(drag_grip);

        match &self.phase {
            CapsulePhase::Armed { .. } => {
                let is_mp4 = self.format == RecordOutputFormat::Mp4H264;
                bar = bar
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
                    .child(
                        Button::new("rec-fmt-mp4")
                            .with_size(Size::XSmall)
                            .custom(if is_mp4 { btn_active } else { btn_neutral })
                            .label(format!("MP4 {bitrate_mbps:.1}M"))
                            .tooltip("使用 Windows Media Foundation GPU 硬件编码 MP4 (H.264)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.format = RecordOutputFormat::Mp4H264;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-fmt-webp")
                            .with_size(Size::XSmall)
                            .custom(if !is_mp4 { btn_active } else { btn_neutral })
                            .label("WebP")
                            .tooltip("使用无 FFmpeg 动态 WebP 编码")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.format = RecordOutputFormat::AnimatedWebp;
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
                            .custom(btn_danger)
                            .icon(icon(ActionIcon::Record))
                            .label("开始录制")
                            .tooltip("开始录制选定区域")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_recording(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-cancel")
                            .with_size(Size::XSmall)
                            .custom(btn_ghost)
                            .icon(icon(ActionIcon::Close))
                            .tooltip("取消录屏 (Esc)")
                            .on_click(cx.listener(|this, _, window, _| {
                                // Window 路由仍可能持有 Entity；取消时显式释放预览边框。
                                this.cancel_preparation();
                                window.remove_window();
                            })),
                    );
            }
            CapsulePhase::Starting => {
                bar = bar
                    .child(Spinner::new().xsmall().color(hud_theme::text()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hud_theme::secondary_text())
                            .child("正在准备输出目录并启动录屏…"),
                    );
            }
            CapsulePhase::Recording {
                active_elapsed,
                paused,
                ..
            } => {
                let is_paused = *paused;
                let elapsed_str = Self::format_elapsed(*active_elapsed);
                bar =
                    bar.child(div().size(px(8.0)).flex_shrink_0().rounded_full().bg(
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
                            .child(format!("{} · {}", self.format.label(), region_text)),
                    )
                    .child(
                        Button::new("rec-pause")
                            .with_size(Size::XSmall)
                            .custom(btn_neutral)
                            .icon(icon(if is_paused {
                                ActionIcon::Resume
                            } else {
                                ActionIcon::Pause
                            }))
                            .label(if is_paused { "继续" } else { "暂停" })
                            .tooltip(if is_paused {
                                "继续录制 (Space)"
                            } else {
                                "暂停录制 (Space)"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_pause(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-stop")
                            .with_size(Size::XSmall)
                            .custom(btn_danger)
                            .icon(icon(ActionIcon::Stop))
                            .label("停止")
                            .tooltip("停止录屏并编码保存")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_and_save(cx);
                            })),
                    );
            }
            CapsulePhase::Finalizing => {
                bar = bar
                    .child(Spinner::new().xsmall().color(hud_theme::text()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hud_theme::secondary_text())
                            .child("正在编码并写入文件…"),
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

                bar = bar.child(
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
                    bar = bar.child(
                        Button::new("rec-retry")
                            .with_size(Size::XSmall)
                            .custom(btn_active)
                            .icon(icon(ActionIcon::Retry))
                            .label("重试")
                            .tooltip("返回准备态并重试录屏")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.retry_arm(cx);
                            })),
                    );
                } else {
                    if let Some(path) = saved_open {
                        bar = bar.child(
                            Button::new("rec-open-folder")
                                .with_size(Size::XSmall)
                                .custom(btn_neutral)
                                .icon(icon(ActionIcon::FolderOpen))
                                .label("定位")
                                .tooltip("在资源管理器中定位录屏文件")
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.open_saved_location(path.clone());
                                })),
                        );
                    }
                    if let Some(path) = saved_copy {
                        bar = bar.child(
                            Button::new("rec-copy-path")
                                .with_size(Size::XSmall)
                                .custom(btn_neutral)
                                .icon(icon(ActionIcon::Copy))
                                .tooltip("复制录屏文件完整路径")
                                .on_click(cx.listener(move |this, _, _, _| {
                                    this.copy_saved_path(path.clone());
                                })),
                        );
                    }
                }

                bar = bar.child(
                    Button::new("rec-close")
                        .with_size(Size::XSmall)
                        .custom(btn_ghost)
                        .icon(icon(ActionIcon::Close))
                        .tooltip("关闭胶囊 (Esc)")
                        .on_click(|_, window, _| {
                            window.remove_window();
                        }),
                );
            }
        }

        bar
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
        assert!(y + h <= 700, "expected above crop top 700, got y={y}, h={h}");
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
}
