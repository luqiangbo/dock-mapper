use std::{
    collections::HashSet,
    fs,
    io::Cursor,
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock, Mutex, MutexGuard,
    },
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

mod capture;
mod capture_window;
mod clipboard;
mod cursor_capture;
pub(crate) mod element_detection;
pub(crate) mod gif_recorder;
pub(crate) mod region_capture;
pub(crate) mod scheduled_capture;
pub(crate) mod stitch;
use capture::*;
pub(crate) mod native_pin;
pub(crate) mod output;
mod overlay;
pub(crate) mod pin_archive;
mod pin_geometry;
mod pin_lifecycle;
pub(crate) use pin_lifecycle::defer_exit;
mod pin_runtime;
mod runtime;
mod shortcut;
mod startup;
use output::*;
pub use output::{copy_png_bytes, pin_external_image};
use overlay::*;
use pin_geometry::*;
pub use pin_geometry::{PinWindowGeometry, PinWindowGeometryRequest};
pub use pin_runtime::PinOptions;
use pin_runtime::*;
use runtime::URI_CAPTURE;
pub use runtime::{runtime_status, RuntimeStatus};
pub use shortcut::ShortcutRuntimeStatus;
#[path = "screenshot/windows.rs"]
mod window_candidates;

trait DiagnosticMutex<T> {
    fn lock_or_recover(&self) -> MutexGuard<'_, T>;
}

