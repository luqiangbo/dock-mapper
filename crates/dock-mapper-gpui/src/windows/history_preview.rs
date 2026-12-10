//! Native GPUI Screenshot History Preview Window (zero custom protocol / zero WebView2).
//!
//! V3 Architecture (P3-01 / P3-02 / P3-03 / P3-04):
//! - Strictly separates `requested_index` from `displayed: Option<DisplayedFrame>` so title and
//!   all output actions (Copy / OCR / Pin / Save As) always operate on the actually visible image.
//! - Loads & decodes images asynchronously off the UI thread with monotonic `load_generation`;
//!   stale/slow responses never overwrite a newer navigation, and failures preserve the previous
//!   frame with an explicit Alert + "Retry <failed_id>" button.
//! - OCR tasks verify both `ocr_generation` and currently displayed record ID before applying UI
//!   side effects (clipboard write / Sheet open), and report clipboard failure separately without
//!   falsely claiming "copied".
//! - Pure geometry module (`viewport_geo`) computes real measured viewport fit scale, pointer-
//!   anchored zoom (up to 800%), aspect-ratio-faithful manual sizing, and bounded pan clamping.
//! - Drag sessions end cleanly on window deactivation or mouse-up outside the viewport.

use crate::components::detail_sheets::open_ocr_result_sheet;
use crate::theme_tokens::{resolve_palette, toast_error, toast_info, toast_success};
use dock_mapper_core::{events::DomainEvent, AppContext as CoreContext};
use dock_mapper_native_win::native_pin;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonGroup, ButtonVariants},
    theme::ActiveTheme,
    Disableable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const MIN_MANUAL_ZOOM: f32 = 0.1;
pub const MAX_MANUAL_ZOOM: f32 = 8.0;

/// Pure viewport geometry calculations shared by wheel zoom, toolbar buttons, pan drag, and tests.
pub mod viewport_geo {
    use super::{MAX_MANUAL_ZOOM, MIN_MANUAL_ZOOM};

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RectF {
        pub x: f32,
        pub y: f32,
        pub w: f32,
        pub h: f32,
    }

    impl RectF {
        pub fn center(self) -> (f32, f32) {
            (self.x + self.w * 0.5, self.y + self.h * 0.5)
        }
    }

    /// Compute the effective scale used when displaying `(img_w, img_h)` with `ObjectFit::Contain`
    /// inside a viewport of size `(vp_w, vp_h)`.
    pub fn fit_scale(img_w: f32, img_h: f32, vp_w: f32, vp_h: f32) -> f32 {
        if img_w <= 0.0 || img_h <= 0.0 || vp_w <= 0.0 || vp_h <= 0.0 {
            return 1.0;
        }
        (vp_w / img_w).min(vp_h / img_h).clamp(MIN_MANUAL_ZOOM, MAX_MANUAL_ZOOM)
    }

    /// Clamp pan offset so at least a grabbable portion of the image always remains inside the viewport.
    pub fn clamp_pan(
        img_w: f32,
        img_h: f32,
        scale: f32,
        vp_w: f32,
        vp_h: f32,
        pan: (f32, f32),
    ) -> (f32, f32) {
        let rw = (img_w * scale).max(1.0);
        let rh = (img_h * scale).max(1.0);
        let keep_x = rw.min(vp_w).min(64.0);
        let keep_y = rh.min(vp_h).min(64.0);
        let max_x = ((vp_w + rw) * 0.5 - keep_x).max(0.0);
        let max_y = ((vp_h + rh) * 0.5 - keep_y).max(0.0);
        (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y))
    }

    /// Zoom around `anchor` (in window logical coordinates) while keeping the underlying image
    /// point stationary under the pointer. When `cur_zoom` is `None` (Fit mode), starts smoothly
    /// from the measured `fit_scale` instead of jumping to 100%.
    pub fn zoom_around_anchor(
        img_w: f32,
        img_h: f32,
        vp: RectF,
        cur_zoom: Option<f32>,
        cur_pan: (f32, f32),
        step_factor: f32,
        anchor: Option<(f32, f32)>,
    ) -> (f32, (f32, f32)) {
        let base = cur_zoom.unwrap_or_else(|| fit_scale(img_w, img_h, vp.w, vp.h));
        let next = (base * step_factor).clamp(MIN_MANUAL_ZOOM, MAX_MANUAL_ZOOM);
        let next = (next * 100.0).round() / 100.0;
        let next_pan = if let Some((ax, ay)) = anchor {
            let (cx_v, cy_v) = vp.center();
            let ratio = next / base.max(0.01);
            let rel_x = ax - cx_v;
            let rel_y = ay - cy_v;
            (
                rel_x - (rel_x - cur_pan.0) * ratio,
                rel_y - (rel_y - cur_pan.1) * ratio,
            )
        } else {
            cur_pan
        };
        let clamped = clamp_pan(img_w, img_h, next, vp.w, vp.h, next_pan);
        (next, clamped)
    }
}

