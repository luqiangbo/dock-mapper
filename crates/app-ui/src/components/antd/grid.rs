//! Ant Design 24 栅格系统（`Row` / `Col`）。
//!
//! 对齐 https://ant.design/components/grid-cn：
//! - 24 等分网格（`grid_cols(24)`），内置 `min_w_0` 防溢出；
//! - `Row::gutter(px)` / `Row::gutter_xy(h, v)` 控制行列间距；
//! - `Col::new(span)` 支持响应式断点 `.xs()`（< 840px）、`.md()`（840–1199px）、`.lg()`（>= 1200px），
//!   自动按移动优先规则向上继承，`span = 0` 时在该断点下隐藏。

use crate::layout::Breakpoint;
use gpui_kit::gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px,
};

pub const GRID_COLUMNS: u8 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAlign {
    Top,
    Middle,
    Bottom,
    Stretch,
}

pub struct Col {
    base_span: u8,
    xs: Option<u8>,
    md: Option<u8>,
    lg: Option<u8>,
    child: Option<AnyElement>,
}

impl Col {
    /// 创建一个栅格列，`span` 为 `0..=24`（`0` 表示隐藏）。
    pub fn new(span: u8) -> Self {
        Self {
            base_span: span.min(GRID_COLUMNS),
            xs: None,
            md: None,
            lg: None,
            child: None,
        }
    }

    /// 紧凑断点（`< 840px`，对应 `Breakpoint::Compact`）下的列宽。
    pub fn xs(mut self, span: u8) -> Self {
        self.xs = Some(span.min(GRID_COLUMNS));
        self
    }

    /// 中等断点（`840..1200px`，对应 `Breakpoint::Medium`）下的列宽。
    pub fn md(mut self, span: u8) -> Self {
        self.md = Some(span.min(GRID_COLUMNS));
        self
    }

    /// 宽屏断点（`>= 1200px`，对应 `Breakpoint::Expanded`）下的列宽。
    pub fn lg(mut self, span: u8) -> Self {
        self.lg = Some(span.min(GRID_COLUMNS));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }

    /// 按 Ant Design 移动优先规则解析当前断点下的实际列宽（`0..=24`）。
    pub fn resolve_span(&self, bp: Breakpoint) -> u8 {
        match bp {
            Breakpoint::Compact => self.xs.unwrap_or(self.base_span),
            Breakpoint::Medium => self.md.or(self.xs).unwrap_or(self.base_span),
            Breakpoint::Expanded => self.lg.or(self.md).or(self.xs).unwrap_or(self.base_span),
        }
    }
}

#[derive(IntoElement)]
pub struct Row {
    gutter_x: Option<f32>,
    gutter_y: Option<f32>,
    align: RowAlign,
    cols: Vec<Col>,
}

impl Row {
    pub fn new() -> Self {
        Self {
            gutter_x: None,
            gutter_y: None,
            align: RowAlign::Top,
            cols: Vec::new(),
        }
    }

    /// 等距行列间距（如 `16.0` 表示横向纵向均 16px）。
    pub fn gutter(mut self, gap: f32) -> Self {
        self.gutter_x = Some(gap);
        self.gutter_y = Some(gap);
        self
    }

    /// 分别设置横向与纵向间距。
    pub fn gutter_xy(mut self, horizontal: f32, vertical: f32) -> Self {
        self.gutter_x = Some(horizontal);
        self.gutter_y = Some(vertical);
        self
    }

    pub fn align_top(mut self) -> Self {
        self.align = RowAlign::Top;
        self
    }

    pub fn align_middle(mut self) -> Self {
        self.align = RowAlign::Middle;
        self
    }

    pub fn align_bottom(mut self) -> Self {
        self.align = RowAlign::Bottom;
        self
    }

    pub fn align_stretch(mut self) -> Self {
        self.align = RowAlign::Stretch;
        self
    }

    pub fn col(mut self, col: Col) -> Self {
        self.cols.push(col);
        self
    }

    pub fn cols(mut self, cols: impl IntoIterator<Item = Col>) -> Self {
        self.cols.extend(cols);
        self
    }
}

impl Default for Row {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Row {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bp = Breakpoint::from_window(window);
        let default_gap = crate::themes::tokens::section_gap(cx);
        let base = div()
            .w_full()
            .min_w_0()
            .grid()
            .grid_cols(GRID_COLUMNS as u16)
            .gap_x(px(self.gutter_x.unwrap_or(default_gap)))
            .gap_y(px(self.gutter_y.unwrap_or(default_gap)));

        let base = match self.align {
            RowAlign::Top => base.items_start(),
            RowAlign::Middle => base.items_center(),
            RowAlign::Bottom => base.items_end(),
            RowAlign::Stretch => base,
        };

        base.children(self.cols.into_iter().filter_map(|col| {
            let span = col.resolve_span(bp);
            if span == 0 {
                return None;
            }
            let mut cell = div().min_w_0().col_span(span as u16);
            if let Some(child) = col.child {
                cell = cell.child(child);
            }
            Some(cell)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn col_resolves_responsive_spans_mobile_first_and_clamps_to_24() {
        let col = Col::new(24).md(12).lg(8);
        assert_eq!(col.resolve_span(Breakpoint::Compact), 24);
        assert_eq!(col.resolve_span(Breakpoint::Medium), 12);
        assert_eq!(col.resolve_span(Breakpoint::Expanded), 8);

        let inherit_md = Col::new(24).md(12);
        assert_eq!(inherit_md.resolve_span(Breakpoint::Expanded), 12);

        let clamped = Col::new(99).lg(40);
        assert_eq!(clamped.resolve_span(Breakpoint::Compact), 24);
        assert_eq!(clamped.resolve_span(Breakpoint::Expanded), 24);

        let hidden_compact = Col::new(12).xs(0).md(12);
        assert_eq!(hidden_compact.resolve_span(Breakpoint::Compact), 0);
        assert_eq!(hidden_compact.resolve_span(Breakpoint::Medium), 12);
    }
}
