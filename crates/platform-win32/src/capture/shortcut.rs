use crate::events::{AppEvent, EventBus};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::Duration,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone)]
pub struct HotkeyBinding {
    pub id: i32,
    pub modifiers: HOT_KEY_MODIFIERS,
    pub key: u32,
    pub event: AppEvent,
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

const APPLY: u32 = WM_APP + 1;
const STOP: u32 = WM_APP + 2;
const WAIT: Duration = Duration::from_secs(3);
type Warnings = Vec<(i32, String)>;
type Update = (Vec<HotkeyBinding>, mpsc::Sender<Warnings>);

// Windows 注册 ID 绑定物理组合键，交换动作不需要释放再抢占。
fn combo(b: &HotkeyBinding) -> i32 {
    ((b.modifiers.0 & 15) * 256 + b.key) as i32
}

fn apply(
    hwnd: HWND,
    active: &mut HashMap<i32, HotkeyBinding>,
    bindings: Vec<HotkeyBinding>,
) -> Warnings {
    let mut warnings = Vec::new();
    let mut next = HashMap::new();
    let mut failed = HashSet::new();
    for b in bindings {
        let key = combo(&b);
        if next.contains_key(&key) {
            warnings.push((b.id, format!("热键 {} 与其他操作重复", b.id)));
            failed.insert(b.id);
            continue;
        }
        if !active.contains_key(&key) {
            if let Err(e) =
                unsafe { RegisterHotKey(Some(hwnd), key, b.modifiers | MOD_NOREPEAT, b.key) }
            {
                warnings.push((b.id, format!("热键 {} 注册失败（VK={}）：{e}", b.id, b.key)));
                failed.insert(b.id);
                continue;
            }
        }
        next.insert(key, b);
    }
    // 若旧键同时被另一动作申请，单项回退会导致原动作丢失，整批保留旧映射。
    if active
        .iter()
        .any(|(key, old)| failed.contains(&old.id) && next.contains_key(key))
    {
        for key in next.keys().filter(|key| !active.contains_key(key)) {
            if let Err(e) = unsafe { UnregisterHotKey(Some(hwnd), *key) } {
                warnings.push((0, format!("撤销热键注册失败：{e}")));
            }
        }
        warnings.push((0, "组合键交换冲突，保留原有快捷键".into()));
        return warnings;
    }
    for (&key, old) in active.iter() {
        if next.contains_key(&key) {
            continue;
        }
        if failed.contains(&old.id) {
            next.insert(key, old.clone());
        } else if let Err(e) = unsafe { UnregisterHotKey(Some(hwnd), key) } {
            warnings.push((old.id, format!("旧热键 {} 注销失败：{e}", old.id)));
        }
    }
    *active = next;
    warnings
}

pub struct HotkeyService {
    thread: Option<std::thread::JoinHandle<()>>,
    hwnd: isize,
    tx: mpsc::SyncSender<Update>,
    applied: Vec<(i32, i32)>,
}

impl HotkeyService {
    pub fn start(bindings: Vec<HotkeyBinding>, events: EventBus) -> Result<Self, String> {
        let (service, warnings) = Self::start_lenient(bindings, events)?;
        if let Some((_, err)) = warnings.into_iter().next() {
            return Err(err);
        }
        Ok(service)
    }

    pub fn start_lenient(
        bindings: Vec<HotkeyBinding>,
        events: EventBus,
    ) -> Result<(Self, Warnings), String> {
        let (ready, wait) = mpsc::sync_channel(0);
        let (tx, rx) = mpsc::sync_channel::<Update>(1);
        let thread = std::thread::Builder::new()
            .name("dockmapper-hotkeys".into())
            .spawn(move || unsafe {
                let hwnd = match CreateWindowExW(
                    Default::default(),
                    windows::core::w!("STATIC"),
                    None,
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        events.report("hotkey", e.to_string());
                        return;
                    }
                };
                let mut active = HashMap::new();
                let mut msg = MSG::default();
                if ready.send(hwnd.0 as isize).is_ok() {
                    loop {
                        let status = GetMessageW(&mut msg, None, 0, 0).0;
                        if status <= 0 {
                            if status < 0 {
                                events.report("hotkey", "热键消息循环异常");
                            }
                            break;
                        }
                        match msg.message {
                            STOP => break,
                            APPLY => {
                                if let Ok((bindings, reply)) = rx.try_recv() {
                                    let warnings = apply(hwnd, &mut active, bindings);
                                    if reply.send(warnings).is_err() {
                                        events.report("hotkey", "热键更新响应超时");
                                    }
                                }
                            }
                            WM_HOTKEY => {
                                if let Some(b) = active.get(&(msg.wParam.0 as i32)) {
                                    events.send(b.event.clone());
                                }
                            }
                            _ => {
                                DispatchMessageW(&msg);
                            }
                        }
                    }
                }
                for key in active.keys() {
                    if let Err(e) = UnregisterHotKey(Some(hwnd), *key) {
                        events.report("hotkey", e.to_string());
                    }
                }
                if let Err(e) = DestroyWindow(hwnd) {
                    events.report("hotkey", e.to_string());
                }
            })
            .map_err(|e| e.to_string())?;
        let hwnd = wait
            .recv_timeout(WAIT)
            .map_err(|e| format!("热键窗口启动失败：{e}"))?;
        let mut service = Self {
            thread: Some(thread),
            hwnd,
            tx,
            applied: Vec::new(),
        };
        let warnings = service.reconfigure(bindings)?;
        Ok((service, warnings))
    }

