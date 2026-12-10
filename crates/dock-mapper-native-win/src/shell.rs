//! Windows native shell utilities replacing Tauri plugins:
//! - Single-instance Named Mutex + WM_COPYDATA wakeup
//! - Global hotkeys (`global-hotkey`)
//! - Registry autostart (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
//! - Signed updater (`reqwest` + `minisign-verify`, compatible with `latest.json`)
//! - Quick-paste foreground restoration + simulated Ctrl+V

use dock_mapper_core::events::{DomainEvent, EventBus, PageKey, UiCommand};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

static HOTKEY_STATUS: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

fn hotkey_status_store() -> &'static Mutex<HashMap<String, bool>> {
    HOTKEY_STATUS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns `Some(true)` if the global hotkey is currently registered with Win32,
/// `Some(false)` if registration failed (conflict/occupied), or `None` if not tracked.
pub fn is_hotkey_registered(shortcut: &str) -> Option<bool> {
    let key = shortcut.trim().to_ascii_lowercase();
    hotkey_status_store().lock().ok()?.get(&key).copied()
}
use std::thread;
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetForegroundWindow, GetMessageW, IsWindow, PostMessageW,
    PostThreadMessageW, SetForegroundWindow, ShowWindow, TranslateMessage, MSG, SW_RESTORE,
    SW_SHOWNORMAL, WM_APP, WM_QUIT,
};

const SINGLE_INSTANCE_MUTEX: &str = "Local\\DockMapper.SingleInstance.V2";
const RUN_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "DockMapper";
pub const UPDATE_ENDPOINT: &str =
    "https://github.com/luqiangbo/dock-mapper/releases/latest/download/latest.json";
