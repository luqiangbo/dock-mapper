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
