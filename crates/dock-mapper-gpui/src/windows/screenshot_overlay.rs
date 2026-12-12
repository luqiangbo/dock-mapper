//! Zero-copy GPUI full-screen screenshot capture, selection, interactive vector annotation,
//! object secondary editing & eraser, per-tool frosted secondary menus, wheel sizing,
//! full keyboard shortcuts, in-place OCR block selection & translated overlay export,
//! Pixel magnifier with attached info card, and native Win32 pin overlay.

use crate::state::DockMapperGlobal;
use super::ocr_experience::{AutomaticOcr, RecognitionPurpose};
use crate::windows::annotations::{
    annotation_bounds, apply_explicit_selection_size, apply_selection_drag_constrained,
    arrow_polyline, compute_toolbar_placement, decorate_output_rgba, fit_rect_to_aspect,
    format_ocr_as_markdown, format_pixel_color, format_step_number, hex_to_rgba,
    hit_test_annotation, hit_test_selection_handle, hit_test_selection_handle_with_mode,
    is_light_color, parse_aspect_ratio_str, rasterize_annotations_onto_crop,
    rasterize_translated_blocks_onto_crop, resize_annotation_from_snapshot, rgba_to_hex,
    rounded_rect_polyline, sample_mosaic_preview_cells, Annotation, AnnotationShape,
    AnnotationStack, AnnotationTool, AspectRatioPreset, NumberAppearance, NumberFormat,
    OutputDecoration, SelectionHandle, TranslatedOverlayBlock, MACARON_PALETTE, PALETTE_SWATCHES,
};
use dock_mapper_core::{
    config::{
        AnnotationArrowType, AnnotationArrowhead, AnnotationFillStyle, AnnotationStrokeStyle,
        AnnotationToolStyleConfig, CaptureSizeUnit, ColorCopyFormat, MosaicEffect,
    },
    events::{DomainEvent, UiCommand},
    ocr::OcrTextBlock,
    screenshot::{CaptureData, CaptureMode},
    translation::{self, TranslationBlock},
    ocr_tasks::{OcrSource, TaskOwner, TaskRegistry, session_id},
    AppContext as CoreContext,
};
use dock_mapper_native_win::native_pin;
use gpui_kit::assets::IconName;
use gpui_kit::base::{GlobalState, SelectableText, TextSelection};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    tooltip::Tooltip,
    Disableable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use image::{ImageFormat, RgbaImage};
use std::cell::Cell;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Remembered annotation tool index across capture sessions when `experience.remember_tool` is enabled.
static LAST_ANNOTATION_TOOL: AtomicU8 = AtomicU8::new(0);

fn tool_to_code(tool: AnnotationTool) -> u8 {
    match tool {
        AnnotationTool::Select => 0,
        AnnotationTool::Rect => 1,
        AnnotationTool::Ellipse => 2,
        AnnotationTool::Diamond => 3,
        AnnotationTool::Arrow => 4,
        AnnotationTool::Line => 5,
        AnnotationTool::Pen => 6,
        AnnotationTool::Highlighter => 7,
        AnnotationTool::Mosaic => 8,
        AnnotationTool::StepNumber => 9,
        AnnotationTool::Text => 10,
        AnnotationTool::Eraser => 11,
        AnnotationTool::Picker => 12,
    }
}

fn code_to_tool(code: u8) -> AnnotationTool {
    match code {
        1 => AnnotationTool::Rect,
        2 => AnnotationTool::Ellipse,
        3 => AnnotationTool::Diamond,
        4 => AnnotationTool::Arrow,
        5 => AnnotationTool::Line,
        6 => AnnotationTool::Pen,
        7 => AnnotationTool::Highlighter,
        8 => AnnotationTool::Mosaic,
        9 => AnnotationTool::StepNumber,
        10 => AnnotationTool::Text,
        11 => AnnotationTool::Eraser,
        12 => AnnotationTool::Picker,
        _ => AnnotationTool::Select,
    }
}

/// Old settings remain readable, but new captures use the compact tool set.
fn compact_tool(tool: AnnotationTool) -> AnnotationTool {
    match tool {
        AnnotationTool::Ellipse | AnnotationTool::Diamond => AnnotationTool::Rect,
        AnnotationTool::Line => AnnotationTool::Arrow,
        AnnotationTool::Picker => AnnotationTool::Select,
        other => other,
    }
}

const CAPTURE_PALETTE: &[[u8; 4]] = &[
    [245, 34, 45, 255], [250, 84, 28, 255], [250, 173, 20, 255],
    [250, 219, 20, 255], [82, 196, 26, 255], [19, 194, 194, 255],
    [22, 119, 255, 255], [47, 84, 235, 255], [114, 46, 209, 255],
    [235, 47, 150, 255], [255, 255, 255, 255], [24, 24, 27, 255],
];

fn submits_canvas_text(key: &str, shift: bool, alt: bool, composing: bool) -> bool {
    key == "enter" && !shift && !alt && !composing
}

/// Selection edges, annotations and Space-pan have priority over OCR text.
fn yields_to_ocr(tool: AnnotationTool, pan: bool, object: bool, edge: bool) -> bool {
    tool == AnnotationTool::Select && !pan && !object && !edge
}

fn config_id_to_tool(id: &str) -> Option<AnnotationTool> {
    match id {
        "select" => Some(AnnotationTool::Select),
        "rect" | "rectangle" => Some(AnnotationTool::Rect),
        "ellipse" => Some(AnnotationTool::Ellipse),
        "diamond" => Some(AnnotationTool::Diamond),
        "arrow" => Some(AnnotationTool::Arrow),
        "line" => Some(AnnotationTool::Line),
        "pen" | "brush" => Some(AnnotationTool::Pen),
        "highlighter" | "highlight" => Some(AnnotationTool::Highlighter),
        "mosaic" => Some(AnnotationTool::Mosaic),
        "number" | "step" => Some(AnnotationTool::StepNumber),
        "text" => Some(AnnotationTool::Text),
        "eraser" => Some(AnnotationTool::Eraser),
        "picker" => Some(AnnotationTool::Picker),
        _ => None,
    }
}

