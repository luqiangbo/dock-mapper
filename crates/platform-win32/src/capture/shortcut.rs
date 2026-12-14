use crate::events::{AppEvent, EventBus};
use std::cell::RefCell;
use std::collections::HashSet;
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone)]
pub struct HotkeyBinding {
    pub id: i32,
    pub modifiers: HOT_KEY_MODIFIERS,
    pub key: u32,
    pub event: AppEvent,
}

struct FallbackHookState {
    bindings: Vec<HotkeyBinding>,
    events: EventBus,
    pressed_ids: HashSet<i32>,
}

thread_local! {
    static FALLBACK_HOOK_STATE: RefCell<Option<FallbackHookState>> = const { RefCell::new(None) };
}

fn is_vk_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}

/// 综合左右虚拟键读取当前系统修饰键掩码：
/// 兼容 Windows 注册表 `Scancode Map`（如 `左Alt → 左Ctrl` 触发 `VK_LCONTROL`）而不错误区分左右键。
fn current_modifier_mask() -> HOT_KEY_MODIFIERS {
    let ctrl = is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
    let alt = is_vk_down(VK_MENU) || is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU);
    let shift = is_vk_down(VK_SHIFT) || is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT);
    let win = is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN);
    build_modifier_mask(ctrl, alt, shift, win)
}

pub fn build_modifier_mask(ctrl: bool, alt: bool, shift: bool, win: bool) -> HOT_KEY_MODIFIERS {
    let mut mask = HOT_KEY_MODIFIERS(0);
    if ctrl {
        mask |= MOD_CONTROL;
    }
    if alt {
        mask |= MOD_ALT;
    }
    if shift {
        mask |= MOD_SHIFT;
    }
    if win {
        mask |= MOD_WIN;
    }
    mask
}

