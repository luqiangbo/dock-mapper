//! Native Rust Win32 frameless layered pin windows (zero WebView2 overhead).
//!
//! All pin windows share a single dedicated Win32 message-loop thread, keeping
//! memory usage strictly proportional to decoded display bitmaps instead of
//! spawning a 60–120 MB WebView2 renderer per pin.

use super::animated_pin::{
    AnimatedPinSequence, effective_frame_delay_ms, step_playback_speed,
};
use super::color_card::ColorPinMeta;
use super::file_card::{FilePinMeta, open_file_default, reveal_in_explorer};
use super::pin_drag_out::{
    ensure_ole_initialized, start_file_path_drag_out, start_png_file_drag_out, start_text_drag_out,
};
use super::pin_effects::{
    PinImageEffects, TransparentBgMode, apply_image_effects, composite_transparent_background,
    image_has_transparency, is_pixel_transparent_at,
};
use super::pin_geometry::{
    PinGeometryRuntime, PinWindowGeometryRequest, fit_pin_geometry, work_area_for,
};
use super::pin_loupe::{format_pin_loupe_color, sample_pin_patch_11x11};
use super::pin_runtime::{PinOptions, normalized_pin_options_ex};
use super::pin_text_overlay::{
    PinOcrBlock, PinTextMark, PinTextMarkKind, client_to_image_px, point_over_ocr_block,
    render_text_marks_onto_rgba, select_all_pin_ocr, select_pin_ocr_drag,
};
use super::pin_viewport::{NormalizedViewport, crop_rgba_to_viewport};
use super::text_card::{TextPinMeta, render_interactive_text_card};
use super::window_pip::{
    PipSourceSpec, PipStatus, capture_pip_source_png, query_pip_status, register_dwm_pip,
    set_source_window_hidden, unregister_dwm_pip, update_dwm_pip,
};
use super::{PinContext, pin_archive, pin_lifecycle};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock, mpsc};
use std::time::Instant;

/// 多形态智能贴图类型载荷（P11–P15）。
#[derive(Clone, Debug, Default)]
pub enum PinKindData {
    #[default]
    Image,
    Color(ColorPinMeta),
    RichText {
        meta: TextPinMeta,
        initial_blocks: Vec<PinOcrBlock>,
    },
    Files(FilePinMeta),
    Animated(AnimatedPinSequence),
    WindowPip(PipSourceSpec),
}

/// 贴图全局运行时偏好（由宿主同步自持久化配置）。
#[derive(Clone, Copy, Debug)]
pub struct PinRuntimePrefs {
    pub default_copy_original: bool,
    pub default_save_original: bool,
    pub window_shadow: bool,
    pub wheel_viewport_zoom_content_only: bool,
    pub lock_blocks_drag: bool,
    pub lock_blocks_close: bool,
}

impl Default for PinRuntimePrefs {
    fn default() -> Self {
        Self {
            default_copy_original: false,
            default_save_original: false,
            window_shadow: true,
            wheel_viewport_zoom_content_only: false,
            lock_blocks_drag: true,
            lock_blocks_close: true,
        }
    }
}

static PIN_RUNTIME_PREFS: RwLock<PinRuntimePrefs> = RwLock::new(PinRuntimePrefs {
    default_copy_original: false,
    default_save_original: false,
    window_shadow: true,
    wheel_viewport_zoom_content_only: false,
    lock_blocks_drag: true,
    lock_blocks_close: true,
});

pub fn set_pin_runtime_prefs(prefs: PinRuntimePrefs) {
    if let Ok(mut guard) = PIN_RUNTIME_PREFS.write() {
        *guard = prefs;
    }
}

pub fn pin_runtime_prefs() -> PinRuntimePrefs {
    PIN_RUNTIME_PREFS
        .read()
        .map(|g| *g)
        .unwrap_or_default()
}

pub const MAX_ACTIVE_PINS: usize = 32;
const MAX_DISPLAY_EDGE: u32 = 4096;
const MAX_DECODED_BUDGET_BYTES: usize = 160 * 1024 * 1024;
const TOAST_TIMER_ID: usize = 1;
const ZOOM_TIMER_ID: usize = 3;
const DETAIL_TIMER_ID: usize = 17;
const DPI_TIMER_ID: usize = 18;
const ANIM_TIMER_ID: usize = 4;
const PIP_POLL_TIMER_ID: usize = 5;
const TOOLBAR_HIDE_TIMER_ID: usize = 6;
const PIN_TOOLBAR_CLASS_NAME: &str = "DockMapperPinToolbar";
const PIP_POLL_INTERVAL_MS: u32 = 200;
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
/// 外部工具条方位：0=下方(默认), 1=上方, 2=左侧, 3=右侧。
static PIN_TOOLBAR_POS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// 设置贴图外部悬浮工具条默认弹出方位（0=下方, 1=上方, 2=左侧, 3=右侧）。
pub fn set_pin_toolbar_position(pos: u8) {
    PIN_TOOLBAR_POS.store(pos.min(3), std::sync::atomic::Ordering::Relaxed);
}

/// 注册由宿主从 `gpui_kit::assets::AllAssets` 光栅化的贴图工具栏图标蒙版。
/// 同步原生贴图右键菜单的浅/深色主题（调用 Windows 10/11 `uxtheme.dll` 官方序数 135/136，要求 #8）。
pub fn set_pin_menu_dark_mode(dark: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        use windows::core::{PCSTR, PCWSTR};
        let lib_name: Vec<u16> = OsStr::new("uxtheme.dll")
            .encode_wide()
            .chain(Some(0))
            .collect();
        if let Ok(module) = LoadLibraryW(PCWSTR(lib_name.as_ptr())) {
            // Ordinal 135: SetPreferredAppMode(AllowDark=1, ForceDark=2, ForceLight=3)
            if let Some(proc_fn) = GetProcAddress(module, PCSTR(135usize as *const u8)) {
                let set_mode: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(proc_fn);
                let _ = set_mode(if dark { 2 } else { 3 });
            }
            // Ordinal 136: FlushMenuThemes()
            if let Some(flush_fn) = GetProcAddress(module, PCSTR(136usize as *const u8)) {
                let flush: unsafe extern "system" fn() = std::mem::transmute(flush_fn);
                flush();
            }
        }
    }
}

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

    #[allow(dead_code)]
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

