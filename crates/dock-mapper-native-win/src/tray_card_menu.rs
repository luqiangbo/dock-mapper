//! Native Win32 + Direct2D 2x3 card tray menu + `tray-icon` host.
//!
//! Replaces the old `tray_menu` WebView2 (~70–90 MB) AND permanently eliminates
//! the Windows 11 "popup disappears immediately on right-click" bug by:
//! 1. Showing with `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE` (never fighting
//!    Explorer's taskbar or notification overflow flyout for foreground focus).
//! 2. Never closing on `WM_ACTIVATE(WA_INACTIVE)`.
//! 3. Installing a lightweight temporary `WH_MOUSE_LL` + `WH_KEYBOARD_LL` hook
//!    only while the card is open, with a 120 ms open grace window so any
//!    trailing right-click release from the tray icon cannot dismiss the menu.

use crate::d2d_layered::{
    monitor_scale_at, system_uses_light_theme, weight_medium, weight_semibold, D2dContext,
    LayeredSurface,
};
use dock_mapper_core::events::{DomainEvent, EventBus, TrayAction, UiCommand};
use std::cell::RefCell;
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
    Arc, Mutex, OnceLock,
};
use std::thread;
use std::time::{Duration, Instant};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowRect, PostMessageW, PostQuitMessage, RegisterClassW, SetWindowsHookExW, ShowWindow,
    TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, SW_HIDE,
    SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_RBUTTONDOWN,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

pub const TRAY_HOST_CLASS: &str = "DockMapperTrayCardMenuV2";
const WM_TOGGLE_MENU: u32 = WM_APP + 10;
const WM_HIDE_MENU: u32 = WM_APP + 11;
pub const WM_WAKEUP_MAIN: u32 = WM_APP + 12;
const OPEN_GRACE_MS: u64 = 120;

const CARD_LOGICAL_W: f32 = 288.0;
const CARD_LOGICAL_H: f32 = 258.0;
const OUTER_PAD: f32 = 12.0;
const HEADER_H: f32 = 34.0;
const GRID_GAP: f32 = 8.0;
const TILE_H: f32 = 46.0;
const QUIT_H: f32 = 36.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileSpec {
    pub action: TrayAction,
    pub label: &'static str,
    pub glyph: &'static str,
}

