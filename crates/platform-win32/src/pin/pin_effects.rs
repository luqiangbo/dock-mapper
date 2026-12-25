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
pub fn image_has_transparency(img: &RgbaImage) -> bool {
    img.pixels().any(|p| p.0[3] < 250)
}

/// 对图像应用非破坏性滤镜（灰度、反色、亮度），保留原始 Alpha 通道。
pub fn apply_image_effects(src: &RgbaImage, effects: PinImageEffects) -> RgbaImage {
    if effects.is_identity() {
        return src.clone();
    }
    let bright_factor = (1.0 + f32::from(effects.brightness_step) * 0.1).clamp(0.4, 1.8);
    let mut out = src.clone();
    for px in out.pixels_mut() {
        let mut r = px.0[0] as f32;
        let mut g = px.0[1] as f32;
        let mut b = px.0[2] as f32;
        if effects.grayscale {
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            r = luma;
            g = luma;
            b = luma;
        }
        if effects.invert {
            r = 255.0 - r;
            g = 255.0 - g;
            b = 255.0 - b;
        }
        if effects.brightness_step != 0 {
            r = (r * bright_factor).clamp(0.0, 255.0);
            g = (g * bright_factor).clamp(0.0, 255.0);
            b = (b * bright_factor).clamp(0.0, 255.0);
        }
        px.0[0] = r.round() as u8;
        px.0[1] = g.round() as u8;
        px.0[2] = b.round() as u8;
    }
    out
}

/// 按透明背景模式将带透明度的图像合成为最终显示的 RGBA8：
/// - `Checkerboard`：在透明区绘制 8×8 浅灰/白棋盘格，输出不透明。
/// - `AcceptMouse` / `IgnoreMouse`：保留原始像素 Alpha（若使用 GDI 不透明 Blt，则以中性浅底合成预览，同时 `IgnoreMouse` 由像素 Alpha 表提供 `WM_NCHITTEST` 穿透）。
pub fn composite_transparent_background(
    src: &RgbaImage,
    has_transparency: bool,
    mode: TransparentBgMode,
) -> RgbaImage {
    if !has_transparency || mode != TransparentBgMode::Checkerboard {
        return src.clone();
    }
    let (w, h) = src.dimensions();
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        let cy = (y / 8) & 1;
        for x in 0..w {
            let p = src.get_pixel(x, y).0;
            let a = p[3] as f32 / 255.0;
            if a >= 0.999 {
                out.put_pixel(x, y, image::Rgba([p[0], p[1], p[2], 255]));
            } else {
                let is_light = ((x / 8) & 1) == cy;
                let bg = if is_light { 242.0 } else { 208.0 };
                let inv = 1.0 - a;
                let r = (p[0] as f32 * a + bg * inv).round().clamp(0.0, 255.0) as u8;
                let g = (p[1] as f32 * a + bg * inv).round().clamp(0.0, 255.0) as u8;
                let b = (p[2] as f32 * a + bg * inv).round().clamp(0.0, 255.0) as u8;
                out.put_pixel(x, y, image::Rgba([r, g, b, 255]));
            }
        }
    }
    out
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
}