pub const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDkxREE1RUJDNEY2MDM0NjkKUldScE5HQlB2Rjdha1dyUHczeTdDbTQzUEJ3MnVnZ25NSmhFU0RtRU9YL0Zla1ZjeUNGSHNXMmQK";

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Returns `Ok(Some(guard))` if this is the primary instance,
    /// or `Ok(None)` if another instance is already running (after attempting to focus it).
    pub fn acquire() -> Result<Option<Self>, String> {
        unsafe {
            let name = HSTRING::from(SINGLE_INSTANCE_MUTEX);
            let handle = CreateMutexW(None, false, &name)
                .map_err(|e| format!("创建单实例互斥锁失败：{e}"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                // Wake up resident tray host so main window opens even when closed to tray
                let host_class = HSTRING::from(crate::tray_card_menu::TRAY_HOST_CLASS);
                if let Ok(host_hwnd) = FindWindowW(&host_class, None) {
                    if !host_hwnd.0.is_null() {
                        let _ = PostMessageW(
                            Some(host_hwnd),
                            crate::tray_card_menu::WM_WAKEUP_MAIN,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
                // Also bring existing DockMapper main window forward immediately if visible
                let title = HSTRING::from("DockMapper - 配置中心");
                if let Ok(hwnd) = FindWindowW(None, &title) {
                    if !hwnd.0.is_null() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                        let _ = SetForegroundWindow(hwnd);
                    }
                }
                return Ok(None);
            }
            Ok(Some(Self { handle }))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let subkey = HSTRING::from(RUN_REG_PATH);
        let value = HSTRING::from(RUN_VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let exists = RegQueryValueExW(hkey, PCWSTR(value.as_ptr()), None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    unsafe {
        let subkey = HSTRING::from(RUN_REG_PATH);
        let value = HSTRING::from(RUN_VALUE_NAME);
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_WRITE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("打开开机自启注册表失败：{e}"))?;

        let result = if enabled {
            let exe = std::env::current_exe().map_err(|e| format!("读取程序路径失败：{e}"))?;
            let cmd = format!("\"{}\" --autostart", exe.display());
            let mut wide: Vec<u16> = cmd.encode_utf16().collect();
            wide.push(0);
            let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
            RegSetValueExW(hkey, PCWSTR(value.as_ptr()), Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("写入开机自启失败：{e}"))
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(value.as_ptr()));
            Ok(())
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    unsafe {
        let verb = HSTRING::from("open");
        let target = HSTRING::from(url);
        let res = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            return Err(format!("打开链接失败：{url}"));
        }
        Ok(())
    }
}

pub fn current_foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn paste_into_window(target_hwnd: isize) -> Result<(), String> {
    if target_hwnd == 0 {
        return Err("未检测到原活动窗口，内容已复制到剪贴板，请手动按 Ctrl+V 粘贴".into());
    }
    let hwnd = HWND(target_hwnd as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err("目标窗口已关闭，内容已复制到剪贴板，请手动按 Ctrl+V 粘贴".into());
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            return Err("无法切回目标窗口（可能被系统或权限限制），内容已复制到剪贴板，请手动按 Ctrl+V 粘贴".into());
        }
    }
    thread::sleep(Duration::from_millis(60));
    unsafe {
        let make = |vk: u16, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                    dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                    ..Default::default()
                },
            },
        };
        let inputs = [
            make(VK_CONTROL.0, false),
            make(VK_V.0, false),
            make(VK_V.0, true),
            make(VK_CONTROL.0, true),
        ];
        let sent = SendInput(&inputs, size_of::<INPUT>() as i32);
        if sent != inputs.len() as u32 {
            return Err("系统阻止了自动粘贴（目标窗口可能为管理员权限），内容已复制到剪贴板，请手动按 Ctrl+V 粘贴".into());
        }
    }
    Ok(())
}

pub fn parse_hotkey(shortcut: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut key_code: Option<Code> = None;
    for raw in shortcut.split('+') {
        let part = raw.trim().to_ascii_lowercase();
        match part.as_str() {
            "ctrl" | "control" | "commandorcontrol" => mods |= Modifiers::CONTROL,
            "alt" | "option" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "super" | "win" | "meta" => mods |= Modifiers::META,
            "a" => key_code = Some(Code::KeyA),
            "b" => key_code = Some(Code::KeyB),
            "c" => key_code = Some(Code::KeyC),
            "d" => key_code = Some(Code::KeyD),
            "e" => key_code = Some(Code::KeyE),
            "f" => key_code = Some(Code::KeyF),
            "g" => key_code = Some(Code::KeyG),
            "h" => key_code = Some(Code::KeyH),
            "i" => key_code = Some(Code::KeyI),
            "j" => key_code = Some(Code::KeyJ),
            "k" => key_code = Some(Code::KeyK),
            "l" => key_code = Some(Code::KeyL),
            "m" => key_code = Some(Code::KeyM),
            "n" => key_code = Some(Code::KeyN),
            "o" => key_code = Some(Code::KeyO),
            "p" => key_code = Some(Code::KeyP),
            "q" => key_code = Some(Code::KeyQ),
            "r" => key_code = Some(Code::KeyR),
            "s" => key_code = Some(Code::KeyS),
            "t" => key_code = Some(Code::KeyT),
            "u" => key_code = Some(Code::KeyU),
            "v" => key_code = Some(Code::KeyV),
            "w" => key_code = Some(Code::KeyW),
            "x" => key_code = Some(Code::KeyX),
            "y" => key_code = Some(Code::KeyY),
            "z" => key_code = Some(Code::KeyZ),
            "0" | "digit0" => key_code = Some(Code::Digit0),
            "1" | "digit1" => key_code = Some(Code::Digit1),
            "2" | "digit2" => key_code = Some(Code::Digit2),
            "3" | "digit3" => key_code = Some(Code::Digit3),
            "4" | "digit4" => key_code = Some(Code::Digit4),
            "5" | "digit5" => key_code = Some(Code::Digit5),
            "6" | "digit6" => key_code = Some(Code::Digit6),
            "7" | "digit7" => key_code = Some(Code::Digit7),
            "8" | "digit8" => key_code = Some(Code::Digit8),
            "9" | "digit9" => key_code = Some(Code::Digit9),
            "f1" => key_code = Some(Code::F1),
            "f2" => key_code = Some(Code::F2),
            "f3" => key_code = Some(Code::F3),
            "f4" => key_code = Some(Code::F4),
            "f5" => key_code = Some(Code::F5),
            "f6" => key_code = Some(Code::F6),
            "f7" => key_code = Some(Code::F7),
            "f8" => key_code = Some(Code::F8),
            "f9" => key_code = Some(Code::F9),
            "f10" => key_code = Some(Code::F10),
            "f11" => key_code = Some(Code::F11),
            "f12" => key_code = Some(Code::F12),
            "printscreen" => key_code = Some(Code::PrintScreen),
            _ => return None,
        }
    }
    let code = key_code?;
    Some(HotKey::new((!mods.is_empty()).then_some(mods), code))
}

#[derive(Clone, Debug, Default)]
pub struct HotkeyBindings {
    pub capture: String,
    pub quick_ocr: String,
    pub quick_paste: String,
    pub pin_recent: String,
    pub toggle_pin: String,
    pub history: String,
    pub save_path: String,
    pub ocr_markdown: String,
}

const WM_REBIND_HOTKEYS: u32 = WM_APP + 41;

#[derive(Clone)]
pub struct HotkeyRuntime {
    thread_id: u32,
    pending: Arc<Mutex<HotkeyBindings>>,
}

impl HotkeyRuntime {
    pub fn rebind(&self, bindings: HotkeyBindings) {
        if let Ok(mut g) = self.pending.lock() {
            *g = bindings;
        }
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_REBIND_HOTKEYS, WPARAM(0), LPARAM(0));
        }
    }

    pub fn shutdown(&self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

fn apply_hotkey_bindings(
    manager: &GlobalHotKeyManager,
    registered: &mut Vec<HotKey>,
    map: &Arc<Mutex<HashMap<u32, UiCommand>>>,
    bindings: &HotkeyBindings,
) {
    for hk in registered.drain(..) {
        let _ = manager.unregister(hk);
    }
    let mut next_map = HashMap::new();
    let mut next_status: HashMap<String, bool> = HashMap::new();
    for (shortcut, cmd) in [
        (&bindings.capture, UiCommand::StartCapture),
        (&bindings.quick_ocr, UiCommand::StartQuickOcr),
        (&bindings.save_path, UiCommand::StartSavePathCapture),
        (&bindings.ocr_markdown, UiCommand::StartOcrMarkdown),
        (&bindings.quick_paste, UiCommand::ToggleQuickPaste),
        (
            &bindings.pin_recent,
            UiCommand::OpenTrayAction(dock_mapper_core::events::TrayAction::PinRecent),
        ),
        (
            &bindings.toggle_pin,
            UiCommand::OpenTrayAction(dock_mapper_core::events::TrayAction::ToggleAllPins),
        ),
        (
            &bindings.history,
            UiCommand::OpenTrayAction(dock_mapper_core::events::TrayAction::OpenHistory),
        ),
    ] {
        if shortcut.trim().is_empty() {
            continue;
        }
        let key = shortcut.trim().to_ascii_lowercase();
        if let Some(hk) = parse_hotkey(shortcut) {
            if manager.register(hk).is_ok() {
                next_map.insert(hk.id(), cmd);
                registered.push(hk);
                next_status.insert(key, true);
            } else {
                tracing::warn!(%shortcut, "全局快捷键已被占用，跳过注册");
                next_status.insert(key, false);
            }
        } else {
            next_status.insert(key, false);
        }
    }
    if let Ok(mut st) = hotkey_status_store().lock() {
        *st = next_status;
    }
    if let Ok(mut g) = map.lock() {
        *g = next_map;
    }
}

pub fn start_hotkeys(events: EventBus, bindings: HotkeyBindings) -> Result<HotkeyRuntime, String> {
    let pending = Arc::new(Mutex::new(bindings.clone()));
    let map: Arc<Mutex<HashMap<u32, UiCommand>>> = Arc::new(Mutex::new(HashMap::new()));
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u32, String>>(1);

    let pending_host = pending.clone();
    let map_host = map.clone();
    thread::Builder::new()
        .name("dockmapper-hotkey-host".into())
        .spawn(move || {
            let tid = unsafe { GetCurrentThreadId() };
            let manager = match GlobalHotKeyManager::new() {
                Ok(m) => m,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("初始化全局快捷键失败：{e}")));
                    return;
                }
            };
            let mut registered = Vec::new();
            if let Ok(initial) = pending_host.lock().map(|g| g.clone()) {
                apply_hotkey_bindings(&manager, &mut registered, &map_host, &initial);
            }
            let _ = ready_tx.send(Ok(tid));

            let mut msg = MSG::default();
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_REBIND_HOTKEYS {
                        if let Ok(next) = pending_host.lock().map(|g| g.clone()) {
                            apply_hotkey_bindings(&manager, &mut registered, &map_host, &next);
                        }
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            for hk in registered.drain(..) {
                let _ = manager.unregister(hk);
            }
        })
        .map_err(|e| format!("启动快捷键宿主线程失败：{e}"))?;

    let thread_id = ready_rx
        .recv()
        .map_err(|_| "快捷键宿主线程异常退出".to_string())??;

    let receiver = GlobalHotKeyEvent::receiver().clone();
    thread::Builder::new()
        .name("dockmapper-hotkeys".into())
        .spawn(move || {
            while let Ok(ev) = receiver.recv() {
                if ev.state == HotKeyState::Pressed {
                    let cmd = map.lock().ok().and_then(|g| g.get(&ev.id).cloned());
                    if let Some(cmd) = cmd {
                        events.publish(DomainEvent::UiCommand(cmd));
                    }
                }
            }
        })
        .map_err(|e| format!("启动快捷键监听线程失败：{e}"))?;

    Ok(HotkeyRuntime { thread_id, pending })
}

