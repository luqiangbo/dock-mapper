//! Stateless header slots shared by regular business pages.
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{AnyElement, App, Div, ParentElement, SharedString, Styled, div};

pub fn page_header(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    badge: Option<AnyElement>,
    tabs: Option<AnyElement>,
    actions: Option<AnyElement>,
    cx: &App,
) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_4()
        .py_3()
        .gap_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .items_center()
                .justify_between()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .items_center()
                                .child(div().text_lg().font_semibold().child(title.into()))
                                .children(badge),
                        )
                        .children(subtitle.map(|s| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(s)
                        })),
                )
                .children(actions),
        )
        .children(tabs)
}