/// P3-01: Immutable identity of the image currently rendered on screen.
/// Title, dimensions, Copy, OCR, Pin, and Save As all read strictly from this struct.
struct DisplayedFrame {
    id: String,
    index: usize,
    image: Arc<RenderImage>,
    dims: (u32, u32),
}

pub struct HistoryPreviewView {
    ctx: Arc<CoreContext>,
    ids: Vec<String>,
    /// Index currently requested by user navigation (may differ from `displayed.index` while loading or on failure)
    requested_index: usize,
    load_generation: u64,
    loading_id: Option<String>,
    /// Failed load target: `(failed_id, failed_index, error_message)`
    load_error: Option<(String, usize, String)>,
    /// Currently visible frame (preserved when navigating to a broken image)
    displayed: Option<DisplayedFrame>,
    /// `None` = Fit-to-Window; `Some(scale)` = explicit zoom (`0.1..=8.0`)
    zoom: Option<f32>,
    /// Viewport pan offset (logical pixels) used when zoomed in
    pan: (f32, f32),
    /// Active left-drag pan state: `(pointer_start, pan_start)`
    drag_pan: Option<((f32, f32), (f32, f32))>,
    /// Measured viewport content rectangle updated during paint (accurate even when toolbar wraps)
    viewport_rect: Rc<Cell<viewport_geo::RectF>>,
    is_fullscreen: bool,
    ocr_busy: bool,
    ocr_generation: u64,
    _subs: Vec<Subscription>,
}

