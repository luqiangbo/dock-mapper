use crate::components::antd::empty_state::EmptyState;
use crate::components::antd::grid::{Col, Row};
use crate::components::antd::segmented::Segmented;
use crate::components::antd::setting_row::{SettingFlexCard, SettingPairCard};
use crate::components::autosave::{AUTOSAVE_DEBOUNCE_MS, AutoSaveTracker};
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, GeneralSettingsSnapshot};
use crate::themes::{
    DARK_THEME_CATALOG, LIGHT_THEME_CATALOG, ThemeCatalogEntry, resolve_dark_theme_name,
    resolve_light_theme_name,
};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use crate::themes::tokens::{DEFAULT_RADIUS, form_size};
use storage::config::{AppearanceOverrides, UiDensity};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Selectable as _, Sizable as _, Size,
    VirtualListScrollHandle, WindowExt as _, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::component::{
    group_box::{GroupBox, GroupBoxVariants as _},
    separator::Separator,
    tab::TabBar,
    ColorName,
    tag::Tag,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Task, Window, div, prelude::FluentBuilder as _, px, size,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPageEvent {
    GlobalReset,
}

impl EventEmitter<SettingsPageEvent> for SettingsAndLogsPage {}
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
        (Self::Info, "信息"),
        (Self::Warn, "警告"),
        (Self::Error, "错误"),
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

const CUSTOM_FONT_VALUE: &str = "__custom__";

const UI_FONT_PRESETS: &[(&str, &str)] = &[
    ("Microsoft YaHei UI", "微软雅黑 (Microsoft YaHei UI)"),
    ("Segoe UI", "Segoe UI"),
    ("PingFang SC", "苹方简体 (PingFang SC)"),
    ("Noto Sans SC", "思源黑体 (Noto Sans SC)"),
    ("Sarasa UI SC", "更纱黑体 (Sarasa UI SC)"),
    ("Consolas", "Consolas 等宽"),
    (CUSTOM_FONT_VALUE, "自定义字体…"),
];

#[derive(Clone, Debug)]
struct FontSelectItem {
    value: String,
    label: SharedString,
}

impl SelectItem for FontSelectItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

fn build_font_select_items() -> Vec<FontSelectItem> {
    UI_FONT_PRESETS
        .iter()
        .map(|&(value, label)| FontSelectItem {
            value: value.to_string(),
            label: label.into(),
        })
        .collect()
}

fn font_preset_selection_value(font: &str) -> String {
    let trimmed = font.trim();
    if UI_FONT_PRESETS
        .iter()
        .any(|&(v, _)| v != CUSTOM_FONT_VALUE && v.eq_ignore_ascii_case(trimmed))
    {
        UI_FONT_PRESETS
            .iter()
            .find(|&&(v, _)| v.eq_ignore_ascii_case(trimmed))
            .map(|&(v, _)| v.to_string())
            .unwrap_or_else(|| CUSTOM_FONT_VALUE.to_string())
    } else {
        CUSTOM_FONT_VALUE.to_string()
    }
}

#[derive(Clone, Debug)]
struct ThemeSelectItem {
    value: String,
    label: SharedString,
}

impl SelectItem for ThemeSelectItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

fn build_theme_select_items(catalog: &[ThemeCatalogEntry]) -> Vec<ThemeSelectItem> {
    catalog
        .iter()
        .map(|entry| ThemeSelectItem {
            value: entry.name.to_string(),
            label: entry.label.into(),
        })
        .collect()
}

#[derive(Clone, Debug)]
struct RetentionOption {
    days: u16,
    label: SharedString,
}

impl SelectItem for RetentionOption {
    type Value = u16;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.days
    }
}

fn build_retention_options() -> Vec<RetentionOption> {
    storage::monitor::PERIODS
        .iter()
        .copied()
        .map(|days| RetentionOption {
            days,
            label: format!("最近 {days} 天").into(),
        })
        .collect()
}

/// 常规设置与运行日志页：开机自启、关闭到托盘、外观模式与全量亮/暗双组主题、UI 字体、
/// 恢复默认，以及实时运行日志查看/筛选/清空/导出。
pub struct SettingsAndLogsPage {
    services: AppServices,
    active_tab: SettingsTab,
    draft: GeneralSettingsSnapshot,
    saved_snapshot: GeneralSettingsSnapshot,
    selected_log: Option<LogLine>,

