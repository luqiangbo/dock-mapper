//! Opaque, high-contrast HUD palette, independent of the main window theme.
use gpui_kit::gpui::{Hsla, rgb};
pub fn surface() -> Hsla {
    rgb(0x181B22).into()
}
pub fn border() -> Hsla {
    rgb(0x727D8F).into()
}
pub fn text() -> Hsla {
    rgb(0xF3F4F6).into()
}
pub fn secondary_text() -> Hsla {
    rgb(0xB8C1CF).into()
}
pub fn button() -> Hsla {
    rgb(0x303A4A).into()
}
pub fn button_hover() -> Hsla {
    rgb(0x46536A).into()
}
pub fn danger() -> Hsla {
    rgb(0xFCA5A5).into()
}
