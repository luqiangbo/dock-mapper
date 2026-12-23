//! Native Rust Win32 frameless layered pin windows (zero WebView2 overhead).
//!
//! All pin windows share a single dedicated Win32 message-loop thread, keeping
//! memory usage strictly proportional to decoded display bitmaps instead of
//! spawning a 60–120 MB WebView2 renderer per pin.

use super::pin_geometry::{
    PinGeometryRuntime, PinWindowGeometryRequest, fit_pin_geometry, work_area_for,
};
use super::pin_runtime::{PinOptions, normalized_pin_options};
use super::{PinContext, pin_archive, pin_lifecycle};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, mpsc};

pub const MAX_ACTIVE_PINS: usize = 32;
const MAX_DISPLAY_EDGE: u32 = 4096;
const MAX_DECODED_BUDGET_BYTES: usize = 160 * 1024 * 1024;
const TOAST_TIMER_ID: usize = 1;
const ZOOM_TIMER_ID: usize = 3;
const TOAST_DURATION_MS: u32 = 1600;
const PASSTHROUGH_ALT_TIMER_ID: usize = 2;
const PASSTHROUGH_ALT_POLL_MS: u32 = 24;
const THUMBNAIL_SIZE: u32 = 56;
const PEEK_OPACITY_ALPHA: u8 = 64;

use crate::taskbar_widget::MonochromeGlyphMask;

/// 原生贴图悬浮工具栏使用的 `gpui-kit` 同源 Lucide 单色抗锯齿图标蒙版集合。
#[derive(Clone, Default)]
pub struct PinToolbarIconSet {
    pub thumbnail: Option<MonochromeGlyphMask>,
    pub opacity: Option<MonochromeGlyphMask>,
    pub passthrough: Option<MonochromeGlyphMask>,
    pub copy: Option<MonochromeGlyphMask>,
    pub ocr: Option<MonochromeGlyphMask>,
    pub close: Option<MonochromeGlyphMask>,
}

static PIN_TOOLBAR_ICONS: OnceLock<PinToolbarIconSet> = OnceLock::new();

/// 注册由宿主从 `gpui_kit::assets::AllAssets` 光栅化的贴图工具栏图标蒙版。
pub fn register_pin_toolbar_icons(icons: PinToolbarIconSet) {
    let _ = PIN_TOOLBAR_ICONS.set(icons);
}

fn pin_toolbar_icon_mask(
    btn: ToolbarBtn,
    _opts: PinOptions,
) -> Option<&'static MonochromeGlyphMask> {
    let set = PIN_TOOLBAR_ICONS.get()?;
    match btn {
        ToolbarBtn::Thumbnail => set.thumbnail.as_ref(),
        ToolbarBtn::Opacity => set.opacity.as_ref(),
        ToolbarBtn::Passthrough => set.passthrough.as_ref(),
        ToolbarBtn::Copy => set.copy.as_ref(),
        ToolbarBtn::Ocr => set.ocr.as_ref(),
        ToolbarBtn::Close => set.close.as_ref(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarBtn {
    Thumbnail,
    Opacity,
    Passthrough,
    Copy,
    Ocr,
    Close,
}

impl ToolbarBtn {
    fn fluent_glyph(self, _options: PinOptions) -> &'static str {
        match self {
            Self::Thumbnail => "\u{E921}",   // ChromeMinimize
            Self::Opacity => "\u{E793}",     // Brightness / Opacity
            Self::Passthrough => "\u{E7C9}", // TouchPointer / Click-through
            Self::Copy => "\u{E8C8}",        // Copy
            Self::Ocr => "\u{E8FE}",         // Scan / OCR
            Self::Close => "\u{E8BB}",       // ChromeClose
        }
    }

    fn label(self, options: PinOptions) -> &'static str {
        match self {
            Self::Thumbnail => "折叠",
            Self::Opacity => "透明度",
            Self::Passthrough => {
                if options.passthrough {
                    "解除穿透"
                } else {
                    "穿透"
                }
            }
            Self::Copy => "复制",
            Self::Ocr => "OCR",
            Self::Close => "关闭",
        }
    }
}

/// Compute bottom-centered hover toolbar button rectangles `(btn, (left, top, right, bottom))`.
pub fn compute_toolbar_layout(
    client_w: i32,
    client_h: i32,
) -> Vec<(ToolbarBtn, (i32, i32, i32, i32))> {
    if client_w < 150 || client_h < 54 {
        return Vec::new();
    }
    let buttons: &[ToolbarBtn] = if client_w < 260 {
        &[ToolbarBtn::Passthrough, ToolbarBtn::Copy, ToolbarBtn::Close]
    } else {
        &[
            ToolbarBtn::Thumbnail,
            ToolbarBtn::Opacity,
            ToolbarBtn::Passthrough,
            ToolbarBtn::Copy,
            ToolbarBtn::Ocr,
            ToolbarBtn::Close,
        ]
    };
    const BTN: i32 = 30;
    const GAP: i32 = 4;
    const MARGIN_BOTTOM: i32 = 10;
    const PAD: i32 = 4;
    let total_w = (buttons.len() as i32) * BTN + ((buttons.len() as i32 - 1).max(0)) * GAP;
    let start_x = ((client_w - total_w) / 2).max(PAD + 4);
    let top = (client_h - MARGIN_BOTTOM - PAD - BTN).max(PAD + 4);
    buttons
        .iter()
        .enumerate()
        .map(|(i, &btn)| {
            let left = start_x + (i as i32) * (BTN + GAP);
            (btn, (left, top, left + BTN, top + BTN))
        })
        .collect()
}

fn in_toolbar(width: i32, height: i32, x: i32, y: i32) -> bool {
    let layout = compute_toolbar_layout(width, height);
    match (layout.first(), layout.last()) {
        (Some((_, first)), Some((_, last))) => {
            (first.0 - 4..last.2 + 4).contains(&x) && (first.1 - 4..last.3 + 4).contains(&y)
        }
        _ => false,
    }
}

pub fn hit_test_toolbar(client_w: i32, client_h: i32, x: i32, y: i32) -> Option<ToolbarBtn> {
    for (btn, (l, t, r, b)) in compute_toolbar_layout(client_w, client_h) {
        if x >= l && x < r && y >= t && y < b {
            return Some(btn);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinTransform {
    /// Clockwise 90-degree turns: 0, 1 (90°), 2 (180°), 3 (270°).
    pub quarter_turns: u8,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl PinTransform {
    pub fn is_identity(self) -> bool {
        self.quarter_turns % 4 == 0 && !self.flip_h && !self.flip_v
    }

    pub fn rotate_ccw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 3) % 4;
    }

    pub fn rotate_cw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 1) % 4;
    }

    pub fn toggle_flip_h(&mut self) {
        self.flip_h = !self.flip_h;
    }

    pub fn toggle_flip_v(&mut self) {
        self.flip_v = !self.flip_v;
    }
}

/// Compute the new (x, y) after an arrow-key nudge, clamped within the monitor work area.
pub fn compute_arrow_nudge(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    dx: i32,
    dy: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
) -> (i32, i32) {
    let max_x = work_right.saturating_sub(width as i32).max(work_left);
    let max_y = work_bottom.saturating_sub(height as i32).max(work_top);
    (
        x.saturating_add(dx).clamp(work_left, max_x),
        y.saturating_add(dy).clamp(work_top, max_y),
    )
}

/// Compute the next opacity step clamped to `[0.2, 1.0]`.
pub fn clamp_opacity(current: f64, delta: f64) -> f64 {
    (((current + delta) * 100.0).round() / 100.0).clamp(0.2, 1.0)
}

