use figcraft_doc::{Document, NodeId};
use std::path::PathBuf;
use std::sync::Arc;

/// 只读零拷贝截屏 BGRA8 像素源（由 `canvas-bridge` 用已上传 GPU 的 `RenderImage` 共享提供，避免克隆 4K 帧与首帧 PNG 编码）。
pub trait CaptureBgraSource: Send + Sync {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn scale_factor(&self) -> f32;
    fn bgra_bytes(&self) -> Option<&[u8]>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasMode {
    /// 极速截图模式：允许先用 RawCapture 零延迟拉框，确认或开始标注后切入 EngineFrame
    QuickCapture,
    /// 轻量 Figma 工作台模式：无限画布、缩放平移、图层编辑
    Studio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderBackground {
    /// 遵循文档当前 Page 的背景色（截图美化 soft/dark 与 Studio 工作台默认）
    #[default]
    PageDefault,
    /// 强制透明背景（供 alpha 合成对照或透明贴图预览）
    Transparent,
    /// 强制指定 sRGB RGBA8 实色背景
    SolidRgba8([u8; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportScope {
    Page,
    Selection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportConfig {
    pub format: ExportKind,
    pub scale: f64,
    pub webp_quality: u8,
    pub transparent_background: bool,
    pub scope: ExportScope,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            format: ExportKind::Png,
            scale: 2.0,
            webp_quality: 90,
            transparent_background: false,
            scope: ExportScope::Page,
        }
    }
}

impl ExportConfig {
    pub fn supports_scale(&self) -> bool {
        matches!(self.format, ExportKind::Png | ExportKind::Webp)
    }

    pub fn supports_quality(&self) -> bool {
        self.format == ExportKind::Webp
    }

    pub fn supports_transparent_bg(&self) -> bool {
        matches!(self.format, ExportKind::Png | ExportKind::Webp)
    }

    pub fn output_pixel_size(&self, base_w: f32, base_h: f32) -> (u32, u32) {
        let factor = if self.supports_scale() {
            self.scale.clamp(1.0, 4.0)
        } else {
            1.0
        };
        let w = ((base_w.max(1.0) as f64) * factor)
            .round()
            .clamp(1.0, 16384.0) as u32;
        let h = ((base_h.max(1.0) as f64) * factor)
            .round()
            .clamp(1.0, 16384.0) as u32;
        (w, h)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Png,
    Webp,
    Svg,
    Pdf,
}

impl ExportKind {
    pub fn extension(self) -> &'static str {
        match self {
            ExportKind::Png => "png",
            ExportKind::Webp => "webp",
            ExportKind::Svg => "svg",
            ExportKind::Pdf => "pdf",
        }
    }

    pub fn figcraft_format(self) -> &'static str {
        match self {
            ExportKind::Png => "png",
            ExportKind::Webp => "webp",
            ExportKind::Svg => "svg",
            ExportKind::Pdf => "pdf",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSummary {
    pub id: u64,
    pub name: String,
    pub active: bool,
    pub background_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerItem {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub name: String,
    pub kind: String,
    pub depth: usize,
    pub visible: bool,
    pub locked: bool,
    pub selected: bool,
    pub has_children: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoLayoutSnapshot {
    pub direction: String,
    pub wrap: bool,
    pub gap: f64,
    pub padding: [f64; 4],
    pub main_align: String,
    pub cross_align: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectItemSnapshot {
    pub index: usize,
    pub kind: String,
    pub visible: bool,
    pub radius: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub spread: f64,
    pub color_hex: Option<String>,
    pub color_alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextInspectorSnapshot {
    pub characters: String,
    pub font_family: String,
    pub font_style: String,
    pub font_size: f64,
    pub line_height_mode: String,
    pub line_height_value: Option<f64>,
    pub line_height_label: String,
    pub letter_spacing_percent: f64,
    pub letter_spacing_pixels: Option<f64>,
    pub paragraph_spacing: f64,
    pub auto_resize: String,
    pub text_align: String,
    pub text_align_v: String,
}

/// 画布原位文本编辑目标信息（新建或双击已有文本节点复用同一协议）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextNodeEditInfo {
    pub node_id: u64,
    pub world_pos: [f32; 2],
    pub world_size: [f32; 2],
    pub characters: String,
    pub font_family: String,
    pub font_style: String,
    pub font_size: f64,
    pub color_hex: String,
    pub auto_resize: String,
    pub annotation_style: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeBadge {
    pub bounds_world: RectF,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotationBadge {
    pub angle_deg: f32,
    pub anchor_world: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeHandleDot {
    pub pos_world: [f32; 2],
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeBadge {
    pub anchor_world: [f32; 2],
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameLabelOverlay {
    pub node_id: u64,
    pub name: String,
    pub anchor_world: [f32; 2],
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EllipseArcSnapshot {
    pub start_deg: f64,
    pub sweep_pct: f64,
    pub inner_pct: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PolygonStarSnapshot {
    pub is_star: bool,
    pub point_count: u32,
    pub inner_ratio_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionColorSnapshot {
    pub hex: String,
    pub count: usize,
    pub targets_json: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FramePresetItem {
    pub category: &'static str,
    pub name: &'static str,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InspectorSnapshot {
    /// 由核心聚合的不同值与不适用字段；UI 不得根据首个节点猜测。
    pub mixed_fields: Vec<String>,
    pub unsupported_fields: Vec<String>,
    pub node_id: u64,
    pub name: String,
    pub kind: String,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    pub blend_mode: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub fill_hex: Option<String>,
    pub fill_visible: bool,
    pub stroke_hex: Option<String>,
    pub stroke_visible: bool,
    pub stroke_weight: f64,
    pub stroke_align: String,
    pub stroke_cap_start: String,
    pub stroke_cap: String,
    pub stroke_join: String,
    pub stroke_dashed: bool,
    pub stroke_dash: f64,
    pub stroke_gap: f64,
    pub corner_radius: f64,
    pub corner_radii: [f64; 4],
    pub corner_smoothing: f64,
    pub supports_corners: bool,
    pub supports_independent_corners: bool,
    pub supports_fill: bool,
    pub supports_stroke: bool,
    pub is_group: bool,
    pub is_frame: bool,
    pub has_children: bool,
    pub clip_content: bool,
    pub is_arrow: bool,
    pub is_line: bool,
    pub is_mask: bool,
    pub has_parent_frame: bool,
    pub parent_has_auto_layout: bool,
    pub absolute_position: bool,
    pub supports_constraints: bool,
    pub constraint_h: String,
    pub constraint_v: String,
    pub sizing_h: String,
    pub sizing_v: String,
    pub auto_layout: Option<AutoLayoutSnapshot>,
    pub effects: Vec<EffectItemSnapshot>,
    pub has_shadow: bool,
    pub shadow_radius: f64,
    pub shadow_offset_y: f64,
    pub has_layer_blur: bool,
    pub layer_blur_radius: f64,
    pub has_background_blur: bool,
    pub background_blur_radius: f64,
    pub text: Option<TextInspectorSnapshot>,
    pub ellipse_arc: Option<EllipseArcSnapshot>,
    pub polygon_star: Option<PolygonStarSnapshot>,
    pub selection_colors: Vec<SelectionColorSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolDefaults {
    pub text_font_family: String,
    pub text_font_style: String,
    pub text_font_size: f64,
    pub text_color_hex: String,
    pub shape_fill_hex: Option<String>,
    pub shape_stroke_hex: Option<String>,
    pub shape_stroke_weight: f64,
    pub shape_corner_radius: f64,
    pub line_color_hex: String,
    pub line_stroke_weight: f64,
}

impl Default for ToolDefaults {
    fn default() -> Self {
        Self {
            text_font_family: "Microsoft YaHei UI".to_string(),
            text_font_style: "Regular".to_string(),
            text_font_size: 18.0,
            text_color_hex: "#111827".to_string(),
            shape_fill_hex: Some("#D9D9D9".to_string()),
            shape_stroke_hex: None,
            shape_stroke_weight: 2.0,
            shape_corner_radius: 0.0,
            line_color_hex: "#EF4444".to_string(),
            line_stroke_weight: 2.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentOverview {
    pub title: String,
    pub file_path: Option<PathBuf>,
    pub dirty: bool,
    pub active_tool: String,
    pub tool_defaults: ToolDefaults,
    pub page_id: u64,
    pub page_background_hex: String,
    pub pages: Vec<PageSummary>,
    pub layers: Vec<LayerItem>,
    pub selection: Vec<u64>,
    pub inspector: Option<InspectorSnapshot>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_labels: Vec<String>,
    pub redo_labels: Vec<String>,
    pub hovered_node_id: Option<u64>,
    pub in_vector_edit: bool,
    pub version_count: usize,
    pub is_version_preview: bool,
    pub is_text_preview: bool,
    pub can_boolean_ops: bool,
    pub can_ungroup: bool,
    pub primary_frame_id: Option<u64>,
    pub content_bounds: Option<RectF>,
    pub selection_bounds: Option<RectF>,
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

#[derive(Debug, Clone, PartialEq)]
pub struct GuideLine {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub label: Option<String>,
    pub dashed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasCursorHint {
    #[default]
    Default,
    Crosshair,
    Move,
    ResizeH,
    ResizeV,
    ResizeNwSe,
    ResizeNeSw,
    Rotate,
    Grab,
    Grabbing,
    Text,
    Copy,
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

#[derive(Debug, Clone, PartialEq)]
pub enum DraftPreview {
    Rect {
        rect: RectF,
        color_rgba: u32,
        stroke_width: f32,
        filled: bool,
        corner_radius: f32,
    },
    Ellipse {
        rect: RectF,
        color_rgba: u32,
        stroke_width: f32,
        filled: bool,
    },
    Line {
        start: [f32; 2],
        end: [f32; 2],
        color_rgba: u32,
        stroke_width: f32,
    },
    Arrow {
        start: [f32; 2],
        end: [f32; 2],
        color_rgba: u32,
        stroke_width: f32,
    },
    Freehand {
        points: Vec<[f32; 2]>,
        color_rgba: u32,
        stroke_width: f32,
    },
    Blur {
        rect: RectF,
    },
}

#[derive(Debug, Clone, Default)]
pub struct OverlaySnapshot {
    /// 截图选区（画布局部逻辑坐标）
    pub capture_crop: Option<RectF>,
    /// 截图美化实时预览：选区逻辑圆角半径（S05）
    pub capture_crop_corner_radius: f32,
    /// 截图美化实时预览：边框颜色(RGBA)与逻辑宽度（S05）
    pub capture_border_preview: Option<(u32, f32)>,
    /// 辅助定位：全屏鼠标十字指示线（画布局部逻辑坐标，S06）
    pub capture_cursor_guides: Option<[f32; 2]>,
    /// 辅助定位：选区中心线与延长边框辅助线（S06）
    pub capture_crop_guides: bool,
    /// 辅助定位：选区三分法九宫格（S06）
    pub capture_rule_of_thirds: bool,
    /// 截图未落框前：element_detection 探测到的窗口/控件框（画布局部逻辑坐标）
    pub detected_window_rect: Option<RectF>,
    /// 选中节点包围盒（文档世界坐标）
    pub selection_bounds: Option<RectF>,
    /// 选中单个箭头/线段时的双端点编辑手柄（起点/终点世界坐标，替代 8 向拉伸框）
    pub endpoint_handles: Option<([f32; 2], [f32; 2])>,
    /// 可调曲率的中点，坐标与端点相同。
    pub bend_handle: Option<[f32; 2]>,
    /// 橡皮擦圆形预览光标（世界坐标圆心与逻辑半径）
    pub eraser_cursor: Option<([f32; 2], f32)>,
    /// 水彩橡皮擦拖尾采样点：`(世界坐标, 半径, 归一化透明度 0.0..=1.0)`。
    pub eraser_trail: Vec<([f32; 2], f32, f32)>,
    /// 悬停节点包围盒（文档世界坐标）
    pub hover_bounds: Option<RectF>,
    /// 引擎框选矩形（文档世界坐标）
    pub marquee_rect: Option<RectF>,
    /// 按住 Alt 测距时的目标节点轮廓框（文档世界坐标）
    pub measure_box: Option<RectF>,
    /// 对齐吸附辅助线与 Alt 测距红线（文档世界坐标）
    pub snap_guides: Vec<GuideLine>,
    /// 是否绘制 8 向缩放手柄
    pub show_resize_handles: bool,
    /// 引擎推荐光标形态
    pub cursor_hint: CanvasCursorHint,
    /// 只读 OCR 文本高亮层（绝不污染 figcraft-doc）
    pub ocr_blocks: Vec<OcrOverlayBlock>,
    /// 交互期轻量几何预览（拖动期间仅由 GPU 叠加层绘制，松手后再提交到 CoreSession）
    pub draft_preview: Option<DraftPreview>,
    /// 选中/拖拽缩放/新建图形时的包围盒正下方尺寸徽章（如 `292 × 75`）
    pub size_badge: Option<SizeBadge>,
    /// 旋转拖动时的实时角度浮标（如 `45°`）
    pub rotation_badge: Option<RotationBadge>,
    /// 形状生成器：悬停/拖选中的可合并区域轮廓（文档世界坐标，每个区域含外轮廓与孔洞多边形）
    pub shape_builder_regions: Vec<Vec<Vec<[f32; 2]>>>,
    /// 形状生成器：当前操作是删除（true）还是合并（false）
    pub shape_builder_remove: bool,
    /// 单选非旋转圆角节点的世界坐标圆角半径 `[tl, tr, br, bl]`，用于让绿色选区轮廓贴合圆角
    pub selection_corner_radii: Option<[f32; 4]>,
    /// 选中形状的圆角快捷点 / 星形内径 / 多边形边数拖拽控制点
    pub shape_handles: Vec<ShapeHandleDot>,
    /// 拖拽形状控制点时的实时读数浮标（如 `半径 23.3`）
    pub shape_badge: Option<ShapeBadge>,
    /// 顶层画框/分区左上角标题标签（支持点击/拖拽选中和移动含子元素的画框）
    pub frame_labels: Vec<FrameLabelOverlay>,
}

#[derive(Debug, Clone)]
pub enum CanvasPointerEvent {
    Hover {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
        alt: bool,
        ctrl: bool,
    },
    DoubleClick {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
        alt: bool,
        ctrl: bool,
    },
    Down {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        button: u8,
        shift: bool,
        alt: bool,
        ctrl: bool,
    },
    Move {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        shift: bool,
        alt: bool,
        ctrl: bool,
    },
    Up {
        world_pos: [f32; 2],
        screen_pos: [f32; 2],
        button: u8,
        shift: bool,
        alt: bool,
        ctrl: bool,
    },
}

/// 只读截图原位译文覆盖块（完全独立于 `figcraft-doc`，不产生任何节点或控制框）
#[derive(Debug, Clone, PartialEq)]
pub struct TranslationOverlayBlock {
    /// 世界坐标（逻辑像素）下的遮罩/排版矩形
    pub bounds_world: RectF,
    /// 原始成员行的遮罩，避免合段矩形抹掉行间内容和短末行旁的图标。
    pub masks_world: Vec<RectF>,
    /// 译文内容
    pub translated: String,
    /// 原文内容
    pub original: String,
    /// 统一归一化后的字号（逻辑像素）
    pub font_size_px: f32,
    /// 是否归入标题档
    pub is_heading: bool,
    /// 边缘采样得到的背景遮罩色（RGBA 0..255）
    pub bg_rgba: [u8; 4],
    /// 渐变背景终点色（当外围四边存在明显色差时启用渐变擦除，None 表示纯色）
    pub bg_gradient_end_rgba: Option<[u8; 4]>,
    /// 渐变方向角度（度：180.0 = 纵向自上而下，90.0 = 横向自左向右）
    pub bg_gradient_angle_deg: f32,
    /// 高对比文字色（RGBA 0..255）
    pub text_rgba: [u8; 4],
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
    fn document_overview(&self) -> Result<DocumentOverview, String>;

    /// 右键打开画布菜单前，如点击点命中了未选中的节点，则自动将其选中（类似 Figma 右键体验）。
    fn hit_select_at_world(&self, _world_pos: [f32; 2]) -> Result<bool, String> {
        Ok(false)
    }

    /// 命中测试文档世界坐标处的顶层文本节点，用于双击原位重编辑。
    fn text_node_at_world(&self, _world_pos: [f32; 2]) -> Result<Option<TextNodeEditInfo>, String> {
        Ok(None)
    }

    /// 按节点 ID 查询文本节点原位编辑信息。
    fn text_node_info(&self, _node_id: u64) -> Result<Option<TextNodeEditInfo>, String> {
        Ok(None)
    }

    /// 标记当前正由 GPUI 原位编辑器接管的文本节点（渲染层通过 `Options.skip` 隐藏原节点避免重影）。
    fn set_editing_text_node(&self, _node_id: Option<u64>) -> Result<(), String> {
        Ok(())
    }

    /// 查询当前需要在 `figcraft-render` 中跳过绘制的节点列表。
    fn skip_render_nodes(&self) -> Result<Vec<NodeId>, String> {
        Ok(Vec::new())
    }
}
