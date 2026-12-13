//! Native Win32 taskbar widget window (zero WebView2 / zero GPUI dependency).
//!
//! Renders a frameless, non-activating, per-pixel alpha layered tool window
//! (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED`)
//! positioned inside the Windows taskbar safe zone to the left of `TrayNotifyWnd`.
//!
//! - Consumes shared `TelemetryPoint` updates from `sys_monitor` (no duplicate sampling thread).
//! - Automatically hides when disabled, when all items are hidden, when the taskbar is hidden,
//!   or when a fullscreen app/game/presentation is active.
//! - Adapts text and icon contrast automatically to Windows taskbar dark/light theme.

pub mod layout;

use crate::events::{AppEvent, EventBus, TelemetryPoint};
use layout::{
    RenderedItemSlot, SafeSlotProbe, SafeSlotTarget, TaskbarAlignment, TaskbarWidgetSpec,
    WidgetItemKind, calculate_safe_slot, estimate_minimum_width, estimate_preferred_width,
    format_compact_speed, format_cpu_percent, format_gpu_percent, format_memory_percent,
    layout_item_slots,
};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_MODERN, FIXED_PITCH, FW_MEDIUM, FW_SEMIBOLD,
    GetDC, GetMonitorInfoW, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    OUT_TT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
    FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IsWindowVisible, KillTimer, LoadCursorW, MA_NOACTIVATE,
    MSG, PostMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor, SetTimer, SetWindowPos, ShowWindow,
    TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{BOOL, HRESULT, PCWSTR, w};

const WM_MOUSELEAVE: u32 = 0x02A3;

const WM_WIDGET_REFRESH: u32 = WM_APP + 101;
const WM_WIDGET_TELEMETRY: u32 = WM_APP + 102;
const LAYOUT_TIMER_ID: usize = 1;
const LAYOUT_POLL_MS: u32 = 1200;

#[derive(Clone)]
struct SharedWidgetState {
    spec: Arc<Mutex<TaskbarWidgetSpec>>,
    telemetry: Arc<Mutex<TelemetryPoint>>,
    enabled: Arc<AtomicBool>,
    hwnd: Arc<AtomicIsize>,
    events: EventBus,
}

struct ThreadWindowState {
    shared: SharedWidgetState,
    current_slot: Option<SafeSlotTarget>,
    current_scale: f64,
    rendered_slots: Vec<RenderedItemSlot>,
    hovered_screenshot: bool,
    tracking_mouse: bool,
    visible: bool,
    timer_active: bool,
    light_taskbar: bool,
}

thread_local! {
    static WIDGET_STATE: RefCell<Option<ThreadWindowState>> = const { RefCell::new(None) };
}

/// Handle to the running native Win32 taskbar widget thread.
pub struct TaskbarWidgetService {
    shared: SharedWidgetState,
    tid: u32,
    thread: Option<JoinHandle<()>>,
}

impl TaskbarWidgetService {
    pub fn start(initial_spec: TaskbarWidgetSpec, events: EventBus) -> Result<Self, String> {
        let initial_enabled = initial_spec.enabled;
        let shared = SharedWidgetState {
            spec: Arc::new(Mutex::new(initial_spec)),
            telemetry: Arc::new(Mutex::new(TelemetryPoint {
                timestamp_ms: 0,
                cpu_percent: 0.0,
                mem_used_mb: 0,
                mem_total_mb: 0,
                gpu_percent: None,
                net_rx_bytes_per_sec: 0,
                net_tx_bytes_per_sec: 0,
            })),
            enabled: Arc::new(AtomicBool::new(initial_enabled)),
            hwnd: Arc::new(AtomicIsize::new(0)),
            events,
        };

        let thread_shared = shared.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u32, String>>(1);
        let thread = std::thread::Builder::new()
            .name("dockmapper-taskbar-widget".into())
            .spawn(move || unsafe {
                run_widget_thread(thread_shared, ready_tx);
            })
            .map_err(|e| format!("创建任务栏挂件线程失败：{e}"))?;

        let tid = ready_rx
            .recv()
            .map_err(|_| "任务栏挂件线程初始化中断".to_string())??;

        Ok(Self {
            shared,
            tid,
            thread: Some(thread),
        })
    }

