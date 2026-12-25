//! Native Win32 taskbar widget window (zero WebView2 / zero GPUI dependency).
//!
//! Embeds a per-pixel alpha layered child window (`WS_CHILD | WS_EX_LAYERED | WS_EX_TRANSPARENT`)
//! directly inside `Shell_TrayWnd` via `SetParent` so its Z-order is natively bound to the
//! Windows taskbar (never disappears behind the taskbar on clicks, and never floats above
//! fullscreen videos/images/games). Automatically re-attaches on Explorer restarts
//! (`TaskbarCreated`) and falls back safely if `SetParent` is unavailable.

pub mod layout;

use crate::events::{AppEvent, EventBus, TelemetryPoint};
use crate::window_style::{hide_window_instant, uncloak_window};
use layout::{
    RenderedGroupSlot, SafeSlotProbe, SafeSlotTarget, TaskbarAlignment, TaskbarWidgetSpec,
    WidgetBottomVisual, WidgetItemKind, calculate_safe_slot, compute_double_row_vertical_layout,
    estimate_minimum_width, estimate_preferred_width, format_item_value, is_true_fullscreen_window,
    layout_group_slots,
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
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_BOLD, FW_EXTRABOLD, FW_LIGHT, FW_MEDIUM,
    FW_NORMAL, GetDC, GetMonitorInfoW, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, OUT_TT_PRECIS, ReleaseDC, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, VARIABLE_PITCH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, FindWindowW,
    GW_HWNDPREV, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetParent, GetWindow, GetWindowLongW, GetWindowRect, HWND_TOP, HWND_TOPMOST, IDC_ARROW,
    IsWindow, IsWindowVisible, KillTimer, LoadCursorW, MA_NOACTIVATE, MSG, PostMessageW,
    PostThreadMessageW, RegisterClassW, RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetParent, SetTimer,
    SetWindowLongW, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_LBUTTONDBLCLK, WM_MOUSEACTIVATE, WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, HRESULT, PCWSTR, w};

const WM_WIDGET_REFRESH: u32 = WM_APP + 101;
const WM_WIDGET_TELEMETRY: u32 = WM_APP + 102;
const WM_WIDGET_REASSERT: u32 = WM_APP + 103;

const LAYOUT_TIMER_ID: usize = 1;
const LAYOUT_POLL_MS: u32 = 1200;
const REASSERT_TIMER_ID: usize = 2;
const REASSERT_DEBOUNCE_MS: u32 = 80;

/// 抗锯齿单色 Alpha 蒙版（由调用方按当前 DPI 从 `gpui-kit` Lucide SVG 光栅化生成）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonochromeGlyphMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// 8 项监控图标（区分单行大尺寸与双行紧凑尺寸）。
#[derive(Debug, Clone, Default)]
pub struct TaskbarWidgetIconMasks {
    pub upload: Option<MonochromeGlyphMask>,
    pub download: Option<MonochromeGlyphMask>,
    pub cpu: Option<MonochromeGlyphMask>,
    pub memory: Option<MonochromeGlyphMask>,
    pub gpu: Option<MonochromeGlyphMask>,
    pub vram: Option<MonochromeGlyphMask>,
    pub disk_read: Option<MonochromeGlyphMask>,
    pub disk_write: Option<MonochromeGlyphMask>,
}

impl TaskbarWidgetIconMasks {
    pub fn get(&self, kind: WidgetItemKind) -> Option<&MonochromeGlyphMask> {
        match kind {
            WidgetItemKind::Upload => self.upload.as_ref(),
            WidgetItemKind::Download => self.download.as_ref(),
            WidgetItemKind::Cpu => self.cpu.as_ref(),
            WidgetItemKind::Memory => self.memory.as_ref(),
            WidgetItemKind::Gpu => self.gpu.as_ref(),
            WidgetItemKind::Vram => self.vram.as_ref(),
            WidgetItemKind::DiskRead => self.disk_read.as_ref(),
            WidgetItemKind::DiskWrite => self.disk_write.as_ref(),
        }
    }
}

/// 任务栏挂件单行与双行两套高清单色图标集合。
#[derive(Debug, Clone, Default)]
pub struct TaskbarWidgetIconSet {
    pub single_row: TaskbarWidgetIconMasks,
    pub double_row: TaskbarWidgetIconMasks,
}

impl TaskbarWidgetIconSet {
    pub fn get(&self, kind: WidgetItemKind, is_double_row: bool) -> Option<&MonochromeGlyphMask> {
        if is_double_row {
            self.double_row.get(kind)
        } else {
            self.single_row.get(kind)
        }
    }
}

/// 按当前显示器 DPI 缩放比动态生成高清抗锯齿单色图标蒙版的回调。
pub type TaskbarWidgetIconProvider = Arc<dyn Fn(f64) -> TaskbarWidgetIconSet + Send + Sync>;

#[derive(Clone)]
struct SharedWidgetState {
    spec: Arc<Mutex<TaskbarWidgetSpec>>,
    telemetry: Arc<Mutex<TelemetryPoint>>,
    enabled: Arc<AtomicBool>,
    capture_suspended: Arc<AtomicBool>,
    hwnd: Arc<AtomicIsize>,
    icon_provider: TaskbarWidgetIconProvider,
    events: EventBus,
}