#[derive(Clone, Debug, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub notes: Option<String>,
    pub platforms: HashMap<String, UpdatePlatformAsset>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct UpdatePlatformAsset {
    pub url: String,
    pub signature: String,
}

/// Semantic version comparison (`latest > current`), ignoring leading `v` and optional prerelease suffix.
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |raw: &str| -> Option<(u64, u64, u64)> {
        let core = raw.trim().trim_start_matches(['v', 'V']);
        let main = core.split(['-', '+']).next()?;
        let mut parts = main.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        Some((major, minor, patch))
    };
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub async fn check_for_updates(current_version: &str) -> Result<Option<UpdateManifest>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("DockMapper-Updater/2.0")
        .build()
        .map_err(|e| format!("初始化更新客户端失败：{e}"))?;
    let manifest: UpdateManifest = client
        .get(UPDATE_ENDPOINT)
        .send()
        .await
        .map_err(|e| format!("检查更新失败：{e}"))?
        .error_for_status()
        .map_err(|e| format!("更新服务响应异常：{e}"))?
        .json()
        .await
        .map_err(|e| format!("解析更新清单失败：{e}"))?;
    if !is_newer_version(&manifest.version, current_version) {
        return Ok(None);
    }
    Ok(Some(manifest))
}

pub fn verify_update_signature(payload: &[u8], signature_b64: &str) -> Result<(), String> {
    let pk = minisign_verify::PublicKey::from_base64(UPDATE_PUBKEY)
        .map_err(|e| format!("解析更新公钥失败：{e}"))?;
    let sig = minisign_verify::Signature::decode(signature_b64)
        .map_err(|e| format!("解析更新签名失败：{e}"))?;
    pk.verify(payload, &sig, false)
        .map_err(|e| format!("安装包签名校验失败：{e}"))
}

