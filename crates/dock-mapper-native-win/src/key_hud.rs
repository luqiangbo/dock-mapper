//! Native Win32 + Direct2D click-through Key Visualizer HUD & Mouse Ripple/Highlight.
//!
//! Zero WebView2 windows; sleeps with 0 hooks when `KeyVisualizerConfig.enabled == false`.
//! Installs `WH_MOUSE_LL` only when `enabled && (clicks || highlight)`.

use crate::d2d_layered::{monitor_scale_at, weight_semibold, D2dContext, LayeredSurface};
use dock_mapper_core::{
    config::KeyVisualizerConfig,
    events::{DomainEvent, EventBus, KeyHudEvent},
    AppContext,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_RWIN,
    VK_SCROLL, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    MSG, MSLLHOOKSTRUCT, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_HUD_UPDATE: u32 = WM_APP + 30;
const WM_HUD_CONFIG: u32 = WM_APP + 31;
const WM_HUD_POINTER: u32 = WM_APP + 32;
const FADE_TIMER_ID: usize = 2;
const KEY_TTL: Duration = Duration::from_millis(1800);
const RIPPLE_TTL: Duration = Duration::from_millis(380);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyCategory {
    Modifier,
    Combo,
    Character,
    Other,
}

#[derive(Clone, Debug)]
struct PendingKeyInput {
    label: String,
    category: KeyCategory,
}

#[derive(Clone, Copy, Debug)]
struct PointerEvent {
    x: i32,
    y: i32,
    button: u8, // 0=move, 1=left, 2=right, 3=middle
}

#[derive(Clone, Debug)]
struct HudEntry {
    label: String,
    created: Instant,
}

#[derive(Clone, Copy, Debug)]
struct RippleAnim {
    x: i32,
    y: i32,
    button: u8,
    started: Instant,
}

struct HudRuntime {
    hwnd: HWND,
    pointer_hwnd: HWND,
    d2d: D2dContext,
    surface: Option<LayeredSurface>,
    pointer_surface: Option<LayeredSurface>,
    config: KeyVisualizerConfig,
    entries: VecDeque<HudEntry>,
    visible: bool,
    pointer_visible: bool,
    cursor_pos: Option<(i32, i32)>,
    ripple: Option<RippleAnim>,
    kbd_hook: Option<HHOOK>,
    mouse_hook: Option<HHOOK>,
}

thread_local! {
    static HUD_STATE: RefCell<Option<HudRuntime>> = const { RefCell::new(None) };
}
static HUD_HWND: AtomicIsize = AtomicIsize::new(0);
static HUD_ENABLED: AtomicBool = AtomicBool::new(false);
static HUD_MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
static PENDING_KEYS: Mutex<VecDeque<PendingKeyInput>> = Mutex::new(VecDeque::new());
static PENDING_POINTER: Mutex<Option<PointerEvent>> = Mutex::new(None);
static PENDING_CFG: Mutex<Option<KeyVisualizerConfig>> = Mutex::new(None);

pub struct KeyHudHandle {
    hwnd: AtomicIsize,
}

impl KeyHudHandle {
    pub fn shutdown(&self) {
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn start_key_hud(ctx: Arc<AppContext>) -> Result<Arc<KeyHudHandle>, String> {
    let cfg = ctx
        .state
        .config
        .lock()
        .map_err(|_| "配置状态已损坏")?
        .key_visualizer_config
        .clone();
    HUD_ENABLED.store(cfg.enabled, Ordering::Release);
    HUD_MOUSE_ACTIVE.store(cfg.enabled && (cfg.clicks || cfg.highlight), Ordering::Release);

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<isize, String>>();
    thread::Builder::new()
        .name("dockmapper-key-hud".into())
        .spawn(move || {
            run_hud_thread(cfg, ready_tx);
        })
        .map_err(|e| format!("启动按键展示线程失败：{e}"))?;

    let hwnd_raw = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "等待按键展示初始化超时".to_string())??;

    let mut rx = ctx.events.subscribe();
    let tokio_rt = ctx.tokio_rt.clone();
    tokio_rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(DomainEvent::KeyHud(KeyHudEvent::ConfigChanged(next))) => {
                    HUD_ENABLED.store(next.enabled, Ordering::Release);
                    HUD_MOUSE_ACTIVE.store(
                        next.enabled && (next.clicks || next.highlight),
                        Ordering::Release,
                    );
                    if let Ok(mut g) = PENDING_CFG.lock() {
                        *g = Some(next);
                    }
                    let h = HUD_HWND.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_HUD_CONFIG,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                Ok(DomainEvent::UiFontChanged(font)) => {
                    crate::d2d_layered::set_shared_ui_font(Some(&font));
                    let h = HUD_HWND.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_HUD_CONFIG,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                _ => {}
            }
        }
    });

    Ok(Arc::new(KeyHudHandle {
        hwnd: AtomicIsize::new(hwnd_raw),
    }))
}

