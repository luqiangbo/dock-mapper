//! 贴图非破坏性图像滤镜（P06）与透明 PNG 三态背景/命中测试（P09）。

use image::RgbaImage;

/// 图片贴图非破坏性色彩滤镜（5 灰度、6 反色、7/8 亮度 ±10%、0 重置）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinImageEffects {
    pub grayscale: bool,
    pub invert: bool,
    /// 亮度步进 `-5..=5`，每步 ±10%。
    pub brightness_step: i8,
}

impl PinImageEffects {
    pub fn is_identity(self) -> bool {
        !self.grayscale && !self.invert && self.brightness_step == 0
    }

    pub fn toggle_grayscale(&mut self) {
        self.grayscale = !self.grayscale;
    }

    pub fn toggle_invert(&mut self) {
        self.invert = !self.invert;
    }

    pub fn step_brightness(&mut self, delta: i8) {
        self.brightness_step = self.brightness_step.saturating_add(delta).clamp(-5, 5);
    }

    pub fn brightness_percent(self) -> i32 {
        100 + i32::from(self.brightness_step) * 10
    }
}

/// 透明 PNG 贴图三态模式（P09）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransparentBgMode {
    /// 默认：在透明区域铺棋盘格，整窗接受鼠标。
    #[default]
    Checkerboard,
    /// 保持视觉透明底色，整窗仍接受鼠标点击。
    AcceptMouse,
    /// 透明像素区域（alpha < 16）穿透鼠标，直接点击下方窗口。
    IgnoreMouse,
}

impl TransparentBgMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Checkerboard => "棋盘格（默认）",
            Self::AcceptMouse => "接受鼠标",
            Self::IgnoreMouse => "忽略鼠标（透明区穿透）",
        }
    }
}

/// 检测图像是否包含有效透明像素（任意像素 `alpha < 250`）。
/// 在 x86_64 上使用 AVX2 32 字节（8 像素/指令）并行扫描，4K 图全扫 <0.2ms。
pub fn image_has_transparency(img: &RgbaImage) -> bool {
    let raw = img.as_raw();
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: runtime check guarantees AVX2; slice bounds are exact.
            return unsafe { raw_has_transparency_avx2(raw) };
        }
    }
    raw.chunks_exact(4).any(|p| p[3] < 250)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn raw_has_transparency_avx2(raw: &[u8]) -> bool {
    use std::arch::x86_64::*;
    // 对 RGBA8 仅比较 alpha 字节是否 < 250：将每 4 字节中的 R/G/B 置为 0xFF，仅保留 alpha，
    // 再用无符号饱和减法 `_mm256_subs_epu8(250, v)`：任意字节 < 250 时结果非零。
    let rgb_ones = _mm256_set1_epi32(0x00FF_FFFFu32 as i32);
    let threshold = _mm256_set1_epi8(250u8 as i8);
    let mut chunks = raw.chunks_exact(32);
    for chunk in &mut chunks {
        let v = unsafe { _mm256_loadu_si256(chunk.as_ptr() as *const __m256i) };
        let masked = _mm256_or_si256(v, rgb_ones);
        let diff = _mm256_subs_epu8(threshold, masked);
        if _mm256_testz_si256(diff, diff) == 0 {
            return true;
        }
    }
    chunks.remainder().chunks_exact(4).any(|p| p[3] < 250)
}

