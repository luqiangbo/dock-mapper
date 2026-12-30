//! Ant Design `Form.Item` / `List.Item` 风格的设置分区与设置行组件。
//!
//! - `SettingSection`：浅色细线圆角分区容器（可选小节眉标），让关联参数清晰成组、提升阅读性；
//! - `SettingRow`：左标题+可选弱化说明、右对齐控件的标准设置行。

use super::flex::Flex;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

#[derive(IntoElement)]
pub struct SettingSection {
    title: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl SettingSection {
    pub fn new() -> Self {
        Self {
            title: None,
            children: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Default for SettingSection {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for SettingSection {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.65);
        let bg = cx.theme().background.opacity(0.55);
        let radius = cx.theme().radius;
        let muted = cx.theme().muted_foreground;

        v_flex()
            .w_full()
            .gap(px(crate::themes::tokens::row_padding(cx) + 2.0))
            .px(px(crate::themes::tokens::card_px(cx)))
            .py(px(crate::themes::tokens::row_padding(cx)))
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .when_some(self.title, |el, t| {
                el.child(div().text_xs().font_medium().text_color(muted).child(t))
            })
            .children(self.children)
    }
}

#[derive(IntoElement)]
pub struct SettingRow {
    label: SharedString,
    description: Option<SharedString>,
    control: Option<AnyElement>,
    compact_label: bool,
}

impl SettingRow {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            description: None,
            control: None,
            compact_label: false,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact_label = true;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                v_flex()
                    .min_w(px(120.0))
                    .gap_0p5()
                    .child(if self.compact_label {
                        div().text_xs().text_color(muted).child(self.label)
                    } else {
                        div().text_sm().font_medium().text_color(fg).child(self.label)
                    })
                    .when_some(self.description, |el, desc| {
                        el.child(div().text_xs().text_color(muted).child(desc))
                    }),
            )
            .when_some(self.control, |el, ctrl| el.child(ctrl))
    }
}

/// 紧凑弹性设置小卡片（参考「左键双击 + 中键单击」样式）：
/// 浅色细线圆角容器内使用响应式 `Flex::row().wrap()` 排布关联设置项，
/// 每项标签与控件紧邻（`gap_small` = 8px），窄屏自动换行且不溢出。
#[derive(IntoElement)]
pub struct SettingPairCard {
    title: Option<SharedString>,
    items: Vec<(SharedString, AnyElement)>,
    gap: Option<f32>,
}

impl SettingPairCard {
    pub fn new() -> Self {
        Self {
            title: None,
            items: Vec::new(),
            gap: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn item_min_width(self, _width: f32) -> Self {
        self
    }

    pub fn gap_px(mut self, gap: f32) -> Self {
        self.gap = Some(gap);
        self
    }

    pub fn item(mut self, label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        self.items.push((label.into(), control.into_any_element()));
        self
    }
}

impl Default for SettingPairCard {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for SettingPairCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.65);
        let bg = cx.theme().background.opacity(0.55);
        let radius = cx.theme().radius;
        let muted = cx.theme().muted_foreground;

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(crate::themes::tokens::row_padding(cx)))
            .px(px(crate::themes::tokens::card_px(cx)))
            .py(px(crate::themes::tokens::row_padding(cx)))
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .when_some(self.title, |el, t| {
                el.child(div().text_xs().font_medium().text_color(muted).child(t))
            })
            .child(
                Flex::row()
                    .wrap()
                    .align_center()
                    .gap_px(self.gap.unwrap_or_else(|| crate::themes::tokens::item_gap(cx)))
                    .children(self.items.into_iter().map(move |(label, control)| {
                        h_flex()
                            .min_w_0()
                            .max_w_full()
                            .items_center()
                            .gap_2()
                            .child(div().flex_shrink_0().text_xs().text_color(muted).child(label))
                            .child(div().min_w_0().max_w_full().child(control))
                    })),
            )
    }
}

/// 统一开关/标签流式子卡片（与 `SettingPairCard` 同框体外观）：
/// 内部通过 `Flex::row().wrap().gap_middle()` 响应式排布多个 `Switch.label(...)`（左开关右文案）。
#[derive(IntoElement)]
pub struct SettingFlexCard {
    children: Vec<AnyElement>,
    gap: Option<f32>,
}

impl SettingFlexCard {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
            gap: None,
        }
    }

    pub fn gap_px(mut self, gap: f32) -> Self {
        self.gap = Some(gap);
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

impl Default for SettingFlexCard {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for SettingFlexCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.65);
        let bg = cx.theme().background.opacity(0.55);
        let radius = cx.theme().radius;

        div()
            .w_full()
            .min_w_0()
            .px(px(crate::themes::tokens::card_px(cx)))
            .py(px(crate::themes::tokens::row_padding(cx)))
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                Flex::row()
                    .wrap()
                    .align_center()
                    .gap_px(self.gap.unwrap_or_else(|| crate::themes::tokens::item_gap(cx)))
                    .children(self.children),
            )
    }
}
