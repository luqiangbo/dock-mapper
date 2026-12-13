use crate::events::{AppEvent, EventBus};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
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
pub struct HotkeyService {
    thread: Option<std::thread::JoinHandle<()>>,
    tid: u32,
}
impl HotkeyService {
    pub fn start(bindings: Vec<HotkeyBinding>, events: EventBus) -> Result<Self, String> {
        let mut ids = std::collections::HashSet::new();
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
                    if let Err(error) = RegisterHotKey(
                        None,
                        binding.id,
                        binding.modifiers | MOD_NOREPEAT,
                        binding.key,
                    ) {
                        for id in registered {
                            if let Err(e) = UnregisterHotKey(None, id) {
                                events.report("hotkey", e.to_string());
                            }
                        }
                        // 启动方退出时允许回复通道断开。
                        // 接收方已取消或退出时，允许丢弃通道通知。
                        let _ = ready.send(Err(format!("热键 {} 注册失败：{error}", binding.id)));
                        return;
                    }
                    registered.push(binding.id);
                }
                // 启动方退出时允许回复通道断开。
                // 接收方已取消或退出时，允许丢弃通道通知。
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

    /// 宽容模式启动全局热键：单个热键与外部软件冲突时记录警告并继续注册其余热键。
    pub fn start_lenient(
        bindings: Vec<HotkeyBinding>,
        events: EventBus,
    ) -> Result<(Self, Vec<(i32, String)>), String> {
        let mut ids = std::collections::HashSet::new();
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
                let mut failed = Vec::new();
                for binding in &bindings {
                    match RegisterHotKey(
                        None,
                        binding.id,
                        binding.modifiers | MOD_NOREPEAT,
                        binding.key,
                    ) {
                        Ok(()) => registered.push(binding.id),
                        Err(error) => {
                            failed.push((binding.id, format!("热键 {} 注册失败：{error}", binding.id)));
                        }
                    }
                }
                // 启动方退出时允许回复通道断开。
                let _ = ready.send(Ok((GetCurrentThreadId(), failed)));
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
            Ok((tid, failed)) => Ok((
                Self {
                    thread: Some(thread),
                    tid,
                },
                failed,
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
