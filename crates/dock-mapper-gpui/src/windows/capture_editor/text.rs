//! Canvas-native text editing: one layout supplies paint, selection, caret and IME bounds.
use super::{text_buffer::TextBuffer, CommunityCaptureView};
use gpui_kit::*;
use snow_draw_engine as draw;
use std::ops::Range;

pub(super) struct Line {
    pub start: usize,
    pub shaped: ShapedLine,
}
pub(super) struct TextLayout {
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
    pub line_height: f32,
}
impl TextLayout {
    pub fn new(text: &str, style: &draw::TextStyle, scale: f64, window: &Window) -> Self {
        let font_px = (style.font_size / scale) as f32;
        let line_height = font_px * 1.32;
        let mut face = font(
            style
                .font_family
                .clone()
                .unwrap_or_else(|| "Microsoft YaHei UI".into()),
        );
        face.weight = if style.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let c = style.color;
        let mut color: Hsla =
            rgba(((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | c.a as u32)
                .into();
        color.a *= style.opacity as f32;
        let mut lines = Vec::new();
        let mut start = 0;
        let mut width = 1_f32;
        for text in text.split('\n') {
            let run = TextRun {
                len: text.len(),
                font: face.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(text.to_owned().into(), px(font_px), &[run], None);
            width = width.max(f32::from(shaped.width));
            lines.push(Line { start, shaped });
            start += text.len() + 1;
        }
        Self {
            height: lines.len() as f32 * line_height,
            width,
            lines,
            line_height,
        }
    }
    pub fn position(&self, byte: usize) -> Point<Pixels> {
        let row = self
            .lines
            .iter()
            .rposition(|l| l.start <= byte)
            .unwrap_or(0);
        let line = &self.lines[row];
        point(
            line.shaped
                .x_for_index((byte - line.start).min(line.shaped.len())),
            px(row as f32 * self.line_height),
        )
    }
    pub fn index(&self, p: Point<Pixels>) -> usize {
        let row = ((f32::from(p.y) / self.line_height).floor().max(0.) as usize)
            .min(self.lines.len() - 1);
        let line = &self.lines[row];
        line.start + line.shaped.closest_index_for_x(p.x)
    }
    pub fn ranges(&self, range: Range<usize>, origin: Point<Pixels>) -> Vec<Bounds<Pixels>> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(row, line)| {
                let start = range.start.max(line.start);
                let end = range.end.min(line.start + line.shaped.len());
                if start > end
                    || range.end < line.start
                    || range.start > line.start + line.shaped.len()
                {
                    return None;
                }
                let left = line.shaped.x_for_index(start - line.start);
                let right = line.shaped.x_for_index(end - line.start);
                Some(Bounds::new(
                    origin + point(left, px(row as f32 * self.line_height)),
                    size((right - left).max(px(1.)), px(self.line_height)),
                ))
            })
            .collect()
    }
    pub fn paint(
        &self,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        for (row, line) in self.lines.iter().enumerate() {
            line.shaped
                .paint(
                    origin + point(px(0.), px(row as f32 * self.line_height)),
                    px(self.line_height),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .map_err(|e| format!("文字绘制失败：{e}"))?;
        }
        Ok(())
    }
}
pub(super) struct Draft {
    pub target: draw::TextCommitTarget,
    pub origin: [f64; 2],
    pub style: draw::TextStyle,
    pub buffer: TextBuffer,
    pub layout: TextLayout,
    pub window_origin: Point<Pixels>,
    pub selecting: bool,
}
impl Draft {
    pub fn refresh(&mut self, scale: f64, window: &Window) {
        self.layout = TextLayout::new(&self.buffer.text, &self.style, scale, window);
    }
    pub fn contains(&self, p: Point<Pixels>) -> bool {
        p.x >= self.window_origin.x
            && p.x <= self.window_origin.x + px(self.layout.width.max(16.))
            && p.y >= self.window_origin.y
            && p.y <= self.window_origin.y + px(self.layout.height)
    }
}
impl EntityInputHandler for CommunityCaptureView {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.edit.is_some() && !self.busy
    }
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let edit = self.edit.as_ref()?;
        let bytes = edit.buffer.byte_range_from_utf16(range);
        *adjusted = Some(edit.buffer.utf16(bytes.clone()));
        Some(edit.buffer.text[bytes].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let edit = self.edit.as_ref()?;
        Some(UTF16Selection {
            range: edit.buffer.utf16(edit.buffer.selection()),
            reversed: edit.buffer.anchor > edit.buffer.caret,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let edit = self.edit.as_ref()?;
        Some(edit.buffer.utf16(edit.buffer.marked.clone()?))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = &mut self.edit {
            edit.buffer.unmark();
            window.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text(range, text, false, None, window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text(range, text, true, selection, window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let edit = self.edit.as_ref()?;
        let bytes = edit.buffer.byte_range_from_utf16(range);
        let p = edit.window_origin + edit.layout.position(bytes.start);
        Some(Bounds::new(p, size(px(1.), px(edit.layout.line_height))))
    }
    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.edit
            .as_ref()
            .map(|e| {
                e.layout
                    .ranges(e.buffer.byte_range_from_utf16(range), e.window_origin)
            })
            .unwrap_or_default()
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let edit = self.edit.as_ref()?;
        let byte = edit.layout.index(p - edit.window_origin);
        Some(edit.buffer.utf16(byte..byte).start)
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(edit) = &mut self.edit {
            let range = edit.buffer.byte_range_from_utf16(range);
            edit.buffer.select(range.start, false);
            edit.buffer.select(range.end, true);
            window.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.edit.as_ref()?.buffer.text.encode_utf16().count())
    }
}
