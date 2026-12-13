use crate::services::{AppServices, GeneralSettingsSnapshot, RecordOutputFormat};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, StyledExt as _, VirtualListScrollHandle, WindowExt as _,
    h_flex, v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    PathPromptOptions, Render, Styled, Subscription, Task, Window, div, px, size,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use storage::runtime_logs::{LogLevel, LogLine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevelFilter {
    All,
    Info,
    Warn,
    Error,
}

impl LogLevelFilter {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::All, "全部"),
        (Self::Info, "INFO"),
        (Self::Warn, "WARN"),
        (Self::Error, "ERROR"),
    ];
}

pub fn filter_log_lines(lines: &[LogLine], level: LogLevelFilter, query: &str) -> Vec<LogLine> {
    let q = query.trim().to_lowercase();
    lines
        .iter()
        .filter(|line| {
            let level_ok = match level {
                LogLevelFilter::All => true,
                LogLevelFilter::Info => line.level == LogLevel::Info,
                LogLevelFilter::Warn => line.level == LogLevel::Warn,
                LogLevelFilter::Error => line.level == LogLevel::Error,
            };
            if !level_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            line.message.to_lowercase().contains(&q)
                || line.source.to_lowercase().contains(&q)
                || line.timestamp.to_lowercase().contains(&q)
        })
        .cloned()
        .collect()
}

const PRESET_FONTS: &[&str] = &["Microsoft YaHei UI", "Segoe UI", "Consolas", "Sarasa UI SC"];

/// 常规设置与运行日志页：全局快捷键、开机自启、最小化到托盘、截图保存目录、
/// 录屏格式/帧率/质量、主题与 UI 字体、重置默认设置，以及实时运行日志查看/筛选/清空/导出。
pub struct SettingsAndLogsPage {
    services: AppServices,
    active_tab: SettingsTab,
    draft: GeneralSettingsSnapshot,

    // General inputs
    shot_hotkey: Entity<InputState>,
    ocr_hotkey: Entity<InputState>,
    paste_hotkey: Entity<InputState>,
    rec_hotkey: Entity<InputState>,
    save_dir_input: Entity<InputState>,
    prefix_input: Entity<InputState>,
    font_input: Entity<InputState>,
    fps_slider: Entity<SliderState>,
    quality_slider: Entity<SliderState>,

    // Runtime logs
    log_lines: Vec<LogLine>,
    filtered_logs: Vec<LogLine>,
    log_level_filter: LogLevelFilter,
    log_search: Entity<InputState>,
    log_scroll: VirtualListScrollHandle,
    last_log_rev: u64,
    active: bool,
    log_error: Option<String>,

    _subs: Vec<Subscription>,
    _log_watch: Task<()>,
}

