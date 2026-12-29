pub type ClipboardSink =
    Arc<dyn Fn(ClipboardContent) -> Result<Option<String>, String> + Send + Sync>;
use super::config::ClipboardConfig;
use crate::events::{AppEvent, ClipboardContent, EventBus};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::DataExchange::{
            AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            HWND_MESSAGE, MSG, PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage,
            WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WNDCLASSW,
        },
    },
    core::w,
};

struct ListenerContext {
    app: EventBus,
    capture: ClipboardSink,
    config: Arc<Mutex<ClipboardConfig>>,
    self_seq: Arc<AtomicU32>,
    last_seen_seq: AtomicU32,
}

static ACTIVE_CTX: Mutex<Option<Arc<ListenerContext>>> = Mutex::new(None);

pub struct ClipboardListener {
    hwnd: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl ClipboardListener {
    pub fn start(
        app: EventBus,
        capture: ClipboardSink,
        config: Arc<Mutex<ClipboardConfig>>,
        self_seq: Arc<AtomicU32>,
    ) -> Result<Self, String> {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let initial_seq = unsafe { GetClipboardSequenceNumber() };
        let ctx = Arc::new(ListenerContext {
            app,
            capture,
            config,
            self_seq,
            last_seen_seq: AtomicU32::new(initial_seq),
        });
        {
            let mut active = ACTIVE_CTX.lock().map_err(|_| "剪贴板监听状态锁损坏")?;
            if active.is_some() {
                return Err("剪贴板监听已启动".into());
            }
            *active = Some(ctx);
        }
        let (ready, wait) = std::sync::mpsc::sync_channel(1);

        let hwnd_clone = hwnd.clone();
        let stopped_clone = stopped.clone();
        let handle = thread::Builder::new()
            .name("dockmapper-clipboard-listener".into())
            .spawn(move || {
                run_message_loop(hwnd_clone, stopped_clone, ready);
            })
            .map_err(|error| {
                *ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()) = None;
                format!("启动剪贴板线程失败：{error}")
            })?;
        if let Err(error) = wait.recv().map_err(|_| "剪贴板线程启动中断")? {
            if let Err(error) = handle.join() {
                tracing::error!(?error, "剪贴板线程异常退出");
            }
            *ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return Err(error);
        }
        Ok(Self {
            hwnd,
            stopped,
            handle: Mutex::new(Some(handle)),
        })
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                if let Err(error) =
                    PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0))
                {
                    tracing::warn!(?error, "PostMessageW failed");
                }
            }
        }
        *ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(handle) = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            if let Err(error) = handle.join() {
                tracing::warn!(?error, "join failed");
            }
        }
    }
}

pub fn current_clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn run_message_loop(
    hwnd_slot: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
    ready: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    unsafe {
        let class_name = w!("DockMapperClipboardListener");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0
            && windows::core::Error::from_thread().code()
                != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS.to_hresult()
        {
            if ready.send(Err("注册剪贴板消息窗口失败".into())).is_err() {
                tracing::debug!("剪贴板启动方已退出");
            }
            return;
        }

        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            class_name,
            w!("DockMapperClipboard"),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            if ready
                .send(Err("创建剪贴板监听消息窗口失败".into()))
                .is_err()
            {
                tracing::debug!("剪贴板启动方已退出");
            }
            return;
        };

        if AddClipboardFormatListener(hwnd).is_err() {
            if ready
                .send(Err("注册 Windows 剪贴板监听失败".into()))
                .is_err()
            {
                tracing::debug!("剪贴板启动方已退出");
            }
            if let Err(error) = DestroyWindow(hwnd) {
                tracing::warn!(?error, "DestroyWindow failed");
            }
            return;
        }
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
        if ready.send(Ok(())).is_err() {
            tracing::debug!("剪贴板启动方已退出");
            stopped.store(true, Ordering::Release);
        }
        if stopped.load(Ordering::Acquire) {
            if let Err(error) = RemoveClipboardFormatListener(hwnd) {
                tracing::warn!(?error, "RemoveClipboardFormatListener failed");
            }
            if let Err(error) = DestroyWindow(hwnd) {
                tracing::warn!(?error, "DestroyWindow failed");
            }
            hwnd_slot.store(0, Ordering::Release);
            return;
        }

        let mut msg = MSG::default();
        loop {
            let code = GetMessageW(&mut msg, None, 0, 0).0;
            if code <= 0 {
                if code < 0 {
                    tracing::error!("读取剪贴板消息失败");
                }
                break;
            }
            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
            let _previous_state = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if let Err(error) = RemoveClipboardFormatListener(hwnd) {
            tracing::warn!(?error, "RemoveClipboardFormatListener failed");
        }
        hwnd_slot.store(0, Ordering::Release);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            if let Some(ctx) = ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                let seq = GetClipboardSequenceNumber();
                crate::capture::clipboard::invalidate_recent(seq);
                if seq != ctx.self_seq.load(Ordering::Acquire)
                    && ctx.last_seen_seq.swap(seq, Ordering::AcqRel) != seq
                {
                    crate::spawn(async move {
                        capture_clipboard_snapshot(&ctx);
                    });
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Err(error) = DestroyWindow(hwnd) {
                tracing::warn!(?error, "DestroyWindow failed");
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn capture_clipboard_snapshot(ctx: &ListenerContext) {
    let config = ctx.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !config.enabled {
        return;
    }
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return;
    };

    let content = if let Ok(text) = clipboard.get_text() {
        if text.trim().is_empty() {
            return;
        }
        Some(ClipboardContent::Text(text))
    } else if config.record_images {
        crate::capture::clipboard::read_clipboard_image(&mut clipboard)
            .ok()
            .map(|img| ClipboardContent::Image {
                width: img.width as u32,
                height: img.height as u32,
                rgba: img.bytes.into_owned(),
            })
    } else {
        None
    };
    if let Some(content) = content {
        match (ctx.capture)(content) {
            Ok(Some(item_id)) => ctx.app.send(AppEvent::ClipboardCaptured { item_id }),
            Ok(None) => {}
            Err(error) => ctx.app.report("clipboard", error),
        }
    }
}

impl Drop for ClipboardListener {
    fn drop(&mut self) {
        self.stop();
    }
}