    // Appearance & general inputs
    monitor_retention_select: Entity<SelectState<Vec<RetentionOption>>>,
    light_theme_select: Entity<SelectState<SearchableVec<ThemeSelectItem>>>,
    dark_theme_select: Entity<SelectState<SearchableVec<ThemeSelectItem>>>,
    font_select: Entity<SelectState<SearchableVec<FontSelectItem>>>,
    font_input: Entity<InputState>,
    accent_picker: Entity<ColorPickerState>,
    radius_slider: Entity<SliderState>,
    using_custom_font: bool,
    autosave: AutoSaveTracker,
    syncing_from_store: bool,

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

        let retention_opts = build_retention_options();
        let norm_days = storage::monitor::retention_days(draft.monitor_retention_days);
        let retention_idx = retention_opts
            .iter()
            .position(|o| o.days == norm_days)
            .unwrap_or(retention_opts.len().saturating_sub(1));
        let monitor_retention_select = cx.new(|cx| {
            SelectState::new(retention_opts, Some(IndexPath::new(retention_idx)), window, cx)
        });

        let light_items = build_theme_select_items(LIGHT_THEME_CATALOG);
        let initial_light = resolve_light_theme_name(&draft.light_theme_name);
        let initial_light_idx = light_items
            .iter()
            .position(|it| it.value == initial_light)
            .map(IndexPath::new)
            .or_else(|| Some(IndexPath::new(0)));
        let light_theme_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(light_items),
                initial_light_idx,
                window,
                cx,
            )
        });

        let dark_items = build_theme_select_items(DARK_THEME_CATALOG);
        let initial_dark = resolve_dark_theme_name(&draft.dark_theme_name);
        let initial_dark_idx = dark_items
            .iter()
            .position(|it| it.value == initial_dark)
            .map(IndexPath::new)
            .or_else(|| Some(IndexPath::new(0)));
        let dark_theme_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(dark_items),
                initial_dark_idx,
                window,
                cx,
            )
        });

        let font_items = build_font_select_items();
        let initial_font_val = font_preset_selection_value(&draft.ui_font);
        let using_custom_font = initial_font_val == CUSTOM_FONT_VALUE;
        let initial_font_idx = font_items
            .iter()
            .position(|it| it.value == initial_font_val)
            .map(IndexPath::new);
        let font_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(font_items),
                initial_font_idx,
                window,
                cx,
            )
        });
        let font_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入系统已安装字体名")
                .default_value(draft.ui_font.clone())
        });

        let log_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("按关键词或模块筛选日志…"));

        let mut subs = Vec::new();
        let accent_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let radius_slider = cx.new(|_| {
            SliderState::new().min(0.).max(12.).step(1.)
                .default_value(f32::from(draft.appearance.radius.unwrap_or(DEFAULT_RADIUS)))
        });
        subs.push(cx.subscribe_in(&accent_picker, window, |this, _, ev, window, cx| {
            let ColorPickerEvent::Change(color) = ev;
            let mut next = this.draft.appearance.clone();
            next.accent = color.map(|c| format!("#{:06X}", u32::from(c.to_rgb()) >> 8));
            this.save_design(next, false, window, cx);
        }));
        subs.push(cx.subscribe_in(&radius_slider, window, |this, _, ev, window, cx| {
            match ev {
                SliderEvent::Change(value) => {
                    let radius = value.start().round() as u8;
                    this.draft.appearance.radius = Some(radius);
                    crate::themes::tokens::preview_radius(radius, cx);
                }
                SliderEvent::Release(value) => {
                    let mut next = this.draft.appearance.clone();
                    next.radius = Some(value.start().round() as u8);
                    this.save_design(next, false, window, cx);
                }
            }
        }));
        subs.push(
            cx.subscribe_in(&light_theme_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(val)) = ev {
                    this.persist_appearance(None, Some(val.clone()), None, None, window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&dark_theme_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(val)) = ev {
                    this.persist_appearance(None, None, Some(val.clone()), None, window, cx);
                }
            }),
        );
        subs.push(cx.subscribe_in(&font_select, window, |this, _, ev, window, cx| {
            if let SelectEvent::Confirm(Some(val)) = ev {
                if val == CUSTOM_FONT_VALUE {
                    this.using_custom_font = true;
                    cx.notify();
                } else {
                    this.using_custom_font = false;
                    this.persist_appearance(None, None, None, Some(val.clone()), window, cx);
                }
            }
        }));
        subs.push(cx.subscribe_in(&log_search, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.apply_log_filter(cx);
            }
        }));
        subs.push(cx.subscribe_in(&font_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::Change) {
                this.schedule_autosave(window, cx);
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

        subs.push(cx.subscribe_in(
            &monitor_retention_select,
            window,
            |this, _, ev: &SelectEvent<Vec<RetentionOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(days)) = ev {
                    this.draft.monitor_retention_days = *days;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        let mut page = Self {
            services,
            active_tab: SettingsTab::General,
            saved_snapshot: draft.clone(),
            selected_log: None,
            draft,
            monitor_retention_select,
            light_theme_select,
            dark_theme_select,
            font_select,
            font_input,
            accent_picker,
            radius_slider,
            using_custom_font,
            autosave: AutoSaveTracker::default(),
            syncing_from_store: false,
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
        page.sync_design_controls(window, cx);
        page.reload_logs(cx);
        page
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn sync_design_controls(&self, window: &mut Window, cx: &mut Context<Self>) {
        let radius = self.draft.appearance.radius.unwrap_or(DEFAULT_RADIUS);
        self.radius_slider.update(cx, |s, cx| s.set_value(f32::from(radius), window, cx));
        let color = self.draft.appearance.accent.as_deref()
            .and_then(|s| s.strip_prefix('#'))
            .and_then(|s| u32::from_str_radix(s, 16).ok());
        self.accent_picker.update(cx, |s, cx| match color {
            Some(rgb) => s.set_value(gpui_kit::gpui::rgb(rgb), window, cx),
            None => s.clear_value(window, cx),
        });
    }

    fn save_design(
        &mut self,
        next: AppearanceOverrides,
        reset: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let defaults = reset.then(storage::config::AppConfig::<serde_json::Value>::default);
        let result = self.services.settings.save_appearance(
            defaults.as_ref().map(|d| d.theme.clone()),
            defaults.as_ref().map(|d| d.light_theme_name.clone()),
            defaults.as_ref().map(|d| d.dark_theme_name.clone()),
            defaults.map(|d| d.ui_font),
            Some(next),
        );
        match result {
            Ok(saved) => {
                if reset {
                    self.font_input.update(cx, |s, cx| s.set_value(saved.ui_font.clone(), window, cx));
                    self.saved_snapshot.ui_font = saved.ui_font.clone();
                }
                self.sync_saved_appearance(saved.clone(), window, cx);
                self.services.router.apply_theme_and_font(
                    saved.theme_mode, saved.light_theme_name, saved.dark_theme_name, saved.ui_font,
                );
            }
            Err(err) => {
                self.draft.appearance = self.saved_snapshot.appearance.clone();
                self.sync_design_controls(window, cx);
                crate::themes::tokens::preview_radius(
                    self.draft.appearance.radius.unwrap_or(DEFAULT_RADIUS), cx,
                );
                window.push_notification(Notification::error(format!("外观保存失败，已恢复，请重试。{err}")), cx);
            }
        }
        cx.notify();
    }

    // Commit only appearance; other unsaved form inputs stay in the draft.
    fn persist_appearance(
        &mut self,
        theme: Option<String>,
        light_theme_name: Option<String>,
        dark_theme_name: Option<String>,
        font: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change_font = font.is_some();
        match self
            .services
            .settings
            .save_appearance(theme, light_theme_name, dark_theme_name, font, None)
        {
            Ok(saved) => {
                self.sync_saved_appearance(saved.clone(), window, cx);
                if change_font {
                    self.font_input
                        .update(cx, |i, cx| i.set_value(saved.ui_font.clone(), window, cx));
                }
                self.services.router.apply_theme_and_font(
                    saved.theme_mode,
                    saved.light_theme_name,
                    saved.dark_theme_name,
                    saved.ui_font,
                );
            }
            Err(err) => {
                self.sync_saved_appearance(self.saved_snapshot.clone(), window, cx);
                window.push_notification(Notification::error(format!("保存外观偏好失败：{err}")), cx);
            }
        }
        cx.notify();
    }

    // A titlebar theme change must never commit or discard custom-font/form drafts.
    pub fn sync_saved_appearance(
        &mut self,
        saved: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let font_was_clean = self.font_input.read(cx).value().trim() == self.saved_snapshot.ui_font;
        let light_val = resolve_light_theme_name(&saved.light_theme_name).to_string();
        let dark_val = resolve_dark_theme_name(&saved.dark_theme_name).to_string();
        self.draft.theme_mode = saved.theme_mode.clone();
        self.draft.appearance = saved.appearance.clone();
        self.saved_snapshot.appearance = saved.appearance;
        self.sync_design_controls(window, cx);
        self.draft.light_theme_name = light_val.clone();
        self.draft.dark_theme_name = dark_val.clone();
        self.draft.ui_font = saved.ui_font.clone();
        self.saved_snapshot.theme_mode = saved.theme_mode;
        self.saved_snapshot.light_theme_name = light_val.clone();
        self.saved_snapshot.dark_theme_name = dark_val.clone();
        self.saved_snapshot.ui_font = saved.ui_font.clone();
        self.light_theme_select
            .update(cx, |s, cx| s.set_selected_value(&light_val, window, cx));
        self.dark_theme_select
            .update(cx, |s, cx| s.set_selected_value(&dark_val, window, cx));
        if font_was_clean {
            let sel_val = font_preset_selection_value(&saved.ui_font);
            self.using_custom_font = sel_val == CUSTOM_FONT_VALUE;
            self.font_select
                .update(cx, |s, cx| s.set_selected_value(&sel_val, window, cx));
            self.font_input
                .update(cx, |i, cx| i.set_value(saved.ui_font, window, cx));
        }
        cx.notify();
    }

    fn collect_general_fields(
        &self,
        base: &GeneralSettingsSnapshot,
        cx: &Context<Self>,
    ) -> GeneralSettingsSnapshot {
        let mut next = base.clone();
        next.autostart = self.draft.autostart;
        next.minimize_to_tray = self.draft.minimize_to_tray;
        next.monitor_retention_days = self.draft.monitor_retention_days;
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
        let norm_days = storage::monitor::retention_days(snap.monitor_retention_days);
        self.monitor_retention_select
            .update(cx, |s, cx| s.set_selected_value(&norm_days, window, cx));
        let light_val = resolve_light_theme_name(&snap.light_theme_name).to_string();
        let dark_val = resolve_dark_theme_name(&snap.dark_theme_name).to_string();
        self.light_theme_select
            .update(cx, |s, cx| s.set_selected_value(&light_val, window, cx));
        self.dark_theme_select
            .update(cx, |s, cx| s.set_selected_value(&dark_val, window, cx));
        let sel_val = font_preset_selection_value(&snap.ui_font);
        self.using_custom_font = sel_val == CUSTOM_FONT_VALUE;
        self.font_select
            .update(cx, |s, cx| s.set_selected_value(&sel_val, window, cx));
        self.font_input
            .update(cx, |i, cx| i.set_value(snap.ui_font.clone(), window, cx));
        self.saved_snapshot = snap.clone();
        self.draft = snap;
        self.sync_design_controls(window, cx);
        cx.notify();
    }

    fn schedule_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing_from_store {
            return;
        }
        let generation = self.autosave.mark_pending();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTOSAVE_DEBOUNCE_MS))
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                if !view.autosave.accepts(generation) {
                    return;
                }
                view.commit_autosave(generation, window, cx);
            });
        })
        .detach();
    }

    fn commit_autosave(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.services.settings.load_settings();
        let next = self.collect_general_fields(&latest, cx);
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.services.router.apply_theme_and_font(
                    saved.theme_mode.clone(),
                    saved.light_theme_name.clone(),
                    saved.dark_theme_name.clone(),
                    saved.ui_font.clone(),
                );
                self.saved_snapshot = saved.clone();
                self.draft = saved;
                if warnings.is_empty() {
                    self.autosave.mark_saved(generation);
                } else {
                    self.autosave.mark_conflict(generation, warnings.join("；"));
                }
                cx.notify();
            }
            Err(err) => {
                self.autosave.mark_conflict(generation, err.clone());
                window.push_notification(Notification::error(format!("自动保存失败：{err}")), cx);
                cx.notify();
            }
        }
    }

    fn confirm_reset_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("一键重置全应用默认设置")
                .description("将把全局快捷键（Ctrl+1..5 / Ctrl+Shift+U）、截图与标注/录屏/贴图参数、剪贴板规则、桌面宠物配置、任务栏挂件布局、翻译引擎（含 API 密钥与术语表）、监控记录保留期限（14 天）、按键映射本地规则及外观主题（Default Light / Default Dark）与字体全部恢复默认；仅保留截图与剪贴板历史记录。确认继续吗？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("确认重置")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| match this.services.settings.reset_defaults() {
                        Ok((saved, warnings)) => {
                            this.autosave.reset_saved();
                            this.services.router.apply_theme_and_font(
                                saved.theme_mode.clone(),
                                saved.light_theme_name.clone(),
                                saved.dark_theme_name.clone(),
                                saved.ui_font.clone(),
                            );
                            this.syncing_from_store = true;
                            this.sync_inputs_from_draft(saved, window, cx);
                            this.syncing_from_store = false;
                            cx.emit(SettingsPageEvent::GlobalReset);
                            let notice = if warnings.is_empty() {
                                Notification::success("已恢复默认设置")
                            } else {
                                Notification::warning(format!("默认设置已保存，部分操作未生效：{}", warnings.join("；")))
                            };
                            window.push_notification(notice, cx);
                        }
                        Err(err) => {
                            window.push_notification(
                                Notification::error(format!("一键重置失败：{err}")),
                                cx,
                            );
                        }
                    });
                    true
                })
        });
    }

    fn reload_logs(&mut self, cx: &mut Context<Self>) {
        match self.services.storage.logs.refresh_recent(&mut self.log_lines) {
            Ok(()) => {
                self.log_error = None;
                self.apply_log_filter(cx);
            }
            Err(err) => {
                self.selected_log = None;
                self.log_error = Some(err);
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
                .cancel_text("取消")
                .ok_text("确认清空")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| this.clear_logs(window, cx));
                    true
                })
        });
    }

    fn clear_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.storage.logs.clear() {
            Ok(()) => {
                self.log_lines.clear();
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
        let logs = self.services.storage.logs.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if !dir.exists() {
                        std::fs::create_dir_all(&dir)
                            .map_err(|e| format!("创建保存目录失败：{e}"))?;
                    }
                    let path = storage::config::unique_output_path_for_name(
                        &dir,
                        "dockmapper-runtime-logs.txt",
                    );
                    let text = logs.all_text()?;
                    storage::paths::write_atomic(&path, text.as_bytes())?;
                    Ok::<std::path::PathBuf, String>(path)
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| match res {
                Ok(path) => window.push_notification(
                    Notification::success(format!("日志已导出到 {}", path.display())),
                    cx,
                ),
                Err(err) => window
                    .push_notification(Notification::error(format!("导出日志失败：{err}")), cx),
            }) {
                tracing::debug!("日志导出回写时视图已释放：{err}");
            }
        })
        .detach();
    }

    fn render_general_tab(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {

        let behavior_rows = v_flex()
            .gap_2p5()
            .child(
                SettingFlexCard::new()
                    .child(
                        Switch::new(("settings-behavior", 0usize)).cursor_pointer()
                            .accessibility_label("开机自动启动")
                            .tooltip("登录 Windows 后自动后台启动")
                            .with_size(Size::Small)
                            .checked(self.draft.autostart)
                            .label("开机自动启动")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.autostart = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new(("settings-behavior", 1usize)).cursor_pointer()
                            .accessibility_label("关闭到托盘")
                            .tooltip("关闭主窗口时隐藏至系统托盘")
                            .with_size(Size::Small)
                            .checked(self.draft.minimize_to_tray)
                            .label("关闭到托盘")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.minimize_to_tray = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    ),
            )
            .child(
                SettingPairCard::new().item(
                    "监控记录保留时长",
                    div()
                        .w(px(150.0))
                        .child(Select::new(&self.monitor_retention_select).cursor_pointer().with_size(crate::themes::tokens::form_size(cx))),
                ),
            );

        let behavior_card = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .id("settings-behavior-group")
            .fill()
            .min_w_0()
            .title("应用行为")
            .child(behavior_rows);

        let theme_index = match self.draft.theme_mode.as_str() {
            "light" => 0,
            "dark" => 1,
            _ => 2,
        };
        let size = form_size(cx);
        let design = &self.draft.appearance;
        let densities = [UiDensity::Compact, UiDensity::Standard, UiDensity::Spacious];
        let density_index = densities.iter().position(|v| *v == design.density).unwrap_or(1);
        let radius = design.radius.unwrap_or(DEFAULT_RADIUS);
        let color_row = h_flex()
            .gap_2()
            .flex_wrap()
            .children([0x007AFFu32, 0x7857DA, 0xD44077, 0xC95B18, 0x00856A]
                .into_iter().enumerate().map(|(idx, color)| {
                    let hex = format!("#{color:06X}");
                    Button::new(("accent", idx))
                        .ghost()
                        .with_size(Size::Small)
                        .selected(design.accent.as_ref() == Some(&hex))
                        .tooltip(hex.clone())
                        .accessibility_label(format!("强调色 {hex}"))
                        .child(div().size_4().rounded_full().bg(gpui_kit::gpui::rgb(color)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = this.draft.appearance.clone();
                            next.accent = Some(hex.clone());
                            this.save_design(next, false, window, cx);
                        }))
                }))
            .child(ColorPicker::new(&self.accent_picker)
                .accessibility_label("自定义强调色")
                .with_size(crate::themes::tokens::swatch_size(size)))
            .child(Button::new("accent-auto").ghost().with_size(Size::Small)
                .label("跟随主题").selected(design.accent.is_none())
                .on_click(cx.listener(|this, _, window, cx| {
                    let mut next = this.draft.appearance.clone();
                    next.accent = None;
                    this.save_design(next, false, window, cx);
                })));

        let theme_pair_row = SettingPairCard::new()
            .item_min_width(210.0)
            .item(
                "亮色主题",
                div().w(px(155.0)).child(
                    Select::new(&self.light_theme_select).cursor_pointer()
                        .with_size(size)
                        .placeholder("选择亮色主题"),
                ),
            )
            .item(
                "暗色主题",
                div().w(px(155.0)).child(
                    Select::new(&self.dark_theme_select).cursor_pointer()
                        .with_size(size)
                        .placeholder("选择暗色主题"),
                ),
            );

        let modes = h_flex().gap_2().flex_wrap().children(
            ["浅色", "深色", "自动"].into_iter().enumerate().map(|(idx, name)| {
                let preview = h_flex().gap_1().children((0..2).map(|side| {
                    let dark = idx == 1 || (idx == 2 && side == 1);
                    div().w(px(22.)).h(px(28.))
                        .rounded(cx.theme().radius * 0.5)
                        .bg(gpui_kit::gpui::rgb(if dark { 0x24272D } else { 0xF5F6F8 }))
                        .border_1().border_color(cx.theme().border)
                        .p_1()
                        .child(div().h_1().w_full().rounded_full().bg(cx.theme().chart_1))
                }));
                Button::new(("appearance-mode", idx))
                    .selected(idx == theme_index)
                    .accessibility_label(name)
                    .tooltip(if idx == 2 { "跟随系统外观" } else { name })
                    .h(px(66.))
                    .child(v_flex().items_center().gap_1().child(preview)
                        .child(div().text_xs().child(name)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.persist_appearance(
                            Some(["light", "dark", "system"][idx].into()),
                            None, None, None, window, cx,
                        );
                    }))
            }),
        );
        let appearance_card = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .id("settings-appearance")
            .fill()
            .min_w_0()
            .title("外观与主题")
            .child(modes)
            .child(theme_pair_row)
            .child(SettingPairCard::new().item("强调色", color_row))
            .child(SettingPairCard::new().item(
                "界面密度",
                Segmented::new("design-density")
                    .selected(density_index)
                    .options(["紧凑", "标准", "宽松"])
                    .on_change(cx.listener(move |this, idx: &usize, window, cx| {
                        let mut next = this.draft.appearance.clone();
                        next.density = densities[*idx];
                        this.save_design(next, false, window, cx);
                    })),
            ))
            .child(SettingPairCard::new().item(
                "圆角",
                h_flex().gap_2().items_center()
                    .child(div().w(px(144.)).child(Slider::new(&self.radius_slider)))
                    .child(div().w(px(42.)).text_sm().child(format!("{radius} px"))),
            ))
            .child(
                SettingPairCard::new().item(
                    "界面字体",
                    div().w(px(210.0)).child(
                        Select::new(&self.font_select).cursor_pointer()
                            .with_size(size)
                            .placeholder("选择界面字体"),
                    ),
                ),
            )
            .when(self.using_custom_font, |el| {
                el.child(
                    SettingPairCard::new().item(
                        "自定义字体名",
                        div()
                            .w(px(210.0))
                            .child(Input::new(&self.font_input).with_size(size)),
                    ),
                )
            })
            .child(h_flex().justify_end().child(
                Button::new("reset-appearance").ghost().with_size(size)
                    .label("恢复默认外观")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_design(AppearanceOverrides::default(), true, window, cx);
                    })),
            ));

        let grid_body = Row::new()
            .gutter(16.0)
            .col(Col::new(24).lg(12).child(appearance_card))
            .col(Col::new(24).lg(12).child(behavior_card));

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
                    .px(px(crate::themes::tokens::page_px(cx)))
                    .py(px(crate::themes::tokens::page_py(cx)))
                    .child(grid_body),
            )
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
                    .child(
                        Input::new(&self.log_search)
                            .with_size(crate::themes::tokens::form_size(cx))
                            .prefix(
                                Icon::new(icon(ActionIcon::Search))
                                    .small()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .cleanable(true),
                    ),
            )
            .child(
                TabBar::new("log-level")
                    .pill()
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
            .child(Tag::color(ColorName::Gray).child(format!("{} 条", self.filtered_logs.len())))
            .when(self.log_error.is_some(), |row| row.child(
                Button::new("log-retry").with_size(Size::Small).label("重试")
                    .on_click(cx.listener(|this, _, _, cx| this.reload_logs(cx))),
            ))
            .child(
                Button::new("log-export").cursor_pointer()
                    .with_size(Size::Small)
                    .label("导出")
                    .tooltip("导出完整运行日志")
                    .on_click(cx.listener(|this, _, window, cx| this.export_logs(window, cx))),
            )
            .child(
                Button::new("log-clear").cursor_pointer()
                    .with_size(Size::Small)
                    .danger()
                    .label("清空")
                    .tooltip("确认后清空运行日志")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.confirm_clear_logs(window, cx)),
                    ),
            );
        let list = if let Some(err) = &self.log_error {
            div()
                .p_4()
                .child(
                    Alert::error("settings-log-error", err.clone())
                        .title("读取日志失败"),
                )
                .into_any_element()
        } else if self.filtered_logs.is_empty() {
            let mut empty = EmptyState::new(
                if self.log_lines.is_empty() {
                    ActionIcon::List
                } else {
                    ActionIcon::Search
                },
                if self.log_lines.is_empty() {
                    "暂无运行日志"
                } else {
                    "当前筛选条件无匹配"
                },
            );
            if !self.log_lines.is_empty() {
                empty = empty.action(
                    Button::new("log-reset-filter").cursor_pointer()
                        .with_size(Size::Small)
                        .ghost()
                        .label("重置筛选")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.log_level_filter = LogLevelFilter::All;
                            this.log_search
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.apply_log_filter(cx);
                        })),
                );
            }
            empty.into_any_element()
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
                                        LogLevel::Info => Tag::color(ColorName::Blue),
                                        LogLevel::Warn => Tag::color(ColorName::Amber),
                                        LogLevel::Error => Tag::color(ColorName::Red),
                                    };
                                    h_flex()
                                        .id(("log-row", idx))
                                        .h(px(30.0))
                                        .w_full()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .px_2()
                                        .rounded(cx.theme().radius)
                                        .text_sm()
                                        .when(
                                            view.selected_log
                                                .as_ref()
                                                .is_some_and(|l| l.id == row.id),
                                            |e| e.bg(cx.theme().list_active),
                                        )
                                        .hover(|e| e.bg(cx.theme().list_hover))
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
                                    Clipboard::new("log-copy")
                                        .with_size(Size::XSmall)
                                        .label("复制")
                                        .tooltip("复制完整日志")
                                        .value(row.message.clone()),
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
            .pill()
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
        let control_size = form_size(cx);
        let header_actions = (self.active_tab == SettingsTab::General).then(|| {
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new("set-reset-all").cursor_pointer()
                        .with_size(control_size)
                        .danger()
                        .label("一键重置")
                        .tooltip("确认后将全应用各模块设置恢复默认值（保留历史数据）")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_reset_defaults(window, cx)
                        })),
                )
                .into_any_element()
        });
        let header = page_header(
            "设置与日志",
            None,
            None,
            Some(tabs.into_any_element()),
            header_actions,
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