impl SettingsAndLogsPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = services.settings.load_settings();

        let shot_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Control+1")
                .default_value(draft.screenshot_shortcut.clone())
        });
        let ocr_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Ctrl+Alt+O")
                .default_value(draft.quick_ocr_shortcut.clone())
        });
        let paste_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Control+Shift+V")
                .default_value(draft.quick_paste_shortcut.clone())
        });
        let rec_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Ctrl+Alt+R")
                .default_value(draft.record_region_shortcut.clone())
        });
        let save_dir_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("截图与录屏默认输出目录")
                .default_value(draft.save_directory.to_string_lossy().to_string())
        });
        let prefix_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("DockMapper")
                .default_value(draft.filename_prefix.clone())
        });
        let font_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Microsoft YaHei UI")
                .default_value(draft.ui_font.clone())
        });

        let fps_slider = cx.new(|_| {
            SliderState::new()
                .min(15.0)
                .max(60.0)
                .step(5.0)
                .default_value(draft.record_fps.clamp(15, 60) as f32)
        });
        let quality_slider = cx.new(|_| {
            SliderState::new()
                .min(40.0)
                .max(100.0)
                .step(5.0)
                .default_value(draft.record_quality.clamp(40.0, 100.0))
        });

        let log_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("按关键词或模块筛选运行日志..."));

        let mut subs = Vec::new();
        subs.push(cx.subscribe(&fps_slider, |this, _, ev: &SliderEvent, cx| {
            let val = match ev {
                SliderEvent::Change(v) | SliderEvent::Release(v) => v.end().round() as u32,
            };
            this.draft.record_fps = val.clamp(15, 60);
            cx.notify();
        }));
        subs.push(
            cx.subscribe(&quality_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
                };
                this.draft.record_quality = val.clamp(40.0, 100.0);
                cx.notify();
            }),
        );
        subs.push(cx.subscribe_in(&log_search, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.apply_log_filter(cx);
            }
        }));

        let live = services.live.clone();
        let init_log_rev = live.log_rev();
        let log_watch = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let rev = live.log_rev();
                let alive = this.update(cx, |view, cx| {
                    if view.active
                        && view.active_tab == SettingsTab::Logs
                        && rev != view.last_log_rev
                    {
                        view.last_log_rev = rev;
                        view.reload_logs(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let mut page = Self {
            services,
            active_tab: SettingsTab::General,
            draft,
            shot_hotkey,
            ocr_hotkey,
            paste_hotkey,
            rec_hotkey,
            save_dir_input,
            prefix_input,
            font_input,
            fps_slider,
            quality_slider,
            log_lines: Vec::new(),
            filtered_logs: Vec::new(),
            log_level_filter: LogLevelFilter::All,
            log_search,
            log_scroll: VirtualListScrollHandle::new(),
            last_log_rev: init_log_rev,
            active: true,
            log_error: None,
            _subs: subs,
            _log_watch: log_watch,
        };
        page.reload_logs(cx);
        page
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    // Commit only appearance; other unsaved form inputs stay in the draft.
    fn persist_appearance(
        &mut self,
        theme: Option<String>,
        font: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.services.settings.save_appearance(theme, font) {
            Ok(saved) => {
                self.draft.theme_mode = saved.theme_mode.clone();
                self.draft.ui_font = saved.ui_font.clone();
                self.font_input
                    .update(cx, |i, cx| i.set_value(saved.ui_font.clone(), window, cx));
                self.services
                    .router
                    .apply_theme_and_font(saved.theme_mode, saved.ui_font);
            }
            Err(err) => window
                .push_notification(Notification::error(format!("保存外观偏好失败：{err}")), cx),
        }
        cx.notify();
    }

    fn collect_draft(&self, cx: &Context<Self>) -> GeneralSettingsSnapshot {
        let mut next = self.draft.clone();
        next.screenshot_shortcut = self.shot_hotkey.read(cx).value().trim().to_string();
        next.quick_ocr_shortcut = self.ocr_hotkey.read(cx).value().trim().to_string();
        next.quick_paste_shortcut = self.paste_hotkey.read(cx).value().trim().to_string();
        next.record_region_shortcut = self.rec_hotkey.read(cx).value().trim().to_string();
        let dir_text = self.save_dir_input.read(cx).value().trim().to_string();
        if !dir_text.is_empty() {
            next.save_directory = PathBuf::from(dir_text);
        }
        next.filename_prefix = self.prefix_input.read(cx).value().trim().to_string();
        let font_text = self.font_input.read(cx).value().trim().to_string();
        if !font_text.is_empty() {
            next.ui_font = font_text;
        }
        next
    }

    fn sync_inputs_from_draft(
        &mut self,
        snap: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shot_hotkey.update(cx, |i, cx| {
            i.set_value(snap.screenshot_shortcut.clone(), window, cx)
        });
        self.ocr_hotkey.update(cx, |i, cx| {
            i.set_value(snap.quick_ocr_shortcut.clone(), window, cx)
        });
        self.paste_hotkey.update(cx, |i, cx| {
            i.set_value(snap.quick_paste_shortcut.clone(), window, cx)
        });
        self.rec_hotkey.update(cx, |i, cx| {
            i.set_value(snap.record_region_shortcut.clone(), window, cx)
        });
        self.save_dir_input.update(cx, |i, cx| {
            i.set_value(
                snap.save_directory.to_string_lossy().to_string(),
                window,
                cx,
            )
        });
        self.prefix_input.update(cx, |i, cx| {
            i.set_value(snap.filename_prefix.clone(), window, cx)
        });
        self.font_input
            .update(cx, |i, cx| i.set_value(snap.ui_font.clone(), window, cx));
        self.fps_slider
            .update(cx, |s, cx| s.set_value(snap.record_fps as f32, window, cx));
        self.quality_slider
            .update(cx, |s, cx| s.set_value(snap.record_quality, window, cx));
        self.draft = snap;
        cx.notify();
    }

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.collect_draft(cx);
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.services
                    .router
                    .apply_theme_and_font(saved.theme_mode.clone(), saved.ui_font.clone());
                self.sync_inputs_from_draft(saved, window, cx);
                if warnings.is_empty() {
                    window.push_notification(Notification::success("常规设置已保存并立即生效"), cx);
                } else {
                    window.push_notification(
                        Notification::warning(format!(
                            "设置已保存，部分热键冲突：{}",
                            warnings.join("；")
                        )),
                        cx,
                    );
                }
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("保存设置失败：{err}")), cx);
            }
        }
    }

    fn confirm_reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("恢复默认设置")
                .description("将把快捷键、截图目录、录屏参数、主题与字体恢复为默认值（保留截图与剪贴板历史）。确认继续吗？")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| match this.services.settings.reset_defaults() {
                        Ok((saved, warnings)) => {
                            if !warnings.is_empty() { window.push_notification(Notification::warning(warnings.join("；")), cx); }
                            this.services
                                .router
                                .apply_theme_and_font(saved.theme_mode.clone(), saved.ui_font.clone());
                            this.sync_inputs_from_draft(saved, window, cx);
                            window.push_notification(Notification::success("已恢复默认设置"), cx);
                        }
                        Err(err) => {
                            window.push_notification(
                                Notification::error(format!("恢复默认失败：{err}")),
                                cx,
                            );
                        }
                    });
                    true
                })
        });
    }

    fn pick_save_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择截图与录屏默认保存目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(dir) = paths.into_iter().next() {
                    if let Err(err) = this.update_in(cx, |view, window, cx| {
                        view.draft.save_directory = dir.clone();
                        view.save_dir_input.update(cx, |i, cx| {
                            i.set_value(dir.to_string_lossy().to_string(), window, cx);
                        });
                        cx.notify();
                    }) {
                        tracing::debug!("目录选择回写时视图已释放：{err}");
                    }
                }
            }
        })
        .detach();
    }

    fn reload_logs(&mut self, cx: &mut Context<Self>) {
        match self.services.storage.logs.snapshot() {
            Ok(snap) => {
                self.log_error = None;
                let mut lines = snap.lines;
                lines.reverse();
                self.log_lines = lines;
                self.apply_log_filter(cx);
            }
            Err(err) => {
                self.log_error = Some(format!("读取日志失败：{err}；可点击刷新重试"));
                cx.notify();
            }
        }
    }

    fn apply_log_filter(&mut self, cx: &mut Context<Self>) {
        let q = self.log_search.read(cx).value().to_string();
        self.filtered_logs = filter_log_lines(&self.log_lines, self.log_level_filter, &q);
        cx.notify();
    }

    fn confirm_clear_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("清空运行日志")
                .description("清空后无法恢复，是否继续？")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| this.clear_logs(window, cx));
                    true
                })
        });
    }

    fn clear_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.storage.logs.clear() {
            Ok(()) => {
                self.reload_logs(cx);
                window.push_notification(Notification::info("已清空运行日志"), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("清空日志失败：{err}")), cx);
            }
        }
    }

    fn export_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.draft.save_directory.clone();
        let receiver = cx.prompt_for_new_path(&dir, Some("dockmapper-runtime-logs.txt"));
        let logs = self.services.storage.logs.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let res = logs
                    .all_text()
                    .and_then(|text| storage::paths::write_atomic(&path, text.as_bytes()));
                if let Err(err) = this.update_in(cx, |_, window, cx| match res {
                    Ok(()) => window.push_notification(
                        Notification::success(format!("日志已导出到 {}", path.display())),
                        cx,
                    ),
                    Err(err) => window
                        .push_notification(Notification::error(format!("导出日志失败：{err}")), cx),
                }) {
                    tracing::debug!("日志导出回写时视图已释放：{err}");
                }
            }
        })
        .detach();
    }

    fn render_general_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;

        let hotkeys_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(div().text_sm().font_semibold().child("全局快捷键"))
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .w(px(210.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("极速截图"))
                            .child(Input::new(&self.shot_hotkey).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .w(px(210.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("快速 OCR"))
                            .child(Input::new(&self.ocr_hotkey).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .w(px(210.0))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("快捷粘贴（Quick Paste）"),
                            )
                            .child(Input::new(&self.paste_hotkey).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .w(px(210.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("区域录屏"))
                            .child(Input::new(&self.rec_hotkey).with_size(Size::Small)),
                    ),
            );

        let behavior_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(div().text_sm().font_semibold().child("常驻与剪贴板行为"))
            .child(
                h_flex()
                    .gap_6()
                    .flex_wrap()
                    .child(
                        Switch::new("set-autostart")
                            .with_size(Size::Small)
                            .checked(self.draft.autostart)
                            .label("开机自动启动")
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.draft.autostart = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("set-tray")
                            .with_size(Size::Small)
                            .checked(self.draft.minimize_to_tray)
                            .label("关闭主窗口最小化到托盘")
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.draft.minimize_to_tray = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("set-clip-en")
                            .with_size(Size::Small)
                            .checked(self.draft.clipboard_enabled)
                            .label("启用剪贴板历史监听")
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.draft.clipboard_enabled = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("set-clip-img")
                            .with_size(Size::Small)
                            .checked(self.draft.clipboard_record_images)
                            .label("剪贴板记录图片")
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.draft.clipboard_record_images = *v;
                                cx.notify();
                            })),
                    ),
            );

        let storage_rec_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child("存储目录与区域录屏默认参数"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(300.0))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("截图/录屏默认保存目录"),
                            )
                            .child(Input::new(&self.save_dir_input).with_size(Size::Small)),
                    )
                    .child(
                        Button::new("set-pick-dir")
                            .with_size(Size::Small)
                            .secondary()
                            .label("选择目录...")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_save_directory(window, cx);
                            })),
                    )
                    .child(
                        v_flex()
                            .w(px(180.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("文件名前缀"))
                            .child(Input::new(&self.prefix_input).with_size(Size::Small)),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(div().text_xs().text_color(muted).child("录屏格式："))
                            .child(
                                Button::new("set-rec-mp4")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .toggled(
                                        self.draft.record_format == RecordOutputFormat::Mp4H264,
                                    )
                                    .label("MP4 H.264")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.record_format = RecordOutputFormat::Mp4H264;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("set-rec-webp")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .toggled(
                                        self.draft.record_format
                                            == RecordOutputFormat::AnimatedWebp,
                                    )
                                    .label("WebP 动图")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.record_format = RecordOutputFormat::AnimatedWebp;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Switch::new("set-rec-cursor")
                            .with_size(Size::Small)
                            .checked(self.draft.record_include_cursor)
                            .label("录制鼠标指针")
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.draft.record_include_cursor = *v;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_6()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .w(px(260.0))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("默认录屏帧率：{} FPS", self.draft.record_fps)),
                            )
                            .child(Slider::new(&self.fps_slider)),
                    )
                    .child(
                        v_flex()
                            .w(px(260.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child(format!(
                                "WebP 动图编码质量：{:.0}",
                                self.draft.record_quality
                            )))
                            .child(Slider::new(&self.quality_slider)),
                    ),
            );

        let appearance_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(div().text_sm().font_semibold().child("外观主题与 UI 字体"))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(muted).child("外观主题："))
                    .children(
                        [("light", "浅色"), ("dark", "深色"), ("system", "跟随系统")]
                            .iter()
                            .enumerate()
                            .map(|(i, &(val, label))| {
                                Button::new(("set-theme", i))
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .toggled(self.draft.theme_mode == val)
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.persist_appearance(
                                            Some(val.to_string()),
                                            None,
                                            window,
                                            cx,
                                        );
                                    }))
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(muted).child("UI 字体："))
                    .child(
                        div()
                            .w(px(220.0))
                            .child(Input::new(&self.font_input).with_size(Size::Small)),
                    )
                    .children(PRESET_FONTS.iter().enumerate().map(|(i, &font)| {
                        Button::new(("set-font-preset", i))
                            .with_size(Size::XSmall)
                            .ghost()
                            .label(font)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.persist_appearance(None, Some(font.to_string()), window, cx);
                            }))
                    })),
            );

        let footer = h_flex()
            .gap_2()
            .child(
                Button::new("set-save-all")
                    .with_size(Size::Small)
                    .primary()
                    .label("保存设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_settings(window, cx);
                    })),
            )
            .child(
                Button::new("set-reset-all")
                    .with_size(Size::Small)
                    .danger()
                    .label("重置为默认设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_reset_defaults(window, cx);
                    })),
            );

        v_flex()
            .id("settings-general-scroll")
            .flex_1()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(hotkeys_card)
            .child(behavior_card)
            .child(storage_rec_card)
            .child(appearance_card)
            .child(footer)
    }

    fn render_logs_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        let toolbar = h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .flex_wrap()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .w(px(240.0))
                    .child(Input::new(&self.log_search).with_size(Size::Small)),
            )
            .children(
                LogLevelFilter::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, &(lvl, label))| {
                        Button::new(("log-lvl", i))
                            .with_size(Size::XSmall)
                            .ghost()
                            .toggled(self.log_level_filter == lvl)
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.log_level_filter = lvl;
                                this.apply_log_filter(cx);
                            }))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{} 条", self.filtered_logs.len())),
            )
            .child(
                Button::new("log-refresh")
                    .with_size(Size::Small)
                    .secondary()
                    .label("刷新")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_logs(cx);
                    })),
            )
            .child(
                Button::new("log-export")
                    .with_size(Size::Small)
                    .outline()
                    .label("导出日志")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.export_logs(window, cx);
                    })),
            )
            .child(
                Button::new("log-clear")
                    .with_size(Size::Small)
                    .danger()
                    .label("清空")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_logs(window, cx);
                    })),
            );

        let list_body = if let Some(err) = &self.log_error {
            div()
                .p_3()
                .text_color(cx.theme().danger)
                .child(err.clone())
                .into_any_element()
        } else if self.filtered_logs.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("暂无匹配的运行日志记录"),
                )
                .into_any_element()
        } else {
            let item_sizes = Rc::new(vec![size(px(100.0), px(34.0)); self.filtered_logs.len()]);
            div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .p_3()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "runtime-logs-vlist",
                        item_sizes,
                        |view, range, _window, cx| {
                            let muted = cx.theme().muted_foreground;
                            let info_c = cx.theme().info;
                            let warn_c = cx.theme().warning;
                            let err_c = cx.theme().danger;
                            let border = cx.theme().border;
                            range
                                .map(|idx| {
                                    let row = &view.filtered_logs[idx];
                                    let color = match row.level {
                                        LogLevel::Info => info_c,
                                        LogLevel::Warn => warn_c,
                                        LogLevel::Error => err_c,
                                    };
                                    h_flex()
                                        .h(px(30.0))
                                        .w_full()
                                        .px_2()
                                        .gap_2()
                                        .items_center()
                                        .border_b_1()
                                        .border_color(border.opacity(0.4))
                                        .text_xs()
                                        .child(
                                            div()
                                                .w(px(50.0))
                                                .flex_shrink_0()
                                                .font_semibold()
                                                .text_color(color)
                                                .child(row.level.label()),
                                        )
                                        .child(
                                            div()
                                                .w(px(155.0))
                                                .flex_shrink_0()
                                                .text_color(muted)
                                                .truncate()
                                                .child(row.timestamp.clone()),
                                        )
                                        .child(
                                            div()
                                                .w(px(110.0))
                                                .flex_shrink_0()
                                                .text_color(muted)
                                                .truncate()
                                                .child(row.source.clone()),
                                        )
                                        .child(div().flex_1().truncate().child(row.message.clone()))
                                })
                                .collect()
                        },
                    )
                    .track_scroll(&self.log_scroll),
                )
                .into_any_element()
        };

        v_flex()
            .flex_1()
            .overflow_hidden()
            .child(toolbar)
            .child(list_body)
    }
}

