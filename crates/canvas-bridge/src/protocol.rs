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
    /// 渲染阶段跳过绘制的节点列表（如正在原位编辑中的文本节点，避免重影）
    pub skip_nodes: Vec<core_session::session::LayerId>,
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
    /// 后台 `figcraft-render` 新帧已渲染并上传 GPU（用于原子撤除 Pending Draft 草稿预览）
    FrameCommitted,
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
    /// Studio 画布点击文字工具或双击已有文字节点时请求原位无框输入
    TextEditRequested {
        screen_pos: [f32; 2],
        world_pos: [f32; 2],
        existing: Option<TextNodeEditInfo>,
    },
    /// Studio 画布发生左键按下（用于点击画布外部时无缝提交当前原位文本）
    CanvasLeftDown {
        screen_pos: [f32; 2],
        world_pos: [f32; 2],
    },
}