fn classify_vk(vk: u32) -> Option<(String, KeyCategory)> {
    match vk {
        0xA0 | 0xA1 | 0x10 => Some(("Shift".into(), KeyCategory::Modifier)),
        0xA2 | 0xA3 | 0x11 => Some(("Ctrl".into(), KeyCategory::Modifier)),
        0xA4 | 0xA5 | 0x12 => Some(("Alt".into(), KeyCategory::Modifier)),
        0x5B | 0x5C => Some(("Win".into(), KeyCategory::Modifier)),
        0x30..=0x39 | 0x41..=0x5A => Some(((vk as u8 as char).to_string(), KeyCategory::Character)),
        0x20 => Some(("Space".into(), KeyCategory::Character)),
        0x08 => Some(("Backspace".into(), KeyCategory::Other)),
        0x09 => Some(("Tab".into(), KeyCategory::Other)),
        0x0D => Some(("Enter".into(), KeyCategory::Other)),
        0x14 => Some(("CapsLock".into(), KeyCategory::Other)),
        0x1B => Some(("Esc".into(), KeyCategory::Other)),
        0x21 => Some(("PgUp".into(), KeyCategory::Other)),
        0x22 => Some(("PgDn".into(), KeyCategory::Other)),
        0x23 => Some(("End".into(), KeyCategory::Other)),
        0x24 => Some(("Home".into(), KeyCategory::Other)),
        0x25 => Some(("←".into(), KeyCategory::Other)),
        0x26 => Some(("↑".into(), KeyCategory::Other)),
        0x27 => Some(("→".into(), KeyCategory::Other)),
        0x28 => Some(("↓".into(), KeyCategory::Other)),
        0x2C => Some(("PrtSc".into(), KeyCategory::Other)),
        0x2D => Some(("Ins".into(), KeyCategory::Other)),
        0x2E => Some(("Del".into(), KeyCategory::Other)),
        0x70..=0x7B => Some((format!("F{}", vk - 0x6F), KeyCategory::Other)),
        0x90 => Some(("NumLock".into(), KeyCategory::Other)),
        0x91 => Some(("ScrollLock".into(), KeyCategory::Other)),
        _ => None,
    }
}

fn format_key_input(vk: u32) -> Option<PendingKeyInput> {
    let (key, base_cat) = classify_vk(vk)?;
    if base_cat == KeyCategory::Modifier {
        return Some(PendingKeyInput {
            label: key,
            category: KeyCategory::Modifier,
        });
    }
    let mut parts = Vec::new();
    unsafe {
        if GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 {
            parts.push("Ctrl");
        }
        if GetAsyncKeyState(VK_MENU.0 as i32) < 0 {
            parts.push("Alt");
        }
        if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
            parts.push("Shift");
        }
        if GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 {
            parts.push("Win");
        }
    }
    if parts.is_empty() {
        Some(PendingKeyInput {
            label: key,
            category: base_cat,
        })
    } else {
        Some(PendingKeyInput {
            label: format!("{} + {}", parts.join(" + "), key),
            category: KeyCategory::Combo,
        })
    }
}

fn allows_category(cfg: &KeyVisualizerConfig, cat: KeyCategory) -> bool {
    match cat {
        KeyCategory::Modifier => cfg.show_modifiers,
        KeyCategory::Combo => cfg.show_combinations,
        KeyCategory::Character => cfg.show_characters,
        KeyCategory::Other => cfg.show_other,
    }
}

