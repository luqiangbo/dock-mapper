use crate::services::{AppServices, format_bytes};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, VirtualListScrollHandle, WindowExt as _, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement, Render, StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription,
    Task, Window, div, img, prelude::FluentBuilder as _, px, size,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use storage::clipboard::store::{self, ClipboardItem};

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

fn kind_badge(kind: &str) -> &'static str {
    match kind {
        "image" => "图片",
        "code" => "代码",
        "ocr" => "OCR",
        _ => "文本",
    }
}

/// 剪贴板历史页面：分类筛选、搜索、收藏、单击复制、删除与清空未收藏，
/// 实时响应后台 `ClipboardCaptured` 事件刷新。
pub struct ClipboardPage {
    services: AppServices,
    items: Vec<ClipboardItem>,
    load_error: Option<String>,
    image_paths: std::collections::HashMap<String, PathBuf>,
    search_task: Option<Task<()>>,
    filter: ClipboardFilter,
    search_input: Entity<InputState>,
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
            load_error: None,
            image_paths: Default::default(),
            search_task: None,
            filter: ClipboardFilter::All,
            search_input,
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
            300,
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
            }
            Err(err) => {
                self.load_error = Some(format!("读取剪贴板历史失败：{err}；可点击刷新重试"));
            }
        }
        cx.notify();
    }

    fn media_dir(&self) -> PathBuf {
        self.services.storage.root.join("clipboard")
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

    fn delete_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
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
        let muted = cx.theme().muted_foreground;

        let toolbar = h_flex()
            .p_3()
            .gap_2()
            .items_center()
            .flex_wrap()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .w(px(280.0))
                    .child(Input::new(&self.search_input).with_size(Size::Small)),
            )
            .children(
                ClipboardFilter::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, &(f, label))| {
                        Button::new(("clip-cat", i))
                            .with_size(Size::XSmall)
                            .ghost()
                            .toggled(self.filter == f)
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter = f;
                                this.reload(cx);
                            }))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("共 {} 条", self.items.len())),
            )
            .child(
                Button::new("clip-quick-paste")
                    .with_size(Size::Small)
                    .outline()
                    .label("唤起 Quick Paste")
                    .on_click(cx.listener(|this, _, _, _| {
                        this.services.router.trigger_quick_paste();
                    })),
            )
            .child(
                Button::new("clip-refresh")
                    .with_size(Size::Small)
                    .secondary()
                    .label("刷新")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload(cx);
                    })),
            )
            .child(
                Button::new("clip-clear")
                    .with_size(Size::Small)
                    .danger()
                    .label("清空未收藏")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_clear_unfavorited(window, cx);
                    })),
            );

        let body = if self.items.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_1()
                .child(div().text_sm().text_color(muted).child("剪贴板历史为空"))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("复制任意文本或图片后将自动出现在此处"),
                )
                .into_any_element()
        } else {
            let item_sizes = Rc::new(vec![size(px(100.0), px(82.0)); self.items.len()]);
            div()
                .flex_1()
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
                            let card_bg = cx.theme().secondary;
                            let accent = cx.theme().primary;

                            range
                                .map(|idx| {
                                    let item = &view.items[idx];
                                    let id_copy = item.id.clone();
                                    let id_fav = item.id.clone();
                                    let id_del = item.id.clone();
                                    let thumb_path = view.image_paths.get(&item.id).cloned();
                                    let preview_line: String =
                                        item.preview.replace(['\r', '\n'], " ");

                                    h_flex()
                                        .id(("clip-row", idx))
                                        .h(px(74.0))
                                        .w_full()
                                        .px_3()
                                        .py_2()
                                        .gap_3()
                                        .items_center()
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(border)
                                        .bg(card_bg)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.copy_item(id_copy.clone(), window, cx);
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
                                                        .gap_2()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(4.0))
                                                                .bg(accent.opacity(0.15))
                                                                .text_xs()
                                                                .text_color(accent)
                                                                .child(kind_badge(&item.kind)),
                                                        )
                                                        .when_some(
                                                            item.language.clone(),
                                                            |el, lang| {
                                                                el.child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(muted)
                                                                        .child(lang),
                                                                )
                                                            },
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted)
                                                                .child(format_bytes(
                                                                    item.byte_size,
                                                                )),
                                                        )
                                                        .when(item.favorite, |el| {
                                                            el.child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(accent)
                                                                    .child("★ 收藏"),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div().text_sm().truncate().child(preview_line),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .flex_shrink_0()
                                                .child(
                                                    Button::new(("clip-fav-btn", idx))
                                                        .with_size(Size::XSmall)
                                                        .ghost()
                                                        .label(if item.favorite {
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
                                                )
                                                .child(
                                                    Button::new(("clip-del-btn", idx))
                                                        .with_size(Size::XSmall)
                                                        .ghost()
                                                        .danger()
                                                        .label("删除")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.delete_item(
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
            .overflow_hidden()
            .children(
                self.load_error
                    .clone()
                    .map(|err| div().p_2().text_color(cx.theme().danger).child(err)),
            )
            .child(toolbar)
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
