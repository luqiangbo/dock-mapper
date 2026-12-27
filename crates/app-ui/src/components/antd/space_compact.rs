//! Ant Design `Space.Compact` 紧凑拼接组件。
//!
//! 将相邻的输入框、选择框与快捷按钮紧凑组合成一个视觉整体（如「保存路径 + 浏览按钮」
//! 「水印文案 + 日期/时间按钮」「自定义颜色名 + 模板 + 添加」）。

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, px,
};

#[derive(IntoElement)]
pub struct SpaceCompact {
    children: Vec<AnyElement>,
}

impl SpaceCompact {
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
        }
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

impl Default for SpaceCompact {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for SpaceCompact {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border.opacity(0.65);
        let bg = cx.theme().background.opacity(0.55);
        let radius = cx.theme().radius;

        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(4.0))
            .p(px(4.0))
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .children(self.children)
    }
}
