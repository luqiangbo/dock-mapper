//! Native Win32 frameless layered pin windows (zero WebView2 overhead).
//!
//! All pin windows share a single dedicated Win32 message-loop thread, keeping
//! memory strictly proportional to displayed bitmaps instead of spawning a
//! 60–120 MB WebView2 per pin.
//!
//! Features:
//! - Crisp Direct2D hover toolbar (7 actions: Thumbnail / Opacity / Lock / Passthrough / Copy / OCR / Close)
//! - Right-click native context menu (Copy / Save As / OCR / Rotate 90° / Flip H / Flip V / Reset / Restore Closed / Close)
//! - Mouse wheel zoom (0.2x–4.0x) and Ctrl+Wheel smooth opacity (30%–100%)
//! - Double-click thumbnail collapse/restore, drag-to-move (respects Lock), in-pin toast notifications
//! - Closed pin archive (up to 10) for instant restoration

use crate::d2d_layered::{weight_medium, weight_semibold, D2dContext, LayeredSurface};
use dock_mapper_core::{screenshot::clipboard as shot_clipboard, AppContext};
use image::{ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Mutex, OnceLock,
};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_ESCAPE, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS, GWL_EXSTYLE, HWND_TOPMOST, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_PIN_CMD: u32 = WM_APP + 40;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const TOAST_TIMER_ID: usize = 9;
const THUMBNAIL_SIZE: f32 = 112.0;
const TOOLBAR_HEIGHT: f32 = 34.0;
const MAX_CLOSED_ARCHIVE: usize = 10;

static NEXT_PIN_ID: AtomicU64 = AtomicU64::new(1);
static APP_CTX: OnceLock<Arc<AppContext>> = OnceLock::new();

pub fn init_context(ctx: Arc<AppContext>) {
    let should_restore = ctx
        .state
        .config
        .lock()
        .map(|c| c.screenshot_config.experience.restore_pins)
        .unwrap_or(true);
    let _ = APP_CTX.set(ctx);
    if should_restore {
        restore_persisted_pins();
    }
}

#[derive(Clone, Copy, Debug)]
struct PinRestoreState {
    scale: f32,
    opacity: u8,
    locked: bool,
    thumbnail: bool,
}

