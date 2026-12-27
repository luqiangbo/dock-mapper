//! Ant Design `Card` 统一卡片组件。
//!
//! 统一封装标题栏（左侧标题 + 右侧 `.extra(...)` 操作/标签）、`small` 紧凑模式、
//! `filled` / `bordered` 样式变体与 `hoverable` 悬停高亮，避免各页面混用 `GroupBox` 与手写边框。

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _,
};

#[derive(IntoElement)]
pub struct Card {
    id: Option<ElementId>,
    title: Option<SharedString>,
    extra: Option<AnyElement>,
    small: bool,
    filled: bool,
    hoverable: bool,
    children: Vec<AnyElement>,
}

impl Card {
    pub fn new() -> Self {
        Self {
            id: None,
            title: None,
            extra: None,
            small: false,
            filled: true,
            hoverable: false,
            children: Vec::new(),
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn extra(mut self, extra: impl IntoElement) -> Self {
        self.extra = Some(extra.into_any_element());
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn filled(mut self) -> Self {
        self.filled = true;
        self
    }

    pub fn bordered(mut self) -> Self {
        self.filled = false;
        self
    }

    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.children
            .extend(children.into_iter().map(IntoElement::into_any_element));
        self
    }
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.75);
        let hover_border = cx.theme().primary.opacity(0.55);
        let bg = if self.filled {
            cx.theme().secondary.opacity(0.45)
        } else {
            cx.theme().background
        };
        let fg = cx.theme().foreground;
        let radius = cx.theme().radius_lg;
        let has_header = self.title.is_some() || self.extra.is_some();

        let body = v_flex()
            .w_full()
            .min_w_0()
            .when(self.small, |e| e.p_3().gap_2())
            .when(!self.small, |e| e.p_4().gap_3())
            .children(self.children);

        let container = v_flex()
            .w_full()
            .min_w_0()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .when(self.hoverable, |e| {
                e.hover(move |s| s.border_color(hover_border))
            })
            .when(has_header, |e| {
                e.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(self.small, |h| h.px_3().py_2())
                        .when(!self.small, |h| h.px_4().py_2p5())
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .text_color(fg)
                                .when_some(self.title, |t, title| t.child(title)),
                        )
                        .when_some(self.extra, |h, extra| h.child(extra)),
                )
            })
            .child(body);

        if let Some(id) = self.id {
            div().id(id).w_full().min_w_0().child(container).into_any_element()
        } else {
            container.into_any_element()
        }
    }
}
