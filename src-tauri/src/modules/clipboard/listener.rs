use crate::core::db::Database;
use crate::modules::clipboard::{config::ClipboardConfig, store};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
};
use tauri::{AppHandle, Emitter};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::DataExchange::{
            AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG,
            WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WNDCLASSW,
        },
    },
};

struct ListenerContext {
    app: AppHandle,
    db: Database,
    media_dir: PathBuf,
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
        app: AppHandle,
        db: Database,
        media_dir: PathBuf,
        config: Arc<Mutex<ClipboardConfig>>,
        self_seq: Arc<AtomicU32>,
    ) -> Self {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let initial_seq = unsafe { GetClipboardSequenceNumber() };
        let ctx = Arc::new(ListenerContext {
            app,
            db,
            media_dir,
            config,
            self_seq,
            last_seen_seq: AtomicU32::new(initial_seq),
        });
        *ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);

        let hwnd_clone = hwnd.clone();
        let stopped_clone = stopped.clone();
        let handle = thread::Builder::new()
            .name("dockmapper-clipboard-listener".into())
            .spawn(move || {
                run_message_loop(hwnd_clone, stopped_clone);
            })
            .ok();

        Self {
            hwnd,
            stopped,
            handle: Mutex::new(handle),
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        *ACTIVE_CTX.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(handle) = self
            .handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

pub fn current_clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn run_message_loop(hwnd_slot: Arc<AtomicIsize>, stopped: Arc<AtomicBool>) {
    unsafe {
        let class_name = w!("DockMapperClipboardListener");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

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
            tracing::warn!("创建剪贴板监听消息窗口失败");
            return;
        };

        if AddClipboardFormatListener(hwnd).is_err() {
            tracing::warn!("注册 Windows 剪贴板监听失败");
            let _ = DestroyWindow(hwnd);
            return;
        }
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
        if stopped.load(Ordering::Acquire) {
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = DestroyWindow(hwnd);
            hwnd_slot.store(0, Ordering::Release);
            return;
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = RemoveClipboardFormatListener(hwnd);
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
            if let Some(ctx) = ACTIVE_CTX
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                let seq = GetClipboardSequenceNumber();
                if seq != ctx.self_seq.load(Ordering::Acquire)
                    && ctx.last_seen_seq.swap(seq, Ordering::AcqRel) != seq
                {
                    tauri::async_runtime::spawn_blocking(move || {
                        capture_clipboard_snapshot(&ctx);
                    });
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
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
    let config = ctx
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if !config.enabled {
        return;
    }
    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return;
    };

    if let Ok(text) = clipboard.get_text() {
        if !text.trim().is_empty() {
            match store::record_text(&ctx.db, &text, None, None, &config, &ctx.media_dir) {
                Ok(Some(_)) => {
                    let _ = ctx.app.emit("clipboard-history-changed", ());
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "记录剪贴板文本失败"),
            }
            return;
        }
    }

    if config.record_images {
        if let Ok(img) = clipboard.get_image() {
            let width = img.width as u32;
            let height = img.height as u32;
            if let Some(rgba) =
                image::RgbaImage::from_raw(width, height, img.bytes.into_owned())
            {
                match store::record_rgba_image(
                    &ctx.db,
                    &ctx.media_dir,
                    &rgba,
                    None,
                    &config,
                ) {
                    Ok(Some(_)) => {
                        let _ = ctx.app.emit("clipboard-history-changed", ());
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "记录剪贴板图片失败"),
                }
            }
        }
    }
}
