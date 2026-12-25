use std::path::Path;

use webp_animation::prelude::*;

use crate::RecordError;

/// 用于 WebP 路径的光标 RGBA 叠加快照（坐标相对于录制选区左上角）。
pub struct CursorRgbaOverlay {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct WebpSink {
    encoder: Encoder,
    width: u32,
    height: u32,
    rgba_scratch: Vec<u8>,
    prev_rgba: Vec<u8>,
    has_first_frame: bool,
    last_ts_ms: i32,
    encoded_frames: u64,
}

impl WebpSink {
    pub fn new(width: u32, height: u32, quality: f32) -> Result<Self, RecordError> {
        let options = EncoderOptions {
            kmin: 3,
            kmax: 5,
            minimize_size: false,
            encoding_config: Some(EncodingConfig {
                quality: quality.clamp(1.0, 100.0),
                encoding_type: EncodingType::Lossy(LossyEncodingConfig {
                    segments: 4,
                    sns_strength: 50,
                    filter_strength: 20,
                    ..Default::default()
                }),
                method: 3,
                ..Default::default()
            }),
            ..Default::default()
        };

        let encoder = Encoder::new_with_options((width, height), options)
            .map_err(|e| RecordError::Webp(e.to_string()))?;

        let buf_len = (width as usize) * (height as usize) * 4;
        Ok(Self {
            encoder,
            width,
            height,
            rgba_scratch: vec![0u8; buf_len],
            prev_rgba: Vec::new(),
            has_first_frame: false,
            last_ts_ms: 0,
            encoded_frames: 0,
        })
    }

    /// 写入带行对齐的 BGRA 帧：
    /// - 处理 `row_pitch` 对齐并转换 BGRA -> RGBA（alpha 强制 255）；
    /// - 可选叠加光标；
    /// - 自动跳过与上一帧完全一致的画面，返回 `Ok(false)`；
    /// - 保证写入 `webp-animation` 的时间戳严格递增，返回 `Ok(true)`。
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
            return Err(RecordError::Webp(format!(
                "BGRA 缓冲区尺寸不足: len={}, row_pitch={row_pitch}, expected_row={row_bytes}, h={h}",
                src.len()
            )));
        }

        for y in 0..h {
            let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
            let dst_row = &mut self.rgba_scratch[y * row_bytes..(y + 1) * row_bytes];
            for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }

        if let Some(overlay) = cursor {
            blend_cursor_rgba(&mut self.rgba_scratch, self.width, self.height, overlay);
        }

        if self.has_first_frame && self.rgba_scratch == self.prev_rgba {
            return Ok(false);
        }

        let ts = if self.has_first_frame {
            timestamp_ms.max(self.last_ts_ms.saturating_add(1))
        } else {
            timestamp_ms.max(0)
        };

        self.encoder
            .add_frame(&self.rgba_scratch, ts)
            .map_err(|e| RecordError::Webp(e.to_string()))?;

        if self.prev_rgba.len() != self.rgba_scratch.len() {
            self.prev_rgba.resize(self.rgba_scratch.len(), 0);
        }
        self.prev_rgba.copy_from_slice(&self.rgba_scratch);
        self.has_first_frame = true;
        self.last_ts_ms = ts;
        self.encoded_frames += 1;
        Ok(true)
    }

    /// 直接写入 RGBA8 帧（供回放剪辑导出复用）。
    pub fn push_rgba_buffer(&mut self, rgba: &[u8], timestamp_ms: i32) -> Result<bool, RecordError> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if rgba.len() != expected {
            return Err(RecordError::Webp("WebP RGBA 帧字节长度不匹配".into()));
        }
        if self.has_first_frame && self.prev_rgba.as_slice() == rgba {
            return Ok(false);
        }
        let ts = if self.has_first_frame {
            timestamp_ms.max(self.last_ts_ms.saturating_add(1))
        } else {
            timestamp_ms.max(0)
        };
        self.encoder
            .add_frame(rgba, ts)
            .map_err(|e| RecordError::Webp(e.to_string()))?;
        if self.prev_rgba.len() != expected {
            self.prev_rgba.resize(expected, 0);
        }
        self.prev_rgba.copy_from_slice(rgba);
        self.has_first_frame = true;
        self.last_ts_ms = ts;
        self.encoded_frames += 1;
        Ok(true)
    }

    pub fn encoded_frames(&self) -> u64 {
        self.encoded_frames
    }

    pub fn finalize_to_file(self, final_ts_ms: i32, path: &Path) -> Result<(), RecordError> {
        if !self.has_first_frame {
            return Err(RecordError::Webp("未采集到任何可编码帧".into()));
        }
        let end_ts = final_ts_ms.max(self.last_ts_ms.saturating_add(1));
        let data = self
            .encoder
            .finalize(end_ts)
            .map_err(|e| RecordError::Webp(e.to_string()))?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, &*data)?;
        Ok(())
    }
}

