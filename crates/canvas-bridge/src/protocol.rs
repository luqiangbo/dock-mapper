pub use core_session::protocol::*;
use figcraft_render::View;
use gpui_kit::gpui::RenderImage;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Premultiplied,
    Straight,
}

#[derive(Clone)]
pub struct RenderJob {
    pub generation: u64,
    pub input: core_session::session::RenderInput,
    pub viewport: ViewportState,
    pub quality: RenderQuality,
    pub alpha: AlphaMode,
}

#[derive(Clone)]
pub struct RenderedFrame {
    pub generation: u64,
    /// Retained 返回的真实像素对齐 View，不是请求的 View。
    pub actual_view: View,
    pub image: Arc<RenderImage>,
}

#[derive(Clone)]
pub enum FrameSource {
    RawCapture {
        image: Arc<RenderImage>,
        size_px: [u32; 2],
    },
    EngineFrame(RenderedFrame),
}