impl Default for PinRestoreState {
    fn default() -> Self {
        Self {
            scale: 1.0,
            opacity: 255,
            locked: false,
            thumbnail: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedPinEntry {
    id: String,
    x: i32,
    y: i32,
    scale: f32,
    opacity: u8,
    locked: bool,
    thumbnail: bool,
}

fn pins_dir() -> Option<std::path::PathBuf> {
    let ctx = APP_CTX.get()?;
    Some(ctx.app_data_dir.join("pins"))
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let enc = image::codecs::png::PngEncoder::new(&mut out);
    enc.write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    Ok(out)
}

fn persist_open_pins(pins: &HashMap<isize, PinWindow>) {
    let Some(dir) = pins_dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut entries = Vec::with_capacity(pins.len());
    for pin in pins.values() {
        let png_path = dir.join(format!("{}.png", pin._id));
        if !png_path.exists() {
            if let Ok(png) = encode_rgba_png(&pin.base_rgba, pin.base_w, pin.base_h) {
                let _ = std::fs::write(&png_path, png);
            }
        }
        entries.push(PersistedPinEntry {
            id: pin._id.clone(),
            x: pin.x,
            y: pin.y,
            scale: pin.scale,
            opacity: pin.opacity,
            locked: pin.locked,
            thumbnail: pin.thumbnail,
        });
    }
    if let Ok(json) = serde_json::to_string_pretty(&entries) {
        let tmp = dir.join("manifest.json.tmp");
        let dst = dir.join("manifest.json");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &dst);
        }
    }
}

pub fn restore_persisted_pins() {
    let Some(dir) = pins_dir() else { return };
    let manifest_path = dir.join("manifest.json");
    let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
        return;
    };
    let Ok(entries) = serde_json::from_str::<Vec<PersistedPinEntry>>(&raw) else {
        tracing::warn!("贴图 manifest.json 解析失败，跳过本次恢复");
        return;
    };
    for entry in entries {
        let png_path = dir.join(format!("{}.png", entry.id));
        let Ok(bytes) = std::fs::read(&png_path) else {
            tracing::warn!(id = %entry.id, "跳过缺失的贴图 PNG");
            continue;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            tracing::warn!(id = %entry.id, "跳过损坏的贴图 PNG");
            continue;
        };
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let state = PinRestoreState {
            scale: entry.scale.clamp(0.2, 4.0),
            opacity: entry.opacity.clamp(76, 255),
            locked: entry.locked,
            thumbnail: entry.thumbnail,
        };
        let _ = send_cmd(PinCmd::Open {
            id: entry.id,
            rgba: rgba.into_raw(),
            width: w,
            height: h,
            x: entry.x.clamp(-3840, 7680),
            y: entry.y.clamp(-2160, 4320),
            state,
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolbarBtn {
    Thumbnail,
    Opacity,
    Lock,
    Passthrough,
    Copy,
    Ocr,
    Close,
}

const TOOLBAR_BTNS: [(ToolbarBtn, &str); 7] = [
    (ToolbarBtn::Thumbnail, "缩"),
    (ToolbarBtn::Opacity, "透"),
    (ToolbarBtn::Lock, "锁"),
    (ToolbarBtn::Passthrough, "穿"),
    (ToolbarBtn::Copy, "复"),
    (ToolbarBtn::Ocr, "文"),
    (ToolbarBtn::Close, "✕"),
];

const CMD_COPY: u32 = 1001;
const CMD_SAVE_AS: u32 = 1002;
const CMD_OCR: u32 = 1003;
const CMD_ROTATE_CW: u32 = 1004;
const CMD_FLIP_H: u32 = 1005;
const CMD_FLIP_V: u32 = 1006;
const CMD_THUMBNAIL: u32 = 1007;
const CMD_LOCK: u32 = 1008;
const CMD_PASSTHROUGH: u32 = 1009;
const CMD_RESET: u32 = 1010;
const CMD_RESTORE_CLOSED: u32 = 1011;
const CMD_CLOSE: u32 = 1012;
const CMD_CLOSE_ALL: u32 = 1013;

enum PinCmd {
    Open {
        id: String,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        x: i32,
        y: i32,
        state: PinRestoreState,
    },
    ShowToast {
        hwnd_key: isize,
        message: String,
    },
    RestoreLastClosed,
    ToggleAll,
    DisableAllPassthrough,
    CloseAll,
    SetPinsVisibility {
        pin_ids: Vec<String>,
        visible: bool,
    },
    ClosePinsByIds {
        pin_ids: Vec<String>,
    },
}

#[derive(Clone)]
struct ArchivedPin {
    id: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    state: PinRestoreState,
}

struct PinWindow {
    _id: String,
    hwnd: HWND,
    base_rgba: Vec<u8>,
    base_w: u32,
    base_h: u32,
    rgba: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    x: i32,
    y: i32,
    scale: f32,
    opacity: u8,
    visible: bool,
    locked: bool,
    passthrough: bool,
    thumbnail: bool,
    hovered: bool,
    hovered_btn: Option<ToolbarBtn>,
    dragging: bool,
    drag_offset: (i32, i32),
    toast: Option<(String, Instant)>,
    surface: Option<LayeredSurface>,
}

impl PinWindow {
    fn display_size(&self) -> (i32, i32) {
        if self.thumbnail {
            let max_dim = self.orig_w.max(self.orig_h).max(1) as f32;
            let s = THUMBNAIL_SIZE / max_dim;
            let w = ((self.orig_w as f32) * s).round().clamp(56.0, THUMBNAIL_SIZE) as i32;
            let h = ((self.orig_h as f32) * s).round().clamp(56.0, THUMBNAIL_SIZE) as i32;
            (w, h)
        } else {
            let w = ((self.orig_w as f32) * self.scale).round().clamp(64.0, 4096.0) as i32;
            let h = ((self.orig_h as f32) * self.scale).round().clamp(64.0, 4096.0) as i32;
            (w, h)
        }
    }

    fn toolbar_layout(&self, w: i32, h: i32) -> Option<Vec<(ToolbarBtn, &'static str, D2D_RECT_F)>> {
        if !self.hovered || w < 120 || h < 64 {
            return None;
        }
        let btn_count = TOOLBAR_BTNS.len() as f32;
        let pad = 6.0;
        let gap = 4.0;
        let max_bar_w = (w as f32 - 12.0).max(112.0);
        let btn_w = ((max_bar_w - pad * 2.0 - gap * (btn_count - 1.0)) / btn_count).clamp(22.0, 34.0);
        let bar_w = pad * 2.0 + btn_w * btn_count + gap * (btn_count - 1.0);
        let bar_x = ((w as f32 - bar_w) * 0.5).max(4.0);
        let bar_y = (h as f32 - TOOLBAR_HEIGHT - 8.0).max(4.0);
        let mut rects = Vec::with_capacity(TOOLBAR_BTNS.len());
        for (idx, (btn, label)) in TOOLBAR_BTNS.iter().enumerate() {
            let left = bar_x + pad + (idx as f32) * (btn_w + gap);
            rects.push((
                *btn,
                *label,
                D2D_RECT_F {
                    left,
                    top: bar_y + 4.0,
                    right: left + btn_w,
                    bottom: bar_y + TOOLBAR_HEIGHT - 4.0,
                },
            ));
        }
        Some(rects)
    }

    fn hit_toolbar(&self, mx: i32, my: i32) -> Option<ToolbarBtn> {
        let (w, h) = self.display_size();
        let layout = self.toolbar_layout(w, h)?;
        let fx = mx as f32;
        let fy = my as f32;
        for (btn, _, r) in layout {
            if fx >= r.left && fx <= r.right && fy >= r.top && fy <= r.bottom {
                return Some(btn);
            }
        }
        None
    }

    fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                &self.rgba,
                self.orig_w,
                self.orig_h,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
        Ok(out)
    }

    fn rotate_90_cw(&mut self) {
        if let Some(img) = RgbaImage::from_raw(self.orig_w, self.orig_h, self.rgba.clone()) {
            let rot = image::imageops::rotate90(&img);
            self.orig_w = rot.width();
            self.orig_h = rot.height();
            self.rgba = rot.into_raw();
        }
    }

    fn flip_horizontal(&mut self) {
        if let Some(img) = RgbaImage::from_raw(self.orig_w, self.orig_h, self.rgba.clone()) {
            let flipped = image::imageops::flip_horizontal(&img);
            self.rgba = flipped.into_raw();
        }
    }

    fn flip_vertical(&mut self) {
        if let Some(img) = RgbaImage::from_raw(self.orig_w, self.orig_h, self.rgba.clone()) {
            let flipped = image::imageops::flip_vertical(&img);
            self.rgba = flipped.into_raw();
        }
    }

    fn reset_view(&mut self) {
        self.rgba = self.base_rgba.clone();
        self.orig_w = self.base_w;
        self.orig_h = self.base_h;
        self.scale = 1.0;
        self.opacity = 255;
        self.thumbnail = false;
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }
}

struct PinManager {
    _host_hwnd: HWND,
    d2d: D2dContext,
    rx: mpsc::Receiver<PinCmd>,
    pins: HashMap<isize, PinWindow>,
    closed_archive: VecDeque<ArchivedPin>,
    all_hidden: bool,
}

static PIN_TX: OnceLock<Mutex<Option<(isize, mpsc::Sender<PinCmd>)>>> = OnceLock::new();
thread_local! {
    static PIN_MGR: RefCell<Option<PinManager>> = const { RefCell::new(None) };
}

fn ensure_pin_thread() -> Result<(isize, mpsc::Sender<PinCmd>), String> {
    let slot = PIN_TX.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = slot.lock() {
        if let Some((h, tx)) = guard.as_ref() {
            return Ok((*h, tx.clone()));
        }
    }
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(isize, mpsc::Sender<PinCmd>), String>>();
    thread::Builder::new()
        .name("dockmapper-native-pins".into())
        .spawn(move || run_pin_thread(ready_tx))
        .map_err(|e| format!("启动贴图线程失败：{e}"))?;
    let (raw, tx) = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "贴图线程初始化超时".to_string())??;
    if let Ok(mut guard) = slot.lock() {
        *guard = Some((raw, tx.clone()));
    }
    Ok((raw, tx))
}

fn send_cmd(cmd: PinCmd) -> Result<(), String> {
    let (host, tx) = ensure_pin_thread()?;
    tx.send(cmd).map_err(|_| "贴图通道已关闭".to_string())?;
    unsafe {
        let _ = PostMessageW(Some(HWND(host as *mut _)), WM_PIN_CMD, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

pub fn pin_png_bytes(png: &[u8], x: Option<i32>, y: Option<i32>) -> Result<String, String> {
    let img = image::load_from_memory(png)
        .map_err(|e| format!("解码贴图 PNG 失败：{e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    let id = format!("pin-{}", NEXT_PIN_ID.fetch_add(1, Ordering::Relaxed));
    let px = x.unwrap_or(140);
    let py = y.unwrap_or(140);
    send_cmd(PinCmd::Open {
        id: id.clone(),
        rgba: img.into_raw(),
        width,
        height,
        x: px,
        y: py,
        state: PinRestoreState::default(),
    })?;
    Ok(id)
}

pub fn restore_last_closed_pin() {
    let _ = send_cmd(PinCmd::RestoreLastClosed);
}

pub fn toggle_all_pins() {
    let _ = send_cmd(PinCmd::ToggleAll);
}

pub fn disable_all_passthrough() {
    let _ = send_cmd(PinCmd::DisableAllPassthrough);
}

pub fn close_all_pins() {
    if let Some(slot) = PIN_TX.get() {
        if let Ok(guard) = slot.lock() {
            if let Some((host, tx)) = guard.as_ref() {
                let _ = tx.send(PinCmd::CloseAll);
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(*host as *mut _)), WM_PIN_CMD, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

/// P04: Show or hide all open pins belonging to the given pin ID list.
pub fn set_pins_visibility(pin_ids: Vec<String>, visible: bool) {
    if pin_ids.is_empty() {
        return;
    }
    let _ = send_cmd(PinCmd::SetPinsVisibility { pin_ids, visible });
}

/// P04: Close all open pins belonging to the given pin ID list (preserving closed archive).
pub fn close_pins_by_ids(pin_ids: Vec<String>) {
    if pin_ids.is_empty() {
        return;
    }
    let _ = send_cmd(PinCmd::ClosePinsByIds { pin_ids });
}

fn run_pin_thread(ready_tx: mpsc::Sender<Result<(isize, mpsc::Sender<PinCmd>), String>>) {
    let d2d = match D2dContext::new() {
        Ok(d) => d,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    let (tx, rx) = mpsc::channel::<PinCmd>();
    unsafe {
        let host_class = w!("DockMapperPinHostV2");
        let pin_class = w!("DockMapperNativePinV2");
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(host_wnd_proc),
            lpszClassName: host_class,
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(pin_wnd_proc),
            lpszClassName: pin_class,
            style: CS_DBLCLKS,
            ..Default::default()
        });
        let Ok(host_hwnd) = CreateWindowExW(
            Default::default(),
            host_class,
            w!("DockMapperPinHost"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) else {
            let _ = ready_tx.send(Err("创建贴图宿主窗口失败".into()));
            return;
        };

        let _ = SetTimer(Some(host_hwnd), TOAST_TIMER_ID, 250, None);
        PIN_MGR.with(|cell| {
            *cell.borrow_mut() = Some(PinManager {
                _host_hwnd: host_hwnd,
                d2d,
                rx,
                pins: HashMap::new(),
                closed_archive: VecDeque::with_capacity(MAX_CLOSED_ARCHIVE),
                all_hidden: false,
            });
        });
        let _ = ready_tx.send(Ok((host_hwnd.0 as isize, tx)));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(host_hwnd), TOAST_TIMER_ID);
    }
}

fn paint_pin(pin: &mut PinWindow, d2d: &D2dContext) {
    let (w, h) = pin.display_size();
    if pin
        .surface
        .as_ref()
        .is_none_or(|s| s.width != w || s.height != h)
    {
        pin.surface = LayeredSurface::create(w, h).ok();
    }
    let resized = if w as u32 == pin.orig_w && h as u32 == pin.orig_h {
        pin.rgba.clone()
    } else if let Some(img) = RgbaImage::from_raw(pin.orig_w, pin.orig_h, pin.rgba.clone()) {
        image::imageops::resize(&img, w as u32, h as u32, image::imageops::FilterType::Triangle)
            .into_raw()
    } else {
        return;
    };

    let toolbar = pin.toolbar_layout(w, h);
    let hovered_btn = pin.hovered_btn;
    let locked = pin.locked;
    let thumbnail = pin.thumbnail;
    let opacity_pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
    let toast_text = pin.toast.as_ref().and_then(|(m, t)| {
        if t.elapsed() < Duration::from_millis(1800) {
            Some(m.clone())
        } else {
            None
        }
    });
    if toast_text.is_none() {
        pin.toast = None;
    }

    let Some(surface) = pin.surface.as_mut() else {
        return;
    };
    if let Some(dst) = surface.pixels_mut() {
        for (s, d) in resized.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u32;
            d[0] = ((s[2] as u32 * a) / 255) as u8;
            d[1] = ((s[1] as u32 * a) / 255) as u8;
            d[2] = ((s[0] as u32 * a) / 255) as u8;
            d[3] = s[3];
        }
    }

    let _ = surface.present_with_options(pin.hwnd, d2d, pin.x, pin.y, pin.opacity, false, |d2d| {
        // Subtle accent border (amber when locked, sky-blue otherwise)
        let border_col = if locked {
            (0.96, 0.62, 0.04, 0.92)
        } else if pin.hovered {
            (0.22, 0.74, 0.97, 0.95)
        } else {
            (0.18, 0.48, 0.86, 0.78)
        };
        if let Ok(bb) = d2d.brush(border_col.0, border_col.1, border_col.2, border_col.3) {
            d2d.stroke_rounded_rect(
                D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: w as f32 - 0.5,
                    bottom: h as f32 - 0.5,
                },
                2.0,
                if locked || pin.hovered { 2.0 } else { 1.2 },
                &bb,
            );
        }

        // Top-right badge when locked or thumbnail
        if locked || thumbnail {
            let badge = if locked && thumbnail {
                "🔒 缩略"
            } else if locked {
                "🔒 已锁定"
            } else {
                "缩略"
            };
            if let (Ok(fmt), Ok(bg), Ok(fg)) = (
                d2d.create_text_format(
                    "Segoe UI Variable Text",
                    11.0,
                    weight_semibold(),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                d2d.brush(0.06, 0.09, 0.14, 0.82),
                d2d.brush(0.98, 0.82, 0.35, 1.0),
            ) {
                let bw = (d2d.measure_text(badge, &fmt).0 + 12.0).min(w as f32 - 8.0);
                let rect = D2D_RECT_F {
                    left: (w as f32 - bw - 6.0).max(4.0),
                    top: 6.0,
                    right: (w as f32 - 6.0).max(4.0 + bw),
                    bottom: 24.0,
                };
                d2d.fill_rounded_rect(rect, 5.0, &bg);
                d2d.draw_text(badge, &fmt, rect, &fg);
            }
        }

        // Hover bottom toolbar
        if let Some(btns) = &toolbar {
            if let (Some(first), Some(last)) = (btns.first(), btns.last()) {
                let bar_rect = D2D_RECT_F {
                    left: first.2.left - 6.0,
                    top: first.2.top - 4.0,
                    right: last.2.right + 6.0,
                    bottom: last.2.bottom + 4.0,
                };
                if let (Ok(bar_bg), Ok(bar_border), Ok(fmt), Ok(fg), Ok(hover_bg), Ok(active_bg)) = (
                    d2d.brush(0.07, 0.09, 0.13, 0.88),
                    d2d.brush(1.0, 1.0, 1.0, 0.18),
                    d2d.create_text_format(
                        "Segoe UI Variable Text",
                        12.0,
                        weight_medium(),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    ),
                    d2d.brush(0.96, 0.98, 1.0, 1.0),
                    d2d.brush(0.22, 0.65, 0.98, 0.45),
                    d2d.brush(0.14, 0.56, 0.92, 0.82),
                ) {
                    d2d.fill_rounded_rect(bar_rect, 8.0, &bar_bg);
                    d2d.stroke_rounded_rect(bar_rect, 8.0, 1.0, &bar_border);
                    for (btn, label, r) in btns {
                        let is_active = (*btn == ToolbarBtn::Thumbnail && thumbnail)
                            || (*btn == ToolbarBtn::Lock && locked)
                            || (*btn == ToolbarBtn::Opacity && opacity_pct < 100);
                        if hovered_btn == Some(*btn) {
                            d2d.fill_rounded_rect(*r, 5.0, &hover_bg);
                        } else if is_active {
                            d2d.fill_rounded_rect(*r, 5.0, &active_bg);
                        }
                        d2d.draw_text(label, &fmt, *r, &fg);
                    }
                }
            }
        }

        // Centered toast pill
        if let Some(msg) = &toast_text {
            if let (Ok(fmt), Ok(bg), Ok(fg)) = (
                d2d.create_text_format(
                    "Segoe UI Variable Text",
                    12.5,
                    weight_semibold(),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                d2d.brush(0.05, 0.08, 0.12, 0.90),
                d2d.brush(0.98, 0.99, 1.0, 1.0),
            ) {
                let tw = (d2d.measure_text(msg, &fmt).0 + 20.0).min(w as f32 - 12.0);
                let rect = D2D_RECT_F {
                    left: ((w as f32 - tw) * 0.5).max(6.0),
                    top: ((h as f32 - 28.0) * 0.5).max(6.0),
                    right: ((w as f32 + tw) * 0.5).min(w as f32 - 6.0),
                    bottom: ((h as f32 + 28.0) * 0.5).min(h as f32 - 6.0),
                };
                d2d.fill_rounded_rect(rect, 7.0, &bg);
                d2d.draw_text(msg, &fmt, rect, &fg);
            }
        }
    });
}

fn trigger_ocr_for_pin(hwnd_key: isize, png: Vec<u8>) {
    let Some(ctx) = APP_CTX.get().cloned() else {
        let _ = send_cmd(PinCmd::ShowToast {
            hwnd_key,
            message: "OCR 服务未初始化".into(),
        });
        return;
    };
    let Some(ocr_svc) = ctx.ocr.clone() else {
        let _ = send_cmd(PinCmd::ShowToast {
            hwnd_key,
            message: "离线 OCR 引擎未就绪".into(),
        });
        return;
    };
    let _ = send_cmd(PinCmd::ShowToast {
        hwnd_key,
        message: "正在离线识别文字…".into(),
    });
    ctx.tokio_rt.spawn(async move {
        let message = match ocr_svc.recognize(png).await {
            Ok(res) if !res.text.trim().is_empty() => {
                // P03: Report copy success only after system clipboard write actually succeeds
                match arboard::Clipboard::new()
                    .map_err(|e| e.to_string())
                    .and_then(|mut cb| cb.set_text(res.text.clone()).map_err(|e| e.to_string()))
                {
                    Ok(()) => format!("OCR 已复制（{} 字）", res.text.chars().count()),
                    Err(e) => format!("OCR 识别成功，但复制失败：{e}"),
                }
            }
            Ok(_) => "未识别到文字".into(),
            Err(e) => format!("OCR 失败：{e}"),
        };
        let _ = send_cmd(PinCmd::ShowToast { hwnd_key, message });
    });
}

fn spawn_open_pin(
    id: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    state: PinRestoreState,
) {
    unsafe {
        let offset = if (state.scale - 1.0).abs() > 0.01 || state.opacity < 255 || state.locked || state.thumbnail {
            0
        } else {
            PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|m| (m.pins.len() as i32 % 8) * 24))
                    .unwrap_or(0)
            })
        };
        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("DockMapperNativePinV2"),
            w!("DockMapper Pin"),
            WS_POPUP,
            x + offset,
            y + offset,
            width as i32,
            height as i32,
            None,
            None,
            None,
            None,
        ) {
            let mut pin = PinWindow {
                _id: id,
                hwnd,
                base_rgba: rgba.clone(),
                base_w: width,
                base_h: height,
                rgba,
                orig_w: width,
                orig_h: height,
                x: x + offset,
                y: y + offset,
                scale: state.scale,
                opacity: state.opacity,
                visible: true,
                locked: state.locked,
                passthrough: false,
                thumbnail: state.thumbnail,
                hovered: false,
                hovered_btn: None,
                dragging: false,
                drag_offset: (0, 0),
                toast: None,
                surface: None,
            };
            PIN_MGR.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(mgr) = guard.as_mut() {
                        paint_pin(&mut pin, &mgr.d2d);
                        mgr.pins.insert(hwnd.0 as isize, pin);
                        persist_open_pins(&mgr.pins);
                    }
                }
            });
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

unsafe fn process_pin_commands() {
    let mut cmds = Vec::new();
    PIN_MGR.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(mgr) = guard.as_mut() {
                while let Ok(cmd) = mgr.rx.try_recv() {
                    cmds.push(cmd);
                }
            }
        }
    });

    for cmd in cmds {
        match cmd {
            PinCmd::Open {
                id,
                rgba,
                width,
                height,
                x,
                y,
                state,
            } => spawn_open_pin(id, rgba, width, height, x, y, state),
            PinCmd::ShowToast { hwnd_key, message } => {
                PIN_MGR.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(mgr) = guard.as_mut() {
                            let d2d_ptr = &mgr.d2d as *const D2dContext;
                            if let Some(pin) = mgr.pins.get_mut(&hwnd_key) {
                                pin.set_toast(message);
                                paint_pin(pin, &*d2d_ptr);
                            }
                        }
                    }
                });
            }
            PinCmd::SetPinsVisibility { pin_ids, visible } => {
                PIN_MGR.with(|cell| {
                    if let Ok(guard) = cell.try_borrow() {
                        if let Some(mgr) = guard.as_ref() {
                            for pin in mgr.pins.values() {
                                if pin_ids.iter().any(|id| id == &pin._id) {
                                    let _ = ShowWindow(
                                        pin.hwnd,
                                        if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                                    );
                                }
                            }
                        }
                    }
                });
            }
            PinCmd::ClosePinsByIds { pin_ids } => {
                let hwnds: Vec<HWND> = PIN_MGR.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| {
                            g.as_ref().map(|mgr| {
                                mgr.pins
                                    .values()
                                    .filter(|p| pin_ids.iter().any(|id| id == &p._id))
                                    .map(|p| p.hwnd)
                                    .collect()
                            })
                        })
                        .unwrap_or_default()
                });
                for h in hwnds {
                    close_single_pin(h);
                }
            }
            PinCmd::RestoreLastClosed => {
                let restored = PIN_MGR.with(|cell| {
                    cell.try_borrow_mut()
                        .ok()
                        .and_then(|mut g| g.as_mut().and_then(|m| m.closed_archive.pop_back()))
                });
                if let Some(item) = restored {
                    spawn_open_pin(item.id, item.rgba, item.width, item.height, item.x, item.y, item.state);
                }
            }
            PinCmd::ToggleAll => {
                let mut ops = Vec::new();
                PIN_MGR.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(mgr) = guard.as_mut() {
                            mgr.all_hidden = !mgr.all_hidden;
                            for pin in mgr.pins.values_mut() {
                                pin.visible = !mgr.all_hidden;
                                ops.push((pin.hwnd, pin.visible));
                            }
                        }
                    }
                });
                for (h, vis) in ops {
                    let _ = ShowWindow(h, if vis { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
            }
            PinCmd::DisableAllPassthrough => {
                let mut hwnds = Vec::new();
                PIN_MGR.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(mgr) = guard.as_mut() {
                            let d2d_ptr = &mgr.d2d as *const D2dContext;
                            for pin in mgr.pins.values_mut() {
                                if pin.passthrough {
                                    pin.passthrough = false;
                                    pin.set_toast("已恢复交互");
                                    paint_pin(pin, &*d2d_ptr);
                                    hwnds.push(pin.hwnd);
                                }
                            }
                        }
                    }
                });
                for h in hwnds {
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
                    let _ = SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_TRANSPARENT.0 as isize));
                }
            }
            PinCmd::CloseAll => {
                let hwnds = PIN_MGR.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(mgr) = guard.as_mut() {
                            let mut list = Vec::new();
                            for (_, pin) in mgr.pins.drain() {
                                if mgr.closed_archive.len() >= MAX_CLOSED_ARCHIVE {
                                    mgr.closed_archive.pop_front();
                                }
                                mgr.closed_archive.push_back(ArchivedPin {
                                    id: pin._id,
                                    rgba: pin.base_rgba,
                                    width: pin.base_w,
                                    height: pin.base_h,
                                    x: pin.x,
                                    y: pin.y,
                                    state: PinRestoreState {
                                        scale: pin.scale,
                                        opacity: pin.opacity,
                                        locked: pin.locked,
                                        thumbnail: pin.thumbnail,
                                    },
                                });
                                list.push(pin.hwnd);
                            }
                            persist_open_pins(&mgr.pins);
                            return list;
                        }
                    }
                    Vec::new()
                });
                for h in hwnds {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
}