impl SharedWidgetState {
    fn should_accept_telemetry_redraw(&self) -> bool {
        self.enabled.load(Ordering::Acquire) && !self.capture_suspended.load(Ordering::Acquire)
    }
}

const SPARKLINE_SAMPLES: usize = 18;

#[derive(Clone, Debug)]
struct SparklineHistory {
    series: [[f32; SPARKLINE_SAMPLES]; 8],
}

impl Default for SparklineHistory {
    fn default() -> Self {
        Self {
            series: [[0.0; SPARKLINE_SAMPLES]; 8],
        }
    }
}

impl SparklineHistory {
    fn push_telemetry(&mut self, point: &TelemetryPoint, spec: &TaskbarWidgetSpec) {
        for &kind in WidgetItemKind::ALL {
            let (_, pct_opt, _) = format_item_value(kind, point, spec);
            let ratio = pct_opt.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
            let row = &mut self.series[kind.slot_index()];
            row.copy_within(1..SPARKLINE_SAMPLES, 0);
            row[SPARKLINE_SAMPLES - 1] = ratio;
        }
    }

    fn samples(&self, kind: WidgetItemKind) -> &[f32; SPARKLINE_SAMPLES] {
        &self.series[kind.slot_index()]
    }
}

struct ThreadWindowState {
    shared: SharedWidgetState,
    current_slot: Option<SafeSlotTarget>,
    current_draw_origin: [i32; 2],
    attached_taskbar: isize,
    embedded_in_taskbar: bool,
    current_scale: f64,
    icons_scale: f64,
    icons: TaskbarWidgetIconSet,
    sparklines: SparklineHistory,
    rendered_groups: Vec<RenderedGroupSlot>,
    visible: bool,
    last_reason: String,
    last_layout_signature: String,
    timer_active: bool,
    light_taskbar: bool,
}

