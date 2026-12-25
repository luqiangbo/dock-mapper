//! 贴图区域视口型「缩略图模式」与裁剪（P02）。
//!
//! 按 `R` 或 `Shift+双击` 进入视口缩略图模式：
//! - 右键拖框选择局部可见区域；
//! - `Shift+拖动` 平移视口内容；
//! - 滚轮支持「整体缩放」或「仅缩放内容」两种模式；
//! - 右键「裁剪」可将当前视口落为裁剪后图像。

use image::RgbaImage;

/// 归一化图像裁剪视口（范围 `[0.0, 1.0]`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizedViewport {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Default for NormalizedViewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }
}

impl NormalizedViewport {
    pub fn is_full(self) -> bool {
        self.x <= 1e-4 && self.y <= 1e-4 && self.w >= 0.999 && self.h >= 0.999
    }

    pub fn clamped(self) -> Self {
        let w = self.w.clamp(0.05, 1.0);
        let h = self.h.clamp(0.05, 1.0);
        let x = self.x.clamp(0.0, (1.0 - w).max(0.0));
        let y = self.y.clamp(0.0, (1.0 - h).max(0.0));
        Self { x, y, w, h }
    }

    /// 按屏幕客户区坐标 `(x0, y0) -> (x1, y1)`（基于当前已显示的视口）计算子视口。
    pub fn sub_region_from_client(
        self,
        client_w: i32,
        client_h: i32,
        start: (i32, i32),
        end: (i32, i32),
    ) -> Option<Self> {
        if client_w <= 4 || client_h <= 4 {
            return None;
        }
        let lx = start.0.min(end.0).clamp(0, client_w);
        let rx = start.0.max(end.0).clamp(0, client_w);
        let ty = start.1.min(end.1).clamp(0, client_h);
        let by = start.1.max(end.1).clamp(0, client_h);
        if rx - lx < 12 || by - ty < 12 {
            return None;
        }
        let fx0 = lx as f64 / client_w as f64;
        let fy0 = ty as f64 / client_h as f64;
        let fw = (rx - lx) as f64 / client_w as f64;
        let fh = (by - ty) as f64 / client_h as f64;
        Some(
            Self {
                x: self.x + fx0 * self.w,
                y: self.y + fy0 * self.h,
                w: fw * self.w,
                h: fh * self.h,
            }
            .clamped(),
        )
    }

    /// `Shift+拖动` 平移视口内容（向右拖动画面即视口窗口向左移动）。
    pub fn pan_by_client_delta(self, dx: i32, dy: i32, client_w: i32, client_h: i32) -> Self {
        if client_w <= 1 || client_h <= 1 {
            return self;
        }
        let shift_x = -(dx as f64 / client_w as f64) * self.w;
        let shift_y = -(dy as f64 / client_h as f64) * self.h;
        Self {
            x: self.x + shift_x,
            y: self.y + shift_y,
            w: self.w,
            h: self.h,
        }
        .clamped()
    }

    /// 仅缩放内容模式下的滚轮缩放（`zoom_factor > 1.0` 放大内容即缩小视口范围）。
    pub fn zoom_content_around(self, zoom_factor: f64, rel_x: f64, rel_y: f64) -> Self {
        if zoom_factor <= 0.01 {
            return self;
        }
        let rx = rel_x.clamp(0.0, 1.0);
        let ry = rel_y.clamp(0.0, 1.0);
        let anchor_x = self.x + rx * self.w;
        let anchor_y = self.y + ry * self.h;
        let next_w = (self.w / zoom_factor).clamp(0.05, 1.0);
        let next_h = (self.h / zoom_factor).clamp(0.05, 1.0);
        Self {
            x: anchor_x - rx * next_w,
            y: anchor_y - ry * next_h,
            w: next_w,
            h: next_h,
        }
        .clamped()
    }

    /// 将归一化视口转换为源位图像素矩形 `(sx, sy, sw, sh)`。
    pub fn to_pixel_rect(self, img_w: u32, img_h: u32) -> (u32, u32, u32, u32) {
        let w_f = img_w.max(1) as f64;
        let h_f = img_h.max(1) as f64;
        let sx = (self.x * w_f).round().clamp(0.0, (img_w.saturating_sub(1)) as f64) as u32;
        let sy = (self.y * h_f).round().clamp(0.0, (img_h.saturating_sub(1)) as f64) as u32;
        let sw = (self.w * w_f).round().clamp(1.0, (img_w - sx).max(1) as f64) as u32;
        let sh = (self.h * h_f).round().clamp(1.0, (img_h - sy).max(1) as f64) as u32;
        (sx, sy, sw, sh)
    }
}

/// 将源 RGBA 图像按当前视口落盘裁剪为新的独立图像（P02 右键「裁剪」）。
pub fn crop_rgba_to_viewport(src: &RgbaImage, vp: NormalizedViewport) -> RgbaImage {
    let (sx, sy, sw, sh) = vp.to_pixel_rect(src.width(), src.height());
    image::imageops::crop_imm(src, sx, sy, sw, sh).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_subregion_pan_zoom_and_crop_work_accurately() {
        let full = NormalizedViewport::default();
        let sub = full
            .sub_region_from_client(200, 100, (50, 25), (150, 75))
            .expect("valid sub");
        assert!((sub.x - 0.25).abs() < 1e-6);
        assert!((sub.y - 0.25).abs() < 1e-6);
        assert!((sub.w - 0.5).abs() < 1e-6);
        assert!((sub.h - 0.5).abs() < 1e-6);

        // Pan right by 40px on 200px viewport moves viewport left by 0.1
        let panned = sub.pan_by_client_delta(40, 0, 200, 100);
        assert!((panned.x - 0.15).abs() < 1e-6);

        // Zoom content 2x around center halves viewport size
        let zoomed = sub.zoom_content_around(2.0, 0.5, 0.5);
        assert!((zoomed.w - 0.25).abs() < 1e-6);
        assert!((zoomed.h - 0.25).abs() < 1e-6);
        assert!((zoomed.x - 0.375).abs() < 1e-6);

        // Crop commit
        let img = RgbaImage::new(400, 200);
        let cropped = crop_rgba_to_viewport(&img, sub);
        assert_eq!(cropped.dimensions(), (200, 100));
    }
}
