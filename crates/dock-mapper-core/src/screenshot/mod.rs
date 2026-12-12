use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::Cursor,
    sync::{atomic::AtomicU64, Arc, Mutex, MutexGuard},
    thread,
    time::Instant,
};

pub mod capture;
pub mod clipboard;
pub mod cursor_capture;
pub mod element_detection;
pub mod gif_recorder;
pub mod capture_limits;
pub mod region_session;
pub mod live_capture;
#[allow(dead_code)]
pub mod pin_geometry;
#[allow(dead_code)]
pub mod pin_runtime;
pub mod stitch;
#[path = "windows.rs"]
pub mod window_candidates;

pub use pin_geometry::{PinWindowGeometry, PinWindowGeometryRequest, PinGeometryRuntime};
pub use pin_runtime::{PinOptions, PinRuntimeState};

pub trait DiagnosticMutex<T> {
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
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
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
    pub mode: CaptureMode,
}

#[derive(Default)]
pub struct CaptureSessionState {
    pub capture: Mutex<Option<CaptureData>>,
    pub pin_runtime: Mutex<pin_runtime::PinRuntimeState>,
    pub pin_generation: AtomicU64,
    pub confirmed_png: Mutex<Option<Arc<[u8]>>>,
    pub capture_generation: AtomicU64,
    pub dxgi_capture: Mutex<crate::dxgi_capture::CaptureManager>,
}