impl<T> DiagnosticMutex<T> for Mutex<T> {
    fn lock_or_recover(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| {
            tracing::error!(target: "dock_mapper::state", "recovering poisoned screenshot state");
            poisoned.into_inner()
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureSelectionTrace {
    stage: String,
    pointer_x: f64,
    pointer_y: f64,
    selection: Option<Rect>,
    candidate_id: Option<String>,
    drag_mode: String,
    viewport_width: f64,
    viewport_height: f64,
    device_pixel_ratio: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    #[default]
    Screenshot,
    QuickOcr,
    SavePath,
    OcrMarkdown,
}

#[derive(Clone)]
struct CaptureData {
    cursor: Option<cursor_capture::CursorCapture>,
    bmp: Arc<[u8]>,
    generation: u64,
    bounds: Rect,
    image_width: u32,
    image_height: u32,
    scale_factor: f64,
    screen_id: u32,
    physical_origin_x: i32,
    physical_origin_y: i32,
    physical_width: u32,
    physical_height: u32,
    window_candidates: Vec<window_candidates::WindowCandidate>,
    backend: &'static str,
    mode: CaptureMode,
}

#[derive(Clone, Debug)]
struct CaptureTiming {
    generation: u64,
    started: Instant,
    native_ready_ms: u128,
    webview_ready_ms: Option<u128>,
    backend: &'static str,
}

pub struct AppState {
    capture: Mutex<Option<CaptureData>>,
    pin_runtime: Mutex<PinRuntimeState>,
    pin_generation: AtomicU64,
    // Ctrl+2 deliberately consumes only a PNG exported by the editor. Keeping
    // it separate from the frozen full-screen capture prevents accidental
    // pinning before the user has confirmed a selection.
    confirmed_png: Mutex<Option<Arc<[u8]>>>,
    shortcut_registry: Mutex<shortcut::ShortcutRegistryState>,
    overlay_ready: Mutex<HashSet<String>>,
    active_overlay: Mutex<Option<String>>,
    startup: Mutex<startup::CaptureStartup>,
    capture_generation: AtomicU64,
    visualizer_suspend_token: Mutex<Option<u64>>,
    capture_timings: Mutex<Vec<CaptureTiming>>,
    dxgi_fallback_count: AtomicU64,
    dxgi_capture: Mutex<crate::dxgi_capture::CaptureManager>,
}

pub fn create_state() -> AppState {
    AppState {
        capture: Mutex::new(None),
        pin_runtime: Mutex::new(PinRuntimeState::default()),
        pin_generation: AtomicU64::new(0),
        confirmed_png: Mutex::new(None),
        shortcut_registry: Mutex::new(shortcut::ShortcutRegistryState::default()),
        overlay_ready: Mutex::new(HashSet::new()),
        active_overlay: Mutex::new(None),
        startup: Mutex::new(startup::CaptureStartup::default()),
        capture_generation: AtomicU64::new(0),
        visualizer_suspend_token: Mutex::new(None),
        capture_timings: Mutex::new(Vec::with_capacity(20)),
        dxgi_fallback_count: AtomicU64::new(0),
        dxgi_capture: Mutex::new(crate::dxgi_capture::CaptureManager::default()),
    }
}

pub fn initialize(app: &AppHandle) -> Result<(), String> {
    let shortcuts = app
        .state::<crate::AppState>()
        .config
        .lock()
        .map_err(|_| "配置状态已损坏".to_string())?
        .screenshot_config
        .clone();
    shortcut::register_initial(app, &shortcuts);
    Ok(())
}

pub(crate) fn warmup(app: &AppHandle) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let warmup_app = app.clone();
    thread::spawn(move || {
        let app = warmup_app;
        let started = Instant::now();
        tracing::info!(target: "dock_mapper::startup", stage = "截图浮层预热", "Startup stage started");
        prewarm_overlay(&app);
        tracing::info!(target: "dock_mapper::startup", stage = "截图浮层预热", elapsed_ms = started.elapsed().as_millis(), "Startup stage completed");
        let started = Instant::now();
        tracing::info!(target: "dock_mapper::startup", stage = "贴图恢复", "Startup stage started");
        if let Err(error) = pin_archive::restore_open(&app) {
            pin_archive::record_restore_error(&app, error);
        }
        tracing::info!(target: "dock_mapper::startup", stage = "贴图恢复", elapsed_ms = started.elapsed().as_millis(), "Startup stage completed");
    });
    let app = app.clone();
    thread::spawn(move || {
        let started = Instant::now();
        if let Ok(mut capture) = app.state::<AppState>().dxgi_capture.lock() {
            capture.prewarm();
        }
        tracing::info!(target: "dock_mapper::startup", stage = "DXGI 预热", elapsed_ms = started.elapsed().as_millis(), "Startup stage completed");
    });
}

pub fn start_capture(app: &AppHandle) {
    if let Err(error) = handle_start_capture(app) {
        startup::request_error(app, error);
    }
}

pub fn start_quick_ocr_capture(app: &AppHandle) {
    if let Some(service) = app.try_state::<crate::ocr::OcrService>() {
        service.prepare();
    }
    if let Err(error) = handle_start_quick_ocr(app) {
        startup::request_error(app, error);
    }
}

pub fn start_delayed_capture(app: &AppHandle, delay_ms: u64) {
    scheduled_capture::trigger_delayed(app, delay_ms);
}

pub(crate) fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        tracing::warn!(target: "dock_mapper::window", "主窗口不存在，无法显示");
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    #[cfg(target_os = "windows")]
    force_foreground_focus(&window);
    let _ = window.set_focus();
}

pub(crate) fn open_screenshot_history(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        tracing::warn!(target: "dock_mapper::window", "主窗口不存在，无法打开截图历史");
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    #[cfg(target_os = "windows")]
    force_foreground_focus(&window);
    let _ = app.emit_to(
        "main",
        "navigate-main",
        serde_json::json!({ "page": "screenshot", "tab": "history" }),
    );
    let _ = window.set_focus();
}

pub(crate) fn pin_recent_screenshot(app: &AppHandle) {
    if let Err(error) = pin_confirmed_image(app) {
        let _ = rfd::MessageDialog::new()
            .set_title("DockMapper 截图")
            .set_description(error)
            .set_level(rfd::MessageLevel::Info)
            .show();
    }
}

#[tauri::command]
pub fn start_screenshot(app: AppHandle) -> Result<u64, String> {
    handle_start_capture(&app)
}

#[tauri::command]
pub fn start_quick_ocr(
    app: AppHandle,
    service: State<'_, crate::ocr::OcrService>,
) -> Result<u64, String> {
    // Engine preparation is asynchronous and does not delay the capture UI.
    service.prepare();
    handle_start_quick_ocr(&app)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CursorMetadata {
    sample_x: i32,
    sample_y: i32,
    url: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullScreenshot {
    screen_id: u32,
    cursor: Option<CursorMetadata>,
    initial_selection: Option<Rect>,
    url: String,
    generation: u64,
    display_width: f64,
    display_height: f64,
    image_width: u32,
    image_height: u32,
    overlay_label: String,
    window_candidates: Vec<window_candidates::WindowCandidate>,
    mode: CaptureMode,
}

pub fn serve_capture_uri_async(
    request: Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    tauri::async_runtime::spawn_blocking(move || {
        responder.respond(serve_capture_uri(request));
    });
}

pub fn serve_capture_uri(request: Request<Vec<u8>>) -> Response<std::borrow::Cow<'static, [u8]>> {
    let path = request.uri().path().trim_start_matches('/');
    let is_cursor = path.starts_with("cursor/");
    let Some(raw_generation) = path
        .strip_prefix(if is_cursor { "cursor/" } else { "capture/" })
        .and_then(|value| value.strip_suffix(if is_cursor { ".png" } else { ".bmp" }))
    else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(std::borrow::Cow::Owned(Vec::new()))
            .unwrap();
    };
    let Ok(generation) = raw_generation.parse::<u64>() else {
        return Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(std::borrow::Cow::Owned(Vec::new()))
            .unwrap();
    };
    let bytes = URI_CAPTURE.lock().ok().and_then(|capture| {
        capture
            .as_ref()
            .filter(|capture| capture.generation == generation)
            .and_then(|capture| {
                if is_cursor {
                    capture.cursor.as_ref().map(|c| c.png.to_vec())
                } else {
                    Some(capture.bmp.to_vec())
                }
            })
    });
    match bytes {
        Some(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(
                "Content-Type",
                if is_cursor { "image/png" } else { "image/bmp" },
            )
            .header("Cache-Control", "no-store, no-cache, must-revalidate")
            .header("Pragma", "no-cache")
            // The overlay is served from Tauri's application origin while the
            // custom protocol becomes http://dockmapper-shot.localhost on
            // Windows. Canvas annotation/export needs this image to remain
            // origin-clean rather than becoming a tainted canvas.
            .header("Access-Control-Allow-Origin", "*")
            .body(std::borrow::Cow::Owned(bytes))
            .unwrap(),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(std::borrow::Cow::Owned(Vec::new()))
            .unwrap(),
    }
}

pub(crate) fn crop_bgra_bmp_to_rgba(
    bmp: &[u8],
    img_width: u32,
    img_height: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<image::RgbaImage, String> {
    if width == 0 || height == 0 {
        return Err("选区尺寸无效".into());
    }
    let end_x = x.checked_add(width).ok_or_else(|| "选区坐标溢出".to_string())?;
    let end_y = y.checked_add(height).ok_or_else(|| "选区坐标溢出".to_string())?;
    if end_x > img_width || end_y > img_height {
        return Err("选区超出截图范围".into());
    }
    let expected_len = 54usize
        .checked_add((img_width as usize) * (img_height as usize) * 4)
        .ok_or_else(|| "截图缓冲尺寸异常".to_string())?;
    if bmp.len() < expected_len {
        return Err("截图缓冲不完整".into());
    }
    let pixels = &bmp[54..];
    let src_stride = (img_width as usize) * 4;
    let dst_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "选区缓冲尺寸溢出".to_string())?;
    let mut out = Vec::with_capacity(dst_len);
    for row in y..end_y {
        let row_start = (row as usize) * src_stride + (x as usize) * 4;
        let row_slice = &pixels[row_start..row_start + (width as usize) * 4];
        for px in row_slice.chunks_exact(4) {
            out.push(px[2]); // R
            out.push(px[1]); // G
            out.push(px[0]); // B
            out.push(255);   // A
        }
    }
    image::RgbaImage::from_raw(width, height, out)
        .ok_or_else(|| "构造裁剪图像失败".to_string())
}

/// Zero-copy fast path: crops a region directly from the in-memory BGRA capture buffer
/// for the matching capture generation, bypassing frontend Canvas/PNG encoding and Rust PNG decoding.
pub fn crop_capture_rgba(
    generation: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<image::RgbaImage, String> {
    let (bmp, img_width, img_height) = {
        let guard = URI_CAPTURE.lock_or_recover();
        let capture = guard
            .as_ref()
            .filter(|c| c.generation == generation)
            .ok_or_else(|| "当前截图会话已结束或已更新".to_string())?;
        (
            Arc::clone(&capture.bmp),
            capture.image_width,
            capture.image_height,
        )
    };
    crop_bgra_bmp_to_rgba(&bmp, img_width, img_height, x, y, width, height)
}

fn release_pin_runtime(app: &AppHandle, id: &str, destroy_window: bool) {
    if destroy_window {
        let _ = native_pin::destroy(id);
    }
    app.state::<AppState>()
        .pin_runtime
        .lock_or_recover()
        .remove(id);
}

pub fn update_shortcuts(
    app: &AppHandle,
    previous: &crate::config::ScreenshotConfig,
    next: &crate::config::ScreenshotConfig,
) -> Result<(), String> {
    shortcut::replace_changed(app, previous, next)
}

pub fn replace_all_shortcuts(
    app: &AppHandle,
    config: &crate::config::ScreenshotConfig,
) -> Result<(), String> {
    shortcut::replace_all(app, config)
}

pub fn shortcut_statuses(app: &AppHandle) -> Result<Vec<shortcut::ShortcutRuntimeStatus>, String> {
    let config = app
        .state::<crate::AppState>()
        .config
        .lock()
        .map_err(|_| "配置状态已损坏".to_string())?
        .screenshot_config
        .clone();
    shortcut::statuses(app, &config)
}

pub(crate) fn toggle_latest_pin(app: &AppHandle) {
    loop {
        let latest = {
            let state = app.state::<AppState>();
            let runtime = state.pin_runtime.lock_or_recover();
            runtime.latest().map(str::to_owned)
        };
        let Some(id) = latest else {
            tracing::debug!(target: "dock_mapper::pin", "没有可显隐的贴图窗口");
            return;
        };
        if !native_pin::exists(&id) {
            app.state::<AppState>()
                .pin_runtime
                .lock_or_recover()
                .remove(&id);
            continue;
        }
        // If ANY active pin is currently click-through, pressing Ctrl+Alt+P unlocks all passthrough pins first.
        let has_any_passthrough = {
            let state = app.state::<AppState>();
            let runtime = state.pin_runtime.lock_or_recover();
            runtime
                .options
                .iter()
                .any(|(pid, opt)| opt.passthrough && native_pin::exists(pid))
        };
        if has_any_passthrough {
            disable_all_pin_passthrough(app);
            return;
        }
        let result = match native_pin::is_visible(&id) {
            Ok(true) => native_pin::set_visible(&id, false),
            Ok(false) => native_pin::set_visible(&id, true),
            Err(error) => {
                tracing::warn!(target: "dock_mapper::pin", pin_id = %id, %error, "读取贴图可见状态失败");
                return;
            }
        };
        if let Err(error) = result {
            tracing::warn!(target: "dock_mapper::pin", pin_id = %id, %error, "切换贴图可见状态失败");
        }
        return;
    }
}

pub(crate) fn toggle_all_pins(app: &AppHandle) {
    let ids = {
        let state = app.state::<AppState>();
        let runtime = state.pin_runtime.lock_or_recover();
        runtime
            .order
            .iter()
            .filter(|id| native_pin::exists(id))
            .cloned()
            .collect::<Vec<_>>()
    };
    if ids.is_empty() {
        return;
    }
    let any_visible = ids
        .iter()
        .any(|id| native_pin::is_visible(id).unwrap_or(false));
    for id in ids {
        if let Err(error) = native_pin::set_visible(&id, !any_visible) {
            tracing::warn!(target: "dock_mapper::pin", pin_id = %id, %error, "批量切换贴图可见状态失败");
        }
    }
}

pub(crate) fn disable_all_pin_passthrough(app: &AppHandle) {
    let updated = {
        let state = app.state::<AppState>();
        let mut runtime = state.pin_runtime.lock_or_recover();
        let mut changed = Vec::new();
        for (id, options) in runtime.options.iter_mut() {
            if options.passthrough {
                options.passthrough = false;
                changed.push((id.clone(), *options));
            }
        }
        changed
    };
    if updated.is_empty() {
        return;
    }
    for (id, options) in updated {
        if let Err(error) = native_pin::apply_options(&id, options) {
            tracing::warn!(target: "dock_mapper::pin", pin_id = %id, %error, "恢复贴图鼠标交互失败");
        } else {
            native_pin::show_toast(&id, "已解除鼠标穿透");
        }
    }
    pin_archive::schedule(app.clone());
}

pub(crate) fn close_all_pins(app: &AppHandle) {
    let ids = app
        .state::<AppState>()
        .pin_runtime
        .lock_or_recover()
        .order
        .clone();
    if ids.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut errors = Vec::new();
        for id in ids {
            if let Err(error) = pin_lifecycle::close(app.clone(), id).await {
                errors.push(error);
            }
        }
        if !errors.is_empty() {
            if let Err(notify) = app.emit("pin-persistence-error", errors.join("；")) {
                tracing::warn!(%notify);
            }
        }
    });
}

#[tauri::command]
pub fn close_overlay(app: AppHandle) -> Result<(), String> {
    if let Some(window) = active_overlay_window(&app) {
        window
            .hide()
            .map_err(|error| format!("关闭截图浮层失败：{error}"))?;
    }
    if let Some(service) = app.try_state::<crate::ocr::OcrService>() {
        service.cancel();
    }
    let _ = app.state::<crate::AppState>().images.clear();
    finish_overlay_commit(&app);
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) fn force_foreground_focus(window: &tauri::WebviewWindow) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowLongW, GetWindowThreadProcessId,
        SetForegroundWindow, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, WS_EX_TOPMOST,
    };

    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            let fg = GetForegroundWindow();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let cur_tid = GetCurrentThreadId();
            let attached = fg_tid != 0
                && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let was_topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32) != 0;
            if !was_topmost {
                // Bounce TOPMOST -> NOTOPMOST to reliably raise above all normal windows
                // even when Explorer's tray or another process holds the foreground lock.
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
                let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
        }
    }
}

