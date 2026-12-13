use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, GeneralSettingsSnapshot, RecordOutputFormat};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, VirtualListScrollHandle, WindowExt as _, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::component::{
    Disableable as _,
    empty::{Empty, EmptyHeader, EmptyTitle},
    group_box::{GroupBox, GroupBoxVariants as _},
    separator::Separator,
    tab::{Tab, TabBar},
    tag::Tag,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    PathPromptOptions, Render, Styled, Subscription, Task, Window, div, px, size,
};
use gpui_kit::gpui::{ClipboardItem, StatefulInteractiveElement as _, prelude::FluentBuilder as _};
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

fn selected_log_after_filter(selected: Option<&LogLine>, lines: &[LogLine]) -> Option<LogLine> {
    selected.and_then(|selected| lines.iter().find(|line| line.id == selected.id).cloned())
}

const PRESET_FONTS: &[&str] = &["Microsoft YaHei UI", "Segoe UI", "Consolas", "Sarasa UI SC"];

/// 常规设置与运行日志页：全局快捷键、开机自启、最小化到托盘、截图保存目录、
/// 录屏格式/帧率/质量、主题与 UI 字体、重置默认设置，以及实时运行日志查看/筛选/清空/导出。
pub struct SettingsAndLogsPage {
    services: AppServices,
    active_tab: SettingsTab,
    draft: GeneralSettingsSnapshot,
    saved_snapshot: GeneralSettingsSnapshot,
    selected_log: Option<LogLine>,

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

