#[path = "capture_text.rs"]
mod text;

use crate::capture_translate_layout::{
    TranslationOverlayState, build_translation_overlay_blocks, cluster_ocr_blocks,
};
use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{
    AppServices, LongCaptureLaunchRequest, OcrRecognizedBlock, RecordLaunchRequest,
    TranslatedBlockItem, TranslationLangKind, make_valid_pin_id,
};
use canvas_bridge::protocol::{
    CanvasMode, CanvasPointerEvent, CanvasViewEvent, DraftPreview, FrameSource, OcrOverlayBlock,
    RectF, SessionPort, ViewportState,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use core_session::SpotlightShape;
use core_session::capture_doc::{
    ocr_physical_px_to_world_rect, snap_endpoint_angle,
};
use storage::color_format::{ColorFormatEntry, normalize_color_formats};
use storage::config::{WatermarkConfig, WatermarkPosition};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Colorize as _, Icon, Selectable as _, Sizable as _, Size, StyledExt as _, WindowExt as _,
    h_flex, notification::Notification, v_flex,
};
use gpui_kit::gpui::{
    Anchor, AppContext as _, Bounds, Context, CursorStyle, Div, Entity, FocusHandle, Focusable as _,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    ScrollDelta, ScrollEvent, Styled, Subscription, Task, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, rgb, rgba, size, transparent_black,
};
use platform_win32::capture::capture::{
    ActiveScreen, blend_cursor_onto_bgra, print_png_via_windows_shell, refresh_screen_bgra,
};
use platform_win32::capture::cursor_capture::CursorCapture;
use platform_win32::capture::dxgi_capture::shared_capture_manager;
use platform_win32::capture::element_detection::{
    ElementDetectMeta, clear_element_cache, query_elements_meta_blocking,
    refine_candidates_with_visual, try_query_cached_elements,
};
use platform_win32::capture::window_candidates;
use platform_win32::clipboard::quick_paste::QuickPaste;
use storage::capture_presets::{
    CaptureBeautifyConfig, CaptureBehaviorConfig, CaptureBorderMode, CaptureMouseAction,
    CustomCaptureParams, GuidesMode, SavedCropRegion, UiDetectMode, push_crop_region_history,
};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use recorder::{CropRect, MonitorRect};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static PIN_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq)]
pub enum CaptureIntent {
    Normal,
    Custom(CustomCaptureParams),
    /// P08：贴图原地标注模式（标注完成后写回原贴图并关闭覆盖层）
    AnnotatePin {
        pin_id: String,
        rect_phys: [i32; 4],
    },
}

