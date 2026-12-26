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

/// 高速行对齐 BGRA -> RGBA（alpha 强制 255）批量转换。
/// 在 x86_64 上自动运行时分发 AVX2 (`VPSHUFB`, 32B/inst) 或 SSSE3 (`PSHUFB`, 16B/inst)。
#[inline]
pub(crate) fn bgra_to_rgbx_pitched(
    src: &[u8],
    row_pitch: usize,
    dst: &mut [u8],
    width: usize,
    height: usize,
) {
    let row_bytes = width * 4;
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime check guarantees AVX2; row slices checked by caller.
            unsafe {
                bgra_to_rgbx_pitched_avx2(src, row_pitch, dst, row_bytes, height);
            }
            return;
        }
        if std::arch::is_x86_feature_detected!("ssse3") {
            // SAFETY: runtime check guarantees SSSE3; row slices checked by caller.
            unsafe {
                bgra_to_rgbx_pitched_ssse3(src, row_pitch, dst, row_bytes, height);
            }
            return;
        }
    }
    bgra_to_rgbx_pitched_scalar(src, row_pitch, dst, row_bytes, height);
}

#[inline]
pub(crate) fn bgra_to_rgbx_pitched_scalar(
    src: &[u8],
    row_pitch: usize,
    dst: &mut [u8],
    row_bytes: usize,
    height: usize,
) {
    for y in 0..height {
        let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
        let dst_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
        for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bgra_to_rgbx_pitched_avx2(
    src: &[u8],
    row_pitch: usize,
    dst: &mut [u8],
    row_bytes: usize,
    height: usize,
) {
    use std::arch::x86_64::*;
    let shuffle = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, 2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8,
        11, 14, 13, 12, 15,
    );
    let alpha_mask = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    for y in 0..height {
        let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
        let dst_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
        let mut i = 0usize;
        while i + 32 <= row_bytes {
            let v = unsafe { _mm256_loadu_si256(src_row.as_ptr().add(i) as *const __m256i) };
            let out = _mm256_or_si256(_mm256_shuffle_epi8(v, shuffle), alpha_mask);
            unsafe { _mm256_storeu_si256(dst_row.as_mut_ptr().add(i) as *mut __m256i, out) };
            i += 32;
        }
        while i + 16 <= row_bytes {
            let v = unsafe { _mm_loadu_si128(src_row.as_ptr().add(i) as *const __m128i) };
            let sh = _mm256_castsi256_si128(shuffle);
            let am = _mm256_castsi256_si128(alpha_mask);
            let out = _mm_or_si128(_mm_shuffle_epi8(v, sh), am);
            unsafe { _mm_storeu_si128(dst_row.as_mut_ptr().add(i) as *mut __m128i, out) };
            i += 16;
        }
        while i < row_bytes {
            dst_row[i] = src_row[i + 2];
            dst_row[i + 1] = src_row[i + 1];
            dst_row[i + 2] = src_row[i];
            dst_row[i + 3] = 255;
            i += 4;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn bgra_to_rgbx_pitched_ssse3(
    src: &[u8],
    row_pitch: usize,
    dst: &mut [u8],
    row_bytes: usize,
    height: usize,
) {
    use std::arch::x86_64::*;
    let shuffle = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
    let alpha_mask = _mm_set1_epi32(0xFF00_0000u32 as i32);
    for y in 0..height {
        let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
        let dst_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
        let mut i = 0usize;
        while i + 16 <= row_bytes {
            let v = unsafe { _mm_loadu_si128(src_row.as_ptr().add(i) as *const __m128i) };
            let out = _mm_or_si128(_mm_shuffle_epi8(v, shuffle), alpha_mask);
            unsafe { _mm_storeu_si128(dst_row.as_mut_ptr().add(i) as *mut __m128i, out) };
            i += 16;
        }
        while i < row_bytes {
            dst_row[i] = src_row[i + 2];
            dst_row[i + 1] = src_row[i + 1];
            dst_row[i + 2] = src_row[i];
            dst_row[i + 3] = 255;
            i += 4;
        }
    }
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

        bgra_to_rgbx_pitched(src, row_pitch, &mut self.rgba_scratch, w, h);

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

    #[test]
    fn bgra_to_rgbx_pitched_matches_scalar_across_widths_and_pitches() {
        for &w in &[1usize, 3, 4, 7, 8, 9, 15, 16, 31, 32, 33, 127, 256, 319] {
            let h = 5usize;
            let row_pitch = w * 4 + 28; // intentionally unaligned / padded
            let mut src = vec![0u8; row_pitch * h];
            for (idx, b) in src.iter_mut().enumerate() {
                *b = ((idx * 37 + 13) & 0xFF) as u8;
            }
            let mut got = vec![0u8; w * h * 4];
            let mut expected = vec![0u8; w * h * 4];
            bgra_to_rgbx_pitched(&src, row_pitch, &mut got, w, h);
            bgra_to_rgbx_pitched_scalar(&src, row_pitch, &mut expected, w * 4, h);
            assert_eq!(got, expected, "mismatch for width={w}");
        }
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_recorder_bgra_to_rgbx() {
        let w = 1920usize;
        let h = 1080usize;
        let row_pitch = w * 4 + 64;
        let src = vec![0xA5u8; row_pitch * h];
        let mut dst = vec![0u8; w * h * 4];
        // warmup
        bgra_to_rgbx_pitched_scalar(&src, row_pitch, &mut dst, w * 4, h);
        bgra_to_rgbx_pitched(&src, row_pitch, &mut dst, w, h);

        let iters = 20u32;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            bgra_to_rgbx_pitched_scalar(&src, row_pitch, &mut dst, w * 4, h);
            std::hint::black_box(dst[0]);
        }
        let scalar_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);

        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            bgra_to_rgbx_pitched(&src, row_pitch, &mut dst, w, h);
            std::hint::black_box(dst[0]);
        }
        let simd_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        println!(
            "[BENCH] 1080p pitched BGRA->RGBX: scalar={scalar_ms:.3} ms, avx2={simd_ms:.3} ms, speedup={:.2}x",
            scalar_ms / simd_ms.max(0.000_001)
        );
    }
}
