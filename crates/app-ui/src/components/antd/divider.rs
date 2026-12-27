//! Ant Design `Divider` 分割线组件（支持无文字纯横线与左/中/右文字标注）。

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::gpui::{
    App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DividerOrientation {
    Left,
    Center,
    Right,
}

#[derive(IntoElement)]
pub struct Divider {
    text: Option<SharedString>,
    orientation: DividerOrientation,
}

impl Divider {
    pub fn horizontal() -> Self {
        Self {
            text: None,
            orientation: DividerOrientation::Center,
        }
    }

    pub fn left(text: impl Into<SharedString>) -> Self {
        Self {
            text: Some(text.into()),
            orientation: DividerOrientation::Left,
        }
    }

    pub fn center(text: impl Into<SharedString>) -> Self {
        Self {
            text: Some(text.into()),
            orientation: DividerOrientation::Center,
        }
    }

    pub fn right(text: impl Into<SharedString>) -> Self {
        Self {
            text: Some(text.into()),
            orientation: DividerOrientation::Right,
        }
    }
}

impl RenderOnce for Divider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line_color = cx.theme().border.opacity(0.75);
        let muted = cx.theme().muted_foreground;

        let Some(text) = self.text else {
            return div()
                .w_full()
                .h(px(1.0))
                .my_1()
                .bg(line_color)
                .into_any_element();
        };

        let left_line = match self.orientation {
            DividerOrientation::Left => div().w(px(16.0)).h(px(1.0)).bg(line_color),
            DividerOrientation::Center | DividerOrientation::Right => {
                div().flex_1().h(px(1.0)).bg(line_color)
            }
        };
        let right_line = match self.orientation {
            DividerOrientation::Right => div().w(px(16.0)).h(px(1.0)).bg(line_color),
            DividerOrientation::Center | DividerOrientation::Left => {
                div().flex_1().h(px(1.0)).bg(line_color)
            }
        };

        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .my_1()
            .child(left_line)
            .child(div().flex_shrink_0().text_xs().text_color(muted).child(text))
            .child(right_line)
            .into_any_element()
    }
}