    /// Update configuration (enabled state, item visibility, item order) and immediately refresh.
    pub fn update_spec(&self, spec: TaskbarWidgetSpec) {
        self.shared.enabled.store(spec.enabled, Ordering::Release);
        if let Ok(mut guard) = self.shared.spec.lock() {
            *guard = spec;
        }
        let raw = self.shared.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut _)),
                    WM_WIDGET_REFRESH,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    /// Feed a new telemetry sample from the shared `sys_monitor` stream.
    /// No-op when the widget is disabled so zero redraws happen while turned off.
    pub fn update_telemetry(&self, point: TelemetryPoint) {
        if let Ok(mut guard) = self.shared.telemetry.lock() {
            *guard = point;
        }
        if !self.shared.enabled.load(Ordering::Acquire) {
            return;
        }
        let raw = self.shared.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut _)),
                    WM_WIDGET_TELEMETRY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn shutdown(&mut self) {
        if self.tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TaskbarWidgetService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe fn run_widget_thread(
    shared: SharedWidgetState,
    ready_tx: std::sync::mpsc::SyncSender<Result<u32, String>>,
) {
    let tid = GetCurrentThreadId();
    let create_res = (|| -> Result<HWND, String> {
        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class_name = w!("DockMapperTaskbarWidget");
        let wnd_class = WNDCLASSW {
            hInstance: instance.into(),
            lpszClassName: class_name,
            lpfnWndProc: Some(widget_wnd_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            style: windows::Win32::UI::WindowsAndMessaging::CS_DBLCLKS,
            ..Default::default()
        };
        if RegisterClassW(&wnd_class) == 0
            && windows::core::Error::from_thread().code()
                != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS.0)
        {
            return Err("注册任务栏挂件窗口类失败".into());
        }

        let ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
        let hwnd = CreateWindowExW(
            ex_style,
            class_name,
            w!("DockMapper Taskbar Widget"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("创建任务栏挂件窗口失败：{e}"))?;
        Ok(hwnd)
    })();

    let hwnd = match create_res {
        Ok(h) => h,
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };

    shared.hwnd.store(hwnd.0 as isize, Ordering::Release);
    WIDGET_STATE.with(|slot| {
        *slot.borrow_mut() = Some(ThreadWindowState {
            shared: shared.clone(),
            current_slot: None,
            current_scale: 1.0,
            rendered_slots: Vec::new(),
            hovered_screenshot: false,
            tracking_mouse: false,
            visible: false,
            timer_active: false,
            light_taskbar: is_taskbar_light_theme(),
        });
    });

    let _ = ready_tx.send(Ok(tid));

    refresh_layout_and_paint(hwnd);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    shared.hwnd.store(0, Ordering::Release);
    let _ = KillTimer(Some(hwnd), LAYOUT_TIMER_ID);
    let _ = DestroyWindow(hwnd);
    WIDGET_STATE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

unsafe extern "system" fn widget_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_WIDGET_REFRESH => {
            refresh_layout_and_paint(hwnd);
            LRESULT(0)
        }
        WM_WIDGET_TELEMETRY => {
            repaint_if_visible(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == LAYOUT_TIMER_ID => {
            refresh_layout_and_paint(hwnd);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.light_taskbar = is_taskbar_light_theme();
                }
            });
            refresh_layout_and_paint(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut need_repaint = false;
            let mut over_screenshot = false;
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    if !state.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        state.tracking_mouse = true;
                    }
                    over_screenshot = hit_screenshot_slot(&state.rendered_slots, x, y);
                    if state.hovered_screenshot != over_screenshot {
                        state.hovered_screenshot = over_screenshot;
                        need_repaint = true;
                    }
                }
            });
            if let Ok(cursor) = LoadCursorW(None, if over_screenshot { IDC_HAND } else { IDC_ARROW })
            {
                SetCursor(Some(cursor));
            }
            if need_repaint {
                repaint_if_visible(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let mut need_repaint = false;
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.tracking_mouse = false;
                    if state.hovered_screenshot {
                        state.hovered_screenshot = false;
                        need_repaint = true;
                    }
                }
            });
            if need_repaint {
                repaint_if_visible(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow().as_ref() {
                    if hit_screenshot_slot(&state.rendered_slots, x, y) {
                        state.shared.events.send(AppEvent::TaskbarWidgetScreenshot);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow().as_ref() {
                    if !hit_screenshot_slot(&state.rendered_slots, x, y) {
                        state.shared.events.send(AppEvent::TrayToggleMainWindow);
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                WIDGET_STATE.with(|slot| {
                    if let Some(state) = slot.borrow().as_ref() {
                        state.shared.events.send(AppEvent::TrayMenuRequested {
                            screen_x: pt.x,
                            screen_y: pt.y,
                        });
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn hit_screenshot_slot(slots: &[RenderedItemSlot], x: i32, y: i32) -> bool {
    slots.iter().any(|slot| {
        slot.kind == WidgetItemKind::ScreenshotAction
            && x >= slot.left
            && x <= slot.right
            && y >= slot.top
            && y <= slot.bottom
    })
}

unsafe fn refresh_layout_and_paint(hwnd: HWND) {
    WIDGET_STATE.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };

        let spec = state
            .shared
            .spec
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        if !spec.enabled {
            hide_widget(hwnd, state);
            if state.timer_active {
                let _ = KillTimer(Some(hwnd), LAYOUT_TIMER_ID);
                state.timer_active = false;
            }
            return;
        }

        if !state.timer_active {
            SetTimer(Some(hwnd), LAYOUT_TIMER_ID, LAYOUT_POLL_MS, None);
            state.timer_active = true;
        }

        state.light_taskbar = is_taskbar_light_theme();

        let preferred_w = estimate_preferred_width(&spec.items);
        let minimum_w = estimate_minimum_width(&spec.items);
        if preferred_w <= 0.0 || is_fullscreen_active() {
            hide_widget(hwnd, state);
            return;
        }

        let Some((taskbar_hwnd, taskbar_rect)) = find_visible_taskbar() else {
            hide_widget(hwnd, state);
            return;
        };
        if is_foreground_covering_monitor(taskbar_hwnd) {
            hide_widget(hwnd, state);
            return;
        }

        let Some(tray_rect) = find_child_rect(taskbar_hwnd, "TrayNotifyWnd") else {
            hide_widget(hwnd, state);
            return;
        };
        let task_list_rect = find_child_rect(taskbar_hwnd, "MSTaskListWClass");
        let scale = monitor_scale_for_hwnd(taskbar_hwnd);
        let alignment = read_taskbar_alignment();

        let SafeSlotProbe::Ready(target) = calculate_safe_slot(
            taskbar_rect,
            tray_rect,
            task_list_rect,
            alignment,
            scale,
            preferred_w,
            minimum_w,
        ) else {
            hide_widget(hwnd, state);
            return;
        };

        let geometry_changed = state.current_slot != Some(target)
            || (state.current_scale - scale).abs() > 0.01
            || !state.visible;

        state.current_slot = Some(target);
        state.current_scale = scale;
        state.rendered_slots =
            layout_item_slots(&spec.items, target.width_px, target.height_px, scale);

        let telemetry = state
            .shared
            .telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or(TelemetryPoint {
                timestamp_ms: 0,
                cpu_percent: 0.0,
                mem_used_mb: 0,
                mem_total_mb: 0,
                gpu_percent: None,
                net_rx_bytes_per_sec: 0,
                net_tx_bytes_per_sec: 0,
            });

        render_layered_widget(
            hwnd,
            target,
            scale,
            &state.rendered_slots,
            &telemetry,
            state.light_taskbar,
            state.hovered_screenshot,
        );

        if geometry_changed {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                target.screen_rect[0],
                target.screen_rect[1],
                target.width_px,
                target.height_px,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            state.visible = true;
        }
    });
}

unsafe fn repaint_if_visible(hwnd: HWND) {
    WIDGET_STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return;
        };
        if !state.visible {
            return;
        }
        let Some(target) = state.current_slot else {
            return;
        };
        let telemetry = state
            .shared
            .telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or(TelemetryPoint {
                timestamp_ms: 0,
                cpu_percent: 0.0,
                mem_used_mb: 0,
                mem_total_mb: 0,
                gpu_percent: None,
                net_rx_bytes_per_sec: 0,
                net_tx_bytes_per_sec: 0,
            });
        render_layered_widget(
            hwnd,
            target,
            state.current_scale,
            &state.rendered_slots,
            &telemetry,
            state.light_taskbar,
            state.hovered_screenshot,
        );
    });
}

unsafe fn hide_widget(hwnd: HWND, state: &mut ThreadWindowState) {
    if state.visible {
        let _ = ShowWindow(hwnd, SW_HIDE);
        state.visible = false;
    }
    state.current_slot = None;
    state.rendered_slots.clear();
    state.hovered_screenshot = false;
}

// ============================================================================
// Taskbar / Fullscreen / Theme / DPI Probing
// ============================================================================

unsafe fn find_visible_taskbar() -> Option<(HWND, [i32; 4])> {
    let hwnd = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
    if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() {
        return None;
    }
    let rect = window_rect(hwnd)?;
    Some((hwnd, rect))
}

unsafe fn window_rect(hwnd: HWND) -> Option<[i32; 4]> {
    let mut rc = RECT::default();
    GetWindowRect(hwnd, &mut rc).ok()?;
    (rc.right > rc.left && rc.bottom > rc.top).then_some([rc.left, rc.top, rc.right, rc.bottom])
}

struct ChildSearch {
    target_class: Vec<u16>,
    found: Option<HWND>,
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut ChildSearch);
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf);
    if len > 0 && buf[..len as usize] == search.target_class[..] {
        search.found = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

unsafe fn find_child_rect(parent: HWND, class_name: &str) -> Option<[i32; 4]> {
    let mut search = ChildSearch {
        target_class: OsStr::new(class_name).encode_wide().collect(),
        found: None,
    };
    let _ = EnumChildWindows(
        Some(parent),
        Some(enum_child_proc),
        LPARAM((&mut search as *mut ChildSearch) as isize),
    );
    search.found.and_then(|h| window_rect(h))
}

unsafe fn monitor_scale_for_hwnd(hwnd: HWND) -> f64 {
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0 {
        (dpi_x as f64 / 96.0).clamp(1.0, 4.0)
    } else {
        1.0
    }
}

unsafe fn is_fullscreen_active() -> bool {
    matches!(
        SHQueryUserNotificationState(),
        Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    )
}

unsafe fn is_foreground_covering_monitor(taskbar_hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() || fg == taskbar_hwnd {
        return false;
    }
    // Ignore desktop shell windows (Progman / WorkerW) which match monitor size.
    let mut cls = [0u16; 64];
    let len = GetClassNameW(fg, &mut cls);
    if len > 0 {
        let name = String::from_utf16_lossy(&cls[..len as usize]);
        if matches!(
            name.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
    }
    let Some(fg_rect) = window_rect(fg) else {
        return false;
    };
    let monitor = MonitorFromWindow(taskbar_hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return false;
    }
    let m = info.rcMonitor;
    fg_rect[0] <= m.left
        && fg_rect[1] <= m.top
        && fg_rect[2] >= m.right
        && fg_rect[3] >= m.bottom
}

unsafe fn read_hkcu_dword(subkey: PCWSTR, value_name: PCWSTR) -> Option<u32> {
    let mut hkey = HKEY::default();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, Some(0), KEY_READ, &mut hkey).is_err() {
        return None;
    }
    let mut data: u32 = 0;
    let mut data_len = std::mem::size_of::<u32>() as u32;
    let mut value_type = REG_VALUE_TYPE::default();
    let res = RegQueryValueExW(
        hkey,
        value_name,
        None,
        Some(&mut value_type),
        Some(&mut data as *mut u32 as *mut u8),
        Some(&mut data_len),
    );
    let _ = RegCloseKey(hkey);
    if res.is_ok() && value_type == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

/// Returns `true` when Windows taskbar uses Light theme (`SystemUsesLightTheme == 1`).
unsafe fn is_taskbar_light_theme() -> bool {
    read_hkcu_dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("SystemUsesLightTheme"),
    ) == Some(1)
}

unsafe fn read_taskbar_alignment() -> TaskbarAlignment {
    match read_hkcu_dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
        w!("TaskbarAl"),
    ) {
        Some(0) => TaskbarAlignment::Left,
        _ => TaskbarAlignment::Center,
    }
}

// ============================================================================
// Per-Pixel Alpha Layered Rendering (Premultiplied BGRA32 DIB)
// ============================================================================

#[derive(Clone, Copy)]
struct WidgetPalette {
    text: [u8; 3],
    muted: [u8; 3],
    up_accent: [u8; 3],
    down_accent: [u8; 3],
    warn: [u8; 3],
    danger: [u8; 3],
    hover_bg: [u8; 4],
    icon: [u8; 3],
}

fn widget_palette(light_taskbar: bool) -> WidgetPalette {
    if light_taskbar {
        WidgetPalette {
            text: [0x1A, 0x1F, 0x29],
            muted: [0x4B, 0x55, 0x63],
            up_accent: [0x0D, 0x6E, 0xFD],
            down_accent: [0x0F, 0x76, 0x6E],
            warn: [0xB4, 0x53, 0x09],
            danger: [0xC8, 0x1E, 0x1E],
            hover_bg: [0x00, 0x00, 0x00, 0x1F],
            icon: [0x1F, 0x29, 0x37],
        }
    } else {
        WidgetPalette {
            text: [0xF3, 0xF6, 0xFA],
            muted: [0xB8, 0xC2, 0xCC],
            up_accent: [0x7D, 0xD3, 0xFC],
            down_accent: [0x6E, 0xE7, 0xB7],
            warn: [0xFB, 0xBF, 0x24],
            danger: [0xF8, 0x71, 0x71],
            hover_bg: [0xFF, 0xFF, 0xFF, 0x26],
            icon: [0xF3, 0xF6, 0xFA],
        }
    }
}

fn percent_color(pct: f32, pal: WidgetPalette) -> [u8; 3] {
    if pct >= 85.0 {
        pal.danger
    } else if pct >= 65.0 {
        pal.warn
    } else {
        pal.text
    }
}

/// Premultiplied BGRA pixel blend (`src` is non-premultiplied RGBA).
fn blend_pixel(dst: &mut [u8], width: usize, height: usize, x: i32, y: i32, rgba: [u8; 4]) {
    if x < 0 || y < 0 || x as usize >= width || y as usize >= height || rgba[3] == 0 {
        return;
    }
    let idx = (y as usize * width + x as usize) * 4;
    let sa = rgba[3] as u32;
    let inv = 255 - sa;
    let sr = (rgba[0] as u32 * sa + 127) / 255;
    let sg = (rgba[1] as u32 * sa + 127) / 255;
    let sb = (rgba[2] as u32 * sa + 127) / 255;

    let db = dst[idx] as u32;
    let dg = dst[idx + 1] as u32;
    let dr = dst[idx + 2] as u32;
    let da = dst[idx + 3] as u32;

    dst[idx] = (sb + (db * inv + 127) / 255).min(255) as u8;
    dst[idx + 1] = (sg + (dg * inv + 127) / 255).min(255) as u8;
    dst[idx + 2] = (sr + (dr * inv + 127) / 255).min(255) as u8;
    dst[idx + 3] = (sa + (da * inv + 127) / 255).min(255) as u8;
}

fn fill_rounded_rect(
    dst: &mut [u8],
    width: usize,
    height: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radius: f32,
    rgba: [u8; 4],
) {
    let r = radius.max(0.0);
    let x0 = left.max(0);
    let y0 = top.max(0);
    let x1 = right.min(width as i32);
    let y1 = bottom.min(height as i32);
    for y in y0..y1 {
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = if fx < left as f32 + r {
                (left as f32 + r) - fx
            } else if fx > right as f32 - r {
                fx - (right as f32 - r)
            } else {
                0.0
            };
            let dy = if fy < top as f32 + r {
                (top as f32 + r) - fy
            } else if fy > bottom as f32 - r {
                fy - (bottom as f32 - r)
            } else {
                0.0
            };
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = if r <= 0.0 || dist <= r - 0.5 {
                1.0
            } else if dist >= r + 0.5 {
                0.0
            } else {
                (r + 0.5 - dist).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                let a = ((rgba[3] as f32) * cov).round() as u8;
                blend_pixel(dst, width, height, x, y, [rgba[0], rgba[1], rgba[2], a]);
            }
        }
    }
}

fn draw_screenshot_icon(
    dst: &mut [u8],
    width: usize,
    height: usize,
    slot: RenderedItemSlot,
    scale: f64,
    rgb: [u8; 3],
) {
    let cx = (slot.left + slot.right) / 2;
    let cy = (slot.top + slot.bottom) / 2;
    let half = (7.0 * scale).round() as i32;
    let arm = (4.0 * scale).round().max(2.0) as i32;
    let stroke = (1.6 * scale).round().max(1.0) as i32;
    let rgba = [rgb[0], rgb[1], rgb[2], 245];

    let x0 = cx - half;
    let y0 = cy - half;
    let x1 = cx + half;
    let y1 = cy + half;

    let mut fill_box = |l: i32, t: i32, r: i32, b: i32| {
        for py in t..b {
            for px in l..r {
                blend_pixel(dst, width, height, px, py, rgba);
            }
        }
    };

    // 4 crisp viewfinder corners
    fill_box(x0, y0, x0 + arm, y0 + stroke);
    fill_box(x0, y0, x0 + stroke, y0 + arm);

    fill_box(x1 - arm, y0, x1, y0 + stroke);
    fill_box(x1 - stroke, y0, x1, y0 + arm);

    fill_box(x0, y1 - stroke, x0 + arm, y1);
    fill_box(x0, y1 - arm, x0 + stroke, y1);

    fill_box(x1 - arm, y1 - stroke, x1, y1);
    fill_box(x1 - stroke, y1 - arm, x1, y1);

    // Center capture crosshair dot
    let dot = (2.0 * scale).round().max(2.0) as i32;
    let d0 = dot / 2;
    fill_box(cx - d0, cy - d0, cx - d0 + dot, cy - d0 + dot);
}

/// Render crisp grayscale-antialiased text into `dst` (premultiplied BGRA) by rasterizing
/// white-on-black into a scratch DIB and using luminance as exact alpha coverage.
unsafe fn draw_alpha_text(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    rect: RECT,
    text: &str,
    font_px: i32,
    weight: i32,
    rgb: [u8; 3],
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let w = (rect.right - rect.left).max(0) as usize;
    let h = (rect.bottom - rect.top).max(0) as usize;
    if w == 0 || h == 0 || text.is_empty() {
        return;
    }

    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(dc);
        return;
    };
    if bits.is_null() {
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        return;
    }
    let old_bmp = SelectObject(dc, HGDIOBJ(bmp.0));

    // Clear scratch buffer to pure black (0 coverage)
    let scratch = std::slice::from_raw_parts_mut(bits as *mut u8, w * h * 4);
    scratch.fill(0);

    let face: Vec<u16> = OsStr::new("Consolas")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let font = CreateFontW(
        -font_px.max(9),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_TT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        (FIXED_PITCH.0 | FF_MODERN.0) as u32,
        PCWSTR(face.as_ptr()),
    );
    let old_font = SelectObject(dc, HGDIOBJ(font.0));
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(0x00FF_FFFF));

    let mut wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
    let mut local_rc = RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    let _ = DrawTextW(dc, &mut wide, &mut local_rc, flags | DT_NOPREFIX);

    for py in 0..h {
        let ty = rect.top + py as i32;
        if ty < 0 || ty as usize >= dst_h {
            continue;
        }
        for px in 0..w {
            let tx = rect.left + px as i32;
            if tx < 0 || tx as usize >= dst_w {
                continue;
            }
            let sidx = (py * w + px) * 4;
            let cov = scratch[sidx].max(scratch[sidx + 1]).max(scratch[sidx + 2]);
            if cov > 0 {
                blend_pixel(dst, dst_w, dst_h, tx, ty, [rgb[0], rgb[1], rgb[2], cov]);
            }
        }
    }

    SelectObject(dc, old_font);
    SelectObject(dc, old_bmp);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(bmp.0));
    let _ = DeleteDC(dc);
}

