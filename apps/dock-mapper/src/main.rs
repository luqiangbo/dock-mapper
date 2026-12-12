// M0 仅提供入口；窗口装配留给 M4。

use app_ui as _;
use canvas_bridge as _;
use core_session as _;
use gpui_kit as _;
use ocr_translate as _;
use platform_win32 as _;
use recorder as _;
use storage as _;
use tracing_subscriber as _;

fn main() {
    if let Some(code) = platform_win32::input::admin::helper_exit_code_from_args(std::env::args()) {
        std::process::exit(code);
    }
}
