//! Ant Design `Empty` 风格轻量空状态组件。
//!
//! 统一「柔和圆底图标 + 标题 + 弱化描述 + 可选引导按钮」，替代冗长的多层 `EmptyHeader/EmptyTitle` 嵌套。

use crate::icons::{ActionIcon, icon};
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

#[derive(IntoElement)]
pub struct EmptyState {
    icon_kind: ActionIcon,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(icon_kind: ActionIcon, title: impl Into<SharedString>) -> Self {
        Self {
            icon_kind,
            title: title.into(),
            description: None,
            action: None,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let secondary = cx.theme().secondary;
        let border = cx.theme().border;

        v_flex()
            .w_full()
            .py_10()
            .px_6()
            .gap_2p5()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(48.0))
                    .h(px(48.0))
                    .rounded_full()
                    .bg(secondary)
                    .border_1()
                    .border_color(border.opacity(0.6))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(muted)
                    .child(Icon::new(icon(self.icon_kind)).size(px(22.0))),
            )
            .child(div().text_sm().font_medium().text_color(fg).child(self.title))
            .when_some(self.description, |el, desc| {
                el.child(
                    div()
                        .max_w(px(360.0))
                        .text_center()
                        .text_xs()
                        .text_color(muted)
                        .child(desc),
                )
            })
            .when_some(self.action, |el, act| el.child(div().pt_1().child(act)))
    }
}