fn capture_icon(action: ActionIcon) -> Icon {
    thread_local! {
        static ICONS: std::cell::RefCell<std::collections::HashMap<String, Icon>> = Default::default();
    }
    let name = icon(action);
    let path = name.path();
    ICONS.with_borrow_mut(|cache| {
        cache
            .entry(path.to_string())
            .or_insert_with(|| {
                let Some(svg) = gpui_kit::assets::AllAssets::get(path.as_ref()) else {
                    return Icon::new(name);
                };
                let bold = String::from_utf8_lossy(svg.data.as_ref())
                    .replace(r#"stroke-width="2""#, r#"stroke-width="2.8""#);
                Icon::new(name).data(bold.as_bytes())
            })
            .clone()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTool {
    Crop,
    Select,
    Brush,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Spotlight,
    Text,
    Watermark,
    Step,
    Mosaic,
    Eraser,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureKeyAction {
    None,
    CancelInlineText,
    ClearOcrOrQr,
    ExitAnnotationToolOrSelection,
    ClearCrop,
    CloseWindow,
    DeleteSelectedNodes,
    NudgeCursor(i32, i32),
    AdjustCropMove(i32, i32),
    AdjustCropShrink(i32, i32),
    AdjustCropExpand(i32, i32),
    SelectAllScreen,
    ToggleUiDetectMode,
    ToggleToolbarVisibility,
    RefreshCapture,
    ToggleCursorOverlay,
    HistoryCropPrev,
    HistoryCropNext,
    HistoryImagePrev,
    HistoryImageNext,
    ToggleShortcutHelp,
    CopyLoupeColor,
    PickAnnotationColor,
    CopyLoupeCoords,
    ToggleLoupeFormat,
    ToggleLoupeCoordMode,
    SelectSpotlightTool,
    SelectWatermarkTool,
    CopyCapture,
    SaveCapture,
    QuickSaveCapture,
    PrintCapture,
    PinCapture,
    PinWindowPip,
    StartLongCapture,
    Undo,
    Redo,
}

/// 截图窗口全局按键路由状态机（非原位文字编辑态调用）：
/// - `Esc` 退出截图、`F1` 快捷键提示、`F5` 刷新截图、`` ` `` 光标显隐；
/// - `Ctrl+A` 选当前屏/全部屏幕、`Ctrl+C` 复制、`Ctrl+S` 保存、`Ctrl+Shift+S` 快速保存、`Ctrl+P` 打印、`Ctrl+T` 贴图；
/// - `Tab` 预选态切换窗口/元素定位、`Space` 选区态显隐工具栏、`R`/`Shift+R` 选框历史、`,`/`.` 截图历史；
/// - `Shift+0` 切换聚光灯、`Shift+-` 切换水印；
/// - 方向键：预选态 1px 微调光标，选区态 1px 移动选区、`Shift+方向键` 收缩边、`Ctrl+方向键` 扩展边；
/// - `WASD`（任意态）1px 微调光标、`P` 切换坐标系、`Alt+C` 复制坐标、`C` 标注吸色或复制色值、`Shift` 切色值格式。
#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_capture_key_action(
    key: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    _has_pending_text: bool,
    _has_ocr_or_qr: bool,
    in_annotation_tool: bool,
    has_selected_node: bool,
    _has_crop: bool,
    crop_confirmed: bool,
) -> CaptureKeyAction {
    if key == "escape" {
        return CaptureKeyAction::CloseWindow;
    }
    if key == "f1" {
        return CaptureKeyAction::ToggleShortcutHelp;
    }
    if key == "f5" {
        return CaptureKeyAction::RefreshCapture;
    }
    if key == "`" || key == "~" {
        return CaptureKeyAction::ToggleCursorOverlay;
    }
    if ctrl {
        if crop_confirmed && !in_annotation_tool {
            match key {
                "up" | "arrowup" => return CaptureKeyAction::AdjustCropExpand(0, -1),
                "down" | "arrowdown" => return CaptureKeyAction::AdjustCropExpand(0, 1),
                "left" | "arrowleft" => return CaptureKeyAction::AdjustCropExpand(-1, 0),
                "right" | "arrowright" => return CaptureKeyAction::AdjustCropExpand(1, 0),
                _ => {}
            }
        }
        return match key {
            "a" | "A" => CaptureKeyAction::SelectAllScreen,
            "c" | "C" => CaptureKeyAction::CopyCapture,
            "s" | "S" if shift => CaptureKeyAction::QuickSaveCapture,
            "s" | "S" => CaptureKeyAction::SaveCapture,
            "p" | "P" => CaptureKeyAction::PrintCapture,
            "t" | "T" => CaptureKeyAction::PinCapture,
            "z" | "Z" if shift => CaptureKeyAction::Redo,
            "z" | "Z" => CaptureKeyAction::Undo,
            "y" | "Y" => CaptureKeyAction::Redo,
            _ => CaptureKeyAction::None,
        };
    }
    if alt {
        return match key {
            "c" | "C" => CaptureKeyAction::CopyLoupeCoords,
            "w" | "W" => CaptureKeyAction::PinWindowPip,
            _ => CaptureKeyAction::None,
        };
    }
    if shift && crop_confirmed {
        match key {
            "0" | ")" => return CaptureKeyAction::SelectSpotlightTool,
            "-" | "_" => return CaptureKeyAction::SelectWatermarkTool,
            "r" | "R" => return CaptureKeyAction::HistoryCropNext,
            "up" | "arrowup" if !in_annotation_tool => {
                return CaptureKeyAction::AdjustCropShrink(0, -1);
            }
            "down" | "arrowdown" if !in_annotation_tool => {
                return CaptureKeyAction::AdjustCropShrink(0, 1);
            }
            "left" | "arrowleft" if !in_annotation_tool => {
                return CaptureKeyAction::AdjustCropShrink(-1, 0);
            }
            "right" | "arrowright" if !in_annotation_tool => {
                return CaptureKeyAction::AdjustCropShrink(1, 0);
            }
            _ => {}
        }
    }
    if matches!(key, "backspace" | "delete") && has_selected_node {
        return CaptureKeyAction::DeleteSelectedNodes;
    }
    match key {
        "tab" if !crop_confirmed => return CaptureKeyAction::ToggleUiDetectMode,
        "space" if crop_confirmed => return CaptureKeyAction::ToggleToolbarVisibility,
        "l" | "L" if crop_confirmed && !in_annotation_tool => {
            return CaptureKeyAction::StartLongCapture;
        }
        "r" | "R" if !shift => return CaptureKeyAction::HistoryCropPrev,
        "r" | "R" if shift => return CaptureKeyAction::HistoryCropNext,
        "," => return CaptureKeyAction::HistoryImagePrev,
        "." => return CaptureKeyAction::HistoryImageNext,
        "w" | "W" => return CaptureKeyAction::NudgeCursor(0, -1),
        "s" | "S" => return CaptureKeyAction::NudgeCursor(0, 1),
        "a" | "A" => return CaptureKeyAction::NudgeCursor(-1, 0),
        "d" | "D" => return CaptureKeyAction::NudgeCursor(1, 0),
        "p" | "P" => return CaptureKeyAction::ToggleLoupeCoordMode,
        "c" | "C" => {
            return if crop_confirmed && in_annotation_tool {
                CaptureKeyAction::PickAnnotationColor
            } else {
                CaptureKeyAction::CopyLoupeColor
            };
        }
        "shift" => return CaptureKeyAction::ToggleLoupeFormat,
        _ => {}
    }
    if !crop_confirmed {
        return match key {
            "up" | "arrowup" => CaptureKeyAction::NudgeCursor(0, -1),
            "down" | "arrowdown" => CaptureKeyAction::NudgeCursor(0, 1),
            "left" | "arrowleft" => CaptureKeyAction::NudgeCursor(-1, 0),
            "right" | "arrowright" => CaptureKeyAction::NudgeCursor(1, 0),
            _ => CaptureKeyAction::None,
        };
    }
    if crop_confirmed && !in_annotation_tool {
        match key {
            "up" | "arrowup" => return CaptureKeyAction::AdjustCropMove(0, -1),
            "down" | "arrowdown" => return CaptureKeyAction::AdjustCropMove(0, 1),
            "left" | "arrowleft" => return CaptureKeyAction::AdjustCropMove(-1, 0),
            "right" | "arrowright" => return CaptureKeyAction::AdjustCropMove(1, 0),
            _ => {}
        }
    }
    if key == "enter" && crop_confirmed {
        CaptureKeyAction::CopyCapture
    } else {
        CaptureKeyAction::None
    }
}

/// 按当前启用的颜色格式列表格式化像素色值，返回 `(格式名, 色值文案)`。
pub(crate) fn format_loupe_with_entries(
    rgb: [u8; 3],
    entries: &[ColorFormatEntry],
    format_index: usize,
) -> (String, String) {
    let enabled: Vec<&ColorFormatEntry> = entries.iter().filter(|e| e.enabled).collect();
    if let Some(entry) = enabled.get(format_index % enabled.len().max(1)) {
        return (entry.name.clone(), entry.format_rgb(rgb));
    }
    (
        "#HEX".into(),
        format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]),
    )
}

/// 计算放大镜显示的坐标 `(x, y)` 与是否处于选区相对坐标系。
pub(crate) fn compute_loupe_coords(
    phys_x: i32,
    phys_y: i32,
    crop: Option<RectF>,
    scale_factor: f32,
    prefer_relative: bool,
) -> (i32, i32, bool) {
    if prefer_relative {
        if let Some(c) = crop {
            let cx = (c.x * scale_factor).round() as i32;
            let cy = (c.y * scale_factor).round() as i32;
            return (phys_x - cx, phys_y - cy, true);
        }
    }
    (phys_x, phys_y, false)
}

/// 格式化取色放大镜像素色值（默认 `#rrggbb` 小写 HEX，支持切换大写 HEX 或 `RGB(r, g, b)`）。
#[cfg(test)]
pub(crate) fn format_loupe_color(rgb: [u8; 3], use_rgb: bool, uppercase: bool) -> String {
    if use_rgb {
        format!("RGB({}, {}, {})", rgb[0], rgb[1], rgb[2])
    } else if uppercase {
        format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
    } else {
        format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
    }
}

/// 方向键 1px 移动物理光标并严格钳制在当前显示器物理边界内。
pub(crate) fn step_cursor_phys(
    cur: (i32, i32),
    dx: i32,
    dy: i32,
    origin: (i32, i32),
    size: (u32, u32),
) -> (i32, i32) {
    let max_x = origin.0.saturating_add(size.0.saturating_sub(1) as i32);
    let max_y = origin.1.saturating_add(size.1.saturating_sub(1) as i32);
    (
        cur.0.saturating_add(dx).clamp(origin.0, max_x),
        cur.1.saturating_add(dy).clamp(origin.1, max_y),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineTextKeyAction {
    PassToIme,
    Commit,
    Cancel,
    NewlineOrEdit,
}

/// PS 式原位文字输入按键状态机（中文 IME 组合态优先放行，防止拼写选词时误提交/误取消）。
pub(crate) fn decide_inline_text_key_action(
    key: &str,
    ctrl: bool,
    is_composing: bool,
) -> InlineTextKeyAction {
    if is_composing {
        return InlineTextKeyAction::PassToIme;
    }
    match key {
        "escape" => InlineTextKeyAction::Cancel,
        "enter" if ctrl => InlineTextKeyAction::Commit,
        _ => InlineTextKeyAction::NewlineOrEdit,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MosaicMode {
    Pixelate,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureAsyncOp {
    Copy,
    Save,
    Pin,
    Translate,
    Qr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarPlacement {
    Below,
    Above,
    InsideBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CropDragKind {
    Create,
    Move,
    ResizeNW,
    ResizeN,
    ResizeNE,
    ResizeE,
    ResizeSE,
    ResizeS,
    ResizeSW,
    ResizeW,
}

#[derive(Debug, Clone, Copy)]
struct CropInteraction {
    kind: CropDragKind,
    start_screen: [f32; 2],
    initial_crop: RectF,
}

#[derive(Debug, Clone)]
enum AnnotationDrag {
    Shape {
        tool: CaptureTool,
        start_world: [f32; 2],
        last_world: [f32; 2],
    },
    Freehand {
        points: Vec<[f32; 2]>,
    },
    MoveText {
        node_id: u64,
        start_world: [f32; 2],
        initial_pos: [f32; 2],
        moved: bool,
    },
}

#[derive(Debug, Clone)]
struct PendingTextAnchor {
    screen_pos: [f32; 2],
    world_pos: [f32; 2],
    editing_node_id: Option<u64>,
    is_step: bool,
    font_family: String,
}

/// 按当前多行文本最长行估算 `AutoWidth` 无框原位输入框宽度（绝不因窄容器强制折行）。
pub(crate) fn compute_inline_text_width(text: &str, font_size: f32, max_w: f32) -> f32 {
    let fs = font_size.clamp(10.0, 192.0);
    let max_line_px = text
        .split('\n')
        .map(|line| {
            line.chars()
                .map(|c| if c.is_ascii() { fs * 0.62 } else { fs * 1.08 })
                .sum::<f32>()
        })
        .fold(0.0_f32, f32::max);
    let min_w = (fs * 4.5).clamp(84.0, 220.0);
    (max_line_px + fs * 1.6 + 24.0)
        .max(min_w)
        .min(max_w.max(min_w))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum HorizontalAnchor {
    /// 对称居中槽位：`[left, left + width]` 的中点严格等于 `crop.x + crop.w * 0.5`，
    /// 配合 `v_flex().items_center()` 让主工具栏与二级属性条彼此居中且精准对齐选区水平中线。
    CenterSlot { left: f32, width: f32 },
    /// 贴近屏幕左缘时按左边界钳制，仍由 `v_flex().items_center()` 保持主/二级条彼此居中。
    ClampLeft { left: f32, max_width: f32 },
    /// 贴近屏幕右缘时按右边界钳制，仍由 `v_flex().items_center()` 保持主/二级条彼此居中。
    ClampRight { right: f32, max_width: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CaptureToolbarLayout {
    horizontal: HorizontalAnchor,
    top: f32,
    max_bar_width: f32,
    stack_height: f32,
    wrapped: bool,
    placement: ToolbarPlacement,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum StatusPillLayout {
    TopLeft { left: f32, top: f32, max_w: f32 },
    TopRightAnchored { right: f32, top: f32, max_w: f32 },
}

const HUD_MARGIN: f32 = 8.0;
const HUD_GAP: f32 = 8.0;
const HUD_BTN_W: f32 = 28.0;
const HUD_BTN_GAP: f32 = 4.0;
const HUD_SEP_W: f32 = 9.0;
const HUD_PAD_X: f32 = 16.0;
const HUD_SINGLE_ROW_H: f32 = 38.0;
const HUD_TWO_ROW_H: f32 = 72.0;
const HUD_SECONDARY_ROW_H: f32 = 36.0;
const CAPTURE_TOOLBAR_BUTTONS: usize = 22;
const CAPTURE_TOOLBAR_SEPARATORS: usize = 3;
const HANDLE_HIT_RADIUS: f32 = 10.0;
pub(crate) const AUTO_OCR_DEBOUNCE_MS: u64 = 60;

const STROKE_WIDTH_PRESETS: &[(f32, &str)] = &[(2.0, "细"), (4.0, "中"), (7.0, "粗")];
const SPOTLIGHT_STROKE_PRESETS: &[(f32, &str)] = &[(2.0, "2"), (4.0, "4"), (6.0, "6")];
const MOSAIC_SIZE_PRESETS: &[(f32, &str)] = &[(8.0, "细"), (14.0, "中"), (22.0, "粗")];
const ERASER_RADIUS_PRESETS: &[(f32, &str)] = &[(8.0, "小"), (16.0, "中"), (28.0, "大")];

fn capture_featured_colors() -> Vec<Hsla> {
    [
        0xEF4444u32, // 默认红
        0xF59E0B,    // 琥珀黄
        0x3B82F6,    // 亮蓝
        0x22C55E,    // 翠绿
        0x111827,    // 墨黑
        0xFFFFFF,    // 纯白
        0xA855F7,    // 紫色
        0x06B6D4,    // 青色
    ]
    .into_iter()
    .map(|hex| rgb(hex).into())
    .collect()
}

fn parse_hex_u32_rgba(hex: &str) -> u32 {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return (v << 8) | 0xFF;
        }
    } else if s.len() == 8 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return v;
        }
    }
    0xEF44_44FF
}

fn parse_hex_to_hsla(hex: &str) -> Hsla {
    let rgba = parse_hex_u32_rgba(hex);
    rgb(rgba >> 8).into()
}

/// 根据选区水平中线整体居中定位主工具栏 + 二级属性栏纵向栈，
/// 按「选区下方 → 选区上方 → 选区内底部」自动翻转并严格钳制在当前显示器工作区内。
fn compute_capture_toolbar_layout(
    crop: RectF,
    viewport_w: f32,
    viewport_h: f32,
    button_count: usize,
    separator_count: usize,
    has_secondary: bool,
) -> CaptureToolbarLayout {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let avail_w = (vw - HUD_MARGIN * 2.0).max(160.0);

    let natural_w = HUD_PAD_X + 26.0 // 拖动把手及其间距，不计入工具按钮数。
        + (button_count as f32) * HUD_BTN_W
        + (button_count.saturating_sub(1) as f32) * HUD_BTN_GAP
        + (separator_count as f32) * HUD_SEP_W;

    let (max_bar_width, main_h, wrapped) = if natural_w <= avail_w {
        (natural_w, HUD_SINGLE_ROW_H, false)
    } else {
        let two_row_w = ((natural_w * 0.56).max(260.0)).min(avail_w);
        (two_row_w, HUD_TWO_ROW_H, true)
    };

    let stack_height = if has_secondary {
        main_h + HUD_GAP + HUD_SECONDARY_ROW_H
    } else {
        main_h
    };

    let crop_center_x = (crop.x + crop.w * 0.5).clamp(HUD_MARGIN, vw - HUD_MARGIN);
    let left_room = (crop_center_x - HUD_MARGIN).max(0.0);
    let right_room = (vw - HUD_MARGIN - crop_center_x).max(0.0);
    let needed_half = max_bar_width * 0.5;
    let horizontal = if left_room >= needed_half && right_room >= needed_half {
        let slot_half = left_room.min(right_room);
        HorizontalAnchor::CenterSlot {
            left: crop_center_x - slot_half,
            width: slot_half * 2.0,
        }
    } else if left_room < right_room {
        HorizontalAnchor::ClampLeft {
            left: HUD_MARGIN,
            max_width: avail_w,
        }
    } else {
        HorizontalAnchor::ClampRight {
            right: HUD_MARGIN,
            max_width: avail_w,
        }
    };

    let max_top = (vh - stack_height - HUD_MARGIN).max(HUD_MARGIN);
    let below = crop.y + crop.h + HUD_GAP;
    let above = crop.y - stack_height - HUD_GAP;

    let (top, placement) = if below + stack_height + HUD_MARGIN <= vh {
        (below.clamp(HUD_MARGIN, max_top), ToolbarPlacement::Below)
    } else if above >= HUD_MARGIN {
        (above.clamp(HUD_MARGIN, max_top), ToolbarPlacement::Above)
    } else {
        let inside = (crop.y + crop.h - stack_height - HUD_GAP).clamp(HUD_MARGIN, max_top);
        (inside, ToolbarPlacement::InsideBottom)
    };

    CaptureToolbarLayout {
        horizontal,
        top,
        max_bar_width,
        stack_height,
        wrapped,
        placement,
    }
}

/// 计算状态提示胶囊位置：
/// 选区确定后采用严格右边界锚定（`right = viewport_w - anchor_right`），
/// 确保无论文案长短都严丝合缝贴齐选区框右上角，贴边时向内钳制，窄选区时避让左上角尺寸徽章。
fn compute_status_pill_layout(
    crop: Option<RectF>,
    size_badge_rect: Option<(f32, f32, f32, f32)>,
    pill_h: f32,
    viewport_w: f32,
    viewport_h: f32,
) -> StatusPillLayout {
    let vw = viewport_w.max(200.0);
    let vh = viewport_h.max(160.0);
    let max_top = (vh - pill_h - HUD_MARGIN).max(HUD_MARGIN);

    let Some(c) = crop else {
        return StatusPillLayout::TopLeft {
            left: HUD_MARGIN + 4.0,
            top: HUD_MARGIN + 4.0,
            max_w: (vw - HUD_MARGIN * 2.0 - 8.0).clamp(140.0, 380.0),
        };
    };

    let min_pill_w = 112.0_f32.min((vw - HUD_MARGIN * 2.0).max(60.0));
    let anchor_right = (c.x + c.w).clamp(HUD_MARGIN + min_pill_w, vw - HUD_MARGIN);
    let right = (vw - anchor_right).max(HUD_MARGIN);
    let mut top = if c.y >= pill_h + HUD_MARGIN + 4.0 {
        c.y - pill_h - 6.0
    } else {
        (c.y + 6.0).clamp(HUD_MARGIN, max_top)
    };
    let mut max_w = (anchor_right - HUD_MARGIN).clamp(min_pill_w, 360.0);

    // 若与左上角尺寸徽章处于同一水平带：有足够宽度则直接缩减 max_w 防撞，否则下移至徽章下方并继续严格右对齐选区右缘。
    if let Some((bx, by, bw, bh)) = size_badge_rect {
        let overlaps_y = top < by + bh + 4.0 && top + pill_h > by - 4.0;
        if overlaps_y {
            let room_beside_badge = anchor_right - (bx + bw + 8.0);
            if room_beside_badge >= min_pill_w {
                max_w = room_beside_badge.min(360.0);
            } else {
                top = (by + bh + 6.0).clamp(HUD_MARGIN, max_top);
            }
        }
    }

    StatusPillLayout::TopRightAnchored {
        right,
        top: top.clamp(HUD_MARGIN, max_top),
        max_w,
    }
}

fn hit_test_crop_drag(crop: RectF, pos: [f32; 2]) -> Option<CropDragKind> {
    let x0 = crop.x;
    let y0 = crop.y;
    let x1 = crop.x + crop.w;
    let y1 = crop.y + crop.h;
    // Project onto the whole edge while keeping corner precedence.
    let xm = pos[0].clamp(x0, x1.max(x0));
    let ym = pos[1].clamp(y0, y1.max(y0));
    let handles = [
        (CropDragKind::ResizeNW, x0, y0),
        (CropDragKind::ResizeNE, x1, y0),
        (CropDragKind::ResizeSE, x1, y1),
        (CropDragKind::ResizeSW, x0, y1),
        (CropDragKind::ResizeN, xm, y0),
        (CropDragKind::ResizeE, x1, ym),
        (CropDragKind::ResizeS, xm, y1),
        (CropDragKind::ResizeW, x0, ym),
    ];
    for (kind, hx, hy) in handles {
        if (pos[0] - hx).abs() <= HANDLE_HIT_RADIUS && (pos[1] - hy).abs() <= HANDLE_HIT_RADIUS {
            return Some(kind);
        }
    }
    if pos[0] >= x0 && pos[0] <= x1 && pos[1] >= y0 && pos[1] <= y1 {
        return Some(CropDragKind::Move);
    }
    None
}

fn loupe_geometry(cursor: [f32; 2], screen: RectF, scale: f32) -> (f32, f32, f32) {
    // 11 × 11 网格每格占整数个物理像素。小屏缩减镜头，保留文字字号。
    let short = screen.w.min(screen.h) * scale;
    let density = ((short - 1080.0) / 720.0).clamp(0.0, 1.0);
    let cell = ((10.0 + 3.0 * density) * scale).round() / scale;
    let grid = cell * 11.0;
    let place = |p: f32, start: f32, len: f32, span: f32| {
        let hi = (start + len - span - 8.0).max(start + 8.0);
        let pos = if p + 16.0 <= hi { p + 16.0 } else { p - span - 16.0 };
        (pos.clamp(start + 8.0, hi) * scale).round() / scale
    };
    (place(cursor[0], screen.x, screen.w, grid + 14.0),
     place(cursor[1], screen.y, screen.h, grid + 64.0), grid)
}

fn valid_new_crop(rect: RectF) -> bool {
    rect.w >= 8.0 && rect.h >= 8.0
}

fn save_copied_capture(services: &AppServices, image: image::RgbaImage) -> Result<(), String> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    drop(image);
    let png = png.into_inner();
    let cfg = services.settings.load_settings();
    // 连续复制可能使用相同的文件名，选名和落盘必须串行。
    static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    {
        let _guard = FILE_LOCK.lock().map_err(|_| "截图文件锁损坏")?;
        let target = storage::config::ensure_unique_output_path(
            &cfg.save_directory,
            cfg.file_naming_pattern,
            "png",
        )?;
        storage::paths::write_atomic(&target, &png)?;
    }
    services.storage.history.create(&png)?;
    services.live.bump_history();
    Ok(())
}

// 按下鼠标时选区遮罩会清空悬停框。单击应使用按下时选中的元素层级。
fn clicked_candidate(chain: &[RectF], index: usize, down: [f32; 2], up: [f32; 2]) -> Option<RectF> {
    chain.get(index).copied().filter(|r| {
        point_in_rect(down, *r) && (down[0] - up[0]).hypot(down[1] - up[1]) < 8.0
    })
}

#[cfg(test)]
fn apply_crop_interaction(
    inter: CropInteraction,
    cur: [f32; 2],
    viewport_w: f32,
    viewport_h: f32,
) -> RectF {
    apply_crop_interaction_ex(inter, cur, viewport_w, viewport_h, false, false, None)
}

/// 扩展选区拖拽计算（S03）：
/// - `shift`：移动时锁定水平/垂直轴；缩放/新建时保持正方形（或 `aspect_ratio` 锁定比例）
/// - `alt`：缩放时以选区中心为基准对称调整对边
/// - `aspect_ratio`：信息栏锁定纵横比时保持 `w / h` 恒定
fn apply_crop_interaction_ex(
    inter: CropInteraction,
    cur: [f32; 2],
    viewport_w: f32,
    viewport_h: f32,
    shift: bool,
    alt: bool,
    aspect_ratio: Option<f32>,
) -> RectF {
    let vw = viewport_w.max(16.0);
    let vh = viewport_h.max(16.0);
    let dx = cur[0] - inter.start_screen[0];
    let dy = cur[1] - inter.start_screen[1];
    let init = inter.initial_crop;

    match inter.kind {
        CropDragKind::Create => {
            let x0 = inter.start_screen[0].clamp(0.0, vw);
            let y0 = inter.start_screen[1].clamp(0.0, vh);
            let mut dx_c = cur[0].clamp(0.0, vw) - x0;
            let mut dy_c = cur[1].clamp(0.0, vh) - y0;
            if shift {
                let s = dx_c.abs().max(dy_c.abs());
                dx_c = if dx_c < 0.0 { -s } else { s };
                dy_c = if dy_c < 0.0 { -s } else { s };
            }
            if alt {
                let hw = dx_c.abs();
                let hh = dy_c.abs();
                let lx = (x0 - hw).clamp(0.0, vw);
                let rx = (x0 + hw).clamp(0.0, vw);
                let ty = (y0 - hh).clamp(0.0, vh);
                let by = (y0 + hh).clamp(0.0, vh);
                RectF {
                    x: lx,
                    y: ty,
                    w: (rx - lx).abs(),
                    h: (by - ty).abs(),
                }
            } else {
                let x1 = (x0 + dx_c).clamp(0.0, vw);
                let y1 = (y0 + dy_c).clamp(0.0, vh);
                RectF {
                    x: x0.min(x1),
                    y: y0.min(y1),
                    w: (x1 - x0).abs(),
                    h: (y1 - y0).abs(),
                }
            }
        }
        CropDragKind::Move => {
            let (eff_dx, eff_dy) = if shift {
                if dx.abs() >= dy.abs() {
                    (dx, 0.0)
                } else {
                    (0.0, dy)
                }
            } else {
                (dx, dy)
            };
            let nx = (init.x + eff_dx).clamp(0.0, (vw - init.w).max(0.0));
            let ny = (init.y + eff_dy).clamp(0.0, (vh - init.h).max(0.0));
            RectF {
                x: nx,
                y: ny,
                w: init.w,
                h: init.h,
            }
        }
        kind => {
            let mut l = init.x;
            let mut t = init.y;
            let mut r = init.x + init.w;
            let mut b = init.y + init.h;
            match kind {
                CropDragKind::ResizeNW => {
                    l += dx;
                    t += dy;
                    if alt {
                        r -= dx;
                        b -= dy;
                    }
                }
                CropDragKind::ResizeN => {
                    t += dy;
                    if alt {
                        b -= dy;
                    }
                }
                CropDragKind::ResizeNE => {
                    r += dx;
                    t += dy;
                    if alt {
                        l -= dx;
                        b -= dy;
                    }
                }
                CropDragKind::ResizeE => {
                    r += dx;
                    if alt {
                        l -= dx;
                    }
                }
                CropDragKind::ResizeSE => {
                    r += dx;
                    b += dy;
                    if alt {
                        l -= dx;
                        t -= dy;
                    }
                }
                CropDragKind::ResizeS => {
                    b += dy;
                    if alt {
                        t -= dy;
                    }
                }
                CropDragKind::ResizeSW => {
                    l += dx;
                    b += dy;
                    if alt {
                        r -= dx;
                        t -= dy;
                    }
                }
                CropDragKind::ResizeW => {
                    l += dx;
                    if alt {
                        r -= dx;
                    }
                }
                _ => {}
            }
            let ratio = if shift { Some(1.0_f32) } else { aspect_ratio };
            if let Some(ratio) = ratio.filter(|v| v.is_finite() && *v > 0.01) {
                let w_now = (r - l).abs().max(8.0);
                let h_now = (b - t).abs().max(8.0);
                let target_h = (w_now / ratio).max(8.0);
                let target_w = (h_now * ratio).max(8.0);
                match kind {
                    CropDragKind::ResizeN | CropDragKind::ResizeS => {
                        let cx = (l + r) * 0.5;
                        l = cx - target_w * 0.5;
                        r = cx + target_w * 0.5;
                    }
                    CropDragKind::ResizeE | CropDragKind::ResizeW => {
                        let cy = (t + b) * 0.5;
                        t = cy - target_h * 0.5;
                        b = cy + target_h * 0.5;
                    }
                    CropDragKind::ResizeNW | CropDragKind::ResizeNE => {
                        t = b - target_h;
                    }
                    _ => {
                        b = t + target_h;
                    }
                }
            }
            let x0 = l.min(r).clamp(0.0, vw);
            let x1 = l.max(r).clamp(0.0, vw);
            let y0 = t.min(b).clamp(0.0, vh);
            let y1 = t.max(b).clamp(0.0, vh);
            RectF {
                x: x0,
                y: y0,
                w: (x1 - x0).max(8.0),
                h: (y1 - y0).max(8.0),
            }
        }
    }
}

/// 键盘方向键 1px 精调选区位置 / `Shift+方向键` 收缩对应边 / `Ctrl+方向键` 扩展对应边（S03）。
pub(crate) fn adjust_crop_rect_by_key(
    crop: RectF,
    mode: u8, // 0 = move, 1 = shrink, 2 = expand
    dx: i32,
    dy: i32,
    step_logical: f32,
    vw: f32,
    vh: f32,
) -> RectF {
    let sx = dx as f32 * step_logical;
    let sy = dy as f32 * step_logical;
    match mode {
        0 => RectF {
            x: (crop.x + sx).clamp(0.0, (vw - crop.w).max(0.0)),
            y: (crop.y + sy).clamp(0.0, (vh - crop.h).max(0.0)),
            w: crop.w,
            h: crop.h,
        },
        1 => {
            let mut l = crop.x;
            let mut t = crop.y;
            let mut r = crop.x + crop.w;
            let mut b = crop.y + crop.h;
            if dx < 0 {
                l = (l + step_logical).min(r - 8.0);
            } else if dx > 0 {
                r = (r - step_logical).max(l + 8.0);
            }
            if dy < 0 {
                t = (t + step_logical).min(b - 8.0);
            } else if dy > 0 {
                b = (b - step_logical).max(t + 8.0);
            }
            RectF {
                x: l,
                y: t,
                w: (r - l).max(8.0),
                h: (b - t).max(8.0),
            }
        }
        _ => {
            let mut l = crop.x;
            let mut t = crop.y;
            let mut r = crop.x + crop.w;
            let mut b = crop.y + crop.h;
            if dx < 0 {
                l = (l - step_logical).max(0.0);
            } else if dx > 0 {
                r = (r + step_logical).min(vw);
            }
            if dy < 0 {
                t = (t - step_logical).max(0.0);
            } else if dy > 0 {
                b = (b + step_logical).min(vh);
            }
            RectF {
                x: l,
                y: t,
                w: (r - l).max(8.0),
                h: (b - t).max(8.0),
            }
        }
    }
}

/// 滚轮整体均匀缩放选区（以选区中心为基准，S03）。
pub(crate) fn scale_crop_rect_uniform(crop: RectF, delta_px: f32, vw: f32, vh: f32) -> RectF {
    let ratio = (crop.w / crop.h.max(1.0)).clamp(0.05, 20.0);
    let dw = delta_px;
    let dh = delta_px / ratio;
    let next_w = (crop.w + dw * 2.0).clamp(16.0, vw);
    let next_h = (crop.h + dh * 2.0).clamp(16.0, vh);
    let cx = crop.x + crop.w * 0.5;
    let cy = crop.y + crop.h * 0.5;
    RectF {
        x: (cx - next_w * 0.5).clamp(0.0, (vw - next_w).max(0.0)),
        y: (cy - next_h * 0.5).clamp(0.0, (vh - next_h).max(0.0)),
        w: next_w,
        h: next_h,
    }
}

/// 按元素检测边距（像素）外扩或内缩识别矩形（S02）。
pub(crate) fn apply_element_margin(rect: RectF, margin_logical: f32, vw: f32, vh: f32) -> RectF {
    if margin_logical.abs() < 0.01 {
        return rect;
    }
    let l = (rect.x - margin_logical).clamp(0.0, vw);
    let t = (rect.y - margin_logical).clamp(0.0, vh);
    let r = (rect.x + rect.w + margin_logical).clamp(l + 8.0, vw);
    let b = (rect.y + rect.h + margin_logical).clamp(t + 8.0, vh);
    RectF {
        x: l,
        y: t,
        w: (r - l).max(8.0),
        h: (b - t).max(8.0),
    }
}

fn isolate_hud_events(el: Div) -> Div {
    el.occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

/// 全屏极速截图遮罩窗：
/// 下层为 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，
/// 上层以 `absolute()` 叠放居中浮动主/二级标注栏与选区右上角紧凑状态胶囊。
#[derive(Debug, Clone)]
struct CaptureQrResult {
    content: String,
    bounds_world: Option<RectF>,
}

fn qr_bounds_world(normalized: [f32; 4], crop: RectF) -> Option<RectF> {
    if !normalized.iter().all(|v| v.is_finite()) || crop.w <= 0.0 || crop.h <= 0.0 {
        return None;
    }
    let [x, y, w, h] = normalized;
    let x0 = x.clamp(0.0, 1.0);
    let y0 = y.clamp(0.0, 1.0);
    let x1 = (x + w).clamp(0.0, 1.0);
    let y1 = (y + h).clamp(0.0, 1.0);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(RectF {
        x: crop.x + x0 * crop.w,
        y: crop.y + y0 * crop.h,
        w: (x1 - x0) * crop.w,
        h: (y1 - y0) * crop.h,
    })
}

fn qr_copy_button_rect(bounds: RectF, viewport: ViewportState, width: f32, height: f32) -> RectF {
    let left = (bounds.x - viewport.origin_world[0]) * viewport.zoom;
    let top = (bounds.y - viewport.origin_world[1]) * viewport.zoom;
    let x = left + (bounds.w * viewport.zoom - 96.0) / 2.0;
    let y = top + (bounds.h * viewport.zoom - 32.0) / 2.0;
    RectF {
        x: x.clamp(HUD_MARGIN, (width - 96.0 - HUD_MARGIN).max(HUD_MARGIN)),
        y: y.clamp(HUD_MARGIN, (height - 32.0 - HUD_MARGIN).max(HUD_MARGIN)),
        w: 96.0,
        h: 32.0,
    }
}

pub struct CaptureShell {
    services: AppServices,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    screen: ActiveScreen,
    monitors: Vec<ActiveScreen>,
    captured_cursor: Option<CursorCapture>,
    prev_foreground: Option<Arc<QuickPaste>>,
    annotate_target_pin_id: Option<String>,
    capture_hwnd: Option<isize>,
    clean_base: Option<Arc<gpui_kit::gpui::RenderImage>>,
    show_cursor: bool,
    refresh_busy: bool,
    scale_factor: f32,
    detect_meta: ElementDetectMeta,
    ui_detect_mode: UiDetectMode,
    detected_chain: Vec<RectF>,
    detected_chain_idx: usize,
    behavior: CaptureBehaviorConfig,
    beautify: CaptureBeautifyConfig,
    beautify_panel_open: bool,
    crop_aspect_locked: bool,
    crop_unit_dp: bool,
    size_editor_open: bool,
    crop_x_input: Entity<InputState>,
    crop_y_input: Entity<InputState>,
    crop_w_input: Entity<InputState>,
    crop_h_input: Entity<InputState>,
    toolbar_hidden: bool,
    shortcut_help_open: bool,
    reset_epoch: u64,
    crop_history: Vec<SavedCropRegion>,
    crop_history_idx: Option<usize>,
    image_history_ids: Vec<String>,
    image_history_idx: Option<usize>,

    active_tool: CaptureTool,
    annotation_color: String,
    stroke_width: f32,
    toolbar_offsets: [[f32; 2]; 2],
    toolbar_drag: Option<(usize, [f32; 2], [f32; 2])>,
    rect_corner_radius: f32,
    shape_filled: bool,
    text_font_size: f32,
    next_step: u16,
    text_background: bool,
    mosaic_mode: MosaicMode,
    mosaic_block_size: f32,
    eraser_radius: f32,
    eraser_dragging: bool,
    eraser_path: Vec<[f32; 2]>,
    eraser_hit_ids: Vec<u64>,
    eraser_trail_samples: Vec<([f32; 2], f32, Instant)>,
    eraser_trail_animating: bool,
    undo_pulse_until: Option<Instant>,
    redo_pulse_until: Option<Instant>,
    cursor_screen: Option<[f32; 2]>,
    loupe_color_formats: Vec<ColorFormatEntry>,
    loupe_format_idx: usize,
    loupe_relative_coords: bool,
    loupe_alt_held: bool,

    spotlight_shape: SpotlightShape,
    spotlight_corner_radius: f32,
    spotlight_opacity: u8,
    spotlight_opacity_input: Entity<InputState>,
    spotlight_stroke_enabled: bool,
    spotlight_stroke_width: f32,
    spotlight_stroke_color: String,

    watermark_cfg: WatermarkConfig,
    watermark_editor_open: bool,
    watermark_backup_text: String,
    watermark_input: Entity<TextareaState>,
    watermark_auto_applied: bool,

    color_picker: Entity<ColorPickerState>,
    text_input: Entity<TextareaState>,
    font_size_input: Entity<InputState>,
    pending_text: Option<PendingTextAnchor>,

    crop_rect: Option<RectF>,
    crop_interaction: Option<CropInteraction>,
    hover_crop_handle: Option<CropDragKind>,
    annotation_drag: Option<AnnotationDrag>,
    crop_confirmed: bool,
    engine_active: bool,

    ocr_enabled: bool,
    ocr_busy: bool,
    ocr_pending: bool,
    ocr_text: String,
    ocr_error: Option<String>,
    ocr_elapsed_ms: Option<u128>,
    ocr_panel_open: bool,
    ocr_rgba: Option<Arc<image::RgbaImage>>,
    translate_requested: bool,
    copy_ocr_on_ready: bool,
    auto_translated: bool,
    translation_target: TranslationLangKind,
    translation_items: Vec<TranslatedBlockItem>,
    hovered_translation: Option<usize>,
    hover_card_visible: bool,
    hover_generation: RequestGeneration,
    clear_text_selection: bool,
    copy_feedback_generation: RequestGeneration,
    ocr_origin_world: [f32; 2],
    ocr_blocks: Vec<OcrRecognizedBlock>,
    ocr_select_mode: bool,
    ocr_selection_drag: Option<([f32; 2], [f32; 2])>,
    ocr_selected_text: String,
    ocr_selected_rects: Vec<RectF>,

    selection_generation: u64,
    translation_overlay: TranslationOverlayState,
    pending_draft_awaiting_frame: bool,

    qr_results: Vec<CaptureQrResult>,
    qr_copied_index: Option<usize>,
    qr_copy_generation: RequestGeneration,
    status_message: Option<String>,
    status_is_error: bool,
    uia_probe_seq: u64,
    uia_busy: bool,
    uia_pending: Option<(f64, f64)>,
    request_generation: RequestGeneration,
    auto_ocr_generation: RequestGeneration,
    auto_ocr_task: Option<Task<()>>,
    export_busy: bool,
    active_async_op: Option<CaptureAsyncOp>,

    focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl CaptureShell {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        services: AppServices,
        session: Arc<CoreSession>,
        initial_raw_capture: FrameSource,
        screen: ActiveScreen,
        monitors: Vec<ActiveScreen>,
        captured_cursor: Option<CursorCapture>,
        prev_foreground: Option<Arc<QuickPaste>>,
        capture_hwnd: Option<isize>,
        scale_factor: f32,
        detect_meta: ElementDetectMeta,
        intent: CaptureIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_port: Arc<dyn SessionPort> = session.clone();
        let canvas = cx.new(|cx| {
            FigCanvasView::new(
                CanvasMode::QuickCapture,
                session_port,
                Some(initial_raw_capture),
                window,
                cx,
            )
        });

        let initial_settings = services.settings.load_settings();
        let mut loupe_color_formats = initial_settings.color_formats;
        normalize_color_formats(&mut loupe_color_formats);
        let mut watermark_cfg = initial_settings.watermark;
        watermark_cfg.normalize();
        let mut behavior = initial_settings.capture_behavior;
        behavior.normalize();
        let default_unit_dp = behavior.default_unit_dp;
        let ann_defaults = behavior.annotation_defaults.clone();
        let mut beautify = initial_settings.capture_beautify;
        beautify.normalize();
        let ui_detect_mode = behavior.ui_detect_mode;
        let show_cursor_default = behavior.show_cursor_default;
        let crop_history = initial_settings.crop_region_history;
        let image_history_ids: Vec<String> = services
            .storage
            .history
            .list()
            .map(|list| list.into_iter().map(|e| e.id).collect())
            .unwrap_or_default();

        let crop_x_input = cx.new(|cx| InputState::new(window, cx).placeholder("X"));
        let crop_y_input = cx.new(|cx| InputState::new(window, cx).placeholder("Y"));
        let crop_w_input = cx.new(|cx| InputState::new(window, cx).placeholder("W"));
        let crop_h_input = cx.new(|cx| InputState::new(window, cx).placeholder("H"));

        let annotate_target_pin_id = match &intent {
            CaptureIntent::AnnotatePin { pin_id, .. } => Some(pin_id.clone()),
            _ => None,
        };
        let initial_custom_crop = match &intent {
            CaptureIntent::Custom(params) => params
                .resolve_logical_crop(
                    screen.physical_origin_x,
                    screen.physical_origin_y,
                    screen.physical_width,
                    screen.physical_height,
                    scale_factor,
                )
                .map(|r| {
                    (
                        RectF {
                            x: r[0],
                            y: r[1],
                            w: r[2],
                            h: r[3],
                        },
                        params.lock_aspect,
                    )
                }),
            CaptureIntent::AnnotatePin { rect_phys, .. } => {
                let s = scale_factor.max(0.5);
                let vw = screen.physical_width as f32 / s;
                let vh = screen.physical_height as f32 / s;
                let x = ((rect_phys[0] - screen.physical_origin_x) as f32 / s).clamp(0.0, (vw - 16.0).max(0.0));
                let y = ((rect_phys[1] - screen.physical_origin_y) as f32 / s).clamp(0.0, (vh - 16.0).max(0.0));
                let w = (rect_phys[2].max(16) as f32 / s).clamp(16.0, (vw - x).max(16.0));
                let h = (rect_phys[3].max(16) as f32 / s).clamp(16.0, (vh - y).max(16.0));
                Some((RectF { x, y, w, h }, false))
            }
            CaptureIntent::Normal => None,
        };

        let color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx)
                .default_value(parse_hex_to_hsla(&ann_defaults.color))
        });
        let text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 16)
                .submit_on_enter(false)
                .soft_wrap(false)
        });
        let initial_wm_text = watermark_cfg.text.clone();
        let watermark_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入水印内容…")
                .auto_grow(2, 4)
                .submit_on_enter(false)
                .soft_wrap(true)
                .default_value(initial_wm_text)
        });
        let font_size_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(ann_defaults.text_font_size.to_string())
        });
        let spotlight_opacity_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(ann_defaults.spotlight_opacity.to_string())
        });

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&canvas, window, |this, _, event, window, cx| match event {
                CanvasViewEvent::Pointer { event, viewport } => {
                    this.handle_overlay_pointer(event.clone(), *viewport, window, cx);
                }
                CanvasViewEvent::FrameCommitted => {
                    if this.pending_draft_awaiting_frame {
                        this.pending_draft_awaiting_frame = false;
                        this.clear_draft_preview(cx);
                    }
                }
                _ => {}
            }),
        );
        subs.push(cx.subscribe_in(
            &color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, _, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    this.annotation_color = hex.clone();
                    if this.active_tool == CaptureTool::Spotlight {
                        this.spotlight_stroke_color = hex;
                        this.sync_spotlight_style(cx);
                    } else if this.active_tool == CaptureTool::Watermark {
                        this.watermark_cfg.color = hex;
                        this.apply_watermark_to_session(true, cx);
                    }
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &watermark_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) && this.watermark_editor_open {
                    this.watermark_cfg.text = state.read(cx).value().to_string();
                    this.apply_watermark_to_session(false, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &font_size_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change | InputEvent::PressEnter { .. } => {
                    if let Ok(v) = state.read(cx).value().trim().parse::<f32>() {
                        let clamped = v.clamp(8.0, 96.0);
                        this.text_font_size = clamped;
                        cx.notify();
                    }
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        window.focus(&this.focus_handle, cx);
                    }
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &spotlight_opacity_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change | InputEvent::PressEnter { .. } => {
                    if let Ok(v) = state.read(cx).value().trim().parse::<u8>() {
                        this.spotlight_opacity = v.clamp(10, 100);
                        this.sync_spotlight_style(cx);
                    }
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        window.focus(&this.focus_handle, cx);
                    }
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &text_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => {
                    if !state.read(cx).is_composing() {
                        this.commit_pending_text(window, cx);
                    }
                }
                InputEvent::Change => {
                    if this.pending_text.is_some() {
                        cx.notify();
                    }
                }
                _ => {}
            },
        ));

        // 首帧已可见后再后台异步扫描窗口候选，不拖慢点击截图到上屏的首帧延迟。
        if detect_meta.window_candidates.is_empty() {
            let origin_x = screen.physical_origin_x;
            let origin_y = screen.physical_origin_y;
            let phys_w = screen.physical_width;
            let phys_h = screen.physical_height;
            let scale_f64 = scale_factor.max(0.5) as f64;
            cx.spawn(async move |this, cx| {
                let t0 = std::time::Instant::now();
                let candidates = cx
                    .background_executor()
                    .spawn(async move {
                        window_candidates::candidates_for_monitor(
                            origin_x, origin_y, phys_w, phys_h, scale_f64,
                        )
                    })
                    .await;
                tracing::debug!(
                    target: "dock_mapper::capture_perf",
                    candidates = candidates.len(),
                    elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
                    "首帧上屏后异步窗口候选扫描完成"
                );
                if let Err(err) = this.update(cx, |view, cx| {
                    // 异步枚举期间覆盖窗可能已经切换 DPI。
                    view.detect_meta.scale_factor = scale_f64;
                    view.detect_meta.window_candidates = candidates;
                    view.detect_meta.set_overlay_scale(view.scale_factor as f64);
                    view.reprobe_cursor(cx);
                }) {
                    tracing::debug!("窗口枚举结束时截图已关闭：{err}");
                }
            })
            .detach();
        }

        cx.on_release(|_: &mut CaptureShell, _| clear_element_cache())
            .detach();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        subs.push(cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.translation_overlay.peeking_original = false;
            this.hovered_translation = None;
            this.hover_card_visible = false;
            cx.notify();
        }));

        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.translation_overlay.peeking_original = false;
                this.hovered_translation = None;
                this.hover_card_visible = false;
                this.hover_generation.advance();
                cx.notify();
            }
        }));
        let live = services.live.clone();
        let mut revision = live.translation_rev();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let next = live.translation_rev();
                if this
                    .update(cx, |view, cx| {
                        if next != revision {
                            revision = next;
                            view.hide_translation();
                            view.translation_overlay.clear();
                            view.translation_items.clear();
                            view.translation_target = TranslationLangKind::Zh;
                            view.ocr_enabled = !view.ocr_blocks.is_empty()
                                && matches!(
                                    view.active_tool,
                                    CaptureTool::Crop | CaptureTool::Select
                                );
                            view.sync_ocr_overlay(cx);
                            view.status_message = Some("翻译设置已更新 · 点击翻译重新生成".into());
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let (initial_crop_rect, initial_crop_confirmed, initial_lock_aspect) =
            match initial_custom_crop {
                Some((r, locked)) => (Some(r), true, locked),
                None => (None, false, false),
            };
        let initial_hint = match &intent {
            CaptureIntent::Normal => {
                "拖动框选或单击窗口 · Tab 切换元素/窗口 · F1 快捷键 · Esc 退出"
            }
            CaptureIntent::Custom(_) => "已按自定义预设框选区域 · 可拖动调整或 Enter 复制",
            CaptureIntent::AnnotatePin { .. } => {
                "贴图原地标注模式 · 标注后按 Enter / 复制 / 保存即可写回贴图（Esc 取消）"
            }
        };

        let mut shell = Self {
            services,
            session,
            canvas,
            screen,
            monitors,
            captured_cursor,
            prev_foreground,
            annotate_target_pin_id,
            capture_hwnd,
            clean_base: None,
            show_cursor: false,
            refresh_busy: false,
            scale_factor: scale_factor.max(0.5),
            detect_meta,
            ui_detect_mode,
            detected_chain: Vec::new(),
            detected_chain_idx: 0,
            behavior,
            beautify,
            beautify_panel_open: false,
            crop_aspect_locked: initial_lock_aspect,
            crop_unit_dp: default_unit_dp,
            size_editor_open: false,
            crop_x_input,
            crop_y_input,
            crop_w_input,
            crop_h_input,
            toolbar_hidden: false,
            shortcut_help_open: false,
            reset_epoch: initial_settings.reset_epoch,
            crop_history,
            crop_history_idx: None,
            image_history_ids,
            image_history_idx: None,
            active_tool: CaptureTool::Crop,
            annotation_color: ann_defaults.color.clone(),
            stroke_width: ann_defaults.stroke_width as f32,
            toolbar_offsets: [[0.0; 2]; 2],
            toolbar_drag: None,
            rect_corner_radius: 4.0,
            shape_filled: false,
            text_background: true,
            text_font_size: ann_defaults.text_font_size as f32,
            next_step: ann_defaults.step_start as u16,
            mosaic_mode: if ann_defaults.mosaic_blur {
                MosaicMode::Blur
            } else {
                MosaicMode::Pixelate
            },
            mosaic_block_size: ann_defaults.mosaic_block_size as f32,
            eraser_radius: ann_defaults.eraser_radius as f32,
            eraser_dragging: false,
            eraser_path: Vec::new(),
            eraser_hit_ids: Vec::new(),
            eraser_trail_samples: Vec::new(),
            eraser_trail_animating: false,
            undo_pulse_until: None,
            redo_pulse_until: None,
            cursor_screen: None,
            loupe_color_formats,
            loupe_format_idx: 0,
            loupe_relative_coords: false,
            loupe_alt_held: false,
            spotlight_shape: if ann_defaults.spotlight_ellipse {
                SpotlightShape::Ellipse
            } else {
                SpotlightShape::Rect
            },
            spotlight_corner_radius: 0.0,
            spotlight_opacity: ann_defaults.spotlight_opacity,
            spotlight_opacity_input,
            spotlight_stroke_enabled: ann_defaults.spotlight_stroke_enabled,
            spotlight_stroke_width: 4.0,
            spotlight_stroke_color: "#FFFFFF".into(),
            watermark_cfg,
            watermark_editor_open: false,
            watermark_backup_text: String::new(),
            watermark_input,
            watermark_auto_applied: false,
            color_picker,
            text_input,
            font_size_input,
            pending_text: None,
            crop_rect: initial_crop_rect,
            crop_interaction: None,
            hover_crop_handle: None,
            annotation_drag: None,
            crop_confirmed: initial_crop_confirmed,
            engine_active: false,
            ocr_enabled: false,
            ocr_busy: false,
            ocr_pending: false,
            ocr_text: String::new(),
            ocr_error: None,
            ocr_elapsed_ms: None,
            ocr_panel_open: false,
            ocr_rgba: None,
            translate_requested: false,
            copy_ocr_on_ready: false,
            auto_translated: false,
            translation_target: TranslationLangKind::Zh,
            translation_items: Vec::new(),
            hovered_translation: None,
            hover_card_visible: false,
            hover_generation: RequestGeneration::default(),
            clear_text_selection: true,
            copy_feedback_generation: RequestGeneration::default(),
            ocr_origin_world: [0.0, 0.0],
            ocr_blocks: Vec::new(),
            ocr_select_mode: false,
            ocr_selection_drag: None,
            ocr_selected_text: String::new(),
            ocr_selected_rects: Vec::new(),
            selection_generation: 0,
            translation_overlay: TranslationOverlayState::default(),
            pending_draft_awaiting_frame: false,
            qr_results: Vec::new(),
            qr_copied_index: None,
            qr_copy_generation: RequestGeneration::default(),
            status_message: Some(initial_hint.into()),
            status_is_error: false,
            uia_probe_seq: 0,
            uia_busy: false,
            uia_pending: None,
            request_generation: RequestGeneration::default(),
            auto_ocr_generation: RequestGeneration::default(),
            auto_ocr_task: None,
            export_busy: false,
            active_async_op: None,
            focus_handle,
            _subs: subs,
        };
        if initial_crop_confirmed {
            shell.confirm_crop(window, cx);
        }
        if show_cursor_default && shell.captured_cursor.is_some() {
            shell.toggle_cursor_overlay(window, cx);
        }
        shell
    }

    fn sync_spotlight_style(&mut self, cx: &mut Context<Self>) {
        let crop = self.effective_crop_logical();
        if self.session.spotlight_snapshot().is_none() {
            cx.notify();
            return;
        }
        self.enter_engine_if_needed(cx);
        let params = json!({
            "crop": [crop.x, crop.y, crop.w, crop.h],
            "opacity": self.spotlight_opacity,
            "strokeEnabled": self.spotlight_stroke_enabled,
            "strokeWidth": self.spotlight_stroke_width,
            "strokeColor": self.spotlight_stroke_color,
        });
        if let Err(err) = self
            .session
            .run_command("capture.updateSpotlightStyle", &params.to_string())
        {
            self.status_is_error = true;
            self.status_message = Some(format!("更新聚光灯失败：{err}"));
        } else {
            self.canvas
                .update(cx, |c, cx| c.notify_document_changed(cx));
        }
        cx.notify();
    }

    fn persist_watermark_config_async(&self, cx: &mut Context<Self>) {
        let settings = self.services.settings.clone();
        let epoch = self.reset_epoch;
        let wm = self.watermark_cfg.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(err) =
                    settings.patch_capture(epoch, crate::services::CapturePatch::Watermark(wm))
                {
                    tracing::warn!("持久化水印配置失败：{err}");
                }
            })
            .detach();
    }

    fn apply_watermark_to_session(&mut self, persist: bool, cx: &mut Context<Self>) {
        if !self.crop_confirmed {
            if persist {
                self.persist_watermark_config_async(cx);
            }
            cx.notify();
            return;
        }
        self.enter_engine_if_needed(cx);
        let crop = self.effective_crop_logical();
        let res = if self.watermark_cfg.text.trim().is_empty() {
            self.session.run_command("capture.clearWatermark", "{}")
        } else {
            let params = json!({
                "crop": [crop.x, crop.y, crop.w, crop.h],
                "autoApply": self.watermark_cfg.auto_apply,
                "text": self.watermark_cfg.text,
                "position": self.watermark_cfg.position.as_str(),
                "opacity": self.watermark_cfg.opacity,
                "fontSize": self.watermark_cfg.font_size,
                "spacing": self.watermark_cfg.spacing,
                "color": self.watermark_cfg.color,
                "strokeEnabled": self.watermark_cfg.stroke_enabled,
                "fontFamily": self.watermark_cfg.font_family,
            });
            self.session
                .run_command("capture.setWatermark", &params.to_string())
        };
        match res {
            Ok(()) => {
                self.status_is_error = false;
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => {
                self.status_is_error = true;
                self.status_message = Some(format!("更新水印失败：{err}"));
            }
        }
        if persist {
            self.persist_watermark_config_async(cx);
        }
        cx.notify();
    }

    fn clear_watermark_from_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watermark_cfg.text.clear();
        self.watermark_editor_open = false;
        self.watermark_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.enter_engine_if_needed(cx);
        if let Err(err) = self.session.run_command("capture.clearWatermark", "{}") {
            self.status_is_error = true;
            self.status_message = Some(format!("清除水印失败：{err}"));
        } else {
            self.status_is_error = false;
            self.status_message = Some("已清除水印（Ctrl+Z 可撤销）".into());
            self.canvas
                .update(cx, |c, cx| c.notify_document_changed(cx));
        }
        self.persist_watermark_config_async(cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn insert_watermark_token(
        &mut self,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.watermark_input.read(cx).value().to_string();
        if !next.is_empty() && !next.ends_with(' ') && !next.ends_with('\n') {
            next.push(' ');
        }
        next.push_str(token);
        self.watermark_cfg.text = next.clone();
        self.watermark_input.update(cx, |i, cx| {
            i.set_value(next, window, cx);
            i.focus(window, cx);
        });
        self.apply_watermark_to_session(false, cx);
    }

    fn on_scroll_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y),
            ScrollDelta::Lines(l) => l.y * 24.0,
        };
        if dy.abs() < 0.01 {
            return;
        }
        let step_up = dy > 0.0;

        // S02：预选态滚轮在 UI 元素层级链上切换父/子元素（向上选更大父容器，向下回更小元素）
        if !self.crop_confirmed && self.crop_interaction.is_none() && self.detected_chain.len() > 1 {
            cx.stop_propagation();
            let max_idx = self.detected_chain.len() - 1;
            let next_idx = if step_up {
                (self.detected_chain_idx + 1).min(max_idx)
            } else {
                self.detected_chain_idx.saturating_sub(1)
            };
            if next_idx != self.detected_chain_idx {
                self.detected_chain_idx = next_idx;
                let rect = self.detected_chain[next_idx];
                let _ = self
                    .session
                    .update_overlay(|o| o.detected_window_rect = Some(rect));
                self.status_is_error = false;
                self.status_message = Some(format!(
                    "元素层级 {}/{}（滚轮切换，Tab 切窗口/元素）",
                    next_idx + 1,
                    self.detected_chain.len()
                ));
                self.canvas.update(cx, |_, cx| cx.notify());
                cx.notify();
            }
            return;
        }

        // S03：已确认选区且处于选区工具时，滚轮整体均匀放大或缩小选区
        if self.crop_confirmed
            && self.active_tool == CaptureTool::Crop
            && !self.ocr_select_mode
            && !self.export_busy
        {
            if let Some(crop) = self.crop_rect {
                cx.stop_propagation();
                let vp = window.viewport_size();
                let vw = f32::from(vp.width).max(320.0);
                let vh = f32::from(vp.height).max(240.0);
                let delta = if step_up { 8.0 } else { -8.0 };
                let next = scale_crop_rect_uniform(crop, delta, vw, vh);
                self.invalidate_results();
                self.crop_rect = Some(next);
                self.sync_crop_overlay(cx);
                self.schedule_auto_ocr(cx);
                return;
            }
        }

        if self.active_tool != CaptureTool::Spotlight {
            return;
        }
        cx.stop_propagation();
        if event.modifiers.control {
            if self.spotlight_stroke_enabled {
                let delta = if step_up { 1.0 } else { -1.0 };
                self.spotlight_stroke_width = (self.spotlight_stroke_width + delta).clamp(1.0, 32.0);
                self.status_is_error = false;
                self.status_message =
                    Some(format!("聚光灯描边宽度：{:.0}px", self.spotlight_stroke_width));
                self.sync_spotlight_style(cx);
            }
        } else {
            let next = if step_up {
                self.spotlight_opacity.saturating_add(5).min(100)
            } else {
                self.spotlight_opacity.saturating_sub(5).max(10)
            };
            if next != self.spotlight_opacity {
                self.spotlight_opacity = next;
                self.status_is_error = false;
                self.status_message = Some(format!("聚光灯遮罩不透明度：{}%", self.spotlight_opacity));
                self.sync_spotlight_style(cx);
            }
        }
    }

    fn record_crop_history_async(&mut self, crop: RectF, cx: &mut Context<Self>) {
        let limit = self.behavior.crop_history_limit;
        if limit == 0 {
            return;
        }
        let region = SavedCropRegion {
            x: self.screen.physical_origin_x + (crop.x * self.scale_factor).round() as i32,
            y: self.screen.physical_origin_y + (crop.y * self.scale_factor).round() as i32,
            width: (crop.w * self.scale_factor).round().max(8.0) as u32,
            height: (crop.h * self.scale_factor).round().max(8.0) as u32,
        };
        push_crop_region_history(&mut self.crop_history, region, limit);
        let settings = self.services.settings.clone();
        let epoch = self.reset_epoch;
        cx.background_executor()
            .spawn(async move {
                if let Err(err) =
                    settings.patch_capture(epoch, crate::services::CapturePatch::Region(region))
                {
                    tracing::warn!("持久化选区历史失败：{err}");
                }
            })
            .detach();
    }

    /// S01：`Ctrl+A` 首次选中光标所在单个屏幕，再次按下选中全部虚拟桌面屏幕。
    fn select_screen_ctrl_a(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);
        let full_rect = RectF {
            x: 0.0,
            y: 0.0,
            w: vw,
            h: vh,
        };

        let cur_phys = self.cursor_screen.map(|p| {
            (
                self.screen.physical_origin_x + (p[0] * self.scale_factor).round() as i32,
                self.screen.physical_origin_y + (p[1] * self.scale_factor).round() as i32,
            )
        });
        let cur_mon_rect = if self.monitors.len() > 1 {
            let mon = cur_phys
                .and_then(|(px_x, px_y)| {
                    self.monitors.iter().find(|m| {
                        px_x >= m.physical_origin_x
                            && px_x < m.physical_origin_x + m.physical_width as i32
                            && px_y >= m.physical_origin_y
                            && px_y < m.physical_origin_y + m.physical_height as i32
                    })
                })
                .or_else(|| self.monitors.first());
            mon.map(|m| RectF {
                x: ((m.physical_origin_x - self.screen.physical_origin_x) as f32
                    / self.scale_factor)
                    .clamp(0.0, vw),
                y: ((m.physical_origin_y - self.screen.physical_origin_y) as f32
                    / self.scale_factor)
                    .clamp(0.0, vh),
                w: (m.physical_width as f32 / self.scale_factor).min(vw),
                h: (m.physical_height as f32 / self.scale_factor).min(vh),
            })
            .unwrap_or(full_rect)
        } else {
            full_rect
        };

        let same_rect = |a: RectF, b: RectF| {
            (a.x - b.x).abs() < 2.0
                && (a.y - b.y).abs() < 2.0
                && (a.w - b.w).abs() < 2.0
                && (a.h - b.h).abs() < 2.0
        };
        let (target, msg) = if self.monitors.len() > 1
            && self.crop_rect.is_some_and(|c| same_rect(c, cur_mon_rect))
        {
            (
                full_rect,
                format!("已选中全部 {} 个屏幕", self.monitors.len()),
            )
        } else if self.monitors.len() > 1 {
            (cur_mon_rect, "已选中当前屏幕（再按 Ctrl+A 选中全部屏幕）".into())
        } else {
            (full_rect, "已选中整个屏幕".into())
        };

        self.invalidate_results();
        self.crop_rect = Some(target);
        self.confirm_crop(window, cx);
        self.status_is_error = false;
        self.status_message = Some(msg);
        cx.notify();
    }

    /// S04：`` ` `` 键即时显示或隐藏截屏时的鼠标指针（无损切换干净底图与叠加光标底图）。
    fn toggle_cursor_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cursor) = self.captured_cursor.clone() else {
            self.status_is_error = false;
            self.status_message = Some("当前截屏未检测到可见鼠标指针".into());
            cx.notify();
            return;
        };
        let next_show = !self.show_cursor;
        let result = (|| {
            let clean = if next_show {
                self.canvas.read(cx).capture_image()
            } else {
                self.clean_base.clone()
            }.ok_or("截图底图已释放")?;
            let img = if next_show {
                let size = clean.size(0);
                let (w, h) = (size.width.0 as u32, size.height.0 as u32);
                let bytes = blend_cursor_onto_bgra(clean.as_bytes(0).ok_or("无法读取底图")?, w, h, &cursor)?;
                canvas_bridge::pixel::bgra_to_render_image(w, h, bytes)?
            } else {
                clean.clone()
            };
            self.session.set_capture_source(FigCanvasView::source_for_image(&img, self.scale_factor))?;
            self.canvas.update(cx, |c, cx| c.replace_base_capture(img, window, cx));
            self.clean_base = next_show.then_some(clean);
            Ok::<(), String>(())
        })();
        match result {
            Ok(()) => {
                self.show_cursor = next_show;
                self.status_is_error = false;
                self.status_message = Some(if next_show {
                    "已显示鼠标指针（按 ` 隐藏）".into()
                } else {
                    "已隐藏鼠标指针（按 ` 显示）".into()
                });
            }
            Err(err) => {
                self.status_is_error = true;
                self.status_message = Some(format!("更新光标底图失败：{err}"));
            }
        }
        cx.notify();
    }

    /// S04：`F5` 刷新截屏底图并保留当前选区与全部标注。
    fn refresh_capture_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refresh_busy || self.export_busy {
            return;
        }
        self.refresh_busy = true;
        self.status_is_error = false;
        self.status_message = Some("正在刷新画面…".into());
        cx.notify();

        let screen = self.screen;
        let monitors = self.monitors.clone();
        let hwnd = self.capture_hwnd;
        let show_cursor = self.show_cursor;
        let scan_scale = self.scale_factor as f64;
        self.cancel_uia_probe();

        cx.spawn_in(window, async move |this, cx| {
            let refreshed = cx
                .background_executor()
                .spawn(async move {
                    let not_before = platform_win32::capture::capture::refresh_timestamp();
                    if let Some(h) = hwnd {
                        platform_win32::window_style::hide_window_instant(h)?;
                        platform_win32::window_style::flush_dwm_frames(2);
                    }
                    let res = (|| {
                        let mut guard = shared_capture_manager()
                            .lock()
                            .map_err(|_| "DXGI 管理器锁损坏".to_string())?;
                        let (frame, cursor) = refresh_screen_bgra(&mut guard, screen, &monitors, not_before)?;
                        drop(guard);
                        let windows = window_candidates::candidates_for_monitor(
                            screen.physical_origin_x, screen.physical_origin_y,
                            screen.physical_width, screen.physical_height, scan_scale,
                        );
                        Ok::<_, String>((frame, cursor, windows))
                    })();
                    if let Some(h) = hwnd {
                        platform_win32::window_style::uncloak_window(h)?;
                        platform_win32::window_style::apply_capture_overlay(
                            h,
                            screen.physical_origin_x,
                            screen.physical_origin_y,
                            screen.physical_width as i32,
                            screen.physical_height as i32,
                        )?;
                    }
                    res
                })
                .await;

            let _ = this.update_in(cx, |view, window, cx| {
                view.refresh_busy = false;
                match refreshed {
                    Ok((frame, new_cursor, windows)) => {
                        match canvas_bridge::build_raw_capture_from_bgra(frame, view.scale_factor) {
                            Ok((img, src)) => {
                                if let Err(err) = view.session.set_capture_source(src) {
                                    view.status_is_error = true;
                                    view.status_message = Some(err);
                                    cx.notify();
                                    return;
                                }
                                view.canvas.update(cx, |c, cx| c.replace_base_capture(img, window, cx));
                                view.clean_base = None;
                                view.captured_cursor = new_cursor;
                                view.detect_meta.window_candidates = windows;
                                view.detect_meta.scale_factor = scan_scale;
                                view.detect_meta.set_overlay_scale(view.scale_factor as f64);
                                view.cancel_uia_probe();
                                view.reprobe_cursor(cx);
                                view.show_cursor = false;
                                view.status_is_error = false;
                                view.status_message = Some("已刷新截图画面（选区与标注已保留）".into());
                                if show_cursor && view.captured_cursor.is_some() {
                                    view.toggle_cursor_overlay(window, cx);
                                }
                                if view.crop_confirmed {
                                    view.schedule_auto_ocr(cx);
                                }
                            }
                            Err(err) => {
                                view.status_is_error = true;
                                view.status_message = Some(format!("刷新底图上传失败：{err}"));
                            }
                        }
                    }
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_message = Some(format!("刷新截图失败：{err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// S07：`R` / `Shift+R` 复用历史截图选区范围。
    fn step_crop_history(&mut self, prev: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_history.is_empty() {
            self.status_is_error = false;
            self.status_message = Some("暂无历史选区记录".into());
            cx.notify();
            return;
        }
        let len = self.crop_history.len();
        let next_idx = match self.crop_history_idx {
            None => 0,
            Some(i) if prev => (i + 1).min(len - 1),
            Some(i) => i.saturating_sub(1),
        };
        self.crop_history_idx = Some(next_idx);
        let region = self.crop_history[next_idx];
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);
        let x = ((region.x - self.screen.physical_origin_x) as f32 / self.scale_factor)
            .clamp(0.0, (vw - 16.0).max(0.0));
        let y = ((region.y - self.screen.physical_origin_y) as f32 / self.scale_factor)
            .clamp(0.0, (vh - 16.0).max(0.0));
        let w = (region.width as f32 / self.scale_factor).clamp(16.0, (vw - x).max(16.0));
        let h = (region.height as f32 / self.scale_factor).clamp(16.0, (vh - y).max(16.0));
        self.invalidate_results();
        self.crop_rect = Some(RectF { x, y, w, h });
        self.confirm_crop(window, cx);
        self.status_is_error = false;
        self.status_message = Some(format!(
            "历史选区 {}/{}（{}×{}，R 上一个 / Shift+R 下一个）",
            next_idx + 1,
            len,
            region.width,
            region.height
        ));
        cx.notify();
    }

    /// S07：`,` / `.` 切换上一张/下一张历史截图进入当前画布。
    fn step_image_history(&mut self, prev: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_history_ids.is_empty() {
            self.status_is_error = false;
            self.status_message = Some("暂无历史截图记录".into());
            cx.notify();
            return;
        }
        let len = self.image_history_ids.len();
        let next_idx = match self.image_history_idx {
            None => 0,
            Some(i) if prev => (i + 1).min(len - 1),
            Some(i) => i.saturating_sub(1),
        };
        let entry_id = self.image_history_ids[next_idx].clone();
        let storage = self.services.storage.clone();
        let screen_w = self.screen.physical_width;
        let screen_h = self.screen.physical_height;
        let scale = self.scale_factor;
        self.image_history_idx = Some(next_idx);

        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = storage.history.image(&entry_id)?;
                    let rgba = image::load_from_memory(&bytes)
                        .map_err(|e| format!("解码历史截图失败：{e}"))?
                        .to_rgba8();
                    let iw = rgba.width().min(screen_w);
                    let ih = rgba.height().min(screen_h);
                    let ox = (screen_w.saturating_sub(iw)) / 2;
                    let oy = (screen_h.saturating_sub(ih)) / 2;
                    let mut bgra = vec![0x18u8; screen_w as usize * screen_h as usize * 4];
                    for px in bgra.chunks_exact_mut(4) {
                        px[0] = 0x1E;
                        px[1] = 0x1A;
                        px[2] = 0x18;
                        px[3] = 255;
                    }
                    for y in 0..ih {
                        for x in 0..iw {
                            let s = rgba.get_pixel(x, y).0;
                            let idx = (((oy + y) as usize) * (screen_w as usize) + (ox + x) as usize) * 4;
                            bgra[idx] = s[2];
                            bgra[idx + 1] = s[1];
                            bgra[idx + 2] = s[0];
                            bgra[idx + 3] = 255;
                        }
                    }
                    Ok::<_, String>((
                        platform_win32::capture::dxgi_capture::BgraFrame {
                            width: screen_w,
                            height: screen_h,
                            bytes: bgra,
                        },
                        RectF {
                            x: ox as f32 / scale,
                            y: oy as f32 / scale,
                            w: iw as f32 / scale,
                            h: ih as f32 / scale,
                        },
                    ))
                })
                .await;

            let _ = this.update_in(cx, |view, window, cx| match loaded {
                Ok((frame, crop)) => {
                    if let Ok((img, src)) = canvas_bridge::build_raw_capture_from_bgra(frame, view.scale_factor)
                    {
                        if let Err(err) = view.session.set_capture_source(src) {
                            view.status_is_error = true;
                            view.status_message = Some(err);
                            cx.notify();
                            return;
                        }
                        view.clean_base = None;
                        view.show_cursor = false;
                        view.captured_cursor = None;
                        view.canvas
                            .update(cx, |c, cx| c.replace_base_capture(img, window, cx));
                        view.invalidate_results();
                        view.crop_rect = Some(crop);
                        view.confirm_crop(window, cx);
                        view.status_is_error = false;
                        view.status_message = Some(format!(
                            "已载入历史截图 {}/{}（, 上一张 / . 下一张）",
                            next_idx + 1,
                            len
                        ));
                        cx.notify();
                    }
                }
                Err(err) => {
                    view.status_is_error = true;
                    view.status_message = Some(err);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// S08：执行配置的鼠标左键双击或中键单击动作。
    fn execute_mouse_action(
        &mut self,
        action: CaptureMouseAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CaptureMouseAction::None => {}
            CaptureMouseAction::Copy => self.copy_capture(window, cx),
            CaptureMouseAction::QuickSave => self.save_capture_png(window, cx),
            CaptureMouseAction::Pin => self.pin_capture(window, cx),
            CaptureMouseAction::Close => {
                if !self.export_busy {
                    window.remove_window();
                }
            }
            CaptureMouseAction::OcrCopy => {
                if !self.ocr_text.trim().is_empty() {
                    if platform_win32::capture::clipboard::write_text(self.ocr_text.clone()).is_ok()
                    {
                        window.remove_window();
                    }
                } else {
                    self.copy_ocr_on_ready = true;
                    self.schedule_auto_ocr(cx);
                }
            }
        }
    }

    /// S08：`Ctrl+P` 导出当前选区并唤起 Windows 原生打印预览。
    fn print_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy || !self.crop_confirmed {
            return;
        }
        self.export_busy = true;
        self.status_is_error = false;
        self.status_message = Some("正在准备打印预览…".into());
        let crop = self.effective_crop_logical();
        let scale = self.scale_factor;
        let session = self.session.clone();
        let translation_overlays = self.translation_overlay.export_blocks().to_vec();
        let beautify = self.beautify.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let png = session.export_crop_png_bytes_with_effects(
                        crop,
                        scale as f64,
                        &translation_overlays,
                        Some(&beautify),
                    )?;
                    print_png_via_windows_shell(&png)
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                match res {
                    Ok(()) => window.remove_window(),
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_message = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn sync_size_editor_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.crop_rect else {
            return;
        };
        let div_factor = if self.crop_unit_dp {
            1.0
        } else {
            self.scale_factor
        };
        let xv = (c.x * div_factor).round() as i32;
        let yv = (c.y * div_factor).round() as i32;
        let wv = (c.w * div_factor).round().max(1.0) as u32;
        let hv = (c.h * div_factor).round().max(1.0) as u32;
        self.crop_x_input
            .update(cx, |i, cx| i.set_value(xv.to_string(), window, cx));
        self.crop_y_input
            .update(cx, |i, cx| i.set_value(yv.to_string(), window, cx));
        self.crop_w_input
            .update(cx, |i, cx| i.set_value(wv.to_string(), window, cx));
        self.crop_h_input
            .update(cx, |i, cx| i.set_value(hv.to_string(), window, cx));
    }

    fn apply_size_editor_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);
        let div_factor = if self.crop_unit_dp {
            1.0
        } else {
            self.scale_factor.max(0.5)
        };
        let cur = self.effective_crop_logical();
        let nx = self
            .crop_x_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .map(|v| v / div_factor)
            .unwrap_or(cur.x);
        let ny = self
            .crop_y_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .map(|v| v / div_factor)
            .unwrap_or(cur.y);
        let nw = self
            .crop_w_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .map(|v| v / div_factor)
            .unwrap_or(cur.w)
            .clamp(8.0, vw);
        let nh = self
            .crop_h_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .map(|v| v / div_factor)
            .unwrap_or(cur.h)
            .clamp(8.0, vh);
        let x = nx.clamp(0.0, (vw - nw).max(0.0));
        let y = ny.clamp(0.0, (vh - nh).max(0.0));
        self.invalidate_results();
        self.crop_rect = Some(RectF { x, y, w: nw, h: nh });
        self.size_editor_open = false;
        self.sync_crop_overlay(cx);
        self.schedule_auto_ocr(cx);
        window.focus(&self.focus_handle, cx);
    }

    fn effective_crop_logical(&self) -> RectF {
        self.crop_rect.unwrap_or(RectF {
            x: 0.0,
            y: 0.0,
            w: (self.screen.physical_width as f32 / self.scale_factor).max(1.0),
            h: (self.screen.physical_height as f32 / self.scale_factor).max(1.0),
        })
    }

    fn enter_engine_if_needed(&mut self, cx: &mut Context<Self>) {
        if !self.engine_active {
            self.engine_active = true;
            self.canvas.update(cx, |canvas, cx| {
                canvas.enter_engine_rendering(cx);
            });
        }
    }

    fn cancel_uia_probe(&mut self) {
        self.uia_pending = None;
        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
    }

    fn clear_draft_preview(&mut self, cx: &mut Context<Self>) {
        self.annotation_drag = None;
        self.eraser_dragging = false;
        self.eraser_path.clear();
        self.eraser_hit_ids.clear();
        self.session.clear_erase_preview();
        if let Err(err) = self.session.update_overlay(|o| {
            o.draft_preview = None;
            o.eraser_cursor = None;
        }) {
            tracing::warn!("清除交互预览失败：{err}");
        }
        self.canvas.update(cx, |_, cx| cx.notify());
    }

    fn annotation_rgba_u32(&self) -> u32 {
        parse_hex_u32_rgba(&self.annotation_color)
    }

    fn cancel_pending_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(anchor) = self.pending_text.take() {
            if anchor.editing_node_id.is_some() {
                if let Err(err) = self.session.set_editing_text_node(None) {
                    tracing::warn!("取消文字编辑后恢复节点可见性失败：{err}");
                }
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            self.text_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn begin_reedit_text_node(
        &mut self,
        info: core_session::TextNodeEditInfo,
        viewport: ViewportState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.annotation_drag = None;
        if let Err(err) = self.session.set_editing_text_node(Some(info.node_id)) {
            tracing::warn!("标记正在编辑的文字节点失败：{err}");
        }
        self.canvas
            .update(cx, |c, cx| c.notify_document_changed(cx));
        let screen_pos = [
            (info.world_pos[0] - viewport.origin_world[0]) * viewport.zoom,
            (info.world_pos[1] - viewport.origin_world[1]) * viewport.zoom,
        ];
        self.text_background = info.annotation_style.as_deref() != Some("plain");
        self.annotation_color = info.color_hex;
        self.text_font_size = (info.font_size as f32).clamp(10.0, 192.0);
        self.pending_text = Some(PendingTextAnchor {
            screen_pos,
            world_pos: info.world_pos,
            editing_node_id: Some(info.node_id),
            is_step: info.annotation_style.as_deref() == Some("step"),
            font_family: info.font_family,
        });
        let chars = info.characters;
        self.text_input.update(cx, |i, cx| {
            i.set_value(chars, window, cx);
            i.focus(window, cx);
        });
        self.status_message = Some(
            if info.annotation_style.as_deref() == Some("step") {
                "编辑编号 1–999 · Enter 确认 · Esc 取消"
            } else {
                "双击原位编辑文字（Enter 换行，Ctrl+Enter 提交）"
            }
            .into(),
        );
        cx.notify();
    }

    fn commit_pending_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor) = self.pending_text.take() else {
            return;
        };
        let raw_text = self.text_input.read(cx).value().to_string();
        if anchor.is_step
            && !raw_text
                .parse::<u16>()
                .is_ok_and(|n| (1..=999).contains(&n))
        {
            self.pending_text = Some(anchor);
            self.status_is_error = true;
            self.status_message = Some("编号请输入 1 到 999 的整数".into());
            self.text_input.update(cx, |i, cx| i.focus(window, cx));
            cx.notify();
            return;
        }
        self.status_is_error = false;
        let trimmed_empty = raw_text.trim().is_empty();
        self.text_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        window.focus(&self.focus_handle, cx);
        if let Err(err) = self.session.set_editing_text_node(None) {
            tracing::warn!("提交文字后恢复节点可见性失败：{err}");
        }

        if let Some(node_id) = anchor.editing_node_id {
            if trimmed_empty {
                if let Err(err) = self
                    .session
                    .run_command("node.delete", &json!({"ids": [node_id]}).to_string())
                {
                    self.status_message = Some(format!("删除空文字失败：{err}"));
                } else {
                    self.canvas
                        .update(cx, |c, cx| c.notify_document_changed(cx));
                    self.status_message = Some("已删除空文字标注".into());
                }
                cx.notify();
                return;
            }
            match self.session.run_command(
                "capture.updateText",
                &json!({
                    "id": node_id, "text": raw_text, "color": self.annotation_color,
                    "fontSize": self.text_font_size, "fontFamily": anchor.font_family,
                    "textStyle": if self.text_background { "background" } else { "plain" }
                })
                .to_string(),
            ) {
                Ok(()) => {
                    self.canvas
                        .update(cx, |c, cx| c.notify_document_changed(cx));
                    self.status_message = Some(
                        if anchor.is_step {
                            "已更新编号"
                        } else {
                            "已更新文字标注"
                        }
                        .into(),
                    );
                }
                Err(err) => {
                    self.status_message = Some(format!("更新文字失败：{err}"));
                }
            }
            cx.notify();
            return;
        }

        if trimmed_empty {
            cx.notify();
            return;
        }
        self.enter_engine_if_needed(cx);
        match self.session.run_command(
            "capture.addText",
            &json!({
                "x": anchor.world_pos[0],
                "y": anchor.world_pos[1],
                "text": raw_text,
                "color": self.annotation_color,
                "fontSize": self.text_font_size,
                "fontFamily": anchor.font_family,
                "textStyle": if self.text_background { "background" } else { "plain" },
                "textAutoResize": "widthAndHeight"
            })
            .to_string(),
        ) {
            Ok(()) => {
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
                self.status_message = Some("已添加文字标注".into());
            }
            Err(err) => {
                self.status_message = Some(format!("添加文字失败：{err}"));
            }
        }
        cx.notify();
    }

    fn commit_active_annotation_drag(
        &mut self,
        end_world: [f32; 2],
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.annotation_drag.take() else {
            return;
        };
        let t0 = std::time::Instant::now();
        // 松手提交期间保留 Overlay 草稿预览（Pending Draft），待后台 figcraft-render 新帧返回后再原子撤除，
        // 彻底消除“松手先消失空白一下再出现”的延迟闪烁。

        let color = self.annotation_color.clone();
        let sw = self.stroke_width;
        let corner_radius = self.rect_corner_radius;
        let filled = self.shape_filled;

        let res = match drag {
            AnnotationDrag::MoveText { .. } => Ok(()),
            AnnotationDrag::Freehand { mut points } => {
                if points
                    .last()
                    .is_none_or(|p| (p[0] - end_world[0]).hypot(p[1] - end_world[1]) > 0.5)
                {
                    points.push(end_world);
                }
                if points.len() < 2 {
                    self.clear_draft_preview(cx);
                    self.canvas.update(cx, |_, cx| cx.notify());
                    return;
                }
                self.enter_engine_if_needed(cx);
                let json_pts: Vec<[f32; 2]> = points;
                self.session.run_command(
                    "capture.addFreehand",
                    &json!({
                        "points": json_pts,
                        "color": color,
                        "strokeWidth": sw,
                    })
                    .to_string(),
                )
            }
            AnnotationDrag::Shape {
                tool, start_world, ..
            } => {
                let effective_end = if matches!(tool, CaptureTool::Line | CaptureTool::Arrow) {
                    snap_endpoint_angle(start_world, end_world, shift)
                } else if shift
                    && matches!(
                        tool,
                        CaptureTool::Rectangle | CaptureTool::Ellipse | CaptureTool::Spotlight
                    )
                {
                    let dx_raw = end_world[0] - start_world[0];
                    let dy_raw = end_world[1] - start_world[1];
                    let side = dx_raw.abs().max(dy_raw.abs());
                    [
                        start_world[0] + if dx_raw < 0.0 { -side } else { side },
                        start_world[1] + if dy_raw < 0.0 { -side } else { side },
                    ]
                } else {
                    end_world
                };
                let dx = (effective_end[0] - start_world[0]).abs();
                let dy = (effective_end[1] - start_world[1]).abs();
                if tool != CaptureTool::Mosaic && dx < 2.0 && dy < 2.0 {
                    self.clear_draft_preview(cx);
                    self.canvas.update(cx, |_, cx| cx.notify());
                    return;
                }
                self.enter_engine_if_needed(cx);
                match tool {
                    CaptureTool::Spotlight => {
                        let crop = self.effective_crop_logical();
                        self.session.run_command(
                            "capture.addSpotlight",
                            &json!({
                                "crop": [crop.x, crop.y, crop.w, crop.h],
                                "shape": self.spotlight_shape.as_str(),
                                "x": start_world[0].min(effective_end[0]),
                                "y": start_world[1].min(effective_end[1]),
                                "width": dx.max(4.0),
                                "height": dy.max(4.0),
                                "cornerRadius": self.spotlight_corner_radius,
                                "opacity": self.spotlight_opacity,
                                "strokeEnabled": self.spotlight_stroke_enabled,
                                "strokeWidth": self.spotlight_stroke_width,
                                "strokeColor": self.spotlight_stroke_color,
                            })
                            .to_string(),
                        )
                    }
                    CaptureTool::Rectangle | CaptureTool::Ellipse => {
                        let cmd = if tool == CaptureTool::Ellipse {
                            "capture.addEllipse"
                        } else {
                            "capture.addRect"
                        };
                        self.session.run_command(
                            cmd,
                            &json!({
                                "x": start_world[0].min(effective_end[0]),
                                "y": start_world[1].min(effective_end[1]),
                                "width": dx.max(2.0),
                                "height": dy.max(2.0),
                                "color": color,
                                "strokeWidth": sw,
                                "filled": filled,
                                "cornerRadius": corner_radius,
                            })
                            .to_string(),
                        )
                    }
                    CaptureTool::Line => self.session.run_command(
                        "capture.addLine",
                        &json!({
                            "start": start_world,
                            "end": effective_end,
                            "color": color,
                            "strokeWidth": sw,
                        })
                        .to_string(),
                    ),
                    CaptureTool::Arrow => self.session.run_command(
                        "capture.addArrow",
                        &json!({
                            "start": start_world,
                            "end": effective_end,
                            "color": color,
                            "strokeWidth": sw,
                        })
                        .to_string(),
                    ),
                    CaptureTool::Mosaic => {
                        let (bx, by, bw, bh) = if dx >= 6.0 && dy >= 6.0 {
                            (
                                start_world[0].min(effective_end[0]),
                                start_world[1].min(effective_end[1]),
                                dx,
                                dy,
                            )
                        } else {
                            let crop = self.effective_crop_logical();
                            let bw = (crop.w * 0.3).clamp(48.0, 220.0);
                            let bh = (crop.h * 0.16).clamp(28.0, 100.0);
                            (
                                effective_end[0] - bw * 0.5,
                                effective_end[1] - bh * 0.5,
                                bw,
                                bh,
                            )
                        };
                        let mode = match self.mosaic_mode {
                            MosaicMode::Pixelate => "mosaic",
                            MosaicMode::Blur => "blur",
                        };
                        self.session.run_command(
                            "capture.addMosaic",
                            &json!({
                                "x": bx,
                                "y": by,
                                "width": bw,
                                "height": bh,
                                "blockSize": self.mosaic_block_size,
                                "radius": self.mosaic_block_size * 1.4,
                                "mode": mode,
                            })
                            .to_string(),
                        )
                    }
                    _ => Ok(()),
                }
            }
        };

        tracing::debug!(
            target: "dock_mapper::capture_perf",
            elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
            ok = res.is_ok(),
            "松手提交标注命令耗时"
        );
        match res {
            Ok(()) => {
                self.pending_draft_awaiting_frame = true;
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => {
                self.pending_draft_awaiting_frame = false;
                self.clear_draft_preview(cx);
                self.status_message = Some(format!("提交标注失败：{err}"));
            }
        }
        cx.notify();
    }

    fn handle_annotation_draft_pointer(
        &mut self,
        tool: CaptureTool,
        event: CanvasPointerEvent,
        viewport: ViewportState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(tool, CaptureTool::Text | CaptureTool::Step) {
            match event {
                CanvasPointerEvent::DoubleClick { world_pos, .. } => {
                    self.annotation_drag = None;
                    if self.pending_text.is_some() {
                        if self.text_input.read(cx).is_composing() {
                            return;
                        }
                        self.commit_pending_text(window, cx);
                        if self.pending_text.is_some() {
                            return;
                        }
                    }
                    if let Ok(Some(existing)) = self.session.text_node_at_world(world_pos) {
                        self.begin_reedit_text_node(existing, viewport, window, cx);
                    }
                }
                CanvasPointerEvent::Down {
                    screen_pos,
                    world_pos,
                    button: 0,
                    ..
                } => {
                    if self.pending_text.is_some() {
                        if self.text_input.read(cx).is_composing() {
                            return;
                        }
                        let has_text = !self.text_input.read(cx).value().trim().is_empty();
                        if has_text {
                            self.commit_pending_text(window, cx);
                            return;
                        }
                        self.cancel_pending_text(window, cx);
                    }
                    if let Ok(Some(existing)) = self.session.text_node_at_world(world_pos) {
                        if let Err(err) = self.session.run_command(
                            "select.set",
                            &json!({"ids": [existing.node_id]}).to_string(),
                        ) {
                            tracing::warn!("选中已有文字标注失败：{err}");
                        }
                        self.annotation_drag = Some(AnnotationDrag::MoveText {
                            node_id: existing.node_id,
                            start_world: world_pos,
                            initial_pos: existing.world_pos,
                            moved: false,
                        });
                        self.canvas.update(cx, |_, cx| cx.notify());
                        cx.notify();
                        return;
                    }
                    if tool == CaptureTool::Step {
                        if self.next_step > 999 {
                            self.status_is_error = true;
                            self.status_message = Some("已到 999，请重置编号".into());
                            cx.notify();
                            return;
                        }
                        self.enter_engine_if_needed(cx);
                        let params = json!({"x":world_pos[0],"y":world_pos[1],"text":self.next_step.to_string(),
                            "color":self.annotation_color,"textStyle":"step","name": "StepAnnotation"});
                        match self
                            .session
                            .run_command("capture.addText", &params.to_string())
                        {
                            Ok(()) => {
                                self.status_is_error = false;
                                self.status_message = Some(format!(
                                    "已标注 {} · 拖动移动 · 双击改号",
                                    self.next_step
                                ));
                                self.next_step += 1;
                                self.canvas
                                    .update(cx, |canvas, cx| canvas.notify_document_changed(cx));
                            }
                            Err(err) => {
                                self.status_is_error = true;
                                self.status_message = Some(format!("添加编号失败：{err}"));
                            }
                        }
                        cx.notify();
                        return;
                    }
                    self.pending_text = Some(PendingTextAnchor {
                        screen_pos,
                        world_pos,
                        editing_node_id: None,
                        is_step: false,
                        font_family: "Microsoft YaHei UI".to_string(),
                    });
                    self.text_input.update(cx, |i, cx| {
                        i.set_value("", window, cx);
                        i.focus(window, cx);
                    });
                    cx.notify();
                }
                CanvasPointerEvent::Move { world_pos, .. } => {
                    let next_pos = match self.annotation_drag.as_mut() {
                        Some(AnnotationDrag::MoveText {
                            node_id,
                            start_world,
                            initial_pos,
                            moved,
                        }) => {
                            let dx = world_pos[0] - start_world[0];
                            let dy = world_pos[1] - start_world[1];
                            if dx.hypot(dy) > 2.0 {
                                *moved = true;
                            }
                            if *moved {
                                Some((*node_id, initial_pos[0] + dx, initial_pos[1] + dy))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some((node_id, nx, ny)) = next_pos {
                        if let Err(err) = self.session.run_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"x": nx, "y": ny}}).to_string(),
                        ) {
                            tracing::warn!("拖拽移动文字标注失败：{err}");
                        }
                        self.canvas
                            .update(cx, |c, cx| c.notify_document_changed(cx));
                    }
                }
                CanvasPointerEvent::Up { button: 0, .. } => {
                    if let Some(AnnotationDrag::MoveText { moved, .. }) =
                        self.annotation_drag.take()
                    {
                        if moved {
                            self.status_message = Some("已移动文字位置".into());
                            self.canvas
                                .update(cx, |c, cx| c.notify_document_changed(cx));
                            cx.notify();
                        }
                    }
                }
                CanvasPointerEvent::Down { button: 1, .. } => {
                    if self.pending_text.is_some() && !self.text_input.read(cx).is_composing() {
                        self.cancel_pending_text(window, cx);
                    }
                }
                _ => {}
            }
            return;
        }

        match event {
            CanvasPointerEvent::Down {
                world_pos,
                button: 0,
                ..
            }
            | CanvasPointerEvent::DoubleClick { world_pos, .. } => {
                self.cancel_uia_probe();
                let color_rgba = self.annotation_rgba_u32();
                if tool == CaptureTool::Brush {
                    let pts = vec![world_pos];
                    self.annotation_drag = Some(AnnotationDrag::Freehand {
                        points: pts.clone(),
                    });
                    let preview = Some(DraftPreview::Freehand {
                        points: pts,
                        color_rgba,
                        stroke_width: self.stroke_width,
                    });
                    if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                        tracing::warn!("更新手绘预览失败：{err}");
                    }
                } else {
                    self.annotation_drag = Some(AnnotationDrag::Shape {
                        tool,
                        start_world: world_pos,
                        last_world: world_pos,
                    });
                    let preview_tool = if tool == CaptureTool::Spotlight {
                        if self.spotlight_shape == SpotlightShape::Ellipse {
                            CaptureTool::Ellipse
                        } else {
                            CaptureTool::Rectangle
                        }
                    } else {
                        tool
                    };
                    let preview_radius = if tool == CaptureTool::Spotlight {
                        self.spotlight_corner_radius
                    } else {
                        self.rect_corner_radius
                    };
                    let preview_color = if tool == CaptureTool::Spotlight {
                        0xFFFF_FFFF
                    } else {
                        color_rgba
                    };
                    let preview = build_draft_preview(
                        preview_tool,
                        world_pos,
                        world_pos,
                        preview_color,
                        self.stroke_width,
                        tool != CaptureTool::Spotlight && self.shape_filled,
                        preview_radius,
                    );
                    if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                        tracing::warn!("更新交互预览失败：{err}");
                    }
                }
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Move {
                world_pos, shift, ..
            } => {
                let color_rgba = self.annotation_rgba_u32();
                let sw = self.stroke_width;
                let filled = self.shape_filled;
                let corner_radius = self.rect_corner_radius;
                let preview = match self.annotation_drag.as_mut() {
                    Some(AnnotationDrag::Freehand { points }) => {
                        let should_push = points.last().is_none_or(|last| {
                            (world_pos[0] - last[0]).hypot(world_pos[1] - last[1]) >= 2.0
                        });
                        if should_push {
                            points.push(world_pos);
                        }
                        Some(DraftPreview::Freehand {
                            points: points.clone(),
                            color_rgba,
                            stroke_width: sw,
                        })
                    }
                    Some(AnnotationDrag::Shape {
                        tool: drag_tool,
                        start_world,
                        last_world,
                    }) => {
                        let effective_end =
                            if matches!(*drag_tool, CaptureTool::Line | CaptureTool::Arrow) {
                                snap_endpoint_angle(*start_world, world_pos, shift)
                            } else if shift
                                && matches!(
                                    *drag_tool,
                                    CaptureTool::Rectangle
                                        | CaptureTool::Ellipse
                                        | CaptureTool::Spotlight
                                )
                            {
                                let dx_raw = world_pos[0] - start_world[0];
                                let dy_raw = world_pos[1] - start_world[1];
                                let side = dx_raw.abs().max(dy_raw.abs());
                                [
                                    start_world[0] + if dx_raw < 0.0 { -side } else { side },
                                    start_world[1] + if dy_raw < 0.0 { -side } else { side },
                                ]
                            } else {
                                world_pos
                            };
                        *last_world = effective_end;
                        let preview_tool = if *drag_tool == CaptureTool::Spotlight {
                            if self.spotlight_shape == SpotlightShape::Ellipse {
                                CaptureTool::Ellipse
                            } else {
                                CaptureTool::Rectangle
                            }
                        } else {
                            *drag_tool
                        };
                        let preview_radius = if *drag_tool == CaptureTool::Spotlight {
                            self.spotlight_corner_radius
                        } else {
                            corner_radius
                        };
                        let preview_color = if *drag_tool == CaptureTool::Spotlight {
                            0xFFFF_FFFF
                        } else {
                            color_rgba
                        };
                        build_draft_preview(
                            preview_tool,
                            *start_world,
                            effective_end,
                            preview_color,
                            sw,
                            *drag_tool != CaptureTool::Spotlight && filled,
                            preview_radius,
                        )
                    }
                    Some(AnnotationDrag::MoveText { .. }) => return,
                    None => return,
                };
                if let Err(err) = self.session.update_overlay(|o| o.draft_preview = preview) {
                    tracing::warn!("更新交互预览失败：{err}");
                }
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Up {
                world_pos,
                button: 0,
                shift,
                ..
            } => {
                self.commit_active_annotation_drag(world_pos, shift, cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.annotation_drag.is_some() {
                    self.clear_draft_preview(cx);
                }
            }
            _ => {}
        }
    }

    fn handle_eraser_pointer(&mut self, event: CanvasPointerEvent, cx: &mut Context<Self>) {
        let radius = self.eraser_radius;
        match event {
            CanvasPointerEvent::Hover { world_pos, .. } => {
                let _ = self
                    .session
                    .update_overlay(|o| o.eraser_cursor = Some((world_pos, radius)));
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Down {
                world_pos,
                button: 0,
                ..
            }
            | CanvasPointerEvent::DoubleClick { world_pos, .. } => {
                self.enter_engine_if_needed(cx);
                self.eraser_dragging = true;
                self.eraser_path.clear();
                self.eraser_path.push(world_pos);
                self.push_eraser_trail_sample(world_pos, radius, cx);
                let _ = self
                    .session
                    .update_overlay(|o| o.eraser_cursor = Some((world_pos, radius)));
                if let Ok(hits) = self
                    .session
                    .preview_erase_annotations(&self.eraser_path, radius)
                {
                    if hits != self.eraser_hit_ids {
                        self.eraser_hit_ids = hits;
                        self.canvas
                            .update(cx, |c, cx| c.notify_document_changed(cx));
                    } else {
                        self.canvas.update(cx, |_, cx| cx.notify());
                    }
                }
            }
            CanvasPointerEvent::Move { world_pos, .. } => {
                let _ = self
                    .session
                    .update_overlay(|o| o.eraser_cursor = Some((world_pos, radius)));
                if self.eraser_dragging {
                    let prev = self.eraser_path.last().copied();
                    let pts = if let Some(p0) = prev {
                        interpolate_eraser_segment(p0, world_pos, radius)
                    } else {
                        vec![world_pos]
                    };
                    for pt in pts {
                        self.eraser_path.push(pt);
                        self.push_eraser_trail_sample(pt, radius, cx);
                    }
                    if let Ok(hits) = self
                        .session
                        .preview_erase_annotations(&self.eraser_path, radius)
                    {
                        if hits != self.eraser_hit_ids {
                            self.eraser_hit_ids = hits;
                            self.canvas
                                .update(cx, |c, cx| c.notify_document_changed(cx));
                            return;
                        }
                    }
                }
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            CanvasPointerEvent::Up { button: 0, .. } => {
                self.commit_active_eraser_drag(cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.eraser_dragging {
                    self.eraser_dragging = false;
                    self.eraser_path.clear();
                    self.eraser_hit_ids.clear();
                    self.session.clear_erase_preview();
                    self.canvas
                        .update(cx, |c, cx| c.notify_document_changed(cx));
                }
            }
            _ => {}
        }
    }

    fn commit_active_eraser_drag(&mut self, cx: &mut Context<Self>) {
        if !self.eraser_dragging {
            return;
        }
        self.eraser_dragging = false;
        let ids = std::mem::take(&mut self.eraser_hit_ids);
        self.eraser_path.clear();
        match self.session.commit_erase_annotations(&ids) {
            Ok(count) if count > 0 => {
                self.status_is_error = false;
                self.status_message = Some(format!("已擦除 {count} 处标注（Ctrl+Z 可恢复）"));
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
                cx.notify();
            }
            Ok(_) => {
                self.session.clear_erase_preview();
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            Err(err) => {
                self.session.clear_erase_preview();
                self.status_is_error = true;
                self.status_message = Some(format!("擦除失败：{err}"));
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
                cx.notify();
            }
        }
    }

    fn handle_overlay_pointer(
        &mut self,
        event: CanvasPointerEvent,
        _viewport: ViewportState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_busy {
            return;
        }
        if let CanvasPointerEvent::Hover {
            screen_pos, alt, ..
        }
        | CanvasPointerEvent::Move {
            screen_pos, alt, ..
        }
        | CanvasPointerEvent::Down {
            screen_pos, alt, ..
        } = &event
        {
            self.cursor_screen = Some(*screen_pos);
            if self.loupe_alt_held != *alt {
                self.loupe_alt_held = *alt;
            }
            self.sync_guides_overlay(cx);
        }
        if self.pending_text.is_none() && matches!(event, CanvasPointerEvent::Down { .. }) {
            window.focus(&self.focus_handle, cx);
        }
        if let CanvasPointerEvent::Down { button: 2, .. } = &event {
            if self.crop_confirmed && !self.ocr_select_mode {
                self.execute_mouse_action(self.behavior.middle_click_action, window, cx);
                return;
            }
        }
        if self.active_tool == CaptureTool::Eraser {
            self.handle_eraser_pointer(event, cx);
            return;
        }
        if uses_lightweight_draft_preview(self.active_tool)
            || matches!(self.active_tool, CaptureTool::Text | CaptureTool::Step)
        {
            self.handle_annotation_draft_pointer(self.active_tool, event, _viewport, window, cx);
            return;
        }
        // 在选区调整模式下双击：先检查是否命中已有文字标注进入原位重编辑，否则执行配置的左键双击动作（S08）
        if let CanvasPointerEvent::DoubleClick {
            world_pos,
            screen_pos,
            ..
        } = &event
        {
            if self.crop_confirmed {
                if let Ok(Some(existing)) = self.session.text_node_at_world(*world_pos) {
                    self.active_tool = CaptureTool::Text;
                    self.begin_reedit_text_node(existing, _viewport, window, cx);
                    return;
                }
                if self.crop_rect.is_some_and(|c| point_in_rect(*screen_pos, c))
                    && self.behavior.double_click_action != CaptureMouseAction::None
                {
                    self.execute_mouse_action(self.behavior.double_click_action, window, cx);
                    return;
                }
            } else if self.behavior.double_click_action != CaptureMouseAction::None
                && let Some(detected) = clicked_candidate(
                    &self.detected_chain, self.detected_chain_idx, *screen_pos, *screen_pos,
                )
            {
                self.crop_rect = Some(detected);
                self.confirm_crop(window, cx);
                self.execute_mouse_action(self.behavior.double_click_action, window, cx);
                return;
            }
        }

        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(320.0);
        let vh = f32::from(vp.height).max(240.0);

        match event {
            CanvasPointerEvent::Hover { screen_pos, .. } => {
                if self.ocr_select_mode {
                    if self.hover_crop_handle.is_some() {
                        self.hover_crop_handle = None;
                        cx.notify();
                    }
                    return;
                }
                if self.crop_confirmed {
                    let next_handle = self
                        .crop_rect
                        .and_then(|c| hit_test_crop_drag(c, screen_pos));
                    if next_handle != self.hover_crop_handle {
                        self.hover_crop_handle = next_handle;
                        cx.notify();
                    }
                } else {
                    if should_probe_uia(
                        self.active_tool,
                        self.crop_confirmed,
                        self.crop_interaction.is_some(),
                    ) {
                        self.probe_element_under_cursor(
                            screen_pos[0] as f64,
                            screen_pos[1] as f64,
                            cx,
                        );
                    }
                    cx.notify();
                }
            }
            CanvasPointerEvent::Down {
                screen_pos,
                button: 0,
                ..
            }
            | CanvasPointerEvent::DoubleClick { screen_pos, .. } => {
                self.cancel_uia_probe();
                if self.ocr_select_mode {
                    if let Some(crop) = self.crop_rect {
                        if point_in_rect(screen_pos, crop) {
                            self.ocr_selection_drag = Some((screen_pos, screen_pos));
                            self.ocr_selected_text.clear();
                            self.ocr_selected_rects.clear();
                            self.sync_ocr_overlay(cx);
                        } else if !self.ocr_selected_text.is_empty() {
                            self.ocr_selected_text.clear();
                            self.ocr_selected_rects.clear();
                            self.sync_ocr_overlay(cx);
                        }
                    }
                    return;
                }
                if self.crop_confirmed {
                    if let Some(crop) = self.crop_rect {
                        if let Some(kind) = hit_test_crop_drag(crop, screen_pos) {
                            self.invalidate_results();
                            self.crop_interaction = Some(CropInteraction {
                                kind,
                                start_screen: screen_pos,
                                initial_crop: crop,
                            });
                            cx.notify();
                            return;
                        }
                    }
                }
                // Keep the existing crop and OCR result until a real replacement drag.
                if self.crop_confirmed {
                    if let Some(initial_crop) = self.crop_rect {
                        self.crop_interaction = Some(CropInteraction {
                            kind: CropDragKind::Create,
                            start_screen: screen_pos,
                            initial_crop,
                        });
                        return;
                    }
                }
                self.invalidate_results();
                self.crop_confirmed = false;
                let init = RectF {
                    x: screen_pos[0],
                    y: screen_pos[1],
                    w: 0.0,
                    h: 0.0,
                };
                self.crop_rect = Some(init);
                self.crop_interaction = Some(CropInteraction {
                    kind: CropDragKind::Create,
                    start_screen: screen_pos,
                    initial_crop: init,
                });
                self.sync_crop_overlay(cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.crop_confirmed || self.crop_rect.is_some() {
                    self.invalidate_results();
                    self.crop_rect = None;
                    self.crop_confirmed = false;
                    self.crop_interaction = None;
                    self.hover_crop_handle = None;
                    self.ocr_enabled = false;
                    self.ocr_blocks.clear();
                    self.sync_crop_overlay(cx);
                } else {
                    window.remove_window();
                }
            }
            CanvasPointerEvent::Move {
                screen_pos,
                shift,
                alt,
                ..
            } => {
                if self.ocr_select_mode {
                    if let Some((start, _)) = self.ocr_selection_drag {
                        self.ocr_selection_drag = Some((start, screen_pos));
                        let (text, rects) = compute_ocr_drag_selection(
                            &self.ocr_blocks,
                            self.scale_factor,
                            self.ocr_origin_world,
                            start,
                            screen_pos,
                        );
                        self.ocr_selected_text = text;
                        self.ocr_selected_rects = rects;
                        self.sync_ocr_overlay(cx);
                    }
                    return;
                }
                if let Some(inter) = self.crop_interaction {
                    let aspect = if self.crop_aspect_locked && inter.kind != CropDragKind::Create {
                        Some(inter.initial_crop.w / inter.initial_crop.h.max(1.0))
                    } else {
                        None
                    };
                    let next = apply_crop_interaction_ex(
                        inter,
                        screen_pos,
                        vw,
                        vh,
                        shift,
                        alt,
                        aspect,
                    );
                    if self.crop_confirmed && inter.kind == CropDragKind::Create {
                        if !valid_new_crop(next) {
                            return;
                        }
                        self.invalidate_results();
                        self.crop_confirmed = false;
                    }
                    self.crop_rect = Some(next);
                    self.sync_crop_overlay(cx);
                }
            }
            CanvasPointerEvent::Up {
                screen_pos,
                button: 0,
                shift,
                alt,
                ..
            } => {
                if self.ocr_select_mode {
                    if let Some((start, _)) = self.ocr_selection_drag.take() {
                        let dist = (screen_pos[0] - start[0]).hypot(screen_pos[1] - start[1]);
                        if dist < 3.0 {
                            self.ocr_selected_text.clear();
                            self.ocr_selected_rects.clear();
                        } else {
                            let (text, rects) = compute_ocr_drag_selection(
                                &self.ocr_blocks,
                                self.scale_factor,
                                self.ocr_origin_world,
                                start,
                                screen_pos,
                            );
                            self.ocr_selected_text = text;
                            self.ocr_selected_rects = rects;
                        }
                        self.sync_ocr_overlay(cx);
                    }
                    return;
                }
                let Some(inter) = self.crop_interaction.take() else {
                    return;
                };
                let aspect = if self.crop_aspect_locked && inter.kind != CropDragKind::Create {
                    Some(inter.initial_crop.w / inter.initial_crop.h.max(1.0))
                } else {
                    None
                };
                let next = apply_crop_interaction_ex(
                    inter,
                    screen_pos,
                    vw,
                    vh,
                    shift,
                    alt,
                    aspect,
                );
                if inter.kind == CropDragKind::Create && self.crop_confirmed {
                    if !valid_new_crop(next) {
                        return;
                    }
                    self.invalidate_results();
                }
                if inter.kind != CropDragKind::Create {
                    self.crop_rect = Some(next);
                    self.crop_confirmed = true;
                    self.sync_crop_overlay(cx);
                    self.schedule_auto_ocr(cx);
                    return;
                }
                if valid_new_crop(next) {
                    self.crop_rect = Some(next);
                    self.confirm_crop(window, cx);
                } else if let Some(detected) = clicked_candidate(
                    &self.detected_chain,
                    self.detected_chain_idx,
                    inter.start_screen,
                    screen_pos,
                ) {
                    self.crop_rect = Some(detected);
                    self.confirm_crop(window, cx);
                } else {
                    self.crop_rect = None;
                    self.sync_crop_overlay(cx);
                }
            }
            _ => {}
        }
    }

    fn confirm_crop(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_uia_probe();
        self.detected_chain.clear();
        self.detected_chain_idx = 0;
        self.crop_confirmed = true;
        self.status_is_error = false;
        self.sync_crop_overlay(cx);
        if !self.watermark_auto_applied
            && self.watermark_cfg.auto_apply
            && !self.watermark_cfg.text.trim().is_empty()
        {
            self.watermark_auto_applied = true;
            self.apply_watermark_to_session(false, cx);
        }
        self.status_message = Some("选区已就绪".into());
        self.schedule_auto_ocr(cx);
        cx.notify();
    }

    fn reprobe_cursor(&mut self, cx: &mut Context<Self>) {
        if should_probe_uia(self.active_tool, self.crop_confirmed, self.crop_interaction.is_some())
            && let Some([x, y]) = self.cursor_screen
        {
            self.probe_element_under_cursor(x as f64, y as f64, cx);
        }
    }

    fn probe_element_under_cursor(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        self.cancel_uia_probe();
        if self.ui_detect_mode == UiDetectMode::Disabled {
            self.detected_chain.clear();
            self.detected_chain_idx = 0;
            let _ = self.session.update_overlay(|o| o.detected_window_rect = None);
            return;
        }
        let vw = (self.screen.physical_width as f32 / self.scale_factor).max(320.0);
        let vh = (self.screen.physical_height as f32 / self.scale_factor).max(240.0);
        let margin_logical = self.behavior.element_detect_margin as f32 / self.scale_factor;
        let window_rect = self.detect_meta.hit_window_candidate(x, y).map(|candidate| {
            apply_element_margin(
                RectF {
                    x: candidate.x as f32,
                    y: candidate.y as f32,
                    w: candidate.width as f32,
                    h: candidate.height as f32,
                },
                margin_logical,
                vw,
                vh,
            )
        });

        // L2 + L3 零延迟热路径：当前窗口的 UIA 矩形表已缓存时，纯内存查表 + 视觉边缘补全（< 1.5ms，直接 120Hz 跟手）
        if window_rect.is_some()
            && self.ui_detect_mode == UiDetectMode::Element
            && let Some(cached) = try_query_cached_elements(&self.detect_meta, x, y)
        {
            let refined = if let Some(img) = self.canvas.read(cx).capture_image()
                && let Some(bgra) = img.as_bytes(0)
            {
                refine_candidates_with_visual(&self.detect_meta, cached, bgra, x, y)
            } else {
                cached
            };
            let mut chain: Vec<RectF> = refined
                .into_iter()
                .map(|item| {
                    apply_element_margin(
                        RectF {
                            x: item.x as f32,
                            y: item.y as f32,
                            w: item.width as f32,
                            h: item.height as f32,
                        },
                        margin_logical,
                        vw,
                        vh,
                    )
                })
                .collect();
            if let Some(win_r) = window_rect {
                if chain
                    .last()
                    .is_none_or(|last| (last.w - win_r.w).abs() > 2.0 || (last.h - win_r.h).abs() > 2.0)
                {
                    chain.push(win_r);
                }
            }
            if let Some(&first) = chain.first() {
                self.detected_chain = chain;
                self.detected_chain_idx = 0;
                if let Err(err) = self.session.update_overlay(|o| o.detected_window_rect = Some(first)) {
                    tracing::warn!("更新元素吸附框失败：{err}");
                }
                self.canvas.update(cx, |_, cx| cx.notify());
                return;
            }
        }

        self.detected_chain.clear();
        self.detected_chain.extend(window_rect);
        self.detected_chain_idx = 0;
        if let Err(err) = self.session.update_overlay(|o| o.detected_window_rect = window_rect) {
            tracing::warn!("更新窗口吸附框失败：{err}");
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        if window_rect.is_none() || self.ui_detect_mode == UiDetectMode::WindowOnly {
            return;
        }

        self.uia_pending = Some((x, y));
        if self.uia_busy {
            return;
        }
        self.uia_busy = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let next = this.update(cx, |view, cx| {
                    if view.crop_confirmed
                        || view.crop_interaction.is_some()
                        || view.ui_detect_mode != UiDetectMode::Element
                    {
                        view.uia_pending = None;
                    }
                    view.uia_pending.take().map(|(x, y)| {
                        (
                            view.uia_probe_seq,
                            view.detect_meta.clone(),
                            view.canvas.read(cx).capture_image(),
                            x,
                            y,
                        )
                    })
                });
                let Ok(Some((seq, meta, base_img, x, y))) = next else {
                    if let Err(err) = this.update(cx, |view, _| view.uia_busy = false) {
                        tracing::debug!("探测窗口已关闭：{err}");
                    }
                    break;
                };
                let found: Result<Vec<window_candidates::WindowCandidate>, String> = cx
                    .background_executor()
                    .spawn(async move {
                        let items = query_elements_meta_blocking(&meta, x, y)?;
                        if let Some(img) = base_img
                            && let Some(bgra) = img.as_bytes(0)
                        {
                            Ok(refine_candidates_with_visual(&meta, items, bgra, x, y))
                        } else {
                            Ok(items)
                        }
                    })
                    .await;
                if this
                    .update(cx, |view, cx| {
                        if seq != view.uia_probe_seq
                            || view.crop_confirmed
                            || view.crop_interaction.is_some()
                            || view.ui_detect_mode != UiDetectMode::Element
                        {
                            return;
                        }
                        match found {
                            Ok(items) => {
                                let vw = (view.screen.physical_width as f32 / view.scale_factor)
                                    .max(320.0);
                                let vh = (view.screen.physical_height as f32 / view.scale_factor)
                                    .max(240.0);
                                let margin_l =
                                    view.behavior.element_detect_margin as f32 / view.scale_factor;
                                let mut chain: Vec<RectF> = items
                                    .into_iter()
                                    .map(|item| {
                                        apply_element_margin(
                                            RectF {
                                                x: item.x as f32,
                                                y: item.y as f32,
                                                w: item.width as f32,
                                                h: item.height as f32,
                                            },
                                            margin_l,
                                            vw,
                                            vh,
                                        )
                                    })
                                    .collect();
                                if let Some(cand) = view.detect_meta.hit_window_candidate(x, y) {
                                    let win_r = apply_element_margin(
                                        RectF {
                                            x: cand.x as f32,
                                            y: cand.y as f32,
                                            w: cand.width as f32,
                                            h: cand.height as f32,
                                        },
                                        margin_l,
                                        vw,
                                        vh,
                                    );
                                    if chain.last().is_none_or(|last| {
                                        (last.w - win_r.w).abs() > 2.0
                                            || (last.h - win_r.h).abs() > 2.0
                                    }) {
                                        chain.push(win_r);
                                    }
                                }
                                if let Some(&rect) = chain.first() {
                                    view.detected_chain = chain;
                                    view.detected_chain_idx = 0;
                                    if let Err(err) = view
                                        .session
                                        .update_overlay(|o| o.detected_window_rect = Some(rect))
                                    {
                                        tracing::warn!("更新 UIA 探测框失败：{err}");
                                    }
                                    view.canvas.update(cx, |_, cx| cx.notify());
                                }
                            }
                            Err(err) => tracing::debug!("UIA 探测失败，保留窗口候选框：{err}"),
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn invalidate_results(&mut self) {
        self.copy_feedback_generation.advance();
        self.request_generation.advance();
        self.auto_ocr_generation.advance();
        self.auto_ocr_task = None;
        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
        self.ocr_busy = false;
        self.ocr_pending = false;
        self.ocr_text.clear();
        self.ocr_error = None;
        self.ocr_elapsed_ms = None;
        self.ocr_panel_open = false;
        self.ocr_rgba = None;
        self.translate_requested = false;
        self.copy_ocr_on_ready = false;
        self.translation_target = TranslationLangKind::Zh;
        self.translation_items.clear();
        self.hovered_translation = None;
        self.hover_card_visible = false;
        self.hover_generation.advance();
        self.clear_text_selection = true;
        self.ocr_enabled = false;
        self.ocr_blocks.clear();
        self.ocr_select_mode = false;
        self.ocr_selection_drag = None;
        self.ocr_selected_text.clear();
        self.ocr_selected_rects.clear();
        self.selection_generation = self.selection_generation.wrapping_add(1);
        self.translation_overlay
            .invalidate_if_generation_changed(self.selection_generation);
        self.qr_results.clear();
        self.status_is_error = false;
        if matches!(
            self.active_async_op,
            Some(CaptureAsyncOp::Translate | CaptureAsyncOp::Qr)
        ) {
            self.active_async_op = None;
        }
    }

    fn guides_currently_visible(&self) -> bool {
        match self.behavior.show_guides_mode {
            GuidesMode::Always => true,
            GuidesMode::Never => false,
            GuidesMode::OnAlt => self.loupe_alt_held,
        }
    }

    fn sync_guides_overlay(&mut self, cx: &mut Context<Self>) {
        let guides_visible = self.guides_currently_visible();
        let cursor_guide = if guides_visible {
            self.cursor_screen
        } else {
            None
        };
        let crop_guides = guides_visible && self.crop_rect.is_some();
        let rule_of_thirds = self.behavior.show_rule_of_thirds && self.crop_rect.is_some();
        let _ = self.session.update_overlay(|o| {
            o.capture_cursor_guides = cursor_guide;
            o.capture_crop_guides = crop_guides;
            o.capture_rule_of_thirds = rule_of_thirds;
        });
        self.canvas.update(cx, |_, cx| cx.notify());
    }

    fn sync_crop_overlay(&mut self, cx: &mut Context<Self>) {
        let crop = self.crop_rect;
        let show_handles =
            self.crop_confirmed && self.active_tool == CaptureTool::Crop && !self.ocr_select_mode;
        let corner_radius = self.beautify.effective_corner_radius() as f32;
        let border_preview = if self.beautify.effect_mode == CaptureBorderMode::Border
            && self.beautify.strength > 0
        {
            Some((
                parse_hex_u32_rgba(&self.beautify.color),
                ((self.beautify.strength as f32 / 100.0) * 16.0).clamp(1.0, 16.0),
            ))
        } else {
            None
        };
        let guides_visible = self.guides_currently_visible();
        let cursor_guide = if guides_visible {
            self.cursor_screen
        } else {
            None
        };
        let crop_guides = guides_visible && crop.is_some();
        let rule_of_thirds = self.behavior.show_rule_of_thirds && crop.is_some();
        if let Err(err) = self.session.update_overlay(|o| {
            o.capture_crop = crop;
            o.capture_crop_corner_radius = corner_radius;
            o.capture_border_preview = border_preview;
            o.capture_cursor_guides = cursor_guide;
            o.capture_crop_guides = crop_guides;
            o.capture_rule_of_thirds = rule_of_thirds;
            o.show_resize_handles = show_handles;
            if crop.is_some() {
                o.detected_window_rect = None;
            }
            if !self.ocr_select_mode {
                o.ocr_blocks.clear();
            }
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |c, cx| {
            c.set_render_crop_world(crop);
            cx.notify();
        });
        cx.notify();
    }

    fn sync_ocr_overlay(&mut self, cx: &mut Context<Self>) {
        let scale = self.scale_factor;
        let origin = self.ocr_origin_world;
        let mut blocks: Vec<OcrOverlayBlock> = if self.ocr_select_mode {
            self.ocr_blocks
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let [x, y, w, h] =
                        ocr_physical_px_to_world_rect(b.x, b.y, b.width, b.height, scale, origin);
                    OcrOverlayBlock {
                        id: i as u64,
                        bounds_world: RectF { x, y, w, h },
                        hovered: false,
                        selected: false,
                        inline_translation: None,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.ocr_select_mode {
            let base_id = blocks.len() as u64 + 10_000;
            for (idx, rect) in self.ocr_selected_rects.iter().enumerate() {
                blocks.push(OcrOverlayBlock {
                    id: base_id + idx as u64,
                    bounds_world: *rect,
                    hovered: false,
                    selected: true,
                    inline_translation: None,
                });
            }
        }
        if let Err(err) = self.session.update_overlay(|o| {
            o.ocr_blocks = blocks;
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn exit_ocr_select_mode_state(&mut self) {
        self.ocr_select_mode = false;
        self.ocr_selection_drag = None;
        self.ocr_selected_text.clear();
        self.ocr_selected_rects.clear();
    }

    fn toggle_ocr_select_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy || !self.crop_confirmed {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
            if self.pending_text.is_some() {
                return;
            }
        }
        if self.ocr_select_mode {
            self.exit_ocr_select_mode_state();
            self.sync_ocr_overlay(cx);
            self.sync_crop_overlay(cx);
            self.status_is_error = false;
            self.status_message = Some("已退出选字模式，可拖动调整选区".into());
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        self.hide_translation();
        self.qr_results.clear();
        self.clear_draft_preview(cx);
        let _ = self.session.clear_selection();
        self.active_tool = CaptureTool::Crop;
        self.crop_interaction = None;
        self.hover_crop_handle = None;
        self.ocr_select_mode = true;
        self.ocr_selection_drag = None;
        self.ocr_selected_text.clear();
        self.ocr_selected_rects.clear();
        self.canvas
            .update(cx, |c, _| c.set_forward_pointer_to_session(false));
        self.status_is_error = false;
        if self.ocr_pending || (self.ocr_blocks.is_empty() && self.ocr_elapsed_ms.is_none()) {
            self.status_message = Some("正在识别文字…".into());
            if !self.ocr_pending {
                self.schedule_auto_ocr(cx);
            }
        } else if self.ocr_blocks.is_empty() {
            self.status_message = Some("当前选区未识别到文字".into());
        } else {
            self.status_message = Some("选字模式：拖动划选文字 · Ctrl+A 全选 · Ctrl+C 复制".into());
        }
        self.sync_crop_overlay(cx);
        self.sync_ocr_overlay(cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn select_tool(&mut self, tool: CaptureTool, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
            if self.pending_text.is_some() {
                return;
            }
        }
        self.cancel_uia_probe();
        self.clear_draft_preview(cx);
        self.exit_ocr_select_mode_state();
        self.qr_results.clear();
        self.hide_translation();
        if tool != CaptureTool::Watermark {
            self.watermark_editor_open = false;
        }
        self.active_tool = tool;
        if tool == CaptureTool::Spotlight {
            let color_hex = self.spotlight_stroke_color.clone();
            if let Ok(hsla) = Hsla::parse_hex(&color_hex) {
                self.color_picker
                    .update(cx, |s, cx| s.set_value(hsla, window, cx));
            }
        } else if tool == CaptureTool::Watermark {
            if let Some(existing_wm) = self.session.watermark_snapshot() {
                self.watermark_cfg = existing_wm;
                let txt = self.watermark_cfg.text.clone();
                self.watermark_input
                    .update(cx, |i, cx| i.set_value(txt, window, cx));
            } else if self.watermark_cfg.text.trim().is_empty() {
                // 开箱即用默认实时日期时间水印，点击即可出图
                self.watermark_cfg.text = "$yyyy-MM-dd HH:mm$".into();
                let txt = self.watermark_cfg.text.clone();
                self.watermark_input
                    .update(cx, |i, cx| i.set_value(txt, window, cx));
            }
            let color_hex = self.watermark_cfg.color.clone();
            if let Ok(hsla) = Hsla::parse_hex(&color_hex) {
                self.color_picker
                    .update(cx, |s, cx| s.set_value(hsla, window, cx));
            }
            if self.session.watermark_snapshot().is_none() {
                self.apply_watermark_to_session(false, cx);
            }
        }
        self.status_is_error = false;
        // 切换标注工具时保留已自动识别的 OCR 文本块供原位译图复用，仅在非选区模式下隐藏高亮框以免遮挡绘制。
        self.ocr_enabled = tool == CaptureTool::Crop && !self.ocr_blocks.is_empty();
        self.sync_ocr_overlay(cx);
        self.sync_crop_overlay(cx);

        if tool == CaptureTool::Crop {
            let _ = self.session.clear_selection();
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some("可拖动边框调整选区".into());
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }

        if tool == CaptureTool::Eraser {
            let _ = self.session.clear_selection();
            self.enter_engine_if_needed(cx);
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some("按住左键滑动擦除标注（不破坏底图，Ctrl+Z 恢复）".into());
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }

        if tool == CaptureTool::Watermark {
            let _ = self.session.clear_selection();
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some("水印模式 · 点击文字栏编辑内容，按 C 可吸取颜色".into());
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }

        if uses_lightweight_draft_preview(tool)
            || matches!(tool, CaptureTool::Text | CaptureTool::Step)
        {
            let _ = self.session.clear_selection();
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            self.status_message = Some(match tool {
                CaptureTool::Brush => "画笔模式 · 按 C 吸取画面颜色".into(),
                CaptureTool::Rectangle => "矩形标注 · 按住 Shift 正方形 · 按 C 吸色".into(),
                CaptureTool::Ellipse => "椭圆标注 · 按住 Shift 正圆 · 按 C 吸色".into(),
                CaptureTool::Line => "直线标注（按住 Shift 吸附角度 · 按 C 吸色）".into(),
                CaptureTool::Arrow => "箭头标注（按住 Shift 吸附角度 · 按 C 吸色）".into(),
                CaptureTool::Spotlight => {
                    "聚光灯 · 拖出重点区域（滚轮调暗度，Ctrl+滚轮调描边，Del 删最后一块）".into()
                }
                CaptureTool::Step => "单击连续编号 · 拖动移动 · 双击改号".into(),
                CaptureTool::Text => "点击画面直接输入文字（Ctrl+Enter 提交）".into(),
                CaptureTool::Mosaic => "拖动涂抹马赛克".into(),
                _ => "绘制标注".into(),
            });
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }

        // CaptureTool::Select — 直接进入引擎交互选择/移动标注
        self.enter_engine_if_needed(cx);
        if let Err(err) = self.session.run_command("tool.move", "{}") {
            self.status_message = Some(format!("切换工具失败：{err}"));
        } else {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(true));
            self.status_message =
                Some("选择标注 · 拖动线段或箭头中点调整弧度 · Delete 删除".into());
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn push_eraser_trail_sample(
        &mut self,
        world_pos: [f32; 2],
        radius: f32,
        cx: &mut Context<Self>,
    ) {
        self.eraser_trail_samples
            .push((world_pos, radius, Instant::now()));
        if self.eraser_trail_samples.len() > 256 {
            let drain = self.eraser_trail_samples.len() - 256;
            self.eraser_trail_samples.drain(0..drain);
        }
        self.sync_eraser_trail_overlay(cx);
        if !self.eraser_trail_animating {
            self.eraser_trail_animating = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let keep_going = this
                        .update(cx, |view, cx| {
                            view.sync_eraser_trail_overlay(cx);
                            if view.eraser_trail_samples.is_empty() {
                                view.eraser_trail_animating = false;
                                false
                            } else {
                                true
                            }
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn sync_eraser_trail_overlay(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.eraser_trail_samples.retain(|(_, _, t)| {
            now.saturating_duration_since(*t).as_secs_f32() * 1000.0
                < canvas_bridge::overlay::ERASER_TRAIL_FADE_MS
        });
        let trail: Vec<([f32; 2], f32, f32)> = self
            .eraser_trail_samples
            .iter()
            .map(|&(pos, radius, t)| {
                let age_ms = now.saturating_duration_since(t).as_secs_f32() * 1000.0;
                (
                    pos,
                    radius,
                    canvas_bridge::overlay::watercolor_trail_alpha(age_ms),
                )
            })
            .collect();
        let _ = self.session.update_overlay(|o| o.eraser_trail = trail);
        self.canvas.update(cx, |_, cx| cx.notify());
    }

    fn run_undo_redo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        let cmd = if redo { "edit.redo" } else { "edit.undo" };
        self.enter_engine_if_needed(cx);
        if let Err(err) = self.session.run_command(cmd, "{}") {
            self.status_is_error = true;
            self.status_message =
                Some(format!("{}失败：{err}", if redo { "重做" } else { "撤销" }));
        } else {
            let pulse_until = Instant::now() + Duration::from_millis(220);
            if redo {
                self.redo_pulse_until = Some(pulse_until);
            } else {
                self.undo_pulse_until = Some(pulse_until);
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(230))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    let now = Instant::now();
                    if view.undo_pulse_until.is_some_and(|t| now >= t) {
                        view.undo_pulse_until = None;
                    }
                    if view.redo_pulse_until.is_some_and(|t| now >= t) {
                        view.redo_pulse_until = None;
                    }
                    cx.notify();
                });
            })
            .detach();
            self.status_is_error = false;
            self.canvas
                .update(cx, |c, cx| c.notify_document_changed(cx));
            self.status_message = Some(if redo { "已重做" } else { "已撤销" }.into());
        }
        cx.notify();
    }

    /// 稳定选区后自动识别冻结底图；翻译和面板复用同一份 OCR。
    fn schedule_auto_ocr(&mut self, cx: &mut Context<Self>) {
        if !self.crop_confirmed || self.export_busy || self.ocr_pending {
            return;
        }
        self.auto_ocr_generation.advance();
        let generation = self.auto_ocr_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        self.ocr_origin_world = [crop.x, crop.y];
        self.ocr_pending = true;
        self.ocr_error = None;
        self.status_is_error = false;
        self.status_message = Some("识别中…".into());
        cx.notify();
        self.auto_ocr_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTO_OCR_DEBOUNCE_MS))
                .await;
            let valid = this
                .update(cx, |v, cx| {
                    let valid = should_run_auto_ocr(
                        v.auto_ocr_generation.0,
                        generation,
                        v.crop_confirmed,
                        v.crop_interaction.is_some(),
                        v.export_busy,
                    );
                    if !valid && v.auto_ocr_generation.accepts(generation) {
                        v.ocr_pending = false;
                        cx.notify();
                    }
                    valid
                })
                .unwrap_or(false);
            if !valid {
                return;
            }
            let started = Instant::now();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let image = session.capture_original_rgba(crop)?;
                    let recognized = ocr.recognize_rgba(image.clone())?;
                    Ok::<_, String>((recognized, Arc::new(image)))
                })
                .await;
            if let Err(error) = this.update(cx, |view, cx| {
                if !view.auto_ocr_generation.accepts(generation) {
                    return;
                }
                view.ocr_pending = false;
                view.ocr_elapsed_ms = Some(started.elapsed().as_millis());
                match result {
                    Ok((out, image)) => {
                        view.services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Ocr,
                            format!(
                                "截图 OCR 完成：{} 块，{}ms",
                                out.blocks.len(),
                                started.elapsed().as_millis()
                            ),
                        );
                        view.ocr_text = out.text;
                        view.ocr_blocks = out.blocks;
                        view.ocr_rgba = Some(image);
                        view.ocr_enabled = !view.ocr_blocks.is_empty()
                            && matches!(view.active_tool, CaptureTool::Crop | CaptureTool::Select);
                        view.status_is_error = false;
                        if view.ocr_select_mode {
                            view.status_message = Some(if view.ocr_text.trim().is_empty() {
                                "当前选区未识别到文字".into()
                            } else {
                                "选字模式：拖动划选文字 · Ctrl+A 全选 · Ctrl+C 复制".into()
                            });
                        } else {
                            view.status_message = Some(if view.ocr_text.trim().is_empty() {
                                "未识别到文字 · Shift+C 查看结果或重试".into()
                            } else {
                                "选字后 Ctrl+C 复制 · Shift+C 查看全文".into()
                            });
                        }
                        view.sync_ocr_overlay(cx);
                        if view.copy_ocr_on_ready {
                            view.copy_ocr_on_ready = false;
                            view.copy_ocr_full(false, cx);
                        }
                        if view.translate_requested {
                            view.run_inline_translate(cx);
                        } else if !view.auto_translated
                            && matches!(view.active_tool, CaptureTool::Crop | CaptureTool::Select)
                            && view.pending_text.is_none()
                            && view.annotation_drag.is_none()
                            && !view.ocr_text.trim().is_empty()
                            && view
                                .services
                                .settings
                                .load_settings()
                                .auto_translate_after_ocr
                        {
                            view.auto_translated = true;
                            view.run_inline_translate(cx);
                        }
                    }
                    Err(error) => {
                        view.services.record_log(
                            storage::runtime_logs::LogLevel::Warn,
                            storage::runtime_logs::LogSource::Ocr,
                            format!("截图 OCR 失败：{error}"),
                        );
                        view.translate_requested = false;
                        view.copy_ocr_on_ready = false;
                        view.ocr_error = Some(error.clone());
                        view.status_is_error = true;
                        view.status_message =
                            Some(format!("识别失败：{error} · Shift+C 打开面板重试"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("OCR 返回时截图窗口已关闭：{error}");
            }
        }));
    }

    fn run_inline_translate(&mut self, cx: &mut Context<Self>) {
        if self.ocr_busy || self.export_busy || !self.crop_confirmed {
            return;
        }
        // 缓存恢复也必须执行与首次翻译相同的模式切换。
        if self.active_async_op == Some(CaptureAsyncOp::Qr) {
            self.request_generation.advance();
            self.active_async_op = None;
        }
        self.qr_results.clear();
        self.exit_ocr_select_mode_state();
        self.active_tool = CaptureTool::Crop;
        self.clear_draft_preview(cx);
        if let Err(error) = self.session.clear_selection() {
            self.services.record_log(
                storage::runtime_logs::LogLevel::Warn,
                storage::runtime_logs::LogSource::Ocr,
                format!("截图翻译入口失败：无法清空图层选择：{error}"),
            );
            self.ocr_busy = false;
            self.active_async_op = None;
            self.status_is_error = true;
            self.status_message = Some(format!("无法进入译文模式：{error}"));
            cx.notify();
            return;
        }
        self.active_tool = CaptureTool::Crop;
        self.canvas
            .update(cx, |c, _| c.set_forward_pointer_to_session(false));
        self.sync_crop_overlay(cx);
        if self
            .translation_overlay
            .has_valid_cache(self.selection_generation)
            && self.translation_items.is_empty()
        {
            self.status_is_error = false;
            self.status_message = Some("未发现可翻译的文字".into());
            cx.notify();
            return;
        }
        if self
            .translation_overlay
            .try_toggle_cached(self.selection_generation)
        {
            self.clear_text_selection = true;
            self.hovered_translation = None;
            self.hover_card_visible = false;
            self.ocr_enabled = !self.translation_overlay.visible && !self.ocr_blocks.is_empty();
            self.sync_ocr_overlay(cx);
            self.status_is_error = false;
            self.status_message = Some(if self.translation_overlay.visible {
                "已显示译文 · 空格看原图 · C 单块 / Ctrl+Shift+C 全文复制".into()
            } else {
                "已恢复原文 · 再次点击翻译可显示缓存".into()
            });
            cx.notify();
            return;
        }
        self.translate_requested = true;
        if self.ocr_pending {
            self.status_message = Some("识别中…完成后自动翻译".into());
            cx.notify();
            return;
        }
        if self.ocr_elapsed_ms.is_none() || self.ocr_error.is_some() {
            self.schedule_auto_ocr(cx);
            return;
        }
        self.translate_requested = false;
        if self.ocr_blocks.is_empty() {
            self.status_message = Some("未发现可翻译的文字".into());
            cx.notify();
            return;
        }
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let sel_gen = self.selection_generation;
        let crop = self.effective_crop_logical();
        let blocks = self.ocr_blocks.clone();
        let origin = self.ocr_origin_world;
        let scale = self.scale_factor;
        let image = self.ocr_rgba.clone();
        let ocr = self.services.ocr.clone();
        let target = self.translation_target;
        let live = self.services.live.clone();
        let settings_revision = live.translation_rev();
        self.ocr_busy = true;
        self.active_async_op = Some(CaptureAsyncOp::Translate);
        self.status_is_error = false;
        self.status_message = Some("翻译中…".into());
        self.qr_results.clear();
        self.services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Ocr,
            format!(
                "截图翻译开始：{} 个 OCR 块，目标语言={}",
                blocks.len(),
                target.label()
            ),
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let heights: Vec<_> = blocks.iter().map(|b| b.height).collect();
                    let paragraphs = cluster_ocr_blocks(&blocks);
                    let translated = ocr.translate_blocks(paragraphs, target)?;
                    let overlays = build_translation_overlay_blocks(
                        &translated,
                        &heights,
                        origin,
                        crop,
                        scale,
                        image.as_deref(),
                        &blocks,
                    );
                    Ok::<_, String>((overlays, translated))
                })
                .await;
            if let Err(error) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation)
                    || view.selection_generation != sel_gen
                    || live.translation_rev() != settings_revision
                {
                    return;
                }
                view.ocr_busy = false;
                view.active_async_op = None;
                match result {
                    Ok((overlays, translated)) => {
                        view.services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Ocr,
                            format!("截图翻译完成：{} 个文本块", translated.len()),
                        );
                        let empty = translated.is_empty();
                        view.translation_items = translated;
                        view.translation_overlay.store_and_show(sel_gen, overlays);
                        if empty {
                            view.translation_overlay.visible = false;
                        }
                        view.clear_text_selection = true;
                        view.ocr_enabled = empty;
                        view.status_is_error = false;
                        view.status_message = Some(if empty {
                            "未发现可翻译的文字".into()
                        } else {
                            "已显示译文 · 空格看原图 · C 单块 / Ctrl+Shift+C 全文复制".into()
                        });
                    }
                    Err(error) => {
                        view.services.record_log(
                            storage::runtime_logs::LogLevel::Warn,
                            storage::runtime_logs::LogSource::Ocr,
                            format!("截图翻译失败：{error}"),
                        );
                        view.status_is_error = true;
                        view.status_message = Some(format!("翻译失败：{error} · 点击翻译重试"));
                    }
                }
                view.sync_ocr_overlay(cx);
                cx.notify();
            }) {
                tracing::debug!("翻译返回时截图窗口已关闭：{error}");
            }
        })
        .detach();
    }

    fn decode_qr(&mut self, cx: &mut Context<Self>) {
        if self.export_busy || self.active_async_op == Some(CaptureAsyncOp::Qr) {
            return;
        }
        self.hide_translation();
        // 扫码是明确的用户操作，不能被自动 OCR 的后续翻译回调覆盖。
        self.auto_ocr_generation.advance();
        self.auto_ocr_task = None;
        self.ocr_pending = false;
        self.exit_ocr_select_mode_state();
        self.ocr_enabled = false;
        self.sync_ocr_overlay(cx);
        self.ocr_busy = false;
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        self.qr_results.clear();
        self.qr_copied_index = None;
        self.qr_copy_generation.advance();
        self.active_async_op = Some(CaptureAsyncOp::Qr);
        self.status_is_error = false;
        self.status_message = Some("正在扫描二维码…".into());
        let services_log = self.services.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let image = session.capture_original_rgba(crop)?;
                    let mut png = std::io::Cursor::new(Vec::new());
                    image
                        .write_to(&mut png, image::ImageFormat::Png)
                        .map_err(|e| format!("编码二维码选区失败：{e}"))?;
                    ocr.decode_qr_png_detailed(png.get_ref())
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                if view.active_async_op == Some(CaptureAsyncOp::Qr) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(scan) => {
                        view.qr_results = scan
                            .items
                            .into_iter()
                            .map(|item| CaptureQrResult {
                                content: item.content,
                                bounds_world: qr_bounds_world(item.bounds_normalized, crop),
                            })
                            .collect();
                        view.status_is_error = false;
                        view.status_message = Some(if view.qr_results.is_empty() {
                            "未检测到可解码的二维码".into()
                        } else if scan.failed_candidates > 0 {
                            format!(
                                "已识别 {} 个二维码；部分疑似区域未能解码，可单独框选重试",
                                view.qr_results.len()
                            )
                        } else {
                            format!(
                                "已识别 {} 个二维码，点击各码旁的复制按钮",
                                view.qr_results.len()
                            )
                        });
                    }
                    Err(e) => {
                        services_log.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            storage::runtime_logs::LogSource::Screenshot,
                            format!("二维码解码失败：{e}"),
                        );
                        view.status_is_error = true;
                        view.status_message = Some(format!("二维码解码失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("二维码回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn copy_qr_result(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        let Some(content) = self.qr_results.get(index).map(|item| item.content.clone()) else {
            return;
        };
        match platform_win32::capture::clipboard::write_text(content) {
            Ok(()) => {
                self.qr_copied_index = Some(index);
                self.status_is_error = false;
                self.status_message = Some(format!("已复制第 {} 个二维码的内容", index + 1));
            }
            Err(error) => {
                self.qr_copied_index = None;
                self.status_is_error = true;
                self.status_message = Some(format!("复制二维码内容失败：{error}，请重试"));
            }
        }
        self.qr_copy_generation.advance();
        let generation = self.qr_copy_generation.0;
        let message = self.status_message.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            if let Err(error) = this.update(cx, |view, cx| {
                if view.qr_copy_generation.accepts(generation) {
                    view.qr_copied_index = None;
                    if !view.status_is_error && view.status_message == message {
                        view.status_message = None;
                    }
                    cx.notify();
                }
            }) {
                tracing::debug!("二维码复制提示所属窗口已关闭：{error}");
            }
        })
        .detach();
        cx.notify();
    }

    fn copy_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(0, window, cx);
    }
    fn save_capture_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(1, window, cx);
    }
    fn pin_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.export_capture(2, window, cx);
    }

    /// P15：`Alt+W` 将当前选区所在的底层业务窗口贴为 DWM 实时同步画中画贴图。
    fn pin_window_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(crop) = self.crop_rect else {
            self.status_is_error = true;
            self.status_message = Some("请先将光标停留在窗口上或框选区域后再按 Alt+W".into());
            cx.notify();
            return;
        };
        let scale = self.scale_factor.max(1.0);
        let px_x = self.screen.physical_origin_x + (crop.x * scale).round() as i32;
        let px_y = self.screen.physical_origin_y + (crop.y * scale).round() as i32;
        let px_w = (crop.w * scale).round().max(32.0) as i32;
        let px_h = (crop.h * scale).round().max(32.0) as i32;
        let center_x = px_x + px_w / 2;
        let center_y = px_y + px_h / 2;
        let spec = match platform_win32::pin::window_pip::find_pip_source_window(
            center_x,
            center_y,
            self.capture_hwnd,
            [px_x, px_y, px_w, px_h],
        ) {
            Ok(s) => s,
            Err(err) => {
                self.status_is_error = true;
                self.status_message = Some(format!("窗口贴图定位失败：{err}"));
                cx.notify();
                return;
            }
        };

        // 首帧备份 PNG（优先 PrintWindow 实时抓取，失败则用透明占位图保证窗口能成功注册 DWM 缩略图）
        let png = platform_win32::pin::window_pip::capture_pip_source_png(
            spec.source_hwnd,
            spec.source_crop,
        )
        .unwrap_or_else(|_| {
            let fallback = image::RgbaImage::from_pixel(
                (px_w as u32).clamp(32, 1920),
                (px_h as u32).clamp(32, 1080),
                image::Rgba([24, 28, 36, 255]),
            );
            let mut buf = std::io::Cursor::new(Vec::new());
            let _ = fallback.write_to(&mut buf, image::ImageFormat::Png);
            buf.into_inner()
        });

        let seq = PIN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let id = make_valid_pin_id("pip", seq);
        let title = spec.source_title.clone();
        let geometry = PinWindowGeometry {
            x: px_x,
            y: px_y,
            width: px_w as u32,
            height: px_h as u32,
            scale: 1.0,
            sequence: seq,
        };
        if let Err(err) = self.services.pins.create_with_kind(
            id.clone(),
            Arc::from(png),
            geometry,
            PinOptions::default(),
            platform_win32::pin::native_pin::PinKindData::WindowPip(spec),
        ) {
            self.status_is_error = true;
            self.status_message = Some(format!("创建窗口画中画贴图失败：{err}"));
            cx.notify();
            return;
        }
        self.services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "Alt+W 窗口画中画贴图创建成功：id={id}，源窗口=「{title}」，尺寸={px_w}×{px_h}"
            ),
        );
        window.remove_window();
    }

    fn export_capture(&mut self, action: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
            if self.pending_text.is_some() {
                return;
            }
        }
        let op = match action {
            0 => CaptureAsyncOp::Copy,
            1 => CaptureAsyncOp::Save,
            _ => CaptureAsyncOp::Pin,
        };
        self.export_busy = true;
        self.active_async_op = Some(op);
        self.status_is_error = false;
        self.status_message = Some(match op {
            CaptureAsyncOp::Copy => "正在复制…".into(),
            CaptureAsyncOp::Save => "正在保存 PNG…".into(),
            _ => "正在贴图…".into(),
        });
        let crop = self.effective_crop_logical();
        // P08：若处于贴图原地标注模式，导出后直接回写贴图叠加层并关闭覆盖层
        if let Some(pin_id) = self.annotate_target_pin_id.clone() {
            let scale = self.scale_factor;
            let session = self.session.clone();
            let translation_overlays = self.translation_overlay.export_blocks().to_vec();
            let beautify = self.beautify.clone();
            self.status_message = Some("正在写回贴图标注…".into());
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let png = session.export_crop_png_bytes_with_effects(
                            crop,
                            scale as f64,
                            &translation_overlays,
                            Some(&beautify),
                        )?;
                        platform_win32::pin::native_pin::set_annotated_png(
                            &pin_id,
                            Arc::from(png.into_boxed_slice()),
                        );
                        Ok::<(), String>(())
                    })
                    .await;
                let _ = this.update_in(cx, |view, window, cx| {
                    view.export_busy = false;
                    view.active_async_op = None;
                    match res {
                        Ok(()) => window.remove_window(),
                        Err(err) => {
                            view.status_is_error = true;
                            view.status_message = Some(format!("写回贴图标注失败：{err}"));
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
            return;
        }
        self.record_crop_history_async(crop, cx);
        let clipboard_owner = self.capture_hwnd;
        let executor = cx.background_executor().clone();
        let scale = self.scale_factor;
        let session = self.session.clone();
        let services = self.services.clone();
        let services_log = self.services.clone();
        let origin = (self.screen.physical_origin_x, self.screen.physical_origin_y);
        let translation_overlays = self.translation_overlay.export_blocks().to_vec();
        let beautify = self.beautify.clone();
        let behavior = self.behavior.clone();
        let prev_foreground = self.prev_foreground.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        0 => {
                            if !behavior.auto_save_on_copy
                                && translation_overlays.is_empty()
                                && !beautify.is_active()
                                && let Some(owner) = clipboard_owner
                                && let Some((w, h)) = session.try_copy_plain_capture(
                                    crop,
                                    |w, h, stride, bytes| {
                                        platform_win32::capture::clipboard::write_capture_bgra(
                                            owner, w, h, stride, bytes,
                                        )
                                    },
                                )?
                            {
                                services.record_log(
                                    storage::runtime_logs::LogLevel::Info,
                                    storage::runtime_logs::LogSource::Screenshot,
                                    format!("截图已复制到剪贴板（{w}×{h}）"),
                                );
                                return Ok(None);
                            }
                            let img = session.export_crop_rgba_with_effects(
                                crop,
                                scale as f64,
                                &translation_overlays,
                                Some(&beautify),
                            )?;
                            platform_win32::capture::clipboard::write_rgba(
                                img.width(),
                                img.height(),
                                img.as_raw(),
                            )?;
                            services.record_log(
                                storage::runtime_logs::LogLevel::Info,
                                storage::runtime_logs::LogSource::Screenshot,
                                format!("截图已复制到剪贴板（{}×{}）", img.width(), img.height()),
                            );
                            if behavior.auto_save_on_copy {
                                executor.spawn(async move {
                                    if let Err(err) = save_copied_capture(&services, img) {
                                        services.record_log(
                                            storage::runtime_logs::LogLevel::Warn,
                                            storage::runtime_logs::LogSource::Screenshot,
                                            format!("截图已复制，自动保存或历史写入失败：{err}"),
                                        );
                                    }
                                }).detach();
                            }
                        }
                        1 => {
                            let png = session.export_crop_png_bytes_with_effects(
                                crop,
                                scale as f64,
                                &translation_overlays,
                                Some(&beautify),
                            )?;
                            let cfg = services.settings.load_settings();
                            let target = storage::config::ensure_unique_output_path(
                                &cfg.save_directory,
                                cfg.file_naming_pattern,
                                "png",
                            )?;
                            storage::paths::write_atomic(&target, &png)?;
                            services.record_log(
                                storage::runtime_logs::LogLevel::Info,
                                storage::runtime_logs::LogSource::Screenshot,
                                format!("截图已保存至 {}（{} 字节）", target.display(), png.len()),
                            );
                            if let Err(err) = services.storage.history.create(&png) {
                                services.record_log(
                                    storage::runtime_logs::LogLevel::Warn,
                                    storage::runtime_logs::LogSource::Screenshot,
                                    format!("截图历史写入失败：{err}"),
                                );
                                return Ok(Some(format!(
                                    "已保存至 {}，历史写入失败：{err}",
                                    target.display()
                                )));
                            }
                            services.live.bump_history();
                            services.router.show_save_toast("截图已保存".into(), target);
                        }
                        _ => {
                            let img = session.export_crop_rgba_with_effects(
                                crop,
                                scale as f64,
                                &translation_overlays,
                                Some(&beautify),
                            )?;
                            if behavior.pin_also_copies
                                && let Err(err) = platform_win32::capture::clipboard::write_rgba(
                                    img.width(),
                                    img.height(),
                                    img.as_raw(),
                                )
                            {
                                services.record_log(
                                    storage::runtime_logs::LogLevel::Warn,
                                    storage::runtime_logs::LogSource::Screenshot,
                                    format!("贴图时同步复制失败：{err}"),
                                );
                            }
                            let seq = PIN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                            let id = make_valid_pin_id("capture", seq);
                            let geometry = PinWindowGeometry {
                                x: origin.0 + (crop.x * scale).round() as i32,
                                y: origin.1 + (crop.y * scale).round() as i32,
                                width: img.width().max(16),
                                height: img.height().max(16),
                                scale: 1.0,
                                sequence: seq,
                            };
                            services.pins.create_rgba(
                                id.clone(),
                                img,
                                geometry,
                                PinOptions::for_new_pin(),
                            )?;
                            services.record_log(
                                storage::runtime_logs::LogLevel::Info,
                                storage::runtime_logs::LogSource::Screenshot,
                                format!(
                                    "截图置顶贴图创建成功：id={id}，位置=({}, {})，尺寸={}×{}",
                                    geometry.x, geometry.y, geometry.width, geometry.height
                                ),
                            );
                        }
                    }
                    Ok::<Option<String>, String>(None)
                })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                if view.active_async_op == Some(op) {
                    view.active_async_op = None;
                }
                match result {
                    Ok(None) => {
                        window.remove_window();
                        if action == 0 && behavior.copy_auto_pastes {
                            if let Some(target) = prev_foreground.clone() {
                                std::thread::spawn(move || {
                                    std::thread::sleep(Duration::from_millis(60));
                                    if let Err(e) = target.paste(|| Ok(())) {
                                        tracing::debug!("复制后自动粘贴忽略：{e}");
                                    }
                                });
                            }
                        }
                    }
                    Ok(Some(warning)) => {
                        view.status_is_error = false;
                        view.status_message = Some(warning.clone());
                        window.push_notification(Notification::warning(warning), cx);
                    }
                    Err(err) => {
                        let source = if op == CaptureAsyncOp::Pin {
                            storage::runtime_logs::LogSource::Screenshot
                        } else {
                            storage::runtime_logs::LogSource::Screenshot
                        };
                        let op_name = match op {
                            CaptureAsyncOp::Copy => "复制截图",
                            CaptureAsyncOp::Save => "保存截图",
                            _ => "创建贴图",
                        };
                        services_log.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            source,
                            format!("截图内{op_name}失败：{err}"),
                        );
                        let msg = format!("{op_name}失败：{err}");
                        view.status_is_error = true;
                        view.status_message = Some(msg.clone());
                        window.push_notification(Notification::error(msg), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("截图处理完成时窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn open_in_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        if self.pending_text.is_some() {
            self.commit_pending_text(window, cx);
            if self.pending_text.is_some() {
                return;
            }
        }
        self.invalidate_results();
        self.export_busy = true;
        self.status_message = Some("正在转入画板…".into());
        let session = self.session.clone();
        let router = self.services.router.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    session.ensure_screenshot_injected()?;
                    session.update_overlay(|o| {
                        o.capture_crop = None;
                        o.detected_window_rect = None;
                        o.show_resize_handles = true;
                        o.ocr_blocks.clear();
                        o.draft_preview = None;
                    })?;
                    Ok::<Arc<CoreSession>, String>(session)
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                match res {
                    Ok(session) => {
                        router.open_session_in_studio("截图编辑".into(), session);
                        window.remove_window();
                    }
                    Err(err) => {
                        view.status_message = Some(format!("转入画板失败：{err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn switch_to_region_record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.invalidate_results();
        let crop = self.effective_crop_logical();
        let max_w = self.screen.physical_width.max(2);
        let max_h = self.screen.physical_height.max(2);
        let rx = (crop.x * self.scale_factor)
            .round()
            .clamp(0.0, (max_w - 2) as f32) as u32;
        let ry = (crop.y * self.scale_factor)
            .round()
            .clamp(0.0, (max_h - 2) as f32) as u32;
        let rw = (crop.w * self.scale_factor)
            .round()
            .clamp(2.0, (max_w - rx) as f32) as u32;
        let rh = (crop.h * self.scale_factor)
            .round()
            .clamp(2.0, (max_h - ry) as f32) as u32;

        let cfg = self.services.settings.load_settings();
        let profile = cfg.active_record_profile();
        let req = RecordLaunchRequest {
            monitor: MonitorRect {
                x: self.screen.physical_origin_x,
                y: self.screen.physical_origin_y,
                width: max_w,
                height: max_h,
            },
            crop: CropRect {
                x: rx,
                y: ry,
                width: rw,
                height: rh,
            }
            .aligned_even(),
            save_dir: cfg.save_directory,
            fps: profile.fps,
            quality: profile.quality,
            countdown_secs: profile.countdown_secs,
            format: cfg.record_format,
            include_cursor: cfg.record_include_cursor,
        };
        if let Err(err) = req.crop.validate_within(max_w, max_h) {
            self.services.record_log(
                storage::runtime_logs::LogLevel::Error,
                storage::runtime_logs::LogSource::Screenshot,
                format!("截图转区域录屏校验失败：{err}"),
            );
            self.status_is_error = true;
            self.status_message = Some(format!("录屏区域无效：{err}"));
            cx.notify();
            return;
        }
        self.services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "从截图进入区域录屏：选区=({}, {}, {}×{})，显示器=({}, {}, {}×{})，格式={}",
                req.crop.x,
                req.crop.y,
                req.crop.width,
                req.crop.height,
                req.monitor.x,
                req.monitor.y,
                req.monitor.width,
                req.monitor.height,
                req.format.label()
            ),
        );
        self.services.router.start_region_recording(req);
        window.remove_window();
    }

    /// L01：从截图选区切入全新纯 Rust 增量长截图模式（快捷键 `L` 或工具栏按钮）。
    fn switch_to_long_capture(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.invalidate_results();
        let crop = self.effective_crop_logical();
        let abs_x = self.screen.physical_origin_x + (crop.x * self.scale_factor).round() as i32;
        let abs_y = self.screen.physical_origin_y + (crop.y * self.scale_factor).round() as i32;
        let abs_w = (crop.w * self.scale_factor).round().max(32.0) as u32;
        let abs_h = (crop.h * self.scale_factor).round().max(32.0) as u32;
        let center_x = abs_x + (abs_w as i32) / 2;
        let center_y = abs_y + (abs_h as i32) / 2;

        // 多屏覆盖时精准匹配选区中心所在的物理显示器，确保局部 DXGI 采样命中对应输出
        let target_mon = self
            .monitors
            .iter()
            .find(|m| {
                center_x >= m.physical_origin_x
                    && center_x < m.physical_origin_x + m.physical_width as i32
                    && center_y >= m.physical_origin_y
                    && center_y < m.physical_origin_y + m.physical_height as i32
            })
            .copied()
            .unwrap_or(self.screen);

        let max_w = target_mon.physical_width.max(32);
        let max_h = target_mon.physical_height.max(32);
        let rx = (abs_x - target_mon.physical_origin_x).clamp(0, (max_w - 32) as i32) as u32;
        let ry = (abs_y - target_mon.physical_origin_y).clamp(0, (max_h - 32) as i32) as u32;
        let rw = abs_w.clamp(32, max_w - rx);
        let rh = abs_h.clamp(32, max_h - ry);

        let cfg = self.services.settings.load_settings();
        let req = LongCaptureLaunchRequest {
            monitor: MonitorRect {
                x: target_mon.physical_origin_x,
                y: target_mon.physical_origin_y,
                width: max_w,
                height: max_h,
            },
            crop: CropRect {
                x: rx,
                y: ry,
                width: rw,
                height: rh,
            },
            save_dir: cfg.save_directory,
        };
        self.services.record_log(
            storage::runtime_logs::LogLevel::Info,
            storage::runtime_logs::LogSource::Screenshot,
            format!(
                "从截图进入增量长截图：选区=({}, {}, {}×{})，显示器=({}, {}, {}×{})",
                req.crop.x,
                req.crop.y,
                req.crop.width,
                req.crop.height,
                req.monitor.x,
                req.monitor.y,
                req.monitor.width,
                req.monitor.height,
            ),
        );
        self.services.router.start_long_capture(req);
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let next_alt = event.keystroke.modifiers.alt;
        if self.loupe_alt_held != next_alt {
            self.loupe_alt_held = next_alt;
            self.sync_guides_overlay(cx);
        }
        if self.size_editor_open
            && (self.crop_x_input.focus_handle(cx).is_focused(window)
                || self.crop_y_input.focus_handle(cx).is_focused(window)
                || self.crop_w_input.focus_handle(cx).is_focused(window)
                || self.crop_h_input.focus_handle(cx).is_focused(window))
        {
            match event.keystroke.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    self.size_editor_open = false;
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
                "enter" => {
                    cx.stop_propagation();
                    self.apply_size_editor_inputs(window, cx);
                }
                _ => {}
            }
            return;
        }
        if self.watermark_editor_open && self.watermark_input.focus_handle(cx).is_focused(window) {
            let composing = self.watermark_input.read(cx).is_composing();
            if !composing {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        self.watermark_cfg.text = self.watermark_backup_text.clone();
                        let restore = self.watermark_cfg.text.clone();
                        self.watermark_input
                            .update(cx, |i, cx| i.set_value(restore, window, cx));
                        self.watermark_editor_open = false;
                        self.apply_watermark_to_session(false, cx);
                        window.focus(&self.focus_handle, cx);
                        return;
                    }
                    "enter" if event.keystroke.modifiers.control => {
                        cx.stop_propagation();
                        self.watermark_cfg.text = self.watermark_input.read(cx).value().to_string();
                        self.watermark_editor_open = false;
                        self.apply_watermark_to_session(true, cx);
                        window.focus(&self.focus_handle, cx);
                        return;
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.pending_text.is_some() && self.text_input.focus_handle(cx).is_focused(window) {
            let composing = self.text_input.read(cx).is_composing();
            if !composing && self.pending_text.as_ref().is_some_and(|a| a.is_step) {
                match event.keystroke.key.as_str() {
                    "enter" => {
                        cx.stop_propagation();
                        self.commit_pending_text(window, cx);
                        return;
                    }
                    "escape" => {
                        cx.stop_propagation();
                        self.cancel_pending_text(window, cx);
                        return;
                    }
                    _ => {}
                }
            }
            match decide_inline_text_key_action(
                event.keystroke.key.as_str(),
                event.keystroke.modifiers.control,
                composing,
            ) {
                InlineTextKeyAction::PassToIme | InlineTextKeyAction::NewlineOrEdit => return,
                InlineTextKeyAction::Commit => {
                    cx.stop_propagation();
                    self.commit_pending_text(window, cx);
                    return;
                }
                InlineTextKeyAction::Cancel => {
                    cx.stop_propagation();
                    self.cancel_pending_text(window, cx);
                    if !self.export_busy {
                        window.remove_window();
                    }
                    return;
                }
            }
        }
        if self.text_input.focus_handle(cx).is_focused(window) {
            return;
        }
        if self.ocr_select_mode {
            let key = event.keystroke.key.as_str();
            let m = event.keystroke.modifiers;
            match decide_ocr_mode_key_action(key, m.control, m.shift) {
                OcrModeKeyAction::CopyText => {
                    cx.stop_propagation();
                    let (text, label) = if !self.ocr_selected_text.trim().is_empty() {
                        (self.ocr_selected_text.clone(), "选中文字")
                    } else {
                        (self.ocr_text.clone(), "全部识别文字")
                    };
                    if text.trim().is_empty() {
                        self.status_is_error = true;
                        self.status_message = Some("暂无可复制的识别文字".into());
                    } else {
                        match platform_win32::capture::clipboard::write_text(text) {
                            Ok(()) => {
                                self.status_is_error = false;
                                self.status_message = Some(format!("已复制{label}"));
                            }
                            Err(err) => {
                                self.status_is_error = true;
                                self.status_message = Some(format!("复制{label}失败：{err}"));
                            }
                        }
                    }
                    cx.notify();
                    return;
                }
                OcrModeKeyAction::SelectAll => {
                    cx.stop_propagation();
                    let (text, rects) = select_all_ocr_blocks(
                        &self.ocr_blocks,
                        self.scale_factor,
                        self.ocr_origin_world,
                    );
                    self.ocr_selected_text = text;
                    self.ocr_selected_rects = rects;
                    self.status_is_error = false;
                    self.status_message = Some(if self.ocr_selected_text.is_empty() {
                        "当前选区未识别到文字".into()
                    } else {
                        "已全选识别文字，按 Ctrl+C 复制".into()
                    });
                    self.sync_ocr_overlay(cx);
                    return;
                }
                OcrModeKeyAction::CloseWindow => {
                    cx.stop_propagation();
                    if !self.export_busy {
                        window.remove_window();
                    }
                    return;
                }
                OcrModeKeyAction::PassThrough => {}
            }
        }
        if self.handle_text_key(event, window, cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let has_selected_node = self.session.has_selection()
            || (self.active_tool == CaptureTool::Spotlight
                && self.session.spotlight_snapshot().is_some());
        let has_ocr_or_qr = self.ocr_enabled || !self.qr_results.is_empty() || self.ocr_busy;
        let has_crop = self.crop_rect.is_some() || self.crop_interaction.is_some();
        let in_annotation_tool = !matches!(
            self.active_tool,
            CaptureTool::Crop | CaptureTool::Select | CaptureTool::Eraser
        );
        let action = decide_capture_key_action(
            key,
            event.keystroke.modifiers.control,
            event.keystroke.modifiers.shift,
            event.keystroke.modifiers.alt,
            self.pending_text.is_some(),
            has_ocr_or_qr,
            in_annotation_tool,
            has_selected_node,
            has_crop,
            self.crop_confirmed,
        );
        match action {
            CaptureKeyAction::None => {}
            CaptureKeyAction::CancelInlineText => {
                cx.stop_propagation();
                self.cancel_pending_text(window, cx);
            }
            CaptureKeyAction::ExitAnnotationToolOrSelection => {
                cx.stop_propagation();
                if self.export_busy {
                    return;
                }
                let _ = self.session.clear_selection();
                self.select_tool(CaptureTool::Crop, window, cx);
            }
            CaptureKeyAction::ClearOcrOrQr => {
                cx.stop_propagation();
                if self.export_busy {
                    return;
                }
                self.invalidate_results();
                self.sync_ocr_overlay(cx);
            }
            CaptureKeyAction::ClearCrop => {
                cx.stop_propagation();
                if self.export_busy {
                    return;
                }
                self.invalidate_results();
                self.crop_rect = None;
                self.crop_confirmed = false;
                self.crop_interaction = None;
                self.hover_crop_handle = None;
                self.sync_crop_overlay(cx);
            }
            CaptureKeyAction::CloseWindow => {
                cx.stop_propagation();
                if !self.export_busy {
                    window.remove_window();
                }
            }
            CaptureKeyAction::DeleteSelectedNodes => {
                cx.stop_propagation();
                if self.export_busy {
                    return;
                }
                self.enter_engine_if_needed(cx);
                if !self.session.has_selection() && self.active_tool == CaptureTool::Spotlight {
                    match self.session.run_command("capture.deleteSpotlightHole", "{}") {
                        Ok(()) => {
                            let remaining = self
                                .session
                                .spotlight_snapshot()
                                .map(|m| m.holes.len())
                                .unwrap_or(0);
                            self.status_is_error = false;
                            self.status_message = Some(if remaining == 0 {
                                "已移除全部聚光灯".into()
                            } else {
                                format!("已删除最近聚光灯（剩余 {remaining} 处）")
                            });
                            self.canvas
                                .update(cx, |c, cx| c.notify_document_changed(cx));
                            cx.notify();
                        }
                        Err(err) => {
                            tracing::debug!("删除聚光灯区域忽略：{err}");
                        }
                    }
                    return;
                }
                match self.session.run_command("edit.delete", "{}") {
                    Ok(()) => {
                        self.status_is_error = false;
                        self.status_message = Some("已删除选中标注".into());
                        self.canvas
                            .update(cx, |c, cx| c.notify_document_changed(cx));
                        cx.notify();
                    }
                    Err(err) => {
                        tracing::debug!("删除选中标注忽略：{err}");
                    }
                }
            }
            CaptureKeyAction::NudgeCursor(dx, dy) => {
                cx.stop_propagation();
                let cur = platform_win32::window_style::cursor_screen_pos();
                let next = step_cursor_phys(
                    cur,
                    dx,
                    dy,
                    (self.screen.physical_origin_x, self.screen.physical_origin_y),
                    (self.screen.physical_width, self.screen.physical_height),
                );
                if platform_win32::window_style::set_cursor_screen_pos(next.0, next.1).is_ok() {
                    let local_x =
                        (next.0 - self.screen.physical_origin_x) as f32 / self.scale_factor;
                    let local_y =
                        (next.1 - self.screen.physical_origin_y) as f32 / self.scale_factor;
                    self.cursor_screen = Some([local_x, local_y]);
                    cx.notify();
                }
            }
            CaptureKeyAction::CopyLoupeColor => {
                cx.stop_propagation();
                if let Some((rgb_px, px_x, px_y)) = self.current_loupe_pixel() {
                    let (fmt_name, formatted) = format_loupe_with_entries(
                        rgb_px,
                        &self.loupe_color_formats,
                        self.loupe_format_idx,
                    );
                    match platform_win32::capture::clipboard::write_text(formatted.clone()) {
                        Ok(()) => {
                            self.status_is_error = false;
                            self.status_message =
                                Some(format!("已复制色值 [{fmt_name}] {formatted}"));
                            self.services.record_log(
                                storage::runtime_logs::LogLevel::Info,
                                storage::runtime_logs::LogSource::Screenshot,
                                format!(
                                    "截图取色已复制：{formatted}（格式 {fmt_name}，坐标 {px_x}, {px_y}）"
                                ),
                            );
                        }
                        Err(err) => {
                            self.status_is_error = true;
                            self.status_message = Some(format!("复制色值失败：{err}"));
                        }
                    }
                    cx.notify();
                }
            }
            CaptureKeyAction::PickAnnotationColor => {
                cx.stop_propagation();
                if let Some((rgb_px, _, _)) = self.current_loupe_pixel() {
                    let hex = format!("#{:02X}{:02X}{:02X}", rgb_px[0], rgb_px[1], rgb_px[2]);
                    self.annotation_color = hex.clone();
                    if let Ok(hsla) = Hsla::parse_hex(&hex) {
                        self.color_picker
                            .update(cx, |s, cx| s.set_value(hsla, window, cx));
                    }
                    if self.active_tool == CaptureTool::Spotlight {
                        self.spotlight_stroke_color = hex.clone();
                        self.sync_spotlight_style(cx);
                    } else if self.active_tool == CaptureTool::Watermark {
                        self.watermark_cfg.color = hex.clone();
                        self.apply_watermark_to_session(true, cx);
                    }
                    self.status_is_error = false;
                    self.status_message = Some(format!("颜色已应用 {hex}"));
                    cx.notify();
                }
            }
            CaptureKeyAction::CopyLoupeCoords => {
                cx.stop_propagation();
                if let Some((_, px_x, px_y)) = self.current_loupe_pixel() {
                    let (cx_val, cy_val, is_rel) = compute_loupe_coords(
                        px_x,
                        px_y,
                        self.crop_rect,
                        self.scale_factor,
                        self.loupe_relative_coords,
                    );
                    let coord_text = format!("{cx_val}, {cy_val}");
                    let mode_label = if is_rel { "选区相对坐标" } else { "屏幕坐标" };
                    match platform_win32::capture::clipboard::write_text(coord_text.clone()) {
                        Ok(()) => {
                            self.status_is_error = false;
                            self.status_message =
                                Some(format!("已复制{mode_label} ({coord_text})"));
                        }
                        Err(err) => {
                            self.status_is_error = true;
                            self.status_message = Some(format!("复制坐标失败：{err}"));
                        }
                    }
                    cx.notify();
                }
            }
            CaptureKeyAction::ToggleLoupeFormat => {
                let enabled_count = self
                    .loupe_color_formats
                    .iter()
                    .filter(|e| e.enabled)
                    .count()
                    .max(1);
                self.loupe_format_idx = (self.loupe_format_idx + 1) % enabled_count;
                cx.notify();
            }
            CaptureKeyAction::ToggleLoupeCoordMode => {
                cx.stop_propagation();
                self.loupe_relative_coords = !self.loupe_relative_coords;
                self.status_is_error = false;
                self.status_message = Some(
                    if self.loupe_relative_coords && self.crop_rect.is_some() {
                        "放大镜坐标系：选区相对坐标".into()
                    } else {
                        "放大镜坐标系：屏幕绝对坐标".into()
                    },
                );
                cx.notify();
            }
            CaptureKeyAction::SelectSpotlightTool => {
                cx.stop_propagation();
                self.select_tool(CaptureTool::Spotlight, window, cx);
            }
            CaptureKeyAction::SelectWatermarkTool => {
                cx.stop_propagation();
                self.select_tool(CaptureTool::Watermark, window, cx);
            }
            CaptureKeyAction::AdjustCropMove(dx, dy) => {
                cx.stop_propagation();
                if let Some(crop) = self.crop_rect {
                    let vp = window.viewport_size();
                    let next = adjust_crop_rect_by_key(
                        crop,
                        0,
                        dx,
                        dy,
                        1.0 / self.scale_factor,
                        f32::from(vp.width).max(320.0),
                        f32::from(vp.height).max(240.0),
                    );
                    self.invalidate_results();
                    self.crop_rect = Some(next);
                    self.sync_crop_overlay(cx);
                    self.schedule_auto_ocr(cx);
                }
            }
            CaptureKeyAction::AdjustCropShrink(dx, dy) => {
                cx.stop_propagation();
                if let Some(crop) = self.crop_rect {
                    let vp = window.viewport_size();
                    let next = adjust_crop_rect_by_key(
                        crop,
                        1,
                        dx,
                        dy,
                        1.0 / self.scale_factor,
                        f32::from(vp.width).max(320.0),
                        f32::from(vp.height).max(240.0),
                    );
                    self.invalidate_results();
                    self.crop_rect = Some(next);
                    self.sync_crop_overlay(cx);
                    self.schedule_auto_ocr(cx);
                }
            }
            CaptureKeyAction::AdjustCropExpand(dx, dy) => {
                cx.stop_propagation();
                if let Some(crop) = self.crop_rect {
                    let vp = window.viewport_size();
                    let next = adjust_crop_rect_by_key(
                        crop,
                        2,
                        dx,
                        dy,
                        1.0 / self.scale_factor,
                        f32::from(vp.width).max(320.0),
                        f32::from(vp.height).max(240.0),
                    );
                    self.invalidate_results();
                    self.crop_rect = Some(next);
                    self.sync_crop_overlay(cx);
                    self.schedule_auto_ocr(cx);
                }
            }
            CaptureKeyAction::SelectAllScreen => {
                cx.stop_propagation();
                self.select_screen_ctrl_a(window, cx);
            }
            CaptureKeyAction::ToggleUiDetectMode => {
                cx.stop_propagation();
                self.ui_detect_mode = match self.ui_detect_mode {
                    UiDetectMode::Element => UiDetectMode::WindowOnly,
                    UiDetectMode::WindowOnly => UiDetectMode::Disabled,
                    UiDetectMode::Disabled => UiDetectMode::Element,
                };
                self.status_is_error = false;
                self.status_message = Some(format!(
                    "定位模式：{}（Tab 循环切换）",
                    self.ui_detect_mode.label()
                ));
                if let Some([sx, sy]) = self.cursor_screen {
                    self.probe_element_under_cursor(sx as f64, sy as f64, cx);
                }
                cx.notify();
            }
            CaptureKeyAction::ToggleToolbarVisibility => {
                cx.stop_propagation();
                self.toolbar_hidden = !self.toolbar_hidden;
                self.status_is_error = false;
                self.status_message = Some(if self.toolbar_hidden {
                    "已隐藏工具栏（按 Space 恢复显示）".into()
                } else {
                    "已显示工具栏".into()
                });
                cx.notify();
            }
            CaptureKeyAction::RefreshCapture => {
                cx.stop_propagation();
                self.refresh_capture_frame(window, cx);
            }
            CaptureKeyAction::ToggleCursorOverlay => {
                cx.stop_propagation();
                self.toggle_cursor_overlay(window, cx);
            }
            CaptureKeyAction::HistoryCropPrev => {
                cx.stop_propagation();
                self.step_crop_history(true, window, cx);
            }
            CaptureKeyAction::HistoryCropNext => {
                cx.stop_propagation();
                self.step_crop_history(false, window, cx);
            }
            CaptureKeyAction::HistoryImagePrev => {
                cx.stop_propagation();
                self.step_image_history(true, window, cx);
            }
            CaptureKeyAction::HistoryImageNext => {
                cx.stop_propagation();
                self.step_image_history(false, window, cx);
            }
            CaptureKeyAction::ToggleShortcutHelp => {
                cx.stop_propagation();
                self.shortcut_help_open = !self.shortcut_help_open;
                cx.notify();
            }
            CaptureKeyAction::CopyCapture => {
                cx.stop_propagation();
                self.copy_capture(window, cx);
            }
            CaptureKeyAction::SaveCapture | CaptureKeyAction::QuickSaveCapture => {
                cx.stop_propagation();
                self.save_capture_png(window, cx);
            }
            CaptureKeyAction::PrintCapture => {
                cx.stop_propagation();
                self.print_capture(window, cx);
            }
            CaptureKeyAction::PinCapture => {
                cx.stop_propagation();
                self.pin_capture(window, cx);
            }
            CaptureKeyAction::PinWindowPip => {
                cx.stop_propagation();
                self.pin_window_pip(window, cx);
            }
            CaptureKeyAction::StartLongCapture => {
                cx.stop_propagation();
                self.switch_to_long_capture(window, cx);
            }
            CaptureKeyAction::Undo => {
                cx.stop_propagation();
                self.run_undo_redo(false, cx);
            }
            CaptureKeyAction::Redo => {
                cx.stop_propagation();
                self.run_undo_redo(true, cx);
            }
        }
    }

    fn current_loupe_pixel(&self) -> Option<([u8; 3], i32, i32)> {
        let pos = self.cursor_screen?;
        let phys_x = (pos[0] * self.scale_factor)
            .round()
            .clamp(0.0, self.screen.physical_width.saturating_sub(1) as f32)
            as i32;
        let phys_y = (pos[1] * self.scale_factor)
            .round()
            .clamp(0.0, self.screen.physical_height.saturating_sub(1) as f32)
            as i32;
        let rgb_px = self.session.sample_capture_pixel(phys_x, phys_y)?;
        Some((rgb_px, phys_x, phys_y))
    }

    fn current_cursor_style(&self) -> CursorStyle {
        if self.ocr_select_mode {
            let inside_crop = self
                .crop_rect
                .zip(self.cursor_screen)
                .is_some_and(|(crop, pos)| point_in_rect(pos, crop));
            return if inside_crop {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            };
        }
        match self.active_tool {
            CaptureTool::Crop => match self
                .crop_interaction
                .map(|d| d.kind)
                .or(self.hover_crop_handle)
            {
                Some(CropDragKind::Move) if self.crop_interaction.is_some() => {
                    CursorStyle::ClosedHand
                }
                Some(CropDragKind::Move) => CursorStyle::OpenHand,
                Some(CropDragKind::ResizeN | CropDragKind::ResizeS) => CursorStyle::ResizeUpDown,
                Some(CropDragKind::ResizeE | CropDragKind::ResizeW) => CursorStyle::ResizeLeftRight,
                Some(CropDragKind::ResizeNW | CropDragKind::ResizeSE) => {
                    CursorStyle::ResizeUpLeftDownRight
                }
                Some(CropDragKind::ResizeNE | CropDragKind::ResizeSW) => {
                    CursorStyle::ResizeUpRightDownLeft
                }
                _ => CursorStyle::Crosshair,
            },
            CaptureTool::Select | CaptureTool::Watermark => CursorStyle::Arrow,
            CaptureTool::Text => CursorStyle::IBeam,
            CaptureTool::Step => CursorStyle::Crosshair,
            CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow
            | CaptureTool::Spotlight
            | CaptureTool::Mosaic
            | CaptureTool::Eraser => CursorStyle::Crosshair,
        }
    }

    fn has_secondary_property_bar(&self) -> bool {
        matches!(
            self.active_tool,
            CaptureTool::Brush
                | CaptureTool::Rectangle
                | CaptureTool::Ellipse
                | CaptureTool::Line
                | CaptureTool::Arrow
                | CaptureTool::Spotlight
                | CaptureTool::Text
                | CaptureTool::Watermark
                | CaptureTool::Step
                | CaptureTool::Mosaic
                | CaptureTool::Eraser
        )
    }

    fn toolbar_handle(&self, index: usize, cx: &mut Context<Self>) -> Div {
        div()
            .px_1()
            .py_1p5()
            .cursor(if self.toolbar_drag.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .child(capture_icon(ActionIcon::DragHandle).size(px(14.0)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui_kit::gpui::MouseDownEvent, _, cx| {
                    this.toolbar_drag = Some((
                        index,
                        [ev.position.x.into(), ev.position.y.into()],
                        this.toolbar_offsets[index],
                    ));
                    cx.stop_propagation();
                }),
            )
    }

    fn render_secondary_bar(&mut self, max_w: f32, cx: &mut Context<Self>) -> Option<Div> {
        let tool_radius = crate::themes::tokens::small_radius(cx);
        if !self.has_secondary_property_bar() {
            return None;
        }
        let hud_ghost = hud_theme::ghost_button_variant(cx);
        let hud_active = hud_theme::active_button_variant(cx);
        let hud_surface = hud_theme::surface();
        let hud_border = hud_theme::border();
        let hud_sep = hud_theme::separator();
        let hud_text = hud_theme::text();

        let mut bar = isolate_hud_events(
            h_flex()
                .max_w(px(max_w))
                .px_2()
                .py_1()
                .gap_1()
                .items_center()
                .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                .bg(hud_surface)
                .border_1()
                .border_color(hud_border)
                .text_xs()
                .text_color(hud_text),
        );

        bar = bar.child(self.toolbar_handle(1, cx));
        let make_sep = || Separator::vertical().h(px(16.0)).mx(px(2.0)).color(hud_sep);

        match self.active_tool {
            CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow => {
                // 箭头与直线合并为一个主工具按钮，在二级工具栏内用图标一键切换
                if matches!(self.active_tool, CaptureTool::Arrow | CaptureTool::Line) {
                    bar = bar
                        .child(
                            Button::new("cap-sub-arrow").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(24.0))
                                .h(px(24.0))
                                .p_0()
                                .rounded(tool_radius)
                                .custom(if self.active_tool == CaptureTool::Arrow {
                                    hud_active
                                } else {
                                    hud_ghost
                                })
                                .selected(self.active_tool == CaptureTool::Arrow)
                                .icon(capture_icon(ActionIcon::ToolArrow).size(px(14.0)))
                                .tooltip("箭头标注（按住 Shift 吸附角度）")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.select_tool(CaptureTool::Arrow, window, cx);
                                })),
                        )
                        .child(
                            Button::new("cap-sub-line").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(24.0))
                                .h(px(24.0))
                                .p_0()
                                .rounded(tool_radius)
                                .custom(if self.active_tool == CaptureTool::Line {
                                    hud_active
                                } else {
                                    hud_ghost
                                })
                                .selected(self.active_tool == CaptureTool::Line)
                                .icon(capture_icon(ActionIcon::ToolLine).size(px(14.0)))
                                .tooltip("直线标注（按住 Shift 吸附角度）")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.select_tool(CaptureTool::Line, window, cx);
                                })),
                        )
                        .child(make_sep());
                }

                bar = bar
                    .child(
                        ColorPicker::new(&self.color_picker).cursor_pointer()
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("选择标注颜色"),
                    )
                    .child(make_sep());

                for (idx, &(w, name)) in STROKE_WIDTH_PRESETS.iter().enumerate() {
                    let active = (self.stroke_width - w).abs() < 0.5;
                    let dot_sz = (4.0 + (idx as f32) * 3.0).clamp(4.0, 11.0);
                    bar = bar.child(
                        Button::new(("cap-sw", idx)).cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if active { hud_active } else { hud_ghost })
                            .selected(active)
                            .tooltip(format!("线宽：{name} ({w:.0}px)"))
                            .child(
                                div()
                                    .w(px(dot_sz))
                                    .h(px(dot_sz))
                                    .rounded_full()
                                    .bg(hud_text),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stroke_width = w;
                                cx.notify();
                            })),
                    );
                }

                if matches!(
                    self.active_tool,
                    CaptureTool::Rectangle | CaptureTool::Ellipse
                ) {
                    bar = bar.child(make_sep()).child(
                        Button::new("cap-fill-toggle").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.shape_filled {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.shape_filled)
                            .icon(capture_icon(ActionIcon::Fill).size(px(14.0)))
                            .tooltip(if self.shape_filled {
                                "实心填充（点击切换描边）"
                            } else {
                                "空心描边（点击切换填充）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shape_filled = !this.shape_filled;
                                cx.notify();
                            })),
                    );
                }
            }
            CaptureTool::Step => {
                bar = bar
                    .child(
                        ColorPicker::new(&self.color_picker).cursor_pointer()
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("编号底色"),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("step-prev").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Minus).size(px(13.0)))
                            .accessibility_label("减小编号")
                            .tooltip(format!("减小编号（当前下一号：{}）", self.next_step))
                            .disabled(self.next_step <= 1)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.next_step = this.next_step.saturating_sub(1).max(1);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("step-next").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Add).size(px(13.0)))
                            .accessibility_label("增大编号")
                            .tooltip(format!("增大编号（当前下一号：{}）", self.next_step))
                            .disabled(self.next_step >= 999)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.next_step = (this.next_step + 1).min(999);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("step-reset").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Reset).size(px(13.0)))
                            .accessibility_label("重置编号")
                            .tooltip(if self.next_step <= 999 {
                                format!("下一个编号为 {}，点击重置为 1", self.next_step)
                            } else {
                                "编号已达上限，点击重置为 1".to_string()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.next_step = 1;
                                this.status_is_error = false;
                                this.status_message = Some("已重置编号".into());
                                cx.notify();
                            })),
                    );
            }
            CaptureTool::Text => {
                bar = bar.child(
                    Button::new("cap-text-style").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(if self.text_background {
                            hud_active
                        } else {
                            hud_ghost
                        })
                        .w(px(24.0))
                        .h(px(24.0))
                        .p_0()
                        .rounded(tool_radius)
                        .icon(
                            capture_icon(if self.text_background {
                                ActionIcon::ToolFrame
                            } else {
                                ActionIcon::ToolText
                            })
                            .size(px(14.0)),
                        )
                        .selected(self.text_background)
                        .accessibility_label(if self.text_background {
                            "玻璃背景模式"
                        } else {
                            "纯文字模式"
                        })
                        .tooltip(if self.text_background {
                            "玻璃背景 · 点击切换纯文字"
                        } else {
                            "纯文字 · 点击切换玻璃背景"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.text_background = !this.text_background;
                            cx.notify();
                        })),
                );
                bar = bar
                    .child(
                        ColorPicker::new(&self.color_picker).cursor_pointer()
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("选择文字主题色"),
                    )
                    .child(make_sep())
                    // 字体大小：减号 icon + 数字 input + 加号 icon（要求 #5）
                    .child(
                        Button::new("cap-fs-dec").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(22.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Minus).size(px(12.0)))
                            .tooltip("减小字号")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = (this.text_font_size - 2.0).max(8.0);
                                this.text_font_size = next;
                                this.font_size_input.update(cx, |i, cx| {
                                    i.set_value(format!("{next:.0}"), window, cx);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div().w(px(40.0)).child(
                            Input::new(&self.font_size_input)
                                .with_size(Size::XSmall),
                        ),
                    )
                    .child(
                        Button::new("cap-fs-inc").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(22.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Add).size(px(12.0)))
                            .tooltip("增大字号")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = (this.text_font_size + 2.0).min(96.0);
                                this.text_font_size = next;
                                this.font_size_input.update(cx, |i, cx| {
                                    i.set_value(format!("{next:.0}"), window, cx);
                                });
                                cx.notify();
                            })),
                    );
            }
            CaptureTool::Mosaic => {
                bar = bar
                    .child(
                        Button::new("cap-mosaic-pixel").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.mosaic_mode == MosaicMode::Pixelate {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.mosaic_mode == MosaicMode::Pixelate)
                            .icon(capture_icon(ActionIcon::ToolBlur).size(px(14.0)))
                            .tooltip("像素马赛克（置底不遮挡标注）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mosaic_mode = MosaicMode::Pixelate;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-mosaic-blur").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.mosaic_mode == MosaicMode::Blur {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.mosaic_mode == MosaicMode::Blur)
                            .icon(capture_icon(ActionIcon::BlurSoft).size(px(14.0)))
                            .tooltip("高斯模糊（置底不遮挡标注）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mosaic_mode = MosaicMode::Blur;
                                cx.notify();
                            })),
                    )
                    .child(make_sep());
                for (idx, &(sz, name)) in MOSAIC_SIZE_PRESETS.iter().enumerate() {
                    let active = (self.mosaic_block_size - sz).abs() < 0.5;
                    let sq_sz = (5.0 + (idx as f32) * 3.5).clamp(5.0, 12.0);
                    bar = bar.child(
                        Button::new(("cap-msz", idx)).cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if active { hud_active } else { hud_ghost })
                            .selected(active)
                            .tooltip(format!("粒度：{name} ({sz:.0}px)"))
                            .child(
                                div()
                                    .w(px(sq_sz))
                                    .h(px(sq_sz))
                                    .rounded(px(2.0))
                                    .bg(hud_text),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mosaic_block_size = sz;
                                cx.notify();
                            })),
                    );
                }
            }
            CaptureTool::Spotlight => {
                let hole_count = self
                    .session
                    .spotlight_snapshot()
                    .map(|m| m.holes.len())
                    .unwrap_or(0);
                bar = bar
                    .child(
                        Button::new("cap-spot-rect").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.spotlight_shape == SpotlightShape::Rect {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.spotlight_shape == SpotlightShape::Rect)
                            .icon(capture_icon(ActionIcon::ToolRect).size(px(14.0)))
                            .tooltip("矩形聚光灯（按住 Shift 正方形）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.spotlight_shape = SpotlightShape::Rect;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-spot-ellipse").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.spotlight_shape == SpotlightShape::Ellipse {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.spotlight_shape == SpotlightShape::Ellipse)
                            .icon(capture_icon(ActionIcon::ToolEllipse).size(px(14.0)))
                            .tooltip("椭圆聚光灯（按住 Shift 正圆）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.spotlight_shape = SpotlightShape::Ellipse;
                                cx.notify();
                            })),
                    );
                // 遮罩浓度：减号 icon + 数字 input + 加号 icon（要求 #2，聚光灯已移除圆角 #3）
                bar = bar
                    .child(make_sep())
                    .child(
                        Button::new("cap-spot-op-dec").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(22.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Minus).size(px(12.0)))
                            .tooltip("减淡遮罩 (-10%)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = this.spotlight_opacity.saturating_sub(10).max(10);
                                this.spotlight_opacity = next;
                                this.spotlight_opacity_input.update(cx, |i, cx| {
                                    i.set_value(next.to_string(), window, cx);
                                });
                                this.sync_spotlight_style(cx);
                            })),
                    )
                    .child(
                        div().w(px(40.0)).child(
                            Input::new(&self.spotlight_opacity_input)
                                .with_size(Size::XSmall),
                        ),
                    )
                    .child(
                        Button::new("cap-spot-op-inc").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(22.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Add).size(px(12.0)))
                            .tooltip("加深遮罩 (+10%)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = this.spotlight_opacity.saturating_add(10).min(100);
                                this.spotlight_opacity = next;
                                this.spotlight_opacity_input.update(cx, |i, cx| {
                                    i.set_value(next.to_string(), window, cx);
                                });
                                this.sync_spotlight_style(cx);
                            })),
                    );
                bar = bar.child(make_sep()).child(
                    Button::new("cap-spot-stroke-toggle").cursor_pointer()
                        .with_size(Size::XSmall)
                        .compact()
                        .w(px(24.0))
                        .h(px(24.0))
                        .p_0()
                        .rounded(tool_radius)
                        .custom(if self.spotlight_stroke_enabled {
                            hud_active
                        } else {
                            hud_ghost
                        })
                        .selected(self.spotlight_stroke_enabled)
                        .icon(capture_icon(ActionIcon::StrokeBorder).size(px(14.0)))
                        .tooltip(if self.spotlight_stroke_enabled {
                            "关闭聚光灯轮廓描边"
                        } else {
                            "开启聚光灯轮廓描边（Ctrl+滚轮可调粗细）"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.spotlight_stroke_enabled = !this.spotlight_stroke_enabled;
                            this.sync_spotlight_style(cx);
                        })),
                );
                if self.spotlight_stroke_enabled {
                    for (idx, &(sw, _name)) in SPOTLIGHT_STROKE_PRESETS.iter().enumerate() {
                        let active = (self.spotlight_stroke_width - sw).abs() < 0.5;
                        let dot_sz = (4.0 + (idx as f32) * 3.0).clamp(4.0, 11.0);
                        bar = bar.child(
                            Button::new(("cap-spot-sw", idx)).cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(24.0))
                                .h(px(24.0))
                                .p_0()
                                .rounded(tool_radius)
                                .custom(if active { hud_active } else { hud_ghost })
                                .selected(active)
                                .tooltip(format!("描边宽度：{sw:.0}px"))
                                .child(
                                    div()
                                        .w(px(dot_sz))
                                        .h(px(dot_sz))
                                        .rounded_full()
                                        .bg(hud_text),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.spotlight_stroke_width = sw;
                                    this.sync_spotlight_style(cx);
                                })),
                        );
                    }
                    bar = bar.child(
                        ColorPicker::new(&self.color_picker).cursor_pointer()
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("聚光灯描边颜色"),
                    );
                }
                if hole_count > 0 {
                    bar = bar.child(make_sep()).child(
                        Button::new("cap-spot-clear").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Clear).size(px(13.0)))
                            .tooltip(format!("清除全部 {hole_count} 处聚光灯"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.enter_engine_if_needed(cx);
                                if let Err(err) =
                                    this.session.run_command("capture.clearSpotlight", "{}")
                                {
                                    this.status_is_error = true;
                                    this.status_message = Some(format!("清除聚光灯失败：{err}"));
                                } else {
                                    this.status_is_error = false;
                                    this.status_message = Some("已清除聚光灯".into());
                                    this.canvas
                                        .update(cx, |c, cx| c.notify_document_changed(cx));
                                }
                                cx.notify();
                            })),
                    );
                }
            }
            CaptureTool::Watermark => {
                let preview_tip = {
                    let first_line = self
                        .watermark_cfg
                        .text
                        .lines()
                        .next()
                        .unwrap_or("")
                        .trim();
                    if first_line.is_empty() {
                        "点击输入水印文字（支持动态日期时间变量）".to_string()
                    } else {
                        format!("编辑水印：「{first_line}」（支持动态时间变量）")
                    }
                };
                let pos_icon = if self.watermark_cfg.position == WatermarkPosition::Tile {
                    ActionIcon::Grid
                } else {
                    ActionIcon::AbsolutePos
                };
                bar = bar
                    .child(
                        Button::new("cap-wm-edit").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.watermark_editor_open {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.watermark_editor_open)
                            .icon(capture_icon(ActionIcon::Edit).size(px(14.0)))
                            .tooltip(preview_tip)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.watermark_editor_open = !this.watermark_editor_open;
                                if this.watermark_editor_open {
                                    this.watermark_backup_text = this.watermark_cfg.text.clone();
                                    let current = this.watermark_cfg.text.clone();
                                    this.watermark_input.update(cx, |i, cx| {
                                        i.set_value(current, window, cx);
                                        i.focus(window, cx);
                                    });
                                } else {
                                    window.focus(&this.focus_handle, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-wm-pos").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(pos_icon).size(px(14.0)))
                            .tooltip(format!(
                                "水印位置：{}（点击循环 平铺 / 右下角 / 居中）",
                                self.watermark_cfg.position.label()
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.watermark_cfg.position = match this.watermark_cfg.position {
                                    WatermarkPosition::Tile => WatermarkPosition::BottomRight,
                                    WatermarkPosition::BottomRight => WatermarkPosition::Center,
                                    _ => WatermarkPosition::Tile,
                                };
                                this.apply_watermark_to_session(true, cx);
                            })),
                    )
                    .child(
                        Button::new("cap-wm-op-cycle").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Opacity).size(px(14.0)))
                            .tooltip(format!(
                                "不透明度：{}%（点击循环 25% / 45% / 70%）",
                                self.watermark_cfg.opacity
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.watermark_cfg.opacity = match this.watermark_cfg.opacity {
                                    0..=34 => 45,
                                    35..=59 => 70,
                                    _ => 25,
                                };
                                this.apply_watermark_to_session(true, cx);
                            })),
                    )
                    .child(
                        Button::new("cap-wm-fs-cycle").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::ToolText).size(px(14.0)))
                            .tooltip(format!(
                                "水印字号：{}px（点击循环 16 / 22 / 32px）",
                                self.watermark_cfg.font_size
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.watermark_cfg.font_size = match this.watermark_cfg.font_size {
                                    0..=18 => 22,
                                    19..=27 => 32,
                                    _ => 16,
                                };
                                this.apply_watermark_to_session(true, cx);
                            })),
                    )
                    .child(make_sep())
                    .child(
                        ColorPicker::new(&self.color_picker).cursor_pointer()
                            .with_size(Size::XSmall)
                            .anchor(Anchor::TopLeft)
                            .featured_colors(capture_featured_colors())
                            .accessibility_label("水印文字颜色"),
                    )
                    .child(
                        Button::new("cap-wm-auto").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if self.watermark_cfg.auto_apply {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .selected(self.watermark_cfg.auto_apply)
                            .icon(
                                capture_icon(if self.watermark_cfg.auto_apply {
                                    ActionIcon::StarFill
                                } else {
                                    ActionIcon::Star
                                })
                                .size(px(14.0)),
                            )
                            .tooltip(if self.watermark_cfg.auto_apply {
                                "已开启：每次截图自动添加水印"
                            } else {
                                "开启后每次截图自动添加当前水印"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.watermark_cfg.auto_apply = !this.watermark_cfg.auto_apply;
                                this.status_is_error = false;
                                this.status_message = Some(if this.watermark_cfg.auto_apply {
                                    "已开启自动水印".into()
                                } else {
                                    "已关闭自动水印".into()
                                });
                                this.persist_watermark_config_async(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-wm-clear").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(hud_ghost)
                            .icon(capture_icon(ActionIcon::Clear).size(px(13.0)))
                            .tooltip("清除当前水印（Ctrl+Z 可撤销）")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_watermark_from_capture(window, cx);
                            })),
                    );
            }
            CaptureTool::Eraser => {
                for (idx, &(r, name)) in ERASER_RADIUS_PRESETS.iter().enumerate() {
                    let active = (self.eraser_radius - r).abs() < 0.5;
                    let dot_sz = (5.0 + (idx as f32) * 3.5).clamp(5.0, 12.0);
                    bar = bar.child(
                        Button::new(("cap-er", idx)).cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(tool_radius)
                            .custom(if active { hud_active } else { hud_ghost })
                            .selected(active)
                            .tooltip(format!("橡皮擦半径：{name} ({r:.0}px)"))
                            .child(
                                div()
                                    .w(px(dot_sz))
                                    .h(px(dot_sz))
                                    .rounded_full()
                                    .bg(hud_text),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.eraser_radius = r;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    );
                }
            }
            _ => return None,
        }

        Some(bar)
    }
}

