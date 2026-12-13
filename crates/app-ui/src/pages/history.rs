use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, QrDecodedItem, format_bytes, timestamped_filename};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size, StyledExt as _,
    VirtualListScrollHandle, WindowExt as _, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ObjectFit, ParentElement, Pixels, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Task, Window, div,
    img, prelude::FluentBuilder as _, px, size,
};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use storage::history::ScreenshotHistorySummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryTimeFilter {
    All,
    Today,
    Last7Days,
    Last30Days,
}

impl HistoryTimeFilter {
    const ALL: &'static [(Self, &'static str)] = &[
        (Self::All, "全部时间"),
        (Self::Today, "近 24 小时"),
        (Self::Last7Days, "近 7 天"),
        (Self::Last30Days, "近 30 天"),
    ];

    pub fn window_ms(self) -> Option<u64> {
        match self {
            Self::All => None,
            Self::Today => Some(24 * 3600 * 1000),
            Self::Last7Days => Some(7 * 24 * 3600 * 1000),
            Self::Last30Days => Some(30 * 24 * 3600 * 1000),
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|(tf, _)| *tf == self)
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryViewMode {
    Grid,
    List,
}

/// 根据可用列表宽度计算网格列数（纯函数，便于响应式布局与单测）。
pub fn grid_columns_for_width(available_width: f32) -> usize {
    if available_width < 420.0 {
        1
    } else if available_width < 680.0 {
        2
    } else if available_width < 960.0 {
        3
    } else {
        4
    }
}

/// 纯函数筛选截图历史：支持关键词（匹配 ID / OCR 文本 / 尺寸）、仅收藏与时间窗筛选。
pub fn filter_history_entries(
    entries: &[ScreenshotHistorySummary],
    query: &str,
    favorites_only: bool,
    time_filter: HistoryTimeFilter,
    now_ms: u64,
) -> Vec<ScreenshotHistorySummary> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    let cutoff = time_filter
        .window_ms()
        .map(|span| now_ms.saturating_sub(span));

    entries
        .iter()
        .filter(|entry| {
            if favorites_only && !entry.favorite {
                return false;
            }
            if let Some(min_ts) = cutoff {
                if entry.created_at_ms < min_ts {
                    return false;
                }
            }
            if tokens.is_empty() {
                return true;
            }
            let id_lc = entry.id.to_lowercase();
            let ocr_lc = entry.ocr_text.to_lowercase();
            let dim_lc = format!("{}x{}", entry.width, entry.height);
            tokens
                .iter()
                .all(|t| id_lc.contains(t) || ocr_lc.contains(t) || dim_lc.contains(t))
        })
        .cloned()
        .collect()
}

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn format_time_ago(created_at_ms: u64, now_ms: u64) -> String {
    let diff_sec = now_ms.saturating_sub(created_at_ms) / 1000;
    if diff_sec < 60 {
        "刚刚".into()
    } else if diff_sec < 3600 {
        format!("{} 分钟前", diff_sec / 60)
    } else if diff_sec < 86_400 {
        format!("{} 小时前", diff_sec / 3600)
    } else {
        format!("{} 天前", diff_sec / 86_400)
    }
}

/// 截图历史页面：对接 `storage::history::HistoryStore`，支持搜索/收藏/时间筛选、
/// 自适应网格与列表虚拟滚动、响应式主从分割（Compact 单栏下钻）、本地文件直读大图预览、
/// 复制、另存、收藏、删除确认、清空未收藏、OCR/二维码解析、贴图与转入工作台。
pub struct HistoryPage {
    services: AppServices,
    all_entries: Vec<ScreenshotHistorySummary>,
    filtered: Vec<ScreenshotHistorySummary>,
    selected_id: Option<String>,
    favorites_only: bool,
    time_filter: HistoryTimeFilter,
    view_mode: HistoryViewMode,
    compact_show_detail: bool,
    search_input: Entity<InputState>,
    focus_handle: FocusHandle,
    scroll_handle: VirtualListScrollHandle,
    ocr_busy: bool,
    ocr_preview_text: Option<String>,
    qr_results: Vec<QrDecodedItem>,
    last_history_rev: u64,
    load_error: Option<String>,
    _subs: Vec<Subscription>,
    _watch_task: Task<()>,
}

