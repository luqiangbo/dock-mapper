//! Pure Rust vector annotation model, snapshot undo/redo history, object hit-testing & editing,
//! color formatting, selection handle geometry, real-time mosaic/blur sampling,
//! and pixel-accurate export rasterizer for the GPUI screenshot overlay.

use dock_mapper_core::config::{
    AnnotationArrowType, AnnotationArrowhead, AnnotationFillStyle, AnnotationStrokeStyle,
    ColorCopyFormat, MosaicEffect,
};
use image::{Pixel, Rgba, RgbaImage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationTool {
    Select,
    Rect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Mosaic,
    StepNumber,
    Text,
    Eraser,
    Picker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberAppearance {
    Flat,
    Raised,
    Pixel,
}

impl NumberAppearance {
    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "raised" => Self::Raised,
            "pixel" => Self::Pixel,
            _ => Self::Flat,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Raised => "raised",
            Self::Pixel => "pixel",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberFormat {
    Numeric,
    Alpha,
    Roman,
}

impl NumberFormat {
    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "alpha" | "letter" | "abc" => Self::Alpha,
            "roman" => Self::Roman,
            _ => Self::Numeric,
        }
    }
}

pub fn format_step_number(num: u32, fmt: NumberFormat) -> String {
    match fmt {
        NumberFormat::Numeric => num.to_string(),
        NumberFormat::Alpha => {
            if num == 0 {
                return "A".into();
            }
            let mut n = num;
            let mut out = Vec::new();
            while n > 0 {
                let rem = ((n - 1) % 26) as u8;
                out.push((b'A' + rem) as char);
                n = (n - 1) / 26;
            }
            out.into_iter().rev().collect()
        }
        NumberFormat::Roman => {
            let mut n = num.clamp(1, 399);
            let table = [
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ];
            let mut s = String::new();
            for &(v, sym) in &table {
                while n >= v {
                    s.push_str(sym);
                    n -= v;
                }
            }
            s
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectRatioPreset {
    Free,
    Square1x1,
    Wide16x9,
    Classic4x3,
}

impl AspectRatioPreset {
    pub fn ratio(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Square1x1 => Some(1.0),
            Self::Wide16x9 => Some(16.0 / 9.0),
            Self::Classic4x3 => Some(4.0 / 3.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "自由",
            Self::Square1x1 => "1:1",
            Self::Wide16x9 => "16:9",
            Self::Classic4x3 => "4:3",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationShape {
    Rect {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        round: bool,
    },
    Ellipse {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Diamond {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Arrow {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        arrow_type: AnnotationArrowType,
        start_head: AnnotationArrowhead,
        end_head: AnnotationArrowhead,
    },
    Pen {
        points: Vec<(f32, f32)>,
    },
    Highlighter {
        points: Vec<(f32, f32)>,
    },
    Mosaic {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        effect: MosaicEffect,
        block: u32,
        blur_radius: u32,
    },
    StepNumber {
        x: f32,
        y: f32,
        number: u32,
        size: f32,
        appearance: NumberAppearance,
        format: NumberFormat,
        text_color: [u8; 4],
        outline: bool,
    },
    Text {
        x: f32,
        y: f32,
        content: String,
        font_size: f32,
        font_family: String,
        bold: bool,
        backdrop: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: u64,
    pub shape: AnnotationShape,
    pub color: [u8; 4],
    pub fill_color: [u8; 4],
    pub fill_style: AnnotationFillStyle,
    pub line_style: AnnotationStrokeStyle,
    pub stroke_width: f32,
    pub opacity: f32,
}

impl Annotation {
    pub fn new(id: u64, shape: AnnotationShape, color: [u8; 4], stroke_width: f32) -> Self {
        Self {
            id,
            shape,
            color,
            fill_color: color,
            fill_style: AnnotationFillStyle::None,
            line_style: AnnotationStrokeStyle::Solid,
            stroke_width,
            opacity: 1.0,
        }
    }

    pub fn tool_kind(&self) -> AnnotationTool {
        match self.shape {
            AnnotationShape::Rect { .. } => AnnotationTool::Rect,
            AnnotationShape::Ellipse { .. } => AnnotationTool::Ellipse,
            AnnotationShape::Diamond { .. } => AnnotationTool::Diamond,
            AnnotationShape::Line { .. } => AnnotationTool::Line,
            AnnotationShape::Arrow { .. } => AnnotationTool::Arrow,
            AnnotationShape::Pen { .. } => AnnotationTool::Pen,
            AnnotationShape::Highlighter { .. } => AnnotationTool::Highlighter,
            AnnotationShape::Mosaic { .. } => AnnotationTool::Mosaic,
            AnnotationShape::StepNumber { .. } => AnnotationTool::StepNumber,
            AnnotationShape::Text { .. } => AnnotationTool::Text,
        }
    }
}

/// Snapshot-based undo/redo history so pushing, moving, resizing, restyling, and erasing
/// are all cleanly undoable and redoable.
#[derive(Default, Clone, Debug)]
pub struct AnnotationStack {
    items: Vec<Annotation>,
    undo_snapshots: Vec<Vec<Annotation>>,
    redo_snapshots: Vec<Vec<Annotation>>,
    next_id: u64,
    revision: u64,
    edit_baseline: Option<crate::interaction::Interaction<Vec<Annotation>>>,
}

impl AnnotationStack {
    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        self.items.iter_mut().find(|a| a.id == id)
    }

    pub fn revision(&self) -> u64 { self.revision }

    pub fn checkpoint(&mut self) {
        if self.edit_baseline.is_some() { return; }
        self.revision=self.revision.wrapping_add(1);
        self.undo_snapshots.push(self.items.clone());
        if self.undo_snapshots.len() > 80 {
            self.undo_snapshots.remove(0);
        }
        self.redo_snapshots.clear();
    }

    /// Preview mutations share one baseline. Cancellation never consumes redo.
    pub fn begin_edit(&mut self) {
        if self.edit_baseline.is_none() {
            self.edit_baseline = Some(crate::interaction::Interaction::begin(&self.items));
        }
    }

    pub fn finish_edit(&mut self, commit: bool) -> bool {
        let Some(gesture) = self.edit_baseline.take() else {
            return false;
        };
        let outcome = gesture.finish(std::mem::take(&mut self.items), commit);
        self.items = outcome.value;
        if outcome.changed {
            self.revision=self.revision.wrapping_add(1);
        }
        if let Some(before) = outcome.undo {
            self.undo_snapshots.push(before);
            if self.undo_snapshots.len() > 80 {
                self.undo_snapshots.remove(0);
            }
            self.redo_snapshots.clear();
        }
        outcome.changed
    }

    pub fn preview_edit(&mut self, edit: impl FnOnce(&mut Vec<Annotation>) -> Result<(), String>) -> Result<bool, String> {
        let gesture = self.edit_baseline.as_ref().ok_or("标注拖动事务未开始")?;
        let draft = gesture.preview(edit)?;
        if draft == self.items { return Ok(false); }
        self.items = draft;
        self.revision = self.revision.wrapping_add(1);
        Ok(true)
    }
    pub fn push(&mut self, mut ann: Annotation) -> u64 {
        self.checkpoint();
        if ann.id == 0 {
            ann.id = self.alloc_id();
        } else {
            self.next_id = self.next_id.max(ann.id);
        }
        let id = ann.id;
        self.items.push(ann);
        id
    }

    pub fn remove_by_id(&mut self, id: u64, renumber: bool, start: u32) -> bool {
        let Some(pos) = self.items.iter().position(|a| a.id == id) else {
            return false;
        };
        self.checkpoint();
        let removed_is_step = matches!(self.items[pos].shape, AnnotationShape::StepNumber { .. });
        self.items.remove(pos);
        if removed_is_step && renumber {
            let mut next = start.max(1);
            for item in &mut self.items {
                if let AnnotationShape::StepNumber { number, .. } = &mut item.shape {
                    *number = next;
                    next += 1;
                }
            }
        }
        true
    }

    pub fn next_step_number(&self, start: u32) -> u32 {
        let mut max_val = start.saturating_sub(1);
        for item in &self.items {
            if let AnnotationShape::StepNumber { number, .. } = item.shape {
                max_val = max_val.max(number);
            }
        }
        max_val + 1
    }

    /// E3-03: Duplicate the selected annotations (preserving relative order), offsetting by `(dx, dy)`
    /// and committing a single undo checkpoint. Returns the newly allocated IDs.
    pub fn duplicate_ids(&mut self, ids: &[u64], dx: f32, dy: f32) -> Vec<u64> {
        let clones: Vec<Annotation> = self
            .items
            .iter()
            .filter(|a| ids.contains(&a.id))
            .cloned()
            .collect();
        if clones.is_empty() {
            return Vec::new();
        }
        self.checkpoint();
        let mut new_ids = Vec::with_capacity(clones.len());
        for mut c in clones {
            let nid = self.alloc_id();
            c.id = nid;
            translate_annotation(&mut c, dx, dy);
            new_ids.push(nid);
            self.items.push(c);
        }
        new_ids
    }

    /// E3-03: Move the selected annotations to the top of the z-order while preserving their relative order.
    pub fn reorder_to_front(&mut self, ids: &[u64]) -> bool {
        if ids.is_empty() || !self.items.iter().any(|a| ids.contains(&a.id)) {
            return false;
        }
        self.checkpoint();
        let mut keep = Vec::with_capacity(self.items.len());
        let mut moved = Vec::new();
        for item in self.items.drain(..) {
            if ids.contains(&item.id) {
                moved.push(item);
            } else {
                keep.push(item);
            }
        }
        keep.extend(moved);
        self.items = keep;
        true
    }

    /// E3-03: Move the selected annotations to the bottom of the z-order while preserving their relative order.
    pub fn reorder_to_back(&mut self, ids: &[u64]) -> bool {
        if ids.is_empty() || !self.items.iter().any(|a| ids.contains(&a.id)) {
            return false;
        }
        self.checkpoint();
        let mut moved = Vec::new();
        let mut keep = Vec::with_capacity(self.items.len());
        for item in self.items.drain(..) {
            if ids.contains(&item.id) {
                moved.push(item);
            } else {
                keep.push(item);
            }
        }
        moved.extend(keep);
        self.items = moved;
        true
    }

    /// E3-03: Remove multiple annotations in a single undo checkpoint.
    #[allow(dead_code)]
    pub fn remove_ids(&mut self, ids: &[u64], renumber: bool, start: u32) -> usize {
        let count = self.items.iter().filter(|a| ids.contains(&a.id)).count();
        if count == 0 {
            return 0;
        }
        self.checkpoint();
        let had_step = self
            .items
            .iter()
            .any(|a| ids.contains(&a.id) && matches!(a.shape, AnnotationShape::StepNumber { .. }));
        self.items.retain(|a| !ids.contains(&a.id));
        if renumber && had_step {
            let mut next = start.max(1);
            for item in &mut self.items {
                if let AnnotationShape::StepNumber { number, .. } = &mut item.shape {
                    *number = next;
                    next += 1;
                }
            }
        }
        count
    }

    pub fn undo(&mut self) -> bool {
        self.finish_edit(false);
        if let Some(prev) = self.undo_snapshots.pop() {
            self.revision=self.revision.wrapping_add(1);
            let cur = std::mem::replace(&mut self.items, prev);
            self.redo_snapshots.push(cur);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.finish_edit(false);
        if let Some(next) = self.redo_snapshots.pop() {
            self.revision=self.revision.wrapping_add(1);
            let cur = std::mem::replace(&mut self.items, next);
            self.undo_snapshots.push(cur);
            true
        } else {
            false
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_snapshots.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_snapshots.is_empty()
    }
}

/// Exact v1 quick stroke swatches.
pub const PALETTE_SWATCHES: [[u8; 4]; 8] = [
    [224, 49, 49, 255],   // #e03131 Red
    [240, 140, 0, 255],   // #f08c00 Orange
    [47, 158, 68, 255],   // #2f9e44 Green
    [25, 113, 194, 255],  // #1971c2 Blue
    [112, 72, 232, 255],  // #7048e8 Purple
    [194, 37, 92, 255],   // #c2255c Crimson
    [30, 30, 30, 255],    // #1e1e1e Dark
    [255, 255, 255, 255], // #ffffff White
];

/// Macaron palette for StepNumber cycling.
pub const MACARON_PALETTE: [[u8; 4]; 6] = [
    [244, 114, 182, 255], // Pink
    [52, 211, 153, 255],  // Mint
    [56, 189, 248, 255],  // Sky
    [167, 139, 250, 255], // Lavender
    [251, 191, 36, 255],  // Butter
    [251, 146, 60, 255],  // Peach
];

pub fn hex_to_rgba(hex: &str) -> Option<[u8; 4]> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8, 255])
}

pub fn rgba_to_hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub fn is_light_color(c: [u8; 4]) -> bool {
    (c[0] as u32 * 299 + c[1] as u32 * 587 + c[2] as u32 * 114) / 1000 > 180
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionHandle {
    Move,
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

/// Hit-tests the 8 resize handles and interior move region of a normalized selection rect `(l, t, r, b)`.
pub const MIN_SELECTION_SIZE: f32 = 8.0;

pub fn hit_test_selection_handle(
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    mx: f32,
    my: f32,
    radius: f32,
) -> Option<SelectionHandle> {
    hit_test_selection_handle_with_mode(l, t, r, b, mx, my, radius, false)
}

/// V4 S03: Unified handle hit-testing shared by drawing, pointer dispatch, and cursor feedback.
/// When `corners_only` is true (aspect ratio locked), only the 4 corner handles are active.
/// Picks the closest handle inside `radius` so small selections never jump unexpectedly.
pub fn hit_test_selection_handle_with_mode(
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    mx: f32,
    my: f32,
    radius: f32,
    corners_only: bool,
) -> Option<SelectionHandle> {
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let mut best: Option<(SelectionHandle, f32)> = None;
    let mut check = |handle: SelectionHandle, hx: f32, hy: f32| {
        let dx = mx - hx;
        let dy = my - hy;
        if dx.abs() <= radius && dy.abs() <= radius {
            let dist2 = dx * dx + dy * dy;
            if best.is_none_or(|(_, d)| dist2 < d) {
                best = Some((handle, dist2));
            }
        }
    };
    check(SelectionHandle::NW, l, t);
    check(SelectionHandle::NE, r, t);
    check(SelectionHandle::SW, l, b);
    check(SelectionHandle::SE, r, b);
    if !corners_only {
        check(SelectionHandle::N, cx, t);
        check(SelectionHandle::S, cx, b);
        check(SelectionHandle::W, l, cy);
        check(SelectionHandle::E, r, cy);
    }
    if let Some((h, _)) = best {
        return Some(h);
    }
    if mx > l && mx < r && my > t && my < b {
        return Some(SelectionHandle::Move);
    }
    None
}

/// Applies a pointer drag delta `(dx, dy)` to an initial normalized rect `(l, t, r, b)`,
/// fixing the opposite edge (no cross-edge flip) and enforcing `MIN_SELECTION_SIZE = 8.0`.
pub fn apply_selection_drag(
    handle: SelectionHandle,
    orig: (f32, f32, f32, f32),
    dx: f32,
    dy: f32,
    max_w: f32,
    max_h: f32,
) -> (f32, f32, f32, f32) {
    apply_selection_drag_constrained(handle, orig, dx, dy, max_w, max_h, None)
}

/// V4 S02/S03: Fixed-opposite-edge selection drag with optional aspect-ratio locking (`w / h`).
pub fn apply_selection_drag_constrained(
    handle: SelectionHandle,
    orig: (f32, f32, f32, f32),
    dx: f32,
    dy: f32,
    max_w: f32,
    max_h: f32,
    aspect_ratio: Option<f32>,
) -> (f32, f32, f32, f32) {
    let (mut l, mut t, mut r, mut b) = orig;
    let min_s = MIN_SELECTION_SIZE;
    if handle == SelectionHandle::Move {
        let w = r - l;
        let h = b - t;
        l = (l + dx).clamp(0.0, (max_w - w).max(0.0));
        t = (t + dy).clamp(0.0, (max_h - h).max(0.0));
        return (l, t, l + w, t + h);
    }

    if let Some(ratio) = aspect_ratio.filter(|&v| v > 0.05) {
        // Aspect-locked corner drag anchored strictly at the opposite corner
        let (ax, ay, sx, sy) = match handle {
            SelectionHandle::NW => (r, b, -1.0_f32, -1.0_f32),
            SelectionHandle::NE => (l, b, 1.0, -1.0),
            SelectionHandle::SE => (l, t, 1.0, 1.0),
            SelectionHandle::SW => (r, t, -1.0, 1.0),
            _ => return (l, t, r, b),
        };
        let avail_w = if sx > 0.0 { (max_w - ax).max(min_s) } else { ax.max(min_s) };
        let avail_h = if sy > 0.0 { (max_h - ay).max(min_s) } else { ay.max(min_s) };
        let raw_w = match handle {
            SelectionHandle::NW | SelectionHandle::SW => (r - (l + dx)).max(min_s),
            _ => ((r + dx) - l).max(min_s),
        };
        let raw_h = match handle {
            SelectionHandle::NW | SelectionHandle::NE => (b - (t + dy)).max(min_s),
            _ => ((b + dy) - t).max(min_s),
        };
        // Drive by the axis with larger proportional extent, then clamp both axes to screen
        let mut w = if raw_w / ratio >= raw_h {
            raw_w
        } else {
            raw_h * ratio
        };
        let max_by_w = avail_w;
        let max_by_h = avail_h * ratio;
        let min_by_h = min_s * ratio;
        let min_w = min_s.max(min_by_h);
        let max_w_allowed = max_by_w.min(max_by_h).max(min_w);
        w = w.clamp(min_w, max_w_allowed);
        let h = w / ratio;
        let nx = ax + sx * w;
        let ny = ay + sy * h;
        return (ax.min(nx), ay.min(ny), ax.max(nx), ay.max(ny));
    }

    // Free resize: strictly keep opposite edge fixed and clamp to >= MIN_SELECTION_SIZE (no flip!)
    match handle {
        SelectionHandle::NW => {
            l = (l + dx).clamp(0.0, (r - min_s).max(0.0));
            t = (t + dy).clamp(0.0, (b - min_s).max(0.0));
        }
        SelectionHandle::N => {
            t = (t + dy).clamp(0.0, (b - min_s).max(0.0));
        }
        SelectionHandle::NE => {
            r = (r + dx).clamp((l + min_s).min(max_w), max_w);
            t = (t + dy).clamp(0.0, (b - min_s).max(0.0));
        }
        SelectionHandle::E => {
            r = (r + dx).clamp((l + min_s).min(max_w), max_w);
        }
        SelectionHandle::SE => {
            r = (r + dx).clamp((l + min_s).min(max_w), max_w);
            b = (b + dy).clamp((t + min_s).min(max_h), max_h);
        }
        SelectionHandle::S => {
            b = (b + dy).clamp((t + min_s).min(max_h), max_h);
        }
        SelectionHandle::SW => {
            l = (l + dx).clamp(0.0, (r - min_s).max(0.0));
            b = (b + dy).clamp((t + min_s).min(max_h), max_h);
        }
        SelectionHandle::W => {
            l = (l + dx).clamp(0.0, (r - min_s).max(0.0));
        }
        SelectionHandle::Move => {}
    }
    (l, t, r, b)
}

/// V4 A05: Independent measured placement for primary and secondary floating toolbars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarPlacement {
    pub primary_pos: (f32, f32),
    pub secondary_pos: Option<(f32, f32)>,
}

/// V4 A05: Compute positions for primary and optional secondary toolbars using real measured sizes.
/// Constants follow v1: 12px gap to selection, 6px gap between primary & secondary, 8px screen margin.
/// When one side cannot fit both bars together, the secondary bar flips independently to the opposite side.
pub fn compute_toolbar_placement(
    sel: (f32, f32, f32, f32),
    screen_w: f32,
    screen_h: f32,
    primary_sz: (f32, f32),
    secondary_sz: Option<(f32, f32)>,
) -> ToolbarPlacement {
    const GAP_SEL: f32 = 12.0;
    const GAP_BARS: f32 = 6.0;
    const EDGE: f32 = 8.0;

    let (l, t, r, b) = sel;
    let cx = (l + r) * 0.5;
    let (pw, ph) = (primary_sz.0.max(120.0), primary_sz.1.max(32.0));
    let px_pos = (cx - pw * 0.5).clamp(EDGE, (screen_w - pw - EDGE).max(EDGE));

    let Some((sw_raw, sh_raw)) = secondary_sz else {
        let py_pos = if b + GAP_SEL + ph <= screen_h - EDGE {
            b + GAP_SEL
        } else if t - GAP_SEL - ph >= EDGE {
            t - GAP_SEL - ph
        } else {
            (screen_h - ph - EDGE).max(EDGE)
        };
        return ToolbarPlacement {
            primary_pos: (px_pos, py_pos),
            secondary_pos: None,
        };
    };

    let (sw, sh) = (sw_raw.max(80.0), sh_raw.max(30.0));
    let sx_pos = (cx - sw * 0.5).clamp(EDGE, (screen_w - sw - EDGE).max(EDGE));

    let both_below = b + GAP_SEL + ph + GAP_BARS + sh <= screen_h - EDGE;
    let both_above = t - GAP_SEL - ph - GAP_BARS - sh >= EDGE;
    let p_below = b + GAP_SEL + ph <= screen_h - EDGE;
    let p_above = t - GAP_SEL - ph >= EDGE;
    let s_below = b + GAP_SEL + sh <= screen_h - EDGE;
    let s_above = t - GAP_SEL - sh >= EDGE;

    let (py_pos, sy_pos) = if both_below {
        (b + GAP_SEL, b + GAP_SEL + ph + GAP_BARS)
    } else if both_above {
        (t - GAP_SEL - ph, t - GAP_SEL - ph - GAP_BARS - sh)
    } else if p_below && s_above {
        // Flip secondary independently to above selection
        (b + GAP_SEL, t - GAP_SEL - sh)
    } else if p_above && s_below {
        // Flip secondary independently to below selection
        (t - GAP_SEL - ph, b + GAP_SEL)
    } else {
        // Full-screen / ultra-tall selection fallback: dock safely inside bottom edge
        let py = (screen_h - ph - EDGE).max(EDGE);
        let sy = (py - GAP_BARS - sh).max(EDGE);
        (py, sy)
    };

    ToolbarPlacement {
        primary_pos: (px_pos, py_pos),
        secondary_pos: Some((sx_pos, sy_pos)),
    }
}

/// V4 S06: Parse custom aspect ratio strings such as `"3:2"`, `"21/9"`, or `"1.5"`.
pub fn parse_aspect_ratio_str(raw: &str) -> Option<f32> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if let Some((a, b)) = t.split_once(':').or_else(|| t.split_once('/')) {
        let w: f32 = a.trim().parse().ok()?;
        let h: f32 = b.trim().parse().ok()?;
        if w > 0.0 && h > 0.0 {
            let r = w / h;
            return (0.1..=10.0).contains(&r).then_some(r);
        }
        return None;
    }
    let v: f32 = t.parse().ok()?;
    (0.1..=10.0).contains(&v).then_some(v)
}

/// V4 S06: Apply explicit logical width/height anchored at the top-left corner `(l, t)`.
pub fn apply_explicit_selection_size(
    orig: (f32, f32, f32, f32),
    new_w: f32,
    new_h: f32,
    max_w: f32,
    max_h: f32,
) -> Result<(f32, f32, f32, f32), String> {
    if !new_w.is_finite() || !new_h.is_finite() || new_w < MIN_SELECTION_SIZE || new_h < MIN_SELECTION_SIZE {
        return Err(format!("宽高须不小于 {} 逻辑像素", MIN_SELECTION_SIZE as u32));
    }
    let (l, t, _, _) = orig;
    let r = l + new_w;
    let b = t + new_h;
    if r > max_w + 0.5 || b > max_h + 0.5 {
        return Err(format!(
            "超出屏幕边界（当前左上角最大可用 {}×{}）",
            (max_w - l).floor() as u32,
            (max_h - t).floor() as u32
        ));
    }
    Ok((l, t, r.min(max_w), b.min(max_h)))
}

/// Adjusts a selection rect `(l, t, r, b)` to fit an aspect ratio `ratio = w / h` while staying inside bounds.
pub fn fit_rect_to_aspect(
    rect: (f32, f32, f32, f32),
    ratio: f32,
    max_w: f32,
    max_h: f32,
) -> (f32, f32, f32, f32) {
    let (l, t, r, b) = rect;
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let cur_w = (r - l).max(16.0);
    let cur_h = (b - t).max(16.0);
    let mut w = cur_w;
    let mut h = (w / ratio).max(16.0);
    if h > cur_h * 1.4 || h > max_h {
        h = cur_h.min(max_h);
        w = (h * ratio).min(max_w);
        h = w / ratio;
    }
    if w > max_w {
        w = max_w;
        h = w / ratio;
    }
    let nl = (cx - w * 0.5).clamp(0.0, (max_w - w).max(0.0));
    let nt = (cy - h * 0.5).clamp(0.0, (max_h - h).max(0.0));
    (nl, nt, nl + w, nt + h)
}

/// Computes the axis-aligned bounding box `(l, t, r, b)` of any annotation in logical overlay coords.
pub fn annotation_bounds(ann: &Annotation) -> (f32, f32, f32, f32) {
    match &ann.shape {
        AnnotationShape::Rect { x0, y0, x1, y1, .. }
        | AnnotationShape::Ellipse { x0, y0, x1, y1 }
        | AnnotationShape::Diamond { x0, y0, x1, y1 }
        | AnnotationShape::Line { x0, y0, x1, y1 }
        | AnnotationShape::Arrow { x0, y0, x1, y1, .. }
        | AnnotationShape::Mosaic { x0, y0, x1, y1, .. } => {
            (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1))
        }
        AnnotationShape::Pen { points } | AnnotationShape::Highlighter { points } => {
            let mut l = f32::INFINITY;
            let mut t = f32::INFINITY;
            let mut r = f32::NEG_INFINITY;
            let mut b = f32::NEG_INFINITY;
            for &(x, y) in points {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x);
                b = b.max(y);
            }
            if !l.is_finite() {
                (0.0, 0.0, 0.0, 0.0)
            } else {
                (l, t, r, b)
            }
        }
        AnnotationShape::StepNumber { x, y, size, .. } => {
            let rad = (*size * 0.5).max(10.0);
            (x - rad, y - rad, x + rad, y + rad)
        }
        AnnotationShape::Text {
            x,
            y,
            content,
            font_size,
            ..
        } => {
            let lines: Vec<&str> = content.lines().collect();
            let line_count = lines.len().max(1) as f32;
            let max_units = lines
                .iter()
                .map(|line| {
                    line.chars()
                        .map(|c| if c.is_ascii() { 0.62_f32 } else { 1.05_f32 })
                        .sum::<f32>()
                })
                .fold(2.0_f32, f32::max);
            let w = (max_units * *font_size + 12.0).max(28.0);
            let h = (line_count * *font_size * 1.32 + 8.0).max(*font_size + 8.0);
            (*x, *y, *x + w, *y + h)
        }
    }
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-4 {
        return ((px - ax).powi(2) + (py - ay).powi(2)).sqrt();
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
    let qx = ax + t * dx;
    let qy = ay + t * dy;
    ((px - qx).powi(2) + (py - qy).powi(2)).sqrt()
}

/// Computes polyline vertices for an arrow in logical coordinates (shared by live canvas & export).
pub fn arrow_polyline(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    arrow_type: AnnotationArrowType,
) -> Vec<(f32, f32)> {
    match arrow_type {
        AnnotationArrowType::Elbow => {
            let mx = (x0 + x1) * 0.5;
            vec![(x0, y0), (mx, y0), (mx, y1), (x1, y1)]
        }
        AnnotationArrowType::Round => {
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            // Gentle perpendicular arc control point
            let bend = (len * 0.18).clamp(12.0, 64.0);
            let cx = (x0 + x1) * 0.5 - (dy / len) * bend;
            let cy = (y0 + y1) * 0.5 + (dx / len) * bend;
            let steps = 20;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let omt = 1.0 - t;
                let px = omt * omt * x0 + 2.0 * omt * t * cx + t * t * x1;
                let py = omt * omt * y0 + 2.0 * omt * t * cy + t * t * y1;
                pts.push((px, py));
            }
            pts
        }
        _ => vec![(x0, y0), (x1, y1)],
    }
}

/// Hit-tests annotations from top-most to bottom-most and returns the matched annotation's `id`.
pub fn hit_test_annotation(items: &[Annotation], mx: f32, my: f32, tol: f32) -> Option<u64> {
    for ann in items.iter().rev() {
        let hit_tol = (tol + ann.stroke_width * 0.5).max(8.0);
        let hit = match &ann.shape {
            AnnotationShape::Rect { x0, y0, x1, y1, .. } => {
                let (l, t, r, b) = (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1));
                if ann.fill_style != AnnotationFillStyle::None {
                    mx >= l - hit_tol && mx <= r + hit_tol && my >= t - hit_tol && my <= b + hit_tol
                } else {
                    let near_h = (mx >= l - hit_tol && mx <= r + hit_tol)
                        && ((my - t).abs() <= hit_tol || (my - b).abs() <= hit_tol);
                    let near_v = (my >= t - hit_tol && my <= b + hit_tol)
                        && ((mx - l).abs() <= hit_tol || (mx - r).abs() <= hit_tol);
                    near_h || near_v
                }
            }
            AnnotationShape::Ellipse { x0, y0, x1, y1 } => {
                let cx = (*x0 + *x1) * 0.5;
                let cy = (*y0 + *y1) * 0.5;
                let rx = ((*x1 - *x0).abs() * 0.5).max(1.0);
                let ry = ((*y1 - *y0).abs() * 0.5).max(1.0);
                let nx = (mx - cx) / rx;
                let ny = (my - cy) / ry;
                let d = (nx * nx + ny * ny).sqrt();
                if ann.fill_style != AnnotationFillStyle::None {
                    d <= 1.0 + hit_tol / rx.min(ry)
                } else {
                    let band = hit_tol / rx.min(ry);
                    (d - 1.0).abs() <= band
                }
            }
            AnnotationShape::Diamond { x0, y0, x1, y1 } => {
                let cx = (*x0 + *x1) * 0.5;
                let cy = (*y0 + *y1) * 0.5;
                let rx = ((*x1 - *x0).abs() * 0.5).max(1.0);
                let ry = ((*y1 - *y0).abs() * 0.5).max(1.0);
                let d = (mx - cx).abs() / rx + (my - cy).abs() / ry;
                if ann.fill_style != AnnotationFillStyle::None {
                    d <= 1.0 + hit_tol / rx.min(ry)
                } else {
                    let band = hit_tol / rx.min(ry);
                    (d - 1.0).abs() <= band
                }
            }
            AnnotationShape::Line { x0, y0, x1, y1 } => {
                dist_to_segment(mx, my, *x0, *y0, *x1, *y1) <= hit_tol
            }
            AnnotationShape::Arrow {
                x0,
                y0,
                x1,
                y1,
                arrow_type,
                ..
            } => {
                let pts = arrow_polyline(*x0, *y0, *x1, *y1, *arrow_type);
                pts.windows(2)
                    .any(|w| dist_to_segment(mx, my, w[0].0, w[0].1, w[1].0, w[1].1) <= hit_tol)
            }
            AnnotationShape::Pen { points } => points
                .windows(2)
                .any(|w| dist_to_segment(mx, my, w[0].0, w[0].1, w[1].0, w[1].1) <= hit_tol),
            AnnotationShape::Highlighter { points } => {
                let hl_tol = (ann.stroke_width * 0.6).max(12.0);
                points
                    .windows(2)
                    .any(|w| dist_to_segment(mx, my, w[0].0, w[0].1, w[1].0, w[1].1) <= hl_tol)
            }
            AnnotationShape::Mosaic { x0, y0, x1, y1, .. } => {
                let (l, t, r, b) = (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1));
                mx >= l && mx <= r && my >= t && my <= b
            }
            AnnotationShape::StepNumber { x, y, size, .. } => {
                let rad = (*size * 0.5).max(10.0) + 4.0;
                (mx - *x).powi(2) + (my - *y).powi(2) <= rad * rad
            }
            AnnotationShape::Text { .. } => {
                let (l, t, r, b) = annotation_bounds(ann);
                mx >= l - 4.0 && mx <= r + 4.0 && my >= t - 4.0 && my <= b + 4.0
            }
        };
        if hit {
            return Some(ann.id);
        }
    }
    None
}

pub fn translate_annotation(ann: &mut Annotation, dx: f32, dy: f32) {
    match &mut ann.shape {
        AnnotationShape::Rect { x0, y0, x1, y1, .. }
        | AnnotationShape::Ellipse { x0, y0, x1, y1 }
        | AnnotationShape::Diamond { x0, y0, x1, y1 }
        | AnnotationShape::Line { x0, y0, x1, y1 }
        | AnnotationShape::Arrow { x0, y0, x1, y1, .. }
        | AnnotationShape::Mosaic { x0, y0, x1, y1, .. } => {
            *x0 += dx;
            *y0 += dy;
            *x1 += dx;
            *y1 += dy;
        }
        AnnotationShape::Pen { points } | AnnotationShape::Highlighter { points } => {
            for pt in points.iter_mut() {
                pt.0 += dx;
                pt.1 += dy;
            }
        }
        AnnotationShape::StepNumber { x, y, .. } | AnnotationShape::Text { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
    }
}

pub fn resize_annotation_from_snapshot(
    ann: &mut Annotation,
    orig: &Annotation,
    handle: SelectionHandle,
    dx: f32,
    dy: f32,
) {
    if handle == SelectionHandle::Move {
        *ann = orig.clone();
        translate_annotation(ann, dx, dy);
        return;
    }
    let ob = annotation_bounds(orig);
    let nb = apply_selection_drag(handle, ob, dx, dy, 16384.0, 16384.0);
    let ow = (ob.2 - ob.0).max(1.0);
    let oh = (ob.3 - ob.1).max(1.0);
    let nw = (nb.2 - nb.0).max(4.0);
    let nh = (nb.3 - nb.1).max(4.0);
    let map_pt = |px: f32, py: f32| -> (f32, f32) {
        (nb.0 + ((px - ob.0) / ow) * nw, nb.1 + ((py - ob.1) / oh) * nh)
    };
    *ann = orig.clone();
    match &mut ann.shape {
        AnnotationShape::Rect { x0, y0, x1, y1, .. }
        | AnnotationShape::Ellipse { x0, y0, x1, y1 }
        | AnnotationShape::Diamond { x0, y0, x1, y1 }
        | AnnotationShape::Mosaic { x0, y0, x1, y1, .. } => {
            *x0 = nb.0;
            *y0 = nb.1;
            *x1 = nb.2;
            *y1 = nb.3;
        }
        AnnotationShape::Line { x0, y0, x1, y1 }
        | AnnotationShape::Arrow { x0, y0, x1, y1, .. } => {
            let (nx0, ny0) = map_pt(*x0, *y0);
            let (nx1, ny1) = map_pt(*x1, *y1);
            *x0 = nx0;
            *y0 = ny0;
            *x1 = nx1;
            *y1 = ny1;
        }
        AnnotationShape::Pen { points } | AnnotationShape::Highlighter { points } => {
            for pt in points.iter_mut() {
                *pt = map_pt(pt.0, pt.1);
            }
        }
        AnnotationShape::StepNumber { x, y, size, .. } => {
            *x = (nb.0 + nb.2) * 0.5;
            *y = (nb.1 + nb.3) * 0.5;
            *size = nw.max(nh).clamp(18.0, 64.0);
        }
        AnnotationShape::Text {
            x, y, font_size, ..
        } => {
            let scale_f = (nh / oh).clamp(0.4, 4.0);
            *x = nb.0;
            *y = nb.1;
            *font_size = (*font_size * scale_f).clamp(12.0, 72.0);
        }
    }
}

/// Computes WYSIWYG mosaic/blur preview cells `(x, y, w, h, rgba)` in logical overlay coords
/// directly from the live captured BGRA desktop buffer.
pub fn sample_mosaic_preview_cells(
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    scale: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    effect: MosaicEffect,
    block: u32,
    blur_radius: u32,
) -> Vec<(f32, f32, f32, f32, [u8; 4])> {
    let l = x0.min(x1).max(0.0);
    let t = y0.min(y1).max(0.0);
    let r = x0.max(x1);
    let b = y0.max(y1);
    let rw = r - l;
    let rh = b - t;
    if rw < 2.0 || rh < 2.0 || img_w == 0 || img_h == 0 {
        return Vec::new();
    }
    let raw_step = match effect {
        MosaicEffect::Blur => (blur_radius as f32 * 0.65).clamp(5.0, 20.0),
        _ => (block as f32).clamp(6.0, 32.0),
    };
    // Cap total preview quads to keep GPUI 60fps silky-smooth even on 4K selections
    let min_step = ((rw * rh) / 900.0).sqrt().max(raw_step);
    let step = min_step.max(6.0);
    let stride = img_w as usize;
    let mut out = Vec::new();
    let mut y = t;
    let mut row_i = 0_u32;
    while y < b {
        let ch = (b - y).min(step);
        let mut x = l;
        let mut col_i = 0_u32;
        while x < r {
            let cw = (r - x).min(step);
            let mut sx_l = x + cw * 0.5;
            let mut sy_l = y + ch * 0.5;
            if effect == MosaicEffect::RandomPixelate {
                let h = hash_u32(row_i.wrapping_mul(73856093) ^ col_i.wrapping_mul(19349663));
                let jx = ((h & 0xff) as f32 / 255.0 - 0.5) * step * 1.4;
                let jy = (((h >> 8) & 0xff) as f32 / 255.0 - 0.5) * step * 1.4;
                sx_l = (sx_l + jx).clamp(l, r);
                sy_l = (sy_l + jy).clamp(t, b);
            }
            let px = (sx_l * scale).round().clamp(0.0, (img_w - 1) as f32) as usize;
            let py = (sy_l * scale).round().clamp(0.0, (img_h - 1) as f32) as usize;
            let color = if effect == MosaicEffect::Blur {
                // 5-tap cross sample for smooth blur preview feel
                let rad = ((blur_radius as f32 * scale * 0.4) as isize).max(2);
                let mut sum = [0_u32; 3];
                let mut cnt = 0_u32;
                for (ox, oy) in [(0, 0), (-rad, 0), (rad, 0), (0, -rad), (0, rad)] {
                    let nx = (px as isize + ox).clamp(0, img_w as isize - 1) as usize;
                    let ny = (py as isize + oy).clamp(0, img_h as isize - 1) as usize;
                    let off = (ny * stride + nx) * 4;
                    if off + 3 < bgra.len() {
                        sum[0] += u32::from(bgra[off + 2]);
                        sum[1] += u32::from(bgra[off + 1]);
                        sum[2] += u32::from(bgra[off]);
                        cnt += 1;
                    }
                }
                if cnt > 0 {
                    [(sum[0] / cnt) as u8, (sum[1] / cnt) as u8, (sum[2] / cnt) as u8, 255]
                } else {
                    [128, 128, 128, 255]
                }
            } else {
                let off = (py * stride + px) * 4;
                if off + 3 < bgra.len() {
                    [bgra[off + 2], bgra[off + 1], bgra[off], 255]
                } else {
                    [128, 128, 128, 255]
                }
            };
            out.push((x, y, cw, ch, color));
            x += step;
            col_i += 1;
        }
        y += step;
        row_i += 1;
    }
    out
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}

pub fn format_pixel_color(r: u8, g: u8, b: u8, format: ColorCopyFormat) -> String {
    match format {
        ColorCopyFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        ColorCopyFormat::Rgb => format!("rgb({r}, {g}, {b})"),
        ColorCopyFormat::Css => format!("rgb({r} {g} {b})"),
        ColorCopyFormat::Hsl => {
            let rf = r as f32 / 255.0;
            let gf = g as f32 / 255.0;
            let bf = b as f32 / 255.0;
            let max = rf.max(gf).max(bf);
            let min = rf.min(gf).min(bf);
            let l = (max + min) * 0.5;
            let d = max - min;
            let (h, s) = if d.abs() < f32::EPSILON {
                (0.0, 0.0)
            } else {
                let s = d / (1.0 - (2.0 * l - 1.0).abs());
                let h = if (max - rf).abs() < f32::EPSILON {
                    60.0 * (((gf - bf) / d) % 6.0)
                } else if (max - gf).abs() < f32::EPSILON {
                    60.0 * (((bf - rf) / d) + 2.0)
                } else {
                    60.0 * (((rf - gf) / d) + 4.0)
                };
                ((h + 360.0) % 360.0, s)
            };
            format!(
                "hsl({:.0}, {:.0}%, {:.0}%)",
                h.round(),
                (s * 100.0).round(),
                (l * 100.0).round()
            )
        }
        ColorCopyFormat::Hsv => {
            let rf = r as f32 / 255.0;
            let gf = g as f32 / 255.0;
            let bf = b as f32 / 255.0;
            let max = rf.max(gf).max(bf);
            let min = rf.min(gf).min(bf);
            let d = max - min;
            let s = if max > 0.0 { d / max } else { 0.0 };
            let h = if d.abs() < f32::EPSILON {
                0.0
            } else if (max - rf).abs() < f32::EPSILON {
                60.0 * (((gf - bf) / d) % 6.0)
            } else if (max - gf).abs() < f32::EPSILON {
                60.0 * (((bf - rf) / d) + 2.0)
            } else {
                60.0 * (((rf - gf) / d) + 4.0)
            };
            format!(
                "hsv({:.0}, {:.0}%, {:.0}%)",
                ((h + 360.0) % 360.0).round(),
                (s * 100.0).round(),
                (max * 100.0).round()
            )
        }
    }
}

/// Translated OCR block positioned relative to the selection crop (in physical crop pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct TranslatedOverlayBlock {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub original: String,
    pub translated: String,
    pub bg_color: [u8; 4],
    pub fg_color: [u8; 4],
}

/// Renders in-place translated blocks directly onto a cropped physical `RgbaImage`.
pub fn rasterize_translated_blocks_onto_crop(
    img: &mut RgbaImage,
    blocks: &[TranslatedOverlayBlock],
) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for blk in blocks {
        let x0 = (blk.x.floor() as i32 - 2).clamp(0, w);
        let y0 = (blk.y.floor() as i32 - 2).clamp(0, h);
        let x1 = ((blk.x + blk.width).ceil() as i32 + 2).clamp(0, w);
        let y1 = ((blk.y + blk.height).ceil() as i32 + 2).clamp(0, h);
        let bg = Rgba(blk.bg_color);
        for py in y0..y1 {
            for px in x0..x1 {
                blend_safe(img, px, py, bg);
            }
        }
        let font_px = (blk.height * 0.72).clamp(11.0, 36.0);
        rasterize_unicode_text(
            img,
            x0 + 2,
            y0 + 1,
            &blk.translated,
            font_px,
            "Microsoft YaHei UI",
            false,
            blk.fg_color,
            false,
            None,
        );
    }
}

fn color_with_opacity(c: [u8; 4], opacity: f32) -> Rgba<u8> {
    let a = ((c[3] as f32) * opacity.clamp(0.05, 1.0)).round() as u8;
    Rgba([c[0], c[1], c[2], a])
}

/// Renders all committed annotations (in logical overlay coords) onto a cropped
/// physical `RgbaImage` whose top-left corresponds to `(crop_x, crop_y)` in physical pixels.
pub fn rasterize_annotations_onto_crop(
    img: &mut RgbaImage,
    annotations: &[Annotation],
    crop_x: i32,
    crop_y: i32,
    scale: f32,
) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let to_px = |lx: f32, ly: f32| -> (f32, f32) {
        (lx * scale - crop_x as f32, ly * scale - crop_y as f32)
    };

    for ann in annotations {
        let color = color_with_opacity(ann.color, ann.opacity);
        let blend = color.0[3] < 255;
        let thick = (ann.stroke_width * scale).max(1.0).round() as i32;
        let fill_col = color_with_opacity(
            [ann.fill_color[0], ann.fill_color[1], ann.fill_color[2], 72],
            ann.opacity,
        );

        match &ann.shape {
            AnnotationShape::Rect {
                x0,
                y0,
                x1,
                y1,
                round,
            } => {
                let (ax, ay) = to_px(x0.min(*x1), y0.min(*y1));
                let (bx, by) = to_px(x0.max(*x1), y0.max(*y1));
                if ann.fill_style != AnnotationFillStyle::None {
                    fill_rect_blend(img, ax as i32, ay as i32, bx as i32, by as i32, fill_col);
                }
                if *round {
                    let rad = ((bx - ax).min(by - ay) * 0.15).clamp(4.0, 24.0 * scale);
                    let pts = rounded_rect_polyline(ax, ay, bx, by, rad);
                    draw_styled_polyline(img, &pts, thick, color, ann.line_style, scale, blend);
                } else {
                    let pts = [(ax, ay), (bx, ay), (bx, by), (ax, by), (ax, ay)];
                    draw_styled_polyline(img, &pts, thick, color, ann.line_style, scale, blend);
                }
            }
            AnnotationShape::Ellipse { x0, y0, x1, y1 } => {
                let (ax, ay) = to_px(x0.min(*x1), y0.min(*y1));
                let (bx, by) = to_px(x0.max(*x1), y0.max(*y1));
                if ann.fill_style != AnnotationFillStyle::None {
                    fill_ellipse_blend(img, ax, ay, bx, by, fill_col);
                }
                let pts = ellipse_polyline(ax, ay, bx, by);
                draw_styled_polyline(img, &pts, thick, color, ann.line_style, scale, blend);
            }
            AnnotationShape::Diamond { x0, y0, x1, y1 } => {
                let (ax, ay) = to_px(x0.min(*x1), y0.min(*y1));
                let (bx, by) = to_px(x0.max(*x1), y0.max(*y1));
                let cx = (ax + bx) * 0.5;
                let cy = (ay + by) * 0.5;
                if ann.fill_style != AnnotationFillStyle::None {
                    fill_diamond_blend(img, ax, ay, bx, by, fill_col);
                }
                let pts = [(cx, ay), (bx, cy), (cx, by), (ax, cy), (cx, ay)];
                draw_styled_polyline(img, &pts, thick, color, ann.line_style, scale, blend);
            }
            AnnotationShape::Line { x0, y0, x1, y1 } => {
                let (ax, ay) = to_px(*x0, *y0);
                let (bx, by) = to_px(*x1, *y1);
                draw_styled_polyline(
                    img,
                    &[(ax, ay), (bx, by)],
                    thick,
                    color,
                    ann.line_style,
                    scale,
                    blend,
                );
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
                let poly_logical = arrow_polyline(*x0, *y0, *x1, *y1, *arrow_type);
                let pts: Vec<(f32, f32)> =
                    poly_logical.into_iter().map(|(x, y)| to_px(x, y)).collect();
                draw_styled_polyline(img, &pts, thick, color, ann.line_style, scale, blend);
                if pts.len() >= 2 {
                    let n = pts.len();
                    draw_arrowhead(
                        img,
                        pts[n - 2],
                        pts[n - 1],
                        *end_head,
                        thick,
                        scale,
                        color,
                        blend,
                    );
                    draw_arrowhead(img, pts[1], pts[0], *start_head, thick, scale, color, blend);
                }
            }
            AnnotationShape::Pen { points } => {
                for pair in points.windows(2) {
                    let (ax, ay) = to_px(pair[0].0, pair[0].1);
                    let (bx, by) = to_px(pair[1].0, pair[1].1);
                    draw_thick_segment(img, ax, ay, bx, by, thick, color, blend);
                }
            }
            AnnotationShape::Highlighter { points } => {
                let alpha = (ann.opacity * 255.0).clamp(24.0, 220.0).round() as u8;
                let hl_color = Rgba([ann.color[0], ann.color[1], ann.color[2], alpha]);
                let hl_thick = (ann.stroke_width * scale).round().max(12.0) as i32;
                let mut touched = vec![false; (img.width() * img.height()) as usize];
                for pair in points.windows(2) {
                    let (ax, ay) = to_px(pair[0].0, pair[0].1);
                    let (bx, by) = to_px(pair[1].0, pair[1].1);
                    draw_highlighter_segment(img, &mut touched, ax, ay, bx, by, hl_thick, hl_color);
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
                let (ax, ay) = to_px(x0.min(*x1), y0.min(*y1));
                let (bx, by) = to_px(x0.max(*x1), y0.max(*y1));
                let lx = (ax as i32).clamp(0, w);
                let ly = (ay as i32).clamp(0, h);
                let rx = (bx as i32).clamp(0, w);
                let ry = (by as i32).clamp(0, h);
                match effect {
                    MosaicEffect::Blur => {
                        let rad = ((*blur_radius as f32) * scale * 0.55).round().clamp(2.0, 28.0) as i32;
                        apply_box_blur_region(img, lx, ly, rx, ry, rad);
                    }
                    MosaicEffect::RandomPixelate => {
                        let step = ((*block as f32) * scale).round().max(6.0) as i32;
                        apply_random_pixelate_region(img, lx, ly, rx, ry, step);
                    }
                    _ => {
                        let step = ((*block as f32) * scale).round().max(6.0) as i32;
                        apply_pixelate_region(img, lx, ly, rx, ry, step);
                    }
                }
            }
            AnnotationShape::StepNumber {
                x,
                y,
                number,
                size,
                appearance,
                format,
                text_color,
                outline,
            } => {
                let (cx, cy) = to_px(*x, *y);
                let rad = (*size * 0.5 * scale).round().max(10.0) as i32;
                let cxi = cx.round() as i32;
                let cyi = cy.round() as i32;
                match appearance {
                    NumberAppearance::Raised => {
                        draw_filled_circle(
                            img,
                            cxi,
                            cyi + (2.5 * scale).round() as i32,
                            rad,
                            Rgba([0, 0, 0, 90]),
                            true,
                        );
                        if *outline {
                            draw_filled_circle(
                                img,
                                cxi,
                                cyi,
                                rad + (1.5 * scale).round().max(1.0) as i32,
                                Rgba([255, 255, 255, 255]),
                                false,
                            );
                        }
                        draw_filled_circle(img, cxi, cyi, rad, color, blend);
                    }
                    NumberAppearance::Pixel => {
                        let l = cxi - rad;
                        let t = cyi - rad;
                        let r = cxi + rad;
                        let b = cyi + rad;
                        if *outline {
                            fill_rect_blend(img, l - 2, t - 2, r + 2, b + 2, Rgba([255, 255, 255, 255]));
                        }
                        fill_rect_blend(img, l, t, r, b, color);
                    }
                    NumberAppearance::Flat => {
                        if *outline {
                            draw_filled_circle(
                                img,
                                cxi,
                                cyi,
                                rad + (1.5 * scale).round().max(1.0) as i32,
                                Rgba([255, 255, 255, 255]),
                                false,
                            );
                        }
                        draw_filled_circle(img, cxi, cyi, rad, color, blend);
                    }
                }
                let label = format_step_number(*number, *format);
                let shrink = if label.len() >= 3 {
                    0.52
                } else if label.len() == 2 {
                    0.66
                } else {
                    0.78
                };
                let font_px = (*size * scale * shrink * 0.72).max(10.0);
                rasterize_centered_text(img, cxi, cyi, &label, font_px, *text_color);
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
                let (px, py) = to_px(*x, *y);
                rasterize_unicode_text(
                    img,
                    px.round() as i32,
                    py.round() as i32,
                    content,
                    (*font_size * scale).max(12.0),
                    font_family,
                    *bold,
                    [ann.color[0], ann.color[1], ann.color[2], color.0[3]],
                    *backdrop,
                    Some(annotation_text_padding(scale, *backdrop)),
                );
            }
        }
    }
}

/// Output decoration parameters mapped directly from `CaptureExperience` (`radius`, `border`, `shadow`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputDecoration {
    pub radius: u32,
    pub border: u32,
    pub shadow: u32,
}

/// Applies rounded corners (smooth alpha), optional border, and soft drop shadow to an exported
/// screenshot so Copy / Save / Pin / History all share one unified output pipeline (C03).
pub fn decorate_output_rgba(src: RgbaImage, dec: OutputDecoration, scale: f32) -> RgbaImage {
    if dec.radius == 0 && dec.border == 0 && dec.shadow == 0 {
        return src;
    }
    let w = src.width() as i32;
    let h = src.height() as i32;
    if w == 0 || h == 0 {
        return src;
    }
    let rad = ((dec.radius as f32) * scale).clamp(0.0, (w.min(h) as f32) * 0.5);
    let border_w = ((dec.border as f32) * scale).round().clamp(0.0, 24.0) as i32;
    let shadow_r = ((dec.shadow as f32) * scale).round().clamp(0.0, 64.0) as i32;
    let pad = if shadow_r > 0 { shadow_r + (shadow_r / 3).max(4) } else { 0 };
    let offset_y = if shadow_r > 0 { (shadow_r / 4).max(2) } else { 0 };

    let out_w = (w + pad * 2) as u32;
    let out_h = (h + pad * 2) as u32;
    let mut out = RgbaImage::from_pixel(out_w, out_h, Rgba([0, 0, 0, 0]));

    let signed_rounded_dist = |px: f32, py: f32, rw: f32, rh: f32, r: f32| -> f32 {
        let hw = rw * 0.5;
        let hh = rh * 0.5;
        let qx = (px - hw).abs() - (hw - r);
        let qy = (py - hh).abs() - (hh - r);
        let out_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let in_d = qx.max(qy).min(0.0);
        out_d + in_d - r
    };

    // 1. Soft drop shadow underneath the rounded card
    if shadow_r > 0 {
        let sr = shadow_r as f32;
        for oy in 0..(out_h as i32) {
            for ox in 0..(out_w as i32) {
                let lx = (ox - pad) as f32 + 0.5;
                let ly = (oy - pad - offset_y) as f32 + 0.5;
                let d = signed_rounded_dist(lx, ly, w as f32, h as f32, rad);
                if d < sr {
                    let norm = (d.max(0.0) / sr).clamp(0.0, 1.0);
                    let falloff = (1.0 - norm).powi(2);
                    let alpha = (falloff * 96.0).round() as u8;
                    if alpha > 0 {
                        out.put_pixel(ox as u32, oy as u32, Rgba([10, 15, 28, alpha]));
                    }
                }
            }
        }
    }

    // 2. Rounded-corner masked foreground image + optional crisp border
    let bw_f = border_w as f32;
    let border_col = [148_u8, 163, 184, 215];
    for sy in 0..h {
        for sx in 0..w {
            let d = signed_rounded_dist(sx as f32 + 0.5, sy as f32 + 0.5, w as f32, h as f32, rad);
            if d >= 0.5 {
                continue;
            }
            let cov = (0.5 - d).clamp(0.0, 1.0);
            let mut p = src.get_pixel(sx as u32, sy as u32).0;
            if border_w > 0 && d > -bw_f {
                let ba = border_col[3] as u32;
                let inv = 255 - ba;
                p[0] = ((border_col[0] as u32 * ba + p[0] as u32 * inv) / 255) as u8;
                p[1] = ((border_col[1] as u32 * ba + p[1] as u32 * inv) / 255) as u8;
                p[2] = ((border_col[2] as u32 * ba + p[2] as u32 * inv) / 255) as u8;
            }
            let a = ((p[3] as f32) * cov).round() as u8;
            if a == 0 {
                continue;
            }
            let dx = (sx + pad) as u32;
            let dy = (sy + pad) as u32;
            let dst = out.get_pixel(dx, dy).0;
            let sa = a as f32 / 255.0;
            let da = dst[3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a > 0.001 {
                let blend_ch = |sc: u8, dc: u8| -> u8 {
                    (((sc as f32 * sa) + (dc as f32 * da * (1.0 - sa))) / out_a)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                out.put_pixel(
                    dx,
                    dy,
                    Rgba([
                        blend_ch(p[0], dst[0]),
                        blend_ch(p[1], dst[1]),
                        blend_ch(p[2], dst[2]),
                        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    out
}

/// Formats OCR text blocks into clean Markdown paragraphs/lists (C04).
pub fn format_ocr_as_markdown(
    blocks: &[dock_mapper_core::ocr::OcrTextBlock],
    fallback_text: &str,
) -> String {
    if blocks.is_empty() {
        return fallback_text.trim().to_string();
    }
    let mut sorted: Vec<&dock_mapper_core::ocr::OcrTextBlock> = blocks
        .iter()
        .filter(|b| !b.text.trim().is_empty())
        .collect();
    if sorted.is_empty() {
        return fallback_text.trim().to_string();
    }
    sorted.sort_by(|a, b| {
        a.y.partial_cmp(&b.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut out = String::new();
    let mut prev_bottom: Option<f32> = None;
    let mut prev_h = 16.0_f32;
    for blk in sorted {
        let raw = blk.text.trim();
        let line = if let Some(rest) = raw.strip_prefix('•').or_else(|| raw.strip_prefix('·')) {
            format!("- {}", rest.trim())
        } else {
            raw.to_string()
        };
        if let Some(pb) = prev_bottom {
            let gap = blk.y - pb;
            if gap > prev_h * 0.9 {
                out.push_str("\n\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str(&line);
        prev_bottom = Some(blk.y + blk.height);
        prev_h = blk.height.max(12.0);
    }
    out
}

pub fn rounded_rect_polyline(ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> Vec<(f32, f32)> {
    let mut pts = Vec::new();
    let corners = [
        (bx - r, ay + r, -std::f32::consts::FRAC_PI_2, 0.0),
        (bx - r, by - r, 0.0, std::f32::consts::FRAC_PI_2),
        (ax + r, by - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (ax + r, ay + r, std::f32::consts::PI, std::f32::consts::PI * 1.5),
    ];
    for (cx, cy, a0, a1) in corners {
        for i in 0..=6 {
            let a = a0 + (a1 - a0) * (i as f32 / 6.0);
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

fn ellipse_polyline(ax: f32, ay: f32, bx: f32, by: f32) -> Vec<(f32, f32)> {
    let cx = (ax + bx) * 0.5;
    let cy = (ay + by) * 0.5;
    let rx = ((bx - ax) * 0.5).max(1.0);
    let ry = ((by - ay) * 0.5).max(1.0);
    let steps = ((rx + ry) * 1.2).clamp(48.0, 180.0) as usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
        pts.push((cx + rx * a.cos(), cy + ry * a.sin()));
    }
    pts
}

fn draw_styled_polyline(
    img: &mut RgbaImage,
    pts: &[(f32, f32)],
    thick: i32,
    color: Rgba<u8>,
    style: AnnotationStrokeStyle,
    scale: f32,
    blend: bool,
) {
    let (dash_on, dash_off) = match style {
        AnnotationStrokeStyle::Dashed => (10.0 * scale + thick as f32, 6.0 * scale + thick as f32 * 0.6),
        AnnotationStrokeStyle::Dotted => ((thick as f32).max(2.0), 5.0 * scale + thick as f32),
        _ => (0.0, 0.0),
    };
    if dash_on <= 0.0 {
        if pts.len() >= 2 {
            let mut path = crate::geometry::BezPath::new();
            path.move_to((pts[0].0 as f64, pts[0].1 as f64));
            for point in &pts[1..] { path.line_to((point.0 as f64, point.1 as f64)); }
            let outline = crate::pathops::stroke_outline(&path, &crate::document::StrokeProps {
                weight: (thick.max(1)) as f64,
                cap_start: crate::document::StrokeCap::Round,
                cap_end: crate::document::StrokeCap::Round,
                ..Default::default()
            }, false);
            match crate::raster::paint_outline(img, &outline, color.0) {
                Ok(()) => return,
                Err(error) => tracing::warn!(%error, "Craft stroke failed; using compatibility rasterizer"),
            }
        }
        for w in pts.windows(2) {
            draw_thick_segment(img, w[0].0, w[0].1, w[1].0, w[1].1, thick, color, blend);
        }
        return;
    }
    let period = dash_on + dash_off;
    let mut acc = 0.0_f32;
    let rad = (thick / 2).max(1);
    for w in pts.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.5 {
            continue;
        }
        let steps = len.ceil() as i32;
        for i in 0..=steps {
            let d = (i as f32 / steps as f32) * len;
            let phase = (acc + d) % period;
            if phase <= dash_on {
                let t = i as f32 / steps as f32;
                let px = (w[0].0 + dx * t).round() as i32;
                let py = (w[0].1 + dy * t).round() as i32;
                draw_filled_circle(img, px, py, rad, color, blend);
            }
        }
        acc += len;
    }
}

fn draw_arrowhead(
    img: &mut RgbaImage,
    from: (f32, f32),
    tip: (f32, f32),
    head: AnnotationArrowhead,
    thick: i32,
    scale: f32,
    color: Rgba<u8>,
    blend: bool,
) {
    let dx = tip.0 - from.0;
    let dy = tip.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let h_len = (12.0 * scale + thick as f32 * 1.4).max(10.0);
    let wing = (6.5 * scale + thick as f32 * 0.7).max(5.5);
    let bx = tip.0 - ux * h_len;
    let by = tip.1 - uy * h_len;
    let p1 = (bx - uy * wing, by + ux * wing);
    let p2 = (bx + uy * wing, by - ux * wing);
    match head {
        AnnotationArrowhead::None | AnnotationArrowhead::Unknown => {}
        AnnotationArrowhead::Arrow => {
            draw_thick_segment(img, tip.0, tip.1, p1.0, p1.1, thick, color, blend);
            draw_thick_segment(img, tip.0, tip.1, p2.0, p2.1, thick, color, blend);
        }
        AnnotationArrowhead::Triangle | AnnotationArrowhead::TriangleOutline => {
            fill_triangle(img, tip, p1, p2, color, blend);
        }
        AnnotationArrowhead::Circle | AnnotationArrowhead::CircleOutline | AnnotationArrowhead::Dot => {
            let rad = (5.0 * scale + thick as f32 * 0.5).round() as i32;
            draw_filled_circle(img, tip.0.round() as i32, tip.1.round() as i32, rad, color, blend);
        }
        AnnotationArrowhead::Bar => {
            let b1 = (tip.0 - uy * wing, tip.1 + ux * wing);
            let b2 = (tip.0 + uy * wing, tip.1 - ux * wing);
            draw_thick_segment(img, b1.0, b1.1, b2.0, b2.1, thick, color, blend);
        }
        _ => {
            draw_thick_segment(img, tip.0, tip.1, p1.0, p1.1, thick, color, blend);
            draw_thick_segment(img, tip.0, tip.1, p2.0, p2.1, thick, color, blend);
        }
    }
}

fn fill_triangle(
    img: &mut RgbaImage,
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    color: Rgba<u8>,
    blend: bool,
) {
    let min_x = a.0.min(b.0).min(c.0).floor() as i32;
    let max_x = a.0.max(b.0).max(c.0).ceil() as i32;
    let min_y = a.1.min(b.1).min(c.1).floor() as i32;
    let max_y = a.1.max(b.1).max(c.1).ceil() as i32;
    let edge = |p: (f32, f32), q: (f32, f32), x: f32, y: f32| -> f32 {
        (x - p.0) * (q.1 - p.1) - (y - p.1) * (q.0 - p.0)
    };
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let e1 = edge(a, b, fx, fy);
            let e2 = edge(b, c, fx, fy);
            let e3 = edge(c, a, fx, fy);
            let inside = (e1 >= 0.0 && e2 >= 0.0 && e3 >= 0.0) || (e1 <= 0.0 && e2 <= 0.0 && e3 <= 0.0);
            if inside {
                if blend {
                    blend_safe(img, x, y, color);
                } else {
                    put_safe(img, x, y, color);
                }
            }
        }
    }
}

fn fill_rect_blend(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    for y in y0.max(0)..=y1.min(h - 1) {
        for x in x0.max(0)..=x1.min(w - 1) {
            blend_safe(img, x, y, color);
        }
    }
}

fn fill_ellipse_blend(img: &mut RgbaImage, ax: f32, ay: f32, bx: f32, by: f32, color: Rgba<u8>) {
    let cx = (ax + bx) * 0.5;
    let cy = (ay + by) * 0.5;
    let rx = ((bx - ax) * 0.5).max(1.0);
    let ry = ((by - ay) * 0.5).max(1.0);
    let w = img.width() as i32;
    let h = img.height() as i32;
    for y in (ay.floor() as i32).max(0)..=(by.ceil() as i32).min(h - 1) {
        for x in (ax.floor() as i32).max(0)..=(bx.ceil() as i32).min(w - 1) {
            let nx = (x as f32 - cx) / rx;
            let ny = (y as f32 - cy) / ry;
            if nx * nx + ny * ny <= 1.0 {
                blend_safe(img, x, y, color);
            }
        }
    }
}

fn fill_diamond_blend(img: &mut RgbaImage, ax: f32, ay: f32, bx: f32, by: f32, color: Rgba<u8>) {
    let cx = (ax + bx) * 0.5;
    let cy = (ay + by) * 0.5;
    let rx = ((bx - ax) * 0.5).max(1.0);
    let ry = ((by - ay) * 0.5).max(1.0);
    let w = img.width() as i32;
    let h = img.height() as i32;
    for y in (ay.floor() as i32).max(0)..=(by.ceil() as i32).min(h - 1) {
        for x in (ax.floor() as i32).max(0)..=(bx.ceil() as i32).min(w - 1) {
            if (x as f32 - cx).abs() / rx + (y as f32 - cy).abs() / ry <= 1.0 {
                blend_safe(img, x, y, color);
            }
        }
    }
}

fn apply_pixelate_region(img: &mut RgbaImage, lx: i32, ly: i32, rx: i32, ry: i32, step: i32) {
    let mut y = ly;
    while y < ry {
        let mut x = lx;
        while x < rx {
            let bw = (rx - x).min(step);
            let bh = (ry - y).min(step);
            let mut sum = [0_u64; 4];
            let mut cnt = 0_u64;
            for py in y..(y + bh) {
                for px in x..(x + bw) {
                    let p = img.get_pixel(px as u32, py as u32).0;
                    for c in 0..4 {
                        sum[c] += u64::from(p[c]);
                    }
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let avg = Rgba([
                    (sum[0] / cnt) as u8,
                    (sum[1] / cnt) as u8,
                    (sum[2] / cnt) as u8,
                    (sum[3] / cnt) as u8,
                ]);
                for py in y..(y + bh) {
                    for px in x..(x + bw) {
                        img.put_pixel(px as u32, py as u32, avg);
                    }
                }
            }
            x += step;
        }
        y += step;
    }
}

fn apply_random_pixelate_region(img: &mut RgbaImage, lx: i32, ly: i32, rx: i32, ry: i32, step: i32) {
    if lx >= rx || ly >= ry {
        return;
    }
    let snapshot = img.clone();
    let mut y = ly;
    let mut row_i = 0_u32;
    while y < ry {
        let mut x = lx;
        let mut col_i = 0_u32;
        while x < rx {
            let bw = (rx - x).min(step);
            let bh = (ry - y).min(step);
            let h = hash_u32(row_i.wrapping_mul(73856093) ^ col_i.wrapping_mul(19349663));
            let jx = ((h & 0xff) as i32 * step * 2 / 255) - step;
            let jy = (((h >> 8) & 0xff) as i32 * step * 2 / 255) - step;
            let sx = (x + bw / 2 + jx).clamp(lx, rx - 1) as u32;
            let sy = (y + bh / 2 + jy).clamp(ly, ry - 1) as u32;
            let col = *snapshot.get_pixel(sx, sy);
            for py in y..(y + bh) {
                for px in x..(x + bw) {
                    img.put_pixel(px as u32, py as u32, col);
                }
            }
            x += step;
            col_i += 1;
        }
        y += step;
        row_i += 1;
    }
}

/// Fast 2-pass separable box blur (2 iterations approximates Gaussian smoothly).
fn apply_box_blur_region(img: &mut RgbaImage, lx: i32, ly: i32, rx: i32, ry: i32, rad: i32) {
    let rw = (rx - lx).max(0) as usize;
    let rh = (ry - ly).max(0) as usize;
    if rw < 2 || rh < 2 || rad < 1 {
        return;
    }
    let mut buf = vec![[0_u8; 4]; rw * rh];
    for y in 0..rh {
        for x in 0..rw {
            buf[y * rw + x] = img.get_pixel((lx + x as i32) as u32, (ly + y as i32) as u32).0;
        }
    }
    let mut tmp = vec![[0_u8; 4]; rw * rh];
    for _pass in 0..2 {
        // Horizontal pass
        for y in 0..rh {
            for x in 0..rw {
                let mut sum = [0_u32; 4];
                let mut cnt = 0_u32;
                let x0 = (x as i32 - rad).max(0) as usize;
                let x1 = (x as i32 + rad).min(rw as i32 - 1) as usize;
                for kx in x0..=x1 {
                    let p = buf[y * rw + kx];
                    for c in 0..4 {
                        sum[c] += u32::from(p[c]);
                    }
                    cnt += 1;
                }
                tmp[y * rw + x] = [
                    (sum[0] / cnt) as u8,
                    (sum[1] / cnt) as u8,
                    (sum[2] / cnt) as u8,
                    (sum[3] / cnt) as u8,
                ];
            }
        }
        // Vertical pass
        for y in 0..rh {
            let y0 = (y as i32 - rad).max(0) as usize;
            let y1 = (y as i32 + rad).min(rh as i32 - 1) as usize;
            for x in 0..rw {
                let mut sum = [0_u32; 4];
                let mut cnt = 0_u32;
                for ky in y0..=y1 {
                    let p = tmp[ky * rw + x];
                    for c in 0..4 {
                        sum[c] += u32::from(p[c]);
                    }
                    cnt += 1;
                }
                buf[y * rw + x] = [
                    (sum[0] / cnt) as u8,
                    (sum[1] / cnt) as u8,
                    (sum[2] / cnt) as u8,
                    (sum[3] / cnt) as u8,
                ];
            }
        }
    }
    for y in 0..rh {
        for x in 0..rw {
            img.put_pixel((lx + x as i32) as u32, (ly + y as i32) as u32, Rgba(buf[y * rw + x]));
        }
    }
}

/// E3-01: Sample RGB at physical pixel `(px, py)` from the composited scene (base screenshot +
/// visible annotations in exact export order & alpha blending). Uses a tiny 1×1 patch (or O(1)
/// direct base read when no annotations exist) so picker & magnifier never rasterize the full image.
pub fn sample_composited_rgb_phys(
    bgra_pixels: &[u8],
    img_w: u32,
    img_h: u32,
    annotations: &[Annotation],
    scale: f32,
    px: i32,
    py: i32,
) -> (u8, u8, u8) {
    if img_w == 0 || img_h == 0 {
        return (0, 0, 0);
    }
    let x = px.clamp(0, img_w.saturating_sub(1) as i32);
    let y = py.clamp(0, img_h.saturating_sub(1) as i32);
    let off = (y as usize * img_w as usize + x as usize) * 4;
    let base = if off + 3 < bgra_pixels.len() {
        (bgra_pixels[off + 2], bgra_pixels[off + 1], bgra_pixels[off])
    } else {
        (0, 0, 0)
    };
    if annotations.is_empty() {
        return base;
    }
    let mut patch = RgbaImage::from_pixel(1, 1, Rgba([base.0, base.1, base.2, 255]));
    rasterize_annotations_onto_crop(&mut patch, annotations, x, y, scale);
    let p = patch.get_pixel(0, 0);
    (p[0], p[1], p[2])
}

fn put_safe(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, color);
    }
}

fn blend_safe(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x < 0 || y < 0 || (x as u32) >= img.width() || (y as u32) >= img.height() {
        return;
    }
    // image handles straight-alpha source-over, including transparent destinations.
    img.get_pixel_mut(x as u32, y as u32).blend(&color);
}

fn draw_filled_circle(img: &mut RgbaImage, cx: i32, cy: i32, r: i32, color: Rgba<u8>, blend: bool) {
    let r2 = r * r;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                if blend {
                    blend_safe(img, cx + dx, cy + dy, color);
                } else {
                    put_safe(img, cx + dx, cy + dy, color);
                }
            }
        }
    }
}

fn draw_highlighter_segment(
    img: &mut RgbaImage,
    touched: &mut [bool],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thick: i32,
    color: Rgba<u8>,
) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let steps = ((x1 - x0).abs().max((y1 - y0).abs())).ceil().max(1.0) as i32;
    let rad = (thick / 2).max(2);
    let r2 = rad * rad;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let cx = (x0 + (x1 - x0) * t).round() as i32;
        let cy = (y0 + (y1 - y0) * t).round() as i32;
        for dy in -rad..=rad {
            let py = cy + dy;
            if py < 0 || py >= h {
                continue;
            }
            for dx in -rad..=rad {
                if dx * dx + dy * dy <= r2 {
                    let px = cx + dx;
                    if px >= 0 && px < w {
                        let idx = (py * w + px) as usize;
                        if !touched[idx] {
                            touched[idx] = true;
                            blend_safe(img, px, py, color);
                        }
                    }
                }
            }
        }
    }
}

fn draw_thick_segment(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thick: i32,
    color: Rgba<u8>,
    blend: bool,
) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs())).ceil().max(1.0) as i32;
    let rad = (thick / 2).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = (x0 + (x1 - x0) * t).round() as i32;
        let py = (y0 + (y1 - y0) * t).round() as i32;
        draw_filled_circle(img, px, py, rad, color, blend);
    }
}



fn rasterize_centered_text(img: &mut RgbaImage, cx: i32, cy: i32, text: &str, font_size: f32, color: [u8; 4]) {
    crate::platform_text::centered(img, cx, cy, text, font_size, color);
}

/// Rasterizes arbitrary Unicode/CJK text cleanly onto `img` using the active Craft text adapter
/// with the user's chosen `font_family`, `bold`, and optional translucent `backdrop`.
pub fn annotation_text_padding(scale: f32, backdrop: bool) -> (i32, i32) {
    if backdrop { ((6.0 * scale).round() as i32, (2.0 * scale).round() as i32) }
    else { (0,0) }
}

fn rasterize_unicode_text(img: &mut RgbaImage, x: i32, y: i32, text: &str, font_size: f32, font_family: &str, bold: bool, color: [u8; 4], backdrop: bool, annotation_padding: Option<(i32, i32)>) {
    crate::platform_text::unicode(img, x, y, text, font_size, font_family, bold, color, backdrop, annotation_padding);
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "windows")]
    fn default_craft_output_renders_chinese_through_full_annotation_pipeline() {
        let mut image = RgbaImage::from_pixel(220, 80, Rgba([255, 255, 255, 255]));
        let text = Annotation::new(1, AnnotationShape::Text {
            x: 10., y: 10., content: "中文截图".into(), font_size: 24.,
            font_family: "Microsoft YaHei UI".into(), bold: false, backdrop: false,
        }, [245, 34, 45, 255], 1.);
        rasterize_annotations_onto_crop(&mut image, &[text], 0, 0, 1.);
        assert!(image.pixels().filter(|p| p.0[1] < 200 && p.0[0] > 200).count() > 80);
    }

    #[test]
    fn cancelled_drag_invalidates_render_revision_and_keeps_redo() {
        let mut stack = AnnotationStack::default();
        let id = stack.push(line([255, 0, 0, 255]));
        stack.push(line([0, 0, 255, 255]));
        assert!(stack.undo());
        let before = stack.items().to_vec();
        stack.begin_edit();
        translate_annotation(stack.get_mut(id).unwrap(), 20., 10.);
        let preview_revision = stack.revision();
        assert!(stack.finish_edit(false));
        assert!(stack.revision() > preview_revision);
        assert_eq!(stack.items(), before);
        assert!(stack.can_redo());
    }

    #[test]
    fn drag_previews_restart_from_baseline_and_failed_preview_keeps_last_result() {
        let mut stack = AnnotationStack::default();
        let id = stack.push(line([255, 0, 0, 255]));
        let original = stack.items().to_vec();
        stack.begin_edit();
        for delta in [5., 8., 8.] {
            stack.preview_edit(|items| {
                translate_annotation(&mut items[0], delta, 0.);
                Ok(())
            }).unwrap();
        }
        let preview = stack.items().to_vec();
        let revision = stack.revision();
        assert!(stack.preview_edit(|items| {
            items.clear();
            Err("rejected".into())
        }).is_err());
        assert_eq!(stack.items(), preview);
        assert_eq!(stack.revision(), revision);
        let mut expected = original.clone();
        translate_annotation(&mut expected[0], 8., 0.);
        assert_eq!(stack.get(id), Some(&expected[0]));
        assert!(stack.finish_edit(true));
        assert!(stack.undo());
        assert_eq!(stack.items(), original);
        assert!(stack.redo());
        assert_eq!(stack.items(), preview);
    }

    #[test]
    fn alpha_compositing_preserves_transparency_and_clips_outside_pixels() {
        for (background, foreground, expected) in [
            ([0, 0, 0, 0], [255, 0, 0, 128], [255, 0, 0, 128]),
            ([20, 40, 60, 80], [255, 0, 0, 0], [20, 40, 60, 80]),
            ([0, 255, 0, 127], [255, 0, 0, 127], [169, 85, 0, 190]),
            ([0, 255, 0, 255], [255, 0, 0, 127], [127, 128, 0, 255]),
            ([20, 40, 60, 80], [255, 0, 0, 255], [255, 0, 0, 255]),
        ] {
            let mut image = RgbaImage::from_pixel(1, 1, Rgba(background));
            blend_safe(&mut image, 0, 0, Rgba(foreground));
            let actual = image.get_pixel(0, 0).0;
            for channel in 0..4 {
                assert!(actual[channel].abs_diff(expected[channel]) <= 1,
                    "source-over mismatch: background={background:?}, foreground={foreground:?}, actual={actual:?}, expected={expected:?}");
            }
            for (x, y) in [(-1, 0), (0, -1), (1, 0), (0, 1)] {
                blend_safe(&mut image, x, y, Rgba([0, 0, 0, 255]));
            }
            assert_eq!(image.get_pixel(0, 0).0, actual);
        }
    }

    fn line(color: [u8; 4]) -> Annotation {
        Annotation::new(
            0,
            AnnotationShape::Line {
                x0: 1.0,
                y0: 5.0,
                x1: 12.0,
                y1: 5.0,
            },
            color,
            2.0,
        )
    }

    #[test]
    fn edit_preview_cancel_and_noop_preserve_redo_and_one_commit_is_one_undo() {
        let mut stack = AnnotationStack::default();
        let id = stack.push(line([255, 0, 0, 255]));
        let before = stack.items().to_vec();
        stack.begin_edit();
        for offset in [1.0, 2.0, 3.0] {
            stack.checkpoint();
            if let AnnotationShape::Line { x0, .. } = &mut stack.get_mut(id).unwrap().shape {
                *x0 = offset + 1.0;
            }
        }
        assert!(stack.finish_edit(true));
        assert!(stack.undo());
        assert_eq!(stack.items(), before);
        assert!(stack.can_redo());
        stack.begin_edit();
        stack.get_mut(id).unwrap().color = [0, 0, 255, 255];
        assert!(stack.finish_edit(false));
        assert_eq!(stack.items(), before);
        assert!(stack.can_redo());
        stack.begin_edit();
        assert!(!stack.finish_edit(true));
        assert!(stack.can_redo());
        assert!(stack.redo());
        if let AnnotationShape::Line { x0, .. } = stack.items()[0].shape {
            assert_eq!(x0, 4.0);
        } else {
            panic!("line");
        }
    }

    #[test]
    fn eraser_sweep_and_cancel_are_single_snapshot_operations() {
        let mut stack = AnnotationStack::default();
        let first = stack.push(line([255, 0, 0, 255]));
        let second = stack.push(line([0, 0, 255, 255]));
        let before = stack.items().to_vec();
        stack.begin_edit();
        stack.remove_by_id(first, false, 1);
        stack.remove_by_id(second, false, 1);
        assert!(stack.finish_edit(false));
        assert_eq!(stack.items(), before);
        stack.begin_edit();
        stack.remove_by_id(first, false, 1);
        stack.remove_by_id(second, false, 1);
        assert!(stack.finish_edit(true));
        assert!(stack.items().is_empty());
        assert!(stack.undo());
        assert_eq!(stack.items(), before);
        assert!(stack.redo());
        assert!(stack.items().is_empty());
    }

    #[test]
    fn export_order_and_physical_crop_match_full_scene_at_multiple_scales() {
        for scale in [1.0, 1.5, 2.0] {
            let mut red = line([255, 0, 0, 255]);
            red.id = 1;
            let mut blue = line([0, 0, 255, 255]);
            blue.id = 2;
            let anns = [red.clone(), blue.clone()];
            let mut full = RgbaImage::new(32, 24);
            rasterize_annotations_onto_crop(&mut full, &anns, 0, 0, scale);
            let mut cropped = RgbaImage::new(12, 10);
            rasterize_annotations_onto_crop(&mut cropped, &anns, 3, 4, scale);
            for y in 0..10 {
                for x in 0..12 {
                    assert_eq!(cropped.get_pixel(x, y), full.get_pixel(x + 3, y + 4));
                }
            }
            assert_eq!(full.get_pixel(8, (5.0 * scale) as u32).0, [0, 0, 255, 255]);
            let mut reversed = RgbaImage::new(32, 24);
            rasterize_annotations_onto_crop(&mut reversed, &[blue, red], 0, 0, scale);
            assert_eq!(
                reversed.get_pixel(8, (5.0 * scale) as u32).0,
                [255, 0, 0, 255]
            );
        }
        assert_eq!(annotation_text_padding(1.5, true), (9, 3));
        assert_eq!(annotation_text_padding(2.0, false), (0, 0));
    }
    #[test]
    fn undo_and_redo_preserve_annotation_history() {
        let mut stack = AnnotationStack::default();
        assert!(!stack.can_undo());
        let id = stack.push(Annotation::new(
            0,
            AnnotationShape::Rect {
                x0: 10.0,
                y0: 10.0,
                x1: 50.0,
                y1: 50.0,
                round: false,
            },
            PALETTE_SWATCHES[0],
            3.0,
        ));
        assert!(id > 0);
        assert!(stack.can_undo());
        assert!(stack.undo());
        assert!(!stack.can_undo());
        assert!(stack.can_redo());
        assert!(stack.redo());
        assert_eq!(stack.items().len(), 1);
    }

    #[test]
    fn hit_test_translate_erase_and_renumber_work() {
        let mut stack = AnnotationStack::default();
        let id1 = stack.push(Annotation::new(
            0,
            AnnotationShape::StepNumber {
                x: 40.0,
                y: 40.0,
                number: 1,
                size: 28.0,
                appearance: NumberAppearance::Flat,
                format: NumberFormat::Numeric,
                text_color: [255, 255, 255, 255],
                outline: true,
            },
            PALETTE_SWATCHES[0],
            3.0,
        ));
        let id2 = stack.push(Annotation::new(
            0,
            AnnotationShape::StepNumber {
                x: 100.0,
                y: 40.0,
                number: 2,
                size: 28.0,
                appearance: NumberAppearance::Raised,
                format: NumberFormat::Numeric,
                text_color: [255, 255, 255, 255],
                outline: true,
            },
            PALETTE_SWATCHES[1],
            3.0,
        ));
        assert_eq!(hit_test_annotation(stack.items(), 42.0, 42.0, 6.0), Some(id1));
        assert!(stack.remove_by_id(id1, true, 1));
        assert_eq!(stack.items().len(), 1);
        assert_eq!(stack.items()[0].id, id2);
        if let AnnotationShape::StepNumber { number, .. } = stack.items()[0].shape {
            assert_eq!(number, 1);
        } else {
            panic!("expected StepNumber");
        }
        assert!(stack.undo());
        assert_eq!(stack.items().len(), 2);
    }

    #[test]
    fn step_number_formats_numeric_alpha_and_roman() {
        assert_eq!(format_step_number(1, NumberFormat::Numeric), "1");
        assert_eq!(format_step_number(1, NumberFormat::Alpha), "A");
        assert_eq!(format_step_number(27, NumberFormat::Alpha), "AA");
        assert_eq!(format_step_number(4, NumberFormat::Roman), "IV");
        assert_eq!(format_step_number(9, NumberFormat::Roman), "IX");
    }

    #[test]
    fn color_formatter_outputs_hex_rgb_hsl_and_css() {
        assert_eq!(format_pixel_color(255, 0, 128, ColorCopyFormat::Hex), "#FF0080");
        assert_eq!(format_pixel_color(10, 20, 30, ColorCopyFormat::Rgb), "rgb(10, 20, 30)");
        assert_eq!(format_pixel_color(10, 20, 30, ColorCopyFormat::Css), "rgb(10 20 30)");
    }

    #[test]
    fn mosaic_pixelate_random_and_blur_work_safely() {
        let mut img = RgbaImage::from_fn(20, 20, |x, _| {
            if x < 10 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([200, 200, 200, 255])
            }
        });
        let anns = vec![Annotation::new(
            1,
            AnnotationShape::Mosaic {
                x0: 0.0,
                y0: 0.0,
                x1: 20.0,
                y1: 20.0,
                effect: MosaicEffect::Pixelate,
                block: 20,
                blur_radius: 8,
            },
            [0, 0, 0, 255],
            1.0,
        )];
        rasterize_annotations_onto_crop(&mut img, &anns, 0, 0, 1.0);
        assert_eq!(img.get_pixel(0, 0).0[0], 100);
        assert_eq!(img.get_pixel(19, 19).0[0], 100);

        let mut blur_img = RgbaImage::from_fn(20, 20, |x, _| {
            if x < 10 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([200, 200, 200, 255])
            }
        });
        let blur_anns = vec![Annotation::new(
            2,
            AnnotationShape::Mosaic {
                x0: 0.0,
                y0: 0.0,
                x1: 20.0,
                y1: 20.0,
                effect: MosaicEffect::Blur,
                block: 12,
                blur_radius: 6,
            },
            [0, 0, 0, 255],
            1.0,
        )];
        rasterize_annotations_onto_crop(&mut blur_img, &blur_anns, 0, 0, 1.0);
        let mid = blur_img.get_pixel(10, 10).0[0];
        assert!(mid > 20 && mid < 180, "blur boundary should transition smoothly, got {mid}");
    }

    #[test]
    fn highlighter_blends_without_erasing_background() {
        let mut img = RgbaImage::from_fn(40, 40, |_, _| Rgba([255, 255, 255, 255]));
        let mut ann = Annotation::new(
            1,
            AnnotationShape::Highlighter {
                points: vec![(5.0, 20.0), (35.0, 20.0)],
            },
            [245, 158, 11, 255],
            16.0,
        );
        ann.opacity = 0.36;
        rasterize_annotations_onto_crop(&mut img, &[ann], 0, 0, 1.0);
        let p = img.get_pixel(20, 20).0;
        assert!(p[0] > 200);
        assert!(p[2] < 200);
        assert!(p[2] > 50);
    }

    #[test]
    fn selection_handle_hit_test_and_drag_resize_work() {
        assert_eq!(
            hit_test_selection_handle(100.0, 100.0, 300.0, 200.0, 100.0, 100.0, 8.0),
            Some(SelectionHandle::NW)
        );
        assert_eq!(
            hit_test_selection_handle(100.0, 100.0, 300.0, 200.0, 200.0, 150.0, 8.0),
            Some(SelectionHandle::Move)
        );
        let moved = apply_selection_drag(
            SelectionHandle::Move,
            (100.0, 100.0, 300.0, 200.0),
            50.0,
            -20.0,
            1920.0,
            1080.0,
        );
        assert_eq!(moved, (150.0, 80.0, 350.0, 180.0));
        let fitted = fit_rect_to_aspect((100.0, 100.0, 300.0, 250.0), 1.0, 1920.0, 1080.0);
        assert!(((fitted.2 - fitted.0) - (fitted.3 - fitted.1)).abs() < 0.5);
    }

    #[test]
    fn output_decoration_masks_rounded_corners_and_adds_shadow_padding() {
        let src = RgbaImage::from_pixel(40, 40, Rgba([20, 120, 220, 255]));
        let decorated = decorate_output_rgba(
            src,
            OutputDecoration {
                radius: 10,
                border: 2,
                shadow: 8,
            },
            1.0,
        );
        assert!(decorated.width() > 40 && decorated.height() > 40);
        // Far outer corner has low/zero alpha while center remains opaque
        assert!(decorated.get_pixel(0, 0).0[3] < 20);
        assert_eq!(
            decorated.get_pixel(decorated.width() / 2, decorated.height() / 2).0[3],
            255
        );
    }

    #[test]
    fn ocr_markdown_formatter_preserves_paragraphs_and_bullets() {
        let blocks = vec![
            dock_mapper_core::ocr::OcrTextBlock {
                text: "Title Line".into(),
                confidence: 0.98,
                x: 10.0,
                y: 10.0,
                width: 100.0,
                height: 20.0,
            },
            dock_mapper_core::ocr::OcrTextBlock {
                text: "• First item".into(),
                confidence: 0.95,
                x: 10.0,
                y: 60.0,
                width: 100.0,
                height: 18.0,
            },
        ];
        let md = format_ocr_as_markdown(&blocks, "");
        assert_eq!(md, "Title Line\n\n- First item");
    }

    #[test]
    fn composited_picker_samples_opaque_and_translucent_annotations_over_base() {
        // 20x20 white base in BGRA
        let bgra = vec![255_u8; 20 * 20 * 4];
        let mut rect = Annotation::new(
            1,
            AnnotationShape::Rect {
                x0: 2.0,
                y0: 2.0,
                x1: 18.0,
                y1: 18.0,
                round: false,
            },
            [200, 40, 60, 255],
            2.0,
        );
        rect.fill_style = AnnotationFillStyle::Solid;
        rect.opacity = 1.0;
        let sample_rect = sample_composited_rgb_phys(&bgra, 20, 20, &[rect.clone()], 1.0, 10, 10);
        // Must match full-canvas export at the exact same pixel (E3-01 contract)
        let mut full_export = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 255]));
        rasterize_annotations_onto_crop(&mut full_export, &[rect], 0, 0, 1.0);
        let exp_px = full_export.get_pixel(10, 10);
        assert_eq!(sample_rect, (exp_px[0], exp_px[1], exp_px[2]));
        assert_ne!(sample_rect, (255, 255, 255));

        // Translucent highlighter (yellow 50% over white -> R≈255, G≈255, B<200)
        let mut hl = Annotation::new(
            2,
            AnnotationShape::Highlighter {
                points: vec![(2.0, 10.0), (18.0, 10.0)],
            },
            [255, 255, 0, 255],
            12.0,
        );
        hl.opacity = 0.5;
        let sample_hl = sample_composited_rgb_phys(&bgra, 20, 20, &[hl], 1.0, 10, 10);
        assert!(sample_hl.0 >= 250 && sample_hl.1 >= 250 && sample_hl.2 < 200);
    }

    #[test]
    fn multi_object_duplicate_reorder_and_single_step_undo() {
        let mut stack = AnnotationStack::default();
        let a1 = stack.push(Annotation::new(
            0,
            AnnotationShape::Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 20.0,
                y1: 20.0,
                round: false,
            },
            [255, 0, 0, 255],
            2.0,
        ));
        let a2 = stack.push(Annotation::new(
            0,
            AnnotationShape::Ellipse {
                x0: 10.0,
                y0: 10.0,
                x1: 30.0,
                y1: 30.0,
            },
            [0, 255, 0, 255],
            2.0,
        ));
        let a3 = stack.push(Annotation::new(
            0,
            AnnotationShape::Diamond {
                x0: 20.0,
                y0: 20.0,
                x1: 40.0,
                y1: 40.0,
            },
            [0, 0, 255, 255],
            2.0,
        ));
        let dup_ids = stack.duplicate_ids(&[a1, a2], 12.0, 12.0);
        assert_eq!(dup_ids.len(), 2);
        assert_eq!(stack.items().len(), 5);

        assert!(stack.reorder_to_back(&dup_ids));
        let order: Vec<u64> = stack.items().iter().map(|a| a.id).collect();
        assert_eq!(&order[..2], dup_ids.as_slice());
        assert_eq!(&order[2..], &[a1, a2, a3]);

        // Single undo reverts reorder_to_back, second undo reverts duplicate_ids
        assert!(stack.undo());
        let after_undo1: Vec<u64> = stack.items().iter().map(|a| a.id).collect();
        assert_eq!(&after_undo1[..3], &[a1, a2, a3]);
        assert!(stack.undo());
        assert_eq!(stack.items().len(), 3);
    }

    #[test]
    fn v4_selection_drag_fixes_opposite_edge_and_enforces_aspect_lock() {
        // V4 Section 1.2 canonical test: (100,80)-(300,200), dragging E past left edge clamps right at 108
        let orig = (100.0, 80.0, 300.0, 200.0);
        let dragged = apply_selection_drag(SelectionHandle::E, orig, -350.0, 0.0, 1920.0, 1080.0);
        assert_eq!(dragged, (100.0, 80.0, 108.0, 200.0));

        // Aspect lock (16:9) disables edge handles in hit test and preserves ratio on corner drag
        assert_eq!(
            hit_test_selection_handle_with_mode(100.0, 80.0, 300.0, 200.0, 200.0, 80.0, 8.0, true),
            None
        );
        let locked = apply_selection_drag_constrained(
            SelectionHandle::SE,
            (100.0, 100.0, 260.0, 190.0),
            160.0,
            20.0,
            1920.0,
            1080.0,
            Some(16.0 / 9.0),
        );
        let w = locked.2 - locked.0;
        let h = locked.3 - locked.1;
        assert!((locked.0 - 100.0).abs() < 0.01 && (locked.1 - 100.0).abs() < 0.01);
        assert!((w / h - 16.0 / 9.0).abs() < 0.02);
    }

    #[test]
    fn v4_toolbar_flips_secondary_independently_and_clamps_fullscreen() {
        // Screen 1280x720, selection has 70px below (fits 12+44=56px primary, not 12+44+6+40=102px)
        // and 70px above (fits 12+40=52px secondary, not 102px), so primary stays below and secondary flips above!
        let pl = compute_toolbar_placement(
            (300.0, 70.0, 900.0, 650.0),
            1280.0,
            720.0,
            (520.0, 44.0),
            Some((380.0, 40.0)),
        );
        assert!(pl.primary_pos.1 > 650.0 && pl.primary_pos.1 + 44.0 <= 712.0);
        let sec = pl.secondary_pos.expect("secondary present");
        assert!(sec.1 + 40.0 < 70.0 && sec.1 >= 8.0);

        // Custom ratio parsing & explicit top-left anchored sizing
        assert!((parse_aspect_ratio_str("3:2").unwrap() - 1.5).abs() < 1e-4);
        assert!(parse_aspect_ratio_str("0:9").is_none());
        let resized = apply_explicit_selection_size((100.0, 80.0, 300.0, 200.0), 400.0, 250.0, 1920.0, 1080.0).unwrap();
        assert_eq!(resized, (100.0, 80.0, 500.0, 330.0));
        assert!(apply_explicit_selection_size((1800.0, 80.0, 1900.0, 200.0), 300.0, 100.0, 1920.0, 1080.0).is_err());
    }
}
