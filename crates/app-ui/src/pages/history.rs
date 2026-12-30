use crate::components::antd::empty_state::EmptyState;
use crate::components::antd::image_preview::{
    ImagePreviewModal, PreviewActionCallbacks, PreviewImageItem, open_image_preview_dialog,
};
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, format_bytes};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::ColorName;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render, StatefulInteractiveElement as _,
    Styled, StyledImage as _, Subscription, Task, WeakEntity, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use std::collections::HashMap;
use std::path::PathBuf;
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
        (Self::All, "全部"),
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

/// 根据容器可用宽度与断点计算瀑布流列数（Compact 1–2 列、Medium 2–3 列、Expanded 3–4 列）。
pub fn masonry_columns_for_width(available_width: f32, bp: Breakpoint) -> usize {
    match bp {
        Breakpoint::Compact => {
            if available_width < 460.0 {
                1
            } else {
                2
            }
        }
        Breakpoint::Medium => {
            if available_width < 760.0 {
                2
            } else {
                3
            }
        }
        Breakpoint::Expanded => {
            if available_width < 1120.0 {
                3
            } else {
                4
            }
        }
    }
}

/// 兼容旧测试与调用：按宽度推导列数。
pub fn grid_columns_for_width(available_width: f32) -> usize {
    if available_width < 460.0 {
        1
    } else if available_width < 760.0 {
        2
    } else if available_width < 1120.0 {
        3
    } else {
        4
    }
}

/// 瀑布流最短列贪心分配：按预估高度依次放入当前总高度最短的一列。
pub fn distribute_masonry_columns(estimated_heights: &[f32], columns: usize) -> Vec<Vec<usize>> {
    let cols = columns.max(1);
    let mut buckets = vec![Vec::new(); cols];
    let mut totals = vec![0.0_f32; cols];
    for (idx, &height) in estimated_heights.iter().enumerate() {
        let mut best_col = 0usize;
        let mut best_h = totals[0];
        for (c, &tot) in totals.iter().enumerate().skip(1) {
            if tot < best_h {
                best_h = tot;
                best_col = c;
            }
        }
        buckets[best_col].push(idx);
        totals[best_col] += height.max(48.0) + 12.0;
    }
    buckets
}