impl Render for CaptureShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tool_radius = crate::themes::tokens::small_radius(cx);
        let live_scale = window.scale_factor().max(0.5);
        if (self.scale_factor - live_scale).abs() > 0.01 {
            let source = self.canvas.read(cx).capture_source_at_scale(live_scale);
            if let Err(err) = source.and_then(|src| self.session.set_capture_source(src)) {
                self.status_is_error = true;
                self.status_message = Some(format!("同步截图 DPI 失败：{err}"));
            } else {
                let ratio = self.scale_factor / live_scale;
                self.scale_factor = live_scale;
                self.detect_meta.set_overlay_scale(live_scale as f64);
                self.cancel_uia_probe();
                self.detected_chain.clear();
                self.detected_chain_idx = 0;
                if let Some(crop) = &mut self.crop_rect {
                    crop.x *= ratio;
                    crop.y *= ratio;
                    crop.w *= ratio;
                    crop.h *= ratio;
                    self.sync_crop_overlay(cx);
                }
                if let Some([x, y]) = &mut self.cursor_screen {
                    *x *= ratio;
                    *y *= ratio;
                }
                self.reprobe_cursor(cx);
            }
        }
        let viewport_size = window.viewport_size();
        let win_w = f32::from(viewport_size.width).max(320.0);
        let win_h = f32::from(viewport_size.height).max(240.0);
        let is_busy = self.export_busy;

        let hud_ghost = hud_theme::ghost_button_variant(cx);
        let hud_active = hud_theme::active_button_variant(cx);
        let hud_surface = hud_theme::surface();
        let hud_border = hud_theme::border();
        let hud_subtle = hud_theme::subtle_border();
        let hud_sep = hud_theme::separator();
        let hud_text = hud_theme::text();
        let hud_muted = hud_theme::muted_text();

        let crop = self.crop_rect;
        let size_badge = crop.map(|c| {
            let factor = if self.crop_unit_dp {
                1.0
            } else {
                self.scale_factor
            };
            let unit = if self.crop_unit_dp { "dp" } else { "px" };
            let px_x = (c.x * factor).round() as i32;
            let px_y = (c.y * factor).round() as i32;
            let pw = (c.w * factor).round().max(1.0) as u32;
            let ph = (c.h * factor).round().max(1.0) as u32;
            let badge_w = if self.crop_confirmed { 430.0_f32 } else { 156.0_f32 };
            let badge_h = 26.0_f32;
            let top = if c.y >= badge_h + HUD_MARGIN + 4.0 {
                c.y - badge_h - 6.0
            } else {
                (c.y + 6.0).clamp(HUD_MARGIN, (win_h - badge_h - HUD_MARGIN).max(HUD_MARGIN))
            };
            let left =
                c.x.clamp(HUD_MARGIN, (win_w - badge_w - HUD_MARGIN).max(HUD_MARGIN));
            (
                left,
                top,
                badge_w,
                badge_h,
                format!("{px_x},{px_y} · {pw} × {ph} {unit}"),
            )
        });

        let has_secondary = self.has_secondary_property_bar();
        let toolbar_layout = crop.filter(|_| self.crop_confirmed).map(|c| {
            compute_capture_toolbar_layout(
                c,
                win_w,
                win_h,
                CAPTURE_TOOLBAR_BUTTONS,
                CAPTURE_TOOLBAR_SEPARATORS,
                has_secondary,
            )
        });

        let mut root = div()
            .id("capture-shell-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(self.current_cursor_style())
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(|this, ev: &gpui_kit::gpui::KeyUpEvent, window, cx| {
                if this.loupe_alt_held && !ev.keystroke.modifiers.alt {
                    this.loupe_alt_held = false;
                    this.sync_guides_overlay(cx);
                }
                this.on_text_key_up(ev, window, cx);
            }))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .on_mouse_move(
                cx.listener(|this, ev: &gpui_kit::gpui::MouseMoveEvent, _, cx| {
                    if this.loupe_alt_held != ev.modifiers.alt {
                        this.loupe_alt_held = ev.modifiers.alt;
                        this.sync_guides_overlay(cx);
                        cx.notify();
                    }
                    if let Some((index, start, initial)) = this.toolbar_drag {
                        if !ev.dragging() {
                            this.toolbar_drag = None;
                            return;
                        }
                        let previous = this.toolbar_offsets[index];
                        this.toolbar_offsets[index] = [
                            initial[0] + f32::from(ev.position.x) - start[0],
                            initial[1] + f32::from(ev.position.y) - start[1],
                        ];
                        if index == 0 {
                            for axis in 0..2 {
                                this.toolbar_offsets[1][axis] +=
                                    this.toolbar_offsets[0][axis] - previous[axis];
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui_kit::gpui::MouseUpEvent, window, cx| {
                    if this.toolbar_drag.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    // 若拖动划过 HUD 浮层后在浮层上松手，兜底收尾提交，绝不粘连。
                    let sx = f32::from(ev.position.x);
                    let sy = f32::from(ev.position.y);
                    if this.ocr_select_mode {
                        if let Some((start, _)) = this.ocr_selection_drag.take() {
                            let dist = (sx - start[0]).hypot(sy - start[1]);
                            if dist < 3.0 {
                                this.ocr_selected_text.clear();
                                this.ocr_selected_rects.clear();
                            } else {
                                let (text, rects) = compute_ocr_drag_selection(
                                    &this.ocr_blocks,
                                    this.scale_factor,
                                    this.ocr_origin_world,
                                    start,
                                    [sx, sy],
                                );
                                this.ocr_selected_text = text;
                                this.ocr_selected_rects = rects;
                            }
                            this.sync_ocr_overlay(cx);
                        }
                        return;
                    }
                    if this.eraser_dragging {
                        this.commit_active_eraser_drag(cx);
                    } else if this.annotation_drag.is_some() {
                        let vp = this.canvas.read(cx).viewport();
                        let wx = vp.origin_world[0] + sx / vp.zoom;
                        let wy = vp.origin_world[1] + sy / vp.zoom;
                        this.commit_active_annotation_drag([wx, wy], ev.modifiers.shift, cx);
                    } else if let Some(inter) = this.crop_interaction.take() {
                        let vp_sz = window.viewport_size();
                        let aspect =
                            if this.crop_aspect_locked && inter.kind != CropDragKind::Create {
                                Some(inter.initial_crop.w / inter.initial_crop.h.max(1.0))
                            } else {
                                None
                            };
                        let next = apply_crop_interaction_ex(
                            inter,
                            [sx, sy],
                            f32::from(vp_sz.width).max(320.0),
                            f32::from(vp_sz.height).max(240.0),
                            ev.modifiers.shift,
                            ev.modifiers.alt,
                            aspect,
                        );
                        if valid_new_crop(next) {
                            if inter.kind == CropDragKind::Create && this.crop_confirmed {
                                this.invalidate_results();
                            }
                            this.crop_rect = Some(next);
                            this.crop_confirmed = true;
                            this.sync_crop_overlay(cx);
                            this.schedule_auto_ocr(cx);
                        }
                    }
                }),
            )
            .child(self.canvas.clone());

        root = self.render_capture_text(root, window, cx);

        // 截图预选阶段或选区确认后按住 Alt 时显示取色镜。
        if (!self.crop_confirmed && self.crop_interaction.is_none()) || self.loupe_alt_held {
            if let (Some(cur), Some((rgb_px, phys_x, phys_y))) =
                (self.cursor_screen, self.current_loupe_pixel())
            {
                if let Some(patch) = self.session.sample_capture_patch(phys_x, phys_y, 5) {
                    let scale = self.scale_factor;
                    let screen = self.monitors.iter().map(|m| RectF {
                        x: (m.physical_origin_x - self.screen.physical_origin_x) as f32 / scale,
                        y: (m.physical_origin_y - self.screen.physical_origin_y) as f32 / scale,
                        w: m.physical_width as f32 / scale,
                        h: m.physical_height as f32 / scale,
                    }).find(|m| cur[0] >= m.x && cur[0] < m.x + m.w
                        && cur[1] >= m.y && cur[1] < m.y + m.h)
                        .unwrap_or(RectF { x: 0., y: 0., w: win_w, h: win_h });
                    let (left, top, grid_px) = loupe_geometry(cur, screen, scale);
                    let card_w = grid_px + 14.0;
                    let color_hex_u32 =
                        ((rgb_px[0] as u32) << 16) | ((rgb_px[1] as u32) << 8) | (rgb_px[2] as u32);
                    let (fmt_name, color_label) = format_loupe_with_entries(
                        rgb_px,
                        &self.loupe_color_formats,
                        self.loupe_format_idx,
                    );
                    let (coord_x, coord_y, is_rel) = compute_loupe_coords(
                        phys_x,
                        phys_y,
                        self.crop_rect,
                        self.scale_factor,
                        self.loupe_relative_coords,
                    );
                    let coord_text = if is_rel {
                        format!("Δ {coord_x}, {coord_y}")
                    } else {
                        format!("{coord_x}, {coord_y}")
                    };
                    let in_ann_tool = self.crop_confirmed
                        && !matches!(
                            self.active_tool,
                            CaptureTool::Crop | CaptureTool::Select | CaptureTool::Eraser
                        );

                    // 单 canvas GPU 批量绘制 11×11 像素、细网格、十字引导线与中心双层高反差准星
                    let lens_canvas = canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let ox = f32::from(bounds.origin.x);
                            let oy = f32::from(bounds.origin.y);
                            let bw = f32::from(bounds.size.width);
                            let bh = f32::from(bounds.size.height);
                            let cw = bw / 11.0;
                            let ch = bh / 11.0;

                            // 1. 11×11 放大像素块
                            for row in 0..11usize {
                                for col in 0..11usize {
                                    let p = patch[row * 11 + col];
                                    let c = ((p[0] as u32) << 16)
                                        | ((p[1] as u32) << 8)
                                        | (p[2] as u32);
                                    let r = px(5.0);
                                    let radii = gpui_kit::gpui::Corners {
                                        top_left: if row == 0 && col == 0 { r } else { px(0.) },
                                        top_right: if row == 0 && col == 10 { r } else { px(0.) },
                                        bottom_left: if row == 10 && col == 0 { r } else { px(0.) },
                                        bottom_right: if row == 10 && col == 10 { r } else { px(0.) },
                                    };
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(ox + col as f32 * cw), px(oy + row as f32 * ch)),
                                            size(px(cw), px(ch)),
                                        ),
                                        rgb(c),
                                    ).corner_radii(radii));
                                }
                            }

                            // 2. 极细像素网格线
                            let grid_line = rgba(0x0000_0026);
                            for i in 1..11usize {
                                let x = ox + i as f32 * cw;
                                let y = oy + i as f32 * ch;
                                window.paint_quad(fill(
                                    Bounds::new(point(px(x), px(oy)), size(px(1.0), px(bh))),
                                    grid_line,
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(point(px(ox), px(y)), size(px(bw), px(1.0))),
                                    grid_line,
                                ));
                            }

                            // 3. 四向轻柔十字引导线（止于中心像素外沿，不干扰中心取色）
                            let cx0 = ox + 5.0 * cw;
                            let cy0 = oy + 5.0 * ch;
                            let cx1 = ox + 6.0 * cw;
                            let cy1 = oy + 6.0 * ch;
                            let mid_x = ox + 5.5 * cw;
                            let mid_y = oy + 5.5 * ch;
                            let guide = rgba(0xFFFF_FF48);
                            // 上、下、左、右四段 1px 准星引导线
                            window.paint_quad(fill(
                                Bounds::new(point(px(mid_x - 0.5), px(oy)), size(px(1.0), px(cy0 - oy))),
                                guide,
                            ));
                            window.paint_quad(fill(
                                Bounds::new(point(px(mid_x - 0.5), px(cy1)), size(px(1.0), px(oy + bh - cy1))),
                                guide,
                            ));
                            window.paint_quad(fill(
                                Bounds::new(point(px(ox), px(mid_y - 0.5)), size(px(cx0 - ox), px(1.0))),
                                guide,
                            ));
                            window.paint_quad(fill(
                                Bounds::new(point(px(cx1), px(mid_y - 0.5)), size(px(ox + bw - cx1), px(1.0))),
                                guide,
                            ));

                            // 4. 中心像素单层自适应高反差框（浅色像素用深色框、深色像素用纯白框，干净不厚重）
                            let center_luma = 0.299 * rgb_px[0] as f32
                                + 0.587 * rgb_px[1] as f32
                                + 0.114 * rgb_px[2] as f32;
                            let target_col: Hsla = if center_luma > 165.0 {
                                rgba(0x1118_27E6).into()
                            } else {
                                rgba(0xFFFF_FFF2).into()
                            };
                            let stroke_rect = |w: &mut Window, x: f32, y: f32, rw: f32, rh: f32, col: Hsla| {
                                w.paint_quad(fill(
                                    Bounds::new(point(px(x), px(y)), size(px(rw), px(1.5))),
                                    col,
                                ));
                                w.paint_quad(fill(
                                    Bounds::new(point(px(x), px(y + rh - 1.5)), size(px(rw), px(1.5))),
                                    col,
                                ));
                                w.paint_quad(fill(
                                    Bounds::new(point(px(x), px(y)), size(px(1.5), px(rh))),
                                    col,
                                ));
                                w.paint_quad(fill(
                                    Bounds::new(point(px(x + rw - 1.5), px(y)), size(px(1.5), px(rh))),
                                    col,
                                ));
                            };
                            stroke_rect(window, cx0, cy0, cw, ch, target_col);
                        },
                    )
                    .size_full();

                    let micro_kbd = |key: &'static str| {
                        div()
                            .px(px(4.0))
                            .py(px(0.5))
                            .rounded(tool_radius * 0.6)
                            .bg(rgba(0xFFFF_FF16))
                            .border_1()
                            .border_color(rgba(0xFFFF_FF24))
                            .font_family("Consolas")
                            .text_size(px(9.0))
                            .text_color(rgba(0xE5E7_EBFF))
                            .child(key)
                    };

                    let loupe = v_flex()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(card_w))
                        .h(px(grid_px + 64.0))
                        .p(px(6.0))
                        .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                        .shadow_lg()
                        .bg(hud_theme::surface())
                        .border_1()
                        .border_color(rgb(0x69768B))
                        // 独立内镜头，给圆角外描边留出完整的连续底色。
                        .child(
                            div()
                                .relative()
                                .w(px(grid_px))
                                .h(px(grid_px))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .child(lens_canvas)
                                // 右上角半透明格式徽标
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(6.0))
                                        .right(px(6.0))
                                        .px(px(5.5))
                                        .py(px(1.5))
                                        .rounded_full()
                                        .bg(rgba(0x0E10_15CC))
                                        .border_1()
                                        .border_color(rgba(0xFFFF_FF24))
                                        .font_family("Consolas")
                                        .text_size(px(9.0))
                                        .font_medium()
                                        .text_color(rgba(0xF3F4_F6EE))
                                        .child(fmt_name),
                                )
                                // 左下角半透明坐标微标
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(6.0))
                                        .left(px(6.0))
                                        .px(px(5.5))
                                        .py(px(1.5))
                                        .rounded_full()
                                        .bg(rgba(0x0E10_15CC))
                                        .border_1()
                                        .border_color(rgba(0xFFFF_FF20))
                                        .font_family("Consolas")
                                        .text_size(px(9.0))
                                        .text_color(rgba(0xD1D5_DBEE))
                                        .child(coord_text),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .pt(px(6.0))
                                .gap(px(4.0))
                                .line_height(px(16.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .w(px(15.0))
                                                .h(px(15.0))
                                                .flex_shrink_0()
                                                .rounded(tool_radius)
                                                .bg(rgb(color_hex_u32))
                                                .border_1()
                                                .border_color(rgba(0xFFFF_FF44))
                                                .shadow_sm(),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family("Consolas")
                                                .text_size(px(((grid_px - 23.) /
                                                    (color_label.chars().count().max(1) as f32 * 0.56))
                                                    .clamp(9., 12.)))
                                                .font_semibold()
                                                .text_color(rgb(0xF8FAFC))
                                                .child(color_label),
                                        ),
                                )
                                // 次行：微缩键帽提示
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .text_size(px(9.0))
                                        .text_color(rgba(0x9CA3_AFEE))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(micro_kbd("C"))
                                                .child(if in_ann_tool { "吸色" } else { "复制" }),
                                        )
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .child(micro_kbd(if in_ann_tool {
                                                    "WASD"
                                                } else {
                                                    "Shift"
                                                }))
                                                .child(if in_ann_tool { "微调" } else { "格式" }),
                                        ),
                                ),
                        );
                    root = root.child(loupe);
                }
            }
        }

        // 选区左上角交互式信息栏（S03 精确输入/单位/纵横比、S04 刷新/光标、S05 圆角/阴影/边框、S06 九宫格）
        if let Some((left, top, _, badge_h, ref label)) = size_badge {
            let mut info_bar = isolate_hud_events(
                h_flex()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .px_1p5()
                    .py(px(2.0))
                    .gap_1()
                    .items_center()
                    .rounded(tool_radius)
                    .bg(hud_surface)
                    .border_1()
                    .border_color(hud_subtle)
                    .text_xs()
                    .text_color(hud_text),
            );
            if !self.crop_confirmed {
                info_bar = info_bar.child(
                    div()
                        .font_family("Consolas")
                        .px_1()
                        .child(label.clone()),
                );
            } else {
                info_bar = info_bar
                    .child(
                        Button::new("cap-info-dim").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(20.0))
                            .rounded(gpui_kit::component::theme::Theme::global(cx).radius * 0.5)
                            .custom(if self.size_editor_open {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .label(label.clone())
                            .tooltip("点击精确输入选区 X / Y / 宽 / 高（dp/px 可在截图设置切换）")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.size_editor_open = !this.size_editor_open;
                                this.beautify_panel_open = false;
                                if this.size_editor_open {
                                    this.sync_size_editor_inputs(window, cx);
                                    this.crop_w_input.update(cx, |i, cx| i.focus(window, cx));
                                } else {
                                    window.focus(&this.focus_handle, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-info-aspect").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(20.0))
                            .h(px(20.0))
                            .p_0()
                            .rounded(gpui_kit::component::theme::Theme::global(cx).radius * 0.5)
                            .custom(if self.crop_aspect_locked {
                                hud_active
                            } else {
                                hud_ghost
                            })
                            .icon(
                                capture_icon(if self.crop_aspect_locked {
                                    ActionIcon::Link
                                } else {
                                    ActionIcon::Unlink
                                })
                                .size(px(12.0)),
                            )
                            .tooltip(if self.crop_aspect_locked {
                                "已锁定选区纵横比"
                            } else {
                                "锁定选区纵横比"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.crop_aspect_locked = !this.crop_aspect_locked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cap-info-refresh").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(20.0))
                            .h(px(20.0))
                            .p_0()
                            .rounded(gpui_kit::component::theme::Theme::global(cx).radius * 0.5)
                            .custom(hud_ghost)
                            .loading(self.refresh_busy)
                            .icon(capture_icon(ActionIcon::Refresh).size(px(12.0)))
                            .tooltip("刷新底图画面并保留选区与标注 (F5)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.refresh_capture_frame(window, cx);
                            })),
                    );
            }
            root = root.child(info_bar);

            // 选区精确数值输入弹层（S03）
            if self.crop_confirmed && self.size_editor_open {
                let pop_top = (top + badge_h + 6.0).clamp(HUD_MARGIN, (win_h - 60.0).max(HUD_MARGIN));
                let pop_left = left.clamp(HUD_MARGIN, (win_w - 340.0).max(HUD_MARGIN));
                root = root.child(
                    isolate_hud_events(
                        h_flex()
                            .absolute()
                            .left(px(pop_left))
                            .top(px(pop_top))
                            .px_2()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded(gpui_kit::component::theme::Theme::global(cx).radius)
                            .shadow_lg()
                            .bg(hud_surface)
                            .border_1()
                            .border_color(hud_border)
                            .text_xs()
                            .text_color(hud_text),
                    )
                    .child("X")
                    .child(div().w(px(54.0)).child(Input::new(&self.crop_x_input).with_size(Size::XSmall)))
                    .child("Y")
                    .child(div().w(px(54.0)).child(Input::new(&self.crop_y_input).with_size(Size::XSmall)))
                    .child("W")
                    .child(div().w(px(54.0)).child(Input::new(&self.crop_w_input).with_size(Size::XSmall)))
                    .child("H")
                    .child(div().w(px(54.0)).child(Input::new(&self.crop_h_input).with_size(Size::XSmall)))
                    .child(
                        Button::new("cap-size-apply").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .rounded(tool_radius)
                            .custom(hud_active)
                            .label("应用")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_size_editor_inputs(window, cx);
                            })),
                    ),
                );
            }

            // 截图美化已统一移入「截图设置 → 默认截图美化」，默认不美化，开启后作用于后续所有截图
        }

        // 紧凑状态胶囊：选区确定后严格基于右边界锚定贴齐选区框右上角，避免随文案长短向左漂移
        if let Some(status) = self.status_message.as_ref().filter(|status| {
            self.status_is_error
                || status.contains("失败")
                || ![
                    "识别中",
                    "正在识别文字",
                    "选字后",
                    "选字模式",
                    "未识别到文字",
                    "当前选区未识别到文字",
                ]
                .iter()
                .any(|prefix| status.starts_with(prefix))
        }) {
            let is_error = self.status_is_error;
            let any_async_busy = self.active_async_op.is_some() || self.ocr_pending;
            let pill_h = 26.0_f32;
            let badge_rect = size_badge.as_ref().map(|(l, t, w, h, _)| (*l, *t, *w, *h));
            let pill_layout = compute_status_pill_layout(crop, badge_rect, pill_h, win_w, win_h);

            // 默认 OCR 识别完成与常规状态提示：无背景色、无边框的干净纯文字（带深色柔光阴影确保深浅壁纸均清晰可读）
            let mut pill_box = h_flex()
                .absolute()
                .px_1()
                .py(px(2.0))
                .gap_1p5()
                .items_center()
                .text_xs()
                .font_medium()
                .text_color(if is_error {
                    hud_theme::danger()
                } else {
                    rgb(0xF8FAFC).into()
                });

            let right_aligned = match pill_layout {
                StatusPillLayout::TopLeft { left, top, max_w } => {
                    pill_box = pill_box.left(px(left)).top(px(top)).max_w(px(max_w));
                    false
                }
                StatusPillLayout::TopRightAnchored { right, top, max_w } => {
                    pill_box = pill_box
                        .right(px(right))
                        .top(px(top))
                        .max_w(px(max_w))
                        .justify_end();
                    true
                }
            };

            let status_pill = isolate_hud_events(pill_box)
                .when(any_async_busy, |this| {
                    this.child(
                        Spinner::new()
                            .with_size(Size::XSmall)
                            .color(hud_theme::accent_border()),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(right_aligned, |d| d.text_right())
                        .child(status.clone()),
                );
            root = root.child(status_pill);
        }

        // PS 式无边框原位文字直输（默认 AutoWidth 不自动换行，仅手动 Enter 换行；Ctrl+Enter 或点画布他处提交，Esc 取消）
        if let Some(anchor) = &self.pending_text {
            let max_w = (win_w - anchor.screen_pos[0] - HUD_MARGIN).max(160.0);
            let live_text = self.text_input.read(cx).value();
            let font_size = self.text_font_size;
            let pad_x = if self.text_background {
                font_size * 0.5
            } else {
                0.0
            };
            let pad_y = if self.text_background {
                font_size * 0.25
            } else {
                0.0
            };
            let dyn_w = compute_inline_text_width(
                live_text.as_ref(),
                font_size,
                (max_w - pad_x * 2.0).max(1.0),
            ) + pad_x * 2.0;
            // 补偿 XSmall Textarea 的 4px 水平内边距 + 1px 极轻参考虚线，确保提交落盘零跳变。
            let left = (anchor.screen_pos[0] - 5.0).clamp(
                HUD_MARGIN,
                (win_w - dyn_w.min(win_w - HUD_MARGIN * 2.0) - HUD_MARGIN).max(HUD_MARGIN),
            );
            let top = (anchor.screen_pos[1] - 1.0)
                .clamp(HUD_MARGIN, (win_h - font_size - 16.0).max(HUD_MARGIN));
            let text_color = if anchor.is_step {
                hud_theme::text()
            } else {
                parse_hex_to_hsla(&self.annotation_color)
            };
            let font_family = anchor.font_family.clone();
            root = root.child(
                isolate_hud_events(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(dyn_w))
                        .px(px(pad_x))
                        .py(px(pad_y))
                        .bg(if anchor.is_step {
                            hud_theme::surface()
                        } else if self.text_background {
                            rgba(0xFFFFFF24).into()
                        } else {
                            transparent_black()
                        })
                        .border_1()
                        .border_dashed()
                        .border_color(rgba(0xFFFF_FF55))
                        .rounded(px(if self.text_background {
                            font_size * 0.35
                        } else {
                            0.0
                        })),
                )
                .child(
                    Textarea::new(&self.text_input)
                        .appearance(false)
                        .bordered(false)
                        .with_size(Size::XSmall)
                        .bg(transparent_black())
                        .text_color(text_color)
                        .text_size(px(font_size))
                        .font_semibold()
                        .line_height(px(font_size * 1.35))
                        .font_family(font_family),
                ),
            );
        }

        // 每个二维码独立显示边框和复制按钮。
        if !self.qr_results.is_empty() {
            let viewport = self.canvas.read(cx).viewport();
            for (index, result) in self.qr_results.iter().enumerate() {
                let Some(bounds) = result.bounds_world else {
                    continue;
                };
                let screen = RectF {
                    x: (bounds.x - viewport.origin_world[0]) * viewport.zoom,
                    y: (bounds.y - viewport.origin_world[1]) * viewport.zoom,
                    w: bounds.w * viewport.zoom,
                    h: bounds.h * viewport.zoom,
                };
                if screen.x + screen.w <= 0.0
                    || screen.y + screen.h <= 0.0
                    || screen.x >= win_w
                    || screen.y >= win_h
                {
                    continue;
                }
                root = root.child(
                    div()
                        .absolute()
                        .left(px(screen.x - 4.0))
                        .top(px(screen.y - 4.0))
                        .w(px(screen.w + 8.0))
                        .h(px(screen.h + 8.0))
                        .border_2()
                        .rounded(tool_radius)
                        .border_color(rgb(0x3B82F6)),
                );
                let button = qr_copy_button_rect(bounds, viewport, win_w, win_h);
                root = root.child(
                    isolate_hud_events(div().absolute().left(px(button.x)).top(px(button.y)))
                        .child(
                            Button::new(("qr-overlay-copy", index)).cursor_pointer()
                                .with_size(Size::Small)
                                .w(px(button.w))
                                .h(px(button.h))
                                .primary()
                                .label(if self.qr_copied_index == Some(index) {
                                    "已复制"
                                } else {
                                    "复制"
                                })
                                .accessibility_label(format!("复制第 {} 个二维码", index + 1))
                                .tooltip(format!("复制第 {} 个二维码的内容", index + 1))
                                .disabled(self.export_busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_qr_result(index, cx)
                                })),
                        ),
                );
            }
        }

        // 主浮动工具栏 + 二级属性栏纵向统一居中栈（彼此居中且以选区水平中线整体居中；Space 临时隐藏）
        if let (Some(_), Some(layout)) = (crop.filter(|_| !self.toolbar_hidden), toolbar_layout) {
            let make_tool_btn = |id: &'static str,
                                 ic: ActionIcon,
                                 tip: &'static str,
                                 selected: bool,
                                 loading: bool| {
                Button::new(id).cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .w(px(24.0))
                    .h(px(24.0))
                    .p_0()
                    .rounded(tool_radius)
                    .custom(if selected { hud_active } else { hud_ghost })
                    .selected(selected)
                    .loading(loading)
                    .disabled(is_busy && !loading)
                    .when(is_busy && !loading, |b| b.text_color(hud_muted))
                    .icon(capture_icon(ic).size(px(17.0)))
                    .tooltip(tip)
            };

            let make_sep = || Separator::vertical().h(px(16.0)).mx(px(2.0)).color(hud_sep);

            let ext_active = self.ocr_select_mode
                || self.translation_overlay.visible
                || !self.qr_results.is_empty();
            let toolbar = isolate_hud_events(
                h_flex()
                    .max_w(px(layout.max_bar_width))
                    .px_2()
                    .py_1()
                    .gap_1()
                    .when(layout.wrapped, |el| el.flex_wrap())
                    .items_center()
                    .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                    .bg(hud_surface)
                    .border_1()
                    .border_color(hud_border)
                    .text_color(hud_text),
            )
            .child(self.toolbar_handle(0, cx))
            // 1. 绘图与编辑组：选择 → 箭头 → 矩形 → 椭圆 → 直线 → 画笔 → 文字 → 马赛克 → 橡皮擦
            .child(
                make_tool_btn(
                    "cap-tool-select",
                    ActionIcon::ToolSelect,
                    "选择与移动标注",
                    !ext_active && self.active_tool == CaptureTool::Select,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Select, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-arrow",
                    if self.active_tool == CaptureTool::Line {
                        ActionIcon::ToolLine
                    } else {
                        ActionIcon::ToolArrow
                    },
                    "箭头 / 直线（二级栏切换，按住 Shift 吸附角度）",
                    !ext_active && matches!(self.active_tool, CaptureTool::Arrow | CaptureTool::Line),
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let next = if this.active_tool == CaptureTool::Line {
                        CaptureTool::Line
                    } else {
                        CaptureTool::Arrow
                    };
                    this.select_tool(next, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-rect",
                    ActionIcon::ToolRect,
                    "矩形标注",
                    !ext_active && self.active_tool == CaptureTool::Rectangle,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Rectangle, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-ellipse",
                    ActionIcon::ToolEllipse,
                    "椭圆标注",
                    !ext_active && self.active_tool == CaptureTool::Ellipse,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Ellipse, window, cx);
                })),
            )
            .when(self.behavior.toolbar_visibility.spotlight, |bar| {
                bar.child(
                    make_tool_btn(
                        "cap-tool-spotlight",
                        ActionIcon::Spotlight,
                        "聚光灯 (Shift+0) · 压暗周围突出重点",
                        !ext_active && self.active_tool == CaptureTool::Spotlight,
                        false,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_tool(CaptureTool::Spotlight, window, cx);
                    })),
                )
            })
            .child(
                make_tool_btn(
                    "cap-tool-brush",
                    ActionIcon::ToolBrush,
                    "自由画笔",
                    !ext_active && self.active_tool == CaptureTool::Brush,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Brush, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-step",
                    ActionIcon::ToolStep,
                    "步骤编号 · 单击递增，双击改号",
                    !ext_active && self.active_tool == CaptureTool::Step,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Step, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-text",
                    ActionIcon::ToolText,
                    "文字标注",
                    !ext_active && self.active_tool == CaptureTool::Text,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Text, window, cx);
                })),
            )
            // 水印已移入「截图设置 → 默认水印」，以设置中的「自动添加」开关为准影响所有后续截图
            .child(
                make_tool_btn(
                    "cap-tool-blur",
                    ActionIcon::ToolBlur,
                    "马赛克 / 模糊",
                    !ext_active && self.active_tool == CaptureTool::Mosaic,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Mosaic, window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-tool-eraser",
                    ActionIcon::ToolEraser,
                    "滑动橡皮擦（仅擦除标注，不破坏底图）",
                    !ext_active && self.active_tool == CaptureTool::Eraser,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_tool(CaptureTool::Eraser, window, cx);
                })),
            )
            .child(make_sep())
            // 2. 撤销组：撤销 → 重做（不可用暗灰低透明，可用亮色高亮，点击时短暂主色脉冲）
            .child({
                let can_undo = self
                    .session
                    .document_overview()
                    .map(|s| s.can_undo)
                    .unwrap_or(false)
                    && !is_busy;
                let pulsing = self
                    .undo_pulse_until
                    .is_some_and(|until| Instant::now() < until);
                Button::new("cap-undo").cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .w(px(24.0))
                    .h(px(24.0))
                    .p_0()
                    .rounded(tool_radius)
                    .custom(if pulsing { hud_active } else { hud_ghost })
                    .disabled(!can_undo)
                    .when(!can_undo, |b| b.opacity(0.35).text_color(hud_muted))
                    .when(can_undo && !pulsing, |b| b.text_color(rgb(0xFFFFFF)))
                    .icon(capture_icon(ActionIcon::Undo).size(px(14.0)))
                    .tooltip("撤销 (Ctrl+Z)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_undo_redo(false, cx);
                        window.focus(&this.focus_handle, cx);
                    }))
            })
            .child({
                let can_redo = self
                    .session
                    .document_overview()
                    .map(|s| s.can_redo)
                    .unwrap_or(false)
                    && !is_busy;
                let pulsing = self
                    .redo_pulse_until
                    .is_some_and(|until| Instant::now() < until);
                Button::new("cap-redo").cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .w(px(24.0))
                    .h(px(24.0))
                    .p_0()
                    .rounded(tool_radius)
                    .custom(if pulsing { hud_active } else { hud_ghost })
                    .disabled(!can_redo)
                    .when(!can_redo, |b| b.opacity(0.35).text_color(hud_muted))
                    .when(can_redo && !pulsing, |b| b.text_color(rgb(0xFFFFFF)))
                    .icon(capture_icon(ActionIcon::Redo).size(px(14.0)))
                    .tooltip("重做 (Ctrl+Y)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_undo_redo(true, cx);
                        window.focus(&this.focus_handle, cx);
                    }))
            })
            .child(make_sep())
            // 3. 扩展功能组：OCR 选字 → 原位译图 → 二维码 → 区域录屏 → 转入工作台
            .child(
                make_tool_btn(
                    "cap-ocr",
                    ActionIcon::Ocr,
                    if self.ocr_select_mode {
                        "再次点击退出选字模式"
                    } else {
                        "识别并选择文字"
                    },
                    self.ocr_select_mode,
                    self.ocr_select_mode && self.ocr_pending,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_ocr_select_mode(window, cx);
                })),
            )
            .child({
                let translate_tip = if self.translation_overlay.visible {
                    "当前已显示译文，再次点击恢复原图"
                } else if self
                    .translation_overlay
                    .has_valid_cache(self.selection_generation)
                {
                    "点击重新显示译文"
                } else {
                    "原位译图"
                };
                make_tool_btn(
                    "cap-translate",
                    ActionIcon::Translation,
                    translate_tip,
                    !self.ocr_select_mode && self.translation_overlay.visible,
                    self.active_async_op == Some(CaptureAsyncOp::Translate),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.pending_text.is_some() {
                        this.commit_pending_text(window, cx);
                        if this.pending_text.is_some() {
                            return;
                        }
                    }
                    this.run_inline_translate(cx);
                    window.focus(&this.focus_handle, cx);
                }))
            })
            .when(self.behavior.toolbar_visibility.qr, |bar| {
                bar.child(
                    make_tool_btn(
                        "cap-qr",
                        ActionIcon::Qr,
                        "扫描二维码",
                        !self.ocr_select_mode
                            && !self.translation_overlay.visible
                            && !self.qr_results.is_empty(),
                        self.active_async_op == Some(CaptureAsyncOp::Qr),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.decode_qr(cx);
                        window.focus(&this.focus_handle, cx);
                    })),
                )
            })
            .when(self.behavior.toolbar_visibility.long_capture, |bar| {
                bar.child(
                    make_tool_btn(
                        "cap-long",
                        ActionIcon::LongCapture,
                        "长截图 (L) · 纵向/横向增量滚动拼接",
                        false,
                        false,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_to_long_capture(window, cx);
                    })),
                )
            })
            .when(self.behavior.toolbar_visibility.record, |bar| {
                bar.child(
                    make_tool_btn("cap-record", ActionIcon::Record, "区域录屏", false, false)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_to_region_record(window, cx);
                        })),
                )
            })
            .when(self.behavior.toolbar_visibility.studio, |bar| {
                bar.child(
                    make_tool_btn(
                        "cap-studio",
                        ActionIcon::Studio,
                        "转入画板编辑",
                        false,
                        false,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_in_studio(window, cx);
                    })),
                )
            })
            .child(make_sep())
            // 4. 输出动作组：取消 → 贴图 → 保存 → 复制（中性 HUD 按钮样式，不高亮）
            .child(
                make_tool_btn(
                    "cap-close",
                    ActionIcon::Close,
                    "取消 / 退出 (Esc)",
                    false,
                    false,
                )
                .on_click(|_, window, _| {
                    window.remove_window();
                }),
            )
            .child(
                make_tool_btn(
                    "cap-pin",
                    ActionIcon::Pin,
                    "置顶贴图 (Ctrl+T)",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Pin),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.pin_capture(window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-save",
                    ActionIcon::Save,
                    "保存 PNG (Ctrl+S)",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Save),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.save_capture_png(window, cx);
                })),
            )
            .child(
                make_tool_btn(
                    "cap-copy",
                    ActionIcon::Copy,
                    "复制到剪贴板 (Ctrl+C)",
                    false,
                    self.active_async_op == Some(CaptureAsyncOp::Copy),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.copy_capture(window, cx);
                })),
            );

            let secondary = self.render_secondary_bar((win_w - HUD_MARGIN * 2.0).max(160.0), cx);
            let base_left = match layout.horizontal {
                HorizontalAnchor::CenterSlot { left, width } => {
                    left + (width - layout.max_bar_width) * 0.5
                }
                HorizontalAnchor::ClampLeft { left, .. } => left,
                HorizontalAnchor::ClampRight { right, max_width } => {
                    win_w - right - (max_width + layout.max_bar_width) * 0.5
                }
            };
            let main_h = layout.stack_height
                - if has_secondary {
                    HUD_GAP + HUD_SECONDARY_ROW_H
                } else {
                    0.0
                };
            let base_y = [
                layout.top
                    + if layout.placement == ToolbarPlacement::Below {
                        0.0
                    } else if has_secondary {
                        HUD_SECONDARY_ROW_H + HUD_GAP
                    } else {
                        0.0
                    },
                layout.top
                    + if layout.placement == ToolbarPlacement::Below {
                        main_h + HUD_GAP
                    } else {
                        0.0
                    },
            ];
            for (index, y) in base_y.into_iter().enumerate() {
                let offset = &mut self.toolbar_offsets[index];
                offset[0] = offset[0].clamp(
                    HUD_MARGIN - base_left,
                    (win_w - HUD_MARGIN - layout.max_bar_width - base_left)
                        .max(HUD_MARGIN - base_left),
                );
                offset[1] = offset[1].clamp(
                    HUD_MARGIN - y,
                    (win_h
                        - HUD_MARGIN
                        - if index == 0 {
                            main_h
                        } else {
                            HUD_SECONDARY_ROW_H
                        }
                        - y)
                        .max(HUD_MARGIN - y),
                );
            }
            let toolbar = toolbar
                .relative()
                .left(px(self.toolbar_offsets[0][0]))
                .top(px(self.toolbar_offsets[0][1]));
            let secondary = secondary.map(|bar| {
                bar.relative()
                    .left(px(self.toolbar_offsets[1][0]))
                    .top(px(self.toolbar_offsets[1][1]))
            });

            let mut stack = v_flex()
                .absolute()
                .top(px(layout.top))
                .gap(px(HUD_GAP))
                .items_center();
            stack = match layout.horizontal {
                HorizontalAnchor::CenterSlot { left, width } => stack.left(px(left)).w(px(width)),
                HorizontalAnchor::ClampLeft { left, max_width } => {
                    stack.left(px(left)).max_w(px(max_width))
                }
                HorizontalAnchor::ClampRight { right, max_width } => {
                    stack.right(px(right)).max_w(px(max_width))
                }
            };
            stack = match layout.placement {
                ToolbarPlacement::Below => stack
                    .child(toolbar)
                    .when_some(secondary, |s, sub| s.child(sub)),
                ToolbarPlacement::Above | ToolbarPlacement::InsideBottom => stack
                    .when_some(secondary, |s, sub| s.child(sub))
                    .child(toolbar),
            };
            root = root.child(stack);

            // 极简图标化水印输入浮层（要求 #7）
            if self.active_tool == CaptureTool::Watermark && self.watermark_editor_open {
                let panel_w = 264.0_f32;
                let panel_h = 128.0_f32;
                let crop_c = self.effective_crop_logical();
                let left = (crop_c.x + (crop_c.w - panel_w) * 0.5)
                    .clamp(HUD_MARGIN, (win_w - panel_w - HUD_MARGIN).max(HUD_MARGIN));
                let top = if layout.top >= panel_h + HUD_MARGIN + 8.0 {
                    layout.top - panel_h - 8.0
                } else {
                    (layout.top + layout.stack_height + 8.0)
                        .clamp(HUD_MARGIN, (win_h - panel_h - HUD_MARGIN).max(HUD_MARGIN))
                };
                let wm_panel = isolate_hud_events(
                    v_flex()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(panel_w))
                        .p_2()
                        .gap_1p5()
                        .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                        .shadow_lg()
                        .bg(hud_surface)
                        .border_1()
                        .border_color(hud_border)
                        .text_xs()
                        .text_color(hud_text),
                )
                .child(
                    Textarea::new(&self.watermark_input)
                        .with_size(Size::XSmall)
                        .w_full(),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("wm-tok-date").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .compact()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .p_0()
                                        .rounded(tool_radius)
                                        .custom(hud_ghost)
                                        .icon(capture_icon(ActionIcon::History).size(px(13.0)))
                                        .tooltip("插入日期 $yyyy-MM-dd$")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.insert_watermark_token(
                                                "$yyyy-MM-dd$",
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("wm-tok-time").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .compact()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .p_0()
                                        .rounded(tool_radius)
                                        .custom(hud_ghost)
                                        .icon(capture_icon(ActionIcon::Timer).size(px(13.0)))
                                        .tooltip("插入时间 $HH:mm:ss$")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.insert_watermark_token("$HH:mm:ss$", window, cx);
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("wm-cancel").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .compact()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .p_0()
                                        .rounded(tool_radius)
                                        .custom(hud_ghost)
                                        .icon(capture_icon(ActionIcon::Close).size(px(13.0)))
                                        .tooltip("取消 (Esc)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.watermark_cfg.text =
                                                this.watermark_backup_text.clone();
                                            let restore = this.watermark_cfg.text.clone();
                                            this.watermark_input.update(cx, |i, cx| {
                                                i.set_value(restore, window, cx)
                                            });
                                            this.watermark_editor_open = false;
                                            this.apply_watermark_to_session(false, cx);
                                            window.focus(&this.focus_handle, cx);
                                        })),
                                )
                                .child(
                                    Button::new("wm-apply").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .compact()
                                        .w(px(24.0))
                                        .h(px(24.0))
                                        .p_0()
                                        .rounded(tool_radius)
                                        .custom(hud_active)
                                        .icon(capture_icon(ActionIcon::Check).size(px(13.0)))
                                        .tooltip("应用水印 (Ctrl+Enter)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.watermark_cfg.text =
                                                this.watermark_input.read(cx).value().to_string();
                                            this.watermark_editor_open = false;
                                            this.apply_watermark_to_session(true, cx);
                                            window.focus(&this.focus_handle, cx);
                                        })),
                                ),
                        ),
                );
                root = root.child(wm_panel);
            }
        }

        // F1 快捷帮助速查浮层（S08）
        if self.shortcut_help_open {
            let shortcuts = [
                ("Ctrl+A", "选当前屏 / 再按选全部屏幕"),
                ("Tab / 滚轮", "切换窗口与元素定位 / 切换父子元素"),
                ("Shift / Alt 拖框", "1:1 正方形 / 中心对称缩放"),
                ("方向键 / Shift / Ctrl", "1px 移动 / 收缩边 / 扩展边"),
                ("滚轮 (选区态)", "整体均匀放大或缩小选区"),
                ("Space / F5 / `", "隐藏工具栏 / 刷新底图 / 光标显隐"),
                ("R / Shift+R", "上一个 / 下一个历史选区"),
                (", / .", "上一张 / 下一张历史截图"),
                ("Shift+0 / Shift+-", "聚光灯 / 水印标注"),
                ("C / Shift / Alt+C / P", "取色 / 切格式 / 复制坐标 / 坐标系"),
                ("Ctrl+C / S / T / P", "复制 / 保存 / 贴图 / 打印"),
                ("Alt+W", "窗口实时画中画贴图（DWM）"),
                ("L", "长截图（纵向/横向增量滚动拼接）"),
                ("F1 / Esc", "关闭速查 / 退出截图"),
            ];
            let help_w = 340.0_f32;
            let mut rows = v_flex().gap_1p5();
            for (k, desc) in shortcuts {
                rows = rows.child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .font_family("Consolas")
                                .font_semibold()
                                .text_color(rgb(0x93C5FD))
                                .child(k),
                        )
                        .child(div().text_color(hud_text).child(desc)),
                );
            }
            root = root.child(
                isolate_hud_events(
                    v_flex()
                        .absolute()
                        .left(px(((win_w - help_w) * 0.5).max(HUD_MARGIN)))
                        .top(px(44.0))
                        .w(px(help_w))
                        .p_3()
                        .gap_2()
                        .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                        .shadow_lg()
                        .bg(hud_surface)
                        .border_1()
                        .border_color(hud_border)
                        .text_xs()
                        .text_color(hud_text),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(div().font_semibold().child("截图快捷键速查（F1 关闭）"))
                        .child(
                            Button::new("cap-help-close").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .custom(hud_ghost)
                                .icon(capture_icon(ActionIcon::Close).size(px(12.0)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shortcut_help_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(rows),
            );
        }

        let size_badge_rect = size_badge.map(|(l, t, w, h, _)| RectF { x: l, y: t, w, h });
        let toolbar_rect = toolbar_layout.map(|l| RectF {
            x: 0.0,
            y: l.top,
            w: win_w,
            h: l.stack_height + 44.0,
        });
        root = self.render_capture_hover_card(root, size_badge_rect, toolbar_rect, window, cx);
        root
    }
}

#[derive(Default)]
struct RequestGeneration(u64);
impl RequestGeneration {
    fn advance(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }
    fn accepts(&self, generation: u64) -> bool {
        self.0 == generation
    }
}

fn uses_lightweight_draft_preview(tool: CaptureTool) -> bool {
    matches!(
        tool,
        CaptureTool::Brush
            | CaptureTool::Rectangle
            | CaptureTool::Ellipse
            | CaptureTool::Line
            | CaptureTool::Arrow
            | CaptureTool::Spotlight
            | CaptureTool::Mosaic
    )
}

fn should_probe_uia(tool: CaptureTool, crop_confirmed: bool, dragging_crop: bool) -> bool {
    tool == CaptureTool::Crop && !crop_confirmed && !dragging_crop
}

pub(crate) fn should_run_auto_ocr(
    current_gen: u64,
    task_gen: u64,
    crop_confirmed: bool,
    dragging_crop: bool,
    export_busy: bool,
) -> bool {
    current_gen == task_gen && crop_confirmed && !dragging_crop && !export_busy
}

fn build_draft_preview(
    tool: CaptureTool,
    start: [f32; 2],
    end: [f32; 2],
    color_rgba: u32,
    stroke_width: f32,
    filled: bool,
    corner_radius: f32,
) -> Option<DraftPreview> {
    let rect = RectF {
        x: start[0].min(end[0]),
        y: start[1].min(end[1]),
        w: (end[0] - start[0]).abs(),
        h: (end[1] - start[1]).abs(),
    };
    match tool {
        CaptureTool::Rectangle => Some(DraftPreview::Rect {
            rect,
            color_rgba,
            stroke_width,
            filled,
            corner_radius,
        }),
        CaptureTool::Ellipse => Some(DraftPreview::Ellipse {
            rect,
            color_rgba,
            stroke_width,
            filled,
        }),
        CaptureTool::Line => Some(DraftPreview::Line {
            start,
            end,
            color_rgba,
            stroke_width,
        }),
        CaptureTool::Arrow => Some(DraftPreview::Arrow {
            start,
            end,
            color_rgba,
            stroke_width,
        }),
        CaptureTool::Mosaic => Some(DraftPreview::Blur { rect }),
        _ => None,
    }
}

/// 橡皮擦移动轨迹密集插值：按 `max(3.0, radius * 0.3)` 步长生成连续采样点，防止高速拖动断续与漏擦。
pub(crate) fn interpolate_eraser_segment(p0: [f32; 2], p1: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let dist = dx.hypot(dy);
    if dist < 1.5 {
        return Vec::new();
    }
    let step = (radius * 0.3).max(3.0);
    let steps = (dist / step).ceil().clamp(1.0, 64.0) as usize;
    let mut out = Vec::with_capacity(steps);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        out.push([p0[0] + dx * t, p0[1] + dy * t]);
    }
    out
}

