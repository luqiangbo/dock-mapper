use crate::services::{AppServices, QrDecodedItem, format_bytes};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, StyledExt as _, VirtualListScrollHandle, WindowExt as _,
    h_flex, v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement, Render, StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription,
    Task, Window, div, img, prelude::FluentBuilder as _, px, size,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryViewMode {
    Grid,
    List,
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
/// 网格与列表虚拟滚动、本地文件直读大图预览、复制、收藏、删除、清空未收藏、OCR/二维码解析、贴图与转入工作台。
pub struct HistoryPage {
    services: AppServices,
    all_entries: Vec<ScreenshotHistorySummary>,
    filtered: Vec<ScreenshotHistorySummary>,
    selected_id: Option<String>,
    favorites_only: bool,
    time_filter: HistoryTimeFilter,
    view_mode: HistoryViewMode,
    search_input: Entity<InputState>,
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
            search_input,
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
            }
        } else {
            self.selected_id = self.filtered.first().map(|e| e.id.clone());
        }
        cx.notify();
    }

    fn selected_entry(&self) -> Option<&ScreenshotHistorySummary> {
        let id = self.selected_id.as_deref()?;
        self.filtered.iter().find(|e| e.id == id)
    }

    fn select_entry(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected_id.as_deref() != Some(id.as_str()) {
            self.selected_id = Some(id);
            self.ocr_preview_text = None;
            self.qr_results.clear();
            cx.notify();
        }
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
}