fn tool_meta(tool: AnnotationTool) -> (IconName, &'static str) {
    // V4 Section 2: Restored 1:1 Lucide icons matching v1 AnnotationToolbar.tsx
    match tool {
        AnnotationTool::Select => (IconName::MousePointer2, "选择 / 编辑对象"),
        AnnotationTool::Rect => (IconName::Square, "矩形标注"),
        AnnotationTool::Ellipse => (IconName::Circle, "椭圆标注"),
        AnnotationTool::Diamond => (IconName::Diamond, "菱形标注"),
        AnnotationTool::Arrow => (IconName::MoveUpRight, "箭头标注"),
        AnnotationTool::Line => (IconName::Minus, "直线标注"),
        AnnotationTool::Pen => (IconName::PenLine, "自由画笔"),
        AnnotationTool::Highlighter => (IconName::Highlighter, "荧光笔"),
        AnnotationTool::Mosaic => (IconName::Grid2x2, "马赛克 / 模糊"),
        AnnotationTool::StepNumber => (IconName::ListOrdered, "步骤序号"),
        AnnotationTool::Text => (IconName::Type, "文字：点击输入，Enter 完成；Shift+Enter 换行；拖动移动，双击编辑"),
        AnnotationTool::Eraser => (IconName::Eraser, "对象橡皮擦"),
        AnnotationTool::Picker => (IconName::Pipette, "像素取色器"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SelectionRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl SelectionRect {
    /// Overlay-local DIP -> screenshot-local half-open pixel bounds. Round each
    /// edge (Rust round: ties away from zero), clamp, then subtract; never round
    /// the logical width separately. Desktop origin is deliberately absent.
    fn image_rect(self, scale: f32, width: u32, height: u32) -> Result<ImageSelectionRect, String> {
        if !scale.is_finite()
            || scale <= 0.0
            || ![self.x0, self.y0, self.x1, self.y1]
                .iter()
                .all(|v| v.is_finite())
        {
            return Err("无效的选区坐标或缩放".into());
        }
        let (l, t, r, b) = self.normalized();
        let edge = |v: f32, limit: u32| (v * scale).round().clamp(0.0, limit as f32) as u32;
        let x = edge(l, width);
        let y = edge(t, height);
        Ok(ImageSelectionRect {
            x,
            y,
            width: edge(r, width) - x,
            height: edge(b, height) - y,
        })
    }

    fn normalized(self) -> (f32, f32, f32, f32) {
        (
            self.x0.min(self.x1),
            self.y0.min(self.y1),
            self.x0.max(self.x1),
            self.y0.max(self.y1),
        )
    }

    fn size(self) -> (f32, f32) {
        let (l, t, r, b) = self.normalized();
        ((r - l).max(0.0), (b - t).max(0.0))
    }
}

/// Geometry is shared; admission limits preserve existing entry-point behavior.
#[derive(Clone, Copy)]
enum SelectionUse {
    Export,
    RegionCapture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ImageSelectionRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

fn scene_pixels(rect: ImageSelectionRect, bgra: &[u8], width: u32, scale: f32,
    annotations: &[Annotation], translations: &[TranslatedOverlayBlock]) -> RgbaImage {
    let mut rgba = rect.crop_rgba(bgra, width);
    rasterize_translated_blocks_onto_crop(&mut rgba, translations);
    rasterize_annotations_onto_crop(&mut rgba, annotations, rect.x as i32, rect.y as i32, scale);
    rgba
}

fn recognition_pixels(
    rect: ImageSelectionRect,
    bgra: &[u8],
    image_width: u32,
    scale: f32,
    input: RecognitionInput,
    annotations: &[Annotation],
) -> RgbaImage {
    scene_pixels(rect, bgra, image_width, scale,
        if input == RecognitionInput::Annotated { annotations } else { &[] }, &[])
}
fn recognition_block_origin(origin: (f32, f32), block: (f32, f32), scale: f32) -> (f32, f32) {
    (origin.0 + block.0 / scale, origin.1 + block.1 / scale)
}

impl ImageSelectionRect {
    fn validate(self, usage: SelectionUse) -> Result<Self, String> {
        let min = match usage {
            SelectionUse::Export => 2,
            SelectionUse::RegionCapture => 4,
        };
        if self.width < min || self.height < min {
            Err("选区过小".into())
        } else {
            Ok(self)
        }
    }

    fn desktop_origin(self, origin_x: i32, origin_y: i32) -> (i32, i32) {
        (origin_x + self.x as i32, origin_y + self.y as i32)
    }

    fn crop_rgba(self, bgra_pixels: &[u8], image_width: u32) -> RgbaImage {
        let mut rgba = RgbaImage::new(self.width, self.height);
        for row in 0..self.height {
            for col in 0..self.width {
                let off =
                    ((self.y + row) as usize * image_width as usize + (self.x + col) as usize) * 4;
                let bgra = &bgra_pixels[off..off + 4];
                rgba.put_pixel(col, row, image::Rgba([bgra[2], bgra[1], bgra[0], 255]));
            }
        }
        rgba
    }
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum RecognitionInput { Original, Annotated }

#[derive(Default)]
struct SelectionGesture {
    baseline: Option<Option<SelectionRect>>,
}
impl SelectionGesture {
    fn begin(&mut self, selection: Option<SelectionRect>) {
        if self.baseline.is_none() {
            self.baseline = Some(selection);
        }
    }
    fn cancel(&mut self) -> Option<Option<SelectionRect>> {
        self.baseline.take()
    }
    fn commit(&mut self, selection: Option<SelectionRect>, scale: f32, w: u32, h: u32) -> bool {
        self.baseline
            .take()
            .is_some_and(|before| physical_selection_changed(before, selection, scale, w, h))
    }
}
fn physical_selection_changed(
    before: Option<SelectionRect>,
    after: Option<SelectionRect>,
    scale: f32,
    w: u32,
    h: u32,
) -> bool {
    let pixels = |s: Option<SelectionRect>| s.and_then(|s| s.image_rect(scale, w, h).ok());
    pixels(before) != pixels(after)
}

/// V4 S01: First-pick state holding press origin & candidate snapshot until drag exceeds 3px
#[derive(Clone, Copy, Debug)]
struct PendingFirstPick {
    start_x: f32,
    start_y: f32,
    candidate: Option<(f32, f32, f32, f32)>,
}

#[derive(Clone, Copy, Debug)]
struct SelectionDrag {
    handle: SelectionHandle,
    orig: (f32, f32, f32, f32),
    start_x: f32,
    start_y: f32,
    /// V4 S02: True only once pointer moves > 3 logical px from press origin
    started: bool,
}

impl SelectionDrag {
    fn preview(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ratio: Option<f32>,
    ) -> Option<SelectionRect> {
        let dx = x - self.start_x;
        let dy = y - self.start_y;
        self.started |= dx * dx + dy * dy > 9.0;
        if !self.started {
            return None;
        }
        let (l, t, r, b) =
            apply_selection_drag_constrained(self.handle, self.orig, dx, dy, w, h, ratio);
        Some(SelectionRect {
            x0: l,
            y0: t,
            x1: r,
            y1: b,
        })
    }
}

#[derive(Clone, Debug)]
struct AnnotationDrag {
    id: u64,
    handle: SelectionHandle,
    orig: Annotation,
    start_x: f32,
    start_y: f32,
    moved: bool,
}

type OcrInputKey = (ImageSelectionRect, u64, bool);

pub struct ScreenshotOverlayView {
    canvas_focus: FocusHandle,
    ctx: Arc<CoreContext>,
    capture: CaptureData,
    bg_image: Arc<RenderImage>,
    bgra_pixels: Arc<[u8]>,
    selection: Option<SelectionRect>,
    selection_gesture: SelectionGesture,
    selecting: bool,
    pending_first_pick: Option<PendingFirstPick>,
    sel_drag: Option<SelectionDrag>,
    /// V4 S04: Suppress accidental double-click copy within 650ms after a real drag commit
    last_drag_commit_at: Option<std::time::Instant>,
    hovered_candidate: Option<(f32, f32, f32, f32)>,
    cursor_pos: (f32, f32),
    _win_sub: Subscription,
    // Tool & per-tool style state
    tool: AnnotationTool,
    color_rgba: [u8; 4],
    stroke_width: f32,
    line_style: AnnotationStrokeStyle,
    fill_style: AnnotationFillStyle,
    rect_round: bool,
    opacity: f32,
    arrow_type: AnnotationArrowType,
    end_head: AnnotationArrowhead,
    mosaic_effect: MosaicEffect,
    mosaic_block: u32,
    blur_radius: u32,
    number_appearance: NumberAppearance,
    number_size: f32,
    number_macaron: bool,
    text_font_size: f32,
    text_font_idx: usize,
    text_bold: bool,
    text_backdrop: bool,
    // Vector annotations & secondary editing
    annotations: AnnotationStack,
    active_shape: Option<AnnotationShape>,
    selected_ann_id: Option<u64>,
    ann_drag: Option<AnnotationDrag>,
    eraser_hover_id: Option<u64>,
    erasing_drag: bool,
    // Inline multi-line Text editor (new or editing existing text id)
    text_editor_pos: Option<(f32, f32)>,
    editing_text_id: Option<u64>,
    text_input: Entity<TextareaState>,
    _text_input_sub: Subscription,
    text_font_override: Option<String>,
    // UI popovers & transient modes
    show_more_tools: bool,
    show_color_palette: bool,
    show_size_popover: bool,
    aspect_preset: AspectRatioPreset,
    /// V4 S06: Optional custom aspect ratio (overrides preset when set) & editable size inputs
    custom_aspect_ratio: Option<f32>,
    size_w_input: Entity<InputState>,
    size_h_input: Entity<InputState>,
    custom_ratio_input: Entity<InputState>,
    size_input_err: Option<String>,
    /// V4 A05: Real measured sizes of primary and secondary floating toolbars
    primary_bar_size: Rc<Cell<(f32, f32)>>,
    secondary_bar_size: Rc<Cell<(f32, f32)>>,
    picker_format: ColorCopyFormat,
    /// A06: Locked physical pixel `(px, py)` in Picker mode (preserved on mouse move, nudged 1px by arrows)
    locked_picker_phys: Option<(i32, i32)>,
    /// C04: Cached saved path if SavePath succeeded on disk but clipboard copy failed
    pending_copy_path: Option<String>,
    space_pan_active: bool,
    // OCR & in-place Translation overlay
    output_busy: bool,
    output_generation: u64,
    pending_pin: Option<dock_mapper_native_win::pin_request::PinRequestControl>,
    pending_history: Option<(Vec<u8>, String)>,
    automatic_ocr: AutomaticOcr<OcrInputKey>,
    text_mode: bool,
    result_text: Entity<TextareaState>,
    mosaic_key: Option<(ImageSelectionRect, Vec<Annotation>, Vec<TranslatedOverlayBlock>)>,
    mosaic_preview: Option<(ImageSelectionRect, Arc<RenderImage>)>,
    mosaic_rendering: bool,
    mosaic_failed: bool,
    mosaic_rendered_scene: Option<(ImageSelectionRect, Vec<Annotation>, Vec<TranslatedOverlayBlock>)>,
    ocr_generation: u64,
    ocr_session: u64,
    ocr_owner: Option<TaskOwner>,
    translation_owner: Option<TaskOwner>,
    recognition_input: RecognitionInput,
    ocr_scene_revision: u64,
    translate_generation: u64,
    ocr_running: bool,
    background_ocr_status: String,
    ocr_status: String,
    ocr_result_text: Option<String>,
    workflow:Option<dock_mapper_core::local_workflow::LocalWorkflow>,
    workflow_text:Entity<TextareaState>,
    ocr_copy_status: String,
    ocr_blocks: Vec<OcrTextBlock>,
    ocr_crop_origin: (f32, f32), // logical top-left of selection when OCR ran
    translated_text: Option<String>,
    translated_blocks: Vec<TranslatedOverlayBlock>,
    show_translation_overlay: bool,
    peeking_original: bool,
    translating: bool,
}

impl ScreenshotOverlayView {
    /// G3-03: Prepare decoded RenderImage & BGRA buffer off the UI thread before opening any window.
    pub fn prepare_capture_pixels(
        capture: &CaptureData,
    ) -> Result<(Arc<RenderImage>, Vec<u8>), String> {
        bmp_to_render_image(&capture.bmp, capture.image_width, capture.image_height)
    }

    pub fn from_prepared(
        ctx: Arc<CoreContext>,
        capture: CaptureData,
        bg_image: Arc<RenderImage>,
        bgra_pixels: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let legacy = cx.try_global::<DockMapperGlobal>().is_some_and(|global|
            global.capture_editor_backend == super::capture_editor::backend::Backend::Legacy);
        window.set_window_title(if legacy { "DockMapper - 截图（兼容文字渲染）" } else { "DockMapper - Craft 截图" });
        let (initial_tool, picker_format, num_app, num_macaron) = ctx
            .state
            .config
            .lock()
            .map(|c| {
                let sc = &c.screenshot_config;
                let t = if sc.experience.remember_tool {
                    compact_tool(code_to_tool(LAST_ANNOTATION_TOOL.load(Ordering::Relaxed)))
                } else {
                    AnnotationTool::Select
                };
                (
                    t,
                    sc.color_copy_format,
                    NumberAppearance::from_str_lossy(&sc.experience.number_appearance),
                    sc.experience.number_palette == "macaron",
                )
            })
            .unwrap_or((
                AnnotationTool::Select,
                ColorCopyFormat::Hex,
                NumberAppearance::Flat,
                true,
            ));
        let text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入文字")
                .rows(1)
                .soft_wrap(false)
        });
        let text_input_sub = cx.subscribe(&text_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        let result_text = cx.new(|cx| TextareaState::new(window, cx).rows(6).soft_wrap(true));
        let workflow_text=cx.new(|cx|TextareaState::new(window,cx).rows(6).soft_wrap(true));
        let size_w_input = cx.new(|cx| InputState::new(window, cx).placeholder("宽"));
        let size_h_input = cx.new(|cx| InputState::new(window, cx).placeholder("高"));
        let custom_ratio_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("自定义如 3:2"));
        let win_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.cancel_pointer_gesture();
                this.space_pan_active = false;
                this.peeking_original = false;
                cx.notify();
            }
        });

        let mut view = Self {
            canvas_focus: cx.focus_handle(),
            ctx,
            capture,
            bg_image,
            bgra_pixels: bgra_pixels.into(),
            selection: None,
            selection_gesture: SelectionGesture::default(),
            selecting: false,
            pending_first_pick: None,
            sel_drag: None,
            last_drag_commit_at: None,
            hovered_candidate: None,
            cursor_pos: (0.0, 0.0),
            _win_sub: win_sub,
            tool: initial_tool,
            color_rgba: PALETTE_SWATCHES[0],
            stroke_width: 4.0,
            line_style: AnnotationStrokeStyle::Solid,
            fill_style: AnnotationFillStyle::None,
            rect_round: false,
            opacity: 1.0,
            arrow_type: AnnotationArrowType::Sharp,
            end_head: AnnotationArrowhead::Arrow,
            mosaic_effect: MosaicEffect::Pixelate,
            mosaic_block: 12,
            blur_radius: 12,
            number_appearance: num_app,
            number_size: 28.0,
            number_macaron: num_macaron,
            text_font_size: 22.0,
            text_font_idx: 0,
            text_bold: false,
            text_backdrop: false,
            annotations: AnnotationStack::default(),
            active_shape: None,
            selected_ann_id: None,
            ann_drag: None,
            eraser_hover_id: None,
            erasing_drag: false,
            text_editor_pos: None,
            editing_text_id: None,
            text_input,
            _text_input_sub: text_input_sub,
            text_font_override: None,
            show_more_tools: false,
            show_color_palette: false,
            show_size_popover: false,
            aspect_preset: AspectRatioPreset::Free,
            custom_aspect_ratio: None,
            size_w_input,
            size_h_input,
            custom_ratio_input,
            size_input_err: None,
            primary_bar_size: Rc::new(Cell::new((560.0, 44.0))),
            secondary_bar_size: Rc::new(Cell::new((400.0, 42.0))),
            picker_format,
            locked_picker_phys: None,
            pending_copy_path: None,
            space_pan_active: false,
            output_busy: false,
            output_generation: 0,
            pending_pin: None,
            pending_history: None,
            automatic_ocr: AutomaticOcr::default(),
            text_mode: false,
            result_text,
            mosaic_key: None,
            mosaic_preview: None,
            mosaic_rendering: false,
            mosaic_failed: false,
            mosaic_rendered_scene: None,
            ocr_generation: 0,
            ocr_session: session_id(),
            ocr_owner: None,
            translation_owner: None,
            recognition_input: RecognitionInput::Annotated,
            ocr_scene_revision: 0,
            translate_generation: 0,
            ocr_running: false,
            background_ocr_status: String::new(),
            ocr_status: String::new(),
            ocr_result_text: None,
            workflow:None,workflow_text,
            ocr_copy_status: String::new(),
            ocr_blocks: Vec::new(),
            ocr_crop_origin: (0.0, 0.0),
            translated_text: None,
            translated_blocks: Vec::new(),
            show_translation_overlay: false,
            peeking_original: false,
            translating: false,
        };
        view.load_style_for_tool(initial_tool);
        view.canvas_focus.focus(window, cx);
        let handle = window.window_handle();
        let rt = view.ctx.tokio_rt.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                let _ = rt.spawn(async { tokio::time::sleep(std::time::Duration::from_millis(100)).await }).await;
                let alive = cx.update_window(handle, |_, window, cx| {
                    weak.update(cx, |this, cx| this.tick_automatic_ocr(window, cx))
                });
                if !matches!(alive, Ok(Ok(()))) { break; }
            }
        }).detach();
        view
    }

    fn style_slot_from_cfg<'a>(
        styles: &'a dock_mapper_core::config::ScreenshotAnnotationStyles,
        tool: AnnotationTool,
    ) -> &'a AnnotationToolStyleConfig {
        match tool {
            AnnotationTool::Rect | AnnotationTool::Ellipse | AnnotationTool::Diamond => &styles.shape,
            AnnotationTool::Line => &styles.line,
            AnnotationTool::Arrow => &styles.arrow,
            AnnotationTool::Pen => &styles.pen,
            AnnotationTool::Highlighter => &styles.highlight,
            AnnotationTool::Text => &styles.text,
            AnnotationTool::StepNumber => &styles.number,
            AnnotationTool::Mosaic => &styles.mosaic,
            _ => &styles.shape,
        }
    }

    fn style_slot_mut<'a>(
        styles: &'a mut dock_mapper_core::config::ScreenshotAnnotationStyles,
        tool: AnnotationTool,
    ) -> &'a mut AnnotationToolStyleConfig {
        match tool {
            AnnotationTool::Rect | AnnotationTool::Ellipse | AnnotationTool::Diamond => &mut styles.shape,
            AnnotationTool::Line => &mut styles.line,
            AnnotationTool::Arrow => &mut styles.arrow,
            AnnotationTool::Pen => &mut styles.pen,
            AnnotationTool::Highlighter => &mut styles.highlight,
            AnnotationTool::Text => &mut styles.text,
            AnnotationTool::StepNumber => &mut styles.number,
            AnnotationTool::Mosaic => &mut styles.mosaic,
            _ => &mut styles.shape,
        }
    }

    fn load_style_for_tool(&mut self, tool: AnnotationTool) {
        self.text_font_override = None;
        if matches!(
            tool,
            AnnotationTool::Select | AnnotationTool::Eraser | AnnotationTool::Picker
        ) {
            return;
        }
        if let Ok(cfg) = self.ctx.state.config.lock() {
            let st = Self::style_slot_from_cfg(&cfg.screenshot_config.annotation_styles, tool);
            if let Some(rgba) = hex_to_rgba(&st.stroke_color) {
                self.color_rgba = rgba;
            }
            self.stroke_width = (st.stroke_width as f32).clamp(1.0, 32.0);
            self.line_style = st.stroke_style;
            self.fill_style = st.fill_style;
            self.opacity = (st.opacity as f32).clamp(0.15, 1.0);
            self.arrow_type = AnnotationArrowType::Sharp;
            self.end_head = AnnotationArrowhead::Arrow;
            self.mosaic_effect = st.mosaic_effect;
            self.mosaic_block = st.block_size.clamp(6, 32);
            self.blur_radius = st.blur_radius.clamp(4, 32);
            self.text_font_size = (st.font_size as f32).clamp(12.0, 72.0);
            self.number_size = (st.marker_size as f32).clamp(18.0, 56.0);
            if tool == AnnotationTool::StepNumber {
                if let Some(bg) = hex_to_rgba(&st.background_color) {
                    self.color_rgba = bg;
                }
            }
        }
    }

    fn persist_current_tool_style(&self) {
        let active_tool = self.effective_style_tool();
        if matches!(
            active_tool,
            AnnotationTool::Select | AnnotationTool::Eraser | AnnotationTool::Picker
        ) {
            return;
        }
        if let Ok(mut cfg) = self.ctx.state.config.lock() {
            let sc = &mut cfg.screenshot_config;
            sc.experience.number_appearance = self.number_appearance.as_str().to_string();
            sc.experience.number_palette = if self.number_macaron {
                "macaron".into()
            } else {
                "custom".into()
            };
            sc.color_copy_format = self.picker_format;
            let st = Self::style_slot_mut(&mut sc.annotation_styles, active_tool);
            let hex = rgba_to_hex(self.color_rgba);
            if active_tool == AnnotationTool::StepNumber {
                st.background_color = hex;
            } else {
                st.stroke_color = hex;
            }
            st.stroke_width = f64::from(self.stroke_width);
            st.stroke_style = self.line_style;
            st.fill_style = self.fill_style;
            st.opacity = f64::from(self.opacity);
            st.arrow_type = self.arrow_type;
            st.end_arrowhead = self.end_head;
            st.mosaic_effect = self.mosaic_effect;
            st.block_size = self.mosaic_block;
            st.blur_radius = self.blur_radius;
            st.font_size = self.text_font_size.round() as u32;
            st.marker_size = self.number_size.round() as u32;
        }
        let _ = self.ctx.state.persist_config();
    }

    fn effective_style_tool(&self) -> AnnotationTool {
        if self.tool == AnnotationTool::Select {
            if let Some(id) = self.selected_ann_id {
                if let Some(ann) = self.annotations.get(id) {
                    return ann.tool_kind();
                }
            }
        }
        self.tool
    }

    fn sync_controls_from_selected_ann(&mut self) {
        let Some(id) = self.selected_ann_id else { return };
        let Some(ann) = self.annotations.get(id).cloned() else { return };
        self.color_rgba = ann.color;
        self.stroke_width = ann.stroke_width;
        self.line_style = ann.line_style;
        self.fill_style = ann.fill_style;
        self.opacity = ann.opacity;
        match ann.shape {
            AnnotationShape::Rect { round, .. } => self.rect_round = round,
            AnnotationShape::Arrow {
                arrow_type,
                end_head,
                ..
            } => {
                self.arrow_type = arrow_type;
                self.end_head = end_head;
            }
            AnnotationShape::Mosaic {
                effect,
                block,
                blur_radius,
                ..
            } => {
                self.mosaic_effect = effect;
                self.mosaic_block = block;
                self.blur_radius = blur_radius;
            }
            AnnotationShape::StepNumber {
                size, appearance, ..
            } => {
                self.number_size = size;
                self.number_appearance = appearance;
            }
            AnnotationShape::Text {
                font_size,
                font_family,
                bold,
                backdrop,
                ..
            } => {
                self.text_font_override = Some(font_family);
                self.text_font_size = font_size;
                self.text_bold = bold;
                self.text_backdrop = backdrop;
            }
            _ => {}
        }
    }

    fn apply_style_to_selected_ann(&mut self, mutate: impl FnOnce(&mut Annotation)) {
        if self.output_busy || self.pending_history.is_some() { return; }
        if let Some(id) = self.selected_ann_id {
            self.annotations.checkpoint();
            if let Some(ann) = self.annotations.get_mut(id) {
                mutate(ann);
            }
        }
        self.persist_current_tool_style();
    }

    fn select_tool(&mut self, next: AnnotationTool, cx: &mut Context<Self>) {
        if self.output_busy || self.pending_history.is_some() { return; }
        self.cancel_pointer_gesture();
        let next = compact_tool(next);
        self.tool = next;
        self.show_color_palette = false;
        if next != AnnotationTool::Select {
            self.selected_ann_id = None;
            LAST_ANNOTATION_TOOL.store(tool_to_code(next), Ordering::Relaxed);
            self.load_style_for_tool(next);
        }
        self.show_size_popover = false;
        cx.notify();
    }

    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy {
            if self.pending_pin.take().is_some() {
                self.output_generation = self.output_generation.wrapping_add(1);
                self.output_busy = false;
            } else { self.ocr_status = "请先完成或取消保存对话框".into();cx.notify();return; }
        }
        self.cancel_pointer_gesture();
        self.ocr_owner=None;self.translation_owner=None;
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut g) = global.overlay_window.lock() {
                *g = None;
            }
        }
        window.remove_window();
    }

    fn active_font_family(&self) -> String {
        if let Some(font) = &self.text_font_override { return font.clone(); }
        self.ctx
            .state
            .config
            .lock()
            .ok()
            .and_then(|c| {
                let list = &c.screenshot_config.text_font_favorites;
                if list.is_empty() {
                    None
                } else {
                    Some(list[self.text_font_idx % list.len()].clone())
                }
            })
            .unwrap_or_else(|| "Microsoft YaHei UI".to_string())
    }

    fn number_experience(&self) -> (u32, NumberFormat, bool) {
        self.ctx
            .state
            .config
            .lock()
            .map(|c| {
                let e = &c.screenshot_config.experience;
                (
                    e.number_start.max(1),
                    NumberFormat::from_str_lossy(&e.number_format),
                    e.number_renumber,
                )
            })
            .unwrap_or((1, NumberFormat::Numeric, true))
    }

    fn sample_rgb_at(&self, lx: f32, ly: f32) -> (u8, u8, u8) {
        let scale = self.capture.scale_factor as f32;
        let px = (lx * scale)
            .round()
            .clamp(0.0, (self.capture.image_width.saturating_sub(1)) as f32)
            as i32;
        let py = (ly * scale)
            .round()
            .clamp(0.0, (self.capture.image_height.saturating_sub(1)) as f32)
            as i32;
        self.sample_rgb_phys(px, py)
    }

    fn sample_rgb_phys(&self, px: i32, py: i32) -> (u8, u8, u8) {
        // E3-01: Sample the composited scene (base screenshot + visible annotations)
        super::annotations::sample_composited_rgb_phys(
            &self.bgra_pixels,
            self.capture.image_width,
            self.capture.image_height,
            self.annotations.items(),
            self.capture.scale_factor as f32,
            px,
            py,
        )
    }

    fn image_selection_rect(&self, usage: SelectionUse) -> Result<ImageSelectionRect, String> {
        let sel = self.selection.ok_or_else(|| "请先框选截图区域".to_string())?;
        sel.image_rect(
            self.capture.scale_factor as f32,
            self.capture.image_width,
            self.capture.image_height,
        )?
        .validate(usage)
    }

    fn physical_selection_rect(&self) -> Result<(i32, i32, u32, u32), String> {
        let rect = self.image_selection_rect(SelectionUse::RegionCapture)?;
        let (x, y) = rect.desktop_origin(
            self.capture.physical_origin_x,
            self.capture.physical_origin_y,
        );
        Ok((x, y, rect.width, rect.height))
    }


    fn export_selection_rgba(&self) -> Result<(RgbaImage, i32, i32), String> {
        let rect = self.image_selection_rect(SelectionUse::Export)?;
        let scale = self.capture.scale_factor as f32;
        let translations = if self.show_translation_overlay && !self.peeking_original { self.translated_blocks.as_slice() } else { &[] };
        let rgba = scene_pixels(rect, &self.bgra_pixels, self.capture.image_width, scale,
            self.annotations.items(), translations);
        // C03: Apply unified output decoration (rounded corners, border, shadow) across Copy/Save/Pin/History
        let dec = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| OutputDecoration {
                radius: c.screenshot_config.experience.radius,
                border: c.screenshot_config.experience.border,
                shadow: c.screenshot_config.experience.shadow,
            })
            .unwrap_or_default();
        let rgba = decorate_output_rgba(rgba, dec, scale);
        let (x, y) = rect.desktop_origin(
            self.capture.physical_origin_x,
            self.capture.physical_origin_y,
        );
        Ok((rgba, x, y))
    }

    fn encode_png(rgba: &RgbaImage) -> Result<Vec<u8>, String> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba.clone())
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| format!("编码 PNG 失败：{e}"))?;
        Ok(out.into_inner())
    }

    fn commit_text_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((tx, ty)) = self.text_editor_pos.take() {
            let content = self.text_input.read(cx).value().to_string();
            let editing_id = self.editing_text_id.take();
            if !content.trim().is_empty() {
                let font_family = self.active_font_family();
                if let Some(eid) = editing_id {
                    self.annotations.checkpoint();
                    if let Some(ann) = self.annotations.get_mut(eid) {
                        ann.color = self.color_rgba;
                        ann.opacity = self.opacity;
                        if let AnnotationShape::Text {
                            content: c,
                            font_size,
                            font_family: ff,
                            bold,
                            backdrop,
                            ..
                        } = &mut ann.shape
                        {
                            *c = content;
                            *font_size = self.text_font_size;
                            *ff = font_family;
                            *bold = self.text_bold;
                            *backdrop = self.text_backdrop;
                        }
                    }
                } else {
                    let mut ann = Annotation::new(
                        0,
                        AnnotationShape::Text {
                            x: tx,
                            y: ty,
                            content,
                            font_size: self.text_font_size,
                            font_family,
                            bold: self.text_bold,
                            backdrop: self.text_backdrop,
                        },
                        self.color_rgba,
                        self.stroke_width,
                    );
                    ann.opacity = self.opacity;
                    self.selected_ann_id = Some(self.annotations.push(ann));
                }
            } else if let Some(id) = editing_id {
                self.annotations.remove_by_id(id, false, 1);
                self.selected_ann_id = None;
            }
            self.text_input.update(cx, |s, cx| s.set_value("", window, cx));
            self.canvas_focus.focus(window,cx);
            cx.notify();
        }
    }

    fn make_annotation(&self, shape: AnnotationShape) -> Annotation {
        let mut ann = Annotation::new(0, shape, self.color_rgba, self.stroke_width);
        ann.fill_color = self.color_rgba;
        ann.fill_style = self.fill_style;
        ann.line_style = self.line_style;
        ann.opacity = self.opacity;
        ann
    }

    fn finish_pointer(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy || self.pending_history.is_some() {
            return;
        }
        if self.pointer_gesture_active() {
            self.preview_pointer(x, y);
        }
        self.annotations.finish_edit(true);
        self.erasing_drag = false;
        if self.ann_drag.is_some() {
            self.ann_drag = None;
        } else if let Some(drag) = self.sel_drag.take() {
            if drag.started {
                self.last_drag_commit_at = Some(std::time::Instant::now());
            }
            self.commit_selection_gesture();
        } else if let Some(pending) = self.pending_first_pick.take() {
            // V4 S01: Click / micro-jitter (<= 3px) adopts the candidate snapshotted at mouse-down
            if let Some((l, t, r, b)) = pending.candidate {
                self.selection = Some(SelectionRect {
                    x0: l,
                    y0: t,
                    x1: r,
                    y1: b,
                });
            }
            self.commit_selection_gesture();
            if self.selection.is_some() {
                match self.capture.mode {
                    CaptureMode::QuickOcr => {
                        self.action_ocr(true, false, false, window, cx);
                        return;
                    }
                    CaptureMode::OcrMarkdown => {
                        self.action_ocr(true, false, true, window, cx);
                        return;
                    }
                    CaptureMode::SavePath => {
                        self.action_save_and_copy_path(window, cx);
                        return;
                    }
                    CaptureMode::Screenshot => {}
                }
            }
        } else if self.selecting {
            self.selecting = false;
            self.last_drag_commit_at = Some(std::time::Instant::now());

            if let Some(sel) = self.selection {
                let (w, h) = sel.size();
                if w < 8.0 && h < 8.0 {
                    self.selection = None;
                }
            }
            self.commit_selection_gesture();
            if self.selection.is_some() {
                match self.capture.mode {
                    CaptureMode::QuickOcr => {
                        self.action_ocr(true, false, false, window, cx);
                        return;
                    }
                    CaptureMode::OcrMarkdown => {
                        self.action_ocr(true, false, true, window, cx);
                        return;
                    }
                    CaptureMode::SavePath => {
                        self.action_save_and_copy_path(window, cx);
                        return;
                    }
                    CaptureMode::Screenshot => {}
                }
            }
        } else if let Some(shape) = self.active_shape.take() {
            let ann = self.make_annotation(shape);
            self.annotations.push(ann);
        }
        cx.notify();
    }

    fn preview_pointer(&mut self, x: f32, y: f32) {
        let cap_w = self.capture.bounds.width as f32;
        let cap_h = self.capture.bounds.height as f32;
        self.cursor_pos = (x, y);
        if let Some(drag) = &mut self.ann_drag {
            let dx = x - drag.start_x;
            let dy = y - drag.start_y;
            if !drag.moved && (dx.abs() > 2.0 || dy.abs() > 2.0) {
                self.annotations.checkpoint();
                drag.moved = true;
            }
            if drag.moved {
                let id = drag.id;
                let handle = drag.handle;
                let orig = drag.orig.clone();
                if let Err(error) = self.annotations.preview_edit(|items| {
                    let ann = items.iter_mut().find(|ann| ann.id == id).ok_or("拖动对象已不存在")?;
                    resize_annotation_from_snapshot(ann, &orig, handle, dx, dy);
                    Ok(())
                }) {
                    self.ocr_status = format!("标注拖动失败：{error}；编辑内容已保留");
                }
            }
        } else if let Some(mut drag) = self.sel_drag {
            if let Some(rect) = drag.preview(
                x,
                y,
                cap_w,
                cap_h,
                self.custom_aspect_ratio
                    .or_else(|| self.aspect_preset.ratio()),
            ) {
                self.selection = Some(rect);
            }
            self.sel_drag = Some(drag);
        } else if let Some(pending) = self.pending_first_pick {
            let dx = x - pending.start_x;
            let dy = y - pending.start_y;
            // V4 S01: Transition from candidate pick to manual free-drag only when movement > 3 logical px
            if (dx * dx + dy * dy).sqrt() > 3.0 {
                self.pending_first_pick = None;
                self.selecting = true;
                self.selection = Some(SelectionRect {
                    x0: pending.start_x,
                    y0: pending.start_y,
                    x1: x.clamp(0.0, cap_w),
                    y1: y.clamp(0.0, cap_h),
                });
            }
        } else if self.selecting {
            if let Some(sel) = &mut self.selection {
                sel.x1 = x.clamp(0.0, cap_w);
                sel.y1 = y.clamp(0.0, cap_h);
            }
        } else if self.tool == AnnotationTool::Eraser {
            let hit = hit_test_annotation(self.annotations.items(), x, y, 8.0);
            if self.erasing_drag {
                if let Some(id) = hit {
                    let (start, _, renumber) = self.number_experience();
                    self.annotations.remove_by_id(id, renumber, start);
                    self.eraser_hover_id = None;
                }
            } else {
                self.eraser_hover_id = hit;
            }
        } else if let Some(shape) = &mut self.active_shape {
            match shape {
                AnnotationShape::Rect { x1, y1, .. }
                | AnnotationShape::Ellipse { x1, y1, .. }
                | AnnotationShape::Diamond { x1, y1, .. }
                | AnnotationShape::Line { x1, y1, .. }
                | AnnotationShape::Arrow { x1, y1, .. }
                | AnnotationShape::Mosaic { x1, y1, .. } => {
                    *x1 = x;
                    *y1 = y;
                }
                AnnotationShape::Pen { points } | AnnotationShape::Highlighter { points } => {
                    points.push((x, y))
                }
                AnnotationShape::StepNumber { .. } | AnnotationShape::Text { .. } => {}
            }
        } else if self.selection.is_none() {
            self.hovered_candidate = self
                .capture
                .window_candidates
                .iter()
                .filter(|c| {
                    f64::from(x) >= c.x
                        && f64::from(y) >= c.y
                        && f64::from(x) < c.x + c.width
                        && f64::from(y) < c.y + c.height
                })
                .min_by_key(|c| c.z_index)
                .map(|c| {
                    (
                        c.x as f32,
                        c.y as f32,
                        (c.x + c.width) as f32,
                        (c.y + c.height) as f32,
                    )
                });
        }
    }

    fn pointer_gesture_active(&self) -> bool {
        self.selection_gesture.baseline.is_some()
            || self.sel_drag.is_some()
            || self.pending_first_pick.is_some()
            || self.selecting
            || self.ann_drag.is_some()
            || self.active_shape.is_some()
            || self.erasing_drag
    }
    fn cancel_pointer_gesture(&mut self) -> bool {
        let active = self.pointer_gesture_active();
        if let Some(before) = self.selection_gesture.cancel() {
            self.selection = before;
        }
        self.sel_drag = None;
        self.pending_first_pick = None;
        self.selecting = false;
        self.ann_drag = None;
        self.active_shape = None;
        self.erasing_drag = false;
        self.annotations.finish_edit(false);
        active
    }
    fn commit_selection_gesture(&mut self) {
        if self.selection_gesture.commit(
            self.selection,
            self.capture.scale_factor as f32,
            self.capture.image_width,
            self.capture.image_height,
        ) {
            self.invalidate_async_recognition();
        }
    }
    fn set_selection(&mut self, selection: Option<SelectionRect>) {
        let changed = physical_selection_changed(
            self.selection,
            selection,
            self.capture.scale_factor as f32,
            self.capture.image_width,
            self.capture.image_height,
        );
        self.selection = selection;
        if changed {
            self.invalidate_async_recognition();
        }
    }

    // Craft committed scenes share the export compositor. Transient pointer drafts
    // retain GPU feedback; mosaic always samples lower layers through the compositor.
    // One background job coalesces changes and rejects results for an obsolete key.
    fn refresh_mosaic_preview(&mut self, scene: &[Annotation], cx: &mut Context<Self>) -> bool {
        let has_mosaic = scene.iter().any(|a| matches!(a.shape, AnnotationShape::Mosaic { .. }));
        let rect = self.image_selection_rect(SelectionUse::Export).ok();
        let translations = if self.show_translation_overlay && !self.peeking_original { self.translated_blocks.clone() } else { Vec::new() };
        let craft = cx.try_global::<DockMapperGlobal>().is_none_or(|global|
            global.capture_editor_backend == super::capture_editor::backend::Backend::Craft);
        let use_compositor = has_mosaic || (craft && !self.pointer_gesture_active()
            && (!scene.is_empty() || !translations.is_empty()));
        let key = rect.filter(|_| use_compositor).map(|r| (r, scene.to_vec(), translations));
        if self.mosaic_key != key {
            self.mosaic_key = key.clone();
            self.mosaic_failed = false;
            if self.mosaic_preview.as_ref().is_some_and(|(r,_)| Some(*r) != rect) { self.mosaic_preview = None; }
        }
        if !use_compositor { self.mosaic_preview = None; self.mosaic_rendered_scene = None; return false; }
        if !self.mosaic_rendering && !self.mosaic_failed {
            if let Some(key) = key {
                // Reuse the current immutable render until a newer scene has completed.
                if self.mosaic_preview.as_ref().is_some_and(|_| self.mosaic_key.as_ref() == Some(&key))
                    && self.mosaic_rendered_scene.as_ref() == Some(&key) { return true; }
                self.mosaic_rendering = true;
                let pixels = self.bgra_pixels.clone();
                let width = self.capture.image_width;
                let scale = self.capture.scale_factor as f32;
                let rt = self.ctx.tokio_rt.clone();
                cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                    let job_key = key.clone();
                    let result = rt.spawn_blocking(move || {
                        let mut image = scene_pixels(job_key.0, &pixels, width, scale, &job_key.1, &job_key.2);
                        // GPUI RenderImage stores BGRA bytes.
                        for p in image.pixels_mut() { p.0.swap(0, 2); }
                        Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
                    }).await;
                    let _ = weak.update(cx, |this, cx| {
                        this.mosaic_rendering = false;
                        if this.mosaic_key.as_ref() == Some(&key) {
                            match result {
                                Ok(image) => { this.mosaic_preview = Some((key.0, image)); this.mosaic_rendered_scene = Some(key); }
                                Err(_) => { this.mosaic_failed = true; this.ocr_status = "标注预览合成失败；编辑内容保留，请重新调整或重试截图".into(); }
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
        }
        true
    }

    fn ocr_input_key(&self) -> Option<OcrInputKey> {
        let rect = self.image_selection_rect(SelectionUse::Export).ok()?;
        let annotated = self.recognition_input == RecognitionInput::Annotated;
        Some((rect, if annotated { self.annotations.revision() } else { 0 }, annotated))
    }

    fn tick_automatic_ocr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enabled = self.ctx.state.config.lock()
            .map(|c| c.screenshot_config.experience.auto_ocr_after_selection).unwrap_or(true);
        if self.capture.mode != CaptureMode::Screenshot || self.workflow.is_some() { return; }
        if self.pointer_gesture_active() || self.text_editor_pos.is_some() || self.output_busy || self.pending_history.is_some() { return; }
        let now = std::time::Instant::now();
        self.automatic_ocr.observe(if enabled { self.ocr_input_key() } else { None }, now);
        if !self.ocr_running && self.automatic_ocr.take_due(now) {
            self.start_ocr(RecognitionPurpose::Background, false, false, window, cx);
        }
    }

    fn open_text_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text_mode = !self.text_mode;
        if self.text_mode && self.ocr_result_text.is_none() && !self.ocr_running {
            self.start_ocr(RecognitionPurpose::Background, false, false, window, cx);
        }
        cx.notify();
    }

    fn invalidate_async_recognition(&mut self) {
        self.text_mode = false;
        self.background_ocr_status.clear();
        self.workflow=None;
        self.ocr_owner=None;
        self.translation_owner=None;
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        self.translate_generation = self.translate_generation.wrapping_add(1);
        self.ocr_running = false;
        self.translating = false;
        self.ocr_blocks.clear();
        self.ocr_copy_status.clear();
        self.ocr_result_text = None;
        self.translated_text = None;
        self.translated_blocks.clear();
        self.show_translation_overlay = false;
    }

    fn prepare_output(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.output_busy || self.pending_history.is_some() {
            return false;
        }
        if self.text_editor_pos.is_some() && self.text_input.read(cx).is_composing() {
            self.ocr_status = "请先完成输入法组字，再输出截图".into();
            cx.notify();
            return false;
        }
        self.cancel_pointer_gesture();
        self.commit_text_editor(window, cx);
        true
    }

    fn complete_output(
        &mut self,
        png: Vec<u8>,
        label: &str,
        history_error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.output_busy = false;
        if let Some(error) = history_error {
            self.ocr_status = format!(
                "{label}，但历史保存失败：{error}。主操作已完成，可仅重试历史或点击完成退出"
            );
            self.pending_history = Some((png, label.into()));
            cx.notify();
        } else {
            self.ctx.events.publish(DomainEvent::HistoryUpdated);
            self.close_overlay(window, cx);
        }
    }

    fn retry_output_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((png, label)) = self.pending_history.as_ref() else {
            return;
        };
        match self.ctx.state.history.create(png) {
            Ok(_) => {
                self.pending_history = None;
                self.ctx.events.publish(DomainEvent::HistoryUpdated);
                if self.pending_copy_path.is_none() {
                    self.close_overlay(window, cx);
                } else {
                    self.ocr_status = "历史已保存；按 Enter 仅重试复制已保存文件的路径".into();
                    cx.notify();
                }
            }
            Err(error) => {
                self.ocr_status = format!("{label}，历史重试仍失败：{error}");
                cx.notify();
            }
        }
    }

    fn action_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_output(window, cx) {
            return;
        }
        let (rgba, _, _) = match self.export_selection_rgba() {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let png = match Self::encode_png(&rgba) {
            Ok(png) => png,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        self.output_busy = true;
        let (w, h) = rgba.dimensions();
        let result = super::screenshot_output::run_output(
            || {
                arboard::Clipboard::new()
                    .map_err(|e| format!("无法访问系统剪贴板：{e}"))?
                    .set_image(arboard::ImageData {
                        width: w as usize,
                        height: h as usize,
                        bytes: std::borrow::Cow::Owned(rgba.into_raw()),
                    })
                    .map_err(|e| format!("写入剪贴板失败：{e}"))
            },
            || self.ctx.state.history.create(&png).map(|_| ()),
        );
        match result {
            Ok(history_error) => self.complete_output(png, "已复制", history_error, window, cx),
            Err(e) => {
                self.output_busy = false;
                self.ocr_status = format!("{e}（选区与标注已保留，可重试）");
                cx.notify();
            }
        }
    }

    fn action_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_output(window, cx) {
            return;
        }
        let (png, x, y) = match self
            .export_selection_rgba()
            .and_then(|(rgba, x, y)| Self::encode_png(&rgba).map(|png| (png, x, y)))
        {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let (control, reply) = match native_pin::pin_png_bytes_confirmed(png.clone(), x, y) {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = format!("创建贴图失败：{e}（选区与标注已保留）");
                cx.notify();
                return;
            }
        };
        self.pending_pin = Some(control);
        self.output_busy = true;
        self.output_generation = self.output_generation.wrapping_add(1);
        let generation = self.output_generation;
        self.ocr_status = "正在创建贴图，等待原生首帧确认…（Esc 可取消）".into();
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(
            async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
                let result = reply
                    .await
                    .unwrap_or_else(|_| Err("原生贴图确认通道已关闭".into()));
                // Dropping an unaccepted receipt on a closed/stale UI disposes its window.
                let _ = cx.update_window(handle, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if this.output_generation != generation || this.pending_pin.is_none() {
                            return;
                        }
                        this.output_busy = false;
                        match result {
                            Ok(created) => {
                                let _id = created.accept();
                                this.pending_pin = None;
                                let history_error = this.ctx.state.history.create(&png).err();
                                this.complete_output(png, "已创建贴图", history_error, window, cx);
                            }
                            Err(e) => {
                                this.pending_pin = None;
                                this.ocr_status =
                                    format!("创建贴图失败：{e}（选区与标注已保留，可重试）");
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
        .detach();
    }

    fn action_live_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_output(window, cx) {
            return;
        }
        let prepared = (|| {
            let rect = self.image_selection_rect(SelectionUse::RegionCapture)?;
            let (x, y) = rect.desktop_origin(
                self.capture.physical_origin_x,
                self.capture.physical_origin_y,
            );
            let source = dock_mapper_core::screenshot::live_capture::SourceRegion {
                x,
                y,
                width: rect.width,
                height: rect.height,
            };
            source.validate()?;
            let image = rect.crop_rgba(&self.bgra_pixels, self.capture.image_width);
            Ok::<_, String>((Self::encode_png(&image)?, source))
        })();
        let (png, source) = match prepared {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let (control, reply) = match native_pin::pin_live_region_confirmed(png, source) {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        self.pending_pin = Some(control);
        self.output_busy = true;
        self.output_generation = self.output_generation.wrapping_add(1);
        let generation = self.output_generation;
        self.ocr_status =
            "创建区域实时贴图（初始暂停）；仅识别可见桌面，不跟随窗口，不含光标/音频".into();
        let handle = window.window_handle();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = reply
                .await
                .unwrap_or_else(|_| Err("实时贴图创建通道关闭".into()));
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.output_generation != generation || this.pending_pin.is_none() {
                        return;
                    }
                    this.output_busy = false;
                    match result {
                        Ok(created) => {
                            created.accept();
                            this.pending_pin = None;
                            this.close_overlay(window, cx);
                        }
                        Err(e) => {
                            this.pending_pin = None;
                            this.ocr_status = format!("实时贴图未创建：{e}；原选区保留，可重试");
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn action_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_output(window, cx) {
            return;
        }
        let (save_dir, prefix) = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| {
                (
                    c.screenshot_config.save_directory.clone(),
                    c.screenshot_config.filename_prefix.clone(),
                )
            })
            .unwrap_or((None, "DockMapper".into()));
        let png = match self
            .export_selection_rgba()
            .and_then(|(rgba, _, _)| Self::encode_png(&rgba))
        {
            Ok(p) => p,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        self.output_busy = true;
        self.ocr_status = "请选择保存路径…".into();
        cx.notify();

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let filename = format!(
            "{}-{ts}.png",
            if prefix.is_empty() {
                "screenshot"
            } else {
                &prefix
            }
        );
        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let win_handle = window.window_handle();
        cx.spawn(
            async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
                // Step 1: Pick path while overlay stays open; cancel returns to editing with no history created
                let dialog_res = rt
                    .spawn_blocking(move || {
                        let mut dialog = rfd::FileDialog::new()
                            .set_file_name(filename)
                            .add_filter("PNG", &["png"]);
                        if let Some(dir) = save_dir.filter(|s| !s.trim().is_empty()) {
                            dialog = dialog.set_directory(dir);
                        }
                        let Some(path) = dialog.save_file() else {
                            return Ok(None);
                        };
                        std::fs::write(&path, &png).map_err(|e| format!("写入文件失败：{e}"))?;
                        Ok::<Option<Vec<u8>>, String>(Some(png))
                    })
                    .await;

                let _ = cx.update_window(win_handle, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.output_busy = false;
                        match dialog_res {
                            Ok(Ok(Some(saved_png))) => {
                                let history_error = ctx.state.history.create(&saved_png).err();
                                this.complete_output(
                                    saved_png,
                                    "已保存",
                                    history_error,
                                    window,
                                    cx,
                                );
                            }
                            Ok(Ok(None)) => {
                                // User cancelled dialog: keep overlay & annotations intact
                                this.ocr_status.clear();
                                cx.notify();
                            }
                            Ok(Err(e)) => {
                                this.ocr_status = format!("{e}（选区与标注已保留，可重试保存）");
                                cx.notify();
                            }
                            Err(e) => {
                                this.ocr_status = format!("保存任务异常：{e}（可重试）");
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
        .detach();
    }
    fn action_toggle_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.translating {
            return;
        }
        if !self.translated_blocks.is_empty() {
            self.show_translation_overlay = !self.show_translation_overlay;
            self.ocr_status = if self.show_translation_overlay {
                "已显示原位译文（按住 Space 透视原文）".into()
            } else {
                "已切回原文".into()
            };
            cx.notify();
            return;
        }
        if self.ocr_blocks.is_empty() && self.ocr_result_text.is_none() {
            self.action_ocr(false, true, false, window, cx);
        } else {
            self.action_translate_ocr(cx);
        }
    }

    fn action_translate_ocr(&mut self, cx: &mut Context<Self>) {
        if self.workflow.is_some(){self.ocr_status="当前为离线核对流程；退出流程面板后可手动翻译".into();cx.notify();return;}
        match translation::TranslationSnapshot::capture(&self.ctx.state) {
            Ok(snapshot) => self.translate_with_snapshot(snapshot, cx),
            Err(e) => {
                self.ocr_status = format!("无法读取翻译配置：{e}");
                cx.notify();
            }
        }
    }

    fn translate_with_snapshot(
        &mut self,
        snapshot: translation::TranslationSnapshot,
        cx: &mut Context<Self>,
    ) {
        if self.translating {
            return;
        }
        let blocks = self.ocr_blocks.clone();
        let fallback_text = self.ocr_result_text.clone().unwrap_or_default();
        if blocks.is_empty() && fallback_text.trim().is_empty() {
            return;
        }
        self.translating = true;
        self.translate_generation = self.translate_generation.wrapping_add(1);
        let req_gen = self.translate_generation;
        self.translation_owner = None;
        let owner = TaskRegistry::default().request(
            OcrSource::Translation(self.ocr_session),
            self.ocr_generation,
        );
        let token = owner.token();
        self.translation_owner = Some(owner);
        let input_generation = self.ocr_generation;
        self.ocr_status = format!("{}；正在翻译…", snapshot.disclosure());
        cx.notify();

        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let scale = self.capture.scale_factor as f32;
        let crop_origin = self.ocr_crop_origin;
        let scene = self.annotations.items().to_vec();
        let input = self.recognition_input;
        cx.spawn(
            async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
                let task_token = token.clone();
                let res: Result<(String, Vec<(u32, String)>), String> = if !blocks.is_empty() {
                    let req_blocks: Vec<TranslationBlock> = blocks
                        .iter()
                        .enumerate()
                        .map(|(i, b)| TranslationBlock {
                            id: i as u32,
                            text: b.text.clone(),
                            fixed_source: None,
                        })
                        .collect();
                    match rt
                        .spawn(async move { task_token.run(snapshot.blocks(req_blocks)).await })
                        .await
                    {
                        Ok(Ok(out_blocks)) => {
                            let joined = out_blocks
                                .iter()
                                .map(|b| b.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            let pairs = out_blocks.into_iter().map(|b| (b.id, b.text)).collect();
                            Ok((joined, pairs))
                        }
                        Ok(Err(e)) => Err(e),
                        Err(e) => Err(format!("翻译任务异常：{e}")),
                    }
                } else {
                    match rt
                        .spawn(async move { task_token.run(snapshot.text(fallback_text)).await })
                        .await
                    {
                        Ok(Ok(t)) => Ok((t, Vec::new())),
                        Ok(Err(e)) => Err(e),
                        Err(e) => Err(format!("翻译任务异常：{e}")),
                    }
                };

                let _ = this.update(cx, |this, cx| {
                    if this.translate_generation != req_gen
                        || this.ocr_generation != input_generation
                        || !token.is_current()
                    {
                        return;
                    }
                    this.translating = false;
                    if input == RecognitionInput::Annotated
                        && this.annotations.items() != scene.as_slice()
                    {
                        this.ocr_status = "编辑内容已变化，请重新识别和翻译".into();
                        this.translation_owner = None;
                        cx.notify();
                        return;
                    }
                    match res {
                        Ok((joined, pairs)) => {
                            this.translated_text = Some(joined);
                            let mut overlay_blocks = Vec::new();
                            for (id, tr_text) in pairs {
                                if let Some(ob) = this.ocr_blocks.get(id as usize) {
                                    // Sample local background color around block edges
                                    let (lx, ly) =
                                        recognition_block_origin(crop_origin, (ob.x, ob.y), scale);
                                    let (r, g, b) = this.sample_rgb_at(lx, ly);
                                    let bg = [r, g, b, 238];
                                    let fg = if is_light_color(bg) {
                                        [24, 24, 27, 255]
                                    } else {
                                        [248, 250, 252, 255]
                                    };
                                    overlay_blocks.push(TranslatedOverlayBlock {
                                        x: ob.x,
                                        y: ob.y,
                                        width: ob.width,
                                        height: ob.height,
                                        original: ob.text.clone(),
                                        translated: tr_text,
                                        bg_color: bg,
                                        fg_color: fg,
                                    });
                                }
                            }
                            this.translated_blocks = overlay_blocks;
                            this.show_translation_overlay = !this.translated_blocks.is_empty();
                            this.ocr_status = if this.show_translation_overlay {
                                "翻译完成 · 原位译文已叠加（按住 Space 透视原文）".into()
                            } else {
                                "翻译完成".into()
                            };
                        }
                        Err(e) => {
                            this.ocr_status = format!("翻译失败：{e}");
                        }
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn action_save_and_copy_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy { return; }
        // C04: If file was already saved and only clipboard copy failed, retry copy without duplicating file
        if let Some(existing_path) = self.pending_copy_path.clone() {
            match arboard::Clipboard::new()
                .map_err(|e| format!("{e}"))
                .and_then(|mut cb| cb.set_text(existing_path.clone()).map_err(|e| format!("{e}")))
            {
                Ok(()) => {
                    self.pending_copy_path = None;
                    if self.pending_history.is_none() { self.close_overlay(window,cx); }
                    else { self.ocr_status="路径已复制，但历史保存失败；可仅重试历史或完成退出".into();cx.notify(); }
                }
                Err(e) => {
                    self.ocr_status = format!("文件已保存至 {existing_path}，复制路径仍失败：{e}");
                    cx.notify();
                }
            }
            return;
        }
        if !self.prepare_output(window,cx) { return; }
        let (save_dir, prefix) = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| {
                (
                    c.screenshot_config.save_directory.clone(),
                    c.screenshot_config.filename_prefix.clone(),
                )
            })
            .unwrap_or((None, "DockMapper".into()));
        let png = match self
            .export_selection_rgba()
            .and_then(|(rgba, _, _)| Self::encode_png(&rgba))
        {
            Ok(p) => p,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let target_dir = save_dir
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| self.ctx.app_data_dir.join("captures"));
        self.output_busy = true;
        if let Err(e) = std::fs::create_dir_all(&target_dir) {
            self.output_busy = false;
            self.ocr_status = format!("创建保存目录失败：{e}");
            cx.notify();
            return;
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let filename = format!(
            "{}-{ts}.png",
            if prefix.is_empty() { "screenshot" } else { &prefix }
        );
        let full_path = target_dir.join(filename);
        let write_result = (|| {
            use std::io::Write;
            let mut file=std::fs::OpenOptions::new().create_new(true).write(true).open(&full_path)?;
            file.write_all(&png)?;
            file.sync_all()
        })();
        if let Err(e) = write_result {
            self.output_busy = false;
            self.ocr_status = format!("保存截图失败：{e}（可重试）");
            cx.notify();
            return;
        }
        let history_error = self.ctx.state.history.create(&png).err();
        if let Some(e) = &history_error { self.pending_history=Some((png.clone(), "文件已保存".into())); self.ocr_status=e.clone(); }
        else { self.ctx.events.publish(DomainEvent::HistoryUpdated); }
        let path_str = full_path.to_string_lossy().to_string();
        match arboard::Clipboard::new()
            .map_err(|e| format!("{e}"))
            .and_then(|mut cb| cb.set_text(path_str.clone()).map_err(|e| format!("{e}")))
        {
            Ok(()) => self.complete_output(png,"文件已保存，路径已复制",history_error,window,cx),
            Err(e) => {
                self.output_busy = false;
                self.pending_copy_path = Some(path_str.clone());
                let history_note = history_error.map(|e|format!("；历史保存也失败：{e}")).unwrap_or_default();
                self.ocr_status = format!("已保存至 {path_str}，但复制路径失败（{e}），按 Enter 仅重试复制{history_note}");
                cx.notify();
            }
        }
    }

    fn start_local_workflow(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if !self.prepare_output(window,cx){return;}
        self.invalidate_async_recognition();self.workflow_text.update(cx,|input,cx|input.set_value("",window,cx));self.workflow=Some(Default::default());self.action_ocr(false,false,false,window,cx);
    }
    fn confirm_workflow_copy(&mut self,cx:&mut Context<Self>){
        if self.workflow_text.read(cx).is_composing(){self.ocr_status="请先完成输入法组字，再确认复制".into();cx.notify();return;}
        let text=self.workflow_text.read(cx).value().to_string();let ctx=self.ctx.clone();let version=self.ocr_generation;
        let Some(flow)=&mut self.workflow else{return;};
        let result=flow.copy(version,text,|text|{let delivery=ctx.clipboard.deliver_ocr_text(&ctx.db,&ctx.events,text);if let Some(e)=delivery.copy_error{return Err(e);}if let Some(e)=delivery.record_error{self.ocr_copy_status=format!("文字已复制，但剪贴板历史失败：{e}；不会自动重复复制");}else{self.ocr_copy_status="已核对并复制".into();}Ok(())});
        self.ocr_status=match result{Ok(())=>flow.message().into(),Err(e)=>format!("{e}；原文/核对文字保留")};cx.notify();
    }

    fn action_ocr(
        &mut self,
        close_on_done: bool,
        force_translate: bool,
        as_markdown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let purpose = if self.workflow.is_some() { RecognitionPurpose::Review }
            else if close_on_done { RecognitionPurpose::Quick } else { RecognitionPurpose::Explicit };
        // An explicit action replaces passive work, rather than being silently ignored.
        if self.ocr_running {
            self.ocr_owner = None;
            self.ocr_generation = self.ocr_generation.wrapping_add(1);
            self.ocr_running = false;
        }
        self.start_ocr(purpose, force_translate, as_markdown, window, cx);
    }

    fn recognition_status(&mut self, purpose: RecognitionPurpose, status: String) {
        if purpose == RecognitionPurpose::Background { self.background_ocr_status = status; }
        else { self.background_ocr_status.clear(); self.ocr_status = status; }
    }

    fn start_ocr(&mut self, purpose: RecognitionPurpose, force_translate: bool, as_markdown: bool,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_running || self.output_busy || self.pending_history.is_some() { return; }
        if purpose != RecognitionPurpose::Background && !self.prepare_output(window, cx) {
            return;
        }
        let Some(service) = self.ctx.ocr.clone() else {
            self.recognition_status(purpose, "OCR 引擎不可用，可重试或检查模型文件".into());
            cx.notify();
            return;
        };
        let rect = match self.image_selection_rect(SelectionUse::Export) {
            Ok(v) => v,
            Err(e) => {
                self.recognition_status(purpose, e);
                cx.notify();
                return;
            }
        };
        let scale = self.capture.scale_factor as f32;
        let origin = (rect.x as f32 / scale, rect.y as f32 / scale);
        let pixels = self.bgra_pixels.clone();
        let width = self.capture.image_width;
        let auto_translate = purpose.translate(self
                .ctx
                .state
                .config
                .lock()
                .map(|c| c.screenshot_config.experience.auto_translate_after_ocr)
                .unwrap_or(false), force_translate);
        let close_on_done = purpose == RecognitionPurpose::Quick;
        if let Some(key) = self.ocr_input_key() { self.automatic_ocr.started(key); }
        if purpose != RecognitionPurpose::Background { self.text_mode = true; }
        let request_key = self.ocr_input_key();
        let auto_snapshot =
            auto_translate.then(|| translation::TranslationSnapshot::capture(&self.ctx.state));
        self.translation_owner = None;
        self.translate_generation = self.translate_generation.wrapping_add(1);
        self.translating = false;
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        let generation = self.ocr_generation;
        if let Some(flow)=&mut self.workflow{flow.begin_ocr(generation);}
        let owner = service.request(OcrSource::Screenshot(self.ocr_session), generation);
        let token = owner.token();
        self.ocr_owner = Some(owner);
        self.ocr_running = true;
        self.ocr_crop_origin = origin;
        self.ocr_scene_revision = self.annotations.revision();
        let scene = self.annotations.items().to_vec();
        let input = self.recognition_input;
        let status = format!(
            "正在离线识别{}（不含译文与输出装饰）…{}",
            if input == RecognitionInput::Annotated {
                "已编辑选区"
            } else {
                "原图选区"
            },
            auto_snapshot
                .as_ref()
                .and_then(|s| s.as_ref().ok())
                .map(|s| format!("；{}", s.disclosure()))
                .unwrap_or_default()
        );
        self.recognition_status(purpose, status);
        cx.notify();
        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let handle = window.window_handle();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let job_token = token.clone();
            let frozen_scene = scene.clone();
            let render_token = job_token.clone();
            let result = rt.spawn(async move {
                let image = tokio::task::spawn_blocking(move || {
                    if !render_token.is_current() { return Err("OCR 已取消".to_string()); }
                    Ok(recognition_pixels(rect, &pixels, width, scale, input, &frozen_scene))
                }).await.map_err(|e| format!("OCR 输入准备失败：{e}"))??;
                service.recognize_image_for(job_token, image::DynamicImage::ImageRgba8(image)).await
            }).await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.ocr_generation != generation || !token.is_current() {
                        return;
                    }
                    this.ocr_running = false;
                    if this.ocr_input_key() != request_key || this.pointer_gesture_active()
                        || input == RecognitionInput::Annotated && this.annotations.items() != scene {
                        this.ocr_owner = None;
                        this.automatic_ocr.observe(None, std::time::Instant::now());
                        this.recognition_status(purpose, "选区或编辑内容正在变化，将重新识别".into());
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(Ok(result)) if !result.text.trim().is_empty() => {
                            let copy_text = if as_markdown {
                                format_ocr_as_markdown(&result.blocks, &result.text)
                            } else {
                                result.text.clone()
                            };
                            this.result_text.update(cx, |input, cx| input.set_value(result.text.clone(), window, cx));
                            if let Some(flow)=&mut this.workflow {
                                if flow.accept_ocr(generation,result.text.clone()) {
                                    this.workflow_text.update(cx,|input,cx|input.set_value(result.text.clone(),window,cx));
                                    this.ocr_blocks=result.blocks;this.ocr_result_text=Some(result.text);this.ocr_status=flow.message().into();
                                }
                                cx.notify();return;
                            }
                            let delivery = purpose.deliver(|| ctx.clipboard.deliver_ocr_text(&ctx.db, &ctx.events, &copy_text));
                            this.translated_text = None;
                            this.translated_blocks.clear();
                            this.show_translation_overlay = false;
                            this.ocr_blocks = result.blocks;
                            this.ocr_result_text = Some(result.text);
                            this.ocr_copy_status = delivery.as_ref().map(|d| d.message()).unwrap_or_else(|| "文字已就绪，点击文本块或复制全文".into());
                            this.recognition_status(purpose, this.ocr_copy_status.clone());
                            if as_markdown {
                                this.ocr_status
                                    .push_str("；Markdown 为段落/列表启发式，原文已保留");
                            }
                            if close_on_done && !as_markdown && !auto_translate && delivery.as_ref().is_some_and(|d| d.complete()) {
                                this.close_overlay(window, cx);
                                return;
                            }
                            match auto_snapshot {
                                Some(Ok(snapshot)) => this.translate_with_snapshot(snapshot, cx),
                                Some(Err(e)) => {
                                    this.ocr_status.push_str(&format!("；自动翻译未启动：{e}"));
                                    cx.notify();
                                }
                                None => cx.notify(),
                            }
                        }
                        Ok(Ok(_)) => {
                            if let Some(flow)=&mut this.workflow{flow.fail_ocr(generation);}
                            this.recognition_status(purpose, "未识别到文字；可重试或继续标注".into());
                            cx.notify();
                        }
                        Ok(Err(e)) => {
                            if let Some(flow)=&mut this.workflow{flow.fail_ocr(generation);}
                            this.recognition_status(purpose, format!("OCR 失败：{e}（可重试）"));
                            cx.notify();
                        }
                        Err(e) => {
                            if let Some(flow)=&mut this.workflow{flow.fail_ocr(generation);}
                            this.recognition_status(purpose, format!("OCR 后台任务异常：{e}"));
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn action_start_scroll_stitch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.physical_selection_rect() {
            Ok((x, y, width, height)) => {
                let events = self.ctx.events.clone();
                self.close_overlay(window, cx);
                events.publish(DomainEvent::UiCommand(UiCommand::StartScrollStitch {
                    x,
                    y,
                    width,
                    height,
                }));
            }
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
            }
        }
    }

    fn action_start_gif_record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.physical_selection_rect() {
            Ok((x, y, width, height)) => {
                let events = self.ctx.events.clone();
                self.close_overlay(window, cx);
                events.publish(DomainEvent::UiCommand(UiCommand::StartGifRecord {
                    x,
                    y,
                    width,
                    height,
                }));
            }
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
            }
        }
    }

    fn handle_layered_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_color_palette { self.show_color_palette = false; cx.notify(); return; }
        if self.text_mode { self.text_mode = false; self.show_translation_overlay = false; cx.notify(); return; }
        if self.output_busy {
            if self.pending_pin.take().is_some() {
                self.output_generation = self.output_generation.wrapping_add(1);
                self.output_busy = false;
                self.ocr_status = "已取消贴图请求，迟到的窗口会释放；可重试".into();
            } else { self.ocr_status = "请先完成或取消保存对话框".into(); }
            cx.notify(); return;
        }
        if self.pending_history.is_some() { self.close_overlay(window, cx); return; }
        if self.cancel_pointer_gesture() { cx.notify(); return; }
        if self.text_editor_pos.is_some() {
            self.text_editor_pos = None;
            self.editing_text_id = None;
            cx.notify();
            return;
        }
        if self.show_size_popover {
            self.show_size_popover = false;
            cx.notify();
            return;
        }
        if self.show_more_tools {
            self.show_more_tools = false;
            cx.notify();
            return;
        }
        if self.locked_picker_phys.is_some() {
            self.locked_picker_phys = None;
            cx.notify();
            return;
        }
        if self.selected_ann_id.is_some() {
            self.selected_ann_id = None;
            cx.notify();
            return;
        }
        if self.tool != AnnotationTool::Select {
            self.tool = AnnotationTool::Select;
            cx.notify();
            return;
        }
        if self.selection.is_some() && self.annotations.items().is_empty() {
            self.set_selection(None);
            cx.notify();
            return;
        }
        self.close_overlay(window, cx);
    }
}

/// Converts top-down or bottom-up 32-bit BMP into GPUI `RenderImage` (BGRA) with zero PNG encoding.
fn bmp_to_render_image(
    bmp: &[u8],
    width: u32,
    height: u32,
) -> Result<(Arc<RenderImage>, Vec<u8>), String> {
    if bmp.len() < 54 {
        return Err("无效的 BMP 截屏缓冲".into());
    }
    let pixel_offset = u32::from_le_bytes([bmp[10], bmp[11], bmp[12], bmp[13]]) as usize;
    let raw_h = i32::from_le_bytes([bmp[22], bmp[23], bmp[24], bmp[25]]);
    let top_down = raw_h < 0;
    let w = width as usize;
    let h = height as usize;
    let expected = w * h * 4;
    if bmp.len() < pixel_offset + expected {
        return Err("BMP 像素数据长度不足".into());
    }
    let src = &bmp[pixel_offset..pixel_offset + expected];
    let mut bgra = vec![0_u8; expected];
    if top_down {
        bgra.copy_from_slice(src);
    } else {
        for y in 0..h {
            let src_row = (h - 1 - y) * w * 4;
            let dst_row = y * w * 4;
            bgra[dst_row..dst_row + w * 4].copy_from_slice(&src[src_row..src_row + w * 4]);
        }
    }
    for px in bgra.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let img = RgbaImage::from_raw(width, height, bgra.clone())
        .ok_or_else(|| "构造截屏纹理失败".to_string())?;
    let frame = image::Frame::new(img);
    Ok((Arc::new(RenderImage::new(vec![frame])), bgra))
}

fn rgba_to_hsla(c: [u8; 4]) -> Hsla {
    rgba(
        ((c[0] as u32) << 24)
            | ((c[1] as u32) << 16)
            | ((c[2] as u32) << 8)
            | (c[3] as u32),
    )
    .into()
}

fn paint_styled_path(
    window: &mut Window,
    pts: &[(f32, f32)],
    color: Hsla,
    stroke: f32,
    line_style: AnnotationStrokeStyle,
) {
    if pts.len() < 2 {
        return;
    }
    if line_style == AnnotationStrokeStyle::Solid || line_style == AnnotationStrokeStyle::Unknown {
        let mut pb = PathBuilder::stroke(px(stroke));
        pb.move_to(point(px(pts[0].0), px(pts[0].1)));
        for &(x, y) in &pts[1..] {
            pb.line_to(point(px(x), px(y)));
        }
        if let Ok(p) = pb.build() {
            window.paint_path(p, color);
        }
        return;
    }
    let (dash_on, dash_off) = match line_style {
        AnnotationStrokeStyle::Dashed => (9.0 + stroke, 6.0 + stroke * 0.5),
        AnnotationStrokeStyle::Dotted => (stroke.max(2.0), 5.0 + stroke),
        _ => (10.0, 0.0),
    };
    let mut pb = PathBuilder::stroke(px(stroke));
    let mut carry = 0.0_f32;
    let period = dash_on + dash_off;
    for w in pts.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.5 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let mut pos = 0.0_f32;
        while pos < len {
            let phase = (carry + pos) % period;
            if phase < dash_on {
                let seg_end = (pos + (dash_on - phase)).min(len);
                pb.move_to(point(px(w[0].0 + ux * pos), px(w[0].1 + uy * pos)));
                pb.line_to(point(px(w[0].0 + ux * seg_end), px(w[0].1 + uy * seg_end)));
                pos = seg_end + dash_off;
            } else {
                pos += period - phase;
            }
        }
        carry = (carry + len) % period;
    }
    if let Ok(p) = pb.build() {
        window.paint_path(p, color);
    }
}

pub(super) fn paint_annotation_live(
    window: &mut Window,
    ann: &Annotation,
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    scale: f32,
    override_color: Option<Hsla>,
) {
    let mut color = override_color.unwrap_or_else(|| rgba_to_hsla(ann.color));
    color.a *= ann.opacity.clamp(0.08, 1.0);
    let mut fill_col = rgba_to_hsla(ann.fill_color);
    fill_col.a = 0.28 * ann.opacity.clamp(0.08, 1.0);
    let stroke = ann.stroke_width;

    match &ann.shape {
        AnnotationShape::Rect {
            x0,
            y0,
            x1,
            y1,
            round,
        } => {
            let (l, t, r, b) = (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1));
            let rad = if *round {
                ((r - l).min(b - t) * 0.15).clamp(4.0, 20.0)
            } else {
                0.0
            };
            if ann.fill_style != AnnotationFillStyle::None {
                window.paint_quad(
                    fill(Bounds::from_corners(point(px(l), px(t)), point(px(r), px(b))), fill_col)
                        .corner_radii(px(rad)),
                );
            }
            if *round {
                let pts = rounded_rect_polyline(l, t, r, b, rad);
                paint_styled_path(window, &pts, color, stroke, ann.line_style);
            } else {
                let pts = [(l, t), (r, t), (r, b), (l, b), (l, t)];
                paint_styled_path(window, &pts, color, stroke, ann.line_style);
            }
        }
        AnnotationShape::Ellipse { x0, y0, x1, y1 } => {
            let cx = (*x0 + *x1) * 0.5;
            let cy = (*y0 + *y1) * 0.5;
            let rx = ((*x1 - *x0).abs() * 0.5).max(1.0);
            let ry = ((*y1 - *y0).abs() * 0.5).max(1.0);
            let steps = 48;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                pts.push((cx + rx * a.cos(), cy + ry * a.sin()));
            }
            if ann.fill_style != AnnotationFillStyle::None {
                let mut fb = PathBuilder::fill();
                fb.move_to(point(px(pts[0].0), px(pts[0].1)));
                for &(x, y) in &pts[1..] {
                    fb.line_to(point(px(x), px(y)));
                }
                fb.close();
                if let Ok(p) = fb.build() {
                    window.paint_path(p, fill_col);
                }
            }
            paint_styled_path(window, &pts, color, stroke, ann.line_style);
        }
        AnnotationShape::Diamond { x0, y0, x1, y1 } => {
            let (l, t, r, b) = (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1));
            let cx = (l + r) * 0.5;
            let cy = (t + b) * 0.5;
            let pts = [(cx, t), (r, cy), (cx, b), (l, cy), (cx, t)];
            if ann.fill_style != AnnotationFillStyle::None {
                let mut fb = PathBuilder::fill();
                fb.move_to(point(px(cx), px(t)));
                fb.line_to(point(px(r), px(cy)));
                fb.line_to(point(px(cx), px(b)));
                fb.line_to(point(px(l), px(cy)));
                fb.close();
                if let Ok(p) = fb.build() {
                    window.paint_path(p, fill_col);
                }
            }
            paint_styled_path(window, &pts, color, stroke, ann.line_style);
        }
        AnnotationShape::Line { x0, y0, x1, y1 } => {
            paint_styled_path(window, &[(*x0, *y0), (*x1, *y1)], color, stroke, ann.line_style);
        }
        AnnotationShape::Arrow {
            x0,
            y0,
            x1,
            y1,
            arrow_type,
            start_head,
            end_head,
        } => {
            let pts = arrow_polyline(*x0, *y0, *x1, *y1, *arrow_type);
            paint_styled_path(window, &pts, color, stroke, ann.line_style);
            if pts.len() >= 2 {
                let n = pts.len();
                paint_arrowhead_live(window, pts[n - 2], pts[n - 1], *end_head, color, stroke);
                paint_arrowhead_live(window, pts[1], pts[0], *start_head, color, stroke);
            }
        }
        AnnotationShape::Pen { points } => {
            paint_styled_path(window, points, color, stroke, AnnotationStrokeStyle::Solid);
        }
        AnnotationShape::Highlighter { points } => {
            if points.len() >= 2 {
                let mut hl = rgba_to_hsla(ann.color);
                hl.a = ann.opacity.clamp(0.15, 0.85);
                let mut pb = PathBuilder::stroke(px(stroke.max(12.0)));
                pb.move_to(point(px(points[0].0), px(points[0].1)));
                for &(x, y) in &points[1..] {
                    pb.line_to(point(px(x), px(y)));
                }
                if let Ok(p) = pb.build() {
                    window.paint_path(p, hl);
                }
            }
        }
        AnnotationShape::Mosaic {
            x0,
            y0,
            x1,
            y1,
            effect,
            block,
            blur_radius,
        } => {
            // WYSIWYG real-time mosaic/blur preview directly from desktop BGRA buffer
            let cells = sample_mosaic_preview_cells(
                bgra,
                img_w,
                img_h,
                scale,
                *x0,
                *y0,
                *x1,
                *y1,
                *effect,
                *block,
                *blur_radius,
            );
            for (cx, cy, cw, ch, col) in cells {
                window.paint_quad(fill(
                    Bounds::new(point(px(cx), px(cy)), size(px(cw + 0.5), px(ch + 0.5))),
                    rgba_to_hsla(col),
                ));
            }
        }
        AnnotationShape::StepNumber { .. } | AnnotationShape::Text { .. } => {}
    }
}

fn paint_arrowhead_live(
    window: &mut Window,
    from: (f32, f32),
    tip: (f32, f32),
    head_kind: AnnotationArrowhead,
    color: Hsla,
    stroke: f32,
) {
    if matches!(head_kind, AnnotationArrowhead::None | AnnotationArrowhead::Unknown) {
        return;
    }
    let dx = tip.0 - from.0;
    let dy = tip.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let head = 12.0 + stroke * 1.2;
    let wing = 6.5 + stroke * 0.6;
    let hx = tip.0 - ux * head;
    let hy = tip.1 - uy * head;
    let p1 = (hx - uy * wing, hy + ux * wing);
    let p2 = (hx + uy * wing, hy - ux * wing);
    match head_kind {
        AnnotationArrowhead::Triangle | AnnotationArrowhead::TriangleOutline => {
            let mut fb = PathBuilder::fill();
            fb.move_to(point(px(tip.0), px(tip.1)));
            fb.line_to(point(px(p1.0), px(p1.1)));
            fb.line_to(point(px(p2.0), px(p2.1)));
            fb.close();
            if let Ok(p) = fb.build() {
                window.paint_path(p, color);
            }
        }
        AnnotationArrowhead::Circle
        | AnnotationArrowhead::CircleOutline
        | AnnotationArrowhead::Dot => {
            let d = (10.0 + stroke).max(10.0);
            window.paint_quad(
                fill(
                    Bounds::centered_at(point(px(tip.0), px(tip.1)), size(px(d), px(d))),
                    color,
                )
                .corner_radii(px(d * 0.5)),
            );
        }
        AnnotationArrowhead::Bar => {
            let mut pb = PathBuilder::stroke(px(stroke));
            pb.move_to(point(px(tip.0 - uy * wing), px(tip.1 + ux * wing)));
            pb.line_to(point(px(tip.0 + uy * wing), px(tip.1 - ux * wing)));
            if let Ok(p) = pb.build() {
                window.paint_path(p, color);
            }
        }
        _ => {
            let mut pb = PathBuilder::stroke(px(stroke));
            pb.move_to(point(px(tip.0), px(tip.1)));
            pb.line_to(point(px(p1.0), px(p1.1)));
            pb.move_to(point(px(tip.0), px(tip.1)));
            pb.line_to(point(px(p2.0), px(p2.1)));
            if let Ok(p) = pb.build() {
                window.paint_path(p, color);
            }
        }
    }
}

impl Render for ScreenshotOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.recognition_input==RecognitionInput::Annotated && self.ocr_scene_revision!=self.annotations.revision() {
            self.invalidate_async_recognition();
            self.ocr_scene_revision=self.annotations.revision();
        }
        let sel = self.selection;
        let hovered = self.hovered_candidate;
        let committed = self.annotations.items().to_vec();
        let active_draft = self.active_shape.clone().map(|s| self.make_annotation(s));
        let mut preview_scene: Vec<_> = committed.iter().filter(|a| Some(a.id) != self.editing_text_id).cloned().collect();
        if let Some(draft) = &active_draft { preview_scene.push(draft.clone()); }
        let raster_scene = self.refresh_mosaic_preview(&preview_scene, cx);
        let selected_ann_id = self.selected_ann_id;
        let eraser_hover_id = self.eraser_hover_id;
        let scale = self.capture.scale_factor as f32;
        let sample_phys = self.locked_picker_phys.unwrap_or_else(|| {
            (
                (self.cursor_pos.0 * scale)
                    .round()
                    .clamp(0.0, self.capture.image_width.saturating_sub(1) as f32)
                    as i32,
                (self.cursor_pos.1 * scale)
                    .round()
                    .clamp(0.0, self.capture.image_height.saturating_sub(1) as f32)
                    as i32,
            )
        });
        let (cr, cg, cb) = self.sample_rgb_phys(sample_phys.0, sample_phys.1);

        let (show_grid, show_guides, show_hints, size_unit, toolbar_tools_cfg, fav_fonts) = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| {
                let sc = &c.screenshot_config;
                (
                    sc.experience.grid,
                    sc.experience.guides,
                    sc.experience.hints,
                    sc.capture_size_unit,
                    sc.toolbar_tools.clone(),
                    sc.text_font_favorites.clone(),
                )
            })
            .unwrap_or((
                true,
                false,
                true,
                CaptureSizeUnit::Px,
                Vec::new(),
                vec!["Microsoft YaHei UI".into()],
            ));
        let color_label = format_pixel_color(cr, cg, cb, self.picker_format);
        let active_text_font = self.active_font_family();
        let fav_fonts_len = fav_fonts.len().max(1);

        // 11x11 Magnifier when picking color, selecting, or before selection is finalized
        let show_magnifier = show_grid
            && (self.selection.is_none()
                || self.selecting
                || self.sel_drag.is_some()
                || self.tool == AnnotationTool::Picker);
        let mag_grid: Option<Vec<(i32, i32, [u8; 3])>> = if show_magnifier {
            let (cx_p, cy_p) = sample_phys;
            let mut cells = Vec::with_capacity(121);
            for dy in -5..=5 {
                for dx in -5..=5 {
                    let (r, g, b) = self.sample_rgb_phys(cx_p + dx, cy_p + dy);
                    cells.push((dx + 5, dy + 5, [r, g, b]));
                }
            }
            Some(cells)
        } else {
            None
        };

        let cursor_pos = self.cursor_pos;
        let cap_w = self.capture.bounds.width as f32;
        let cap_h = self.capture.bounds.height as f32;
        let img_w = self.capture.image_width;
        let img_h = self.capture.image_height;
        let committed_for_canvas = committed.clone();

        // Compute magnifier anchor so attached info card aligns seamlessly right below it
        let mag_anchor = mag_grid.as_ref().map(|_| {
            let grid_px = 110.0_f32;
            let mx = if cursor_pos.0 + 24.0 + grid_px + 20.0 < cap_w {
                cursor_pos.0 + 20.0
            } else {
                (cursor_pos.0 - 20.0 - grid_px - 20.0).max(8.0)
            };
            let my = if cursor_pos.1 + 24.0 + grid_px + 54.0 < cap_h {
                cursor_pos.1 + 20.0
            } else {
                (cursor_pos.1 - 20.0 - grid_px - 54.0).max(8.0)
            };
            (mx, my)
        });

        let effective_aspect = self.custom_aspect_ratio.or_else(|| self.aspect_preset.ratio());
        let aspect_locked = effective_aspect.is_some();
        let hover_cursor_pos = self.cursor_pos;
        let active_ann_handle = if self.tool == AnnotationTool::Select {
            self.selected_ann_id.and_then(|id| self.annotations.get(id)).and_then(|ann| {
                let (l,t,r,b)=annotation_bounds(ann);
                hit_test_selection_handle(l-4.0,t-4.0,r+4.0,b+4.0,hover_cursor_pos.0,hover_cursor_pos.1,8.0)
            }).or_else(|| hit_test_annotation(self.annotations.items(),hover_cursor_pos.0,hover_cursor_pos.1,8.0)
                .map(|_| SelectionHandle::Move))
        } else { None };
        let active_sel_handle = if self.tool == AnnotationTool::Select && active_ann_handle.is_none() {
            sel.and_then(|s| {
                let (l, t, r, b) = s.normalized();
                hit_test_selection_handle_with_mode(
                    l,
                    t,
                    r,
                    b,
                    hover_cursor_pos.0,
                    hover_cursor_pos.1,
                    8.0,
                    aspect_locked,
                )
            })
        } else {
            None
        };
        let overlay_cursor = if self.space_pan_active {
            if self.sel_drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            }
        } else if let Some(drag) = self.sel_drag {
            match drag.handle {
                SelectionHandle::NW | SelectionHandle::SE => CursorStyle::ResizeUpLeftDownRight,
                SelectionHandle::NE | SelectionHandle::SW => CursorStyle::ResizeUpRightDownLeft,
                SelectionHandle::N | SelectionHandle::S => CursorStyle::ResizeUpDown,
                SelectionHandle::E | SelectionHandle::W => CursorStyle::ResizeLeftRight,
                SelectionHandle::Move => CursorStyle::ClosedHand,
            }
        } else if let Some(h) = self.ann_drag.as_ref().map(|drag|drag.handle).or(active_ann_handle).or(active_sel_handle) {
            match h {
                SelectionHandle::NW | SelectionHandle::SE => CursorStyle::ResizeUpLeftDownRight,
                SelectionHandle::NE | SelectionHandle::SW => CursorStyle::ResizeUpRightDownLeft,
                SelectionHandle::N | SelectionHandle::S => CursorStyle::ResizeUpDown,
                SelectionHandle::E | SelectionHandle::W => CursorStyle::ResizeLeftRight,
                SelectionHandle::Move => CursorStyle::OpenHand,
            }
        } else if sel.is_none() || self.tool != AnnotationTool::Select {
            CursorStyle::Crosshair
        } else {
            CursorStyle::Arrow
        };

        let overlay_canvas = canvas(
            move |_, _, _| (),
            move |bounds, _, window, _| {
                let bw = f32::from(bounds.size.width);
                let bh = f32::from(bounds.size.height);
                // V4 A01: Restore v1 mask alpha = 0.70 for crisp figure-ground contrast
                let shade = hsla(0.0, 0.0, 0.0, 0.70);

                // 2. Shade outside selection + draw selection border, guides & 8 handles
                if let Some(s) = sel {
                    let (l, t, r, b) = s.normalized();
                    window.paint_quad(fill(
                        Bounds::from_corners(point(px(0.0), px(0.0)), point(px(bw), px(t))),
                        shade,
                    ));
                    window.paint_quad(fill(
                        Bounds::from_corners(point(px(0.0), px(b)), point(px(bw), px(bh))),
                        shade,
                    ));
                    window.paint_quad(fill(
                        Bounds::from_corners(point(px(0.0), px(t)), point(px(l), px(b))),
                        shade,
                    ));
                    window.paint_quad(fill(
                        Bounds::from_corners(point(px(r), px(t)), point(px(bw), px(b))),
                        shade,
                    ));

                    // Rule-of-thirds guides
                    if show_guides && (r - l) > 60.0 && (b - t) > 60.0 {
                        let guide_col: Hsla = rgba(0xffffff44).into();
                        let w3 = (r - l) / 3.0;
                        let h3 = (b - t) / 3.0;
                        let mut gp = PathBuilder::stroke(px(1.0));
                        for i in 1..=2 {
                            let gx = l + w3 * i as f32;
                            gp.move_to(point(px(gx), px(t)));
                            gp.line_to(point(px(gx), px(b)));
                            let gy = t + h3 * i as f32;
                            gp.move_to(point(px(l), px(gy)));
                            gp.line_to(point(px(r), px(gy)));
                        }
                        if let Ok(p) = gp.build() {
                            window.paint_path(p, guide_col);
                        }
                    }

                    // V4 S06: Selection edge ruler ticks along top and left edges (in active output unit PX/DIP)
                    if (r - l) > 80.0 && (b - t) > 80.0 {
                        let unit_scale = match size_unit {
                            CaptureSizeUnit::Px => scale.max(1.0),
                            CaptureSizeUnit::Dip => 1.0,
                        };
                        let tick_col: Hsla = rgba(0xffffff66).into();
                        let mut rp = PathBuilder::stroke(px(1.0));
                        let total_u_w = ((r - l) * unit_scale).floor() as i32;
                        let mut u = 10;
                        while u < total_u_w {
                            let gx = l + (u as f32) / unit_scale;
                            let len = if u % 50 == 0 { 7.0 } else { 3.5 };
                            rp.move_to(point(px(gx), px(t)));
                            rp.line_to(point(px(gx), px(t + len)));
                            u += 10;
                        }
                        let total_u_h = ((b - t) * unit_scale).floor() as i32;
                        let mut v = 10;
                        while v < total_u_h {
                            let gy = t + (v as f32) / unit_scale;
                            let len = if v % 50 == 0 { 7.0 } else { 3.5 };
                            rp.move_to(point(px(l), px(gy)));
                            rp.line_to(point(px(l + len), px(gy)));
                            v += 10;
                        }
                        if let Ok(p) = rp.build() {
                            window.paint_path(p, tick_col);
                        }
                    }

                    // V4 A01: Dual-stroke selection border (4px dark outer backing + 2px crisp white inner)
                    let mut pb_outer = PathBuilder::stroke(px(4.0));
                    pb_outer.move_to(point(px(l), px(t)));
                    pb_outer.line_to(point(px(r), px(t)));
                    pb_outer.line_to(point(px(r), px(b)));
                    pb_outer.line_to(point(px(l), px(b)));
                    pb_outer.close();
                    if let Ok(p) = pb_outer.build() {
                        window.paint_path(p, rgba(0x000000aa));
                    }
                    let mut pb = PathBuilder::stroke(px(2.0));
                    pb.move_to(point(px(l), px(t)));
                    pb.line_to(point(px(r), px(t)));
                    pb.line_to(point(px(r), px(b)));
                    pb.line_to(point(px(l), px(b)));
                    pb.close();
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, rgb(0xffffff));
                    }

                    // V4 S03: 11px white circular resize handles (corners-only when aspect ratio is locked;
                    // hover highlights with accent color)
                    let cx_m = (l + r) * 0.5;
                    let cy_m = (t + b) * 0.5;
                    let mut handle_pts = vec![
                        (SelectionHandle::NW, l, t),
                        (SelectionHandle::NE, r, t),
                        (SelectionHandle::SE, r, b),
                        (SelectionHandle::SW, l, b),
                    ];
                    if !aspect_locked {
                        handle_pts.extend_from_slice(&[
                            (SelectionHandle::N, cx_m, t),
                            (SelectionHandle::E, r, cy_m),
                            (SelectionHandle::S, cx_m, b),
                            (SelectionHandle::W, l, cy_m),
                        ]);
                    }
                    for (h_kind, hx, hy) in handle_pts {
                        let is_hovered = active_sel_handle == Some(h_kind);
                        let fill_col = if is_hovered { rgb(0x38bdf8) } else { rgb(0xffffff) };
                        window.paint_quad(
                            fill(
                                Bounds::centered_at(point(px(hx), px(hy)), size(px(13.0), px(13.0))),
                                rgba(0x00000099),
                            )
                            .corner_radii(px(6.5)),
                        );
                        window.paint_quad(
                            fill(
                                Bounds::centered_at(point(px(hx), px(hy)), size(px(11.0), px(11.0))),
                                fill_col,
                            )
                            .corner_radii(px(5.5)),
                        );
                    }
                } else {
                    window.paint_quad(fill(bounds, shade));
                    if let Some((l, t, r, b)) = hovered {
                        let mut pb = PathBuilder::stroke(px(2.0));
                        pb.move_to(point(px(l), px(t)));
                        pb.line_to(point(px(r), px(t)));
                        pb.line_to(point(px(r), px(b)));
                        pb.line_to(point(px(l), px(b)));
                        pb.close();
                        if let Ok(p) = pb.build() {
                            window.paint_path(p, rgb(0x60a5fa));
                        }
                    }
                }

                // 3. Selected annotation bounding box + 8 edit handles
                if let Some(sel_id) = selected_ann_id {
                    if let Some(ann) = committed_for_canvas.iter().find(|a| a.id == sel_id) {
                        let (al, at, ar, ab) = annotation_bounds(ann);
                        let pad = 4.0;
                        let (l, t, r, b) = (al - pad, at - pad, ar + pad, ab + pad);
                        let pts = [(l, t), (r, t), (r, b), (l, b), (l, t)];
                        paint_styled_path(window, &pts, rgb(0x38bdf8).into(), 1.5, AnnotationStrokeStyle::Dashed);
                        let cx_m = (l + r) * 0.5;
                        let cy_m = (t + b) * 0.5;
                        for (hx, hy) in [
                            (l, t),
                            (cx_m, t),
                            (r, t),
                            (r, cy_m),
                            (r, b),
                            (cx_m, b),
                            (l, b),
                            (l, cy_m),
                        ] {
                            window.paint_quad(
                                fill(
                                    Bounds::centered_at(point(px(hx), px(hy)), size(px(7.0), px(7.0))),
                                    rgb(0xffffff),
                                )
                                .corner_radii(px(3.5)),
                            );
                            window.paint_quad(
                                fill(
                                    Bounds::centered_at(point(px(hx), px(hy)), size(px(3.5), px(3.5))),
                                    rgb(0x38bdf8),
                                )
                                .corner_radii(px(2.0)),
                            );
                        }
                    }
                }

                // 4. 11x11 Pixel Magnifier grid
                if let (Some(cells), Some((mx, my))) = (mag_grid.as_ref(), mag_anchor) {
                    let cell_px = 10.0;
                    let grid_px = cell_px * 11.0;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(mx - 2.0), px(my - 2.0)),
                                size(px(grid_px + 4.0), px(grid_px + 4.0)),
                            ),
                            rgba(0x0c1118ec),
                        )
                        .corner_radii(px(6.0)),
                    );
                    for &(gx, gy, rgb_arr) in cells {
                        let c = rgba(
                            ((rgb_arr[0] as u32) << 24)
                                | ((rgb_arr[1] as u32) << 16)
                                | ((rgb_arr[2] as u32) << 8)
                                | 0xff,
                        );
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(mx + gx as f32 * cell_px), px(my + gy as f32 * cell_px)),
                                size(px(cell_px), px(cell_px)),
                            ),
                            c,
                        ));
                    }
                    let cx0 = mx + 5.0 * cell_px;
                    let cy0 = my + 5.0 * cell_px;
                    let mut pb = PathBuilder::stroke(px(1.5));
                    pb.move_to(point(px(cx0), px(cy0)));
                    pb.line_to(point(px(cx0 + cell_px), px(cy0)));
                    pb.line_to(point(px(cx0 + cell_px), px(cy0 + cell_px)));
                    pb.line_to(point(px(cx0), px(cy0 + cell_px)));
                    pb.close();
                    if let Ok(p) = pb.build() {
                        window.paint_path(p, rgb(0x38bdf8));
                    }
                }
            },
        )
        .size_full();

        // Live overlays clipped to selection: StepNumber badges, Text annotations, in-place OCR blocks & Translation overlay
        let mut live_overlays = div().absolute().w(px(cap_w)).h(px(cap_h));
        if raster_scene {
            if let Some((rect, image)) = &self.mosaic_preview {
                live_overlays = live_overlays.child(img(image.clone()).absolute()
                    .left(px(rect.x as f32 / scale)).top(px(rect.y as f32 / scale))
                    .w(px(rect.width as f32 / scale)).h(px(rect.height as f32 / scale)));
            }
            if self.mosaic_rendering {
                live_overlays = live_overlays.child(div().absolute().right(px(12.)).bottom(px(12.))
                    .text_xs().text_color(rgb(0xffffff)).child("正在更新标注预览…"));
            }
        }

        // In-place OCR clickable boxes & Translated overlay blocks
        if sel.is_some() && (!raster_scene || !self.show_translation_overlay || self.peeking_original) {
            let (sl, st) = self.ocr_crop_origin;
            if self.show_translation_overlay && !self.peeking_original && !self.translated_blocks.is_empty() {
                for (idx, blk) in self.translated_blocks.iter().enumerate() {
                    let (bx,by)=recognition_block_origin((sl,st),(blk.x,blk.y),scale);
                    let bw = (blk.width / scale).max(20.0);
                    let bh = (blk.height / scale).max(16.0);
                    let font_px = (bh * 0.72).clamp(11.0, 28.0);
                    let tr_copy = blk.translated.clone();
                    let orig_tip = format!("原文：{}（点击复制译文）", blk.original);
                    live_overlays = live_overlays.child(
                        div()
                            .id(("ov-tr-blk", idx))
                            .absolute()
                            .left(px(bx - 1.0))
                            .top(px(by - 1.0))
                            .min_w(px(bw + 2.0))
                            .min_h(px(bh + 2.0))
                            .px(px(2.0))
                            .rounded(px(3.0))
                            .bg(rgba_to_hsla(blk.bg_color))
                            .text_color(rgba_to_hsla(blk.fg_color))
                            .text_size(px(font_px))
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(orig_tip.clone()).build(w, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ocr_copy_status=this.ctx.clipboard.deliver_ocr_text(&this.ctx.db,&this.ctx.events,&tr_copy).message();cx.notify();
                            }))
                            .child(blk.translated.clone()),
                    );
                }
            } else if self.workflow.is_none() && !self.ocr_blocks.is_empty()
                && self.tool == AnnotationTool::Select && self.text_editor_pos.is_none()
                && !self.pointer_gesture_active() {
                for (idx, blk) in self.ocr_blocks.iter().enumerate() {
                    let (bx, by) = recognition_block_origin((sl, st), (blk.x, blk.y), scale);
                    let bw = (blk.width / scale).max(1.0);
                    let bh = (blk.height / scale).max(1.0);
                    // The bitmap remains visible. Only the selection highlight is painted.
                    // Shape at a known font size then fit the glyph run to the OCR bounds.
                    let text = blk.text.replace(['\n', '\r'], " ");
                    if text.is_empty() { continue; }
                    let run = TextRun {
                        len: text.len(), font: font("Microsoft YaHei UI"),
                        color: rgba(0x00000000).into(), background_color: None,
                        underline: None, strikethrough: None,
                    };
                    let line = window.text_system().shape_line(text.clone().into(), px(bh), &[run], None);
                    let font_px = (bh * bw / f32::from(line.width).max(1.0)).clamp(1.0, 512.0);
                    live_overlays = live_overlays.child(
                        div().absolute().left(px(bx)).top(px(by)).w(px(bw)).h(px(bh))
                            .text_size(px(font_px)).line_height(px(bh)).text_color(rgba(0x00000000))
                            .cursor(CursorStyle::IBeam)
                            .child(SelectableText::new(SharedString::from(format!("ov-ocr-{}-{idx}", self.ocr_generation)), text)
                                .document_order(idx as u64).selection_color(rgba(0x1677ff66).into())),
                    );
                }
            }
        }

        // Committed StepNumber badges & Text annotations
        for (idx, ann) in committed.iter().enumerate().filter(|_| !raster_scene) {
            let is_erasing = eraser_hover_id == Some(ann.id);
            match &ann.shape {
                AnnotationShape::StepNumber {
                    x,
                    y,
                    number,
                    size: sz,
                    appearance,
                    format,
                    text_color,
                    outline,
                } => {
                    let mut bg = if is_erasing {
                        rgb(0xef4444).into()
                    } else {
                        rgba_to_hsla(ann.color)
                    };
                    bg.a *= ann.opacity;
                    let label = format_step_number(*number, *format);
                    let font_px = if label.len() >= 3 {
                        (*sz * 0.36).max(9.0)
                    } else if label.len() == 2 {
                        (*sz * 0.44).max(10.0)
                    } else {
                        (*sz * 0.52).max(11.0)
                    };
                    let mut badge = div()
                        .id(("ov-step", idx))
                        .absolute()
                        .left(px(*x - *sz * 0.5))
                        .top(px(*y - *sz * 0.5))
                        .w(px(*sz))
                        .h(px(*sz))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(font_px))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgba_to_hsla(*text_color))
                        .child(label);
                    badge = match appearance {
                        NumberAppearance::Pixel => badge.rounded(px(3.0)),
                        NumberAppearance::Raised => badge.rounded_full().shadow_md(),
                        NumberAppearance::Flat => badge.rounded_full(),
                    };
                    if *outline {
                        badge = badge.border_2().border_color(rgb(0xffffff));
                    }
                    live_overlays = live_overlays.child(badge);
                }
                AnnotationShape::Text {
                    x,
                    y,
                    content,
                    font_size,
                    font_family,
                    bold,
                    backdrop,
                    ..
                } => {
                    if self.editing_text_id == Some(ann.id) {
                        continue;
                    }
                    let mut col = if is_erasing {
                        rgb(0xef4444).into()
                    } else {
                        rgba_to_hsla(ann.color)
                    };
                    col.a *= ann.opacity;
                    let mut el = div()
                        .id(("ov-txt", idx))
                        .absolute()
                        .left(px(*x))
                        .top(px(*y))
                        .text_size(px(*font_size))
                        .line_height(px(*font_size * 1.32))
                        .font_family(font_family.clone())
                        .font_weight(if *bold {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(col)
                        .child(content.clone());
                    if *backdrop {
                        el = el
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(if is_light_color(ann.color) {
                                rgba(0x0f172ab8)
                            } else {
                                rgba(0xffffffd4)
                            });
                    }
                    live_overlays = live_overlays.child(el);
                }
                _ => {
                    let ann = ann.clone();
                    let pixels = self.bgra_pixels.clone();
                    live_overlays = live_overlays.child(canvas(|_,_,_| (), move |_,_,window,_| {
                        let override_color = if is_erasing { Some(rgb(0xef4444).into()) } else { None };
                        paint_annotation_live(window,&ann,&pixels,img_w,img_h,scale,override_color);
                    }).absolute().size_full());
                }
            }
        }

        if let Some(draft) = active_draft.filter(|_| !raster_scene) {
            let pixels = self.bgra_pixels.clone();
            live_overlays = live_overlays.child(canvas(|_,_,_| (), move |_,_,window,_| {
                paint_annotation_live(window,&draft,&pixels,img_w,img_h,scale,None);
            }).absolute().size_full());
        }

        // Hover preview badge for StepNumber tool inside selection
        if self.tool == AnnotationTool::StepNumber && !self.selecting && self.sel_drag.is_none() {
            if let Some(s) = sel {
                let (l, t, r, b) = s.normalized();
                if cursor_pos.0 >= l && cursor_pos.0 <= r && cursor_pos.1 >= t && cursor_pos.1 <= b {
                    let (start, fmt, _) = self.number_experience();
                    let next_num = self.annotations.next_step_number(start);
                    let preview_col = if self.number_macaron {
                        MACARON_PALETTE[(next_num as usize).saturating_sub(1) % MACARON_PALETTE.len()]
                    } else {
                        self.color_rgba
                    };
                    let mut bg = rgba_to_hsla(preview_col);
                    bg.a = 0.65;
                    let sz = self.number_size;
                    live_overlays = live_overlays.child(
                        div()
                            .absolute()
                            .left(px(cursor_pos.0 - sz * 0.5))
                            .top(px(cursor_pos.1 - sz * 0.5))
                            .w(px(sz))
                            .h(px(sz))
                            .rounded(if self.number_appearance == NumberAppearance::Pixel {
                                px(3.0)
                            } else {
                                px(sz * 0.5)
                            })
                            .bg(bg)
                            .border_1()
                            .border_color(rgba(0xffffffaa))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px((sz * 0.48).max(10.0)))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_light_color(preview_col) {
                                rgb(0x18181b)
                            } else {
                                rgb(0xffffff)
                            })
                            .child(format_step_number(next_num, fmt)),
                    );
                }
            }
        }

        let crop = sel.and_then(|s| s.image_rect(scale,img_w,img_h).ok());
        let (clip_x, clip_y, clip_w, clip_h) = crop.map(|r|
            (r.x as f32 / scale,r.y as f32 / scale,r.width as f32 / scale,r.height as f32 / scale)
        ).unwrap_or((0.0,0.0,0.0,0.0));
        let live_overlays = div().absolute().left(px(clip_x)).top(px(clip_y))
            .w(px(clip_w)).h(px(clip_h)).overflow_hidden()
            .child(live_overlays.left(px(-clip_x)).top(px(-clip_y)));

        // Attached compact info card directly below 11x11 Magnifier
        let picker_locked = self.locked_picker_phys.is_some();
        let mag_info_el = mag_anchor.map(|(mx, my)| {
            let phys_x = sample_phys.0;
            let phys_y = sample_phys.1;
            div()
                .absolute()
                .left(px(mx - 2.0))
                .top(px(my + 114.0))
                .w(px(148.0))
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .bg(rgba(0x0c1118e8))
                .border_1()
                .border_color(if picker_locked {
                    rgb(0x38bdf8).into()
                } else {
                    rgba(0xffffff28)
                })
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(10.0))
                                .h(px(10.0))
                                .rounded(px(2.0))
                                .bg(rgba_to_hsla([cr, cg, cb, 255]))
                                .border_1()
                                .border_color(rgba(0xffffff66)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xf4f4f5))
                                .child(color_label.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgba(0xe4e4e7aa))
                        .child(if picker_locked {
                            format!("已锁点 ({phys_x}, {phys_y}) · 方向键 1px")
                        } else {
                            format!("({phys_x}, {phys_y}) · C 复制")
                        }),
                )
        });

        // Selection top-left independent Size & Aspect Ratio Badge
        let size_badge_el = sel
            .filter(|s| {
                let (w, h) = s.size();
                w >= 6.0 && h >= 6.0
            })
            .and_then(|s| s.image_rect(scale, img_w, img_h).ok().map(|rect| (s, rect)))
            .map(|(s, rect)| {
                let (l, t, _, _) = s.normalized();
                let (w, h) = s.size();
                let (dw, dh, unit_str) = match size_unit {
                    CaptureSizeUnit::Dip => (w.round(), h.round(), "DIP"),
                    CaptureSizeUnit::Px => (rect.width as f32, rect.height as f32, "PX"),
                };
                let bx = l.clamp(8.0, (cap_w - 180.0).max(8.0));
                let by = if t >= 34.0 { t - 30.0 } else { t + 8.0 };
                let show_pop = self.show_size_popover;
                let cur_aspect = self.aspect_preset;

                div()
                    .absolute()
                    .left(px(bx))
                    .top(px(by))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("ov-size-badge")
                            .px_2()
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(rgba(0x121a24dc))
                            .border_1()
                            .border_color(rgba(0xffffff2c))
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xf4f4f5))
                            .tooltip(|w, cx| Tooltip::new("点击编辑精确宽高与比例预设").build(w, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show_size_popover = !this.show_size_popover;
                                this.size_input_err = None;
                                if this.show_size_popover {
                                    this.size_w_input
                                        .update(cx, |st, cx| st.set_value(format!("{dw:.0}"), window, cx));
                                    this.size_h_input
                                        .update(cx, |st, cx| st.set_value(format!("{dh:.0}"), window, cx));
                                }
                                cx.notify();
                            }))
                            .child(format!("{dw:.0} × {dh:.0} {unit_str}")),
                    )
                    .when(show_pop, |el| {
                        let unit_div = match size_unit {
                            CaptureSizeUnit::Px => scale.max(1.0),
                            CaptureSizeUnit::Dip => 1.0,
                        };
                        let mut preset_row = div().flex().items_center().gap_1();
                        for (idx, preset) in [
                            AspectRatioPreset::Free,
                            AspectRatioPreset::Square1x1,
                            AspectRatioPreset::Wide16x9,
                            AspectRatioPreset::Classic4x3,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let mut b = Button::new(("ov-ar", idx)).xsmall().label(preset.label());
                            b = if cur_aspect == preset && self.custom_aspect_ratio.is_none() {
                                b.primary()
                            } else {
                                b.ghost()
                            };
                            preset_row = preset_row.child(b.on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.aspect_preset = preset;
                                    this.custom_aspect_ratio = None;
                                    this.size_input_err = None;
                                    if let (Some(ratio), Some(cur)) =
                                        (preset.ratio(), this.selection)
                                    {
                                        let (nl, nt, nr, nb) =
                                            fit_rect_to_aspect(cur.normalized(), ratio, cap_w, cap_h);
                                        this.set_selection(Some(SelectionRect {
                                            x0: nl,
                                            y0: nt,
                                            x1: nr,
                                            y1: nb,
                                        }));
                                        
                                    }
                                    this.show_size_popover = false;
                                    cx.notify();
                                },
                            )));
                        }
                        let panel = div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .p_2()
                            .rounded(px(8.0))
                            .bg(rgba(0x202328f2))
                            .border_1()
                            .border_color(rgba(0xffffff28))
                            .shadow_md()
                            .child(preset_row)
                            .child(
                                // V4 S06: Direct W x H editable inputs anchored to top-left
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().w(px(64.0)).child(Input::new(&self.size_w_input).xsmall()))
                                    .child(div().text_xs().text_color(rgba(0xe4e4e7aa)).child("×"))
                                    .child(div().w(px(64.0)).child(Input::new(&self.size_h_input).xsmall()))
                                    .child(
                                        Button::new("ov-size-apply")
                                            .xsmall()
                                            .primary()
                                            .icon(IconName::Check).tooltip("应用选区尺寸")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let w_raw: Result<f32, _> =
                                                    this.size_w_input.read(cx).value().trim().parse();
                                                let h_raw: Result<f32, _> =
                                                    this.size_h_input.read(cx).value().trim().parse();
                                                match (w_raw, h_raw, this.selection) {
                                                    (Ok(wv), Ok(hv), Some(cur)) => {
                                                        let lw = wv / unit_div;
                                                        let lh = hv / unit_div;
                                                        match apply_explicit_selection_size(
                                                            cur.normalized(),
                                                            lw,
                                                            lh,
                                                            cap_w,
                                                            cap_h,
                                                        ) {
                                                            Ok((nl, nt, nr, nb)) => {
                                                                this.set_selection(Some(SelectionRect {
                                                                    x0: nl,
                                                                    y0: nt,
                                                                    x1: nr,
                                                                    y1: nb,
                                                                }));
                                                                this.size_input_err = None;
                                                                this.show_size_popover = false;
                                                                
                                                            }
                                                            Err(err) => {
                                                                this.size_input_err = Some(err);
                                                            }
                                                        }
                                                    }
                                                    _ => {
                                                        this.size_input_err =
                                                            Some("请输入有效的正数宽高".into());
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                // V4 S06: Custom aspect ratio input (e.g. 3:2, 21:9)
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w(px(138.0))
                                            .child(Input::new(&self.custom_ratio_input).xsmall()),
                                    )
                                    .child(
                                        Button::new("ov-ratio-apply")
                                            .xsmall()
                                            .icon(IconName::Maximize2).tooltip("锁定比例")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let raw = this
                                                    .custom_ratio_input
                                                    .read(cx)
                                                    .value()
                                                    .to_string();
                                                if let Some(ratio) = parse_aspect_ratio_str(&raw) {
                                                    this.custom_aspect_ratio = Some(ratio);
                                                    this.size_input_err = None;
                                                    if let Some(cur) = this.selection {
                                                        let (nl, nt, nr, nb) = fit_rect_to_aspect(
                                                            cur.normalized(),
                                                            ratio,
                                                            cap_w,
                                                            cap_h,
                                                        );
                                                        this.set_selection(Some(SelectionRect {
                                                            x0: nl,
                                                            y0: nt,
                                                            x1: nr,
                                                            y1: nb,
                                                        }));
                                                        
                                                    }
                                                    this.show_size_popover = false;
                                                } else {
                                                    this.size_input_err =
                                                        Some("比例格式无效，示例：3:2 或 21:9".into());
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .when_some(self.size_input_err.clone(), |d, err| {
                                d.child(div().text_size(px(11.0)).text_color(rgb(0xf87171)).child(err))
                            });
                        el.child(panel)
                    })
            });

        // In-place text editing: the same origin/font/color as the committed annotation.
        let text_editor_el = self.text_editor_pos.map(|(tx, ty)| {
            let lines = self.text_input.read(cx).value().lines().count().max(1) as f32;
            div().absolute().left(px(tx - 4.0)).top(px(ty))
                .w(px((cap_w - tx).max(24.0)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Textarea::new(&self.text_input).xsmall().appearance(false).bordered(false)
                    .h(px((lines * self.text_font_size * 1.32 + 4.0).min((cap_h - ty).max(24.0))))
                    .text_size(px(self.text_font_size)).line_height(px(self.text_font_size * 1.32))
                    .font_family(active_text_font.clone())
                    .font_weight(if self.text_bold { FontWeight::BOLD } else { FontWeight::NORMAL })
                    .text_color(rgba_to_hsla(self.color_rgba)))
        });

        // Floating OCR & Translation side panel (for full-text copy & comparison)
        let ocr_panel_el = self.ocr_result_text.clone().filter(|_|self.text_mode && self.workflow.is_none()).map(|ocr_txt| {
            let panel_x = sel
                .map(|s| {
                    let (_l, _t, r, _b) = s.normalized();
                    if r + 340.0 < cap_w {
                        r + 12.0
                    } else {
                        (cap_w - 340.0).max(12.0)
                    }
                })
                .unwrap_or(16.0);
            let panel_y = sel
                .map(|s| s.normalized().1.clamp(48.0, (cap_h - 320.0).max(48.0)))
                .unwrap_or(56.0);
            let txt_copy = ocr_txt.clone();
            let tr_opt = self.translated_text.clone();
            let translating = self.translating;

            div()
                .absolute()
                .left(px(panel_x))
                .top(px(panel_y))
                .w(px(320.0))
                .max_h(px(360.0))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_lg()
                .bg(rgba(0x121a24e8))
                .border_1()
                .border_color(rgba(0xffffff2c))
                .shadow_lg()
                .text_color(rgb(0xf4f4f5))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().text_xs().text_color(rgb(0xf4f4f5)).child(self.ocr_copy_status.clone()))
                .child(Button::new("ocr-edit-original").icon(IconName::Type).tooltip("编辑 / 复制原文")
                    .on_click(cx.listener(|this,_,window,cx| {
                        if let Some(text)=this.ocr_result_text.clone() {
                            let (preset,accent)=this.ctx.state.config.lock().map(|c|(c.theme_preset.clone(),c.theme_accent.clone())).unwrap_or_default();
                            let palette=crate::theme_tokens::resolve_palette(&preset,accent.as_deref(),true);
                            crate::components::detail_sheets::open_ocr_result_sheet(this.ctx.clone(),text,palette,window,cx);
                        }
                    })))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0x38bdf8))
                                .child("离线 OCR 识别结果"),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    Button::new("ov-ocr-copy")
                                        .small()
                                        .ghost()
                                        .icon(IconName::Copy)
                                        .tooltip("复制全部 OCR 原文")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ocr_copy_status=this.ctx.clipboard.deliver_ocr_text(&this.ctx.db,&this.ctx.events,&txt_copy).message();cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("ov-ocr-tr")
                                        .small()
                                        .primary()
                                        .loading(translating)
                                        .icon(IconName::Languages)
                                        .tooltip(translation::TranslationSnapshot::capture(&self.ctx.state).map(|s|s.disclosure()).unwrap_or_else(|e|e))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.action_toggle_translate(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("ov-ocr-close")
                                        .small()
                                        .ghost()
                                        .icon(IconName::X)
                                        .tooltip("关闭识别面板")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.text_mode = false;
                                            this.show_translation_overlay = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgba(0x00000048))
                        .text_xs()
                        .child(Textarea::new(&self.result_text).readonly(true).h(px(150.0))),
                )
                .when_some(tr_opt, |this, tr_text| {
                    let tr_copy = tr_text.clone();
                    this.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x34d399))
                                            .child("译文（按住 Space 透视原文）"),
                                    )
                                    .child(
                                        Button::new("ov-tr-copy")
                                            .small()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .tooltip("复制全部译文")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ocr_copy_status=this.ctx.clipboard.deliver_ocr_text(&this.ctx.db,&this.ctx.events,&tr_copy).message(); cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgba(0x064e3b44))
                                    .text_xs()
                                    .child(tr_text),
                            ),
                    )
                })
        });

        // Two-tier independent frosted glass floating toolbar
        let toolbar_el = sel
            .filter(|s| {
                let (w, h) = s.size();
                !self.output_busy && self.pending_history.is_none()
                    && !self.selecting && self.sel_drag.is_none() && w >= 8.0 && h >= 8.0
            })
            .map(|s| {
                let (l, t, r, b) = s.normalized();
                let style_tool = self.effective_style_tool();
                let show_style_bar = style_tool != AnnotationTool::Select
                    && style_tool != AnnotationTool::Eraser;
                let has_secondary = show_style_bar || self.show_more_tools;
                // V4 A05: Compute independent primary & secondary placement from real measured sizes
                let primary_measured = self.primary_bar_size.get();
                let secondary_measured = has_secondary.then(|| self.secondary_bar_size.get());
                let placement = compute_toolbar_placement(
                    (l, t, r, b),
                    cap_w,
                    cap_h,
                    primary_measured,
                    secondary_measured,
                );
                let p_measure_cell = self.primary_bar_size.clone();
                let s_measure_cell = self.secondary_bar_size.clone();

                const PRIMARY_DEFAULTS: &[AnnotationTool] = &[
                    AnnotationTool::Select,
                    AnnotationTool::Rect,
                    AnnotationTool::Arrow,
                    AnnotationTool::Pen,
                    AnnotationTool::Highlighter,
                    AnnotationTool::Mosaic,
                    AnnotationTool::StepNumber,
                    AnnotationTool::Text,
                ];
                const EXTRA_TOOLS: &[AnnotationTool] = &[
                    AnnotationTool::Eraser,
                ];
                let mut visible_tools: Vec<AnnotationTool> = Vec::new();
                let mut hidden_tools: Vec<AnnotationTool> = Vec::new();
                for cfg_tool in &toolbar_tools_cfg {
                    if let Some(kind) = config_id_to_tool(&cfg_tool.id) {
                        if compact_tool(kind) != kind { continue; }
                        if cfg_tool.visible {
                            if !visible_tools.contains(&kind) {
                                visible_tools.push(kind);
                            }
                        } else if !hidden_tools.contains(&kind) {
                            hidden_tools.push(kind);
                        }
                    }
                }
                for &tk in PRIMARY_DEFAULTS {
                    if !visible_tools.contains(&tk) && !hidden_tools.contains(&tk) {
                        visible_tools.push(tk);
                    }
                }
                for &tk in EXTRA_TOOLS {
                    if !visible_tools.contains(&tk) && !hidden_tools.contains(&tk) {
                        hidden_tools.push(tk);
                    }
                }
                if visible_tools.is_empty() {
                    visible_tools.push(AnnotationTool::Select);
                }

                // 1. Primary frosted capsule (100% pure Lucide SVG icons, zero text)
                let mut primary_row = div().flex().items_center().justify_center().gap_1();
                for (idx, tool_kind) in visible_tools.iter().copied().enumerate() {
                    let (icon_name, tip) = tool_meta(tool_kind);
                    let mut btn = Button::new(("ov-tool", idx)).small().icon(icon_name).tooltip(tip);
                    btn = if self.tool == tool_kind {
                        btn.primary()
                    } else {
                        btn.ghost()
                    };
                    primary_row = primary_row.child(btn.on_click(cx.listener(move |this, _, window, cx| {
                        this.commit_text_editor(window,cx);
                        this.select_tool(tool_kind, cx);
                    })));
                }
                let more_active = self.show_more_tools || hidden_tools.contains(&self.tool);
                let mut more_btn = Button::new("ov-more-tools")
                    .small()
                    .icon(IconName::Ellipsis)
                    .tooltip("更多工具、识别选项与实时贴图");
                more_btn = if more_active {
                    more_btn.primary()
                } else {
                    more_btn.ghost()
                };
                primary_row = primary_row.child(more_btn.on_click(cx.listener(|this, _, _, cx| {
                    this.show_more_tools = !this.show_more_tools;
                    cx.notify();
                })));

                let tr_active = self.show_translation_overlay;
                let tr_busy = self.translating;
                let mut tr_btn = Button::new("ov-translate")
                    .small()
                    .loading(tr_busy)
                    .icon(IconName::Languages)
                    .tooltip(translation::TranslationSnapshot::capture(&self.ctx.state).map(|s|s.disclosure()).unwrap_or_else(|e|e));
                tr_btn = if tr_active { tr_btn.primary() } else { tr_btn.ghost() };

                primary_row = primary_row
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgba(0xffffff26)).mx_1())
                    .child(
                        Button::new("ov-undo")
                            .small()
                            .ghost()
                            .disabled(!self.annotations.can_undo())
                            .icon(IconName::Undo2)
                            .tooltip("撤销上一步标注")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.annotations.undo() {
                                    this.selected_ann_id = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("ov-redo")
                            .small()
                            .ghost()
                            .disabled(!self.annotations.can_redo())
                            .icon(IconName::Redo2)
                            .tooltip("重做标注")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.annotations.redo() {
                                    this.selected_ann_id = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgba(0xffffff26)).mx_1())
                    .child(tr_btn.on_click(cx.listener(|this, _, window, cx| {
                        this.action_toggle_translate(window, cx);
                    })))
                    .child(
                        Button::new("ov-stitch")
                            .small()
                            .ghost()
                            .icon(IconName::Scissors)
                            .tooltip("滚动长图拼接")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_start_scroll_stitch(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ov-gif")
                            .small()
                            .ghost()
                            .icon(IconName::Film)
                            .tooltip("录制选区 GIF")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_start_gif_record(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ov-pin")
                            .small()
                            .ghost()
                            .icon(IconName::Pin)
                            .tooltip("置顶为原生透明贴图")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_pin(window, cx);
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(rgba(0xffffff26)).mx_1())
                    .child(
                        Button::new("ov-save")
                            .small()
                            .ghost()
                            .icon(IconName::Save)
                            .tooltip("保存截图到本地文件")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_save(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ov-copy")
                            .small()
                            .primary()
                            .icon(IconName::Check)
                            .tooltip("完成并复制到剪贴板")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_copy(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ov-cancel")
                            .small()
                            .ghost()
                            .icon(IconName::X)
                            .tooltip("退出截屏")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_overlay(window, cx);
                            })),
                    );

                // V4 A02: Exact v1 toolbar capsule rgba(32,35,40,0.92), white 0.14 border, 10px radius, py 6 / px 8
                let primary_capsule = div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(10.0))
                    .bg(rgba(0x202328eb))
                    .border_1()
                    .border_color(rgba(0xffffff24))
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(primary_row);

                // 2. Independent Secondary Frosted Capsule (per-tool dynamic options)
                let secondary_capsule: Option<Div> = if has_secondary {
                    let mut sec = div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .px_3()
                        .py_1p5()
                        .rounded(px(10.0))
                        .bg(rgba(0x162230cf))
                        .border_1()
                        .border_color(rgba(0xffffff2e))
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

                    if self.show_more_tools && !hidden_tools.is_empty() {
                        let mut hidden_row = div().flex().items_center().gap_1();
                        for (idx, tool_kind) in hidden_tools.iter().copied().enumerate() {
                            let (icon_name, tip) = tool_meta(tool_kind);
                            let mut btn = Button::new(("ov-htool", idx))
                                .small()
                                .icon(icon_name)
                                .tooltip(tip);
                            btn = if self.tool == tool_kind {
                                btn.primary()
                            } else {
                                btn.ghost()
                            };
                            hidden_row = hidden_row.child(btn.on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.commit_text_editor(window,cx);
                                    this.select_tool(tool_kind, cx);
                                    this.show_more_tools = false;
                                },
                            )));
                        }
                        sec = sec.child(hidden_row);
                        if show_style_bar {
                            sec = sec.child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)));
                        }
                    }

                    if self.show_more_tools {
                        sec = sec.flex_wrap()
                            .child(Button::new("ov-live-pin").small().icon(IconName::Pin)
                                .tooltip("实验：只读可见桌面区域，初始暂停；不跟随窗口")
                                .on_click(cx.listener(|this,_,window,cx|this.action_live_pin(window,cx))))
                            .child(Button::new("ocr-advanced-input").small().icon(IconName::ScanText).tooltip(if self.recognition_input == RecognitionInput::Annotated { "改为识别原图（忽略遮挡）" } else { "改为识别已编辑内容" })
                                .on_click(cx.listener(|this,_,window,cx| {
                                    this.recognition_input = if this.recognition_input == RecognitionInput::Annotated { RecognitionInput::Original } else { RecognitionInput::Annotated };
                                    this.invalidate_async_recognition(); this.text_mode = true;
                                    this.start_ocr(RecognitionPurpose::Background, false, false, window, cx);
                                })))
                            .child(Button::new("ocr-advanced-markdown").small().icon(IconName::FileText).tooltip("复制为 Markdown")
                                .on_click(cx.listener(|this,_,window,cx| this.action_ocr(false,false,true,window,cx))))
                            .child(Button::new("ocr-advanced-review").small().icon(IconName::Check).tooltip("核对识别文字")
                                .on_click(cx.listener(|this,_,window,cx| this.start_local_workflow(window,cx))));
                    }

                    if show_style_bar {
                        // Reusable stroke-width 4-dot control
                        let make_stroke_dots = |cur: f32| {
                            let mut row = div().flex().items_center().gap(px(2.0));
                            for (idx, (sw, dot_px, tip)) in [
                                (2.0f32, 4.5f32, "细 (2px)"),
                                (4.0, 6.5, "中 (4px)"),
                                (6.0, 8.5, "粗 (6px)"),
                                (10.0, 11.0, "特粗 (10px)"),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let active = (cur - sw).abs() < 1.1;
                                row = row.child(
                                    div()
                                        .id(("ov-sw", idx))
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .rounded(px(6.0))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if active { rgba(0x38bdf838) } else { rgba(0x00000000) })
                                        .border_1()
                                        .border_color(if active { rgb(0x38bdf8) } else { rgba(0x00000000) })
                                        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.stroke_width = sw;
                                            this.apply_style_to_selected_ann(|a| a.stroke_width = sw);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .w(px(dot_px))
                                                .h(px(dot_px))
                                                .rounded_full()
                                                .bg(if active { rgb(0x38bdf8) } else { rgb(0xe4e4e7) }),
                                        ),
                                );
                            }
                            row
                        };

                        let make_swatches = |cur_rgba: [u8; 4]| {
                            let mut palette = div().flex().flex_wrap().gap(px(8.0)).w(px(172.0)).p_2()
                                .rounded_md().bg(rgb(0x202328)).border_1().border_color(rgba(0xffffff38)).shadow_md();
                            for (idx, col) in CAPTURE_PALETTE.iter().copied().enumerate() {
                                palette = palette.child(div().id(("ov-col", idx)).size(px(18.0))
                                    .rounded(px(4.0)).cursor_pointer().bg(rgba_to_hsla(col))
                                    .border_2().border_color(if cur_rgba == col { rgb(0x1677ff) } else { rgba(0xffffff38) })
                                    .tooltip(move |w, cx| Tooltip::new(rgba_to_hex(col)).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.color_rgba = col;
                                        this.number_macaron = false;
                                        this.show_color_palette = false;
                                        this.apply_style_to_selected_ann(|a| {
                                            a.color = col; a.fill_color = col;
                                            if let AnnotationShape::StepNumber { text_color, .. } = &mut a.shape {
                                                *text_color = if is_light_color(col) { [24,24,27,255] } else { [255,255,255,255] };
                                            }
                                        });
                                        cx.notify();
                                    })));
                            }
                            div().relative().child(div().id("ov-color-picker").size(px(24.0)).p_1()
                                .rounded(px(5.0)).cursor_pointer()
                                .tooltip(|w,cx| Tooltip::new("标注颜色").build(w,cx))
                                .on_click(cx.listener(|this,_,_,cx| { this.show_color_palette = !this.show_color_palette; cx.notify(); }))
                                .child(div().size_full().rounded(px(3.0)).bg(rgba_to_hsla(cur_rgba)).border_1().border_color(rgba(0xffffff88))))
                                .when(self.show_color_palette, |d| d.child(div().absolute().right_0()
                                    .when(placement.secondary_pos.is_some_and(|(_,sy)| sy + 130.0 > cap_h), |d| d.bottom(px(30.0)))
                                    .when(!placement.secondary_pos.is_some_and(|(_,sy)| sy + 130.0 > cap_h), |d| d.top(px(30.0)))
                                    .child(palette)))
                        };

                        match style_tool {
                            AnnotationTool::Rect
                            | AnnotationTool::Ellipse
                            | AnnotationTool::Diamond => {
                                // Rectangle: roundness, line style, fill, width and one color trigger
                                let next_ls = match self.line_style {
                                    AnnotationStrokeStyle::Solid => AnnotationStrokeStyle::Dashed,
                                    AnnotationStrokeStyle::Dashed => AnnotationStrokeStyle::Dotted,
                                    _ => AnnotationStrokeStyle::Solid,
                                };
                                let ls_tip = match self.line_style {
                                    AnnotationStrokeStyle::Dashed => "虚线（点击切换点线）",
                                    AnnotationStrokeStyle::Dotted => "点线（点击切换实线）",
                                    _ => "实线（点击切换虚线）",
                                };
                                let filled = self.fill_style != AnnotationFillStyle::None;
                                let mut fill_btn = Button::new("ov-fill")
                                    .xsmall()
                                    .icon(IconName::Layers)
                                    .tooltip(if filled { "关闭填充" } else { "开启半透明纯色填充" });
                                fill_btn = if filled { fill_btn.primary() } else { fill_btn.ghost() };

                                let mut round_btn = Button::new("ov-round")
                                    .xsmall()
                                    .icon(IconName::Maximize2)
                                    .tooltip(if self.rect_round { "切换直角矩形" } else { "切换圆角矩形" });
                                round_btn = if self.rect_round { round_btn.primary() } else { round_btn.ghost() };

                                sec = sec
                                    .child(make_stroke_dots(self.stroke_width))
                                    .child(
                                        Button::new("ov-ls")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Minus)
                                            .tooltip(ls_tip)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.line_style = next_ls;
                                                this.apply_style_to_selected_ann(|a| a.line_style = next_ls);
                                                cx.notify();
                                            })),
                                    )
                                    .child(fill_btn.on_click(cx.listener(|this, _, _, cx| {
                                        this.fill_style = if this.fill_style == AnnotationFillStyle::None {
                                            AnnotationFillStyle::Solid
                                        } else {
                                            AnnotationFillStyle::None
                                        };
                                        let fs = this.fill_style;
                                        this.apply_style_to_selected_ann(|a| a.fill_style = fs);
                                        cx.notify();
                                    })))
                                    .when(style_tool == AnnotationTool::Rect, |el| {
                                        el.child(round_btn.on_click(cx.listener(|this, _, _, cx| {
                                            this.rect_round = !this.rect_round;
                                            let r = this.rect_round;
                                            this.apply_style_to_selected_ann(|a| {
                                                if let AnnotationShape::Rect { round, .. } = &mut a.shape {
                                                    *round = r;
                                                }
                                            });
                                            cx.notify();
                                        })))
                                    })
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(make_swatches(self.color_rgba));
                            }
                            AnnotationTool::Arrow | AnnotationTool::Line => {
                                sec = sec
                                    .child(make_stroke_dots(self.stroke_width))
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(make_swatches(self.color_rgba));
                            }
                            AnnotationTool::Mosaic => {
                                let mut effects = div().flex().items_center().gap(px(2.0));
                                for (idx, (eff, ic, tip)) in [
                                    (MosaicEffect::Pixelate, IconName::LayoutGrid, "经典像素化"),
                                    (MosaicEffect::RandomPixelate, IconName::Sparkles, "随机扰动像素化"),
                                    (MosaicEffect::Blur, IconName::EyeOff, "高斯模糊"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let mut b = Button::new(("ov-meff", idx)).xsmall().icon(ic).tooltip(tip);
                                    b = if self.mosaic_effect == eff { b.primary() } else { b.ghost() };
                                    effects = effects.child(b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.mosaic_effect = eff;
                                        this.apply_style_to_selected_ann(|a| {
                                            if let AnnotationShape::Mosaic { effect, .. } = &mut a.shape {
                                                *effect = eff;
                                            }
                                        });
                                        cx.notify();
                                    })));
                                }
                                let cur_str = if self.mosaic_effect == MosaicEffect::Blur {
                                    self.blur_radius
                                } else {
                                    self.mosaic_block
                                };
                                let mut strengths = div().flex().items_center().gap(px(2.0));
                                for (idx, (val, dot_px, tip)) in [
                                    (8u32, 5.0f32, "轻度打码 (8)"),
                                    (12, 7.0, "标准打码 (12)"),
                                    (18, 9.0, "强力打码 (18)"),
                                    (26, 11.0, "极强打码 (26)"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let active = (cur_str as i32 - val as i32).abs() <= 2;
                                    strengths = strengths.child(
                                        div()
                                            .id(("ov-mstr", idx))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if active { rgba(0x38bdf838) } else { rgba(0x00000000) })
                                            .border_1()
                                            .border_color(if active { rgb(0x38bdf8) } else { rgba(0x00000000) })
                                            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.mosaic_effect == MosaicEffect::Blur {
                                                    this.blur_radius = val;
                                                } else {
                                                    this.mosaic_block = val;
                                                }
                                                let eff = this.mosaic_effect;
                                                this.apply_style_to_selected_ann(|a| {
                                                    if let AnnotationShape::Mosaic {
                                                        block,
                                                        blur_radius,
                                                        ..
                                                    } = &mut a.shape
                                                    {
                                                        if eff == MosaicEffect::Blur {
                                                            *blur_radius = val;
                                                        } else {
                                                            *block = val;
                                                        }
                                                    }
                                                });
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(dot_px))
                                                    .h(px(dot_px))
                                                    .rounded_full()
                                                    .bg(if active { rgb(0x38bdf8) } else { rgb(0xe4e4e7) }),
                                            ),
                                    );
                                }
                                sec = sec
                                    .child(effects)
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(strengths);
                            }
                            AnnotationTool::StepNumber => {
                                let mut apps = div().flex().items_center().gap(px(2.0));
                                for (idx, (ap, ic, tip)) in [
                                    (NumberAppearance::Flat, IconName::Circle, "平面风格"),
                                    (NumberAppearance::Raised, IconName::Layers, "立体阴影风格"),
                                    (NumberAppearance::Pixel, IconName::Square, "像素方块风格"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let mut b = Button::new(("ov-nap", idx)).xsmall().icon(ic).tooltip(tip);
                                    b = if self.number_appearance == ap { b.primary() } else { b.ghost() };
                                    apps = apps.child(b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.number_appearance = ap;
                                        this.apply_style_to_selected_ann(|a| {
                                            if let AnnotationShape::StepNumber { appearance, .. } =
                                                &mut a.shape
                                            {
                                                *appearance = ap;
                                            }
                                        });
                                        cx.notify();
                                    })));
                                }
                                let mut mac_btn = Button::new("ov-nmac")
                                    .xsmall()
                                    .icon(IconName::Sparkles)
                                    .tooltip("马卡龙自动轮换配色");
                                mac_btn = if self.number_macaron { mac_btn.primary() } else { mac_btn.ghost() };

                                let mut sizes = div().flex().items_center().gap(px(2.0));
                                for (idx, (sz, dot_px, tip)) in [
                                    (22.0f32, 6.0f32, "小号序号"),
                                    (28.0, 8.5, "中号序号"),
                                    (36.0, 11.0, "大号序号"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let active = (self.number_size - sz).abs() < 3.0;
                                    sizes = sizes.child(
                                        div()
                                            .id(("ov-nsz", idx))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if active { rgba(0x38bdf838) } else { rgba(0x00000000) })
                                            .border_1()
                                            .border_color(if active { rgb(0x38bdf8) } else { rgba(0x00000000) })
                                            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.number_size = sz;
                                                this.apply_style_to_selected_ann(|a| {
                                                    if let AnnotationShape::StepNumber { size, .. } =
                                                        &mut a.shape
                                                    {
                                                        *size = sz;
                                                    }
                                                });
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(dot_px))
                                                    .h(px(dot_px))
                                                    .rounded_full()
                                                    .bg(if active { rgb(0x38bdf8) } else { rgb(0xe4e4e7) }),
                                            ),
                                    );
                                }
                                sec = sec
                                    .child(apps)
                                    .child(mac_btn.on_click(cx.listener(|this, _, _, cx| {
                                        this.number_macaron = !this.number_macaron;
                                        this.persist_current_tool_style();
                                        cx.notify();
                                    })))
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(sizes)
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(make_swatches(self.color_rgba));
                            }
                            AnnotationTool::Text => {
                                let mut sizes = div().flex().items_center().gap(px(2.0));
                                for (idx, (fs, dot_px, tip)) in [
                                    (16.0f32, 5.0f32, "小字号 (16px)"),
                                    (22.0, 7.0, "标准字号 (22px)"),
                                    (28.0, 9.0, "大字号 (28px)"),
                                    (36.0, 11.0, "特大字号 (36px)"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let active = (self.text_font_size - fs).abs() < 3.0;
                                    sizes = sizes.child(
                                        div()
                                            .id(("ov-tfs", idx))
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(6.0))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if active { rgba(0x38bdf838) } else { rgba(0x00000000) })
                                            .border_1()
                                            .border_color(if active { rgb(0x38bdf8) } else { rgba(0x00000000) })
                                            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.text_font_size = fs;
                                                this.apply_style_to_selected_ann(|a| {
                                                    if let AnnotationShape::Text { font_size, .. } =
                                                        &mut a.shape
                                                    {
                                                        *font_size = fs;
                                                    }
                                                });
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(dot_px))
                                                    .h(px(dot_px))
                                                    .rounded_full()
                                                    .bg(if active { rgb(0x38bdf8) } else { rgb(0xe4e4e7) }),
                                            ),
                                    );
                                }
                                let mut bold_btn = Button::new("ov-tbold")
                                    .xsmall()
                                    .icon(IconName::Type)
                                    .tooltip(if self.text_bold { "取消加粗" } else { "加粗文字" });
                                bold_btn = if self.text_bold { bold_btn.primary() } else { bold_btn.ghost() };

                                let mut bg_btn = Button::new("ov-tbg")
                                    .xsmall()
                                    .icon(IconName::Captions)
                                    .tooltip(if self.text_backdrop { "关闭文字底色胶囊" } else { "开启文字底色胶囊" });
                                bg_btn = if self.text_backdrop { bg_btn.primary() } else { bg_btn.ghost() };

                                sec = sec
                                    .child(Button::new("ov-text-font").xsmall().ghost().icon(IconName::Type)
                                        .tooltip(format!("字体：{}；点击切换", active_text_font))
                                        .on_click(cx.listener(move |this,_,_,cx| { this.text_font_override = None;
                                            this.text_font_idx = (this.text_font_idx + 1) % fav_fonts_len;
                                            let font = this.active_font_family();
                                            this.apply_style_to_selected_ann(|a| { if let AnnotationShape::Text { font_family, .. } = &mut a.shape { *font_family = font; } });
                                            cx.notify(); })))
                                    .child(sizes)
                                    .child(bold_btn.on_click(cx.listener(|this, _, _, cx| {
                                        this.text_bold = !this.text_bold;
                                        let b = this.text_bold;
                                        this.apply_style_to_selected_ann(|a| {
                                            if let AnnotationShape::Text { bold, .. } = &mut a.shape {
                                                *bold = b;
                                            }
                                        });
                                        cx.notify();
                                    })))
                                    .child(bg_btn.on_click(cx.listener(|this, _, _, cx| {
                                        this.text_backdrop = !this.text_backdrop;
                                        let bg = this.text_backdrop;
                                        this.apply_style_to_selected_ann(|a| {
                                            if let AnnotationShape::Text { backdrop, .. } = &mut a.shape {
                                                *backdrop = bg;
                                            }
                                        });
                                        cx.notify();
                                    })))
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(make_swatches(self.color_rgba));
                            }
                            _ => {
                                // Pen / Highlighter
                                let next_op = if self.opacity > 0.85 {
                                    0.35
                                } else if self.opacity > 0.55 {
                                    1.0
                                } else {
                                    0.70
                                };
                                sec = sec
                                    .child(make_stroke_dots(self.stroke_width))
                                    .child(
                                        Button::new("ov-op")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Eye)
                                            .tooltip(format!(
                                                "不透明度 {:.0}%（点击或 Ctrl+滚轮切换）",
                                                self.opacity * 100.0
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.opacity = next_op;
                                                this.apply_style_to_selected_ann(|a| a.opacity = next_op);
                                                cx.notify();
                                            })),
                                    )
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    .child(make_swatches(self.color_rgba));
                            }
                        }
                    }

                    Some(sec)
                } else {
                    None
                };

                // V4 A05: Mount primary & secondary capsules independently at their computed coordinates
                // with real layout measurement canvases so widths/heights stay exact across font/option changes
                let primary_positioned = div()
                    .absolute()
                    .left(px(placement.primary_pos.0))
                    .top(px(placement.primary_pos.1))
                    .child(
                        primary_capsule.relative().child(
                            canvas(
                                move |bounds, _, _| {
                                    let mw = f32::from(bounds.size.width);
                                    let mh = f32::from(bounds.size.height);
                                    if mw > 40.0 && mh > 20.0 {
                                        p_measure_cell.set((mw, mh));
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                    );
                let secondary_positioned =
                    secondary_capsule.zip(placement.secondary_pos).map(|(sec, (sx, sy))| {
                        div()
                            .absolute()
                            .left(px(sx))
                            .top(px(sy))
                            .child(
                                sec.relative().child(
                                    canvas(
                                        move |bounds, _, _| {
                                            let mw = f32::from(bounds.size.width);
                                            let mh = f32::from(bounds.size.height);
                                            if mw > 40.0 && mh > 20.0 {
                                                s_measure_cell.set((mw, mh));
                                            }
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                            )
                    });
                (primary_positioned, secondary_positioned)
            });

        let color_for_key = color_label.clone();
        let show_top_notice = !self.ocr_status.is_empty() || (show_hints && sel.is_none());

        div()
            .id("screenshot-editor-root")
            .track_focus(&self.canvas_focus)
            .relative()
            .size_full()
            .cursor(overlay_cursor)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.text_editor_pos.is_none() { return; }
                let composing = this.text_input.read(cx).is_composing();
                if submits_canvas_text(&ev.keystroke.key, ev.keystroke.modifiers.shift,
                    ev.keystroke.modifiers.alt, composing) {
                    this.commit_text_editor(window, cx);
                    window.prevent_default(); cx.stop_propagation();
                } else if !composing && ev.keystroke.key.as_str() == "escape" {
                    this.text_editor_pos = None; this.editing_text_id = None;
                    this.canvas_focus.focus(window,cx); cx.notify();
                    window.prevent_default(); cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if this.output_busy || this.pending_history.is_some() || this.pointer_gesture_active() { return; }
                if this.text_editor_pos.is_some() {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let dir = if dy > 0.0 { 1.0_f32 } else { -1.0_f32 };
                if ev.modifiers.control {
                    this.opacity = (this.opacity + dir * 0.1).clamp(0.15, 1.0);
                    let op = this.opacity;
                    this.apply_style_to_selected_ann(|a| a.opacity = op);
                    this.ocr_status = format!("不透明度：{:.0}%", op * 100.0);
                    cx.notify();
                    return;
                }
                let eff_tool = this.effective_style_tool();
                match eff_tool {
                    AnnotationTool::Text => {
                        this.text_font_size = (this.text_font_size + dir * 2.0).clamp(12.0, 72.0);
                        let fs = this.text_font_size;
                        this.apply_style_to_selected_ann(|a| {
                            if let AnnotationShape::Text { font_size, .. } = &mut a.shape {
                                *font_size = fs;
                            }
                        });
                        this.ocr_status = format!("文字字号：{fs:.0} px");
                    }
                    AnnotationTool::StepNumber => {
                        this.number_size = (this.number_size + dir * 2.0).clamp(18.0, 56.0);
                        let sz = this.number_size;
                        this.apply_style_to_selected_ann(|a| {
                            if let AnnotationShape::StepNumber { size, .. } = &mut a.shape {
                                *size = sz;
                            }
                        });
                        this.ocr_status = format!("序号大小：{sz:.0} px");
                    }
                    AnnotationTool::Mosaic => {
                        if this.mosaic_effect == MosaicEffect::Blur {
                            this.blur_radius =
                                (this.blur_radius as i32 + dir as i32 * 2).clamp(4, 32) as u32;
                            let br = this.blur_radius;
                            this.apply_style_to_selected_ann(|a| {
                                if let AnnotationShape::Mosaic { blur_radius, .. } = &mut a.shape {
                                    *blur_radius = br;
                                }
                            });
                            this.ocr_status = format!("模糊强度：{br}");
                        } else {
                            this.mosaic_block =
                                (this.mosaic_block as i32 + dir as i32 * 2).clamp(6, 32) as u32;
                            let mb = this.mosaic_block;
                            this.apply_style_to_selected_ann(|a| {
                                if let AnnotationShape::Mosaic { block, .. } = &mut a.shape {
                                    *block = mb;
                                }
                            });
                            this.ocr_status = format!("马赛克颗粒：{mb} px");
                        }
                    }
                    AnnotationTool::Select | AnnotationTool::Eraser | AnnotationTool::Picker => {}
                    _ => {
                        this.stroke_width = (this.stroke_width + dir).clamp(1.0, 32.0);
                        let sw = this.stroke_width;
                        this.apply_style_to_selected_ann(|a| a.stroke_width = sw);
                        this.ocr_status = format!("线宽：{sw:.0} px");
                    }
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if TextSelection::has_selection(window,cx) && this.text_editor_pos.is_none() {
                    if ev.keystroke.key.as_str() == "c" && ev.keystroke.modifiers.control
                        && !ev.keystroke.modifiers.shift && !ev.keystroke.modifiers.alt {
                        let text = TextSelection::selected_text(window,cx);
                        if text.is_empty() {
                            this.ocr_status = "请先拖动选中文字，再复制".into();
                            window.prevent_default(); cx.stop_propagation(); cx.notify(); return;
                        }
                        let delivery = this.ctx.clipboard.deliver_ocr_text(&this.ctx.db, &this.ctx.events, &text);
                        this.ocr_copy_status = delivery.message();
                        if !delivery.complete() { this.ocr_status = this.ocr_copy_status.clone(); }
                        window.prevent_default(); cx.stop_propagation(); cx.notify(); return;
                    }
                    if ev.keystroke.key.as_str() == "escape" { TextSelection::clear(window,cx); cx.notify(); return; }
                }
                if this.text_mode && ev.keystroke.key.as_str() == "escape" && this.workflow.is_none() {
                    this.text_mode = false; this.show_translation_overlay = false;
                    this.canvas_focus.focus(window, cx); cx.notify(); return;
                }
                if this.text_mode && this.result_text.read(cx).focus_handle(cx).is_focused(window) { return; }
                if this.workflow.is_some(){
                    if ev.keystroke.key.as_str()=="escape" && !this.workflow_text.read(cx).is_composing(){
                        let cancelled=this.workflow.as_ref().is_some_and(|flow|flow.step==dock_mapper_core::local_workflow::Step::Cancelled);
                        if cancelled{this.close_overlay(window,cx);}else{this.ocr_owner=None;this.translation_owner=None;this.ocr_generation=this.ocr_generation.wrapping_add(1);this.ocr_running=false;if let Some(flow)=&mut this.workflow{flow.cancel();}this.ocr_status="本地流程已取消，原文保留；再次Esc退出截图".into();cx.notify();}
                    }
                    return;
                }
                if this.text_editor_pos.is_some() {
                    // The input owns ordinary text keys; commit/cancel is handled in capture phase.
                    return;
                }
                if this.output_busy || this.pending_history.is_some() {
                    match ev.keystroke.key.as_str() {
                        "escape" => this.handle_layered_cancel(window, cx),
                        "enter" if this.pending_copy_path.is_some() => this.action_save_and_copy_path(window,cx),
                        "enter" if this.pending_history.is_some() => this.close_overlay(window, cx),
                        _ => {}
                    }
                    return;
                }
                if this.pointer_gesture_active() && !matches!(ev.keystroke.key.as_str(), "escape" | "space") { return; }
                // V4 S06: Do not steal keyboard events while editing size/custom-ratio inputs
                if this.show_size_popover {
                    if this.size_w_input.read(cx).is_composing() || this.size_h_input.read(cx).is_composing()
                        || this.custom_ratio_input.read(cx).is_composing() { return; }
                    if ev.keystroke.key.as_str() == "escape" {
                        this.show_size_popover = false;
                        this.size_input_err = None;
                        cx.notify();
                    }
                    return;
                }
                if this.show_more_tools {
                    if ev.keystroke.key.as_str() == "escape" { this.show_more_tools=false;cx.notify(); }
                    return;
                }
                let ctrl = ev.keystroke.modifiers.control;
                let shift = ev.keystroke.modifiers.shift;
                let alt = ev.keystroke.modifiers.alt;
                // A06: When Picker pixel is locked, arrow keys nudge exact 1 physical pixel
                if let Some((mut px_x, mut px_y)) = this.locked_picker_phys {
                    let max_x = this.capture.image_width.saturating_sub(1) as i32;
                    let max_y = this.capture.image_height.saturating_sub(1) as i32;
                    match ev.keystroke.key.as_str() {
                        "left" => {
                            px_x = (px_x - 1).max(0);
                            this.locked_picker_phys = Some((px_x, px_y));
                            cx.notify();
                            return;
                        }
                        "right" => {
                            px_x = (px_x + 1).min(max_x);
                            this.locked_picker_phys = Some((px_x, px_y));
                            cx.notify();
                            return;
                        }
                        "up" => {
                            px_y = (px_y - 1).max(0);
                            this.locked_picker_phys = Some((px_x, px_y));
                            cx.notify();
                            return;
                        }
                        "down" => {
                            px_y = (px_y + 1).min(max_y);
                            this.locked_picker_phys = Some((px_x, px_y));
                            cx.notify();
                            return;
                        }
                        _ => {}
                    }
                }
                let px_step = 1.0 / scale;
                match ev.keystroke.key.as_str() {
                    "escape" => this.handle_layered_cancel(window, cx),
                    "enter" => {
                        if this.pending_copy_path.is_some() || this.capture.mode == CaptureMode::SavePath {
                            this.action_save_and_copy_path(window, cx);
                        } else {
                            this.action_copy(window, cx);
                        }
                    }
                    "space" => {
                        if this.show_translation_overlay {
                            this.peeking_original = true;
                        } else {
                            this.space_pan_active = true;
                        }
                        cx.notify();
                    }
                    "delete" | "backspace" => {
                        if let Some(id) = this.selected_ann_id.take() {
                            let (start, _, renumber) = this.number_experience();
                            this.annotations.remove_by_id(id, renumber, start);
                            cx.notify();
                        }
                    }
                    "d" if ctrl => {
                        // E3-03: Duplicate selected annotation in a single undo checkpoint
                        if let Some(id) = this.selected_ann_id {
                            let new_ids = this.annotations.duplicate_ids(&[id], 12.0, 12.0);
                            if let Some(&nid) = new_ids.first() {
                                this.selected_ann_id = Some(nid);
                                this.ocr_status = "已复制选中标注（Ctrl+Z 可撤销）".into();
                                cx.notify();
                            }
                        }
                    }
                    "]" => {
                        // E3-03: Bring selected annotation to front
                        if let Some(id) = this.selected_ann_id {
                            if this.annotations.reorder_to_front(&[id]) {
                                this.ocr_status = "已置顶选中标注".into();
                                cx.notify();
                            }
                        }
                    }
                    "[" => {
                        // E3-03: Send selected annotation to back
                        if let Some(id) = this.selected_ann_id {
                            if this.annotations.reorder_to_back(&[id]) {
                                this.ocr_status = "已置底选中标注".into();
                                cx.notify();
                            }
                        }
                    }
                    "left" | "right" | "up" | "down" => {
                        if let Some(s) = this.selection {
                            let (mut l, mut t, mut r, mut b) = s.normalized();
                            match (ev.keystroke.key.as_str(), shift, ctrl) {
                                ("left", false, false) => {
                                    let dx = l.min(px_step);
                                    l -= dx;
                                    r -= dx;
                                }
                                ("right", false, false) => {
                                    let dx = (cap_w - r).min(px_step);
                                    l += dx;
                                    r += dx;
                                }
                                ("up", false, false) => {
                                    let dy = t.min(px_step);
                                    t -= dy;
                                    b -= dy;
                                }
                                ("down", false, false) => {
                                    let dy = (cap_h - b).min(px_step);
                                    t += dy;
                                    b += dy;
                                }
                                ("left", true, false) => r = (r - px_step).max(l + 8.0),
                                ("right", true, false) => l = (l + px_step).min(r - 8.0),
                                ("up", true, false) => b = (b - px_step).max(t + 8.0),
                                ("down", true, false) => t = (t + px_step).min(b - 8.0),
                                ("left", false, true) => l = (l - px_step).max(0.0),
                                ("right", false, true) => r = (r + px_step).min(cap_w),
                                ("up", false, true) => t = (t - px_step).max(0.0),
                                ("down", false, true) => b = (b + px_step).min(cap_h),
                                _ => {}
                            }
                            this.set_selection(Some(SelectionRect { x0: l, y0: t, x1: r, y1: b }));
                            cx.notify();
                        }
                    }
                    "s" if ctrl && !shift => this.action_save(window, cx),
                    "t" if ctrl && !shift => this.action_pin(window, cx),
                    "c" if ctrl && !shift && this.text_mode => {
                        if let Some(text) = this.ocr_result_text.as_ref() {
                            this.ocr_copy_status = this.ctx.clipboard.deliver_ocr_text(&this.ctx.db, &this.ctx.events, text).message();
                            cx.notify();
                        }
                    }
                    "c" if ctrl && !shift => {
                        // V4 K02: If an annotation is selected, Ctrl+C duplicates it; otherwise copy screenshot image
                        if let Some(id) = this.selected_ann_id {
                            let new_ids = this.annotations.duplicate_ids(&[id], 12.0, 12.0);
                            if let Some(&nid) = new_ids.first() {
                                this.selected_ann_id = Some(nid);
                                this.ocr_status = "已复制选中标注对象".into();
                                cx.notify();
                            }
                        } else {
                            this.action_copy(window, cx);
                        }
                    }
                    "z" if ctrl && shift => {
                        if this.annotations.redo() {
                            this.selected_ann_id = None;
                            cx.notify();
                        }
                    }
                    "z" if ctrl => {
                        if this.annotations.undo() {
                            this.selected_ann_id = None;
                            cx.notify();
                        }
                    }
                    "y" if ctrl => {
                        if this.annotations.redo() {
                            this.selected_ann_id = None;
                            cx.notify();
                        }
                    }
                    "c" if shift && !ctrl && !alt => {
                        // V4 K02: In translation overlay mode Shift+C copies original OCR text; otherwise starts OCR
                        if this.show_translation_overlay {
                            if let Some(ref orig_txt) = this.ocr_result_text {
                                this.ocr_copy_status=this.ctx.clipboard.deliver_ocr_text(&this.ctx.db,&this.ctx.events,orig_txt).message();
                                cx.notify();
                                return;
                            }
                        }
                        this.action_ocr(false, false, false, window, cx);
                    }
                    "c" if !ctrl && !alt => {
                        // V4 K02 / K04: Translation overlay copies translated text; otherwise copies color with real clipboard verification
                        if this.show_translation_overlay {
                            if let Some(ref tr_txt) = this.translated_text {
                                this.ocr_copy_status=this.ctx.clipboard.deliver_ocr_text(&this.ctx.db,&this.ctx.events,tr_txt).message();
                                cx.notify();
                                return;
                            }
                        }
                        match arboard::Clipboard::new()
                            .map_err(|e| e.to_string())
                            .and_then(|mut cb| cb.set_text(color_for_key.clone()).map_err(|e| e.to_string()))
                        {
                            Ok(()) => this.ocr_status = format!("已复制颜色：{color_for_key}"),
                            Err(e) => this.ocr_status = format!("复制颜色失败：{e}"),
                        }
                        cx.notify();
                    }
                    // V4 K03: Digit & Shift+Digit quick tool switching
                    "1" | "!" if !ctrl && !alt => this.select_tool(AnnotationTool::Rect, cx),
                    "3" | "#" if !ctrl && !alt => this.select_tool(AnnotationTool::Arrow, cx),
                    "4" | "$" if !ctrl && !alt => this.select_tool(AnnotationTool::Pen, cx),
                    "5" | "%" if !ctrl && !alt => this.select_tool(AnnotationTool::Highlighter, cx),
                    "6" | "^" if !ctrl && !alt => this.select_tool(AnnotationTool::Mosaic, cx),
                    "7" | "&" if !ctrl && !alt => this.select_tool(AnnotationTool::Text, cx),
                    "8" | "*" if !ctrl && !alt => this.select_tool(AnnotationTool::StepNumber, cx),
                    "9" | "(" if !ctrl && !alt => this.select_tool(AnnotationTool::Eraser, cx),
                    // Single-key tool switching (v1 parity)
                    "v" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Select, cx),
                    "r" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Rect, cx),
                    "a" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Arrow, cx),
                    "p" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Pen, cx),
                    "h" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Highlighter, cx),
                    "m" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Mosaic, cx),
                    "t" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Text, cx),
                    "n" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::StepNumber, cx),
                    "e" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Eraser, cx),
                    _ => {}
                }
            }))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| {
                if ev.keystroke.key.as_str() == "space" {
                    this.peeking_original = false;
                    this.space_pan_active = false;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.handle_layered_cancel(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    let x = f32::from(ev.position.x);
                    let y = f32::from(ev.position.y);
                    if this.output_busy || this.pending_history.is_some() { return; }
                    let object_hit = hit_test_annotation(this.annotations.items(), x, y, 8.0).is_some();
                    let edge_hit = this.selection.is_some_and(|s| {
                        let (l,t,r,b) = s.normalized();
                        hit_test_selection_handle(l,t,r,b,x,y,8.0).is_some_and(|h| h != SelectionHandle::Move)
                    });
                    if yields_to_ocr(this.tool, this.space_pan_active, object_hit, edge_hit)
                        && TextSelection::is_selectable_at(ev.position, window, cx) { return; }
                    // The global selection layer must not also claim an object/selection drag.
                    GlobalState::suppress_text_selection(cx);
                    this.cancel_pointer_gesture();
                    this.show_color_palette = false;
                    this.canvas_focus.focus(window,cx);
                    this.cursor_pos = (x, y);
                    this.show_size_popover = false;

                    if this.text_editor_pos.is_some() {
                        this.commit_text_editor(window, cx);
                    }

                    // Space-hold temporary selection pan in any tool
                    if this.space_pan_active {
                        if let Some(s) = this.selection {
                            this.selection_gesture.begin(this.selection);
                            this.sel_drag = Some(SelectionDrag {
                                handle: SelectionHandle::Move,
                                orig: s.normalized(),
                                start_x: x,
                                start_y: y,
                                started: false,
                            });
                            cx.notify();
                            return;
                        }
                    }

                    // A06: Picker tool locks exact physical pixel on click and keeps it locked on move
                    if this.tool == AnnotationTool::Picker && this.selection.is_some() {
                        let px_x = (x * scale)
                            .round()
                            .clamp(0.0, this.capture.image_width.saturating_sub(1) as f32)
                            as i32;
                        let px_y = (y * scale)
                            .round()
                            .clamp(0.0, this.capture.image_height.saturating_sub(1) as f32)
                            as i32;
                        this.locked_picker_phys = Some((px_x, px_y));
                        let rgb_v = this.sample_rgb_phys(px_x, px_y);
                        let formatted =
                            format_pixel_color(rgb_v.0, rgb_v.1, rgb_v.2, this.picker_format);
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(formatted.clone());
                        }
                        this.ocr_status = format!("已锁点 ({px_x}, {px_y}) 并复制：{formatted}（方向键 1px 微调，Esc 解锁）");
                        cx.notify();
                        return;
                    }

                    // Eraser tool: click or drag-sweep deletes hit annotations
                    if this.tool == AnnotationTool::Eraser && this.selection.is_some() {
                        this.annotations.begin_edit();
                        this.erasing_drag = true;
                        if let Some(hit_id) = hit_test_annotation(this.annotations.items(), x, y, 8.0) {
                            let (start, _, renumber) = this.number_experience();
                            this.annotations.remove_by_id(hit_id, renumber, start);
                            this.eraser_hover_id = None;
                        }
                        cx.notify();
                        return;
                    }

                    if this.selection.is_none() {
                        // V4 S01: Snapshot hovered candidate at press; only switch to manual drag after > 3 logical px
                        this.selection_gesture.begin(this.selection);
                        this.pending_first_pick = Some(PendingFirstPick {
                            start_x: x,
                            start_y: y,
                            candidate: this.hovered_candidate,
                        });
                        this.selecting = false;
                    } else if this.tool == AnnotationTool::Select || (this.tool == AnnotationTool::Text && hit_test_annotation(this.annotations.items(), x, y, 8.0).and_then(|id| this.annotations.get(id)).is_some_and(|a| matches!(a.shape, AnnotationShape::Text { .. }))) {
                        // 1. Check handles of currently selected annotation
                        if let Some(sel_id) = this.selected_ann_id {
                            if let Some(orig) = this.annotations.get(sel_id).cloned() {
                                let (al, at, ar, ab) = annotation_bounds(&orig);
                                if let Some(h) = hit_test_selection_handle(
                                    al - 4.0,
                                    at - 4.0,
                                    ar + 4.0,
                                    ab + 4.0,
                                    x,
                                    y,
                                    8.0,
                                ) {
                                    // Double-click existing Text annotation re-opens inline editor
                                    if ev.click_count >= 2 {
                                        if let AnnotationShape::Text {
                                            x: tx,
                                            y: ty,
                                            ref content,
                                            ..
                                        } = orig.shape
                                        {
                                            let init_text = content.clone();
                                            this.editing_text_id = Some(sel_id);
                                            this.text_editor_pos = Some((tx, ty));
                                            this.text_input.update(cx, |s, cx| {
                                                s.set_value(init_text, window, cx);
                                                s.focus(window, cx);
                                            });
                                            cx.notify();
                                            return;
                                        }
                                    }
                                    this.annotations.begin_edit();
                                    this.ann_drag = Some(AnnotationDrag {
                                        id: sel_id,
                                        handle: h,
                                        orig,
                                        start_x: x,
                                        start_y: y,
                                        moved: false,
                                    });
                                    cx.notify();
                                    return;
                                }
                            }
                        }

                        // 2. Check hitting any annotation object
                        if let Some(hit_id) = hit_test_annotation(this.annotations.items(), x, y, 8.0) {
                            this.selected_ann_id = Some(hit_id);
                            this.sync_controls_from_selected_ann();
                            if let Some(orig) = this.annotations.get(hit_id).cloned() {
                                if ev.click_count >= 2 {
                                    if let AnnotationShape::Text {
                                        x: tx,
                                        y: ty,
                                        ref content,
                                        ..
                                    } = orig.shape
                                    {
                                        let init_text = content.clone();
                                        this.editing_text_id = Some(hit_id);
                                        this.text_editor_pos = Some((tx, ty));
                                        this.text_input.update(cx, |s, cx| {
                                            s.set_value(init_text, window, cx);
                                            s.focus(window, cx);
                                        });
                                        cx.notify();
                                        return;
                                    }
                                }
                                this.annotations.begin_edit();
                                    this.ann_drag = Some(AnnotationDrag {
                                    id: hit_id,
                                    handle: SelectionHandle::Move,
                                    orig,
                                    start_x: x,
                                    start_y: y,
                                    moved: false,
                                });
                            }
                            cx.notify();
                            return;
                        }

                        // 3. V4 S04: Double-click empty area inside selection copies (suppressed for 650ms after drag)
                        this.selected_ann_id = None;
                        let suppress_dbl = this
                            .last_drag_commit_at
                            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(650));
                        if ev.click_count >= 2 && !suppress_dbl {
                            if let Some(s) = this.selection {
                                let (l, t, r, b) = s.normalized();
                                if x >= l && x <= r && y >= t && y <= b {
                                    this.action_copy(window, cx);
                                    return;
                                }
                            }
                        }

                        // 4. V4 S02/S03: Drag selection handles (corners-only when aspect locked) / interior move / re-select
                        if let Some(s) = this.selection {
                            let norm = s.normalized();
                            let corners_only = this
                                .custom_aspect_ratio
                                .or_else(|| this.aspect_preset.ratio())
                                .is_some();
                            if let Some(handle) = hit_test_selection_handle_with_mode(
                                norm.0,
                                norm.1,
                                norm.2,
                                norm.3,
                                x,
                                y,
                                8.0,
                                corners_only,
                            ) {
                                this.selection_gesture.begin(this.selection);
                            this.sel_drag = Some(SelectionDrag {
                                    handle,
                                    orig: norm,
                                    start_x: x,
                                    start_y: y,
                                    started: false,
                                });
                            } else {
                                this.selection_gesture.begin(this.selection);
                        this.pending_first_pick = Some(PendingFirstPick {
                                    start_x: x,
                                    start_y: y,
                                    candidate: None,
                                });
                            }
                        }
                    } else if this.tool == AnnotationTool::StepNumber {
                        let (start, fmt, _) = this.number_experience();
                        let num = this.annotations.next_step_number(start);
                        let badge_col = if this.number_macaron {
                            MACARON_PALETTE[(num as usize).saturating_sub(1) % MACARON_PALETTE.len()]
                        } else {
                            this.color_rgba
                        };
                        let text_col = if is_light_color(badge_col) {
                            [24, 24, 27, 255]
                        } else {
                            [255, 255, 255, 255]
                        };
                        let mut ann = Annotation::new(
                            0,
                            AnnotationShape::StepNumber {
                                x,
                                y,
                                number: num,
                                size: this.number_size,
                                appearance: this.number_appearance,
                                format: fmt,
                                text_color: text_col,
                                outline: true,
                            },
                            badge_col,
                            this.stroke_width,
                        );
                        ann.opacity = this.opacity;
                        this.annotations.push(ann);
                    } else if this.tool == AnnotationTool::Text {
                        this.editing_text_id = None;
                        this.selected_ann_id = None;
                        this.text_editor_pos = Some((x, y));
                        this.text_input.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                            s.focus(window, cx);
                        });
                    } else {
                        this.active_shape = Some(match this.tool {
                            AnnotationTool::Rect => AnnotationShape::Rect {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                                round: this.rect_round,
                            },
                            AnnotationTool::Ellipse => AnnotationShape::Ellipse {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                            },
                            AnnotationTool::Diamond => AnnotationShape::Diamond {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                            },
                            AnnotationTool::Line => AnnotationShape::Line {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                            },
                            AnnotationTool::Arrow => AnnotationShape::Arrow {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                                arrow_type: AnnotationArrowType::Sharp,
                                start_head: AnnotationArrowhead::None,
                                end_head: AnnotationArrowhead::Arrow,
                            },
                            AnnotationTool::Pen => AnnotationShape::Pen {
                                points: vec![(x, y)],
                            },
                            AnnotationTool::Highlighter => AnnotationShape::Highlighter {
                                points: vec![(x, y)],
                            },
                            AnnotationTool::Mosaic => AnnotationShape::Mosaic {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                                effect: this.mosaic_effect,
                                block: this.mosaic_block,
                                blur_radius: this.blur_radius,
                            },
                            _ => AnnotationShape::Rect {
                                x0: x,
                                y0: y,
                                x1: x,
                                y1: y,
                                round: false,
                            },
                        });
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if this.output_busy || this.pending_history.is_some() { return; }
                if this.pointer_gesture_active() && ev.pressed_button != Some(MouseButton::Left) {
                    this.cancel_pointer_gesture();
                } else { this.preview_pointer(f32::from(ev.position.x), f32::from(ev.position.y)); }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                this.finish_pointer(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.cancel_pointer_gesture() { cx.notify(); }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(img(self.bg_image.clone()).size_full()),
            )
            .child(live_overlays)
            .child(div().absolute().inset_0().child(overlay_canvas))
            .when_some(mag_info_el, |this, el| this.child(el))
            .when_some(size_badge_el, |this, el| this.child(el))
            .when_some(sel.filter(|_| !self.selecting && self.workflow.is_none()), |d, s| {
                let (_, t, r, b) = s.normalized();
                let top = if t >= 38.0 { t - 36.0 } else { (t + 8.0).min((b - 28.0).max(t)) };
                let tip = if self.ocr_running { "正在离线识别文字；点击查看".to_string() }
                    else if self.ocr_result_text.is_some() { "文字已识别，可直接拖动选字；点击查看全文".to_string() }
                    else if !self.background_ocr_status.is_empty() { format!("{}；点击重试", self.background_ocr_status) }
                    else { "离线识别文字".into() };
                d.child(div().absolute().left(px((r - 32.0).clamp(4.0,(cap_w - 36.0).max(4.0)))).top(px(top))
                    .rounded_md().bg(rgba(0x202328eb))
                    .on_mouse_down(MouseButton::Left, |_,_,cx|cx.stop_propagation())
                    .child(Button::new("ov-selection-ocr").small().ghost()
                        .icon(if self.ocr_running { IconName::Ellipsis }
                            else if self.ocr_result_text.is_some() { IconName::Check }
                            else if !self.background_ocr_status.is_empty() { IconName::X }
                            else { IconName::ScanText })
                        .when(self.ocr_running, |b| b.primary()).tooltip(tip)
                        .on_click(cx.listener(|this,_,window,cx|this.open_text_mode(window,cx)))))
            })
            .when(self.text_mode && self.ocr_result_text.is_none(), |d| d.child(
                div().absolute().right(px(12.)).top(px(54.)).p_2().rounded_md()
                    .bg(rgba(0x121a24ee)).text_color(rgb(0xffffff)).text_sm()
                    .on_mouse_down(MouseButton::Left, |_,_,cx| cx.stop_propagation())
                    .child(if self.background_ocr_status.is_empty() { self.ocr_status.clone() } else { self.background_ocr_status.clone() })
                    .child(Button::new("ocr-mode-retry").small()
                        .icon(if self.ocr_running { IconName::X } else { IconName::ScanText })
                        .tooltip(if self.ocr_running { "取消识别" } else { "重试识别" })
                        .on_click(cx.listener(|this,_,window,cx| {
                            if this.ocr_running {
                                this.ocr_owner = None; this.ocr_generation = this.ocr_generation.wrapping_add(1);
                                this.ocr_running = false; this.background_ocr_status = "识别已取消；可重试".into(); cx.notify();
                            } else { this.start_ocr(RecognitionPurpose::Background, false, false, window, cx); }
                        })))
            ))
            .when(self.pending_history.is_some(), |d| d.child(
                div().absolute().left(px(12.0)).top(px(54.0)).flex().gap_2()
                    .on_mouse_down(MouseButton::Left, |_,_,cx| cx.stop_propagation())
                    .child(Button::new("output-history-retry").icon(IconName::Save).tooltip("仅重试历史")
                        .on_click(cx.listener(|this,_,window,cx|this.retry_output_history(window,cx))))
                    .child(Button::new("output-history-done").icon(IconName::Check).tooltip("完成")
                        .on_click(cx.listener(|this,_,window,cx|this.close_overlay(window,cx))))
            ))
            .when(show_top_notice, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .top(px(12.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded(px(8.0))
                        .bg(rgba(0x121a24dc))
                        .border_1()
                        .border_color(rgba(0xffffff2c))
                        .text_xs()
                        .text_color(rgb(0xf4f4f5))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(if !self.ocr_status.is_empty() {
                            self.ocr_status.clone()
                        } else {
                            "拖拽框选或单击吸附窗口 · 滚轮调节粗细 · 右键/Esc 分层退出".to_string()
                        }),
                )
            })
            .when_some(text_editor_el, |this, el| this.child(el))
            .when(self.workflow.is_some(),|d|d.child(
                div().absolute().right(px(12.)).top(px(88.)).w(px(360.)).max_h(px(500.)).overflow_hidden().p_3().bg(rgb(0x18202c)).text_color(rgb(0xffffff)).flex().flex_col().gap_2()
                    .on_mouse_down(MouseButton::Left,|_,_,cx|cx.stop_propagation())
                    .child(div().text_sm().child(self.workflow.as_ref().map(|f|f.message()).unwrap_or_default()))
                    .child(Textarea::new(&self.workflow_text).h(px(180.)))
                    .child(Button::new("workflow-confirm").icon(IconName::Copy).tooltip("已核对，复制 / 重试复制")
                        .disabled(!self.workflow.as_ref().is_some_and(|f|matches!(f.step,dock_mapper_core::local_workflow::Step::Review|dock_mapper_core::local_workflow::Step::CopyFailed)))
                        .on_click(cx.listener(|this,_,_,cx|this.confirm_workflow_copy(cx))))
                    .child(div().text_xs().child(self.ocr_copy_status.clone()))
                    .child(Button::new("workflow-exit").icon(IconName::Check).tooltip("退出流程面板，仅保留识别原文")
                        .on_click(cx.listener(|this,_,_,cx|{this.ocr_owner=None;this.translation_owner=None;this.ocr_generation=this.ocr_generation.wrapping_add(1);this.ocr_running=false;this.workflow=None;this.ocr_status="已退出本地流程；识别原文保留，未触发复制或翻译".into();cx.notify();})))
                    .child(Button::new("workflow-cancel").icon(IconName::X).tooltip("取消流程（保留原文）")
                        .on_click(cx.listener(|this,_,_,cx|{this.ocr_owner=None;this.translation_owner=None;this.ocr_generation=this.ocr_generation.wrapping_add(1);this.ocr_running=false;if let Some(flow)=&mut this.workflow{flow.cancel();}this.ocr_status="本地流程已取消；保留原文，不撤回已完成的复制".into();cx.notify();})))
            ))
            .when_some(ocr_panel_el, |this, el| this.child(el))
            .when_some(toolbar_el, |this, (prim, sec_opt)| {
                this.child(prim).when_some(sec_opt, |d, sec| d.child(sec))
            })
    }
}

