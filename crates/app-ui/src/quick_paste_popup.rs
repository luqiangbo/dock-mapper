use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, UserNoticeLevel};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _, VirtualListScrollHandle, h_flex,
    v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Task, Window,
    WindowControlArea, div, img, prelude::FluentBuilder as _, px, size,
};
use platform_win32::clipboard::quick_paste::QuickPaste;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use storage::clipboard::store::{self, ClipboardItem};

pub const QUICK_PASTE_LIMIT: usize = 80;
const QUICK_PASTE_DEBOUNCE_MS: u64 = 120;

/// 纯函数判断 Quick Paste 是否应拦截导航/提交按键：
/// 当中文输入法（IME）处于拼写/选词组合态时，严禁拦截 `↑`/`↓`/`Enter`/`Esc`。
pub fn should_intercept_quick_paste_key(key: &str, ime_composing: bool) -> bool {
    if ime_composing {
        return false;
    }
    matches!(key, "escape" | "down" | "up" | "enter")
}

/// 纯函数判断后台查询结果是否仍属于最新一代请求。
pub fn is_latest_query_gen(request_gen: u64, current_gen: u64) -> bool {
    request_gen == current_gen
}

/// 纯函数/状态机式的 Quick Paste 列表键盘导航控制器（便于单测覆盖）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickPasteNav {
    selected: usize,
}

impl QuickPasteNav {
    pub fn new() -> Self {
        Self { selected: 0 }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn reset(&mut self) {
        self.selected = 0;
    }

    pub fn clamp_to(&mut self, len: usize) {
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn move_down(&mut self, len: usize) -> usize {
        if len == 0 {
            self.selected = 0;
        } else {
            self.selected = (self.selected + 1) % len;
        }
        self.selected
    }

    pub fn move_up(&mut self, len: usize) -> usize {
        if len == 0 {
            self.selected = 0;
        } else if self.selected == 0 {
            self.selected = len - 1;
        } else {
            self.selected -= 1;
        }
        self.selected
    }
}

fn kind_tag(kind: &str) -> Tag {
    match kind {
        "image" => Tag::info().small().child("图片"),
        "code" => Tag::primary().small().child("代码"),
        "ocr" => Tag::success().small().child("OCR"),
        _ => Tag::secondary().small().child("文本"),
    }
}

/// Quick Paste 快捷粘贴轻量工具浮窗：
/// - 响应 `AppEvent::HotkeyQuickPaste` 或托盘菜单唤起，记录唤起前业务前台窗口句柄；
/// - 防抖后台查询 + 请求代际防覆写 + 预解析图片路径；
/// - IME 组合态安全放行，不误触粘贴或关闭；
/// - 回贴失败或目标句柄失效时经可见反馈通道通知用户。
pub struct QuickPastePopup {
    services: AppServices,
    target: Arc<QuickPaste>,
    items: Vec<ClipboardItem>,
    image_paths: HashMap<String, PathBuf>,
    load_error: Option<String>,
    query_gen: u64,
    search_task: Option<Task<()>>,
    nav: QuickPasteNav,
    search_input: Entity<InputState>,
    scroll_handle: VirtualListScrollHandle,
    scroll_target: Option<f32>,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    _subs: Vec<Subscription>,
}

impl QuickPastePopup {
    pub fn new(
        services: AppServices,
        target: Arc<QuickPaste>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索剪贴板记录…"));
        let focus_handle = cx.focus_handle();

        // 打开时自动聚焦搜索框，方便即打即搜
        search_input.focus_handle(cx).focus(window, cx);

        let search_sub =
            cx.subscribe_in(&search_input, window, |this, _, ev, window, cx| match ev {
                InputEvent::Change => {
                    this.schedule_reload(QUICK_PASTE_DEBOUNCE_MS, cx);
                }
                InputEvent::PressEnter { .. } => {
                    if !this.search_input.read(cx).is_composing() {
                        this.paste_selected(window, cx);
                    }
                }
                _ => {}
            });

        let activation_sub = cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active || this.opened_at.elapsed().as_millis() > 220 {
                window.remove_window();
            }
        });

        let mut popup = Self {
            services,
            target,
            items: Vec::new(),
            image_paths: HashMap::new(),
            load_error: None,
            query_gen: 0,
            search_task: None,
            nav: QuickPasteNav::new(),
            search_input,
            scroll_handle: VirtualListScrollHandle::new(),
            scroll_target: None,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            _subs: vec![search_sub, activation_sub],
        };
        popup.schedule_reload(0, cx);
        popup
    }