#[tauri::command]
pub fn show_capture_overlay(
    app: AppHandle,
    generation: Option<u64>,
    label: Option<String>,
) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let mut startup = state.startup.lock_or_recover();
    let capture = state.capture.lock_or_recover().clone();
    let Some(capture) = capture else {
        return Err("No screenshot is available".into());
    };
    if let Some(generation) = generation {
        if capture.generation != generation {
            return Err("Capture frame has been superseded".into());
        }
    }
    let active_label = app
        .state::<AppState>()
        .active_overlay
        .lock_or_recover()
        .clone()
        .ok_or_else(|| "Capture overlay is unavailable".to_string())?;
    if label.is_some_and(|candidate| candidate != active_label) {
        return Err("Capture overlay has been superseded".into());
    }
    let window = app
        .get_webview_window(&active_label)
        .ok_or_else(|| "Capture overlay is unavailable".to_string())?;
    let shown = window.show().and_then(|_| {
        #[cfg(target_os = "windows")]
        force_foreground_focus(&window);
        window.set_focus()
    });
    if let Err(error) = shown {
        drop(startup);
        startup::fail_startup(
            &app,
            capture.generation,
            format!("显示截图浮层失败：{error}"),
        );
        return Err(error.to_string());
    }
    if let Some(status) = startup.finish(capture.generation, None) {
        startup::publish(&app, &status);
    }
    Ok(true)
}

