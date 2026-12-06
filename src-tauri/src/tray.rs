use crate::screenshot;
use serde::Serialize;
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, PhysicalPosition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayAction {
    ShowMain,
    Capture,
    QuickOcr,
    DelayedCapture,
    OpenHistory,
    OpenClipboard,
    OpenWidget,
    PinRecent,
    ToggleLatestPin,
    ToggleAllPins,
    RestorePinInteraction,
    CloseAllPins,
    ToggleMapping,
    Quit,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayMenuState {
    pub mapping_enabled: bool,
}

fn tray_action(id: &str) -> Option<TrayAction> {
    match id {
        "show" => Some(TrayAction::ShowMain),
        "capture" => Some(TrayAction::Capture),
        "quick_ocr" => Some(TrayAction::QuickOcr),
        "delayed_capture" => Some(TrayAction::DelayedCapture),
        "screenshot_history" => Some(TrayAction::OpenHistory),
        "clipboard_history" => Some(TrayAction::OpenClipboard),
        "widget_settings" => Some(TrayAction::OpenWidget),
        "pin_recent" => Some(TrayAction::PinRecent),
        "toggle_latest_pin" => Some(TrayAction::ToggleLatestPin),
        "toggle_all_pins" => Some(TrayAction::ToggleAllPins),
        "restore_pin_interaction" => Some(TrayAction::RestorePinInteraction),
        "close_all_pins" => Some(TrayAction::CloseAllPins),
        "toggle_mapping" => Some(TrayAction::ToggleMapping),
        "quit" => Some(TrayAction::Quit),
        _ => None,
    }
}

fn read_mapping_enabled(app: &tauri::AppHandle) -> bool {
    app.try_state::<crate::AppState>()
        .and_then(|state| state.config.lock().ok().map(|cfg| cfg.key_mapping_enabled))
        .unwrap_or(true)
}

pub fn sync_mapping_toggle(app: &tauri::AppHandle, enabled: bool) {
    let payload = TrayMenuState {
        mapping_enabled: enabled,
    };
    if let Err(error) = app.emit_to("tray_menu", "tray-menu-state", payload) {
        tracing::warn!(%error, "Failed to sync key mapping state to tray menu");
    }
}

fn calculate_tray_menu_position(
    click_x: i32,
    click_y: i32,
    menu_width: i32,
    menu_height: i32,
    work_area: [i32; 4],
) -> (i32, i32) {
    let [left, top, right, bottom] = work_area;
    let margin = 8;
    let min_x = left + margin;
    let max_x = (right - menu_width - margin).max(min_x);
    let min_y = top + margin;
    let max_y = (bottom - menu_height - margin).max(min_y);
    let preferred_x = click_x - menu_width / 2;
    let preferred_y = if click_y - menu_height - margin >= top {
        click_y - menu_height - margin
    } else {
        click_y + margin
    };
    (preferred_x.clamp(min_x, max_x), preferred_y.clamp(min_y, max_y))
}

fn should_hide_main_on_tray_click(visible: bool, minimized: bool) -> bool {
    visible && !minimized
}

fn hide_menu_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("tray_menu") {
        let _ = window.hide();
    }
}

fn toggle_tray_menu(app: &tauri::AppHandle, position: PhysicalPosition<f64>) {
    let Some(window) = app.get_webview_window("tray_menu") else {
        screenshot::show_main_window(app);
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        return;
    }

    let click_x = position.x.round() as i32;
    let click_y = position.y.round() as i32;
    let scale = window.scale_factor().unwrap_or(1.0);
    let (menu_w, menu_h) = window
        .outer_size()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or(((288.0 * scale).round() as i32, (268.0 * scale).round() as i32));

    let monitor = window
        .available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors.into_iter().find(|m| {
                let p = m.position();
                let s = m.size();
                click_x >= p.x
                    && click_x < p.x + s.width as i32
                    && click_y >= p.y
                    && click_y < p.y + s.height as i32
            })
        })
        .or_else(|| window.primary_monitor().ok().flatten());

    let work_area = monitor
        .map(|m| {
            let area = m.work_area();
            [
                area.position.x,
                area.position.y,
                area.position.x + area.size.width as i32,
                area.position.y + area.size.height as i32,
            ]
        })
        .unwrap_or([0, 0, click_x + menu_w, click_y]);

    let (x, y) = calculate_tray_menu_position(click_x, click_y, menu_w, menu_h, work_area);
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = app.emit_to(
        "tray_menu",
        "tray-menu-state",
        TrayMenuState {
            mapping_enabled: read_mapping_enabled(app),
        },
    );
    let _ = window.show();
    #[cfg(target_os = "windows")]
    screenshot::force_foreground_focus(&window);
    let _ = window.set_focus();
}

