//! Ant Design `Flex` 响应式弹性布局组件。
//!
//! 统一封装 `wrap`、标准间距档位（`small=8px` / `middle=16px` / `large=24px`）与 `min_w_0`
//! 防溢出约束，适用于多开关、标签+控件组、工具按钮栏等需要响应式换行的场景。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window,
    prelude::FluentBuilder as _, px,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlexDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlexAlign {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlexJustify {
    Start,
    Center,
    End,
    Between,
}

#[derive(IntoElement)]
pub struct Flex {
    direction: FlexDirection,
    wrap: bool,
    gap: f32,
    align: FlexAlign,
    justify: FlexJustify,
    full_width: bool,
    children: Vec<AnyElement>,
}

impl Flex {
    /// 水平弹性容器（默认 `items_center`、间距 `12px`、占满可用宽度且防溢出）。
    pub fn row() -> Self {
        Self {
            direction: FlexDirection::Row,
            wrap: false,
            gap: 12.0,
            align: FlexAlign::Center,
            justify: FlexJustify::Start,
            full_width: true,
            children: Vec::new(),
        }
    }

    /// 垂直弹性容器（默认 `stretch`、间距 `12px`、占满可用宽度且防溢出）。
    pub fn column() -> Self {
        Self {
            direction: FlexDirection::Column,
            wrap: false,
            gap: 12.0,
            align: FlexAlign::Stretch,
            justify: FlexJustify::Start,
            full_width: true,
            children: Vec::new(),
        }
    }

    /// 开启响应式自动换行（对应 Ant Design `Flex wrap`）。
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Ant Design `small` 间距（8px）。
    pub fn gap_small(mut self) -> Self {
        self.gap = 8.0;
        self
    }

    /// Ant Design `middle` 间距（16px）。
    pub fn gap_middle(mut self) -> Self {
        self.gap = 16.0;
        self
    }

    /// Ant Design `large` 间距（24px）。
    pub fn gap_large(mut self) -> Self {
        self.gap = 24.0;
        self
    }

    pub fn gap_px(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn align_start(mut self) -> Self {
        self.align = FlexAlign::Start;
        self
    }

    pub fn align_center(mut self) -> Self {
        self.align = FlexAlign::Center;
        self
    }

    pub fn align_end(mut self) -> Self {
        self.align = FlexAlign::End;
        self
    }

    pub fn justify_start(mut self) -> Self {
        self.justify = FlexJustify::Start;
        self
    }

    pub fn justify_between(mut self) -> Self {
        self.justify = FlexJustify::Between;
        self
    }

    pub fn justify_center(mut self) -> Self {
        self.justify = FlexJustify::Center;
        self
    }

    pub fn justify_end(mut self) -> Self {
        self.justify = FlexJustify::End;
        self
    }

    pub fn auto_width(mut self) -> Self {
        self.full_width = false;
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

impl RenderOnce for Flex {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let base = match self.direction {
            FlexDirection::Row => h_flex(),
            FlexDirection::Column => v_flex(),
        };
        let el = base
            .min_w_0()
            .gap(px(self.gap))
            .when(self.full_width, |e| e.w_full())
            .when(self.wrap, |e| e.flex_wrap());
        let el = match self.align {
            FlexAlign::Start => el.items_start(),
            FlexAlign::Center => el.items_center(),
            FlexAlign::End => el.items_end(),
            FlexAlign::Stretch => el,
        };
        let el = match self.justify {
            FlexJustify::Start => el.justify_start(),
            FlexJustify::Center => el.justify_center(),
            FlexJustify::End => el.justify_end(),
            FlexJustify::Between => el.justify_between(),
        };
        el.children(self.children)
    }
}
