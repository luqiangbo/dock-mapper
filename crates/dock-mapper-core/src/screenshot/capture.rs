use super::*;
use std::{ffi::c_void, slice};
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
    GetDC, GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC, HGDIOBJ, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[derive(Clone, Copy, Debug)]
pub struct ActiveScreen {
    pub id: u32,
    pub bounds: Rect,
    pub physical_origin_x: i32,
    pub physical_origin_y: i32,
    pub physical_width: u32,
    pub physical_height: u32,
}

pub fn screen_identity(name: Option<&str>, x: i32, y: i32) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    if let Some(name) = name {
        name.hash(&mut hash);
    } else {
        (x, y).hash(&mut hash);
    }
    hash.finish() as u32
}

fn monitor_scale_factor(hmonitor: HMONITOR) -> f64 {
    // Query per-monitor DPI dynamically from shcore.dll to avoid link-time feature drift.
    #[link(name = "shcore")]
    extern "system" {
        fn GetDpiForMonitor(
            hmonitor: HMONITOR,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }
    let mut dpi_x = 96_u32;
    let mut dpi_y = 96_u32;
    let hr = unsafe { GetDpiForMonitor(hmonitor, 0, &mut dpi_x, &mut dpi_y) };
    if hr == 0 && dpi_x > 0 {
        (dpi_x as f64 / 96.0).max(1.0)
    } else {
        1.0
    }
}

fn active_screen_from_hmonitor(hmonitor: HMONITOR) -> Option<ActiveScreen> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut MONITORINFO).as_bool() {
            return None;
        }
        let r = info.monitorInfo.rcMonitor;
        let width = (r.right - r.left).max(1) as u32;
        let height = (r.bottom - r.top).max(1) as u32;
        let scale = monitor_scale_factor(hmonitor);
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..end]);
        let name_opt = (!name.is_empty()).then_some(name.as_str());
        Some(ActiveScreen {
            id: screen_identity(name_opt, r.left, r.top),
            bounds: Rect {
                x: r.left as f64 / scale,
                y: r.top as f64 / scale,
                width: width as f64 / scale,
                height: height as f64 / scale,
            },
            physical_origin_x: r.left,
            physical_origin_y: r.top,
            physical_width: width,
            physical_height: height,
        })
    }
}

pub fn list_screens() -> Vec<ActiveScreen> {
    unsafe extern "system" fn enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<ActiveScreen>);
        if let Some(screen) = active_screen_from_hmonitor(hmonitor) {
            out.push(screen);
        }
        BOOL(1)
    }
    let mut screens = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&mut screens as *mut Vec<ActiveScreen>) as isize),
        );
    }
    screens
}

pub fn screen_by_id(target_id: u32) -> Result<ActiveScreen, String> {
    list_screens()
        .into_iter()
        .find(|s| s.id == target_id)
        .ok_or_else(|| "预设所属显示器当前不可用，请检查显示器连接或重新选择区域".into())
}

pub fn active_screen() -> Result<ActiveScreen, String> {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let hmonitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY) };
    active_screen_from_hmonitor(hmonitor)
        .or_else(|| list_screens().into_iter().next())
        .ok_or_else(|| "No Windows monitor is available".to_string())
}