/// Downloads the Windows x64 update asset, verifies its Minisign signature before writing to disk,
/// and returns the verified local file path. Never launches an unverified payload.
pub async fn download_and_verify_update(
    manifest: &UpdateManifest,
) -> Result<std::path::PathBuf, String> {
    let asset = manifest
        .platforms
        .get("windows-x86_64")
        .or_else(|| manifest.platforms.get("windows-x86_64-nsis"))
        .ok_or_else(|| "更新清单中未找到 Windows x64 安装包资产".to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("DockMapper-Updater/2.0")
        .build()
        .map_err(|e| format!("初始化下载客户端失败：{e}"))?;
    let bytes = client
        .get(&asset.url)
        .send()
        .await
        .map_err(|e| format!("下载更新安装包失败：{e}"))?
        .error_for_status()
        .map_err(|e| format!("下载服务响应异常：{e}"))?
        .bytes()
        .await
        .map_err(|e| format!("读取安装包数据失败：{e}"))?;
    verify_update_signature(&bytes, &asset.signature)?;

    let ext = if asset.url.to_ascii_lowercase().ends_with(".zip") {
        "zip"
    } else {
        "exe"
    };
    let clean_ver: String = manifest
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let dst = std::env::temp_dir().join(format!("DockMapper-update-{clean_ver}.{ext}"));
    let tmp = dst.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("写入更新包失败：{e}"))?;
    std::fs::rename(&tmp, &dst).map_err(|e| format!("提交更新包失败：{e}"))?;
    Ok(dst)
}

pub fn open_main_dashboard(events: &EventBus) {
    events.publish(DomainEvent::UiCommand(UiCommand::ShowMain {
        page: Some(PageKey::Dashboard),
        tab: None,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_rejects_older_and_equal_versions() {
        assert!(is_newer_version("v2.1.0", "2.0.0"));
        assert!(is_newer_version("2.0.1", "v2.0.0"));
        assert!(!is_newer_version("2.0.0", "2.0.0"));
        assert!(!is_newer_version("v1.9.9", "2.0.0"));
        assert!(!is_newer_version("invalid", "2.0.0"));
    }

    #[test]
    fn parses_standard_windows_shortcut_strings() {
        assert!(parse_hotkey("Ctrl+Shift+A").is_some());
        assert!(parse_hotkey("Alt+Q").is_some());
        assert!(parse_hotkey("Ctrl+Shift+V").is_some());
        assert!(parse_hotkey("F1").is_some());
        assert!(parse_hotkey("").is_none());
    }
}