impl HistoryPreviewView {
    pub fn new(
        ctx: Arc<CoreContext>,
        initial_id: String,
        session_ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ids: Vec<String> = if !session_ids.is_empty() {
            session_ids
        } else {
            ctx.state
                .history
                .list()
                .unwrap_or_default()
                .into_iter()
                .map(|e| e.id)
                .collect()
        };
        let index = ids.iter().position(|id| id == &initial_id).unwrap_or(0);
        // P3-04: Cancel active drag if window loses focus
        let sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.drag_pan.take().is_some() {
                cx.notify();
            }
        });
        let mut view = Self {
            ctx,
            ids,
            requested_index: index,
            load_generation: 0,
            loading_id: None,
            load_error: None,
            displayed: None,
            zoom: None,
            pan: (0.0, 0.0),
            drag_pan: None,
            viewport_rect: Rc::new(Cell::new(viewport_geo::RectF {
                x: 0.0,
                y: 48.0,
                w: 928.0,
                h: 600.0,
            })),
            is_fullscreen: false,
            ocr_busy: false,
            ocr_generation: 0,
            _subs: vec![sub],
        };
        view.request_index(index, cx);
        view
    }

    fn displayed_id(&self) -> Option<&str> {
        self.displayed.as_ref().map(|f| f.id.as_str())
    }

    /// P3-01: Request loading `target_index` off the UI thread with monotonic generation guard.
    fn request_index(&mut self, target_index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.ids.get(target_index).cloned() else {
            self.load_error = Some((String::new(), target_index, "未找到历史截图".into()));
            cx.notify();
            return;
        };
        self.requested_index = target_index;
        self.load_generation = self.load_generation.wrapping_add(1);
        let gen = self.load_generation;
        self.loading_id = Some(id.clone());
        self.load_error = None;
        cx.notify();

        let ctx_bg = self.ctx.clone();
        let rt = self.ctx.tokio_rt.clone();
        let id_bg = id.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let res = rt
                .spawn_blocking(move || {
                    let bytes = ctx_bg.state.history.image(&id_bg)?;
                    decode_render_image(&bytes)
                })
                .await;
            let decoded = match res {
                Ok(r) => r,
                Err(e) => Err(format!("后台解码任务异常：{e}")),
            };
            let _ = weak.update(cx, |this, cx| {
                // Ignore stale load responses if user already navigated elsewhere
                if this.load_generation != gen {
                    return;
                }
                this.loading_id = None;
                match decoded {
                    Ok((image, w, h)) => {
                        this.displayed = Some(DisplayedFrame {
                            id,
                            index: target_index,
                            image,
                            dims: (w, h),
                        });
                        this.load_error = None;
                        this.zoom = None;
                        this.pan = (0.0, 0.0);
                        this.drag_pan = None;
                    }
                    Err(err) => {
                        // Preserve previously displayed frame; record failed target for explicit Retry
                        this.load_error = Some((id, target_index, err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn step_index(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.ids.len();
        if total == 0 {
            return;
        }
        let target = self.requested_index as isize + delta;
        if target < 0 || target >= total as isize {
            return;
        }
        self.request_index(target as usize, cx);
    }

    fn adjust_zoom_at(
        &mut self,
        step_factor: f32,
        anchor: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let Some(ref frame) = self.displayed else {
            return;
        };
        let vp = self.viewport_rect.get();
        let (next_zoom, next_pan) = viewport_geo::zoom_around_anchor(
            frame.dims.0 as f32,
            frame.dims.1 as f32,
            vp,
            self.zoom,
            self.pan,
            step_factor,
            anchor,
        );
        self.zoom = Some(next_zoom);
        self.pan = next_pan;
        cx.notify();
    }

    fn reset_fit(&mut self, cx: &mut Context<Self>) {
        self.zoom = None;
        self.pan = (0.0, 0.0);
        self.drag_pan = None;
        cx.notify();
    }

    fn set_actual_size(&mut self, cx: &mut Context<Self>) {
        self.zoom = Some(1.0);
        self.pan = (0.0, 0.0);
        self.drag_pan = None;
        cx.notify();
    }
}

pub fn decode_render_image(png_bytes: &[u8]) -> Result<(Arc<RenderImage>, u32, u32), String> {
    let mut rgba = image::load_from_memory(png_bytes)
        .map_err(|e| format!("解码图片失败：{e}"))?
        .to_rgba8();
    let (w, h) = rgba.dimensions();
    // GPUI RenderImage expects BGRA pixel layout on Windows
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok((Arc::new(RenderImage::new(vec![frame])), w, h))
}

impl Render for HistoryPreviewView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let total = self.ids.len();
        // P3-01: Title and dimensions always reflect the currently displayed frame
        let title = if let Some(ref f) = self.displayed {
            format!(
                "历史预览 ({} / {}) — {} ({}×{})",
                f.index + 1,
                total,
                f.id,
                f.dims.0,
                f.dims.1
            )
        } else if let Some(ref lid) = self.loading_id {
            format!("历史预览 — 正在加载 {lid}…")
        } else {
            "历史预览".into()
        };

        let vp = self.viewport_rect.get();
        let effective_scale = self.displayed.as_ref().map(|f| {
            self.zoom
                .unwrap_or_else(|| viewport_geo::fit_scale(f.dims.0 as f32, f.dims.1 as f32, vp.w, vp.h))
        });
        let zoom_label = match self.zoom {
            None => match effective_scale {
                Some(s) => format!("适应 ({}%)", (s * 100.0).round() as u32),
                None => "适应窗口".to_string(),
            },
            Some(z) => format!("{}%", (z * 100.0).round() as u32),
        };
        let ocr_busy = self.ocr_busy;
        let has_displayed = self.displayed.is_some();

        div()
            .id("history-preview-root")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.background)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let mods = &ev.keystroke.modifiers;
                if mods.control || mods.alt || mods.platform {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        if this.is_fullscreen {
                            window.toggle_fullscreen();
                            this.is_fullscreen = false;
                            cx.notify();
                        } else {
                            window.remove_window();
                        }
                    }
                    "f11" if !ev.is_held => {
                        window.toggle_fullscreen();
                        this.is_fullscreen = !this.is_fullscreen;
                        cx.notify();
                    }
                    "left" if !ev.is_held => this.step_index(-1, cx),
                    "right" if !ev.is_held => this.step_index(1, cx),
                    "=" | "+" => this.adjust_zoom_at(1.25, None, cx),
                    "-" => this.adjust_zoom_at(0.8, None, cx),
                    "0" => this.reset_fit(cx),
                    "1" => this.set_actual_size(cx),
                    _ => {}
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(theme.secondary)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                ButtonGroup::new("hp-nav-group")
                                    .small()
                                    .child(
                                        Button::new("hp-prev")
                                            .disabled(self.requested_index == 0)
                                            .icon(IconName::ChevronLeft)
                                            .tooltip("上一张 (←)")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.step_index(-1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("hp-next")
                                            .disabled(total == 0 || self.requested_index + 1 >= total)
                                            .icon(IconName::ChevronRight)
                                            .tooltip("下一张 (→)")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.step_index(1, cx);
                                            })),
                                    ),
                            )
                            .child(
                                ButtonGroup::new("hp-zoom-group")
                                    .small()
                                    .child(
                                        Button::new("hp-zoom-out")
                                            .disabled(!has_displayed)
                                            .icon(IconName::Minus)
                                            .tooltip("缩小 (-)")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_zoom_at(0.8, None, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("hp-zoom-toggle")
                                            .disabled(!has_displayed)
                                            .tooltip("点击在「适应窗口」与「1:1 原始像素」间切换 (0/1)")
                                            .label(zoom_label)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.zoom.is_some() {
                                                    this.reset_fit(cx);
                                                } else {
                                                    this.set_actual_size(cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("hp-zoom-in")
                                            .disabled(!has_displayed)
                                            .icon(IconName::Plus)
                                            .tooltip("放大 (+)")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_zoom_at(1.25, None, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("hp-fullscreen")
                                            .icon(IconName::Maximize)
                                            .tooltip("切换全屏 (F11，Esc 退出全屏)")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                window.toggle_fullscreen();
                                                this.is_fullscreen = !this.is_fullscreen;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(div().w(px(1.0)).h(px(16.0)).bg(theme.border).mx_1())
                            .child(
                                Button::new("hp-copy")
                                    .small()
                                    .disabled(!has_displayed)
                                    .icon(IconName::Copy)
                                    .tooltip("复制当前显示原图到剪贴板")
                                    .label("复制")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        let Some(id) = this.displayed_id().map(ToOwned::to_owned) else {
                                            return;
                                        };
                                        match this.ctx.state.history.image(&id).and_then(|bytes| {
                                            image::load_from_memory(&bytes)
                                                .map(|i| i.to_rgba8())
                                                .map_err(|e| format!("解码失败：{e}"))
                                        }) {
                                            Ok(rgba) => {
                                                let (rw, rh) = rgba.dimensions();
                                                let copy_res = arboard::Clipboard::new()
                                                    .map_err(|e| format!("无法访问剪贴板：{e}"))
                                                    .and_then(|mut cb| {
                                                        cb.set_image(arboard::ImageData {
                                                            width: rw as usize,
                                                            height: rh as usize,
                                                            bytes: std::borrow::Cow::Owned(rgba.into_raw()),
                                                        })
                                                        .map_err(|e| format!("写入剪贴板失败：{e}"))
                                                    });
                                                match copy_res {
                                                    Ok(()) => toast_success("已复制截图到系统剪贴板", w, cx),
                                                    Err(e) => toast_error(e, w, cx),
                                                }
                                            }
                                            Err(e) => toast_error(e, w, cx),
                                        }
                                    })),
                            )
                            .child(
                                Button::new("hp-ocr")
                                    .small()
                                    .disabled(!has_displayed)
                                    .icon(IconName::ScanText)
                                    .loading(ocr_busy)
                                    .tooltip("异步运行离线 OCR 并在侧边抽屉查看结果")
                                    .label("OCR")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if this.ocr_busy {
                                            return;
                                        }
                                        let Some(id) = this.displayed_id().map(ToOwned::to_owned) else {
                                            return;
                                        };
                                        let Some(ocr_svc) = this.ctx.ocr.clone() else {
                                            toast_error("离线 OCR 引擎未就绪", w, cx);
                                            return;
                                        };
                                        this.ocr_busy = true;
                                        this.ocr_generation = this.ocr_generation.wrapping_add(1);
                                        let my_gen = this.ocr_generation;
                                        cx.notify();
                                        let win_h = w.window_handle();
                                        let ctx_bg = this.ctx.clone();
                                        let pal = {
                                            let (preset, accent) = this
                                                .ctx
                                                .state
                                                .config
                                                .lock()
                                                .map(|c| (c.theme_preset.clone(), c.theme_accent.clone()))
                                                .unwrap_or_default();
                                            resolve_palette(&preset, accent.as_deref(), cx.theme().is_dark())
                                        };
                                        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                                            let id_job = id.clone();
                                            let ctx_job = ctx_bg.clone();
                                            let res = ctx_bg
                                                .tokio_rt
                                                .spawn(async move {
                                                    let bytes = ctx_job.state.history.image(&id_job)?;
                                                    ocr_svc.recognize(bytes).await
                                                })
                                                .await;

                                            // P3-02: Always archive recognized text to its original record ID
                                            let mut archive_err: Option<String> = None;
                                            if let Ok(Ok(ref r)) = res {
                                                if !r.text.trim().is_empty() {
                                                    if let Err(e) = ctx_bg.state.history.save_ocr_text(&id, &r.text) {
                                                        archive_err = Some(e);
                                                    } else {
                                                        ctx_bg.events.publish(DomainEvent::HistoryUpdated);
                                                    }
                                                }
                                            }

                                            // Verify window still displays the same image & generation before UI side effects
                                            let mut still_matching = false;
                                            let _ = weak.update(cx, |this, cx| {
                                                if this.ocr_generation == my_gen {
                                                    this.ocr_busy = false;
                                                    still_matching = this.displayed_id() == Some(id.as_str());
                                                }
                                                cx.notify();
                                            });
                                            if !still_matching {
                                                return;
                                            }

                                            let _ = cx.update_window(win_h, |_, w, cx| match res {
                                                Ok(Ok(r)) if !r.text.trim().is_empty() => {
                                                    let copy_res = arboard::Clipboard::new()
                                                        .map_err(|e| e.to_string())
                                                        .and_then(|mut cb| {
                                                            cb.set_text(r.text.clone())
                                                                .map_err(|e| e.to_string())
                                                        });
                                                    match (copy_res, archive_err) {
                                                        (Ok(()), None) => {
                                                            toast_success("OCR 识别完成并已复制", w, cx);
                                                        }
                                                        (Ok(()), Some(ae)) => {
                                                            toast_info(
                                                                format!("OCR 已复制，但写入历史索引失败：{ae}"),
                                                                w,
                                                                cx,
                                                            );
                                                        }
                                                        (Err(ce), _) => {
                                                            toast_error(
                                                                format!(
                                                                    "OCR 识别成功，但复制失败：{ce}（可在抽屉重试复制）"
                                                                ),
                                                                w,
                                                                cx,
                                                            );
                                                        }
                                                    }
                                                    open_ocr_result_sheet(ctx_bg.clone(), r.text, pal, w, cx);
                                                }
                                                Ok(Ok(_)) => toast_info("未在截图中识别到文字", w, cx),
                                                Ok(Err(e)) => toast_error(e, w, cx),
                                                Err(e) => toast_error(format!("OCR 异常：{e}"), w, cx),
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                Button::new("hp-pin")
                                    .small()
                                    .primary()
                                    .disabled(!has_displayed)
                                    .icon(IconName::Pin)
                                    .tooltip("将当前显示图置顶为原生桌面贴图")
                                    .label("贴图")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if let Some(id) = this.displayed_id().map(ToOwned::to_owned) {
                                            match this
                                                .ctx
                                                .state
                                                .history
                                                .image(&id)
                                                .and_then(|b| native_pin::pin_png_bytes(&b, None, None))
                                            {
                                                Ok(_) => toast_success("已置顶为桌面贴图", w, cx),
                                                Err(e) => toast_error(e, w, cx),
                                            }
                                        }
                                    })),
                            )
                            .child(
                                Button::new("hp-save")
                                    .small()
                                    .disabled(!has_displayed)
                                    .icon(IconName::Save)
                                    .tooltip("将当前显示原图另存为 PNG 文件")
                                    .label("另存为")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if let Some(id) = this.displayed_id().map(ToOwned::to_owned) {
                                            if let Ok(bytes) = this.ctx.state.history.image(&id) {
                                                if let Some(path) = rfd::FileDialog::new()
                                                    .set_file_name(format!("{id}.png"))
                                                    .add_filter("PNG", &["png"])
                                                    .save_file()
                                                {
                                                    match std::fs::write(&path, bytes) {
                                                        Ok(()) => toast_success(
                                                            format!("已保存到 {}", path.display()),
                                                            w,
                                                            cx,
                                                        ),
                                                        Err(e) => toast_error(format!("保存失败：{e}"), w, cx),
                                                    }
                                                }
                                            }
                                        }
                                    })),
                            ),
                    ),
            )
            .when_some(self.load_error.clone(), |this, (failed_id, failed_idx, err)| {
                let keep_hint = self
                    .displayed_id()
                    .map(|cur| format!("（当前仍显示 {cur}）"))
                    .unwrap_or_default();
                this.child(
                    div()
                        .px_4()
                        .py_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div().flex_1().child(
                                Alert::error(
                                    "hp-load-err",
                                    format!("加载 {failed_id} 失败：{err}{keep_hint}"),
                                )
                                .title("图片加载失败"),
                            ),
                        )
                        .child(
                            Button::new("hp-retry-load")
                                .small()
                                .label(format!("重试 {failed_id}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_index(failed_idx, cx);
                                })),
                        ),
                )
            })
            .child({
                let pan_x = self.pan.0;
                let pan_y = self.pan.1;
                let can_pan = self.zoom.is_some() && has_displayed;
                let vp_rect_cell = self.viewport_rect.clone();
                let displayed_img = self.displayed.as_ref().map(|f| (f.image.clone(), f.dims));
                div()
                    .id("hp-canvas-viewport")
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .overflow_hidden()
                    .when(can_pan, |d| {
                        d.cursor(if self.drag_pan.is_some() {
                            CursorStyle::ClosedHand
                        } else {
                            CursorStyle::OpenHand
                        })
                    })
                    .child(
                        // P3-03: Measure real viewport content bounds on every layout/paint pass
                        canvas(
                            move |bounds, _, _| {
                                vp_rect_cell.set(viewport_geo::RectF {
                                    x: f32::from(bounds.origin.x),
                                    y: f32::from(bounds.origin.y),
                                    w: f32::from(bounds.size.width).max(1.0),
                                    h: f32::from(bounds.size.height).max(1.0),
                                });
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        let dy = match ev.delta {
                            ScrollDelta::Lines(p) => p.y,
                            ScrollDelta::Pixels(p) => f32::from(p.y) / 36.0,
                        };
                        if dy.abs() > 0.01 {
                            let anchor = (f32::from(ev.position.x), f32::from(ev.position.y));
                            this.adjust_zoom_at(
                                if dy > 0.0 { 1.15 } else { 1.0 / 1.15 },
                                Some(anchor),
                                cx,
                            );
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            if ev.click_count >= 2 {
                                if this.zoom.is_some() {
                                    this.reset_fit(cx);
                                } else {
                                    this.set_actual_size(cx);
                                }
                                return;
                            }
                            if this.zoom.is_some() && this.displayed.is_some() {
                                this.drag_pan = Some((
                                    (f32::from(ev.position.x), f32::from(ev.position.y)),
                                    this.pan,
                                ));
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if let Some(((sx, sy), (px0, py0))) = this.drag_pan {
                            // P3-04: If mouse button was released outside window, cancel drag cleanly
                            if ev.pressed_button != Some(MouseButton::Left) {
                                this.drag_pan = None;
                                cx.notify();
                                return;
                            }
                            if let (Some(scale), Some(ref frame)) = (this.zoom, &this.displayed) {
                                let vp = this.viewport_rect.get();
                                let raw_pan = (
                                    px0 + (f32::from(ev.position.x) - sx),
                                    py0 + (f32::from(ev.position.y) - sy),
                                );
                                this.pan = viewport_geo::clamp_pan(
                                    frame.dims.0 as f32,
                                    frame.dims.1 as f32,
                                    scale,
                                    vp.w,
                                    vp.h,
                                    raw_pan,
                                );
                                cx.notify();
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if this.drag_pan.take().is_some() {
                                cx.notify();
                            }
                        }),
                    )
                    .when_some(displayed_img, |this, (img_data, dims)| {
                        if let Some(scale) = self.zoom {
                            // P3-03: Preserve true aspect ratio even for ultra-narrow images (no forced 64px min)
                            let rw = (dims.0 as f32 * scale).max(1.0);
                            let rh = (dims.1 as f32 * scale).max(1.0);
                            this.child(
                                div()
                                    .relative()
                                    .left(px(pan_x))
                                    .top(px(pan_y))
                                    .flex_shrink_0()
                                    .child(img(img_data).w(px(rw)).h(px(rh))),
                            )
                        } else {
                            this.child(
                                img(img_data)
                                    .max_w_full()
                                    .max_h_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                        }
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::viewport_geo::{clamp_pan, fit_scale, zoom_around_anchor, RectF};

    #[test]
    fn first_wheel_step_from_fit_starts_from_effective_fit_scale_and_keeps_anchor_fixed() {
        let vp = RectF {
            x: 0.0,
            y: 52.0,
            w: 800.0,
            h: 600.0,
        };
        // 4K image fitted into 800x600 viewport -> effective fit scale is 800/3840 ≈ 0.2083
        let fs = fit_scale(3840.0, 2160.0, vp.w, vp.h);
        assert!((fs - (800.0 / 3840.0)).abs() < 1e-4);

        let anchor = (620.0, 410.0);
        let (next_zoom, next_pan) =
            zoom_around_anchor(3840.0, 2160.0, vp, None, (0.0, 0.0), 1.15, Some(anchor));
        // Should zoom only one step from ~0.21 to ~0.24, NOT jump to 1.15!
        assert!(next_zoom < 0.30 && next_zoom > 0.22);

        // Verify the image coordinate under `anchor` stayed stationary
        let (cx, cy) = vp.center();
        let img_before = ((anchor.0 - cx) / fs, (anchor.1 - cy) / fs);
        let img_after = (
            (anchor.0 - cx - next_pan.0) / next_zoom,
            (anchor.1 - cy - next_pan.1) / next_zoom,
        );
        assert!((img_before.0 - img_after.0).abs() < 1.5);
        assert!((img_before.1 - img_after.1).abs() < 1.5);
    }

    #[test]
    fn pan_clamping_always_keeps_grabbable_strip_visible() {
        let clamped = clamp_pan(2000.0, 1200.0, 2.0, 800.0, 600.0, (99999.0, -99999.0));
        // Max pan = (800 + 4000)/2 - 64 = 2336
        assert!((clamped.0 - 2336.0).abs() < 0.5);
        assert!((clamped.1 - (-1436.0)).abs() < 0.5);
    }
}
