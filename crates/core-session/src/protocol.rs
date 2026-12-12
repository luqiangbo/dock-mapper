use figcraft_doc::{Document, NodeId};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasMode {
    /// 极速截图模式：允许先用 RawCapture 零延迟拉框，确认或开始标注后切入 EngineFrame
    QuickCapture,
    /// 轻量 Figma 工作台模式：无限画布、缩放平移、图层编辑
    Studio,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportState {
    /// 视口左上角对应的文档世界坐标（逻辑像素）
    pub origin_world: [f32; 2],
    /// 缩放倍率（1.0 = 100%）
    pub zoom: f32,
    /// 画布物理像素宽高
    pub viewport_px: [u32; 2],
    /// 显示器 DPI 缩放因子（如 1.0 / 1.25 / 1.5 / 2.0）
    pub scale_factor: f32,
}

impl ViewportState {
    pub fn validate(&self) -> Result<(), String> {
        if !self.zoom.is_finite()
            || self.zoom <= 0.0
            || !self.scale_factor.is_finite()
            || self.scale_factor < 0.5
            || !self.origin_world.iter().all(|x| x.is_finite())
            || self.viewport_px.contains(&0)
            || self.viewport_px.iter().any(|x| *x > 16384)
        {
            return Err("视口尺寸、DPI 或缩放无效".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderQuality {
    InteractiveLod,
    Full,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideLine {
    pub start: [f32; 2],
    pub end: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct OcrOverlayBlock {
    pub id: u64,
    /// 文档逻辑坐标系下的文本块包围盒（原始物理像素已除以采集 DPI）
    pub bounds_world: RectF,
    pub hovered: bool,
    pub selected: bool,
    pub inline_translation: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct OverlaySnapshot {
    /// 截图选区（画布局部逻辑坐标）
    pub capture_crop: Option<RectF>,
    /// 截图未落框前：element_detection 探测到的窗口/控件框（画布局部逻辑坐标）
    pub detected_window_rect: Option<RectF>,
    /// 选中节点包围盒（文档世界坐标）
    pub selection_bounds: Option<RectF>,
    /// 悬停节点包围盒（文档世界坐标）
    pub hover_bounds: Option<RectF>,
    /// 对齐吸附辅助线（文档世界坐标）
    pub snap_guides: Vec<GuideLine>,
    /// 是否绘制 8 向缩放手柄
    pub show_resize_handles: bool,
    /// 只读 OCR 文本高亮层（绝不污染 figcraft-doc）
    pub ocr_blocks: Vec<OcrOverlayBlock>,
}

#[derive(Debug, Clone)]
pub enum CanvasPointerEvent {
    Hover {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
    },
    DoubleClick {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
    },
    Down {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        button: u8,
        shift: bool,
    },
    Move {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
    },
    Up {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        button: u8,
    },
}

/// 引擎对外唯一窄接口（core-session 实现，canvas-bridge 与 app-ui 消费）
pub trait SessionPort: Send + Sync {
    fn run_command(&self, cmd_id: &str, params_json: &str) -> Result<(), String>;
    fn handle_pointer(
        &self,
        event: CanvasPointerEvent,
        viewport: ViewportState,
    ) -> Result<bool, String>;
    fn current_render_input(&self) -> Result<(u64, Arc<Document>, NodeId), String>;
    fn overlay_snapshot(&self) -> Result<OverlaySnapshot, String>;
}