fn point_in_rect(pt: [f32; 2], r: RectF) -> bool {
    pt[0] >= r.x && pt[0] <= r.x + r.w && pt[1] >= r.y && pt[1] <= r.y + r.h
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OcrModeKeyAction {
    CopyText,
    SelectAll,
    CloseWindow,
    PassThrough,
}

pub(crate) fn decide_ocr_mode_key_action(key: &str, ctrl: bool, shift: bool) -> OcrModeKeyAction {
    match key {
        "c" | "C" if ctrl && !shift => OcrModeKeyAction::CopyText,
        "a" | "A" if ctrl && !shift => OcrModeKeyAction::SelectAll,
        "escape" => OcrModeKeyAction::CloseWindow,
        _ => OcrModeKeyAction::PassThrough,
    }
}

fn ocr_char_visual_weight(ch: char) -> f32 {
    if ch.is_ascii() { 1.0 } else { 2.0 }
}

fn slice_ocr_block_by_x(text: &str, rect: RectF, x0: f32, x1: f32) -> Option<(String, RectF)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || rect.w <= 0.5 || rect.h <= 0.5 {
        return None;
    }
    let left_x = x0.min(x1).clamp(rect.x, rect.x + rect.w);
    let right_x = x0.max(x1).clamp(rect.x, rect.x + rect.w);
    if right_x - left_x <= 0.5 {
        return None;
    }
    let f0 = ((left_x - rect.x) / rect.w).clamp(0.0, 1.0);
    let f1 = ((right_x - rect.x) / rect.w).clamp(0.0, 1.0);
    let total_w: f32 = chars.iter().map(|&c| ocr_char_visual_weight(c)).sum();
    if total_w <= 0.0 {
        return None;
    }
    let mut acc = 0.0_f32;
    let mut start_idx = None;
    let mut end_idx = 0_usize;
    let mut sel_start_frac = 0.0_f32;
    let mut sel_end_frac = 0.0_f32;
    for (idx, &ch) in chars.iter().enumerate() {
        let cw = ocr_char_visual_weight(ch);
        let c0 = acc / total_w;
        let c1 = (acc + cw) / total_w;
        let mid = (c0 + c1) * 0.5;
        if mid >= f0 && mid <= f1 {
            if start_idx.is_none() {
                start_idx = Some(idx);
                sel_start_frac = c0;
            }
            end_idx = idx + 1;
            sel_end_frac = c1;
        }
        acc += cw;
    }
    let s = start_idx?;
    if s >= end_idx {
        return None;
    }
    let sliced: String = chars[s..end_idx].iter().collect();
    if sliced.is_empty() {
        return None;
    }
    let sub_rect = RectF {
        x: rect.x + sel_start_frac * rect.w,
        y: rect.y,
        w: ((sel_end_frac - sel_start_frac) * rect.w).max(2.0),
        h: rect.h,
    };
    Some((sliced, sub_rect))
}

