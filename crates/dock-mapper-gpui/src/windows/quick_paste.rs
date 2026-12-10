//! Frameless always-on-top GPUI Quick Paste popup (replaces `quick-paste.html` WebView2).
//!
//! Opens centered with auto-focused FTS5 search input, supports Up/Down/Enter/Esc with
//! automatic scroll-to-selected-item visibility (all 30 queried items reachable), and
//! two-step paste commit (copy verification -> foreground restore & Ctrl+V injection,
//! showing manual Ctrl+V guidance on focus/UIPI failure instead of silently closing).

use crate::state::DockMapperGlobal;
use dock_mapper_core::{
    modules::clipboard::store::ClipboardItem, AppContext as CoreContext,
};
use dock_mapper_native_win::shell;
use gpui_kit::component::{
    button::Button,
    input::{Input, InputEvent, InputState},
    theme::ActiveTheme,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

const QUICK_PASTE_LIMIT: u32 = 30;

pub struct QuickPasteView {
    ctx: Arc<CoreContext>,
    target_hwnd: isize,
    search: Entity<InputState>,
    scroll_handle: ScrollHandle,
    /// V2-05: Shared query snapshot between render and PressEnter so insertion never pastes the wrong item
    cached_items: Vec<ClipboardItem>,
    list_error: Option<String>,
    selected_id: Option<String>,
    selected_idx: usize,
    submitting: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl QuickPasteView {
    pub fn new(
        ctx: Arc<CoreContext>,
        target_hwnd: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            let s = InputState::new(window, cx)
                .placeholder("搜索剪贴板历史…（↑/↓ 选择，Enter 粘贴，Esc 关闭）");
            s.focus(window, cx);
            s
        });
        let mut subs = Vec::new();
        // B03 + V2-05: Handle PressEnter from InputState (IME safe) against the exact cached snapshot
        subs.push(cx.subscribe_in(&search, window, |this, _, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.refresh_items(false, cx);
                    this.selected_idx = 0;
                    this.selected_id = this.cached_items.first().map(|i| i.id.clone());
                    this.scroll_handle.scroll_to_item(0);
                    this.error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if !this.submitting {
                        let target_id = this
                            .selected_id
                            .clone()
                            .or_else(|| this.cached_items.get(this.selected_idx).map(|i| i.id.clone()));
                        if let Some(id) = target_id {
                            this.paste_item(id, window, cx);
                        }
                    }
                }
                _ => {}
            }
        }));
        // B03: Close popup automatically when focus leaves the Quick Paste window
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && !this.submitting {
                this.close_popup(window, cx);
            }
        }));
        // B03 + V2-05: Live refresh when new clipboard items arrive while preserving selected_id
        let mut rx = ctx.events.subscribe();
        cx.spawn(async move |weak: WeakEntity<QuickPasteView>, cx: &mut AsyncApp| {
            loop {
                match rx.recv().await {
                    Ok(dock_mapper_core::events::DomainEvent::ClipboardUpdated) => {
                        let ok = weak
                            .update(cx, |this, cx| {
                                this.refresh_items(true, cx);
                                cx.notify();
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
        })
        .detach();
        let mut view = Self {
            ctx,
            target_hwnd,
            search,
            scroll_handle: ScrollHandle::new(),
            cached_items: Vec::new(),
            list_error: None,
            selected_id: None,
            selected_idx: 0,
            submitting: false,
            error: None,
            _subs: subs,
        };
        view.refresh_items(false, cx);
        view
    }

    /// V2-05: Refresh cached items from SQLite. When `preserve_selection` is true, keep the
    /// previously highlighted item selected by stable ID even if new entries were inserted above it.
    fn refresh_items(&mut self, preserve_selection: bool, cx: &App) {
        let query = self.search.read(cx).value().to_string();
        let q = (!query.trim().is_empty()).then_some(query.trim());
        match self
            .ctx
            .clipboard
            .list_items(&self.ctx.db, "all", q, QUICK_PASTE_LIMIT)
        {
            Ok(items) => {
                self.list_error = None;
                self.cached_items = items;
                if self.cached_items.is_empty() {
                    self.selected_idx = 0;
                    self.selected_id = None;
                } else if preserve_selection {
                    if let Some(ref cur_id) = self.selected_id {
                        if let Some(pos) = self.cached_items.iter().position(|i| &i.id == cur_id) {
                            self.selected_idx = pos;
                        } else {
                            self.selected_idx = self.selected_idx.min(self.cached_items.len() - 1);
                            self.selected_id = Some(self.cached_items[self.selected_idx].id.clone());
                        }
                    } else {
                        self.selected_idx = 0;
                        self.selected_id = Some(self.cached_items[0].id.clone());
                    }
                } else {
                    self.selected_idx = self.selected_idx.min(self.cached_items.len() - 1);
                    self.selected_id = Some(self.cached_items[self.selected_idx].id.clone());
                }
            }
            Err(err) => {
                self.list_error = Some(err);
            }
        }
    }

    fn select_index(&mut self, idx: usize) {
        if let Some(item) = self.cached_items.get(idx) {
            self.selected_idx = idx;
            self.selected_id = Some(item.id.clone());
            self.scroll_handle.scroll_to_item(idx);
        }
    }

    fn close_popup(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut g) = global.quick_paste_window.lock() {
                *g = None;
            }
        }
        window.remove_window();
    }

    fn paste_item(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        self.submitting = true;
        self.error = None;
        cx.notify();

        // Step 1: Copy item to system clipboard; on failure keep popup open and allow retry
        match self.ctx.clipboard.copy_item_blocking(&self.ctx.db, &id) {
            Ok(true) => {}
            Ok(false) => {
                self.submitting = false;
                self.error = Some("剪贴板条目不存在或未能写入系统剪贴板，请重试".to_string());
                cx.notify();
                return;
            }
            Err(error) => {
                self.submitting = false;
                self.error = Some(format!("写入剪贴板失败：{error}"));
                cx.notify();
                return;
            }
        }

        // Step 2: Restore target window focus and inject Ctrl+V off-thread;
        // close on success, or keep popup open with manual Ctrl+V guidance on failure.
        let hwnd = self.target_hwnd;
        let win_handle = window.window_handle();
        let rt = self.ctx.tokio_rt.clone();
        cx.spawn(async move |this: WeakEntity<QuickPasteView>, cx: &mut AsyncApp| {
            let res = rt
                .spawn_blocking(move || shell::paste_into_window(hwnd))
                .await;
            let paste_res = match res {
                Ok(r) => r,
                Err(e) => Err(format!("自动粘贴任务异常：{e}，内容已复制到剪贴板，请手动按 Ctrl+V")),
            };
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.submitting = false;
                    match paste_res {
                        Ok(()) => this.close_popup(window, cx),
                        Err(msg) => {
                            this.error = Some(msg);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }
}

impl Render for QuickPasteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let list_error = self.list_error.clone();
        let items = self.cached_items.clone();
        let count = items.len();
        if self.selected_idx >= count && count > 0 {
            self.selected_idx = count - 1;
        }

        let mut list = div()
            .id("qp-scroll-list")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle);
        if let Some(error) = list_error {
            list = list.child(
                div()
                    .p_4()
                    .rounded_md()
                    .bg(theme.secondary)
                    .text_sm()
                    .text_color(theme.danger)
                    .child(format!("读取剪贴板历史失败：{error}")),
            );
        } else if items.is_empty() {
            list = list.child(
                div()
                    .p_6()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("暂无匹配的剪贴板条目"),
            );
        } else {
            for (idx, item) in items.into_iter().enumerate() {
                let is_sel = idx == self.selected_idx;
                let id = item.id.clone();
                let preview: String = if item.kind == "image" {
                    format!(
                        "[图片] {}×{}",
                        item.width.unwrap_or(0),
                        item.height.unwrap_or(0)
                    )
                } else {
                    item.preview.replace('\n', " ").chars().take(64).collect()
                };
                list = list.child(
                    div()
                        .id(("qp-row", idx))
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_sel { theme.accent } else { theme.secondary })
                        .text_sm()
                        .text_color(theme.foreground)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_index(idx);
                            this.paste_item(id.clone(), window, cx);
                        }))
                        .child(preview)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(item.kind),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .p_4()
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if this.submitting {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "escape" => this.close_popup(window, cx),
                    "down" if count > 0 => {
                        let next = (this.selected_idx + 1) % count;
                        this.select_index(next);
                        cx.notify();
                    }
                    "up" if count > 0 => {
                        let prev = if this.selected_idx == 0 {
                            count - 1
                        } else {
                            this.selected_idx - 1
                        };
                        this.select_index(prev);
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(if count > 0 {
                                format!("快速粘贴（{}/{}）", self.selected_idx + 1, count)
                            } else {
                                "快速粘贴".to_string()
                            }),
                    )
                    .child(
                        Button::new("qp-close")
                            .label("关闭")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_popup(window, cx);
                            })),
                    ),
            )
            .child(Input::new(&self.search))
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.danger)
                        .text_xs()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(list)
            .child(
                // V2-05: Compact bottom keycap hint bar
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("↑ / ↓ 选择条目 · 点击或 Enter 粘贴")
                    .child("Esc 关闭"),
            )
    }
}
