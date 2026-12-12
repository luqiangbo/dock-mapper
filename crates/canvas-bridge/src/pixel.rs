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
    #[test]
    fn rb_swap_preserves_alpha() {
        let mut b = [10, 20, 30, 64];
        super::rgba_to_bgra(&mut b);
        assert_eq!(b, [30, 20, 10, 64]);
    }
}
