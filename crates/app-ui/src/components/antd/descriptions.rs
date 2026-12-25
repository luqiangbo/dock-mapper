//! Ant Design `Descriptions` 风格紧凑键值信息列表组件。
//!
//! 同时支持常规浅/暗主题卡片与暗色磨砂 HUD 浮层（如全窗图片 Lightbox 右侧抽屉）。

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::gpui::{
    App, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, rgba,
};

#[derive(IntoElement)]
pub struct Descriptions {
    items: Vec<(SharedString, SharedString)>,
    dark_hud: bool,
}

impl Descriptions {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            dark_hud: false,
        }
    }

    pub fn dark_hud(mut self) -> Self {
        self.dark_hud = true;
        self
    }

    pub fn item(mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        self.items.push((label.into(), value.into()));
        self
    }

    pub fn items<I, K, V>(mut self, iter: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<SharedString>,
        V: Into<SharedString>,
    {
        for (k, v) in iter {
            self.items.push((k.into(), v.into()));
        }
        self
    }
}

impl Default for Descriptions {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for Descriptions {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let (label_fg, val_fg, sep_color): (Hsla, Hsla, Hsla) = if self.dark_hud {
            (
                rgba(0xFFFF_FF88).into(),
                rgba(0xFFFF_FFEE).into(),
                rgba(0xFFFF_FF18).into(),
            )
        } else {
            (
                cx.theme().muted_foreground,
                cx.theme().foreground,
                cx.theme().border.opacity(0.5),
            )
        };

        let mut list = v_flex().w_full().gap_1();
        let len = self.items.len();
        for (idx, (label, value)) in self.items.into_iter().enumerate() {
            let mut row = h_flex()
                .w_full()
                .py_1()
                .justify_between()
                .items_center()
                .gap_3()
                .text_xs()
                .child(div().flex_shrink_0().text_color(label_fg).child(label))
                .child(
                    div()
                        .min_w_0()
                        .font_family(mono.clone())
                        .text_color(val_fg)
                        .truncate()
                        .child(value),
                );
            if idx + 1 < len {
                row = row.border_b_1().border_color(sep_color);
            }
            list = list.child(row);
        }
        list
    }
}