impl Render for HistoryPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;
        let accent = cx.theme().primary;
        let now_ms = current_epoch_ms();

        let toolbar = h_flex()
            .p_3()
            .gap_2()
            .items_center()
            .flex_wrap()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .w(px(260.0))
                    .child(Input::new(&self.search_input).with_size(Size::Small)),
            )
            .child(
                Button::new("hist-fav-filter")
                    .with_size(Size::Small)
                    .ghost()
                    .toggled(self.favorites_only)
                    .label("仅收藏")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.favorites_only = !this.favorites_only;
                        this.apply_filters(cx);
                    })),
            )
            .children(
                HistoryTimeFilter::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, &(tf, label))| {
                        Button::new(("hist-tf", i))
                            .with_size(Size::XSmall)
                            .ghost()
                            .toggled(self.time_filter == tf)
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.time_filter = tf;
                                this.apply_filters(cx);
                            }))
                    }),
            )
            .child(div().flex_1())
            .child(
                Button::new("hist-mode-grid")
                    .with_size(Size::XSmall)
                    .ghost()
                    .toggled(self.view_mode == HistoryViewMode::Grid)
                    .label("网格")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view_mode = HistoryViewMode::Grid;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("hist-mode-list")
                    .with_size(Size::XSmall)
                    .ghost()
                    .toggled(self.view_mode == HistoryViewMode::List)
                    .label("列表")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view_mode = HistoryViewMode::List;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("hist-refresh")
                    .with_size(Size::Small)
                    .secondary()
                    .label("刷新")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload(cx);
                    })),
            )
            .child(
                Button::new("hist-clear")
                    .with_size(Size::Small)
                    .danger()
                    .label("清空未收藏")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_unfavorited(window, cx);
                    })),
            );

        // 左侧虚拟列表 / 2 列网格
        let list_area = if self.filtered.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("暂无符合条件的截图历史"),
                )
                .child(
                    Button::new("hist-empty-shot")
                        .with_size(Size::Small)
                        .primary()
                        .label("立即极速截图")
                        .on_click(cx.listener(|this, _, _, _| {
                            this.services.router.trigger_screenshot();
                        })),
                )
                .into_any_element()
        } else {
            let row_count = match self.view_mode {
                HistoryViewMode::List => self.filtered.len(),
                HistoryViewMode::Grid => self.filtered.len().div_ceil(2),
            };
            let row_h = match self.view_mode {
                HistoryViewMode::List => px(78.0),
                HistoryViewMode::Grid => px(176.0),
            };
            let item_sizes = Rc::new(vec![size(px(100.0), row_h); row_count]);
            let mode = self.view_mode;

            div()
                .flex_1()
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
                            let card_bg = cx.theme().secondary;
                            let accent = cx.theme().primary;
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
                                            entry.ocr_text.chars().take(48).collect()
                                        };
                                        h_flex()
                                            .id(("hist-row", row_ix))
                                            .h(px(72.0))
                                            .w_full()
                                            .p_2()
                                            .gap_3()
                                            .items_center()
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(if selected { accent } else { border })
                                            .bg(card_bg)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_entry(id.clone(), cx);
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
                                                            .gap_2()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_semibold()
                                                                    .child(format!(
                                                                        "{} × {} · {}",
                                                                        entry.width,
                                                                        entry.height,
                                                                        format_bytes(
                                                                            entry.total_bytes
                                                                        )
                                                                    )),
                                                            )
                                                            .when(entry.favorite, |el| {
                                                                el.child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(accent)
                                                                        .child("★ 收藏"),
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
                                        let mut row = h_flex().w_full().h(px(168.0)).gap_3();
                                        for col in 0..2 {
                                            let idx = row_ix * 2 + col;
                                            if let Some(entry) = view.filtered.get(idx) {
                                                let id = entry.id.clone();
                                                let selected = view.selected_id.as_deref()
                                                    == Some(entry.id.as_str());
                                                let thumb = view.thumb_path_for(&entry.id);
                                                let ago =
                                                    format_time_ago(entry.created_at_ms, now_ms);
                                                row = row.child(
                                                    v_flex()
                                                        .id(("hist-card", idx))
                                                        .flex_1()
                                                        .h(px(164.0))
                                                        .p_2()
                                                        .gap_1p5()
                                                        .rounded(px(8.0))
                                                        .border_1()
                                                        .border_color(if selected {
                                                            accent
                                                        } else {
                                                            border
                                                        })
                                                        .bg(card_bg)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.select_entry(id.clone(), cx);
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex_1()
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
                                                                .justify_between()
                                                                .items_center()
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_medium()
                                                                        .child(format!(
                                                                            "{}×{}{}",
                                                                            entry.width,
                                                                            entry.height,
                                                                            if entry.favorite {
                                                                                " ★"
                                                                            } else {
                                                                                ""
                                                                            }
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(muted)
                                                                        .child(ago),
                                                                ),
                                                        ),
                                                );
                                            } else {
                                                row = row.child(div().flex_1());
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
        };

        // 右侧大图预览与操作详情栏
        let preview_pane = if let Some(entry) = self.selected_entry().cloned() {
            let full_path = self.full_path_for(&entry.id);
            let id_copy = entry.id.clone();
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
                .w(px(380.0))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(border)
                .p_4()
                .gap_3()
                .overflow_y_scrollbar()
                .child(div().text_sm().font_semibold().child("大图预览与操作"))
                .child(
                    div()
                        .w_full()
                        .h(px(240.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(border)
                        .bg(card_bg)
                        .overflow_hidden()
                        .children(full_path.map(|p| img(p).size_full().object_fit(ObjectFit::Contain))),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("分辨率：{} × {} px", entry.width, entry.height))
                        .child(format!("占用空间：{}", format_bytes(entry.total_bytes)))
                        .child(format!("记录 ID：{}", entry.id)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("hist-act-copy")
                                .with_size(Size::Small)
                                .primary()
                                .label("复制图片")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.copy_entry(id_copy.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-studio")
                                .with_size(Size::Small)
                                .secondary()
                                .label("在工作台打开")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_in_studio(id_studio.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-pin")
                                .with_size(Size::Small)
                                .secondary()
                                .label("贴图置顶")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.pin_entry(id_pin.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-fav")
                                .with_size(Size::Small)
                                .outline()
                                .label(if is_fav { "取消收藏" } else { "收藏" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_favorite(id_fav.clone(), is_fav, window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-ocr")
                                .with_size(Size::Small)
                                .outline()
                                .label(if self.ocr_busy { "OCR 识别中..." } else { "OCR 识别" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_ocr_on_entry(id_ocr.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-qr")
                                .with_size(Size::Small)
                                .outline()
                                .label("二维码解析")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.decode_qr_on_entry(id_qr.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("hist-act-del")
                                .with_size(Size::Small)
                                .danger()
                                .label("删除")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.delete_entry(id_del.clone(), window, cx);
                                })),
                        ),
                )
                .when_some(ocr_text, |el, text| {
                    let copy_text = text.clone();
                    el.child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(border)
                            .bg(card_bg)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_xs().font_semibold().child("OCR 文本"))
                                    .child(
                                        Button::new("hist-copy-ocr")
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .label("复制文字")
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
                            .child(div().text_xs().child(text)),
                    )
                })
                .when(!self.qr_results.is_empty(), |el| {
                    el.child(
                        v_flex()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(accent)
                            .bg(card_bg)
                            .child(div().text_xs().font_semibold().child("二维码解码结果"))
                            .children(self.qr_results.iter().enumerate().map(|(i, qr)| {
                                let text = qr.content.clone();
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().text_xs().child(qr.content.clone()))
                                    .child(
                                        Button::new(("hist-qr-copy", i))
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .label("复制")
                                            .on_click(move |_, window, cx| {
                                                if let Ok(()) =
                                                    platform_win32::capture::clipboard::write_text(
                                                        text.clone(),
                                                    )
                                                {
                                                    window.push_notification(
                                                        Notification::success("已复制二维码内容"),
                                                        cx,
                                                    );
                                                }
                                            }),
                                    )
                            })),
                    )
                })
                .into_any_element()
        } else {
            v_flex()
                .w(px(340.0))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(border)
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("选择左侧截图查看详情"),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .overflow_hidden()
            .children(
                self.load_error
                    .clone()
                    .map(|err| div().p_2().text_color(cx.theme().danger).child(err)),
            )
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(list_area)
                    .child(preview_pane),
            )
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
}