unsafe fn render_layered_widget(
    hwnd: HWND,
    target: SafeSlotTarget,
    scale: f64,
    slots: &[RenderedItemSlot],
    telemetry: &TelemetryPoint,
    light_taskbar: bool,
    hovered_screenshot: bool,
) {
    let w = target.width_px.max(1) as usize;
    let h = target.height_px.max(1) as usize;

    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(Some(screen_dc));
    if mem_dc.is_invalid() {
        let _ = ReleaseDC(None, screen_dc);
        return;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let Ok(bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        return;
    };
    if bits.is_null() {
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        return;
    }
    let old_bmp = SelectObject(mem_dc, HGDIOBJ(bmp.0));

    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, w * h * 4);
    pixels.fill(0);
    // Near-invisible alpha (1/255) ensures clicks & right-clicks hit the widget cleanly
    // while keeping the taskbar Mica/Acrylic surface completely transparent underneath.
    for chunk in pixels.chunks_exact_mut(4) {
        chunk[3] = 1;
    }

    let pal = widget_palette(light_taskbar);
    let net_font_px = (11.0 * scale).round() as i32;
    let metric_font_px = (12.0 * scale).round() as i32;

    for &slot in slots {
        match slot.kind {
            WidgetItemKind::Network => {
                let mid = (slot.top + slot.bottom) / 2;
                let up_rc = RECT {
                    left: slot.left,
                    top: slot.top + (2.0 * scale).round() as i32,
                    right: slot.right,
                    bottom: mid,
                };
                let down_rc = RECT {
                    left: slot.left,
                    top: mid,
                    right: slot.right,
                    bottom: slot.bottom - (2.0 * scale).round() as i32,
                };
                let up_text = format!("↑{}", format_compact_speed(telemetry.net_tx_bytes_per_sec));
                let down_text =
                    format!("↓{}", format_compact_speed(telemetry.net_rx_bytes_per_sec));
                draw_alpha_text(
                    pixels,
                    w,
                    h,
                    up_rc,
                    &up_text,
                    net_font_px,
                    FW_MEDIUM.0 as i32,
                    pal.up_accent,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
                draw_alpha_text(
                    pixels,
                    w,
                    h,
                    down_rc,
                    &down_text,
                    net_font_px,
                    FW_MEDIUM.0 as i32,
                    pal.down_accent,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
            }
            WidgetItemKind::Cpu => {
                let text = format_cpu_percent(telemetry);
                let color = percent_color(telemetry.cpu_percent, pal);
                draw_alpha_text(
                    pixels,
                    w,
                    h,
                    RECT {
                        left: slot.left,
                        top: slot.top,
                        right: slot.right,
                        bottom: slot.bottom,
                    },
                    &text,
                    metric_font_px,
                    FW_SEMIBOLD.0 as i32,
                    color,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            WidgetItemKind::Memory => {
                let text = format_memory_percent(telemetry);
                let pct = if telemetry.mem_total_mb > 0 {
                    (telemetry.mem_used_mb as f32 / telemetry.mem_total_mb as f32) * 100.0
                } else {
                    0.0
                };
                let color = percent_color(pct, pal);
                draw_alpha_text(
                    pixels,
                    w,
                    h,
                    RECT {
                        left: slot.left,
                        top: slot.top,
                        right: slot.right,
                        bottom: slot.bottom,
                    },
                    &text,
                    metric_font_px,
                    FW_SEMIBOLD.0 as i32,
                    color,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            WidgetItemKind::Gpu => {
                let text = format_gpu_percent(telemetry);
                let color = match telemetry.gpu_percent {
                    Some(v) => percent_color(v, pal),
                    None => pal.muted,
                };
                draw_alpha_text(
                    pixels,
                    w,
                    h,
                    RECT {
                        left: slot.left,
                        top: slot.top,
                        right: slot.right,
                        bottom: slot.bottom,
                    },
                    &text,
                    metric_font_px,
                    FW_SEMIBOLD.0 as i32,
                    color,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            WidgetItemKind::ScreenshotAction => {
                if hovered_screenshot {
                    let inset_y = ((slot.bottom - slot.top) - (26.0 * scale).round() as i32)
                        .max(0)
                        / 2;
                    fill_rounded_rect(
                        pixels,
                        w,
                        h,
                        slot.left,
                        slot.top + inset_y,
                        slot.right,
                        slot.bottom - inset_y,
                        (5.0 * scale) as f32,
                        pal.hover_bg,
                    );
                }
                draw_screenshot_icon(pixels, w, h, slot, scale, pal.icon);
            }
        }
    }

    let dst_pt = POINT {
        x: target.screen_rect[0],
        y: target.screen_rect[1],
    };
    let size = SIZE {
        cx: w as i32,
        cy: h as i32,
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        Some(screen_dc),
        Some(&dst_pt),
        Some(&size),
        Some(mem_dc),
        Some(&src_pt),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );

    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(HGDIOBJ(bmp.0));
    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
}