#[cfg(test)]
mod selection_crop_tests {
    use super::{
        ImageSelectionRect, SelectionDrag, SelectionGesture, SelectionHandle, SelectionRect,
        SelectionUse,
    };

    fn selection(x0: f32, y0: f32, x1: f32, y1: f32) -> SelectionRect {
        SelectionRect { x0, y0, x1, y1 }
    }

    #[test]
    fn gesture_jitter_cancel_boundary_move_and_repeated_finish_keep_one_baseline() {
        let base = selection(10.0, 10.0, 30.0, 25.0);
        let mut session = SelectionGesture::default();
        let mut drag = SelectionDrag {
            handle: SelectionHandle::Move,
            orig: base.normalized(),
            start_x: 15.0,
            start_y: 15.0,
            started: false,
        };
        session.begin(Some(base));
        assert!(drag.preview(18.0, 15.0, 40.0, 30.0, None).is_none());
        let preview = drag.preview(20.0, 15.0, 40.0, 30.0, None).unwrap();
        session.begin(Some(preview)); // An extra begin cannot replace the press baseline.
        assert_eq!(session.cancel(), Some(Some(base)));
        assert_eq!(session.cancel(), None);
        session.begin(Some(base));
        let edge = drag.preview(100.0, 100.0, 40.0, 30.0, None).unwrap();
        assert_eq!(edge.normalized(), (20.0, 15.0, 40.0, 30.0));
        // Space-pan continues to calculate from its press snapshot after clamping.
        assert_eq!(
            drag.preview(20.0, 15.0, 40.0, 30.0, None)
                .unwrap()
                .normalized(),
            (15.0, 10.0, 35.0, 25.0)
        );
        assert!(session.commit(Some(edge), 1.5, 60, 45));
        assert!(!session.commit(Some(edge), 1.5, 60, 45));
    }