/// 根据截图真实宽高比估算卡片缩略图高度（避免极端长图撑爆单列）。
pub fn estimate_history_thumb_height(width: u32, height: u32, col_width: f32) -> f32 {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    (col_width.max(160.0) * (h / w)).clamp(108.0, 320.0)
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

/// 截图历史页面（自适应多列瀑布流 + `Dialog`/`Sheet` 大图详情预览）。
pub struct HistoryPage {
    services: AppServices,
    all_entries: Vec<ScreenshotHistorySummary>,
    filtered: Vec<ScreenshotHistorySummary>,
    thumb_paths: HashMap<String, PathBuf>,
    full_paths: HashMap<String, PathBuf>,
    selected_id: Option<String>,
    favorites_only: bool,
    time_filter: HistoryTimeFilter,
    search_input: Entity<InputState>,
    search_task: Option<Task<()>>,
    focus_handle: FocusHandle,
    ocr_busy: bool,
    active_preview: Option<WeakEntity<ImagePreviewModal>>,
    query: super::ListQuery,
    loading: bool,
    load_task: Option<Task<()>>,
    load_error: Option<String>,
    visible_limit: usize,
    _subs: Vec<Subscription>,
    watch_task: Option<Task<()>>,
}

impl HistoryPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索 OCR 文本、尺寸或编号...")
        });
        let search_sub = cx.subscribe_in(&search_input, window, |this, _, ev, _, cx| {
            match ev {
                InputEvent::PressEnter { .. } => {
                    this.search_task = None;
                    this.apply_filters(cx);
                }
                InputEvent::Change => {
                    this.search_task = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                        if let Err(err) = this.update(cx, |view, cx| view.apply_filters(cx)) {
                            tracing::debug!("截图搜索防抖回调时视图已关闭：{err}");
                        }
                    }));
                }
                _ => {}
            }
        });

        let mut page = Self {
            services,
            all_entries: Vec::new(),
            filtered: Vec::new(),
            thumb_paths: HashMap::new(),
            full_paths: HashMap::new(),
            selected_id: None,
            favorites_only: false,
            time_filter: HistoryTimeFilter::All,
            search_input,
            search_task: None,
            focus_handle: cx.focus_handle(),
            ocr_busy: false,
            active_preview: None,
            query: super::ListQuery::default(),
            loading: true,
            load_task: None,
            load_error: None,
            visible_limit: 36,
            _subs: vec![search_sub],
            watch_task: None,
        };
        page.set_active(true, window, cx);
        page.reload(cx);
        page
    }

    pub fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !active {
            self.watch_task = None;
            self.load_task = None;
            self.search_task = None;
            self.query.advance();
            return;
        }
        if self.watch_task.is_some() {
            return;
        }
        let live = self.services.live.clone();
        let mut seen = live.history_rev();
        self.watch_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                let rev = live.history_rev();
                if seen != rev {
                    if this.update_in(cx, |view, window, cx| {
                        if window.is_visible() {
                            seen = rev;
                            view.reload(cx);
                        }
                    }).is_err() {
                        break;
                    }
                }
            }
        }));
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let generation = self.query.advance();
        let storage = self.services.storage.clone();
        self.loading = self.all_entries.is_empty();
        cx.notify();
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let entries = storage.history.list()?;
                    let mut thumbs = HashMap::with_capacity(entries.len());
                    let mut fulls = HashMap::with_capacity(entries.len());
                    for entry in &entries {
                        if let Ok(p) = storage.history.thumbnail_path(&entry.id) {
                            thumbs.insert(entry.id.clone(), p);
                        }
                        if let Ok(p) = storage.history.image_path(&entry.id) {
                            fulls.insert(entry.id.clone(), p);
                        }
                    }
                    Ok::<(Vec<ScreenshotHistorySummary>, HashMap<String, PathBuf>, HashMap<String, PathBuf>), String>(
                        (entries, thumbs, fulls),
                    )
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.query.accepts(generation) {
                    return;
                }
                view.loading = false;
                match res {
                    Ok((entries, thumbs, fulls)) => {
                        view.load_error = None;
                        view.all_entries = entries;
                        view.thumb_paths = thumbs;
                        view.full_paths = fulls;
                    }
                    Err(err) => {
                        view.load_error = Some(format!("读取失败：{err}"));
                    }
                }
                view.apply_filters(cx);
            }) {
                tracing::debug!("加载历史完成时视图已关闭：{err}");
            }
        }));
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
            }
        } else {
            self.selected_id = self.filtered.first().map(|e| e.id.clone());
        }
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected_id.as_deref()?;
        self.filtered.iter().position(|e| e.id == id)
    }

    fn select_entry(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected_id.as_deref() != Some(id.as_str()) {
            self.selected_id = Some(id);
            cx.notify();
        }
    }

    fn open_preview(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select_entry(id.clone(), cx);
        let Some(initial_idx) = self.filtered.iter().position(|e| e.id == id) else {
            return;
        };
        let now_ms = current_epoch_ms();
        let items: Vec<PreviewImageItem> = self
            .filtered
            .iter()
            .map(|entry| {
                let path = self
                    .full_paths
                    .get(&entry.id)
                    .cloned()
                    .or_else(|| self.thumb_paths.get(&entry.id).cloned());
                let time_ago = format_time_ago(entry.created_at_ms, now_ms);
                PreviewImageItem {
                    id: entry.id.clone(),
                    path,
                    width: entry.width,
                    height: entry.height,
                    byte_size: entry.total_bytes,
                    subtitle: Some(time_ago.clone()),
                    favorite: entry.favorite,
                    metadata: vec![
                        ("分辨率".into(), format!("{} × {}", entry.width, entry.height)),
                        ("大小".into(), format_bytes(entry.total_bytes)),
                        ("时间".into(), time_ago),
                        ("编号".into(), entry.id.clone()),
                    ],
                    ocr_text: (!entry.ocr_text.trim().is_empty()).then(|| entry.ocr_text.clone()),
                    qr_results: Vec::new(),
                }
            })
            .collect();

        let page_copy = cx.entity().clone();
        let page_save = cx.entity().clone();
        let page_pin = cx.entity().clone();
        let page_ocr = cx.entity().clone();
        let page_qr = cx.entity().clone();
        let page_studio = cx.entity().clone();
        let page_fav = cx.entity().clone();
        let page_del = cx.entity().clone();
        let page_idx = cx.entity().clone();

        let callbacks = PreviewActionCallbacks {
            on_copy: Some(Arc::new(move |target_id, window, cx| {
                page_copy.update(cx, |this, cx| this.copy_entry(target_id.to_string(), window, cx));
            })),
            on_save: Some(Arc::new(move |target_id, window, cx| {
                page_save.update(cx, |this, cx| {
                    this.save_entry_copy(target_id.to_string(), window, cx)
                });
            })),
            on_pin: Some(Arc::new(move |target_id, window, cx| {
                page_pin.update(cx, |this, cx| this.pin_entry(target_id.to_string(), window, cx));
            })),
            on_ocr: Some(Arc::new(move |target_id, window, cx| {
                page_ocr.update(cx, |this, cx| {
                    this.run_ocr_on_entry(target_id.to_string(), window, cx)
                });
            })),
            on_qr: Some(Arc::new(move |target_id, window, cx| {
                page_qr.update(cx, |this, cx| {
                    this.decode_qr_on_entry(target_id.to_string(), window, cx)
                });
            })),
            on_studio: Some(Arc::new(move |target_id, window, cx| {
                page_studio.update(cx, |this, cx| {
                    this.open_in_studio(target_id.to_string(), window, cx)
                });
            })),
            on_toggle_favorite: Some(Arc::new(move |target_id, fav, window, cx| {
                page_fav.update(cx, |this, cx| {
                    this.toggle_favorite(target_id.to_string(), fav, window, cx)
                });
            })),
            on_delete: Some(Arc::new(move |target_id, window, cx| {
                page_del.update(cx, |this, cx| {
                    this.delete_confirmed(target_id.to_string(), window, cx)
                });
            })),
            on_index_change: Some(Arc::new(move |target_id, _, cx| {
                page_idx.update(cx, |this, cx| this.select_entry(target_id.to_string(), cx));
            })),
        };

        let modal = open_image_preview_dialog("图片预览", items, initial_idx, callbacks, window, cx);
        self.active_preview = Some(modal.downgrade());
    }

    fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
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
        self.select_entry(id, cx);
    }

    fn available_content_width(window: &Window, bp: Breakpoint) -> f32 {
        let viewport_w: f32 = window.viewport_size().width.into();
        let sidebar_w = if bp.is_compact() { 64.0 } else { 208.0 };
        (viewport_w - sidebar_w - 32.0).max(280.0)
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
            "escape" if window.has_active_sheet(cx) => {
                cx.stop_propagation();
                window.close_sheet(cx);
            }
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
                    self.open_preview(id, window, cx);
                }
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

    fn copy_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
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
                        Ok(()) => Notification::success("已复制截图"),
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
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&id)?;
                    let dir = services.current_save_dir();
                    let pattern = services.current_file_naming_pattern();
                    let path = storage::config::ensure_unique_output_path(&dir, pattern, "png")?;
                    storage::paths::write_atomic(&path, &bytes)?;
                    Ok::<PathBuf, String>(path)
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| {
                window.push_notification(
                    match result {
                        Ok(path) => Notification::success(format!(
                            "已保存：{}",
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
                if let Some(modal) = self.active_preview.as_ref().and_then(|w| w.upgrade()) {
                    modal.update(cx, |m, cx| m.set_item_favorite(&id, !current, cx));
                }
                self.reload(cx);
                window.push_notification(
                    Notification::info(if !current { "已收藏" } else { "已取消收藏" }),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("操作失败：{err}")), cx)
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
                .title("删除截图")
                .description("删除后无法恢复，确认继续？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("删除")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |view, cx| view.delete_confirmed(id.clone(), window, cx));
                    true
                })
        });
    }

    fn delete_confirmed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.storage.history.delete(&id) {
            Ok(_) => {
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
                .title("清空未收藏截图")
                .description("将永久删除所有未收藏截图，收藏项保留。确认继续？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("清空")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        match this.services.storage.history.clear_unfavorited() {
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

    fn pin_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&id)?;
                    let image = image::load_from_memory(&bytes)
                        .map_err(|e| format!("解码失败：{e}"))?;
                    let geom = PinWindowGeometry {
                        x: 160,
                        y: 120,
                        width: image.width().clamp(32, 720),
                        height: image.height().clamp(32, 540),
                        scale: 1.0,
                        sequence: 1,
                    };
                    let pin_id = crate::services::make_valid_pin_id(
                        &format!("hist-{id}"),
                        current_epoch_ms() as u64,
                    );
                    services.pins.create(
                        pin_id,
                        Arc::from(bytes),
                        geom,
                        PinOptions::default(),
                    )
                })
                .await;
            if let Err(err) = this.update_in(cx, |_, window, cx| {
                window.push_notification(
                    match result {
                        Ok(()) => Notification::success("已置顶贴图"),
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
        match self.full_paths.get(&id).cloned() {
            Some(path) => {
                self.services
                    .router
                    .open_image_in_studio(format!("截图 {id}"), path);
            }
            None => {
                window.push_notification(Notification::error("原图文件不存在"), cx);
            }
        }
    }

    fn run_ocr_on_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_busy {
            return;
        }
        self.ocr_busy = true;
        if let Some(modal) = self.active_preview.as_ref().and_then(|w| w.upgrade()) {
            modal.update(cx, |m, cx| m.set_ocr_busy(true, cx));
        }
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
                        if let Some(modal) =
                            view.active_preview.as_ref().and_then(|w| w.upgrade())
                        {
                            modal.update(cx, |m, cx| m.update_ocr_text(&target_id, text, cx));
                        }
                        view.reload(cx);
                        window.push_notification(Notification::success("OCR 完成"), cx);
                    }
                    Ok(_) => {
                        if let Some(modal) =
                            view.active_preview.as_ref().and_then(|w| w.upgrade())
                        {
                            modal.update(cx, |m, cx| {
                                m.update_ocr_text(&target_id, "（未识别到文字）".into(), cx)
                            });
                        }
                        window.push_notification(Notification::info("未识别到文字"), cx);
                    }
                    Err(err) => {
                        if let Some(modal) =
                            view.active_preview.as_ref().and_then(|w| w.upgrade())
                        {
                            modal.update(cx, |m, cx| m.set_ocr_busy(false, cx));
                        }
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
                        let qr_texts: Vec<String> = items.into_iter().map(|q| q.content).collect();
                        if let Some(modal) =
                            view.active_preview.as_ref().and_then(|w| w.upgrade())
                        {
                            modal.update(cx, |m, cx| {
                                m.update_qr_results(&target_id, qr_texts, cx)
                            });
                        }
                        window.push_notification(
                            Notification::info(format!("识别到 {count} 个二维码")),
                            cx,
                        );
                    }
                    Err(err) => window.push_notification(
                        Notification::error(format!("二维码识别失败：{err}")),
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

    fn render_masonry(
        &self,
        window: &Window,
        bp: Breakpoint,
        now_ms: u64,
        cx: &mut Context<Self>,
    ) -> gpui_kit::gpui::AnyElement {
        if self.loading && self.all_entries.is_empty() {
            let radius = cx.theme().radius;
            let radius_lg = cx.theme().radius_lg;
            let border = cx.theme().border;
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .p_4()
                .child(
                    h_flex().w_full().items_start().gap_3().children((0..3).map(|col| {
                        v_flex().flex_1().gap_3().children((0..3).map(move |row| {
                            let h = 130.0 + (((col * 3 + row) % 3) as f32) * 44.0;
                            v_flex()
                                .w_full()
                                .rounded(radius_lg)
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .child(Skeleton::new().w_full().h(px(h)))
                                .child(
                                    h_flex()
                                        .p_2()
                                        .justify_between()
                                        .child(Skeleton::new().w(px(88.0)).h(px(12.0)).rounded(radius))
                                        .child(
                                            Skeleton::new()
                                                .secondary()
                                                .w(px(48.0))
                                                .h(px(12.0))
                                                .rounded(radius),
                                        ),
                                )
                        }))
                    })),
                )
                .into_any_element();
        }

        if self.filtered.is_empty() {
            let is_filtered_empty = !self.all_entries.is_empty() && self.has_active_filters(cx);
            let empty = if is_filtered_empty {
                EmptyState::new(ActionIcon::Search, "无匹配截图")
                    .description("可重置筛选条件查看全部截图记录")
                    .action(
                        Button::new("hist-empty-reset").cursor_pointer()
                            .with_size(Size::Small)
                            .ghost()
                            .label("重置筛选")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_filters(window, cx);
                            })),
                    )
            } else {
                EmptyState::new(ActionIcon::History, "暂无截图记录")
                    .description("使用 Ctrl+1 或点击左侧「快速截图」完成后将自动保存在此")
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

        let avail_w = Self::available_content_width(window, bp);
        let cols = masonry_columns_for_width(avail_w, bp);
        let gap = 12.0;
        let col_w = ((avail_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(160.0);

        let visible_count = self.filtered.len().min(self.visible_limit.max(36));
        let remaining_count = self.filtered.len().saturating_sub(visible_count);
        let thumb_heights: Vec<f32> = self
            .filtered
            .iter()
            .take(visible_count)
            .map(|e| estimate_history_thumb_height(e.width, e.height, col_w))
            .collect();
        let card_heights: Vec<f32> = thumb_heights.iter().map(|h| h + 46.0).collect();
        let column_buckets = distribute_masonry_columns(&card_heights, cols);

        let border = cx.theme().border;
        let card_bg = cx.theme().group_box;
        let muted = cx.theme().muted_foreground;
        let selected_border = cx.theme().list_active_border;
        let hover_bg = cx.theme().list_hover;
        let radius_lg = cx.theme().radius_lg;
        let secondary_bg = cx.theme().secondary;
        let page_entity = cx.entity().clone();

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scrollbar()
            .px(px(crate::themes::tokens::page_px(cx)))
            .py(px(crate::themes::tokens::page_py(cx)))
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
                                let entry = &self.filtered[idx];
                                let thumb_h = thumb_heights[idx];
                                let selected =
                                    self.selected_id.as_deref() == Some(entry.id.as_str());
                                let thumb_path = self.thumb_paths.get(&entry.id).cloned();
                                let saved_path = entry.saved_path.clone();
                                let has_saved_path = !saved_path.is_empty();
                                let is_video = saved_path
                                    .to_ascii_lowercase()
                                    .ends_with(".mp4");
                                let id_open = entry.id.clone();
                                let saved_open = saved_path.clone();
                                let saved_reveal = saved_path.clone();
                                let id_copy = entry.id.clone();
                                let id_fav = entry.id.clone();
                                let id_ctx = entry.id.clone();
                                let is_fav = entry.favorite;
                                let has_ocr = !entry.ocr_text.trim().is_empty() && !has_saved_path;
                                let ext_badge: Option<&'static str> = if is_video {
                                    Some("录屏")
                                } else if has_saved_path {
                                    Some("长截图")
                                } else {
                                    None
                                };
                                let page_for_ctx = page_entity.clone();

                                v_flex()
                                    .id(("hist-masonry-card", idx))
                                    .w_full()
                                    .min_w_0()
                                    .rounded(radius_lg)
                                    .border_1()
                                    .border_color(if selected { selected_border } else { border })
                                    .bg(card_bg)
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .hover(move |el| el.bg(hover_bg))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.focus_handle.focus(window, cx);
                                        if !saved_open.is_empty() {
                                            let p = PathBuf::from(&saved_open);
                                            std::thread::spawn(move || {
                                                let _ = platform_win32::pin::file_card::open_file_default(&p);
                                            });
                                        } else {
                                            this.open_preview(id_open.clone(), window, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(thumb_h))
                                            .bg(secondary_bg)
                                            .overflow_hidden()
                                            .when_some(thumb_path, |el, p| {
                                                el.child(
                                                    img(p)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover),
                                                )
                                            })
                                            .when(is_video, |el| {
                                                el.child(
                                                    div()
                                                        .size_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            Icon::new(icon(ActionIcon::Record))
                                                                .size(px(28.0))
                                                                .text_color(muted),
                                                        ),
                                                )
                                            })
                                            .when_some(ext_badge, |el, badge| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top_1p5()
                                                        .left_1p5()
                                                        .child(
                                                            Tag::color(if is_video {
                                                                ColorName::Blue
                                                            } else {
                                                                ColorName::Cyan
                                                            })
                                                            .small()
                                                            .child(badge),
                                                        ),
                                                )
                                            })
                                            .when(has_ocr, |el| {
                                                el.child(
                                                    div()
                                                        .absolute()
                                                        .top_1p5()
                                                        .left_1p5()
                                                        .child(Tag::color(ColorName::Green).small().child("OCR")),
                                                )
                                            }),
                                    )
                                    .child(Separator::horizontal())
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .px_2p5()
                                            .py_1p5()
                                            .gap_1()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .truncate()
                                                            .child(format!(
                                                                "{} × {}",
                                                                entry.width, entry.height
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted)
                                                            .truncate()
                                                            .child(format!(
                                                                "{} · {}",
                                                                format_time_ago(
                                                                    entry.created_at_ms,
                                                                    now_ms
                                                                ),
                                                                format_bytes(entry.total_bytes)
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_0p5()
                                                    .flex_shrink_0()
                                                    .child(
                                                        Button::new(("hist-card-copy", idx)).cursor_pointer()
                                                            .with_size(Size::XSmall)
                                                            .ghost()
                                                            .icon(icon(if has_saved_path {
                                                                ActionIcon::FolderOpen
                                                            } else {
                                                                ActionIcon::Copy
                                                            }))
                                                            .tooltip(if has_saved_path {
                                                                "打开文件位置"
                                                            } else {
                                                                "复制"
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    if !saved_reveal.is_empty() {
                                                                        let p = PathBuf::from(&saved_reveal);
                                                                        std::thread::spawn(move || {
                                                                            let _ = platform_win32::pin::file_card::reveal_in_explorer(&p);
                                                                        });
                                                                    } else {
                                                                        this.copy_entry(
                                                                            id_copy.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    }
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(("hist-card-fav", idx)).cursor_pointer()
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
                                                                        is_fav,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .context_menu(move |menu, _, _| {
                                        build_history_context_menu(
                                            menu,
                                            page_for_ctx.clone(),
                                            id_ctx.clone(),
                                            is_fav,
                                        )
                                    })
                            }))
                    })),
            )
            .when(remaining_count > 0, |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .justify_center()
                        .pt_4()
                        .pb_2()
                        .child(
                            Button::new("hist-load-more").cursor_pointer()
                                .small()
                                .label(format!("加载更多（剩余 {remaining_count} 条）"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.visible_limit = this.visible_limit.saturating_add(36);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for HistoryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bp = Breakpoint::from_window(window);
        let now_ms = current_epoch_ms();
        let border = cx.theme().border;

        let count_badge = Tag::color(ColorName::Gray)
            .small()
            .child(if self.filtered.len() == self.all_entries.len() {
                format!("{} 条", self.all_entries.len())
            } else {
                format!("{} / {} 条", self.filtered.len(), self.all_entries.len())
            })
            .into_any_element();

        let control_size = crate::themes::tokens::form_size(cx);
        let header_actions = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(
                Button::new("hist-clear-unfavorited").cursor_pointer()
                    .with_size(control_size)
                    .danger()
                    .label("清空未收藏")
                    .tooltip("删除所有未收藏的截图历史")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_unfavorited(window, cx)
                    })),
            )
            .into_any_element();

        let header = page_header(
            "截图历史",
            None,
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
                TabBar::new("hist-fav-tabs")
                    .pill()
                    .with_size(Size::XSmall)
                    .selected_index(usize::from(self.favorites_only))
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        this.favorites_only = *idx == 1;
                        this.apply_filters(cx);
                    }))
                    .child(Tab::new().cursor_pointer().label("全部"))
                    .child(Tab::new().cursor_pointer().label("仅收藏")),
            )
            .child(
                TabBar::new("hist-time-tabs")
                    .pill()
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
                            .map(|(_, label)| Tab::new().cursor_pointer().label(*label)),
                    ),
            );

        let body = self.render_masonry(window, bp, now_ms, cx);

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
                            .child(Alert::error("hist-load-err", err).title("读取失败")),
                    )
                    .child(
                        Button::new("hist-err-retry").cursor_pointer()
                            .with_size(Size::Small)
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
            }))
            .child(filter_bar)
            .child(body)
    }
}

