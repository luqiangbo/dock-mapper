use core_session::CoreSession;
use platform_win32::pin::PinContext;
use recorder::{CropRect, MonitorRect};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use storage::settings::LocalStorage;

/// OCR 单块识别结果（物理像素坐标，不耦合 `ocr-translate` 直接依赖）。
#[derive(Debug, Clone)]
pub struct OcrRecognizedBlock {
    pub text: String,
    pub confidence: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct OcrOutput {
    pub text: String,
    pub blocks: Vec<OcrRecognizedBlock>,
}

#[derive(Debug, Clone)]
pub struct TranslatedBlockItem {
    pub rect_px: [f32; 4],
    pub original: String,
    pub translated: String,
}

#[derive(Debug, Clone)]
pub struct QrDecodedItem {
    pub content: String,
    pub center_x: f64,
    pub center_y: f64,
}

/// 由 `apps/dock-mapper` 注入的 OCR / 块级翻译 / 二维码服务窄接口。
pub trait CaptureBridge: Send + Sync {
    fn recognize_png(&self, png: Vec<u8>) -> Result<OcrOutput, String>;
    fn translate_blocks(
        &self,
        blocks: Vec<OcrRecognizedBlock>,
    ) -> Result<Vec<TranslatedBlockItem>, String>;
    fn decode_qr_png(&self, png: &[u8]) -> Result<Vec<QrDecodedItem>, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOutputFormat {
    Mp4H264,
    AnimatedWebp,
}

impl RecordOutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            RecordOutputFormat::Mp4H264 => "mp4",
            RecordOutputFormat::AnimatedWebp => "webp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RecordOutputFormat::Mp4H264 => "MP4 H.264",
            RecordOutputFormat::AnimatedWebp => "WebP 动图",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecordLaunchRequest {
    pub monitor: MonitorRect,
    pub crop: CropRect,
    pub save_dir: PathBuf,
    pub fps: u32,
    pub format: RecordOutputFormat,
    pub include_cursor: bool,
}

/// 由 `apps/dock-mapper/src/window_router.rs` 实现的窗口路由回调。
pub trait HostRouter: Send + Sync {
    fn open_session_in_studio(&self, title: String, session: Arc<CoreSession>);
    fn start_region_recording(&self, req: RecordLaunchRequest);
    fn trigger_screenshot(&self);
    fn trigger_quick_ocr(&self);
    fn trigger_record_region(&self);
    fn request_quit(&self);
}

#[derive(Clone)]
pub struct AppServices {
    pub storage: Arc<LocalStorage>,
    pub pins: PinContext,
    pub ocr: Arc<dyn CaptureBridge>,
    pub router: Arc<dyn HostRouter>,
    pub save_dir: PathBuf,
    pub filename_prefix: String,
    pub record_fps: u32,
    pub record_format: RecordOutputFormat,
    pub record_include_cursor: bool,
}

/// 按录屏区域面积与帧率自适应默认 MP4 H.264 码率（单位 bps，2 Mbps – 18 Mbps）。
pub fn adaptive_mp4_bitrate_bps(width: u32, height: u32, fps: u32) -> u32 {
    let pixels_per_sec = u64::from(width.max(2))
        .saturating_mul(u64::from(height.max(2)))
        .saturating_mul(u64::from(fps.max(1)));
    // 约 0.14 bits/pixel，兼顾清晰桌面文字与合理文件体积。
    (pixels_per_sec / 7).clamp(2_000_000, 18_000_000) as u32
}

pub fn timestamped_filename(prefix: &str, ext: &str) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let safe_prefix = if prefix.trim().is_empty() {
        "DockMapper"
    } else {
        prefix.trim()
    };
    format!("{safe_prefix}_{millis}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_bitrate_scales_with_area_and_clamps() {
        let small = adaptive_mp4_bitrate_bps(320, 240, 30);
        let fhd = adaptive_mp4_bitrate_bps(1920, 1080, 30);
        let uhd = adaptive_mp4_bitrate_bps(3840, 2160, 60);
        assert_eq!(small, 2_000_000);
        assert!(fhd > small && fhd < uhd);
        assert_eq!(uhd, 18_000_000);
    }
}
