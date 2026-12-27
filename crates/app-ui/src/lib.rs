//! DockMapper GPUI 界面壳层：极速截图遮罩窗、轻量 Figma 工作台、录屏控制胶囊、
//! 主窗口全功能业务页与 Quick Paste / 托盘轻量工具浮窗。
//! 严格依赖约束：本 crate 禁止直接依赖任何 `figcraft-*` 或 `figcraft-render`。

pub mod capture_shell;
pub mod capture_translate_layout;
pub mod custom_capture_popup;
pub mod long_capture_window;
pub mod main_shell;
pub mod pages;
pub mod pin_group_popup;
pub mod quick_paste_popup;
pub mod record_capsule;
pub mod record_replay_window;
pub mod save_toast_window;
pub mod services;
pub mod studio_shell;
pub mod tray_menu_popup;

pub mod hud_theme;
pub mod icons;
pub mod layout;
pub mod themes;

pub mod components;

/// 统一将外观模式（`light` / `dark` / `system`）、亮色/暗色主题名与 UI 字体应用到全局 `gpui-kit` 主题系统。
/// 历史配置中缺失或不合法的亮/暗主题名自动回退到各自第 1 项（`Default Light` / `Default Dark`）。
pub fn apply_theme_and_font(
    theme_mode: &str,
    light_theme_name: &str,
    dark_theme_name: &str,
    ui_font: &str,
    cx: &mut gpui_kit::gpui::App,
) {
    themes::apply_theme_and_font(theme_mode, light_theme_name, dark_theme_name, ui_font, cx);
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