unsafe fn close_single_pin(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let removed = PIN_MGR.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(mgr) = g.as_mut() {
                if let Some(pin) = mgr.pins.remove(&key) {
                    if mgr.closed_archive.len() >= MAX_CLOSED_ARCHIVE {
                        mgr.closed_archive.pop_front();
                    }
                    mgr.closed_archive.push_back(ArchivedPin {
                        id: pin._id,
                        rgba: pin.base_rgba,
                        width: pin.base_w,
                        height: pin.base_h,
                        x: pin.x,
                        y: pin.y,
                        state: PinRestoreState {
                            scale: pin.scale,
                            opacity: pin.opacity,
                            locked: pin.locked,
                            thumbnail: pin.thumbnail,
                        },
                    });
                    persist_open_pins(&mgr.pins);
                    return true;
                }
            }
        }
        false
    });
    if removed {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe fn execute_pin_action(hwnd: HWND, cmd: u32) {
    let key = hwnd.0 as isize;
    match cmd {
        CMD_COPY => {
            // P03: Write to system clipboard first, then show verified success/error toast
            let encoded = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.encode_png()))
            });
            let toast_msg = match encoded {
                Some(Ok(bytes)) => match shot_clipboard::write_png(&bytes) {
                    Ok(()) => "已复制到剪贴板".to_string(),
                    Err(e) => format!("复制失败：{e}"),
                },
                Some(Err(e)) => e,
                None => return,
            };
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            pin.set_toast(toast_msg);
                            paint_pin(pin, &*d2d_ptr);
                        }
                    }
                }
            });
        }
        CMD_SAVE_AS => {
            let png = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key)?.encode_png().ok())
            });
            if let Some(bytes) = png {
                thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG 图像", &["png"])
                        .set_file_name("dockmapper-pin.png")
                        .save_file()
                    {
                        let msg = match std::fs::write(&path, bytes) {
                            Ok(_) => "已保存贴图 PNG".into(),
                            Err(e) => format!("保存失败：{e}"),
                        };
                        let _ = send_cmd(PinCmd::ShowToast {
                            hwnd_key: key,
                            message: msg,
                        });
                    }
                });
            }
        }
        CMD_OCR => {
            let png = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key)?.encode_png().ok())
            });
            if let Some(bytes) = png {
                trigger_ocr_for_pin(key, bytes);
            }
        }
        CMD_ROTATE_CW | CMD_FLIP_H | CMD_FLIP_V | CMD_THUMBNAIL | CMD_LOCK | CMD_RESET => {
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            match cmd {
                                CMD_ROTATE_CW => {
                                    pin.rotate_90_cw();
                                    pin.set_toast("顺时针旋转 90°");
                                }
                                CMD_FLIP_H => {
                                    pin.flip_horizontal();
                                    pin.set_toast("水平翻转");
                                }
                                CMD_FLIP_V => {
                                    pin.flip_vertical();
                                    pin.set_toast("垂直翻转");
                                }
                                CMD_THUMBNAIL => {
                                    pin.thumbnail = !pin.thumbnail;
                                    pin.set_toast(if pin.thumbnail {
                                        "缩略图模式"
                                    } else {
                                        "恢复原始尺寸"
                                    });
                                }
                                CMD_LOCK => {
                                    pin.locked = !pin.locked;
                                    pin.set_toast(if pin.locked { "已锁定位置" } else { "已解锁" });
                                }
                                CMD_RESET => {
                                    pin.reset_view();
                                    pin.set_toast("已重置 100%");
                                }
                                _ => {}
                            }
                            paint_pin(pin, &*d2d_ptr);
                        }
                    }
                }
            });
        }
        CMD_PASSTHROUGH => {
            let set_pt = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            pin.passthrough = true;
                            pin.hovered = false;
                            pin.hovered_btn = None;
                            pin.set_toast("点击穿透中（托盘可恢复）");
                            paint_pin(pin, &*d2d_ptr);
                            return true;
                        }
                    }
                }
                false
            });
            if set_pt {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_TRANSPARENT.0 as isize));
            }
        }
        CMD_RESTORE_CLOSED => {
            restore_last_closed_pin();
        }
        CMD_CLOSE => {
            close_single_pin(hwnd);
        }
        CMD_CLOSE_ALL => {
            close_all_pins();
        }
        _ => {}
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PIN_CMD => {
            process_pin_commands();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TOAST_TIMER_ID => {
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        for pin in mgr.pins.values_mut() {
                            if let Some((_, ts)) = &pin.toast {
                                if ts.elapsed() >= Duration::from_millis(1800) {
                                    pin.toast = None;
                                    paint_pin(pin, &*d2d_ptr);
                                }
                            }
                        }
                    }
                }
            });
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