    fn schedule_reload(&mut self, debounce_ms: u64, cx: &mut Context<Self>) {
        self.query_gen = self.query_gen.wrapping_add(1);
        let req_gen = self.query_gen;
        let query = self.search_input.read(cx).value().to_string();
        let db = self.services.storage.database.clone();
        let media_dir = self.media_dir();

        self.search_task = Some(cx.spawn(async move |this, cx| {
            if debounce_ms > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(debounce_ms))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    let q = (!query.trim().is_empty()).then_some(query.as_str());
                    let rows = store::list_items(&db, "all", q, QUICK_PASTE_LIMIT as u32)?;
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
                if !is_latest_query_gen(req_gen, view.query_gen) {
                    return;
                }
                match result {
                    Ok((rows, paths)) => {
                        view.load_error = None;
                        view.items = rows;
                        view.image_paths = paths;
                        view.scroll_target = None;
                        view.nav.reset();
                        view.nav.clamp_to(view.items.len());
                    }
                    Err(err) => {
                        tracing::warn!("Quick Paste 读取剪贴板失败：{err}");
                        view.load_error = Some(format!("读取剪贴板失败：{err}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("Quick Paste 查询返回时窗口已关闭：{err}");
            }
        }));
    }

    fn media_dir(&self) -> PathBuf {
        self.services.storage.root.join("clipboard")
    }

    fn paste_index(&mut self, idx: usize, window: &mut Window, _cx: &mut Context<Self>) {
        let Some(item) = self.items.get(idx) else {
            window.remove_window();
            return;
        };
        let item_id = item.id.clone();
        let settings = self.services.settings.clone();
        let router = self.services.router.clone();
        let target = self.target.clone();
        // 先关闭浮窗交还前台，再在后台线程写回剪贴板并发送 Ctrl+V。
        window.remove_window();
        std::thread::spawn(move || {
            match settings.paste_clipboard_item_to_target(&item_id, &target) {
                Ok(true) => tracing::debug!(item_id, "Quick Paste 自动粘贴完成"),
                Ok(false) => {
                    tracing::info!(item_id, "Quick Paste 已复制到剪贴板，等待手动粘贴");
                    router.notify_user(
                        UserNoticeLevel::Warning,
                        "内容已复制到剪贴板，但无法自动回贴到目标窗口，请手动按 Ctrl+V".into(),
                    );
                }
                Err(err) => {
                    tracing::warn!(item_id, "Quick Paste 失败：{err}");
                    router.notify_user(UserNoticeLevel::Error, format!("快捷粘贴失败：{err}"));
                }
            }
        });
    }

    fn paste_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.nav.selected();
        self.paste_index(idx, window, cx);
    }

    fn animate_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.scroll_target else {
            return;
        };
        let mut offset = self.scroll_handle.offset();
        let current = f32::from(offset.y);
        if (target - current).abs() < 0.5 {
            offset.y = px(target);
            self.scroll_target = None;
        } else {
            offset.y = px(current + (target - current) * 0.38);
            cx.on_next_frame(window, Self::animate_scroll);
        }
        self.scroll_handle.set_offset(offset);
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_target = None;
        let ime_composing = self.search_input.read(cx).is_composing();
        if !should_intercept_quick_paste_key(ev.keystroke.key.as_str(), ime_composing) {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                window.remove_window();
            }
            "down" => {
                cx.stop_propagation();
                let next = self.nav.move_down(self.items.len());
                self.scroll_handle
                    .scroll_to_item(next, ScrollStrategy::Center);
                cx.notify();
            }
            "up" => {
                cx.stop_propagation();
                let next = self.nav.move_up(self.items.len());
                self.scroll_handle
                    .scroll_to_item(next, ScrollStrategy::Center);
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                self.paste_selected(window, cx);
            }
            _ => {}
        }
    }
}

