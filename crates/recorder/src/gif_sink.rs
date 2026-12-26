//! 无 FFmpeg 纯 Rust GIF 录屏编码器（模块 R02）。
//!
//! 特性：
//! - 零外部 `ffmpeg.exe`，直接复用已锁定的 `image` / `gif` 纯 Rust NeuQuant 调色板量化编码；
//! - 复用 `D3dCropPipeline` 小尺寸 Staging 纹理局部选区回读，绝不整屏拷贝；
//! - 自动跳过连续完全相同的帧并累加帧延时（大幅缩小体积），支持 10..=100 画质档位映射到量化精度。

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};

use crate::RecordError;
use crate::webp_sink::{CursorRgbaOverlay, bgra_to_rgbx_pitched, blend_cursor_rgba};

/// 将 10.0..=100.0 的画质档位映射为 NeuQuant `speed`（1 最精细、30 最快）。
pub fn quality_to_gif_speed(quality: f32) -> i32 {
    let q = quality.clamp(10.0, 100.0);
    // q=100 -> speed 5（高画质），q=80 -> speed 10（均衡），q=40 -> speed 20（极速小体积）
    let speed = 30.0 - ((q - 10.0) / 90.0) * 25.0;
    (speed.round() as i32).clamp(3, 30)
}

pub struct GifSink {
    encoder: GifEncoder<BufWriter<File>>,
    width: u32,
    height: u32,
    rgba_scratch: Vec<u8>,
    pending_frame: Option<(Vec<u8>, i32)>,
    encoded_frames: u64,
}

impl GifSink {
    pub fn new(
        width: u32,
        height: u32,
        quality: f32,
        output_path: &Path,
    ) -> Result<Self, RecordError> {
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file = File::create(output_path)?;
        let writer = BufWriter::with_capacity(256 * 1024, file);
        let speed = quality_to_gif_speed(quality);
        let mut encoder = GifEncoder::new_with_speed(writer, speed);
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| RecordError::Gif(e.to_string()))?;