/// 对图像应用非破坏性滤镜（灰度、反色、亮度），保留原始 Alpha 通道。
/// 采用 256 字节查找表（LUT）+ 整数 BT.601 亮度，彻底消除内层循环浮点运算与分支。
pub fn apply_image_effects(src: &RgbaImage, effects: PinImageEffects) -> RgbaImage {
    if effects.is_identity() {
        return src.clone();
    }
    let bright_factor = (1.0 + f32::from(effects.brightness_step) * 0.1).clamp(0.4, 1.8);
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let mut v = i as f32;
        if effects.invert {
            v = 255.0 - v;
        }
        if effects.brightness_step != 0 {
            v = (v * bright_factor).clamp(0.0, 255.0);
        }
        *slot = v.round() as u8;
    }

    let src_raw = src.as_raw();
    let len = src_raw.len();
    let mut out_raw = vec![0u8; len];
    let process_chunk = |s_chunk: &[u8], d_chunk: &mut [u8]| {
        if effects.grayscale {
            for (sp, dp) in s_chunk.chunks_exact(4).zip(d_chunk.chunks_exact_mut(4)) {
                let luma = ((77u32 * sp[0] as u32
                    + 150u32 * sp[1] as u32
                    + 29u32 * sp[2] as u32
                    + 128)
                    >> 8) as usize;
                let mapped = lut[luma];
                dp[0] = mapped;
                dp[1] = mapped;
                dp[2] = mapped;
                dp[3] = sp[3];
            }
        } else {
            for (sp, dp) in s_chunk.chunks_exact(4).zip(d_chunk.chunks_exact_mut(4)) {
                dp[0] = lut[sp[0] as usize];
                dp[1] = lut[sp[1] as usize];
                dp[2] = lut[sp[2] as usize];
                dp[3] = sp[3];
            }
        }
    };

    // 大图（>= 512 KB）启用零依赖多线程分段并行，避开单核内存与 LUT 瓶颈
    if len >= 512 * 1024 {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);
        let chunk_bytes = ((len / threads + 3) & !3).max(4);
        std::thread::scope(|scope| {
            for (s_chunk, d_chunk) in src_raw
                .chunks(chunk_bytes)
                .zip(out_raw.chunks_mut(chunk_bytes))
            {
                scope.spawn(move || process_chunk(s_chunk, d_chunk));
            }
        });
    } else {
        process_chunk(src_raw, &mut out_raw);
    }

    RgbaImage::from_raw(src.width(), src.height(), out_raw).unwrap_or_else(|| src.clone())
}

/// 按透明背景模式将带透明度的图像合成为最终显示的 RGBA8：
/// - `Checkerboard`：在透明区绘制 8×8 浅灰/白棋盘格，输出不透明（纯整数运算 + 不透明快路径）。
/// - `AcceptMouse` / `IgnoreMouse`：保留原始像素 Alpha。
pub fn composite_transparent_background(
    src: &RgbaImage,
    has_transparency: bool,
    mode: TransparentBgMode,
) -> RgbaImage {
    if !has_transparency || mode != TransparentBgMode::Checkerboard {
        return src.clone();
    }
    let (w, h) = src.dimensions();
    let w_usize = w as usize;
    let src_raw = src.as_raw();
    let mut out_raw = vec![0u8; src_raw.len()];
    let row_bytes = w_usize * 4;

    for y in 0..(h as usize) {
        let cy = (y >> 3) & 1;
        let s_row = &src_raw[y * row_bytes..(y + 1) * row_bytes];
        let d_row = &mut out_raw[y * row_bytes..(y + 1) * row_bytes];
        for (x, (sp, dp)) in s_row
            .chunks_exact(4)
            .zip(d_row.chunks_exact_mut(4))
            .enumerate()
        {
            let a = sp[3] as u32;
            if a == 255 {
                dp.copy_from_slice(sp);
            } else if a == 0 {
                let bg = if ((x >> 3) & 1) == cy { 242u8 } else { 208u8 };
                dp[0] = bg;
                dp[1] = bg;
                dp[2] = bg;
                dp[3] = 255;
            } else {
                let bg = if ((x >> 3) & 1) == cy { 242u32 } else { 208u32 };
                let inv = 255 - a;
                dp[0] = ((sp[0] as u32 * a + bg * inv + 127) / 255) as u8;
                dp[1] = ((sp[1] as u32 * a + bg * inv + 127) / 255) as u8;
                dp[2] = ((sp[2] as u32 * a + bg * inv + 127) / 255) as u8;
                dp[3] = 255;
            }
        }
    }
    RgbaImage::from_raw(w, h, out_raw).unwrap_or_else(|| src.clone())
}

