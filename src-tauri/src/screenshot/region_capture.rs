use super::*;
use image::RgbaImage;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{PhysicalPosition, PhysicalSize};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HGDIOBJ,
    SRCCOPY,
};

const BAR_WINDOW_LABEL: &str = "region_capture_bar";
const FRAME_WINDOW_LABEL: &str = "region_capture_frame";
const FRAME_OUTSET_PX: i32 = 3;
const BAR_LOGICAL_WIDTH: f64 = 660.0;
const BAR_LOGICAL_HEIGHT: f64 = 60.0;
const BAR_EXPANDED_HEIGHT: f64 = 304.0;
const DEFAULT_GIF_FPS: u32 = 10;
const GIF_MAX_FRAMES: usize = 300; // 30s safety cap (pauses instead of auto-saving)
const GIF_MAX_WIDTH: u32 = 720;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionCaptureMode {
    LongScreenshot,
    GifRecord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionCapturePhase {
    Idle,
    Ready,
    Running,
    Paused,
    Encoding,
    Done,
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionCaptureStatus {
    pub session_id: u64,
    pub mode: RegionCaptureMode,
    pub phase: RegionCapturePhase,
    pub width: u32,
    pub height: u32,
    pub frame_count: u32,
    pub elapsed_ms: u64,
    pub fps: u32,
    pub preview_revision: u64,
    pub byte_size: Option<usize>,
    pub notice: Option<String>,
    pub error: Option<String>,
}

struct RegionSession {
    session_id: u64,
    mode: RegionCaptureMode,
    phase: RegionCapturePhase,
    rect: (i32, i32, u32, u32),
    scale: f64,
    screen_bounds: [i32; 4],
    accumulated: Option<RgbaImage>,
    stitched_count: u32,
    gif_frames: Vec<RgbaImage>,
    gif_fps: u32,
    preview_revision: u64,
    elapsed_ms: u64,
    encoded_bytes: Option<Vec<u8>>,
    notice: Option<String>,
    error: Option<String>,
}

impl Default for RegionSession {
    fn default() -> Self {
        Self {
            session_id: 0,
            mode: RegionCaptureMode::LongScreenshot,
            phase: RegionCapturePhase::Idle,
            rect: (0, 0, 0, 0),
            scale: 1.0,
            screen_bounds: [0, 0, 1920, 1080],
            accumulated: None,
            stitched_count: 0,
            gif_frames: Vec::new(),
            gif_fps: DEFAULT_GIF_FPS,
            preview_revision: 0,
            elapsed_ms: 0,
            encoded_bytes: None,
            notice: None,
            error: None,
        }
    }
}

impl RegionSession {
    fn status(&self) -> RegionCaptureStatus {
        let (width, height) = match self.mode {
            RegionCaptureMode::LongScreenshot => self
                .accumulated
                .as_ref()
                .map(|img| (img.width(), img.height()))
                .unwrap_or((self.rect.2, self.rect.3)),
            RegionCaptureMode::GifRecord => (self.rect.2, self.rect.3),
        };
        let frame_count = match self.mode {
            RegionCaptureMode::LongScreenshot => self.stitched_count,
            RegionCaptureMode::GifRecord => self.gif_frames.len() as u32,
        };
        RegionCaptureStatus {
            session_id: self.session_id,
            mode: self.mode,
            phase: self.phase,
            width,
            height,
            frame_count,
            elapsed_ms: self.elapsed_ms,
            fps: self.gif_fps,
            preview_revision: self.preview_revision,
            byte_size: self.encoded_bytes.as_ref().map(Vec::len),
            notice: self.notice.clone(),
            error: self.error.clone(),
        }
    }

    fn clear_buffers(&mut self) {
        self.accumulated = None;
        self.stitched_count = 0;
        self.gif_frames.clear();
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.elapsed_ms = 0;
        self.encoded_bytes = None;
        self.notice = None;
        self.error = None;
    }
}

#[derive(Default)]
pub struct RegionCaptureState {
    inner: Mutex<RegionSession>,
}

impl RegionCaptureState {
    fn lock(&self) -> MutexGuard<'_, RegionSession> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn emit_status(app: &AppHandle, status: &RegionCaptureStatus) {
    let _ = app.emit_to(BAR_WINDOW_LABEL, "region-capture-status", status);
    let _ = app.emit_to(FRAME_WINDOW_LABEL, "region-capture-status", status);
}

fn capture_rect_rgba(abs_x: i32, abs_y: i32, width: u32, height: u32) -> Result<RgbaImage, String> {
    if width == 0 || height == 0 {
        return Err("录制区域尺寸无效".into());
    }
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
        let mut pixels: *mut std::ffi::c_void = std::ptr::null_mut();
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
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
            .map_err(|error| error.to_string())?;
        if bitmap.0.is_null() || pixels.is_null() {
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(None, desktop);
            return Err("CreateDIBSection failed".into());
        }
        let old = SelectObject(memory, HGDIOBJ(bitmap.0));
        let res = BitBlt(
            memory,
            0,
            0,
            width as i32,
            height as i32,
            Some(desktop),
            abs_x,
            abs_y,
            SRCCOPY | CAPTUREBLT,
        )
        .map_err(|error| error.to_string())
        .and_then(|_| {
            let len = width as usize * height as usize * 4;
            let bgra = std::slice::from_raw_parts(pixels.cast::<u8>(), len);
            let mut rgba = Vec::with_capacity(len);
            for chunk in bgra.chunks_exact(4) {
                rgba.push(chunk[2]);
                rgba.push(chunk[1]);
                rgba.push(chunk[0]);
                rgba.push(255);
            }
            RgbaImage::from_raw(width, height, rgba)
                .ok_or_else(|| "构造 RGBA 图像失败".to_string())
        });
        let _ = SelectObject(memory, old);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(None, desktop);
        res
    }
}

fn resolve_abs_rect(
    app: &AppHandle,
    generation: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<((i32, i32, u32, u32), f64, [i32; 4]), String> {
    let state = app.state::<AppState>();
    let guard = state.capture.lock_or_recover();
    let capture = guard
        .as_ref()
        .filter(|c| c.generation == generation)
        .ok_or_else(|| "当前截图会话已过期，请重新发起".to_string())?;
    let rel_x = x.clamp(0, capture.physical_width.saturating_sub(16) as i32);
    let rel_y = y.clamp(0, capture.physical_height.saturating_sub(16) as i32);
    let max_w = capture.physical_width.saturating_sub(rel_x as u32).max(16);
    let max_h = capture.physical_height.saturating_sub(rel_y as u32).max(16);
    let w = width.clamp(16, max_w);
    let h = height.clamp(16, max_h);
    let bounds = [
        capture.physical_origin_x,
        capture.physical_origin_y,
        capture.physical_origin_x + capture.physical_width as i32,
        capture.physical_origin_y + capture.physical_height as i32,
    ];
    Ok((
        (
            capture.physical_origin_x + rel_x,
            capture.physical_origin_y + rel_y,
            w,
            h,
        ),
        capture.scale_factor.max(1.0),
        bounds,
    ))
}

fn calculate_bar_position(
    rect: (i32, i32, u32, u32),
    bar_w: i32,
    bar_h: i32,
    screen_bounds: [i32; 4],
) -> (i32, i32) {
    let (rx, ry, rw, rh) = rect;
    let [left, top, right, bottom] = screen_bounds;
    let gap = 12;
    let margin = 8;
    let min_x = left + margin;
    let max_x = (right - bar_w - margin).max(min_x);
    let min_y = top + margin;
    let max_y = (bottom - bar_h - margin).max(min_y);
    let centered_x = rx + (rw as i32 - bar_w) / 2;
    let below_y = ry + rh as i32 + gap;
    let above_y = ry - bar_h - gap;
    let preferred_y = if below_y + bar_h + margin <= bottom {
        below_y
    } else if above_y >= top + margin {
        above_y
    } else {
        max_y
    };
    (centered_x.clamp(min_x, max_x), preferred_y.clamp(min_y, max_y))
}

fn show_control_bar(
    app: &AppHandle,
    rect: (i32, i32, u32, u32),
    scale: f64,
    screen_bounds: [i32; 4],
) -> Result<(), String> {
    let bar_w = (BAR_LOGICAL_WIDTH * scale).round() as i32;
    let bar_h = (BAR_LOGICAL_HEIGHT * scale).round() as i32;
    let (bx, by) = calculate_bar_position(rect, bar_w, bar_h, screen_bounds);

    let window = if let Some(existing) = app.get_webview_window(BAR_WINDOW_LABEL) {
        existing
    } else {
        WebviewWindowBuilder::new(
            app,
            BAR_WINDOW_LABEL,
            WebviewUrl::App("region-capture.html".into()),
        )
        .title("DockMapper 捕获控制")
        .inner_size(BAR_LOGICAL_WIDTH, BAR_LOGICAL_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .content_protected(true)
        .visible(false)
        .build()
        .map_err(|error| format!("创建捕获控制条窗口失败：{error}"))?
    };

    let _ = window.set_size(PhysicalSize::new(bar_w as u32, bar_h as u32));
    let _ = window.set_position(PhysicalPosition::new(bx, by));
    let _ = window.show();
    Ok(())
}

fn show_region_frame(app: &AppHandle, rect: (i32, i32, u32, u32)) -> Result<(), String> {
    let (rx, ry, rw, rh) = rect;
    let fx = rx - FRAME_OUTSET_PX;
    let fy = ry - FRAME_OUTSET_PX;
    let fw = rw + (FRAME_OUTSET_PX * 2) as u32;
    let fh = rh + (FRAME_OUTSET_PX * 2) as u32;

    let window = if let Some(existing) = app.get_webview_window(FRAME_WINDOW_LABEL) {
        existing
    } else {
        WebviewWindowBuilder::new(
            app,
            FRAME_WINDOW_LABEL,
            WebviewUrl::App("region-capture-frame.html".into()),
        )
        .title("DockMapper 捕获框")
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .focusable(false)
        .content_protected(true)
        .visible(false)
        .build()
        .map_err(|error| format!("创建捕获边框窗口失败：{error}"))?
    };

    let _ = window.set_ignore_cursor_events(true);
    let _ = window.set_size(PhysicalSize::new(fw, fh));
    let _ = window.set_position(PhysicalPosition::new(fx, fy));
    let _ = window.show();
    Ok(())
}

fn hide_control_bar(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(BAR_WINDOW_LABEL) {
        let _ = window.hide();
    }
    if let Some(frame) = app.get_webview_window(FRAME_WINDOW_LABEL) {
        let _ = frame.hide();
    }
}

fn is_escape_key_down() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
        (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

fn spawn_capture_worker(app: AppHandle, session_id: u64) {
    thread::spawn(move || {
        // Wait briefly for the full-screen overlay to disappear cleanly.
        thread::sleep(Duration::from_millis(180));
        let mut last_tick = Instant::now();
        let mut esc_was_down = is_escape_key_down();

        loop {
            let (mode, phase, rect) = {
                let state = app.state::<RegionCaptureState>();
                let guard = state.lock();
                if guard.session_id != session_id {
                    break;
                }
                (guard.mode, guard.phase, guard.rect)
            };

            if matches!(
                phase,
                RegionCapturePhase::Idle
                    | RegionCapturePhase::Encoding
                    | RegionCapturePhase::Done
                    | RegionCapturePhase::Error
            ) {
                break;
            }

            let esc_down = is_escape_key_down();
            if esc_down && !esc_was_down {
                let state = app.state::<RegionCaptureState>();
                let status = {
                    let mut guard = state.lock();
                    if guard.session_id != session_id {
                        break;
                    }
                    guard.session_id = guard.session_id.wrapping_add(1).max(1);
                    guard.clear_buffers();
                    guard.phase = RegionCapturePhase::Idle;
                    guard.status()
                };
                emit_status(&app, &status);
                hide_control_bar(&app);
                break;
            }
            esc_was_down = esc_down;

            if phase != RegionCapturePhase::Running {
                last_tick = Instant::now();
                thread::sleep(Duration::from_millis(60));
                continue;
            }

            let step_start = Instant::now();
            match mode {
                RegionCaptureMode::LongScreenshot => {
                    if let Ok(frame) = capture_rect_rgba(rect.0, rect.1, rect.2, rect.3) {
                        let status_opt = {
                            let state = app.state::<RegionCaptureState>();
                            let mut guard = state.lock();
                            if guard.session_id != session_id
                                || guard.phase != RegionCapturePhase::Running
                            {
                                None
                            } else if let Some(acc) = guard.accumulated.as_ref() {
                                if acc.height() >= stitch::MAX_LONG_SCREENSHOT_HEIGHT {
                                    guard.phase = RegionCapturePhase::Paused;
                                    guard.notice = Some(
                                        "已达到最大拼接高度上限，请点击「完成」或「取消」".into(),
                                    );
                                    Some(guard.status())
                                } else if let Some(stitched) = stitch::stitch_vertical(acc, &frame) {
                                    guard.accumulated = Some(stitched);
                                    guard.stitched_count += 1;
                                    guard.preview_revision = guard.preview_revision.wrapping_add(1);
                                    Some(guard.status())
                                } else {
                                    None
                                }
                            } else {
                                guard.accumulated = Some(frame);
                                guard.stitched_count = 1;
                                guard.preview_revision = guard.preview_revision.wrapping_add(1);
                                Some(guard.status())
                            }
                        };
                        if let Some(status) = status_opt {
                            emit_status(&app, &status);
                        }
                    }
                    let wait = Duration::from_millis(200).saturating_sub(step_start.elapsed());
                    if !wait.is_zero() {
                        thread::sleep(wait);
                    }
                }
                RegionCaptureMode::GifRecord => {
                    let delta = last_tick.elapsed().as_millis() as u64;
                    last_tick = Instant::now();
                    if let Ok(raw) = capture_rect_rgba(rect.0, rect.1, rect.2, rect.3) {
                        let frame = if raw.width() > GIF_MAX_WIDTH {
                            let target_h = ((raw.height() as f64 * f64::from(GIF_MAX_WIDTH))
                                / f64::from(raw.width()))
                            .round()
                            .max(16.0) as u32;
                            image::imageops::resize(
                                &raw,
                                GIF_MAX_WIDTH,
                                target_h,
                                image::imageops::FilterType::Triangle,
                            )
                        } else {
                            raw
                        };
                        let status_opt = {
                            let state = app.state::<RegionCaptureState>();
                            let mut guard = state.lock();
                            if guard.session_id != session_id
                                || guard.phase != RegionCapturePhase::Running
                            {
                                None
                            } else {
                                guard.gif_frames.push(frame);
                                guard.elapsed_ms = guard.elapsed_ms.saturating_add(delta.min(250));
                                if guard.gif_frames.len() >= GIF_MAX_FRAMES {
                                    guard.phase = RegionCapturePhase::Paused;
                                    guard.notice = Some(
                                        "已达 30 秒录制上限并暂停，请点击「完成」编码保存或「取消」"
                                            .into(),
                                    );
                                }
                                Some(guard.status())
                            }
                        };
                        if let Some(status) = status_opt {
                            emit_status(&app, &status);
                        }
                    }
                    let fps = {
                        let state = app.state::<RegionCaptureState>();
                        let fps = state.lock().gif_fps;
                        fps.clamp(5, 15)
                    };
                    let interval = Duration::from_millis(1000 / u64::from(fps));
                    let wait = interval.saturating_sub(step_start.elapsed());
                    if !wait.is_zero() {
                        thread::sleep(wait);
                    }
                }
            }
        }
    });
}

#[tauri::command]
pub async fn open_region_capture_bar(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
    generation: u64,
    mode: RegionCaptureMode,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<RegionCaptureStatus, String> {
    let (rect, scale, screen_bounds) = resolve_abs_rect(&app, generation, x, y, width, height)?;
    tracing::info!(
        target: "dock_mapper::screenshot",
        ?mode,
        generation,
        ?rect,
        scale,
        "opening region capture control bar"
    );
    hide_overlay_for_commit(&app);
    finish_overlay_commit(&app);

    let (session_id, status) = {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.mode = mode;
        guard.rect = rect;
        guard.scale = scale;
        guard.screen_bounds = screen_bounds;
        guard.clear_buffers();
        guard.phase = match mode {
            // Long screenshot starts listening for manual user scrolling immediately.
            RegionCaptureMode::LongScreenshot => RegionCapturePhase::Running,
            // GIF waits in Ready state until the user explicitly clicks Start.
            RegionCaptureMode::GifRecord => RegionCapturePhase::Ready,
        };
        (guard.session_id, guard.status())
    };

    if let Err(error) = show_region_frame(&app, rect) {
        tracing::warn!(target: "dock_mapper::screenshot", %error, "显示捕获边框窗口失败");
    }
    if let Err(error) = show_control_bar(&app, rect, scale, screen_bounds) {
        tracing::error!(target: "dock_mapper::screenshot", %error, "显示捕获控制条失败");
        return Err(error);
    }
    emit_status(&app, &status);
    spawn_capture_worker(app, session_id);
    Ok(status)
}

#[tauri::command]
pub fn capture_region_step(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<RegionCaptureStatus, String> {
    let (session_id, mode, rect) = {
        let guard = region_state.lock();
        if guard.mode != RegionCaptureMode::LongScreenshot {
            return Err("仅长截图模式支持手动拍一屏".into());
        }
        if !matches!(
            guard.phase,
            RegionCapturePhase::Ready | RegionCapturePhase::Running | RegionCapturePhase::Paused
        ) {
            return Ok(guard.status());
        }
        (guard.session_id, guard.mode, guard.rect)
    };
    let _ = mode;
    let frame = capture_rect_rgba(rect.0, rect.1, rect.2, rect.3)?;
    let status = {
        let mut guard = region_state.lock();
        if guard.session_id != session_id {
            return Ok(guard.status());
        }
        if let Some(acc) = guard.accumulated.as_ref() {
            if let Some(stitched) = stitch::stitch_vertical(acc, &frame) {
                guard.accumulated = Some(stitched);
                guard.stitched_count += 1;
                guard.preview_revision = guard.preview_revision.wrapping_add(1);
                guard.notice = None;
            } else {
                guard.notice = Some("未检测到新滚动内容，请先向下滚动后再试".into());
            }
        } else {
            guard.accumulated = Some(frame);
            guard.stitched_count = 1;
            guard.preview_revision = guard.preview_revision.wrapping_add(1);
            guard.notice = None;
        }
        guard.status()
    };
    emit_status(&app, &status);
    Ok(status)
}

#[tauri::command]
pub fn get_region_capture_status(
    region_state: State<'_, RegionCaptureState>,
) -> RegionCaptureStatus {
    region_state.lock().status()
}

#[tauri::command]
pub fn start_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<RegionCaptureStatus, String> {
    let status = {
        let mut guard = region_state.lock();
        if matches!(
            guard.phase,
            RegionCapturePhase::Ready | RegionCapturePhase::Paused
        ) {
            guard.notice = None;
            guard.error = None;
            guard.phase = RegionCapturePhase::Running;
        }
        guard.status()
    };
    emit_status(&app, &status);
    Ok(status)
}

#[tauri::command]
pub fn pause_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<RegionCaptureStatus, String> {
    let status = {
        let mut guard = region_state.lock();
        if guard.phase == RegionCapturePhase::Running {
            guard.phase = RegionCapturePhase::Paused;
        }
        guard.status()
    };
    emit_status(&app, &status);
    Ok(status)
}

#[tauri::command]
pub fn reset_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<RegionCaptureStatus, String> {
    let (session_id, status) = {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.clear_buffers();
        guard.phase = match guard.mode {
            RegionCaptureMode::LongScreenshot => RegionCapturePhase::Running,
            RegionCaptureMode::GifRecord => RegionCapturePhase::Ready,
        };
        (guard.session_id, guard.status())
    };
    emit_status(&app, &status);
    spawn_capture_worker(app, session_id);
    Ok(status)
}

#[tauri::command]
pub fn set_region_capture_fps(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
    fps: u32,
) -> Result<RegionCaptureStatus, String> {
    let status = {
        let mut guard = region_state.lock();
        guard.gif_fps = fps.clamp(5, 15);
        guard.status()
    };
    emit_status(&app, &status);
    Ok(status)
}

#[tauri::command]
pub fn set_region_capture_preview_open(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
    open: bool,
) -> Result<(), String> {
    let (rect, scale, screen_bounds) = {
        let guard = region_state.lock();
        (guard.rect, guard.scale, guard.screen_bounds)
    };
    if let Some(window) = app.get_webview_window(BAR_WINDOW_LABEL) {
        let bar_w = (BAR_LOGICAL_WIDTH * scale).round() as i32;
        let bar_h = ((if open { BAR_EXPANDED_HEIGHT } else { BAR_LOGICAL_HEIGHT }) * scale).round() as i32;
        let (bx, by) = calculate_bar_position(rect, bar_w, bar_h, screen_bounds);
        let _ = window.set_size(PhysicalSize::new(bar_w as u32, bar_h as u32));
        let _ = window.set_position(PhysicalPosition::new(bx, by));
    }
    Ok(())
}

#[tauri::command]
pub async fn get_region_capture_preview(
    region_state: State<'_, RegionCaptureState>,
) -> Result<tauri::ipc::Response, String> {
    let (mode, encoded, accumulated) = {
        let guard = region_state.lock();
        (guard.mode, guard.encoded_bytes.clone(), guard.accumulated.clone())
    };
    if let Some(bytes) = encoded {
        return Ok(tauri::ipc::Response::new(bytes));
    }
    if mode == RegionCaptureMode::LongScreenshot {
        if let Some(img) = accumulated {
            let png_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
                let preview_img = if img.width() > 360 {
                    let target_h = ((img.height() as f64 * 360.0) / img.width() as f64)
                        .round()
                        .max(16.0) as u32;
                    image::imageops::resize(&img, 360, target_h, image::imageops::FilterType::Triangle)
                } else {
                    img
                };
                let mut png_bytes =
                    Vec::with_capacity((preview_img.width() * preview_img.height()) as usize);
                let encoder = image::codecs::png::PngEncoder::new_with_quality(
                    &mut png_bytes,
                    image::codecs::png::CompressionType::Fast,
                    image::codecs::png::FilterType::Sub,
                );
                image::ImageEncoder::write_image(
                    encoder,
                    preview_img.as_raw(),
                    preview_img.width(),
                    preview_img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|error| format!("生成长截图预览失败：{error}"))?;
                Ok(png_bytes)
            })
            .await
            .map_err(|error| format!("长截图预览后台任务失败：{error}"))??;
            return Ok(tauri::ipc::Response::new(png_bytes));
        }
    }
    Ok(tauri::ipc::Response::new(Vec::new()))
}

#[tauri::command]
pub async fn finish_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<RegionCaptureStatus, String> {
    let (session_id, mode, accumulated, gif_frames, rect, gif_fps) = {
        let mut guard = region_state.lock();
        if matches!(
            guard.phase,
            RegionCapturePhase::Idle | RegionCapturePhase::Encoding
        ) {
            return Ok(guard.status());
        }
        guard.phase = RegionCapturePhase::Encoding;
        guard.notice = None;
        guard.error = None;
        let status = guard.status();
        emit_status(&app, &status);
        let gif_fps = guard.gif_fps;
        (
            guard.session_id,
            guard.mode,
            guard.accumulated.clone(),
            guard.gif_frames.clone(),
            guard.rect,
            gif_fps,
        )
    };

    let encoded = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        match mode {
            RegionCaptureMode::LongScreenshot => {
                let img = match accumulated {
                    Some(img) => img,
                    None => capture_rect_rgba(rect.0, rect.1, rect.2, rect.3)?,
                };
                let mut png_bytes = Vec::with_capacity((img.width() * img.height()) as usize);
                let encoder = image::codecs::png::PngEncoder::new_with_quality(
                    &mut png_bytes,
                    image::codecs::png::CompressionType::Fast,
                    image::codecs::png::FilterType::Sub,
                );
                image::ImageEncoder::write_image(
                    encoder,
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|error| format!("编码长截图 PNG 失败：{error}"))?;
                Ok(png_bytes)
            }
            RegionCaptureMode::GifRecord => {
                if gif_frames.is_empty() {
                    return Err("尚未录制到任何帧，请先点击「开始录制」".into());
                }
                let delay_cs = (100 / gif_fps.clamp(5, 15)).max(6) as u16;
                gif_recorder::encode_gif_frames(&gif_frames, delay_cs)
            }
        }
    })
    .await
    .map_err(|error| format!("编码任务执行失败：{error}"))?;

    let status = {
        let mut guard = region_state.lock();
        if guard.session_id != session_id {
            return Ok(guard.status());
        }
        match encoded {
            Ok(bytes) => {
                guard.encoded_bytes = Some(bytes);
                guard.preview_revision = guard.preview_revision.wrapping_add(1);
                guard.phase = RegionCapturePhase::Done;
            }
            Err(err) => {
                guard.error = Some(err);
                guard.phase = RegionCapturePhase::Error;
            }
        }
        guard.status()
    };
    emit_status(&app, &status);
    Ok(status)
}

#[tauri::command]
pub async fn save_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
    config_state: State<'_, crate::AppState>,
) -> Result<bool, String> {
    let (mode, bytes) = {
        let guard = region_state.lock();
        let bytes = guard
            .encoded_bytes
            .clone()
            .ok_or_else(|| "尚未生成可保存的文件，请先点击「完成」".to_string())?;
        (guard.mode, bytes)
    };

    let save_directory = config_state
        .config
        .lock()
        .ok()
        .and_then(|c| c.screenshot_config.save_directory.clone());

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (title, filename, filter_name, ext) = match mode {
        RegionCaptureMode::LongScreenshot => (
            "保存长截图",
            format!("DockMapper_Long_{stamp}.png"),
            "PNG 图片",
            "png",
        ),
        RegionCaptureMode::GifRecord => (
            "保存 GIF 录屏",
            format!("DockMapper_GIF_{stamp}.gif"),
            "GIF 动图",
            "gif",
        ),
    };

    let saved = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(filename)
            .add_filter(filter_name, &[ext]);
        if let Some(dir) = save_directory {
            let p = PathBuf::from(dir);
            if p.is_dir() {
                dialog = dialog.set_directory(p);
            }
        }
        let Some(path) = dialog.save_file() else {
            return Ok(false);
        };
        fs::write(&path, &bytes).map_err(|error| format!("写入文件失败：{error}"))?;
        Ok(true)
    })
    .await
    .map_err(|error| format!("保存文件任务失败：{error}"))??;

    if saved {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.clear_buffers();
        guard.phase = RegionCapturePhase::Idle;
        hide_control_bar(&app);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn copy_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<bool, String> {
    let bytes = {
        let guard = region_state.lock();
        if guard.mode != RegionCaptureMode::LongScreenshot {
            return Err("仅长截图支持直接复制图片到剪贴板".into());
        }
        guard
            .encoded_bytes
            .clone()
            .ok_or_else(|| "尚未生成长截图，请先点击「完成」".to_string())?
    };
    let bytes_for_history = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        clipboard::write_png(&bytes)?;
        Ok(bytes)
    })
    .await
    .map_err(|error| format!("复制长截图后台任务失败：{error}"))??;
    remember_confirmed_image(&app, Arc::from(bytes_for_history.into_boxed_slice()));
    {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.clear_buffers();
        guard.phase = RegionCapturePhase::Idle;
    }
    hide_control_bar(&app);
    Ok(true)
}

