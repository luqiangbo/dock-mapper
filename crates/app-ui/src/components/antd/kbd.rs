//! Ant Design / macOS 风格立体快捷键键帽组件。
//!
//! 支持单键 `KeyCap::new("Esc")` 或组合键 `KeyCap::combo("Ctrl+1")`，
//! 自动拆分为独立带底边立体感的键帽并支持亮/暗主题与暗色 HUD 浮层。

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex};
use gpui_kit::gpui::{
    App, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px, rgba,
};

#[derive(IntoElement)]
pub struct KeyCap {
    keys: Vec<SharedString>,
    dark_hud: bool,
}

impl KeyCap {
    pub fn new(key: impl Into<SharedString>) -> Self {
        Self {
            keys: vec![key.into()],
            dark_hud: false,
        }
    }

    /// 将 `"Ctrl+Shift+U"` 或 `"Ctrl+5"` 拆分为组合键帽序列。
    pub fn combo(spec: &str) -> Self {
        let keys: Vec<SharedString> = spec
            .split('+')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| SharedString::from(s.to_string()))
            .collect();
        Self {
            keys: if keys.is_empty() {
                vec![SharedString::from(spec.to_string())]
            } else {
                keys
            },
            dark_hud: false,
        }
    }

    pub fn dark_hud(mut self) -> Self {
        self.dark_hud = true;
        self
    }
}

impl RenderOnce for KeyCap {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let (bg, border, fg, plus_fg): (Hsla, Hsla, Hsla, Hsla) = if self.dark_hud {
            (
                rgba(0xFFFF_FF18).into(),
                rgba(0xFFFF_FF30).into(),
                rgba(0xFFFF_FFEE).into(),
                rgba(0xFFFF_FF77).into(),
            )
        } else {
            (
                cx.theme().secondary,
                cx.theme().border,
                cx.theme().foreground,
                cx.theme().muted_foreground,
            )
        };

        let mut row = h_flex().items_center().gap_0p5();
        for (idx, k) in self.keys.into_iter().enumerate() {
            if idx > 0 {
                row = row.child(div().text_xs().text_color(plus_fg).child("+"));
            }
            row = row.child(
                div()
                    .px_1p5()
                    .h(px(20.0))
                    .min_w(px(20.0))
                    .rounded(cx.theme().radius * 0.5)
                    .bg(bg)
                    .border_1()
                    .border_b_2()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(mono.clone())
                    .text_xs()
                    .font_medium()
                    .text_color(fg)
                    .child(k),
            );
        }
        row
    }
}
