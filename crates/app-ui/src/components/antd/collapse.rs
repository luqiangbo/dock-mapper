//! Ant Design `Collapse` 受控折叠面板组件。
//!
//! 用于收纳低频或进阶配置项，默认折叠保持页面清爽，点击标题栏即可展开/收起。

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    RenderOnce, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use std::rc::Rc;

type ToggleHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct CollapsePanel {
    id: ElementId,
    title: SharedString,
    expanded: bool,
    extra: Option<AnyElement>,
    on_toggle: Option<ToggleHandler>,
    children: Vec<AnyElement>,
}

impl CollapsePanel {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, expanded: bool) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            expanded,
            extra: None,
            on_toggle: None,
            children: Vec::new(),
        }
    }

    pub fn extra(mut self, extra: impl IntoElement) -> Self {
        self.extra = Some(extra.into_any_element());
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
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

impl RenderOnce for CollapsePanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.7);
        let header_bg = cx.theme().secondary.opacity(0.45);
        let body_bg = cx.theme().background.opacity(0.55);
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let radius = cx.theme().radius;
        let next_expanded = !self.expanded;
        let on_toggle = self.on_toggle;

        v_flex()
            .w_full()
            .min_w_0()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(
                h_flex()
                    .id(self.id)
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(header_bg)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        if let Some(cb) = &on_toggle {
                            cb(&next_expanded, window, cx);
                        }
                    })
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(if self.expanded { "▾" } else { "▸" }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child(self.title),
                            ),
                    )
                    .when_some(self.extra, |el, extra| el.child(extra)),
            )
            .when(self.expanded, |el| {
                el.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2p5()
                        .p_3()
                        .bg(body_bg)
                        .border_t_1()
                        .border_color(border)
                        .children(self.children),
                )
            })
    }
}