#[tauri::command]
pub fn pin_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<String, String> {
    let bytes = {
        let guard = region_state.lock();
        if guard.mode != RegionCaptureMode::LongScreenshot {
            return Err("仅长截图支持贴图".into());
        }
        guard
            .encoded_bytes
            .clone()
            .ok_or_else(|| "尚未生成长截图，请先点击「完成」".to_string())?
    };
    let pin_id = pin_external_image(app.clone(), bytes)?;
    {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.clear_buffers();
        guard.phase = RegionCapturePhase::Idle;
    }
    hide_control_bar(&app);
    Ok(pin_id)
}

#[tauri::command]
pub fn cancel_region_capture(
    app: AppHandle,
    region_state: State<'_, RegionCaptureState>,
) -> Result<(), String> {
    {
        let mut guard = region_state.lock();
        guard.session_id = guard.session_id.wrapping_add(1).max(1);
        guard.clear_buffers();
        guard.phase = RegionCapturePhase::Idle;
    }
    hide_control_bar(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_position_prefers_below_and_flips_above_when_near_bottom() {
        let (x, y) = calculate_bar_position((200, 100, 600, 400), 468, 58, [0, 0, 1920, 1080]);
        assert_eq!(x, 266);
        assert_eq!(y, 512);

        let (_x2, y2) = calculate_bar_position((200, 600, 600, 460), 468, 58, [0, 0, 1920, 1080]);
        assert_eq!(y2, 600 - 58 - 12);
    }

    #[test]
    fn session_buffers_clear_cleanly_without_leaving_data() {
        let mut session = RegionSession::default();
        session.mode = RegionCaptureMode::GifRecord;
        session.phase = RegionCapturePhase::Done;
        session.gif_frames.push(RgbaImage::new(16, 16));
        session.encoded_bytes = Some(vec![1, 2, 3, 4]);
        session.elapsed_ms = 1200;
        assert_eq!(session.status().frame_count, 1);
        assert_eq!(session.status().byte_size, Some(4));

        session.clear_buffers();
        assert_eq!(session.status().frame_count, 0);
        assert_eq!(session.status().byte_size, None);
        assert_eq!(session.status().elapsed_ms, 0);
    }
}
