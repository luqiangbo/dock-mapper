//! DockMapper GPUI 界面壳层：极速截图遮罩窗、轻量 Figma 工作台、录屏控制胶囊与主窗口外壳。
//! 严格依赖约束：本 crate 禁止直接依赖任何 `figcraft-*` 或 `figcraft-render`。

pub mod capture_shell;
pub mod main_shell;
pub mod record_capsule;
pub mod services;
pub mod studio_shell;