fn sorted_ocr_blocks_world(
    blocks: &[OcrRecognizedBlock],
    scale_factor: f32,
    origin_world: [f32; 2],
) -> Vec<(String, RectF)> {
    let mut items: Vec<(String, RectF)> = blocks
        .iter()
        .filter(|b| !b.text.is_empty())
        .map(|b| {
            let [x, y, w, h] = ocr_physical_px_to_world_rect(
                b.x,
                b.y,
                b.width,
                b.height,
                scale_factor,
                origin_world,
            );
            (b.text.clone(), RectF { x, y, w, h })
        })
        .collect();
    items.sort_by(|(_, a), (_, b)| {
        let ay = a.y + a.h * 0.5;
        let by = b.y + b.h * 0.5;
        let line_tol = a.h.min(b.h).max(8.0) * 0.5;
        if (ay - by).abs() <= line_tol {
            a.x.total_cmp(&b.x)
        } else {
            ay.total_cmp(&by)
        }
    });
    items
}

pub(crate) fn select_all_ocr_blocks(
    blocks: &[OcrRecognizedBlock],
    scale_factor: f32,
    origin_world: [f32; 2],
) -> (String, Vec<RectF>) {
    let items = sorted_ocr_blocks_world(blocks, scale_factor, origin_world);
    let mut texts = Vec::with_capacity(items.len());
    let mut rects = Vec::with_capacity(items.len());
    for (text, rect) in items {
        texts.push(text);
        rects.push(rect);
    }
    (texts.join("\n"), rects)
}

