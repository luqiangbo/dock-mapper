pub mod capture;
pub mod clipboard;
pub mod cursor_capture;
pub mod dxgi_capture;
pub mod element_detection;
pub mod scheduled_capture;
pub mod shortcut;
pub mod window_candidates;
use crate::pin::Rect;
use std::{io::Cursor, sync::Arc, thread, time::Instant};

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
