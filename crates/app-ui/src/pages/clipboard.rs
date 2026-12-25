mod qr_share;

use crate::components::autosave::{AUTOSAVE_DEBOUNCE_MS, AutoSaveTracker};
use crate::components::hotkey_picker::{
    HotkeyPicker, HotkeyPickerEvent, canonicalize_hotkey,
};
use crate::components::antd::empty_state::EmptyState;
use crate::components::antd::image_preview::{
    ImagePreviewModal, PreviewActionCallbacks, PreviewImageItem, open_image_preview_dialog,
};
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::pages::history::{distribute_masonry_columns, masonry_columns_for_width};
use crate::services::{AppServices, GeneralSettingsSnapshot, format_bytes, make_valid_pin_id};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::ColorName;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Task, WeakEntity,
    Window, div, img, prelude::FluentBuilder as _, px, rgb,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use storage::clipboard::store::{self, ClipboardItem};

static CLIPBOARD_PIN_SEQ: AtomicU64 = AtomicU64::new(1);

pub const CLIPBOARD_PAGE_LIMIT: usize = 300;
const DEFAULT_QUICK_PASTE_HOTKEY: &str = "Ctrl+Shift+U";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipboardTab {
    History,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardFilter {
    All,
    Text,
    Image,
    Code,
    Favorite,
}

impl ClipboardFilter {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::All, "全部"),
        (Self::Text, "文本"),
        (Self::Image, "图片"),
        (Self::Code, "代码"),
        (Self::Favorite, "收藏"),
    ];

    pub fn as_store_filter(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Text => "text",
            Self::Image => "image",
            Self::Code => "code",
            Self::Favorite => "favorite",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|(f, _)| *f == self).unwrap_or(0)
    }
}

/// 瀑布流视觉展示类型（在底层存储类型之上细分链接与颜色卡片）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCardKind {
    Image,
    Code,
    Link,
    Color(u32),
    Ocr,
    Text,
}

/// 解析 `#RGB` / `#RRGGBB` / `#RRGGBBAA` 为 24-bit `0xRRGGBB`。
pub fn parse_hex_color(raw: &str) -> Option<u32> {
    let s = raw.trim();
    let hex = s.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
        }
        _ => None,
    }
}

pub fn classify_clipboard_card(item: &ClipboardItem) -> ClipboardCardKind {
    if item.kind == "image" || item.has_image {
        return ClipboardCardKind::Image;
    }
    if item.kind == "code" {
        return ClipboardCardKind::Code;
    }
    if item.kind == "ocr" {
        return ClipboardCardKind::Ocr;
    }
    let trimmed = item.content.trim();
    if let Some(hex_rgb) = parse_hex_color(trimmed) {
        return ClipboardCardKind::Color(hex_rgb);
    }
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return ClipboardCardKind::Link;
    }
    ClipboardCardKind::Text
}

/// 按类型、图片宽高比或文本行数估算瀑布流卡片高度（纯函数，便于单测）。
pub fn estimate_clipboard_card_height(item: &ClipboardItem, col_width: f32) -> f32 {
    let kind = classify_clipboard_card(item);
    match kind {
        ClipboardCardKind::Image => {
            let w = item.width.unwrap_or(16).max(1) as f32;
            let h = item.height.unwrap_or(9).max(1) as f32;
            let media_h = (col_width.max(160.0) * (h / w)).clamp(100.0, 260.0);
            media_h + 62.0
        }
        ClipboardCardKind::Color(_) => 136.0,
        ClipboardCardKind::Link => 112.0,
        ClipboardCardKind::Code | ClipboardCardKind::Ocr | ClipboardCardKind::Text => {
            let lines = item.content.lines().count().clamp(1, 8);
            let char_rows = (item.content.chars().count() / 28).clamp(1, 7);
            let visual_rows = lines.max(char_rows).min(8) as f32;
            (72.0 + visual_rows * 19.0).clamp(96.0, 236.0)
        }
    }
}

/// 纯函数剪贴板条目内存筛选（便于 UI 快速响应与单测验证）。
pub fn filter_clipboard_items(
    items: &[ClipboardItem],
    filter: ClipboardFilter,
    query: &str,
) -> Vec<ClipboardItem> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();

    items
        .iter()
        .filter(|item| {
            let matches_cat = match filter {
                ClipboardFilter::All => true,
                ClipboardFilter::Text => item.kind == "text" || item.kind == "ocr",
                ClipboardFilter::Image => item.kind == "image",
                ClipboardFilter::Code => item.kind == "code",
                ClipboardFilter::Favorite => item.favorite,
            };
            if !matches_cat {
                return false;
            }
            if tokens.is_empty() {
                return true;
            }
            let content = item.content.to_lowercase();
            let preview = item.preview.to_lowercase();
            let app = item
                .source_app
                .as_deref()
                .map(str::to_lowercase)
                .unwrap_or_default();
            tokens
                .iter()
                .all(|t| content.contains(t) || preview.contains(t) || app.contains(t))
        })
        .cloned()
        .collect()
}

fn card_kind_tag(kind: ClipboardCardKind) -> Tag {
    match kind {
        ClipboardCardKind::Image => Tag::color(ColorName::Blue).small().child("图片"),
        ClipboardCardKind::Code => Tag::color(ColorName::Indigo).small().child("代码"),
        ClipboardCardKind::Link => Tag::color(ColorName::Cyan).small().child("链接"),
        ClipboardCardKind::Color(_) => Tag::color(ColorName::Amber).small().child("颜色"),
        ClipboardCardKind::Ocr => Tag::color(ColorName::Green).small().child("OCR"),
        ClipboardCardKind::Text => Tag::color(ColorName::Gray).small().child("文本"),
    }
}

fn preview_excerpt(content: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = String::new();
    let mut line_count = 0usize;
    let mut truncated = false;
    for line in content.lines() {
        if line_count >= max_lines {
            truncated = true;
            break;
        }
        if line_count > 0 {
            out.push('\n');
        }
        let rem = max_chars.saturating_sub(out.chars().count());
        if rem == 0 {
            truncated = true;
            break;
        }
        let taken: String = line.chars().take(rem).collect();
        if taken.len() < line.len() {
            truncated = true;
        }
        out.push_str(&taken);
        line_count += 1;
    }
    if truncated {
        out.push('…');
    }
    out
}

