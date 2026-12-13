use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, format_bytes};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, VirtualListScrollHandle, WindowExt as _, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Task, Window, div,
    img, prelude::FluentBuilder as _, px, size,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use storage::clipboard::store::{self, ClipboardItem};

pub const CLIPBOARD_PAGE_LIMIT: usize = 300;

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

fn kind_tag(kind: &str) -> Tag {
    match kind {
        "image" => Tag::info().small().child("图片"),
        "code" => Tag::primary().small().child("代码"),
        "ocr" => Tag::success().small().child("OCR"),
        _ => Tag::secondary().small().child("文本"),
    }
}

/// 剪贴板历史页面：分类筛选、防抖搜索、收藏、单击/回车复制、删除确认与清空未收藏，
/// 实时响应后台 `ClipboardCaptured` 事件刷新。
pub struct ClipboardPage {
    services: AppServices,
    items: Vec<ClipboardItem>,
    selected_id: Option<String>,
    load_error: Option<String>,
    image_paths: std::collections::HashMap<String, PathBuf>,
    search_task: Option<Task<()>>,
    filter: ClipboardFilter,
    search_input: Entity<InputState>,
    focus_handle: FocusHandle,
    scroll_handle: VirtualListScrollHandle,
    last_clipboard_rev: u64,
    _subs: Vec<Subscription>,
    _watch_task: Task<()>,
}

