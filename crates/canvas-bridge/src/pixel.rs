use crate::protocol::*;
use gpui_kit::gpui::{App, RenderImage, Window};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;
use std::sync::Arc;

pub fn rgba_to_bgra(bytes: &mut [u8]) {
    for p in bytes.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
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