    #[test]
    fn reselect_cancel_restores_old_frame_and_only_physical_changes_commit() {
        let base = selection(1.0, 2.0, 4.0, 7.0);
        let mut session = SelectionGesture::default();
        session.begin(Some(base));
        assert_eq!(session.cancel(), Some(Some(base)));
        session.begin(None);
        assert_eq!(session.cancel(), Some(None));
        session.begin(Some(base));
        assert!(!session.commit(Some(selection(1.1, 2.0, 4.1, 7.0)), 1.5, 30, 30));
        session.begin(Some(base));
        assert!(session.commit(Some(selection(1.4, 2.0, 4.4, 7.0)), 1.5, 30, 30));
        session.begin(Some(base));
        assert!(!session.commit(Some(base), 2.0, 40, 40));
    }

    #[test]
    fn selection_crop_rounds_edges_at_each_scale_in_all_drag_directions() {
        // At 150%, rounding width=3 separately would incorrectly produce 5.
        for (scale, expected) in [
            (
                1.0,
                ImageSelectionRect {
                    x: 1,
                    y: 2,
                    width: 3,
                    height: 5,
                },
            ),
            (
                1.25,
                ImageSelectionRect {
                    x: 1,
                    y: 3,
                    width: 4,
                    height: 6,
                },
            ),
            (
                1.5,
                ImageSelectionRect {
                    x: 2,
                    y: 3,
                    width: 4,
                    height: 8,
                },
            ),
            (
                2.0,
                ImageSelectionRect {
                    x: 2,
                    y: 4,
                    width: 6,
                    height: 10,
                },
            ),
        ] {
            for sel in [
                selection(1.0, 2.0, 4.0, 7.0),
                selection(4.0, 2.0, 1.0, 7.0),
                selection(1.0, 7.0, 4.0, 2.0),
                selection(4.0, 7.0, 1.0, 2.0),
            ] {
                assert_eq!(sel.image_rect(scale, 20, 20).unwrap(), expected);
            }
        }
    }