unsafe extern "system" fn pin_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let key = hwnd.0 as isize;
    match msg {
        WM_LBUTTONDOWN => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key)?.hit_toolbar(mx, my))
            });
            if let Some(btn) = hit {
                match btn {
                    ToolbarBtn::Thumbnail => execute_pin_action(hwnd, CMD_THUMBNAIL),
                    ToolbarBtn::Opacity => {
                        PIN_MGR.with(|cell| {
                            if let Ok(mut g) = cell.try_borrow_mut() {
                                if let Some(mgr) = g.as_mut() {
                                    let d2d_ptr = &mgr.d2d as *const D2dContext;
                                    if let Some(pin) = mgr.pins.get_mut(&key) {
                                        pin.opacity = match pin.opacity {
                                            230..=255 => 204, // 80%
                                            175..=229 => 153, // 60%
                                            120..=174 => 102, // 40%
                                            _ => 255,         // 100%
                                        };
                                        let pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
                                        pin.set_toast(format!("透明度 {pct}%"));
                                        paint_pin(pin, &*d2d_ptr);
                                    }
                                }
                            }
                        });
                    }
                    ToolbarBtn::Lock => execute_pin_action(hwnd, CMD_LOCK),
                    ToolbarBtn::Passthrough => execute_pin_action(hwnd, CMD_PASSTHROUGH),
                    ToolbarBtn::Copy => execute_pin_action(hwnd, CMD_COPY),
                    ToolbarBtn::Ocr => execute_pin_action(hwnd, CMD_OCR),
                    ToolbarBtn::Close => execute_pin_action(hwnd, CMD_CLOSE),
                }
                return LRESULT(0);
            }

            let alt_down = GetKeyState(VK_MENU.0 as i32) < 0;
            let captured = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            // P03: Alt+drag always forces moving the pin even when locked
                            if !pin.locked || alt_down {
                                pin.dragging = true;
                                pin.drag_offset = (mx, my);
                                return true;
                            }
                        }
                    }
                }
                false
            });
            if captured {
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mx = (lparam.0 & 0xFFFF) as i16 as i32;
            let my = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut need_track = false;
            let move_to = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.dragging {
                                let mut r = RECT::default();
                                if GetWindowRect(hwnd, &mut r).is_ok() {
                                    pin.x = r.left + (mx - pin.drag_offset.0);
                                    pin.y = r.top + (my - pin.drag_offset.1);
                                    return Some((pin.x, pin.y));
                                }
                            } else {
                                let was_hovered = pin.hovered;
                                let old_btn = pin.hovered_btn;
                                pin.hovered = true;
                                pin.hovered_btn = pin.hit_toolbar(mx, my);
                                if !was_hovered {
                                    need_track = true;
                                }
                                if !was_hovered || old_btn != pin.hovered_btn {
                                    paint_pin(pin, &*d2d_ptr);
                                }
                            }
                        }
                    }
                }
                None
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Some((x, y)) = move_to {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.hovered || pin.hovered_btn.is_some() {
                                pin.hovered = false;
                                pin.hovered_btn = None;
                                paint_pin(pin, &*d2d_ptr);
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let release = PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if pin.dragging {
                                pin.dragging = false;
                                return true;
                            }
                        }
                    }
                }
                false
            });
            if release {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let ctrl_down = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            PIN_MGR.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(mgr) = g.as_mut() {
                        let d2d_ptr = &mgr.d2d as *const D2dContext;
                        if let Some(pin) = mgr.pins.get_mut(&key) {
                            if ctrl_down {
                                let step: i32 = if delta > 0 { 25 } else { -25 };
                                pin.opacity = (pin.opacity as i32 + step).clamp(76, 255) as u8;
                                let pct = ((pin.opacity as f32 / 255.0) * 100.0).round() as u32;
                                pin.set_toast(format!("透明度 {pct}%"));
                            } else if pin.locked {
                                pin.set_toast("贴图已锁定，解锁后可缩放");
                            } else {
                                if pin.thumbnail {
                                    pin.thumbnail = false;
                                }
                                let factor = if delta > 0 { 1.1 } else { 0.9 };
                                pin.scale = (pin.scale * factor).clamp(0.2, 4.0);
                            }
                            paint_pin(pin, &*d2d_ptr);
                            persist_open_pins(&mgr.pins);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let locked = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                    .unwrap_or(false)
            });
            if !locked {
                execute_pin_action(hwnd, CMD_THUMBNAIL);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let locked = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                    .unwrap_or(false)
            });
            if !locked {
                close_single_pin(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                let locked = PIN_MGR.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p.locked))
                        .unwrap_or(false)
                });
                if !locked {
                    close_single_pin(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (locked, thumbnail, has_archive) = PIN_MGR.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| {
                        let mgr = g.as_ref()?;
                        let pin = mgr.pins.get(&key)?;
                        Some((pin.locked, pin.thumbnail, !mgr.closed_archive.is_empty()))
                    })
                    .unwrap_or((false, false, false))
            });
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            if let Ok(menu) = CreatePopupMenu() {
                let _ = AppendMenuW(menu, MF_STRING, CMD_COPY as usize, PCWSTR(w!("复制到剪贴板").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_SAVE_AS as usize, PCWSTR(w!("另存为 PNG...").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_OCR as usize, PCWSTR(w!("离线识别文字 (OCR)").as_ptr()));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(menu, MF_STRING, CMD_ROTATE_CW as usize, PCWSTR(w!("顺时针旋转 90°").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_FLIP_H as usize, PCWSTR(w!("水平翻转").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_FLIP_V as usize, PCWSTR(w!("垂直翻转").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_RESET as usize, PCWSTR(w!("重置 100% 视图").as_ptr()));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_THUMBNAIL as usize,
                    PCWSTR(if thumbnail { w!("退出缩略图模式") } else { w!("切换缩略图模式") }.as_ptr()),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_LOCK as usize,
                    PCWSTR(if locked { w!("解锁贴图位置") } else { w!("锁定贴图位置") }.as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_STRING, CMD_PASSTHROUGH as usize, PCWSTR(w!("开启点击穿透").as_ptr()));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                let _ = AppendMenuW(
                    menu,
                    if has_archive { MF_STRING } else { MF_STRING | MF_GRAYED },
                    CMD_RESTORE_CLOSED as usize,
                    PCWSTR(w!("恢复上一个关闭的贴图").as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_STRING, CMD_CLOSE as usize, PCWSTR(w!("关闭此贴图").as_ptr()));
                let _ = AppendMenuW(menu, MF_STRING, CMD_CLOSE_ALL as usize, PCWSTR(w!("关闭全部贴图").as_ptr()));

                // P04: Group assignment menu items from SQLite pin_groups
                const CMD_GROUP_UNASSIGN: u32 = 2000;
                const CMD_GROUP_BASE: u32 = 2001;
                let groups_list = APP_CTX
                    .get()
                    .and_then(|ctx| dock_mapper_core::modules::pin_groups::list_groups(&ctx.db).ok())
                    .unwrap_or_default();
                let current_pin_id = PIN_MGR.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref()?.pins.get(&key).map(|p| p._id.clone()))
                });
                if !groups_list.is_empty() {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                    for (i, grp) in groups_list.iter().enumerate().take(12) {
                        let in_group = current_pin_id
                            .as_deref()
                            .is_some_and(|pid| grp.member_pin_ids.iter().any(|m| m == pid));
                        let label_w: Vec<u16> = format!(
                            "{}归入分组：{}",
                            if in_group { "✓ " } else { "" },
                            grp.name
                        )
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            (CMD_GROUP_BASE as usize) + i,
                            PCWSTR(label_w.as_ptr()),
                        );
                    }
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        CMD_GROUP_UNASSIGN as usize,
                        PCWSTR(w!("移出当前分组").as_ptr()),
                    );
                }

                let chosen = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                    pt.x,
                    pt.y,
                    Some(0),
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);
                if chosen.as_bool() {
                    let cmd_id = chosen.0 as u32;
                    if cmd_id == CMD_GROUP_UNASSIGN {
                        if let (Some(ctx), Some(pid)) = (APP_CTX.get(), current_pin_id.as_deref()) {
                            let msg = match dock_mapper_core::modules::pin_groups::assign_pin(
                                &ctx.db,
                                &ctx.events,
                                pid,
                                None,
                            ) {
                                Ok(()) => "已移出贴图分组".to_string(),
                                Err(e) => e,
                            };
                            let _ = send_cmd(PinCmd::ShowToast {
                                hwnd_key: key,
                                message: msg,
                            });
                        }
                    } else if cmd_id >= CMD_GROUP_BASE {
                        let idx = (cmd_id - CMD_GROUP_BASE) as usize;
                        if let (Some(ctx), Some(pid), Some(grp)) =
                            (APP_CTX.get(), current_pin_id.as_deref(), groups_list.get(idx))
                        {
                            let msg = match dock_mapper_core::modules::pin_groups::assign_pin(
                                &ctx.db,
                                &ctx.events,
                                pid,
                                Some(&grp.id),
                            ) {
                                Ok(()) => format!("已归入分组「{}」", grp.name),
                                Err(e) => e,
                            };
                            let _ = send_cmd(PinCmd::ShowToast {
                                hwnd_key: key,
                                message: msg,
                            });
                        }
                    } else {
                        execute_pin_action(hwnd, cmd_id);
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
