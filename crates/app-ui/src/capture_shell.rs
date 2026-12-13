use crate::services::{AppServices, OcrRecognizedBlock, RecordLaunchRequest, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasPointerEvent, CanvasViewEvent, FrameSource, OcrOverlayBlock, RectF,
    RenderBackground, SessionPort,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use core_session::capture_doc::ocr_physical_px_to_world_rect;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex, notification::Notification, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, Styled, Subscription, Window, div, px, rgb,
    rgba,
};
use platform_win32::capture::capture::ActiveScreen;
use platform_win32::capture::element_detection::{ElementDetectMeta, query_elements_meta_blocking};
use platform_win32::pin::pin_geometry::PinWindowGeometry;
use platform_win32::pin::pin_runtime::PinOptions;
use recorder::{CropRect, MonitorRect};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static PIN_SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureIntent {
    Normal,
    QuickOcr,
    RecordRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTool {
    Crop,
    Select,
    Rectangle,
    Arrow,
    Text,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BeautifyPreset {
    None,
    Soft,
    Dark,
    Flat,
}

/// 全屏极速截图遮罩窗：
/// 下层为 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，
/// 上层以 `absolute()` 叠放 `gpui-kit` 浮动标注栏并阻止点击穿透。
pub struct CaptureShell {
    services: AppServices,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    screen: ActiveScreen,
    scale_factor: f32,
    detect_meta: ElementDetectMeta,
    intent: CaptureIntent,

    active_tool: CaptureTool,
    beautify: BeautifyPreset,
    crop_rect: Option<RectF>,
    drag_start: Option<[f32; 2]>,
    crop_confirmed: bool,
    engine_active: bool,

    ocr_enabled: bool,
    ocr_busy: bool,
    ocr_origin_world: [f32; 2],
    ocr_blocks: Vec<OcrRecognizedBlock>,
    selected_ocr: HashSet<usize>,
    hovered_ocr: Option<usize>,

    qr_results: Vec<String>,
    status_message: Option<String>,
    uia_probe_seq: u64,
    uia_busy: bool,
    uia_pending: Option<(f64, f64)>,
    request_generation: RequestGeneration,
    export_busy: bool,

    focus_handle: FocusHandle,
    _canvas_sub: Subscription,
}

impl CaptureShell {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        services: AppServices,
        session: Arc<CoreSession>,
        initial_raw_capture: FrameSource,
        screen: ActiveScreen,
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
            .with_background(RenderBackground::PageDefault)
        });

        let canvas_sub = cx.subscribe_in(&canvas, window, |this, _, event, window, cx| {
            if let CanvasViewEvent::Pointer { event, .. } = event {
                this.handle_overlay_pointer(event.clone(), window, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let initial_hint = match intent {
            CaptureIntent::Normal => "拖动框选区域或单击高亮窗口 · Esc 退出",
            CaptureIntent::QuickOcr => "框选区域后自动执行离线 PP-OCRv6 识别 · Esc 退出",
            CaptureIntent::RecordRegion => "框选区域后立即进入区域录屏模式 · Esc 退出",
        };

        Self {
            services,
            session,
            canvas,
            screen,
            scale_factor: scale_factor.max(0.5),
            detect_meta,
            intent,
            active_tool: CaptureTool::Crop,
            beautify: BeautifyPreset::None,
            crop_rect: None,
            drag_start: None,
            crop_confirmed: false,
            engine_active: false,
            ocr_enabled: false,
            ocr_busy: false,
            ocr_origin_world: [0.0, 0.0],
            ocr_blocks: Vec::new(),
            selected_ocr: HashSet::new(),
            hovered_ocr: None,
            qr_results: Vec::new(),
            status_message: Some(initial_hint.into()),
            uia_probe_seq: 0,
            uia_busy: false,
            uia_pending: None,
            request_generation: RequestGeneration::default(),
            export_busy: false,
            focus_handle,
            _canvas_sub: canvas_sub,
        }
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

    fn handle_overlay_pointer(
        &mut self,
        event: CanvasPointerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_busy {
            return;
        }
        if self.ocr_enabled && self.crop_confirmed {
            self.handle_ocr_pointer(event, cx);
            return;
        }

        match event {
            CanvasPointerEvent::Hover { screen_pos, .. } => {
                if !self.crop_confirmed {
                    self.probe_element_under_cursor(screen_pos[0] as f64, screen_pos[1] as f64, cx);
                }
            }
            CanvasPointerEvent::Down {
                screen_pos,
                button: 0,
                ..
            } => {
                self.invalidate_results();
                self.drag_start = Some(screen_pos);
                self.crop_confirmed = false;
                self.crop_rect = Some(RectF {
                    x: screen_pos[0],
                    y: screen_pos[1],
                    w: 0.0,
                    h: 0.0,
                });
                self.sync_crop_overlay(cx);
            }
            CanvasPointerEvent::Down { button: 1, .. } => {
                if self.crop_confirmed || self.crop_rect.is_some() {
                    self.invalidate_results();
                    self.crop_rect = None;
                    self.crop_confirmed = false;
                    self.drag_start = None;
                    self.ocr_enabled = false;
                    self.ocr_blocks.clear();
                    self.selected_ocr.clear();
                    self.sync_crop_overlay(cx);
                } else {
                    window.remove_window();
                }
            }
            CanvasPointerEvent::Move { screen_pos, .. } => {
                if let Some(start) = self.drag_start {
                    let x = start[0].min(screen_pos[0]);
                    let y = start[1].min(screen_pos[1]);
                    let w = (screen_pos[0] - start[0]).abs();
                    let h = (screen_pos[1] - start[1]).abs();
                    self.crop_rect = Some(RectF { x, y, w, h });
                    self.sync_crop_overlay(cx);
                }
            }
            CanvasPointerEvent::Up {
                screen_pos,
                button: 0,
                ..
            } => {
                let Some(start) = self.drag_start.take() else {
                    return;
                };
                let x = start[0].min(screen_pos[0]);
                let y = start[1].min(screen_pos[1]);
                let w = (screen_pos[0] - start[0]).abs();
                let h = (screen_pos[1] - start[1]).abs();

                if w >= 8.0 && h >= 8.0 {
                    self.crop_rect = Some(RectF { x, y, w, h });
                    self.confirm_crop(window, cx);
                } else if let Ok(overlay) = self.session.overlay_snapshot() {
                    if let Some(detected) = overlay.detected_window_rect {
                        self.crop_rect = Some(detected);
                        self.confirm_crop(window, cx);
                    } else {
                        self.crop_rect = None;
                        self.sync_crop_overlay(cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn confirm_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.crop_confirmed = true;
        self.sync_crop_overlay(cx);
        if self.intent == CaptureIntent::RecordRegion {
            self.switch_to_region_record(window, cx);
            return;
        }
        self.enter_engine_if_needed(cx);
        self.status_message = Some("选区已确认：可标注、美化、OCR、贴图、转工作台或录屏".into());
        if self.intent == CaptureIntent::QuickOcr {
            self.run_ocr(cx);
        }
        cx.notify();
    }

    fn probe_element_under_cursor(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        if let Some(candidate) = self.detect_meta.hit_window_candidate(x, y) {
            let immediate = RectF {
                x: candidate.x as f32,
                y: candidate.y as f32,
                w: candidate.width as f32,
                h: candidate.height as f32,
            };
            if let Err(err) = self.session.update_overlay(|o| {
                o.detected_window_rect = Some(immediate);
            }) {
                tracing::warn!("更新窗口吸附框失败：{err}");
            }
            self.canvas.update(cx, |_, cx| cx.notify());
        }

        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
        self.uia_pending = Some((x, y));
        if self.uia_busy {
            return;
        }
        self.uia_busy = true;
        cx.spawn(async move |this, cx| {
            loop {
                // Single flight, latest coordinate wins; at most one probe per 60ms.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                let next = this.update(cx, |view, _| {
                    if view.crop_confirmed || view.drag_start.is_some() {
                        view.uia_pending = None;
                    }
                    view.uia_pending
                        .take()
                        .map(|(x, y)| (view.uia_probe_seq, view.detect_meta.clone(), x, y))
                });
                let Ok(Some((seq, meta, x, y))) = next else {
                    if let Err(err) = this.update(cx, |view, _| view.uia_busy = false) {
                        tracing::debug!("探测窗口已关闭：{err}");
                    }
                    break;
                };
                let found = cx
                    .background_executor()
                    .spawn(async move { query_elements_meta_blocking(&meta, x, y) })
                    .await;
                if this
                    .update(cx, |view, cx| {
                        if seq != view.uia_probe_seq
                            || view.crop_confirmed
                            || view.drag_start.is_some()
                        {
                            return;
                        }
                        match found {
                            Ok(items) => {
                                if let Some(item) = items.first() {
                                    let rect = RectF {
                                        x: item.x as f32,
                                        y: item.y as f32,
                                        w: item.width as f32,
                                        h: item.height as f32,
                                    };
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
        self.request_generation.advance();
        self.uia_probe_seq = self.uia_probe_seq.wrapping_add(1);
        self.ocr_busy = false;
        self.ocr_enabled = false;
        self.ocr_blocks.clear();
        self.selected_ocr.clear();
        self.hovered_ocr = None;
        self.qr_results.clear();
    }

    fn sync_crop_overlay(&mut self, cx: &mut Context<Self>) {
        let crop = self.crop_rect;
        let show_handles = self.crop_confirmed;
        if let Err(err) = self.session.update_overlay(|o| {
            o.capture_crop = crop;
            o.show_resize_handles = show_handles;
            if crop.is_some() {
                o.detected_window_rect = None;
            }
            if !self.ocr_enabled {
                o.ocr_blocks.clear();
            }
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn sync_ocr_overlay(&mut self, cx: &mut Context<Self>) {
        let scale = self.scale_factor;
        let origin = self.ocr_origin_world;
        let blocks: Vec<OcrOverlayBlock> = if self.ocr_enabled {
            self.ocr_blocks
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let [x, y, w, h] =
                        ocr_physical_px_to_world_rect(b.x, b.y, b.width, b.height, scale, origin);
                    OcrOverlayBlock {
                        id: i as u64,
                        bounds_world: RectF { x, y, w, h },
                        hovered: self.hovered_ocr == Some(i),
                        selected: self.selected_ocr.contains(&i),
                        inline_translation: None,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        if let Err(err) = self.session.update_overlay(|o| {
            o.ocr_blocks = blocks;
        }) {
            self.status_message = Some(err);
        }
        self.canvas.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn handle_ocr_pointer(&mut self, event: CanvasPointerEvent, cx: &mut Context<Self>) {
        let hit_at = |world: [f32; 2]| -> Option<usize> {
            let scale = self.scale_factor;
            let origin = self.ocr_origin_world;
            self.ocr_blocks.iter().enumerate().find_map(|(i, b)| {
                let [x, y, w, h] =
                    ocr_physical_px_to_world_rect(b.x, b.y, b.width, b.height, scale, origin);
                if world[0] >= x && world[1] >= y && world[0] <= x + w && world[1] <= y + h {
                    Some(i)
                } else {
                    None
                }
            })
        };

        match event {
            CanvasPointerEvent::Hover { world_pos, .. } => {
                let next = hit_at(world_pos);
                if next != self.hovered_ocr {
                    self.hovered_ocr = next;
                    self.sync_ocr_overlay(cx);
                }
            }
            CanvasPointerEvent::Down {
                world_pos,
                button: 0,
                ..
            } => {
                if let Some(idx) = hit_at(world_pos) {
                    if !self.selected_ocr.remove(&idx) {
                        self.selected_ocr.insert(idx);
                    }
                    self.sync_ocr_overlay(cx);
                    self.copy_selected_ocr_text(cx);
                }
            }
            _ => {}
        }
    }

    fn copy_selected_ocr_text(&mut self, cx: &mut Context<Self>) {
        let mut indices: Vec<usize> = if self.selected_ocr.is_empty() {
            (0..self.ocr_blocks.len()).collect()
        } else {
            self.selected_ocr.iter().copied().collect()
        };
        indices.sort_unstable();
        let text = indices
            .into_iter()
            .filter_map(|i| self.ocr_blocks.get(i).map(|b| b.text.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            return;
        }
        match platform_win32::capture::clipboard::write_text(text) {
            Ok(()) => {
                self.status_message = Some("已复制选中 OCR 文本到剪贴板".into());
            }
            Err(err) => {
                self.status_message = Some(format!("复制 OCR 文本失败：{err}"));
            }
        }
        cx.notify();
    }

    fn select_tool(&mut self, tool: CaptureTool, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.invalidate_results();
        self.active_tool = tool;
        self.ocr_enabled = false;
        self.sync_ocr_overlay(cx);

        if tool == CaptureTool::Crop {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(false));
            cx.notify();
            return;
        }

        self.enter_engine_if_needed(cx);

        if tool == CaptureTool::Blur {
            let crop = self.effective_crop_logical();
            let bw = (crop.w * 0.35).clamp(48.0, 260.0);
            let bh = (crop.h * 0.18).clamp(28.0, 120.0);
            let bx = crop.x + (crop.w - bw) * 0.5;
            let by = crop.y + (crop.h - bh) * 0.5;
            match self.session.run_command(
                "capture.addBlur",
                &json!({"x": bx, "y": by, "width": bw, "height": bh, "radius": 18.0}).to_string(),
            ) {
                Ok(()) => {
                    if let Err(err) = self.session.run_command("tool.move", "{}") {
                        self.status_message = Some(err);
                    } else {
                        self.status_message =
                            Some("已插入模糊马赛克块：可直接拖动调整位置与尺寸".into());
                    }
                    self.active_tool = CaptureTool::Select;
                    self.canvas.update(cx, |c, cx| {
                        c.set_forward_pointer_to_session(true);
                        c.notify_document_changed(cx);
                    });
                }
                Err(err) => self.status_message = Some(format!("插入模糊块失败：{err}")),
            }
            cx.notify();
            return;
        }

        let cmd = match tool {
            CaptureTool::Select => "tool.move",
            CaptureTool::Rectangle => "tool.rectangle",
            CaptureTool::Arrow => "tool.arrow",
            CaptureTool::Text => "tool.text",
            CaptureTool::Crop | CaptureTool::Blur => "tool.move",
        };
        if let Err(err) = self.session.run_command(cmd, "{}") {
            self.status_message = Some(format!("切换标注工具失败：{err}"));
        } else {
            self.canvas
                .update(cx, |c, _| c.set_forward_pointer_to_session(true));
        }
        cx.notify();
    }

    fn apply_beautify(&mut self, preset: BeautifyPreset, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.enter_engine_if_needed(cx);
        let Ok(Some(frame_id)) = self.session.primary_frame_id() else {
            self.status_message = Some("未找到截图底图 Frame".into());
            cx.notify();
            return;
        };
        let preset_name = match preset {
            BeautifyPreset::Soft => "soft",
            BeautifyPreset::Dark => "dark",
            BeautifyPreset::Flat | BeautifyPreset::None => "flat",
        };
        match self.session.run_command(
            "capture.beautify",
            &json!({"frame": frame_id, "preset": preset_name}).to_string(),
        ) {
            Ok(()) => {
                self.beautify = preset;
                self.status_message = Some(format!("已应用截图美化预设：{preset_name}"));
                self.canvas
                    .update(cx, |c, cx| c.notify_document_changed(cx));
            }
            Err(err) => self.status_message = Some(format!("应用美化失败：{err}")),
        }
        cx.notify();
    }

    fn run_ocr(&mut self, cx: &mut Context<Self>) {
        if self.ocr_busy || self.export_busy {
            return;
        }
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        let scale = self.scale_factor as f64;
        self.ocr_busy = true;
        self.ocr_origin_world = [crop.x, crop.y];
        self.status_message = Some("正在运行本地 PP-OCRv6 识别…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = session.export_crop_png_bytes(crop, scale)?;
                    ocr.recognize_png(png)
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                view.ocr_busy = false;
                match result {
                    Ok(out) => {
                        let count = out.blocks.len();
                        view.ocr_blocks = out.blocks;
                        view.selected_ocr.clear();
                        view.hovered_ocr = None;
                        view.ocr_enabled = true;
                        view.canvas
                            .update(cx, |c, _| c.set_forward_pointer_to_session(false));
                        view.sync_ocr_overlay(cx);
                        view.status_message = Some(if count == 0 {
                            "未识别到文字".into()
                        } else {
                            format!("识别到 {count} 处文本：单击高亮块复制，或点击「原位译图」")
                        });
                    }
                    Err(e) => {
                        view.status_message = Some(format!("OCR 识别失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("OCR 回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn run_inline_translate(&mut self, cx: &mut Context<Self>) {
        if self.ocr_busy || self.export_busy {
            return;
        }
        self.enter_engine_if_needed(cx);
        let Ok(Some(frame_id)) = self.session.primary_frame_id() else {
            self.status_message = Some("未找到截图底图 Frame".into());
            cx.notify();
            return;
        };
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let existing_blocks = self.ocr_blocks.clone();
        let existing_origin = self.ocr_origin_world;
        let scale = self.scale_factor;
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        self.ocr_busy = true;
        self.status_message = Some("正在执行块级翻译并生成原位可编辑图层…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (blocks, origin_world) = if existing_blocks.is_empty() {
                        let png = session.export_crop_png_bytes(crop, scale as f64)?;
                        (ocr.recognize_png(png)?.blocks, [crop.x, crop.y])
                    } else {
                        (existing_blocks, existing_origin)
                    };
                    if blocks.is_empty() {
                        return Err("未识别到可翻译的文本块".into());
                    }
                    let translated = ocr.translate_blocks(blocks)?;
                    let offset_px_x = origin_world[0] * scale;
                    let offset_px_y = origin_world[1] * scale;
                    let payload_blocks: Vec<serde_json::Value> = translated
                        .into_iter()
                        .map(|t| {
                            json!({
                                "rect_px": [
                                    (t.rect_px[0] + offset_px_x).max(0.0),
                                    (t.rect_px[1] + offset_px_y).max(0.0),
                                    t.rect_px[2],
                                    t.rect_px[3]
                                ],
                                "original": t.original,
                                "translated": t.translated
                            })
                        })
                        .collect();
                    Ok::<_, String>(json!({ "frame": frame_id, "scale_factor": scale, "blocks": payload_blocks }))
                })
                .await;

            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) { return; }
                view.ocr_busy = false;
                match result {
                    Ok(payload) => {
                        let count = payload["blocks"].as_array().map_or(0, Vec::len);
                        if let Err(err) = view.session.run_command("capture.translate", &payload.to_string()) {
                            view.status_message = Some(format!("原位翻译失败：{err}")); cx.notify(); return;
                        }
                        view.ocr_enabled = false;
                        view.sync_ocr_overlay(cx);
                        view.canvas.update(cx, |c, cx| {
                            c.set_forward_pointer_to_session(true);
                            c.notify_document_changed(cx);
                        });
                        view.status_message =
                            Some(format!("已生成 {count} 个原位译文图层（Ctrl+Z 可单步撤销）"));
                    }
                    Err(e) => {
                        view.status_message = Some(format!("原位翻译失败：{e}"));
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("翻译回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn decode_qr(&mut self, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.ocr_busy = false;
        self.request_generation.advance();
        let generation = self.request_generation.0;
        let crop = self.effective_crop_logical();
        let session = self.session.clone();
        let ocr = self.services.ocr.clone();
        let scale = self.scale_factor as f64;
        self.status_message = Some("正在扫描二维码…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let png = session.export_crop_png_bytes(crop, scale)?;
                    ocr.decode_qr_png(&png)
                })
                .await;
            if let Err(err) = this.update(cx, |view, cx| {
                if !view.request_generation.accepts(generation) {
                    return;
                }
                match result {
                    Ok(items) if items.is_empty() => {
                        view.qr_results.clear();
                        view.status_message = Some("选区内未检测到二维码".into());
                    }
                    Ok(items) => {
                        view.qr_results = items.into_iter().map(|i| i.content).collect();
                        view.status_message = Some(match view.qr_results.first() {
                            Some(first) => {
                                match platform_win32::capture::clipboard::write_text(first.clone())
                                {
                                    Ok(()) => format!(
                                        "解码 {} 个二维码，首条已复制到剪贴板",
                                        view.qr_results.len()
                                    ),
                                    Err(err) => format!(
                                        "已解码二维码，复制失败：{err}；可再次点击二维码重试"
                                    ),
                                }
                            }
                            None => "未检测到二维码".into(),
                        });
                    }
                    Err(e) => view.status_message = Some(format!("二维码解码失败：{e}")),
                }
                cx.notify();
            }) {
                tracing::debug!("二维码回调时截图窗口已关闭：{err}");
            }
        })
        .detach();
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

    fn export_capture(&mut self, action: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_busy {
            return;
        }
        self.export_busy = true;
        self.status_message = Some("正在处理截图…".into());
        let crop = self.effective_crop_logical();
        let scale = self.scale_factor;
        let session = self.session.clone();
        let services = self.services.clone();
        let origin = (self.screen.physical_origin_x, self.screen.physical_origin_y);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match action {
                        0 => {
                            let img = session.export_crop_rgba(crop, scale as f64)?;
                            platform_win32::capture::clipboard::write_rgba(
                                img.width(),
                                img.height(),
                                img.as_raw(),
                            )?;
                        }
                        1 => {
                            let png = session.export_crop_png_bytes(crop, scale as f64)?;
                            let cfg = services.settings.load_settings();
                            let target = cfg
                                .save_directory
                                .join(timestamped_filename(&cfg.filename_prefix, "png"));
                            storage::paths::write_atomic(&target, &png)?;
                            // A history failure must not disguise successful file saving as a retryable save failure.
                            if let Err(err) = services.storage.history.create(&png) {
                                return Ok(Some(format!(
                                    "截图已保存至 {}，但历史记录写入失败：{err}",
                                    target.display()
                                )));
                            }
                            services.live.bump_history();
                        }
                        _ => {
                            let png = session.export_crop_png_bytes(crop, scale as f64)?;
                            let seq = PIN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                            let id =
                                format!("pin-{}-{seq}", timestamped_filename("capture", "png"));
                            let geometry = PinWindowGeometry {
                                x: origin.0 + (crop.x * scale).round() as i32,
                                y: origin.1 + (crop.y * scale).round() as i32,
                                width: (crop.w * scale).round().max(16.0) as u32,
                                height: (crop.h * scale).round().max(16.0) as u32,
                                scale: 1.0,
                                sequence: seq,
                            };
                            services.pins.create(
                                id,
                                Arc::from(png),
                                geometry,
                                PinOptions::default(),
                            )?;
                        }
                    }
                    Ok::<Option<String>, String>(None)
                })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.export_busy = false;
                match result {
                    Ok(None) => window.remove_window(),
                    Ok(Some(warning)) => {
                        view.status_message = Some(warning.clone());
                        window.push_notification(Notification::warning(warning), cx);
                    }
                    Err(err) => {
                        let msg = format!("截图操作失败：{err}；请再次点击按钮重试");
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
        self.invalidate_results();
        // 清理只读截图蒙版后无缝将同一份 CoreSession 移交 Studio 标签页。
        if let Err(err) = self.session.update_overlay(|o| {
            o.capture_crop = None;
            o.detected_window_rect = None;
            o.show_resize_handles = true;
            o.ocr_blocks.clear();
        }) {
            self.status_message = Some(err);
            cx.notify();
            return;
        }
        self.services
            .router
            .open_session_in_studio("截图编辑".into(), self.session.clone());
        window.remove_window();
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
            save_dir: {
                let cfg = self.services.settings.load_settings();
                cfg.save_directory
            },
            fps: self.services.settings.load_settings().record_fps,
            quality: self.services.settings.load_settings().record_quality,
            format: self.services.settings.load_settings().record_format,
            include_cursor: self.services.settings.load_settings().record_include_cursor,
        };
        if let Err(err) = req.crop.validate_within(max_w, max_h) {
            self.status_message = Some(format!("录屏区域无效：{err}"));
            cx.notify();
            return;
        }
        self.services.router.start_region_recording(req);
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            if self.export_busy {
                return;
            }
            if self.ocr_enabled || !self.qr_results.is_empty() || self.ocr_busy {
                self.invalidate_results();
                self.sync_ocr_overlay(cx);
            } else if self.active_tool != CaptureTool::Crop {
                self.select_tool(CaptureTool::Crop, cx);
            } else if self.crop_rect.is_some() || self.drag_start.is_some() {
                self.invalidate_results();
                self.crop_rect = None;
                self.crop_confirmed = false;
                self.drag_start = None;
                self.sync_crop_overlay(cx);
            } else {
                window.remove_window();
            }
            return;
        }
        if event.keystroke.modifiers.control {
            match event.keystroke.key.as_str() {
                "c" => self.copy_capture(window, cx),
                "s" => self.save_capture_png(window, cx),
                _ => {}
            }
        }
    }
}

impl Render for CaptureShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_size = window.viewport_size();
        let win_w = f32::from(viewport_size.width).max(640.0);
        let win_h = f32::from(viewport_size.height).max(400.0);

        let crop = self.crop_rect;
        let size_badge = crop.map(|c| {
            let pw = (c.w * self.scale_factor).round() as u32;
            let ph = (c.h * self.scale_factor).round() as u32;
            let top = (c.y - 30.0).max(8.0);
            let left = c.x.clamp(8.0, (win_w - 180.0).max(8.0));
            (left, top, format!("{pw} × {ph} px"))
        });

        let toolbar_pos = crop.map(|c| {
            let bar_w = 880.0_f32.min(win_w - 24.0);
            let left = (c.x + c.w - bar_w).clamp(12.0, (win_w - bar_w - 12.0).max(12.0));
            let below = c.y + c.h + 12.0;
            let top = if below + 52.0 <= win_h {
                below
            } else {
                (c.y - 56.0).max(12.0)
            };
            (left, top)
        });

        let mut root = div()
            .id("capture-shell-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.canvas.clone());

        // 顶部提示/状态条（阻止点击穿透）
        if let Some(status) = &self.status_message {
            root = root.child(
                div()
                    .absolute()
                    .top(px(14.0))
                    .left(px(16.0))
                    .px_3()
                    .py_1()
                    .rounded(px(8.0))
                    .bg(rgba(0x14171FE0))
                    .border_1()
                    .border_color(rgba(0xFFFFFF24))
                    .text_xs()
                    .text_color(rgb(0xE5E7EB))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .child(status.clone()),
            );
        }

        // 选区实时尺寸提示胶囊
        if let Some((left, top, label)) = size_badge {
            root = root.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(rgba(0x111827E6))
                    .text_xs()
                    .text_color(rgb(0xF9FAFB))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(label),
            );
        }

        // 二维码结果浮层
        if !self.qr_results.is_empty() {
            let mut qr_box = v_flex()
                .absolute()
                .top(px(52.0))
                .left(px(16.0))
                .max_w(px(420.0))
                .p_2()
                .gap_1()
                .rounded(px(8.0))
                .bg(rgba(0x14171FF0))
                .border_1()
                .border_color(rgba(0x3B82F688))
                .text_xs()
                .text_color(crate::hud_theme::text())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().font_semibold().child("二维码解码结果"));
            for (idx, content) in self.qr_results.iter().enumerate() {
                let text_copy = content.clone();
                qr_box = qr_box.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().truncate().child(content.clone()))
                        .child(
                            Button::new(("qr-copy", idx))
                                .with_size(Size::XSmall)
                                .secondary()
                                .label("复制")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match platform_win32::capture::clipboard::write_text(
                                        text_copy.clone(),
                                    ) {
                                        Ok(()) => {
                                            this.status_message = Some("已复制二维码文本".into())
                                        }
                                        Err(e) => {
                                            this.status_message = Some(format!("复制失败：{e}"))
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
            root = root.child(qr_box);
        }

        // 浮动标注与动作栏（框选确认后展示；阻止所有鼠标事件穿透到底层画布）
        if let Some((left, top)) = toolbar_pos.filter(|_| self.crop_confirmed) {
            let toolbar = h_flex()
                .absolute()
                .left(px(left))
                .top(px(top))
                .px_2()
                .py_1()
                .gap_1()
                .items_center()
                .rounded(px(10.0))
                .bg(crate::hud_theme::surface())
                .border_1()
                .border_color(crate::hud_theme::border())
                .text_color(crate::hud_theme::text())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                // 标注工具
                .child(
                    Button::new("cap-tool-select")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("选择")
                        .toggled(self.active_tool == CaptureTool::Select)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_tool(CaptureTool::Select, cx);
                        })),
                )
                .child(
                    Button::new("cap-tool-rect")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("矩形")
                        .toggled(self.active_tool == CaptureTool::Rectangle)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_tool(CaptureTool::Rectangle, cx);
                        })),
                )
                .child(
                    Button::new("cap-tool-arrow")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("箭头")
                        .toggled(self.active_tool == CaptureTool::Arrow)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_tool(CaptureTool::Arrow, cx);
                        })),
                )
                .child(
                    Button::new("cap-tool-text")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("文字")
                        .toggled(self.active_tool == CaptureTool::Text)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_tool(CaptureTool::Text, cx);
                        })),
                )
                .child(
                    Button::new("cap-tool-blur")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("模糊")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_tool(CaptureTool::Blur, cx);
                        })),
                )
                // 美化预设
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xFFFFFF22)))
                .child(
                    Button::new("cap-beauty-soft")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("柔和")
                        .toggled(self.beautify == BeautifyPreset::Soft)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Soft, cx);
                        })),
                )
                .child(
                    Button::new("cap-beauty-dark")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("暗色")
                        .toggled(self.beautify == BeautifyPreset::Dark)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Dark, cx);
                        })),
                )
                .child(
                    Button::new("cap-beauty-flat")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("平铺")
                        .toggled(self.beautify == BeautifyPreset::Flat)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.apply_beautify(BeautifyPreset::Flat, cx);
                        })),
                )
                // OCR / 译图 / 二维码
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xFFFFFF22)))
                .child(
                    Button::new("cap-ocr")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label(if self.ocr_busy { "识别中…" } else { "OCR" })
                        .toggled(self.ocr_enabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.ocr_enabled {
                                this.ocr_enabled = false;
                                this.sync_ocr_overlay(cx);
                            } else {
                                this.run_ocr(cx);
                            }
                        })),
                )
                .child(
                    Button::new("cap-translate")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("原位译图")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_inline_translate(cx);
                        })),
                )
                .child(
                    Button::new("cap-qr")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("二维码")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.decode_qr(cx);
                        })),
                )
                // 动作：录屏 / 工作台 / 贴图 / 保存 / 复制 / 退出
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgba(0xFFFFFF22)))
                .child(
                    Button::new("cap-record")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("录屏")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.switch_to_region_record(window, cx);
                        })),
                )
                .child(
                    Button::new("cap-studio")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .secondary()
                        .label("在工作台打开")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_in_studio(window, cx);
                        })),
                )
                .child(
                    Button::new("cap-pin")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .secondary()
                        .label("贴图")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pin_capture(window, cx);
                        })),
                )
                .child(
                    Button::new("cap-save")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .secondary()
                        .label("保存")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_capture_png(window, cx);
                        })),
                )
                .child(
                    Button::new("cap-copy")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .primary()
                        .label("复制")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.copy_capture(window, cx);
                        })),
                )
                .child(
                    Button::new("cap-close")
                        .disabled(self.export_busy)
                        .with_size(Size::XSmall)
                        .ghost()
                        .label("×")
                        .on_click(|_, window, _| {
                            window.remove_window();
                        }),
                );

            root = root.child(toolbar);
        }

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
#[cfg(test)]
mod tests {
    use super::*;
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
}