fn execute_action(app: &tauri::AppHandle, action: TrayAction) {
    match action {
        TrayAction::ShowMain => screenshot::show_main_window(app),
        TrayAction::Capture => screenshot::start_capture(app),
        TrayAction::QuickOcr => screenshot::start_quick_ocr_capture(app),
        TrayAction::DelayedCapture => screenshot::start_delayed_capture(app, 3_000),
        TrayAction::OpenHistory => screenshot::open_screenshot_history(app),
        TrayAction::OpenClipboard => {
            screenshot::show_main_window(app);
            let _ = app.emit_to(
                "main",
                "navigate-main",
                serde_json::json!({ "page": "clipboard" }),
            );
        }
        TrayAction::OpenWidget => {
            screenshot::show_main_window(app);
            let _ = app.emit_to(
                "main",
                "navigate-main",
                serde_json::json!({ "page": "widget" }),
            );
        }
        TrayAction::PinRecent => screenshot::pin_recent_screenshot(app),
        TrayAction::ToggleLatestPin => screenshot::toggle_latest_pin(app),
        TrayAction::ToggleAllPins => screenshot::toggle_all_pins(app),
        TrayAction::RestorePinInteraction => screenshot::disable_all_pin_passthrough(app),
        TrayAction::CloseAllPins => screenshot::close_all_pins(app),
        TrayAction::ToggleMapping => {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let result = (|| {
                    let state = app.try_state::<crate::AppState>().ok_or("应用尚未初始化")?;
                    crate::key_mapping::toggle_from_tray(&app, &state)
                })();
                if let Err(error) = result {
                    tracing::error!(%error, "Tray mapping toggle failed");
                    screenshot::show_main_window(&app);
                    if let Err(emit_error) = app.emit("key-mapping-error", error) {
                        tracing::warn!(%emit_error);
                    }
                }
            });
        }
        TrayAction::Quit => app.exit(0),
    }
}

#[tauri::command]
pub fn get_tray_menu_state(app: tauri::AppHandle) -> TrayMenuState {
    TrayMenuState {
        mapping_enabled: read_mapping_enabled(&app),
    }
}

#[tauri::command]
pub fn run_tray_menu_action(app: tauri::AppHandle, action: String) -> Result<(), String> {
    let parsed = tray_action(&action).ok_or_else(|| format!("不支持的托盘操作：{action}"))?;
    hide_menu_window(&app);
    execute_action(&app, parsed);
    Ok(())
}

#[tauri::command]
pub fn hide_tray_menu(app: tauri::AppHandle) {
    hide_menu_window(&app);
}

pub fn setup(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(menu_window) = app.get_webview_window("tray_menu") {
        let app_handle = app.handle().clone();
        menu_window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Focused(false)) {
                hide_menu_window(&app_handle);
            }
        });
    }

    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))
        .ok()
        .or_else(|| app.default_window_icon().cloned())
        .ok_or("tauri.conf.json 未配置默认窗口图标")?;

    TrayIconBuilder::new()
        .icon(icon)
        .tooltip("DockMapper — 任务栏工具")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            {
                let app = tray.app_handle();
                match button {
                    MouseButton::Left => {
                        hide_menu_window(app);
                        if let Some(window) = app.get_webview_window("main") {
                            let visible = window.is_visible().unwrap_or(false);
                            let minimized = window.is_minimized().unwrap_or(false);
                            if should_hide_main_on_tray_click(visible, minimized) {
                                let _ = window.hide();
                            } else {
                                screenshot::show_main_window(app);
                            }
                        }
                    }
                    MouseButton::Right => {
                        toggle_tray_menu(app, position);
                    }
                    _ => {}
                }
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_all_screenshot_entries_without_an_about_action() {
        assert_eq!(tray_action("show"), Some(TrayAction::ShowMain));
        assert_eq!(tray_action("capture"), Some(TrayAction::Capture));
        assert_eq!(tray_action("quick_ocr"), Some(TrayAction::QuickOcr));
        assert_eq!(
            tray_action("delayed_capture"),
            Some(TrayAction::DelayedCapture)
        );
        assert_eq!(
            tray_action("screenshot_history"),
            Some(TrayAction::OpenHistory)
        );
        assert_eq!(
            tray_action("clipboard_history"),
            Some(TrayAction::OpenClipboard)
        );
        assert_eq!(
            tray_action("widget_settings"),
            Some(TrayAction::OpenWidget)
        );
        assert_eq!(tray_action("pin_recent"), Some(TrayAction::PinRecent));
        assert_eq!(
            tray_action("toggle_latest_pin"),
            Some(TrayAction::ToggleLatestPin)
        );
        assert_eq!(
            tray_action("toggle_all_pins"),
            Some(TrayAction::ToggleAllPins)
        );
        assert_eq!(
            tray_action("restore_pin_interaction"),
            Some(TrayAction::RestorePinInteraction)
        );
        assert_eq!(
            tray_action("close_all_pins"),
            Some(TrayAction::CloseAllPins)
        );
        assert_eq!(tray_action("about"), None);
        assert_eq!(
            tray_action("toggle_mapping"),
            Some(TrayAction::ToggleMapping)
        );
    }

    #[test]
    fn tray_menu_position_clamps_inside_monitor_work_area() {
        let (x, y) = calculate_tray_menu_position(1900, 1060, 288, 360, [0, 0, 1920, 1040]);
        assert_eq!(x, 1920 - 288 - 8);
        assert_eq!(y, 1040 - 360 - 8);
    }

    #[test]
    fn tray_left_click_hides_only_when_visible_and_not_minimized() {
        assert!(should_hide_main_on_tray_click(true, false));
        assert!(!should_hide_main_on_tray_click(true, true));
        assert!(!should_hide_main_on_tray_click(false, false));
        assert!(!should_hide_main_on_tray_click(false, true));
    }
}