pub(crate) fn blend_cursor_rgba(dst: &mut [u8], dst_w: u32, dst_h: u32, cursor: &CursorRgbaOverlay) {
    let cw = cursor.width as i32;
    let ch = cursor.height as i32;
    let dw = dst_w as i32;
    let dh = dst_h as i32;

    for cy in 0..ch {
        let dy = cursor.y + cy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for cx in 0..cw {
            let dx = cursor.x + cx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let src_idx = ((cy as usize) * (cursor.width as usize) + (cx as usize)) * 4;
            if src_idx + 4 > cursor.rgba.len() {
                continue;
            }
            let a = cursor.rgba[src_idx + 3] as u32;
            if a == 0 {
                continue;
            }
            let dst_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
            let inv_a = 255 - a;
            for c in 0..3 {
                let blended =
                    (cursor.rgba[src_idx + c] as u32 * a + dst[dst_idx + c] as u32 * inv_a + 127)
                        / 255;
                dst[dst_idx + c] = blended as u8;
            }
            dst[dst_idx + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webp_sink_handles_row_pitch_skips_duplicates_and_enforces_monotonic_timestamps() {
        let width = 8u32;
        let height = 4u32;
        let row_pitch = 48usize; // > 8 * 4 = 32
        let mut frame_a = vec![0u8; row_pitch * height as usize];
        let mut frame_b = vec![0u8; row_pitch * height as usize];

        for y in 0..height as usize {
            for x in 0..width as usize {
                let off = y * row_pitch + x * 4;
                // BGRA: blue=10, green=20, red=200, alpha=0 (must become alpha=255)
                frame_a[off..off + 4].copy_from_slice(&[10, 20, 200, 0]);
                // Different pixel for frame B
                frame_b[off..off + 4].copy_from_slice(&[200, 40, 10, 128]);
            }
        }

        let mut sink = WebpSink::new(width, height, 80.0).expect("init webp sink");
        assert!(sink.push_bgra_pitched(&frame_a, row_pitch, 0, None).unwrap());
        // Identical frame should be skipped
        assert!(!sink.push_bgra_pitched(&frame_a, row_pitch, 33, None).unwrap());
        // Non-increasing timestamp should still succeed and bump strictly
        assert!(sink.push_bgra_pitched(&frame_b, row_pitch, 0, None).unwrap());
        assert_eq!(sink.encoded_frames(), 2);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!(
            "dock_mapper_webp_sink_unit_{}_{}.webp",
            std::process::id(),
            nanos
        ));
        sink.finalize_to_file(200, &tmp).expect("finalize webp");

        let bytes = std::fs::read(&tmp).expect("read webp");
        assert!(bytes.len() > 12);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");

        let decoder = Decoder::new(&bytes).expect("decode webp");
        let decoded: Vec<_> = decoder.into_iter().collect();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].dimensions(), (width, height));
        assert_eq!(decoded[0].data()[3], 255);
        assert!(decoded[1].timestamp() > decoded[0].timestamp());
        let _ = std::fs::remove_file(&tmp);
    }
}
