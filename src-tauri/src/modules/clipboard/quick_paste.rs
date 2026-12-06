use super::{copy_clipboard_item, ClipboardRuntime};
use crate::core::db::Database;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow},
    },
};

const QUICK_PASTE_LABEL: &str = "quick-paste";
const QUICK_PASTE_OPENED_EVENT: &str = "quick-paste-opened";
const PASTE_FOCUS_POLL_ATTEMPTS: usize = 12;
const PASTE_FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(15);

#[derive(Default)]
pub struct QuickPaste {
    target: Mutex<Option<(isize, u32)>>,
    registered: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
}

fn foreground() -> Option<(isize, u32)> {
    let mut pid = 0;
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    (pid != 0).then_some((hwnd.0 as isize, pid))
}

fn any_modifier_pressed() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
}

fn open(app: &AppHandle, target: Option<(isize, u32)>) -> Result<(), String> {
    let existing = app.get_webview_window(QUICK_PASTE_LABEL);
    let popup = existing
        .as_ref()
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize);

    // Pressing the shortcut again while the popup is focused toggles it closed.
    if let (Some(window), Some(popup_hwnd)) = (&existing, popup) {
        if target.map(|(hwnd, _)| hwnd) == Some(popup_hwnd) {
            return window.close().map_err(|e| e.to_string());
        }
    }

    if popup.is_none() || target.map(|(hwnd, _)| hwnd) != popup {
        *app.state::<QuickPaste>()
            .target
            .lock()
            .map_err(|_| "粘贴目标状态不可用")? = target;
    }

    if let Some(window) = existing {
        let _ = window.show();
        window.set_focus().map_err(|e| e.to_string())?;
        let _ = window.emit(QUICK_PASTE_OPENED_EVENT, ());
        return Ok(());
    }

    WebviewWindowBuilder::new(
        app,
        QUICK_PASTE_LABEL,
        WebviewUrl::App("quick-paste.html".into()),
    )
    .title("快速粘贴")
    .inner_size(460.0, 400.0)
    .center()
    .decorations(false)
    .resizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(true)
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn bind(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let state = app.state::<QuickPaste>();
    let mut registered = state.registered.lock().map_err(|_| "快捷键状态不可用")?;
    if registered.as_deref() == Some(shortcut) {
        return Ok(());
    }
    if shortcut.is_empty() || app.global_shortcut().is_registered(shortcut) {
        return Err(format!("快速粘贴快捷键 {shortcut} 为空或已被占用"));
    }
    app.global_shortcut()
        .on_shortcut(shortcut, |app, _, event| {
            if event.state() == ShortcutState::Pressed {
                let target = foreground();
                let app = app.clone();
                std::thread::spawn(move || {
                    if let Err(err) = open(&app, target) {
                        tracing::error!("打开快速粘贴浮窗失败：{err}");
                        *app.state::<QuickPaste>()
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(err);
                    }
                });
            }
        })
        .map_err(|e| format!("注册快速粘贴快捷键 {shortcut} 失败：{e}"))?;
    if let Some(previous) = registered.as_ref() {
        if let Err(e) = app.global_shortcut().unregister(previous.as_str()) {
            let _ = app.global_shortcut().unregister(shortcut);
            return Err(format!("注销旧快捷键失败：{e}"));
        }
    }
    *registered = Some(shortcut.to_owned());
    *state.error.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

pub fn initialize(app: &AppHandle, shortcut: &str) {
    if let Err(error) = bind(app, shortcut) {
        *app.state::<QuickPaste>()
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(error);
    }
}

#[tauri::command]
pub fn quick_paste_status(state: State<'_, QuickPaste>) -> Option<String> {
    state
        .error
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn paste_to((raw, pid): (isize, u32)) -> bool {
    let target = HWND(raw as *mut _);
    let mut current_pid = 0;
    unsafe {
        GetWindowThreadProcessId(target, Some(&mut current_pid));
        if current_pid != pid || !SetForegroundWindow(target).as_bool() {
            return false;
        }
    }

    // Give Windows a short window to transfer focus and let the user release any modifier key.
    let mut ready = false;
    for _ in 0..PASTE_FOCUS_POLL_ATTEMPTS {
        if foreground() == Some((raw, pid)) && !any_modifier_pressed() {
            ready = true;
            break;
        }
        std::thread::sleep(PASTE_FOCUS_POLL_INTERVAL);
    }
    if !ready {
        return false;
    }

    let inputs = [
        (VK_CONTROL, false),
        (VK_V, false),
        (VK_V, true),
        (VK_CONTROL, true),
    ]
    .map(|(key, up)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    });
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

#[tauri::command]
pub async fn quick_paste_item(
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    state: State<'_, QuickPaste>,
    id: String,
) -> Result<bool, String> {
    let target = *state.target.lock().map_err(|_| "读取粘贴目标失败")?;
    if !copy_clipboard_item(db, runtime, id).await? {
        return Err("剪贴板未接受记录".into());
    }
    let Some(target) = target else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || paste_to(target))
        .await
        .map_err(|error| format!("自动粘贴执行失败：{error}"))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    fn copy_then_paste(
        copy: impl FnOnce() -> Result<bool, String>,
        target: Option<(isize, u32)>,
        paste: impl FnOnce((isize, u32)) -> bool,
    ) -> Result<bool, String> {
        if !copy()? {
            return Err("剪贴板未接受记录".into());
        }
        Ok(target.is_some_and(paste))
    }

    #[test]
    fn failed_focus_preserves_completed_copy_for_manual_paste() {
        let copied = Cell::new(false);
        let result = copy_then_paste(
            || {
                copied.set(true);
                Ok(true)
            },
            Some((1, 2)),
            |_| {
                assert!(copied.get());
                false
            },
        )
        .unwrap();
        assert!(!result);
        assert!(copied.get());
    }

    #[test]
    fn failed_copy_never_sends_a_paste_to_the_target() {
        let result = copy_then_paste(
            || Err("剪贴板被占用".into()),
            Some((1, 2)),
            |_| panic!("意外粘贴"),
        );
        assert_eq!(result.unwrap_err(), "剪贴板被占用");
    }
}