    fn post(&self, msg: u32) -> Result<(), String> {
        unsafe { PostMessageW(Some(HWND(self.hwnd as _)), msg, WPARAM(0), LPARAM(0)) }
            .map_err(|e| e.to_string())
    }
    pub fn reconfigure(&mut self, bindings: Vec<HotkeyBinding>) -> Result<Warnings, String> {
        let mut ids = HashSet::new();
        if bindings
            .iter()
            .any(|b| b.id < 1 || !ids.insert(b.id) || b.key > 255)
        {
            return Err("热键 ID 或键值无效".into());
        }
        let signature = bindings
            .iter()
            .map(|b| (b.id, combo(b)))
            .collect::<Vec<_>>();
        if self.applied == signature
            && !signature.is_empty()
            && self.thread.as_ref().is_some_and(|t| !t.is_finished())
        {
            return Ok(vec![]);
        }
        self.applied.clear();
        let (reply, rx) = mpsc::channel();
        self.tx
            .try_send((bindings, reply))
            .map_err(|e| e.to_string())?;
        self.post(APPLY)?;
        let warnings = rx
            .recv_timeout(WAIT)
            .map_err(|e| format!("热键更新失败：{e}"))?;
        if warnings.is_empty() {
            self.applied = signature;
        }
        Ok(warnings)
    }
}
impl Drop for HotkeyService {
    fn drop(&mut self) {
        if let Err(error) = self.post(STOP) {
            tracing::error!(%error,"停止热键线程失败");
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
        assert_eq!(
            build_modifier_mask(false, false, false, false),
            HOT_KEY_MODIFIERS(0)
        );
    }

    #[test]
    #[ignore = "需要独占测试用 Ctrl+Alt+Shift+F22..F24"]
    fn stress_rebind_swaps_and_external_conflict() {
        let key = |id, key| HotkeyBinding {
            id,
            key,
            modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT,
            event: if id == 1 {
                AppEvent::HotkeyScreenshot
            } else {
                AppEvent::HotkeyQuickPin
            },
        };
        let a = key(1, VK_F22.0 as u32);
        let b = key(2, VK_F23.0 as u32);
        let blocked = key(1, VK_F24.0 as u32);
        let owner = HotkeyService::start(vec![blocked.clone()], EventBus::default()).unwrap();
        let events = EventBus::default();
        let mut receiver = events.subscribe();
        let mut service = HotkeyService::start(vec![a.clone(), b.clone()], events).unwrap();
        let hwnd = service.hwnd;
        for i in 0..1000 {
            let mut pair = vec![a.clone(), b.clone()];
            if i % 2 == 1 {
                pair.swap(0, 1);
                pair[0].id = 1;
                pair[1].id = 2;
            }
            pair[0].event = AppEvent::HotkeyScreenshot;
            pair[1].event = AppEvent::HotkeyQuickPin;
            assert!(service.reconfigure(pair).unwrap().is_empty());
            assert_eq!(service.hwnd, hwnd);
        }
        assert_eq!(
            service
                .reconfigure(vec![blocked.clone(), key(2, a.key)])
                .unwrap()
                .len(),
            1
        );
        assert!(HotkeyService::start(vec![b.clone()], EventBus::default()).is_err());
        assert!(
            !service
                .reconfigure(vec![blocked.clone(), key(2, b.key)])
                .unwrap()
                .is_empty()
        );
        // 向测试消息窗投递，不模拟用户键盘输入。下一次配置回执作为消息处理屏障。
        for binding in [&b, &a] {
            unsafe {
                PostMessageW(
                    Some(HWND(hwnd as _)),
                    WM_HOTKEY,
                    WPARAM(combo(binding) as _),
                    LPARAM(0),
                )
            }
            .unwrap();
        }
        assert!(service.reconfigure(vec![a, b]).unwrap().is_empty());
        assert!(matches!(
            receiver.try_recv(),
            Ok(AppEvent::HotkeyScreenshot)
        ));
        assert!(matches!(receiver.try_recv(), Ok(AppEvent::HotkeyQuickPin)));
        drop(owner);
        assert!(service.reconfigure(vec![blocked]).unwrap().is_empty());
    }
}