pub(crate) fn compute_ocr_drag_selection(
    blocks: &[OcrRecognizedBlock],
    scale_factor: f32,
    origin_world: [f32; 2],
    start: [f32; 2],
    end: [f32; 2],
) -> (String, Vec<RectF>) {
    let items = sorted_ocr_blocks_world(blocks, scale_factor, origin_world);
    if items.is_empty() {
        return (String::new(), Vec::new());
    }
    let (top_pt, bot_pt) =
        if start[1] < end[1] || ((start[1] - end[1]).abs() < 1.0 && start[0] <= end[0]) {
            (start, end)
        } else {
            (end, start)
        };
    let min_x = start[0].min(end[0]);
    let max_x = start[0].max(end[0]);
    let min_y = start[1].min(end[1]);
    let max_y = start[1].max(end[1]);

    // 找出所有与纵向拖选区间相交的文本块（或单行内水平相交的块）
    let mut hit_indices: Vec<usize> = Vec::new();
    for (idx, (_, r)) in items.iter().enumerate() {
        let v_overlap = r.y + r.h >= min_y && r.y <= max_y;
        if !v_overlap {
            continue;
        }
        hit_indices.push(idx);
    }
    if hit_indices.is_empty() {
        return (String::new(), Vec::new());
    }

    // 单块/同行划选：按起止 X 字符级切片
    let is_single_line = hit_indices.len() == 1 || {
        let first_r = items[hit_indices[0]].1;
        let last_r = items[*hit_indices.last().unwrap()].1;
        (first_r.y + first_r.h * 0.5 - (last_r.y + last_r.h * 0.5)).abs()
            <= first_r.h.min(last_r.h).max(8.0) * 0.5
    };

    let mut texts = Vec::new();
    let mut rects = Vec::new();
    if is_single_line {
        for &idx in &hit_indices {
            let (ref text, r) = items[idx];
            if r.x + r.w < min_x || r.x > max_x {
                continue;
            }
            if let Some((sliced, sub_rect)) = slice_ocr_block_by_x(text, r, min_x, max_x) {
                texts.push(sliced);
                rects.push(sub_rect);
            }
        }
        return (texts.join(" "), rects);
    }

    // 多行跨行按阅读顺序连续选中
    let first_idx = hit_indices[0];
    let last_idx = *hit_indices.last().unwrap();
    for &idx in &hit_indices {
        let (ref text, r) = items[idx];
        if idx == first_idx {
            let x0 = top_pt[0].clamp(r.x, r.x + r.w);
            let x1 = r.x + r.w;
            if let Some((sliced, sub_rect)) = slice_ocr_block_by_x(text, r, x0, x1) {
                texts.push(sliced);
                rects.push(sub_rect);
            }
        } else if idx == last_idx {
            let x0 = r.x;
            let x1 = bot_pt[0].clamp(r.x, r.x + r.w);
            if let Some((sliced, sub_rect)) = slice_ocr_block_by_x(text, r, x0, x1) {
                texts.push(sliced);
                rects.push(sub_rect);
            }
        } else {
            texts.push(text.clone());
            rects.push(r);
        }
    }
    (texts.join("\n"), rects)
}

