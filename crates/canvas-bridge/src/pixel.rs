use crate::protocol::*;
use gpui_kit::gpui::{App, RenderImage, Window};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;
use std::sync::Arc;

pub fn rgba_to_bgra(bytes: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime feature check guarantees AVX2 availability; pointer bounds are exact.
            unsafe {
                rgba_to_bgra_avx2(bytes);
            }
            return;
        }
        if std::arch::is_x86_feature_detected!("ssse3") {
            // SAFETY: runtime feature check guarantees SSSE3 availability; pointer bounds are exact.
            unsafe {
                rgba_to_bgra_ssse3(bytes);
            }
            return;
        }
    }
    rgba_to_bgra_scalar(bytes);
}

#[inline]
fn rgba_to_bgra_scalar(bytes: &mut [u8]) {
    for p in bytes.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn rgba_to_bgra_avx2(bytes: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, //
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
    );
    let mut chunks = bytes.chunks_exact_mut(32);
    for chunk in &mut chunks {
        let ptr = chunk.as_mut_ptr() as *mut __m256i;
        let v = unsafe { _mm256_loadu_si256(ptr) };
        let swapped = _mm256_shuffle_epi8(v, mask);
        unsafe { _mm256_storeu_si256(ptr, swapped) };
    }
    rgba_to_bgra_scalar(chunks.into_remainder());
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn rgba_to_bgra_ssse3(bytes: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
    let mut chunks = bytes.chunks_exact_mut(16);
    for chunk in &mut chunks {
        let ptr = chunk.as_mut_ptr() as *mut __m128i;
        let v = unsafe { _mm_loadu_si128(ptr) };
        let swapped = _mm_shuffle_epi8(v, mask);
        unsafe { _mm_storeu_si128(ptr, swapped) };
    }
    rgba_to_bgra_scalar(chunks.into_remainder());
}
pub fn bgra_to_render_image(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
) -> Result<Arc<RenderImage>, String> {
    let buffer = RgbaImage::from_raw(width, height, bytes).ok_or("无效的 BGRA 帧长度")?;
    let frames: SmallVec<[Frame; 1]> = smallvec::smallvec![Frame::new(buffer)];
    Ok(Arc::new(RenderImage::new(frames)))
}

#[derive(Default)]
pub struct GpuImageSlot {
    current: Option<FrameSource>,
}
impl GpuImageSlot {
    pub fn current(&self) -> Option<&FrameSource> {
        self.current.as_ref()
    }
    pub fn replace(&mut self, next: FrameSource, window: &mut Window, cx: &mut App) {
        if let Some(old) = self.current.replace(next) {
            Self::release(old, Some(window), cx);
        }
    }
    pub fn clear(&mut self, window: Option<&mut Window>, cx: &mut App) {
        if let Some(old) = self.current.take() {
            Self::release(old, window, cx);
        }
    }
    fn release(source: FrameSource, window: Option<&mut Window>, cx: &mut App) {
        let img = match source {
            FrameSource::RawCapture { image, .. } => image,
            FrameSource::EngineFrame(f) => f.image,
        };
        cx.drop_image(img, window);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::compute_reprojection_rect;
    use figcraft_render::View;

    #[test]
    fn rb_swap_preserves_alpha() {
        let mut b = [10, 20, 30, 64];
        super::rgba_to_bgra(&mut b);
        assert_eq!(b, [30, 20, 10, 64]);

        // 覆盖 AVX2 (32B)、SSSE3 (16B) 与标量尾部的全部对齐与长度组合
        for len in [0usize, 4, 8, 12, 16, 20, 28, 32, 36, 60, 64, 132, 1028] {
            let mut fast: Vec<u8> = (0..len).map(|i| (i * 37 + 13) as u8).collect();
            let mut expected = fast.clone();
            super::rgba_to_bgra(&mut fast);
            super::rgba_to_bgra_scalar(&mut expected);
            assert_eq!(fast, expected, "mismatch at len={len}");
        }
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_rgba_to_bgra_4k() {
        let len = 3840 * 2160 * 4;
        let mut buf_old = vec![0x5Au8; len];
        let mut buf_new = vec![0x5Au8; len];
        let iters = 20;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            super::rgba_to_bgra_scalar(std::hint::black_box(&mut buf_old));
        }
        let old_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            super::rgba_to_bgra(std::hint::black_box(&mut buf_new));
        }
        let new_ms = t1.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        println!(
            "[BENCH] 4K rgba_to_bgra: scalar={old_ms:.3} ms, avx2={new_ms:.3} ms, speedup={:.2}x",
            old_ms / new_ms.max(1e-6)
        );
    }

    #[test]
    fn gpu_slot_retains_frame_across_viewport_reprojections() {
        let img = bgra_to_render_image(100, 80, vec![255; 100 * 80 * 4]).unwrap();
        let frame = RenderedFrame {
            generation: 1,
            actual_view: View {
                origin: (0.0, 0.0),
                scale: 1.0,
                width: 100,
                height: 80,
            },
            image: img,
        };
        let slot = GpuImageSlot {
            current: Some(FrameSource::EngineFrame(frame)),
        };

        // 连续缩放/平移视口时，槽位始终保留旧帧纹理，不清空且能即时重投影到新坐标
        for (origin, zoom, expected_w, expected_h) in [
            ([0.0, 0.0], 1.0, 100.0, 80.0),
            ([10.0, 5.0], 2.0, 200.0, 160.0),
            ([-20.0, -10.0], 0.5, 50.0, 40.0),
        ] {
            let Some(FrameSource::EngineFrame(retained)) = slot.current() else {
                panic!("existing GPU frame must remain retained during viewport interaction");
            };
            let vp = ViewportState {
                origin_world: origin,
                zoom,
                viewport_px: [100, 80],
                scale_factor: 1.0,
            };
            let rect = compute_reprojection_rect(&retained.actual_view, vp);
            assert!((rect.w - expected_w).abs() < 1e-3);
            assert!((rect.h - expected_h).abs() < 1e-3);
            assert!((rect.x - (-origin[0] * zoom)).abs() < 1e-3);
            assert!((rect.y - (-origin[1] * zoom)).abs() < 1e-3);
        }
    }
}