    #[test]
    fn selection_crop_clamps_all_edges_and_preserves_last_row_and_column() {
        for scale in [1.0, 1.5, 2.0] {
            let full = ImageSelectionRect {
                x: 0,
                y: 0,
                width: 12,
                height: 10,
            };
            assert_eq!(
                selection(-4.0, -5.0, 30.0, 40.0)
                    .image_rect(scale, 12, 10)
                    .unwrap(),
                full
            );
            assert_eq!(
                selection(0.0, 0.0, 12.0 / scale, 10.0 / scale)
                    .image_rect(scale, 12, 10)
                    .unwrap(),
                full
            );
        }
        assert_eq!(
            selection(10.0, 8.0, 15.0, 15.0)
                .image_rect(1.0, 12, 10)
                .unwrap(),
            ImageSelectionRect {
                x: 10,
                y: 8,
                width: 2,
                height: 2
            }
        );
    }

    #[test]
    fn selection_crop_preserves_export_and_region_minimums_after_clamping() {
        for scale in [1.0, 1.5, 2.0] {
            for edge in 0..=4 {
                for (w, h) in [(edge, 6), (6, edge)] {
                    let rect = selection(0.0, 0.0, w as f32 / scale, h as f32 / scale)
                        .image_rect(scale, 10, 10)
                        .unwrap();
                    assert_eq!(rect.validate(SelectionUse::Export).is_ok(), edge >= 2);
                    assert_eq!(
                        rect.validate(SelectionUse::RegionCapture).is_ok(),
                        edge >= 4
                    );
                }
            }
        }
        for sel in [
            selection(-5.0, 0.0, 1.0, 8.0),
            selection(20.0, 20.0, 30.0, 30.0),
        ] {
            assert_eq!(
                sel.image_rect(1.0, 10, 10)
                    .unwrap()
                    .validate(SelectionUse::Export),
                Err("选区过小".into())
            );
        }
    }

