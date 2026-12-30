//! Opaque, high-contrast HUD palette, independent of the main window theme.
use gpui_kit::component::button::ButtonCustomVariant;
use gpui_kit::gpui::{App, Hsla, rgb};

/// 统一 HUD 紧凑图标按钮尺寸（录屏 / 长截图 / 视频剪辑共用，避免同栏按钮大小不一）。
pub const HUD_BTN_SIZE: f32 = 22.0;
pub const HUD_ICON_SIZE: f32 = 13.0;

/// 独立 HUD 浮窗统一外壳：铺满与面板同色的全尺寸底色，避免 `gpui_kit::Root` 浅色主题白底从四角透出。
pub fn tool_window(bg: Hsla, inner: impl gpui_kit::gpui::IntoElement) -> gpui_kit::gpui::Div {
    use gpui_kit::gpui::{ParentElement, Styled, div};
    div().size_full().bg(bg).child(inner)
}

/// 录屏和长截图共享主题化面板容器，跟随当前应用主题（浅色/深色与圆角）。
pub fn tool_panel(cx: &App) -> gpui_kit::gpui::Div {
    use gpui_kit::gpui::{Styled, px};
    let theme = gpui_kit::component::theme::Theme::global(cx);
    gpui_kit::component::v_flex()
        .size_full()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.foreground)
        .text_size(px(11.0))
}

/// 紧凑 11px HUD 按钮文案，避免 `Button::label` 继承 12px/14px 导致浮窗拥挤或裁切。
pub fn hud_label(label: impl Into<gpui_kit::gpui::SharedString>) -> gpui_kit::gpui::Div {
    use gpui_kit::gpui::{ParentElement, Styled, div, px};
    div()
        .text_size(px(11.0))
        .line_height(px(14.0))
        .whitespace_nowrap()
        .child(label.into())
}

pub fn tool_action(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(rgb(0x76E4CE).into())
        .foreground(rgb(0x0B2826).into())
        .hover(rgb(0x99F4DF).into())
        .hover_foreground(rgb(0x0B2826).into())
        .active(rgb(0x54C7B1).into())
}

pub fn tool_selected(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(rgb(0x214540).into())
        .foreground(rgb(0x99F4DF).into())
        .hover(rgb(0x2D5753).into())
        .hover_foreground(text())
        .active(rgb(0x346760).into())
}

pub fn surface() -> Hsla {
    rgb(0x181B22).into()
}
pub fn elevated() -> Hsla {
    rgb(0x232936).into()
}
pub fn border() -> Hsla {
    rgb(0x727D8F).into()
}
pub fn subtle_border() -> Hsla {
    rgb(0x3B4558).into()
}
pub fn text() -> Hsla {
    rgb(0xF3F4F6).into()
}
pub fn secondary_text() -> Hsla {
    rgb(0xB8C1CF).into()
}
pub fn muted_text() -> Hsla {
    rgb(0x94A0B4).into()
}
pub fn button() -> Hsla {
    rgb(0x4B5972).into()
}
pub fn button_hover() -> Hsla {
    rgb(0x46536A).into()
}
pub fn button_active() -> Hsla {
    rgb(0x55647E).into()
}
pub fn separator() -> Hsla {
    rgb(0x3B4558).into()
}
pub fn accent_border() -> Hsla {
    rgb(0x60A5FA).into()
}
pub fn accent() -> Hsla {
    rgb(0x3B82F6).into()
}
pub fn accent_hover() -> Hsla {
    rgb(0x2563EB).into()
}
pub fn danger() -> Hsla {
    rgb(0xFCA5A5).into()
}
pub fn danger_solid() -> Hsla {
    rgb(0xDC2626).into()
}
pub fn danger_hover() -> Hsla {
    rgb(0xB91C1C).into()
}
pub fn success() -> Hsla {
    rgb(0x86EFAC).into()
}
pub fn warning() -> Hsla {
    rgb(0xF59E0B).into()
}

/// Standard neutral HUD button variant, unaffected by light/dark main theme.
pub fn button_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(button())
        .foreground(text())
        .hover(button_hover())
        .hover_foreground(text())
        .active(button_active())
}

/// Active/selected HUD toggle button variant (e.g. MP4 / WebP format switcher, active tool).
/// High-contrast solid vivid blue fill + pure white foreground + bright border.
pub fn active_button_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(rgb(0x2563EB).into())
        .foreground(rgb(0xFFFFFF).into())
        .hover(rgb(0x1D4ED8).into())
        .hover_foreground(rgb(0xFFFFFF).into())
        .active(rgb(0x1E40AF).into())
}

/// Subtle ghost HUD button variant (e.g. Cancel / secondary icon action).
pub fn ghost_button_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(elevated())
        .foreground(secondary_text())
        .hover(button_hover())
        .hover_foreground(text())
        .active(button_active())
}

/// High-contrast danger HUD button variant (e.g. Start / Stop recording).
pub fn danger_button_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(danger_solid())
        .foreground(rgb(0xFFFFFF).into())
        .hover(danger_hover())
        .hover_foreground(rgb(0xFFFFFF).into())
        .active(danger_solid())
}