impl HistoryPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索 OCR 文本、尺寸（如 1920x1080）或 ID...")
        });
        let search_sub = cx.subscribe_in(&search_input, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.apply_filters(cx);
            }
        });

        let live = services.live.clone();
        let initial_rev = live.history_rev();
        let watch_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                let rev = live.history_rev();
                let keep = this.update(cx, |view, cx| {
                    if rev != view.last_history_rev {
                        view.last_history_rev = rev;
                        view.reload(cx);
                    }
                });
                if keep.is_err() {
                    break;
                }
            }
        });

        let mut page = Self {
            services,
            all_entries: Vec::new(),
            filtered: Vec::new(),
            selected_id: None,
            favorites_only: false,
            time_filter: HistoryTimeFilter::All,
            view_mode: HistoryViewMode::Grid,
            compact_show_detail: false,
            search_input,
            focus_handle: cx.focus_handle(),
            scroll_handle: VirtualListScrollHandle::new(),
            ocr_busy: false,
            ocr_preview_text: None,
            qr_results: Vec::new(),
            last_history_rev: initial_rev,
            load_error: None,
            _subs: vec![search_sub],
            _watch_task: watch_task,
        };
        page.reload(cx);
        page
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match self.services.storage.history.list() {
            Ok(entries) => {
                self.load_error = None;
                self.all_entries = entries;
            }
            Err(err) => {
                self.load_error = Some(format!("读取截图历史失败：{err}；点击刷新重试"));
            }
        }
        self.apply_filters(cx);
    }

    fn has_active_filters(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.favorites_only
            || self.time_filter != HistoryTimeFilter::All
            || !self.search_input.read(cx).value().trim().is_empty()
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.favorites_only = false;
        self.time_filter = HistoryTimeFilter::All;
        self.search_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.apply_filters(cx);
    }

    fn apply_filters(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().to_string();
        let now = current_epoch_ms();
        self.filtered = filter_history_entries(
            &self.all_entries,
            &query,
            self.favorites_only,
            self.time_filter,
            now,
        );
        if let Some(sel) = &self.selected_id {
            if !self.filtered.iter().any(|e| &e.id == sel) {
                self.selected_id = self.filtered.first().map(|e| e.id.clone());
                self.ocr_preview_text = None;
                self.qr_results.clear();
                self.compact_show_detail = false;
            }
        } else {
            self.selected_id = self.filtered.first().map(|e| e.id.clone());
        }
        if self.filtered.is_empty() {
            self.compact_show_detail = false;
        }
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&ScreenshotHistorySummary> {
        let id = self.selected_id.as_deref()?;
        self.filtered.iter().find(|e| e.id == id)
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected_id.as_deref()?;
        self.filtered.iter().position(|e| e.id == id)
    }

    fn select_entry(&mut self, id: String, open_compact_detail: bool, cx: &mut Context<Self>) {
        let changed = self.selected_id.as_deref() != Some(id.as_str());
        if changed {
            self.selected_id = Some(id);
            self.ocr_preview_text = None;
            self.qr_results.clear();
        }
        if open_compact_detail {
            self.compact_show_detail = true;
        }
        if changed || open_compact_detail {
            cx.notify();
        }
    }

    fn step_selection(&mut self, delta: isize, grid_cols: usize, cx: &mut Context<Self>) {
        if self.filtered.is_empty() {
            return;
        }
        let len = self.filtered.len();
        let cur = self.selected_index().unwrap_or(0);
        let next = if delta < 0 {
            cur.saturating_sub(delta.unsigned_abs())
        } else {
            (cur + delta as usize).min(len - 1)
        };
        let id = self.filtered[next].id.clone();
        self.select_entry(id, false, cx);
        let row_ix = match self.view_mode {
            HistoryViewMode::List => next,
            HistoryViewMode::Grid => next / grid_cols.max(1),
        };
        self.scroll_handle
            .scroll_to_item(row_ix, ScrollStrategy::Nearest);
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
        let cols = self.effective_grid_cols(window, bp);
        match ev.keystroke.key.as_str() {
            "escape" if bp.is_compact() && self.compact_show_detail => {
                cx.stop_propagation();
                self.compact_show_detail = false;
                cx.notify();
            }
            "up" => {
                cx.stop_propagation();
                let step = match self.view_mode {
                    HistoryViewMode::Grid => -(cols as isize),
                    HistoryViewMode::List => -1,
                };
                self.step_selection(step, cols, cx);
            }
            "down" => {
                cx.stop_propagation();
                let step = match self.view_mode {
                    HistoryViewMode::Grid => cols as isize,
                    HistoryViewMode::List => 1,
                };
                self.step_selection(step, cols, cx);
            }
            "left" => {
                cx.stop_propagation();
                self.step_selection(-1, cols, cx);
            }
            "right" => {
                cx.stop_propagation();
                self.step_selection(1, cols, cx);
            }
            "c" if ev.keystroke.modifiers.control => {
                if let Some(id) = self.selected_id.clone() {
                    cx.stop_propagation();
                    self.copy_entry(id, window, cx);
                }
            }
            "delete" => {
                if let Some(id) = self.selected_id.clone() {
                    cx.stop_propagation();
                    self.delete_entry(id, window, cx);
                }
            }
            _ => {}
        }
    }

    fn effective_grid_cols(&self, window: &Window, bp: Breakpoint) -> usize {
        let viewport_w: f32 = window.viewport_size().width.into();
        let list_w = if bp.is_compact() {
            (viewport_w - 84.0).max(260.0)
        } else {
            (viewport_w - 208.0 - 380.0 - 32.0).max(300.0)
        };
        grid_columns_for_width(list_w)
    }

    fn copy_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        window.push_notification(Notification::info("正在复制截图…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&id)?;
                    platform_win32::capture::clipboard::write_png(&bytes)
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| {
                window.push_notification(
                    match result {
                        Ok(()) => Notification::success("已复制截图到剪贴板"),
                        Err(err) => Notification::error(format!("复制失败：{err}")),
                    },
                    cx,
                );
            }) {
                tracing::debug!("复制完成时历史页已关闭：{err}");
            }
        })
        .detach();
    }

    fn save_entry_copy(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        window.push_notification(Notification::info("正在另存截图…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&id)?;
                    let dir = services.current_save_dir();
                    let prefix = services.current_filename_prefix();
                    let path = dir.join(timestamped_filename(&prefix, "png"));
                    storage::paths::write_atomic(&path, &bytes)?;
                    Ok::<PathBuf, String>(path)
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| {
                window.push_notification(
                    match result {
                        Ok(path) => Notification::success(format!(
                            "已保存到：{}",
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("截图文件")
                        )),
                        Err(err) => Notification::error(format!("保存失败：{err}")),
                    },
                    cx,
                );
            }) {
                tracing::debug!("保存完成时历史页已关闭：{err}");
            }
        })
        .detach();
    }

    fn toggle_favorite(
        &mut self,
        id: String,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.services.storage.history.set_favorite(&id, !current) {
            Ok(_) => {
                self.reload(cx);
                window.push_notification(
                    Notification::info(if !current {
                        "已加入收藏"
                    } else {
                        "已取消收藏"
                    }),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("切换收藏失败：{err}")), cx)
            }
        }
    }

    fn delete_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let id = id.clone();
            alert
                .confirm()
                .title("删除截图历史")
                .description("将删除此截图文件，无法恢复。确认继续吗？")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |view, cx| view.delete_confirmed(id.clone(), window, cx));
                    true
                })
        });
    }

    fn delete_confirmed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.storage.history.delete(&id) {
            Ok(_) => {
                self.reload(cx);
                window.push_notification(Notification::info("已删除该截图历史"), cx);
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
                .title("清空未收藏的截图历史")
                .description("将永久删除所有未收藏的历史截图文件，收藏项将被保留。确认继续吗？")
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        match this.services.storage.history.clear_unfavorited() {
                            Ok(removed) => {
                                this.reload(cx);
                                window.push_notification(
                                    Notification::success(format!("已清理 {removed} 条未收藏截图")),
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

    fn pin_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        window.push_notification(Notification::info("正在生成贴图…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&id)?;
                    let image = image::load_from_memory(&bytes)
                        .map_err(|e| format!("解码截图失败：{e}"))?;
                    let geom = PinWindowGeometry {
                        x: 160,
                        y: 120,
                        width: image.width().clamp(32, 720),
                        height: image.height().clamp(32, 540),
                        scale: 1.0,
                        sequence: 1,
                    };
                    services.pins.create(
                        format!("pin-hist-{id}-{}", current_epoch_ms()),
                        Arc::from(bytes),
                        geom,
                        PinOptions::default(),
                    )
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| {
                window.push_notification(
                    match result {
                        Ok(()) => Notification::success("已置顶为原生贴图"),
                        Err(err) => Notification::error(format!("贴图失败：{err}")),
                    },
                    cx,
                );
            }) {
                tracing::debug!("贴图完成时历史页已关闭：{err}");
            }
        })
        .detach();
    }

    fn open_in_studio(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.storage.history.image_path(&id) {
            Ok(path) => {
                self.services
                    .router
                    .open_image_in_studio(format!("历史 {id}"), path);
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("无法打开原图：{err}")), cx)
            }
        }
    }

    fn run_ocr_on_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_busy {
            return;
        }
        self.ocr_busy = true;
        cx.notify();

        let ocr = self.services.ocr.clone();
        let storage = self.services.storage.clone();
        let target_id = id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = storage.history.image(&id)?;
                    let out = ocr.recognize_png(png)?;
                    if !out.text.trim().is_empty() {
                        storage.history.save_ocr_text(&id, &out.text)?;
                    }
                    Ok::<String, String>(out.text)
                })
                .await;

            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.ocr_busy = false;
                if view.selected_id.as_deref() != Some(target_id.as_str()) {
                    view.reload(cx);
                    return;
                }
                match result {
                    Ok(text) if !text.trim().is_empty() => {
                        view.ocr_preview_text = Some(text);
                        view.reload(cx);
                        window.push_notification(Notification::success("OCR 识别完成"), cx);
                    }
                    Ok(_) => {
                        view.ocr_preview_text = Some("（未识别到文字）".into());
                        window.push_notification(Notification::info("未识别到文字"), cx);
                    }
                    Err(err) => {
                        window
                            .push_notification(Notification::error(format!("OCR 失败：{err}")), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("OCR 异步回写时视图已释放：{err}");
            }
        })
        .detach();
    }

    fn decode_qr_on_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let target_id = id.clone();
        window.push_notification(Notification::info("正在解析二维码…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = services.storage.history.image(&id)?;
                    services.ocr.decode_qr_png(&png)
                })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                if view.selected_id.as_deref() != Some(target_id.as_str()) {
                    return;
                }
                match result {
                    Ok(items) => {
                        let count = items.len();
                        view.qr_results = items;
                        window.push_notification(
                            Notification::info(format!("解析到 {count} 个二维码")),
                            cx,
                        );
                    }
                    Err(err) => window.push_notification(
                        Notification::error(format!("二维码解析失败：{err}")),
                        cx,
                    ),
                }
                cx.notify();
            }) {
                tracing::debug!("二维码完成时历史页已关闭：{err}");
            }
        })
        .detach();
    }

    fn thumb_path_for(&self, id: &str) -> Option<PathBuf> {
        self.services.storage.history.thumbnail_path(id).ok()
    }

    fn full_path_for(&self, id: &str) -> Option<PathBuf> {
        self.services.storage.history.image_path(id).ok()
    }

    fn render_list_area(
        &self,
        bp: Breakpoint,
        grid_cols: usize,
        now_ms: u64,
        cx: &mut Context<Self>,
    ) -> gpui_kit::gpui::AnyElement {
        if self.filtered.is_empty() {
            let is_filtered_empty = !self.all_entries.is_empty() && self.has_active_filters(cx);
            let empty = if is_filtered_empty {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("当前筛选无匹配记录"))
                            .description(
                                EmptyDescription::new()
                                    .child("尝试调整关键词、时间范围或取消“仅收藏”筛选。"),
                            ),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("hist-empty-reset")
                                .with_size(Size::Small)
                                .secondary()
                                .icon(icon(ActionIcon::Reset))
                                .label("重置筛选")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_filters(window, cx);
                                })),
                        ),
                    )
            } else {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("暂无截图历史"))
                            .description(
                                EmptyDescription::new()
                                    .child("完成极速截图并保存或复制后，记录会自动归档在此处。"),
                            ),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("hist-empty-shot")
                                .with_size(Size::Small)
                                .primary()
                                .icon(icon(ActionIcon::Capture))
                                .label("立即极速截图")
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.services.router.trigger_screenshot();
                                })),
                        ),
                    )
            };
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(empty)
                .into_any_element();
        }

        let cols = grid_cols.max(1);
        let row_count = match self.view_mode {
            HistoryViewMode::List => self.filtered.len(),
            HistoryViewMode::Grid => self.filtered.len().div_ceil(cols),
        };
        let row_h = match self.view_mode {
            HistoryViewMode::List => px(78.0),
            HistoryViewMode::Grid => px(176.0),
        };
        let item_sizes = Rc::new(vec![size(px(100.0), row_h); row_count]);
        let mode = self.view_mode;
        let is_compact = bp.is_compact();

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .p_3()
            .child(
                v_virtual_list(
                    cx.entity(),
                    "history-vlist",
                    item_sizes,
                    move |view, range, _window, cx| {
                        let border = cx.theme().border;
                        let muted = cx.theme().muted_foreground;
                        let card_bg = cx.theme().group_box;
                        let selected_bg = cx.theme().list_active;
                        let selected_border = cx.theme().list_active_border;
                        range
                            .map(|row_ix| match mode {
                                HistoryViewMode::List => {
                                    let entry = &view.filtered[row_ix];
                                    let id = entry.id.clone();
                                    let selected =
                                        view.selected_id.as_deref() == Some(entry.id.as_str());
                                    let thumb = view.thumb_path_for(&entry.id);
                                    let ago = format_time_ago(entry.created_at_ms, now_ms);
                                    let snippet = if entry.ocr_text.trim().is_empty() {
                                        "无 OCR 文本".to_string()
                                    } else {
                                        entry.ocr_text.chars().take(60).collect()
                                    };
                                    h_flex()
                                        .id(("hist-row", row_ix))
                                        .h(px(72.0))
                                        .w_full()
                                        .min_w_0()
                                        .p_2()
                                        .gap_3()
                                        .items_center()
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(if selected {
                                            selected_border
                                        } else {
                                            border
                                        })
                                        .bg(if selected { selected_bg } else { card_bg })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.focus_handle.focus(window, cx);
                                            this.select_entry(id.clone(), is_compact, cx);
                                        }))
                                        .child(
                                            div()
                                                .w(px(96.0))
                                                .h(px(56.0))
                                                .flex_shrink_0()
                                                .rounded(px(4.0))
                                                .overflow_hidden()
                                                .bg(cx.theme().background)
                                                .children(thumb.map(|p| {
                                                    img(p)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover)
                                                })),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_semibold()
                                                                .child(format!(
                                                                    "{} × {} · {}",
                                                                    entry.width,
                                                                    entry.height,
                                                                    format_bytes(entry.total_bytes)
                                                                )),
                                                        )
                                                        .when(entry.favorite, |el| {
                                                            el.child(
                                                                Tag::warning()
                                                                    .small()
                                                                    .child("收藏"),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted)
                                                                .child(ago),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .truncate()
                                                        .child(snippet),
                                                ),
                                        )
                                        .into_any_element()
                                }
                                HistoryViewMode::Grid => {
                                    let mut row =
                                        h_flex().w_full().min_w_0().h(px(168.0)).gap_3();
                                    for col in 0..cols {
                                        let idx = row_ix * cols + col;
                                        if let Some(entry) = view.filtered.get(idx) {
                                            let id = entry.id.clone();
                                            let selected = view.selected_id.as_deref()
                                                == Some(entry.id.as_str());
                                            let thumb = view.thumb_path_for(&entry.id);
                                            let ago = format_time_ago(entry.created_at_ms, now_ms);
                                            row = row.child(
                                                v_flex()
                                                    .id(("hist-card", idx))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(164.0))
                                                    .p_2()
                                                    .gap_1p5()
                                                    .rounded(px(8.0))
                                                    .border_1()
                                                    .border_color(if selected {
                                                        selected_border
                                                    } else {
                                                        border
                                                    })
                                                    .bg(if selected {
                                                        selected_bg
                                                    } else {
                                                        card_bg
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.focus_handle.focus(window, cx);
                                                            this.select_entry(
                                                                id.clone(),
                                                                is_compact,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .w_full()
                                                            .rounded(px(4.0))
                                                            .overflow_hidden()
                                                            .bg(cx.theme().background)
                                                            .children(thumb.map(|p| {
                                                                img(p).size_full().object_fit(
                                                                    ObjectFit::Contain,
                                                                )
                                                            })),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .min_w_0()
                                                            .justify_between()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                h_flex()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_medium()
                                                                            .truncate()
                                                                            .child(format!(
                                                                                "{}×{}",
                                                                                entry.width,
                                                                                entry.height
                                                                            )),
                                                                    )
                                                                    .when(entry.favorite, |el| {
                                                                        el.child(
                                                                            Tag::warning()
                                                                                .small()
                                                                                .child("收藏"),
                                                                        )
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .flex_shrink_0()
                                                                    .text_color(muted)
                                                                    .child(ago),
                                                            ),
                                                    ),
                                            );
                                        } else {
                                            row = row.child(div().flex_1().min_w_0());
                                        }
                                    }
                                    row.into_any_element()
                                }
                            })
                            .collect()
                    },
                )
                .track_scroll(&self.scroll_handle),
            )
            .into_any_element()
    }

    fn render_detail_pane(
        &self,
        bp: Breakpoint,
        cx: &mut Context<Self>,
    ) -> gpui_kit::gpui::AnyElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        if let Some(entry) = self.selected_entry().cloned() {
            let full_path = self.full_path_for(&entry.id);
            let id_copy = entry.id.clone();
            let id_save = entry.id.clone();
            let id_fav = entry.id.clone();
            let id_pin = entry.id.clone();
            let id_studio = entry.id.clone();
            let id_ocr = entry.id.clone();
            let id_qr = entry.id.clone();
            let id_del = entry.id.clone();
            let is_fav = entry.favorite;
            let ocr_text = self
                .ocr_preview_text
                .clone()
                .or_else(|| (!entry.ocr_text.trim().is_empty()).then_some(entry.ocr_text.clone()));

            v_flex()
                .id("history-detail-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .gap_3()
                .overflow_y_scrollbar()
                .when(bp.is_compact(), |el| {
                    el.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new("hist-compact-back")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .icon(icon(ActionIcon::Back))
                                    .label("返回列表")
                                    .tooltip("返回截图历史列表 (Esc)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.compact_show_detail = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(format!("{} × {}", entry.width, entry.height)),
                            ),
                    )
                    .child(Separator::horizontal())
                })
                .child(
                    GroupBox::new()
                        .fill()
                        .title("大图预览")
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(236.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(border)
                                        .bg(cx.theme().background)
                                        .overflow_hidden()
                                        .children(full_path.map(|p| {
                                            img(p).size_full().object_fit(ObjectFit::Contain)
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .flex_wrap()
                                        .items_center()
                                        .child(Tag::secondary().small().child(format!(
                                            "{} × {} px",
                                            entry.width, entry.height
                                        )))
                                        .child(
                                            Tag::secondary()
                                                .small()
                                                .child(format_bytes(entry.total_bytes)),
                                        )
                                        .when(is_fav, |el| {
                                            el.child(Tag::warning().small().child("已收藏"))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .truncate()
                                        .child(format!("记录 ID：{}", entry.id)),
                                ),
                        ),
                )
                .child(
                    GroupBox::new().fill().title("快捷操作").child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("hist-act-copy")
                                    .with_size(Size::Small)
                                    .primary()
                                    .icon(icon(ActionIcon::Copy))
                                    .label("复制")
                                    .tooltip("复制截图到剪贴板 (Ctrl+C)")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.copy_entry(id_copy.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-save")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .icon(icon(ActionIcon::Save))
                                    .label("保存")
                                    .tooltip("另存 PNG 副本到默认截图目录")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.save_entry_copy(id_save.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-pin")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .icon(icon(ActionIcon::Pin))
                                    .label("贴图")
                                    .tooltip("置顶为桌面原生贴图")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.pin_entry(id_pin.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-ocr")
                                    .with_size(Size::Small)
                                    .outline()
                                    .icon(icon(ActionIcon::Ocr))
                                    .loading(self.ocr_busy)
                                    .disabled(self.ocr_busy)
                                    .label(if self.ocr_busy { "识别中" } else { "OCR" })
                                    .tooltip("识别截图中的文字并写入记录")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_ocr_on_entry(id_ocr.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-qr")
                                    .with_size(Size::Small)
                                    .outline()
                                    .icon(icon(ActionIcon::Qr))
                                    .label("二维码")
                                    .tooltip("解码截图中的二维码内容")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.decode_qr_on_entry(id_qr.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-studio")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .icon(icon(ActionIcon::Edit))
                                    .label("去工作台")
                                    .tooltip("在轻量 Figma 工作台中打开编辑")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_in_studio(id_studio.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-fav")
                                    .with_size(Size::Small)
                                    .outline()
                                    .icon(icon(if is_fav {
                                        ActionIcon::StarFill
                                    } else {
                                        ActionIcon::Star
                                    }))
                                    .label(if is_fav { "取消收藏" } else { "收藏" })
                                    .tooltip(if is_fav {
                                        "移出收藏列表"
                                    } else {
                                        "加入收藏，清空未收藏时将保留"
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_favorite(id_fav.clone(), is_fav, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("hist-act-del")
                                    .with_size(Size::Small)
                                    .danger()
                                    .icon(icon(ActionIcon::Clear))
                                    .label("删除")
                                    .tooltip("删除此截图历史 (Delete)")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.delete_entry(id_del.clone(), window, cx);
                                    })),
                            ),
                    ),
                )
                .when_some(ocr_text, |el, text| {
                    let copy_text = text.clone();
                    el.child(
                        GroupBox::new().fill().title("OCR 识别文本").child(
                            v_flex()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .justify_end()
                                        .child(
                                            Button::new("hist-copy-ocr")
                                                .with_size(Size::XSmall)
                                                .ghost()
                                                .icon(icon(ActionIcon::Copy))
                                                .label("复制文字")
                                                .tooltip("复制 OCR 识别结果到剪贴板")
                                                .on_click(move |_, window, cx| {
                                                    match platform_win32::capture::clipboard::write_text(
                                                        copy_text.clone(),
                                                    ) {
                                                        Ok(()) => window.push_notification(
                                                            Notification::success("已复制 OCR 文本"),
                                                            cx,
                                                        ),
                                                        Err(err) => window.push_notification(
                                                            Notification::error(format!(
                                                                "复制失败：{err}"
                                                            )),
                                                            cx,
                                                        ),
                                                    }
                                                }),
                                        ),
                                )
                                .child(div().text_xs().min_w_0().child(text)),
                        ),
                    )
                })
                .when(!self.qr_results.is_empty(), |el| {
                    el.child(
                        GroupBox::new().fill().title("二维码解码结果").child(
                            v_flex().min_w_0().gap_2().children(
                                self.qr_results.iter().enumerate().map(|(i, qr)| {
                                    let text = qr.content.clone();
                                    h_flex()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .child(qr.content.clone()),
                                        )
                                        .child(
                                            Button::new(("hist-qr-copy", i))
                                                .with_size(Size::XSmall)
                                                .ghost()
                                                .icon(icon(ActionIcon::Copy))
                                                .label("复制")
                                                .tooltip("复制二维码内容到剪贴板")
                                                .on_click(move |_, window, cx| {
                                                    match platform_win32::capture::clipboard::write_text(
                                                        text.clone(),
                                                    ) {
                                                        Ok(()) => window.push_notification(
                                                            Notification::success("已复制二维码内容"),
                                                            cx,
                                                        ),
                                                        Err(err) => window.push_notification(
                                                            Notification::error(format!(
                                                                "复制失败：{err}"
                                                            )),
                                                            cx,
                                                        ),
                                                    }
                                                }),
                                        )
                                }),
                            ),
                        ),
                    )
                })
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("未选择截图"))
                            .description(EmptyDescription::new().child("选择左侧截图查看预览与操作")),
                    ),
                )
                .into_any_element()
        }
    }
}

impl Render for HistoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bp = Breakpoint::from_window(window);
        let grid_cols = self.effective_grid_cols(window, bp);
        let now_ms = current_epoch_ms();
        let border = cx.theme().border;

        let count_badge = Tag::secondary()
            .small()
            .child(if self.filtered.len() == self.all_entries.len() {
                format!("共 {} 条", self.all_entries.len())
            } else {
                format!("显示 {} / {} 条", self.filtered.len(), self.all_entries.len())
            })
            .into_any_element();

        let header_actions = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(
                Button::new("hist-refresh")
                    .with_size(Size::Small)
                    .secondary()
                    .icon(icon(ActionIcon::Refresh))
                    .label("刷新")
                    .tooltip("重新加载截图历史列表")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload(cx);
                    })),
            )
            .child(
                Button::new("hist-clear")
                    .with_size(Size::Small)
                    .danger()
                    .icon(icon(ActionIcon::Clear))
                    .label("清空未收藏")
                    .tooltip("永久删除所有未收藏的截图历史")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_unfavorited(window, cx);
                    })),
            )
            .into_any_element();

        let header = page_header(
            "截图历史",
            Some("方向键切换 · Ctrl+C 复制 · Delete 删除 · Ctrl+F 搜索".into()),
            Some(count_badge),
            None,
            Some(header_actions),
            cx,
        );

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
                    .max_w(px(320.0))
                    .child(Input::new(&self.search_input).with_size(Size::Small)),
            )
            .child(
                TabBar::new("hist-fav-tabs")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(usize::from(self.favorites_only))
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        this.favorites_only = *idx == 1;
                        this.apply_filters(cx);
                    }))
                    .child(Tab::new().label("全部"))
                    .child(Tab::new().label("仅收藏")),
            )
            .child(
                TabBar::new("hist-time-tabs")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(self.time_filter.index())
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        if let Some((tf, _)) = HistoryTimeFilter::ALL.get(*idx) {
                            this.time_filter = *tf;
                            this.apply_filters(cx);
                        }
                    }))
                    .children(
                        HistoryTimeFilter::ALL
                            .iter()
                            .map(|(_, label)| Tab::new().label(*label)),
                    ),
            )
            .child(
                TabBar::new("hist-view-tabs")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(usize::from(self.view_mode == HistoryViewMode::List))
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        this.view_mode = if *idx == 1 {
                            HistoryViewMode::List
                        } else {
                            HistoryViewMode::Grid
                        };
                        cx.notify();
                    }))
                    .child(Tab::new().label("网格"))
                    .child(Tab::new().label("列表")),
            );

        let body = if bp.is_compact() {
            if self.compact_show_detail && self.selected_entry().is_some() {
                self.render_detail_pane(bp, cx)
            } else {
                self.render_list_area(bp, grid_cols, now_ms, cx)
            }
        } else {
            let list_area = self.render_list_area(bp, grid_cols, now_ms, cx);
            let detail_pane = self.render_detail_pane(bp, cx);
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(
                    h_resizable("history-split")
                        .child(
                            resizable_panel()
                                .size_range(px(300.0)..Pixels::MAX)
                                .child(
                                    div()
                                        .size_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .child(list_area),
                                ),
                        )
                        .child(
                            resizable_panel()
                                .size(px(380.0))
                                .size_range(px(280.0)..px(560.0))
                                .fixed()
                                .child(
                                    div()
                                        .size_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .child(detail_pane),
                                ),
                        ),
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
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_xs().text_color(cx.theme().danger).child(err))
                    .child(
                        Button::new("hist-err-retry")
                            .with_size(Size::XSmall)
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

    fn mk(
        id: &str,
        created_at_ms: u64,
        favorite: bool,
        ocr_text: &str,
    ) -> ScreenshotHistorySummary {
        ScreenshotHistorySummary {
            id: id.into(),
            created_at_ms,
            width: 1920,
            height: 1080,
            favorite,
            total_bytes: 120_000,
            ocr_text: ocr_text.into(),
            has_draft: false,
        }
    }

    #[test]
    fn history_filters_by_query_favorite_and_time_window() {
        let now = 10_000_000_000u64;
        let day = 24 * 3600 * 1000;
        let items = vec![
            mk("history-1", now - 1000, true, "Rust GPUI 重构报告"),
            mk("history-2", now - 3 * day, false, "TypeScript 旧文档"),
            mk("history-3", now - 12 * day, true, "Rust 性能分析"),
        ];

        let all_rust = filter_history_entries(&items, "rust", false, HistoryTimeFilter::All, now);
        assert_eq!(all_rust.len(), 2);

        let fav_recent =
            filter_history_entries(&items, "rust", true, HistoryTimeFilter::Today, now);
        assert_eq!(fav_recent.len(), 1);
        assert_eq!(fav_recent[0].id, "history-1");

        let last7 = filter_history_entries(&items, "", false, HistoryTimeFilter::Last7Days, now);
        assert_eq!(last7.len(), 2);

        let by_dim =
            filter_history_entries(&items, "1920x1080", false, HistoryTimeFilter::All, now);
        assert_eq!(by_dim.len(), 3);
    }

    #[test]
    fn grid_columns_adapt_to_available_width() {
        assert_eq!(grid_columns_for_width(320.0), 1);
        assert_eq!(grid_columns_for_width(500.0), 2);
        assert_eq!(grid_columns_for_width(780.0), 3);
        assert_eq!(grid_columns_for_width(1020.0), 4);
    }
}