    #[test]
    fn selection_crop_rejects_invalid_coordinates_and_scale() {
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(selection(0.0, 0.0, 5.0, 5.0)
                .image_rect(scale, 10, 10)
                .is_err());
        }
        for sel in [
            selection(f32::NAN, 0.0, 5.0, 5.0),
            selection(0.0, f32::INFINITY, 5.0, 5.0),
            selection(0.0, 0.0, f32::NEG_INFINITY, 5.0),
            selection(0.0, 0.0, 5.0, f32::NAN),
        ] {
            assert!(sel.image_rect(1.0, 10, 10).is_err());
        }
        assert!(selection(0.0, 0.0, 5.0, 5.0)
            .image_rect(1.0, 0, 0)
            .unwrap()
            .validate(SelectionUse::Export)
            .is_err());
    }

    #[test]
    fn selection_crop_pixels_and_desktop_origin_share_the_same_rect() {
        // Encode source x/y in BGRA to detect wrong stride, offset or channel order.
        let pixels: Vec<u8> = (0..12_u8)
            .flat_map(|y| (0..12_u8).flat_map(move |x| [x, y, x + y, 0]))
            .collect();
        let rect = selection(1.0, 2.0, 4.0, 7.0)
            .image_rect(1.5, 12, 12)
            .unwrap();
        let export = rect.validate(SelectionUse::Export).unwrap();
        let capture = rect.validate(SelectionUse::RegionCapture).unwrap();
        assert_eq!(export, capture);
        let rgba = export.crop_rgba(&pixels, 12);
        assert_eq!(rgba.dimensions(), (4, 8));
        for y in 0..8 {
            for x in 0..4 {
                assert_eq!(
                    rgba.get_pixel(x, y).0,
                    [(x + y + 5) as u8, (y + 3) as u8, (x + 2) as u8, 255]
                );
            }
        }
        for (origin, expected) in [((0, 0), (2, 3)), ((-1920, -1080), (-1918, -1077))] {
            assert_eq!(export.desktop_origin(origin.0, origin.1), expected);
            assert_eq!(capture.desktop_origin(origin.0, origin.1), expected);
        }
    }
}