impl Render for SettingsAndLogsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;

        let sub_nav = h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().text_sm().font_semibold().mr_2().child("设置与日志"))
            .child(
                Button::new("set-tab-general")
                    .with_size(Size::Small)
                    .ghost()
                    .toggled(self.active_tab == SettingsTab::General)
                    .label("常规设置")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = SettingsTab::General;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("set-tab-logs")
                    .with_size(Size::Small)
                    .ghost()
                    .toggled(self.active_tab == SettingsTab::Logs)
                    .label("运行日志")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tab = SettingsTab::Logs;
                        this.reload_logs(cx);
                    })),
            );

        let body = match self.active_tab {
            SettingsTab::General => self.render_general_tab(cx).into_any_element(),
            SettingsTab::Logs => self.render_logs_tab(cx).into_any_element(),
        };

        v_flex()
            .size_full()
            .overflow_hidden()
            .child(sub_nav)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_log(level: LogLevel, source: &str, msg: &str) -> LogLine {
        LogLine {
            id: "1".into(),
            timestamp: "2026-12-13T04:30:00Z".into(),
            level,
            source: source.into(),
            message: msg.into(),
        }
    }

    #[test]
    fn runtime_log_filter_matches_level_and_keyword() {
        let lines = vec![
            mk_log(LogLevel::Info, "application", "启动完成"),
            mk_log(LogLevel::Warn, "hotkey", "热键冲突 Ctrl+1"),
            mk_log(LogLevel::Error, "ocr", "模型加载失败"),
        ];
        assert_eq!(filter_log_lines(&lines, LogLevelFilter::All, "").len(), 3);
        assert_eq!(filter_log_lines(&lines, LogLevelFilter::Warn, "").len(), 1);
        let errs = filter_log_lines(&lines, LogLevelFilter::Error, "ocr");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].message, "模型加载失败");
    }
}