fn active_lock_badges(cfg: &KeyVisualizerConfig) -> Vec<&'static str> {
    if !cfg.lock_keys {
        return Vec::new();
    }
    let mut badges = Vec::new();
    unsafe {
        if (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 {
            badges.push("CAPS");
        }
        if (GetKeyState(VK_NUMLOCK.0 as i32) & 1) != 0 {
            badges.push("NUM");
        }
        if (GetKeyState(VK_SCROLL.0 as i32) & 1) != 0 {
            badges.push("SCRL");
        }
    }
    badges
}

unsafe extern "system" fn hud_kbd_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && HUD_ENABLED.load(Ordering::Acquire) {
        let msg = wparam.0 as u32;
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            if let Some(item) = format_key_input(info.vkCode) {
                if let Ok(mut g) = PENDING_KEYS.lock() {
                    if g.len() < 16 {
                        g.push_back(item);
                    }
                }
                let h = HUD_HWND.load(Ordering::Acquire);
                if h != 0 {
                    let _ = PostMessageW(
                        Some(HWND(h as *mut _)),
                        WM_HUD_UPDATE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn hud_mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && HUD_MOUSE_ACTIVE.load(Ordering::Acquire) {
        let msg = wparam.0 as u32;
        let btn = match msg {
            WM_MOUSEMOVE => Some(0u8),
            WM_LBUTTONDOWN => Some(1u8),
            WM_RBUTTONDOWN => Some(2u8),
            WM_MBUTTONDOWN => Some(3u8),
            _ => None,
        };
        if let Some(button) = btn {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if let Ok(mut g) = PENDING_POINTER.lock() {
                // Never drop a click event in favor of a later move before processed
                let replace = g.is_none_or(|prev| prev.button == 0 || button != 0);
                if replace {
                    *g = Some(PointerEvent {
                        x: info.pt.x,
                        y: info.pt.y,
                        button,
                    });
                }
            }
            let h = HUD_HWND.load(Ordering::Acquire);
            if h != 0 {
                let _ = PostMessageW(
                    Some(HWND(h as *mut _)),
                    WM_HUD_POINTER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn run_hud_thread(
    cfg: KeyVisualizerConfig,
    ready_tx: std::sync::mpsc::Sender<Result<isize, String>>,
) {
    let d2d = match D2dContext::new() {
        Ok(d) => d,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    unsafe {
        let class_name = w!("DockMapperKeyHudV2");
        let ptr_class = w!("DockMapperPointerHudV2");
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(hud_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        });
        let _ = RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(pointer_wnd_proc),
            lpszClassName: ptr_class,
            ..Default::default()
        });

        let ex_flags =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let Ok(hwnd) = CreateWindowExW(
            ex_flags,
            class_name,
            w!("DockMapper Key HUD"),
            WS_POPUP,
            0,
            0,
            640,
            80,
            None,
            None,
            None,
            None,
        ) else {
            let _ = ready_tx.send(Err("创建按键 HUD 窗口失败".into()));
            return;
        };
        let Ok(pointer_hwnd) = CreateWindowExW(
            ex_flags,
            ptr_class,
            w!("DockMapper Pointer HUD"),
            WS_POPUP,
            0,
            0,
            120,
            120,
            None,
            None,
            None,
            None,
        ) else {
            let _ = DestroyWindow(hwnd);
            let _ = ready_tx.send(Err("创建鼠标特效 HUD 窗口失败".into()));
            return;
        };

        let kbd_hook = if cfg.enabled {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(hud_kbd_hook), None, 0).ok()
        } else {
            None
        };
        let mouse_hook = if cfg.enabled && (cfg.clicks || cfg.highlight) {
            SetWindowsHookExW(WH_MOUSE_LL, Some(hud_mouse_hook), None, 0).ok()
        } else {
            None
        };

        HUD_HWND.store(hwnd.0 as isize, Ordering::Release);
        HUD_STATE.with(|cell| {
            *cell.borrow_mut() = Some(HudRuntime {
                hwnd,
                pointer_hwnd,
                d2d,
                surface: None,
                pointer_surface: None,
                config: cfg,
                entries: VecDeque::with_capacity(6),
                visible: false,
                pointer_visible: false,
                cursor_pos: None,
                ripple: None,
                kbd_hook,
                mouse_hook,
            });
        });

        let _ = SetTimer(Some(hwnd), FADE_TIMER_ID, 33, None);
        let _ = ready_tx.send(Ok(hwnd.0 as isize));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(Some(hwnd), FADE_TIMER_ID);
        HUD_STATE.with(|cell| {
            if let Some(mut rt) = cell.borrow_mut().take() {
                if let Some(h) = rt.kbd_hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                if let Some(h) = rt.mouse_hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
                let _ = DestroyWindow(rt.pointer_hwnd);
            }
        });
        HUD_HWND.store(0, Ordering::Release);
    }
}

fn render_hud(rt: &mut HudRuntime) -> Option<(HWND, bool)> {
    let now = Instant::now();
    rt.entries
        .retain(|e| now.saturating_duration_since(e.created) < KEY_TTL);
    let locks = active_lock_badges(&rt.config);
    if !rt.config.enabled || (rt.entries.is_empty() && locks.is_empty()) {
        if rt.visible {
            rt.visible = false;
            return Some((rt.hwnd, false));
        }
        return None;
    }

    let scale = monitor_scale_at(10, 10)
        * (f32::from(rt.config.scale_percent).clamp(60.0, 200.0) / 100.0);
    let font_base = f32::from(rt.config.font_size).clamp(16.0, 48.0);
    let w = (760.0 * scale).round() as i32;
    let h = ((font_base + 34.0).max(76.0) * scale).round() as i32;
    if rt
        .surface
        .as_ref()
        .is_none_or(|s| s.width != w || s.height != h)
    {
        rt.surface = LayeredSurface::create(w, h).ok();
    }
    let Some(surface) = rt.surface.as_ref() else {
        return None;
    };
    let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = (28.0 * scale).round() as i32;
    let y = (screen_h - h - (72.0 * scale).round() as i32).max(16);
    let alpha_mul = (f32::from(rt.config.text_opacity).clamp(25.0, 100.0)) / 100.0;
    let entries: Vec<String> = rt.entries.iter().map(|e| e.label.clone()).collect();
    let font_size = font_base * scale;

    let ui_font = crate::d2d_layered::shared_ui_font();
    let _ = surface.present(rt.hwnd, &rt.d2d, x, y, |d2d| {
        let Ok(fmt) = d2d.create_text_format(
            &ui_font,
            font_size,
            weight_semibold(),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };
        let Ok(lock_fmt) = d2d.create_text_format(
            &ui_font,
            (font_size * 0.65).max(11.0 * scale),
            weight_semibold(),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };
        let Ok(bg_b) = d2d.brush(0.08, 0.10, 0.14, 0.86 * alpha_mul) else { return };
        let Ok(lock_bg) = d2d.brush(0.96, 0.62, 0.04, 0.88 * alpha_mul) else { return };
        let Ok(lock_fg) = d2d.brush(0.08, 0.09, 0.12, alpha_mul) else { return };
        let Ok(border_b) = d2d.brush(1.0, 1.0, 1.0, 0.18 * alpha_mul) else { return };
        let Ok(text_b) = d2d.brush(0.96, 0.98, 1.0, alpha_mul) else { return };

        let mut cx = 4.0 * scale;
        let pad_x = 14.0 * scale;
        let pill_h = (font_size + 18.0 * scale).min(h as f32 - 8.0);
        let top = (h as f32 - pill_h) * 0.5;

        for badge in &locks {
            let bw = (d2d.measure_text(badge, &lock_fmt).0 + 16.0 * scale).max(38.0 * scale);
            let bh = pill_h * 0.72;
            let btop = (h as f32 - bh) * 0.5;
            let rect = D2D_RECT_F {
                left: cx,
                top: btop,
                right: cx + bw,
                bottom: btop + bh,
            };
            d2d.fill_rounded_rect(rect, 7.0 * scale, &lock_bg);
            d2d.draw_text(badge, &lock_fmt, rect, &lock_fg);
            cx += bw + 6.0 * scale;
        }

        for label in &entries {
            let tw = d2d.measure_text(label, &fmt).0;
            let pw = (tw + pad_x * 2.0).max(40.0 * scale);
            if cx + pw > w as f32 - 4.0 {
                break;
            }
            let rect = D2D_RECT_F {
                left: cx,
                top,
                right: cx + pw,
                bottom: top + pill_h,
            };
            d2d.fill_rounded_rect(rect, 10.0 * scale, &bg_b);
            d2d.stroke_rounded_rect(rect, 10.0 * scale, 1.0, &border_b);
            d2d.draw_text(label, &fmt, rect, &text_b);
            cx += pw + 8.0 * scale;
        }
    });

    if !rt.visible {
        rt.visible = true;
        return Some((rt.hwnd, true));
    }
    None
}

fn render_pointer_hud(rt: &mut HudRuntime) -> Option<(HWND, bool)> {
    let now = Instant::now();
    if let Some(rip) = rt.ripple {
        if now.saturating_duration_since(rip.started) >= RIPPLE_TTL {
            rt.ripple = None;
        }
    }
    let show_highlight = rt.config.enabled && rt.config.highlight && rt.cursor_pos.is_some();
    let show_ripple = rt.config.enabled && rt.config.clicks && rt.ripple.is_some();
    if !show_highlight && !show_ripple {
        if rt.pointer_visible {
            rt.pointer_visible = false;
            return Some((rt.pointer_hwnd, false));
        }
        return None;
    }

    let (px, py) = rt
        .ripple
        .map(|r| (r.x, r.y))
        .or(rt.cursor_pos)
        .unwrap_or((0, 0));
    let size = 120;
    if rt
        .pointer_surface
        .as_ref()
        .is_none_or(|s| s.width != size || s.height != size)
    {
        rt.pointer_surface = LayeredSurface::create(size, size).ok();
    }
    let Some(surface) = rt.pointer_surface.as_ref() else {
        return None;
    };
    let half = size / 2;
    let ripple = rt.ripple;
    let highlight = rt.config.highlight;

    let _ = surface.present(rt.pointer_hwnd, &rt.d2d, px - half, py - half, |d2d| {
        let center = half as f32;
        if highlight {
            if let Ok(halo) = d2d.brush(0.98, 0.80, 0.18, 0.24) {
                d2d.fill_ellipse(center, center, 22.0, 22.0, &halo);
            }
            if let Ok(ring) = d2d.brush(0.98, 0.80, 0.18, 0.72) {
                d2d.stroke_ellipse(center, center, 22.0, 22.0, 2.0, &ring);
            }
        }
        if let Some(rip) = ripple {
            let t = (now.saturating_duration_since(rip.started).as_secs_f32()
                / RIPPLE_TTL.as_secs_f32())
            .clamp(0.0, 1.0);
            let r = 10.0 + t * 44.0;
            let alpha = (1.0 - t) * 0.90;
            let (cr, cg, cb) = match rip.button {
                2 => (0.96, 0.62, 0.04), // Right click: amber
                3 => (0.68, 0.45, 0.98), // Middle click: purple
                _ => (0.22, 0.74, 0.97), // Left click: sky blue
            };
            if let Ok(b) = d2d.brush(cr, cg, cb, alpha) {
                d2d.stroke_ellipse(center, center, r, r, 3.0 * (1.0 - t * 0.5), &b);
            }
        }
    });

    if !rt.pointer_visible {
        rt.pointer_visible = true;
        return Some((rt.pointer_hwnd, true));
    }
    None
}

unsafe extern "system" fn pointer_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_HUD_UPDATE => {
            let mut batch = Vec::new();
            if let Ok(mut g) = PENDING_KEYS.lock() {
                while let Some(item) = g.pop_front() {
                    batch.push(item);
                }
            }
            let show_op = if !batch.is_empty() {
                HUD_STATE.with(|cell| {
                    cell.try_borrow_mut().ok().and_then(|mut g| {
                        g.as_mut().and_then(|rt| {
                            let mut changed = false;
                            for item in batch {
                                if allows_category(&rt.config, item.category) {
                                    if rt.entries.len() >= 5 {
                                        rt.entries.pop_front();
                                    }
                                    rt.entries.push_back(HudEntry {
                                        label: item.label,
                                        created: Instant::now(),
                                    });
                                    changed = true;
                                }
                            }
                            if changed || rt.config.lock_keys {
                                render_hud(rt)
                            } else {
                                None
                            }
                        })
                    })
                })
            } else {
                None
            };
            if let Some((h, show)) = show_op {
                let _ = ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            LRESULT(0)
        }
        WM_HUD_POINTER => {
            let ev = PENDING_POINTER.lock().ok().and_then(|mut g| g.take());
            let mut show_ops = Vec::new();
            if let Some(pe) = ev {
                HUD_STATE.with(|cell| {
                    if let Ok(mut g) = cell.try_borrow_mut() {
                        if let Some(rt) = g.as_mut() {
                            rt.cursor_pos = Some((pe.x, pe.y));
                            if pe.button != 0 && rt.config.clicks {
                                rt.ripple = Some(RippleAnim {
                                    x: pe.x,
                                    y: pe.y,
                                    button: pe.button,
                                    started: Instant::now(),
                                });
                                let click_label = match pe.button {
                                    1 => "左键",
                                    2 => "右键",
                                    _ => "中键",
                                };
                                if rt.entries.len() >= 5 {
                                    rt.entries.pop_front();
                                }
                                rt.entries.push_back(HudEntry {
                                    label: click_label.into(),
                                    created: Instant::now(),
                                });
                                if let Some(op) = render_hud(rt) {
                                    show_ops.push(op);
                                }
                            }
                            if let Some(op) = render_pointer_hud(rt) {
                                show_ops.push(op);
                            }
                        }
                    }
                });
            }
            for (h, show) in show_ops {
                let _ = ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            LRESULT(0)
        }
        WM_HUD_CONFIG => {
            let next = PENDING_CFG.lock().ok().and_then(|mut g| g.take());
            let mut show_ops = Vec::new();
            if let Some(cfg) = next {
                HUD_STATE.with(|cell| {
                    if let Ok(mut g) = cell.try_borrow_mut() {
                        if let Some(rt) = g.as_mut() {
                            rt.config = cfg;
                            if rt.config.enabled && rt.kbd_hook.is_none() {
                                rt.kbd_hook =
                                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(hud_kbd_hook), None, 0)
                                        .ok();
                            } else if !rt.config.enabled {
                                if let Some(h) = rt.kbd_hook.take() {
                                    let _ = UnhookWindowsHookEx(h);
                                }
                                rt.entries.clear();
                            }
                            let want_mouse =
                                rt.config.enabled && (rt.config.clicks || rt.config.highlight);
                            if want_mouse && rt.mouse_hook.is_none() {
                                rt.mouse_hook = SetWindowsHookExW(
                                    WH_MOUSE_LL,
                                    Some(hud_mouse_hook),
                                    None,
                                    0,
                                )
                                .ok();
                            } else if !want_mouse {
                                if let Some(h) = rt.mouse_hook.take() {
                                    let _ = UnhookWindowsHookEx(h);
                                }
                                rt.ripple = None;
                                rt.cursor_pos = None;
                            }
                            if let Some(op) = render_hud(rt) {
                                show_ops.push(op);
                            }
                            if let Some(op) = render_pointer_hud(rt) {
                                show_ops.push(op);
                            }
                        }
                    }
                });
            }
            for (h, show) in show_ops {
                let _ = ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == FADE_TIMER_ID => {
            let mut show_ops = Vec::new();
            HUD_STATE.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(rt) = g.as_mut() {
                        if rt.visible {
                            if let Some(op) = render_hud(rt) {
                                show_ops.push(op);
                            }
                        }
                        if rt.pointer_visible || rt.ripple.is_some() {
                            if let Some(op) = render_pointer_hud(rt) {
                                show_ops.push(op);
                            }
                        }
                    }
                }
            });
            for (h, show) in show_ops {
                let _ = ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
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

pub fn publish_key_visualizer_config(events: &EventBus, config: KeyVisualizerConfig) {
    events.publish(DomainEvent::KeyHud(KeyHudEvent::ConfigChanged(config)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_category_filters_match_config_flags() {
        let mut cfg = KeyVisualizerConfig::default();
        cfg.show_modifiers = false;
        cfg.show_characters = false;
        assert!(!allows_category(&cfg, KeyCategory::Modifier));
        assert!(!allows_category(&cfg, KeyCategory::Character));
        assert!(allows_category(&cfg, KeyCategory::Combo));
        assert!(allows_category(&cfg, KeyCategory::Other));
    }
}