/// 剪贴板历史与设置页面（自适应多列瀑布流 + `Clipboard` 一键复制 + `Dialog` 长内容查看 + 剪贴板快捷键/监听配置）。
pub struct ClipboardPage {
    services: AppServices,
    active_tab: ClipboardTab,
    items: Vec<ClipboardItem>,
    selected_id: Option<String>,
    loading: bool,
    load_task: Option<Task<()>>,
    load_error: Option<String>,
    image_paths: HashMap<String, PathBuf>,
    search_task: Option<Task<()>>,
    filter: ClipboardFilter,
    search_input: Entity<InputState>,
    settings_draft: GeneralSettingsSnapshot,
    settings_saved: GeneralSettingsSnapshot,
    paste_hotkey: Entity<HotkeyPicker>,
    hotkey_warnings: Vec<String>,
    settings_autosave: AutoSaveTracker,
    syncing_settings: bool,
    focus_handle: FocusHandle,
    last_clipboard_rev: u64,
    active_preview: Option<WeakEntity<ImagePreviewModal>>,
    _subs: Vec<Subscription>,
    _watch_task: Task<()>,
}

impl ClipboardPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings_draft = services.settings.load_settings();
        let paste_hotkey = cx.new(|cx| {
            HotkeyPicker::new(
                &settings_draft.quick_paste_shortcut,
                DEFAULT_QUICK_PASTE_HOTKEY,
                window,
                cx,
            )
        });
        let hotkey_sub = cx.subscribe_in(
            &paste_hotkey,
            window,
            |this, _, _: &HotkeyPickerEvent, window, cx| {
                this.schedule_settings_autosave(window, cx);
            },
        );
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索文本、代码或来源应用..."));
        let search_sub = cx.subscribe_in(&search_input, window, |this, _, ev, _, cx| {
            match ev {
                InputEvent::PressEnter { .. } => {
                    this.search_task = None;
                    this.reload(cx);
                }
                InputEvent::Change => {
                    this.search_task = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                        if let Err(err) = this.update(cx, |view, cx| view.reload(cx)) {
                            tracing::debug!("剪贴板搜索窗口已关闭：{err}");
                        }
                    }));
                }
                _ => {}
            }
        });

        let live = services.live.clone();
        let init_rev = live.clipboard_rev();
        let watch_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                let rev = live.clipboard_rev();
                let alive = this.update(cx, |view, cx| {
                    if rev != view.last_clipboard_rev {
                        view.last_clipboard_rev = rev;
                        view.reload(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let mut page = Self {
            services,
            active_tab: ClipboardTab::History,
            items: Vec::new(),
            selected_id: None,
            loading: true,
            load_task: None,
            load_error: None,
            image_paths: HashMap::new(),
            search_task: None,
            filter: ClipboardFilter::All,
            search_input,
            settings_saved: settings_draft.clone(),
            settings_draft,
            paste_hotkey,
            hotkey_warnings: Vec::new(),
            settings_autosave: AutoSaveTracker::default(),
            syncing_settings: false,
            focus_handle: cx.focus_handle(),
            last_clipboard_rev: init_rev,
            active_preview: None,
            _subs: vec![search_sub, hotkey_sub],
            _watch_task: watch_task,
        };
        page.reload(cx);
        page
    }

    pub fn reload_settings_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.services.settings.load_settings();
        self.sync_settings_from_snapshot(saved, window, cx);
    }

    fn sync_settings_from_snapshot(
        &mut self,
        snap: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_hotkey.update(cx, |picker, cx| {
            picker.set_value(&snap.quick_paste_shortcut, window, cx);
        });
        self.settings_saved = snap.clone();
        self.settings_draft = snap;
        cx.notify();
    }

    fn collect_clipboard_settings(
        &self,
        base: &GeneralSettingsSnapshot,
        cx: &Context<Self>,
    ) -> GeneralSettingsSnapshot {
        let mut next = base.clone();
        next.quick_paste_shortcut = self.paste_hotkey.read(cx).value();
        next.clipboard_enabled = self.settings_draft.clipboard_enabled;
        next.clipboard_record_images = self.settings_draft.clipboard_record_images;
        next
    }

    fn settings_dirty(&self, cx: &Context<Self>) -> bool {
        let mut baseline = self.settings_saved.clone();
        baseline.quick_paste_shortcut = canonicalize_hotkey(
            &baseline.quick_paste_shortcut,
            DEFAULT_QUICK_PASTE_HOTKEY,
        );
        self.collect_clipboard_settings(&baseline, cx) != baseline
    }

    fn schedule_settings_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing_settings {
            return;
        }
        let generation = self.settings_autosave.mark_pending();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTOSAVE_DEBOUNCE_MS))
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                if !view.settings_autosave.accepts(generation) {
                    return;
                }
                view.commit_settings_autosave(generation, window, cx);
            });
        })
        .detach();
    }

    fn commit_settings_autosave(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.services.settings.load_settings();
        let next = self.collect_clipboard_settings(&latest, cx);
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.hotkey_warnings = warnings.clone();
                self.settings_saved = saved.clone();
                self.settings_draft = saved;
                if warnings.is_empty() {
                    self.settings_autosave.mark_saved(generation);
                } else {
                    self.settings_autosave.mark_conflict(generation, warnings.join("；"));
                }
                cx.notify();
            }
            Err(err) => {
                self.settings_autosave.mark_conflict(generation, err.clone());
                window.push_notification(
                    Notification::error(format!("自动保存剪贴板设置失败：{err}")),
                    cx,
                );
                cx.notify();
            }
        }
    }

    fn reset_clipboard_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.services.settings.load_settings();
        next.quick_paste_shortcut = "Control+Shift+U".into();
        next.clipboard_enabled = true;
        next.clipboard_record_images = true;
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.hotkey_warnings = warnings;
                self.settings_autosave.reset_saved();
                self.sync_settings_from_snapshot(saved, window, cx);
                window.push_notification(Notification::success("已恢复剪贴板默认设置"), cx);
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(format!("恢复默认失败：{err}")),
                    cx,
                );
            }
        }
    }

    fn render_settings_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_w: f32 = window.viewport_size().width.into();
        let expanded = win_w >= 1280.0;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        let hotkey_card = GroupBox::new()
            .id("clip-settings-hotkey")
            .fill()
            .min_w_0()
            .title("快捷粘贴热键")
            .when(!self.hotkey_warnings.is_empty(), |box_el| {
                box_el.child(
                    Alert::warning("clip-hotkey-warn", self.hotkey_warnings.join("；"))
                        .title("热键冲突"),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(div().text_sm().font_medium().text_color(fg).child("快捷粘贴快捷键"))
                    .child(div().w_full().max_w(px(380.0)).child(self.paste_hotkey.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("在任意应用窗口按下此组合键，即可呼出快捷粘贴浮窗并一键回填。"),
                    ),
            );

        let monitor_card = GroupBox::new()
            .id("clip-settings-monitor")
            .fill()
            .min_w_0()
            .title("历史监听与记录")
            .child(
                v_flex()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(div().text_sm().text_color(fg).child("启用剪贴板历史监听"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("自动记录复制的文本、代码、链接与颜色"),
                                    ),
                            )
                            .child(
                                Switch::new("clip-cfg-enabled")
                                    .with_size(Size::Small)
                                    .checked(self.settings_draft.clipboard_enabled)
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.settings_draft.clipboard_enabled = *value;
                                        this.schedule_settings_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(Separator::horizontal())
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(div().text_sm().text_color(fg).child("剪贴板记录图片"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("开启监听时同时归档剪贴板位图与截图"),
                                    ),
                            )
                            .child(
                                Switch::new("clip-cfg-images")
                                    .with_size(Size::Small)
                                    .disabled(!self.settings_draft.clipboard_enabled)
                                    .checked(self.settings_draft.clipboard_record_images)
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.settings_draft.clipboard_record_images = *value;
                                        this.schedule_settings_autosave(window, cx);
                                    })),
                            ),
                    ),
            );

        let grid = if expanded {
            h_flex()
                .w_full()
                .min_w_0()
                .gap_4()
                .items_start()
                .child(div().flex_1().min_w_0().child(hotkey_card))
                .child(div().flex_1().min_w_0().child(monitor_card))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_4()
                .child(hotkey_card)
                .child(monitor_card)
                .into_any_element()
        };

        div()
            .id("clip-settings-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .px_6()
            .py_4()
            .child(grid)
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().to_string();
        let filter = self.filter;
        let db = self.services.storage.database.clone();
        let media_dir = self.media_dir();
        self.loading = self.items.is_empty();
        cx.notify();

        self.load_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let query_opt = (!query.trim().is_empty()).then_some(query.as_str());
                    let store_filter = match filter {
                        ClipboardFilter::Text => "all",
                        other => other.as_store_filter(),
                    };
                    let mut rows = store::list_items(
                        &db,
                        store_filter,
                        query_opt,
                        CLIPBOARD_PAGE_LIMIT as u32,
                    )?;
                    if filter == ClipboardFilter::Text {
                        rows.retain(|item| item.kind == "text" || item.kind == "ocr");
                    }
                    let paths: HashMap<String, PathBuf> = rows
                        .iter()
                        .filter(|row| row.has_image)
                        .filter_map(|row| {
                            store::image_file_path(&db, &media_dir, &row.id, true)
                                .ok()
                                .map(|p| (row.id.clone(), p))
                        })
                        .collect();
                    Ok::<(Vec<ClipboardItem>, HashMap<String, PathBuf>), String>((rows, paths))
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok((rows, paths)) => {
                        view.load_error = None;
                        view.image_paths = paths;
                        view.items = rows;
                        if let Some(sel) = &view.selected_id {
                            if !view.items.iter().any(|it| &it.id == sel) {
                                view.selected_id = view.items.first().map(|it| it.id.clone());
                            }
                        } else {
                            view.selected_id = view.items.first().map(|it| it.id.clone());
                        }
                    }
                    Err(err) => {
                        view.load_error = Some(format!("读取失败：{err}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("加载剪贴板完成时视图已关闭：{err}");
            }
        }));
    }

    fn has_active_filters(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.filter != ClipboardFilter::All
            || !self.search_input.read(cx).value().trim().is_empty()
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = ClipboardFilter::All;
        self.search_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.reload(cx);
    }

    fn media_dir(&self) -> PathBuf {
        self.services.storage.root.join("clipboard")
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected_id.as_deref()?;
        self.items.iter().position(|it| it.id == id)
    }

    fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len();
        let cur = self.selected_index().unwrap_or(0);
        let next = if delta < 0 {
            cur.saturating_sub(delta.unsigned_abs())
        } else {
            (cur + delta as usize).min(len - 1)
        };
        self.selected_id = Some(self.items[next].id.clone());
        cx.notify();
    }

    fn available_content_width(window: &Window, bp: Breakpoint) -> f32 {
        let viewport_w: f32 = window.viewport_size().width.into();
        let sidebar_w = if bp.is_compact() { 64.0 } else { 208.0 };
        (viewport_w - sidebar_w - 32.0).max(280.0)
    }

    fn open_image_preview(&mut self, target_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let image_items: Vec<&ClipboardItem> = self
            .items
            .iter()
            .filter(|i| matches!(classify_clipboard_card(i), ClipboardCardKind::Image))
            .collect();
        let Some(initial_idx) = image_items.iter().position(|i| i.id == target_id) else {
            return;
        };
        let preview_items: Vec<PreviewImageItem> = image_items
            .iter()
            .map(|item| {
                let mut metadata = vec![
                    (
                        "分辨率".into(),
                        format!("{} × {}", item.width.unwrap_or(0), item.height.unwrap_or(0)),
                    ),
                    ("大小".into(), format_bytes(item.byte_size)),
                ];
                if let Some(app) = item.source_app.clone() {
                    metadata.push(("来源应用".into(), app));
                }
                metadata.push(("编号".into(), item.id.clone()));
                PreviewImageItem {
                    id: item.id.clone(),
                    path: self.image_paths.get(&item.id).cloned(),
                    width: item.width.unwrap_or(0),
                    height: item.height.unwrap_or(0),
                    byte_size: item.byte_size,
                    subtitle: item.source_app.clone(),
                    favorite: item.favorite,
                    metadata,
                    ocr_text: None,
                    qr_results: Vec::new(),
                }
            })
            .collect();

        let page_copy = cx.entity().clone();
        let page_save = cx.entity().clone();
        let page_pin = cx.entity().clone();
        let page_fav = cx.entity().clone();
        let page_del = cx.entity().clone();
        let page_idx = cx.entity().clone();

        let callbacks = PreviewActionCallbacks {
            on_copy: Some(Arc::new(move |id, window, cx| {
                page_copy.update(cx, |this, cx| this.copy_item(id.to_string(), window, cx));
            })),
            on_save: Some(Arc::new(move |id, window, cx| {
                page_save.update(cx, |this, cx| {
                    this.save_image_item(id.to_string(), window, cx)
                });
            })),
            on_pin: Some(Arc::new(move |id, window, cx| {
                page_pin.update(cx, |this, cx| {
                    if let Some(found) = this.items.iter().find(|i| i.id == id).cloned() {
                        this.pin_item(found, window, cx);
                    }
                });
            })),
            on_toggle_favorite: Some(Arc::new(move |id, _, window, cx| {
                page_fav.update(cx, |this, cx| {
                    this.toggle_favorite(id.to_string(), window, cx)
                });
            })),
            on_delete: Some(Arc::new(move |id, window, cx| {
                page_del.update(cx, |this, cx| {
                    this.delete_item_confirmed(id.to_string(), window, cx)
                });
            })),
            on_index_change: Some(Arc::new(move |id, _, cx| {
                page_idx.update(cx, |this, cx| {
                    this.selected_id = Some(id.to_string());
                    cx.notify();
                });
            })),
            ..Default::default()
        };

        let modal = open_image_preview_dialog(
            "图片预览",
            preview_items,
            initial_idx,
            callbacks,
            window,
            cx,
        );
        self.active_preview = Some(modal.downgrade());
    }

    fn save_image_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src_path) = self.image_paths.get(&id).cloned() else {
            window.push_notification(Notification::error("图片文件不可用"), cx);
            return;
        };
        let cfg = self.services.settings.load_settings();
        let ext = src_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png");
        let target = match storage::config::ensure_unique_output_path(
            &cfg.save_directory,
            cfg.file_naming_pattern,
            ext,
        ) {
            Ok(p) => p,
            Err(err) => {
                window.push_notification(Notification::error(format!("创建保存路径失败：{err}")), cx);
                return;
            }
        };
        match std::fs::copy(&src_path, &target) {
            Ok(_) => window.push_notification(
                Notification::success(format!("已保存至 {}", target.display())),
                cx,
            ),
            Err(err) => {
                window.push_notification(Notification::error(format!("保存失败：{err}")), cx);
            }
        }
    }

    fn open_detail_dialog(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_id = Some(item.id.clone());
        let kind = classify_clipboard_card(&item);
        if matches!(kind, ClipboardCardKind::Image) {
            self.open_image_preview(item.id, window, cx);
            return;
        }
        let content_for_copy = item.content.clone();
        let line_count = item.content.lines().count().max(1);
        let char_count = item.content.chars().count();
        let is_code = matches!(kind, ClipboardCardKind::Code);
        let title = match kind {
            ClipboardCardKind::Code => "代码预览".to_string(),
            ClipboardCardKind::Link => "链接预览".to_string(),
            ClipboardCardKind::Color(_) => format!("颜色详情 · {}", item.content.trim()),
            ClipboardCardKind::Ocr => "OCR 文本预览".to_string(),
            ClipboardCardKind::Text | ClipboardCardKind::Image => "文本预览".to_string(),
        };

        let content_init = item.content.clone();
        let viewer_state = cx.new(|cx| TextareaState::new(window, cx).default_value(content_init));

        window.open_dialog(cx, move |dialog, _window, cx| {
            let border = cx.theme().border;
            let radius_lg = cx.theme().radius_lg;
            let secondary = cx.theme().secondary;
            let muted = cx.theme().muted_foreground;
            let mono_font = cx.theme().mono_font_family.clone();

            let meta_bar = h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .items_center()
                        .child(card_kind_tag(kind))
                        .when_some(item.language.clone(), |el, lang| {
                            el.child(Tag::color(ColorName::Gray).small().child(lang))
                        })
                        .child(
                            div()
                                .font_family(mono_font.clone())
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{line_count} 行 · {char_count} 字")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format_bytes(item.byte_size)),
                        )
                        .when_some(item.source_app.clone(), |el, app| {
                            el.child(div().text_xs().text_color(muted).child(app))
                        }),
                )
                .child(
                    Clipboard::new("clip-dlg-copy-text")
                        .with_size(Size::XSmall)
                        .label("复制全文")
                        .value(content_for_copy.clone()),
                );

            let body = v_flex()
                .w_full()
                .gap_3()
                .child(meta_bar)
                .when_some(
                    match kind {
                        ClipboardCardKind::Color(c) => Some(c),
                        _ => None,
                    },
                    |el, hex_rgb| {
                        el.child(
                            div()
                                .w_full()
                                .h(px(72.0))
                                .rounded(radius_lg)
                                .border_1()
                                .border_color(border)
                                .bg(rgb(hex_rgb)),
                        )
                    },
                )
                .child(if is_code {
                    v_flex()
                        .w_full()
                        .rounded(radius_lg)
                        .border_1()
                        .border_color(border)
                        .bg(secondary)
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .w_full()
                                .px_3()
                                .py_1p5()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(border)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .rounded_full()
                                                .bg(rgb(0xEF4444)),
                                        )
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .rounded_full()
                                                .bg(rgb(0xF59E0B)),
                                        )
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .rounded_full()
                                                .bg(rgb(0x10B981)),
                                        )
                                        .when_some(item.language.clone(), |h, lang| {
                                            h.child(
                                                div()
                                                    .ml_2()
                                                    .font_family(mono_font.clone())
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(lang),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("只读 · {line_count} 行")),
                                ),
                        )
                        .child(
                            div().w_full().p_2().font_family(mono_font).child(
                                Textarea::new(&viewer_state)
                                    .h(px(360.0))
                                    .readonly(true)
                                    .appearance(false),
                            ),
                        )
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .p_2p5()
                        .rounded(radius_lg)
                        .border_1()
                        .border_color(border)
                        .bg(cx.theme().background)
                        .child(
                            Textarea::new(&viewer_state)
                                .h(px(340.0))
                                .readonly(true)
                                .appearance(false),
                        )
                        .into_any_element()
                });

            dialog
                .title(title.clone())
                .width(px(760.0))
                .centered()
                .overlay_closable(true)
                .keyboard(true)
                .child(body)
        });
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.control && ev.keystroke.key == "f" {
            cx.stop_propagation();
            self.search_input.focus_handle(cx).focus(window, cx);
            return;
        }
        if self.search_input.focus_handle(cx).is_focused(window) {
            return;
        }
        let bp = Breakpoint::from_window(window);
        let cols = masonry_columns_for_width(Self::available_content_width(window, bp), bp);
        match ev.keystroke.key.as_str() {
            "up" => {
                cx.stop_propagation();
                self.step_selection(-(cols as isize), cx);
            }
            "down" => {
                cx.stop_propagation();
                self.step_selection(cols as isize, cx);
            }
            "left" => {
                cx.stop_propagation();
                self.step_selection(-1, cx);
            }
            "right" => {
                cx.stop_propagation();
                self.step_selection(1, cx);
            }
            "enter" => {
                if let Some(id) = self.selected_id.clone() {
                    cx.stop_propagation();
                    self.copy_item(id, window, cx);
                }
            }
            "c" if ev.keystroke.modifiers.control => {
                if let Some(id) = self.selected_id.clone() {
                    cx.stop_propagation();
                    self.copy_item(id, window, cx);
                }
            }
            "delete" => {
                if let Some(id) = self.selected_id.clone() {
                    cx.stop_propagation();
                    self.confirm_delete_item(id, window, cx);
                }
            }
            _ => {}
        }
    }

    fn pin_item(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let is_dark = cx.theme().mode.is_dark();
        let (cur_x, cur_y) = platform_win32::window_style::cursor_screen_pos();
        let area = platform_win32::window_style::monitor_work_area_at(cur_x, cur_y);
        let seq = CLIPBOARD_PIN_SEQ.fetch_add(1, Ordering::Relaxed);
        let pin_id = make_valid_pin_id("cliphist", seq);
        let is_image = item.kind == "image" || item.has_image;
        let item_id = item.id.clone();
        let text_content = item.content.clone();

        cx.spawn_in(window, async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (png, w, h) = if is_image {
                        let media_dir = services.storage.root.join("clipboard");
                        let bytes = store::read_image_bytes(
                            &services.storage.database,
                            &media_dir,
                            &item_id,
                            false,
                        )?;
                        let img = image::load_from_memory(&bytes)
                            .map_err(|e| format!("解码剪贴板图片失败：{e}"))?;
                        let w = img.width().clamp(32, (area.width().max(64) as u32).min(960));
                        let h = img
                            .height()
                            .clamp(32, (area.height().max(64) as u32).min(720));
                        (bytes, w, h)
                    } else {
                        platform_win32::pin::text_card::render_text_card_png(
                            &text_content,
                            is_dark,
                            area.scale_factor,
                        )?
                    };
                    let x = (area.left + 96)
                        .clamp(area.left, (area.right - w as i32).max(area.left));
                    let y = (area.top + 96)
                        .clamp(area.top, (area.bottom - h as i32).max(area.top));
                    let geom = platform_win32::pin::pin_geometry::PinWindowGeometry {
                        x,
                        y,
                        width: w,
                        height: h,
                        scale: 1.0,
                        sequence: seq,
                    };
                    services.pins.create(
                        pin_id.clone(),
                        Arc::from(png),
                        geom,
                        platform_win32::pin::pin_runtime::PinOptions::default(),
                    )?;
                    services.record_log(
                        storage::runtime_logs::LogLevel::Info,
                        storage::runtime_logs::LogSource::Screenshot,
                        format!("剪贴板历史置顶贴图成功：item_id={item_id}，pin_id={pin_id}，尺寸={w}×{h}"),
                    );
                    Ok::<(), String>(())
                })
                .await;
            let _ = cx.update(|window, cx| match res {
                Ok(()) => window.push_notification(Notification::success("已创建置顶贴图"), cx),
                Err(err) => window.push_notification(
                    Notification::error(format!("置顶贴图失败：{err}")),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn copy_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.settings.copy_clipboard_item(&id) {
            Ok(()) => window.push_notification(Notification::success("已复制到剪贴板"), cx),
            Err(err) => {
                window.push_notification(Notification::error(format!("复制失败：{err}")), cx)
            }
        }
    }

    fn toggle_favorite(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match store::toggle_favorite(&self.services.storage.database, &id) {
            Ok(fav) => {
                if let Some(modal) = self.active_preview.as_ref().and_then(|w| w.upgrade()) {
                    modal.update(cx, |m, cx| m.set_item_favorite(&id, fav, cx));
                }
                self.reload(cx);
                window.push_notification(
                    Notification::info(if fav { "已收藏" } else { "已取消收藏" }),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("操作失败：{err}")), cx)
            }
        }
    }

    fn confirm_delete_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let id = id.clone();
            alert
                .confirm()
                .title("删除条目")
                .description("删除后无法恢复，确认继续？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("删除")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.delete_item_confirmed(id.clone(), window, cx)
                    });
                    true
                })
        });
    }

    fn delete_item_confirmed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.media_dir();
        match store::delete_item(&self.services.storage.database, &dir, &id) {
            Ok(()) => {
                if let Some(modal) = self.active_preview.as_ref().and_then(|w| w.upgrade()) {
                    modal.update(cx, |m, cx| m.remove_item_by_id(&id, window, cx));
                }
                self.reload(cx);
                window.push_notification(Notification::info("已删除"), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("删除失败：{err}")), cx)
            }
        }
    }

    fn confirm_clear_unfavorited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("清空未收藏记录")
                .description("将清理所有未收藏的文本与图片，收藏项保留。确认继续？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("清空")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        let dir = this.media_dir();
                        match store::clear_unfavorited(&this.services.storage.database, &dir) {
                            Ok(removed) => {
                                this.reload(cx);
                                window.push_notification(
                                    Notification::success(format!("已清理 {removed} 条")),
                                    cx,
                                );
                            }
                            Err(err) => {
                                window.push_notification(
                                    Notification::error(format!("清理失败：{err}")),
                                    cx,
                                );
                            }
                        }
                    });
                    true
                })
        });
    }
}