        for input in [
            &shot_hotkey,
            &ocr_hotkey,
            &paste_hotkey,
            &rec_hotkey,
            &save_dir_input,
            &prefix_input,
            &font_input,
        ] {
            subs.push(cx.subscribe(input, |_, _, ev, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        let live = services.live.clone();
        let init_log_rev = live.log_rev();
        let log_watch = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let rev = live.log_rev();
                let alive = this.update_in(cx, |view, window, cx| {
                    if !window.is_visible() {
                        return;
                    }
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
            saved_snapshot: draft.clone(),
            selected_log: None,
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
        let change_font = font.is_some();
        match self.services.settings.save_appearance(theme, font) {
            Ok(saved) => {
                self.sync_saved_appearance(saved.clone(), window, cx);
                if change_font {
                    self.font_input
                        .update(cx, |i, cx| i.set_value(saved.ui_font.clone(), window, cx));
                }
                self.services
                    .router
                    .apply_theme_and_font(saved.theme_mode, saved.ui_font);
            }
            Err(err) => window
                .push_notification(Notification::error(format!("保存外观偏好失败：{err}")), cx),
        }
        cx.notify();
    }

    // A sidebar theme change must never commit or discard custom-font/form drafts.
    pub fn sync_saved_appearance(
        &mut self,
        saved: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let font_was_clean = self.font_input.read(cx).value().trim() == self.saved_snapshot.ui_font;
        self.draft.theme_mode = saved.theme_mode.clone();
        self.draft.ui_font = saved.ui_font.clone();
        self.saved_snapshot.theme_mode = saved.theme_mode;
        self.saved_snapshot.ui_font = saved.ui_font.clone();
        if font_was_clean {
            self.font_input
                .update(cx, |i, cx| i.set_value(saved.ui_font, window, cx));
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
        self.saved_snapshot = snap.clone();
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
                self.selected_log = None;
                self.log_error = Some(format!("读取日志失败：{err}；可点击刷新重试"));
                cx.notify();
            }
        }
    }

    fn apply_log_filter(&mut self, cx: &mut Context<Self>) {
        let q = self.log_search.read(cx).value().to_string();
        self.filtered_logs = filter_log_lines(&self.log_lines, self.log_level_filter, &q);
        self.selected_log =
            selected_log_after_filter(self.selected_log.as_ref(), &self.filtered_logs);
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

    fn render_general_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = Breakpoint::from_window(window).is_compact();
        let muted = cx.theme().muted_foreground;
        let dirty = self.collect_draft(cx) != self.saved_snapshot;
        let field = |label: &'static str, input: &Entity<InputState>| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_xs().text_color(muted).child(label))
                .child(Input::new(input).with_size(Size::Small))
        };
        let hotkeys = GroupBox::new()
            .id("settings-hotkeys")
            .fill()
            .title("全局快捷键")
            .child(
                h_flex()
                    .gap_3()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(field("极速截图", &self.shot_hotkey))
                    .child(field("快速 OCR", &self.ocr_hotkey)),
            )
            .child(
                h_flex()
                    .gap_3()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(field("快捷粘贴（Quick Paste）", &self.paste_hotkey))
                    .child(field("区域录屏", &self.rec_hotkey)),
            );
        let mut behavior = v_flex().gap_3();
        for (idx, (title, description, checked)) in [
            (
                "开机自动启动",
                "登录 Windows 后启动 DockMapper",
                self.draft.autostart,
            ),
            (
                "关闭到托盘",
                "关闭主窗口时保留后台服务",
                self.draft.minimize_to_tray,
            ),
            (
                "剪贴板历史",
                "监听并保存剪贴板内容供快速粘贴",
                self.draft.clipboard_enabled,
            ),
            (
                "记录剪贴板图片",
                "在历史监听开启时保存图片记录",
                self.draft.clipboard_record_images,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if idx > 0 {
                behavior = behavior.child(Separator::horizontal());
            }
            behavior = behavior.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_sm().child(title))
                            .child(div().text_xs().text_color(muted).child(description)),
                    )
                    .child(
                        Switch::new(("settings-behavior", idx))
                            .accessibility_label(title)
                            .tooltip(description)
                            .with_size(Size::Small)
                            .checked(checked)
                            .on_change(cx.listener(move |this, value, _, cx| {
                                match idx {
                                    0 => this.draft.autostart = *value,
                                    1 => this.draft.minimize_to_tray = *value,
                                    2 => this.draft.clipboard_enabled = *value,
                                    _ => this.draft.clipboard_record_images = *value,
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let behavior = GroupBox::new()
            .id("settings-behavior-group")
            .fill()
            .title("常驻与剪贴板行为")
            .child(behavior);
        let webp = self.draft.record_format == RecordOutputFormat::AnimatedWebp;
        let storage = GroupBox::new()
            .id("settings-storage")
            .fill()
            .title("存储目录与录屏参数")
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .items_end()
                    .child(field("截图 / 录屏保存目录", &self.save_dir_input))
                    .child(
                        Button::new("set-pick-dir")
                            .with_size(Size::Small)
                            .icon(icon(ActionIcon::Folder))
                            .tooltip("选择保存目录")
                            .accessibility_label("选择保存目录")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_save_directory(window, cx)
                            })),
                    ),
            )
            .child(field("文件名前缀", &self.prefix_input))
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .items_center()
                    .child(
                        TabBar::new("set-rec-format")
                            .segmented()
                            .with_size(Size::Small)
                            .children(["MP4 H.264", "WebP 动图"])
                            .selected_index(usize::from(webp))
                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                this.draft.record_format = if *index == 0 {
                                    RecordOutputFormat::Mp4H264
                                } else {
                                    RecordOutputFormat::AnimatedWebp
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("set-rec-cursor")
                            .with_size(Size::Small)
                            .checked(self.draft.record_include_cursor)
                            .label("录制鼠标指针")
                            .on_change(cx.listener(|this, value, _, cx| {
                                this.draft.record_include_cursor = *value;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(format!("录屏帧率：{} FPS", self.draft.record_fps))
                            .child(
                                Slider::new(&self.fps_slider).accessibility_label("默认录屏帧率"),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .when(!webp, |e| e.opacity(0.5))
                            .child(format!(
                                "WebP 动图编码质量：{:.0}",
                                self.draft.record_quality
                            ))
                            .child(
                                Slider::new(&self.quality_slider)
                                    .accessibility_label("WebP 动图编码质量")
                                    .disabled(!webp),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("仅 WebP 动图模式生效"),
                            ),
                    ),
            );
        let theme_index = match self.draft.theme_mode.as_str() {
            "light" => 0,
            "dark" => 1,
            _ => 2,
        };
        let appearance = GroupBox::new()
            .id("settings-appearance")
            .fill()
            .title("外观与字体")
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("主题与预设字体：点击即保存生效"),
            )
            .child(
                TabBar::new("settings-theme")
                    .segmented()
                    .with_size(Size::Small)
                    .selected_index(theme_index)
                    .children(
                        [
                            (ActionIcon::Sun, "浅色"),
                            (ActionIcon::Moon, "深色"),
                            (ActionIcon::System, "跟随系统"),
                        ]
                        .into_iter()
                        .map(|(i, label)| Tab::new().icon(icon(i)).label(label)),
                    )
                    .on_click(cx.listener(|this, index: &usize, window, cx| {
                        this.persist_appearance(
                            Some(["light", "dark", "system"][*index].into()),
                            None,
                            window,
                            cx,
                        );
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .children(PRESET_FONTS.iter().enumerate().map(|(i, &font)| {
                        Button::new(("set-font-preset", i))
                            .with_size(Size::XSmall)
                            .ghost()
                            .toggled(self.saved_snapshot.ui_font == font)
                            .label(font)
                            .tooltip("点击即保存此预设字体")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.persist_appearance(None, Some(font.into()), window, cx)
                            }))
                    })),
            )
            .child(field(
                "自定义字体（随底部「保存设置」保存）",
                &self.font_input,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("请填写已安装的字体名称；无法确认字体存在时，系统可能使用回退字体。"),
            );
        let footer = h_flex()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .gap_2()
            .flex_wrap()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .when(dirty, |e| e.child(Tag::warning().child("有未保存更改")))
            .child(
                Button::new("set-discard")
                    .with_size(Size::Small)
                    .ghost()
                    .disabled(!dirty)
                    .icon(icon(ActionIcon::Reset))
                    .label("放弃更改")
                    .tooltip("恢复已保存的表单值")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let saved = this.services.settings.load_settings();
                        this.sync_inputs_from_draft(saved, window, cx);
                    })),
            )
            .child(
                Button::new("set-save-all")
                    .with_size(Size::Small)
                    .primary()
                    .disabled(!dirty)
                    .icon(icon(ActionIcon::Save))
                    .label("保存设置")
                    .tooltip("保存当前表单设置")
                    .on_click(cx.listener(|this, _, window, cx| this.save_settings(window, cx))),
            )
            .child(
                Button::new("set-reset-all")
                    .with_size(Size::Small)
                    .ghost()
                    .danger()
                    .icon(icon(ActionIcon::Reset))
                    .label("恢复默认")
                    .tooltip("确认后恢复默认设置")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.confirm_reset_defaults(window, cx)),
                    ),
            );
        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .id("settings-general-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_4()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(960.0))
                            .mx_auto()
                            .gap_4()
                            .child(hotkeys)
                            .child(behavior)
                            .child(storage)
                            .child(appearance),
                    ),
            )
            .child(footer)
    }

    fn render_logs_tab(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = Breakpoint::from_window(window).is_compact();
        let toolbar = h_flex()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .flex_wrap()
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w(px(150.0))
                    .child(Input::new(&self.log_search).with_size(Size::Small)),
            )
            .child(
                TabBar::new("log-level")
                    .segmented()
                    .with_size(Size::Small)
                    .selected_index(
                        LogLevelFilter::ALL
                            .iter()
                            .position(|(v, _)| *v == self.log_level_filter)
                            .unwrap_or(0),
                    )
                    .children(LogLevelFilter::ALL.iter().map(|(_, label)| *label))
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.log_level_filter = LogLevelFilter::ALL[*index].0;
                        this.apply_log_filter(cx);
                    })),
            )
            .child(Tag::secondary().child(format!("{} 条", self.filtered_logs.len())))
            .child(
                Button::new("log-refresh")
                    .with_size(Size::Small)
                    .ghost()
                    .icon(icon(ActionIcon::Refresh))
                    .label("刷新")
                    .tooltip("重新读取运行日志")
                    .on_click(cx.listener(|this, _, _, cx| this.reload_logs(cx))),
            )
            .child(
                Button::new("log-export")
                    .with_size(Size::Small)
                    .ghost()
                    .icon(icon(ActionIcon::Export))
                    .label("导出")
                    .tooltip("导出完整运行日志")
                    .on_click(cx.listener(|this, _, window, cx| this.export_logs(window, cx))),
            )
            .child(
                Button::new("log-clear")
                    .with_size(Size::Small)
                    .ghost()
                    .danger()
                    .icon(icon(ActionIcon::Clear))
                    .label("清空")
                    .tooltip("确认后清空运行日志")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.confirm_clear_logs(window, cx)),
                    ),
            );
        let list = if let Some(err) = &self.log_error {
            div()
                .p_4()
                .text_color(cx.theme().danger)
                .child(format!("{err} · 请点击刷新重试"))
                .into_any_element()
        } else if self.filtered_logs.is_empty() {
            Empty::new()
                .header(EmptyHeader::new().title(EmptyTitle::new().child(
                    if self.log_lines.is_empty() {
                        "暂无运行日志"
                    } else {
                        "当前筛选条件无匹配"
                    },
                )))
                .when(!self.log_lines.is_empty(), |e| {
                    e.child(Button::new("log-reset-filter").label("重置筛选").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.log_level_filter = LogLevelFilter::All;
                            this.log_search
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.apply_log_filter(cx);
                        }),
                    ))
                })
                .into_any_element()
        } else {
            let sizes = Rc::new(vec![size(px(100.0), px(34.0)); self.filtered_logs.len()]);
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .px_3()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "runtime-logs-vlist",
                        sizes,
                        move |view, range, _, cx| {
                            range
                                .map(|idx| {
                                    let row = &view.filtered_logs[idx];
                                    let tag = match row.level {
                                        LogLevel::Info => Tag::info(),
                                        LogLevel::Warn => Tag::warning(),
                                        LogLevel::Error => Tag::danger(),
                                    };
                                    h_flex()
                                        .id(("log-row", idx))
                                        .h(px(30.0))
                                        .w_full()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .px_2()
                                        .text_xs()
                                        .when(
                                            view.selected_log
                                                .as_ref()
                                                .is_some_and(|l| l.id == row.id),
                                            |e| e.bg(cx.theme().accent),
                                        )
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_log =
                                                this.filtered_logs.get(idx).cloned();
                                            cx.notify();
                                        }))
                                        .child(tag.with_size(Size::XSmall).child(row.level.label()))
                                        .when(!compact, |e| {
                                            e.child(
                                                div()
                                                    .w(px(150.0))
                                                    .flex_shrink_0()
                                                    .font_family("Consolas")
                                                    .truncate()
                                                    .child(row.timestamp.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .w(px(if compact { 70.0 } else { 100.0 }))
                                                .flex_shrink_0()
                                                .font_family("Consolas")
                                                .truncate()
                                                .child(row.source.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(row.message.clone()),
                                        )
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
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(toolbar)
            .child(Separator::horizontal())
            .child(list)
            .when_some(self.selected_log.clone(), |e, row| {
                e.child(
                    v_flex()
                        .flex_shrink_0()
                        .max_h(px(160.0))
                        .id("log-detail-scroll")
                        .overflow_y_scrollbar()
                        .p_3()
                        .gap_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_family("Consolas")
                                        .text_xs()
                                        .child(format!(
                                            "{} · {} · {}",
                                            row.timestamp,
                                            row.level.label(),
                                            row.source
                                        )),
                                )
                                .child(
                                    Button::new("log-copy")
                                        .with_size(Size::XSmall)
                                        .icon(icon(ActionIcon::Copy))
                                        .label("复制")
                                        .tooltip("复制完整日志消息")
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                row.message.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success("已复制日志消息"),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .children(self.selected_log.as_ref().map(|selected| {
                            div()
                                .text_sm()
                                .whitespace_normal()
                                .child(selected.message.clone())
                        })),
                )
            })
    }
}

impl Render for SettingsAndLogsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = TabBar::new("settings-tabs")
            .with_size(Size::Small)
            .selected_index(usize::from(self.active_tab == SettingsTab::Logs))
            .children(["常规设置", "运行日志"])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.active_tab = if *index == 0 {
                    SettingsTab::General
                } else {
                    SettingsTab::Logs
                };
                if this.active_tab == SettingsTab::Logs {
                    this.reload_logs(cx);
                }
                cx.notify();
            }));
        let header = page_header(
            "设置与日志",
            None,
            None,
            Some(tabs.into_any_element()),
            None,
            cx,
        );
        let body = match self.active_tab {
            SettingsTab::General => self.render_general_tab(window, cx).into_any_element(),
            SettingsTab::Logs => self.render_logs_tab(window, cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(header)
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
    fn log_selection_survives_new_rows_but_not_filter_removal() {
        let mut selected = mk_log(LogLevel::Warn, "hotkey", "完整消息");
        selected.id = "selected".into();
        let mut new = mk_log(LogLevel::Info, "app", "新日志");
        new.id = "new".into();
        let lines = vec![new.clone(), selected.clone()];
        assert_eq!(
            selected_log_after_filter(Some(&selected), &lines)
                .unwrap()
                .id,
            "selected"
        );
        assert!(selected_log_after_filter(Some(&selected), &[new]).is_none());
        assert!(selected_log_after_filter(None, &lines).is_none());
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