impl Render for QuickPastePopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let hit_limit = self.items.len() >= QUICK_PASTE_LIMIT;
        let has_query = !self.search_input.read(cx).value().trim().is_empty();

        let drag_header = h_flex()
            .w_full()
            .min_w_0()
            .px_2p5()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .justify_between()
            .window_control_area(WindowControlArea::Drag)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(icon(ActionIcon::DragHandle)).xsmall())
                    .child(div().font_semibold().text_color(fg).child("快捷粘贴")),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .when(hit_limit, |el| {
                        el.child(Tag::warning().small().child("最近 80 条"))
                    })
                    .child(
                        Tag::secondary()
                            .small()
                            .child(format!("{} 条", self.items.len())),
                    ),
            );

        let list = if self.items.is_empty() {
            let empty = Empty::new().header(
                EmptyHeader::new()
                    .title(EmptyTitle::new().child(if has_query {
                        "无匹配的剪贴板记录"
                    } else {
                        "剪贴板历史为空"
                    }))
                    .description(EmptyDescription::new().child(if has_query {
                        "尝试修改关键词或清空搜索框"
                    } else {
                        "复制文本或图片后即可通过快捷粘贴快速回贴"
                    })),
            );
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .child(empty)
                .into_any_element()
        } else {
            let sizes = Rc::new(vec![size(px(100.0), px(56.0)); self.items.len()]);
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .px_2()
                .py_1p5()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "quick-paste-vlist",
                        sizes,
                        |view, range, _window, cx| {
                            let border = cx.theme().border;
                            let card_bg = cx.theme().group_box;
                            let selected_bg = cx.theme().list_active;
                            let selected_border = cx.theme().list_active_border;
                            let selected_ix = view.nav.selected();

                            range
                                .map(|idx| {
                                    let item = &view.items[idx];
                                    let is_selected = idx == selected_ix;
                                    let thumb = view.image_paths.get(&item.id).cloned();
                                    let one_line = item.preview.replace(['\r', '\n'], " ");

                                    h_flex()
                                        .id(("qp-row", idx))
                                        .on_scroll(cx.listener(
                                            |this, ev: &gpui_kit::gpui::ScrollEvent, window, cx| {
                                                let gpui_kit::gpui::ScrollDelta::Lines(lines) =
                                                    ev.delta
                                                else {
                                                    this.scroll_target = None;
                                                    return;
                                                };
                                                let base =
                                                    this.scroll_target.unwrap_or_else(|| {
                                                        f32::from(this.scroll_handle.offset().y)
                                                    });
                                                let limit =
                                                    f32::from(this.scroll_handle.max_offset().y)
                                                        .max(0.0);
                                                let target =
                                                    (base + lines.y * 24.0).clamp(-limit, 0.0);
                                                if this.scroll_target.replace(target).is_none() {
                                                    this.animate_scroll(window, cx);
                                                }
                                                cx.stop_propagation();
                                            },
                                        ))
                                        .h(px(50.0))
                                        .w_full()
                                        .min_w_0()
                                        .px_2p5()
                                        .gap_2()
                                        .items_center()
                                        .rounded(cx.theme().radius)
                                        .border_1()
                                        .border_color(if is_selected {
                                            selected_border
                                        } else {
                                            border
                                        })
                                        .bg(if is_selected { selected_bg } else { card_bg })
                                        .hover(|e| e.bg(cx.theme().list_hover))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.paste_index(idx, window, cx);
                                        }))
                                        .when_some(thumb, |el, p| {
                                            el.child(
                                                div()
                                                    .w(px(44.0))
                                                    .h(px(34.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(4.0))
                                                    .overflow_hidden()
                                                    .bg(cx.theme().background)
                                                    .child(
                                                        img(p)
                                                            .size_full()
                                                            .object_fit(ObjectFit::Cover),
                                                    ),
                                            )
                                        })
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(one_line),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(kind_tag(&item.kind))
                                                        .when(item.favorite, |el| {
                                                            el.child(
                                                                Tag::warning()
                                                                    .small()
                                                                    .child("收藏"),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                })
                                .collect()
                        },
                    )
                    .track_scroll(&self.scroll_handle),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .min_w_0()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(drag_header)
            .child(
                div().px_2().pb_2().child(
                    Input::new(&self.search_input)
                        .with_size(Size::Small)
                        .prefix(
                            Icon::new(icon(ActionIcon::Search))
                                .small()
                                .text_color(muted),
                        )
                        .cleanable(true),
                ),
            )
            .child(Separator::horizontal())
            .children(self.load_error.clone().map(|err| {
                h_flex()
                    .px_2p5()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Alert::error("qp-load-err", err).with_size(Size::Small)),
                    )
                    .child(
                        Button::new("qp-err-retry")
                            .with_size(Size::XSmall)
                            .secondary()
                            .icon(icon(ActionIcon::Refresh))
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.schedule_reload(0, cx);
                            })),
                    )
            }))
            .child(list)
            .child(Separator::horizontal())
            .child(
                h_flex()
                    .px_2p5()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(Kbd::label("↑↓"))
                            .child("选择")
                            .child(Kbd::label("Enter"))
                            .child("粘贴")
                            .child(Kbd::label("Esc"))
                            .child("关闭"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_paste_nav_wraps_and_clamps_cleanly() {
        let mut nav = QuickPasteNav::new();
        assert_eq!(nav.selected(), 0);
        assert_eq!(nav.move_down(0), 0);
        assert_eq!(nav.move_up(0), 0);

        assert_eq!(nav.move_down(3), 1);
        assert_eq!(nav.move_down(3), 2);
        assert_eq!(nav.move_down(3), 0); // wrap around

        assert_eq!(nav.move_up(3), 2); // reverse wrap
        assert_eq!(nav.move_up(3), 1);

        nav.clamp_to(1);
        assert_eq!(nav.selected(), 0);
    }

    #[test]
    fn ime_composing_allows_navigation_and_submit_keys_through() {
        for key in ["up", "down", "enter", "escape"] {
            assert!(
                !should_intercept_quick_paste_key(key, true),
                "IME composing must not intercept {key}"
            );
            assert!(
                should_intercept_quick_paste_key(key, false),
                "non-composing should intercept {key}"
            );
        }
        assert!(!should_intercept_quick_paste_key("a", false));
        assert!(!should_intercept_quick_paste_key("backspace", false));
    }

    #[test]
    fn query_generation_rejects_stale_results() {
        assert!(is_latest_query_gen(5, 5));
        assert!(!is_latest_query_gen(4, 5));
        assert!(!is_latest_query_gen(0, 1));
    }
}
