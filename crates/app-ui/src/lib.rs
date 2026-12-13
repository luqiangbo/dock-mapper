//! DockMapper GPUI 界面壳层：极速截图遮罩窗、轻量 Figma 工作台、录屏控制胶囊、
//! 主窗口全功能业务页与 Quick Paste / 托盘轻量工具浮窗。
//! 严格依赖约束：本 crate 禁止直接依赖任何 `figcraft-*` 或 `figcraft-render`。

pub mod capture_shell;
pub mod main_shell;
pub mod pages;
pub mod quick_paste_popup;
pub mod record_capsule;
pub mod services;
pub mod studio_shell;
pub mod tray_menu_popup;

pub mod hud_theme;
pub mod icons;
pub mod layout;

pub mod components;

/// 统一将外观模式（`light` / `dark` / `system`）与 UI 字体应用到全局 `gpui-kit` 默认浅色/深色主题。
/// 历史配置中残留的 `theme_name` 仅保留反序列化兼容，运行时始终使用 `gpui-kit` 内置 Default Light / Default Dark。
pub fn apply_default_theme_and_font(
    theme_mode: &str,
    ui_font: &str,
    cx: &mut gpui_kit::gpui::App,
) {
    use gpui_kit::component::theme::{Theme, ThemeMode, ThemeRegistry};
    use std::rc::Rc;

    let (default_light, default_dark) = {
        let registry = ThemeRegistry::global(cx);
        (
            Rc::clone(registry.default_light_theme()),
            Rc::clone(registry.default_dark_theme()),
        )
    };
    Theme::update(cx, |theme| {
        theme.light_theme = default_light;
        theme.dark_theme = default_dark;
    });

    match theme_mode.trim().to_ascii_lowercase().as_str() {
        "dark" => Theme::change(ThemeMode::Dark, None, cx),
        "system" => Theme::sync_system_appearance(None, cx),
        _ => Theme::change(ThemeMode::Light, None, cx),
    }

    let font = ui_font.trim();
    if !font.is_empty() {
        let font_owned = font.to_string();
        Theme::update(cx, |theme| {
            theme.font_family = font_owned.into();
        });
    }
}

/// 根据当前是否为深色模式，返回一键切换后的目标外观模式（`"light"` 或 `"dark"`）。
pub fn toggled_theme_mode(currently_dark: bool) -> &'static str {
    if currently_dark { "light" } else { "dark" }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn quick_theme_toggle_flips_light_and_dark() {
        assert_eq!(toggled_theme_mode(false), "dark");
        assert_eq!(toggled_theme_mode(true), "light");
    }
}
