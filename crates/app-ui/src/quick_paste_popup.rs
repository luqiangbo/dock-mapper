use crate::services::AppServices;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px, size,
};
use platform_win32::clipboard::quick_paste::QuickPaste;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use storage::clipboard::store::{self, ClipboardItem};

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

/// Quick Paste 快捷粘贴轻量工具浮窗：
/// - 响应 `AppEvent::HotkeyQuickPaste`，记录唤起前前台窗口句柄；
/// - 支持实时搜索、键盘 `Up`/`Down`/`Enter`/单击直接回写剪贴板并粘贴回原前台窗口；
/// - `Esc` 或失焦自动隐藏关闭。
pub struct QuickPastePopup {
    services: AppServices,
    target: Arc<QuickPaste>,
    items: Vec<ClipboardItem>,
    nav: QuickPasteNav,
    search_input: Entity<InputState>,
    scroll_handle: VirtualListScrollHandle,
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
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索剪贴板（↑/↓ 选择 · Enter 粘贴 · Esc 关闭）"));
        let focus_handle = cx.focus_handle();

        // 打开时自动聚焦搜索框，方便即打即搜
        search_input.focus_handle(cx).focus(window, cx);

        let search_sub = cx.subscribe_in(&search_input, window, |this, _, ev, window, cx| match ev {
            InputEvent::Change => {
                this.reload(cx);
            }
            InputEvent::PressEnter { .. } => {
                this.paste_selected(window, cx);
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
            nav: QuickPasteNav::new(),
            search_input,
            scroll_handle: VirtualListScrollHandle::new(),
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            _subs: vec![search_sub, activation_sub],
        };
        popup.reload(cx);
        popup
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().to_string();
        let q = (!query.trim().is_empty()).then_some(query.as_str());
        match store::list_items(&self.services.storage.database, "all", q, 80) {
            Ok(rows) => {
                self.items = rows;
                self.nav.reset();
                self.nav.clamp_to(self.items.len());
            }
            Err(err) => {
                tracing::warn!("Quick Paste 读取剪贴板失败：{err}");
            }
        }
        cx.notify();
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
        let target = self.target.clone();
        // 先关闭浮窗交还前台，再在后台线程写回剪贴板并发送 Ctrl+V。
        window.remove_window();
        std::thread::spawn(move || {
            match settings.paste_clipboard_item_to_target(&item_id, &target) {
                Ok(true) => tracing::debug!(item_id, "Quick Paste 自动粘贴完成"),
                Ok(false) => tracing::info!(item_id, "Quick Paste 已复制到剪贴板，等待手动粘贴"),
                Err(err) => tracing::warn!(item_id, "Quick Paste 失败：{err}"),
            }
        });
    }

    fn paste_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.nav.selected();
        self.paste_index(idx, window, cx);
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                window.remove_window();
            }
            "down" => {
                cx.stop_propagation();
                let next = self.nav.move_down(self.items.len());
                self.scroll_handle.scroll_to_item(next, ScrollStrategy::Center);
                cx.notify();
            }
            "up" => {
                cx.stop_propagation();
                let next = self.nav.move_up(self.items.len());
                self.scroll_handle.scroll_to_item(next, ScrollStrategy::Center);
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

        let list = if self.items.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(div().text_xs().text_color(muted).child("无匹配的剪贴板记录"))
                .into_any_element()
        } else {
            let sizes = Rc::new(vec![size(px(100.0), px(54.0)); self.items.len()]);
            div()
                .flex_1()
                .overflow_hidden()
                .px_2()
                .pb_2()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "quick-paste-vlist",
                        sizes,
                        |view, range, _window, cx| {
                            let border = cx.theme().border;
                            let muted = cx.theme().muted_foreground;
                            let accent = cx.theme().primary;
                            let card_bg = cx.theme().secondary;
                            let selected_ix = view.nav.selected();
                            let media_dir = view.media_dir();

                            range
                                .map(|idx| {
                                    let item = &view.items[idx];
                                    let is_selected = idx == selected_ix;
                                    let thumb = if item.has_image {
                                        store::image_file_path(
                                            &view.services.storage.database,
                                            &media_dir,
                                            &item.id,
                                            true,
                                        )
                                        .ok()
                                    } else {
                                        None
                                    };
                                    let one_line = item.preview.replace(['\r', '\n'], " ");

                                    h_flex()
                                        .id(("qp-row", idx))
                                        .h(px(48.0))
                                        .w_full()
                                        .px_2p5()
                                        .gap_2()
                                        .items_center()
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(if is_selected { accent } else { border.opacity(0.4) })
                                        .bg(if is_selected {
                                            accent.opacity(0.14)
                                        } else {
                                            card_bg
                                        })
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
                                                    .child(img(p).size_full().object_fit(ObjectFit::Cover)),
                                            )
                                        })
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .child(div().text_xs().truncate().child(one_line))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .child(format!(
                                                            "{}{}",
                                                            match item.kind.as_str() {
                                                                "image" => "图片",
                                                                "code" => "代码",
                                                                "ocr" => "OCR",
                                                                _ => "文本",
                                                            },
                                                            if item.favorite { " · ★" } else { "" }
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
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(px(10.0))
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(border)
                    .child(Input::new(&self.search_input).with_size(Size::Small)),
            )
            .child(list)
            .child(
                h_flex()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(border)
                    .justify_between()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("共 {} 条", self.items.len()))
                    .child("↑↓ 选择 · Enter 粘贴 · Esc 隐藏"),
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
}