#[tauri::command]
pub fn report_capture_failed(
    app: AppHandle,
    window: tauri::WebviewWindow,
    label: String,
    generation: Option<u64>,
    error: String,
) -> Result<bool, String> {
    startup::report_capture_failed(app, window, label, generation, error)
}

#[tauri::command]
pub fn overlay_ready(
    app: AppHandle,
    window: tauri::WebviewWindow,
    label: String,
) -> Result<(), String> {
    if window.label() != label {
        return Err("不能代其他浮层报告就绪".into());
    }
    let state = app.state::<AppState>();
    state.overlay_ready.lock_or_recover().insert(label.clone());
    tracing::info!(target: "dock_mapper::capture", overlay = %label, "Capture event listener ready");
    if state.capture.lock_or_recover().is_some()
        && state.active_overlay.lock_or_recover().as_deref() == Some(label.as_str())
    {
        app.emit_to(label.as_str(), "capture-ready", &label)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_full_screenshot(
    state: State<AppState>,
    label: String,
) -> Result<FullScreenshot, String> {
    let capture = state
        .capture
        .lock_or_recover()
        .clone()
        .ok_or_else(|| "No screenshot is available".to_string())?;
    if state.active_overlay.lock_or_recover().as_deref() != Some(label.as_str()) {
        return Err("Capture overlay has been superseded".into());
    }
    tracing::info!(target: "dock_mapper::capture", generation = capture.generation, "Capture frame delivered for decoding");
    Ok(FullScreenshot {
        screen_id: capture.screen_id,
        initial_selection: scheduled_capture::selection(capture.generation),
        cursor: capture.cursor.as_ref().map(|c| CursorMetadata {
            sample_x: c.sample_x,
            sample_y: c.sample_y,
            url: format!(
                "http://dockmapper-shot.localhost/cursor/{}.png",
                capture.generation
            ),
            x: c.x,
            y: c.y,
            width: c.width,
            height: c.height,
        }),
        url: format!(
            "http://dockmapper-shot.localhost/capture/{}.bmp",
            capture.generation
        ),
        generation: capture.generation,
        display_width: capture.bounds.width,
        display_height: capture.bounds.height,
        image_width: capture.image_width,
        image_height: capture.image_height,
        overlay_label: label,
        window_candidates: capture.window_candidates,
        mode: capture.mode,
    })
}

#[tauri::command]
pub fn report_capture_rendered(
    app: AppHandle,
    generation: u64,
    label: String,
    trace: Option<CaptureSelectionTrace>,
) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let capture = state
        .capture
        .lock()
        .map_err(|_| "截图状态已损坏".to_string())?
        .as_ref()
        .filter(|capture| capture.generation == generation)
        .cloned();
    let Some(capture) = capture else {
        return Err("Capture frame has been superseded".into());
    };
    if let Some(trace) = trace {
        if !trace.pointer_x.is_finite()
            || !trace.pointer_y.is_finite()
            || !trace.viewport_width.is_finite()
            || !trace.viewport_height.is_finite()
            || !trace.device_pixel_ratio.is_finite()
        {
            return Err("截图区域诊断坐标无效".into());
        }
        tracing::info!(
            target: "dock_mapper::capture_selection",
            generation,
            stage = %trace.stage,
            pointer_x = trace.pointer_x,
            pointer_y = trace.pointer_y,
            selection = ?trace.selection,
            candidate_id = trace.candidate_id.as_deref().unwrap_or("none"),
            drag_mode = %trace.drag_mode,
            viewport_width = trace.viewport_width,
            viewport_height = trace.viewport_height,
            device_pixel_ratio = trace.device_pixel_ratio,
            "Screenshot selection trace"
        );
        return Ok(true);
    }
    tracing::info!(
        target: "dock_mapper::capture_selection",
        generation,
        logical_bounds = ?capture.bounds,
        image_width = capture.image_width,
        image_height = capture.image_height,
        physical_origin_x = capture.physical_origin_x,
        physical_origin_y = capture.physical_origin_y,
        physical_width = capture.physical_width,
        physical_height = capture.physical_height,
        scale_factor = capture.scale_factor,
        candidates = ?capture.window_candidates,
        "Screenshot capture geometry"
    );
    let mut timings = state.capture_timings.lock_or_recover();
    if let Some(timing) = timings
        .iter_mut()
        .rev()
        .find(|timing| timing.generation == generation)
    {
        timing.webview_ready_ms = Some(timing.started.elapsed().as_millis());
        tracing::info!(
            target: "dock_mapper::capture",
            generation = timing.generation,
            native_ms = timing.native_ready_ms,
            webview_ms = timing.webview_ready_ms.unwrap_or_default(),
            backend = timing.backend,
            "Screenshot rendered"
        );
    }
    let mut completed = timings
        .iter()
        .filter_map(|timing| timing.webview_ready_ms)
        .collect::<Vec<_>>();
    if completed.len() >= 5 && generation % 5 == 0 {
        completed.sort_unstable();
        let p95_index = ((completed.len() as f64 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(completed.len() - 1);
        tracing::info!(
            target: "dock_mapper::capture",
            sample_count = completed.len(),
            p95_ms = completed[p95_index],
            "Recent screenshot latency"
        );
    }
    drop(timings);
    show_capture_overlay(app, Some(generation), Some(label))
}

#[tauri::command]
pub fn check_screen_permission() -> serde_json::Value {
    serde_json::json!({ "granted": true, "status": "granted" })
}

fn pin_image_from_rgba(
    app: AppHandle,
    rgba: image::RgbaImage,
    close_source_overlay: bool,
) -> Result<String, String> {
    pin_lifecycle::require_writable(None)?;
    let (pixel_width, pixel_height) = rgba.dimensions();
    let capture = app.state::<AppState>().capture.lock_or_recover().clone();
    let scale = capture
        .as_ref()
        .map(|capture| capture.scale_factor)
        .unwrap_or(1.0)
        .max(1.0);
    let natural_width = pixel_width as f64 / scale;
    let natural_height = pixel_height as f64 / scale;
    let (screen_id, screen_bounds) = if let Some(capture) = capture.as_ref() {
        (capture.screen_id, capture.bounds)
    } else {
        let info = active_screen(&app)?;
        (
            info.id,
            Rect {
                x: info.bounds.x,
                y: info.bounds.y,
                width: info.bounds.width,
                height: info.bounds.height,
            },
        )
    };
    let max_width = (screen_bounds.width - 40.0).max(160.0);
    let max_height = (screen_bounds.height - 40.0).max(160.0);
    let fit = (max_width / natural_width)
        .min(max_height / natural_height)
        .min(1.0);
    let window_width = (natural_width * fit).max(60.0);
    let window_height = (natural_height * fit).max(60.0);
    let id = format!(
        "pin-{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        app.state::<AppState>()
            .pin_generation
            .fetch_add(1, Ordering::SeqCst)
            + 1
    );
    let slot = app
        .state::<AppState>()
        .pin_runtime
        .lock_or_recover()
        .reserve(id.clone(), Arc::from(Vec::<u8>::new().into_boxed_slice()), screen_id);
    let layout = pin_window_layout(screen_bounds, window_width, window_height, slot);
    #[cfg(target_os = "windows")]
    let physical_geometry = capture.as_ref().map(|capture| {
        logical_pin_to_physical(
            capture.bounds,
            capture.physical_origin_x,
            capture.physical_origin_y,
            capture.scale_factor,
            layout,
        )
    });

    let (phys_x, phys_y, phys_w, phys_h) = physical_geometry.unwrap_or((
        layout.x.round() as i32,
        layout.y.round() as i32,
        layout.width.round().max(32.0) as u32,
        layout.height.round().max(32.0) as u32,
    ));

    let (actual_w, actual_h) = match native_pin::create_with_rgba(
        app.clone(),
        id.clone(),
        rgba.clone(),
        phys_x,
        phys_y,
        phys_w,
        phys_h,
        PinOptions::default(),
    ) {
        Ok(size) => size,
        Err(error) => {
            release_pin_runtime(&app, &id, true);
            return Err(error);
        }
    };

    {
        let state = app.state::<AppState>();
        let mut runtime = state.pin_runtime.lock_or_recover();
        runtime.geometries.insert(
            id.clone(),
            PinGeometryRuntime {
                base_width: actual_w.max(1),
                base_height: actual_h.max(1),
                sequence: 0,
            },
        );
        runtime.mark_initialized(&id);
        runtime.mark_ready(&id);
    }
    if close_source_overlay {
        close_overlay_impl(&app);
    }

    // Encode PNG asynchronously in background to populate pin archive, pin copy/save buffer, and history.
    let bg_app = app.clone();
    let bg_id = id.clone();
    tokio::task::spawn_blocking(move || {
        let png = match output::encode_rgba_fast_png(&rgba) {
            Ok(bytes) => Arc::<[u8]>::from(bytes.into_boxed_slice()),
            Err(error) => {
                tracing::error!(target: "dock_mapper::pin", error = %crate::diagnostics::redact_sensitive_text(&error), "async pin PNG encode failed");
                return;
            }
        };
        {
            let state = bg_app.state::<AppState>();
            let mut runtime = state.pin_runtime.lock_or_recover();
            if runtime.data.contains_key(&bg_id) {
                runtime.data.insert(bg_id.clone(), Arc::clone(&png));
            }
        }
        native_pin::update_png(bg_id, Arc::clone(&png));
        remember_confirmed_image(&bg_app, Arc::clone(&png));
        pin_archive::schedule(bg_app.clone());
        if let Some(app_state) = bg_app.try_state::<crate::AppState>() {
            match app_state.history.create(png.as_ref()) {
                Ok(_) => {
                    let _ = bg_app.emit("screenshot-history-changed", ());
                }
                Err(error) => {
                    tracing::error!(target: "dock_mapper::history", error = %crate::diagnostics::redact_sensitive_text(&error), "screenshot history save failed");
                    let _ = bg_app.emit("screenshot-history-write-failed", &error);
                }
            }
        }
    });

    Ok(id)
}

fn pin_image_impl(
    app: AppHandle,
    data: Arc<[u8]>,
    close_source_overlay: bool,
) -> Result<String, String> {
    pin_lifecycle::require_writable(None)?;
    // Reading the PNG header is enough to size the native window. Fully
    // decoding a large/long screenshot on Tauri's IPC thread can starve the
    // Windows event loop, which also prevents Cancel and the global shortcut
    // from being processed.
    let (pixel_width, pixel_height) = image::ImageReader::new(Cursor::new(data.as_ref()))
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .into_dimensions()
        .map_err(|error| error.to_string())?;
    let capture = app.state::<AppState>().capture.lock_or_recover().clone();
    let scale = capture
        .as_ref()
        .map(|capture| capture.scale_factor)
        .unwrap_or(1.0)
        .max(1.0);
    let natural_width = pixel_width as f64 / scale;
    let natural_height = pixel_height as f64 / scale;
    let (screen_id, screen_bounds) = if let Some(capture) = capture.as_ref() {
        (capture.screen_id, capture.bounds)
    } else {
        let info = active_screen(&app)?;
        (
            info.id,
            Rect {
                x: info.bounds.x,
                y: info.bounds.y,
                width: info.bounds.width,
                height: info.bounds.height,
            },
        )
    };
    let max_width = (screen_bounds.width - 40.0).max(160.0);
    let max_height = (screen_bounds.height - 40.0).max(160.0);
    let fit = (max_width / natural_width)
        .min(max_height / natural_height)
        .min(1.0);
    let window_width = (natural_width * fit).max(60.0);
    let window_height = (natural_height * fit).max(60.0);
    let id = format!(
        "pin-{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        app.state::<AppState>()
            .pin_generation
            .fetch_add(1, Ordering::SeqCst)
            + 1
    );
    let slot = app
        .state::<AppState>()
        .pin_runtime
        .lock_or_recover()
        .reserve(id.clone(), data.clone(), screen_id);
    let layout = pin_window_layout(screen_bounds, window_width, window_height, slot);
    #[cfg(target_os = "windows")]
    let physical_geometry = capture.as_ref().map(|capture| {
        logical_pin_to_physical(
            capture.bounds,
            capture.physical_origin_x,
            capture.physical_origin_y,
            capture.scale_factor,
            layout,
        )
    });

    let (phys_x, phys_y, phys_w, phys_h) = physical_geometry.unwrap_or((
        layout.x.round() as i32,
        layout.y.round() as i32,
        layout.width.round().max(32.0) as u32,
        layout.height.round().max(32.0) as u32,
    ));

    let (actual_w, actual_h) = match native_pin::create(
        app.clone(),
        id.clone(),
        Arc::clone(&data),
        phys_x,
        phys_y,
        phys_w,
        phys_h,
        PinOptions::default(),
    ) {
        Ok(size) => size,
        Err(error) => {
            release_pin_runtime(&app, &id, true);
            return Err(error);
        }
    };

    {
        let state = app.state::<AppState>();
        let mut runtime = state.pin_runtime.lock_or_recover();
        runtime.geometries.insert(
            id.clone(),
            PinGeometryRuntime {
                base_width: actual_w.max(1),
                base_height: actual_h.max(1),
                sequence: 0,
            },
        );
        runtime.mark_initialized(&id);
        runtime.mark_ready(&id);
    }
    remember_confirmed_image(&app, data);
    pin_archive::schedule(app.clone());
    if close_source_overlay {
        close_overlay_impl(&app);
    }
    Ok(id)
}

#[tauri::command]
pub async fn pin_image(
    app: AppHandle,
    config_state: State<'_, crate::AppState>,
    image_id: String,
) -> Result<String, String> {
    let data = config_state.images.take(&image_id)?;
    pin_image_impl(app, data, true)
}

#[tauri::command]
pub fn get_pin_image(state: State<AppState>, id: String) -> Result<tauri::ipc::Response, String> {
    state
        .pin_runtime
        .lock_or_recover()
        .data
        .get(&id)
        .cloned()
        .map(|data| tauri::ipc::Response::new(data.as_ref().to_vec()))
        .ok_or_else(|| "No pinned image is available".into())
}

#[tauri::command]
pub fn pin_image_ready(_app: AppHandle, id: String) -> Result<bool, String> {
    if !native_pin::exists(&id) {
        return Err("贴图窗口不存在".into());
    }
    Ok(true)
}

#[tauri::command]
pub fn get_pin_options(state: State<AppState>, id: String) -> Result<PinOptions, String> {
    state
        .pin_runtime
        .lock_or_recover()
        .options
        .get(&id)
        .copied()
        .ok_or_else(|| "贴图窗口不存在".into())
}

#[tauri::command]
pub async fn update_pin_options(
    app: AppHandle,
    id: String,
    opacity: f64,
    locked: bool,
    passthrough: Option<bool>,
    defer_save: Option<bool>,
) -> Result<PinOptions, String> {
    let _queued = pin_lifecycle::OPTION_QUEUE.lock().await;
    pin_lifecycle::require_writable(Some(&id))?;
    let state = app.state::<AppState>();
    let (previous, options) = {
        let mut runtime = state.pin_runtime.lock_or_recover();
        let Some(existing) = runtime.options.get(&id).copied() else {
            return Err("贴图窗口不存在".into());
        };
        let options =
            normalized_pin_options(opacity, locked, passthrough.unwrap_or(existing.passthrough));
        runtime.options.insert(id.clone(), options);
        (existing, options)
    };
    if let Err(error) = native_pin::apply_options(&id, options) {
        app.state::<AppState>()
            .pin_runtime
            .lock_or_recover()
            .options
            .insert(id, previous);
        return Err(format!("应用贴图选项失败：{error}"));
    }
    if defer_save.unwrap_or(false) {
        pin_archive::schedule(app.clone());
    } else if let Err(error) = pin_archive::save(app.clone(), None).await {
        let _ = native_pin::apply_options(&id, previous);
        app.state::<AppState>()
            .pin_runtime
            .lock_or_recover()
            .options
            .insert(id, previous);
        return Err(format!("贴图设置未保存：{error}"));
    }
    Ok(options)
}

#[tauri::command]
pub async fn close_pin_window(app: AppHandle, id: String) -> Result<(), String> {
    pin_lifecycle::close(app, id).await
}

#[tauri::command]
pub fn get_pin_window_geometry(app: AppHandle, id: String) -> Result<PinWindowGeometry, String> {
    let (x, y, width, height) = native_pin::get_geometry(&id)?;
    let state = app.state::<AppState>();
    let mut runtime = state.pin_runtime.lock_or_recover();
    if !runtime.options.contains_key(&id) {
        return Err("贴图窗口不存在".into());
    }
    let geometry = runtime.geometries.entry(id).or_insert(PinGeometryRuntime {
        base_width: width.max(1),
        base_height: height.max(1),
        sequence: 0,
    });
    Ok(PinWindowGeometry {
        x,
        y,
        width,
        height,
        scale: width as f64 / geometry.base_width as f64,
        sequence: geometry.sequence,
    })
}

#[tauri::command]
pub fn set_pin_window_geometry(
    app: AppHandle,
    id: String,
    request: PinWindowGeometryRequest,
) -> Result<PinWindowGeometry, String> {
    pin_lifecycle::require_writable(Some(&id))?;
    let (x, y, width, height) = native_pin::get_geometry(&id)?;
    let work_area = work_area_for(request).ok_or_else(|| "无法读取显示器工作区".to_string())?;
    let state = app.state::<AppState>();
    let mut runtime = state.pin_runtime.lock_or_recover();
    let locked = runtime
        .options
        .get(&id)
        .ok_or_else(|| "贴图窗口不存在".to_string())?
        .locked;
    let geometry_runtime = runtime.geometries.entry(id.clone()).or_insert(PinGeometryRuntime {
        base_width: width.max(1),
        base_height: height.max(1),
        sequence: 0,
    });
    if locked {
        return Ok(PinWindowGeometry {
            x,
            y,
            width,
            height,
            scale: width as f64 / geometry_runtime.base_width.max(1) as f64,
            sequence: geometry_runtime.sequence,
        });
    }
    let applied = fit_pin_geometry(request, *geometry_runtime, work_area)?;
    native_pin::set_geometry(&id, applied.x, applied.y, applied.width, applied.height)?;
    geometry_runtime.sequence = applied.sequence;
    Ok(applied)
}

#[tauri::command]
pub fn open_url(url: String) -> Result<bool, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only HTTP(S) URLs are allowed".into());
    }
    let status = Command::new("rundll32.exe")
        .arg("url.dll,FileProtocolHandler")
        .arg(&url)
        .status();
    status.map_err(|error| error.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_requires_a_confirmed_selection_png() {
        let state = create_state();
        assert!(confirmed_image(&state).is_err());

        *state.confirmed_png.lock_or_recover() = Some(vec![1, 2, 3].into());
        assert_eq!(
            confirmed_image(&state).expect("confirmed PNG"),
            Arc::<[u8]>::from(vec![1, 2, 3])
        );
    }

    #[test]
    fn uses_gdi_when_dxgi_returns_an_error() {
        let mut reason = None;
        let (frame, backend) = capture_with_gdi_fallback(Err("access lost".into()), |error| {
            reason = Some(error.to_string());
            Ok::<_, String>(42)
        })
        .unwrap();
        assert_eq!(frame, 42);
        assert_eq!(backend, "gdi");
        assert_eq!(reason.as_deref(), Some("access lost"));
    }

    #[test]
    fn memory_bmp_is_top_down_bgra() {
        let bmp = bmp_from_bgra(1, 1, &[0x56, 0x34, 0x12, 0xff]).expect("BMP");
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()), -1);
        assert_eq!(&bmp[54..58], &[0x56, 0x34, 0x12, 0xff]);
    }

    #[test]
    fn gdi_pixels_with_uninitialized_alpha_remain_visible_in_the_capture() {
        let bmp = bmp_from_bgra(2, 1, &[115, 182, 43, 0, 10, 20, 30, 128]).unwrap();
        assert_eq!(&bmp[54..], &[115, 182, 43, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn pin_runtime_opacity_is_clamped_without_persisting_state() {
        assert_eq!(normalized_pin_options(0.05, true, false).opacity, 0.2);
        assert_eq!(normalized_pin_options(1.5, false, true).opacity, 1.0);
        assert!(normalized_pin_options(0.75, true, false).locked);
        assert!(normalized_pin_options(0.75, false, true).passthrough);
    }

    #[test]
    fn first_pin_is_centered_and_following_pins_use_distinct_slots() {
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let first = pin_window_layout(screen, 400.0, 300.0, 0);
        let second = pin_window_layout(screen, 400.0, 300.0, 1);
        assert_eq!((first.x, first.y), (760.0, 390.0));
        assert_ne!((first.x, first.y), (second.x, second.y));
        assert_eq!(
            ((second.x - first.x).abs(), (second.y - first.y).abs()),
            (PIN_CASCADE_STEP, PIN_CASCADE_STEP)
        );
    }

    #[test]
    fn pin_layout_wraps_inside_negative_monitor_bounds() {
        let screen = Rect {
            x: -1920.0,
            y: -120.0,
            width: 1280.0,
            height: 720.0,
        };
        for slot in 0..80 {
            let layout = pin_window_layout(screen, 700.0, 500.0, slot);
            assert!(layout.x >= screen.x + PIN_WINDOW_MARGIN);
            assert!(layout.y >= screen.y + PIN_WINDOW_MARGIN);
            assert!(layout.x + layout.width <= screen.x + screen.width - PIN_WINDOW_MARGIN + 0.5);
            assert!(layout.y + layout.height <= screen.y + screen.height - PIN_WINDOW_MARGIN + 0.5);
        }
    }

    #[test]
    fn oversized_pin_uses_the_only_safe_position() {
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let first = pin_window_layout(screen, 1880.0, 1040.0, 0);
        let later = pin_window_layout(screen, 1880.0, 1040.0, 9);
        assert_eq!(first, later);
        assert_eq!((first.x, first.y), (20.0, 20.0));
    }

    #[test]
    fn logical_pin_geometry_respects_mixed_dpi_and_negative_origins() {
        let physical = logical_pin_to_physical(
            Rect {
                x: -1280.0,
                y: 0.0,
                width: 1280.0,
                height: 720.0,
            },
            -1920,
            0,
            1.5,
            PinWindowLayout {
                x: -1000.0,
                y: 100.0,
                width: 300.0,
                height: 200.0,
            },
        );
        assert_eq!(physical, (-1500, 150, 450, 300));
    }

    #[test]
    fn releasing_one_pin_keeps_others_and_reuses_only_its_slot() {
        let mut runtime = PinRuntimeState::default();
        let first_slot = runtime.reserve("pin-1".into(), Arc::<[u8]>::from(vec![1]), 7);
        let second_slot = runtime.reserve("pin-2".into(), Arc::<[u8]>::from(vec![2]), 7);
        let other_monitor_slot = runtime.reserve("pin-3".into(), Arc::<[u8]>::from(vec![3]), 8);
        assert_eq!((first_slot, second_slot, other_monitor_slot), (0, 1, 0));
        assert_eq!(runtime.latest(), Some("pin-3"));

        runtime.ready.insert("pin-1".into());
        runtime.remove("pin-1");
        assert!(!runtime.data.contains_key("pin-1"));
        assert!(!runtime.options.contains_key("pin-1"));
        assert!(!runtime.placements.contains_key("pin-1"));
        assert!(runtime.data.contains_key("pin-2"));
        runtime.remove("pin-3");
        assert_eq!(runtime.latest(), Some("pin-2"));

        let reused = runtime.reserve("pin-4".into(), Arc::<[u8]>::from(vec![4]), 7);
        assert_eq!(reused, 0);
        assert_eq!(runtime.latest(), Some("pin-4"));
        runtime.remove("pin-4");
        runtime.remove("pin-2");
        assert_eq!(runtime.latest(), None);
    }

    #[test]
    fn pin_window_waits_for_both_image_and_geometry_before_showing() {
        let mut runtime = PinRuntimeState::default();
        runtime.reserve("image-first".into(), Arc::<[u8]>::from(vec![1]), 7);
        assert!(!runtime.mark_ready("image-first"));
        assert!(runtime.mark_initialized("image-first"));

        runtime.reserve("geometry-first".into(), Arc::<[u8]>::from(vec![2]), 7);
        assert!(!runtime.mark_initialized("geometry-first"));
        assert!(runtime.mark_ready("geometry-first"));
    }

    #[test]
    fn crops_bgra_bmp_subregion_into_rgba_and_rejects_out_of_bounds() {
        // 2x2 BGRA image:
        // (0,0)=[B=1,G=2,R=3,A=0], (1,0)=[B=10,G=20,R=30,A=0]
        // (0,1)=[B=4,G=5,R=6,A=0], (1,1)=[B=40,G=50,R=60,A=0]
        let bgra = vec![
            1, 2, 3, 0, 10, 20, 30, 0,
            4, 5, 6, 0, 40, 50, 60, 0,
        ];
        let bmp = capture::bmp_from_bgra(2, 2, &bgra).unwrap();
        let cropped = crop_bgra_bmp_to_rgba(&bmp, 2, 2, 1, 1, 1, 1).unwrap();
        assert_eq!(cropped.dimensions(), (1, 1));
        assert_eq!(cropped.get_pixel(0, 0).0, [60, 50, 40, 255]);

        assert!(crop_bgra_bmp_to_rgba(&bmp, 2, 2, 1, 1, 2, 1).is_err());
        assert!(crop_bgra_bmp_to_rgba(&bmp, 2, 2, 0, 0, 0, 1).is_err());
    }
}