unsafe extern "system" fn fallback_ll_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = kb.vkCode;
        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        if is_down || is_up {
            let consumed = FALLBACK_HOOK_STATE.with(|slot| {
                let mut borrow = slot.borrow_mut();
                let Some(state) = borrow.as_mut() else {
                    return false;
                };
                if is_up {
                    let matching_ids: Vec<i32> = state
                        .bindings
                        .iter()
                        .filter(|b| b.key == vk)
                        .map(|b| b.id)
                        .collect();
                    for id in matching_ids {
                        state.pressed_ids.remove(&id);
                    }
                    return false;
                }
                let mods = current_modifier_mask();
                if let Some(binding) = state
                    .bindings
                    .iter()
                    .find(|b| b.key == vk && b.modifiers == mods)
                {
                    if state.pressed_ids.insert(binding.id) {
                        tracing::info!(
                            hotkey_id = binding.id,
                            vk,
                            mods = mods.0,
                            "低级键盘钩子兜底触发全局热键"
                        );
                        state.events.send(binding.event.clone());
                    }
                    return true;
                }
                false
            });
            if consumed {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn try_register_hotkey(binding: &HotkeyBinding) -> Result<bool, windows::core::Error> {
    unsafe {
        match RegisterHotKey(
            None,
            binding.id,
            binding.modifiers | MOD_NOREPEAT,
            binding.key,
        ) {
            Ok(()) => Ok(true),
            Err(first_err) => {
                // 部分虚拟键盘/远控环境可能拒绝 MOD_NOREPEAT，尝试去掉 MOD_NOREPEAT 重试一次。
                match RegisterHotKey(None, binding.id, binding.modifiers, binding.key) {
                    Ok(()) => Ok(false),
                    Err(_) => Err(first_err),
                }
            }
        }
    }
}

pub struct HotkeyService {
    thread: Option<std::thread::JoinHandle<()>>,
    tid: u32,
}

impl HotkeyService {
    pub fn start(bindings: Vec<HotkeyBinding>, events: EventBus) -> Result<Self, String> {
        let mut ids = HashSet::new();
        if bindings.iter().any(|b| b.id < 1 || !ids.insert(b.id)) {
            return Err("热键 ID 必须为不重复的正数".into());
        }
        let (ready, wait) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("dockmapper-hotkeys".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                let _queue_state = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let mut registered = Vec::new();
                for binding in &bindings {
                    if let Err(error) = try_register_hotkey(binding) {
                        for id in registered {
                            if let Err(e) = UnregisterHotKey(None, id) {
                                events.report("hotkey", e.to_string());
                            }
                        }
                        // 启动方退出时允许回复通道断开。
                        let _ = ready.send(Err(format!("热键 {} 注册失败：{error}", binding.id)));
                        return;
                    }
                    registered.push(binding.id);
                }
                // 启动方退出时允许回复通道断开。
                let _ = ready.send(Ok(GetCurrentThreadId()));
                loop {
                    let result = GetMessageW(&mut msg, None, 0, 0).0;
                    if result <= 0 {
                        if result < 0 {
                            events.report("hotkey", "读取热键消息失败");
                        }
                        break;
                    }
                    if msg.message == WM_HOTKEY {
                        if let Some(binding) = bindings.iter().find(|b| b.id == msg.wParam.0 as i32)
                        {
                            events.send(binding.event.clone());
                        }
                    }
                }
                for id in registered {
                    if let Err(e) = UnregisterHotKey(None, id) {
                        events.report("hotkey", e.to_string());
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match wait.recv().map_err(|_| "热键线程启动失败")? {
            Ok(tid) => Ok(Self {
                thread: Some(thread),
                tid,
            }),
            Err(error) => {
                if thread.join().is_err() {
                    tracing::error!("热键线程异常退出");
                }
                Err(error)
            }
        }
    }

    /// 宽容模式启动全局热键：
    /// 1. 优先通过 Win32 `RegisterHotKey`（含 `MOD_NOREPEAT` 及无 `MOD_NOREPEAT` 重试）注册；
    /// 2. 单个热键被其他软件占用时，自动在同线程启用 `WH_KEYBOARD_LL` 兜底监听（兼容 `左Alt → 左Ctrl` 映射），
    ///    同时返回冲突告警日志，确保 `Ctrl+1` 等核心热键不会因外部占用而完全失灵。
    pub fn start_lenient(
        bindings: Vec<HotkeyBinding>,
        events: EventBus,
    ) -> Result<(Self, Vec<(i32, String)>), String> {
        let mut ids = HashSet::new();
        if bindings.iter().any(|b| b.id < 1 || !ids.insert(b.id)) {
            return Err("热键 ID 必须为不重复的正数".into());
        }
        let (ready, wait) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("dockmapper-hotkeys".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                let _queue_state = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let mut registered = Vec::new();
                let mut fallback_bindings = Vec::new();
                let mut warnings = Vec::new();

                for binding in &bindings {
                    match try_register_hotkey(binding) {
                        Ok(with_norepeat) => {
                            tracing::info!(
                                hotkey_id = binding.id,
                                mods = binding.modifiers.0,
                                vk = binding.key,
                                with_norepeat,
                                "RegisterHotKey 注册成功"
                            );
                            registered.push(binding.id);
                        }
                        Err(error) => {
                            tracing::warn!(
                                hotkey_id = binding.id,
                                mods = binding.modifiers.0,
                                vk = binding.key,
                                %error,
                                "RegisterHotKey 注册冲突，将尝试低级键盘钩子兜底"
                            );
                            fallback_bindings.push((binding.clone(), error.to_string()));
                        }
                    }
                }

                let mut fallback_hook = None;
                if !fallback_bindings.is_empty() {
                    let fb_list: Vec<HotkeyBinding> =
                        fallback_bindings.iter().map(|(b, _)| b.clone()).collect();
                    FALLBACK_HOOK_STATE.with(|slot| {
                        *slot.borrow_mut() = Some(FallbackHookState {
                            bindings: fb_list,
                            events: events.clone(),
                            pressed_ids: HashSet::new(),
                        });
                    });
                    match SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(fallback_ll_keyboard_proc),
                        None,
                        0,
                    ) {
                        Ok(hook) => {
                            fallback_hook = Some(hook);
                            for (b, err_str) in &fallback_bindings {
                                warnings.push((
                                    b.id,
                                    format!(
                                        "热键 {} 被其他程序占用（{err_str}），已自动启用低级键盘钩子兜底",
                                        b.id
                                    ),
                                ));
                            }
                        }
                        Err(hook_err) => {
                            FALLBACK_HOOK_STATE.with(|slot| {
                                *slot.borrow_mut() = None;
                            });
                            for (b, err_str) in &fallback_bindings {
                                warnings.push((
                                    b.id,
                                    format!(
                                        "热键 {} 注册失败（{err_str}），兜底钩子也不可用（{hook_err}）",
                                        b.id
                                    ),
                                ));
                            }
                        }
                    }
                }

                // 启动方退出时允许回复通道断开。
                let _ = ready.send(Ok((GetCurrentThreadId(), warnings)));
                loop {
                    let result = GetMessageW(&mut msg, None, 0, 0).0;
                    if result <= 0 {
                        if result < 0 {
                            events.report("hotkey", "读取热键消息失败");
                        }
                        break;
                    }
                    if msg.message == WM_HOTKEY {
                        if let Some(binding) = bindings.iter().find(|b| b.id == msg.wParam.0 as i32)
                        {
                            tracing::info!(
                                hotkey_id = binding.id,
                                vk = binding.key,
                                mods = binding.modifiers.0,
                                "WM_HOTKEY 触发全局热键"
                            );
                            events.send(binding.event.clone());
                        }
                    }
                }
                if let Some(hook) = fallback_hook {
                    if let Err(e) = UnhookWindowsHookEx(hook) {
                        events.report("hotkey", format!("卸载热键兜底钩子失败：{e}"));
                    }
                    FALLBACK_HOOK_STATE.with(|slot| {
                        *slot.borrow_mut() = None;
                    });
                }
                for id in registered {
                    if let Err(e) = UnregisterHotKey(None, id) {
                        events.report("hotkey", e.to_string());
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match wait.recv().map_err(|_| "热键线程启动失败")? {
            Ok((tid, warnings)) => Ok((
                Self {
                    thread: Some(thread),
                    tid,
                },
                warnings,
            )),
            Err(error) => {
                if thread.join().is_err() {
                    tracing::error!("热键线程异常退出");
                }
                Err(error)
            }
        }
    }
}

impl Drop for HotkeyService {
    fn drop(&mut self) {
        if let Err(error) = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) } {
            tracing::error!(%error, "停止热键线程失败");
            return;
        }
        if self.thread.take().is_some_and(|t| t.join().is_err()) {
            tracing::error!("热键线程异常退出");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_mask_matches_ctrl_regardless_of_left_or_right_key() {
        // 物理左Alt经注册表 Scancode Map 映射为左Ctrl (VK_LCONTROL) 时，ctrl=true 应严格命中 MOD_CONTROL
        assert_eq!(build_modifier_mask(true, false, false, false), MOD_CONTROL);
        assert_eq!(
            build_modifier_mask(true, false, true, false),
            MOD_CONTROL | MOD_SHIFT
        );
        assert_eq!(build_modifier_mask(false, true, false, false), MOD_ALT);
        assert_eq!(build_modifier_mask(false, false, false, false), HOT_KEY_MODIFIERS(0));
    }
}
