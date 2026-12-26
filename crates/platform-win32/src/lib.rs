#![allow(unsafe_op_in_unsafe_fn)]
pub mod capture;
pub mod desktop_pet;
pub mod events;
pub mod input;
pub mod telemetry;
pub use input::key_types::{KeyCode, KeyMapping, SupportedKey, supported_keys};
pub use input::scancode_mapper;
pub use telemetry::{hardware_telemetry, network_monitor, sampling_metrics};
pub mod pin;
/// Shared background executor for native services; no dependency on a windowing runtime.
pub fn spawn(future: impl std::future::Future<Output = ()> + Send + 'static) {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| tokio::runtime::Runtime::new().expect("创建后台服务运行时失败"))
        .spawn(future);
}
pub mod clipboard;
pub use input::key_mapping::{ScancodeMapState, ScancodeMapStatus};
pub mod taskbar_widget;
pub mod tray;
pub mod window_style;
