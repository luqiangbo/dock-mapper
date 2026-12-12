use super::{
    export,
    session::{FrameHandle, Tool},
    text::TextLayout,
    CommunityCaptureView,
};
use crate::windows::screenshot_overlay::paint_annotation_live;
use gpui_kit::*;
use snow_draw_engine as draw;

pub(super) struct EditorCanvas {
    pub view: Entity<CommunityCaptureView>,
}
impl Element for EditorCanvas {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        Some("community-canvas".into())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.view
            .update(cx, |view, cx| view.paint_canvas(bounds, window, cx));
        let view = self.view.clone();
        let hit = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || !hit.is_hovered(window) {
                return;
            }
            view.update(cx, |v, cx| {
                if ev.button == MouseButton::Right {
                    v.cancel_or_close(window, cx);
                } else if ev.button == MouseButton::Left {
                    v.pointer_down(ev, window, cx);
                    if v.session.active() || v.edit.as_ref().is_some_and(|e| e.selecting) {
                        window.capture_pointer(hit.id);
                    }
                }
            });
            cx.stop_propagation();
        });
        let view = self.view.clone();
        let hit = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase.bubble() && hit.is_hovered(window) {
                view.update(cx, |v, cx| v.pointer_move(ev, window, cx));
            }
        });
        let view = self.view.clone();
        let hit = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
            if phase.bubble() && ev.button == MouseButton::Left && hit.is_hovered(window) {
                view.update(cx, |v, cx| v.pointer_up(ev, window, cx));
                window.release_pointer();
                cx.stop_propagation();
            }
        });
        if self.view.read(cx).edit.is_some() {
            let focus = self.view.read(cx).focus.clone();
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
    }
}
fn rect(origin: Point<Pixels>, l: f64, t: f64, r: f64, b: f64, scale: f64) -> Bounds<Pixels> {
    Bounds::new(
        origin + point(px((l / scale) as f32), px((t / scale) as f32)),
        size(px(((r - l) / scale) as f32), px(((b - t) / scale) as f32)),
    )
}
fn outline(window: &mut Window, b: Bounds<Pixels>, color: Hsla, width: f32) {
    let l = f32::from(b.left());
    let t = f32::from(b.top());
    let r = f32::from(b.right());
    let bottom = f32::from(b.bottom());
    for (x, y, w, h) in [
        (l, t, r - l, width),
        (l, bottom - width, r - l, width),
        (l, t, width, bottom - t),
        (r - width, t, width, bottom - t),
    ] {
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.)))),
            color,
        ));
    }
}
impl CommunityCaptureView {
    pub(super) fn paint_canvas(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.canvas_origin = bounds.origin;
        let scale = self.session.scale;
        let crop = self.session.crop;
        let shade = rgba(0x00000070);
        if let Some([l, t, r, b]) = crop {
            for [x0, y0, x1, y1] in [
                [0, 0, self.capture.image_width as i32, t],
                [
                    0,
                    b,
                    self.capture.image_width as i32,
                    self.capture.image_height as i32,
                ],
                [0, t, l, b],
                [r, t, self.capture.image_width as i32, b],
            ] {
                window.paint_quad(fill(
                    rect(
                        bounds.origin,
                        x0 as f64,
                        y0 as f64,
                        x1 as f64,
                        y1 as f64,
                        scale,
                    ),
                    shade,
                ));
            }
        } else {
            window.paint_quad(fill(bounds, shade));
            if let Some([l, t, r, b]) = self.session.hover {
                outline(
                    window,
                    rect(bounds.origin, l as f64, t as f64, r as f64, b as f64, scale),
                    rgb(0x1677ff).into(),
                    2.,
                );
            }
        }
        let scene = match self.session.scene() {
            Ok(s) => s,
            Err(e) => {
                self.paint_error(e, cx);
                return;
            }
        };
        let skip = self.edit.as_ref().and_then(|e| match e.target {
            draw::TextCommitTarget::Existing(id) => Some(id),
            _ => None,
        });
        let annotations = match export::annotations(&scene, scale, skip) {
            Ok(a) => a,
            Err(e) => {
                self.paint_error(e, cx);
                return;
            }
        };
        if let Some([l, t, r, b]) = crop {
            let clip = rect(bounds.origin, l as f64, t as f64, r as f64, b as f64, scale);
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                for annotation in &annotations {
                    if !matches!(
                        annotation.shape,
                        crate::windows::annotations::AnnotationShape::Text { .. }
                    ) {
                        paint_annotation_live(
                            window,
                            annotation,
                            &self.bgra,
                            self.capture.image_width,
                            self.capture.image_height,
                            scale as f32,
                            None,
                        );
                    }
                }
                for item in &scene {
                    if let draw::SceneDisplayItem::Text(t) = item {
                        if skip.is_some_and(|id| {
                            id.index == t.id.index && id.generation == t.id.generation
                        }) {
                            continue;
                        }
                        let mut style = self.session.engine.style_defaults().editor.text.clone();
                        style.color = t.color;
                        style.font_size = t.font_size;
                        style.font_family = t.font_family.clone();
                        style.bold = t.bold;
                        style.opacity = t.opacity;
                        let layout = TextLayout::new(&t.text, &style, scale, window);
                        let origin = bounds.origin
                            + point(
                                px(((t.center_x - t.width / 2.) / scale) as f32),
                                px(((t.center_y - t.height / 2.) / scale) as f32),
                            );
                        if let Err(e) = layout.paint(origin, window, cx) {
                            self.paint_error(e, cx);
                        }
                    }
                }
                if let Some(edit) = &mut self.edit {
                    edit.window_origin = bounds.origin
                        + point(
                            px((edit.origin[0] / scale) as f32),
                            px((edit.origin[1] / scale) as f32),
                        );
                    for selected in edit
                        .layout
                        .ranges(edit.buffer.selection(), edit.window_origin)
                    {
                        if !edit.buffer.selection().is_empty() {
                            window.paint_quad(fill(selected, rgba(0x1677ff55)));
                        }
                    }
                    if let Some(marked) = edit.buffer.marked.clone() {
                        for range in edit.layout.ranges(marked, edit.window_origin) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(range.left(), range.bottom() - px(1.)),
                                    size(range.size.width, px(1.)),
                                ),
                                rgb(0x1677ff),
                            ));
                        }
                    }
                    let result = edit.layout.paint(edit.window_origin, window, cx);
                    if self.focus.is_focused(window) && edit.buffer.selection().is_empty() {
                        window.paint_quad(fill(
                            Bounds::new(
                                edit.window_origin + edit.layout.position(edit.buffer.caret),
                                size(px(1.5), px(edit.layout.line_height)),
                            ),
                            rgb(0x1677ff),
                        ));
                    }
                    if let Err(e) = result {
                        self.paint_error(e, cx);
                    }
                }
            });
            if self.edit.is_none() {
                match self.session.overlay() {
                    Ok(items) => {
                        for item in items {
                            if let draw::OverlayDisplayItem::Rectangle(q) = item {
                                if q.kind == draw::UiShapeKind::SelectionResizeHandle
                                    && self.session.engine.selected_text_count() > 0
                                {
                                    continue;
                                }
                                if matches!(
                                    q.kind,
                                    draw::UiShapeKind::SelectionFrame
                                        | draw::UiShapeKind::SelectionMultiFrame
                                        | draw::UiShapeKind::TextActualFrame
                                        | draw::UiShapeKind::SelectionResizeHandle
                                        | draw::UiShapeKind::ArrowEndpointHandle
                                        | draw::UiShapeKind::ArrowFocusHandle
                                ) {
                                    let bounds = rect(
                                        bounds.origin,
                                        q.center_x - q.width / 2.,
                                        q.center_y - q.height / 2.,
                                        q.center_x + q.width / 2.,
                                        q.center_y + q.height / 2.,
                                        scale,
                                    );
                                    if matches!(
                                        q.kind,
                                        draw::UiShapeKind::SelectionResizeHandle
                                            | draw::UiShapeKind::ArrowEndpointHandle
                                            | draw::UiShapeKind::ArrowFocusHandle
                                    ) {
                                        window.paint_quad(fill(bounds, rgb(0xffffff)));
                                    }
                                    outline(window, bounds, rgb(0x1677ff).into(), 1.);
                                }
                            }
                        }
                    }
                    Err(e) => self.paint_error(e, cx),
                }
            }
            outline(window, clip, rgb(0x1677ff).into(), 1.);
            for (x, y) in [
                (l, t),
                ((l + r) / 2, t),
                (r, t),
                (r, (t + b) / 2),
                (r, b),
                ((l + r) / 2, b),
                (l, b),
                (l, (t + b) / 2),
            ] {
                let center = bounds.origin
                    + point(px((x as f64 / scale) as f32), px((y as f64 / scale) as f32));
                let handle = Bounds::centered_at(center, size(px(7.), px(7.)));
                window.paint_quad(fill(handle, rgb(0xffffff)));
                outline(window, handle, rgb(0x1677ff).into(), 1.);
            }
        }
        if crop.is_none() || self.session.crop_changing() {
            self.paint_loupe(bounds.origin, window, cx);
        }
    }
    fn paint_error(&mut self, error: String, cx: &mut Context<Self>) {
        if self.status != error {
            self.status = error;
            cx.notify();
        }
    }
    fn paint_loupe(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = self.session.scale;
        let [px_x, px_y] = self.session.physical(self.pointer);
        let dpi = (96. * scale).round() as u32;
        let [l, t, r, b] = super::session::loupe_layout::place_with_height(
            [
                0,
                0,
                self.capture.image_width as i32,
                self.capture.image_height as i32,
            ],
            [px_x as i32, px_y as i32],
            self.session.crop,
            dpi,
            82,
        );
        let box_bounds = rect(origin, l as f64, t as f64, r as f64, b as f64, scale);
        window.paint_quad(fill(box_bounds, rgba(0x202328f5)));
        outline(window, box_bounds, rgb(0x71717a).into(), 1.);
        let start = box_bounds.origin + point(px(8.), px(8.));
        let cell = 5_f32;
        for yy in -5..=5 {
            for xx in -5..=5 {
                let x = (px_x as i32 + xx).clamp(0, self.capture.image_width as i32 - 1);
                let y = (px_y as i32 + yy).clamp(0, self.capture.image_height as i32 - 1);
                let i = (y as usize * self.capture.image_width as usize + x as usize) * 4;
                let color = rgba(
                    ((self.bgra[i + 2] as u32) << 24)
                        | ((self.bgra[i + 1] as u32) << 16)
                        | ((self.bgra[i] as u32) << 8)
                        | 255,
                );
                window.paint_quad(fill(
                    Bounds::new(
                        start + point(px((xx + 5) as f32 * cell), px((yy + 5) as f32 * cell)),
                        size(px(cell), px(cell)),
                    ),
                    color,
                ));
            }
        }
        outline(
            window,
            Bounds::new(start + point(px(25.), px(25.)), size(px(5.), px(5.))),
            rgb(0x1677ff).into(),
            1.,
        );
        let x = (px_x as u32).min(self.capture.image_width - 1);
        let y = (px_y as u32).min(self.capture.image_height - 1);
        let i = (y as usize * self.capture.image_width as usize + x as usize) * 4;
        let text = format!(
            "#{:02X}{:02X}{:02X}\n{}, {}",
            self.bgra[i + 2],
            self.bgra[i + 1],
            self.bgra[i],
            x,
            y
        );
        let mut style = self.session.engine.style_defaults().editor.text.clone();
        style.font_size = 11. * scale;
        style.color = draw::ColorRgba8 {
            r: 240,
            g: 240,
            b: 245,
            a: 255,
        };
        let layout = TextLayout::new(&text, &style, scale, window);
        let _ = layout.paint(start + point(px(65.), px(7.)), window, cx);
    }
    pub(super) fn cursor_style(&self) -> CursorStyle {
        if self.edit.is_some() || self.session.tool == Tool::Text {
            return CursorStyle::IBeam;
        }
        if let Some(h) = self
            .session
            .frame_handle(self.session.physical(self.pointer))
        {
            return match h {
                FrameHandle::Nw | FrameHandle::Se => CursorStyle::ResizeUpLeftDownRight,
                FrameHandle::Ne | FrameHandle::Sw => CursorStyle::ResizeUpRightDownLeft,
                FrameHandle::N | FrameHandle::S => CursorStyle::ResizeUpDown,
                _ => CursorStyle::ResizeLeftRight,
            };
        }
        match self.session.cursor {
            Some(
                draw::CursorStyle::Move | draw::CursorStyle::Grab | draw::CursorStyle::Grabbing,
            ) => CursorStyle::OpenHand,
            _ => {
                if self.session.crop.is_none() {
                    CursorStyle::Crosshair
                } else {
                    CursorStyle::Arrow
                }
            }
        }
    }
}