fn build_history_context_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    page: Entity<HistoryPage>,
    id: String,
    is_fav: bool,
) -> gpui_kit::component::menu::PopupMenu {
    let p_open = page.clone();
    let p_copy = page.clone();
    let p_pin = page.clone();
    let p_ocr = page.clone();
    let p_studio = page.clone();
    let p_fav = page.clone();
    let p_del = page;
    let id_open = id.clone();
    let id_copy = id.clone();
    let id_pin = id.clone();
    let id_ocr = id.clone();
    let id_studio = id.clone();
    let id_fav = id.clone();
    let id_del = id;

    menu.item(
        PopupMenuItem::new("大图预览")
            .icon(icon(ActionIcon::Search))
            .on_click(move |_, window, cx| {
                p_open.update(cx, |this, cx| this.open_preview(id_open.clone(), window, cx));
            }),
    )
    .item(
        PopupMenuItem::new("复制原图")
            .icon(icon(ActionIcon::Copy))
            .on_click(move |_, window, cx| {
                p_copy.update(cx, |this, cx| this.copy_entry(id_copy.clone(), window, cx));
            }),
    )
    .item(
        PopupMenuItem::new("置顶贴图")
            .icon(icon(ActionIcon::Pin))
            .on_click(move |_, window, cx| {
                p_pin.update(cx, |this, cx| this.pin_entry(id_pin.clone(), window, cx));
            }),
    )
    .item(
        PopupMenuItem::new("OCR 识别")
            .icon(icon(ActionIcon::Ocr))
            .on_click(move |_, window, cx| {
                p_ocr.update(cx, |this, cx| {
                    this.run_ocr_on_entry(id_ocr.clone(), window, cx)
                });
            }),
    )
    .item(
        PopupMenuItem::new("在画板打开")
            .icon(icon(ActionIcon::Studio))
            .on_click(move |_, window, cx| {
                p_studio.update(cx, |this, cx| {
                    this.open_in_studio(id_studio.clone(), window, cx)
                });
            }),
    )
    .item(
        PopupMenuItem::new(if is_fav { "取消收藏" } else { "加入收藏" })
            .icon(icon(if is_fav {
                ActionIcon::StarFill
            } else {
                ActionIcon::Star
            }))
            .on_click(move |_, window, cx| {
                p_fav.update(cx, |this, cx| {
                    this.toggle_favorite(id_fav.clone(), is_fav, window, cx)
                });
            }),
    )
    .separator()
    .item(
        PopupMenuItem::new("删除")
            .icon(icon(ActionIcon::Clear))
            .danger()
            .on_click(move |_, window, cx| {
                p_del.update(cx, |this, cx| this.delete_entry(id_del.clone(), window, cx));
            }),
    )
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
            saved_path: String::new(),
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
    fn masonry_columns_and_shortest_column_distribution() {
        assert_eq!(masonry_columns_for_width(360.0, Breakpoint::Compact), 1);
        assert_eq!(masonry_columns_for_width(520.0, Breakpoint::Compact), 2);
        assert_eq!(masonry_columns_for_width(700.0, Breakpoint::Medium), 2);
        assert_eq!(masonry_columns_for_width(840.0, Breakpoint::Medium), 3);
        assert_eq!(masonry_columns_for_width(1020.0, Breakpoint::Expanded), 3);
        assert_eq!(masonry_columns_for_width(1280.0, Breakpoint::Expanded), 4);

        let cols = distribute_masonry_columns(&[300.0, 120.0, 140.0, 110.0], 2);
        // idx 0 -> col 0 (312); idx 1 -> col 1 (132); idx 2 -> col 1 (284); idx 3 -> col 1 (406)
        assert_eq!(cols[0], vec![0]);
        assert_eq!(cols[1], vec![1, 2, 3]);
    }
}
