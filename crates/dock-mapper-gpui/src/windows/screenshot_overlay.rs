//! Zero-copy GPUI full-screen screenshot capture, selection, interactive vector annotation,
//! object secondary editing & eraser, per-tool frosted secondary menus, wheel sizing,
//! full keyboard shortcuts, in-place OCR block selection & translated overlay export,
//! QR decode, pixel magnifier with attached info card, and native Win32 pin overlay.

use crate::state::DockMapperGlobal;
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
    ocr::{self, OcrTextBlock},
    screenshot::{CaptureData, CaptureMode},
    translation::{self, BlockTranslationRequest, TranslationBlock, TranslationRequest},
    AppContext as CoreContext,
};
use dock_mapper_native_win::{native_pin, shell};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputState, Textarea, TextareaState},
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
        AnnotationTool::Text => (IconName::Type, "文字批注"),
        AnnotationTool::Eraser => (IconName::Eraser, "对象橡皮擦"),
        AnnotationTool::Picker => (IconName::Pipette, "像素取色器"),
    }
}

#[derive(Clone, Copy, Debug)]
struct SelectionRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl SelectionRect {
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

#[derive(Clone, Debug)]
struct AnnotationDrag {
    id: u64,
    handle: SelectionHandle,
    orig: Annotation,
    start_x: f32,
    start_y: f32,
    moved: bool,
}

pub struct ScreenshotOverlayView {
    ctx: Arc<CoreContext>,
    capture: CaptureData,
    bg_image: Arc<RenderImage>,
    bgra_pixels: Vec<u8>,
    selection: Option<SelectionRect>,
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
    // UI popovers & transient modes
    show_more_tools: bool,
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
    ocr_generation: u64,
    translate_generation: u64,
    ocr_running: bool,
    ocr_status: String,
    ocr_result_text: Option<String>,
    ocr_blocks: Vec<OcrTextBlock>,
    ocr_crop_origin: (f32, f32), // logical top-left of selection when OCR ran
    translated_text: Option<String>,
    translated_blocks: Vec<TranslatedOverlayBlock>,
    show_translation_overlay: bool,
    peeking_original: bool,
    translating: bool,
    /// E3-06: Ordered QR decode payloads for per-item copy & open-URL actions
    qr_results: Vec<String>,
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
        let (initial_tool, picker_format, num_app, num_macaron) = ctx
            .state
            .config
            .lock()
            .map(|c| {
                let sc = &c.screenshot_config;
                let t = if sc.experience.remember_tool {
                    code_to_tool(LAST_ANNOTATION_TOOL.load(Ordering::Relaxed))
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
                .placeholder("输入标注文字（Enter 换行，Ctrl+Enter 确认）…")
                .rows(3)
                .soft_wrap(true)
        });
        let size_w_input = cx.new(|cx| InputState::new(window, cx).placeholder("宽"));
        let size_h_input = cx.new(|cx| InputState::new(window, cx).placeholder("高"));
        let custom_ratio_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("自定义如 3:2"));
        let win_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                let mut changed = false;
                if let Some(drag) = this.sel_drag.take() {
                    this.selection = Some(SelectionRect {
                        x0: drag.orig.0,
                        y0: drag.orig.1,
                        x1: drag.orig.2,
                        y1: drag.orig.3,
                    });
                    changed = true;
                }
                if this.pending_first_pick.take().is_some()
                    || this.selecting
                    || this.ann_drag.take().is_some()
                    || this.active_shape.take().is_some()
                    || this.space_pan_active
                    || this.peeking_original
                {
                    this.selecting = false;
                    this.erasing_drag = false;
                    this.space_pan_active = false;
                    this.peeking_original = false;
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            }
        });

        let mut view = Self {
            ctx,
            capture,
            bg_image,
            bgra_pixels,
            selection: None,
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
            show_more_tools: false,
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
            ocr_generation: 0,
            translate_generation: 0,
            ocr_running: false,
            ocr_status: String::new(),
            ocr_result_text: None,
            ocr_blocks: Vec::new(),
            ocr_crop_origin: (0.0, 0.0),
            translated_text: None,
            translated_blocks: Vec::new(),
            show_translation_overlay: false,
            peeking_original: false,
            translating: false,
            qr_results: Vec::new(),
        };
        view.load_style_for_tool(initial_tool);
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
            self.arrow_type = st.arrow_type;
            self.end_head = if st.end_arrowhead == AnnotationArrowhead::None {
                AnnotationArrowhead::Arrow
            } else {
                st.end_arrowhead
            };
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
                bold,
                backdrop,
                ..
            } => {
                self.text_font_size = font_size;
                self.text_bold = bold;
                self.text_backdrop = backdrop;
            }
            _ => {}
        }
    }

    fn apply_style_to_selected_ann(&mut self, mutate: impl FnOnce(&mut Annotation)) {
        if let Some(id) = self.selected_ann_id {
            self.annotations.checkpoint();
            if let Some(ann) = self.annotations.get_mut(id) {
                mutate(ann);
            }
        }
        self.persist_current_tool_style();
    }

    fn select_tool(&mut self, next: AnnotationTool, cx: &mut Context<Self>) {
        self.tool = next;
        if next != AnnotationTool::Select {
            self.selected_ann_id = None;
            LAST_ANNOTATION_TOOL.store(tool_to_code(next), Ordering::Relaxed);
            self.load_style_for_tool(next);
        }
        self.show_size_popover = false;
        cx.notify();
    }

    fn close_overlay(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut g) = global.overlay_window.lock() {
                *g = None;
            }
        }
        window.remove_window();
    }

    fn active_font_family(&self) -> String {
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

    fn physical_selection_rect(&self) -> Result<(i32, i32, u32, u32), String> {
        let sel = self.selection.ok_or_else(|| "请先框选截图区域".to_string())?;
        let (l, t, r, b) = sel.normalized();
        let scale = self.capture.scale_factor as f32;
        let x0 = (l * scale).round().clamp(0.0, self.capture.image_width as f32) as u32;
        let y0 = (t * scale).round().clamp(0.0, self.capture.image_height as f32) as u32;
        let x1 = (r * scale).round().clamp(0.0, self.capture.image_width as f32) as u32;
        let y1 = (b * scale).round().clamp(0.0, self.capture.image_height as f32) as u32;
        let cw = x1.saturating_sub(x0);
        let ch = y1.saturating_sub(y0);
        if cw < 4 || ch < 4 {
            return Err("选区过小".into());
        }
        Ok((
            self.capture.physical_origin_x + x0 as i32,
            self.capture.physical_origin_y + y0 as i32,
            cw,
            ch,
        ))
    }

    fn export_selection_rgba(&self) -> Result<(RgbaImage, i32, i32), String> {
        let sel = self.selection.ok_or_else(|| "请先框选截图区域".to_string())?;
        let (l, t, r, b) = sel.normalized();
        let scale = self.capture.scale_factor as f32;
        let x0 = (l * scale).round().clamp(0.0, self.capture.image_width as f32) as u32;
        let y0 = (t * scale).round().clamp(0.0, self.capture.image_height as f32) as u32;
        let x1 = (r * scale).round().clamp(0.0, self.capture.image_width as f32) as u32;
        let y1 = (b * scale).round().clamp(0.0, self.capture.image_height as f32) as u32;
        let cw = x1.saturating_sub(x0);
        let ch = y1.saturating_sub(y0);
        if cw < 2 || ch < 2 {
            return Err("选区过小".into());
        }
        let mut rgba = RgbaImage::new(cw, ch);
        let stride = self.capture.image_width as usize;
        for row in 0..ch {
            for col in 0..cw {
                let off = ((y0 + row) as usize * stride + (x0 + col) as usize) * 4;
                let bgra = &self.bgra_pixels[off..off + 4];
                rgba.put_pixel(col, row, image::Rgba([bgra[2], bgra[1], bgra[0], 255]));
            }
        }
        if self.show_translation_overlay && !self.peeking_original && !self.translated_blocks.is_empty() {
            rasterize_translated_blocks_onto_crop(&mut rgba, &self.translated_blocks);
        }
        rasterize_annotations_onto_crop(
            &mut rgba,
            self.annotations.items(),
            x0 as i32,
            y0 as i32,
            scale,
        );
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
        Ok((
            rgba,
            self.capture.physical_origin_x + x0 as i32,
            self.capture.physical_origin_y + y0 as i32,
        ))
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
                    self.annotations.push(ann);
                }
            }
            self.text_input.update(cx, |s, cx| s.set_value("", window, cx));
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

    fn invalidate_async_recognition(&mut self) {
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        self.translate_generation = self.translate_generation.wrapping_add(1);
        self.ocr_running = false;
        self.translating = false;
        self.ocr_blocks.clear();
        self.ocr_result_text = None;
        self.translated_text = None;
        self.translated_blocks.clear();
        self.show_translation_overlay = false;
    }

    fn action_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy {
            return;
        }
        self.commit_text_editor(window, cx);
        let (rgba, _, _) = match self.export_selection_rgba() {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let png_res = Self::encode_png(&rgba);
        let (w, h) = rgba.dimensions();
        let copy_res = arboard::Clipboard::new()
            .map_err(|e| format!("无法访问系统剪贴板：{e}"))
            .and_then(|mut cb| {
                cb.set_image(arboard::ImageData {
                    width: w as usize,
                    height: h as usize,
                    bytes: std::borrow::Cow::Owned(rgba.into_raw()),
                })
                .map_err(|e| format!("写入剪贴板失败：{e}"))
            });
        if let Err(e) = copy_res {
            self.ocr_status = format!("{e}（选区与标注已保留，可重试）");
            cx.notify();
            return;
        }
        // Primary action succeeded; record history best-effort without failing the copy
        match png_res.and_then(|png| self.ctx.state.history.create(&png)) {
            Ok(_) => self.ctx.events.publish(DomainEvent::HistoryUpdated),
            Err(e) => tracing::warn!(%e, "截图复制成功，但写入历史记录失败"),
        }
        self.close_overlay(window, cx);
    }

    fn action_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy {
            return;
        }
        self.commit_text_editor(window, cx);
        let (rgba, px, py) = match self.export_selection_rgba() {
            Ok(v) => v,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        let png = match Self::encode_png(&rgba) {
            Ok(p) => p,
            Err(e) => {
                self.ocr_status = e;
                cx.notify();
                return;
            }
        };
        if let Err(e) = native_pin::pin_png_bytes(&png, Some(px), Some(py)) {
            self.ocr_status = format!("创建贴图失败：{e}（选区与标注已保留，可重试）");
            cx.notify();
            return;
        }
        match self.ctx.state.history.create(&png) {
            Ok(_) => self.ctx.events.publish(DomainEvent::HistoryUpdated),
            Err(e) => tracing::warn!(%e, "贴图创建成功，但写入历史记录失败"),
        }
        self.close_overlay(window, cx);
    }

    fn action_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.output_busy {
            return;
        }
        self.commit_text_editor(window, cx);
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
            if prefix.is_empty() { "screenshot" } else { &prefix }
        );
        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let win_handle = window.window_handle();
        cx.spawn(async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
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
                    std::fs::write(&path, &png)
                        .map_err(|e| format!("写入文件失败：{e}"))?;
                    Ok::<Option<Vec<u8>>, String>(Some(png))
                })
                .await;

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.output_busy = false;
                    match dialog_res {
                        Ok(Ok(Some(saved_png))) => {
                            match ctx.state.history.create(&saved_png) {
                                Ok(_) => ctx.events.publish(DomainEvent::HistoryUpdated),
                                Err(e) => tracing::warn!(%e, "截图保存成功，但写入历史记录失败"),
                            }
                            this.close_overlay(window, cx);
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
        })
        .detach();
    }

    fn action_qr(&mut self, cx: &mut Context<Self>) {
        match self
            .export_selection_rgba()
            .and_then(|(rgba, _, _)| Self::encode_png(&rgba))
            .and_then(ocr::decode_qr)
        {
            Ok(res) if !res.contents.is_empty() => {
                // E3-06: Preserve ordered multi-QR entries for per-item copy and URL open
                let count = res.contents.len();
                let joined = res.contents.join("\n");
                let copy_res = arboard::Clipboard::new()
                    .map_err(|e| format!("{e}"))
                    .and_then(|mut cb| cb.set_text(joined).map_err(|e| format!("{e}")));
                self.qr_results = res.contents;
                self.ocr_status = match copy_res {
                    Ok(()) => format!("识别到 {count} 个二维码并已复制全部（可在下方逐条复制或打开链接）"),
                    Err(e) => format!("识别到 {count} 个二维码，但复制失败（{e}），可在下方逐条重试"),
                };
            }
            Ok(_) => {
                self.qr_results.clear();
                self.ocr_status = "选区内未检测到二维码".into();
            }
            Err(e) => {
                self.qr_results.clear();
                self.ocr_status = e;
            }
        }
        cx.notify();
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
        if self.translating {
            return;
        }
        let (provider, source, target) = match self.ctx.state.config.lock() {
            Ok(c) => (
                c.translation_config.provider,
                c.translation_config.source,
                c.translation_config.target,
            ),
            Err(_) => return,
        };
        let blocks = self.ocr_blocks.clone();
        let fallback_text = self.ocr_result_text.clone().unwrap_or_default();
        if blocks.is_empty() && fallback_text.trim().is_empty() {
            return;
        }
        self.translating = true;
        self.translate_generation = self.translate_generation.wrapping_add(1);
        let req_gen = self.translate_generation;
        self.ocr_status = "正在翻译选区文字…".into();
        cx.notify();

        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let scale = self.capture.scale_factor as f32;
        let crop_origin = self.ocr_crop_origin;
        cx.spawn(async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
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
                    .spawn(async move {
                        translation::translate_ocr_blocks(
                            &ctx.state,
                            BlockTranslationRequest {
                                blocks: req_blocks,
                                provider,
                                source,
                                target,
                            },
                        )
                        .await
                    })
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
                    .spawn(async move {
                        translation::translate_text(
                            &ctx.state,
                            TranslationRequest {
                                text: fallback_text,
                                provider,
                                source,
                                target,
                            },
                        )
                        .await
                    })
                    .await
                {
                    Ok(Ok(t)) => Ok((t, Vec::new())),
                    Ok(Err(e)) => Err(e),
                    Err(e) => Err(format!("翻译任务异常：{e}")),
                }
            };

            let _ = this.update(cx, |this, cx| {
                if this.translate_generation != req_gen {
                    return;
                }
                this.translating = false;
                match res {
                    Ok((joined, pairs)) => {
                        this.translated_text = Some(joined);
                        let mut overlay_blocks = Vec::new();
                        for (id, tr_text) in pairs {
                            if let Some(ob) = this.ocr_blocks.get(id as usize) {
                                // Sample local background color around block edges
                                let lx = crop_origin.0 + ob.x / scale;
                                let ly = crop_origin.1 + ob.y / scale;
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
        })
        .detach();
    }

    fn action_save_and_copy_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // C04: If file was already saved and only clipboard copy failed, retry copy without duplicating file
        if let Some(existing_path) = self.pending_copy_path.clone() {
            match arboard::Clipboard::new()
                .map_err(|e| format!("{e}"))
                .and_then(|mut cb| cb.set_text(existing_path.clone()).map_err(|e| format!("{e}")))
            {
                Ok(()) => {
                    self.pending_copy_path = None;
                    self.close_overlay(window, cx);
                }
                Err(e) => {
                    self.ocr_status = format!("文件已保存至 {existing_path}，复制路径仍失败：{e}");
                    cx.notify();
                }
            }
            return;
        }
        self.commit_text_editor(window, cx);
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
        if let Err(e) = std::fs::create_dir_all(&target_dir) {
            self.ocr_status = format!("创建保存目录失败：{e}");
            cx.notify();
            return;
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let filename = format!(
            "{}-{ts}.png",
            if prefix.is_empty() { "screenshot" } else { &prefix }
        );
        let full_path = target_dir.join(filename);
        if let Err(e) = std::fs::write(&full_path, &png) {
            self.ocr_status = format!("保存截图失败：{e}（可重试）");
            cx.notify();
            return;
        }
        match self.ctx.state.history.create(&png) {
            Ok(_) => self.ctx.events.publish(DomainEvent::HistoryUpdated),
            Err(e) => tracing::warn!(%e, "保存路径截图成功，但写入历史失败"),
        }
        let path_str = full_path.to_string_lossy().to_string();
        match arboard::Clipboard::new()
            .map_err(|e| format!("{e}"))
            .and_then(|mut cb| cb.set_text(path_str.clone()).map_err(|e| format!("{e}")))
        {
            Ok(()) => self.close_overlay(window, cx),
            Err(e) => {
                self.pending_copy_path = Some(path_str.clone());
                self.ocr_status = format!("已保存至 {path_str}，但复制路径失败（{e}），按 Enter 仅重试复制");
                cx.notify();
            }
        }
    }

    fn action_ocr(
        &mut self,
        close_on_done: bool,
        force_translate: bool,
        as_markdown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ocr_running {
            return;
        }
        let Some(ocr_svc) = self.ctx.ocr.clone() else {
            self.ocr_status = "OCR 引擎不可用（未找到模型文件）".into();
            cx.notify();
            return;
        };
        let Some(sel) = self.selection else {
            self.ocr_status = "请先选择需要识别的区域".into();
            cx.notify();
            return;
        };
        let (sl, st, _, _) = sel.normalized();
        let Ok((rgba, _, _)) = self.export_selection_rgba() else {
            self.ocr_status = "请先选择需要识别的区域".into();
            cx.notify();
            return;
        };
        let Ok(png) = Self::encode_png(&rgba) else {
            return;
        };
        let auto_translate = force_translate
            || self
                .ctx
                .state
                .config
                .lock()
                .map(|c| c.screenshot_config.experience.auto_translate_after_ocr)
                .unwrap_or(false);
        self.ocr_running = true;
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        let req_gen = self.ocr_generation;
        self.ocr_status = "正在离线 OCR 识别中…".into();
        self.ocr_crop_origin = (sl, st);
        self.translated_text = None;
        self.translated_blocks.clear();
        self.show_translation_overlay = false;
        cx.notify();

        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let close_after = close_on_done;
        let win_handle = window.window_handle();
        cx.spawn(async move |this: WeakEntity<ScreenshotOverlayView>, cx: &mut AsyncApp| {
            let res = rt.spawn(async move { ocr_svc.recognize(png).await }).await;
            let ocr_res = match res {
                Ok(Ok(r)) => Ok(r),
                Ok(Err(e)) => Err(e),
                Err(e) => Err(format!("OCR 后台任务异常：{e}")),
            };
            let _ = this.update(cx, |this, cx| {
                if this.ocr_generation != req_gen {
                    return;
                }
                this.ocr_running = false;
                match ocr_res {
                    Ok(r) if !r.text.trim().is_empty() => {
                        let copy_text = if as_markdown {
                            format_ocr_as_markdown(&r.blocks, &r.text)
                        } else {
                            r.text.clone()
                        };
                        let copy_ok = arboard::Clipboard::new()
                            .and_then(|mut cb| cb.set_text(copy_text.clone()))
                            .is_ok();
                        let _ = ctx.clipboard.record_ocr_entry(
                            &ctx.db,
                            &ctx.events,
                            &copy_text,
                            Some(if as_markdown {
                                "DockMapper OCR Markdown"
                            } else {
                                "DockMapper OCR"
                            }),
                        );
                        this.ocr_blocks = r.blocks;
                        this.ocr_result_text = Some(copy_text.clone());
                        this.ocr_status = if copy_ok {
                            format!(
                                "{}已复制（{} 字）",
                                if as_markdown { "Markdown OCR " } else { "OCR " },
                                copy_text.chars().count()
                            )
                        } else {
                            format!(
                                "OCR 完成（{} 字），但写入剪贴板失败，请在右侧面板手动复制",
                                copy_text.chars().count()
                            )
                        };
                        if close_after && copy_ok {
                            let _ = cx.update_window(win_handle, |_, w, _| w.remove_window());
                            return;
                        }
                        if auto_translate {
                            this.action_translate_ocr(cx);
                        } else {
                            cx.notify();
                        }
                    }
                    Ok(_) => {
                        this.ocr_status = "未在选区中识别到文字".into();
                        cx.notify();
                    }
                    Err(e) => {
                        this.ocr_status = e;
                        cx.notify();
                    }
                }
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
        // V4 S04 / K01: Highest priority — cancel active drag/selection and restore baseline rect
        if let Some(drag) = self.sel_drag.take() {
            self.selection = Some(SelectionRect {
                x0: drag.orig.0,
                y0: drag.orig.1,
                x1: drag.orig.2,
                y1: drag.orig.3,
            });
            cx.notify();
            return;
        }
        if self.pending_first_pick.take().is_some() || self.selecting {
            self.selecting = false;
            self.selection = None;
            cx.notify();
            return;
        }
        if self.active_shape.take().is_some() {
            cx.notify();
            return;
        }
        if self.text_editor_pos.is_some() {
            self.text_editor_pos = None;
            self.editing_text_id = None;
            cx.notify();
            return;
        }
        if !self.qr_results.is_empty() {
            self.qr_results.clear();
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
            self.selection = None;
            self.ocr_blocks.clear();
            self.ocr_result_text = None;
            self.translated_blocks.clear();
            self.show_translation_overlay = false;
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

fn paint_annotation_live(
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sel = self.selection;
        let hovered = self.hovered_candidate;
        let committed = self.annotations.items().to_vec();
        let active_draft = self.active_shape.clone().map(|s| self.make_annotation(s));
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
        let active_text_font = fav_fonts
            .get(self.text_font_idx % fav_fonts.len().max(1))
            .cloned()
            .unwrap_or_else(|| "Microsoft YaHei UI".to_string());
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
        let bgra_for_canvas = self.bgra_pixels.clone();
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
        let active_sel_handle = if self.tool == AnnotationTool::Select && self.selected_ann_id.is_none() {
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
        } else if let Some(h) = active_sel_handle {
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

                // 1. Paint committed & active vector annotations FIRST, then shade outside selection
                // so annotations are cleanly clipped to the selection viewport!
                for ann in &committed_for_canvas {
                    let override_c = if eraser_hover_id == Some(ann.id) {
                        Some(rgb(0xef4444).into())
                    } else {
                        None
                    };
                    paint_annotation_live(
                        window,
                        ann,
                        &bgra_for_canvas,
                        img_w,
                        img_h,
                        scale,
                        override_c,
                    );
                }
                if let Some(ref draft) = active_draft {
                    paint_annotation_live(window, draft, &bgra_for_canvas, img_w, img_h, scale, None);
                }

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
        let mut live_overlays = div().absolute().inset_0();

        // In-place OCR clickable boxes & Translated overlay blocks
        if let Some(s) = sel {
            let (sl, st, _, _) = s.normalized();
            if self.show_translation_overlay && !self.peeking_original && !self.translated_blocks.is_empty() {
                for (idx, blk) in self.translated_blocks.iter().enumerate() {
                    let bx = sl + blk.x / scale;
                    let by = st + blk.y / scale;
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
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(tr_copy.clone());
                                    this.ocr_status = "已复制该行译文".into();
                                    cx.notify();
                                }
                            }))
                            .child(blk.translated.clone()),
                    );
                }
            } else if !self.ocr_blocks.is_empty() && self.tool == AnnotationTool::Select {
                for (idx, blk) in self.ocr_blocks.iter().enumerate() {
                    let bx = sl + blk.x / scale;
                    let by = st + blk.y / scale;
                    let bw = (blk.width / scale).max(12.0);
                    let bh = (blk.height / scale).max(12.0);
                    let txt = blk.text.clone();
                    live_overlays = live_overlays.child(
                        div()
                            .id(("ov-ocr-blk", idx))
                            .absolute()
                            .left(px(bx))
                            .top(px(by))
                            .w(px(bw))
                            .h(px(bh))
                            .rounded(px(2.0))
                            .bg(rgba(0x38bdf81c))
                            .border_1()
                            .border_color(rgba(0x38bdf866))
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new("点击复制此 OCR 文本块").build(w, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(txt.clone());
                                    this.ocr_status = format!("已复制：{txt}");
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
        }

        // Committed StepNumber badges & Text annotations
        for (idx, ann) in committed.iter().enumerate() {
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
                        .font_family(font_family.clone())
                        .font_weight(if *bold {
                            FontWeight::BOLD
                        } else {
                            FontWeight::SEMIBOLD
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
                _ => {}
            }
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
            .map(|s| {
                let (l, t, _, _) = s.normalized();
                let (w, h) = s.size();
                let (dw, dh, unit_str) = match size_unit {
                    CaptureSizeUnit::Dip => (w.round(), h.round(), "DIP"),
                    CaptureSizeUnit::Px => ((w * scale).round(), (h * scale).round(), "PX"),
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
                                        this.selection = Some(SelectionRect {
                                            x0: nl,
                                            y0: nt,
                                            x1: nr,
                                            y1: nb,
                                        });
                                        this.invalidate_async_recognition();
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
                                            .label("应用")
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
                                                                this.selection = Some(SelectionRect {
                                                                    x0: nl,
                                                                    y0: nt,
                                                                    x1: nr,
                                                                    y1: nb,
                                                                });
                                                                this.size_input_err = None;
                                                                this.show_size_popover = false;
                                                                this.invalidate_async_recognition();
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
                                            .label("锁定比例")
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
                                                        this.selection = Some(SelectionRect {
                                                            x0: nl,
                                                            y0: nt,
                                                            x1: nr,
                                                            y1: nb,
                                                        });
                                                        this.invalidate_async_recognition();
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

        // Inline Multi-line Text Editor popup (A05)
        let text_editor_el = self.text_editor_pos.map(|(tx, ty)| {
            div()
                .absolute()
                .left(px(tx.clamp(8.0, (cap_w - 340.0).max(8.0))))
                .top(px(ty.clamp(8.0, (cap_h - 130.0).max(8.0))))
                .w(px(320.0))
                .flex()
                .flex_col()
                .gap_1p5()
                .p_2()
                .rounded_md()
                .bg(rgba(0x121a24f2))
                .border_1()
                .border_color(rgb(0x38bdf8))
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Textarea::new(&self.text_input).h(px(72.0)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            Button::new("ov-txt-font")
                                .xsmall()
                                .ghost()
                                .tooltip("点击在常用标注字体之间切换")
                                .label(active_text_font.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.text_font_idx = (this.text_font_idx + 1) % fav_fonts_len;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("ov-txt-cancel")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::X)
                                        .tooltip("取消 (Esc)")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.text_editor_pos = None;
                                            this.editing_text_id = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("ov-txt-ok")
                                        .xsmall()
                                        .primary()
                                        .icon(IconName::Check)
                                        .tooltip("确认文字 (Enter 提交 · Shift+Enter 换行 · Esc 取消)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.commit_text_editor(window, cx);
                                        })),
                                ),
                        ),
                )
        });

        // Floating OCR & Translation side panel (for full-text copy & comparison)
        let ocr_panel_el = self.ocr_result_text.clone().map(|ocr_txt| {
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
                                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                                let _ = cb.set_text(txt_copy.clone());
                                                this.ocr_status = "已复制 OCR 原文".into();
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("ov-ocr-tr")
                                        .small()
                                        .primary()
                                        .loading(translating)
                                        .icon(IconName::Languages)
                                        .tooltip("翻译并原位叠加译文")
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
                                            this.ocr_result_text = None;
                                            this.ocr_blocks.clear();
                                            this.translated_text = None;
                                            this.translated_blocks.clear();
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
                        .child(ocr_txt),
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
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(tr_copy.clone());
                                                    this.ocr_status = "已复制译文".into();
                                                    cx.notify();
                                                }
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
                !self.selecting && self.sel_drag.is_none() && w >= 8.0 && h >= 8.0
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
                    AnnotationTool::Ellipse,
                    AnnotationTool::Arrow,
                    AnnotationTool::Pen,
                    AnnotationTool::Highlighter,
                    AnnotationTool::Mosaic,
                    AnnotationTool::StepNumber,
                    AnnotationTool::Text,
                ];
                const EXTRA_TOOLS: &[AnnotationTool] = &[
                    AnnotationTool::Diamond,
                    AnnotationTool::Line,
                    AnnotationTool::Eraser,
                    AnnotationTool::Picker,
                ];
                let mut visible_tools: Vec<AnnotationTool> = Vec::new();
                let mut hidden_tools: Vec<AnnotationTool> = Vec::new();
                for cfg_tool in &toolbar_tools_cfg {
                    if let Some(kind) = config_id_to_tool(&cfg_tool.id) {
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
                    primary_row = primary_row.child(btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.select_tool(tool_kind, cx);
                    })));
                }
                let more_active = self.show_more_tools || hidden_tools.contains(&self.tool);
                let mut more_btn = Button::new("ov-more-tools")
                    .small()
                    .icon(IconName::Ellipsis)
                    .tooltip("更多工具（菱形 / 直线 / 橡皮擦 / 取色器）");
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
                    .tooltip(if tr_active {
                        "切回原文（当前显示原位译文）"
                    } else {
                        "原位翻译选区文字"
                    });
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
                    .child(
                        Button::new("ov-ocr")
                            .small()
                            .ghost()
                            .icon(IconName::ScanText)
                            .tooltip("离线文字识别 (OCR)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.action_ocr(false, false, false, window, cx);
                            })),
                    )
                    .child(tr_btn.on_click(cx.listener(|this, _, window, cx| {
                        this.action_toggle_translate(window, cx);
                    })))
                    .child(
                        Button::new("ov-qr")
                            .small()
                            .ghost()
                            .icon(IconName::QrCode)
                            .tooltip("识别二维码")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action_qr(cx);
                            })),
                    )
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
                                move |this, _, _, cx| {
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

                        // Reusable 8-color swatches
                        let make_swatches = |cur_rgba: [u8; 4]| {
                            let mut row = div().flex().items_center().gap(px(5.0)).px_1();
                            for (idx, col) in PALETTE_SWATCHES.iter().copied().enumerate() {
                                let selected = cur_rgba[0] == col[0]
                                    && cur_rgba[1] == col[1]
                                    && cur_rgba[2] == col[2];
                                row = row.child(
                                    div()
                                        .id(("ov-col", idx))
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(rgba_to_hsla(col))
                                        .border_2()
                                        .border_color(if selected {
                                            rgb(0x38bdf8)
                                        } else {
                                            rgba(0xffffff38)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.color_rgba = col;
                                            this.number_macaron = false;
                                            this.apply_style_to_selected_ann(|a| {
                                                a.color = col;
                                                a.fill_color = col;
                                                if let AnnotationShape::StepNumber { text_color, .. } = &mut a.shape {
                                                    *text_color = if is_light_color(col) {
                                                        [24, 24, 27, 255]
                                                    } else {
                                                        [255, 255, 255, 255]
                                                    };
                                                }
                                            });
                                            cx.notify();
                                        })),
                                );
                            }
                            row
                        };

                        match style_tool {
                            AnnotationTool::Rect
                            | AnnotationTool::Ellipse
                            | AnnotationTool::Diamond => {
                                // Shape switcher + roundness + line style + fill + stroke dots + swatches
                                let mut shapes = div().flex().items_center().gap(px(2.0));
                                for (idx, (sk, ic, tip)) in [
                                    (AnnotationTool::Rect, IconName::Square, "矩形"),
                                    (AnnotationTool::Ellipse, IconName::Circle, "椭圆"),
                                    (AnnotationTool::Diamond, IconName::Shield, "菱形"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let mut b = Button::new(("ov-sh", idx)).xsmall().icon(ic).tooltip(tip);
                                    b = if style_tool == sk { b.primary() } else { b.ghost() };
                                    shapes = shapes.child(b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_tool(sk, cx);
                                    })));
                                }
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
                                    .child(shapes)
                                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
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
                                let next_at = match self.arrow_type {
                                    AnnotationArrowType::Sharp => AnnotationArrowType::Round,
                                    AnnotationArrowType::Round => AnnotationArrowType::Elbow,
                                    _ => AnnotationArrowType::Sharp,
                                };
                                let at_tip = match self.arrow_type {
                                    AnnotationArrowType::Round => "曲线箭头（点击切换肘形）",
                                    AnnotationArrowType::Elbow => "肘形折线箭头（点击切换直线）",
                                    _ => "直线箭头（点击切换曲线）",
                                };
                                let next_hd = match self.end_head {
                                    AnnotationArrowhead::Arrow => AnnotationArrowhead::Triangle,
                                    AnnotationArrowhead::Triangle => AnnotationArrowhead::Circle,
                                    AnnotationArrowhead::Circle => AnnotationArrowhead::Bar,
                                    _ => AnnotationArrowhead::Arrow,
                                };
                                let hd_tip = match self.end_head {
                                    AnnotationArrowhead::Triangle => "端点：实心三角（点击切换圆点）",
                                    AnnotationArrowhead::Circle => "端点：实心圆点（点击切换横杠）",
                                    AnnotationArrowhead::Bar => "端点：横杠（点击切换标准箭头）",
                                    _ => "端点：标准箭头（点击切换实心三角）",
                                };
                                sec = sec
                                    .when(style_tool == AnnotationTool::Arrow, |el| {
                                        el.child(
                                            Button::new("ov-atype")
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::ArrowUpRight)
                                                .tooltip(at_tip)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.arrow_type = next_at;
                                                    this.apply_style_to_selected_ann(|a| {
                                                        if let AnnotationShape::Arrow { arrow_type, .. } =
                                                            &mut a.shape
                                                        {
                                                            *arrow_type = next_at;
                                                        }
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("ov-ahead")
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Play)
                                                .tooltip(hd_tip)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.end_head = next_hd;
                                                    this.apply_style_to_selected_ann(|a| {
                                                        if let AnnotationShape::Arrow { end_head, .. } =
                                                            &mut a.shape
                                                        {
                                                            *end_head = next_hd;
                                                        }
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                        .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xffffff26)))
                                    })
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
                            AnnotationTool::Picker => {
                                let mut fmts = div().flex().items_center().gap(px(2.0));
                                for (idx, (fmt, lbl)) in [
                                    (ColorCopyFormat::Hex, "HEX"),
                                    (ColorCopyFormat::Rgb, "RGB"),
                                    (ColorCopyFormat::Hsl, "HSL"),
                                    (ColorCopyFormat::Hsv, "HSV"),
                                    (ColorCopyFormat::Css, "CSS"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let mut b = Button::new(("ov-pfmt", idx)).xsmall().label(lbl);
                                    b = if self.picker_format == fmt { b.primary() } else { b.ghost() };
                                    fmts = fmts.child(b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.picker_format = fmt;
                                        this.persist_current_tool_style();
                                        cx.notify();
                                    })));
                                }
                                let col_copy = color_label.clone();
                                sec = sec
                                    .child(
                                        div()
                                            .w(px(16.0))
                                            .h(px(16.0))
                                            .rounded(px(4.0))
                                            .bg(rgba_to_hsla([cr, cg, cb, 255]))
                                            .border_1()
                                            .border_color(rgba(0xffffff66)),
                                    )
                                    .child(fmts)
                                    .child(
                                        Button::new("ov-pcopy")
                                            .xsmall()
                                            .primary()
                                            .icon(IconName::Copy)
                                            .tooltip("复制当前色值")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                                    let _ = cb.set_text(col_copy.clone());
                                                    this.ocr_status = format!("已复制颜色：{col_copy}");
                                                    cx.notify();
                                                }
                                            })),
                                    );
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
        let qr_items = self.qr_results.clone();
        let show_top_notice = !self.ocr_status.is_empty() || (show_hints && sel.is_none());

        div()
            .relative()
            .size_full()
            .cursor(overlay_cursor)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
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
                if this.text_editor_pos.is_some() {
                    // E3-02: Plain Enter commits; Shift+Enter / Ctrl+Enter insert newline inside Textarea; Esc cancels
                    if ev.keystroke.key.as_str() == "enter"
                        && !ev.keystroke.modifiers.shift
                        && !ev.keystroke.modifiers.control
                        && !ev.keystroke.modifiers.alt
                    {
                        this.commit_text_editor(window, cx);
                    } else if ev.keystroke.key.as_str() == "escape" {
                        this.text_editor_pos = None;
                        this.editing_text_id = None;
                        cx.notify();
                    }
                    return;
                }
                // V4 S06: Do not steal keyboard events while editing size/custom-ratio inputs
                if this.show_size_popover {
                    if ev.keystroke.key.as_str() == "escape" {
                        this.show_size_popover = false;
                        this.size_input_err = None;
                        cx.notify();
                    }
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
                let px_step = (1.0 / scale).max(0.5);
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
                        if let Some(s) = &mut this.selection {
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
                            *s = SelectionRect {
                                x0: l,
                                y0: t,
                                x1: r,
                                y1: b,
                            };
                            cx.notify();
                        }
                    }
                    "s" if ctrl && !shift => this.action_save(window, cx),
                    "t" if ctrl && !shift => this.action_pin(window, cx),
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
                                match arboard::Clipboard::new()
                                    .map_err(|e| e.to_string())
                                    .and_then(|mut cb| cb.set_text(orig_txt.clone()).map_err(|e| e.to_string()))
                                {
                                    Ok(()) => this.ocr_status = "已复制原文".into(),
                                    Err(e) => this.ocr_status = format!("复制原文失败：{e}"),
                                }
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
                                match arboard::Clipboard::new()
                                    .map_err(|e| e.to_string())
                                    .and_then(|mut cb| cb.set_text(tr_txt.clone()).map_err(|e| e.to_string()))
                                {
                                    Ok(()) => this.ocr_status = "已复制译文".into(),
                                    Err(e) => this.ocr_status = format!("复制译文失败：{e}"),
                                }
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
                    "2" | "@" if !ctrl && !alt => this.select_tool(AnnotationTool::Ellipse, cx),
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
                    "o" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Ellipse, cx),
                    "d" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Diamond, cx),
                    "a" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Arrow, cx),
                    "l" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Line, cx),
                    "p" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Pen, cx),
                    "h" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Highlighter, cx),
                    "m" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Mosaic, cx),
                    "t" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Text, cx),
                    "n" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::StepNumber, cx),
                    "e" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Eraser, cx),
                    "i" if !ctrl && !alt && !shift => this.select_tool(AnnotationTool::Picker, cx),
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
                    this.cursor_pos = (x, y);
                    this.show_size_popover = false;

                    if this.text_editor_pos.is_some() {
                        this.commit_text_editor(window, cx);
                    }

                    // Space-hold temporary selection pan in any tool
                    if this.space_pan_active {
                        if let Some(s) = this.selection {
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
                        this.pending_first_pick = Some(PendingFirstPick {
                            start_x: x,
                            start_y: y,
                            candidate: this.hovered_candidate,
                        });
                        this.selecting = false;
                    } else if this.tool == AnnotationTool::Select {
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
                                this.sel_drag = Some(SelectionDrag {
                                    handle,
                                    orig: norm,
                                    start_x: x,
                                    start_y: y,
                                    started: false,
                                });
                            } else {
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
                                arrow_type: this.arrow_type,
                                start_head: AnnotationArrowhead::None,
                                end_head: this.end_head,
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
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                let x = f32::from(ev.position.x);
                let y = f32::from(ev.position.y);
                this.cursor_pos = (x, y);
                if let Some(drag) = &mut this.ann_drag {
                    let dx = x - drag.start_x;
                    let dy = y - drag.start_y;
                    if !drag.moved && (dx.abs() > 2.0 || dy.abs() > 2.0) {
                        this.annotations.checkpoint();
                        drag.moved = true;
                    }
                    if drag.moved {
                        let id = drag.id;
                        let handle = drag.handle;
                        let orig = drag.orig.clone();
                        if let Some(ann) = this.annotations.get_mut(id) {
                            resize_annotation_from_snapshot(ann, &orig, handle, dx, dy);
                        }
                    }
                } else if let Some(mut drag) = this.sel_drag {
                    // V4 S04: If button was released outside overlay, roll back cleanly
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.sel_drag = None;
                        this.selection = Some(SelectionRect {
                            x0: drag.orig.0,
                            y0: drag.orig.1,
                            x1: drag.orig.2,
                            y1: drag.orig.3,
                        });
                        cx.notify();
                        return;
                    }
                    let dx = x - drag.start_x;
                    let dy = y - drag.start_y;
                    // V4 S02: Only start selection preview once pointer moves strictly > 3 logical px
                    if !drag.started && (dx * dx + dy * dy).sqrt() > 3.0 {
                        drag.started = true;
                        this.sel_drag = Some(drag);
                    }
                    if drag.started {
                        let (l, t, r, b) = apply_selection_drag_constrained(
                            drag.handle,
                            drag.orig,
                            dx,
                            dy,
                            cap_w,
                            cap_h,
                            this.custom_aspect_ratio.or_else(|| this.aspect_preset.ratio()),
                        );
                        this.selection = Some(SelectionRect {
                            x0: l,
                            y0: t,
                            x1: r,
                            y1: b,
                        });
                    }
                } else if let Some(pending) = this.pending_first_pick {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.pending_first_pick = None;
                        cx.notify();
                        return;
                    }
                    let dx = x - pending.start_x;
                    let dy = y - pending.start_y;
                    // V4 S01: Transition from candidate pick to manual free-drag only when movement > 3 logical px
                    if (dx * dx + dy * dy).sqrt() > 3.0 {
                        this.pending_first_pick = None;
                        this.selecting = true;
                        this.selection = Some(SelectionRect {
                            x0: pending.start_x,
                            y0: pending.start_y,
                            x1: x,
                            y1: y,
                        });
                    }
                } else if this.selecting {
                    if let Some(sel) = &mut this.selection {
                        sel.x1 = x;
                        sel.y1 = y;
                    }
                } else if this.tool == AnnotationTool::Eraser {
                    let hit = hit_test_annotation(this.annotations.items(), x, y, 8.0);
                    if this.erasing_drag {
                        if let Some(id) = hit {
                            let (start, _, renumber) = this.number_experience();
                            this.annotations.remove_by_id(id, renumber, start);
                            this.eraser_hover_id = None;
                        }
                    } else {
                        this.eraser_hover_id = hit;
                    }
                } else if let Some(shape) = &mut this.active_shape {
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
                        AnnotationShape::Pen { points }
                        | AnnotationShape::Highlighter { points } => points.push((x, y)),
                        AnnotationShape::StepNumber { .. } | AnnotationShape::Text { .. } => {}
                    }
                } else if this.selection.is_none() {
                    this.hovered_candidate = this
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
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.erasing_drag = false;
                    if this.ann_drag.is_some() {
                        this.ann_drag = None;
                    } else if let Some(drag) = this.sel_drag.take() {
                        // V4 S02/S04: Only commit & invalidate OCR if selection actually moved/resized
                        let changed = drag.started
                            && this.selection.is_some_and(|s| {
                                let n = s.normalized();
                                (n.0 - drag.orig.0).abs() > 0.5
                                    || (n.1 - drag.orig.1).abs() > 0.5
                                    || (n.2 - drag.orig.2).abs() > 0.5
                                    || (n.3 - drag.orig.3).abs() > 0.5
                            });
                        if changed {
                            this.last_drag_commit_at = Some(std::time::Instant::now());
                            this.invalidate_async_recognition();
                        }
                    } else if let Some(pending) = this.pending_first_pick.take() {
                        // V4 S01: Click / micro-jitter (<= 3px) adopts the candidate snapshotted at mouse-down
                        if let Some((l, t, r, b)) = pending.candidate {
                            this.selection = Some(SelectionRect {
                                x0: l,
                                y0: t,
                                x1: r,
                                y1: b,
                            });
                            this.invalidate_async_recognition();
                        }
                        if this.selection.is_some() {
                            match this.capture.mode {
                                CaptureMode::QuickOcr => {
                                    this.action_ocr(true, false, false, window, cx);
                                    return;
                                }
                                CaptureMode::OcrMarkdown => {
                                    this.action_ocr(true, false, true, window, cx);
                                    return;
                                }
                                CaptureMode::SavePath => {
                                    this.action_save_and_copy_path(window, cx);
                                    return;
                                }
                                CaptureMode::Screenshot => {}
                            }
                        }
                    } else if this.selecting {
                        this.selecting = false;
                        this.last_drag_commit_at = Some(std::time::Instant::now());
                        this.invalidate_async_recognition();
                        if let Some(sel) = this.selection {
                            let (w, h) = sel.size();
                            if w < 8.0 && h < 8.0 {
                                this.selection = None;
                            }
                        }
                        if this.selection.is_some() {
                            match this.capture.mode {
                                CaptureMode::QuickOcr => {
                                    this.action_ocr(true, false, false, window, cx);
                                    return;
                                }
                                CaptureMode::OcrMarkdown => {
                                    this.action_ocr(true, false, true, window, cx);
                                    return;
                                }
                                CaptureMode::SavePath => {
                                    this.action_save_and_copy_path(window, cx);
                                    return;
                                }
                                CaptureMode::Screenshot => {}
                            }
                        }
                    } else if let Some(shape) = this.active_shape.take() {
                        let ann = this.make_annotation(shape);
                        this.annotations.push(ann);
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(img(self.bg_image.clone()).size_full()),
            )
            .child(div().absolute().inset_0().child(overlay_canvas))
            .child(live_overlays)
            .when_some(mag_info_el, |this, el| this.child(el))
            .when_some(size_badge_el, |this, el| this.child(el))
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
            .when(!qr_items.is_empty(), |this| {
                // E3-06: Per-item multi-QR results floating card with individual Copy & Open Link
                let joined_all = qr_items.join("\n");
                let mut rows = div().flex().flex_col().gap_1p5();
                for (q_idx, payload) in qr_items.iter().enumerate() {
                    let text_copy = payload.clone();
                    let is_url =
                        payload.starts_with("http://") || payload.starts_with("https://");
                    let url_open = payload.clone();
                    let preview: String = payload.chars().take(64).collect();
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(6.0))
                            .bg(rgba(0x1e293bd8))
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(rgb(0xf4f4f5))
                                    .child(format!("{}. {}", q_idx + 1, preview)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(("ov-qr-copy", q_idx))
                                            .xsmall()
                                            .ghost()
                                            .label("复制")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                match arboard::Clipboard::new()
                                                    .map_err(|e| e.to_string())
                                                    .and_then(|mut cb| {
                                                        cb.set_text(text_copy.clone())
                                                            .map_err(|e| e.to_string())
                                                    }) {
                                                    Ok(()) => {
                                                        this.ocr_status =
                                                            format!("已复制第 {} 条二维码内容", q_idx + 1);
                                                    }
                                                    Err(e) => {
                                                        this.ocr_status = format!("复制失败：{e}");
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .when(is_url, |d| {
                                        d.child(
                                            Button::new(("ov-qr-open", q_idx))
                                                .xsmall()
                                                .primary()
                                                .label("打开链接")
                                                .on_click(move |_, _, _| {
                                                    let _ = shell::open_external_url(&url_open);
                                                }),
                                        )
                                    }),
                            ),
                    );
                }
                this.child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .top(px(50.0))
                        .w(px(420.0))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded(px(10.0))
                        .bg(rgba(0x121a24f0))
                        .border_1()
                        .border_color(rgba(0xffffff2c))
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xf4f4f5))
                                        .child(format!("识别到 {} 个二维码", qr_items.len())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("ov-qr-copy-all")
                                                .xsmall()
                                                .label("复制全部")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    match arboard::Clipboard::new()
                                                        .map_err(|e| e.to_string())
                                                        .and_then(|mut cb| {
                                                            cb.set_text(joined_all.clone())
                                                                .map_err(|e| e.to_string())
                                                        }) {
                                                        Ok(()) => {
                                                            this.ocr_status = "已复制全部二维码内容".into();
                                                        }
                                                        Err(e) => {
                                                            this.ocr_status = format!("复制全部失败：{e}");
                                                        }
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("ov-qr-close")
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::X)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.qr_results.clear();
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(rows),
                )
            })
            .when_some(text_editor_el, |this, el| this.child(el))
            .when_some(ocr_panel_el, |this, el| this.child(el))
            .when_some(toolbar_el, |this, (prim, sec_opt)| {
                this.child(prim).when_some(sec_opt, |d, sec| d.child(sec))
            })
    }
}