/// Compute downscaled display dimensions if a decoded image exceeds `MAX_DISPLAY_EDGE`.
pub fn capped_display_dimensions(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    if longest <= MAX_DISPLAY_EDGE {
        return (width.max(1), height.max(1));
    }
    let ratio = MAX_DISPLAY_EDGE as f64 / longest as f64;
    (
        ((width as f64 * ratio).round() as u32).max(1),
        ((height as f64 * ratio).round() as u32).max(1),
    )
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DIB_RGB_COLORS,
        DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
        FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FrameRect,
        GdiAlphaBlend, HALFTONE, HBITMAP, HDC, HFONT, HGDIOBJ, InvalidateRect, PAINTSTRUCT,
        SRCCOPY, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        EnableWindow, GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
        TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ADD, VK_CONTROL, VK_DELETE, VK_DOWN,
        VK_ESCAPE, VK_LEFT, VK_MENU, VK_NUMPAD0, VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3, VK_NUMPAD4,
        VK_OEM_MINUS, VK_OEM_PLUS, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu, CreateWindowExW,
        DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetCursorPos,
        GetMessageW, GetWindowLongPtrW, GetWindowRect, HMENU, IDC_ARROW, IsWindowVisible,
        KillTimer, LWA_ALPHA, LoadCursorW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
        MF_UNCHECKED, MSG, PostThreadMessageW, RegisterClassExW, SW_HIDE, SW_SHOW,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
        SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_LEFTALIGN, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_DESTROY,
        WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP,
        WM_SETFOCUS, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::PCWSTR;

    const WM_PIN_CMD: u32 = WM_APP + 101;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const PIN_CLASS_NAME: &str = "DockMapperNativePinWindow";

    // Context menu command IDs
    const CMD_OPEN_STUDIO: u32 = 999;
    const CMD_COPY: u32 = 1001;
    const CMD_OCR: u32 = 1002;
    const CMD_SAVE: u32 = 1003;
    const CMD_TOGGLE_PASSTHROUGH: u32 = 1005;
    const CMD_RESET_SCALE: u32 = 1006;
    const CMD_CLOSE: u32 = 1007;
    const CMD_CLOSE_ALL: u32 = 1008;
    const CMD_TOGGLE_THUMBNAIL: u32 = 1009;
    const CMD_ROTATE_CCW: u32 = 1010;
    const CMD_ROTATE_CW: u32 = 1011;
    const CMD_FLIP_H: u32 = 1012;
    const CMD_FLIP_V: u32 = 1013;
    const CMD_DESTROY: u32 = 1014;
    const CMD_OPACITY_100: u32 = 1100;
    const CMD_OPACITY_80: u32 = 1080;
    const CMD_OPACITY_60: u32 = 1060;
    const CMD_OPACITY_40: u32 = 1040;
    const CMD_OPACITY_20: u32 = 1020;
    const CMD_GROUP_CLEAR: u32 = 1200;
    const CMD_GROUP_BASE: u32 = 1201;

    enum ManagerCommand {
        Create {
            app: PinContext,
            id: String,
            png: Arc<[u8]>,
            rgba: Option<image::RgbaImage>,
            x: i32,
            y: i32,
            width: u32,
            height: u32,
            options: PinOptions,
            reply: mpsc::Sender<Result<(u32, u32), String>>,
        },
        UpdatePng {
            id: String,
            png: Arc<[u8]>,
        },
        Destroy {
            id: String,
            reply: mpsc::Sender<Result<(), String>>,
        },
        Exists {
            id: String,
            reply: mpsc::Sender<bool>,
        },
        IsVisible {
            id: String,
            reply: mpsc::Sender<Result<bool, String>>,
        },
        SetVisible {
            id: String,
            visible: bool,
            reply: mpsc::Sender<Result<(), String>>,
        },
        SetEnabled {
            id: String,
            enabled: bool,
            reply: mpsc::Sender<Result<(), String>>,
        },
        ApplyOptions {
            id: String,
            options: PinOptions,
            reply: mpsc::Sender<Result<(), String>>,
        },
        GetGeometry {
            id: String,
            reply: mpsc::Sender<Result<(i32, i32, u32, u32), String>>,
        },
        SetGeometry {
            id: String,
            x: i32,
            y: i32,
            width: u32,
            height: u32,
            reply: mpsc::Sender<Result<(), String>>,
        },
        ShowToast {
            id: String,
            text: String,
        },
    }

    struct DecodedBitmap {
        hbitmap: HBITMAP,
        width: u32,
        height: u32,
        bytes: usize,
    }

    impl Drop for DecodedBitmap {
        fn drop(&mut self) {
            if !self.hbitmap.is_invalid() {
                unsafe {
                    if !(DeleteObject(HGDIOBJ(self.hbitmap.0))).as_bool() {
                        tracing::warn!("DeleteObject failed");
                    }
                }
            }
        }
    }

    fn resize_edge(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
        let side = |p: i32, length: i32| {
            let margin = 7.min(length / 3);
            if p < margin {
                -1
            } else if p >= length - margin {
                1
            } else {
                0
            }
        };
        (side(x, width), side(y, height))
    }

    struct DragState {
        start_cursor: POINT,
        start_win_x: i32,
        start_win_y: i32,
        size: (u32, u32),
        edge: (i32, i32),
        moved: bool,
    }

    struct PinEntry {
        id: String,
        app: PinContext,
        hwnd: HWND,
        png: Arc<[u8]>,
        bitmap: Option<DecodedBitmap>,
        options: PinOptions,
        transform: PinTransform,
        thumbnail_saved: Option<(i32, i32, u32, u32)>,
        focused: bool,
        hovered: bool,
        peeking: bool,
        input_override: bool,
        hovered_btn: Option<ToolbarBtn>,
        pressed_btn: Option<ToolbarBtn>,
        wheel_zoom: Option<(f64, Option<POINT>)>,
        drag: Option<DragState>,
        toast: Option<String>,
    }

    struct ThreadState {
        pins_by_id: HashMap<String, PinEntry>,
        id_by_hwnd: HashMap<isize, String>,
        font: HFONT,
        icon_font: HFONT,
    }

    thread_local! {
        static THREAD_STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
    }

    struct ManagerHandle {
        thread_id: u32,
        tx: mpsc::Sender<ManagerCommand>,
    }

    static MANAGER: OnceLock<Result<ManagerHandle, String>> = OnceLock::new();

    fn wide_null(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(Some(0))
            .collect()
    }

    fn decode_png_to_hbitmap(png: &[u8], transform: PinTransform) -> Result<DecodedBitmap, String> {
        let img = image::load_from_memory(png)
            .map_err(|e| format!("解码贴图 PNG 失败：{e}"))?
            .to_rgba8();
        rgba_to_hbitmap(img, transform)
    }

    fn rgba_to_hbitmap(
        mut img: image::RgbaImage,
        transform: PinTransform,
    ) -> Result<DecodedBitmap, String> {
        img = match transform.quarter_turns % 4 {
            1 => image::imageops::rotate90(&img),
            2 => image::imageops::rotate180(&img),
            3 => image::imageops::rotate270(&img),
            _ => img,
        };
        if transform.flip_h {
            img = image::imageops::flip_horizontal(&img);
        }
        if transform.flip_v {
            img = image::imageops::flip_vertical(&img);
        }
        let (orig_w, orig_h) = img.dimensions();
        let (disp_w, disp_h) = capped_display_dimensions(orig_w, orig_h);
        let rgba = if disp_w != orig_w || disp_h != orig_h {
            image::imageops::resize(&img, disp_w, disp_h, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: disp_w as i32,
                biHeight: -(disp_h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = null_mut();
        let hbitmap = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|e| format!("创建原生贴图位图失败：{e}"))?;

        if bits.is_null() {
            unsafe {
                if !(DeleteObject(HGDIOBJ(hbitmap.0))).as_bool() {
                    tracing::warn!("DeleteObject failed");
                }
            }
            return Err("原生贴图位图缓冲区为空".into());
        }

        let raw = rgba.as_raw();
        let pixel_count = (disp_w as usize) * (disp_h as usize);
        let dst = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4) };
        for i in 0..pixel_count {
            let o = i * 4;
            dst[o] = raw[o + 2]; // B
            dst[o + 1] = raw[o + 1]; // G
            dst[o + 2] = raw[o]; // R
            dst[o + 3] = raw[o + 3]; // A
        }

        Ok(DecodedBitmap {
            hbitmap,
            width: disp_w,
            height: disp_h,
            bytes: pixel_count * 4,
        })
    }

    fn apply_native_options_ex(hwnd: HWND, options: PinOptions, input_override: bool) {
        let alpha = (options.opacity.clamp(0.2, 1.0) * 255.0).round() as u8;
        let effective_passthrough = options.passthrough && !input_override;
        unsafe {
            if let Err(error) = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) {
                tracing::warn!(?error, "SetLayeredWindowAttributes failed");
            }
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next_ex = if effective_passthrough {
                ex_style | (WS_EX_TRANSPARENT.0 as isize)
            } else {
                ex_style & !(WS_EX_TRANSPARENT.0 as isize)
            };
            if next_ex != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
            }
            if options.passthrough {
                if (SetTimer(
                    Some(hwnd),
                    PASSTHROUGH_ALT_TIMER_ID,
                    PASSTHROUGH_ALT_POLL_MS,
                    None,
                )) == 0
                {
                    tracing::warn!("SetTimer failed");
                }
            } else {
                if let Err(error) = KillTimer(Some(hwnd), PASSTHROUGH_ALT_TIMER_ID) {
                    tracing::warn!(?error, "KillTimer failed");
                }
            }
            if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                tracing::warn!("InvalidateRect failed");
            }
        }
    }

    fn apply_native_options(hwnd: HWND, options: PinOptions) {
        apply_native_options_ex(hwnd, options, false);
    }

    fn set_pin_toast(entry: &mut PinEntry, text: impl Into<String>) {
        entry.toast = Some(text.into());
        unsafe {
            SetTimer(Some(entry.hwnd), TOAST_TIMER_ID, TOAST_DURATION_MS, None);
            if !(InvalidateRect(Some(entry.hwnd), None, false)).as_bool() {
                tracing::warn!("InvalidateRect failed");
            }
        }
    }

    fn sync_options_to_runtime(entry: &mut PinEntry, next: PinOptions) {
        entry.options = next;
        if !next.passthrough {
            entry.input_override = false;
        }
        apply_native_options_ex(entry.hwnd, next, entry.input_override);
        let state = &entry.app;
        state
            .pin_runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .options
            .insert(entry.id.clone(), next);
        pin_archive::schedule(entry.app.clone());
    }

    fn toggle_passthrough_with_feedback(entry: &mut PinEntry) {
        let mut next = entry.options;
        next.passthrough = !next.passthrough;
        if !next.passthrough {
            entry.input_override = false;
        }
        sync_options_to_runtime(entry, next);
        if next.passthrough {
            set_pin_toast(entry, "图片穿透 · 移入底部工具栏可解除");
        } else {
            set_pin_toast(entry, "已解除鼠标穿透");
        }
    }

    fn cycle_opacity(entry: &mut PinEntry) {
        let cur = (entry.options.opacity * 100.0).round() as i32;
        let next_val = if cur > 85 {
            0.75
        } else if cur > 60 {
            0.5
        } else if cur > 35 {
            0.3
        } else {
            1.0
        };
        let mut next = entry.options;
        next.opacity = next_val;
        sync_options_to_runtime(entry, next);
        set_pin_toast(
            entry,
            format!("透明度 {}%", (next_val * 100.0).round() as u32),
        );
    }

    fn execute_toolbar_action(entry: &mut PinEntry, btn: ToolbarBtn) {
        match btn {
            ToolbarBtn::Thumbnail => toggle_thumbnail(entry),
            ToolbarBtn::Opacity => cycle_opacity(entry),
            ToolbarBtn::Passthrough => toggle_passthrough_with_feedback(entry),
            ToolbarBtn::Copy => run_pin_copy(entry),
            ToolbarBtn::Ocr => run_pin_ocr(entry),
            ToolbarBtn::Close => {
                trigger_close_async(entry.app.clone(), entry.id.clone());
            }
        }
    }

    fn get_rect_tuple(hwnd: HWND) -> Result<(i32, i32, u32, u32), String> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|e| format!("读取贴图位置失败：{e}"))?;
        Ok((
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1) as u32,
            (rect.bottom - rect.top).max(1) as u32,
        ))
    }

    fn trigger_close_async(app: PinContext, id: String) {
        crate::spawn(async move {
            if let Err(error) = pin_lifecycle::close(app.clone(), id).await {
                if let Err(notify) = app.notify_error(error) {
                    tracing::warn!(%notify);
                }
            }
        });
    }

    fn trigger_destroy_async(app: PinContext, id: String) {
        crate::spawn(async move {
            if let Err(error) = pin_lifecycle::destroy_permanently(app.clone(), id).await {
                if let Err(notify) = app.notify_error(error) {
                    tracing::warn!(%notify);
                }
            }
        });
    }

    fn set_peek_mode(entry: &mut PinEntry, active: bool) {
        if entry.peeking == active {
            return;
        }
        entry.peeking = active;
        unsafe {
            let alpha = if active {
                PEEK_OPACITY_ALPHA
            } else {
                (entry.options.opacity.clamp(0.2, 1.0) * 255.0).round() as u8
            };
            if let Err(error) =
                SetLayeredWindowAttributes(entry.hwnd, COLORREF(0), alpha, LWA_ALPHA)
            {
                tracing::warn!(?error, "SetLayeredWindowAttributes failed");
            }
        }
    }

    fn toggle_thumbnail(entry: &mut PinEntry) {
        let Ok((cur_x, cur_y, cur_w, cur_h)) = get_rect_tuple(entry.hwnd) else {
            return;
        };
        if let Some((_, _, saved_w, saved_h)) = entry.thumbnail_saved.take() {
            let req = PinWindowGeometryRequest {
                x: cur_x as f64,
                y: cur_y as f64,
                width: saved_w as f64,
                height: saved_h as f64,
                scale: 1.0,
                sequence: 0,
            };
            let (nx, ny) = if let Some(wa) = work_area_for(req) {
                compute_arrow_nudge(
                    cur_x, cur_y, saved_w, saved_h, 0, 0, wa.left, wa.top, wa.right, wa.bottom,
                )
            } else {
                (cur_x, cur_y)
            };
            unsafe {
                if let Err(error) = SetWindowPos(
                    entry.hwnd,
                    None,
                    nx,
                    ny,
                    saved_w as i32,
                    saved_h as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) {
                    tracing::warn!(?error, "SetWindowPos failed");
                }
                if !(InvalidateRect(Some(entry.hwnd), None, false)).as_bool() {
                    tracing::warn!("InvalidateRect failed");
                }
            }
            set_pin_toast(entry, "已展开贴图");
        } else {
            entry.thumbnail_saved = Some((cur_x, cur_y, cur_w, cur_h));
            unsafe {
                if let Err(error) = SetWindowPos(
                    entry.hwnd,
                    None,
                    cur_x,
                    cur_y,
                    THUMBNAIL_SIZE as i32,
                    THUMBNAIL_SIZE as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ) {
                    tracing::warn!(?error, "SetWindowPos failed");
                }
                if !(InvalidateRect(Some(entry.hwnd), None, false)).as_bool() {
                    tracing::warn!("InvalidateRect failed");
                }
            }
        }
        pin_archive::schedule(entry.app.clone());
    }

    fn apply_transform(
        entry: &mut PinEntry,
        next_transform: PinTransform,
        swap_axes: bool,
        label: &str,
    ) {
        if entry.thumbnail_saved.is_some() {
            toggle_thumbnail(entry);
        }
        let Ok(bmp) = decode_png_to_hbitmap(entry.png.as_ref(), next_transform) else {
            set_pin_toast(entry, "图像变换失败");
            return;
        };
        entry.transform = next_transform;
        entry.bitmap = Some(bmp);
        if swap_axes {
            if let Ok((x, y, w, h)) = get_rect_tuple(entry.hwnd) {
                let next_w = h.max(1);
                let next_h = w.max(1);
                let cx = x + (w as i32) / 2;
                let cy = y + (h as i32) / 2;
                let next_x = cx - (next_w as i32) / 2;
                let next_y = cy - (next_h as i32) / 2;
                let req = PinWindowGeometryRequest {
                    x: next_x as f64,
                    y: next_y as f64,
                    width: next_w as f64,
                    height: next_h as f64,
                    scale: 1.0,
                    sequence: 0,
                };
                let (nx, ny) = if let Some(wa) = work_area_for(req) {
                    compute_arrow_nudge(
                        next_x, next_y, next_w, next_h, 0, 0, wa.left, wa.top, wa.right, wa.bottom,
                    )
                } else {
                    (next_x, next_y)
                };
                unsafe {
                    if let Err(error) = SetWindowPos(
                        entry.hwnd,
                        None,
                        nx,
                        ny,
                        next_w as i32,
                        next_h as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    ) {
                        tracing::warn!(?error, "SetWindowPos failed");
                    }
                }
                let state = &entry.app;
                let mut runtime = state.pin_runtime.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(geom) = runtime.geometries.get_mut(&entry.id) {
                    std::mem::swap(&mut geom.base_width, &mut geom.base_height);
                }
            }
        }
        unsafe {
            if !(InvalidateRect(Some(entry.hwnd), None, false)).as_bool() {
                tracing::warn!("InvalidateRect failed");
            }
        }
        set_pin_toast(entry, label);
    }

    fn reset_view(entry: &mut PinEntry) {
        if entry.thumbnail_saved.is_some() {
            toggle_thumbnail(entry);
        }
        if !entry.transform.is_identity() {
            let swap_axes = entry.transform.quarter_turns % 2 == 1;
            apply_transform(entry, PinTransform::default(), swap_axes, "已重置视图");
        }
        apply_zoom(entry, 1.0, None, Some(1.0));
    }

    fn apply_zoom(
        entry: &mut PinEntry,
        factor: f64,
        anchor: Option<POINT>,
        absolute_scale: Option<f64>,
    ) {
        let Ok((x, y, width, height)) = get_rect_tuple(entry.hwnd) else {
            return;
        };
        let runtime_geom = {
            let state = &entry.app;
            let mut runtime = state.pin_runtime.lock().unwrap_or_else(|e| e.into_inner());
            *runtime
                .geometries
                .entry(entry.id.clone())
                .or_insert(PinGeometryRuntime {
                    base_width: width.max(1),
                    base_height: height.max(1),
                    sequence: 0,
                })
        };
        let current_scale = width as f64 / runtime_geom.base_width.max(1) as f64;
        let next_scale = absolute_scale
            .unwrap_or_else(|| current_scale * factor)
            .clamp(0.25, 4.0);
        let next_w = (runtime_geom.base_width as f64 * next_scale)
            .round()
            .max(1.0);
        let next_h = (runtime_geom.base_height as f64 * next_scale)
            .round()
            .max(1.0);

        let (next_x, next_y) = if let Some(pt) = anchor {
            let rx = ((pt.x - x) as f64 / width.max(1) as f64).clamp(0.0, 1.0);
            let ry = ((pt.y - y) as f64 / height.max(1) as f64).clamp(0.0, 1.0);
            (pt.x as f64 - next_w * rx, pt.y as f64 - next_h * ry)
        } else {
            (
                x as f64 + (width as f64 - next_w) / 2.0,
                y as f64 + (height as f64 - next_h) / 2.0,
            )
        };

        let request = PinWindowGeometryRequest {
            x: next_x,
            y: next_y,
            width: next_w,
            height: next_h,
            scale: next_scale,
            sequence: runtime_geom.sequence + 1,
        };
        let Some(work_area) = work_area_for(request) else {
            return;
        };
        let Ok(applied) = fit_pin_geometry(request, runtime_geom, work_area) else {
            return;
        };
        unsafe {
            if let Err(error) = SetWindowPos(
                entry.hwnd,
                None,
                applied.x,
                applied.y,
                applied.width as i32,
                applied.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) {
                tracing::warn!(?error, "SetWindowPos failed");
            }
            if !(InvalidateRect(Some(entry.hwnd), None, false)).as_bool() {
                tracing::warn!("InvalidateRect failed");
            }
        }
        {
            let state = &entry.app;
            let mut runtime = state.pin_runtime.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(geom) = runtime.geometries.get_mut(&entry.id) {
                geom.sequence = applied.sequence;
            }
        }
        set_pin_toast(
            entry,
            format!("{}%", (applied.scale * 100.0).round() as u32),
        );
        pin_archive::schedule(entry.app.clone());
    }

    fn apply_nudge(entry: &mut PinEntry, dx: i32, dy: i32) {
        let Ok((x, y, width, height)) = get_rect_tuple(entry.hwnd) else {
            return;
        };
        let req = PinWindowGeometryRequest {
            x: x as f64,
            y: y as f64,
            width: width as f64,
            height: height as f64,
            scale: 1.0,
            sequence: 0,
        };
        let (nx, ny) = if let Some(wa) = work_area_for(req) {
            compute_arrow_nudge(
                x, y, width, height, dx, dy, wa.left, wa.top, wa.right, wa.bottom,
            )
        } else {
            (x + dx, y + dy)
        };
        if nx != x || ny != y {
            unsafe {
                if let Err(error) = SetWindowPos(
                    entry.hwnd,
                    None,
                    nx,
                    ny,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                ) {
                    tracing::warn!(?error, "SetWindowPos failed");
                }
            }
            pin_archive::schedule(entry.app.clone());
        }
    }

    fn run_pin_copy(entry: &mut PinEntry) {
        let png = Arc::clone(&entry.png);
        let id = entry.id.clone();
        crate::spawn(async move {
            match crate::capture::clipboard::write_png(png.as_ref()) {
                Ok(()) => show_toast(&id, "已复制图片"),
                Err(error) => show_toast(&id, format!("复制失败：{error}")),
            }
        });
    }

    fn run_pin_save(entry: &mut PinEntry) {
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::SaveRequested {
                pin_id: entry.id.clone(),
                png: entry.png.clone(),
            },
        ));
        set_pin_toast(entry, "已请求保存图片");
    }
    fn run_pin_ocr(entry: &mut PinEntry) {
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::OcrRequested {
                pin_id: entry.id.clone(),
                png: entry.png.clone(),
            },
        ));
        set_pin_toast(entry, "正在识别文字…");
    }
    fn open_in_studio(entry: &mut PinEntry) {
        let app = entry.app.clone();
        let id = entry.id.clone();
        crate::spawn(async move {
            match app
                .persist_one(&id, false)
                .and_then(|_| app.repository.image_path(&id))
            {
                Ok(image_path) => app.events.send(crate::events::AppEvent::PinAction(
                    crate::events::PinEvent::OpenInStudio {
                        pin_id: id,
                        image_path,
                    },
                )),
                Err(error) => {
                    show_toast(&id, format!("打开工作台失败：{error}"));
                    app.events.report("pin", error);
                }
            }
        });
    }

    fn show_context_menu(key: isize, screen_pt: POINT) {
        let snapshot = THREAD_STATE.with(|cell| {
            let state = cell.try_borrow().ok()?;
            let st = state.as_ref()?;
            let id = st.id_by_hwnd.get(&key)?;
            let entry = st.pins_by_id.get(id)?;
            Some((
                entry.id.clone(),
                entry.app.clone(),
                entry.hwnd,
                entry.options,
                entry.thumbnail_saved.is_some(),
            ))
        });
        let Some((pin_id, app, hwnd, options, is_thumbnail)) = snapshot else {
            return;
        };

        let groups = match app.repository.groups() {
            Ok(groups) => groups,
            Err(error) => {
                app.events.report("pin-groups", error);
                Vec::new()
            }
        };
        let current_group_id = groups
            .iter()
            .find(|g| g.member_pin_ids.iter().any(|pid| pid == &pin_id))
            .map(|g| g.id.clone());

        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let append = |m: HMENU, flags, id: usize, label: &str| {
                let w = wide_null(label);
                if let Err(error) = AppendMenuW(m, flags, id, PCWSTR(w.as_ptr())) {
                    tracing::warn!(?error, "AppendMenuW failed");
                }
            };

            append(menu, MF_STRING, CMD_COPY as usize, "复制图片\tCtrl+C");
            append(menu, MF_STRING, CMD_OCR as usize, "识别文字 (OCR)\tCtrl+O");
            append(menu, MF_STRING, CMD_SAVE as usize, "保存图片\tCtrl+S");
            append(menu, MF_STRING, CMD_OPEN_STUDIO as usize, "在工作台编辑");
            if let Err(error) = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) {
                tracing::warn!(?error, "AppendMenuW failed");
            }

            let thumb_label = if is_thumbnail {
                "展开原图\t双击"
            } else {
                "折叠为缩略图\t双击"
            };
            append(menu, MF_STRING, CMD_TOGGLE_THUMBNAIL as usize, thumb_label);

            // Opacity submenu
            if let Ok(opacity_menu) = CreatePopupMenu() {
                let pct = (options.opacity * 100.0).round() as u32;
                for (val, cmd, label) in [
                    (100, CMD_OPACITY_100, "100%（不透明）"),
                    (80, CMD_OPACITY_80, "80%"),
                    (60, CMD_OPACITY_60, "60%"),
                    (40, CMD_OPACITY_40, "40%"),
                    (20, CMD_OPACITY_20, "20%"),
                ] {
                    let check = if (pct as i32 - val as i32).abs() <= 5 {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                    append(opacity_menu, MF_STRING | check, cmd as usize, label);
                }
                let w = wide_null(&format!("透明度 ({pct}%)"));
                if let Err(error) =
                    AppendMenuW(menu, MF_POPUP, opacity_menu.0 as usize, PCWSTR(w.as_ptr()))
                {
                    tracing::warn!(?error, "AppendMenuW failed");
                }
            }

            // Rotate & Flip submenu
            if let Ok(transform_menu) = CreatePopupMenu() {
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_ROTATE_CCW as usize,
                    "逆时针旋转 90°\t1",
                );
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_ROTATE_CW as usize,
                    "顺时针旋转 90°\t2",
                );
                if let Err(error) = AppendMenuW(transform_menu, MF_SEPARATOR, 0, PCWSTR::null()) {
                    tracing::warn!(?error, "AppendMenuW failed");
                }
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_FLIP_H as usize,
                    "水平翻转\t3",
                );
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_FLIP_V as usize,
                    "垂直翻转\t4",
                );
                let w = wide_null("旋转与翻转");
                if let Err(error) = AppendMenuW(
                    menu,
                    MF_POPUP,
                    transform_menu.0 as usize,
                    PCWSTR(w.as_ptr()),
                ) {
                    tracing::warn!(?error, "AppendMenuW failed");
                }
            }

            let pass_flag = if options.passthrough {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            append(
                menu,
                MF_STRING | pass_flag,
                CMD_TOGGLE_PASSTHROUGH as usize,
                "鼠标穿透\tT",
            );
            append(
                menu,
                MF_STRING,
                CMD_RESET_SCALE as usize,
                "重置视图 (100%)\t0",
            );

            // Pin groups submenu
            if !groups.is_empty() {
                if let Ok(group_menu) = CreatePopupMenu() {
                    if current_group_id.is_some() {
                        append(
                            group_menu,
                            MF_STRING,
                            CMD_GROUP_CLEAR as usize,
                            "移出当前分组",
                        );
                        if let Err(error) = AppendMenuW(group_menu, MF_SEPARATOR, 0, PCWSTR::null())
                        {
                            tracing::warn!(?error, "AppendMenuW failed");
                        }
                    }
                    for (idx, group) in groups.iter().enumerate() {
                        let checked = if current_group_id.as_deref() == Some(group.id.as_str()) {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        };
                        append(
                            group_menu,
                            MF_STRING | checked,
                            (CMD_GROUP_BASE as usize) + idx,
                            &group.name,
                        );
                    }
                    let w = wide_null("贴图分组");
                    if let Err(error) =
                        AppendMenuW(menu, MF_POPUP, group_menu.0 as usize, PCWSTR(w.as_ptr()))
                    {
                        tracing::warn!(?error, "AppendMenuW failed");
                    }
                }
            }

            if let Err(error) = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) {
                tracing::warn!(?error, "AppendMenuW failed");
            }
            append(
                menu,
                MF_STRING,
                CMD_CLOSE as usize,
                "关闭并归档\t中键 / Esc",
            );
            append(menu, MF_STRING, CMD_DESTROY as usize, "彻底销毁\tDel");
            append(menu, MF_STRING, CMD_CLOSE_ALL as usize, "关闭全部贴图");

            // TrackPopupMenuEx runs a nested modal message loop; THREAD_STATE is NOT borrowed here!
            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
            let _previous_state = SetFocus(Some(hwnd));
            let selected = TrackPopupMenuEx(
                menu,
                (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
                screen_pt.x,
                screen_pt.y,
                hwnd,
                None,
            )
            .0 as u32;
            if let Err(error) = DestroyMenu(menu) {
                tracing::warn!(?error, "DestroyMenu failed");
            }
            selected
        };

        if cmd == 0 {
            return;
        }
        THREAD_STATE.with(|cell| {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return;
            };
            let Some(st) = state.as_mut() else {
                return;
            };
            let Some(entry) = st.pins_by_id.get_mut(&pin_id) else {
                return;
            };
            match cmd {
                CMD_OPEN_STUDIO => open_in_studio(entry),
                CMD_COPY => run_pin_copy(entry),
                CMD_OCR => run_pin_ocr(entry),
                CMD_SAVE => run_pin_save(entry),
                CMD_TOGGLE_PASSTHROUGH => toggle_passthrough_with_feedback(entry),
                CMD_TOGGLE_THUMBNAIL => toggle_thumbnail(entry),
                CMD_ROTATE_CCW => {
                    let mut t = entry.transform;
                    t.rotate_ccw();
                    apply_transform(entry, t, true, "逆时针旋转 90°");
                }
                CMD_ROTATE_CW => {
                    let mut t = entry.transform;
                    t.rotate_cw();
                    apply_transform(entry, t, true, "顺时针旋转 90°");
                }
                CMD_FLIP_H => {
                    let mut t = entry.transform;
                    t.toggle_flip_h();
                    apply_transform(entry, t, false, "水平翻转");
                }
                CMD_FLIP_V => {
                    let mut t = entry.transform;
                    t.toggle_flip_v();
                    apply_transform(entry, t, false, "垂直翻转");
                }
                CMD_RESET_SCALE => reset_view(entry),
                CMD_OPACITY_100 => {
                    let mut next = entry.options;
                    next.opacity = 1.0;
                    sync_options_to_runtime(entry, next);
                    set_pin_toast(entry, "透明度 100%");
                }
                CMD_OPACITY_80 => {
                    let mut next = entry.options;
                    next.opacity = 0.8;
                    sync_options_to_runtime(entry, next);
                    set_pin_toast(entry, "透明度 80%");
                }
                CMD_OPACITY_60 => {
                    let mut next = entry.options;
                    next.opacity = 0.6;
                    sync_options_to_runtime(entry, next);
                    set_pin_toast(entry, "透明度 60%");
                }
                CMD_OPACITY_40 => {
                    let mut next = entry.options;
                    next.opacity = 0.4;
                    sync_options_to_runtime(entry, next);
                    set_pin_toast(entry, "透明度 40%");
                }
                CMD_OPACITY_20 => {
                    let mut next = entry.options;
                    next.opacity = 0.2;
                    sync_options_to_runtime(entry, next);
                    set_pin_toast(entry, "透明度 20%");
                }
                CMD_GROUP_CLEAR => match entry.app.repository.assign_group(&entry.id, None) {
                    Ok(()) => set_pin_toast(entry, "已移出分组"),
                    Err(error) => set_pin_toast(entry, format!("分组保存失败：{error}")),
                },
                c if c >= CMD_GROUP_BASE && (c - CMD_GROUP_BASE) < groups.len() as u32 => {
                    let group = &groups[(c - CMD_GROUP_BASE) as usize];
                    match entry
                        .app
                        .repository
                        .assign_group(&entry.id, Some(&group.id))
                    {
                        Ok(()) => set_pin_toast(entry, format!("已归入「{}」", group.name)),
                        Err(error) => set_pin_toast(entry, format!("分组保存失败：{error}")),
                    }
                }
                CMD_CLOSE => trigger_close_async(entry.app.clone(), entry.id.clone()),
                CMD_DESTROY => trigger_destroy_async(entry.app.clone(), entry.id.clone()),
                CMD_CLOSE_ALL => {
                    let app = entry.app.clone();
                    crate::spawn(async move {
                        if let Err(error) = app.close_all() {
                            app.events.report("pin", error);
                        }
                    });
                }
                _ => {}
            }
        });
    }

    /// Alpha-blend a smooth anti-aliased translucent rounded rectangle onto `hdc`.
    unsafe fn blend_rounded_rect(
        hdc: HDC,
        rc: RECT,
        radius: f32,
        fill_rgba: (u8, u8, u8, u8),
        border_rgba: Option<(u8, u8, u8, u8)>,
    ) {
        let w = (rc.right - rc.left).max(0);
        let h = (rc.bottom - rc.top).max(0);
        if w <= 0 || h <= 0 {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = null_mut();
        let Ok(dib) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return;
        };
        if bits.is_null() {
            if !(DeleteObject(HGDIOBJ(dib.0))).as_bool() {
                tracing::warn!("DeleteObject failed");
            }
            return;
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w as usize) * (h as usize) * 4);
        let hw = w as f32 * 0.5;
        let hh = h as f32 * 0.5;
        let r = radius.min(hw).min(hh);
        let (fr, fg, fb, fa) = (
            fill_rgba.0 as f32,
            fill_rgba.1 as f32,
            fill_rgba.2 as f32,
            fill_rgba.3 as f32 / 255.0,
        );

        for py in 0..h {
            let dy = (py as f32 + 0.5 - hh).abs() - (hh - r);
            for px in 0..w {
                let dx = (px as f32 + 0.5 - hw).abs() - (hw - r);
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                let offset = ((py * w + px) as usize) * 4;
                if cov <= 0.0 {
                    dst[offset] = 0;
                    dst[offset + 1] = 0;
                    dst[offset + 2] = 0;
                    dst[offset + 3] = 0;
                    continue;
                }
                let mut r_out = fr;
                let mut g_out = fg;
                let mut b_out = fb;
                let mut a_out = fa * cov;
                if let Some((br, bg, bb, ba)) = border_rgba {
                    // Subtle 1px inner hairline border
                    let border_cov = ((dist + 1.25).clamp(0.0, 1.0)) * cov;
                    if border_cov > 0.0 {
                        let ba_f = (ba as f32 / 255.0) * border_cov;
                        let inv = 1.0 - ba_f;
                        r_out = br as f32 * ba_f + r_out * inv;
                        g_out = bg as f32 * ba_f + g_out * inv;
                        b_out = bb as f32 * ba_f + b_out * inv;
                        a_out = (ba_f + a_out * inv).min(1.0);
                    }
                }
                dst[offset] = (b_out * a_out).round().clamp(0.0, 255.0) as u8;
                dst[offset + 1] = (g_out * a_out).round().clamp(0.0, 255.0) as u8;
                dst[offset + 2] = (r_out * a_out).round().clamp(0.0, 255.0) as u8;
                dst[offset + 3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }

        let mem_dc = CreateCompatibleDC(Some(hdc));
        if !mem_dc.is_invalid() {
            let prev = SelectObject(mem_dc, HGDIOBJ(dib.0));
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if !(GdiAlphaBlend(hdc, rc.left, rc.top, w, h, mem_dc, 0, 0, w, h, blend)).as_bool() {
                tracing::warn!("GdiAlphaBlend failed");
            }
            SelectObject(mem_dc, prev);
            if !(DeleteDC(mem_dc)).as_bool() {
                tracing::warn!("DeleteDC failed");
            }
        }
        if !(DeleteObject(HGDIOBJ(dib.0))).as_bool() {
            tracing::warn!("DeleteObject failed");
        }
    }

    fn paint_pin(entry: &PinEntry, font: HFONT, icon_font: HFONT) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(entry.hwnd, &mut ps);
            let mut client = RECT::default();
            if let Err(error) =
                windows::Win32::UI::WindowsAndMessaging::GetClientRect(entry.hwnd, &mut client)
            {
                tracing::warn!(
                    ?error,
                    "windows::Win32::UI::WindowsAndMessaging::GetClientRect failed"
                );
            }
            let dst_w = (client.right - client.left).max(1);
            let dst_h = (client.bottom - client.top).max(1);

            if let Some(bmp) = &entry.bitmap {
                let mem_dc = CreateCompatibleDC(Some(hdc));
                if !mem_dc.is_invalid() {
                    let prev = SelectObject(mem_dc, HGDIOBJ(bmp.hbitmap.0));
                    SetStretchBltMode(hdc, HALFTONE);
                    if !(StretchBlt(
                        hdc,
                        0,
                        0,
                        dst_w,
                        dst_h,
                        Some(mem_dc),
                        0,
                        0,
                        bmp.width as i32,
                        bmp.height as i32,
                        SRCCOPY,
                    ))
                    .as_bool()
                    {
                        tracing::warn!("StretchBlt failed");
                    }
                    SelectObject(mem_dc, prev);
                    if !(DeleteDC(mem_dc)).as_bool() {
                        tracing::warn!("DeleteDC failed");
                    }
                }
            }

            let border_color = if entry.options.passthrough {
                COLORREF(0x00D4B606) // RGB(6, 182, 212) cyan
            } else if entry.focused || entry.hovered || entry.thumbnail_saved.is_some() {
                COLORREF(0x00FF7716) // RGB(22, 119, 255) accent
            } else {
                COLORREF(0x0052525B)
            };
            let brush = CreateSolidBrush(border_color);
            if !brush.is_invalid() {
                FrameRect(hdc, &client, brush);
                if entry.options.passthrough || entry.focused || entry.thumbnail_saved.is_some() {
                    let inner = RECT {
                        left: client.left + 1,
                        top: client.top + 1,
                        right: (client.right - 1).max(client.left + 1),
                        bottom: (client.bottom - 1).max(client.top + 1),
                    };
                    FrameRect(hdc, &inner, brush);
                }
                if !(DeleteObject(HGDIOBJ(brush.0))).as_bool() {
                    tracing::warn!("DeleteObject failed");
                }
            }

            // Hover / Alt-override frosted translucent Fluent pill at bottom-center
            if (entry.hovered || entry.input_override) && entry.thumbnail_saved.is_none() {
                let layout = compute_toolbar_layout(dst_w, dst_h);
                if let (Some((_, first)), Some((_, last))) = (layout.first(), layout.last()) {
                    let bar_rect = RECT {
                        left: first.0 - 4,
                        top: first.1 - 4,
                        right: last.2 + 4,
                        bottom: last.3 + 4,
                    };
                    blend_rounded_rect(
                        hdc,
                        bar_rect,
                        10.0,
                        (24, 24, 27, 212),
                        Some((255, 255, 255, 38)),
                    );

                    let prev_icon_font = if !icon_font.is_invalid() {
                        Some(SelectObject(hdc, HGDIOBJ(icon_font.0)))
                    } else {
                        None
                    };
                    SetBkMode(hdc, TRANSPARENT);
                    let mut hovered_rect: Option<(ToolbarBtn, RECT)> = None;
                    for &(btn, (l, t, r, b)) in &layout {
                        let mut rc = RECT {
                            left: l,
                            top: t,
                            right: r,
                            bottom: b,
                        };
                        let is_hovered = entry.hovered_btn == Some(btn);
                        if is_hovered {
                            hovered_rect = Some((btn, rc));
                        }
                        let is_active = match btn {
                            ToolbarBtn::Passthrough => entry.options.passthrough,
                            ToolbarBtn::Opacity => (entry.options.opacity * 100.0).round() < 99.0,
                            _ => false,
                        };
                        let btn_bg = if btn == ToolbarBtn::Close && is_hovered {
                            Some((225, 59, 59, 220)) // soft red
                        } else if btn == ToolbarBtn::Passthrough && is_active {
                            Some((6, 182, 212, 225)) // cyan
                        } else if is_hovered {
                            Some((255, 255, 255, 42))
                        } else if is_active {
                            Some((255, 255, 255, 28))
                        } else {
                            None
                        };
                        if let Some(rgba) = btn_bg {
                            blend_rounded_rect(hdc, rc, 6.0, rgba, None);
                        }
                        if let Some(mask) = pin_toolbar_icon_mask(btn, entry.options) {
                            blend_glyph_mask(hdc, rc, mask, (255, 255, 255));
                        } else {
                            SetTextColor(hdc, COLORREF(0x00FFFFFF));
                            let mut wg = wide_null(btn.fluent_glyph(entry.options));
                            let glen = wg.len().saturating_sub(1);
                            DrawTextW(
                                hdc,
                                &mut wg[..glen],
                                &mut rc,
                                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                            );
                        }
                    }
                    if let Some(prev) = prev_icon_font {
                        SelectObject(hdc, prev);
                    }

                    // Centered anti-aliased tooltip pill directly above the hovered icon
                    if let Some((hbtn, btn_rc)) = hovered_rect {
                        let prev_font = if !font.is_invalid() {
                            Some(SelectObject(hdc, HGDIOBJ(font.0)))
                        } else {
                            None
                        };
                        SetBkMode(hdc, TRANSPARENT);
                        let tip = hbtn.label(entry.options);
                        let tip_w = ((tip.chars().count() as i32) * 12 + 18)
                            .clamp(46, (dst_w - 12).max(46));
                        let tip_h = 22;
                        let btn_cx = (btn_rc.left + btn_rc.right) / 2;
                        let tip_left = (btn_cx - tip_w / 2).clamp(6, (dst_w - tip_w - 6).max(6));
                        let tip_top = bar_rect.top - tip_h - 5;
                        if tip_top >= 4 {
                            let mut tip_rc = RECT {
                                left: tip_left,
                                top: tip_top,
                                right: (tip_left + tip_w).min(dst_w - 6),
                                bottom: tip_top + tip_h,
                            };
                            blend_rounded_rect(
                                hdc,
                                tip_rc,
                                6.0,
                                (24, 24, 27, 224),
                                Some((255, 255, 255, 32)),
                            );
                            SetTextColor(hdc, COLORREF(0x00F4F4F5));
                            let mut wt = wide_null(tip);
                            let tlen = wt.len().saturating_sub(1);
                            DrawTextW(
                                hdc,
                                &mut wt[..tlen],
                                &mut tip_rc,
                                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                            );
                        }
                        if let Some(prev) = prev_font {
                            SelectObject(hdc, prev);
                        }
                    }
                }
            }

            // Optional floating toast pill at top center (never overlaps bottom toolbar)
            if let Some(text) = &entry.toast {
                let pill_w =
                    ((text.chars().count() as i32) * 11 + 28).clamp(80, (dst_w - 16).max(80));
                let pill_h = 28;
                let left = ((dst_w - pill_w) / 2).max(4);
                let top = 10.min((dst_h - pill_h).max(2));
                let mut pill_rect = RECT {
                    left,
                    top,
                    right: (left + pill_w).min(dst_w - 4),
                    bottom: (top + pill_h).min(dst_h - 4),
                };
                blend_rounded_rect(
                    hdc,
                    pill_rect,
                    8.0,
                    (24, 24, 27, 226),
                    Some((255, 255, 255, 34)),
                );
                let prev_font = if !font.is_invalid() {
                    Some(SelectObject(hdc, HGDIOBJ(font.0)))
                } else {
                    None
                };
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00FFFFFF));
                let mut wtext = wide_null(text);
                let len = wtext.len().saturating_sub(1);
                DrawTextW(
                    hdc,
                    &mut wtext[..len],
                    &mut pill_rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                if let Some(prev) = prev_font {
                    SelectObject(hdc, prev);
                }
            }

            if !(EndPaint(entry.hwnd, &ps)).as_bool() {
                tracing::warn!("EndPaint failed");
            }
        }
    }

    unsafe fn blend_glyph_mask(hdc: HDC, rc: RECT, mask: &MonochromeGlyphMask, rgb: (u8, u8, u8)) {
        let w = mask.width as i32;
        let h = mask.height as i32;
        if w <= 0 || h <= 0 || mask.alpha.len() < (w * h) as usize {
            return;
        }
        let dst_x = rc.left + ((rc.right - rc.left) - w) / 2;
        let dst_y = rc.top + ((rc.bottom - rc.top) - h) / 2;
        let mem_dc = CreateCompatibleDC(Some(hdc));
        if mem_dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return;
        };
        if !bits.is_null() {
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            let (r, g, b) = (rgb.0 as u32, rgb.1 as u32, rgb.2 as u32);
            for i in 0..(w * h) as usize {
                let a = mask.alpha[i] as u32;
                let off = i * 4;
                dst[off] = ((b * a + 127) / 255) as u8;
                dst[off + 1] = ((g * a + 127) / 255) as u8;
                dst[off + 2] = ((r * a + 127) / 255) as u8;
                dst[off + 3] = a as u8;
            }
            let prev = SelectObject(mem_dc, HGDIOBJ(dib.0));
            let bf = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = GdiAlphaBlend(hdc, dst_x, dst_y, w, h, mem_dc, 0, 0, w, h, bf);
            SelectObject(mem_dc, prev);
        }
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mem_dc);
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wnd_proc_inner(hwnd, msg, wparam, lparam)
        }))
        .unwrap_or_else(|_| {
            tracing::error!(msg, "native pin wnd_proc caught panic");
            DefWindowProcW(hwnd, msg, wparam, lparam)
        })
    }

    unsafe fn wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let key = hwnd.0 as isize;
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                THREAD_STATE.with(|cell| {
                    let Ok(state) = cell.try_borrow() else {
                        return;
                    };
                    if let Some(st) = state.as_ref() {
                        if let Some(id) = st.id_by_hwnd.get(&key) {
                            if let Some(entry) = st.pins_by_id.get(id) {
                                paint_pin(entry, st.font, st.icon_font);
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_SETFOCUS => {
                let mut repaint = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    entry.focused = true;
                                    repaint = true;
                                }
                            }
                        }
                    }
                });
                if repaint {
                    if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                        tracing::warn!("InvalidateRect failed");
                    }
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                let mut repaint = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    entry.focused = false;
                                    set_peek_mode(entry, false);
                                    repaint = true;
                                }
                            }
                        }
                    }
                });
                if repaint {
                    if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                        tracing::warn!("InvalidateRect failed");
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == ZOOM_TIMER_ID => {
                let mut finished = true;
                THREAD_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return;
                    };
                    let Some(st) = state.as_mut() else { return };
                    let Some(id) = st.id_by_hwnd.get(&key) else {
                        return;
                    };
                    let Some(entry) = st.pins_by_id.get_mut(id) else {
                        return;
                    };
                    if let Some((remaining, anchor)) = entry.wheel_zoom.take() {
                        let step = if remaining.abs() < 0.004 {
                            remaining
                        } else {
                            remaining * 0.36
                        };
                        if step != remaining {
                            entry.wheel_zoom = Some((remaining - step, anchor));
                            finished = false;
                        }
                        apply_zoom(entry, step.exp(), anchor, None);
                    }
                });
                if finished {
                    if let Err(error) = KillTimer(Some(hwnd), ZOOM_TIMER_ID) {
                        tracing::warn!(?error, "停止贴图缩放动画失败");
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TOAST_TIMER_ID {
                    if let Err(error) = KillTimer(Some(hwnd), TOAST_TIMER_ID) {
                        tracing::warn!(?error, "KillTimer failed");
                    }
                    let mut repaint = false;
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        entry.toast = None;
                                        repaint = true;
                                    }
                                }
                            }
                        }
                    });
                    if repaint {
                        if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                            tracing::warn!("InvalidateRect failed");
                        }
                    }
                    return LRESULT(0);
                }
                if wparam.0 == PASSTHROUGH_ALT_TIMER_ID {
                    let alt_down = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                    // WS_EX_TRANSPARENT suppresses mouse-move messages. Poll screen coordinates
                    // and restore hit testing only while the pointer is over the toolbar.
                    let mut pt = POINT::default();
                    let (inside, over_bar, button) =
                        match (GetCursorPos(&mut pt), get_rect_tuple(hwnd)) {
                            (Ok(()), Ok((x, y, w, h))) => {
                                let (x, y) = (pt.x - x, pt.y - y);
                                let inside =
                                    (0..w as i32).contains(&x) && (0..h as i32).contains(&y);
                                let over_bar = inside && in_toolbar(w as i32, h as i32, x, y);
                                let button = if over_bar {
                                    hit_test_toolbar(w as i32, h as i32, x, y)
                                } else {
                                    None
                                };
                                (inside, over_bar, button)
                            }
                            _ => (false, false, None),
                        };
                    let mut update: Option<(PinOptions, bool)> = None;
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        if !entry.options.passthrough {
                                            entry.input_override = false;
                                            if let Err(error) =
                                                KillTimer(Some(hwnd), PASSTHROUGH_ALT_TIMER_ID)
                                            {
                                                tracing::warn!(?error, "KillTimer failed");
                                            }
                                        } else {
                                            let button =
                                                button.filter(|_| entry.thumbnail_saved.is_none());
                                            let interactive = alt_down
                                                || (over_bar && entry.thumbnail_saved.is_none());
                                            if entry.input_override != interactive
                                                || entry.hovered != inside
                                                || entry.hovered_btn != button
                                            {
                                                if !interactive {
                                                    entry.pressed_btn = None;
                                                }
                                                entry.input_override = interactive;
                                                entry.hovered = inside;
                                                entry.hovered_btn = button;
                                                update = Some((entry.options, interactive));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
                    if let Some((opts, override_active)) = update {
                        apply_native_options_ex(hwnd, opts, override_active);
                    }
                    return LRESULT(0);
                }
            }
            // Keep the physical bitmap size when Windows proposes a new DPI rectangle.
            windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => return LRESULT(0),
            WM_LBUTTONDOWN => {
                use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOMOVE};
                if let Err(error) = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                ) {
                    tracing::warn!(?error, "提升贴图失败");
                }
                let _previous_state = SetFocus(Some(hwnd));
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                if let Err(error) =
                    windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                {
                    tracing::warn!(
                        ?error,
                        "windows::Win32::UI::WindowsAndMessaging::GetClientRect failed"
                    );
                }
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                let mut should_capture = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if (entry.hovered || entry.input_override)
                                        && entry.thumbnail_saved.is_none()
                                        && hit_btn.is_some()
                                    {
                                        entry.pressed_btn = hit_btn;
                                        return;
                                    }
                                    entry.pressed_btn = None;
                                    if entry.options.passthrough
                                        && in_toolbar(client.right, client.bottom, cx, cy)
                                    {
                                        return;
                                    }
                                    entry.wheel_zoom = None;
                                    let mut pt = POINT::default();
                                    if GetCursorPos(&mut pt).is_ok() {
                                        if let Ok((wx, wy, w, h)) = get_rect_tuple(hwnd) {
                                            entry.drag = Some(DragState {
                                                start_cursor: pt,
                                                start_win_x: wx,
                                                start_win_y: wy,
                                                edge: if entry.thumbnail_saved.is_none() {
                                                    resize_edge(cx, cy, w as i32, h as i32)
                                                } else {
                                                    (0, 0)
                                                },
                                                size: (w, h),
                                                moved: false,
                                            });
                                            should_capture = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
                if should_capture {
                    SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                use windows::Win32::UI::WindowsAndMessaging::{
                    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, SetCursor,
                };
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                if let Err(error) =
                    windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                {
                    tracing::warn!(
                        ?error,
                        "windows::Win32::UI::WindowsAndMessaging::GetClientRect failed"
                    );
                }
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                let edge = resize_edge(cx, cy, client.right, client.bottom);
                let cursor = match edge {
                    (0, 0) => IDC_ARROW,
                    (_, 0) => IDC_SIZEWE,
                    (0, _) => IDC_SIZENS,
                    (a, b) if a == b => IDC_SIZENWSE,
                    _ => IDC_SIZENESW,
                };
                if let Ok(icon) = LoadCursorW(None, cursor) {
                    SetCursor(Some(icon));
                }
                let mut start_track = false;
                let mut repaint_btn = false;
                let mut move_to: Option<(i32, i32)> = None;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if !entry.hovered {
                                        entry.hovered = true;
                                        start_track = true;
                                    }
                                    let next_hover = if entry.thumbnail_saved.is_none()
                                        && entry.drag.is_none()
                                    {
                                        hit_btn
                                    } else {
                                        None
                                    };
                                    if entry.hovered_btn != next_hover {
                                        entry.hovered_btn = next_hover;
                                        repaint_btn = true;
                                    }
                                    if let Some(drag) = entry.drag.as_mut() {
                                        let mut pt = POINT::default();
                                        if GetCursorPos(&mut pt).is_ok() {
                                            let dx = pt.x - drag.start_cursor.x;
                                            let dy = pt.y - drag.start_cursor.y;
                                            if drag.moved || dx != 0 || dy != 0 {
                                                drag.moved = true;
                                                if drag.edge != (0, 0) {
                                                    let (ex, ey) = drag.edge;
                                                    let (w, h) =
                                                        (drag.size.0 as f64, drag.size.1 as f64);
                                                    let dw = (dx * ex) as f64;
                                                    let dh = (dy * ey) as f64;
                                                    let ratio = 1.0
                                                        + (dw * w + dh * h)
                                                            / (w * w * f64::from(ex.abs())
                                                                + h * h * f64::from(ey.abs()));
                                                    let anchor = POINT {
                                                        x: drag.start_win_x
                                                            + ((1 - ex) as f64 * w * 0.5).round()
                                                                as i32,
                                                        y: drag.start_win_y
                                                            + ((1 - ey) as f64 * h * 0.5).round()
                                                                as i32,
                                                    };
                                                    if let Ok((_, _, current, _)) =
                                                        get_rect_tuple(hwnd)
                                                    {
                                                        apply_zoom(
                                                            entry,
                                                            ratio * w / current.max(1) as f64,
                                                            Some(anchor),
                                                            None,
                                                        );
                                                    }
                                                    return;
                                                }
                                                move_to = Some((
                                                    drag.start_win_x + dx,
                                                    drag.start_win_y + dy,
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
                if start_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if let Err(error) = TrackMouseEvent(&mut tme) {
                        tracing::warn!(?error, "TrackMouseEvent failed");
                    }
                    if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                        tracing::warn!("InvalidateRect failed");
                    }
                } else if repaint_btn {
                    if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                        tracing::warn!("InvalidateRect failed");
                    }
                }
                if let Some((nx, ny)) = move_to {
                    if let Err(error) = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                    ) {
                        tracing::warn!(?error, "SetWindowPos failed");
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                let mut repaint = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if entry.options.passthrough {
                                        return;
                                    }
                                    entry.hovered = false;
                                    entry.hovered_btn = None;
                                    entry.pressed_btn = None;
                                    repaint = true;
                                }
                            }
                        }
                    }
                });
                if repaint {
                    if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                        tracing::warn!("InvalidateRect failed");
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                if let Err(error) =
                    windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                {
                    tracing::warn!(
                        ?error,
                        "windows::Win32::UI::WindowsAndMessaging::GetClientRect failed"
                    );
                }
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                let mut release_info: Option<(bool, PinContext)> = None;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if let Some(pressed) = entry.pressed_btn.take() {
                                        if hit_btn == Some(pressed) {
                                            execute_toolbar_action(entry, pressed);
                                        }
                                        return;
                                    }
                                    if let Some(drag) = entry.drag.take() {
                                        release_info = Some((drag.moved, entry.app.clone()));
                                    }
                                }
                            }
                        }
                    }
                });
                if let Some((moved, app)) = release_info {
                    if let Err(error) = ReleaseCapture() {
                        tracing::warn!(?error, "ReleaseCapture failed");
                    }
                    if moved {
                        pin_archive::schedule(app);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                if let Err(error) =
                    windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                {
                    tracing::warn!(
                        ?error,
                        "windows::Win32::UI::WindowsAndMessaging::GetClientRect failed"
                    );
                }
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if entry.thumbnail_saved.is_none() && hit_btn.is_some() {
                                        return;
                                    }
                                    toggle_thumbnail(entry);
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    trigger_close_async(entry.app.clone(), entry.id.clone());
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let mut pt = POINT::default();
                let anchor = GetCursorPos(&mut pt).ok().map(|()| pt);
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if ctrl {
                                        let step = if delta > 0 { 0.1 } else { -0.1 };
                                        let mut next = entry.options;
                                        next.opacity = clamp_opacity(next.opacity, step);
                                        sync_options_to_runtime(entry, next);
                                        set_pin_toast(
                                            entry,
                                            format!(
                                                "透明度 {}%",
                                                (next.opacity * 100.0).round() as u32
                                            ),
                                        );
                                    } else {
                                        let previous = entry.wheel_zoom.map_or(0.0, |z| z.0);
                                        let remaining = (previous
                                            + f64::from(delta) / 120.0 * 1.1_f64.ln())
                                        .clamp(-2.0, 2.0);
                                        if entry.wheel_zoom.is_none()
                                            && SetTimer(Some(hwnd), ZOOM_TIMER_ID, 15, None) == 0
                                        {
                                            tracing::warn!("启动贴图缩放动画失败");
                                            apply_zoom(entry, remaining.exp(), anchor, None);
                                        } else {
                                            entry.wheel_zoom = Some((remaining, anchor));
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    let step = if shift { 10 } else { 1 };
                                    match vk {
                                        x if x == VK_LEFT.0 => {
                                            if ctrl {
                                                apply_zoom(entry, 0.95, None, None);
                                            } else {
                                                apply_nudge(entry, -step, 0);
                                            }
                                        }
                                        x if x == VK_RIGHT.0 => {
                                            if ctrl {
                                                apply_zoom(entry, 1.05, None, None);
                                            } else {
                                                apply_nudge(entry, step, 0);
                                            }
                                        }
                                        x if x == VK_UP.0 => {
                                            if ctrl {
                                                let mut next = entry.options;
                                                next.opacity = clamp_opacity(next.opacity, 0.1);
                                                sync_options_to_runtime(entry, next);
                                                set_pin_toast(
                                                    entry,
                                                    format!(
                                                        "透明度 {}%",
                                                        (next.opacity * 100.0).round() as u32
                                                    ),
                                                );
                                            } else {
                                                apply_nudge(entry, 0, -step);
                                            }
                                        }
                                        x if x == VK_DOWN.0 => {
                                            if ctrl {
                                                let mut next = entry.options;
                                                next.opacity = clamp_opacity(next.opacity, -0.1);
                                                sync_options_to_runtime(entry, next);
                                                set_pin_toast(
                                                    entry,
                                                    format!(
                                                        "透明度 {}%",
                                                        (next.opacity * 100.0).round() as u32
                                                    ),
                                                );
                                            } else {
                                                apply_nudge(entry, 0, step);
                                            }
                                        }
                                        x if x == VK_OEM_PLUS.0 || x == VK_ADD.0 => {
                                            apply_zoom(
                                                entry,
                                                if shift { 1.1 } else { 1.01 },
                                                None,
                                                None,
                                            );
                                        }
                                        x if x == VK_OEM_MINUS.0 || x == VK_SUBTRACT.0 => {
                                            apply_zoom(
                                                entry,
                                                1.0 / if shift { 1.1 } else { 1.01 },
                                                None,
                                                None,
                                            );
                                        }
                                        0xDB | 0xDD => {
                                            let mut next = entry.options;
                                            let delta = if shift { 0.1 } else { 0.01 };
                                            next.opacity = clamp_opacity(
                                                next.opacity,
                                                if vk == 0xDB { -delta } else { delta },
                                            );
                                            sync_options_to_runtime(entry, next);
                                            set_pin_toast(
                                                entry,
                                                format!("透明度 {:.0}%", next.opacity * 100.0),
                                            );
                                        }
                                        x if x == b'0' as u16 || x == VK_NUMPAD0.0 => {
                                            reset_view(entry);
                                        }
                                        x if (x == b'1' as u16 || x == VK_NUMPAD1.0) && !ctrl => {
                                            let mut t = entry.transform;
                                            t.rotate_ccw();
                                            apply_transform(entry, t, true, "逆时针旋转 90°");
                                        }
                                        x if (x == b'2' as u16 || x == VK_NUMPAD2.0) && !ctrl => {
                                            let mut t = entry.transform;
                                            t.rotate_cw();
                                            apply_transform(entry, t, true, "顺时针旋转 90°");
                                        }
                                        x if (x == b'3' as u16 || x == VK_NUMPAD3.0) && !ctrl => {
                                            let mut t = entry.transform;
                                            t.toggle_flip_h();
                                            apply_transform(entry, t, false, "水平翻转");
                                        }
                                        x if (x == b'4' as u16 || x == VK_NUMPAD4.0) && !ctrl => {
                                            let mut t = entry.transform;
                                            t.toggle_flip_v();
                                            apply_transform(entry, t, false, "垂直翻转");
                                        }
                                        x if x == VK_SPACE.0 && !ctrl => {
                                            set_peek_mode(entry, true);
                                        }
                                        x if x == b'T' as u16 && !ctrl => {
                                            toggle_passthrough_with_feedback(entry);
                                        }
                                        x if x == b'C' as u16 && ctrl => {
                                            run_pin_copy(entry);
                                        }
                                        x if x == b'S' as u16 && ctrl => {
                                            run_pin_save(entry);
                                        }
                                        x if x == b'O' as u16 && ctrl => {
                                            run_pin_ocr(entry);
                                        }
                                        x if x == VK_DELETE.0 => {
                                            trigger_destroy_async(
                                                entry.app.clone(),
                                                entry.id.clone(),
                                            );
                                        }
                                        x if x == VK_ESCAPE.0 => {
                                            trigger_close_async(
                                                entry.app.clone(),
                                                entry.id.clone(),
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_KEYUP => {
                let vk = wparam.0 as u16;
                if vk == VK_SPACE.0 {
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        set_peek_mode(entry, false);
                                    }
                                }
                            }
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    show_context_menu(key, pt);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.remove(&key) {
                                st.pins_by_id.remove(&id);
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn process_command(cmd: ManagerCommand) {
        match cmd {
            ManagerCommand::Create {
                app,
                id,
                png,
                rgba,
                x,
                y,
                width,
                height,
                options,
                reply,
            } => {
                let res = (|| {
                    let (active_count, decoded_total) = THREAD_STATE.with(|cell| {
                        let state = cell.borrow();
                        let Some(st) = state.as_ref() else {
                            return (0usize, 0usize);
                        };
                        let total: usize = st
                            .pins_by_id
                            .values()
                            .filter_map(|p| p.bitmap.as_ref().map(|b| b.bytes))
                            .sum();
                        (st.pins_by_id.len(), total)
                    });
                    if active_count >= MAX_ACTIVE_PINS {
                        return Err(format!(
                            "当前活跃贴图已达上限（{MAX_ACTIVE_PINS} 张），请先关闭部分贴图"
                        ));
                    }
                    let bmp = if let Some(img) = rgba {
                        rgba_to_hbitmap(img, PinTransform::default())?
                    } else {
                        decode_png_to_hbitmap(png.as_ref(), PinTransform::default())?
                    };
                    if decoded_total.saturating_add(bmp.bytes) > MAX_DECODED_BUDGET_BYTES {
                        return Err("贴图内存占用已达安全上限，请先关闭部分贴图".into());
                    }

                    // Fit the decoded bitmap once, in physical pixels, even on mixed-DPI desktops.
                    let fit = (width.max(1) as f64 / bmp.width as f64)
                        .min(height.max(1) as f64 / bmp.height as f64);
                    let width = (bmp.width as f64 * fit).round().max(1.0) as u32;
                    let height = (bmp.height as f64 * fit).round().max(1.0) as u32;
                    {
                        let mut runtime = app.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
                        if let Some(base) = runtime.geometries.get_mut(&id) {
                            base.base_width = width;
                            base.base_height = height;
                        }
                    }
                    let class_w = wide_null(PIN_CLASS_NAME);
                    let title_w = wide_null("DockMapper 贴图");
                    let hinstance = unsafe { GetModuleHandleW(None) }
                        .map_err(|e| format!("获取模块句柄失败：{e}"))?;
                    let mut ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
                    if options.passthrough {
                        ex_style |= WS_EX_TRANSPARENT;
                    }
                    // Create hidden (no WS_VISIBLE) while THREAD_STATE is NOT borrowed so synchronous
                    // Win32 creation messages cannot hit RefCell re-entrancy.
                    let hwnd = unsafe {
                        CreateWindowExW(
                            ex_style,
                            PCWSTR(class_w.as_ptr()),
                            PCWSTR(title_w.as_ptr()),
                            WS_POPUP,
                            x,
                            y,
                            width.max(1) as i32,
                            height.max(1) as i32,
                            None,
                            None,
                            Some(hinstance.into()),
                            None,
                        )
                    }
                    .map_err(|e| format!("创建原生贴图窗口失败：{e}"))?;

                    let norm = normalized_pin_options(options.opacity, false, options.passthrough);
                    apply_native_options(hwnd, norm);

                    let (actual_w, actual_h) = (width.max(1), height.max(1));
                    let entry = PinEntry {
                        id: id.clone(),
                        app,
                        hwnd,
                        png,
                        bitmap: Some(bmp),
                        options: norm,
                        transform: PinTransform::default(),
                        thumbnail_saved: None,
                        focused: false,
                        hovered: false,
                        peeking: false,
                        input_override: false,
                        hovered_btn: None,
                        pressed_btn: None,
                        wheel_zoom: None,
                        drag: None,
                        toast: None,
                    };
                    THREAD_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.id_by_hwnd.insert(hwnd.0 as isize, id.clone());
                            st.pins_by_id.insert(id, entry);
                        }
                    });
                    // Show and paint AFTER releasing THREAD_STATE borrow!
                    unsafe {
                        // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                        let _previous_state = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                            tracing::warn!("InvalidateRect failed");
                        }
                    }
                    Ok((actual_w, actual_h))
                })();
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::UpdatePng { id, png } => {
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if let Some(entry) = st.pins_by_id.get_mut(&id) {
                            entry.png = png;
                        }
                    }
                });
            }
            ManagerCommand::Destroy { id, reply } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    let mut state = cell.borrow_mut();
                    let st = state.as_mut()?;
                    let entry = st.pins_by_id.remove(&id)?;
                    st.id_by_hwnd.remove(&(entry.hwnd.0 as isize));
                    Some(entry.hwnd)
                });
                let res = if let Some(hwnd) = hwnd {
                    unsafe { DestroyWindow(hwnd) }.map_err(|e| e.to_string())
                } else {
                    Ok(())
                };
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::Exists { id, reply } => {
                let found = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .is_some_and(|st| st.pins_by_id.contains_key(&id))
                });
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(found);
            }
            ManagerCommand::IsVisible { id, reply } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|st| st.pins_by_id.get(&id).map(|e| e.hwnd))
                });
                let res = hwnd
                    .map(|h| unsafe { IsWindowVisible(h).as_bool() })
                    .ok_or_else(|| "贴图窗口不存在".to_string());
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::SetVisible { id, visible, reply } => {
                let res = (|| -> Result<(), String> {
                    if visible {
                        let info = THREAD_STATE.with(|cell| {
                            let state = cell.borrow();
                            let st = state.as_ref()?;
                            let entry = st.pins_by_id.get(&id)?;
                            Some((
                                entry.hwnd,
                                entry.bitmap.is_none(),
                                Arc::clone(&entry.png),
                                entry.transform,
                            ))
                        });
                        let Some((hwnd, needs_decode, png, transform)) = info else {
                            return Err("贴图窗口不存在".into());
                        };
                        if needs_decode {
                            let bmp = decode_png_to_hbitmap(png.as_ref(), transform)?;
                            THREAD_STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        entry.bitmap = Some(bmp);
                                    }
                                }
                            });
                        }
                        unsafe {
                            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                            let _previous_state = ShowWindow(hwnd, SW_SHOW);
                            if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                                tracing::warn!("InvalidateRect failed");
                            }
                        }
                    } else {
                        let hwnd = THREAD_STATE.with(|cell| {
                            let mut state = cell.borrow_mut();
                            let st = state.as_mut()?;
                            let entry = st.pins_by_id.get_mut(&id)?;
                            // Release decoded BGRA bitmap while hidden to keep RAM minimal.
                            entry.bitmap = None;
                            Some(entry.hwnd)
                        });
                        let Some(hwnd) = hwnd else {
                            return Err("贴图窗口不存在".into());
                        };
                        unsafe {
                            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                            let _previous_state = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                    Ok(())
                })();
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::SetEnabled { id, enabled, reply } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|st| st.pins_by_id.get(&id).map(|e| e.hwnd))
                });
                let res = if let Some(hwnd) = hwnd {
                    unsafe {
                        // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                        let _previous_state = EnableWindow(hwnd, enabled);
                    }
                    Ok(())
                } else {
                    Err("贴图窗口不存在".into())
                };
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::ApplyOptions { id, options, reply } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    let mut state = cell.borrow_mut();
                    let st = state.as_mut()?;
                    let entry = st.pins_by_id.get_mut(&id)?;
                    entry.options = options;
                    Some(entry.hwnd)
                });
                let res = if let Some(hwnd) = hwnd {
                    apply_native_options(hwnd, options);
                    Ok(())
                } else {
                    Err("贴图窗口不存在".into())
                };
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::GetGeometry { id, reply } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|st| st.pins_by_id.get(&id).map(|e| e.hwnd))
                });
                let res = hwnd
                    .ok_or_else(|| "贴图窗口不存在".to_string())
                    .and_then(get_rect_tuple);
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::SetGeometry {
                id,
                x,
                y,
                width,
                height,
                reply,
            } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .and_then(|st| st.pins_by_id.get(&id).map(|e| e.hwnd))
                });
                let res = if let Some(hwnd) = hwnd {
                    unsafe {
                        SetWindowPos(
                            hwnd,
                            None,
                            x,
                            y,
                            width.max(1) as i32,
                            height.max(1) as i32,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                        .map_err(|e| format!("更新贴图位置大小失败：{e}"))
                        .map(|()| {
                            if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                                tracing::warn!("InvalidateRect failed");
                            }
                        })
                    }
                } else {
                    Err("贴图窗口不存在".into())
                };
                // 接收方已取消或退出时，允许丢弃通道通知。
                let _ = reply.send(res);
            }
            ManagerCommand::ShowToast { id, text } => {
                let hwnd = THREAD_STATE.with(|cell| {
                    let mut state = cell.borrow_mut();
                    let st = state.as_mut()?;
                    let entry = st.pins_by_id.get_mut(&id)?;
                    entry.toast = Some(text);
                    Some(entry.hwnd)
                });
                if let Some(hwnd) = hwnd {
                    unsafe {
                        if (SetTimer(Some(hwnd), TOAST_TIMER_ID, TOAST_DURATION_MS, None)) == 0 {
                            tracing::warn!("SetTimer failed");
                        }
                        if !(InvalidateRect(Some(hwnd), None, false)).as_bool() {
                            tracing::warn!("InvalidateRect failed");
                        }
                    }
                }
            }
        }
    }

    fn manager() -> Result<&'static ManagerHandle, String> {
        MANAGER
            .get_or_init(|| {
                let (tx, rx) = mpsc::channel::<ManagerCommand>();
                let (ready_tx, ready_rx) = mpsc::channel::<u32>();
                std::thread::Builder::new()
                    .name("dockmapper-native-pins".into())
                    .spawn(move || {
                        unsafe {
                            let hinstance = GetModuleHandleW(None).unwrap_or_default();
                            let class_w = wide_null(PIN_CLASS_NAME);
                            let wc = WNDCLASSEXW {
                                cbSize: size_of::<WNDCLASSEXW>() as u32,
                                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                                lpfnWndProc: Some(wnd_proc),
                                hInstance: hinstance.into(),
                                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                                lpszClassName: PCWSTR(class_w.as_ptr()),
                                ..Default::default()
                            };
                            if RegisterClassExW(&wc) == 0
                                && windows::core::Error::from_thread().code()
                                    != windows::core::HRESULT::from_win32(1410)
                            {
                                tracing::error!("注册原生贴图窗口类失败");
                                return;
                            }

                            let face = wide_null("Microsoft YaHei UI");
                            let font = CreateFontW(
                                -13,
                                0,
                                0,
                                0,
                                500,
                                0,
                                0,
                                0,
                                FONT_CHARSET(1),
                                FONT_OUTPUT_PRECISION(0),
                                FONT_CLIP_PRECISION(0),
                                FONT_QUALITY(5),
                                0,
                                PCWSTR(face.as_ptr()),
                            );

                            let icon_face = wide_null("Segoe Fluent Icons");
                            let icon_font = CreateFontW(
                                -15,
                                0,
                                0,
                                0,
                                400,
                                0,
                                0,
                                0,
                                FONT_CHARSET(1),
                                FONT_OUTPUT_PRECISION(0),
                                FONT_CLIP_PRECISION(0),
                                FONT_QUALITY(4), // ANTIALIASED_QUALITY
                                0,
                                PCWSTR(icon_face.as_ptr()),
                            );

                            THREAD_STATE.with(|cell| {
                                *cell.borrow_mut() = Some(ThreadState {
                                    pins_by_id: HashMap::new(),
                                    id_by_hwnd: HashMap::new(),
                                    font,
                                    icon_font,
                                });
                            });

                            let tid = GetCurrentThreadId();
                            let mut msg = MSG::default();
                            // Force message queue creation before signaling ready.
                            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                            let _previous_state =
                                windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                                    &mut msg,
                                    None,
                                    0,
                                    0,
                                    windows::Win32::UI::WindowsAndMessaging::PM_NOREMOVE,
                                );
                            // 接收方已取消或退出时，允许丢弃通道通知。
                            let _ = ready_tx.send(tid);

                            loop {
                                let result = GetMessageW(&mut msg, None, 0, 0).0;
                                if result <= 0 {
                                    if result < 0 {
                                        tracing::error!("读取原生贴图消息失败");
                                    }
                                    break;
                                }
                                if msg.message == WM_PIN_CMD {
                                    while let Ok(cmd) = rx.try_recv() {
                                        process_command(cmd);
                                    }
                                    continue;
                                }
                                // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
                                let _previous_state = TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                        }
                    })
                    .map_err(|error| format!("启动原生贴图线程失败：{error}"))?;
                let thread_id = ready_rx.recv().map_err(|_| "原生贴图线程初始化失败")?;
                Ok(ManagerHandle { thread_id, tx })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn send(cmd: ManagerCommand) -> Result<(), String> {
        let mgr = manager()?;
        mgr.tx
            .send(cmd)
            .map_err(|_| "原生贴图线程不可用".to_string())?;
        unsafe {
            PostThreadMessageW(mgr.thread_id, WM_PIN_CMD, WPARAM(0), LPARAM(0))
                .map_err(|error| format!("投递贴图消息失败：{error}"))?;
        }
        Ok(())
    }

    pub fn create(
        app: PinContext,
        id: String,
        png: Arc<[u8]>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        options: PinOptions,
    ) -> Result<(u32, u32), String> {
        create_inner(app, id, png, None, x, y, width, height, options)
    }

    pub fn create_with_rgba(
        app: PinContext,
        id: String,
        rgba: image::RgbaImage,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        options: PinOptions,
    ) -> Result<(u32, u32), String> {
        create_inner(
            app,
            id,
            Arc::from(Vec::<u8>::new().into_boxed_slice()),
            Some(rgba),
            x,
            y,
            width,
            height,
            options,
        )
    }

    pub fn update_png(id: String, png: Arc<[u8]>) {
        if let Err(error) = send(ManagerCommand::UpdatePng { id, png }) {
            tracing::warn!(?error, "send failed");
        }
    }

    fn create_inner(
        app: PinContext,
        id: String,
        png: Arc<[u8]>,
        rgba: Option<image::RgbaImage>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        options: PinOptions,
    ) -> Result<(u32, u32), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::Create {
            app,
            id,
            png,
            rgba,
            x,
            y,
            width,
            height,
            options,
            reply,
        })?;
        rx.recv().map_err(|_| "创建原生贴图超时".to_string())?
    }

    pub fn destroy(id: &str) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::Destroy {
            id: id.to_owned(),
            reply,
        })?;
        rx.recv().map_err(|_| "关闭贴图超时".to_string())?
    }

    pub fn exists(id: &str) -> bool {
        let (reply, rx) = mpsc::channel();
        if send(ManagerCommand::Exists {
            id: id.to_owned(),
            reply,
        })
        .is_err()
        {
            return false;
        }
        rx.recv().unwrap_or(false)
    }

    pub fn is_visible(id: &str) -> Result<bool, String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::IsVisible {
            id: id.to_owned(),
            reply,
        })?;
        rx.recv().map_err(|_| "读取贴图可见状态超时".to_string())?
    }

    pub fn set_visible(id: &str, visible: bool) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::SetVisible {
            id: id.to_owned(),
            visible,
            reply,
        })?;
        rx.recv().map_err(|_| "切换贴图可见状态超时".to_string())?
    }

    pub fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::SetEnabled {
            id: id.to_owned(),
            enabled,
            reply,
        })?;
        rx.recv().map_err(|_| "切换贴图交互状态超时".to_string())?
    }

    pub fn apply_options(id: &str, options: PinOptions) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::ApplyOptions {
            id: id.to_owned(),
            options,
            reply,
        })?;
        rx.recv().map_err(|_| "更新贴图选项超时".to_string())?
    }

    pub fn get_geometry(id: &str) -> Result<(i32, i32, u32, u32), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::GetGeometry {
            id: id.to_owned(),
            reply,
        })?;
        rx.recv().map_err(|_| "读取贴图几何信息超时".to_string())?
    }

    pub fn set_geometry(id: &str, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        send(ManagerCommand::SetGeometry {
            id: id.to_owned(),
            x,
            y,
            width,
            height,
            reply,
        })?;
        rx.recv().map_err(|_| "设置贴图几何信息超时".to_string())?
    }

    pub fn show_toast(id: &str, text: impl Into<String>) {
        if let Err(error) = send(ManagerCommand::ShowToast {
            id: id.to_owned(),
            text: text.into(),
        }) {
            tracing::warn!(?error, "send failed");
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::{
    apply_options, create, create_with_rgba, destroy, exists, get_geometry, is_visible,
    set_enabled, set_geometry, set_visible, show_toast, update_png,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_nudge_moves_by_1px_or_10px_and_clamps_to_work_area() {
        assert_eq!(
            compute_arrow_nudge(100, 200, 300, 200, 1, 0, 0, 0, 1920, 1040),
            (101, 200)
        );
        assert_eq!(
            compute_arrow_nudge(100, 200, 300, 200, -10, -10, 0, 0, 1920, 1040),
            (90, 190)
        );
        // Clamps to left/top and right/bottom bounds
        assert_eq!(
            compute_arrow_nudge(3, 5, 300, 200, -10, -10, 0, 0, 1920, 1040),
            (0, 0)
        );
        assert_eq!(
            compute_arrow_nudge(1615, 835, 300, 200, 20, 20, 0, 0, 1920, 1040),
            (1620, 840)
        );
    }

    #[test]
    fn opacity_stepping_clamps_cleanly_within_supported_range() {
        assert!((clamp_opacity(1.0, -0.01) - 0.99).abs() < 1e-6);
        assert!((clamp_opacity(1.0, -0.1) - 0.9).abs() < 1e-6);
        assert!((clamp_opacity(0.2, -0.1) - 0.2).abs() < 1e-6);
        assert!((clamp_opacity(0.95, 0.1) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn huge_pin_display_dimensions_downscale_within_memory_guard() {
        assert_eq!(capped_display_dimensions(1920, 1080), (1920, 1080));
        assert_eq!(capped_display_dimensions(8192, 4096), (4096, 2048));
        assert_eq!(capped_display_dimensions(2000, 8000), (1024, 4096));
    }

    #[test]
    fn pin_transform_rotations_and_flips_cycle_cleanly() {
        let mut t = PinTransform::default();
        assert!(t.is_identity());
        t.rotate_cw();
        assert_eq!(t.quarter_turns, 1);
        assert!(!t.is_identity());
        t.rotate_ccw();
        assert!(t.is_identity());
        t.rotate_ccw();
        assert_eq!(t.quarter_turns, 3);
        t.toggle_flip_h();
        t.toggle_flip_v();
        assert!(t.flip_h && t.flip_v);
        t.toggle_flip_h();
        t.toggle_flip_v();
        t.rotate_cw();
        assert!(t.is_identity());
    }

    #[test]
    fn hover_toolbar_layout_adapts_to_pin_width_and_hit_tests_accurately() {
        assert!(compute_toolbar_layout(56, 56).is_empty());
        let compact = compute_toolbar_layout(180, 120);
        assert_eq!(compact.len(), 3);
        let full = compute_toolbar_layout(340, 220);
        assert_eq!(full.len(), 6);
        let (_, (_, t, r, _)) = full[0];
        assert!(in_toolbar(340, 220, r + 1, t + 1));
        assert!(!in_toolbar(340, 220, 170, 70));
        assert!(!in_toolbar(56, 56, 28, 28));
        let (btn, (l, t, r, b)) = full[2];
        assert_eq!(btn, ToolbarBtn::Passthrough);
        assert_eq!(
            hit_test_toolbar(340, 220, (l + r) / 2, (t + b) / 2),
            Some(ToolbarBtn::Passthrough)
        );
        assert_eq!(hit_test_toolbar(340, 220, 10, 10), None);
    }
}
