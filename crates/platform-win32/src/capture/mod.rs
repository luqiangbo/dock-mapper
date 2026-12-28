pub mod capture;
pub mod clipboard;
pub mod cursor_capture;
pub mod dxgi_capture;
pub mod element_detection;
pub mod long_stitch;
pub mod scheduled_capture;
pub mod shortcut;
pub mod visual_element;
pub mod window_candidates;
use crate::pin::Rect;
use std::{io::Cursor, sync::Arc, thread};

#[derive(Clone)]
pub struct CaptureData {
    pub cursor: Option<cursor_capture::CursorCapture>,
    pub bmp: Arc<[u8]>,
    pub generation: u64,
    pub bounds: Rect,
    pub image_width: u32,
    pub image_height: u32,
    pub scale_factor: f64,
    pub screen_id: u32,
    pub physical_origin_x: i32,
    pub physical_origin_y: i32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub window_candidates: Vec<window_candidates::WindowCandidate>,
    pub backend: &'static str,
}

pub fn active_screen() -> Result<capture::ActiveScreen, String> {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::GetCursorPos},
    };
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) }.map_err(|e| e.to_string())?;
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(monitor, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
        return Err("无法读取显示器信息".into());
    }
    let mut dpi_x = 0;
    let mut dpi_y = 0;
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        .map_err(|e| e.to_string())?;
    let scale = f64::from(dpi_x) / 96.0;
    let rect = info.monitorInfo.rcMonitor;
    let name = String::from_utf16_lossy(
        &info.szDevice[..info
            .szDevice
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(info.szDevice.len())],
    );
    Ok(capture::ActiveScreen {
        id: capture::screen_identity(Some(&name), rect.left, rect.top),
        bounds: Rect {
            x: f64::from(rect.left) / scale,
            y: f64::from(rect.top) / scale,
            width: f64::from(rect.right - rect.left) / scale,
            height: f64::from(rect.bottom - rect.top) / scale,
        },
        physical_origin_x: rect.left,
        physical_origin_y: rect.top,
        physical_width: (rect.right - rect.left) as u32,
        physical_height: (rect.bottom - rect.top) as u32,
    })
}

/// 枚举当前桌面全部物理显示器及其 DPI 逻辑边界（用于跨多屏覆盖与 `Ctrl+A` 单屏/全屏选区）。
pub fn all_screens() -> Result<Vec<capture::ActiveScreen>, String> {
    use windows::Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::*,
        UI::HiDpi::*,
    };
    use windows::core::BOOL;

    unsafe extern "system" fn enum_proc(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = unsafe { &mut *(data.0 as *mut Vec<capture::ActiveScreen>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            let scale = (f64::from(dpi_x) / 96.0).max(0.5);
            let rect = info.monitorInfo.rcMonitor;
            let name = String::from_utf16_lossy(
                &info.szDevice[..info
                    .szDevice
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(info.szDevice.len())],
            );
            let w = (rect.right - rect.left).max(1) as u32;
            let h = (rect.bottom - rect.top).max(1) as u32;
            out.push(capture::ActiveScreen {
                id: capture::screen_identity(Some(&name), rect.left, rect.top),
                bounds: Rect {
                    x: f64::from(rect.left) / scale,
                    y: f64::from(rect.top) / scale,
                    width: f64::from(w) / scale,
                    height: f64::from(h) / scale,
                },
                physical_origin_x: rect.left,
                physical_origin_y: rect.top,
                physical_width: w,
                physical_height: h,
            });
        }
        BOOL(1)
    }

    let mut screens: Vec<capture::ActiveScreen> = Vec::new();
    let ptr = (&mut screens as *mut Vec<capture::ActiveScreen>) as isize;
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(ptr)) }.as_bool();
    if !ok || screens.is_empty() {
        return Ok(vec![active_screen()?]);
    }
    Ok(screens)
}