pub(super) fn bmp_from_bgra(width: u32, height: u32, bgra: &[u8]) -> Result<Arc<[u8]>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|value| value.checked_mul(4))
        .ok_or_else(|| "Screenshot is too large".to_string())?;
    if width == 0 || height == 0 || bgra.len() != expected {
        return Err("Invalid BGRA screenshot buffer".into());
    }
    let file_size = 54_usize
        .checked_add(expected)
        .ok_or_else(|| "Screenshot BMP is too large".to_string())?;
    let mut bytes = Vec::with_capacity(file_size);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&(file_size as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&(54_u32).to_le_bytes());
    bytes.extend_from_slice(&(40_u32).to_le_bytes());
    bytes.extend_from_slice(&(width as i32).to_le_bytes());
    bytes.extend_from_slice(&(-(height as i32)).to_le_bytes());
    bytes.extend_from_slice(&(1_u16).to_le_bytes());
    bytes.extend_from_slice(&(32_u16).to_le_bytes());
    bytes.extend_from_slice(&(0_u32).to_le_bytes());
    bytes.extend_from_slice(&(expected as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    // Desktop pixels are opaque. GDI leaves the unused DIB alpha channel at
    // zero; mixed alpha values otherwise make parts of the BMP transparent in WebView2.
    // Single-pass copy + opaque alpha fill halves memory bandwidth and auto-vectorizes under opt-level=3.
    let pixel_offset = bytes.len();
    bytes.resize(file_size, 0);
    for (dst, src) in bytes[pixel_offset..]
        .chunks_exact_mut(4)
        .zip(bgra.chunks_exact(4))
    {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = 255;
    }
    Ok(Arc::from(bytes.into_boxed_slice()))
}

fn is_blank_bgra(width: u32, height: u32, pixels: &[u8]) -> bool {
    if width < 2 || height < 2 {
        return true;
    }
    // Only treat an unrendered all-black buffer (e.g. protected/secure desktop) as blank.
    // Solid non-black screens (white documents, solid wallpapers, dark-gray editors) are valid.
    for pixel in pixels
        .chunks_exact(4)
        .step_by(((width as usize * height as usize) / 600).max(1))
    {
        if pixel[0] > 2 || pixel[1] > 2 || pixel[2] > 2 {
            return false;
        }
    }
    true
}

pub(super) fn capture_gdi(rect: &ActiveScreen) -> Result<(Arc<[u8]>, u32, u32), String> {
    unsafe {
        let desktop = GetDC(None);
        if desktop.0.is_null() {
            return Err("GetDC failed".into());
        }
        let memory = CreateCompatibleDC(Some(desktop));
        if memory.0.is_null() {
            let _ = ReleaseDC(None, desktop);
            return Err("CreateCompatibleDC failed".into());
        }
        let mut pixels: *mut c_void = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rect.physical_width as i32,
                biHeight: -(rect.physical_height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
            .map_err(|error| error.to_string())?;
        if bitmap.0.is_null() || pixels.is_null() {
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(None, desktop);
            return Err("CreateDIBSection failed".into());
        }
        let old = SelectObject(memory, HGDIOBJ(bitmap.0));
        let result = BitBlt(
            memory,
            0,
            0,
            rect.physical_width as i32,
            rect.physical_height as i32,
            Some(desktop),
            rect.physical_origin_x,
            rect.physical_origin_y,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|error| error.to_string())
        .and_then(|_| {
            let length = rect.physical_width as usize * rect.physical_height as usize * 4;
            let bytes = slice::from_raw_parts(pixels.cast::<u8>(), length);
            if is_blank_bgra(rect.physical_width, rect.physical_height, bytes) {
                return Err("Screen capture returned a blank image".into());
            }
            Ok((
                bmp_from_bgra(rect.physical_width, rect.physical_height, bytes)?,
                rect.physical_width,
                rect.physical_height,
            ))
        });
        let _ = SelectObject(memory, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(None, desktop);
        result
    }
}

/// Captures an arbitrary physical desktop rectangle directly into an `RgbaImage`
/// (single-pass BGRA→RGBA swap, zero intermediate BMP/PNG encoding) for Scroll Stitch & GIF recording.
pub fn capture_region_rgba(x: i32, y: i32, width: u32, height: u32) -> Result<image::RgbaImage, String> {
    if width < 2 || height < 2 {
        return Err("捕获区域过小".into());
    }
    super::capture_limits::validate_source(width,height)?;
    let checked_len=super::capture_limits::rgba_bytes(width,height)?;
    unsafe {
        let desktop = GetDC(None);
        if desktop.0.is_null() {
            return Err("GetDC failed".into());
        }
        let memory = CreateCompatibleDC(Some(desktop));
        if memory.0.is_null() {
            let _ = ReleaseDC(None, desktop);
            return Err("CreateCompatibleDC failed".into());
        }
        let mut pixels: *mut c_void = std::ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let bitmap = match CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
            Ok(bitmap)=>bitmap,
            Err(error)=>{let _=DeleteDC(memory);let _=ReleaseDC(None,desktop);return Err(error.to_string());}
        };
        if bitmap.0.is_null() || pixels.is_null() {
            if !bitmap.0.is_null(){let _=DeleteObject(HGDIOBJ(bitmap.0));}
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(None, desktop);
            return Err("CreateDIBSection failed".into());
        }
        let old = SelectObject(memory, HGDIOBJ(bitmap.0));
        let result = BitBlt(
            memory,
            0,
            0,
            width as i32,
            height as i32,
            Some(desktop),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|error| error.to_string())
        .and_then(|_| {
            let len = checked_len;
            let src = slice::from_raw_parts(pixels.cast::<u8>(), len);
            let mut rgba=Vec::new();
            rgba.try_reserve_exact(len).map_err(|_|"区域缓冲分配失败".to_string())?;
            rgba.resize(len,0_u8);
            for (d, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
            image::RgbaImage::from_raw(width, height, rgba)
                .ok_or_else(|| "构造区域图像缓冲失败".to_string())
        });
        let _ = SelectObject(memory, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(None, desktop);
        result
    }
}

pub(super) fn capture_with_gdi_fallback<T>(
    primary: Result<T, String>,
    fallback: impl FnOnce(&str) -> Result<T, String>,
) -> Result<(T, &'static str), String> {
    match primary {
        Ok(frame) => Ok((frame, "dxgi")),
        Err(dxgi_error) => fallback(&dxgi_error)
            .map(|frame| (frame, "gdi"))
            .map_err(|gdi_error| {
                format!("DXGI 捕获失败：{dxgi_error}；GDI 兼容回退失败：{gdi_error}")
            }),
    }
}

pub fn capture_active_screen(
    session: &CaptureSessionState,
    generation: u64,
    screen: ActiveScreen,
    require_fresh_frame: bool,
) -> Result<CaptureData, String> {
    let rect = crate::dxgi_capture::MonitorRect {
        x: screen.physical_origin_x,
        y: screen.physical_origin_y,
        width: screen.physical_width,
        height: screen.physical_height,
    };
    let freshness = if require_fresh_frame {
        let mut not_before = 0;
        unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut not_before) }
            .map(|_| Some(not_before))
            .map_err(|error| format!("读取截图帧时钟失败：{error}"))
    } else {
        Ok(None)
    };
    let dxgi = freshness
        .and_then(|not_before| {
            session
                .dxgi_capture
                .try_lock()
                .map_err(|_| "DXGI 正忙或正在预热，改用兼容截图".to_string())
                .and_then(|mut capture| capture.capture(rect, 25, not_before))
        })
        .and_then(|frame| {
            Ok((
                bmp_from_bgra(frame.width, frame.height, &frame.bytes)?,
                frame.width,
                frame.height,
            ))
        });
    let ((bmp, image_width, image_height), backend) = capture_with_gdi_fallback(dxgi, |error| {
        tracing::warn!(target: "dock_mapper::capture", %error, "falling back to native GDI capture");
        capture_gdi(&screen)
    })?;
    let scale_factor = image_width as f64 / screen.bounds.width.max(1.0);
    let window_candidates = window_candidates::candidates_for_monitor(
        screen.physical_origin_x,
        screen.physical_origin_y,
        image_width,
        image_height,
        scale_factor,
    );
    let cursor = cursor_capture::capture(screen.physical_origin_x, screen.physical_origin_y)
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "鼠标图像捕获失败");
            None
        });
    Ok(CaptureData {
        cursor,
        bmp,
        generation,
        bounds: screen.bounds,
        image_width,
        image_height,
        scale_factor,
        screen_id: screen.id,
        physical_origin_x: screen.physical_origin_x,
        physical_origin_y: screen.physical_origin_y,
        physical_width: image_width,
        physical_height: image_height,
        window_candidates,
        backend,
        mode: CaptureMode::Screenshot,
    })
}

#[cfg(test)]
mod monitor_identity_tests {
    use super::*;
    #[test]
    fn prewarmed_and_captured_monitor_keep_the_same_identity_after_geometry_changes() {
        let warmed = screen_identity(Some("DISPLAY1"), 0, 0);
        assert_eq!(warmed, screen_identity(Some("DISPLAY1"), -1920, 200));
        assert_ne!(warmed, screen_identity(Some("DISPLAY2"), 0, 0));
        assert_eq!(
            screen_identity(None, -1920, 0),
            screen_identity(None, -1920, 0)
        );
        assert_ne!(screen_identity(None, 0, 0), screen_identity(None, -1920, 0));
    }

    #[test]
    fn solid_non_black_screens_are_not_rejected_as_blank() {
        let solid_white = vec![255_u8; 4 * 10 * 10];
        let solid_dark_gray = [30_u8, 30, 30, 0].repeat(100);
        let all_black = vec![0_u8; 4 * 10 * 10];
        assert!(!is_blank_bgra(10, 10, &solid_white));
        assert!(!is_blank_bgra(10, 10, &solid_dark_gray));
        assert!(is_blank_bgra(10, 10, &all_black));
    }
}
