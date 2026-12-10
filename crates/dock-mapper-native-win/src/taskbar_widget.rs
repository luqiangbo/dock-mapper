//! Native Win32 + Direct2D/DirectWrite taskbar telemetry widget.
//!
//! Replaces the old WebView2 `taskbar_widget` (~70–100 MB) and eliminates
//! Windows 11 XAML taskbar flickering/disappearing by:
//! 1. Never calling cross-process `SetParent` into `Shell_TrayWnd`.
//! 2. Using a non-activating topmost layered window (`WS_EX_LAYERED | WS_EX_TOOLWINDOW
//!    | WS_EX_NOACTIVATE | WS_EX_TOPMOST`) positioned cleanly over the taskbar safe zone.
//! 3. Measuring text natively via DirectWrite (`IDWriteTextLayout`) with zero IPC lag.
//! 4. Applying 2px hysteresis anti-jitter and automatic fullscreen app avoidance.
//! 5. Self-healing on `TaskbarCreated` when `explorer.exe` restarts.

use crate::d2d_layered::{
    monitor_scale_at, system_uses_light_theme, weight_medium, weight_semibold, D2dContext,
    LayeredSurface,
};
use dock_mapper_core::{
    events::{DomainEvent, EventBus, PageKey, UiCommand},
    sys_monitor::SysStatusPayload,
    widget::{
        SpeedUnit, UsageScheme, WidgetConfig, WidgetIconStyle, WidgetLayoutMode,
        WidgetMetricConfig, WidgetMetricKind,
    },
    AppContext,
};
use std::cell::RefCell;
use std::ffi::CString;
use std::sync::{
    atomic::{AtomicIsize, AtomicU32, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use windows::core::{BOOL, PCSTR, w};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
    FindWindowA, GetClassNameA, GetForegroundWindow, GetMessageW, GetWindowRect, IsWindowVisible,
    KillTimer, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer,
    SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const WM_WIDGET_REFRESH: u32 = WM_APP + 20;
const ANCHOR_TIMER_ID: usize = 1;
const ANCHOR_POLL_MS: u32 = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl AnchorRect {
    pub fn within_hysteresis(self, other: Self, threshold: i32) -> bool {
        (self.x - other.x).abs() <= threshold
            && (self.y - other.y).abs() <= threshold
            && (self.width - other.width).abs() <= threshold
            && (self.height - other.height).abs() <= threshold
    }
}

/// Computes the physical screen rect to anchor the widget inside the taskbar safe zone
/// (to the left of the system tray notify area). Never returns hidden on minor shifts.
pub fn compute_taskbar_anchor(
    taskbar: [i32; 4],
    tray_left: Option<i32>,
    desired_w: i32,
    desired_h: i32,
    tray_gap_px: i32,
    vertical_offset_px: i32,
) -> Option<AnchorRect> {
    let tb_w = taskbar[2] - taskbar[0];
    let tb_h = taskbar[3] - taskbar[1];
    if tb_w < 120 || tb_h < 24 {
        return None;
    }
    let width = desired_w.clamp(48, (tb_w / 2).max(48));
    let height = desired_h.clamp(24, tb_h);
    let right_edge = tray_left
        .filter(|&tx| tx > taskbar[0] + 64 && tx <= taskbar[2])
        .unwrap_or(taskbar[2] - 180)
        - tray_gap_px.max(4);
    let x = (right_edge - width).clamp(taskbar[0] + 8, (taskbar[2] - width - 8).max(taskbar[0]));
    let centered_y = taskbar[1] + (tb_h - height) / 2 + vertical_offset_px;
    let y = centered_y.clamp(taskbar[1], taskbar[3] - height);
    Some(AnchorRect {
        x,
        y,
        width,
        height,
    })
}

pub fn format_speed(bytes_per_sec: f64, unit: SpeedUnit) -> String {
    let bps = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
        bytes_per_sec
    } else {
        0.0
    };
    let kb = bps / 1024.0;
    let mb = kb / 1024.0;
    match unit {
        SpeedUnit::Kb => format!("{kb:.0} KB/s"),
        SpeedUnit::Mb => format!("{mb:.2} MB/s"),
        SpeedUnit::Auto => {
            if mb >= 1.0 {
                format!("{mb:.1} M/s")
            } else if kb >= 100.0 {
                format!("{kb:.0} K/s")
            } else {
                format!("{kb:.1} K/s")
            }
        }
    }
}

#[derive(Clone, Debug)]
struct MetricColumn {
    top: WidgetMetricConfig,
    bottom: Option<WidgetMetricConfig>,
}

fn build_columns(metrics: &[WidgetMetricConfig]) -> Vec<MetricColumn> {
    let enabled: Vec<&WidgetMetricConfig> = metrics.iter().filter(|m| m.enabled).collect();
    let mut used = std::collections::HashSet::new();
    let mut cols = Vec::new();
    for m in &enabled {
        if !used.insert(m.kind as u8) {
            continue;
        }
        let bottom = m.pair_with.and_then(|pair| {
            enabled
                .iter()
                .find(|other| other.kind == pair && !used.contains(&(other.kind as u8)))
                .map(|other| {
                    used.insert(other.kind as u8);
                    (*other).clone()
                })
        });
        cols.push(MetricColumn {
            top: (*m).clone(),
            bottom,
        });
    }
    cols
}

fn metric_percent(kind: WidgetMetricKind, status: Option<&SysStatusPayload>) -> Option<f32> {
    let s = status?;
    match kind {
        WidgetMetricKind::Cpu => s.cpu_usage.map(|v| v.clamp(0.0, 100.0)),
        WidgetMetricKind::Memory => Some(s.memory_usage.clamp(0.0, 100.0)),
        WidgetMetricKind::GpuUsage => s.gpu_usage.map(|v| v.clamp(0.0, 100.0)),
        WidgetMetricKind::GpuVram => s.gpu_vram_percent.map(|v| v.clamp(0.0, 100.0)),
        _ => None,
    }
}

fn metric_prefix(kind: WidgetMetricKind, icon_style: WidgetIconStyle, compact: bool) -> &'static str {
    if icon_style == WidgetIconStyle::None {
        return "";
    }
    if compact {
        return match kind {
            WidgetMetricKind::Upload => "↑",
            WidgetMetricKind::Download => "↓",
            WidgetMetricKind::Network => "⇅",
            WidgetMetricKind::Cpu => "C",
            WidgetMetricKind::CpuTemperature => "T",
            WidgetMetricKind::Memory => "M",
            WidgetMetricKind::GpuUsage => "G",
            WidgetMetricKind::GpuVram => "V",
            WidgetMetricKind::Battery => "B",
            _ => "",
        };
    }
    match kind {
        WidgetMetricKind::Upload => "↑",
        WidgetMetricKind::Download => "↓",
        WidgetMetricKind::Network => "⇅",
        WidgetMetricKind::Cpu => "CPU",
        WidgetMetricKind::CpuTemperature => "TEMP",
        WidgetMetricKind::Memory => "MEM",
        WidgetMetricKind::GpuUsage => "GPU",
        WidgetMetricKind::GpuVram => "VRAM",
        WidgetMetricKind::Battery => "BAT",
        _ => "",
    }
}