#[cfg(test)]
mod recognition_contract_tests {
    use super::{Annotation,AnnotationShape,AnnotationFillStyle,SelectionRect,RecognitionInput,OutputDecoration,recognition_pixels,recognition_block_origin,decorate_output_rgba};
    #[test]
    fn translated_background_is_below_mosaic_but_not_in_recognition_input() {
        let bgra = vec![255; 100 * 100 * 4];
        let rect = SelectionRect { x0: 0., y0: 0., x1: 100., y1: 100. }.image_rect(1., 100, 100).unwrap();
        let translation = super::TranslatedOverlayBlock {
            x: 20., y: 20., width: 60., height: 60., original: String::new(), translated: String::new(),
            bg_color: [0, 0, 255, 255], fg_color: [255; 4],
        };
        let mosaic = Annotation::new(1, AnnotationShape::Mosaic {
            x0: 30., y0: 30., x1: 70., y1: 70.,
            effect: dock_mapper_core::config::MosaicEffect::Pixelate, block: 8, blur_radius: 8,
        }, [0, 0, 0, 255], 2.);
        let preview = super::scene_pixels(rect, &bgra, 100, 1., &[mosaic.clone()], &[translation]);
        assert_eq!(preview.get_pixel(50, 50).0, [0, 0, 255, 255]);
        let ocr = recognition_pixels(rect, &bgra, 100, 1., RecognitionInput::Annotated, &[mosaic]);
        assert_eq!(ocr.get_pixel(50, 50).0, [255; 4]);
    }
    #[test]
    fn composited_mosaic_scene_preserves_lower_color_instead_of_sampling_white_base() {
        let bgra = vec![255; 200 * 200 * 4];
        let mut lower = Annotation::new(1, AnnotationShape::Rect {
            x0: 20., y0: 20., x1: 80., y1: 80., round: false,
        }, [255, 0, 0, 255], 2.);
        lower.fill_style = AnnotationFillStyle::Solid;
        lower.fill_color = [255, 0, 0, 255];
        for effect in [dock_mapper_core::config::MosaicEffect::Pixelate,
            dock_mapper_core::config::MosaicEffect::RandomPixelate,
            dock_mapper_core::config::MosaicEffect::Blur] {
            let mosaic = Annotation::new(2, AnnotationShape::Mosaic {
                x0: 30., y0: 30., x1: 70., y1: 70., effect, block: 8, blur_radius: 8,
            }, [0, 0, 0, 255], 2.);
            for scale in [1., 1.5, 2.] {
                let rect = SelectionRect { x0: 10., y0: 10., x1: 90., y1: 90. }.image_rect(scale, 200, 200).unwrap();
                // This is also the CPU scene uploaded for the mosaic preview.
                let scene = recognition_pixels(rect, &bgra, 200, scale, RecognitionInput::Annotated, &[lower.clone(), mosaic.clone()]);
                let center = (40. * scale) as u32;
                assert_eq!(scene.get_pixel(center, center).0, [255, 183, 183, 255]);
            }
        }
    }
    #[test]
    fn annotated_input_changes_pixels_while_original_keeps_the_frozen_capture() {
        let bgra = vec![255; 100 * 100 * 4];
        let mut annotation = Annotation::new(
            1,
            AnnotationShape::Rect {
                x0: 20.,
                y0: 20.,
                x1: 40.,
                y1: 40.,
                round: false,
            },
            [200, 40, 60, 255],
            2.,
        );
        annotation.fill_style = AnnotationFillStyle::Solid;
        for scale in [1., 1.5, 2.] {
            let rect = SelectionRect {
                x0: 10.,
                y0: 10.,
                x1: 45.,
                y1: 45.,
            }
            .image_rect(scale, 100, 100)
            .unwrap();
            let original = recognition_pixels(
                rect,
                &bgra,
                100,
                scale,
                RecognitionInput::Original,
                &[annotation.clone()],
            );
            let edited = recognition_pixels(
                rect,
                &bgra,
                100,
                scale,
                RecognitionInput::Annotated,
                &[annotation.clone()],
            );
            let sample = ((30. * scale) as u32 - rect.x, (30. * scale) as u32 - rect.y);
            assert_eq!(original.get_pixel(sample.0, sample.1).0, [255; 4]);
            // Existing filled annotations use alpha 72 over the frozen white base.
            assert_eq!(edited.get_pixel(sample.0, sample.1).0, [239, 194, 199, 255]);
            assert_eq!(original.dimensions(), edited.dimensions());
        }
    }
    #[test]
    fn four_corner_blocks_use_rounded_crop_pixels_at_all_scales() {
        let bgra = vec![255; 400 * 300 * 4];
        for scale in [1., 1.5, 2.] {
            let rect = SelectionRect {
                x0: 10.2,
                y0: 20.4,
                x1: 110.6,
                y1: 100.8,
            }
            .image_rect(scale, 400, 300)
            .unwrap();
            let origin = (rect.x as f32 / scale, rect.y as f32 / scale);
            for input in [RecognitionInput::Original, RecognitionInput::Annotated] {
                let image = recognition_pixels(rect, &bgra, 400, scale, input, &[]);
                assert_eq!(image.dimensions(), (rect.width, rect.height));
                for (x, y) in [
                    (0., 0.),
                    (rect.width as f32, 0.),
                    (0., rect.height as f32),
                    (rect.width as f32, rect.height as f32),
                ] {
                    let (lx, ly) = recognition_block_origin(origin, (x, y), scale);
                    assert!((lx * scale - (rect.x as f32 + x)).abs() < 0.001);
                    assert!((ly * scale - (rect.y as f32 + y)).abs() < 0.001);
                }
                // Share/export decoration can grow the image, but is never an OCR input.
                let decorated = decorate_output_rgba(
                    image.clone(),
                    OutputDecoration {
                        radius: 8,
                        border: 2,
                        shadow: 16,
                    },
                    scale,
                );
                assert_ne!(image.dimensions(), decorated.dimensions());
                assert_eq!(recognition_block_origin(origin, (0., 0.), scale), origin);
            }
        }
    }
}

