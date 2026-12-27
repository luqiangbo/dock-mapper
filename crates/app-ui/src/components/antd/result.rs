//! Ant Design `Result` 结果反馈组件。
//!
//! 用于统一展示成功、提示、警告、错误等状态反馈（大图标 + 标题 + 副标题 + 操作按钮组）。

use super::flex::Flex;
use gpui_kit::component::{ActiveTheme as _, ColorName, StyledExt as _, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultStatus {
    Success,
    Info,
    Warning,
    Error,
}

impl ResultStatus {
    fn glyph(self) -> &'static str {
        match self {
            Self::Success => "✓",
            Self::Info => "i",
            Self::Warning => "!",
            Self::Error => "×",
        }
    }

    fn color_name(self) -> ColorName {
        match self {
            Self::Success => ColorName::Green,
            Self::Info => ColorName::Blue,
            Self::Warning => ColorName::Amber,
            Self::Error => ColorName::Red,
        }
    }
}

#[derive(IntoElement)]
pub struct ResultView {
    status: ResultStatus,
    title: SharedString,
    subtitle: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl ResultView {
    pub fn new(status: ResultStatus, title: impl Into<SharedString>) -> Self {
        Self {
            status,
            title: title.into(),
            subtitle: None,
            actions: Vec::new(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for ResultView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let accent = match self.status.color_name() {
            ColorName::Green => cx.theme().green,
            ColorName::Blue => cx.theme().blue,
            ColorName::Amber => cx.theme().yellow,
            _ => cx.theme().red,
        };

        v_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_center()
            .py_8()
            .px_6()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(48.0))
                    .rounded_full()
                    .bg(accent.opacity(0.14))
                    .border_1()
                    .border_color(accent.opacity(0.45))
                    .text_lg()
                    .font_bold()
                    .text_color(accent)
                    .child(self.status.glyph()),
            )
            .child(
                div()
                    .text_base()
                    .font_semibold()
                    .text_color(fg)
                    .child(self.title),
            )
            .when_some(self.subtitle, |el, sub| {
                el.child(
                    div()
                        .max_w(px(420.0))
                        .text_xs()
                        .text_color(muted)
                        .child(sub),
                )
            })
            .when(!self.actions.is_empty(), |el| {
                el.child(
                    Flex::row()
                        .auto_width()
                        .justify_center()
                        .gap_small()
                        .children(self.actions),
                )
            })
    }
}