/// 点到线段的最短距离。
#[cfg(test)]
fn point_to_segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-6 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len_sq).clamp(0.0, 1.0);
    let proj_x = a[0] + abx * t;
    let proj_y = a[1] + aby * t;
    (p[0] - proj_x).hypot(p[1] - proj_y)
}

/// 线段-胶囊体碰撞判定：判断橡皮擦移动线段 `(p0, p1)`（半径 `radius`）是否扫过目标细线段 `(seg_a, seg_b)`。
#[cfg(test)]
pub(crate) fn capsule_hits_segment(
    p0: [f32; 2],
    p1: [f32; 2],
    radius: f32,
    seg_a: [f32; 2],
    seg_b: [f32; 2],
) -> bool {
    let pts = interpolate_eraser_segment(p0, p1, radius);
    if point_to_segment_distance(p0, seg_a, seg_b) <= radius {
        return true;
    }
    pts.iter()
        .any(|&pt| point_to_segment_distance(pt, seg_a, seg_b) <= radius)
}

/// Pending Draft 状态机：松手提交后保持草稿可见，直到后台渲染帧返回后再原子清除。
#[cfg(test)]
#[derive(Debug, Default)]
struct PendingDraftState {
    draft_visible: bool,
    awaiting_frame: bool,
}

