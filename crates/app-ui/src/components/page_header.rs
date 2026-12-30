//! Stateless header slots shared by regular business pages.
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::component::{
    Sizable as _, Size,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::gpui::{AnyElement, App, Div, ParentElement, SharedString, Styled, div};
use gpui_kit::gpui::{ClickEvent, IntoElement, Window};

/// Keep infrequent commands reachable by keyboard without crowding the page header.
pub fn more_action(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let action = std::rc::Rc::new(action);
    Button::new(id)
        .with_size(Size::Small)
        .ghost()
        .icon(crate::icons::icon(crate::icons::ActionIcon::More))
        .accessibility_label("更多操作")
        .tooltip("更多操作")
        .dropdown_menu(move |menu, _, _| {
            let action = action.clone();
            menu.item(
                PopupMenuItem::new(label)
                    .disabled(disabled)
                    .on_click(move |e, window, cx| action(e, window, cx)),
            )
        })
}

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
        .px_5()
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
                                .child(div().text_xl().font_semibold().child(title.into()))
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
