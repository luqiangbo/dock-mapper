//! Ephemeral opaque whiteboard. Reuses GPUI annotation model and rasterization, never captures the desktop.
use super::{
    annotations::{
        rasterize_annotations_onto_crop, translate_annotation, Annotation, AnnotationShape,
        AnnotationStack,
    },
    screenshot_overlay::paint_annotation_live,
};
use dock_mapper_core::{
    screenshot::{
        capture_limits::{self, BoundedOutput, Lease, MAX_OUTPUT_BYTES},
        clipboard,
    },
    AppContext as CoreContext,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    theme::ActiveTheme,
    Disableable,
};
use gpui_kit::{prelude::FluentBuilder, *};
use image::{ImageEncoder, RgbaImage};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pen,
    Rect,
}
struct BoardDocument {
    stack: AnnotationStack,
    draft: Option<Annotation>,
    width: u32,
    height: u32,
    tool: Tool,
    color: [u8; 4],
    message: String,
}
impl BoardDocument {
    fn new(width: u32, height: u32) -> Self {
        Self {
            stack: AnnotationStack::default(),
            draft: None,
            width,
            height,
            tool: Tool::Pen,
            color: [220, 30, 40, 255],
            message: String::new(),
        }
    }
    fn point(&self, p: (f32, f32)) -> (f32, f32) {
        (
            p.0.clamp(0., self.width as f32),
            p.1.clamp(0., self.height as f32),
        )
    }
    fn total_points(&self) -> usize {
        self.stack
            .items()
            .iter()
            .map(|a| {
                if let AnnotationShape::Pen { points } = &a.shape {
                    points.len()
                } else {
                    2
                }
            })
            .sum()
    }
    fn begin(&mut self, p: (f32, f32)) {
        self.draft = None;
        if self.stack.items().len() >= 64 || self.total_points() >= 8191 {
            self.message = "达到画布对象/点数上限；请撤销或清屏".into();
            return;
        }
        self.message.clear();
        let (x, y) = self.point(p);
        let shape = if self.tool == Tool::Pen {
            AnnotationShape::Pen {
                points: vec![(x, y)],
            }
        } else {
            AnnotationShape::Rect {
                x0: x,
                y0: y,
                x1: x,
                y1: y,
                round: false,
            }
        };
        self.draft = Some(Annotation::new(0, shape, self.color, 3.));
    }
    fn move_to(&mut self, p: (f32, f32)) {
        let (x, y) = self.point(p);
        let remaining = 8192usize.saturating_sub(self.total_points());
        if let Some(draft) = &mut self.draft {
            match &mut draft.shape {
                AnnotationShape::Pen { points } => {
                    if points.len() < 2048
                        && points.len() < remaining
                        && points
                            .last()
                            .is_none_or(|last| (last.0 - x).abs() + (last.1 - y).abs() >= 0.5)
                    {
                        points.push((x, y));
                    }
                }
                AnnotationShape::Rect { x1, y1, .. } => {
                    *x1 = x;
                    *y1 = y;
                }
                _ => {}
            }
        }
    }
    fn end(&mut self, commit: bool) {
        if let Some(draft) = self.draft.take() {
            if commit {
                let valid = match &draft.shape {
                    AnnotationShape::Pen { points } => points.len() > 1,
                    AnnotationShape::Rect { x0, y0, x1, y1, .. } => {
                        (x0 - x1).abs() >= 1. && (y0 - y1).abs() >= 1.
                    }
                    _ => false,
                };
                if valid {
                    self.stack.push(draft);
                }
            }
        }
    }
    fn clear(&mut self) {
        self.end(false);
        let ids = self.stack.items().iter().map(|a| a.id).collect::<Vec<_>>();
        self.stack.remove_ids(&ids, false, 1);
    }
    #[cfg(test)]
    fn image(&self) -> RgbaImage {
        let mut image =
            RgbaImage::from_pixel(self.width, self.height, image::Rgba([255, 255, 255, 255]));
        rasterize_annotations_onto_crop(&mut image, self.stack.items(), 0, 0, 1.);
        image
    }
}
#[derive(Clone)]
struct Snapshot {
    bytes: Arc<Vec<u8>>,
    version: u64,
}
pub struct WhiteboardView {
    ctx: Arc<CoreContext>,
    doc: BoardDocument,
    focus: FocusHandle,
    _activation: Subscription,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    closed: Arc<AtomicBool>,
    busy: bool,
    status: String,
    cached: Option<Snapshot>,
    saved_path: Option<PathBuf>,
    _budget: Option<Arc<Lease>>,
}
impl WhiteboardView {
    pub fn new(
        ctx: Arc<CoreContext>,
        width: u32,
        height: u32,
        budget: Result<Lease, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.doc.end(false);
                cx.notify();
            }
        });
        let status=budget.as_ref().err().map(|e|format!("白板预算不足：{e}；关闭其他采集/画布后重试启动")).unwrap_or_else(||"本次为空白画布；退出丢弃未保存内容。清屏可撤销，不删除历史文件。PNG固定像素尺寸，不含工具栏。".into());
        Self {
            ctx,
            doc: BoardDocument::new(width, height),
            focus,
            _activation: activation,
            bounds: Rc::new(Cell::new(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(width as f32), px(height as f32)),
            })),
            closed: Arc::new(AtomicBool::new(false)),
            busy: false,
            status,
            cached: None,
            saved_path: None,
            _budget: budget.ok().map(Arc::new),
        }
    }
    fn pointer(&self, p: Point<Pixels>) -> (f32, f32) {
        let origin = self.bounds.get().origin;
        (f32::from(p.x - origin.x), f32::from(p.y - origin.y))
    }
    fn close(&mut self, window: &mut Window) {
        self.closed.store(true, Ordering::Release);
        self.doc.end(false);
        window.remove_window();
    }
    fn snapshot(&mut self, copy: bool, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self._budget.is_none() {
            return;
        }
        self.doc.end(true);
        let cached = if retry { self.cached.clone() } else { None };
        let image = if cached.is_none() {
            Some((
                self.doc.width,
                self.doc.height,
                self.doc.stack.items().to_vec(),
            ))
        } else {
            None
        };
        let version = cached
            .as_ref()
            .map(|s| s.version)
            .unwrap_or(self.doc.stack.revision());
        self.busy = true;
        self.status = format!("正在处理快照 v{version}；关闭将取消后续输出");
        let ctx = self.ctx.clone();
        let rt = ctx.tokio_rt.clone();
        let closed = self.closed.clone();
        let budget = self._budget.clone();
        let handle = window.window_handle();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let encoded = rt
                .spawn_blocking(move || {
                    let _budget = budget;
                    if closed.load(Ordering::Acquire) {
                        return Err("白板已关闭".to_string());
                    }
                    if let Some(snapshot) = cached {
                        return Ok(snapshot.bytes);
                    }
                    let (width, height, items) = image.ok_or("没有快照像素")?;
                    let mut image =
                        RgbaImage::from_pixel(width, height, image::Rgba([255, 255, 255, 255]));
                    rasterize_annotations_onto_crop(&mut image, &items, 0, 0, 1.);
                    let mut output = BoundedOutput {
                        bytes: vec![],
                        limit: MAX_OUTPUT_BYTES,
                        cancelled: &closed,
                    };
                    image::codecs::png::PngEncoder::new(&mut output)
                        .write_image(
                            image.as_raw(),
                            image.width(),
                            image.height(),
                            image::ExtendedColorType::Rgba8,
                        )
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>(Arc::new(output.bytes))
                })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.closed.load(Ordering::Acquire) {
                        return;
                    }
                    this.busy = false;
                    match encoded {
                        Ok(Ok(bytes)) => {
                            let snapshot = Snapshot { bytes, version };
                            this.cached = Some(snapshot.clone());
                            this.output(snapshot, copy, window, cx);
                        }
                        Ok(Err(e)) => {
                            this.status = format!("快照失败：{e}；画布保留，可重试");
                            cx.notify();
                        }
                        Err(_) => {
                            this.status = "快照任务异常；画布保留，可重试".into();
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }
    fn output(
        &mut self,
        snapshot: Snapshot,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.status = if copy {
            "正在复制快照…".into()
        } else {
            "请选择 PNG 路径；取消会保留该版本快照供重试".into()
        };
        let rt = self.ctx.tokio_rt.clone();
        let closed = self.closed.clone();
        let budget = self._budget.clone();
        let handle = window.window_handle();
        let version = snapshot.version;
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = rt
                .spawn_blocking(move || {
                    let _budget = budget;
                    if closed.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    if copy {
                        clipboard::write_png(&snapshot.bytes)?;
                        return Ok(Some(None));
                    }
                    let Some(path) = rfd::FileDialog::new()
                        .set_file_name("dockmapper-whiteboard.png")
                        .add_filter("PNG", &["png"])
                        .save_file()
                    else {
                        return Ok(None);
                    };
                    if closed.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    dock_mapper_core::config::write_atomic_file(&path, &snapshot.bytes)?;
                    Ok::<_, String>(Some(Some(path)))
                })
                .await;
            let _ = cx.update_window(handle, |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.closed.load(Ordering::Acquire) {
                        return;
                    }
                    this.busy = false;
                    match result {
                        Ok(Ok(Some(path))) => {
                            this.status = if let Some(path) = path {
                                this.saved_path = Some(path.clone());
                                format!(
                                    "已保存快照 v{version}：{}；画布仍可继续绘制",
                                    path.display()
                                )
                            } else {
                                format!("已复制快照 v{version}；画布保留")
                            };
                        }
                        Ok(Ok(None)) => {
                            this.status =
                                format!("已取消保存，快照 v{version} 保留；可重试保存同一版本")
                        }
                        Ok(Err(e)) => {
                            this.status =
                                format!("输出失败：{e}；快照 v{version} 和画布保留，可重试")
                        }
                        Err(_) => this.status = "输出任务异常；快照及画布保留".into(),
                    };
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}
impl Drop for WhiteboardView {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}
impl Render for WhiteboardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut annotations = self.doc.stack.items().to_vec();
        if let Some(draft) = &self.doc.draft {
            annotations.push(draft.clone());
        }
        let bounds = self.bounds.clone();
        let width = self.doc.width;
        let height = self.doc.height;
        let area = canvas(
            move |rect, _, _| {
                bounds.set(rect);
            },
            move |rect, _, window, _| {
                for annotation in &annotations {
                    let mut ann = annotation.clone();
                    translate_annotation(
                        &mut ann,
                        f32::from(rect.origin.x),
                        f32::from(rect.origin.y),
                    );
                    paint_annotation_live(window, &ann, &[], width, height, 1., None);
                }
            },
        )
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(theme.background)
            .text_color(theme.foreground)
            .track_focus(&self.focus)
            .key_context("Whiteboard")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.to_ascii_lowercase();
                let ctrl = event.keystroke.modifiers.control;
                match key.as_str() {
                    "escape" => {
                        if this.doc.draft.is_some() {
                            this.doc.end(false);
                        } else {
                            this.close(window);
                        }
                    }
                    "z" if ctrl => {
                        this.doc.end(false);
                        this.doc.stack.undo();
                    }
                    "y" if ctrl => {
                        this.doc.end(false);
                        this.doc.stack.redo();
                    }
                    "s" if ctrl => this.snapshot(false, false, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(self._budget.is_none(), |d| {
                        d.child(Button::new("board-start-retry").label("重试启动").on_click(
                            cx.listener(|this, _, _, cx| {
                                match capture_limits::reserve_canvas() {
                                    Ok(lease) => {
                                        this._budget = Some(Arc::new(lease));
                                        this.status = "白板已就绪，本次为空白画布".into();
                                    }
                                    Err(e) => this.status = e,
                                }
                                cx.notify();
                            }),
                        ))
                    })
                    .child(Button::new("board-pen").label("画笔").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.doc.end(false);
                            this.doc.tool = Tool::Pen;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("board-rect")
                            .label("矩形")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.doc.end(false);
                                this.doc.tool = Tool::Rect;
                                cx.notify();
                            })),
                    )
                    .children(
                        [
                            ("红", [220, 30, 40, 255]),
                            ("蓝", [20, 80, 210, 255]),
                            ("黑", [20, 20, 20, 255]),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (label, color))| {
                            Button::new(("board-color", index))
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.doc.color = color;
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(
                        Button::new("board-undo")
                            .label("撤销")
                            .disabled(!self.doc.stack.can_undo())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.doc.end(false);
                                this.doc.stack.undo();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("board-redo")
                            .label("重做")
                            .disabled(!self.doc.stack.can_redo())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.doc.end(false);
                                this.doc.stack.redo();
                                cx.notify();
                            })),
                    )
                    .child(Button::new("board-clear").label("清屏（可撤销）").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.doc.clear();
                            cx.notify();
                        }),
                    ))
                    .child(
                        Button::new("board-exit")
                            .label("退出 / Esc")
                            .on_click(cx.listener(|this, _, window, _| this.close(window))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("board-save")
                            .primary()
                            .label("保存当前 PNG 快照")
                            .disabled(self.busy || self._budget.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.snapshot(false, false, window, cx)
                            })),
                    )
                    .child(
                        Button::new("board-copy")
                            .label("复制当前快照")
                            .disabled(self.busy || self._budget.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.snapshot(true, false, window, cx)
                            })),
                    )
                    .when(self.cached.is_some(), |d| {
                        d.child(
                            Button::new("board-retry")
                                .label("重试保存上次快照")
                                .disabled(self.busy || self._budget.is_none())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.snapshot(false, true, window, cx)
                                })),
                        )
                    })
                    .when(self.saved_path.is_some(), |d| {
                        d.child(
                            Button::new("board-open").label("打开已保存 PNG").on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Some(path) = &this.saved_path {
                                        if let Err(e) =
                                            dock_mapper_native_win::shell::open_external_url(
                                                &path.to_string_lossy(),
                                            )
                                        {
                                            this.status = e;
                                            cx.notify();
                                        }
                                    }
                                }),
                            ),
                        )
                    }),
            )
            .child(div().text_xs().child(format!(
                "工具：{} · PNG {}×{}（不随系统缩放变化）；不采集桌面、不自动写截图历史。{} {}",
                if self.doc.tool == Tool::Pen {
                    "画笔"
                } else {
                    "矩形"
                },
                width,
                height,
                self.status,
                self.doc.message
            )))
            .child(
                div()
                    .relative()
                    .w(px(width as f32))
                    .h(px(height as f32))
                    .overflow_hidden()
                    .bg(rgb(0xffffff))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if this._budget.is_none() {
                                return;
                            }
                            this.focus.focus(window, cx);
                            let p = this.pointer(event.position);
                            this.doc.begin(p);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        if this.doc.draft.is_some() {
                            if event.pressed_button == Some(MouseButton::Left) {
                                let p = this.pointer(event.position);
                                this.doc.move_to(p);
                            } else {
                                this.doc.end(false);
                            }
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.doc.end(true);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.doc.end(true);
                            cx.notify();
                        }),
                    )
                    .child(area),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::{BoardDocument, Tool};
    #[test]
    fn clear_is_one_undo_and_reentry_is_blank_with_same_snapshot_coordinates() {
        let mut board = BoardDocument::new(80, 60);
        board.begin((5., 10.));
        board.move_to((70., 10.));
        board.end(true);
        let image = board.image();
        assert_ne!(image.get_pixel(30, 10).0, [255; 4]);
        board.clear();
        assert_eq!(board.image().get_pixel(30, 10).0, [255; 4]);
        assert!(board.stack.undo());
        assert_eq!(board.image(), image);
        let fresh = BoardDocument::new(80, 60);
        assert!(fresh.stack.items().is_empty());
        assert_eq!(fresh.image().get_pixel(30, 10).0, [255; 4]);
    }
    #[test]
    fn cancelled_gestures_preserve_redo_and_point_limits_bound_snapshots() {
        let mut board = BoardDocument::new(80, 60);
        board.tool = Tool::Rect;
        board.begin((-10., -10.));
        board.move_to((100., 100.));
        board.end(true);
        assert!(board.stack.undo());
        board.begin((1., 1.));
        board.move_to((20., 20.));
        board.end(false);
        assert!(board.stack.redo());
        assert_eq!(board.stack.items().len(), 1);
        board.tool = Tool::Pen;
        board.begin((1., 1.));
        for i in 0..5000 {
            board.move_to(((i % 80) as f32, (i % 60) as f32));
        }
        board.end(true);
        assert!(board.total_points() <= 2050);
    }
}