#[cfg(test)]
impl PendingDraftState {
    fn begin_drag(&mut self) {
        self.draft_visible = true;
        self.awaiting_frame = false;
    }

    fn commit_drag(&mut self) {
        self.awaiting_frame = true;
    }

    fn on_frame_committed(&mut self) {
        if self.awaiting_frame {
            self.awaiting_frame = false;
            self.draft_visible = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_session::capture_doc::DEFAULT_ANNOTATION_COLOR;

    #[test]
    fn click_uses_selected_element_and_rejects_stale_or_dragged_hits() {
        let chain = [
            RectF { x: 44., y: 32., w: 80., h: 30. },
            RectF { x: 0., y: 0., w: 1920., h: 1080. },
        ];
        let down = [50., 40.];
        assert_eq!(clicked_candidate(&chain, 0, down, down).unwrap().w, 80.);
        assert_eq!(clicked_candidate(&chain, 1, down, down).unwrap().w, 1920.);
        assert!(clicked_candidate(&chain, 0, [2000., 40.], [2000., 40.]).is_none());
        assert!(clicked_candidate(&chain, 0, down, [500., 40.]).is_none());
        assert!(clicked_candidate(&[], 0, down, down).is_none());
    }

    #[test]
    fn new_selection_or_request_rejects_old_results() {
        let mut requests = RequestGeneration::default();
        requests.advance();
        let old = requests.0;
        assert!(requests.accepts(old));
        requests.advance();
        assert!(!requests.accepts(old));
        assert!(requests.accepts(requests.0));
        requests.0 = u64::MAX;
        requests.advance();
        assert!(!requests.accepts(u64::MAX));
    }

    #[test]
    fn qr_markers_follow_crop_viewport_and_are_independent_of_monitor_dpi() {
        let crop = RectF {
            x: 100.0,
            y: 50.0,
            w: 400.0,
            h: 200.0,
        };
        let bounds = qr_bounds_world([0.25, 0.25, 0.25, 0.5], crop).unwrap();
        assert_eq!(
            bounds,
            RectF {
                x: 200.0,
                y: 100.0,
                w: 100.0,
                h: 100.0
            }
        );
        for scale_factor in [1.0, 1.25, 1.5, 2.0] {
            let vp = ViewportState {
                origin_world: [100.0, 50.0],
                zoom: 2.0,
                viewport_px: [1000, 800],
                scale_factor,
            };
            let button = qr_copy_button_rect(bounds, vp, 1000.0, 800.0);
            assert_eq!(
                button,
                RectF {
                    x: 252.0,
                    y: 184.0,
                    w: 96.0,
                    h: 32.0
                }
            );
        }
        assert!(qr_bounds_world([f32::NAN, 0.0, 0.5, 0.5], crop).is_none());
        assert!(qr_bounds_world([0.5, 0.5, -0.2, 0.3], crop).is_none());
    }

    #[test]
    fn qr_copy_buttons_stay_inside_the_viewport_at_image_edges() {
        let vp = ViewportState {
            origin_world: [0.0, 0.0],
            zoom: 1.0,
            viewport_px: [320, 200],
            scale_factor: 2.0,
        };
        for bounds in [
            RectF {
                x: 0.0,
                y: 0.0,
                w: 12.0,
                h: 12.0,
            },
            RectF {
                x: 300.0,
                y: 190.0,
                w: 20.0,
                h: 20.0,
            },
        ] {
            let button = qr_copy_button_rect(bounds, vp, 320.0, 200.0);
            assert!(button.x >= HUD_MARGIN && button.y >= HUD_MARGIN);
            assert!(button.x + button.w <= 320.0 - HUD_MARGIN);
            assert!(button.y + button.h <= 200.0 - HUD_MARGIN);
        }
    }

    #[test]
    fn auto_ocr_generation_rejects_stale_or_dragging_results() {
        assert_eq!(AUTO_OCR_DEBOUNCE_MS, 60);
        assert!(should_run_auto_ocr(3, 3, true, false, false));
        assert!(!should_run_auto_ocr(4, 3, true, false, false));
        assert!(!should_run_auto_ocr(3, 3, false, false, false));
        assert!(!should_run_auto_ocr(3, 3, true, true, false));
        assert!(!should_run_auto_ocr(3, 3, true, false, true));
    }

    #[test]
    fn toolbar_centers_on_crop_and_flips_near_edges() {
        assert_eq!(
            CAPTURE_TOOLBAR_BUTTONS, 22,
            "含聚光灯、水印与滑动橡皮擦工具（共 22 按钮）"
        );
        let mid = RectF {
            x: 500.0,
            y: 200.0,
            w: 600.0,
            h: 300.0,
        };
        // 含二级属性条时整体栈仍严格居中于选区中线 (500 + 300 = 800)
        let layout = compute_capture_toolbar_layout(
            mid,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
            true,
        );
        assert_eq!(layout.placement, ToolbarPlacement::Below);
        assert!(!layout.wrapped);
        match layout.horizontal {
            HorizontalAnchor::CenterSlot { left, width } => {
                let center_x = left + width * 0.5;
                assert!((center_x - 800.0).abs() < 0.5);
                assert!(left >= HUD_MARGIN - 0.5);
                assert!(left + width <= 1920.0 - HUD_MARGIN + 0.5);
            }
            other => panic!("expected symmetric CenterSlot, got {other:?}"),
        }
        assert!(layout.top >= mid.y + mid.h);
        assert!(layout.stack_height > HUD_SINGLE_ROW_H);

        // 贴近右缘自动以 ClampRight 钳制
        let right_edge = RectF {
            x: 1720.0,
            y: 200.0,
            w: 180.0,
            h: 200.0,
        };
        let r_layout = compute_capture_toolbar_layout(
            right_edge,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
            true,
        );
        assert!(matches!(
            r_layout.horizontal,
            HorizontalAnchor::ClampRight { right, .. } if (right - HUD_MARGIN).abs() < 0.5
        ));

        // 贴底自动翻到选区上方（含二级条总高也不越界）
        let bottom = RectF {
            x: 400.0,
            y: 780.0,
            w: 500.0,
            h: 280.0,
        };
        let layout = compute_capture_toolbar_layout(
            bottom,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
            true,
        );
        assert_eq!(layout.placement, ToolbarPlacement::Above);
        assert!(layout.top + layout.stack_height <= bottom.y);

        // 全屏选区落入选区内底部
        let full = RectF {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let layout = compute_capture_toolbar_layout(
            full,
            1920.0,
            1080.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
            true,
        );
        assert_eq!(layout.placement, ToolbarPlacement::InsideBottom);
        assert!(
            layout.top >= HUD_MARGIN
                && layout.top + layout.stack_height <= 1080.0 - HUD_MARGIN + 0.5
        );
    }

    #[test]
    fn status_pill_right_anchors_to_crop_top_right_and_avoids_size_badge() {
        // 无选区时在左上角
        assert!(matches!(
            compute_status_pill_layout(None, None, 26.0, 1920.0, 1080.0),
            StatusPillLayout::TopLeft { .. }
        ));

        let crop = RectF {
            x: 300.0,
            y: 120.0,
            w: 600.0,
            h: 320.0,
        };
        let badge = Some((300.0, 90.0, 136.0, 24.0));
        // 无论文案长短，右边界始终严丝合缝贴齐选区右缘 x=900 (right = 1920 - 900 = 1020)
        match compute_status_pill_layout(Some(crop), badge, 26.0, 1920.0, 1080.0) {
            StatusPillLayout::TopRightAnchored { right, top, max_w } => {
                assert!(((1920.0 - right) - 900.0).abs() < 0.5);
                assert!(top + 26.0 <= crop.y);
                assert!(max_w <= 360.0 && max_w >= 112.0);
            }
            other => panic!("expected TopRightAnchored, got {other:?}"),
        }

        // 选区贴顶贴右且极窄时，自动避让尺寸徽章并严格右缘向内钳制
        let tiny_top = RectF {
            x: 1800.0,
            y: 4.0,
            w: 118.0,
            h: 80.0,
        };
        let badge2 = Some((1776.0, 10.0, 136.0, 24.0));
        match compute_status_pill_layout(Some(tiny_top), badge2, 26.0, 1920.0, 1080.0) {
            StatusPillLayout::TopRightAnchored { right, top, max_w } => {
                assert!(right >= HUD_MARGIN - 0.5);
                assert!(top >= 10.0 + 24.0, "窄选区下状态胶囊应下移避让尺寸徽章");
                assert!(top + 26.0 <= 1080.0 - HUD_MARGIN + 0.5);
                assert!(max_w >= 112.0);
            }
            other => panic!("expected TopRightAnchored, got {other:?}"),
        }
    }

    #[test]
    fn toolbar_wraps_and_clamps_on_narrow_viewport() {
        let left_edge = RectF {
            x: 0.0,
            y: 40.0,
            w: 80.0,
            h: 200.0,
        };
        let layout = compute_capture_toolbar_layout(
            left_edge,
            460.0,
            360.0,
            CAPTURE_TOOLBAR_BUTTONS,
            CAPTURE_TOOLBAR_SEPARATORS,
            true,
        );
        assert!(layout.wrapped);
        assert!(matches!(
            layout.horizontal,
            HorizontalAnchor::ClampLeft { left, max_width }
                if (left - HUD_MARGIN).abs() < 0.5 && left + max_width <= 460.0 - HUD_MARGIN + 0.5
        ));
        assert!(
            layout.top >= HUD_MARGIN
                && layout.top + layout.stack_height <= 360.0 - HUD_MARGIN + 0.5
        );
    }

    #[test]
    fn draft_preview_and_crop_handles_work_reliably() {
        assert!(uses_lightweight_draft_preview(CaptureTool::Brush));
        assert!(uses_lightweight_draft_preview(CaptureTool::Rectangle));
        assert!(uses_lightweight_draft_preview(CaptureTool::Ellipse));
        assert!(uses_lightweight_draft_preview(CaptureTool::Line));
        assert!(uses_lightweight_draft_preview(CaptureTool::Arrow));
        assert!(uses_lightweight_draft_preview(CaptureTool::Spotlight));
        assert!(uses_lightweight_draft_preview(CaptureTool::Mosaic));
        assert!(!uses_lightweight_draft_preview(CaptureTool::Crop));
        assert!(!uses_lightweight_draft_preview(CaptureTool::Select));

        assert_eq!(parse_hex_u32_rgba(DEFAULT_ANNOTATION_COLOR), 0xEF44_44FF);
        assert_eq!(
            build_draft_preview(
                CaptureTool::Rectangle,
                [120.0, 90.0],
                [40.0, 30.0],
                0xEF44_44FF,
                4.0,
                false,
                16.0
            ),
            Some(DraftPreview::Rect {
                rect: RectF {
                    x: 40.0,
                    y: 30.0,
                    w: 80.0,
                    h: 60.0,
                },
                color_rgba: 0xEF44_44FF,
                stroke_width: 4.0,
                filled: false,
                corner_radius: 16.0,
            })
        );

        let crop = RectF {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 150.0,
        };
        assert_eq!(
            hit_test_crop_drag(crop, [100.0, 100.0]),
            Some(CropDragKind::ResizeNW)
        );
        assert_eq!(
            hit_test_crop_drag(crop, [300.0, 250.0]),
            Some(CropDragKind::ResizeSE)
        );
        assert_eq!(
            hit_test_crop_drag(crop, [200.0, 175.0]),
            Some(CropDragKind::Move)
        );
        assert_eq!(hit_test_crop_drag(crop, [20.0, 20.0]), None);
        let outside = CropInteraction {
            kind: CropDragKind::Create,
            start_screen: [20.0, 20.0],
            initial_crop: crop,
        };
        for point in [[20.0, 20.0], [22.0, 23.0], [100.0, 21.0]] {
            assert!(!valid_new_crop(apply_crop_interaction(
                outside, point, 640.0, 480.0
            )));
        }
        assert!(valid_new_crop(apply_crop_interaction(
            outside,
            [28.0, 28.0],
            640.0,
            480.0
        )));
        assert_eq!(
            hit_test_crop_drag(crop, [139.0, 98.0]),
            Some(CropDragKind::ResizeN)
        );
        assert_eq!(
            hit_test_crop_drag(crop, [298.0, 134.0]),
            Some(CropDragKind::ResizeE)
        );

        let moved = apply_crop_interaction(
            CropInteraction {
                kind: CropDragKind::Move,
                start_screen: [200.0, 175.0],
                initial_crop: crop,
            },
            [250.0, 205.0],
            1920.0,
            1080.0,
        );
        assert_eq!(moved.x, 150.0);
        assert_eq!(moved.y, 130.0);
        assert_eq!(moved.w, 200.0);
        assert_eq!(moved.h, 150.0);
    }

    #[test]
    fn batch8_default_red_line_arrow_corner_radius_and_ime_text_state_machine() {
        assert_eq!(DEFAULT_ANNOTATION_COLOR, "#EF4444");
        let red = parse_hex_u32_rgba(DEFAULT_ANNOTATION_COLOR);
        assert_eq!(red, 0xEF44_44FF);

        // Line & Arrow preview preserve default red color and endpoints
        assert_eq!(
            build_draft_preview(
                CaptureTool::Line,
                [10.0, 20.0],
                [110.0, 20.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Line {
                start: [10.0, 20.0],
                end: [110.0, 20.0],
                color_rgba: red,
                stroke_width: 3.0,
            })
        );
        assert_eq!(
            build_draft_preview(
                CaptureTool::Arrow,
                [10.0, 20.0],
                [110.0, 120.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Arrow {
                start: [10.0, 20.0],
                end: [110.0, 120.0],
                color_rgba: red,
                stroke_width: 3.0,
            })
        );
        assert_eq!(
            build_draft_preview(
                CaptureTool::Ellipse,
                [0.0, 0.0],
                [80.0, 40.0],
                red,
                3.0,
                false,
                0.0
            ),
            Some(DraftPreview::Ellipse {
                rect: RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 80.0,
                    h: 40.0,
                },
                color_rgba: red,
                stroke_width: 3.0,
                filled: false,
            })
        );

        // PS-style inline text key state machine + IME composition guard
        assert_eq!(
            decide_inline_text_key_action("enter", false, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("enter", true, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("escape", false, true),
            InlineTextKeyAction::PassToIme
        );
        assert_eq!(
            decide_inline_text_key_action("enter", false, false),
            InlineTextKeyAction::NewlineOrEdit
        );
        assert_eq!(
            decide_inline_text_key_action("enter", true, false),
            InlineTextKeyAction::Commit
        );
        assert_eq!(
            decide_inline_text_key_action("escape", false, false),
            InlineTextKeyAction::Cancel
        );
    }

    #[test]
    fn inline_text_width_expands_horizontally_and_tracks_longest_explicit_line() {
        let w_empty = compute_inline_text_width("", 20.0, 1200.0);
        let w_short = compute_inline_text_width("Hi", 20.0, 1200.0);
        let w_long = compute_inline_text_width(
            "这是一段很长的单行截图标注文字用于验证不自动折行",
            20.0,
            1200.0,
        );
        assert!(w_empty >= 84.0);
        assert!(w_short >= w_empty);
        assert!(
            w_long > w_short * 3.0,
            "AutoWidth inline box must expand horizontally with text: short={w_short}, long={w_long}"
        );

        let w_multiline = compute_inline_text_width("短行\n第二行稍微长一点\n短", 20.0, 1200.0);
        let w_longest_single = compute_inline_text_width("第二行稍微长一点", 20.0, 1200.0);
        assert!((w_multiline - w_longest_single).abs() < 0.01);
    }

    #[test]
    fn loupe_fits_active_monitor_at_seams_and_uses_physical_cells() {
        for scale in [1.0, 1.25, 1.5] {
            let monitor = RectF { x: 2048., y: 180., w: 1920. / scale, h: 1080. / scale };
            let p = [monitor.x + monitor.w - 1., monitor.y + monitor.h - 1.];
            let (x, y, grid) = loupe_geometry(p, monitor, scale);
            assert!(x >= monitor.x && x + grid + 14. < p[0]);
            assert!(y >= monitor.y && y + grid + 64. < p[1]);
            assert!(grid + 14. < 132.);
            assert!((grid * scale / 11.).fract().abs() < 0.001);
        }
    }

    #[test]
    fn loupe_color_formatting_and_1px_cursor_step_clamping() {
        assert_eq!(
            format_loupe_color([0xEF, 0x44, 0x44], false, true),
            "#EF4444"
        );
        assert_eq!(
            format_loupe_color([0xCC, 0xCC, 0xCC], false, false),
            "#cccccc"
        );
        assert_eq!(
            format_loupe_color([16, 32, 48], true, true),
            "RGB(16, 32, 48)"
        );

        assert_eq!(
            step_cursor_phys((100, 100), 1, 0, (0, 0), (1920, 1080)),
            (101, 100)
        );
        assert_eq!(
            step_cursor_phys((0, 0), -1, -1, (0, 0), (1920, 1080)),
            (0, 0)
        );
        assert_eq!(
            step_cursor_phys((1919, 1079), 1, 1, (0, 0), (1920, 1080)),
            (1919, 1079)
        );
    }

    #[test]
    fn capture_key_routing_esc_layers_and_backspace_delete() {
        // 1. Esc 在任意非 IME 组合态下均直接等同于点击 × 关闭截图窗口（不再退回取色）
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, true, false, true, true, true, true
            ),
            CaptureKeyAction::CloseWindow
        );
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, false, false, true, false, true, true
            ),
            CaptureKeyAction::CloseWindow
        );
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, false, false, false, true, true, true
            ),
            CaptureKeyAction::CloseWindow
        );
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, false, true, false, false, true, true
            ),
            CaptureKeyAction::CloseWindow
        );
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, false, false, false, false, true, true
            ),
            CaptureKeyAction::CloseWindow
        );
        assert_eq!(
            decide_capture_key_action(
                "escape", false, false, false, false, false, false, false, false, false
            ),
            CaptureKeyAction::CloseWindow
        );

        // 2. Backspace 与 Delete 删除选中标注
        assert_eq!(
            decide_capture_key_action(
                "backspace",
                false,
                false,
                false,
                false,
                false,
                true,
                true,
                true,
                true
            ),
            CaptureKeyAction::DeleteSelectedNodes
        );
        assert_eq!(
            decide_capture_key_action(
                "delete", false, false, false, false, false, true, true, true, true
            ),
            CaptureKeyAction::DeleteSelectedNodes
        );
        assert_eq!(
            decide_capture_key_action(
                "backspace",
                false,
                false,
                false,
                false,
                false,
                true,
                false,
                true,
                true
            ),
            CaptureKeyAction::None
        );

        // 3. 预选态方向键 / WASD 1px 移动 & C 复制色值
        assert_eq!(
            decide_capture_key_action(
                "up", false, false, false, false, false, false, false, false, false
            ),
            CaptureKeyAction::NudgeCursor(0, -1)
        );
        assert_eq!(
            decide_capture_key_action(
                "w", false, false, false, false, false, false, false, true, true
            ),
            CaptureKeyAction::NudgeCursor(0, -1)
        );
        assert_eq!(
            decide_capture_key_action(
                "d", false, false, false, false, false, false, false, false, false
            ),
            CaptureKeyAction::NudgeCursor(1, 0)
        );
        assert_eq!(
            decide_capture_key_action(
                "c", false, false, false, false, false, false, false, false, false
            ),
            CaptureKeyAction::CopyLoupeColor
        );

        // 4. 标注态按 C 吸色应用到工具、Alt+C 复制坐标、P 切换坐标系
        assert_eq!(
            decide_capture_key_action(
                "c", false, false, false, false, false, true, false, true, true
            ),
            CaptureKeyAction::PickAnnotationColor
        );
        assert_eq!(
            decide_capture_key_action(
                "c", false, false, true, false, false, false, false, true, true
            ),
            CaptureKeyAction::CopyLoupeCoords
        );
        assert_eq!(
            decide_capture_key_action(
                "p", false, false, false, false, false, false, false, true, true
            ),
            CaptureKeyAction::ToggleLoupeCoordMode
        );

        // 5. Shift+0 聚光灯 & Shift+- 水印
        assert_eq!(
            decide_capture_key_action(
                "0", false, true, false, false, false, false, false, true, true
            ),
            CaptureKeyAction::SelectSpotlightTool
        );
        assert_eq!(
            decide_capture_key_action(
                "-", false, true, false, false, false, false, false, true, true
            ),
            CaptureKeyAction::SelectWatermarkTool
        );
    }

    #[test]
    fn loupe_template_cycling_and_relative_coords_work() {
        let entries = storage::color_format::default_color_formats();
        let (n0, v0) = format_loupe_with_entries([4, 133, 247], &entries, 0);
        assert_eq!(n0, "#HEX");
        assert_eq!(v0, "#0485F7");
        let (n1, v1) = format_loupe_with_entries([4, 133, 247], &entries, 1);
        assert_eq!(n1, "RGB");
        assert_eq!(v1, "rgb(4, 133, 247)");

        let crop = RectF {
            x: 100.0,
            y: 50.0,
            w: 400.0,
            h: 300.0,
        };
        assert_eq!(compute_loupe_coords(250, 150, Some(crop), 2.0, false), (250, 150, false));
        assert_eq!(compute_loupe_coords(250, 150, Some(crop), 2.0, true), (50, 50, true));
        assert_eq!(compute_loupe_coords(250, 150, None, 2.0, true), (250, 150, false));
    }

    #[test]
    fn eraser_segment_interpolation_and_capsule_hit_on_fast_sweep() {
        let pts = interpolate_eraser_segment([0.0, 50.0], [100.0, 50.0], 10.0);
        // step = max(3.0, 10.0 * 0.3) = 3.0 -> ceil(100 / 3) = 34 points
        assert!(pts.len() >= 30);
        assert_eq!(pts.last().copied(), Some([100.0, 50.0]));

        // 高速横向扫过一条位于 x=50 的竖直细直线，离散端点都不命中，但胶囊体插值必须命中
        assert!(capsule_hits_segment(
            [0.0, 50.0],
            [100.0, 50.0],
            6.0,
            [50.0, 10.0],
            [50.0, 90.0]
        ));
        assert!(!capsule_hits_segment(
            [0.0, 50.0],
            [100.0, 50.0],
            6.0,
            [50.0, 70.0],
            [50.0, 90.0]
        ));
    }

    #[test]
    fn pending_draft_stays_visible_until_frame_committed() {
        let mut st = PendingDraftState::default();
        st.begin_drag();
        assert!(st.draft_visible);
        st.commit_drag();
        // 渲染帧尚未返回前必须保持草稿可见，避免松手空白闪烁
        assert!(st.draft_visible);
        assert!(st.awaiting_frame);
        st.on_frame_committed();
        assert!(!st.draft_visible);
        assert!(!st.awaiting_frame);
    }

    #[test]
    fn ocr_drag_selection_slices_single_line_and_joins_multiline_in_reading_order() {
        let blocks = vec![
            OcrRecognizedBlock {
                text: "HelloWorld".into(),
                x: 100.0,
                y: 100.0,
                width: 100.0,
                height: 20.0,
                confidence: 0.99,
            },
            OcrRecognizedBlock {
                text: "SecondLine".into(),
                x: 100.0,
                y: 130.0,
                width: 100.0,
                height: 20.0,
                confidence: 0.99,
            },
            OcrRecognizedBlock {
                text: "ThirdLine!".into(),
                x: 100.0,
                y: 160.0,
                width: 100.0,
                height: 20.0,
                confidence: 0.99,
            },
        ];
        // Single-line char-level slice: "HelloWorld" x=[100..200], drag [100..150] -> "Hello"
        let (single_text, single_rects) =
            compute_ocr_drag_selection(&blocks, 1.0, [0.0, 0.0], [100.0, 110.0], [150.0, 110.0]);
        assert_eq!(single_text, "Hello");
        assert_eq!(single_rects.len(), 1);
        assert!((single_rects[0].w - 50.0).abs() < 1.0);

        // Multi-line drag from middle of line 1 to middle of line 3
        let (multi_text, multi_rects) =
            compute_ocr_drag_selection(&blocks, 1.0, [0.0, 0.0], [150.0, 110.0], [150.0, 170.0]);
        assert_eq!(multi_text, "World\nSecondLine\nThird");
        assert_eq!(multi_rects.len(), 3);

        // Select all
        let (all_text, all_rects) = select_all_ocr_blocks(&blocks, 1.0, [0.0, 0.0]);
        assert_eq!(all_text, "HelloWorld\nSecondLine\nThirdLine!");
        assert_eq!(all_rects.len(), 3);
    }

    #[test]
    fn ocr_mode_key_routing_copies_without_closing_and_esc_closes() {
        assert_eq!(
            decide_ocr_mode_key_action("c", true, false),
            OcrModeKeyAction::CopyText
        );
        assert_eq!(
            decide_ocr_mode_key_action("a", true, false),
            OcrModeKeyAction::SelectAll
        );
        assert_eq!(
            decide_ocr_mode_key_action("escape", false, false),
            OcrModeKeyAction::CloseWindow
        );
        assert_eq!(
            decide_ocr_mode_key_action("c", false, false),
            OcrModeKeyAction::PassThrough
        );
    }

    #[test]
    fn batch2_precision_crop_modifiers_key_adjust_margin_and_shortcuts() {
        let base = RectF {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 100.0,
        };
        // Shift+create forces 1:1 square
        let sq = apply_crop_interaction_ex(
            CropInteraction {
                kind: CropDragKind::Create,
                start_screen: [200.0, 200.0],
                initial_crop: base,
            },
            [320.0, 250.0],
            1920.0,
            1080.0,
            true,
            false,
            None,
        );
        assert!((sq.w - sq.h).abs() < 0.01);
        assert!((sq.w - 120.0).abs() < 0.01);

        // Alt+create expands symmetrically around center
        let sym = apply_crop_interaction_ex(
            CropInteraction {
                kind: CropDragKind::Create,
                start_screen: [300.0, 300.0],
                initial_crop: base,
            },
            [360.0, 340.0],
            1920.0,
            1080.0,
            false,
            true,
            None,
        );
        assert!((sym.x - 240.0).abs() < 0.01);
        assert!((sym.y - 260.0).abs() < 0.01);
        assert!((sym.w - 120.0).abs() < 0.01);
        assert!((sym.h - 80.0).abs() < 0.01);

        // Arrow move / Shift shrink / Ctrl expand
        let moved = adjust_crop_rect_by_key(base, 0, 1, -1, 1.0, 1920.0, 1080.0);
        assert_eq!((moved.x, moved.y, moved.w, moved.h), (101.0, 99.0, 200.0, 100.0));
        let shrunk = adjust_crop_rect_by_key(base, 1, 1, 0, 2.0, 1920.0, 1080.0);
        assert_eq!((shrunk.x, shrunk.w), (100.0, 198.0));
        let expanded = adjust_crop_rect_by_key(base, 2, -1, 0, 2.0, 1920.0, 1080.0);
        assert_eq!((expanded.x, expanded.w), (98.0, 202.0));

        // Uniform scroll scale & element margin
        let scaled = scale_crop_rect_uniform(base, 10.0, 1920.0, 1080.0);
        assert!(scaled.w > base.w && scaled.h > base.h);
        let margined = apply_element_margin(base, 5.0, 1920.0, 1080.0);
        assert_eq!((margined.x, margined.y, margined.w, margined.h), (95.0, 95.0, 210.0, 110.0));

        // Batch 2 shortcuts
        assert_eq!(
            decide_capture_key_action("a", true, false, false, false, false, false, false, false, false),
            CaptureKeyAction::SelectAllScreen
        );
        assert_eq!(
            decide_capture_key_action("tab", false, false, false, false, false, false, false, false, false),
            CaptureKeyAction::ToggleUiDetectMode
        );
        assert_eq!(
            decide_capture_key_action("space", false, false, false, false, false, false, false, true, true),
            CaptureKeyAction::ToggleToolbarVisibility
        );
        assert_eq!(
            decide_capture_key_action("f5", false, false, false, false, false, false, false, true, true),
            CaptureKeyAction::RefreshCapture
        );
        assert_eq!(
            decide_capture_key_action("`", false, false, false, false, false, false, false, true, true),
            CaptureKeyAction::ToggleCursorOverlay
        );
        assert_eq!(
            decide_capture_key_action("r", false, false, false, false, false, false, false, false, false),
            CaptureKeyAction::HistoryCropPrev
        );
        assert_eq!(
            decide_capture_key_action("r", false, true, false, false, false, false, false, true, true),
            CaptureKeyAction::HistoryCropNext
        );
        assert_eq!(
            decide_capture_key_action(",", false, false, false, false, false, false, false, false, false),
            CaptureKeyAction::HistoryImagePrev
        );
        assert_eq!(
            decide_capture_key_action(".", false, false, false, false, false, false, false, false, false),
            CaptureKeyAction::HistoryImageNext
        );
        assert_eq!(
            decide_capture_key_action("p", true, false, false, false, false, false, false, true, true),
            CaptureKeyAction::PrintCapture
        );
        assert_eq!(
            decide_capture_key_action("s", true, true, false, false, false, false, false, true, true),
            CaptureKeyAction::QuickSaveCapture
        );
        assert_eq!(
            decide_capture_key_action("f1", false, false, false, false, false, false, false, false, false),
            CaptureKeyAction::ToggleShortcutHelp
        );
        assert_eq!(
            decide_capture_key_action("right", false, false, false, false, false, false, false, true, true),
            CaptureKeyAction::AdjustCropMove(1, 0)
        );
        assert_eq!(
            decide_capture_key_action("right", false, true, false, false, false, false, false, true, true),
            CaptureKeyAction::AdjustCropShrink(1, 0)
        );
        assert_eq!(
            decide_capture_key_action("right", true, false, false, false, false, false, false, true, true),
            CaptureKeyAction::AdjustCropExpand(1, 0)
        );
        assert_eq!(
            decide_capture_key_action("w", false, false, true, false, false, false, false, true, true),
            CaptureKeyAction::PinWindowPip
        );
        assert_eq!(
            decide_capture_key_action("l", false, false, false, false, false, false, false, true, true),
            CaptureKeyAction::StartLongCapture
        );
    }
}
