//! Native Windows 11 Win32 + Direct2D/DirectWrite shell for DockMapper.
//!
//! Hosts all lightweight, always-on or click-through desktop surfaces with
//! zero WebView2 overhead (~3–6 MB combined):
//! - `taskbar_widget`: Non-activating topmost D2D layered taskbar telemetry pill
//! - `tray_card_menu`: Native 2x3 D2D card tray popup (zero focus-race dismissal)
//! - `key_hud`: Click-through D2D key visualizer HUD
//! - `native_pin`: Native Win32 frameless layered desktop pin windows
//! - `shell`: Single-instance guard, global hotkeys, registry autostart, signed updater

pub mod d2d_layered;
pub mod key_hud;
pub mod native_pin;
pub mod pin_request;
mod pin_store;
pub mod shell;
pub mod taskbar_widget;
pub mod tray_card_menu;

use dock_mapper_core::AppContext;
use std::sync::Arc;

pub struct NativeShell {
    pub tray: Arc<tray_card_menu::TrayHostHandle>,
    pub taskbar_widget: Arc<taskbar_widget::TaskbarWidgetHandle>,
    pub key_hud: Arc<key_hud::KeyHudHandle>,
    pub hotkeys: Option<shell::HotkeyRuntime>,
    _single_instance: shell::SingleInstanceGuard,
}

impl NativeShell {
    pub fn start(
        ctx: Arc<AppContext>,
        icon_png: &'static [u8],
    ) -> Result<Option<Self>, String> {
        let Some(single_instance) = shell::SingleInstanceGuard::acquire()? else {
            return Ok(None);
        };
        native_pin::init_context(ctx.clone());
        let tray = tray_card_menu::start_tray_host(ctx.events.clone(), icon_png)?;
        let taskbar_widget = taskbar_widget::start_taskbar_widget(ctx.clone())?;
        let key_hud = key_hud::start_key_hud(ctx.clone())?;

        let read_bindings = |ctx: &Arc<AppContext>| -> Result<shell::HotkeyBindings, String> {
            let cfg = ctx.state.config.lock().map_err(|_| "配置状态已损坏")?;
            let clip_shortcut = ctx
                .clipboard
                .get_config()
                .map(|c| c.shortcut)
                .unwrap_or_else(|_| "Ctrl+Shift+V".into());
            Ok(shell::HotkeyBindings {
                capture: cfg.screenshot_config.shortcut.clone(),
                quick_ocr: cfg.screenshot_config.quick_ocr_shortcut.clone(),
                quick_paste: clip_shortcut,
                pin_recent: cfg.screenshot_config.pin_shortcut.clone(),
                toggle_pin: cfg.screenshot_config.toggle_pin_shortcut.clone(),
                history: cfg.screenshot_config.history_shortcut.clone(),
                save_path: cfg.screenshot_config.save_path_shortcut.clone(),
                ocr_markdown: cfg.screenshot_config.markdown_shortcut.clone(),
            })
        };
        let bindings = read_bindings(&ctx)?;
        let hotkeys = match shell::start_hotkeys(ctx.events.clone(), bindings) {
            Ok(rt) => {
                let rt_sub = rt.clone();
                let ctx_sub = ctx.clone();
                let mut rx = ctx.events.subscribe();
                ctx.tokio_rt.spawn(async move {
                    while let Ok(ev) = rx.recv().await {
                        if matches!(ev, dock_mapper_core::DomainEvent::HotkeysChanged) {
                            if let Ok(next) = read_bindings(&ctx_sub) {
                                rt_sub.rebind(next);
                            }
                        }
                    }
                });
                Some(rt)
            }
            Err(error) => {
                tracing::warn!(%error, "全局热键初始化失败");
                None
            }
        };

        Ok(Some(Self {
            tray,
            taskbar_widget,
            key_hud,
            hotkeys,
            _single_instance: single_instance,
        }))
    }

    pub fn shutdown(&self) {
        if let Some(hk) = &self.hotkeys {
            hk.shutdown();
        }
        self.tray.shutdown();
        self.taskbar_widget.shutdown();
        self.key_hud.shutdown();
        native_pin::shutdown_pins();
    }
}
