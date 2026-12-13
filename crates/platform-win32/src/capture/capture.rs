use super::*;
use std::{ffi::c_void, slice};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};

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

pub fn bmp_from_bgra(width: u32, height: u32, bgra: &[u8]) -> Result<Arc<[u8]>, String> {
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

pub fn capture_gdi(rect: &ActiveScreen) -> Result<(Arc<[u8]>, u32, u32), String> {
    unsafe {
        let desktop = GetDC(None);
        if desktop.0.is_null() {
            return Err("GetDC failed".into());
        }
        let memory = CreateCompatibleDC(Some(desktop));
        if memory.0.is_null() {
            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
            let _previous_state = ReleaseDC(None, desktop);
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
            if !(DeleteDC(memory)).as_bool() {
                tracing::warn!("DeleteDC failed");
            }
            // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
            let _previous_state = ReleaseDC(None, desktop);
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
        // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
        let _previous_state = SelectObject(memory, old);
        if !(DeleteObject(HGDIOBJ(bitmap.0))).as_bool() {
            tracing::warn!("DeleteObject failed");
        }
        if !(DeleteDC(memory)).as_bool() {
            tracing::warn!("DeleteDC failed");
        }
        // 返回值是先前状态、消息可用性或释放计数，不表示操作错误。
        let _previous_state = ReleaseDC(None, desktop);
        result
    }
}

pub fn capture_with_gdi_fallback<T>(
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
    manager: &mut dxgi_capture::CaptureManager,
    generation: u64,
    screen: ActiveScreen,
    require_fresh_frame: bool,
) -> Result<CaptureData, String> {
    let rect = dxgi_capture::MonitorRect {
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
        .and_then(|not_before| manager.capture(rect, 25, not_before))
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
    })
}

/// 零 BMP 编解码的原始 BGRA8 截屏结果（直接交给 `canvas_bridge::session_from_bgra` 与 UIA 元素探测）。
pub struct RawScreenCapture {
    pub frame: dxgi_capture::BgraFrame,
    pub screen: ActiveScreen,
    pub scale_factor: f64,
    pub window_candidates: Vec<window_candidates::WindowCandidate>,
    pub generation: u64,
    pub backend: &'static str,
}

fn capture_gdi_bgra(rect: &ActiveScreen) -> Result<dxgi_capture::BgraFrame, String> {
    unsafe {
        let desktop = GetDC(None);
        if desktop.0.is_null() {
            return Err("GetDC failed".into());
        }
        let memory = CreateCompatibleDC(Some(desktop));
        if memory.0.is_null() {
            let _previous_state = ReleaseDC(None, desktop);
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
            if !(DeleteDC(memory)).as_bool() {
                tracing::warn!("DeleteDC failed");
            }
            let _previous_state = ReleaseDC(None, desktop);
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
            let mut out = bytes.to_vec();
            for px in out.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Ok(dxgi_capture::BgraFrame {
                width: rect.physical_width,
                height: rect.physical_height,
                bytes: out,
            })
        });
        let _previous_state = SelectObject(memory, old);
        if !(DeleteObject(HGDIOBJ(bitmap.0))).as_bool() {
            tracing::warn!("DeleteObject failed");
        }
        if !(DeleteDC(memory)).as_bool() {
            tracing::warn!("DeleteDC failed");
        }
        let _previous_state = ReleaseDC(None, desktop);
        result
    }
}

pub fn capture_active_screen_bgra(
    manager: &mut dxgi_capture::CaptureManager,
    generation: u64,
) -> Result<RawScreenCapture, String> {
    let mut raw = capture_active_screen_bgra_fast(manager, generation)?;
    let t_cand = std::time::Instant::now();
    raw.window_candidates = window_candidates::candidates_for_monitor(
        raw.screen.physical_origin_x,
        raw.screen.physical_origin_y,
        raw.frame.width,
        raw.frame.height,
        raw.scale_factor,
    );
    tracing::debug!(
        target: "dock_mapper::capture_perf",
        candidates = raw.window_candidates.len(),
        elapsed_ms = t_cand.elapsed().as_secs_f64() * 1000.0,
        "window_candidates 扫描完成"
    );
    Ok(raw)
}

/// 极速首帧抓屏：仅执行 DXGI/GDI 像素回读，不阻塞扫描窗口候选与 UIA，供全屏覆盖层先上屏后再异步补齐窗口候选。
pub fn capture_active_screen_bgra_fast(
    manager: &mut dxgi_capture::CaptureManager,
    generation: u64,
) -> Result<RawScreenCapture, String> {
    let t0 = std::time::Instant::now();
    let screen = active_screen()?;
    let rect = dxgi_capture::MonitorRect {
        x: screen.physical_origin_x,
        y: screen.physical_origin_y,
        width: screen.physical_width,
        height: screen.physical_height,
    };
    let dxgi = manager.capture(rect, 35, None).map(|mut frame| {
        for px in frame.bytes.chunks_exact_mut(4) {
            px[3] = 255;
        }
        frame
    });
    let (frame, backend) = capture_with_gdi_fallback(dxgi, |error| {
        tracing::warn!(target: "dock_mapper::capture", %error, "falling back to native GDI BGRA capture");
        capture_gdi_bgra(&screen)
    })?;
    let scale_factor = frame.width as f64 / screen.bounds.width.max(1.0);
    tracing::debug!(
        target: "dock_mapper::capture_perf",
        backend,
        width = frame.width,
        height = frame.height,
        elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
        "capture_active_screen_bgra_fast 完成"
    );
    Ok(RawScreenCapture {
        frame,
        screen,
        scale_factor,
        window_candidates: Vec::new(),
        generation,
        backend,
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
