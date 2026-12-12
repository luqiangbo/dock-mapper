//! UI-independent community adapter. All document geometry is in source-image pixels.
use snow_draw_engine as draw;

#[path = "../../../../../third_party/otter-capture/capture_drag_gesture.rs"]
mod drag_gesture;
#[path = "../../../../../third_party/otter-capture/capture_loupe_layout.rs"]
#[allow(dead_code)]
pub mod loupe_layout;

pub type Crop = [i32; 4];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rect,
    Arrow,
    Text,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameHandle {
    Move,
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}
#[derive(Clone, Copy, Debug)]
pub enum TextRequest {
    New([f64; 2]),
    Existing(draw::ElementId),
}
enum Gesture {
    New {
        inner: drag_gesture::Gesture,
        start: [i32; 2],
        before: Option<Crop>,
        moved: bool,
    },
    Frame {
        before: Crop,
        start: [i32; 2],
        handle: FrameHandle,
    },
    Object,
}

pub struct Session {
    pub engine: draw::Engine,
    pub viewport: draw::ViewportId,
    pub crop: Option<Crop>,
    pub scale: f64,
    pub width: u32,
    pub height: u32,
    pub tool: Tool,
    pub color: [u8; 4],
    pub cursor: Option<draw::CursorStyle>,
    pub modifiers: draw::Modifiers,
    pub double_click: bool,
    pub candidates: Vec<Crop>,
    pub hover: Option<Crop>,
    gesture: Option<Gesture>,
    text_request: Option<TextRequest>,
    pointer: [f64; 2],
}
fn error(e: draw::ErrorCode) -> String {
    format!("截图编辑内核错误：{e:?}")
}
fn rgba(c: [u8; 4]) -> draw::ColorRgba8 {
    draw::ColorRgba8 {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}
impl Session {
    pub fn new(width: u32, height: u32, scale: f64) -> Result<Self, String> {
        if width < 2
            || height < 2
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("截图尺寸或缩放无效".into());
        }
        let color = [245, 34, 45, 255];
        let mut config = draw::RuntimeConfig::default();
        config.style_defaults.editor.rectangle.stroke = rgba(color);
        config.style_defaults.editor.rectangle.stroke_width = 2. * scale;
        config.style_defaults.editor.rectangle.fill = rgba([0, 0, 0, 0]);
        config.style_defaults.editor.rectangle.shape = draw::HighlightShape::Rectangle;
        config.style_defaults.editor.arrow.stroke = rgba(color);
        config.style_defaults.editor.arrow.stroke_width = 2. * scale;
        config.style_defaults.editor.arrow.arrow_type = draw::ArrowType::Straight;
        config.style_defaults.editor.arrow.start_arrowhead = None;
        config.style_defaults.editor.arrow.end_arrowhead = Some(draw::Arrowhead::Arrow);
        config.style_defaults.editor.text.color = rgba(color);
        config.style_defaults.editor.text.font_size = 22. * scale;
        config.style_defaults.editor.text.font_family = Some("Microsoft YaHei UI".into());
        let mut engine = draw::Engine::try_new(config).map_err(error)?;
        let viewport = engine
            .create_viewport(draw::ViewportConfig::default())
            .map_err(error)?;
        engine
            .set_viewport_surface_size(viewport, width, height)
            .map_err(error)?;
        engine
            .set_viewport_camera(
                viewport,
                draw::Camera {
                    center: draw::Point::new(width as f64 / 2., height as f64 / 2.),
                    zoom: 1.,
                },
            )
            .map_err(error)?;
        engine
            .set_viewport_active_tool(viewport, draw::ActiveTool::Select)
            .map_err(error)?;
        engine
            .set_quick_selection_disabled_tools(
                draw::ActiveTool::Shape.policy_bit() | draw::ActiveTool::Arrow.policy_bit(),
            )
            .map_err(error)?;
        Ok(Self {
            engine,
            viewport,
            crop: None,
            scale,
            width,
            height,
            tool: Tool::Select,
            color,
            cursor: None,
            modifiers: draw::Modifiers::default(),
            double_click: false,
            candidates: Vec::new(),
            hover: None,
            gesture: None,
            text_request: None,
            pointer: [0., 0.],
        })
    }
    pub fn physical(&self, p: [f64; 2]) -> [f64; 2] {
        [
            (p[0] * self.scale).clamp(0., self.width as f64),
            (p[1] * self.scale).clamp(0., self.height as f64),
        ]
    }
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn crop_changing(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::New { .. } | Gesture::Frame { .. })
        )
    }
    pub fn take_text_request(&mut self) -> Option<TextRequest> {
        self.text_request.take()
    }
    pub fn set_tool(&mut self, tool: Tool) -> Result<(), String> {
        self.cancel()?;
        self.tool = tool;
        self.engine
            .set_viewport_active_tool(
                self.viewport,
                match tool {
                    Tool::Select => draw::ActiveTool::Select,
                    Tool::Rect => draw::ActiveTool::Shape,
                    Tool::Arrow => draw::ActiveTool::Arrow,
                    Tool::Text => draw::ActiveTool::Text,
                },
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn frame_handle(&self, p: [f64; 2]) -> Option<FrameHandle> {
        let [l, t, r, b] = self.crop?.map(f64::from);
        let cx = (l + r) * 0.5;
        let cy = (t + b) * 0.5;
        let tolerance = 6. * self.scale;
        for (h, x, y) in [
            (FrameHandle::Nw, l, t),
            (FrameHandle::Ne, r, t),
            (FrameHandle::Se, r, b),
            (FrameHandle::Sw, l, b),
            (FrameHandle::N, cx, t),
            (FrameHandle::E, r, cy),
            (FrameHandle::S, cx, b),
            (FrameHandle::W, l, cy),
        ] {
            if (p[0] - x).abs() <= tolerance && (p[1] - y).abs() <= tolerance {
                return Some(h);
            }
        }
        None
    }
    fn inside(&self, p: [f64; 2]) -> bool {
        self.crop.is_some_and(|[l, t, r, b]| {
            p[0] >= l as f64 && p[0] <= r as f64 && p[1] >= t as f64 && p[1] <= b as f64
        })
    }
    fn send(&mut self, kind: draw::PointerEventType, p: [f64; 2]) -> Result<(), String> {
        let update = self
            .engine
            .process_input_with_viewport_changes(
                self.viewport,
                draw::InputEvent::Pointer(draw::PointerEvent {
                    pointer_id: 1,
                    event_type: kind,
                    device: draw::PointerDevice::Mouse,
                    position: draw::Point::new(p[0], p[1]),
                    button: matches!(
                        kind,
                        draw::PointerEventType::Down
                            | draw::PointerEventType::Up
                            | draw::PointerEventType::Cancel
                    )
                    .then_some(draw::PointerButton::Primary),
                    buttons: draw::PointerButtons(
                        if matches!(kind, draw::PointerEventType::Down)
                            | matches!(self.gesture, Some(Gesture::Object))
                        {
                            draw::PointerButtons::PRIMARY
                        } else {
                            0
                        },
                    ),
                    modifiers: self.modifiers,
                    pressure: None,
                    timestamp_ms: 0,
                }),
            )
            .map_err(error)?;
        if let draw::CursorCommand::Set(cursor) = update.interaction.cursor {
            self.cursor = Some(cursor);
        }
        Ok(())
    }
    pub fn down(&mut self, logical: [f64; 2]) -> Result<(), String> {
        self.cancel()?;
        let p = self.physical(logical);
        self.pointer = p;
        self.text_request = None;
        if let Some(handle) = self.frame_handle(p) {
            self.gesture = Some(Gesture::Frame {
                before: self.crop.unwrap(),
                start: p.map(|v| v.round() as i32),
                handle,
            });
            return Ok(());
        }
        if self.crop.is_none() {
            let start = p.map(|v| v.round() as i32);
            self.gesture = Some(Gesture::New {
                inner: drag_gesture::Gesture::new(start),
                start,
                before: None,
                moved: false,
            });
            return Ok(());
        }
        let hit = self
            .engine
            .hit_quick_selection_at(
                self.viewport,
                draw::Point::new(p[0], p[1]),
                draw::PointerButton::Primary,
            )
            .map_err(error)?;
        if self.double_click && matches!(self.tool, Tool::Select | Tool::Text) {
            if let Some(id) = self
                .engine
                .hit_text_at(self.viewport, draw::Point::new(p[0], p[1]))
                .map_err(error)?
            {
                self.engine
                    .select_element_with_viewport_changes(self.viewport, id)
                    .map_err(error)?;
                self.text_request = Some(TextRequest::Existing(id));
                return Ok(());
            }
        }
        for control in self.overlay()? {
            if let draw::OverlayDisplayItem::Rectangle(c) = control {
                let unsupported = matches!(
                    c.kind,
                    draw::UiShapeKind::SelectionRotationHandle
                        | draw::UiShapeKind::SelectionCornerRadiusHandle
                        | draw::UiShapeKind::ShapeTextHandle
                ) || (c.kind == draw::UiShapeKind::SelectionResizeHandle
                    && self.engine.selected_text_count() > 0);
                if unsupported
                    && (p[0] - c.center_x).abs() <= c.width / 2. + 2. * self.scale
                    && (p[1] - c.center_y).abs() <= c.height / 2. + 2. * self.scale
                {
                    return Err(
                        "首批原型请拖动对象，或双击文字编辑；旋转、圆角和拖拽文字字号暂未开放"
                            .into(),
                    );
                }
            }
        }
        if self.tool == Tool::Text && hit.is_none() && self.inside(p) {
            self.engine
                .clear_selection_with_viewport_changes(self.viewport)
                .map_err(error)?;
            self.text_request = Some(TextRequest::New(p));
            return Ok(());
        }
        let overlay_hit = self.overlay_hit(p)?;
        if self.tool == Tool::Select && hit.is_none() && !overlay_hit {
            self.engine
                .clear_selection_with_viewport_changes(self.viewport)
                .map_err(error)?;
            if self.inside(p) {
                self.gesture = Some(Gesture::Frame {
                    before: self.crop.unwrap(),
                    start: p.map(|v| v.round() as i32),
                    handle: FrameHandle::Move,
                });
            } else {
                let start = p.map(|v| v.round() as i32);
                self.gesture = Some(Gesture::New {
                    inner: drag_gesture::Gesture::new(start),
                    start,
                    before: self.crop,
                    moved: false,
                });
            }
            return Ok(());
        }
        if !self.inside(p) && !overlay_hit {
            return Ok(());
        }
        if self.tool == Tool::Text {
            self.engine
                .set_viewport_active_tool(self.viewport, draw::ActiveTool::Select)
                .map_err(error)?;
        }
        self.send(draw::PointerEventType::Down, p)?;
        self.gesture = Some(Gesture::Object);
        Ok(())
    }
    pub fn moved(&mut self, logical: [f64; 2], pan: bool, square: bool) -> Result<(), String> {
        let p = self.physical(logical);
        self.pointer = p;
        let q = p.map(|v| v.round() as i32);
        match &mut self.gesture {
            Some(Gesture::New {
                inner,
                start,
                moved,
                ..
            }) => {
                *moved |=
                    (q[0] - start[0]).abs().max((q[1] - start[1]).abs()) as f64 >= 3. * self.scale;
                let rect = inner.update(q, [self.width as i32, self.height as i32], pan, square);
                if *moved {
                    self.crop = rect;
                }
            }
            Some(Gesture::Frame {
                before,
                start,
                handle,
            }) => {
                let [mut l, mut t, mut r, mut b] = *before;
                let (dx, dy) = (q[0] - start[0], q[1] - start[1]);
                if (dx.abs().max(dy.abs()) as f64) < 3. * self.scale {
                    return Ok(());
                }
                match handle {
                    FrameHandle::Move => {
                        let dx = dx.clamp(-l, self.width as i32 - r);
                        let dy = dy.clamp(-t, self.height as i32 - b);
                        l += dx;
                        r += dx;
                        t += dy;
                        b += dy;
                    }
                    h => {
                        if matches!(h, FrameHandle::Nw | FrameHandle::W | FrameHandle::Sw) {
                            l = (l + dx).clamp(0, r - 2);
                        }
                        if matches!(h, FrameHandle::Ne | FrameHandle::E | FrameHandle::Se) {
                            r = (r + dx).clamp(l + 2, self.width as i32);
                        }
                        if matches!(h, FrameHandle::Nw | FrameHandle::N | FrameHandle::Ne) {
                            t = (t + dy).clamp(0, b - 2);
                        }
                        if matches!(h, FrameHandle::Sw | FrameHandle::S | FrameHandle::Se) {
                            b = (b + dy).clamp(t + 2, self.height as i32);
                        }
                    }
                }
                self.crop = Some([l, t, r, b]);
            }
            Some(Gesture::Object) => {
                let p = if let Some([l, t, r, b]) = self.crop {
                    [
                        p[0].clamp(l as f64, r as f64),
                        p[1].clamp(t as f64, b as f64),
                    ]
                } else {
                    p
                };
                self.send(draw::PointerEventType::Move, p)?;
            }
            None => {
                if self.crop.is_none() {
                    self.hover =
                        self.candidates.iter().copied().find(|[l, t, r, b]| {
                            q[0] >= *l && q[0] < *r && q[1] >= *t && q[1] < *b
                        });
                } else {
                    self.send(draw::PointerEventType::Move, p)?;
                }
            }
        }
        Ok(())
    }
    pub fn up(&mut self, logical: [f64; 2]) -> Result<(), String> {
        if matches!(self.gesture, Some(Gesture::Object)) {
            let mut p = self.physical(logical);
            if let Some([l, t, r, b]) = self.crop {
                p = [
                    p[0].clamp(l as f64, r as f64),
                    p[1].clamp(t as f64, b as f64),
                ];
            }
            self.send(draw::PointerEventType::Up, p)?;
        }
        if let Some(Gesture::New {
            moved: false,
            before,
            ..
        }) = &self.gesture
        {
            self.crop = self.hover.or(*before);
        }
        self.gesture = None;
        if let Some([l, t, r, b]) = self.crop {
            if r - l < 2 || b - t < 2 {
                self.crop = None;
            }
        }
        self.engine
            .set_viewport_active_tool(
                self.viewport,
                match self.tool {
                    Tool::Select => draw::ActiveTool::Select,
                    Tool::Rect => draw::ActiveTool::Shape,
                    Tool::Arrow => draw::ActiveTool::Arrow,
                    Tool::Text => draw::ActiveTool::Text,
                },
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn cancel(&mut self) -> Result<bool, String> {
        let Some(gesture) = self.gesture.take() else {
            return Ok(false);
        };
        match gesture {
            Gesture::New { before, .. } => self.crop = before,
            Gesture::Frame { before, .. } => self.crop = Some(before),
            Gesture::Object => self.send(draw::PointerEventType::Cancel, self.pointer)?,
        }
        Ok(true)
    }
    pub fn lost_focus(&mut self) -> Result<(), String> {
        self.cancel()?;
        self.engine
            .process_input(self.viewport, draw::InputEvent::FocusLost)
            .map_err(error)?;
        Ok(())
    }
    pub fn scene(&self) -> Result<Vec<draw::SceneDisplayItem>, String> {
        let patch = self
            .engine
            .acquire_patch(self.viewport, None)
            .map_err(error)?;
        Ok(patch
            .scene
            .ops
            .iter()
            .flat_map(|op| op.insert_items.iter().cloned())
            .collect())
    }
    pub fn overlay(&self) -> Result<Vec<draw::OverlayDisplayItem>, String> {
        let patch = self
            .engine
            .acquire_patch(self.viewport, None)
            .map_err(error)?;
        Ok(patch
            .overlay
            .ops
            .iter()
            .flat_map(|op| op.insert_items.iter().cloned())
            .collect())
    }
    fn overlay_hit(&self, p: [f64; 2]) -> Result<bool, String> {
        Ok(self.overlay()?.iter().any(|item| match item {
            draw::OverlayDisplayItem::Rectangle(r)
                if matches!(
                    r.kind,
                    draw::UiShapeKind::SelectionResizeHandle
                        | draw::UiShapeKind::ArrowEndpointHandle
                        | draw::UiShapeKind::ArrowFocusHandle
                ) =>
            {
                (p[0] - r.center_x).abs() <= r.width / 2. + 3. * self.scale
                    && (p[1] - r.center_y).abs() <= r.height / 2. + 3. * self.scale
            }
            _ => false,
        }))
    }
    pub fn text_style(&self) -> Result<draw::TextStyle, String> {
        Ok(self
            .engine
            .viewport_style_toolbar_state(self.viewport)
            .map_err(error)?
            .text_style)
    }
    pub fn commit_text(
        &mut self,
        target: draw::TextCommitTarget,
        origin: [f64; 2],
        text: String,
        layout: draw::TextLayoutSize,
        style: draw::TextStyle,
    ) -> Result<(), String> {
        let (w, h) = (layout.width(), layout.height());
        self.engine
            .commit_text_draft_with_viewport_changes(
                self.viewport,
                draw::TextDraftCommit::new(
                    target,
                    draw::Point::new(origin[0] + w / 2., origin[1] + h / 2.),
                    text,
                    layout,
                    style,
                    true,
                    false,
                ),
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn set_color(&mut self, color: [u8; 4]) -> Result<(), String> {
        self.color = color;
        let state = self
            .engine
            .viewport_style_toolbar_state(self.viewport)
            .map_err(error)?;
        let mut style = state.shape_style;
        style.stroke = rgba(color);
        let arrow_selected=self.engine.selected_ids().iter().any(|id|self.scene().is_ok_and(|scene|scene.iter().any(|item|matches!(item,draw::SceneDisplayItem::Arrow(a) if a.id.index==id.index&&a.id.generation==id.generation))));
        let kind = if self.tool == Tool::Arrow || arrow_selected {
            draw::ShapeKind::Arrow
        } else {
            draw::ShapeKind::Rectangle
        };
        // Select mutates the selected object's supported stroke; drawing tools update their creation style.
        self.engine
            .set_viewport_shape_style_patch(
                self.viewport,
                draw::ShapeStylePatch {
                    kind,
                    style,
                    properties: snow_draw_engine_editor::SHAPE_STYLE_PROPERTY_STROKE,
                },
            )
            .map_err(error)?;
        let mut text = state.text_style;
        text.color = rgba(color);
        self.engine
            .set_viewport_text_style(self.viewport, text, &[])
            .map_err(error)?;
        Ok(())
    }
    pub fn nudge_crop(&mut self, key: &str, large: bool) -> Result<(), String> {
        let Some([l, t, r, b]) = self.crop else {
            return Ok(());
        };
        if !self.engine.selected_ids().is_empty() {
            let key_code = match key {
                "left" => draw::KeyCode::ArrowLeft,
                "right" => draw::KeyCode::ArrowRight,
                "up" => draw::KeyCode::ArrowUp,
                "down" => draw::KeyCode::ArrowDown,
                _ => return Ok(()),
            };
            self.engine
                .process_input(
                    self.viewport,
                    draw::InputEvent::Key(draw::KeyEvent {
                        event_type: draw::KeyEventType::KeyDown,
                        key_code,
                        modifiers: draw::Modifiers {
                            shift: large,
                            ..Default::default()
                        },
                        repeat: false,
                    }),
                )
                .map_err(error)?;
        } else {
            let code = match key {
                "left" => 0x25,
                "up" => 0x26,
                "right" => 0x27,
                "down" => 0x28,
                _ => return Ok(()),
            };
            if let Some([x, y]) = drag_gesture::cursor_step(
                [l, t],
                [
                    0,
                    0,
                    self.width as i32 - (r - l) + 1,
                    self.height as i32 - (b - t) + 1,
                ],
                code,
                large,
            ) {
                self.crop = Some([x, y, x + (r - l), y + (b - t)]);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Session, Tool};
    use snow_draw_engine::SceneDisplayItem;
    fn drag(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
        s.down(a).unwrap();
        s.moved(b, false, false).unwrap();
        s.up(b).unwrap();
    }
    #[test]
    fn logical_input_maps_once_to_physical_and_crop_normalizes_all_directions() {
        for scale in [1., 1.5, 2.] {
            let mut s = Session::new(600, 400, scale).unwrap();
            assert_eq!(s.physical([12., 18.]), [12. * scale, 18. * scale]);
            drag(&mut s, [180., 120.], [30., 20.]);
            assert_eq!(
                s.crop,
                Some([
                    (30. * scale) as i32,
                    (20. * scale) as i32,
                    (180. * scale) as i32,
                    (120. * scale) as i32
                ])
            );
        }
    }
    #[test]
    fn crop_pan_uses_original_snapshot_and_cancel_restores_it() {
        let mut s = Session::new(600, 400, 1.).unwrap();
        drag(&mut s, [20., 20.], [300., 250.]);
        let original = s.crop;
        s.down([200., 200.]).unwrap();
        s.moved([500., 350.], false, false).unwrap();
        assert_ne!(s.crop, original);
        assert!(s.cancel().unwrap());
        assert_eq!(s.crop, original);
        s.down([200., 200.]).unwrap();
        s.moved([210., 210.], false, false).unwrap();
        s.up([210., 210.]).unwrap();
        assert_eq!(s.crop, Some([30, 30, 310, 260]));
    }
    #[test]
    fn rectangle_uses_real_engine_history_and_pointer_cancel_preserves_redo() {
        let mut s = Session::new(600, 400, 1.).unwrap();
        drag(&mut s, [10., 10.], [590., 390.]);
        s.set_tool(Tool::Rect).unwrap();
        drag(&mut s, [60., 60.], [180., 140.]);
        let patch = s.engine.acquire_patch(s.viewport, None).unwrap();
        assert_eq!(
            patch
                .scene
                .ops
                .iter()
                .flat_map(|o| &o.insert_items)
                .filter(|i| matches!(i, SceneDisplayItem::Rectangle(_)))
                .count(),
            1
        );
        s.engine.undo_with_viewport_changes().unwrap();
        assert!(s.engine.history_state().can_redo);
        s.down([260., 200.]).unwrap();
        s.moved([320., 240.], false, false).unwrap();
        assert!(s.cancel().unwrap());
        assert!(s.engine.history_state().can_redo);
        s.engine.redo_with_viewport_changes().unwrap();
        assert!(s.engine.history_state().can_undo);
    }
}

#[cfg(test)]
mod text_contract_tests {
    use super::Session;
    use snow_draw_engine::{SceneDisplayItem, TextCommitTarget, TextLayoutSize};
    #[test]
    fn text_reentry_keeps_top_left_and_empty_commit_is_undoable() {
        let mut s = Session::new(600, 400, 1.5).unwrap();
        let style = s.text_style().unwrap();
        s.commit_text(
            TextCommitTarget::New,
            [45., 60.],
            "中文\nText".into(),
            TextLayoutSize::with_content(150., 88., 150., 88.),
            style.clone(),
        )
        .unwrap();
        let text = s
            .scene()
            .unwrap()
            .into_iter()
            .find_map(|i| {
                if let SceneDisplayItem::Text(t) = i {
                    Some(t)
                } else {
                    None
                }
            })
            .unwrap();
        assert!((text.center_x - text.width / 2. - 45.).abs() < 0.01);
        assert!((text.center_y - text.height / 2. - 60.).abs() < 0.01);
        let id = s
            .engine
            .selected_ids()
            .first()
            .copied()
            .unwrap_or(snow_draw_engine::ElementId {
                index: text.id.index,
                generation: text.id.generation,
            });
        s.commit_text(
            TextCommitTarget::Existing(id),
            [45., 60.],
            String::new(),
            TextLayoutSize::with_content(1., 44., 1., 44.),
            style,
        )
        .unwrap();
        assert!(s.scene().unwrap().is_empty());
        s.engine.undo_with_viewport_changes().unwrap();
        assert!(s
            .scene()
            .unwrap()
            .iter()
            .any(|i| matches!(i,SceneDisplayItem::Text(t) if t.text=="中文\nText")));
    }
}