fn format_metric_line(
    metric: &WidgetMetricConfig,
    status: Option<&SysStatusPayload>,
    unit: SpeedUnit,
    compact: bool,
) -> String {
    let prefix = metric_prefix(metric.kind, metric.icon_style, compact);
    let join = |val: String| -> String {
        if prefix.is_empty() {
            val
        } else {
            format!("{prefix} {val}")
        }
    };
    let Some(s) = status else {
        return join("--".into());
    };
    match metric.kind {
        WidgetMetricKind::Upload => {
            if s.network_available {
                join(format_speed(s.upload_speed, unit))
            } else {
                join("离线".into())
            }
        }
        WidgetMetricKind::Download => {
            if s.network_available {
                join(format_speed(s.download_speed, unit))
            } else {
                join("离线".into())
            }
        }
        WidgetMetricKind::Network => {
            if s.network_available {
                join(format_speed(s.download_speed.max(s.upload_speed), unit))
            } else {
                join("离线".into())
            }
        }
        WidgetMetricKind::Cpu => match s.cpu_usage {
            Some(v) => join(format!("{:>2.0}%", v.clamp(0.0, 100.0))),
            None => join("--".into()),
        },
        WidgetMetricKind::CpuTemperature => join("--".into()),
        WidgetMetricKind::Memory => join(format!("{:>2.0}%", s.memory_usage.clamp(0.0, 100.0))),
        WidgetMetricKind::GpuUsage => match s.gpu_usage {
            Some(v) => join(format!("{:>2.0}%", v.clamp(0.0, 100.0))),
            None => join("--".into()),
        },
        WidgetMetricKind::GpuVram => match s.gpu_vram_percent {
            Some(v) => join(format!("{:>2.0}%", v.clamp(0.0, 100.0))),
            None => join("--".into()),
        },
        WidgetMetricKind::Battery => join("--".into()),
        _ => "--".into(),
    }
}

