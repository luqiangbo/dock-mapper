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
    /// 可选局部光栅化世界坐标区域（分层截图模式下仅渲染选区标注层，避免整屏 4K 重绘）
    pub region_world: Option<RectF>,
    pub quality: RenderQuality,
    pub alpha: AlphaMode,
    pub background: RenderBackground,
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

#[derive(Clone, Debug)]
pub enum CanvasViewEvent {
    /// 文档、选区或引擎状态可能已更新（供 Studio 图层树与右侧检查器刷新只读快照）
    DocumentChanged,
    /// 画布缩放或视口变化
    ViewportChanged { zoom: f32 },
    /// 当画布未将指针事件交给 FigCraft 引擎时（例如极速截图拉框阶段），转发给宿主壳层处理
    Pointer {
        event: CanvasPointerEvent,
        viewport: ViewportState,
    },
    /// Studio 画布右键单击（未拖动平移）请求打开上下文菜单
    ContextMenuRequested {
        screen_pos: [f32; 2],
        world_pos: [f32; 2],
    },
}