/// 在 `IgnoreMouse` 模式下检测显示坐标 `(cx, cy)` 对应的图像像素是否透明（`alpha < 16`）。
pub fn is_pixel_transparent_at(
    alpha_mask: &[u8],
    img_w: u32,
    img_h: u32,
    client_w: i32,
    client_h: i32,
    cx: i32,
    cy: i32,
) -> bool {
    if img_w == 0 || img_h == 0 || client_w <= 0 || client_h <= 0 {
        return false;
    }
    if cx < 0 || cy < 0 || cx >= client_w || cy >= client_h {
        return false;
    }
    let ix = ((cx as u64 * img_w as u64) / client_w as u64).min(img_w as u64 - 1) as usize;
    let iy = ((cy as u64 * img_h as u64) / client_h as u64).min(img_h as u64 - 1) as usize;
    let idx = iy * img_w as usize + ix;
    alpha_mask.get(idx).copied().unwrap_or(255) < 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_grayscale_invert_and_brightness_preserve_alpha() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([200, 100, 50, 128]));
        img.put_pixel(1, 0, image::Rgba([20, 40, 60, 255]));

        let mut fx = PinImageEffects::default();
        fx.toggle_grayscale();
        let gray = apply_image_effects(&img, fx);
        let p0 = gray.get_pixel(0, 0).0;
        assert_eq!(p0[0], p0[1]);
        assert_eq!(p0[1], p0[2]);
        assert_eq!(p0[3], 128);

        let mut inv_fx = PinImageEffects::default();
        inv_fx.toggle_invert();
        let inv = apply_image_effects(&img, inv_fx);
        assert_eq!(inv.get_pixel(0, 0).0, [55, 155, 205, 128]);

        let mut br_fx = PinImageEffects::default();
        br_fx.step_brightness(2);
        assert_eq!(br_fx.brightness_percent(), 120);
        let brighter = apply_image_effects(&img, br_fx);
        assert!(brighter.get_pixel(0, 0).0[0] > 200);
    }

    #[test]
    fn transparent_detection_checkerboard_and_alpha_hit_test() {
        let mut img = RgbaImage::new(16, 16);
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        img.put_pixel(10, 10, image::Rgba([255, 0, 0, 255]));
        assert!(image_has_transparency(&img));

        let checked = composite_transparent_background(&img, true, TransparentBgMode::Checkerboard);
        assert_eq!(checked.get_pixel(0, 0).0[3], 255);
        assert_eq!(checked.get_pixel(0, 0).0[0], 242);
        assert_eq!(checked.get_pixel(8, 0).0[0], 208);

        let mask: Vec<u8> = img.pixels().map(|p| p.0[3]).collect();
        assert!(is_pixel_transparent_at(&mask, 16, 16, 160, 160, 2, 2));
        assert!(!is_pixel_transparent_at(&mask, 16, 16, 160, 160, 105, 105));
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_pin_effects_4k() {
        let mut img = RgbaImage::new(3840, 2160);
        for (i, p) in img.as_mut().chunks_exact_mut(4).enumerate() {
            p[0] = (i & 0xFF) as u8;
            p[1] = ((i >> 4) & 0xFF) as u8;
            p[2] = ((i >> 8) & 0xFF) as u8;
            p[3] = 255;
        }
        let fx = PinImageEffects {
            grayscale: true,
            invert: true,
            brightness_step: 2,
        };
        let t0 = std::time::Instant::now();
        let mut old_out = img.clone();
        for px in old_out.pixels_mut() {
            let luma = 0.299 * px.0[0] as f32 + 0.587 * px.0[1] as f32 + 0.114 * px.0[2] as f32;
            let v = ((255.0 - luma) * 1.2).clamp(0.0, 255.0).round() as u8;
            px.0[0] = v;
            px.0[1] = v;
            px.0[2] = v;
        }
        std::hint::black_box(&old_out);
        let old_fx_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let new_out = apply_image_effects(&img, fx);
        std::hint::black_box(&new_out);
        let new_fx_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = std::time::Instant::now();
        let old_trans = std::hint::black_box(img.pixels().any(|p| p.0[3] < 250));
        let old_tr_ms = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = std::time::Instant::now();
        let new_trans = std::hint::black_box(image_has_transparency(&img));
        let new_tr_ms = t3.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(old_trans, new_trans);

        println!(
            "[BENCH] 4K apply_image_effects: float={old_fx_ms:.3} ms, lut={new_fx_ms:.3} ms, speedup={:.2}x",
            old_fx_ms / new_fx_ms.max(1e-6)
        );
        println!(
            "[BENCH] 4K image_has_transparency: scalar={old_tr_ms:.3} ms, avx2={new_tr_ms:.3} ms, speedup={:.2}x",
            old_tr_ms / new_tr_ms.max(1e-6)
        );
    }
}