impl ClipboardPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("搜索剪贴板文本、代码或来源应用..."));
        let search_sub = cx.subscribe_in(&search_input, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.search_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    if let Err(err) = this.update(cx, |view, cx| view.reload(cx)) {
                        tracing::debug!("剪贴板搜索窗口已关闭：{err}");
                    }
                }));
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
            items: Vec::new(),
            selected_id: None,
            load_error: None,
            image_paths: Default::default(),
            search_task: None,
            filter: ClipboardFilter::All,
            search_input,
            focus_handle: cx.focus_handle(),
            scroll_handle: VirtualListScrollHandle::new(),
            last_clipboard_rev: init_rev,
            _subs: vec![search_sub],
            _watch_task: watch_task,
        };
        page.reload(cx);
        page
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().to_string();
        let query_opt = (!query.trim().is_empty()).then_some(query.as_str());
        // 文本分类包含 text 与 ocr，底层按 all 拉取再用统一筛选保持一致
        let store_filter = match self.filter {
            ClipboardFilter::Text => "all",
            other => other.as_store_filter(),
        };
        match store::list_items(
            &self.services.storage.database,
            store_filter,
            query_opt,
            CLIPBOARD_PAGE_LIMIT as u32,
        ) {
            Ok(mut rows) => {
                self.load_error = None;
                if self.filter == ClipboardFilter::Text {
                    rows.retain(|item| item.kind == "text" || item.kind == "ocr");
                }
                let media_dir = self.media_dir();
                self.image_paths = rows
                    .iter()
                    .filter(|row| row.has_image)
                    .filter_map(|row| {
                        store::image_file_path(
                            &self.services.storage.database,
                            &media_dir,
                            &row.id,
                            true,
                        )
                        .ok()
                        .map(|p| (row.id.clone(), p))
                    })
                    .collect();
                self.items = rows;
                if let Some(sel) = &self.selected_id {
                    if !self.items.iter().any(|it| &it.id == sel) {
                        self.selected_id = self.items.first().map(|it| it.id.clone());
                    }
                } else {
                    self.selected_id = self.items.first().map(|it| it.id.clone());
                }
            }
            Err(err) => {
                self.load_error = Some(format!("读取剪贴板历史失败：{err}；可点击刷新重试"));
            }
        }
        cx.notify();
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
        self.scroll_handle
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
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
        match ev.keystroke.key.as_str() {
            "up" => {
                cx.stop_propagation();
                self.step_selection(-1, cx);
            }
            "down" => {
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

    fn copy_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.settings.copy_clipboard_item(&id) {
            Ok(()) => window.push_notification(Notification::success("已写回系统剪贴板"), cx),
            Err(err) => {
                window.push_notification(Notification::error(format!("复制失败：{err}")), cx)
            }
        }
    }

    fn toggle_favorite(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match store::toggle_favorite(&self.services.storage.database, &id) {
            Ok(fav) => {
                self.reload(cx);
                window.push_notification(
                    Notification::info(if fav {
                        "已收藏条目"
                    } else {
                        "已取消收藏"
                    }),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("收藏操作失败：{err}")), cx)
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
                .title("删除剪贴板条目")
                .description("将永久删除此剪贴板记录及关联图片，无法恢复。确认继续吗？")
                .show_cancel(true)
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
                self.reload(cx);
                window.push_notification(Notification::info("已删除剪贴板条目"), cx);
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
                .title("清空未收藏剪贴板记录")
                .description(
                    "将清理所有未收藏的剪贴板文本与图片记录，收藏记录不受影响。确认继续吗？",
                )
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        let dir = this.media_dir();
                        match store::clear_unfavorited(&this.services.storage.database, &dir) {
                            Ok(removed) => {
                                this.reload(cx);
                                window.push_notification(
                                    Notification::success(format!("已清理 {removed} 条未收藏记录")),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let hit_limit = self.items.len() >= CLIPBOARD_PAGE_LIMIT;

        let badges = h_flex()
            .gap_1p5()
            .flex_wrap()
            .items_center()
            .child(Tag::secondary().small().child(format!("共 {} 条", self.items.len())))
            .when(hit_limit, |el| {
                el.child(Tag::warning().small().child("仅显示最近 300 条"))
            })
            .into_any_element();

        let header_actions = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(
                Button::new("clip-quick-paste")
                    .with_size(Size::Small)
                    .outline()
                    .icon(icon(ActionIcon::Clipboard))
                    .label("Quick Paste")
                    .tooltip("唤起快捷粘贴浮窗")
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
                    .tooltip("重新加载剪贴板历史")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload(cx);
                    })),
            )
            .child(
                Button::new("clip-clear")
                    .with_size(Size::Small)
                    .danger()
                    .icon(icon(ActionIcon::Clear))
                    .label("清空未收藏")
                    .tooltip("删除所有未收藏的剪贴板记录")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_unfavorited(window, cx);
                    })),
            )
            .into_any_element();

        let header = page_header(
            "剪贴板历史",
            Some("↑/↓ 选择 · Enter / Ctrl+C 复制 · Delete 删除 · Ctrl+F 搜索".into()),
            Some(badges),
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
                    .max_w(px(340.0))
                    .child(Input::new(&self.search_input).with_size(Size::Small)),
            )
            .child(
                TabBar::new("clip-cat-tabs")
                    .segmented()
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

        let body = if self.items.is_empty() {
            let empty = if self.has_active_filters(cx) {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("当前筛选无匹配记录"))
                            .description(
                                EmptyDescription::new()
                                    .child("尝试清空搜索关键词或切换到“全部”分类。"),
                            ),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("clip-empty-reset")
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
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("剪贴板历史为空"))
                        .description(
                            EmptyDescription::new().child("复制任意文本、代码或图片后将自动出现在此处。"),
                        ),
                )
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
            let item_sizes = Rc::new(vec![size(px(100.0), px(82.0)); self.items.len()]);
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .p_3()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "clipboard-vlist",
                        item_sizes,
                        |view, range, _window, cx| {
                            let border = cx.theme().border;
                            let muted = cx.theme().muted_foreground;
                            let card_bg = cx.theme().group_box;
                            let selected_bg = cx.theme().list_active;
                            let selected_border = cx.theme().list_active_border;

                            range
                                .map(|idx| {
                                    let item = &view.items[idx];
                                    let selected =
                                        view.selected_id.as_deref() == Some(item.id.as_str());
                                    let id_sel = item.id.clone();
                                    let id_copy = item.id.clone();
                                    let id_copy_btn = item.id.clone();
                                    let id_fav = item.id.clone();
                                    let id_del = item.id.clone();
                                    let thumb_path = view.image_paths.get(&item.id).cloned();
                                    let preview_line: String =
                                        item.preview.replace(['\r', '\n'], " ");

                                    h_flex()
                                        .id(("clip-row", idx))
                                        .h(px(74.0))
                                        .w_full()
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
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
                                            this.selected_id = Some(id_sel.clone());
                                            this.copy_item(id_copy.clone(), window, cx);
                                            cx.notify();
                                        }))
                                        .when_some(thumb_path, |el, p| {
                                            el.child(
                                                div()
                                                    .w(px(76.0))
                                                    .h(px(54.0))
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
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .min_w_0()
                                                        .gap_1p5()
                                                        .items_center()
                                                        .child(kind_tag(&item.kind))
                                                        .when_some(
                                                            item.language.clone(),
                                                            |el, lang| {
                                                                el.child(
                                                                    Tag::secondary()
                                                                        .small()
                                                                        .child(lang),
                                                                )
                                                            },
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .flex_shrink_0()
                                                                .text_color(muted)
                                                                .child(format_bytes(
                                                                    item.byte_size,
                                                                )),
                                                        )
                                                        .when_some(
                                                            item.source_app.clone(),
                                                            |el, app| {
                                                                el.child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(muted)
                                                                        .truncate()
                                                                        .child(app),
                                                                )
                                                            },
                                                        )
                                                        .when(item.favorite, |el| {
                                                            el.child(
                                                                Tag::warning()
                                                                    .small()
                                                                    .child("收藏"),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(preview_line),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .flex_shrink_0()
                                                .child(
                                                    Button::new(("clip-copy-btn", idx))
                                                        .with_size(Size::XSmall)
                                                        .ghost()
                                                        .icon(icon(ActionIcon::Copy))
                                                        .tooltip("复制到系统剪贴板")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.copy_item(
                                                                    id_copy_btn.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(("clip-fav-btn", idx))
                                                        .with_size(Size::XSmall)
                                                        .ghost()
                                                        .icon(icon(if item.favorite {
                                                            ActionIcon::StarFill
                                                        } else {
                                                            ActionIcon::Star
                                                        }))
                                                        .tooltip(if item.favorite {
                                                            "取消收藏"
                                                        } else {
                                                            "加入收藏"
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
                                                )
                                                .child(
                                                    Button::new(("clip-del-btn", idx))
                                                        .with_size(Size::XSmall)
                                                        .ghost()
                                                        .danger()
                                                        .icon(icon(ActionIcon::Clear))
                                                        .tooltip("删除条目 (Delete)")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.confirm_delete_item(
                                                                    id_del.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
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
                        Button::new("clip-err-retry")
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
}