fn usage_color_rgb(pct: f32, light: bool) -> (f32, f32, f32) {
    if pct >= 85.0 {
        (0.94, 0.27, 0.27) // red
    } else if pct >= 65.0 {
        (0.96, 0.62, 0.04) // amber
    } else if light {
        (0.05, 0.50, 0.88) // sky-blue
    } else {
        (0.22, 0.78, 0.96) // cyan
    }
}

struct WidgetRuntime {
    hwnd: HWND,
    events: EventBus,
    d2d: D2dContext,
    surface: Option<LayeredSurface>,
    config: WidgetConfig,
    status: Option<SysStatusPayload>,
    last_anchor: Option<AnchorRect>,
    visible: bool,
}

thread_local! {
    static WIDGET_STATE: RefCell<Option<WidgetRuntime>> = const { RefCell::new(None) };
}
static WIDGET_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
static SHARED_STATUS: Mutex<Option<SysStatusPayload>> = Mutex::new(None);
static SHARED_CONFIG: Mutex<Option<WidgetConfig>> = Mutex::new(None);

pub struct TaskbarWidgetHandle {
    hwnd: AtomicIsize,
}

impl TaskbarWidgetHandle {
    pub fn shutdown(&self) {
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn start_taskbar_widget(ctx: Arc<AppContext>) -> Result<Arc<TaskbarWidgetHandle>, String> {
    let (initial_cfg, initial_font) = {
        let cfg = ctx.state.config.lock().map_err(|_| "配置状态已损坏")?;
        (cfg.widget_config.clone(), cfg.ui_font.clone())
    };
    crate::d2d_layered::set_shared_ui_font(Some(initial_font.as_str()));
    let initial_status = ctx.sys_monitor.latest();
    if let Ok(mut g) = SHARED_CONFIG.lock() {
        *g = Some(initial_cfg.clone());
    }
    if let Ok(mut g) = SHARED_STATUS.lock() {
        *g = initial_status;
    }

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<isize, String>>();
    let events = ctx.events.clone();
    thread::Builder::new()
        .name("dockmapper-taskbar-widget".into())
        .spawn(move || {
            run_widget_thread(events, initial_cfg, ready_tx);
        })
        .map_err(|e| format!("启动任务栏挂件线程失败：{e}"))?;

    let hwnd_raw = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "等待任务栏挂件初始化超时".to_string())??;

    // Forward EventBus telemetry & config updates to the widget thread with zero polling.
    let mut rx = ctx.events.subscribe();
    let tokio_rt = ctx.tokio_rt.clone();
    tokio_rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(DomainEvent::SysStatusUpdated(payload)) => {
                    if let Ok(mut g) = SHARED_STATUS.lock() {
                        *g = Some(payload);
                    }
                    let h = WIDGET_HWND.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_WIDGET_REFRESH,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
                Ok(DomainEvent::WidgetConfigChanged(cfg)) => {
                    if let Ok(mut g) = SHARED_CONFIG.lock() {
                        *g = Some(cfg);
                    }
                    let h = WIDGET_HWND.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_WIDGET_REFRESH,
                                WPARAM(1),
                                LPARAM(0),
                            );
                        }
                    }
                }
                Ok(DomainEvent::UiFontChanged(font)) => {
                    crate::d2d_layered::set_shared_ui_font(Some(&font));
                    let h = WIDGET_HWND.load(Ordering::Acquire);
                    if h != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(h as *mut _)),
                                WM_WIDGET_REFRESH,
                                WPARAM(1),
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

    Ok(Arc::new(TaskbarWidgetHandle {
        hwnd: AtomicIsize::new(hwnd_raw),
    }))
}