        let buf_len = (width as usize) * (height as usize) * 4;
        Ok(Self {
            encoder,
            width,
            height,
            rgba_scratch: vec![0u8; buf_len],
            pending_frame: None,
            encoded_frames: 0,
        })
    }

    pub fn encoded_frames(&self) -> u64 {
        self.encoded_frames + u64::from(self.pending_frame.is_some())
    }

    /// 写入带行对齐的 BGRA 帧（转换为 RGBA、可选叠加光标、自动合并连续重复帧）。
    pub fn push_bgra_pitched(
        &mut self,
        src: &[u8],
        row_pitch: usize,
        timestamp_ms: i32,
        cursor: Option<&CursorRgbaOverlay>,
    ) -> Result<bool, RecordError> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = w * 4;
        if row_pitch < row_bytes || src.len() < row_pitch.saturating_mul(h) {
            return Err(RecordError::Gif(format!(
                "GIF BGRA 缓冲区尺寸不足: len={}, row_pitch={row_pitch}",
                src.len()
            )));
        }

        bgra_to_rgbx_pitched(src, row_pitch, &mut self.rgba_scratch, w, h);
        if let Some(overlay) = cursor {
            blend_cursor_rgba(&mut self.rgba_scratch, self.width, self.height, overlay);
        }

        // 双缓冲零拷贝交换：避免每帧 clone/to_vec 整块像素缓冲区
        if let Some((prev_rgba, prev_ts)) = &self.pending_frame {
            if prev_rgba.as_slice() == self.rgba_scratch.as_slice() {
                return Ok(false);
            }
            let delay_ms = (timestamp_ms - *prev_ts).clamp(20, 10_000) as u32;
            let (mut flush_buf, _) = self.pending_frame.take().expect("checked Some");
            std::mem::swap(&mut self.rgba_scratch, &mut flush_buf);
            let encode_res = self.encode_rgba_frame(flush_buf, delay_ms);
            // 无论编码成败都尽量复用缓冲池；此处仅保留当前新帧到 pending_frame
            let mut next_buf = Vec::new();
            std::mem::swap(&mut self.rgba_scratch, &mut next_buf);
            self.pending_frame = Some((next_buf, timestamp_ms.max(0)));
            encode_res?;
            self.rgba_scratch.resize(w * h * 4, 0);
        } else {
            let mut next_buf = Vec::new();
            std::mem::swap(&mut self.rgba_scratch, &mut next_buf);
            self.pending_frame = Some((next_buf, timestamp_ms.max(0)));
            self.rgba_scratch.resize(w * h * 4, 0);
        }
        Ok(true)
    }

    /// 直接写入 RGBA8 帧（供回放剪辑导出复用）。
    pub fn push_rgba_buffer(&mut self, rgba: &[u8], timestamp_ms: i32) -> Result<bool, RecordError> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if rgba.len() != expected {
            return Err(RecordError::Gif("GIF RGBA 帧字节长度不匹配".into()));
        }
        if let Some((prev_rgba, prev_ts)) = &self.pending_frame {
            if prev_rgba.as_slice() == rgba {
                return Ok(false);
            }
            let delay_ms = (timestamp_ms - *prev_ts).clamp(20, 10_000) as u32;
            let (mut flush_buf, _) = self.pending_frame.take().expect("checked Some");
            let encode_res = self.encode_rgba_frame(std::mem::take(&mut flush_buf), delay_ms);
            flush_buf.resize(expected, 0);
            flush_buf.copy_from_slice(rgba);
            self.pending_frame = Some((flush_buf, timestamp_ms.max(0)));
            encode_res?;
            return Ok(true);
        }
        self.pending_frame = Some((rgba.to_vec(), timestamp_ms.max(0)));
        Ok(true)
    }

    fn encode_rgba_frame(&mut self, rgba: Vec<u8>, delay_ms: u32) -> Result<(), RecordError> {
        let img = RgbaImage::from_raw(self.width, self.height, rgba)
            .ok_or_else(|| RecordError::Gif("构造 GIF 帧图像失败".into()))?;
        let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay_ms.max(20), 1));
        self.encoder
            .encode_frame(frame)
            .map_err(|e| RecordError::Gif(e.to_string()))?;
        self.encoded_frames += 1;
        Ok(())
    }

    /// 刷出最后一帧并关闭 GIF 文件。
    pub fn finalize(mut self, final_timestamp_ms: i32) -> Result<(), RecordError> {
        if let Some((last_rgba, last_ts)) = self.pending_frame.take() {
            let delay_ms = (final_timestamp_ms - last_ts).clamp(40, 2000) as u32;
            self.encode_rgba_frame(last_rgba, delay_ms)?;
        }
        if self.encoded_frames == 0 {
            return Err(RecordError::Gif("未采集到任何可编码 GIF 帧".into()));
        }
        drop(self.encoder);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;

    #[test]
    fn pure_rust_gif_sink_encodes_deduplicated_animation() {
        assert!(quality_to_gif_speed(100.0) < quality_to_gif_speed(40.0));
        let path = std::env::temp_dir().join("dock_mapper_gif_sink_test.gif");
        let mut sink = GifSink::new(32, 24, 85.0, &path).expect("gif sink");
        let mut f1 = vec![0u8; 32 * 24 * 4];
        for px in f1.chunks_exact_mut(4) {
            px.copy_from_slice(&[240, 60, 60, 255]);
        }
        let mut f2 = vec![0u8; 32 * 24 * 4];
        for px in f2.chunks_exact_mut(4) {
            px.copy_from_slice(&[60, 220, 90, 255]);
        }
        assert!(sink.push_rgba_buffer(&f1, 0).expect("f1"));
        // 重复帧自动去重
        assert!(!sink.push_rgba_buffer(&f1, 50).expect("dup"));
        assert!(sink.push_rgba_buffer(&f2, 120).expect("f2"));
        sink.finalize(240).expect("finalize");

        let bytes = std::fs::read(&path).expect("read gif");
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
            .expect("decode gif");
        let frames: Vec<_> = dec.into_frames().collect::<Result<Vec<_>, _>>().expect("frames");
        assert_eq!(frames.len(), 2);
        let _ = std::fs::remove_file(&path);
    }
}