pub const PRIMARY_TILES: [TileSpec; 6] = [
    TileSpec { action: TrayAction::Capture, label: "截屏", glyph: "\u{E722}" },
    TileSpec { action: TrayAction::QuickOcr, label: "快速 OCR", glyph: "\u{E8FE}" },
    TileSpec { action: TrayAction::DelayedCapture, label: "延时 3 秒", glyph: "\u{E916}" },
    TileSpec { action: TrayAction::PinRecent, label: "贴最近图", glyph: "\u{E718}" },
    TileSpec { action: TrayAction::OpenClipboard, label: "剪贴板", glyph: "\u{E77F}" },
    TileSpec { action: TrayAction::ShowMain, label: "主界面", glyph: "\u{E737}" },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuHit {
    Tile(usize),
    Quit,
}

pub fn calculate_menu_position(
    click_x: i32,
    click_y: i32,
    menu_w: i32,
    menu_h: i32,
    work_area: [i32; 4],
) -> (i32, i32) {
    let [left, top, right, bottom] = work_area;
    let margin = 8;
    let min_x = left + margin;
    let max_x = (right - menu_w - margin).max(min_x);
    let min_y = top + margin;
    let max_y = (bottom - menu_h - margin).max(min_y);
    let preferred_x = click_x - menu_w / 2;
    let preferred_y = if click_y - menu_h - margin >= top {
        click_y - menu_h - margin
    } else {
        click_y + margin
    };
    (preferred_x.clamp(min_x, max_x), preferred_y.clamp(min_y, max_y))
}

pub fn tile_rect_logical(index: usize) -> (f32, f32, f32, f32) {
    let inner_w = CARD_LOGICAL_W - OUTER_PAD * 2.0;
    let col_w = (inner_w - GRID_GAP) / 2.0;
    let col = (index % 2) as f32;
    let row = (index / 2) as f32;
    let x = OUTER_PAD + col * (col_w + GRID_GAP);
    let y = OUTER_PAD + HEADER_H + 6.0 + row * (TILE_H + GRID_GAP);
    (x, y, x + col_w, y + TILE_H)
}

pub fn quit_rect_logical() -> (f32, f32, f32, f32) {
    let y = OUTER_PAD + HEADER_H + 6.0 + 3.0 * (TILE_H + GRID_GAP) + 4.0;
    (OUTER_PAD, y, CARD_LOGICAL_W - OUTER_PAD, y + QUIT_H)
}

pub fn hit_test_logical(lx: f32, ly: f32) -> Option<MenuHit> {
    for i in 0..PRIMARY_TILES.len() {
        let (l, t, r, b) = tile_rect_logical(i);
        if lx >= l && lx <= r && ly >= t && ly <= b {
            return Some(MenuHit::Tile(i));
        }
    }
    let (l, t, r, b) = quit_rect_logical();
    if lx >= l && lx <= r && ly >= t && ly <= b {
        return Some(MenuHit::Quit);
    }
    None
}

pub fn should_dismiss_for_outside_click(
    opened_elapsed_ms: u64,
    click_x: i32,
    click_y: i32,
    menu_rect: [i32; 4],
) -> bool {
    if opened_elapsed_ms < OPEN_GRACE_MS {
        return false;
    }
    let [l, t, r, b] = menu_rect;
    !(click_x >= l && click_x < r && click_y >= t && click_y < b)
}

struct MenuRuntime {
    hwnd: HWND,
    events: EventBus,
    d2d: D2dContext,
    surface: Option<LayeredSurface>,
    visible: bool,
    scale: f32,
    pos_x: i32,
    pos_y: i32,
    hovered: Option<MenuHit>,
    mouse_hook: Option<HHOOK>,
    kbd_hook: Option<HHOOK>,
}

thread_local! {
    static MENU_STATE: RefCell<Option<MenuRuntime>> = const { RefCell::new(None) };
}
static MENU_HWND: AtomicIsize = AtomicIsize::new(0);
static MENU_VISIBLE: AtomicBool = AtomicBool::new(false);
static MENU_OPENED_MS: AtomicU64 = AtomicU64::new(0);
static EPOCH: OnceLock<Instant> = OnceLock::new();
static PENDING_CLICK: Mutex<(i32, i32)> = Mutex::new((0, 0));

fn monotonic_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct TrayHostHandle {
    hwnd: AtomicIsize,
}

impl TrayHostHandle {
    pub fn shutdown(&self) {
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn start_tray_host(events: EventBus, icon_png: &'static [u8]) -> Result<Arc<TrayHostHandle>, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<isize, String>>();
    thread::Builder::new()
        .name("dockmapper-tray-card".into())
        .spawn(move || {
            run_tray_thread(events, icon_png, ready_tx);
        })
        .map_err(|e| format!("启动托盘线程失败：{e}"))?;

    let hwnd_raw = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "等待托盘线程初始化超时".to_string())??;
    Ok(Arc::new(TrayHostHandle {
        hwnd: AtomicIsize::new(hwnd_raw),
    }))
}

fn load_tray_icon(icon_png: &[u8]) -> Result<tray_icon::Icon, String> {
    let img = image::load_from_memory(icon_png)
        .map_err(|e| format!("解码托盘图标失败：{e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    tray_icon::Icon::from_rgba(img.into_raw(), w, h)
        .map_err(|e| format!("创建托盘图标失败：{e}"))
}

fn run_tray_thread(
    events: EventBus,
    icon_png: &'static [u8],
    ready_tx: std::sync::mpsc::Sender<Result<isize, String>>,
) {
    let d2d = match D2dContext::new() {
        Ok(d) => d,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };
    let icon = match load_tray_icon(icon_png) {
        Ok(i) => i,
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };

    unsafe {
        let class_name = w!("DockMapperTrayCardMenuV2");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(menu_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            w!("DockMapper Tray Menu"),
            WS_POPUP,
            0,
            0,
            CARD_LOGICAL_W as i32,
            CARD_LOGICAL_H as i32,
            None,
            None,
            None,
            None,
        ) else {
            let _ = ready_tx.send(Err("创建托盘卡片窗口失败".into()));
            return;
        };

        MENU_HWND.store(hwnd.0 as isize, Ordering::Release);
        MENU_STATE.with(|cell| {
            *cell.borrow_mut() = Some(MenuRuntime {
                hwnd,
                events: events.clone(),
                d2d,
                surface: None,
                visible: false,
                scale: 1.0,
                pos_x: 0,
                pos_y: 0,
                hovered: None,
                mouse_hook: None,
                kbd_hook: None,
            });
        });

        let _tray: TrayIcon = match TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip("DockMapper — 任务栏工具")
            .build()
        {
            Ok(t) => t,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                let _ = ready_tx.send(Err(format!("创建系统托盘失败：{e}")));
                return;
            }
        };

        let event_bus = events.clone();
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = ev
            {
                let h = MENU_HWND.load(Ordering::Acquire);
                match button {
                    MouseButton::Left => {
                        if h != 0 {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_HIDE_MENU,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        event_bus.publish(DomainEvent::UiCommand(UiCommand::ToggleMainWindow));
                    }
                    MouseButton::Right => {
                        if let Ok(mut guard) = PENDING_CLICK.lock() {
                            *guard = (position.x.round() as i32, position.y.round() as i32);
                        }
                        if h != 0 {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_TOGGLE_MENU,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }));

        let _ = ready_tx.send(Ok(hwnd.0 as isize));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        MENU_STATE.with(|cell| {
            if let Some(mut rt) = cell.borrow_mut().take() {
                uninstall_hooks(&mut rt);
            }
        });
        MENU_HWND.store(0, Ordering::Release);
        MENU_VISIBLE.store(false, Ordering::Release);
    }
}

unsafe fn install_hooks(rt: &mut MenuRuntime) {
    if rt.mouse_hook.is_none() {
        if let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_dismiss_hook), None, 0) {
            rt.mouse_hook = Some(hook);
        }
    }
    if rt.kbd_hook.is_none() {
        if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_dismiss_hook), None, 0) {
            rt.kbd_hook = Some(hook);
        }
    }
}

unsafe fn uninstall_hooks(rt: &mut MenuRuntime) {
    if let Some(hook) = rt.mouse_hook.take() {
        let _ = UnhookWindowsHookEx(hook);
    }
    if let Some(hook) = rt.kbd_hook.take() {
        let _ = UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn mouse_dismiss_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && MENU_VISIBLE.load(Ordering::Acquire) {
        let msg = wparam.0 as u32;
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN) {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let h = MENU_HWND.load(Ordering::Acquire);
            if h != 0 {
                let mut r = RECT::default();
                if GetWindowRect(HWND(h as *mut _), &mut r).is_ok() {
                    let elapsed = monotonic_ms().saturating_sub(MENU_OPENED_MS.load(Ordering::Acquire));
                    if should_dismiss_for_outside_click(
                        elapsed,
                        info.pt.x,
                        info.pt.y,
                        [r.left, r.top, r.right, r.bottom],
                    ) {
                        let _ = PostMessageW(
                            Some(HWND(h as *mut _)),
                            WM_HIDE_MENU,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn kbd_dismiss_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && MENU_VISIBLE.load(Ordering::Acquire) && wparam.0 as u32 == WM_KEYDOWN {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if info.vkCode == VK_ESCAPE.0 as u32 {
            let h = MENU_HWND.load(Ordering::Acquire);
            if h != 0 {
                let _ = PostMessageW(
                    Some(HWND(h as *mut _)),
                    WM_HIDE_MENU,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn work_area_at(x: i32, y: i32) -> [i32; 4] {
    unsafe {
        let hm = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hm, &mut info).as_bool() {
            let r = info.rcWork;
            return [r.left, r.top, r.right, r.bottom];
        }
    }
    [0, 0, 1920, 1040]
}

fn render_menu(rt: &mut MenuRuntime) {
    let w = (CARD_LOGICAL_W * rt.scale).round() as i32;
    let h = (CARD_LOGICAL_H * rt.scale).round() as i32;
    if rt
        .surface
        .as_ref()
        .is_none_or(|s| s.width != w || s.height != h)
    {
        rt.surface = LayeredSurface::create(w, h).ok();
    }
    let Some(surface) = rt.surface.as_ref() else {
        return;
    };
    let light = system_uses_light_theme();
    let s = rt.scale;
    let hovered = rt.hovered;
    let _ = surface.present(rt.hwnd, &rt.d2d, rt.pos_x, rt.pos_y, |d2d| {
        let (bg, border, tile_bg, tile_hover, text_col, sub_col, accent, quit_hover) = if light {
            (
                (0.97, 0.98, 0.99, 0.96),
                (0.0, 0.0, 0.0, 0.12),
                (0.92, 0.94, 0.97, 0.85),
                (0.84, 0.89, 0.98, 0.95),
                (0.10, 0.12, 0.16, 1.0),
                (0.42, 0.46, 0.54, 1.0),
                (0.09, 0.47, 0.95, 1.0),
                (0.95, 0.25, 0.25, 0.14),
            )
        } else {
            (
                (0.11, 0.12, 0.15, 0.96),
                (1.0, 1.0, 1.0, 0.12),
                (0.16, 0.18, 0.22, 0.92),
                (0.22, 0.27, 0.36, 0.98),
                (0.94, 0.96, 0.98, 1.0),
                (0.62, 0.67, 0.75, 1.0),
                (0.32, 0.65, 1.0, 1.0),
                (0.95, 0.32, 0.32, 0.22),
            )
        };
        let Ok(bg_b) = d2d.brush(bg.0, bg.1, bg.2, bg.3) else { return };
        let Ok(border_b) = d2d.brush(border.0, border.1, border.2, border.3) else { return };
        let Ok(tile_b) = d2d.brush(tile_bg.0, tile_bg.1, tile_bg.2, tile_bg.3) else { return };
        let Ok(tile_hb) = d2d.brush(tile_hover.0, tile_hover.1, tile_hover.2, tile_hover.3) else { return };
        let Ok(text_b) = d2d.brush(text_col.0, text_col.1, text_col.2, text_col.3) else { return };
        let Ok(sub_b) = d2d.brush(sub_col.0, sub_col.1, sub_col.2, sub_col.3) else { return };
        let Ok(accent_b) = d2d.brush(accent.0, accent.1, accent.2, accent.3) else { return };
        let Ok(quit_hb) = d2d.brush(quit_hover.0, quit_hover.1, quit_hover.2, quit_hover.3) else { return };

        let card = D2D_RECT_F {
            left: 1.0,
            top: 1.0,
            right: CARD_LOGICAL_W * s - 1.0,
            bottom: CARD_LOGICAL_H * s - 1.0,
        };
        d2d.fill_rounded_rect(card, 12.0 * s, &bg_b);
        d2d.stroke_rounded_rect(card, 12.0 * s, 1.0 * s, &border_b);

        let ui_font = crate::d2d_layered::shared_ui_font();
        if let Ok(title_fmt) = d2d.create_text_format(
            &ui_font,
            13.0 * s,
            weight_semibold(),
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) {
            d2d.draw_text(
                "DockMapper",
                &title_fmt,
                D2D_RECT_F {
                    left: OUTER_PAD * s,
                    top: OUTER_PAD * s,
                    right: (CARD_LOGICAL_W - OUTER_PAD) * s,
                    bottom: (OUTER_PAD + HEADER_H - 4.0) * s,
                },
                &text_b,
            );
        }
        d2d.draw_line(
            OUTER_PAD * s,
            (OUTER_PAD + HEADER_H) * s,
            (CARD_LOGICAL_W - OUTER_PAD) * s,
            (OUTER_PAD + HEADER_H) * s,
            1.0 * s,
            &border_b,
        );

        let Ok(glyph_fmt) = d2d.create_text_format(
            "Segoe Fluent Icons",
            15.0 * s,
            weight_medium(),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };
        let Ok(label_fmt) = d2d.create_text_format(
            &ui_font,
            12.5 * s,
            weight_medium(),
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };

        for (i, tile) in PRIMARY_TILES.iter().enumerate() {
            let (l, t, r, b) = tile_rect_logical(i);
            let rect = D2D_RECT_F {
                left: l * s,
                top: t * s,
                right: r * s,
                bottom: b * s,
            };
            let is_hover = hovered == Some(MenuHit::Tile(i));
            d2d.fill_rounded_rect(rect, 8.0 * s, if is_hover { &tile_hb } else { &tile_b });
            d2d.stroke_rounded_rect(rect, 8.0 * s, 1.0 * s, &border_b);

            d2d.draw_text(
                tile.glyph,
                &glyph_fmt,
                D2D_RECT_F {
                    left: (l + 8.0) * s,
                    top: t * s,
                    right: (l + 32.0) * s,
                    bottom: b * s,
                },
                &accent_b,
            );
            d2d.draw_text(
                tile.label,
                &label_fmt,
                D2D_RECT_F {
                    left: (l + 36.0) * s,
                    top: t * s,
                    right: (r - 6.0) * s,
                    bottom: b * s,
                },
                &text_b,
            );
        }

        let (ql, qt, qr, qb) = quit_rect_logical();
        let qrect = D2D_RECT_F {
            left: ql * s,
            top: qt * s,
            right: qr * s,
            bottom: qb * s,
        };
        let q_hover = hovered == Some(MenuHit::Quit);
        d2d.fill_rounded_rect(qrect, 8.0 * s, if q_hover { &quit_hb } else { &tile_b });
        if let Ok(quit_fmt) = d2d.create_text_format(
            &ui_font,
            12.5 * s,
            weight_medium(),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) {
            d2d.draw_text("退出应用", &quit_fmt, qrect, if q_hover { &text_b } else { &sub_b });
        }
    });
}

fn hide_menu(rt: &mut MenuRuntime) -> Option<HWND> {
    if !rt.visible {
        return None;
    }
    rt.visible = false;
    rt.hovered = None;
    MENU_VISIBLE.store(false, Ordering::Release);
    unsafe {
        uninstall_hooks(rt);
    }
    Some(rt.hwnd)
}

fn toggle_menu(rt: &mut MenuRuntime, click_x: i32, click_y: i32) -> Option<(HWND, bool)> {
    if rt.visible {
        return hide_menu(rt).map(|h| (h, false));
    }
    rt.scale = monitor_scale_at(click_x, click_y);
    let w = (CARD_LOGICAL_W * rt.scale).round() as i32;
    let h = (CARD_LOGICAL_H * rt.scale).round() as i32;
    let area = work_area_at(click_x, click_y);
    let (x, y) = calculate_menu_position(click_x, click_y, w, h, area);
    rt.pos_x = x;
    rt.pos_y = y;
    rt.hovered = None;
    render_menu(rt);
    rt.visible = true;
    MENU_OPENED_MS.store(monotonic_ms(), Ordering::Release);
    MENU_VISIBLE.store(true, Ordering::Release);
    unsafe {
        install_hooks(rt);
    }
    Some((rt.hwnd, true))
}

unsafe extern "system" fn menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TOGGLE_MENU => {
            let (cx, cy) = PENDING_CLICK.lock().map(|g| *g).unwrap_or((0, 0));
            let op = MENU_STATE.with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .and_then(|mut g| g.as_mut().and_then(|rt| toggle_menu(rt, cx, cy)))
            });
            if let Some((h, show)) = op {
                let _ = ShowWindow(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            LRESULT(0)
        }
        WM_HIDE_MENU => {
            let op = MENU_STATE.with(|cell| {
                cell.try_borrow_mut()
                    .ok()
                    .and_then(|mut g| g.as_mut().and_then(hide_menu))
            });
            if let Some(h) = op {
                let _ = ShowWindow(h, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_WAKEUP_MAIN => {
            MENU_STATE.with(|cell| {
                if let Ok(g) = cell.try_borrow() {
                    if let Some(rt) = g.as_ref() {
                        rt.events.publish(DomainEvent::UiCommand(UiCommand::ShowMain {
                            page: None,
                            tab: None,
                        }));
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            MENU_STATE.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(rt) = g.as_mut() {
                        let hit = hit_test_logical(px / rt.scale, py / rt.scale);
                        if rt.hovered != hit {
                            rt.hovered = hit;
                            render_menu(rt);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            MENU_STATE.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(rt) = g.as_mut() {
                        if rt.hovered.is_some() {
                            rt.hovered = None;
                            render_menu(rt);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let action = MENU_STATE.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(rt) = g.as_mut() {
                        let hit = hit_test_logical(px / rt.scale, py / rt.scale);
                        let action = hit.map(|h| match h {
                            MenuHit::Tile(i) => PRIMARY_TILES[i].action,
                            MenuHit::Quit => TrayAction::Quit,
                        });
                        if let Some(act) = action {
                            let events = rt.events.clone();
                            let hide_hwnd = hide_menu(rt);
                            return Some((events, act, hide_hwnd));
                        }
                    }
                }
                None
            });
            if let Some((events, act, hide_hwnd)) = action {
                if let Some(h) = hide_hwnd {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                events.publish(DomainEvent::UiCommand(UiCommand::OpenTrayAction(act)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_stays_clamped_within_monitor_work_area() {
        let (x, y) = calculate_menu_position(1915, 1050, 288, 258, [0, 0, 1920, 1040]);
        assert!(x >= 8 && x + 288 <= 1912);
        assert!(y >= 8 && y + 258 <= 1032);
    }

    #[test]
    fn hit_test_covers_all_six_tiles_and_quit_button() {
        for i in 0..PRIMARY_TILES.len() {
            let (l, t, r, b) = tile_rect_logical(i);
            assert_eq!(hit_test_logical((l + r) / 2.0, (t + b) / 2.0), Some(MenuHit::Tile(i)));
        }
        let (l, t, r, b) = quit_rect_logical();
        assert_eq!(hit_test_logical((l + r) / 2.0, (t + b) / 2.0), Some(MenuHit::Quit));
        assert_eq!(hit_test_logical(2.0, 2.0), None);
    }

    #[test]
    fn outside_click_ignores_trailing_events_within_open_grace_window() {
        let rect = [1500, 760, 1788, 1018];
        assert!(!should_dismiss_for_outside_click(30, 1850, 1050, rect));
        assert!(!should_dismiss_for_outside_click(200, 1600, 820, rect));
        assert!(should_dismiss_for_outside_click(150, 500, 500, rect));
    }
}