fn run_widget_thread(
    events: EventBus,
    initial_cfg: WidgetConfig,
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
        let class_name = w!("DockMapperTaskbarWidgetV2");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(widget_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class_name,
            w!("DockMapper Taskbar Widget"),
            WS_POPUP,
            0,
            0,
            220,
            40,
            None,
            None,
            None,
            None,
        ) else {
            let _ = ready_tx.send(Err("创建任务栏挂件窗口失败".into()));
            return;
        };

        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.store(taskbar_created_msg, Ordering::Release);
        WIDGET_HWND.store(hwnd.0 as isize, Ordering::Release);
        WIDGET_STATE.with(|cell| {
            *cell.borrow_mut() = Some(WidgetRuntime {
                hwnd,
                events,
                d2d,
                surface: None,
                config: initial_cfg,
                status: SHARED_STATUS.lock().ok().and_then(|g| g.clone()),
                last_anchor: None,
                visible: false,
            });
        });

        let _ = SetTimer(Some(hwnd), ANCHOR_TIMER_ID, ANCHOR_POLL_MS, None);
        let _ = ready_tx.send(Ok(hwnd.0 as isize));

        run_sync_and_render(true);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(Some(hwnd), ANCHOR_TIMER_ID);
        WIDGET_HWND.store(0, Ordering::Release);
        WIDGET_STATE.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

unsafe fn find_taskbar_and_tray() -> Option<(HWND, [i32; 4], Option<i32>)> {
    let class = CString::new("Shell_TrayWnd").ok()?;
    let host = FindWindowA(PCSTR(class.as_ptr() as *const u8), PCSTR::null()).ok()?;
    if host.0.is_null() || !IsWindowVisible(host).as_bool() {
        return None;
    }
    let mut tb_rect = RECT::default();
    GetWindowRect(host, &mut tb_rect).ok()?;

    struct TraySearch {
        left: Option<i32>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut TraySearch);
        let mut buf = [0_u8; 64];
        let len = GetClassNameA(hwnd, &mut buf);
        if len > 0 && &buf[..len as usize] == b"TrayNotifyWnd" {
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() && r.right > r.left {
                state.left = Some(r.left);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut search = TraySearch { left: None };
    let _ = EnumChildWindows(
        Some(host),
        Some(cb),
        LPARAM((&mut search as *mut TraySearch) as isize),
    );
    Some((
        host,
        [tb_rect.left, tb_rect.top, tb_rect.right, tb_rect.bottom],
        search.left,
    ))
}

unsafe fn is_fullscreen_covering_taskbar(taskbar_hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() || fg == taskbar_hwnd {
        return false;
    }
    let mut cls = [0_u8; 64];
    let len = GetClassNameA(fg, &mut cls);
    if len > 0 {
        let name = &cls[..len as usize];
        if name == b"Progman" || name == b"WorkerW" || name == b"Shell_TrayWnd" {
            return false;
        }
    }
    let tb_mon = MonitorFromWindow(taskbar_hwnd, MONITOR_DEFAULTTONEAREST);
    let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    if tb_mon != fg_mon {
        return false;
    }
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(tb_mon, &mut mi).as_bool() {
        return false;
    }
    let mut fg_rect = RECT::default();
    if GetWindowRect(fg, &mut fg_rect).is_err() {
        return false;
    }
    fg_rect.left <= mi.rcMonitor.left
        && fg_rect.top <= mi.rcMonitor.top
        && fg_rect.right >= mi.rcMonitor.right
        && fg_rect.bottom >= mi.rcMonitor.bottom
}

#[derive(Clone, Copy)]
enum PostRenderWinOp {
    None,
    Hide(HWND),
    ShowAndTopmost(HWND, bool),
}

fn run_sync_and_render(force_relayout: bool) {
    let op = WIDGET_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return PostRenderWinOp::None;
        };
        if let Some(rt) = guard.as_mut() {
            sync_and_render(rt, force_relayout)
        } else {
            PostRenderWinOp::None
        }
    });
    // Execute Win32 ShowWindow/SetWindowPos strictly OUTSIDE the RefCell borrow
    // so synchronous WM_SHOWWINDOW / WM_WINDOWPOSCHANGED can never re-enter RefCell.
    unsafe {
        match op {
            PostRenderWinOp::None => {}
            PostRenderWinOp::Hide(hwnd) => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            PostRenderWinOp::ShowAndTopmost(hwnd, need_show) => {
                if need_show {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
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
}

fn sync_and_render(rt: &mut WidgetRuntime, force_relayout: bool) -> PostRenderWinOp {
    let Some((tb_hwnd, tb_rect, tray_left)) = (unsafe { find_taskbar_and_tray() }) else {
        if rt.visible {
            rt.visible = false;
            return PostRenderWinOp::Hide(rt.hwnd);
        }
        return PostRenderWinOp::None;
    };

    if unsafe { is_fullscreen_covering_taskbar(tb_hwnd) } {
        if rt.visible {
            rt.visible = false;
            return PostRenderWinOp::Hide(rt.hwnd);
        }
        return PostRenderWinOp::None;
    }

    let scale = monitor_scale_at(tb_rect[0] + 10, tb_rect[1] + 10);
    let cols = build_columns(&rt.config.metrics);
    if cols.is_empty() {
        if rt.visible {
            rt.visible = false;
            return PostRenderWinOp::Hide(rt.hwnd);
        }
        return PostRenderWinOp::None;
    }

    let compact = match rt.config.layout.mode {
        WidgetLayoutMode::Compact => true,
        WidgetLayoutMode::Standard => false,
        WidgetLayoutMode::Auto => cols.len() >= 4,
    };
    let font_px = (f32::from(rt.config.layout.font_size).clamp(11.0, 18.0)) * scale;
    let small_px = (font_px * 0.86).max(10.0 * scale);
    let pad_x = (f32::from(rt.config.layout.horizontal_padding).max(4.0))
        * scale
        * if compact { 0.8 } else { 1.0 };
    let col_gap = (f32::from(rt.config.layout.metric_gap).max(6.0))
        * scale
        * if compact { 0.78 } else { 1.0 };

    let ui_font = crate::d2d_layered::shared_ui_font();
    let Ok(single_fmt) = rt.d2d.create_text_format(
        &ui_font,
        font_px,
        weight_semibold(),
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        return PostRenderWinOp::None;
    };
    let Ok(double_fmt) = rt.d2d.create_text_format(
        &ui_font,
        small_px,
        weight_medium(),
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        return PostRenderWinOp::None;
    };

    struct RenderedCol {
        top_text: String,
        bottom_text: Option<String>,
        top_pct: Option<f32>,
        top_scheme: UsageScheme,
        top_icon: WidgetIconStyle,
        top_kind: WidgetMetricKind,
        col_w: f32,
        visual_extra_w: f32,
    }

    let unit = rt.config.speed_unit;
    let mut rendered_cols: Vec<RenderedCol> = Vec::with_capacity(cols.len());
    let mut total_w = pad_x * 2.0;
    for (idx, col) in cols.iter().enumerate() {
        let top_text = format_metric_line(&col.top, rt.status.as_ref(), unit, compact);
        let bottom_text = col
            .bottom
            .as_ref()
            .map(|b| format_metric_line(b, rt.status.as_ref(), unit, compact));
        let top_pct = metric_percent(col.top.kind, rt.status.as_ref());
        let is_single_usage = bottom_text.is_none() && top_pct.is_some();
        let visual_extra_w = if is_single_usage {
            match col.top.usage_scheme {
                UsageScheme::Ring => 18.0 * scale,
                UsageScheme::Capsule => 10.0 * scale,
                UsageScheme::Number => 0.0,
            }
        } else {
            match col.top.icon_style {
                WidgetIconStyle::Outline | WidgetIconStyle::Filled => 6.0 * scale,
                _ => 0.0,
            }
        };
        let sample_top = match col.top.kind {
            WidgetMetricKind::Upload => if compact { "↑ 999 K/s" } else { "↑ 999.9 K/s" },
            WidgetMetricKind::Download => if compact { "↓ 999 K/s" } else { "↓ 999.9 K/s" },
            WidgetMetricKind::Cpu => if compact { "C 100%" } else { "CPU 100%" },
            WidgetMetricKind::Memory => if compact { "M 100%" } else { "MEM 100%" },
            WidgetMetricKind::GpuUsage => if compact { "G 100%" } else { "GPU 100%" },
            WidgetMetricKind::GpuVram => if compact { "V 100%" } else { "VRAM 100%" },
            WidgetMetricKind::CpuTemperature => if compact { "T 99°C" } else { "TEMP 99°C" },
            WidgetMetricKind::Battery => if compact { "B 100%" } else { "BAT 100%" },
            _ => "100%",
        };
        let fmt = if bottom_text.is_some() {
            &double_fmt
        } else {
            &single_fmt
        };
        let w_top = rt
            .d2d
            .measure_text(&top_text, fmt)
            .0
            .max(rt.d2d.measure_text(sample_top, fmt).0);
        let w_bot = bottom_text
            .as_deref()
            .map(|t| rt.d2d.measure_text(t, fmt).0)
            .unwrap_or(0.0);
        let col_w = w_top.max(w_bot) + visual_extra_w + 4.0 * scale;
        total_w += col_w;
        if idx + 1 < cols.len() {
            total_w += col_gap;
        }
        rendered_cols.push(RenderedCol {
            top_text,
            bottom_text,
            top_pct,
            top_scheme: col.top.usage_scheme,
            top_icon: col.top.icon_style,
            top_kind: col.top.kind,
            col_w,
            visual_extra_w,
        });
    }

    let desired_w = total_w.ceil() as i32;
    let desired_h = ((40.0 * scale).round() as i32).min(tb_rect[3] - tb_rect[1]);
    let tray_gap_px = (f32::from(rt.config.layout.tray_gap) * scale).round() as i32;
    let v_offset_px = (f32::from(rt.config.layout.vertical_offset) * scale).round() as i32;

    let Some(candidate) = compute_taskbar_anchor(
        tb_rect,
        tray_left,
        desired_w,
        desired_h,
        tray_gap_px,
        v_offset_px,
    ) else {
        return PostRenderWinOp::None;
    };

    let anchor = match rt.last_anchor {
        Some(prev) if !force_relayout && prev.within_hysteresis(candidate, 2) => prev,
        _ => {
            rt.last_anchor = Some(candidate);
            candidate
        }
    };

    if rt
        .surface
        .as_ref()
        .is_none_or(|s| s.width != anchor.width || s.height != anchor.height)
    {
        rt.surface = LayeredSurface::create(anchor.width, anchor.height).ok();
    }
    let Some(surface) = rt.surface.as_ref() else {
        return PostRenderWinOp::None;
    };

    let light = system_uses_light_theme();
    let _ = surface.present(rt.hwnd, &rt.d2d, anchor.x, anchor.y, |d2d| {
        let (pill_bg, pill_border, text_main, text_accent, track_col) = if light {
            (
                (1.0, 1.0, 1.0, 0.58),
                (0.0, 0.0, 0.0, 0.08),
                (0.08, 0.10, 0.14, 1.0),
                (0.05, 0.42, 0.88, 1.0),
                (0.0, 0.0, 0.0, 0.12),
            )
        } else {
            (
                (0.14, 0.16, 0.20, 0.65),
                (1.0, 1.0, 1.0, 0.10),
                (0.95, 0.96, 0.98, 1.0),
                (0.45, 0.78, 1.0, 1.0),
                (1.0, 1.0, 1.0, 0.14),
            )
        };
        let Ok(bg_b) = d2d.brush(pill_bg.0, pill_bg.1, pill_bg.2, pill_bg.3) else { return };
        let Ok(border_b) = d2d.brush(pill_border.0, pill_border.1, pill_border.2, pill_border.3) else { return };
        let Ok(text_b) = d2d.brush(text_main.0, text_main.1, text_main.2, text_main.3) else { return };
        let Ok(accent_b) = d2d.brush(text_accent.0, text_accent.1, text_accent.2, text_accent.3) else { return };
        let Ok(track_b) = d2d.brush(track_col.0, track_col.1, track_col.2, track_col.3) else { return };

        let pill = D2D_RECT_F {
            left: 1.0,
            top: 2.0 * scale,
            right: anchor.width as f32 - 1.0,
            bottom: anchor.height as f32 - 2.0 * scale,
        };
        d2d.fill_rounded_rect(pill, 6.0 * scale, &bg_b);
        d2d.stroke_rounded_rect(pill, 6.0 * scale, 1.0, &border_b);

        let mut cursor_x = pad_x;
        let h_f = anchor.height as f32;
        for col in &rendered_cols {
            if let Some(bot) = &col.bottom_text {
                let mid = h_f * 0.5;
                let text_x = if matches!(col.top_icon, WidgetIconStyle::Outline | WidgetIconStyle::Filled) {
                    let dot_r = 2.6 * scale;
                    if col.top_icon == WidgetIconStyle::Filled {
                        d2d.fill_ellipse(cursor_x + dot_r, mid, dot_r, dot_r, &accent_b);
                    } else {
                        d2d.stroke_ellipse(cursor_x + dot_r, mid, dot_r, dot_r, 1.2 * scale, &accent_b);
                    }
                    cursor_x + col.visual_extra_w
                } else {
                    cursor_x
                };
                d2d.draw_text(
                    &col.top_text,
                    &double_fmt,
                    D2D_RECT_F {
                        left: text_x,
                        top: 2.0 * scale,
                        right: cursor_x + col.col_w,
                        bottom: mid + 1.0 * scale,
                    },
                    &accent_b,
                );
                d2d.draw_text(
                    bot,
                    &double_fmt,
                    D2D_RECT_F {
                        left: text_x,
                        top: mid - 1.0 * scale,
                        right: cursor_x + col.col_w,
                        bottom: h_f - 2.0 * scale,
                    },
                    &text_b,
                );
            } else if let Some(pct) = col.top_pct {
                let (cr, cg, cb) = usage_color_rgb(pct, light);
                let fill_b = d2d.brush(cr, cg, cb, 0.92).ok();
                let soft_b = d2d.brush(cr, cg, cb, 0.24).ok();
                match col.top_scheme {
                    UsageScheme::Capsule => {
                        let cap_rect = D2D_RECT_F {
                            left: cursor_x,
                            top: 7.0 * scale,
                            right: cursor_x + col.col_w - 2.0 * scale,
                            bottom: h_f - 7.0 * scale,
                        };
                        d2d.fill_rounded_rect(cap_rect, 5.0 * scale, &track_b);
                        let fill_w = ((cap_rect.right - cap_rect.left) * (pct / 100.0)).max(3.0 * scale);
                        if let Some(sb) = &soft_b {
                            d2d.fill_rounded_rect(
                                D2D_RECT_F {
                                    left: cap_rect.left,
                                    top: cap_rect.top,
                                    right: (cap_rect.left + fill_w).min(cap_rect.right),
                                    bottom: cap_rect.bottom,
                                },
                                5.0 * scale,
                                sb,
                            );
                        }
                        if let Some(fb) = &fill_b {
                            d2d.fill_rounded_rect(
                                D2D_RECT_F {
                                    left: cap_rect.left,
                                    top: cap_rect.bottom - 2.5 * scale,
                                    right: (cap_rect.left + fill_w).min(cap_rect.right),
                                    bottom: cap_rect.bottom,
                                },
                                1.5 * scale,
                                fb,
                            );
                        }
                        d2d.draw_text(
                            &col.top_text,
                            &single_fmt,
                            D2D_RECT_F {
                                left: cap_rect.left + 5.0 * scale,
                                top: 0.0,
                                right: cap_rect.right - 2.0 * scale,
                                bottom: h_f,
                            },
                            &text_b,
                        );
                    }
                    UsageScheme::Ring => {
                        let r = 6.5 * scale;
                        let cx = cursor_x + r + 1.0 * scale;
                        let cy = h_f * 0.5;
                        if let Some(fb) = &fill_b {
                            d2d.draw_arc_ring(cx, cy, r, 2.2 * scale, pct / 100.0, &track_b, fb);
                        }
                        d2d.draw_text(
                            &col.top_text,
                            &single_fmt,
                            D2D_RECT_F {
                                left: cursor_x + col.visual_extra_w,
                                top: 0.0,
                                right: cursor_x + col.col_w,
                                bottom: h_f,
                            },
                            &text_b,
                        );
                    }
                    UsageScheme::Number => {
                        let num_brush = if pct >= 85.0 {
                            fill_b.as_ref().unwrap_or(&text_b)
                        } else {
                            &text_b
                        };
                        d2d.draw_text(
                            &col.top_text,
                            &single_fmt,
                            D2D_RECT_F {
                                left: cursor_x,
                                top: 0.0,
                                right: cursor_x + col.col_w,
                                bottom: h_f,
                            },
                            num_brush,
                        );
                    }
                }
            } else {
                let text_x = if matches!(col.top_icon, WidgetIconStyle::Outline | WidgetIconStyle::Filled)
                    && matches!(col.top_kind, WidgetMetricKind::Upload | WidgetMetricKind::Download | WidgetMetricKind::Network)
                {
                    let dot_r = 2.6 * scale;
                    if col.top_icon == WidgetIconStyle::Filled {
                        d2d.fill_ellipse(cursor_x + dot_r, h_f * 0.5, dot_r, dot_r, &accent_b);
                    } else {
                        d2d.stroke_ellipse(cursor_x + dot_r, h_f * 0.5, dot_r, dot_r, 1.2 * scale, &accent_b);
                    }
                    cursor_x + col.visual_extra_w
                } else {
                    cursor_x
                };
                d2d.draw_text(
                    &col.top_text,
                    &single_fmt,
                    D2D_RECT_F {
                        left: text_x,
                        top: 0.0,
                        right: cursor_x + col.col_w,
                        bottom: h_f,
                    },
                    &text_b,
                );
            }
            cursor_x += col.col_w + col_gap;
        }
    });

    let need_show = !rt.visible;
    rt.visible = true;
    PostRenderWinOp::ShowAndTopmost(rt.hwnd, need_show)
}

unsafe extern "system" fn widget_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Acquire);
    if taskbar_created != 0 && msg == taskbar_created {
        WIDGET_STATE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(rt) = guard.as_mut() {
                    rt.last_anchor = None;
                }
            }
        });
        run_sync_and_render(true);
        return LRESULT(0);
    }

    match msg {
        WM_WIDGET_REFRESH => {
            WIDGET_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(rt) = guard.as_mut() {
                        if let Ok(g) = SHARED_STATUS.lock() {
                            rt.status = g.clone();
                        }
                        if let Ok(g) = SHARED_CONFIG.lock() {
                            if let Some(cfg) = g.clone() {
                                rt.config = cfg;
                            }
                        }
                    }
                }
            });
            run_sync_and_render(wparam.0 == 1);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ANCHOR_TIMER_ID => {
            run_sync_and_render(false);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let events = WIDGET_STATE.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|rt| rt.events.clone()))
            });
            if let Some(events) = events {
                events.publish(DomainEvent::UiCommand(UiCommand::ShowMain {
                    page: Some(PageKey::Dashboard),
                    tab: None,
                }));
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let events = WIDGET_STATE.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|rt| rt.events.clone()))
            });
            if let Some(events) = events {
                events.publish(DomainEvent::UiCommand(UiCommand::ShowMain {
                    page: Some(PageKey::Widget),
                    tab: None,
                }));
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
    fn anchor_places_widget_safely_left_of_system_tray() {
        let anchor = compute_taskbar_anchor([0, 1032, 1920, 1080], Some(1680), 200, 40, 8, 0)
            .expect("valid anchor");
        assert_eq!(anchor.x, 1680 - 8 - 200);
        assert_eq!(anchor.y, 1036);
        assert_eq!(anchor.width, 200);
        assert_eq!(anchor.height, 40);
    }

    #[test]
    fn hysteresis_absorbs_1_to_2px_probe_jitter() {
        let a = AnchorRect { x: 1472, y: 1036, width: 200, height: 40 };
        let b = AnchorRect { x: 1473, y: 1036, width: 201, height: 40 };
        let c = AnchorRect { x: 1480, y: 1036, width: 200, height: 40 };
        assert!(a.within_hysteresis(b, 2));
        assert!(!a.within_hysteresis(c, 2));
    }

    #[test]
    fn speed_formatting_handles_auto_kb_mb_cleanly() {
        assert_eq!(format_speed(512.0, SpeedUnit::Auto), "0.5 K/s");
        assert_eq!(format_speed(2_097_152.0, SpeedUnit::Auto), "2.0 M/s");
        assert_eq!(format_speed(2_097_152.0, SpeedUnit::Kb), "2048 KB/s");
        assert_eq!(format_speed(2_097_152.0, SpeedUnit::Mb), "2.00 MB/s");
    }
}
