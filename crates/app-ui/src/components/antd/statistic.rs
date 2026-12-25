//! Ant Design `Statistic` 风格统计数值卡片组件。
//!
//! 统一「顶部弱化标题 + 大号等宽主数值 + 基线对齐弱化单位后缀 + 可选副指标/色标」，
//! 解决系统监控实时与历史汇总卡片手拼样式不统一的问题。

use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    App, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

#[derive(IntoElement)]
pub struct Statistic {
    title: SharedString,
    value: SharedString,
    suffix: Option<SharedString>,
    subtext: Option<SharedString>,
    accent: Option<Hsla>,
}

impl Statistic {
    pub fn new(title: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            value: value.into(),
            suffix: None,
            subtext: None,
            accent: None,
        }
    }

    pub fn suffix(mut self, suffix: impl Into<SharedString>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    pub fn subtext(mut self, subtext: impl Into<SharedString>) -> Self {
        self.subtext = Some(subtext.into());
        self
    }

    pub fn accent(mut self, color: Hsla) -> Self {
        self.accent = Some(color);
        self
    }
}

impl RenderOnce for Statistic {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();

        GroupBox::new().fill().child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(self.accent, |el, color| {
                            el.child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(color))
                        })
                        .child(div().text_xs().text_color(muted).child(self.title)),
                )
                .child(
                    h_flex()
                        .items_baseline()
                        .gap_1()
                        .child(
                            div()
                                .font_family(mono)
                                .text_xl()
                                .font_semibold()
                                .text_color(fg)
                                .child(self.value),
                        )
                        .when_some(self.suffix, |el, suf| {
                            el.child(div().text_xs().text_color(muted).child(suf))
                        }),
                )
                .when_some(self.subtext, |el, sub| {
                    el.child(div().text_xs().text_color(muted).truncate().child(sub))
                }),
        )
    }
}
