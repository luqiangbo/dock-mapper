//! Ant Design `Form.Item` / `List.Item` 风格的设置分区与设置行组件。
//!
//! - `SettingSection`：浅色细线圆角分区容器（可选小节眉标），让关联参数清晰成组、提升阅读性；
//! - `SettingRow`：左标题+可选弱化说明、右对齐控件的标准设置行。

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
            .gap_2p5()
            .px_3()
            .py_2p5()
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
