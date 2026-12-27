//! Opaque, high-contrast HUD palette, independent of the main window theme.
use gpui_kit::component::button::ButtonCustomVariant;
use gpui_kit::gpui::{App, Hsla, rgb};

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