// 大图按可见像素需求选取分辨率档，限制总像素而非一律截断长边。
fn detail_dimensions(w: u32, h: u32, demand: u32) -> (u32, u32) {
    let longest = w.max(h).max(1);
    if longest <= MAX_DISPLAY_EDGE {
        return (w.max(1), h.max(1));
    }
    let tier = demand.clamp(1024, 16384).next_power_of_two();
    let budget = (8_388_608.0 / (w.max(1) as f64 * h.max(1) as f64)).sqrt();
    let scale = (tier as f64 / longest as f64).min(budget).min(1.0);
    ((w as f64 * scale).round().max(1.) as u32, (h as f64 * scale).round().max(1.) as u32)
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

#[cfg(all(target_os = "windows", test))]
pub(crate) fn rgba_to_bgra_fast(src: &[u8], dst: &mut [u8]) {
    win::rgba_to_bgra_fast(src, dst);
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
        VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8, VK_OEM_MINUS, VK_OEM_PLUS, VK_RIGHT,
        VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CS_DBLCLKS, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, CreatePopupMenu,
        CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
        GWL_EXSTYLE, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, HMENU,
        HTCLIENT, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_IBEAM,
        IsWindowVisible, KillTimer, LWA_ALPHA, LoadCursorW, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
        MF_STRING, MF_UNCHECKED, MSG, PostThreadMessageW, RegisterClassExW, SW_HIDE, SW_SHOW,
        SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, WM_APP,
        WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS,
        WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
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
    const CMD_PIXEL_SIZE: u32 = 1323;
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
    // Extended P01–P10 commands (1300+ range, disjoint from opacity & group IDs)
    const CMD_COPY_ORIGINAL: u32 = 1301;
    const CMD_QR: u32 = 1302;
    const CMD_TRANSLATE: u32 = 1303;
    const CMD_ANNOTATE: u32 = 1304;
    const CMD_TOGGLE_HIDE_ANN: u32 = 1305;
    const CMD_SAVE_ORIGINAL: u32 = 1306;
    const CMD_PRINT: u32 = 1307;
    const CMD_TOGGLE_LOCK: u32 = 1308;
    const CMD_TOGGLE_TOPMOST: u32 = 1309;
    const CMD_TOGGLE_VIEWPORT_MODE: u32 = 1310;
    const CMD_CROP_VIEWPORT: u32 = 1311;
    const CMD_TOGGLE_VP_WHEEL_MODE: u32 = 1312;
    const CMD_FX_GRAYSCALE: u32 = 1313;
    const CMD_FX_INVERT: u32 = 1314;
    const CMD_FX_BRIGHT_UP: u32 = 1315;
    const CMD_FX_BRIGHT_DOWN: u32 = 1316;
    const CMD_TRANS_CHECKER: u32 = 1317;
    const CMD_TRANS_ACCEPT: u32 = 1318;
    const CMD_TRANS_IGNORE: u32 = 1319;
    const CMD_TOGGLE_TEXT_SEL: u32 = 1320;
    const CMD_CLEAR_TEXT_MARKS: u32 = 1321;
    const CMD_MOVE_NEW_GROUP: u32 = 1322;
    // P11–P15 kind-specific commands (1400+ range)
    const CMD_COLOR_FMT_BASE: u32 = 1400; // 1400..1409
    const CMD_RICHTEXT_TOGGLE_HTML: u32 = 1420;
    const CMD_RICHTEXT_COPY_PLAIN: u32 = 1421;
    const CMD_RICHTEXT_COPY_HTML: u32 = 1422;
    const CMD_FILE_OPEN: u32 = 1430;
    const CMD_FILE_COPY_ONE: u32 = 1431;
    const CMD_FILE_COPY_ALL: u32 = 1432;
    const CMD_FILE_COPY_PATH: u32 = 1433;
    const CMD_FILE_COPY_ALL_PATHS: u32 = 1434;
    const CMD_FILE_REVEAL: u32 = 1435;
    const CMD_ANIM_PLAY_PAUSE: u32 = 1440;
    const CMD_ANIM_SPEED_UP: u32 = 1441;
    const CMD_ANIM_SPEED_DOWN: u32 = 1442;
    const CMD_ANIM_SPEED_RESET: u32 = 1443;
    const CMD_PIP_SOLIDIFY: u32 = 1450;
    const CMD_PIP_TOGGLE_HIDE_SRC: u32 = 1451;

    // Text selection popup menu command IDs (P07)
    const CMD_TXT_COPY: u32 = 2001;
    const CMD_TXT_HIGHLIGHT: u32 = 2002;
    const CMD_TXT_WAVE: u32 = 2003;
    const CMD_TXT_UNDERLINE: u32 = 2004;
    const CMD_TXT_STRIKEOUT: u32 = 2005;
    const CMD_TXT_CLEAR_MARKS: u32 = 2006;

    // 多张大贴图共用一个解码名额。正在缩放的窗口通过定时器合并到最后一次请求。
    static DETAIL_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    type DisplayPixels = (image::RgbaImage, bool, Vec<u8>);

    enum ManagerCommand {
        DetailReady {
            id: String,
            previous: std::sync::Weak<image::RgbaImage>,
            pixels: Result<DisplayPixels, String>,
        },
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
            kind: PinKindData,
            reply: mpsc::Sender<Result<(u32, u32), String>>,
        },
        UpdatePng {
            id: String,
            png: Arc<[u8]>,
        },
        SetOcrBlocks {
            id: String,
            blocks: Vec<PinOcrBlock>,
        },
        SetAnnotatedPng {
            id: String,
            png: Arc<[u8]>,
        },
        SetTranslatedPng {
            id: String,
            png: Arc<[u8]>,
        },
        ToggleAllPassthrough,
        ApplyActiveGroup {
            visible_ids: HashSet<String>,
        },
        ActivePinIds {
            reply: mpsc::Sender<Vec<String>>,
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
        /// 多选贴图同步拖动的初始窗口位置列表 `(pin_id, hwnd, start_x, start_y)`（P03）。
        multi_starts: Vec<(String, HWND, i32, i32)>,
    }

    enum PinKindState {
        Image,
        Color(ColorPinMeta),
        RichText(TextPinMeta),
        Files(FilePinMeta),
        Animated {
            seq: AnimatedPinSequence,
            frame_idx: usize,
            playing: bool,
            speed: f64,
        },
        WindowPip {
            spec: PipSourceSpec,
            thumb_id: isize,
            status: PipStatus,
            source_hidden: bool,
        },
    }

    struct PinEntry {
        id: String,
        app: PinContext,
        hwnd: HWND,
        kind: PinKindState,
        last_rclick_y: i32,
        /// 不可变原始 PNG（P06 原图分离）
        original_png: Arc<[u8]>,
        /// 当前活动基底 PNG（P02 裁剪落盘后更新）
        png: Arc<[u8]>,
        /// 原地标注叠加图（P08）
        annotated_png: Option<Arc<[u8]>>,
        hide_annotations: bool,
        /// 原位翻译结果图（P10）
        translated_png: Option<Arc<[u8]>>,
        show_translated: bool,
        bitmap: Option<DecodedBitmap>,
        /// 缓存的当前显示 RGBA（供 P05 取色放大镜、P09 透明命中测试与 P06 当前图导出）
        display_rgba: Option<Arc<image::RgbaImage>>,
        source_size: (u32, u32),
        pixel_exact: bool,
        display_dpi: u32,
        has_transparency: bool,
        transparent_mode: TransparentBgMode,
        alpha_mask: Vec<u8>,
        effects: PinImageEffects,
        options: PinOptions,
        passthrough_saved_opacity: Option<f64>,
        transform: PinTransform,
        thumbnail_saved: Option<(i32, i32, u32, u32)>,
        /// P02 区域视口缩略图模式
        viewport_mode: bool,
        viewport: NormalizedViewport,
        viewport_zoom_content_only: bool,
        viewport_select_drag: Option<((i32, i32), (i32, i32))>,
        viewport_pan_drag: Option<(POINT, NormalizedViewport)>,
        /// P07 贴图内 OCR 文本划选与高亮标记
        ocr_blocks: Vec<PinOcrBlock>,
        text_select_enabled: bool,
        ocr_drag: Option<([f32; 2], [f32; 2])>,
        selected_text: String,
        selected_rects: Vec<[f32; 4]>,
        text_marks: Vec<PinTextMark>,
        /// P05 Alt 放大镜取色
        loupe_alt_active: bool,
        loupe_client_pos: Option<(i32, i32)>,
        loupe_format_idx: usize,
        /// P09 Ctrl+拖出 & P07 文本拖出
        ctrl_drag_pending: Option<POINT>,
        text_drag_pending: Option<POINT>,
        space_down_at: Option<Instant>,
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
        selected_ids: HashSet<String>,
        hidden_by_b: Vec<String>,
        font: HFONT,
        icon_font: HFONT,
        toolbar_hwnd: Option<HWND>,
        toolbar_owner_id: Option<String>,
        toolbar_hovered: bool,
        toolbar_hovered_btn: Option<ToolbarBtn>,
        toolbar_pressed_btn: Option<ToolbarBtn>,
        toolbar_vertical: bool,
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

    fn active_source_png(entry: &PinEntry) -> Arc<[u8]> {
        if entry.show_translated {
            if let Some(ref tr) = entry.translated_png {
                return Arc::clone(tr);
            }
        }
        if !entry.hide_annotations {
            if let Some(ref ann) = entry.annotated_png {
                return Arc::clone(ann);
            }
        }
        Arc::clone(&entry.png)
    }

    fn prepare_display_pixels(
        src_rgba: image::RgbaImage,
        transform: PinTransform,
        effects: PinImageEffects,
        transparent_mode: TransparentBgMode,
        text_marks: &[PinTextMark],
        demand: u32,
    ) -> DisplayPixels {
        let mut img = src_rgba;
        if !text_marks.is_empty() {
            render_text_marks_onto_rgba(&mut img, text_marks);
        }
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
        let has_trans = image_has_transparency(&img);
        let effected = if effects.is_identity() { img } else { apply_image_effects(&img, effects) };
        let (orig_w, orig_h) = effected.dimensions();
        let (disp_w, disp_h) = detail_dimensions(orig_w, orig_h, demand);
        let resized = if disp_w != orig_w || disp_h != orig_h {
            image::imageops::resize(&effected, disp_w, disp_h, image::imageops::FilterType::Triangle)
        } else {
            effected
        };
        let alpha_mask: Vec<u8> = resized.pixels().map(|p| p.0[3]).collect();
        let composited = if has_trans {
            composite_transparent_background(&resized, true, transparent_mode)
        } else {
            resized
        };
        (composited, has_trans, alpha_mask)
    }

    fn build_display_bundle(
        src: image::RgbaImage,
        transform: PinTransform,
        effects: PinImageEffects,
        mode: TransparentBgMode,
        marks: &[PinTextMark],
        demand: u32,
    ) -> Result<(DecodedBitmap, image::RgbaImage, bool, Vec<u8>), String> {
        let (image, transparent, mask) = prepare_display_pixels(src, transform, effects, mode, marks, demand);
        let bitmap = rgba_to_hbitmap_direct(&image)?;
        Ok((bitmap, image, transparent, mask))
    }

    fn rgba_to_hbitmap_direct(rgba: &image::RgbaImage) -> Result<DecodedBitmap, String> {
        let (disp_w, disp_h) = rgba.dimensions();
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
        rgba_to_bgra_fast(raw, dst);
        Ok(DecodedBitmap {
            hbitmap,
            width: disp_w,
            height: disp_h,
            bytes: pixel_count * 4,
        })
    }

    #[inline]
    pub(super) fn rgba_to_bgra_fast(src: &[u8], dst: &mut [u8]) {
        debug_assert_eq!(src.len(), dst.len());
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: runtime check guarantees AVX2; src and dst lengths match.
                unsafe {
                    rgba_to_bgra_avx2(src, dst);
                }
                return;
            }
            if std::arch::is_x86_feature_detected!("ssse3") {
                // SAFETY: runtime check guarantees SSSE3; src and dst lengths match.
                unsafe {
                    rgba_to_bgra_ssse3(src, dst);
                }
                return;
            }
        }
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn rgba_to_bgra_avx2(src: &[u8], dst: &mut [u8]) {
        use std::arch::x86_64::*;
        let shuffle = _mm256_setr_epi8(
            2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, 2, 1, 0, 3, 6, 5, 4, 7, 10, 9,
            8, 11, 14, 13, 12, 15,
        );
        let len = src.len();
        let mut i = 0usize;
        while i + 32 <= len {
            let v = unsafe { _mm256_loadu_si256(src.as_ptr().add(i) as *const __m256i) };
            let out = _mm256_shuffle_epi8(v, shuffle);
            unsafe { _mm256_storeu_si256(dst.as_mut_ptr().add(i) as *mut __m256i, out) };
            i += 32;
        }
        while i < len {
            dst[i] = src[i + 2];
            dst[i + 1] = src[i + 1];
            dst[i + 2] = src[i];
            dst[i + 3] = src[i + 3];
            i += 4;
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "ssse3")]
    unsafe fn rgba_to_bgra_ssse3(src: &[u8], dst: &mut [u8]) {
        use std::arch::x86_64::*;
        let shuffle = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
        let len = src.len();
        let mut i = 0usize;
        while i + 16 <= len {
            let v = unsafe { _mm_loadu_si128(src.as_ptr().add(i) as *const __m128i) };
            let out = _mm_shuffle_epi8(v, shuffle);
            unsafe { _mm_storeu_si128(dst.as_mut_ptr().add(i) as *mut __m128i, out) };
            i += 16;
        }
        while i < len {
            dst[i] = src[i + 2];
            dst[i + 1] = src[i + 1];
            dst[i + 2] = src[i];
            dst[i + 3] = src[i + 3];
            i += 4;
        }
    }

    fn rebuild_pin_bitmap(entry: &mut PinEntry) -> Result<(), String> {
        let rgba = match &entry.kind {
            PinKindState::Animated { seq, frame_idx, .. } => seq
                .frames
                .get(*frame_idx)
                .or_else(|| seq.frames.first())
                .map(|f| f.rgba.clone())
                .ok_or_else(|| "动图无可用帧".to_string())?,
            _ => {
                let src_png = active_source_png(entry);
                image::load_from_memory(src_png.as_ref())
                    .map_err(|e| format!("解码贴图 PNG 失败：{e}"))?
                    .to_rgba8()
            }
        };
        let source_size = if entry.transform.quarter_turns % 2 == 1 {
            (rgba.height(), rgba.width())
        } else {
            rgba.dimensions()
        };
        let (bmp, disp_rgba, has_trans, mask) = build_display_bundle(
            rgba,
            entry.transform,
            entry.effects,
            entry.transparent_mode,
            &entry.text_marks,
            detail_demand(entry),
        )?;
        entry.source_size = source_size;
        entry.bitmap = Some(bmp);
        entry.display_rgba = Some(Arc::new(disp_rgba));
        entry.has_transparency = has_trans;
        entry.alpha_mask = mask;
        unsafe {
            let _ = InvalidateRect(Some(entry.hwnd), None, false);
        }
        Ok(())
    }

    fn schedule_anim_timer(entry: &PinEntry) {
        if let PinKindState::Animated {
            seq,
            frame_idx,
            playing,
            speed,
        } = &entry.kind
        {
            unsafe {
                if *playing && seq.frames.len() > 1 {
                    let delay = seq
                        .frames
                        .get(*frame_idx)
                        .map(|f| f.delay_ms)
                        .unwrap_or(100);
                    let eff = effective_frame_delay_ms(delay, *speed);
                    let _ = SetTimer(Some(entry.hwnd), ANIM_TIMER_ID, eff, None);
                } else {
                    let _ = KillTimer(Some(entry.hwnd), ANIM_TIMER_ID);
                }
            }
        }
    }

    fn toggle_richtext_html_mode(entry: &mut PinEntry) {
        let PinKindState::RichText(ref mut meta) = entry.kind else {
            return;
        };
        if meta.html.is_none() {
            set_pin_toast(entry, "当前文本贴图无 HTML 样式");
            return;
        }
        meta.use_html = !meta.use_html;
        let use_html = meta.use_html;
        let meta_clone = meta.clone();
        match render_interactive_text_card(&meta_clone) {
            Ok((png, _, _, blocks)) => {
                let arc: Arc<[u8]> = Arc::from(png.into_boxed_slice());
                entry.png = Arc::clone(&arc);
                entry.ocr_blocks = blocks;
                entry.selected_text.clear();
                entry.selected_rects.clear();
                let _ = rebuild_pin_bitmap(entry);
                set_pin_toast(
                    entry,
                    if use_html {
                        "已切换为 HTML 富文本样式（按 F 切纯文本）"
                    } else {
                        "已切换为纯文本显示（按 F 切富文本）"
                    },
                );
            }
            Err(err) => set_pin_toast(entry, format!("切换格式失败：{err}")),
        }
    }

    fn sync_pip_thumbnail_live(entry: &mut PinEntry) {
        let PinKindState::WindowPip {
            ref spec,
            thumb_id,
            status,
            ..
        } = entry.kind
        else {
            return;
        };
        let mut client = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(entry.hwnd, &mut client);
        }
        let w = (client.right - client.left).max(1);
        let h = (client.bottom - client.top).max(1);
        let use_dwm = status == PipStatus::Live
            && entry.transform.is_identity()
            && entry.effects.is_identity()
            && entry.thumbnail_saved.is_none()
            && entry.viewport.is_full();
        let alpha = (entry.options.opacity.clamp(0.2, 1.0) * 255.0).round() as u8;
        update_dwm_pip(thumb_id, w, h, spec.source_crop, use_dwm, alpha);
    }

    fn solidify_pip_pin(entry: &mut PinEntry) {
        let PinKindState::WindowPip {
            ref spec,
            thumb_id,
            source_hidden,
            ..
        } = entry.kind
        else {
            return;
        };
        let src_hwnd = spec.source_hwnd;
        let src_crop = spec.source_crop;
        let png = match capture_pip_source_png(src_hwnd, src_crop) {
            Ok(bytes) => bytes,
            Err(err) => {
                set_pin_toast(entry, err);
                return;
            }
        };
        unregister_dwm_pip(thumb_id);
        if source_hidden {
            set_source_window_hidden(src_hwnd, false);
        }
        unsafe {
            let _ = KillTimer(Some(entry.hwnd), PIP_POLL_TIMER_ID);
        }
        let arc: Arc<[u8]> = Arc::from(png.into_boxed_slice());
        entry.original_png = Arc::clone(&arc);
        entry.png = Arc::clone(&arc);
        entry.kind = PinKindState::Image;
        {
            let mut rt = entry
                .app
                .pin_runtime
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            rt.data.insert(entry.id.clone(), Arc::clone(&arc));
        }
        let _ = rebuild_pin_bitmap(entry);
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::AutoOcrRequested {
                pin_id: entry.id.clone(),
                png: arc,
            },
        ));
        pin_archive::schedule(entry.app.clone());
        set_pin_toast(entry, "已固化为普通静态图片贴图");
    }

    fn export_pixels(
        src_png: &[u8],
        transform: PinTransform,
        effects: PinImageEffects,
        marks: &[PinTextMark],
        viewport: NormalizedViewport,
    ) -> Result<image::RgbaImage, String> {
        let mut rgba = image::load_from_memory(src_png)
            .map_err(|e| format!("解码贴图失败：{e}"))?
            .into_rgba8();
        if !marks.is_empty() {
            render_text_marks_onto_rgba(&mut rgba, marks);
        }
        rgba = match transform.quarter_turns % 4 {
            1 => image::imageops::rotate90(&rgba),
            2 => image::imageops::rotate180(&rgba),
            3 => image::imageops::rotate270(&rgba),
            _ => rgba,
        };
        if transform.flip_h {
            rgba = image::imageops::flip_horizontal(&rgba);
        }
        if transform.flip_v {
            rgba = image::imageops::flip_vertical(&rgba);
        }
        if !effects.is_identity() { rgba = apply_image_effects(&rgba, effects); }
        if !viewport.is_full() {
            rgba = crop_rgba_to_viewport(&rgba, viewport);
        }
        Ok(rgba)
    }

    fn current_export_png(entry: &PinEntry, force_original: bool) -> Result<Vec<u8>, String> {
        if force_original {
            return Ok(entry.original_png.to_vec());
        }
        let src_png = active_source_png(entry);
        if entry.transform.is_identity()
            && entry.effects.is_identity()
            && entry.text_marks.is_empty()
            && entry.viewport.is_full()
        {
            return Ok(src_png.to_vec());
        }
        let rgba = export_pixels(&src_png, entry.transform, entry.effects, &entry.text_marks, entry.viewport)?;
        let mut buf = std::io::Cursor::new(Vec::new());
        rgba.write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
        Ok(buf.into_inner())
    }

    fn apply_native_options_ex(hwnd: HWND, options: PinOptions, input_override: bool) {
        let alpha = (options.opacity.clamp(0.2, 1.0) * 255.0).round() as u8;
        let effective_passthrough = options.passthrough && !input_override;
        unsafe {
            if let Err(error) = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) {
                tracing::warn!(?error, "SetLayeredWindowAttributes failed");
            }
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut next_ex = if effective_passthrough {
                ex_style | (WS_EX_TRANSPARENT.0 as isize)
            } else {
                ex_style & !(WS_EX_TRANSPARENT.0 as isize)
            };
            // P01：取消窗口置顶时移出 WS_EX_TOOLWINDOW 并添加 WS_EX_APPWINDOW 使其在任务栏显示图标
            if options.always_on_top {
                next_ex = (next_ex | (WS_EX_TOOLWINDOW.0 as isize)) & !(WS_EX_APPWINDOW.0 as isize);
            } else {
                next_ex = (next_ex & !(WS_EX_TOOLWINDOW.0 as isize)) | (WS_EX_APPWINDOW.0 as isize);
            }
            if next_ex != ex_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
            }
            let z_order = if options.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                hwnd,
                Some(z_order),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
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
                let _ = KillTimer(Some(hwnd), PASSTHROUGH_ALT_TIMER_ID);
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
        if next.passthrough {
            // P01：开启鼠标穿透时自动降低不透明度提示当前处于穿透状态
            entry.passthrough_saved_opacity = Some(next.opacity);
            if next.opacity > 0.55 {
                next.opacity = 0.55;
            }
        } else {
            entry.input_override = false;
            if let Some(prev) = entry.passthrough_saved_opacity.take() {
                next.opacity = prev;
            }
        }
        sync_options_to_runtime(entry, next);
        if next.passthrough {
            set_pin_toast(entry, "鼠标穿透已开启 · 悬停底部条或按 Alt 解除");
        } else {
            set_pin_toast(entry, "已解除鼠标穿透");
        }
    }

    fn toggle_lock_with_feedback(entry: &mut PinEntry) {
        let mut next = entry.options;
        next.locked = !next.locked;
        sync_options_to_runtime(entry, next);
        if next.locked {
            set_pin_toast(entry, "贴图已锁定（按 L 或右键解锁）");
        } else {
            set_pin_toast(entry, "已解锁贴图");
        }
    }

    fn toggle_topmost_with_feedback(entry: &mut PinEntry) {
        let mut next = entry.options;
        next.always_on_top = !next.always_on_top;
        sync_options_to_runtime(entry, next);
        if next.always_on_top {
            set_pin_toast(entry, "已恢复窗口置顶");
        } else {
            set_pin_toast(entry, "已取消置顶（可在任务栏切换）");
        }
    }

    fn toggle_viewport_mode(entry: &mut PinEntry) {
        if entry.thumbnail_saved.is_some() {
            toggle_thumbnail(entry);
        }
        entry.viewport_mode = !entry.viewport_mode;
        entry.viewport_select_drag = None;
        entry.viewport_pan_drag = None;
        if !entry.viewport_mode {
            entry.viewport = NormalizedViewport::default();
            entry.pixel_exact = false;
            schedule_detail(entry);
            set_pin_toast(entry, "已退出视口缩略图模式");
        } else {
            set_pin_toast(
                entry,
                "视口缩略图模式 · 右键拖框选区 · Shift+拖平移 · 右键裁剪",
            );
        }
        unsafe {
            let _ = InvalidateRect(Some(entry.hwnd), None, false);
        }
    }

    fn commit_viewport_crop(entry: &mut PinEntry) {
        if entry.viewport.is_full() {
            set_pin_toast(entry, "请先在视口模式下右键拖选裁剪区域");
            return;
        }
        let Ok(cropped_png) = current_export_png(entry, false) else {
            set_pin_toast(entry, "裁剪图像失败");
            return;
        };
        let Ok(decoded) = image::load_from_memory(&cropped_png) else {
            set_pin_toast(entry, "解码裁剪图像失败");
            return;
        };
        let (cw, ch) = (decoded.width().max(16), decoded.height().max(16));
        let new_arc: Arc<[u8]> = Arc::from(cropped_png.into_boxed_slice());
        entry.png = Arc::clone(&new_arc);
        entry.annotated_png = None;
        entry.translated_png = None;
        entry.show_translated = false;
        entry.text_marks.clear();
        entry.ocr_blocks.clear();
        entry.selected_text.clear();
        entry.selected_rects.clear();
        entry.transform = PinTransform::default();
        entry.effects = PinImageEffects::default();
        entry.viewport = NormalizedViewport::default();
        entry.viewport_mode = false;
        {
            let mut rt = entry
                .app
                .pin_runtime
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            rt.data.insert(entry.id.clone(), Arc::clone(&new_arc));
            if let Some(g) = rt.geometries.get_mut(&entry.id) {
                g.base_width = cw;
                g.base_height = ch;
            }
        }
        if rebuild_pin_bitmap(entry).is_ok() {
            if let Ok((x, y, _, _)) = get_rect_tuple(entry.hwnd) {
                unsafe {
                    let _ = SetWindowPos(
                        entry.hwnd,
                        None,
                        x,
                        y,
                        cw as i32,
                        ch as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            entry.app.events.send(crate::events::AppEvent::PinAction(
                crate::events::PinEvent::AutoOcrRequested {
                    pin_id: entry.id.clone(),
                    png: new_arc,
                },
            ));
            pin_archive::schedule(entry.app.clone());
            set_pin_toast(entry, format!("已裁剪为 {cw}×{ch}"));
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
        let prev = entry.transform;
        entry.transform = next_transform;
        if rebuild_pin_bitmap(entry).is_err() {
            entry.transform = prev;
            set_pin_toast(entry, "图像变换失败");
            return;
        }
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

    fn apply_effects_update(entry: &mut PinEntry, next_fx: PinImageEffects, label: String) {
        let prev = entry.effects;
        entry.effects = next_fx;
        if rebuild_pin_bitmap(entry).is_err() {
            entry.effects = prev;
            set_pin_toast(entry, "应用图像滤镜失败");
            return;
        }
        set_pin_toast(entry, label);
    }

    fn detail_demand(entry: &PinEntry) -> u32 {
        let Ok((_, _, w, h)) = get_rect_tuple(entry.hwnd) else { return MAX_DISPLAY_EDGE };
        (w as f64 / entry.viewport.w.max(0.001))
            .max(h as f64 / entry.viewport.h.max(0.001)).ceil() as u32
    }

    fn schedule_detail(entry: &PinEntry) {
        if entry.source_size.0.max(entry.source_size.1) > MAX_DISPLAY_EDGE
            && matches!(entry.kind, PinKindState::Image)
        {
            // 仅在交互停稳后重新取样，滚轮动画期间复用当前位图。
            unsafe { SetTimer(Some(entry.hwnd), DETAIL_TIMER_ID, 180, None); }
        }
    }

    fn actual_pixels(entry: &mut PinEntry) {
        if entry.thumbnail_saved.is_some() {
            toggle_thumbnail(entry);
        }
        let (sw, sh) = entry.source_size;
        let (_, _, w, h) = entry.viewport.to_pixel_rect(sw, sh);
        if detail_dimensions(sw, sh, sw.max(sh)) != (sw, sh) {
            set_pin_toast(entry, "图像超出高清预览预算，复制仍保留原图");
            return;
        }
        let Ok((x, y, old_w, old_h)) = get_rect_tuple(entry.hwnd) else { return };
        entry.wheel_zoom = None;
        let left = x + (old_w as i32 - w as i32) / 2;
        let top = y + (old_h as i32 - h as i32) / 2;
        if let Err(err) = unsafe {
            SetWindowPos(entry.hwnd, None, left, top, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE)
        } {
            set_pin_toast(entry, format!("切换原始像素失败：{err}"));
            return;
        }
        entry.pixel_exact = true;
        schedule_detail(entry);
        set_pin_toast(entry, format!("原始像素 1:1 · {w} × {h}"));
        pin_archive::schedule(entry.app.clone());
    }

    fn reset_view(entry: &mut PinEntry) {
        if entry.thumbnail_saved.is_some() {
            toggle_thumbnail(entry);
        }
        let swap_axes = entry.transform.quarter_turns % 2 == 1;
        entry.transform = PinTransform::default();
        entry.effects = PinImageEffects::default();
        entry.viewport = NormalizedViewport::default();
        entry.viewport_mode = false;
        let _ = rebuild_pin_bitmap(entry);
        if swap_axes {
            if let Ok((x, y, w, h)) = get_rect_tuple(entry.hwnd) {
                let mut runtime = entry
                    .app
                    .pin_runtime
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(geom) = runtime.geometries.get_mut(&entry.id) {
                    std::mem::swap(&mut geom.base_width, &mut geom.base_height);
                }
                drop(runtime);
                unsafe {
                    let _ = SetWindowPos(
                        entry.hwnd,
                        None,
                        x,
                        y,
                        h.max(1) as i32,
                        w.max(1) as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
        apply_zoom(entry, 1.0, None, Some(1.0));
        set_pin_toast(entry, "已重置视图与滤镜 (100%)");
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
        entry.pixel_exact = false;
        let current_scale = width as f64 / runtime_geom.base_width.max(1) as f64;
        let min_scale = (48.0 / runtime_geom.base_width.max(1) as f64)
            .max(48.0 / runtime_geom.base_height.max(1) as f64)
            .clamp(0.15, 1.0);
        let next_scale = absolute_scale
            .unwrap_or_else(|| current_scale * factor)
            .clamp(min_scale, 3.0);
        let next_w = (runtime_geom.base_width as f64 * next_scale)
            .round()
            .max(48.0);
        let next_h = (runtime_geom.base_height as f64 * next_scale)
            .round()
            .max(48.0);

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
        schedule_detail(entry);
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
            (x, y)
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

    fn run_pin_copy_ex(entry: &mut PinEntry, force_original: bool) {
        let id = entry.id.clone();
        // P14：动态贴图 Ctrl+C 同时写入动图文件（CF_HDROP）与当前帧图像（CF_DIB）
        if let PinKindState::Animated { seq, frame_idx, .. } = &entry.kind {
            let backup = seq.backup_path.clone();
            if let Some(frame) = seq.frames.get(*frame_idx).or_else(|| seq.frames.first()) {
                let w = frame.rgba.width();
                let h = frame.rgba.height();
                let raw = frame.rgba.as_raw().to_vec();
                crate::spawn(async move {
                    match crate::capture::clipboard::write_file_and_rgba(&backup, w, h, &raw) {
                        Ok(()) => show_toast(&id, "已复制动图文件与当前帧"),
                        Err(e) => show_toast(&id, format!("复制动图失败：{e}")),
                    }
                });
                return;
            }
        }
        // 原图、透明内容和降采样预览都从源数据导出。普通贴图直接复用当前完整分辨率。
        let cached = entry.display_rgba.clone().filter(|img| {
            !force_original && !entry.has_transparency && img.dimensions() == entry.source_size
        });
        let (source, transform, effects, marks, viewport) = if force_original {
            (entry.original_png.clone(), PinTransform::default(), PinImageEffects::default(),
                Vec::new(), NormalizedViewport::default())
        } else {
            (active_source_png(entry), entry.transform, entry.effects, entry.text_marks.clone(), entry.viewport)
        };
        let owner = entry.hwnd.0 as isize;
        let label = if force_original { "已复制原始图像" } else { "已复制图片" };
        crate::spawn(async move {
            let result = (|| {
                let rgba = if let Some(img) = cached {
                    if viewport.is_full() { img } else { Arc::new(crop_rgba_to_viewport(&img, viewport)) }
                } else {
                    Arc::new(export_pixels(&source, transform, effects, &marks, viewport)?)
                };
                let (w, h) = rgba.dimensions();
                if image_has_transparency(&rgba) {
                    return crate::capture::clipboard::write_rgba(w, h, rgba.as_raw());
                }
                let mut bgra = vec![0; rgba.as_raw().len()];
                rgba_to_bgra_fast(rgba.as_raw(), &mut bgra);
                crate::capture::clipboard::write_capture_bgra(owner, w, h, w as usize * 4, &bgra)
            })();
            match result {
                Ok(()) => show_toast(&id, label),
                Err(error) => show_toast(&id, format!("复制失败：{error}")),
            }
        });
    }

    fn run_pin_copy(entry: &mut PinEntry) {
        let default_orig = pin_runtime_prefs().default_copy_original;
        run_pin_copy_ex(entry, default_orig);
    }

    fn run_pin_save_ex(entry: &mut PinEntry, force_original: bool) {
        let Ok(png) = current_export_png(entry, force_original) else {
            set_pin_toast(entry, "准备保存贴图失败");
            return;
        };
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::SaveRequested {
                pin_id: entry.id.clone(),
                png: Arc::from(png.into_boxed_slice()),
            },
        ));
        set_pin_toast(
            entry,
            if force_original {
                "已请求保存原始图像"
            } else {
                "已请求保存图片"
            },
        );
    }

    fn run_pin_save(entry: &mut PinEntry) {
        let default_orig = pin_runtime_prefs().default_save_original;
        run_pin_save_ex(entry, default_orig);
    }

    fn run_pin_print(entry: &mut PinEntry) {
        let id = entry.id.clone();
        let Ok(png) = current_export_png(entry, false) else {
            set_pin_toast(entry, "准备打印贴图失败");
            return;
        };
        set_pin_toast(entry, "正在唤起系统打印预览…");
        crate::spawn(async move {
            if let Err(err) = crate::capture::capture::print_png_via_windows_shell(&png) {
                show_toast(&id, format!("打印失败：{err}"));
            }
        });
    }

    fn run_pin_ocr(entry: &mut PinEntry) {
        let png = active_source_png(entry);
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::OcrRequested {
                pin_id: entry.id.clone(),
                png,
            },
        ));
        set_pin_toast(entry, "正在识别文字…");
    }

    fn run_pin_qr(entry: &mut PinEntry) {
        let png = active_source_png(entry);
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::QrRequested {
                pin_id: entry.id.clone(),
                png,
            },
        ));
        set_pin_toast(entry, "正在扫描二维码…");
    }

    fn run_pin_translate(entry: &mut PinEntry) {
        if entry.translated_png.is_some() {
            entry.show_translated = !entry.show_translated;
            let _ = rebuild_pin_bitmap(entry);
            set_pin_toast(
                entry,
                if entry.show_translated {
                    "已显示译文"
                } else {
                    "已恢复原图"
                },
            );
            return;
        }
        let png = active_source_png(entry);
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::TranslateRequested {
                pin_id: entry.id.clone(),
                png,
            },
        ));
        set_pin_toast(entry, "正在翻译贴图文字…");
    }

    fn run_pin_annotate(entry: &mut PinEntry) {
        let Ok((x, y, width, height)) = get_rect_tuple(entry.hwnd) else {
            return;
        };
        let png = active_source_png(entry);
        entry.app.events.send(crate::events::AppEvent::PinAction(
            crate::events::PinEvent::AnnotateRequested {
                pin_id: entry.id.clone(),
                png,
                x,
                y,
                width,
                height,
            },
        ));
        set_pin_toast(entry, "正在打开原地标注…");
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

    const EXTERNAL_TB_BUTTONS: &[ToolbarBtn] = &[
        ToolbarBtn::Thumbnail,
        ToolbarBtn::Opacity,
        ToolbarBtn::Passthrough,
        ToolbarBtn::Copy,
        ToolbarBtn::Ocr,
        ToolbarBtn::Close,
    ];

    fn external_toolbar_btn_rects(vertical: bool) -> Vec<(ToolbarBtn, RECT)> {
        const BTN: i32 = 30;
        const GAP: i32 = 4;
        const PAD: i32 = 4;
        EXTERNAL_TB_BUTTONS
            .iter()
            .enumerate()
            .map(|(i, &btn)| {
                let offset = PAD + (i as i32) * (BTN + GAP);
                let rc = if vertical {
                    RECT {
                        left: PAD,
                        top: offset,
                        right: PAD + BTN,
                        bottom: offset + BTN,
                    }
                } else {
                    RECT {
                        left: offset,
                        top: PAD,
                        right: offset + BTN,
                        bottom: PAD + BTN,
                    }
                };
                (btn, rc)
            })
            .collect()
    }

    fn hit_test_external_toolbar(vertical: bool, x: i32, y: i32) -> Option<ToolbarBtn> {
        for (btn, rc) in external_toolbar_btn_rects(vertical) {
            if x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom {
                return Some(btn);
            }
        }
        None
    }

    fn ensure_toolbar_window(st: &mut ThreadState) -> Option<HWND> {
        if let Some(hwnd) = st.toolbar_hwnd {
            if unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() } {
                return Some(hwnd);
            }
        }
        unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let class_w = wide_null(PIN_TOOLBAR_CLASS_NAME);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE
                    | WS_EX_LAYERED,
                PCWSTR(class_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                212,
                38,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
            .ok()?;
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA);
            let corner_pref: u32 = 2; // DWMWCP_ROUND
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const u32 as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            st.toolbar_hwnd = Some(hwnd);
            Some(hwnd)
        }
    }

    fn hide_external_toolbar(st: &mut ThreadState) {
        st.toolbar_hovered = false;
        st.toolbar_hovered_btn = None;
        st.toolbar_pressed_btn = None;
        st.toolbar_owner_id = None;
        if let Some(tb) = st.toolbar_hwnd {
            unsafe {
                let _ = KillTimer(Some(tb), TOOLBAR_HIDE_TIMER_ID);
                let _ = ShowWindow(tb, SW_HIDE);
            }
        }
    }

    fn schedule_hide_external_toolbar(st: &mut ThreadState, delay_ms: u32) {
        if let Some(tb) = st.toolbar_hwnd {
            unsafe {
                let _ = SetTimer(Some(tb), TOOLBAR_HIDE_TIMER_ID, delay_ms, None);
            }
        }
    }

    fn sync_external_toolbar(st: &mut ThreadState, owner_id: Option<&str>) {
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        let Some(id) = owner_id else {
            hide_external_toolbar(st);
            return;
        };
        let Some((pin_hwnd, should_show)) = st.pins_by_id.get(id).map(|e| {
            (
                e.hwnd,
                e.thumbnail_saved.is_none()
                    && (e.hovered || e.input_override || st.toolbar_hovered),
            )
        }) else {
            hide_external_toolbar(st);
            return;
        };
        if !should_show {
            hide_external_toolbar(st);
            return;
        }
        let Ok((wx, wy, ww, wh)) = get_rect_tuple(pin_hwnd) else {
            return;
        };
        let Some(tb) = ensure_toolbar_window(st) else {
            return;
        };
        let pos_pref = PIN_TOOLBAR_POS.load(std::sync::atomic::Ordering::Relaxed);
        let vertical = pos_pref == 2 || pos_pref == 3;
        let count = EXTERNAL_TB_BUTTONS.len() as i32;
        let long_side = count * 30 + (count - 1) * 4 + 8;
        let short_side = 38;
        let (bw, bh) = if vertical {
            (short_side, long_side)
        } else {
            (long_side, short_side)
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon = unsafe { MonitorFromWindow(pin_hwnd, MONITOR_DEFAULTTONEAREST) };
        let work = if unsafe { GetMonitorInfoW(mon, &mut info) }.as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let gap = 6;
        let (mut bx, mut by) = match pos_pref {
            1 => {
                // Top (flip to Bottom if clipped)
                let top_y = wy - bh - gap;
                let y = if top_y >= work.top {
                    top_y
                } else {
                    wy + wh as i32 + gap
                };
                (wx + (ww as i32 - bw) / 2, y)
            }
            2 => {
                // Left (flip to Right if clipped)
                let left_x = wx - bw - gap;
                let x = if left_x >= work.left {
                    left_x
                } else {
                    wx + ww as i32 + gap
                };
                (x, wy + (wh as i32 - bh) / 2)
            }
            3 => {
                // Right (flip to Left if clipped)
                let right_x = wx + ww as i32 + gap;
                let x = if right_x + bw <= work.right {
                    right_x
                } else {
                    wx - bw - gap
                };
                (x, wy + (wh as i32 - bh) / 2)
            }
            _ => {
                // Bottom (default; flip to Top if clipped)
                let below_y = wy + wh as i32 + gap;
                let y = if below_y + bh <= work.bottom {
                    below_y
                } else {
                    wy - bh - gap
                };
                (wx + (ww as i32 - bw) / 2, y)
            }
        };
        bx = bx.clamp(work.left + 4, (work.right - bw - 4).max(work.left + 4));
        by = by.clamp(work.top + 4, (work.bottom - bh - 4).max(work.top + 4));

        st.toolbar_owner_id = Some(id.to_string());
        st.toolbar_vertical = vertical;
        unsafe {
            let _ = KillTimer(Some(tb), TOOLBAR_HIDE_TIMER_ID);
            let _ = SetWindowPos(
                tb,
                Some(HWND_TOPMOST),
                bx,
                by,
                bw,
                bh,
                SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(tb), None, false);
        }
    }

    unsafe extern "system" fn toolbar_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut track = false;
                let mut repaint = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if !st.toolbar_hovered {
                                st.toolbar_hovered = true;
                                track = true;
                            }
                            let _ = unsafe { KillTimer(Some(hwnd), TOOLBAR_HIDE_TIMER_ID) };
                            let hit = hit_test_external_toolbar(st.toolbar_vertical, cx, cy);
                            if st.toolbar_hovered_btn != hit {
                                st.toolbar_hovered_btn = hit;
                                repaint = true;
                            }
                        }
                    }
                });
                if track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                if repaint {
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            st.toolbar_hovered = false;
                            st.toolbar_hovered_btn = None;
                            st.toolbar_pressed_btn = None;
                            schedule_hide_external_toolbar(st, 160);
                        }
                    }
                });
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TOOLBAR_HIDE_TIMER_ID {
                    let _ = unsafe { KillTimer(Some(hwnd), TOOLBAR_HIDE_TIMER_ID) };
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                let keep = st.toolbar_hovered
                                    || st
                                        .toolbar_owner_id
                                        .as_ref()
                                        .and_then(|id| st.pins_by_id.get(id))
                                        .is_some_and(|e| {
                                            e.thumbnail_saved.is_none()
                                                && (e.hovered || e.input_override)
                                        });
                                if !keep {
                                    hide_external_toolbar(st);
                                }
                            }
                        }
                    });
                    return LRESULT(0);
                }
            }
            WM_LBUTTONDOWN => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            st.toolbar_pressed_btn =
                                hit_test_external_toolbar(st.toolbar_vertical, cx, cy);
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            let hit = hit_test_external_toolbar(st.toolbar_vertical, cx, cy);
                            if let Some(pressed) = st.toolbar_pressed_btn.take() {
                                if hit == Some(pressed) {
                                    if let Some(owner_id) = st.toolbar_owner_id.clone() {
                                        if let Some(entry) = st.pins_by_id.get_mut(&owner_id) {
                                            execute_toolbar_action(entry, pressed);
                                        }
                                        if matches!(
                                            pressed,
                                            ToolbarBtn::Close | ToolbarBtn::Thumbnail
                                        ) {
                                            hide_external_toolbar(st);
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                let mut client = RECT::default();
                let _ = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client)
                };
                THREAD_STATE.with(|cell| {
                    if let Ok(state) = cell.try_borrow() {
                        if let Some(st) = state.as_ref() {
                            let bg_brush = unsafe { CreateSolidBrush(COLORREF(0x001B1818)) };
                            let _ = unsafe {
                                windows::Win32::Graphics::Gdi::FillRect(hdc, &client, bg_brush)
                            };
                            let _ = unsafe { DeleteObject(HGDIOBJ(bg_brush.0)) };

                            let opts = st
                                .toolbar_owner_id
                                .as_ref()
                                .and_then(|id| st.pins_by_id.get(id))
                                .map(|e| e.options)
                                .unwrap_or_default();
                            let prev_icon_font = if !st.icon_font.is_invalid() {
                                Some(unsafe { SelectObject(hdc, HGDIOBJ(st.icon_font.0)) })
                            } else {
                                None
                            };
                            unsafe { SetBkMode(hdc, TRANSPARENT) };
                            for (btn, mut rc) in external_toolbar_btn_rects(st.toolbar_vertical) {
                                let is_hovered = st.toolbar_hovered_btn == Some(btn);
                                let is_active = match btn {
                                    ToolbarBtn::Passthrough => opts.passthrough,
                                    ToolbarBtn::Opacity => (opts.opacity * 100.0).round() < 99.0,
                                    _ => false,
                                };
                                let btn_bg = if btn == ToolbarBtn::Close && is_hovered {
                                    Some((225, 59, 59, 230))
                                } else if btn == ToolbarBtn::Passthrough && is_active {
                                    Some((6, 182, 212, 230))
                                } else if is_hovered {
                                    Some((255, 255, 255, 48))
                                } else if is_active {
                                    Some((255, 255, 255, 30))
                                } else {
                                    None
                                };
                                if let Some(rgba) = btn_bg {
                                    blend_rounded_rect(hdc, rc, 6.0, rgba, None);
                                }
                                if let Some(mask) = pin_toolbar_icon_mask(btn, opts) {
                                    blend_glyph_mask(hdc, rc, mask, (255, 255, 255));
                                } else {
                                    unsafe {
                                        SetTextColor(hdc, COLORREF(0x00FFFFFF));
                                        let mut wg = wide_null(btn.fluent_glyph(opts));
                                        let glen = wg.len().saturating_sub(1);
                                        DrawTextW(
                                            hdc,
                                            &mut wg[..glen],
                                            &mut rc,
                                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                                        );
                                    }
                                }
                            }
                            if let Some(prev) = prev_icon_font {
                                unsafe { SelectObject(hdc, prev) };
                            }
                        }
                    }
                });
                let _ = unsafe { EndPaint(hwnd, &ps) };
                return LRESULT(0);
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// 根据贴图窗口与屏幕工作区计算外部浮动工具条的弹出锚点：默认居中放在贴图**下方**外侧，
    /// 底部空间不足时自动翻转至贴图**上方**外侧（要求 #13）。
    fn compute_external_popup_anchor(hwnd: HWND, fallback: POINT) -> POINT {
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        let Ok((wx, wy, ww, wh)) = get_rect_tuple(hwnd) else {
            return fallback;
        };
        let anchor_x = wx + (ww as i32) / 4;
        let below_y = wy + wh as i32 + 6;
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let work_bottom = if unsafe { GetMonitorInfoW(mon, &mut info) }.as_bool() {
            info.rcWork.bottom
        } else {
            below_y + 200
        };
        let anchor_y = if below_y + 180 <= work_bottom {
            below_y
        } else {
            (wy - 186).max(info.rcWork.top + 8)
        };
        POINT {
            x: anchor_x,
            y: anchor_y,
        }
    }

    fn show_text_selection_menu(key: isize, screen_pt: POINT) {
        let info = THREAD_STATE.with(|cell| {
            let st = cell.try_borrow().ok()?;
            let st = st.as_ref()?;
            let id = st.id_by_hwnd.get(&key)?;
            let entry = st.pins_by_id.get(id)?;
            if entry.selected_text.trim().is_empty() {
                return None;
            }
            Some((
                entry.id.clone(),
                entry.hwnd,
                entry.selected_text.clone(),
                entry.selected_rects.clone(),
                !entry.text_marks.is_empty(),
            ))
        });
        let Some((pin_id, hwnd, selected_text, selected_rects, has_marks)) = info else {
            return;
        };
        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let append = |m: HMENU, flags, id: usize, label: &str| {
                let w = wide_null(label);
                let _ = AppendMenuW(m, flags, id, PCWSTR(w.as_ptr()));
            };
            append(menu, MF_STRING, CMD_TXT_COPY as usize, "复制选中文字\tCtrl+C");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append(menu, MF_STRING, CMD_TXT_HIGHLIGHT as usize, "荧光笔高亮");
            append(menu, MF_STRING, CMD_TXT_WAVE as usize, "波浪线标记");
            append(menu, MF_STRING, CMD_TXT_UNDERLINE as usize, "下划线标记");
            append(menu, MF_STRING, CMD_TXT_STRIKEOUT as usize, "删除线标记");
            if has_marks {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                append(menu, MF_STRING, CMD_TXT_CLEAR_MARKS as usize, "清除文字标记");
            }
            let _ = SetFocus(Some(hwnd));
            // 要求 #13：划词操作工具默认弹出在贴图外部下方（空间不足自动翻到上方），绝不遮挡贴图内容
            let popup_pt = compute_external_popup_anchor(hwnd, screen_pt);
            let selected = TrackPopupMenuEx(
                menu,
                (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
                popup_pt.x,
                popup_pt.y,
                hwnd,
                None,
            )
            .0 as u32;
            let _ = DestroyMenu(menu);
            selected
        };
        if cmd == 0 {
            return;
        }
        THREAD_STATE.with(|cell| {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return;
            };
            let Some(st) = state.as_mut() else { return };
            let Some(entry) = st.pins_by_id.get_mut(&pin_id) else {
                return;
            };
            match cmd {
                CMD_TXT_COPY => {
                    let text = selected_text.clone();
                    let id = pin_id.clone();
                    crate::spawn(async move {
                        match crate::capture::clipboard::write_text(text) {
                            Ok(()) => show_toast(&id, "已复制选中文字"),
                            Err(e) => show_toast(&id, format!("复制失败：{e}")),
                        }
                    });
                }
                CMD_TXT_HIGHLIGHT | CMD_TXT_WAVE | CMD_TXT_UNDERLINE | CMD_TXT_STRIKEOUT => {
                    let (kind, color) = match cmd {
                        CMD_TXT_HIGHLIGHT => (PinTextMarkKind::Highlighter, [250, 204, 21, 108]),
                        CMD_TXT_WAVE => (PinTextMarkKind::Wave, [239, 68, 68, 228]),
                        CMD_TXT_UNDERLINE => (PinTextMarkKind::Underline, [59, 130, 246, 228]),
                        _ => (PinTextMarkKind::Strikeout, [239, 68, 68, 228]),
                    };
                    for rect in &selected_rects {
                        entry.text_marks.push(PinTextMark {
                            kind,
                            rect_img: *rect,
                            color_rgba: color,
                        });
                    }
                    entry.selected_text.clear();
                    entry.selected_rects.clear();
                    let _ = rebuild_pin_bitmap(entry);
                    set_pin_toast(entry, format!("已添加{}", kind.label()));
                }
                CMD_TXT_CLEAR_MARKS => {
                    entry.text_marks.clear();
                    entry.selected_text.clear();
                    entry.selected_rects.clear();
                    let _ = rebuild_pin_bitmap(entry);
                    set_pin_toast(entry, "已清除全部文字标记");
                }
                _ => {}
            }
        });
    }

    #[derive(Clone)]
    enum MenuKindInfo {
        Image,
        Color(Vec<(&'static str, String)>),
        RichText {
            has_html: bool,
            use_html: bool,
        },
        Files {
            clicked_file: Option<std::path::PathBuf>,
            all_files: Vec<std::path::PathBuf>,
        },
        Animated {
            frame_idx: usize,
            total_frames: usize,
            playing: bool,
            speed: f64,
        },
        WindowPip {
            source_title: String,
            source_hidden: bool,
        },
    }

    fn show_context_menu(key: isize, screen_pt: POINT) {
        let snapshot = THREAD_STATE.with(|cell| {
            let state = cell.try_borrow().ok()?;
            let st = state.as_ref()?;
            let id = st.id_by_hwnd.get(&key)?;
            let entry = st.pins_by_id.get(id)?;
            let client_h = get_rect_tuple(entry.hwnd).map(|(_, _, _, h)| h as i32).unwrap_or(100);
            let kind_info = match &entry.kind {
                PinKindState::Image => MenuKindInfo::Image,
                PinKindState::Color(meta) => MenuKindInfo::Color(meta.copy_formats()),
                PinKindState::RichText(meta) => MenuKindInfo::RichText {
                    has_html: meta.html.is_some(),
                    use_html: meta.use_html,
                },
                PinKindState::Files(meta) => MenuKindInfo::Files {
                    clicked_file: meta.hit_file_at(entry.last_rclick_y, client_h).cloned(),
                    all_files: meta.files.clone(),
                },
                PinKindState::Animated {
                    seq,
                    frame_idx,
                    playing,
                    speed,
                } => MenuKindInfo::Animated {
                    frame_idx: *frame_idx,
                    total_frames: seq.frames.len(),
                    playing: *playing,
                    speed: *speed,
                },
                PinKindState::WindowPip {
                    spec,
                    source_hidden,
                    ..
                } => MenuKindInfo::WindowPip {
                    source_title: spec.source_title.clone(),
                    source_hidden: *source_hidden,
                },
            };
            Some((
                entry.id.clone(),
                entry.app.clone(),
                entry.hwnd,
                entry.options,
                entry.thumbnail_saved.is_some(),
                entry.viewport_mode,
                !entry.viewport.is_full(),
                entry.viewport_zoom_content_only,
                entry.effects,
                entry.has_transparency,
                entry.transparent_mode,
                entry.annotated_png.is_some(),
                entry.hide_annotations,
                entry.translated_png.is_some(),
                entry.show_translated,
                entry.text_select_enabled,
                !entry.text_marks.is_empty(),
                kind_info,
            ))
        });
        let Some((
            pin_id,
            app,
            hwnd,
            options,
            is_thumbnail,
            viewport_mode,
            has_viewport_crop,
            vp_zoom_content_only,
            effects,
            has_transparency,
            transparent_mode,
            has_annotations,
            hide_annotations,
            has_translation,
            show_translated,
            text_select_enabled,
            has_text_marks,
            kind_info,
        )) = snapshot
        else {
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

            // P11–P15：各专属形态贴图顶部快捷菜单项
            match &kind_info {
                MenuKindInfo::Color(formats) => {
                    for (idx, (label, val)) in formats.iter().enumerate() {
                        append(
                            menu,
                            MF_STRING,
                            (CMD_COLOR_FMT_BASE as usize) + idx,
                            &format!("复制 {label}：{val}"),
                        );
                    }
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuKindInfo::RichText { has_html, use_html } => {
                    append(menu, MF_STRING, CMD_RICHTEXT_COPY_PLAIN as usize, "复制纯文本\tCtrl+Shift+C");
                    if *has_html {
                        append(menu, MF_STRING, CMD_RICHTEXT_COPY_HTML as usize, "复制 HTML 富文本\tCtrl+Alt+C");
                        let fl = if *use_html { MF_CHECKED } else { MF_UNCHECKED };
                        append(
                            menu,
                            MF_STRING | fl,
                            CMD_RICHTEXT_TOGGLE_HTML as usize,
                            if *use_html { "富文本显示（按 F 切纯文本）\tF" } else { "纯文本显示（按 F 切富文本）\tF" },
                        );
                    }
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuKindInfo::Files { clicked_file, all_files } => {
                    let item_name = clicked_file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "文件".into());
                    append(menu, MF_STRING, CMD_FILE_OPEN as usize, &format!("打开「{item_name}」"));
                    append(menu, MF_STRING, CMD_FILE_REVEAL as usize, "在资源管理器中查看");
                    append(menu, MF_STRING, CMD_FILE_COPY_ONE as usize, "复制此文件");
                    if all_files.len() > 1 {
                        append(
                            menu,
                            MF_STRING,
                            CMD_FILE_COPY_ALL as usize,
                            &format!("复制全部 {} 个文件", all_files.len()),
                        );
                    }
                    append(menu, MF_STRING, CMD_FILE_COPY_PATH as usize, "复制此文件路径");
                    if all_files.len() > 1 {
                        append(menu, MF_STRING, CMD_FILE_COPY_ALL_PATHS as usize, "复制全部文件路径");
                    }
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuKindInfo::Animated {
                    frame_idx,
                    total_frames,
                    playing,
                    speed,
                } => {
                    append(
                        menu,
                        MF_STRING,
                        CMD_ANIM_PLAY_PAUSE as usize,
                        &format!(
                            "{}（帧 {}/{} · {:.2}x）\tSpace",
                            if *playing { "暂停动图" } else { "播放动图" },
                            frame_idx + 1,
                            total_frames,
                            speed
                        ),
                    );
                    append(menu, MF_STRING, CMD_ANIM_SPEED_UP as usize, "加速 (×1.5)\t↑");
                    append(menu, MF_STRING, CMD_ANIM_SPEED_DOWN as usize, "减速 (×2/3)\t↓");
                    append(menu, MF_STRING, CMD_ANIM_SPEED_RESET as usize, "重置速度 (1.0x)\tR");
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuKindInfo::WindowPip {
                    source_title,
                    source_hidden,
                } => {
                    append(
                        menu,
                        MF_STRING,
                        CMD_PIP_SOLIDIFY as usize,
                        &format!("固化为图片贴图（{}）\tP", source_title),
                    );
                    let fl = if *source_hidden { MF_CHECKED } else { MF_UNCHECKED };
                    append(
                        menu,
                        MF_STRING | fl,
                        CMD_PIP_TOGGLE_HIDE_SRC as usize,
                        "隐藏原窗口（关闭贴图时自动恢复）",
                    );
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuKindInfo::Image => {}
            }

            // 核心高频操作（精简置顶）
            append(menu, MF_STRING, CMD_COPY as usize, "复制\tCtrl+C");
            append(menu, MF_STRING, CMD_SAVE as usize, "另存为…\tCtrl+S");
            append(menu, MF_STRING, CMD_ANNOTATE as usize, "原地标注\tSpace");
            append(menu, MF_STRING, CMD_OCR as usize, "识别文字 (OCR)\tCtrl+O");
            append(
                menu,
                MF_STRING | if show_translated { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TRANSLATE as usize,
                if has_translation {
                    if show_translated { "恢复原文" } else { "显示译文" }
                } else {
                    "翻译文字"
                },
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            // 分类 1：更多输出
            if let Ok(output_menu) = CreatePopupMenu() {
                append(output_menu, MF_STRING, CMD_COPY_ORIGINAL as usize, "复制原始图像");
                append(output_menu, MF_STRING, CMD_SAVE_ORIGINAL as usize, "原始图像另存为…");
                let _ = AppendMenuW(output_menu, MF_SEPARATOR, 0, PCWSTR::null());
                append(output_menu, MF_STRING, CMD_OPEN_STUDIO as usize, "在工作台编辑");
                append(output_menu, MF_STRING, CMD_QR as usize, "识别二维码\tShift+D");
                append(output_menu, MF_STRING, CMD_PRINT as usize, "打印\tCtrl+P");
                let w = wide_null("更多输出");
                let _ = AppendMenuW(menu, MF_POPUP, output_menu.0 as usize, PCWSTR(w.as_ptr()));
            }

            // 分类 2：视图与图像变换
            if let Ok(transform_menu) = CreatePopupMenu() {
                let thumb_label = if is_thumbnail {
                    "展开贴图\t双击"
                } else {
                    "折叠为迷你图标\t双击"
                };
                append(transform_menu, MF_STRING, CMD_TOGGLE_THUMBNAIL as usize, thumb_label);
                let vp_fl = if viewport_mode { MF_CHECKED } else { MF_UNCHECKED };
                append(transform_menu, MF_STRING | vp_fl, CMD_TOGGLE_VIEWPORT_MODE as usize, "区域视口模式\tR");
                if viewport_mode || has_viewport_crop {
                    append(transform_menu, MF_STRING, CMD_CROP_VIEWPORT as usize, "裁剪当前视口区域");
                    let zm_fl = if vp_zoom_content_only { MF_CHECKED } else { MF_UNCHECKED };
                    append(transform_menu, MF_STRING | zm_fl, CMD_TOGGLE_VP_WHEEL_MODE as usize, "滚轮仅缩放视口内容");
                }
                let _ = AppendMenuW(transform_menu, MF_SEPARATOR, 0, PCWSTR::null());
                append(transform_menu, MF_STRING, CMD_ROTATE_CCW as usize, "逆时针旋转 90°\t1");
                append(transform_menu, MF_STRING, CMD_ROTATE_CW as usize, "顺时针旋转 90°\t2");
                append(transform_menu, MF_STRING, CMD_FLIP_H as usize, "水平翻转\t3");
                append(transform_menu, MF_STRING, CMD_FLIP_V as usize, "垂直翻转\t4");
                let _ = AppendMenuW(transform_menu, MF_SEPARATOR, 0, PCWSTR::null());
                append(
                    transform_menu,
                    MF_STRING | if effects.grayscale { MF_CHECKED } else { MF_UNCHECKED },
                    CMD_FX_GRAYSCALE as usize,
                    "灰度化\t5",
                );
                append(
                    transform_menu,
                    MF_STRING | if effects.invert { MF_CHECKED } else { MF_UNCHECKED },
                    CMD_FX_INVERT as usize,
                    "反色\t6",
                );
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_FX_BRIGHT_DOWN as usize,
                    &format!("亮度 -10% ({}%)\t7", effects.brightness_percent()),
                );
                append(
                    transform_menu,
                    MF_STRING,
                    CMD_FX_BRIGHT_UP as usize,
                    &format!("亮度 +10% ({}%)\t8", effects.brightness_percent()),
                );
                if has_transparency {
                    let _ = AppendMenuW(transform_menu, MF_SEPARATOR, 0, PCWSTR::null());
                    for (mode, cmd_id) in [
                        (TransparentBgMode::Checkerboard, CMD_TRANS_CHECKER),
                        (TransparentBgMode::AcceptMouse, CMD_TRANS_ACCEPT),
                        (TransparentBgMode::IgnoreMouse, CMD_TRANS_IGNORE),
                    ] {
                        let fl = if transparent_mode == mode { MF_CHECKED } else { MF_UNCHECKED };
                        append(transform_menu, MF_STRING | fl, cmd_id as usize, mode.label());
                    }
                }
                let _ = AppendMenuW(transform_menu, MF_SEPARATOR, 0, PCWSTR::null());
                append(transform_menu, MF_STRING | MF_GRAYED, 0, "贴靠屏幕边缘\tAlt + 方向键");
                append(transform_menu, MF_STRING, CMD_PIXEL_SIZE as usize, "原始像素 1:1\tCtrl+0");
                append(transform_menu, MF_STRING, CMD_RESET_SCALE as usize, "重置视图与滤镜 (100%)\t0");
                let w = wide_null("视图与变换");
                let _ = AppendMenuW(menu, MF_POPUP, transform_menu.0 as usize, PCWSTR(w.as_ptr()));
            }

            // 分类 3：窗口控制（透明度 / 锁定 / 置顶 / 穿透 / 划选）
            if let Ok(win_menu) = CreatePopupMenu() {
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
                    let _ = AppendMenuW(win_menu, MF_POPUP, opacity_menu.0 as usize, PCWSTR(w.as_ptr()));
                }
                let _ = AppendMenuW(win_menu, MF_SEPARATOR, 0, PCWSTR::null());
                let lock_fl = if options.locked { MF_CHECKED } else { MF_UNCHECKED };
                append(win_menu, MF_STRING | lock_fl, CMD_TOGGLE_LOCK as usize, "锁定贴图\tL");
                let top_fl = if options.always_on_top { MF_CHECKED } else { MF_UNCHECKED };
                append(win_menu, MF_STRING | top_fl, CMD_TOGGLE_TOPMOST as usize, "窗口置顶\tT");
                let pass_flag = if options.passthrough { MF_CHECKED } else { MF_UNCHECKED };
                append(win_menu, MF_STRING | pass_flag, CMD_TOGGLE_PASSTHROUGH as usize, "鼠标穿透\tShift+T");
                let txt_sel_fl = if text_select_enabled { MF_CHECKED } else { MF_UNCHECKED };
                append(win_menu, MF_STRING | txt_sel_fl, CMD_TOGGLE_TEXT_SEL as usize, "允许划选文字\tE");
                if has_annotations {
                    let fl = if hide_annotations { MF_CHECKED } else { MF_UNCHECKED };
                    append(win_menu, MF_STRING | fl, CMD_TOGGLE_HIDE_ANN as usize, "隐藏标注\tH");
                }
                if has_text_marks {
                    append(win_menu, MF_STRING, CMD_CLEAR_TEXT_MARKS as usize, "清除文字高亮标记");
                }
                let w = wide_null("窗口控制");
                let _ = AppendMenuW(menu, MF_POPUP, win_menu.0 as usize, PCWSTR(w.as_ptr()));
            }

            // 分类 4：贴图分组
            if let Ok(group_menu) = CreatePopupMenu() {
                append(group_menu, MF_STRING, CMD_MOVE_NEW_GROUP as usize, "移入新建分组…\tG");
                if current_group_id.is_some() {
                    append(group_menu, MF_STRING, CMD_GROUP_CLEAR as usize, "移回默认分组");
                }
                if !groups.is_empty() {
                    let _ = AppendMenuW(group_menu, MF_SEPARATOR, 0, PCWSTR::null());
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
                }
                let w = wide_null("贴图分组");
                let _ = AppendMenuW(menu, MF_POPUP, group_menu.0 as usize, PCWSTR(w.as_ptr()));
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append(menu, MF_STRING, CMD_CLOSE as usize, "关闭并归档\tEsc");
            append(menu, MF_STRING, CMD_DESTROY as usize, "彻底销毁\tDel");
            append(menu, MF_STRING, CMD_CLOSE_ALL as usize, "关闭全部贴图");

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
            let _ = DestroyMenu(menu);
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
            let target_ids: Vec<String> = if st.selected_ids.contains(&pin_id) && st.selected_ids.len() > 1 {
                st.selected_ids.iter().cloned().collect()
            } else {
                vec![pin_id.clone()]
            };
            let Some(entry) = st.pins_by_id.get_mut(&pin_id) else {
                return;
            };
            match cmd {
                c if (CMD_COLOR_FMT_BASE..CMD_COLOR_FMT_BASE + 10).contains(&c) => {
                    if let MenuKindInfo::Color(ref fmts) = kind_info {
                        if let Some((label, val)) = fmts.get((c - CMD_COLOR_FMT_BASE) as usize) {
                            let val = val.clone();
                            let label = *label;
                            let pid = entry.id.clone();
                            crate::spawn(async move {
                                match crate::capture::clipboard::write_text(val.clone()) {
                                    Ok(()) => show_toast(&pid, format!("已复制 {label}：{val}")),
                                    Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                                }
                            });
                        }
                    }
                }
                CMD_RICHTEXT_TOGGLE_HTML => toggle_richtext_html_mode(entry),
                CMD_RICHTEXT_COPY_PLAIN => {
                    if let PinKindState::RichText(ref meta) = entry.kind {
                        let txt = meta.plain.clone();
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_text(txt) {
                                Ok(()) => show_toast(&pid, "已复制全部纯文本"),
                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                            }
                        });
                    }
                }
                CMD_RICHTEXT_COPY_HTML => {
                    if let PinKindState::RichText(ref meta) = entry.kind {
                        let html = meta.html.clone().unwrap_or_else(|| meta.plain.clone());
                        let plain = meta.plain.clone();
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_html_and_text(&html, &plain) {
                                Ok(()) => show_toast(&pid, "已复制 HTML 富文本"),
                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                            }
                        });
                    }
                }
                CMD_FILE_OPEN => {
                    if let MenuKindInfo::Files {
                        clicked_file: Some(ref p),
                        ..
                    } = kind_info
                    {
                        if let Err(e) = open_file_default(p) {
                            set_pin_toast(entry, e);
                        }
                    }
                }
                CMD_FILE_REVEAL => {
                    if let MenuKindInfo::Files {
                        clicked_file: Some(ref p),
                        ..
                    } = kind_info
                    {
                        if let Err(e) = reveal_in_explorer(p) {
                            set_pin_toast(entry, e);
                        }
                    }
                }
                CMD_FILE_COPY_ONE => {
                    if let MenuKindInfo::Files {
                        clicked_file: Some(ref p),
                        ..
                    } = kind_info
                    {
                        let paths = vec![p.clone()];
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_files(&paths) {
                                Ok(()) => show_toast(&pid, "已复制该文件"),
                                Err(e) => show_toast(&pid, format!("复制文件失败：{e}")),
                            }
                        });
                    }
                }
                CMD_FILE_COPY_ALL => {
                    if let MenuKindInfo::Files { ref all_files, .. } = kind_info {
                        let paths = all_files.clone();
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_files(&paths) {
                                Ok(()) => show_toast(&pid, format!("已复制全部 {} 个文件", paths.len())),
                                Err(e) => show_toast(&pid, format!("复制文件失败：{e}")),
                            }
                        });
                    }
                }
                CMD_FILE_COPY_PATH => {
                    if let MenuKindInfo::Files {
                        clicked_file: Some(ref p),
                        ..
                    } = kind_info
                    {
                        let txt = p.to_string_lossy().to_string();
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_text(txt) {
                                Ok(()) => show_toast(&pid, "已复制文件路径"),
                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                            }
                        });
                    }
                }
                CMD_FILE_COPY_ALL_PATHS => {
                    if let MenuKindInfo::Files { ref all_files, .. } = kind_info {
                        let txt = all_files
                            .iter()
                            .map(|p| p.to_string_lossy().to_string())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let pid = entry.id.clone();
                        crate::spawn(async move {
                            match crate::capture::clipboard::write_text(txt) {
                                Ok(()) => show_toast(&pid, "已复制全部文件路径"),
                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                            }
                        });
                    }
                }
                CMD_ANIM_PLAY_PAUSE => {
                    if let PinKindState::Animated { ref mut playing, .. } = entry.kind {
                        *playing = !*playing;
                        let now_playing = *playing;
                        schedule_anim_timer(entry);
                        set_pin_toast(entry, if now_playing { "继续播放" } else { "已暂停" });
                    }
                }
                CMD_ANIM_SPEED_UP | CMD_ANIM_SPEED_DOWN | CMD_ANIM_SPEED_RESET => {
                    if let PinKindState::Animated { ref mut speed, .. } = entry.kind {
                        *speed = match cmd {
                            CMD_ANIM_SPEED_UP => step_playback_speed(*speed, true),
                            CMD_ANIM_SPEED_DOWN => step_playback_speed(*speed, false),
                            _ => 1.0,
                        };
                        let sp = *speed;
                        schedule_anim_timer(entry);
                        set_pin_toast(entry, format!("播放速度：{sp:.2}x"));
                    }
                }
                CMD_PIP_SOLIDIFY => solidify_pip_pin(entry),
                CMD_PIP_TOGGLE_HIDE_SRC => {
                    if let PinKindState::WindowPip {
                        ref spec,
                        ref mut source_hidden,
                        ..
                    } = entry.kind
                    {
                        *source_hidden = !*source_hidden;
                        let hidden = *source_hidden;
                        let src_hwnd = spec.source_hwnd;
                        set_source_window_hidden(src_hwnd, hidden);
                        set_pin_toast(
                            entry,
                            if hidden {
                                "已隐藏原窗口（关闭贴图时将自动恢复）"
                            } else {
                                "已恢复原窗口显示"
                            },
                        );
                    }
                }
                CMD_OPEN_STUDIO => open_in_studio(entry),
                CMD_COPY => run_pin_copy_ex(entry, false),
                CMD_COPY_ORIGINAL => run_pin_copy_ex(entry, true),
                CMD_OCR => run_pin_ocr(entry),
                CMD_QR => run_pin_qr(entry),
                CMD_TRANSLATE => run_pin_translate(entry),
                CMD_ANNOTATE => run_pin_annotate(entry),
                CMD_TOGGLE_HIDE_ANN => {
                    entry.hide_annotations = !entry.hide_annotations;
                    let _ = rebuild_pin_bitmap(entry);
                    set_pin_toast(
                        entry,
                        if entry.hide_annotations {
                            "已隐藏标注（按 H 恢复）"
                        } else {
                            "已显示标注"
                        },
                    );
                }
                CMD_SAVE => run_pin_save_ex(entry, false),
                CMD_SAVE_ORIGINAL => run_pin_save_ex(entry, true),
                CMD_PRINT => run_pin_print(entry),
                CMD_TOGGLE_LOCK => toggle_lock_with_feedback(entry),
                CMD_TOGGLE_TOPMOST => toggle_topmost_with_feedback(entry),
                CMD_TOGGLE_PASSTHROUGH => toggle_passthrough_with_feedback(entry),
                CMD_TOGGLE_THUMBNAIL => toggle_thumbnail(entry),
                CMD_TOGGLE_VIEWPORT_MODE => toggle_viewport_mode(entry),
                CMD_CROP_VIEWPORT => commit_viewport_crop(entry),
                CMD_TOGGLE_VP_WHEEL_MODE => {
                    entry.viewport_zoom_content_only = !entry.viewport_zoom_content_only;
                    set_pin_toast(
                        entry,
                        if entry.viewport_zoom_content_only {
                            "视口滚轮：仅缩放内容"
                        } else {
                            "视口滚轮：整体缩放窗口"
                        },
                    );
                }
                CMD_TOGGLE_TEXT_SEL => {
                    entry.text_select_enabled = !entry.text_select_enabled;
                    if !entry.text_select_enabled {
                        entry.selected_text.clear();
                        entry.selected_rects.clear();
                    }
                    unsafe {
                        let _ = InvalidateRect(Some(entry.hwnd), None, false);
                    }
                    set_pin_toast(
                        entry,
                        if entry.text_select_enabled {
                            "已开启贴图文字划选"
                        } else {
                            "已关闭贴图文字划选"
                        },
                    );
                }
                CMD_CLEAR_TEXT_MARKS => {
                    entry.text_marks.clear();
                    let _ = rebuild_pin_bitmap(entry);
                    set_pin_toast(entry, "已清除文字高亮标记");
                }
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
                CMD_FX_GRAYSCALE => {
                    let mut fx = entry.effects;
                    fx.toggle_grayscale();
                    let msg = if fx.grayscale { "已开启灰度化" } else { "已关闭灰度化" }.into();
                    apply_effects_update(entry, fx, msg);
                }
                CMD_FX_INVERT => {
                    let mut fx = entry.effects;
                    fx.toggle_invert();
                    let msg = if fx.invert { "已开启反色" } else { "已关闭反色" }.into();
                    apply_effects_update(entry, fx, msg);
                }
                CMD_FX_BRIGHT_DOWN => {
                    let mut fx = entry.effects;
                    fx.step_brightness(-1);
                    let msg = format!("亮度 {}%", fx.brightness_percent());
                    apply_effects_update(entry, fx, msg);
                }
                CMD_FX_BRIGHT_UP => {
                    let mut fx = entry.effects;
                    fx.step_brightness(1);
                    let msg = format!("亮度 {}%", fx.brightness_percent());
                    apply_effects_update(entry, fx, msg);
                }
                CMD_TRANS_CHECKER | CMD_TRANS_ACCEPT | CMD_TRANS_IGNORE => {
                    let mode = match cmd {
                        CMD_TRANS_ACCEPT => TransparentBgMode::AcceptMouse,
                        CMD_TRANS_IGNORE => TransparentBgMode::IgnoreMouse,
                        _ => TransparentBgMode::Checkerboard,
                    };
                    entry.transparent_mode = mode;
                    let _ = rebuild_pin_bitmap(entry);
                    set_pin_toast(entry, format!("透明背景：{}", mode.label()));
                }
                CMD_PIXEL_SIZE => actual_pixels(entry),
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
                CMD_MOVE_NEW_GROUP => {
                    entry.app.events.send(crate::events::AppEvent::PinAction(
                        crate::events::PinEvent::MoveToNewGroupRequested {
                            pin_ids: target_ids,
                        },
                    ));
                    set_pin_toast(entry, "已请求移入新分组");
                }
                CMD_GROUP_CLEAR => {
                    let mut ok = true;
                    for pid in &target_ids {
                        if let Err(err) = entry.app.repository.assign_group(pid, None) {
                            set_pin_toast(entry, format!("分组保存失败：{err}"));
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        set_pin_toast(entry, "已移回默认分组");
                    }
                }
                c if c >= CMD_GROUP_BASE && (c - CMD_GROUP_BASE) < groups.len() as u32 => {
                    let group = &groups[(c - CMD_GROUP_BASE) as usize];
                    let mut ok = true;
                    for pid in &target_ids {
                        if let Err(err) = entry.app.repository.assign_group(pid, Some(&group.id)) {
                            set_pin_toast(entry, format!("分组保存失败：{err}"));
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        set_pin_toast(entry, format!("已归入「{}」", group.name));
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

    fn paint_pin(entry: &PinEntry, is_selected: bool, font: HFONT, _icon_font: HFONT) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(entry.hwnd, &mut ps);
            let mut client = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(entry.hwnd, &mut client);
            let dst_w = (client.right - client.left).max(1);
            let dst_h = (client.bottom - client.top).max(1);

            if let Some(bmp) = &entry.bitmap {
                let (sx, sy, sw, sh) = entry.viewport.to_pixel_rect(bmp.width, bmp.height);
                let mem_dc = CreateCompatibleDC(Some(hdc));
                if !mem_dc.is_invalid() {
                    let prev = SelectObject(mem_dc, HGDIOBJ(bmp.hbitmap.0));
                    SetStretchBltMode(hdc, HALFTONE);
                    let _ = StretchBlt(
                        hdc,
                        0,
                        0,
                        dst_w,
                        dst_h,
                        Some(mem_dc),
                        sx as i32,
                        sy as i32,
                        sw as i32,
                        sh as i32,
                        SRCCOPY,
                    );
                    SelectObject(mem_dc, prev);
                    let _ = DeleteDC(mem_dc);
                }

                // P07：绘制 OCR 划选蓝色半透明高亮块
                if !entry.selected_rects.is_empty() && entry.thumbnail_saved.is_none() {
                    let img_w = entry.source_size.0.max(1) as f64;
                    let img_h = entry.source_size.1.max(1) as f64;
                    for r in &entry.selected_rects {
                        let nx0 = (r[0] as f64 / img_w - entry.viewport.x) / entry.viewport.w.max(1e-4);
                        let ny0 = (r[1] as f64 / img_h - entry.viewport.y) / entry.viewport.h.max(1e-4);
                        let nx1 = ((r[0] + r[2]) as f64 / img_w - entry.viewport.x) / entry.viewport.w.max(1e-4);
                        let ny1 = ((r[1] + r[3]) as f64 / img_h - entry.viewport.y) / entry.viewport.h.max(1e-4);
                        let rc = RECT {
                            left: (nx0 * dst_w as f64).round().clamp(0.0, dst_w as f64) as i32,
                            top: (ny0 * dst_h as f64).round().clamp(0.0, dst_h as f64) as i32,
                            right: (nx1 * dst_w as f64).round().clamp(0.0, dst_w as f64) as i32,
                            bottom: (ny1 * dst_h as f64).round().clamp(0.0, dst_h as f64) as i32,
                        };
                        if rc.right > rc.left && rc.bottom > rc.top {
                            blend_rounded_rect(hdc, rc, 2.0, (59, 130, 246, 92), Some((59, 130, 246, 180)));
                        }
                    }
                }
            }

            // P02：视口右键拖选实时绿框预览
            if let Some((s, e)) = entry.viewport_select_drag {
                let sel_rc = RECT {
                    left: s.0.min(e.0).clamp(0, dst_w),
                    top: s.1.min(e.1).clamp(0, dst_h),
                    right: s.0.max(e.0).clamp(0, dst_w),
                    bottom: s.1.max(e.1).clamp(0, dst_h),
                };
                if sel_rc.right - sel_rc.left >= 4 && sel_rc.bottom - sel_rc.top >= 4 {
                    blend_rounded_rect(hdc, sel_rc, 2.0, (16, 185, 129, 36), Some((16, 185, 129, 235)));
                }
            }

            let border_color = if is_selected {
                COLORREF(0x00F6823B) // RGB(59, 130, 246) vivid blue multi-select ring (P03)
            } else if entry.options.locked {
                COLORREF(0x000B9EF5) // RGB(245, 158, 11) amber lock border (P01)
            } else if entry.options.passthrough {
                COLORREF(0x00D4B606) // RGB(6, 182, 212) cyan
            } else if entry.viewport_mode {
                COLORREF(0x0081B910) // RGB(16, 185, 129) emerald viewport mode (P02)
            } else if entry.focused || entry.hovered || entry.thumbnail_saved.is_some() {
                COLORREF(0x00FF7716) // RGB(22, 119, 255) accent
            } else {
                COLORREF(0x0052525B)
            };
            let brush = CreateSolidBrush(border_color);
            if !brush.is_invalid() {
                FrameRect(hdc, &client, brush);
                if is_selected
                    || entry.options.locked
                    || entry.options.passthrough
                    || entry.viewport_mode
                    || entry.focused
                    || entry.thumbnail_saved.is_some()
                {
                    let inner = RECT {
                        left: client.left + 1,
                        top: client.top + 1,
                        right: (client.right - 1).max(client.left + 1),
                        bottom: (client.bottom - 1).max(client.top + 1),
                    };
                    FrameRect(hdc, &inner, brush);
                }
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }

            // P05：按住 Alt 在贴图上实时绘制高对比取色放大镜与相对坐标
            if entry.loupe_alt_active && entry.thumbnail_saved.is_none() {
                if let (Some((lx, ly)), Some(rgba)) = (entry.loupe_client_pos, &entry.display_rgba) {
                    let pt_img = client_to_image_px(
                        lx,
                        ly,
                        dst_w,
                        dst_h,
                        rgba.width(),
                        rgba.height(),
                        entry.viewport,
                    );
                    let px_x = pt_img[0].floor() as i32;
                    let px_y = pt_img[1].floor() as i32;
                    let patch = sample_pin_patch_11x11(rgba, px_x, px_y);
                    let center_rgb = patch[5 * 11 + 5];
                    let (fmt_name, color_str, _) =
                        format_pin_loupe_color(center_rgb, entry.loupe_format_idx);

                    let cell = 8i32;
                    let grid_px = cell * 11; // 88px
                    let card_w = 148i32.min((dst_w - 8).max(88));
                    let card_h = grid_px + 48;
                    let card_x = if lx + 16 + card_w <= dst_w - 4 {
                        lx + 16
                    } else {
                        (lx - 16 - card_w).max(4)
                    };
                    let card_y = if ly + 16 + card_h <= dst_h - 4 {
                        ly + 16
                    } else {
                        (ly - 16 - card_h).max(4)
                    };
                    if card_w >= 88 && dst_h >= card_h + 8 {
                        let card_rc = RECT {
                            left: card_x,
                            top: card_y,
                            right: card_x + card_w,
                            bottom: card_y + card_h,
                        };
                        blend_rounded_rect(hdc, card_rc, 8.0, (24, 26, 31, 240), Some((255, 255, 255, 42)));
                        let gx0 = card_x + (card_w - grid_px) / 2;
                        let gy0 = card_y + 6;
                        for row in 0..11i32 {
                            for col in 0..11i32 {
                                let c = patch[(row * 11 + col) as usize];
                                let cell_rc = RECT {
                                    left: gx0 + col * cell,
                                    top: gy0 + row * cell,
                                    right: gx0 + (col + 1) * cell,
                                    bottom: gy0 + (row + 1) * cell,
                                };
                                let border = if row == 5 && col == 5 {
                                    Some((239, 68, 68, 255))
                                } else {
                                    None
                                };
                                blend_rounded_rect(hdc, cell_rc, 0.0, (c[0], c[1], c[2], 255), border);
                            }
                        }
                        let prev_font = if !font.is_invalid() {
                            Some(SelectObject(hdc, HGDIOBJ(font.0)))
                        } else {
                            None
                        };
                        SetBkMode(hdc, TRANSPARENT);
                        SetTextColor(hdc, COLORREF(0x00F4F4F5));
                        let mut line1_rc = RECT {
                            left: card_x + 4,
                            top: gy0 + grid_px + 3,
                            right: card_x + card_w - 4,
                            bottom: gy0 + grid_px + 21,
                        };
                        let mut w1 = wide_null(&format!("{fmt_name} {color_str}"));
                        let l1 = w1.len().saturating_sub(1);
                        DrawTextW(hdc, &mut w1[..l1], &mut line1_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        SetTextColor(hdc, COLORREF(0x00A1A1AA));
                        let mut line2_rc = RECT {
                            left: card_x + 4,
                            top: gy0 + grid_px + 21,
                            right: card_x + card_w - 4,
                            bottom: card_y + card_h - 2,
                        };
                        let mut w2 = wide_null(&format!("({lx}, {ly}) · C色/Alt+C坐标"));
                        let l2 = w2.len().saturating_sub(1);
                        DrawTextW(hdc, &mut w2[..l2], &mut line2_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        if let Some(prev) = prev_font {
                            SelectObject(hdc, prev);
                        }
                    }
                }
            }

            // 工具栏已移至贴图外部独立悬浮窗（PIN_TOOLBAR_CLASS_NAME），不再遮挡贴图本体内容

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

            // P15：窗口画中画最小化 / 已关闭提示卡
            if let PinKindState::WindowPip {
                ref spec,
                status,
                ..
            } = entry.kind
            {
                if status != PipStatus::Live {
                    blend_rounded_rect(
                        hdc,
                        client,
                        6.0,
                        (24, 24, 27, 235),
                        Some((255, 255, 255, 36)),
                    );
                    let prev_font = if !font.is_invalid() {
                        Some(SelectObject(hdc, HGDIOBJ(font.0)))
                    } else {
                        None
                    };
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, COLORREF(0x00F4F4F5));
                    let notice = match status {
                        PipStatus::Minimized => {
                            format!("源窗口已最小化（{}）· 恢复后自动续播", spec.source_title)
                        }
                        PipStatus::Closed => {
                            format!("源窗口已关闭（{}）", spec.source_title)
                        }
                        PipStatus::Live => String::new(),
                    };
                    let mut wn = wide_null(&notice);
                    let ln = wn.len().saturating_sub(1);
                    let mut nrc = client;
                    DrawTextW(hdc, &mut wn[..ln], &mut nrc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    if let Some(prev) = prev_font {
                        SelectObject(hdc, prev);
                    }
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
            WM_NCHITTEST => {
                // P09：透明 PNG「忽略鼠标」模式按像素级 Alpha 穿透点击下方窗口
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let transparent_hit = THREAD_STATE.with(|cell| {
                    let Ok(state) = cell.try_borrow() else {
                        return false;
                    };
                    let Some(st) = state.as_ref() else { return false };
                    let Some(id) = st.id_by_hwnd.get(&key) else {
                        return false;
                    };
                    let Some(entry) = st.pins_by_id.get(id) else {
                        return false;
                    };
                    if !entry.has_transparency
                        || entry.transparent_mode != TransparentBgMode::IgnoreMouse
                        || entry.thumbnail_saved.is_some()
                    {
                        return false;
                    }
                    let Ok((wx, wy, w, h)) = get_rect_tuple(hwnd) else {
                        return false;
                    };
                    let cx = sx - wx;
                    let cy = sy - wy;
                    if in_toolbar(w as i32, h as i32, cx, cy) {
                        return false;
                    }
                    let Some(bmp) = &entry.bitmap else {
                        return false;
                    };
                    is_pixel_transparent_at(
                        &entry.alpha_mask,
                        bmp.width,
                        bmp.height,
                        w as i32,
                        h as i32,
                        cx,
                        cy,
                    )
                });
                if transparent_hit {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            WM_PAINT => {
                THREAD_STATE.with(|cell| {
                    let Ok(state) = cell.try_borrow() else {
                        return;
                    };
                    if let Some(st) = state.as_ref() {
                        if let Some(id) = st.id_by_hwnd.get(&key) {
                            if let Some(entry) = st.pins_by_id.get(id) {
                                let is_selected = st.selected_ids.contains(id);
                                paint_pin(entry, is_selected, st.font, st.icon_font);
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
            WM_TIMER if wparam.0 == ANIM_TIMER_ID => {
                THREAD_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return;
                    };
                    let Some(st) = state.as_mut() else { return };
                    let Some(id) = st.id_by_hwnd.get(&key).cloned() else {
                        return;
                    };
                    let Some(entry) = st.pins_by_id.get_mut(&id) else {
                        return;
                    };
                    if let PinKindState::Animated {
                        ref seq,
                        ref mut frame_idx,
                        playing,
                        ..
                    } = entry.kind
                    {
                        if playing && seq.frames.len() > 1 {
                            *frame_idx = (*frame_idx + 1) % seq.frames.len();
                            let _ = rebuild_pin_bitmap(entry);
                            schedule_anim_timer(entry);
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == PIP_POLL_TIMER_ID => {
                THREAD_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else {
                        return;
                    };
                    let Some(st) = state.as_mut() else { return };
                    let Some(id) = st.id_by_hwnd.get(&key).cloned() else {
                        return;
                    };
                    let Some(entry) = st.pins_by_id.get_mut(&id) else {
                        return;
                    };
                    if let PinKindState::WindowPip {
                        ref spec,
                        ref mut status,
                        ..
                    } = entry.kind
                    {
                        let next_status = query_pip_status(spec.source_hwnd);
                        let changed = *status != next_status;
                        *status = next_status;
                        let need_fallback_capture = next_status == PipStatus::Live
                            && (!entry.transform.is_identity()
                                || !entry.effects.is_identity()
                                || !entry.viewport.is_full());
                        let src_hwnd = spec.source_hwnd;
                        let src_crop = spec.source_crop;
                        sync_pip_thumbnail_live(entry);
                        if need_fallback_capture {
                            if let Ok(png) = capture_pip_source_png(src_hwnd, src_crop) {
                                entry.png = Arc::from(png.into_boxed_slice());
                                let _ = rebuild_pin_bitmap(entry);
                            }
                        } else if changed {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == DPI_TIMER_ID => {
                THREAD_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    let Some(st) = state.as_mut() else { return };
                    let Some(id) = st.id_by_hwnd.get(&key) else { return };
                    let Some(entry) = st.pins_by_id.get_mut(id) else { return };
                    if entry.drag.is_some() { return; }
                    if let Err(err) = KillTimer(Some(hwnd), DPI_TIMER_ID) {
                        tracing::debug!("停止贴图 DPI 同步失败：{err}");
                    }
                    let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
                    let old = std::mem::replace(&mut entry.display_dpi, dpi);
                    if dpi != old && dpi > 0 && old > 0 && !entry.pixel_exact
                        && entry.thumbnail_saved.is_none() && !entry.options.locked
                    {
                        apply_zoom(entry, dpi as f64 / old as f64, None, None);
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == DETAIL_TIMER_ID => {
                if let Err(err) = KillTimer(Some(hwnd), DETAIL_TIMER_ID) {
                    tracing::debug!("停止贴图细节定时器失败：{err}");
                }
                THREAD_STATE.with(|cell| {
                    let Ok(mut state) = cell.try_borrow_mut() else { return };
                    let Some(st) = state.as_mut() else { return };
                    let Some(id) = st.id_by_hwnd.get(&key) else { return };
                    let others: usize = st.pins_by_id.iter().filter(|(k, _)| *k != id)
                        .filter_map(|(_, e)| e.bitmap.as_ref().map(|b| b.bytes)).sum();
                    let Some(entry) = st.pins_by_id.get_mut(id) else { return };
                    let (w, h) = entry.source_size;
                    let size = detail_dimensions(w, h, detail_demand(entry));
                    if entry.bitmap.as_ref().is_some_and(|b| (b.width, b.height) == size) {
                        return;
                    }
                    if others + size.0 as usize * size.1 as usize * 4 > MAX_DECODED_BUDGET_BYTES {
                        set_pin_toast(entry, "贴图内存已达上限，保留当前预览");
                        return;
                    }
                    let Some(current) = &entry.display_rgba else { return };
                    if DETAIL_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
                        schedule_detail(entry);
                        return;
                    }
                    let previous = Arc::downgrade(current);
                    let id = id.clone();
                    let source = active_source_png(entry);
                    let transform = entry.transform;
                    let effects = entry.effects;
                    let mode = entry.transparent_mode;
                    let marks = entry.text_marks.clone();
                    let demand = detail_demand(entry);
                    crate::spawn(async move {
                        let pixels = image::load_from_memory(&source)
                            .map_err(|err| err.to_string())
                            .map(|img| prepare_display_pixels(
                                img.into_rgba8(), transform, effects, mode, &marks, demand,
                            ));
                        if let Err(err) = send(ManagerCommand::DetailReady { id, previous, pixels }) {
                            DETAIL_BUSY.store(false, std::sync::atomic::Ordering::Release);
                            tracing::warn!("高清贴图回传失败：{err}");
                        }
                    });
                });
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
                        let step = if remaining.abs() < 0.002 {
                            remaining
                        } else {
                            remaining * 0.28
                        };
                        if (remaining - step).abs() >= 0.001 {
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
            windows::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
                // 移动完成后再缩放，避免拖动时跳位以及同步消息重入贴图状态。
                SetTimer(Some(hwnd), DPI_TIMER_ID, 100, None);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let _previous_state = SetFocus(Some(hwnd));
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                let alt = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                let mut client = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                let client_w = (client.right - client.left).max(1);
                let client_h = (client.bottom - client.top).max(1);
                let _ = (client_w, client_h);
                let hit_btn: Option<ToolbarBtn> = None;
                let mut should_capture = false;
                let mut raise_topmost = true;
                let mut locked_notice = false;
                let prefs = pin_runtime_prefs();
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                let mut multi_starts: Vec<(String, HWND, i32, i32)> = Vec::new();
                                if st.selected_ids.contains(&id) && st.selected_ids.len() > 1 {
                                    for sid in &st.selected_ids {
                                        if sid != &id {
                                            if let Some(other) = st.pins_by_id.get(sid) {
                                                if !other.options.locked {
                                                    if let Ok((ox, oy, _, _)) = get_rect_tuple(other.hwnd) {
                                                        multi_starts.push((sid.clone(), other.hwnd, ox, oy));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    raise_topmost = entry.options.always_on_top;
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
                                    // P09/P03：Ctrl+按下记录起点（拖出 >6px 走 OLE 文件拖出，否则松手切多选）
                                    if ctrl && entry.thumbnail_saved.is_none() {
                                        let mut pt = POINT::default();
                                        if GetCursorPos(&mut pt).is_ok() {
                                            entry.ctrl_drag_pending = Some(pt);
                                            should_capture = true;
                                        }
                                        return;
                                    }
                                    // P02：视口模式下 Shift+左拖平移视口内容
                                    if entry.viewport_mode && shift && entry.thumbnail_saved.is_none() {
                                        let mut pt = POINT::default();
                                        if GetCursorPos(&mut pt).is_ok() {
                                            entry.viewport_pan_drag = Some((pt, entry.viewport));
                                            should_capture = true;
                                        }
                                        return;
                                    }
                                    // P07：悬停 OCR 文字时直接左键拖选（按住 Alt 忽略文字直接拖窗）
                                    if entry.text_select_enabled
                                        && !alt
                                        && !shift
                                        && !entry.viewport_mode
                                        && entry.thumbnail_saved.is_none()
                                        && !entry.ocr_blocks.is_empty()
                                    {
                                        if entry.bitmap.is_some() {
                                            let img_pt = client_to_image_px(
                                                cx,
                                                cy,
                                                client_w,
                                                client_h,
                                                entry.source_size.0,
                                                entry.source_size.1,
                                                entry.viewport,
                                            );
                                            // 如果点在已选文字内，则准备拖出文字到外部软件
                                            let in_sel = !entry.selected_text.is_empty()
                                                && entry.selected_rects.iter().any(|r| {
                                                    img_pt[0] >= r[0]
                                                        && img_pt[0] <= r[0] + r[2]
                                                        && img_pt[1] >= r[1]
                                                        && img_pt[1] <= r[1] + r[3]
                                                });
                                            if in_sel {
                                                let mut pt = POINT::default();
                                                if GetCursorPos(&mut pt).is_ok() {
                                                    entry.text_drag_pending = Some(pt);
                                                    should_capture = true;
                                                }
                                                return;
                                            }
                                            if point_over_ocr_block(&entry.ocr_blocks, img_pt) {
                                                entry.ocr_drag = Some((img_pt, img_pt));
                                                entry.selected_text.clear();
                                                entry.selected_rects.clear();
                                                should_capture = true;
                                                let _ = InvalidateRect(Some(hwnd), None, false);
                                                return;
                                            }
                                        }
                                    }
                                    if !entry.selected_text.is_empty() {
                                        entry.selected_text.clear();
                                        entry.selected_rects.clear();
                                        let _ = InvalidateRect(Some(hwnd), None, false);
                                    }
                                    // P01：锁定状态阻止拖动/缩放并提示解锁方式
                                    if entry.options.locked && prefs.lock_blocks_drag {
                                        locked_notice = true;
                                        set_pin_toast(entry, "贴图已锁定（按 L 或右键解锁）");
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
                                                multi_starts,
                                            });
                                            should_capture = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                });
                if !locked_notice && raise_topmost {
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
                let alt_down = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                let mut client = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                let client_w = (client.right - client.left).max(1);
                let client_h = (client.bottom - client.top).max(1);
                let _ = (client_w, client_h);
                let hit_btn: Option<ToolbarBtn> = None;
                let edge = resize_edge(cx, cy, client.right, client.bottom);

                let mut start_track = false;
                let mut repaint_needed = false;
                let mut move_to: Option<(i32, i32)> = None;
                let mut multi_moves: Vec<(HWND, i32, i32)> = Vec::new();
                let mut trigger_file_drag: Option<(Vec<u8>, String)> = None;
                let mut trigger_existing_file_drag: Option<(std::path::PathBuf, String)> = None;
                let mut trigger_text_drag: Option<String> = None;
                let mut over_ocr = false;

                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if !entry.hovered {
                                        entry.hovered = true;
                                        start_track = true;
                                    }
                                    let is_dragging = entry.drag.is_some();
                                    let is_thumb = entry.thumbnail_saved.is_some();
                                    let hovered_id = id.clone();
                                    if is_dragging || is_thumb {
                                        hide_external_toolbar(st);
                                    } else {
                                        sync_external_toolbar(st, Some(&hovered_id));
                                    }
                                    let Some(entry) = st.pins_by_id.get_mut(&id) else {
                                        return;
                                    };
                                    // P05：Alt 按住悬停更新放大镜
                                    if entry.loupe_alt_active != alt_down
                                        || (alt_down && entry.loupe_client_pos != Some((cx, cy)))
                                    {
                                        entry.loupe_alt_active = alt_down;
                                        entry.loupe_client_pos = Some((cx, cy));
                                        repaint_needed = true;
                                    }
                                    // P09/P13：Ctrl+拖动超过 6px 发起原生 OLE 文件拖出
                                    if let Some(start_pt) = entry.ctrl_drag_pending {
                                        let mut cur = POINT::default();
                                        if GetCursorPos(&mut cur).is_ok()
                                            && ((cur.x - start_pt.x).abs() > 6
                                                || (cur.y - start_pt.y).abs() > 6)
                                        {
                                            entry.ctrl_drag_pending = None;
                                            if let PinKindState::Files(ref meta) = entry.kind {
                                                if let Some(path) = meta.hit_file_at(cy, client_h).cloned() {
                                                    trigger_existing_file_drag =
                                                        Some((path, entry.id.clone()));
                                                }
                                            } else if let PinKindState::Animated { ref seq, .. } =
                                                entry.kind
                                            {
                                                trigger_existing_file_drag = Some((
                                                    seq.backup_path.clone(),
                                                    entry.id.clone(),
                                                ));
                                            } else if let Ok(png) = current_export_png(entry, false) {
                                                trigger_file_drag = Some((png, entry.id.clone()));
                                            }
                                        }
                                        return;
                                    }
                                    // P07：拖拽选中文字超过 6px 发起原生 OLE 文本拖出
                                    if let Some(start_pt) = entry.text_drag_pending {
                                        let mut cur = POINT::default();
                                        if GetCursorPos(&mut cur).is_ok()
                                            && ((cur.x - start_pt.x).abs() > 6
                                                || (cur.y - start_pt.y).abs() > 6)
                                        {
                                            entry.text_drag_pending = None;
                                            trigger_text_drag = Some(entry.selected_text.clone());
                                        }
                                        return;
                                    }
                                    // P02：视口右键拖选更新
                                    if let Some((start_c, _)) = entry.viewport_select_drag {
                                        entry.viewport_select_drag = Some((start_c, (cx, cy)));
                                        repaint_needed = true;
                                        return;
                                    }
                                    // P02：视口 Shift+左拖平移内容
                                    if let Some((start_pt, init_vp)) = entry.viewport_pan_drag {
                                        let mut cur = POINT::default();
                                        if GetCursorPos(&mut cur).is_ok() {
                                            entry.viewport = init_vp.pan_by_client_delta(
                                                cur.x - start_pt.x,
                                                cur.y - start_pt.y,
                                                client_w,
                                                client_h,
                                            );
                                            repaint_needed = true;
                                        }
                                        return;
                                    }
                                    // P07：OCR 文本划选拖动更新
                                    if let Some((start_img, _)) = entry.ocr_drag {
                                        if entry.bitmap.is_some() {
                                            let cur_img = client_to_image_px(
                                                cx,
                                                cy,
                                                client_w,
                                                client_h,
                                                entry.source_size.0,
                                                entry.source_size.1,
                                                entry.viewport,
                                            );
                                            entry.ocr_drag = Some((start_img, cur_img));
                                            let (text, rects) = select_pin_ocr_drag(
                                                &entry.ocr_blocks,
                                                start_img,
                                                cur_img,
                                            );
                                            entry.selected_text = text;
                                            entry.selected_rects = rects;
                                            repaint_needed = true;
                                        }
                                        return;
                                    }

                                    // P07：悬停 OCR 文字显示 I-Beam 光标
                                    if entry.text_select_enabled
                                        && !alt_down
                                        && !entry.viewport_mode
                                        && entry.thumbnail_saved.is_none()
                                        && entry.drag.is_none()
                                        && hit_btn.is_none()
                                        && !entry.ocr_blocks.is_empty()
                                    {
                                        if entry.bitmap.is_some() {
                                            let img_pt = client_to_image_px(
                                                cx,
                                                cy,
                                                client_w,
                                                client_h,
                                                entry.source_size.0,
                                                entry.source_size.1,
                                                entry.viewport,
                                            );
                                            over_ocr = point_over_ocr_block(&entry.ocr_blocks, img_pt);
                                        }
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
                                        repaint_needed = true;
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
                                                for &(_, ohwnd, ox, oy) in &drag.multi_starts {
                                                    multi_moves.push((ohwnd, ox + dx, oy + dy));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

                // OLE DoDragDrop 必须在释放 THREAD_STATE 借用和鼠标捕获之后调用！
                if let Some((path, pid)) = trigger_existing_file_drag {
                    let _ = ReleaseCapture();
                    match start_file_path_drag_out(&path) {
                        Ok(true) => show_toast(&pid, "已拖出文件"),
                        Ok(false) => {}
                        Err(e) => show_toast(&pid, format!("拖出文件失败：{e}")),
                    }
                    return LRESULT(0);
                }
                if let Some((png, pid)) = trigger_file_drag {
                    let _ = ReleaseCapture();
                    match start_png_file_drag_out(&png, &pid) {
                        Ok(true) => show_toast(&pid, "已拖出贴图文件"),
                        Ok(false) => {}
                        Err(e) => show_toast(&pid, format!("拖出失败：{e}")),
                    }
                    return LRESULT(0);
                }
                if let Some(txt) = trigger_text_drag {
                    let _ = ReleaseCapture();
                    let _ = start_text_drag_out(&txt);
                    return LRESULT(0);
                }

                let cursor = if over_ocr {
                    IDC_IBEAM
                } else {
                    match edge {
                        (0, 0) => IDC_ARROW,
                        (_, 0) => IDC_SIZEWE,
                        (0, _) => IDC_SIZENS,
                        (a, b) if a == b => IDC_SIZENWSE,
                        _ => IDC_SIZENESW,
                    }
                };
                if let Ok(icon) = LoadCursorW(None, cursor) {
                    SetCursor(Some(icon));
                }

                if start_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else if repaint_needed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                if let Some((nx, ny)) = move_to {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    for (ohwnd, ox, oy) in multi_moves {
                        let _ = SetWindowPos(
                            ohwnd,
                            None,
                            ox,
                            oy,
                            0,
                            0,
                            SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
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
                                    entry.loupe_alt_active = false;
                                    repaint = true;
                                }
                                if st.toolbar_owner_id.as_deref() == Some(id.as_str()) {
                                    schedule_hide_external_toolbar(st, 220);
                                }
                            }
                        }
                    }
                });
                if repaint {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut client = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                let mut release_info: Option<(bool, PinContext)> = None;
                let mut release_capture_only = false;
                let mut open_text_menu = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                // P03：Ctrl+点击（未触发拖出）切换贴图多选态
                                let was_ctrl_click = st
                                    .pins_by_id
                                    .get_mut(&id)
                                    .and_then(|e| e.ctrl_drag_pending.take())
                                    .is_some();
                                if was_ctrl_click {
                                    release_capture_only = true;
                                    if st.selected_ids.contains(&id) {
                                        st.selected_ids.remove(&id);
                                    } else {
                                        st.selected_ids.insert(id.clone());
                                    }
                                    let count = st.selected_ids.len();
                                    if let Some(e) = st.pins_by_id.get_mut(&id) {
                                        set_pin_toast(
                                            e,
                                            if count == 0 {
                                                "已取消多选".into()
                                            } else {
                                                format!("已多选 {count} 张贴图（可同拖 / 按 B 隐藏 / 归组）")
                                            },
                                        );
                                    }
                                    return;
                                }
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if entry.text_drag_pending.take().is_some() {
                                        release_capture_only = true;
                                        open_text_menu = !entry.selected_text.trim().is_empty();
                                        return;
                                    }
                                    if entry.viewport_pan_drag.take().is_some() {
                                        release_capture_only = true;
                                        return;
                                    }
                                    if entry.ocr_drag.take().is_some() {
                                        release_capture_only = true;
                                        open_text_menu = !entry.selected_text.trim().is_empty();
                                        return;
                                    }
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
                if release_capture_only {
                    let _ = ReleaseCapture();
                    if open_text_menu {
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            show_text_selection_menu(key, pt);
                        }
                    }
                    return LRESULT(0);
                }
                if let Some((moved, app)) = release_info {
                    let _ = ReleaseCapture();
                    if moved {
                        pin_archive::schedule(app);
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                let mut client = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                let hit_btn = hit_test_toolbar(
                    (client.right - client.left).max(1),
                    (client.bottom - client.top).max(1),
                    cx,
                    cy,
                );
                let prefs = pin_runtime_prefs();
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if entry.thumbnail_saved.is_none() && hit_btn.is_some() {
                                        return;
                                    }
                                    if entry.options.locked && prefs.lock_blocks_close {
                                        set_pin_toast(entry, "贴图已锁定（按 L 或右键解锁）");
                                        return;
                                    }
                                    // P12：交互式文本贴图双击文字行时直接整行选中
                                    if matches!(entry.kind, PinKindState::RichText(_))
                                        && entry.text_select_enabled
                                        && !shift
                                        && entry.thumbnail_saved.is_none()
                                    {
                                        if entry.bitmap.is_some() {
                                            let cw = (client.right - client.left).max(1);
                                            let ch = (client.bottom - client.top).max(1);
                                            let pt_img = client_to_image_px(
                                                cx,
                                                cy,
                                                cw,
                                                ch,
                                                entry.source_size.0,
                                                entry.source_size.1,
                                                entry.viewport,
                                            );
                                            if let Some(blk) = entry.ocr_blocks.iter().find(|b| {
                                                pt_img[1] >= b.y - 3.0
                                                    && pt_img[1] <= b.y + b.height + 3.0
                                            }) {
                                                entry.selected_text = blk.text.clone();
                                                entry.selected_rects =
                                                    vec![[blk.x, blk.y, blk.width, blk.height]];
                                                let _ = InvalidateRect(Some(hwnd), None, false);
                                                set_pin_toast(entry, "已选中整行文字 · Ctrl+C 复制");
                                                return;
                                            }
                                        }
                                    }
                                    // P02：Shift+双击进入/退出区域视口缩略图模式
                                    if shift {
                                        toggle_viewport_mode(entry);
                                    } else {
                                        toggle_thumbnail(entry);
                                    }
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                // P01：中键单击恢复贴图原始 100% 大小
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    reset_view(entry);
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
                let alt = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                let mut pt = POINT::default();
                let anchor = GetCursorPos(&mut pt).ok().map(|()| pt);
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    if ctrl {
                                        // P01：Ctrl+滚轮 5% 步进调节透明度
                                        let step = if delta > 0 { 0.05 } else { -0.05 };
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
                                    } else if entry.viewport_mode && entry.viewport_zoom_content_only {
                                        // P02：视口模式下「仅缩放内容」滚轮缩放
                                        let factor = if alt {
                                            if delta > 0 { 1.02 } else { 1.0 / 1.02 }
                                        } else if delta > 0 {
                                            1.12
                                        } else {
                                            1.0 / 1.12
                                        };
                                        let (rx, ry) = match (anchor, get_rect_tuple(hwnd)) {
                                            (Some(p), Ok((wx, wy, w, h))) => (
                                                (p.x - wx) as f64 / w.max(1) as f64,
                                                (p.y - wy) as f64 / h.max(1) as f64,
                                            ),
                                            _ => (0.5, 0.5),
                                        };
                                        entry.viewport = entry.viewport.zoom_content_around(factor, rx, ry);
                                        entry.pixel_exact = false;
                                        schedule_detail(entry);
                                        let _ = InvalidateRect(Some(hwnd), None, false);
                                    } else if alt {
                                        // P01：Alt+滚轮 1% 精细缩放
                                        let factor = if delta > 0 { 1.01 } else { 1.0 / 1.01 };
                                        apply_zoom(entry, factor, anchor, None);
                                    } else {
                                        let previous = entry.wheel_zoom.map_or(0.0, |z| z.0);
                                        let remaining = (previous
                                            + f64::from(delta) / 120.0 * 1.12_f64.ln())
                                        .clamp(-1.6, 1.6);
                                        if entry.wheel_zoom.is_none()
                                            && SetTimer(Some(hwnd), ZOOM_TIMER_ID, 12, None) == 0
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
                let alt = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                let prefs = pin_runtime_prefs();
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                // P03：Shift+A 全选全部可见贴图；B 切换隐藏/恢复选中或全部贴图
                                if vk == b'A' as u16 && shift && !ctrl {
                                    st.selected_ids.clear();
                                    for (pid, e) in &st.pins_by_id {
                                        if IsWindowVisible(e.hwnd).as_bool() {
                                            st.selected_ids.insert(pid.clone());
                                            let _ = InvalidateRect(Some(e.hwnd), None, false);
                                        }
                                    }
                                    let count = st.selected_ids.len();
                                    if let Some(e) = st.pins_by_id.get_mut(&id) {
                                        set_pin_toast(e, format!("已全选 {count} 张可见贴图"));
                                    }
                                    return;
                                }
                                if vk == b'B' as u16 && !ctrl && !alt {
                                    if !st.hidden_by_b.is_empty() {
                                        let to_restore = std::mem::take(&mut st.hidden_by_b);
                                        for pid in to_restore {
                                            if let Some(e) = st.pins_by_id.get(&pid) {
                                                let _ = ShowWindow(e.hwnd, SW_SHOWNOACTIVATE);
                                                let _ = InvalidateRect(Some(e.hwnd), None, false);
                                            }
                                        }
                                    } else {
                                        let targets: Vec<String> = if !st.selected_ids.is_empty() {
                                            st.selected_ids.iter().cloned().collect()
                                        } else {
                                            st.pins_by_id
                                                .iter()
                                                .filter(|(_, e)| IsWindowVisible(e.hwnd).as_bool())
                                                .map(|(pid, _)| pid.clone())
                                                .collect()
                                        };
                                        for pid in &targets {
                                            if let Some(e) = st.pins_by_id.get(pid) {
                                                let _ = ShowWindow(e.hwnd, SW_HIDE);
                                            }
                                        }
                                        st.hidden_by_b = targets;
                                    }
                                    return;
                                }
                                // P04：G 键将当前或已多选贴图移入新分组
                                if vk == b'G' as u16 && !ctrl && !alt {
                                    let targets: Vec<String> = if st.selected_ids.contains(&id)
                                        && st.selected_ids.len() > 1
                                    {
                                        st.selected_ids.iter().cloned().collect()
                                    } else {
                                        vec![id.clone()]
                                    };
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        entry.app.events.send(crate::events::AppEvent::PinAction(
                                            crate::events::PinEvent::MoveToNewGroupRequested {
                                                pin_ids: targets,
                                            },
                                        ));
                                        set_pin_toast(entry, "已请求移入新分组");
                                    }
                                    return;
                                }

                                let Some(entry) = st.pins_by_id.get_mut(&id) else {
                                    return;
                                };
                                // P05：Alt 放大镜取色快捷键（Shift 切格式，C 复制色值，Alt+C 复制相对坐标）
                                if vk == VK_MENU.0 {
                                    entry.loupe_alt_active = true;
                                    let mut pt = POINT::default();
                                    if let (Ok(()), Ok((wx, wy, _, _))) =
                                        (GetCursorPos(&mut pt), get_rect_tuple(hwnd))
                                    {
                                        entry.loupe_client_pos = Some((pt.x - wx, pt.y - wy));
                                    }
                                    let _ = InvalidateRect(Some(hwnd), None, false);
                                    return;
                                }
                                if entry.loupe_alt_active {
                                    if vk == VK_SHIFT.0 {
                                        entry.loupe_format_idx = entry.loupe_format_idx.wrapping_add(1);
                                        let _ = InvalidateRect(Some(hwnd), None, false);
                                        return;
                                    }
                                    if vk == b'C' as u16 && alt && !ctrl {
                                        if let Some((lx, ly)) = entry.loupe_client_pos {
                                            let txt = format!("{lx}, {ly}");
                                            let pid = entry.id.clone();
                                            crate::spawn(async move {
                                                match crate::capture::clipboard::write_text(txt.clone()) {
                                                    Ok(()) => show_toast(&pid, format!("已复制相对坐标 ({txt})")),
                                                    Err(e) => show_toast(&pid, format!("复制坐标失败：{e}")),
                                                }
                                            });
                                        }
                                        return;
                                    }
                                    if vk == b'C' as u16 && !ctrl {
                                        if let (Some((lx, ly)), Some(rgba), Ok((_, _, w, h))) = (
                                            entry.loupe_client_pos,
                                            &entry.display_rgba,
                                            get_rect_tuple(hwnd),
                                        ) {
                                            let pt_img = client_to_image_px(
                                                lx,
                                                ly,
                                                w as i32,
                                                h as i32,
                                                rgba.width(),
                                                rgba.height(),
                                                entry.viewport,
                                            );
                                            let px_x = (pt_img[0].floor() as u32).min(rgba.width().saturating_sub(1));
                                            let px_y = (pt_img[1].floor() as u32).min(rgba.height().saturating_sub(1));
                                            let p = rgba.get_pixel(px_x, px_y).0;
                                            let (name, val, _) =
                                                format_pin_loupe_color([p[0], p[1], p[2]], entry.loupe_format_idx);
                                            let pid = entry.id.clone();
                                            crate::spawn(async move {
                                                match crate::capture::clipboard::write_text(val.clone()) {
                                                    Ok(()) => show_toast(&pid, format!("已复制 [{name}] {val}")),
                                                    Err(e) => show_toast(&pid, format!("复制色值失败：{e}")),
                                                }
                                            });
                                        }
                                        return;
                                    }
                                }

                                // P12：交互式文本贴图专属快捷键（F 切纯文本/富文本、Ctrl+Shift+C 纯文本、Ctrl+Alt+C HTML）
                                if let PinKindState::RichText(ref meta) = entry.kind {
                                    if vk == b'F' as u16 && !ctrl && !alt {
                                        toggle_richtext_html_mode(entry);
                                        return;
                                    }
                                    if vk == b'C' as u16 && ctrl && shift && !alt {
                                        let txt = meta.plain.clone();
                                        let pid = entry.id.clone();
                                        crate::spawn(async move {
                                            match crate::capture::clipboard::write_text(txt) {
                                                Ok(()) => show_toast(&pid, "已复制全部纯文本"),
                                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                                            }
                                        });
                                        return;
                                    }
                                    if vk == b'C' as u16 && ctrl && alt {
                                        let html = meta.html.clone().unwrap_or_else(|| meta.plain.clone());
                                        let plain = meta.plain.clone();
                                        let pid = entry.id.clone();
                                        crate::spawn(async move {
                                            match crate::capture::clipboard::write_html_and_text(&html, &plain) {
                                                Ok(()) => show_toast(&pid, "已复制 HTML 富文本"),
                                                Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                                            }
                                        });
                                        return;
                                    }
                                }
                                // P14：动态贴图专属播放控制（Space 播放/暂停、←/→ 逐帧、↑/↓ 变速、R 重置速度）
                                if matches!(entry.kind, PinKindState::Animated { .. }) && !ctrl && !alt {
                                    if vk == VK_SPACE.0 {
                                        if let PinKindState::Animated { ref mut playing, .. } = entry.kind {
                                            *playing = !*playing;
                                            let p = *playing;
                                            schedule_anim_timer(entry);
                                            set_pin_toast(entry, if p { "继续播放" } else { "已暂停" });
                                        }
                                        return;
                                    }
                                    if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                                        if let PinKindState::Animated {
                                            ref seq,
                                            ref mut frame_idx,
                                            ref mut playing,
                                            ..
                                        } = entry.kind
                                        {
                                            *playing = false;
                                            let len = seq.frames.len().max(1);
                                            *frame_idx = if vk == VK_RIGHT.0 {
                                                (*frame_idx + 1) % len
                                            } else {
                                                (*frame_idx + len - 1) % len
                                            };
                                            let cur = *frame_idx + 1;
                                            let _ = rebuild_pin_bitmap(entry);
                                            schedule_anim_timer(entry);
                                            set_pin_toast(entry, format!("帧 {cur}/{len}（已暂停）"));
                                        }
                                        return;
                                    }
                                    if vk == VK_UP.0 || vk == VK_DOWN.0 {
                                        if let PinKindState::Animated { ref mut speed, .. } = entry.kind {
                                            *speed = step_playback_speed(*speed, vk == VK_UP.0);
                                            let sp = *speed;
                                            schedule_anim_timer(entry);
                                            set_pin_toast(entry, format!("播放速度：{sp:.2}x"));
                                        }
                                        return;
                                    }
                                    if vk == b'R' as u16 {
                                        if let PinKindState::Animated { ref mut speed, .. } = entry.kind {
                                            *speed = 1.0;
                                            schedule_anim_timer(entry);
                                            set_pin_toast(entry, "已重置播放速度 (1.0x)");
                                        }
                                        return;
                                    }
                                }
                                // P15：窗口画中画按 P 键固化为普通图片贴图
                                if matches!(entry.kind, PinKindState::WindowPip { .. })
                                    && vk == b'P' as u16
                                    && !ctrl
                                    && !alt
                                {
                                    solidify_pip_pin(entry);
                                    return;
                                }

                                if alt && !ctrl && (!entry.options.locked || !prefs.lock_blocks_drag) {
                                    // 沿用微调的工作区约束，饱和位移将选中的边贴齐。
                                    let far = i32::MAX;
                                    let delta = match vk {
                                        x if x == VK_LEFT.0 => Some((-far, 0)),
                                        x if x == VK_RIGHT.0 => Some((far, 0)),
                                        x if x == VK_UP.0 => Some((0, -far)),
                                        x if x == VK_DOWN.0 => Some((0, far)),
                                        _ => None,
                                    };
                                    if let Some((dx, dy)) = delta {
                                        apply_nudge(entry, dx, dy);
                                        return;
                                    }
                                }
                                let step = if shift { 10 } else { 1 };
                                match vk {
                                    x if x == VK_LEFT.0 => {
                                        if ctrl {
                                            apply_zoom(entry, 0.95, None, None);
                                        } else if !entry.options.locked || !prefs.lock_blocks_drag {
                                            apply_nudge(entry, -step, 0);
                                        }
                                    }
                                    x if x == VK_RIGHT.0 => {
                                        if ctrl {
                                            apply_zoom(entry, 1.05, None, None);
                                        } else if !entry.options.locked || !prefs.lock_blocks_drag {
                                            apply_nudge(entry, step, 0);
                                        }
                                    }
                                    x if x == VK_UP.0 => {
                                        if ctrl {
                                            let mut next = entry.options;
                                            next.opacity = clamp_opacity(next.opacity, 0.05);
                                            sync_options_to_runtime(entry, next);
                                            set_pin_toast(
                                                entry,
                                                format!(
                                                    "透明度 {}%",
                                                    (next.opacity * 100.0).round() as u32
                                                ),
                                            );
                                        } else if !entry.options.locked || !prefs.lock_blocks_drag {
                                            apply_nudge(entry, 0, -step);
                                        }
                                    }
                                    x if x == VK_DOWN.0 => {
                                        if ctrl {
                                            let mut next = entry.options;
                                            next.opacity = clamp_opacity(next.opacity, -0.05);
                                            sync_options_to_runtime(entry, next);
                                            set_pin_toast(
                                                entry,
                                                format!(
                                                    "透明度 {}%",
                                                    (next.opacity * 100.0).round() as u32
                                                ),
                                            );
                                        } else if !entry.options.locked || !prefs.lock_blocks_drag {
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
                                        if ctrl { actual_pixels(entry); } else { reset_view(entry); }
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
                                    // P06：5 灰度化、6 反色、7/8 亮度 ±10%
                                    x if (x == b'5' as u16 || x == VK_NUMPAD5.0) && !ctrl => {
                                        let mut fx = entry.effects;
                                        fx.toggle_grayscale();
                                        let msg = if fx.grayscale { "灰度化：开" } else { "灰度化：关" }.into();
                                        apply_effects_update(entry, fx, msg);
                                    }
                                    x if (x == b'6' as u16 || x == VK_NUMPAD6.0) && !ctrl => {
                                        let mut fx = entry.effects;
                                        fx.toggle_invert();
                                        let msg = if fx.invert { "反色：开" } else { "反色：关" }.into();
                                        apply_effects_update(entry, fx, msg);
                                    }
                                    x if (x == b'7' as u16 || x == VK_NUMPAD7.0) && !ctrl => {
                                        let mut fx = entry.effects;
                                        fx.step_brightness(-1);
                                        let msg = format!("亮度 {}%", fx.brightness_percent());
                                        apply_effects_update(entry, fx, msg);
                                    }
                                    x if (x == b'8' as u16 || x == VK_NUMPAD8.0) && !ctrl => {
                                        let mut fx = entry.effects;
                                        fx.step_brightness(1);
                                        let msg = format!("亮度 {}%", fx.brightness_percent());
                                        apply_effects_update(entry, fx, msg);
                                    }
                                    // P01：L 锁定、T 置顶、Shift+T 穿透
                                    x if x == b'L' as u16 && !ctrl => {
                                        toggle_lock_with_feedback(entry);
                                    }
                                    x if x == b'T' as u16 && !ctrl && shift => {
                                        toggle_passthrough_with_feedback(entry);
                                    }
                                    x if x == b'T' as u16 && !ctrl => {
                                        toggle_topmost_with_feedback(entry);
                                    }
                                    // P02：R 区域视口缩略图模式
                                    x if x == b'R' as u16 && !ctrl => {
                                        toggle_viewport_mode(entry);
                                    }
                                    // P07：E 开关文本划选、Ctrl+A 全选贴图文字
                                    x if x == b'E' as u16 && !ctrl => {
                                        entry.text_select_enabled = !entry.text_select_enabled;
                                        if !entry.text_select_enabled {
                                            entry.selected_text.clear();
                                            entry.selected_rects.clear();
                                        }
                                        let _ = InvalidateRect(Some(hwnd), None, false);
                                        set_pin_toast(
                                            entry,
                                            if entry.text_select_enabled {
                                                "已开启贴图文字划选"
                                            } else {
                                                "已关闭贴图文字划选"
                                            },
                                        );
                                    }
                                    x if x == b'A' as u16 && ctrl && !shift => {
                                        if !entry.ocr_blocks.is_empty() {
                                            let (txt, rects) = select_all_pin_ocr(&entry.ocr_blocks);
                                            entry.selected_text = txt;
                                            entry.selected_rects = rects;
                                            let _ = InvalidateRect(Some(hwnd), None, false);
                                            set_pin_toast(entry, "已全选贴图文字 · Ctrl+C 复制");
                                        } else {
                                            set_pin_toast(entry, "当前贴图暂无已识别文字");
                                        }
                                    }
                                    // P08：Space 短按原地标注 / 长按透视、H 显隐标注
                                    x if x == VK_SPACE.0 && !ctrl => {
                                        if entry.space_down_at.is_none() {
                                            entry.space_down_at = Some(Instant::now());
                                        } else if entry
                                            .space_down_at
                                            .is_some_and(|t| t.elapsed().as_millis() > 220)
                                        {
                                            set_peek_mode(entry, true);
                                        }
                                    }
                                    x if x == b'H' as u16 && !ctrl => {
                                        if entry.annotated_png.is_some() {
                                            entry.hide_annotations = !entry.hide_annotations;
                                            let _ = rebuild_pin_bitmap(entry);
                                            set_pin_toast(
                                                entry,
                                                if entry.hide_annotations {
                                                    "已隐藏标注（按 H 恢复）"
                                                } else {
                                                    "已显示标注"
                                                },
                                            );
                                        } else if entry.translated_png.is_some() {
                                            entry.show_translated = !entry.show_translated;
                                            let _ = rebuild_pin_bitmap(entry);
                                            set_pin_toast(
                                                entry,
                                                if entry.show_translated {
                                                    "已显示译文"
                                                } else {
                                                    "已显示原图"
                                                },
                                            );
                                        }
                                    }
                                    // P10：Shift+D 识别二维码
                                    x if x == b'D' as u16 && shift && !ctrl => {
                                        run_pin_qr(entry);
                                    }
                                    // P01：Ctrl+P 打印
                                    x if x == b'P' as u16 && ctrl => {
                                        run_pin_print(entry);
                                    }
                                    x if x == b'C' as u16 && ctrl => {
                                        if !entry.selected_text.trim().is_empty() {
                                            let txt = entry.selected_text.clone();
                                            let pid = entry.id.clone();
                                            crate::spawn(async move {
                                                match crate::capture::clipboard::write_text(txt) {
                                                    Ok(()) => show_toast(&pid, "已复制选中文字"),
                                                    Err(e) => show_toast(&pid, format!("复制失败：{e}")),
                                                }
                                            });
                                        } else {
                                            run_pin_copy(entry);
                                        }
                                    }
                                    x if x == b'S' as u16 && ctrl => {
                                        run_pin_save(entry);
                                    }
                                    x if x == b'O' as u16 && ctrl => {
                                        run_pin_ocr(entry);
                                    }
                                    x if x == VK_DELETE.0 => {
                                        if entry.options.locked && prefs.lock_blocks_close {
                                            set_pin_toast(entry, "贴图已锁定（按 L 或右键解锁）");
                                        } else {
                                            trigger_destroy_async(
                                                entry.app.clone(),
                                                entry.id.clone(),
                                            );
                                        }
                                    }
                                    x if x == VK_ESCAPE.0 => {
                                        if !entry.selected_text.is_empty() {
                                            entry.selected_text.clear();
                                            entry.selected_rects.clear();
                                            let _ = InvalidateRect(Some(hwnd), None, false);
                                        } else if entry.options.locked && prefs.lock_blocks_close {
                                            set_pin_toast(entry, "贴图已锁定（按 L 或右键解锁）");
                                        } else {
                                            trigger_close_async(
                                                entry.app.clone(),
                                                entry.id.clone(),
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                });
                return LRESULT(0);
            }
            WM_KEYUP => {
                let vk = wparam.0 as u16;
                if vk == VK_MENU.0 {
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        if entry.loupe_alt_active {
                                            entry.loupe_alt_active = false;
                                            let _ = InvalidateRect(Some(hwnd), None, false);
                                        }
                                    }
                                }
                            }
                        }
                    });
                } else if vk == VK_SPACE.0 {
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        let was_peeking = entry.peeking;
                                        set_peek_mode(entry, false);
                                        if let Some(down_at) = entry.space_down_at.take() {
                                            if !was_peeking && down_at.elapsed().as_millis() <= 240 {
                                                // P08：短按空格直接进入原地标注模式
                                                run_pin_annotate(entry);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_RBUTTONDOWN => {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut captured = false;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                    // P02：视口模式下按住右键拖框选择局部可见区域
                                    if entry.viewport_mode && entry.thumbnail_saved.is_none() {
                                        entry.viewport_select_drag = Some(((cx, cy), (cx, cy)));
                                        captured = true;
                                    }
                                }
                            }
                        }
                    }
                });
                if captured {
                    SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let mut consumed_viewport_drag = false;
                if msg == WM_RBUTTONUP {
                    let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                    let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let mut client = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                    let cw = (client.right - client.left).max(1);
                    let ch = (client.bottom - client.top).max(1);
                    THREAD_STATE.with(|cell| {
                        if let Ok(mut state) = cell.try_borrow_mut() {
                            if let Some(st) = state.as_mut() {
                                if let Some(id) = st.id_by_hwnd.get(&key).cloned() {
                                    if let Some(entry) = st.pins_by_id.get_mut(&id) {
                                        entry.last_rclick_y = cy;
                                        if let Some((start_c, _)) = entry.viewport_select_drag.take() {
                                            if let Some(sub) = entry
                                                .viewport
                                                .sub_region_from_client(cw, ch, start_c, (cx, cy))
                                            {
                                                entry.viewport = sub;
                                                entry.pixel_exact = false;
                                                schedule_detail(entry);
                                                consumed_viewport_drag = true;
                                                set_pin_toast(
                                                    entry,
                                                    "已设定局部视口（Shift+拖平移 · 右键裁剪）",
                                                );
                                            }
                                            let _ = InvalidateRect(Some(hwnd), None, false);
                                        }
                                    }
                                }
                            }
                        }
                    });
                    if consumed_viewport_drag {
                        let _ = ReleaseCapture();
                        return LRESULT(0);
                    }
                    let _ = ReleaseCapture();
                }
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    show_context_menu(key, pt);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                let mut pip_cleanup: Option<(isize, Option<isize>)> = None;
                THREAD_STATE.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(st) = state.as_mut() {
                            if let Some(id) = st.id_by_hwnd.remove(&key) {
                                st.selected_ids.remove(&id);
                                if st.toolbar_owner_id.as_deref() == Some(id.as_str()) {
                                    hide_external_toolbar(st);
                                }
                                if let Some(removed) = st.pins_by_id.remove(&id) {
                                    if let PinKindState::WindowPip {
                                        spec,
                                        thumb_id,
                                        source_hidden,
                                        ..
                                    } = removed.kind
                                    {
                                        pip_cleanup = Some((
                                            thumb_id,
                                            source_hidden.then_some(spec.source_hwnd),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                });
                if let Some((thumb_id, restore_hwnd)) = pip_cleanup {
                    unregister_dwm_pip(thumb_id);
                    if let Some(src) = restore_hwnd {
                        set_source_window_hidden(src, false);
                    }
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn process_command(cmd: ManagerCommand) {
        match cmd {
            ManagerCommand::DetailReady { id, previous, pixels } => {
                DETAIL_BUSY.store(false, std::sync::atomic::Ordering::Release);
                THREAD_STATE.with(|cell| {
                    let mut state = cell.borrow_mut();
                    let Some(st) = state.as_mut() else { return };
                    let others: usize = st.pins_by_id.iter().filter(|(k, _)| *k != &id)
                        .filter_map(|(_, e)| e.bitmap.as_ref().map(|b| b.bytes)).sum();
                    let Some(entry) = st.pins_by_id.get_mut(&id) else { return };
                    // 关闭、换图、切换滤镜或缩放到另一档后，禁止旧任务覆盖新图。
                    if !entry.display_rgba.as_ref().is_some_and(|current|
                        previous.ptr_eq(&Arc::downgrade(current))) {
                        return;
                    }
                    let (rgba, transparent, mask) = match pixels {
                        Ok(data) => data,
                        Err(err) => {
                            set_pin_toast(entry, format!("加载高清预览失败：{err}"));
                            return;
                        }
                    };
                    let (w, h) = entry.source_size;
                    if rgba.dimensions() != detail_dimensions(w, h, detail_demand(entry)) {
                        schedule_detail(entry);
                        return;
                    }
                    if others.saturating_add(rgba.as_raw().len()) > MAX_DECODED_BUDGET_BYTES {
                        set_pin_toast(entry, "贴图内存已达上限，保留当前预览");
                        return;
                    }
                    match rgba_to_hbitmap_direct(&rgba) {
                        Ok(bitmap) => {
                            entry.bitmap = Some(bitmap);
                            entry.display_rgba = Some(Arc::new(rgba));
                            entry.has_transparency = transparent;
                            entry.alpha_mask = mask;
                            if !unsafe { InvalidateRect(Some(entry.hwnd), None, false) }.as_bool() {
                                tracing::debug!("贴图细节重绘请求失败");
                            }
                        }
                        Err(err) => set_pin_toast(entry, format!("刷新高清预览失败：{err}")),
                    }
                });
            }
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
                kind,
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
                    let src_rgba = if let Some(img) = rgba {
                        img
                    } else {
                        image::load_from_memory(png.as_ref())
                            .map_err(|e| format!("解码贴图 PNG 失败：{e}"))?
                            .to_rgba8()
                    };
                    let source_size = src_rgba.dimensions();
                    let (bmp, disp_rgba, has_transparency, alpha_mask) = build_display_bundle(
                        src_rgba,
                        PinTransform::default(),
                        PinImageEffects::default(),
                        TransparentBgMode::Checkerboard,
                        &[],
                        width.max(height),
                    )?;
                    if decoded_total.saturating_add(bmp.bytes) > MAX_DECODED_BUDGET_BYTES {
                        return Err("贴图内存占用已达安全上限，请先关闭部分贴图".into());
                    }

                    // Fit the decoded bitmap once, in physical pixels, even on mixed-DPI desktops.
                    let fit = (width.max(1) as f64 / source_size.0.max(1) as f64)
                        .min(height.max(1) as f64 / source_size.1.max(1) as f64);
                    let width = (source_size.0.max(1) as f64 * fit).round().max(1.0) as u32;
                    let height = (source_size.1.max(1) as f64 * fit).round().max(1.0) as u32;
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
                    let mut ex_style = WS_EX_LAYERED;
                    if options.always_on_top {
                        ex_style |= WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
                    } else {
                        ex_style |= WS_EX_APPWINDOW;
                    }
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

                    let norm = normalized_pin_options_ex(
                        options.opacity,
                        options.locked,
                        options.passthrough,
                        options.always_on_top,
                    );
                    apply_native_options(hwnd, norm);

                    let prefs = pin_runtime_prefs();
                    let (actual_w, actual_h) = (width.max(1), height.max(1));
                    let ocr_png = Arc::clone(&png);
                    let ocr_app = app.clone();
                    let ocr_id = id.clone();
                    let mut initial_ocr_blocks = Vec::new();
                    let should_auto_ocr = matches!(kind, PinKindData::Image) && !ocr_png.is_empty();
                    let mut start_anim_timer = false;
                    let mut start_pip_timer = false;
                    let kind_state = match kind {
                        PinKindData::Image => PinKindState::Image,
                        PinKindData::Color(meta) => PinKindState::Color(meta),
                        PinKindData::RichText {
                            meta,
                            initial_blocks,
                        } => {
                            initial_ocr_blocks = initial_blocks;
                            PinKindState::RichText(meta)
                        }
                        PinKindData::Files(meta) => PinKindState::Files(meta),
                        PinKindData::Animated(seq) => {
                            start_anim_timer = seq.frames.len() > 1;
                            PinKindState::Animated {
                                seq,
                                frame_idx: 0,
                                playing: true,
                                speed: 1.0,
                            }
                        }
                        PinKindData::WindowPip(spec) => {
                            let thumb_id = register_dwm_pip(hwnd, spec.source_hwnd).unwrap_or(0);
                            if spec.hide_source_window {
                                set_source_window_hidden(spec.source_hwnd, true);
                            }
                            let source_hidden = spec.hide_source_window;
                            start_pip_timer = true;
                            PinKindState::WindowPip {
                                spec,
                                thumb_id,
                                status: PipStatus::Live,
                                source_hidden,
                            }
                        }
                    };
                    let mut entry = PinEntry {
                        id: id.clone(),
                        app,
                        hwnd,
                        kind: kind_state,
                        last_rclick_y: 0,
                        original_png: Arc::clone(&png),
                        png,
                        annotated_png: None,
                        hide_annotations: false,
                        translated_png: None,
                        show_translated: false,
                        bitmap: Some(bmp),
                        display_rgba: Some(Arc::new(disp_rgba)),
                        source_size,
                        pixel_exact: false,
                        display_dpi: unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) },
                        has_transparency,
                        transparent_mode: TransparentBgMode::Checkerboard,
                        alpha_mask,
                        effects: PinImageEffects::default(),
                        options: norm,
                        passthrough_saved_opacity: None,
                        transform: PinTransform::default(),
                        thumbnail_saved: None,
                        viewport_mode: false,
                        viewport: NormalizedViewport::default(),
                        viewport_zoom_content_only: prefs.wheel_viewport_zoom_content_only,
                        viewport_select_drag: None,
                        viewport_pan_drag: None,
                        ocr_blocks: initial_ocr_blocks,
                        text_select_enabled: true,
                        ocr_drag: None,
                        selected_text: String::new(),
                        selected_rects: Vec::new(),
                        text_marks: Vec::new(),
                        loupe_alt_active: false,
                        loupe_client_pos: None,
                        loupe_format_idx: 0,
                        ctrl_drag_pending: None,
                        text_drag_pending: None,
                        space_down_at: None,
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
                    if start_anim_timer {
                        schedule_anim_timer(&entry);
                    }
                    if start_pip_timer {
                        sync_pip_thumbnail_live(&mut entry);
                        unsafe {
                            let _ = SetTimer(Some(hwnd), PIP_POLL_TIMER_ID, PIP_POLL_INTERVAL_MS, None);
                        }
                    }
                    THREAD_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.id_by_hwnd.insert(hwnd.0 as isize, id.clone());
                            st.pins_by_id.insert(id, entry);
                        }
                    });
                    // Show and paint AFTER releasing THREAD_STATE borrow!
                    unsafe {
                        let _previous_state = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    // P07：仅普通图片贴图自动触发离线 PP-OCRv6 文本检测（富文本贴图已自带精确行框）
                    if should_auto_ocr {
                        ocr_app.events.send(crate::events::AppEvent::PinAction(
                            crate::events::PinEvent::AutoOcrRequested {
                                pin_id: ocr_id,
                                png: ocr_png,
                            },
                        ));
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
                            if entry.original_png.is_empty() {
                                entry.original_png = Arc::clone(&png);
                            }
                            entry.png = Arc::clone(&png);
                            if entry.ocr_blocks.is_empty() && !png.is_empty() {
                                entry.app.events.send(crate::events::AppEvent::PinAction(
                                    crate::events::PinEvent::AutoOcrRequested {
                                        pin_id: entry.id.clone(),
                                        png,
                                    },
                                ));
                            }
                        }
                    }
                });
            }
            ManagerCommand::SetOcrBlocks { id, blocks } => {
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if let Some(entry) = st.pins_by_id.get_mut(&id) {
                            entry.ocr_blocks = blocks;
                        }
                    }
                });
            }
            ManagerCommand::SetAnnotatedPng { id, png } => {
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if let Some(entry) = st.pins_by_id.get_mut(&id) {
                            entry.annotated_png = Some(png);
                            entry.hide_annotations = false;
                            if rebuild_pin_bitmap(entry).is_ok() {
                                set_pin_toast(entry, "已保存原地标注（按 H 可临时隐藏）");
                            }
                        }
                    }
                });
            }
            ManagerCommand::SetTranslatedPng { id, png } => {
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if let Some(entry) = st.pins_by_id.get_mut(&id) {
                            entry.translated_png = Some(png);
                            entry.show_translated = true;
                            if rebuild_pin_bitmap(entry).is_ok() {
                                set_pin_toast(entry, "已显示贴图译文（按 H 切换原图）");
                            }
                        }
                    }
                });
            }
            ManagerCommand::ToggleAllPassthrough => {
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        let any_on = st.pins_by_id.values().any(|e| e.options.passthrough);
                        for entry in st.pins_by_id.values_mut() {
                            if entry.options.passthrough == any_on {
                                toggle_passthrough_with_feedback(entry);
                            }
                        }
                    }
                });
            }
            ManagerCommand::ApplyActiveGroup { visible_ids } => {
                let mut actions: Vec<(HWND, bool)> = Vec::new();
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.selected_ids.clear();
                        st.hidden_by_b.clear();
                        for (pid, entry) in st.pins_by_id.iter_mut() {
                            let show = visible_ids.contains(pid);
                            if show && entry.bitmap.is_none() {
                                let _ = rebuild_pin_bitmap(entry);
                            }
                            actions.push((entry.hwnd, show));
                        }
                    }
                });
                unsafe {
                    for (hwnd, show) in actions {
                        let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                        if show {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            }
            ManagerCommand::ActivePinIds { reply } => {
                let ids = THREAD_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|st| st.pins_by_id.keys().cloned().collect())
                        .unwrap_or_default()
                });
                let _ = reply.send(ids);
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
                        let hwnd = THREAD_STATE.with(|cell| {
                            let mut state = cell.borrow_mut();
                            let st = state.as_mut()?;
                            let entry = st.pins_by_id.get_mut(&id)?;
                            if entry.bitmap.is_none() {
                                let _ = rebuild_pin_bitmap(entry);
                            }
                            Some(entry.hwnd)
                        });
                        let Some(hwnd) = hwnd else {
                            return Err("贴图窗口不存在".into());
                        };
                        unsafe {
                            let _previous_state = ShowWindow(hwnd, SW_SHOW);
                            let _ = InvalidateRect(Some(hwnd), None, false);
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
                        ensure_ole_initialized();
                        unsafe {
                            let hinstance = GetModuleHandleW(None).unwrap_or_default();
                            let class_w = wide_null(PIN_CLASS_NAME);
                            let wc = WNDCLASSEXW {
                                cbSize: size_of::<WNDCLASSEXW>() as u32,
                                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS | CS_DROPSHADOW,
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

                            let tb_class_w = wide_null(PIN_TOOLBAR_CLASS_NAME);
                            let tb_wc = WNDCLASSEXW {
                                cbSize: size_of::<WNDCLASSEXW>() as u32,
                                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                                lpfnWndProc: Some(toolbar_wnd_proc),
                                hInstance: hinstance.into(),
                                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                                lpszClassName: PCWSTR(tb_class_w.as_ptr()),
                                ..Default::default()
                            };
                            let _ = RegisterClassExW(&tb_wc);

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
                                    selected_ids: HashSet::new(),
                                    hidden_by_b: Vec::new(),
                                    font,
                                    icon_font,
                                    toolbar_hwnd: None,
                                    toolbar_owner_id: None,
                                    toolbar_hovered: false,
                                    toolbar_hovered_btn: None,
                                    toolbar_pressed_btn: None,
                                    toolbar_vertical: false,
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
        create_inner(
            app,
            id,
            png,
            None,
            x,
            y,
            width,
            height,
            options,
            PinKindData::Image,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_with_kind(
        app: PinContext,
        id: String,
        png: Arc<[u8]>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        options: PinOptions,
        kind: PinKindData,
    ) -> Result<(u32, u32), String> {
        create_inner(app, id, png, None, x, y, width, height, options, kind)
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
            PinKindData::Image,
        )
    }

    pub fn update_png(id: String, png: Arc<[u8]>) {
        if let Err(error) = send(ManagerCommand::UpdatePng { id, png }) {
            tracing::warn!(?error, "send failed");
        }
    }

    #[allow(clippy::too_many_arguments)]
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
        kind: PinKindData,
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
            kind,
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

    pub fn set_ocr_blocks(id: &str, blocks: Vec<PinOcrBlock>) {
        if let Err(error) = send(ManagerCommand::SetOcrBlocks {
            id: id.to_owned(),
            blocks,
        }) {
            tracing::warn!(?error, "send SetOcrBlocks failed");
        }
    }

    pub fn set_annotated_png(id: &str, png: Arc<[u8]>) {
        if let Err(error) = send(ManagerCommand::SetAnnotatedPng {
            id: id.to_owned(),
            png,
        }) {
            tracing::warn!(?error, "send SetAnnotatedPng failed");
        }
    }

    pub fn set_translated_png(id: &str, png: Arc<[u8]>) {
        if let Err(error) = send(ManagerCommand::SetTranslatedPng {
            id: id.to_owned(),
            png,
        }) {
            tracing::warn!(?error, "send SetTranslatedPng failed");
        }
    }

    pub fn toggle_all_passthrough() {
        if let Err(error) = send(ManagerCommand::ToggleAllPassthrough) {
            tracing::warn!(?error, "send ToggleAllPassthrough failed");
        }
    }

    pub fn apply_active_group(visible_ids: HashSet<String>) {
        if let Err(error) = send(ManagerCommand::ApplyActiveGroup { visible_ids }) {
            tracing::warn!(?error, "send ApplyActiveGroup failed");
        }
    }

    pub fn active_pin_ids() -> Vec<String> {
        let (reply, rx) = mpsc::channel();
        if send(ManagerCommand::ActivePinIds { reply }).is_err() {
            return Vec::new();
        }
        rx.recv().unwrap_or_default()
    }
}

#[cfg(target_os = "windows")]
pub use win::{
    active_pin_ids, apply_active_group, apply_options, create, create_with_kind, create_with_rgba,
    destroy, exists, get_geometry, is_visible, set_annotated_png, set_enabled, set_geometry,
    set_ocr_blocks, set_translated_png, set_visible, show_toast, toggle_all_passthrough,
    update_png,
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
    fn pin_detail_tracks_zoom_without_exceeding_source_or_pixel_budget() {
        assert_eq!(detail_dimensions(6000, 1000, 1600), (2048, 341));
        assert_eq!(detail_dimensions(6000, 1000, 6000), (6000, 1000));
        let (w, h) = detail_dimensions(16000, 8000, 16000);
        assert!(w * h <= 8_388_608);
        assert_eq!(compute_arrow_nudge(-1000, 5, 400, 200, 1_000_000, 0, -1920, 0, 0, 1080), (-400, 5));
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

    #[test]
    fn rgba_to_bgra_fast_matches_scalar_all_tails() {
        for &pixels in &[0usize, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 255, 257] {
            let src: Vec<u8> = (0..pixels * 4).map(|i| ((i * 29 + 7) & 0xFF) as u8).collect();
            let mut got = vec![0u8; src.len()];
            win::rgba_to_bgra_fast(&src, &mut got);
            let mut expected = vec![0u8; src.len()];
            for i in 0..pixels {
                let o = i * 4;
                expected[o] = src[o + 2];
                expected[o + 1] = src[o + 1];
                expected[o + 2] = src[o];
                expected[o + 3] = src[o + 3];
            }
            assert_eq!(got, expected, "mismatch for pixels={pixels}");
        }
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_pin_rgba_to_bgra_4k() {
        let len = 3840 * 2160 * 4;
        let src = vec![0x5Au8; len];
        let mut dst = vec![0u8; len];
        win::rgba_to_bgra_fast(&src, &mut dst);
        let iters = 10u32;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            std::hint::black_box(dst[0]);
        }
        let scalar_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            win::rgba_to_bgra_fast(&src, &mut dst);
            std::hint::black_box(dst[0]);
        }
        let simd_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        println!(
            "[BENCH] pin 4K rgba_to_bgra: scalar={scalar_ms:.3} ms, avx2={simd_ms:.3} ms, speedup={:.2}x",
            scalar_ms / simd_ms.max(1e-6)
        );
    }
}
