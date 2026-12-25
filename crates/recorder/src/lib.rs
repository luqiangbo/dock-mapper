//! 无 FFmpeg 区域录屏模块：
//! - 动态 WebP：静态编译 `webp-animation`，仅裁剪选区到小尺寸 Staging 纹理回读。
//! - MP4 H.264：Windows Media Foundation 原生 GPU 硬件编码（3 块纹理环形池零拷贝）。
//! - 4 条 2px 外扩置顶 Win32 边框窗，均设置 `WDA_EXCLUDEFROMCAPTURE`。

#![cfg(target_os = "windows")]

pub mod border_window;
pub mod d3d_crop;
pub mod gif_sink;
pub mod mp4_sink;
pub mod replay_editor;
pub mod session;
pub mod wasapi_audio;
pub mod webp_sink;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

pub use platform_win32::capture::dxgi_capture::MonitorRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    /// H.264 / NV12 硬编要求宽高为偶数，统一向下对齐并至少为 2x2。
    pub fn aligned_even(self) -> Self {
        Self {
            x: self.x,
            y: self.y,
            width: (self.width & !1).max(2),
            height: (self.height & !1).max(2),
        }
    }

    /// 校验选区是否完整落在目标显示器物理像素范围内，并返回偶数对齐后的选区。
    pub fn validate_within(self, monitor_w: u32, monitor_h: u32) -> Result<Self, RecordError> {
        let aligned = self.aligned_even();
        let right = aligned.x.saturating_add(aligned.width);
        let bottom = aligned.y.saturating_add(aligned.height);
        if monitor_w < 2 || monitor_h < 2 {
            return Err(RecordError::InvalidConfig(format!(
                "显示器尺寸过小: {monitor_w}x{monitor_h}"
            )));
        }
        if aligned.x >= monitor_w || aligned.y >= monitor_h || right > monitor_w || bottom > monitor_h
        {
            return Err(RecordError::InvalidConfig(format!(
                "录制选区 ({}, {}, {}x{}) 超出显示器物理边界 ({monitor_w}x{monitor_h})",
                aligned.x, aligned.y, aligned.width, aligned.height
            )));
        }
        Ok(aligned)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecordFormat {
    AnimatedWebp { quality: f32 },
    AnimatedGif { quality: f32 },
    Mp4H264 { bitrate_bps: u32 },
    /// 普通录制模式：落盘到崩溃安全会话缓存目录，结束后转入回放剪辑窗（R04）。
    NormalBundle,
}

#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub rect: CropRect,
    pub fps: u32,
    pub format: RecordFormat,
    pub output_path: PathBuf,
    pub include_cursor: bool,
    pub audio: wasapi_audio::AudioCaptureConfig,
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("Win32 / Media Foundation 错误: {0}")]
    Win32(#[from] windows::core::Error),
    #[error("DXGI 抓屏错误: {0}")]
    Capture(String),
    #[error("无效录制配置: {0}")]
    InvalidConfig(String),
    #[error("WebP 编码错误: {0}")]
    Webp(String),
    #[error("GIF 编码错误: {0}")]
    Gif(String),
    #[error("音频采集错误: {0}")]
    Audio(String),
    #[error("文件写入失败: {0}")]
    Io(#[from] std::io::Error),
}

pub struct RecorderHandle {
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<Result<PathBuf, RecordError>>>,
}

impl RecorderHandle {
    pub(crate) fn new(
        paused: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        join: JoinHandle<Result<PathBuf, RecordError>>,
    ) -> Self {
        Self {
            paused,
            stop,
            join: Some(join),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn stop_and_finish(mut self) -> Result<PathBuf, RecordError> {
        self.stop.store(true, Ordering::Release);
        match self.join.take() {
            Some(h) => h
                .join()
                .map_err(|_| RecordError::Capture("录屏线程 panic".into()))?,
            None => Err(RecordError::Capture("录制会话已结束".into())),
        }
    }
}

impl Drop for RecorderHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            if let Err(err) = handle.join() {
                tracing::error!(?err, "RecorderHandle Drop 等待录屏线程退出时发生 panic");
            }
        }
    }
}

/// 在当前活跃显示器上启动区域录屏。
pub fn start_recording(config: RecordConfig) -> Result<RecorderHandle, RecordError> {
    let screen = platform_win32::capture::active_screen().map_err(RecordError::Capture)?;
    let monitor = MonitorRect {
        x: screen.physical_origin_x,
        y: screen.physical_origin_y,
        width: screen.physical_width,
        height: screen.physical_height,
    };
    session::start_recording_on_monitor(config, monitor)
}

/// 在指定显示器上启动区域录屏。
pub fn start_recording_on_monitor(
    config: RecordConfig,
    monitor: MonitorRect,
) -> Result<RecorderHandle, RecordError> {
    session::start_recording_on_monitor(config, monitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_rect_aligned_even_rounds_down_and_clamps_min() {
        let r = CropRect {
            x: 11,
            y: 13,
            width: 321,
            height: 243,
        }
        .aligned_even();
        assert_eq!(r.x, 11);
        assert_eq!(r.y, 13);
        assert_eq!(r.width, 320);
        assert_eq!(r.height, 242);

        let tiny = CropRect {
            x: 0,
            y: 0,
            width: 1,
            height: 0,
        }
        .aligned_even();
        assert_eq!(tiny.width, 2);
        assert_eq!(tiny.height, 2);
    }

    #[test]
    fn crop_rect_validate_within_checks_monitor_bounds() {
        let ok = CropRect {
            x: 100,
            y: 100,
            width: 321,
            height: 241,
        }
        .validate_within(1920, 1080)
        .expect("should fit");
        assert_eq!(ok.width, 320);
        assert_eq!(ok.height, 240);

        let err = CropRect {
            x: 1800,
            y: 100,
            width: 200,
            height: 200,
        }
        .validate_within(1920, 1080);
        assert!(err.is_err());
    }
}
