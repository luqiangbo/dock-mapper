use crate::services::{
    RecordLaunchRequest, RecordOutputFormat, adaptive_mp4_bitrate_bps, timestamped_filename,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, Size, StyledExt as _, h_flex};
use gpui_kit::gpui::{
    Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, px, rgb,
};
use recorder::border_window::BorderOverlay;
use recorder::{RecordConfig, RecordFormat, RecorderHandle, start_recording_on_monitor};
use std::path::PathBuf;
use std::time::{Duration, Instant};

enum CapsulePhase {
    /// 已锁定录屏区域，显示 4 条预览红框，可在开始前切换 MP4/WebP。
    Armed {
        _preview_border: Option<BorderOverlay>,
    },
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
    Done { message: String, is_error: bool },
}

/// 极简区域录屏控制胶囊浮窗：计时、暂停/继续、停止保存、WebP/MP4 切换与自适应默认码率。
pub struct RecordCapsuleView {
    req: RecordLaunchRequest,
    format: RecordOutputFormat,
    phase: CapsulePhase,
    _ticker: Option<Task<()>>,
}

impl RecordCapsuleView {
    pub fn new(req: RecordLaunchRequest, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        let aligned = req.crop.aligned_even();
        let screen_x = req.monitor.x.saturating_add(aligned.x as i32);
        let screen_y = req.monitor.y.saturating_add(aligned.y as i32);
        let preview_border =
            match BorderOverlay::create(screen_x, screen_y, aligned.width, aligned.height) {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!("创建录屏预览边框失败：{e}");
                    None
                }
            };
        let format = req.format;
        Self {
            req: RecordLaunchRequest {
                crop: aligned,
                ..req
            },
            format,
            phase: CapsulePhase::Armed {
                _preview_border: preview_border,
            },
            _ticker: None,
        }
    }

    pub fn active_session(&self) -> bool {
        matches!(
            self.phase,
            CapsulePhase::Armed { .. } | CapsulePhase::Recording { .. } | CapsulePhase::Finalizing
        )
    }
    pub fn can_close(&self) -> bool {
        !matches!(
            self.phase,
            CapsulePhase::Recording { .. } | CapsulePhase::Finalizing
        )
    }

    fn bitrate_bps(&self) -> u32 {
        adaptive_mp4_bitrate_bps(self.req.crop.width, self.req.crop.height, self.req.fps)
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        // 先释放 Armed 阶段的预览边框，避免与录制线程的 4 条边框重叠。
        self.phase = CapsulePhase::Finalizing;
        let output_dir = self.req.save_dir.clone();
        if let Err(err) = std::fs::create_dir_all(&output_dir) {
            self.phase = CapsulePhase::Done {
                message: format!("创建目录失败：{err}"),
                is_error: true,
            };
            cx.notify();
            return;
        }
        let filename = timestamped_filename("DockMapper_Rec", self.format.extension());
        let output_path: PathBuf = output_dir.join(filename);
        let format = match self.format {
            RecordOutputFormat::Mp4H264 => RecordFormat::Mp4H264 {
                bitrate_bps: self.bitrate_bps(),
            },
            RecordOutputFormat::AnimatedWebp => RecordFormat::AnimatedWebp {
                quality: self.req.quality.clamp(10.0, 100.0),
            },
        };
        let config = RecordConfig {
            rect: self.req.crop,
            fps: self.req.fps.max(10),
            format,
            output_path,
            include_cursor: self.req.include_cursor,
        };
        match start_recording_on_monitor(config, self.req.monitor) {
            Ok(handle) => {
                self.phase = CapsulePhase::Recording {
                    handle,
                    active_elapsed: Duration::ZERO,
                    last_tick: Instant::now(),
                    paused: false,
                };
                self.start_ticker(cx);
            }
            Err(err) => {
                self.phase = CapsulePhase::Done {
                    message: format!("启动录屏失败：{err}"),
                    is_error: true,
                };
            }
        }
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
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { handle.stop_and_finish() })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                view.phase = match result {
                    Ok(path) => CapsulePhase::Done {
                        message: format!(
                            "已保存：{}",
                            path.file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("录屏文件")
                        ),
                        is_error: false,
                    },
                    Err(e) => CapsulePhase::Done {
                        message: format!("保存失败：{e}"),
                        is_error: true,
                    },
                };
                cx.notify();
            }) {
                tracing::debug!("录屏胶囊在保存完成前已关闭：{err}");
            }
        })
        .detach();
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

        let mut bar = h_flex()
            .size_full()
            .px_3()
            .gap_2()
            .items_center()
            .bg(crate::hud_theme::surface())
            .text_color(crate::hud_theme::text())
            .border_1()
            .border_color(crate::hud_theme::border())
            .rounded(px(10.0))
            .text_xs();

        match &self.phase {
            CapsulePhase::Armed { .. } => {
                bar = bar
                    .child(div().size(px(8.0)).rounded_full().bg(rgb(0xF59E0B)))
                    .child(div().font_semibold().child(region_text))
                    .child(
                        Button::new("rec-fmt-mp4")
                            .with_size(Size::XSmall)
                            .label(format!("MP4 ({bitrate_mbps:.1}M)"))
                            .toggled(self.format == RecordOutputFormat::Mp4H264)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.format = RecordOutputFormat::Mp4H264;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-fmt-webp")
                            .with_size(Size::XSmall)
                            .label("WebP")
                            .toggled(self.format == RecordOutputFormat::AnimatedWebp)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.format = RecordOutputFormat::AnimatedWebp;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rec-start")
                            .with_size(Size::XSmall)
                            .danger()
                            .label("开始录制")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_recording(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-cancel")
                            .with_size(Size::XSmall)
                            .ghost()
                            .label("取消")
                            .on_click(|_, window, _| {
                                window.remove_window();
                            }),
                    );
            }
            CapsulePhase::Recording {
                active_elapsed,
                paused,
                ..
            } => {
                let is_paused = *paused;
                let elapsed_str = Self::format_elapsed(*active_elapsed);
                bar = bar
                    .child(div().size(px(9.0)).rounded_full().bg(rgb(if is_paused {
                        0xF59E0B
                    } else {
                        0xEF4444
                    })))
                    .child(div().font_semibold().child(elapsed_str))
                    .child(div().text_color(rgb(0x9CA3AF)).child(format!(
                        "{} · {}",
                        self.format.label(),
                        region_text
                    )))
                    .child(
                        Button::new("rec-pause")
                            .with_size(Size::XSmall)
                            .secondary()
                            .label(if is_paused { "继续" } else { "暂停" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_pause(cx);
                            })),
                    )
                    .child(
                        Button::new("rec-stop")
                            .with_size(Size::XSmall)
                            .danger()
                            .label("停止保存")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_and_save(cx);
                            })),
                    );
            }
            CapsulePhase::Finalizing => {
                bar = bar.child(div().child("正在编码并写入文件…"));
            }
            CapsulePhase::Done { message, is_error } => {
                bar = bar
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(if *is_error { 0xFCA5A5 } else { 0x86EFAC }))
                            .child(message.clone()),
                    )
                    .child(
                        Button::new("rec-close")
                            .with_size(Size::XSmall)
                            .secondary()
                            .label("关闭")
                            .on_click(|_, window, _| {
                                window.remove_window();
                            }),
                    );
            }
        }

        bar
    }
}