impl Render for ClipboardPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bp = Breakpoint::from_window(window);
        let border = cx.theme().border;
        let hit_limit = self.items.len() >= CLIPBOARD_PAGE_LIMIT;

        let badges = h_flex()
            .gap_1p5()
            .flex_wrap()
            .items_center()
            .child(Tag::color(ColorName::Gray).small().child(format!("{} 条", self.items.len())))
            .when(hit_limit, |el| {
                el.child(Tag::color(ColorName::Amber).small().child("最近 300 条"))
            })
            .into_any_element();

        let page_tabs = TabBar::new("clip-page-tabs")
            .pill()
            .with_size(Size::Small)
            .selected_index(usize::from(self.active_tab == ClipboardTab::Settings))
            .children(["剪贴板历史", "剪贴板设置"])
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.active_tab = if *index == 0 {
                    ClipboardTab::History
                } else {
                    ClipboardTab::Settings
                };
                if this.active_tab == ClipboardTab::Settings && !this.settings_dirty(cx) {
                    this.reload_settings_from_store(window, cx);
                }
                cx.notify();
            }));

        let header_actions = if self.active_tab == ClipboardTab::Settings {
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new("clip-cfg-reset")
                        .with_size(Size::Small)
                        .ghost()
                        .icon(icon(ActionIcon::Reset))
                        .label("恢复默认")
                        .tooltip("恢复剪贴板默认设置")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset_clipboard_settings(window, cx);
                        })),
                )
                .into_any_element()
        } else {
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .child(
                    Button::new("clip-quick-paste")
                        .with_size(Size::Small)
                        .outline()
                        .icon(icon(ActionIcon::Clipboard))
                        .label("快捷粘贴")
                        .tooltip("打开快捷粘贴浮窗")
                        .on_click(cx.listener(|this, _, _, _| {
                            this.services.router.trigger_quick_paste();
                        })),
                )
                .child(
                    Button::new("clip-refresh")
                        .with_size(Size::Small)
                        .secondary()
                        .icon(icon(ActionIcon::Refresh))
                        .label("刷新")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload(cx);
                        })),
                )
                .child(
                    Button::new("clip-clear")
                        .with_size(Size::Small)
                        .danger()
                        .icon(icon(ActionIcon::ClearAll))
                        .label("清空未收藏")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_clear_unfavorited(window, cx);
                        })),
                )
                .into_any_element()
        };

        let header = page_header(
            "剪贴板",
            None,
            (self.active_tab == ClipboardTab::History).then_some(badges),
            Some(page_tabs.into_any_element()),
            Some(header_actions),
            cx,
        );

        if self.active_tab == ClipboardTab::Settings {
            return v_flex()
                .size_full()
                .min_w_0()
                .overflow_hidden()
                .child(header)
                .child(self.render_settings_tab(window, cx));
        }

        let filter_bar = h_flex()
            .w_full()
            .min_w_0()
            .px_4()
            .py_2p5()
            .gap_2()
            .items_center()
            .flex_wrap()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.0))
                    .max_w(px(340.0))
                    .child(
                        Input::new(&self.search_input)
                            .with_size(Size::Small)
                            .prefix(
                                Icon::new(icon(ActionIcon::Search))
                                    .small()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .cleanable(true),
                    ),
            )
            .child(
                TabBar::new("clip-cat-tabs")
                    .pill()
                    .with_size(Size::XSmall)
                    .selected_index(self.filter.index())
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        if let Some((f, _)) = ClipboardFilter::ALL.get(*idx) {
                            this.filter = *f;
                            this.reload(cx);
                        }
                    }))
                    .children(
                        ClipboardFilter::ALL
                            .iter()
                            .map(|(_, label)| Tab::new().label(*label)),
                    ),
            );

        let body = if self.loading && self.items.is_empty() {
            let radius = cx.theme().radius;
            let radius_lg = cx.theme().radius_lg;
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .child(
                    h_flex().w_full().items_start().gap_3().children((0..3).map(|col| {
                        v_flex().flex_1().gap_3().children((0..3).map(move |row| {
                            let h = 92.0 + (((col + row) % 3) as f32) * 38.0;
                            v_flex()
                                .w_full()
                                .p_3()
                                .gap_2()
                                .rounded(radius_lg)
                                .border_1()
                                .border_color(border)
                                .child(Skeleton::new().w(px(90.0)).h(px(14.0)).rounded(radius))
                                .child(
                                    Skeleton::new()
                                        .secondary()
                                        .w_full()
                                        .h(px(h - 36.0))
                                        .rounded(radius),
                                )
                        }))
                    })),
                )
                .into_any_element()
        } else if self.items.is_empty() {
            let empty = if self.has_active_filters(cx) {
                EmptyState::new(ActionIcon::Search, "无匹配记录")
                    .description("可重置筛选条件查看全部剪贴板内容")
                    .action(
                        Button::new("clip-empty-reset")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Reset))
                            .label("重置筛选")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_filters(window, cx);
                            })),
                    )
            } else {
                EmptyState::new(ActionIcon::Clipboard, "剪贴板历史为空")
                    .description("复制文本、代码或图片后将自动记录在此")
            };
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(empty)
                .into_any_element()
        } else {
            let avail_w = Self::available_content_width(window, bp);
            let cols = masonry_columns_for_width(avail_w, bp);
            let gap = 12.0;
            let col_w = ((avail_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(160.0);

            let est_heights: Vec<f32> = self
                .items
                .iter()
                .map(|it| estimate_clipboard_card_height(it, col_w))
                .collect();
            let column_buckets = distribute_masonry_columns(&est_heights, cols);

            let muted = cx.theme().muted_foreground;
            let card_bg = cx.theme().group_box;
            let selected_bg = cx.theme().list_active;
            let hover_bg = cx.theme().list_hover;
            let selected_border = cx.theme().list_active_border;
            let secondary_bg = cx.theme().secondary;
            let link_color = cx.theme().primary;
            let radius = cx.theme().radius;
            let radius_lg = cx.theme().radius_lg;
            let page_entity = cx.entity().clone();

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scrollbar()
                .p_4()
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(gap))
                        .children(column_buckets.into_iter().map(|indices| {
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(gap))
                                .children(indices.into_iter().map(|idx| {
                                    let item = &self.items[idx];
                                    let kind = classify_clipboard_card(item);
                                    let selected =
                                        self.selected_id.as_deref() == Some(item.id.as_str());
                                    let thumb_path = self.image_paths.get(&item.id).cloned();
                                    let item_for_dlg = item.clone();
                                    let item_for_ctx_dlg = item.clone();
                                    let item_for_pin_btn = item.clone();
                                    let item_for_ctx_pin = item.clone();
                                    let is_image = matches!(kind, ClipboardCardKind::Image);
                                    let id_sel = item.id.clone();
                                    let id_qr = item.id.clone();
                                    let id_copy_img = item.id.clone();
                                    let id_fav = item.id.clone();
                                    let ctx_id = item.id.clone();
                                    let is_fav = item.favorite;
                                    let page_for_ctx = page_entity.clone();
                                    let copy_content = item.content.clone();

                                    let media_h = if matches!(kind, ClipboardCardKind::Image) {
                                        let w = item.width.unwrap_or(16).max(1) as f32;
                                        let h = item.height.unwrap_or(9).max(1) as f32;
                                        (col_w * (h / w)).clamp(96.0, 240.0)
                                    } else {
                                        0.0
                                    };

                                    let body_preview = match kind {
                                        ClipboardCardKind::Image => div()
                                            .w_full()
                                            .h(px(media_h))
                                            .rounded(radius)
                                            .bg(secondary_bg)
                                            .overflow_hidden()
                                            .when_some(thumb_path, |el, p| {
                                                el.child(
                                                    img(p)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                )
                                            })
                                            .into_any_element(),
                                        ClipboardCardKind::Color(hex_rgb) => h_flex()
                                            .w_full()
                                            .gap_2p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(36.0))
                                                    .h(px(36.0))
                                                    .flex_shrink_0()
                                                    .rounded(radius)
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(rgb(hex_rgb)),
                                            )
                                            .child(
                                                div()
                                                    .font_family(cx.theme().mono_font_family.clone())
                                                    .text_sm()
                                                    .font_semibold()
                                                    .child(item.content.trim().to_string()),
                                            )
                                            .into_any_element(),
                                        ClipboardCardKind::Code => {
                                            let lines = item.content.lines().count().max(1);
                                            let lang_label = item
                                                .language
                                                .clone()
                                                .unwrap_or_else(|| "CODE".to_string());
                                            v_flex()
                                                .w_full()
                                                .rounded(radius)
                                                .border_1()
                                                .border_color(border)
                                                .bg(secondary_bg)
                                                .overflow_hidden()
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .px_2()
                                                        .py_1()
                                                        .items_center()
                                                        .justify_between()
                                                        .border_b_1()
                                                        .border_color(border)
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .child(lang_label)
                                                        .child(format!("{lines}L")),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .p_2()
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_xs()
                                                        .overflow_hidden()
                                                        .child(preview_excerpt(
                                                            &item.content,
                                                            7,
                                                            260,
                                                        )),
                                                )
                                                .into_any_element()
                                        }
                                        ClipboardCardKind::Link => div()
                                            .w_full()
                                            .text_xs()
                                            .text_color(link_color)
                                            .overflow_hidden()
                                            .child(preview_excerpt(&item.content, 3, 180))
                                            .into_any_element(),
                                        ClipboardCardKind::Ocr | ClipboardCardKind::Text => div()
                                            .w_full()
                                            .p_1p5()
                                            .rounded(radius)
                                            .bg(secondary_bg.opacity(0.45))
                                            .text_xs()
                                            .line_height(px(18.0))
                                            .overflow_hidden()
                                            .child(preview_excerpt(&item.content, 7, 260))
                                            .into_any_element(),
                                    };

                                    v_flex()
                                        .id(("clip-masonry-card", idx))
                                        .w_full()
                                        .min_w_0()
                                        .p_2p5()
                                        .gap_2()
                                        .rounded(radius_lg)
                                        .border_1()
                                        .border_color(if selected {
                                            selected_border
                                        } else {
                                            border
                                        })
                                        .bg(if selected { selected_bg } else { card_bg })
                                        .hover(move |e| e.bg(hover_bg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(
                                            move |this, ev: &ClickEvent, window, cx| {
                                                this.focus_handle.focus(window, cx);
                                                this.selected_id = Some(id_sel.clone());
                                                if ev.click_count() >= 2 {
                                                    this.open_detail_dialog(
                                                        item_for_dlg.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                                cx.notify();
                                            },
                                        ))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .min_w_0()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(card_kind_tag(kind))
                                                        .when_some(
                                                            item.language.clone(),
                                                            |el, lang| {
                                                                el.child(
                                                                    Tag::color(ColorName::Gray)
                                                                        .small()
                                                                        .child(lang),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap_0p5()
                                                        .items_center()
                                                        .flex_shrink_0()
                                                        .child(if is_image {
                                                            Button::new(("clip-card-copy-img", idx))
                                                                .with_size(Size::XSmall)
                                                                .ghost()
                                                                .icon(icon(ActionIcon::Copy))
                                                                .tooltip("复制图片")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        this.copy_item(
                                                                            id_copy_img.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .into_any_element()
                                                        } else {
                                                            div()
                                                                .on_mouse_down(
                                                                    gpui_kit::gpui::MouseButton::Left,
                                                                    |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                    },
                                                                )
                                                                .child(
                                                                    Clipboard::new((
                                                                        "clip-card-copy",
                                                                        idx,
                                                                    ))
                                                                    .with_size(Size::XSmall)
                                                                    .tooltip("复制")
                                                                    .value(copy_content),
                                                                )
                                                                .into_any_element()
                                                        })
                                                        .when(!is_image, |bar| {
                                                            bar.child(
                                                                Button::new(("clip-card-qr", idx))
                                                                    .with_size(Size::XSmall)
                                                                    .ghost()
                                                                    .icon(icon(ActionIcon::Qr))
                                                                    .tooltip("二维码分享")
                                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        this.share_qr(&id_qr, window, cx);
                                                                    })),
                                                            )
                                                        })
                                                        .child(
                                                            Button::new(("clip-card-pin", idx))
                                                                .with_size(Size::XSmall)
                                                                .ghost()
                                                                .icon(icon(ActionIcon::Pin))
                                                                .tooltip("置顶贴图")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        this.pin_item(
                                                                            item_for_pin_btn.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(("clip-card-fav", idx))
                                                                .with_size(Size::XSmall)
                                                                .ghost()
                                                                .icon(icon(if is_fav {
                                                                    ActionIcon::StarFill
                                                                } else {
                                                                    ActionIcon::Star
                                                                }))
                                                                .tooltip(if is_fav {
                                                                    "取消收藏"
                                                                } else {
                                                                    "收藏"
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        cx.stop_propagation();
                                                                        this.toggle_favorite(
                                                                            id_fav.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(body_preview)
                                        .child(Separator::horizontal())
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap_1()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(
                                                    div().truncate().child(
                                                        item.source_app
                                                            .clone()
                                                            .unwrap_or_else(|| "剪贴板".into()),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .child(format_bytes(item.byte_size)),
                                                ),
                                        )
                                        .context_menu(move |menu, _, _| {
                                            let p_view = page_for_ctx.clone();
                                            let p_copy = page_for_ctx.clone();
                                            let p_pin = page_for_ctx.clone();
                                            let p_fav = page_for_ctx.clone();
                                            let p_del = page_for_ctx.clone();
                                            let dlg_item = item_for_ctx_dlg.clone();
                                            let pin_item_ctx = item_for_ctx_pin.clone();
                                            let id_c = ctx_id.clone();
                                            let id_f = ctx_id.clone();
                                            let id_d = ctx_id.clone();
                                            menu.item(
                                                PopupMenuItem::new("查看全文")
                                                    .icon(icon(ActionIcon::Search))
                                                    .on_click(move |_, window, cx| {
                                                        p_view.update(cx, |this, cx| {
                                                            this.open_detail_dialog(
                                                                dlg_item.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new("复制到剪贴板")
                                                    .icon(icon(ActionIcon::Copy))
                                                    .on_click(move |_, window, cx| {
                                                        p_copy.update(cx, |this, cx| {
                                                            this.copy_item(
                                                                id_c.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            )
                                            .when(!is_image, |menu| {
                                                let page = page_for_ctx.clone();
                                                let id = ctx_id.clone();
                                                menu.item(
                                                    PopupMenuItem::new("二维码分享")
                                                        .icon(icon(ActionIcon::Qr))
                                                        .on_click(move |_, window, cx| {
                                                            page.update(cx, |this, cx| {
                                                                this.share_qr(&id, window, cx);
                                                            });
                                                        }),
                                                )
                                            })
                                            .item(
                                                PopupMenuItem::new("置顶贴图")
                                                    .icon(icon(ActionIcon::Pin))
                                                    .on_click(move |_, window, cx| {
                                                        p_pin.update(cx, |this, cx| {
                                                            this.pin_item(
                                                                pin_item_ctx.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(if is_fav {
                                                    "取消收藏"
                                                } else {
                                                    "加入收藏"
                                                })
                                                .icon(icon(if is_fav {
                                                    ActionIcon::StarFill
                                                } else {
                                                    ActionIcon::Star
                                                }))
                                                .on_click(move |_, window, cx| {
                                                    p_fav.update(cx, |this, cx| {
                                                        this.toggle_favorite(
                                                            id_f.clone(),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                }),
                                            )
                                            .separator()
                                            .item(
                                                PopupMenuItem::new("删除")
                                                    .icon(icon(ActionIcon::Clear))
                                                    .danger()
                                                    .on_click(move |_, window, cx| {
                                                        p_del.update(cx, |this, cx| {
                                                            this.confirm_delete_item(
                                                                id_d.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            )
                                        })
                                }))
                        })),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(header)
            .children(self.load_error.clone().map(|err| {
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Alert::error("clip-load-err", err).title("读取失败")),
                    )
                    .child(
                        Button::new("clip-err-retry")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Refresh))
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
            }))
            .child(filter_bar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_clip(id: &str, kind: &str, content: &str, favorite: bool) -> ClipboardItem {
        ClipboardItem {
            id: id.into(),
            kind: kind.into(),
            content: content.into(),
            preview: content.into(),
            language: (kind == "code").then(|| "rust".into()),
            has_image: kind == "image",
            width: (kind == "image").then_some(800),
            height: (kind == "image").then_some(600),
            byte_size: content.len() as u64,
            favorite,
            pinned: false,
            source_app: Some("Code.exe".into()),
            created_at: 100,
            updated_at: 200,
        }
    }

    #[test]
    fn clipboard_filter_handles_categories_favorites_and_multi_tokens() {
        let items = vec![
            mk_clip("1", "text", "Hello DockMapper 世界", true),
            mk_clip("2", "image", "图片 800 × 600", false),
            mk_clip("3", "code", "fn main() { println!(\"ok\"); }", false),
            mk_clip("4", "ocr", "OCR 识别文本", false),
        ];

        assert_eq!(
            filter_clipboard_items(&items, ClipboardFilter::All, "").len(),
            4
        );
        assert_eq!(
            filter_clipboard_items(&items, ClipboardFilter::Text, "").len(),
            2
        );
        assert_eq!(
            filter_clipboard_items(&items, ClipboardFilter::Image, "").len(),
            1
        );
        assert_eq!(
            filter_clipboard_items(&items, ClipboardFilter::Code, "").len(),
            1
        );
        assert_eq!(
            filter_clipboard_items(&items, ClipboardFilter::Favorite, "").len(),
            1
        );

        let matched = filter_clipboard_items(&items, ClipboardFilter::All, "dockmapper 世界");
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "1");
    }

    #[test]
    fn clipboard_card_classification_and_masonry_height() {
        let color = mk_clip("c", "text", "#EF4444", false);
        assert_eq!(classify_clipboard_card(&color), ClipboardCardKind::Color(0xEF4444));

        let link = mk_clip("l", "text", "https://example.com/docs", false);
        assert_eq!(classify_clipboard_card(&link), ClipboardCardKind::Link);

        let img = mk_clip("i", "image", "", false);
        assert_eq!(classify_clipboard_card(&img), ClipboardCardKind::Image);

        let long_text = mk_clip("t", "text", "第一行\n第二行\n第三行\n第四行\n第五行\n第六行", false);
        let h_short = estimate_clipboard_card_height(&link, 260.0);
        let h_long = estimate_clipboard_card_height(&long_text, 260.0);
        assert!(h_long > h_short);
    }
}