thread_local! {
    static WIDGET_STATE: RefCell<Option<ThreadWindowState>> = const { RefCell::new(None) };
    static HOOK_TARGET_HWND: RefCell<isize> = const { RefCell::new(0) };
    static TASKBAR_CREATED_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Handle to the running native Win32 taskbar widget thread.
pub struct TaskbarWidgetService {
    shared: SharedWidgetState,
    tid: u32,
    thread: Option<JoinHandle<()>>,
}

impl TaskbarWidgetService {
    pub fn start(
        initial_spec: TaskbarWidgetSpec,
        events: EventBus,
        icon_provider: TaskbarWidgetIconProvider,
    ) -> Result<Self, String> {
        let initial_enabled = initial_spec.enabled;
        let shared = SharedWidgetState {
            spec: Arc::new(Mutex::new(initial_spec)),
            telemetry: Arc::new(Mutex::new(TelemetryPoint::default())),
            enabled: Arc::new(AtomicBool::new(initial_enabled)),
            capture_suspended: Arc::new(AtomicBool::new(false)),
            hwnd: Arc::new(AtomicIsize::new(0)),
            icon_provider,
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

    pub fn update_telemetry(&self, point: TelemetryPoint) {
        if let Ok(mut guard) = self.shared.telemetry.lock() {
            *guard = point;
        }
        if !self.shared.should_accept_telemetry_redraw() {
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

    pub fn set_capture_suspended(&self, suspended: bool) {
        self.shared
            .capture_suspended
            .store(suspended, Ordering::Release);
        let raw = self.shared.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            if suspended {
                let _ = hide_window_instant(raw);
            } else {
                let _ = uncloak_window(raw);
            }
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

    pub fn is_capture_suspended(&self) -> bool {
        self.shared.capture_suspended.load(Ordering::Acquire)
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

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event == EVENT_OBJECT_LOCATIONCHANGE && id_object != 0 {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE && !is_shell_tray_hwnd(hwnd) {
        return;
    }
    HOOK_TARGET_HWND.with(|slot| {
        let raw = *slot.borrow();
        if raw != 0 {
            let _ = PostMessageW(
                Some(HWND(raw as *mut _)),
                WM_WIDGET_REASSERT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

unsafe fn is_shell_tray_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut cls = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut cls);
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&cls[..len as usize]);
    name == "Shell_TrayWnd"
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
            style: CS_DBLCLKS,
            ..Default::default()
        };
        if RegisterClassW(&wnd_class) == 0
            && windows::core::Error::from_thread().code()
                != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS.0)
        {
            return Err("注册任务栏挂件窗口类失败".into());
        }

        let ex_style =
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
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

    let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
    TASKBAR_CREATED_MSG.with(|c| c.set(taskbar_created_msg));
    shared.hwnd.store(hwnd.0 as isize, Ordering::Release);
    HOOK_TARGET_HWND.with(|slot| *slot.borrow_mut() = hwnd.0 as isize);

    WIDGET_STATE.with(|slot| {
        *slot.borrow_mut() = Some(ThreadWindowState {
            shared: shared.clone(),
            current_slot: None,
            current_draw_origin: [0, 0],
            attached_taskbar: 0,
            embedded_in_taskbar: false,
            current_scale: 1.0,
            icons_scale: 0.0,
            icons: TaskbarWidgetIconSet::default(),
            sparklines: SparklineHistory::default(),
            rendered_groups: Vec::new(),
            visible: false,
            last_reason: String::new(),
            last_layout_signature: String::new(),
            timer_active: false,
            light_taskbar: is_taskbar_light_theme(),
        });
    });

    // 挂载轻量事件钩子：前台切换 / 最小化恢复 / 任务栏位置变化时防抖即时保活 Z-Order。
    let hook_fg = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(win_event_proc),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );
    let hook_min = SetWinEventHook(
        EVENT_SYSTEM_MINIMIZEEND,
        EVENT_SYSTEM_MINIMIZEEND,
        None,
        Some(win_event_proc),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );
    let hook_loc = SetWinEventHook(
        EVENT_OBJECT_LOCATIONCHANGE,
        EVENT_OBJECT_LOCATIONCHANGE,
        None,
        Some(win_event_proc),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );

    let _ = ready_tx.send(Ok(tid));

    refresh_layout_and_paint(hwnd, true);

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if !hook_fg.is_invalid() {
        let _ = UnhookWinEvent(hook_fg);
    }
    if !hook_min.is_invalid() {
        let _ = UnhookWinEvent(hook_min);
    }
    if !hook_loc.is_invalid() {
        let _ = UnhookWinEvent(hook_loc);
    }

    HOOK_TARGET_HWND.with(|slot| *slot.borrow_mut() = 0);
    shared.hwnd.store(0, Ordering::Release);
    let _ = KillTimer(Some(hwnd), LAYOUT_TIMER_ID);
    let _ = KillTimer(Some(hwnd), REASSERT_TIMER_ID);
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
    let is_taskbar_created = TASKBAR_CREATED_MSG.with(|c| {
        let m = c.get();
        m != 0 && msg == m
    });
    if is_taskbar_created {
        WIDGET_STATE.with(|slot| {
            if let Some(state) = slot.borrow_mut().as_mut() {
                state.attached_taskbar = 0;
                state.embedded_in_taskbar = false;
            }
        });
        refresh_layout_and_paint(hwnd, true);
        return LRESULT(0);
    }

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_WIDGET_REFRESH | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            refresh_layout_and_paint(hwnd, true);
            LRESULT(0)
        }
        WM_WIDGET_REASSERT => {
            SetTimer(Some(hwnd), REASSERT_TIMER_ID, REASSERT_DEBOUNCE_MS, None);
            LRESULT(0)
        }
        WM_WIDGET_TELEMETRY => {
            on_telemetry_update(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == LAYOUT_TIMER_ID => {
            refresh_layout_and_paint(hwnd, false);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == REASSERT_TIMER_ID => {
            let _ = KillTimer(Some(hwnd), REASSERT_TIMER_ID);
            refresh_layout_and_paint(hwnd, true);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.light_taskbar = is_taskbar_light_theme();
                }
            });
            refresh_layout_and_paint(hwnd, true);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => LRESULT(0),
        WM_RBUTTONUP => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn on_telemetry_update(hwnd: HWND) {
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
        let telemetry = state
            .shared
            .telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        state.sparklines.push_telemetry(&telemetry, &spec);
        if !state.visible || !state.shared.should_accept_telemetry_redraw() {
            return;
        }
        let Some(target) = state.current_slot else {
            return;
        };
        render_layered_widget(
            hwnd,
            state.current_draw_origin,
            target.width_px,
            target.height_px,
            state.current_scale,
            &spec,
            &state.rendered_groups,
            &telemetry,
            state.light_taskbar,
            &state.icons,
            &state.sparklines,
        );
    });
}

fn record_visibility_transition(state: &mut ThreadWindowState, visible: bool, reason: &str) {
    if state.last_reason != reason {
        state.last_reason = reason.to_string();
        state
            .shared
            .events
            .send(AppEvent::TaskbarWidgetVisibilityChanged {
                visible,
                reason: reason.to_string(),
            });
    }
}

enum PostRefreshAction {
    None,
    Hide,
    Show {
        origin: [i32; 2],
        width_px: i32,
        height_px: i32,
        embedded: bool,
        taskbar_hwnd: HWND,
    },
    ReassertZOrder {
        embedded: bool,
        taskbar_hwnd: HWND,
    },
}

/// 将挂件窗口原生挂载为 `Shell_TrayWnd` 的 `WS_CHILD` 子窗口（Z-Order 与任务栏严格绑定，
/// 永不因点击任务栏而消失，也绝不会浮在全屏视频/全屏图片上方）。
unsafe fn try_attach_to_taskbar(hwnd: HWND, taskbar_hwnd: HWND) -> bool {
    if taskbar_hwnd.0.is_null() || !IsWindow(Some(taskbar_hwnd)).as_bool() {
        return false;
    }
    if GetParent(hwnd).ok() == Some(taskbar_hwnd) {
        return true;
    }
    let cur_style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let new_style = (cur_style & !WS_POPUP.0) | WS_CHILD.0;
    SetWindowLongW(hwnd, GWL_STYLE, new_style as i32);

    let cur_ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let new_ex = (cur_ex & !WS_EX_TOPMOST.0)
        | WS_EX_LAYERED.0
        | WS_EX_TRANSPARENT.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TOOLWINDOW.0;
    SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);

    if SetParent(hwnd, Some(taskbar_hwnd)).is_err() {
        // 挂载失败时恢复独立浮窗样式以便走安全降级路径
        let restore_style = (cur_style & !WS_CHILD.0) | WS_POPUP.0;
        SetWindowLongW(hwnd, GWL_STYLE, restore_style as i32);
        return false;
    }
    let ok = GetParent(hwnd).ok() == Some(taskbar_hwnd);
    if ok {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
        );
    }
    ok
}

unsafe fn compute_draw_origin(
    taskbar_hwnd: HWND,
    screen_origin: [i32; 2],
    embedded: bool,
) -> [i32; 2] {
    if !embedded {
        return screen_origin;
    }
    let mut pt = POINT {
        x: screen_origin[0],
        y: screen_origin[1],
    };
    if ScreenToClient(taskbar_hwnd, &mut pt).as_bool() {
        [pt.x, pt.y]
    } else {
        // ScreenToClient 极少数失败时用任务栏外框做相对换算
        if let Some(tb) = window_rect(taskbar_hwnd) {
            [screen_origin[0] - tb[0], screen_origin[1] - tb[1]]
        } else {
            screen_origin
        }
    }
}

unsafe fn refresh_layout_and_paint(hwnd: HWND, force_topmost: bool) {
    // Phase 0：在无 RefCell 借用下检测并维护与 Shell_TrayWnd 的原生父子挂载关系，
    // 防止 SetParent / SetWindowLongW 同步触发 WndProc 造成 RefCell 重入。
    let taskbar_probe = find_visible_taskbar();
    if let Some((tb_hwnd, _)) = taskbar_probe {
        let need_attach = WIDGET_STATE.with(|slot| {
            let borrow = slot.borrow();
            let Some(state) = borrow.as_ref() else {
                return false;
            };
            let enabled = state.shared.enabled.load(Ordering::Acquire)
                && !state.shared.capture_suspended.load(Ordering::Acquire);
            enabled
                && (!state.embedded_in_taskbar
                    || state.attached_taskbar != tb_hwnd.0 as isize
                    || GetParent(hwnd).ok() != Some(tb_hwnd))
        });
        if need_attach {
            let attached = try_attach_to_taskbar(hwnd, tb_hwnd);
            WIDGET_STATE.with(|slot| {
                if let Some(state) = slot.borrow_mut().as_mut() {
                    state.embedded_in_taskbar = attached;
                    state.attached_taskbar = if attached { tb_hwnd.0 as isize } else { 0 };
                    // 挂载关系变化后强制刷新位置与层级
                    state.current_slot = None;
                }
            });
        }
    }

    let action = WIDGET_STATE.with(|slot| -> PostRefreshAction {
        let mut borrow = slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return PostRefreshAction::None;
        };

        let spec = state
            .shared
            .spec
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        if state.shared.capture_suspended.load(Ordering::Acquire) {
            let need_hide = hide_widget_state(state, "capture_suspend");
            if state.timer_active {
                let _ = KillTimer(Some(hwnd), LAYOUT_TIMER_ID);
                state.timer_active = false;
            }
            return if need_hide {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        }

        if !spec.enabled {
            let need_hide = hide_widget_state(state, "disabled");
            if state.timer_active {
                let _ = KillTimer(Some(hwnd), LAYOUT_TIMER_ID);
                state.timer_active = false;
            }
            return if need_hide {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        }

        if !state.timer_active {
            SetTimer(Some(hwnd), LAYOUT_TIMER_ID, LAYOUT_POLL_MS, None);
            state.timer_active = true;
        }

        state.light_taskbar = is_taskbar_light_theme();

        let telemetry = state
            .shared
            .telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        let preferred_w = estimate_preferred_width(&spec);
        let minimum_w = estimate_minimum_width(&spec);
        if preferred_w <= 0.0 {
            return if hide_widget_state(state, "disabled") {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        }

        let Some((taskbar_hwnd, taskbar_rect)) = taskbar_probe else {
            return if hide_widget_state(state, "taskbar_hidden") {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        };

        let embedded = state.embedded_in_taskbar
            && state.attached_taskbar == taskbar_hwnd.0 as isize
            && GetParent(hwnd).ok() == Some(taskbar_hwnd);

        // 原生子窗已天然跟随任务栏被全屏应用遮挡，仅在 D3D 独占全屏时暂停渲染省电；
        // 降级浮窗模式下保留完整全屏隐藏检测。
        if is_fullscreen_active() || (!embedded && is_foreground_true_fullscreen(taskbar_hwnd)) {
            return if hide_widget_state(state, "fullscreen") {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        }

        let Some(tray_rect) = find_child_rect(taskbar_hwnd, "TrayNotifyWnd") else {
            return if hide_widget_state(state, "taskbar_hidden") {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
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
            spec.horizontal_offset,
        ) else {
            return if hide_widget_state(state, "insufficient_space") {
                PostRefreshAction::Hide
            } else {
                PostRefreshAction::None
            };
        };

        let draw_origin =
            compute_draw_origin(taskbar_hwnd, [target.screen_rect[0], target.screen_rect[1]], embedded);
        let geometry_changed = state.current_slot != Some(target)
            || state.current_draw_origin != draw_origin
            || (state.current_scale - scale).abs() > 0.01
            || !state.visible
            || force_topmost;

        state.current_slot = Some(target);
        state.current_draw_origin = draw_origin;
        state.current_scale = scale;
        if (state.icons_scale - scale).abs() > 0.01 {
            state.icons = (state.shared.icon_provider)(scale);
            state.icons_scale = scale;
        }
        state.rendered_groups =
            layout_group_slots(&spec, target.width_px, target.height_px, scale);

        let clipped_count = spec.groups.len().saturating_sub(state.rendered_groups.len());
        let layout_sig = format!(
            "safe_width={}px requested_width={}px shown_groups={} clipped_groups={} mode={}",
            target.available_px,
            (preferred_w * scale).ceil() as i32,
            state.rendered_groups.len(),
            clipped_count,
            if embedded { "child" } else { "fallback" }
        );
        if state.last_layout_signature != layout_sig {
            state.last_layout_signature = layout_sig.clone();
            state
                .shared
                .events
                .send(AppEvent::TaskbarWidgetVisibilityChanged {
                    visible: true,
                    reason: layout_sig,
                });
        }

        render_layered_widget(
            hwnd,
            draw_origin,
            target.width_px,
            target.height_px,
            scale,
            &spec,
            &state.rendered_groups,
            &telemetry,
            state.light_taskbar,
            &state.icons,
            &state.sparklines,
        );

        if geometry_changed {
            state.visible = true;
            record_visibility_transition(state, true, "visible");
            PostRefreshAction::Show {
                origin: draw_origin,
                width_px: target.width_px,
                height_px: target.height_px,
                embedded,
                taskbar_hwnd,
            }
        } else {
            PostRefreshAction::ReassertZOrder {
                embedded,
                taskbar_hwnd,
            }
        }
    });

    // 在完全释放 WIDGET_STATE RefCell 借用后再调用 Win32 ShowWindow / SetWindowPos，
    // 彻底杜绝同步 WndProc 重入（WM_WINDOWPOSCHANGED / WM_DPICHANGED）触发 RefCell already mutably borrowed。
    match action {
        PostRefreshAction::None => {}
        PostRefreshAction::Hide => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        PostRefreshAction::Show {
            origin,
            width_px,
            height_px,
            embedded,
            taskbar_hwnd,
        } => {
            let _ = uncloak_window(hwnd.0 as isize);
            let insert_after = if embedded {
                // 仅在 Shell_TrayWnd 内部置顶（盖过 Win11 XAML 背景），绝不高于其他全屏应用窗口
                HWND_TOP
            } else {
                // 降级模式：仅紧贴 Shell_TrayWnd 上方一位，避免盲目抢占全屏视频/图片层级
                GetWindow(taskbar_hwnd, GW_HWNDPREV).unwrap_or(HWND_TOPMOST)
            };
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                origin[0],
                origin[1],
                width_px,
                height_px,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        PostRefreshAction::ReassertZOrder {
            embedded,
            taskbar_hwnd,
        } => {
            if embedded {
                // 若 Win11 任务栏内部 XAML 刷新将其他子窗排到了挂件上方，则无闪烁拉回子窗顶部
                let prev_sibling = GetWindow(hwnd, GW_HWNDPREV).ok();
                if prev_sibling.is_some_and(|h| !h.0.is_null()) {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOP),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            } else {
                let insert_after = GetWindow(taskbar_hwnd, GW_HWNDPREV).unwrap_or(HWND_TOPMOST);
                let _ = SetWindowPos(
                    hwnd,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }
}

unsafe fn hide_widget_state(state: &mut ThreadWindowState, reason: &str) -> bool {
    let was_visible = state.visible;
    state.visible = false;
    state.current_slot = None;
    state.rendered_groups.clear();
    record_visibility_transition(state, false, reason);
    was_visible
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
        Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    )
}

unsafe fn is_foreground_true_fullscreen(taskbar_hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() || fg == taskbar_hwnd {
        return false;
    }
    let mut cls = [0u16; 64];
    let len = GetClassNameW(fg, &mut cls);
    let is_shell = if len > 0 {
        let name = String::from_utf16_lossy(&cls[..len as usize]);
        matches!(
            name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
        )
    } else {
        false
    };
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
    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    let covers_monitor = !is_shell
        && fg_rect[0] <= m.left + 2
        && fg_rect[1] <= m.top + 2
        && fg_rect[2] >= m.right - 2
        && fg_rect[3] >= m.bottom - 2;
    covers_monitor
        || is_true_fullscreen_window(fg_rect, [m.left, m.top, m.right, m.bottom], style, is_shell)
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
    icon: [u8; 3],
    bar_track_alpha: u8,
    bar_fill_alpha: u8,
}

fn widget_palette(light_taskbar: bool) -> WidgetPalette {
    if light_taskbar {
        WidgetPalette {
            text: [0x18, 0x18, 0x1B],
            icon: [0x18, 0x18, 0x1B],
            bar_track_alpha: 0x38, // ~22% 深炭底轨
            bar_fill_alpha: 0xE0,  // 高对比实心填充
        }
    } else {
        WidgetPalette {
            text: [0xF4, 0xF4, 0xF5],
            icon: [0xF4, 0xF4, 0xF5],
            bar_track_alpha: 0x42, // ~26% 柔和白色底轨
            bar_fill_alpha: 0xE6,  // 高对比实心填充
        }
    }
}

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

fn blend_glyph_mask(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    origin_x: i32,
    origin_y: i32,
    mask: &MonochromeGlyphMask,
    rgb: [u8; 3],
    opacity: f32,
) {
    let mw = mask.width as usize;
    let mh = mask.height as usize;
    if mw == 0 || mh == 0 || mask.alpha.len() < mw * mh {
        return;
    }
    let op = opacity.clamp(0.0, 1.0);
    for py in 0..mh {
        let ty = origin_y + py as i32;
        if ty < 0 || ty as usize >= dst_h {
            continue;
        }
        let row = py * mw;
        for px in 0..mw {
            let raw_a = mask.alpha[row + px];
            if raw_a == 0 {
                continue;
            }
            let alpha = ((raw_a as f32) * op).round() as u8;
            if alpha == 0 {
                continue;
            }
            let tx = origin_x + px as i32;
            if tx < 0 || tx as usize >= dst_w {
                continue;
            }
            blend_pixel(dst, dst_w, dst_h, tx, ty, [rgb[0], rgb[1], rgb[2], alpha]);
        }
    }
}

/// 绘制带柔和底色轨道的极细圆角底部进度条（高度约 1.8~2px 按 DPI 缩放，与行内图标保持清晰间距）。
fn draw_bottom_progress_bar(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    left: i32,
    bottom: i32,
    right: i32,
    scale: f64,
    percent: f32,
    pal: WidgetPalette,
) {
    let bar_h = (1.8 * scale).round().max(2.0) as i32;
    let y0 = bottom - bar_h;
    let width = (right - left).max(0);
    if width < 4 {
        return;
    }
    let r = (bar_h as f32) * 0.5;
    fill_rounded_rect(
        dst,
        dst_w,
        dst_h,
        left,
        y0,
        right,
        bottom,
        r,
        [pal.text[0], pal.text[1], pal.text[2], pal.bar_track_alpha],
    );
    let fill_w = ((width as f32) * (percent.clamp(0.0, 100.0) / 100.0)).round() as i32;
    if fill_w >= 2 {
        fill_rounded_rect(
            dst,
            dst_w,
            dst_h,
            left,
            y0,
            (left + fill_w).min(right),
            bottom,
            r,
            [pal.text[0], pal.text[1], pal.text[2], pal.bar_fill_alpha],
        );
    }
}

/// 在右侧区域绘制高对比抗锯齿迷你实时折线图（仅展示 图标 + 迷你折线，无数字干扰，占据整行高度）。
#[allow(clippy::too_many_arguments)]
fn draw_overlay_sparkline(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    scale: f64,
    opacity: f32,
    samples: &[f32; SPARKLINE_SAMPLES],
    pal: WidgetPalette,
) {
    let y0 = (top + (1.0 * scale).round() as i32).max(0);
    let y1 = (bottom - (1.0 * scale).round() as i32).max(y0 + 3);
    let width = (right - left).max(0);
    let chart_h = y1 - y0;
    if width < 8 || chart_h < 4 {
        return;
    }

    // 1. 极淡底基线，静默零速时仍有精致锚点感
    let base_a = ((pal.bar_track_alpha as f32) * 0.75).round() as u8;
    for x in left..right {
        blend_pixel(
            dst,
            dst_w,
            dst_h,
            x,
            y1 - 1,
            [pal.text[0], pal.text[1], pal.text[2], base_a],
        );
    }

    let n = samples.len();
    let span_x = (width - 1).max(1) as f32;
    let span_y = (chart_h - 1).max(1) as f32;
    let sample_y = |x_offset: f32| -> f32 {
        let t = (x_offset / span_x).clamp(0.0, 1.0) * (n - 1) as f32;
        let i0 = (t.floor() as usize).min(n - 1);
        let i1 = (i0 + 1).min(n - 1);
        let frac = t - i0 as f32;
        let v = (samples[i0] * (1.0 - frac) + samples[i1] * frac).clamp(0.0, 1.0);
        (y1 - 1) as f32 - v * span_y
    };

    // 2. 高对比抗锯齿折线 + 柔和渐变面积填充
    let op = opacity.clamp(0.25, 1.0);
    let stroke_half = (0.75 * scale as f32).clamp(0.7, 1.2);
    let line_alpha: f32 = (pal.bar_fill_alpha as f32) * op;
    let fill_top_alpha: f32 = (0x4A as f32) * op;
    for dx in 0..width {
        let x = left + dx;
        let cy = sample_y(dx as f32);
        for y in y0..y1 {
            let fy = y as f32;
            let dist = (fy - cy).abs();
            if dist <= stroke_half + 0.75 {
                let cov = (1.0 - ((dist - stroke_half).max(0.0) / 0.75)).clamp(0.0, 1.0);
                let alpha = (line_alpha * cov).round() as u8;
                blend_pixel(
                    dst,
                    dst_w,
                    dst_h,
                    x,
                    y,
                    [pal.text[0], pal.text[1], pal.text[2], alpha],
                );
            } else if fy > cy {
                let depth = ((fy - cy) / span_y).clamp(0.0, 1.0);
                let fill_a = (fill_top_alpha * (1.0 - depth * 0.65)).round() as u8;
                blend_pixel(
                    dst,
                    dst_w,
                    dst_h,
                    x,
                    y,
                    [pal.text[0], pal.text[1], pal.text[2], fill_a],
                );
            }
        }
    }
}

/// 固定微软雅黑字重映射：解决 Win32 GDI 下微软雅黑中档字重合并问题，确保 300/400/500/600/700 层次清晰。
fn resolve_yahei_gdi_font(font_weight: u16) -> (&'static str, i32, f32) {
    match font_weight {
        0..=349 => ("Microsoft YaHei UI Light", FW_LIGHT.0 as i32, 1.0),
        350..=449 => ("Microsoft YaHei UI", FW_NORMAL.0 as i32, 1.0),
        450..=549 => ("Microsoft YaHei UI", FW_MEDIUM.0 as i32, 0.82),
        550..=649 => ("Microsoft YaHei UI", FW_BOLD.0 as i32, 0.96),
        _ => ("Microsoft YaHei UI", FW_EXTRABOLD.0 as i32, 0.76),
    }
}

unsafe fn draw_alpha_text(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    rect: RECT,
    text: &str,
    font_px: i32,
    font_weight: u16,
    rgb: [u8; 3],
    opacity: f32,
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

    let scratch = std::slice::from_raw_parts_mut(bits as *mut u8, w * h * 4);
    scratch.fill(0);

    let (face_name, gdi_weight, alpha_gamma) = resolve_yahei_gdi_font(font_weight);
    let face: Vec<u16> = OsStr::new(face_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let font = CreateFontW(
        -font_px.max(9),
        0,
        0,
        0,
        gdi_weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_TT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        (VARIABLE_PITCH.0 | FF_SWISS.0) as u32,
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

    let op = opacity.clamp(0.0, 1.0);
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
                let norm = (cov as f32) / 255.0;
                let boosted = if (alpha_gamma - 1.0).abs() > 1e-3 {
                    norm.powf(alpha_gamma)
                } else {
                    norm
                };
                let a = (boosted * 255.0 * op).round().clamp(0.0, 255.0) as u8;
                if a > 0 {
                    blend_pixel(dst, dst_w, dst_h, tx, ty, [rgb[0], rgb[1], rgb[2], a]);
                }
            }
        }
    }

    SelectObject(dc, old_font);
    SelectObject(dc, old_bmp);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(bmp.0));
    let _ = DeleteDC(dc);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_item_row(
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    bar_bottom: Option<i32>,
    kind: WidgetItemKind,
    is_double_row: bool,
    scale: f64,
    spec: &TaskbarWidgetSpec,
    telemetry: &TelemetryPoint,
    pal: WidgetPalette,
    icons: &TaskbarWidgetIconSet,
    sparklines: &SparklineHistory,
) {
    let (text, pct_opt, dimmed) = format_item_value(kind, telemetry, spec);
    let opacity = if dimmed { 0.45 } else { 1.0 };
    let font_px = ((if is_double_row {
        spec.double_row_font_size
    } else {
        spec.single_row_font_size
    }) as f64
        * scale)
        .round() as i32;
    let gap = (2.5 * scale).round().max(2.0) as i32;
    let mask = icons.get(kind, is_double_row);

    // 图标与文字始终在 [top, bottom] 内严格垂直居中，绝不因进度条顶偏文字。
    let text_left = if let Some(m) = mask.filter(|m| m.width > 0 && m.height > 0) {
        let iy = top + ((bottom - top - m.height as i32) / 2);
        blend_glyph_mask(dst, dst_w, dst_h, left, iy, m, pal.icon, opacity);
        left + m.width as i32 + gap
    } else {
        left
    };

    // 迷你折线模式：右侧只展示高对比迷你折线（图标 + 折线，不画数字）
    if spec.bottom_visual == WidgetBottomVisual::Sparkline {
        draw_overlay_sparkline(
            dst,
            dst_w,
            dst_h,
            text_left,
            top,
            right,
            bottom,
            scale,
            opacity,
            sparklines.samples(kind),
            pal,
        );
        return;
    }

    draw_alpha_text(
        dst,
        dst_w,
        dst_h,
        RECT {
            left: text_left,
            top,
            right,
            bottom,
        },
        &text,
        font_px,
        spec.font_weight,
        pal.text,
        opacity,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );

    // 极细底条模式：仅在 `WidgetBottomVisual::Bar` 时于行底绘制 1.8px 进度条
    if spec.bottom_visual == WidgetBottomVisual::Bar {
        if let (Some(pct), Some(b_bot)) = (pct_opt, bar_bottom) {
            draw_bottom_progress_bar(
                dst,
                dst_w,
                dst_h,
                left + 1,
                b_bot,
                right - 1,
                scale,
                pct,
                pal,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn render_layered_widget(
    hwnd: HWND,
    draw_origin: [i32; 2],
    width_px: i32,
    height_px: i32,
    scale: f64,
    spec: &TaskbarWidgetSpec,
    groups: &[RenderedGroupSlot],
    telemetry: &TelemetryPoint,
    light_taskbar: bool,
    icons: &TaskbarWidgetIconSet,
    sparklines: &SparklineHistory,
) {
    let w = width_px.max(1) as usize;
    let h = height_px.max(1) as usize;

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
    for chunk in pixels.chunks_exact_mut(4) {
        chunk[3] = 1;
    }

    let pal = widget_palette(light_taskbar);

    for group in groups {
        if group.items.len() == 1 {
            let single_font_px = (spec.single_row_font_size as f64 * scale).round() as i32;
            let center_y = (group.top + group.bottom) / 2;
            let text_bottom = center_y + (single_font_px / 2) + (1.0 * scale).round() as i32;
            let vis_h = match spec.bottom_visual {
                WidgetBottomVisual::None => 0,
                WidgetBottomVisual::Bar => (1.8 * scale).round().max(2.0) as i32,
                WidgetBottomVisual::Sparkline => (6.0 * scale).round().max(5.0) as i32,
            };
            let bar_bottom = (text_bottom + (2.0 * scale).round() as i32 + vis_h).min(group.bottom);
            draw_item_row(
                pixels,
                w,
                h,
                group.left,
                group.top,
                group.right,
                group.bottom,
                Some(bar_bottom),
                group.items[0],
                false,
                scale,
                spec,
                telemetry,
                pal,
                icons,
                sparklines,
            );
        } else if group.items.len() >= 2 {
            let lay = compute_double_row_vertical_layout(
                group.top,
                group.bottom,
                scale,
                spec.double_row_font_size,
                spec.bottom_visual,
            );
            draw_item_row(
                pixels,
                w,
                h,
                group.left,
                lay.row1_top,
                group.right,
                lay.row1_bottom,
                Some(lay.row1_bar_bottom),
                group.items[0],
                true,
                scale,
                spec,
                telemetry,
                pal,
                icons,
                sparklines,
            );
            draw_item_row(
                pixels,
                w,
                h,
                group.left,
                lay.row2_top,
                group.right,
                lay.row2_bottom,
                Some(lay.row2_bar_bottom),
                group.items[1],
                true,
                scale,
                spec,
                telemetry,
                pal,
                icons,
                sparklines,
            );
        }
    }

    let dst_pt = POINT {
        x: draw_origin[0],
        y: draw_origin[1],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_suspended_blocks_telemetry_redraws() {
        let state = SharedWidgetState {
            spec: Arc::new(Mutex::new(TaskbarWidgetSpec::default())),
            telemetry: Arc::new(Mutex::new(TelemetryPoint::default())),
            enabled: Arc::new(AtomicBool::new(true)),
            capture_suspended: Arc::new(AtomicBool::new(false)),
            hwnd: Arc::new(AtomicIsize::new(0)),
            icon_provider: Arc::new(|_| TaskbarWidgetIconSet::default()),
            events: EventBus::default(),
        };

        assert!(state.should_accept_telemetry_redraw());
        state.capture_suspended.store(true, Ordering::Release);
        assert!(!state.should_accept_telemetry_redraw());
        state.capture_suspended.store(false, Ordering::Release);
        assert!(state.should_accept_telemetry_redraw());
    }

    #[test]
    fn bottom_progress_bar_draws_distinct_track_and_solid_fill() {
        let mut dst = vec![0u8; 40 * 12 * 4];
        let pal = widget_palette(false);
        draw_bottom_progress_bar(&mut dst, 40, 12, 2, 11, 38, 1.0, 50.0, pal);
        // 左侧填充区（x=8, y=9）与右侧底轨区（x=32, y=9）均非空，且填充区透明度显著高于底轨区。
        let fill_alpha = dst[(9 * 40 + 8) * 4 + 3];
        let track_alpha = dst[(9 * 40 + 32) * 4 + 3];
        assert!(track_alpha >= 0x30, "expected visible track alpha, got {track_alpha}");
        assert!(
            fill_alpha > track_alpha + 0x60,
            "expected fill alpha ({fill_alpha}) significantly higher than track alpha ({track_alpha})"
        );
    }
}