#[cfg(test)]
mod compact_interaction_tests {
    use super::{compact_tool, code_to_tool, config_id_to_tool, submits_canvas_text,
        tool_to_code, yields_to_ocr, AnnotationTool};

    #[test]
    fn old_preferences_cannot_restore_removed_tools() {
        for (id, expected) in [("ellipse", AnnotationTool::Rect), ("diamond", AnnotationTool::Rect),
            ("line", AnnotationTool::Arrow), ("picker", AnnotationTool::Select)] {
            let tool = config_id_to_tool(id).unwrap();
            assert_eq!(compact_tool(tool), expected);
            assert_eq!(compact_tool(code_to_tool(tool_to_code(tool))), expected);
        }
        for tool in [AnnotationTool::Rect, AnnotationTool::Arrow, AnnotationTool::Text,
            AnnotationTool::Pen, AnnotationTool::Highlighter, AnnotationTool::Mosaic,
            AnnotationTool::StepNumber, AnnotationTool::Eraser, AnnotationTool::Select] {
            assert_eq!(compact_tool(tool), tool);
        }
    }

    #[test]
    fn enter_finishes_text_but_composition_and_shift_enter_belong_to_input() {
        assert!(submits_canvas_text("enter", false, false, false));
        assert!(!submits_canvas_text("enter", false, false, true));
        assert!(!submits_canvas_text("enter", true, false, false));
        assert!(!submits_canvas_text("enter", false, true, false));
        assert!(!submits_canvas_text("t", false, false, false));
    }

    #[test]
    fn ocr_selection_yields_to_annotation_selection_edges_and_space_pan() {
        assert!(yields_to_ocr(AnnotationTool::Select, false, false, false));
        assert!(!yields_to_ocr(AnnotationTool::Select, true, false, false));
        assert!(!yields_to_ocr(AnnotationTool::Select, false, true, false));
        assert!(!yields_to_ocr(AnnotationTool::Select, false, false, true));
        for tool in [AnnotationTool::Text, AnnotationTool::Rect, AnnotationTool::Arrow, AnnotationTool::Mosaic] {
            assert!(!yields_to_ocr(tool, false, false, false));
        }
    }
}
