//! Ant Design `Badge` 风格状态圆点与计数微标组件。
//!
//! - `StatusBadge`：带主题语义色圆点的轻量状态徽标（实时采集中 / 正常 / 警告 / 错误）；
//! - `CountBadge`：紧凑胶囊数字微标（超过 99 自动显示 `99+`）。

use gpui_kit::component::{ActiveTheme as _, ColorName, StyledExt as _, h_flex};
use gpui_kit::gpui::{
    App, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeStatus {
    Success,
    Warning,
    Danger,
    Info,
    Default,
}

#[derive(IntoElement)]
pub struct StatusBadge {
    status: BadgeStatus,
    label: SharedString,
}

impl StatusBadge {
    pub fn new(status: BadgeStatus, label: impl Into<SharedString>) -> Self {
        Self {
            status,
            label: label.into(),
        }
    }

    /// 仅渲染 7px 状态圆点（不附带文字标签），适用于紧凑列表与网格项。
    pub fn dot(status: BadgeStatus) -> Self {
        Self {
            status,
            label: SharedString::default(),
        }
    }
}

impl RenderOnce for StatusBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let dot_color: Hsla = match self.status {
            BadgeStatus::Success => ColorName::Green.scale(if dark { 400 } else { 500 }),
            BadgeStatus::Warning => ColorName::Amber.scale(if dark { 400 } else { 500 }),
            BadgeStatus::Danger => ColorName::Red.scale(if dark { 400 } else { 500 }),
            BadgeStatus::Info => ColorName::Blue.scale(if dark { 400 } else { 500 }),
            BadgeStatus::Default => ColorName::Gray.scale(if dark { 500 } else { 400 }),
        };
        let muted = cx.theme().muted_foreground;
        let dot = div()
            .w(px(7.0))
            .h(px(7.0))
            .flex_shrink_0()
            .rounded_full()
            .bg(dot_color);
        if self.label.is_empty() {
            h_flex().items_center().child(dot)
        } else {
            h_flex()
                .items_center()
                .gap_1p5()
                .child(dot)
                .child(div().text_xs().text_color(muted).child(self.label))
        }
    }
}

#[derive(IntoElement)]
pub struct CountBadge {
    count: usize,
    primary: bool,
}

impl CountBadge {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            primary: false,
        }
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = if self.count > 99 {
            "99+".to_string()
        } else {
            self.count.to_string()
        };
        let (bg, fg) = if self.primary {
            (cx.theme().primary, cx.theme().primary_foreground)
        } else {
            (cx.theme().secondary, cx.theme().muted_foreground)
        };

        div()
            .px_1p5()
            .h(px(18.0))
            .min_w(px(20.0))
            .rounded_full()
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .font_family(cx.theme().mono_font_family.clone())
            .text_xs()
            .font_medium()
            .text_color(fg)
            .child(text)
    }
}
