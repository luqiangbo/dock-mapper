use crate::events::{AppEvent, EventBus};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::{cell::RefCell, mem::size_of, thread::JoinHandle};
use windows::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HRESULT, w},
};
const TRAY_MESSAGE: u32 = WM_APP + 72;
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
thread_local! { static EVENTS: RefCell<Option<EventBus>> = const { RefCell::new(None) }; }

/// Show a non-blocking Windows tray balloon notification when the main window is hidden.
pub fn show_balloon(title: &str, body: &str, is_error: bool) -> bool {
    let raw = TRAY_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return false;
    }
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(raw as *mut _),
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: if is_error { NIIF_ERROR } else { NIIF_WARNING },
        ..Default::default()
    };
    let title_cap = data.szInfoTitle.len().saturating_sub(1);
    for (dst, ch) in data
        .szInfoTitle
        .iter_mut()
        .take(title_cap)
        .zip(title.encode_utf16())
    {
        *dst = ch;
    }
    let body_cap = data.szInfo.len().saturating_sub(1);
    for (dst, ch) in data
        .szInfo
        .iter_mut()
        .take(body_cap)
        .zip(body.encode_utf16())
    {
        *dst = ch;
    }
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
}
pub struct TrayService {
    tid: u32,
    thread: Option<JoinHandle<()>>,
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == TRAY_MESSAGE {
        EVENTS.with(|slot| {
            if let Some(events) = slot.borrow().as_ref() {
                match lparam.0 as u32 {
                    WM_LBUTTONUP => events.send(AppEvent::TrayToggleMainWindow),
                    WM_RBUTTONUP => {
                        let mut point = POINT::default();
                        match unsafe { GetCursorPos(&mut point) } {
                            Ok(()) => events.send(AppEvent::TrayMenuRequested {
                                screen_x: point.x,
                                screen_y: point.y,
                            }),
                            Err(e) => events.report("tray", e.to_string()),
                        }
                    }
                    _ => {}
                }
            }
        });
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
impl TrayService {
    pub fn start(events: EventBus) -> Result<Self, String> {
        let (ready, wait) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("dockmapper-tray".into())
            .spawn(move || unsafe {
                EVENTS.with(|slot| *slot.borrow_mut() = Some(events.clone()));
                let result = (|| -> Result<(HWND, NOTIFYICONDATAW, bool), String> {
                    let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
                    let class = WNDCLASSW {
                        hInstance: instance.into(),
                        lpszClassName: w!("DockMapperTray"),
                        lpfnWndProc: Some(window_proc),
                        ..Default::default()
                    };
                    if RegisterClassW(&class) == 0
                        && windows::core::Error::from_thread().code()
                            != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS.0)
                    {
                        return Err("注册托盘消息窗口失败".into());
                    }
                    let hwnd = CreateWindowExW(
                        Default::default(),
                        class.lpszClassName,
                        w!("DockMapper"),
                        Default::default(),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        Some(instance.into()),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    let mut data = NOTIFYICONDATAW {
                        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: 1,
                        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                        uCallbackMessage: TRAY_MESSAGE,
                        ..Default::default()
                    };
                    let (icon, owns_icon) = match crate::window_style::create_embedded_small_icon() {
                        Ok(icon) => (icon, true),
                        Err(err) => {
                            tracing::warn!("从内嵌 ICO 构造托盘图标失败，回退系统默认图标：{err}");
                            match LoadIconW(None, IDI_APPLICATION) {
                                Ok(icon) => (icon, false),
                                Err(e) => {
                                    if let Err(e) = DestroyWindow(hwnd) {
                                        events.report("tray", e.to_string());
                                    }
                                    return Err(e.to_string());
                                }
                            }
                        }
                    };
                    data.hIcon = icon;
                    for (target, ch) in data.szTip.iter_mut().zip("DockMapper".encode_utf16()) {
                        *target = ch;
                    }
                    if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                        if owns_icon {
                            let _ = DestroyIcon(icon);
                        }
                        if let Err(e) = DestroyWindow(hwnd) {
                            events.report("tray", e.to_string());
                        }
                        return Err("创建系统托盘图标失败".into());
                    }
                    TRAY_HWND.store(hwnd.0 as isize, Ordering::Release);
                    Ok((hwnd, data, owns_icon))
                })();
                let (hwnd, data, owns_icon) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        // 启动方退出时允许回复通道断开。
                        // 接收方已取消或退出时，允许丢弃通道通知。
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let mut msg = MSG::default();
                let _queue_state = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                // 启动方退出时允许回复通道断开。
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = ready.send(Ok(GetCurrentThreadId()));
                loop {
                    let code = GetMessageW(&mut msg, None, 0, 0).0;
                    if code <= 0 {
                        if code < 0 {
                            events.report("tray", "读取托盘消息失败");
                        }
                        break;
                    }
                    let _translated = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                TRAY_HWND.store(0, Ordering::Release);
                if !Shell_NotifyIconW(NIM_DELETE, &data).as_bool() {
                    events.report("tray", "移除系统托盘图标失败");
                }
                if owns_icon && !data.hIcon.is_invalid() {
                    let _ = DestroyIcon(data.hIcon);
                }
                if let Err(e) = DestroyWindow(hwnd) {
                    events.report("tray", e.to_string());
                }
            })
            .map_err(|e| e.to_string())?;
        match wait.recv().map_err(|_| "托盘线程启动失败")? {
            Ok(tid) => Ok(Self {
                tid,
                thread: Some(thread),
            }),
            Err(error) => {
                if thread.join().is_err() {
                    tracing::error!("托盘线程异常退出");
                }
                Err(error)
            }
        }
    }
}
impl Drop for TrayService {
    fn drop(&mut self) {
        if let Err(error) = unsafe { PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0)) } {
            tracing::error!(%error,"停止托盘线程失败");
            return;
        }
        if self.thread.take().is_some_and(|t| t.join().is_err()) {
            tracing::error!("托盘线程异常退出");
        }
    }
}
