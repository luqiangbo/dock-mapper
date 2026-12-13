use crate::{capture_doc, protocol::*};
use figcraft_doc::{
    Document, EffectKind, NodeId, NodeKind,
    color::{Color, PaintKind},
    props::{CrossAlign, LayoutMode, MainAlign},
    text::TextAlignH,
};
use figcraft_engine::{PointerEvent, PointerKind, Session};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

pub type RenderInput = (u64, Arc<Document>, NodeId);
pub type LayerId = NodeId;

pub struct CoreSession {
    session: Mutex<Session>,
    overlay: Mutex<OverlaySnapshot>,
    capture_source: Mutex<Option<Arc<dyn CaptureBgraSource>>>,
}

impl Default for CoreSession {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreSession {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(Session::new()),
            overlay: Mutex::new(OverlaySnapshot::default()),
            capture_source: Mutex::new(None),
        }
    }

    pub fn new_named(name: &str) -> Result<Self, String> {
        let trimmed = name.trim();
        let session = if trimmed.is_empty() {
            Session::new()
        } else {
            Session::with_document(Document::new(trimmed))
        };
        Ok(Self {
            session: Mutex::new(session),
            overlay: Mutex::new(OverlaySnapshot::default()),
            capture_source: Mutex::new(None),
        })
    }

    /// 绑定只读零拷贝截屏 BGRA 像素源（极速截图分层渲染期无需把 4K 底图编码进 figcraft-doc）。
    pub fn set_capture_source(&self, source: Arc<dyn CaptureBgraSource>) -> Result<(), String> {
        *self
            .capture_source
            .lock()
            .map_err(|_| "截屏像素源锁损坏")? = Some(source);
        Ok(())
    }

    fn capture_source(&self) -> Option<Arc<dyn CaptureBgraSource>> {
        self.capture_source.lock().ok().and_then(|g| g.clone())
    }

    /// 懒注入截屏底图到 `figcraft-doc` 最底层（仅在美化、原位译图、或转入工作台时按需触发一次）。
    pub fn ensure_screenshot_injected(&self) -> Result<u64, String> {
        if let Some(existing) = self.primary_frame_id()? {
            return Ok(existing);
        }
        let src = self
            .capture_source()
            .ok_or_else(|| "未找到截屏底图数据源".to_string())?;
        let bgra = src
            .bgra_bytes()
            .ok_or_else(|| "截屏底图帧不可读".to_string())?;
        let width = src.width();
        let height = src.height();
        let scale = src.scale_factor().max(0.5);
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        for (dst, s) in rgba.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
            dst[0] = s[2];
            dst[1] = s[1];
            dst[2] = s[0];
            dst[3] = 255;
        }
        let img = image::RgbaImage::from_raw(width, height, rgba)
            .ok_or_else(|| "构造截屏底图 RGBA 失败".to_string())?;
        let id = capture_doc::inject_at_bottom(&mut *self.lock()?, &img, scale, [0.0, 0.0])?;
        Ok(id.0)
    }

    /// 打开本地 `.figcraft` / `.svg` / 图片等 FigCraft 支持的文件。
    pub fn open_file(path: &Path) -> Result<Self, String> {
        let path_str = path.to_str().ok_or("文件路径包含非 UTF-8 字符")?;
        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": path_str}))
            .map_err(|e| format!("打开文件失败：{e}"))?;
        Ok(Self {
            session: Mutex::new(s),
            overlay: Mutex::new(OverlaySnapshot::default()),
            capture_source: Mutex::new(None),
        })
    }

    /// 将本地 PNG/JPG/WebP 图片作为独立文档打开（供原生贴图右键转入 Studio 使用）。
    pub fn open_image_file(path: &Path, scale: f32) -> Result<(Self, u64), String> {
        let img = image::open(path)
            .map_err(|e| format!("读取图片失败：{e}"))?
            .to_rgba8();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("贴图画板");
        let core = Self::new_named(stem)?;
        let frame_id = core.inject_screenshot(&img, scale.max(0.5), [0.0, 0.0])?;
        Ok((core, frame_id.0))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Session>, String> {
        self.session
            .lock()
            .map_err(|_| "文档锁已损坏，请重新打开窗口".into())
    }

    pub fn inject_screenshot(
        &self,
        image: &image::RgbaImage,
        scale: f32,
        origin: [f32; 2],
    ) -> Result<NodeId, String> {
        capture_doc::inject(&mut *self.lock()?, image, scale, origin)
    }

    pub fn inject_screenshot_id(
        &self,
        image: &image::RgbaImage,
        scale: f32,
        origin: [f32; 2],
    ) -> Result<u64, String> {
        Ok(self.inject_screenshot(image, scale, origin)?.0)
    }

    pub fn primary_frame_id(&self) -> Result<Option<u64>, String> {
        let s = self.lock()?;
        let ds = s.ds().map_err(|e| e.to_string())?;
        Ok(find_primary_frame(&ds.doc, ds.page).map(|id| id.0))
    }

    pub fn set_overlay(&self, overlay: OverlaySnapshot) -> Result<(), String> {
        *self.overlay.lock().map_err(|_| "覆盖层锁损坏")? = overlay;
        Ok(())
    }

    pub fn update_overlay(&self, f: impl FnOnce(&mut OverlaySnapshot)) -> Result<(), String> {
        let mut guard = self.overlay.lock().map_err(|_| "覆盖层锁损坏")?;
        f(&mut guard);
        Ok(())
    }

    /// 保存当前文档为 `.figcraft`；若未提供路径且文档已有路径则原地保存。
    pub fn save_figcraft(&self, path: Option<&Path>) -> Result<PathBuf, String> {
        let mut s = self.lock()?;
        let target = if let Some(p) = path {
            let p_str = p.to_str().ok_or("保存路径包含非 UTF-8 字符")?;
            s.execute("file.saveAs", &json!({"path": p_str}))
                .map_err(|e| format!("保存 .figcraft 失败：{e}"))?;
            s.ds()
                .map_err(|e| e.to_string())?
                .path
                .clone()
                .map(PathBuf::from)
                .unwrap_or_else(|| p.to_path_buf())
        } else {
            let existing = s
                .ds()
                .map_err(|e| e.to_string())?
                .path
                .clone()
                .ok_or("当前文档尚未指定保存路径，请使用另存为")?;
            s.execute("file.save", &json!({"overwrite": true}))
                .map_err(|e| format!("保存 .figcraft 失败：{e}"))?;
            PathBuf::from(existing)
        };
        Ok(target)
    }

    /// 导入本地 `.svg`（可编辑矢量 Frame）或图片到当前画板。
    pub fn import_svg(&self, path: &Path) -> Result<(), String> {
        let path_str = path.to_str().ok_or("导入路径包含非 UTF-8 字符")?;
        let mut s = self.lock()?;
        s.execute("file.import", &json!({"path": path_str}))
            .map_err(|e| format!("导入 SVG 失败：{e}"))?;
        Ok(())
    }

    /// 导出当前选中图层（无选中时导出当前页）为 PNG / WebP / SVG / PDF。
    pub fn export_file(&self, kind: ExportKind, path: &Path, scale: f64) -> Result<(), String> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err("导出倍率无效".into());
        }
        let path_str = path.to_str().ok_or("导出路径包含非 UTF-8 字符")?;
        let mut s = self.lock()?;
        let params = match kind {
            ExportKind::Png | ExportKind::Webp => {
                json!({"format": kind.figcraft_format(), "scale": scale, "path": path_str})
            }
            ExportKind::Svg => json!({"path": path_str}),
            ExportKind::Pdf => json!({"format": "pdf", "path": path_str}),
        };
        let cmd = match kind {
            ExportKind::Svg => "file.exportSvg",
            _ => "file.export",
        };
        s.execute(cmd, &params)
            .map(|_| ())
            .map_err(|e| format!("导出 {} 失败：{e}", kind.extension().to_uppercase()))
    }

    /// 按导出对话框完整配置（格式、倍率、质量、背景透明/画布色、整页/选中范围）执行后台导出。
    pub fn export_with_config(&self, config: &ExportConfig, path: &Path) -> Result<(), String> {
        let scale = config.scale.clamp(0.5, 8.0);
        let path_str = path.to_str().ok_or("导出路径包含非 UTF-8 字符")?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建输出目录失败：{e}"))?;
            }
        }

        let (doc, page, selection_ids, page_bg) = {
            let s = self.lock()?;
            let ds = s.ds().map_err(|e| e.to_string())?;
            let page_bg = ds
                .doc
                .node(ds.page)
                .and_then(|n| match n.kind {
                    NodeKind::Page { background, .. } => Some(background),
                    _ => None,
                })
                .unwrap_or(Color::DEFAULT_PAGE);
            (ds.doc.clone(), ds.page, ds.selection.clone(), page_bg)
        };

        if config.scope == ExportScope::Selection && selection_ids.is_empty() {
            return Err("当前没有选中的图层对象".into());
        }

        match config.format {
            ExportKind::Png | ExportKind::Webp => {
                let mut pix = if config.scope == ExportScope::Selection {
                    let area = selection_ids
                        .iter()
                        .filter_map(|id| doc.world_bounds(*id))
                        .reduce(|a, b| a.union(b))
                        .ok_or("选中对象尺寸为空")?;
                    figcraft_render::render_area(&doc, &selection_ids, area, scale)
                        .ok_or("渲染选中对象失败：尺寸为空或超出限制")?
                } else {
                    let page_bounds = doc
                        .node(page)
                        .into_iter()
                        .flat_map(|p| p.children.iter().copied())
                        .filter_map(|id| doc.world_bounds(id))
                        .reduce(|a, b| a.union(b))
                        .unwrap_or(figcraft_doc::geom::Rect::new(0.0, 0.0, 800.0, 600.0));
                    let width = (page_bounds.width() * scale).round().clamp(1.0, 16384.0) as u32;
                    let height = (page_bounds.height() * scale).round().clamp(1.0, 16384.0) as u32;
                    let view = figcraft_render::View {
                        origin: (page_bounds.x0, page_bounds.y0),
                        scale,
                        width,
                        height,
                    };
                    let opts = figcraft_render::Options {
                        background: if config.transparent_background {
                            Some(Color::TRANSPARENT)
                        } else {
                            None
                        },
                        lod: false,
                        ..Default::default()
                    };
                    figcraft_render::render_view(&doc, page, &view, &opts)
                        .ok_or("渲染当前画布失败：尺寸为空或超出限制")?
                };
                figcraft_render::to_srgb(&mut pix, doc.color_profile);
                let mut rgba = figcraft_render::to_rgba8(&pix);
                if config.scope == ExportScope::Selection && !config.transparent_background {
                    let bg = page_bg.to_rgba8();
                    for px in rgba.chunks_exact_mut(4) {
                        let a = px[3] as u32;
                        if a < 255 {
                            let inv = 255 - a;
                            px[0] = ((px[0] as u32 * a + bg[0] as u32 * inv + 127) / 255) as u8;
                            px[1] = ((px[1] as u32 * a + bg[1] as u32 * inv + 127) / 255) as u8;
                            px[2] = ((px[2] as u32 * a + bg[2] as u32 * inv + 127) / 255) as u8;
                            px[3] = 255;
                        }
                    }
                }
                let img = image::RgbaImage::from_raw(pix.width(), pix.height(), rgba)
                    .ok_or("导出像素长度错误")?;
                let fmt = match config.format {
                    ExportKind::Png => image::ImageFormat::Png,
                    ExportKind::Webp => image::ImageFormat::WebP,
                    _ => unreachable!(),
                };
                img.save_with_format(path, fmt)
                    .map_err(|e| format!("保存 {} 失败：{e}", config.format.extension().to_uppercase()))
            }
            ExportKind::Svg | ExportKind::Pdf => {
                let mut s = self.lock()?;
                let ids_json: Option<Vec<NodeId>> = if config.scope == ExportScope::Selection {
                    Some(selection_ids)
                } else {
                    doc.node(page).map(|p| p.children.clone())
                };
                let mut params = match config.format {
                    ExportKind::Svg => json!({"path": path_str}),
                    ExportKind::Pdf => json!({"format": "pdf", "path": path_str}),
                    _ => unreachable!(),
                };
                if let Some(ids) = ids_json.filter(|v| !v.is_empty()) {
                    params["ids"] = json!(ids);
                }
                let cmd = if config.format == ExportKind::Svg {
                    "file.exportSvg"
                } else {
                    "file.export"
                };
                s.execute(cmd, &params)
                    .map(|_| ())
                    .map_err(|e| format!("导出 {} 失败：{e}", config.format.extension().to_uppercase()))
            }
        }
    }

    /// CPU 导出入口；GPUI 调用方应在后台执行。
    pub fn export_rgba(&self, node: NodeId, scale: f64) -> Result<image::RgbaImage, String> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err("导出倍率无效".into());
        }
        let (_, doc, _) = self.current_render_input()?;
        let mut pix = figcraft_render::render_node(&doc, node, scale)
            .ok_or("导出失败：尺寸为空或超出限制")?;
        figcraft_render::to_srgb(&mut pix, doc.color_profile);
        image::RgbaImage::from_raw(pix.width(), pix.height(), figcraft_render::to_rgba8(&pix))
            .ok_or("导出像素长度错误".into())
    }

    /// 按世界坐标矩形导出当前页面内容为 straight sRGB RGBA（用于极速截图选区复制/保存/贴图/OCR）。
    pub fn export_crop_rgba(&self, crop_world: RectF, scale: f64) -> Result<image::RgbaImage, String> {
        if !scale.is_finite()
            || scale <= 0.0
            || !crop_world.x.is_finite()
            || !crop_world.y.is_finite()
            || !crop_world.w.is_finite()
            || !crop_world.h.is_finite()
            || crop_world.w <= 0.0
            || crop_world.h <= 0.0
        {
            return Err("导出选区或倍率无效".into());
        }
        let (_, doc, page) = self.current_render_input()?;
        let has_injected_frame = find_primary_frame(&doc, page).is_some();

        // 分层截图快路径：底图仍在零拷贝 BGRA 源中未编码进文档时，直接局部裁剪底图并仅光栅化透明标注层合成。
        if !has_injected_frame {
            if let Some(src) = self.capture_source() {
                if let Some(mut base) = capture_doc::crop_rgba_from_bgra_source(
                    src.as_ref(),
                    crop_world.x as f64,
                    crop_world.y as f64,
                    crop_world.w as f64,
                    crop_world.h as f64,
                ) {
                    let has_annotations = doc
                        .node(page)
                        .is_some_and(|n| !n.children.is_empty());
                    if !has_annotations {
                        return Ok(base);
                    }
                    let view = figcraft_render::View {
                        origin: (crop_world.x as f64, crop_world.y as f64),
                        scale,
                        width: base.width(),
                        height: base.height(),
                    };
                    let opts = figcraft_render::Options {
                        background: Some(Color::TRANSPARENT),
                        lod: false,
                        ..Default::default()
                    };
                    if let Some(mut pix) = figcraft_render::render_view(&doc, page, &view, &opts) {
                        figcraft_render::to_srgb(&mut pix, doc.color_profile);
                        let overlay = pix.data(); // premultiplied RGBA8
                        let base_raw = base.as_mut();
                        for (dst, src_px) in base_raw
                            .chunks_exact_mut(4)
                            .zip(overlay.chunks_exact(4))
                        {
                            let a = src_px[3] as u32;
                            if a == 0 {
                                continue;
                            }
                            if a == 255 {
                                dst[0] = src_px[0];
                                dst[1] = src_px[1];
                                dst[2] = src_px[2];
                                dst[3] = 255;
                            } else {
                                let inv_a = 255 - a;
                                dst[0] = (src_px[0] as u32 + (dst[0] as u32 * inv_a + 127) / 255).min(255) as u8;
                                dst[1] = (src_px[1] as u32 + (dst[1] as u32 * inv_a + 127) / 255).min(255) as u8;
                                dst[2] = (src_px[2] as u32 + (dst[2] as u32 * inv_a + 127) / 255).min(255) as u8;
                                dst[3] = 255;
                            }
                        }
                    }
                    return Ok(base);
                }
            }
        }

        let width = (crop_world.w as f64 * scale).round().clamp(1.0, 16384.0) as u32;
        let height = (crop_world.h as f64 * scale).round().clamp(1.0, 16384.0) as u32;
        let view = figcraft_render::View {
            origin: (crop_world.x as f64, crop_world.y as f64),
            scale,
            width,
            height,
        };
        let opts = figcraft_render::Options {
            background: None,
            lod: false,
            ..Default::default()
        };
        let mut pix = figcraft_render::render_view(&doc, page, &view, &opts)
            .ok_or("导出选区渲染失败：尺寸为空或超出限制")?;
        figcraft_render::to_srgb(&mut pix, doc.color_profile);
        image::RgbaImage::from_raw(pix.width(), pix.height(), figcraft_render::to_rgba8(&pix))
            .ok_or("导出选区像素长度错误".into())
    }

    pub fn export_crop_png_bytes(&self, crop_world: RectF, scale: f64) -> Result<Vec<u8>, String> {
        let rgba = self.export_crop_rgba(crop_world, scale)?;
        let mut buf = std::io::Cursor::new(Vec::new());
        rgba.write_to(&mut buf, image::ImageFormat::Png)
            .map_err(|e| format!("编码 PNG 失败：{e}"))?;
        Ok(buf.into_inner())
    }

    /// 同一 sRGB、straight RGBA 输出可交给平台剪贴板；不反向依赖 Win32。
    pub fn copy_to_clipboard(
        &self,
        node: NodeId,
        scale: f64,
        sink: impl FnOnce(u32, u32, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let img = self.export_rgba(node, scale)?;
        sink(img.width(), img.height(), img.as_raw())
    }

    pub fn export_png(
        &self,
        node: NodeId,
        scale: f64,
        path: &Path,
    ) -> Result<(), String> {
        self.export_rgba(node, scale)?
            .save_with_format(path, image::ImageFormat::Png)
            .map_err(|e| e.to_string())
    }
}

impl SessionPort for CoreSession {
    fn run_command(&self, id: &str, params: &str) -> Result<(), String> {
        let p: Value = serde_json::from_str(params).map_err(|e| format!("命令 JSON 无效：{e}"))?;
        let mut s = self.lock()?;
        match id {
            "capture.translate" => capture_doc::translate(&mut s, &p),
            "capture.beautify" => {
                let frame: NodeId = serde_json::from_value(p["frame"].clone())
                    .map_err(|e| format!("底图 Frame 无效：{e}"))?;
                if !s
                    .doc()
                    .map_err(|e| e.to_string())?
                    .node(frame)
                    .is_some_and(|n| matches!(n.kind, NodeKind::Frame))
                {
                    return Err("美化目标必须是截图 Frame".into());
                }
                let preset = p["preset"].as_str().unwrap_or("soft");
                let (radius, blur, default_bg) = match preset {
                    "soft" => (24, 32, "#E8EDF5"),
                    "dark" => (16, 40, "#171B24"),
                    "flat" => (0, 0, "#FFFFFF"),
                    _ => return Err("未知美化预设".into()),
                };
                let background = p["background"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(default_bg);
                let effects = if preset == "flat" {
                    json!([])
                } else {
                    json!([{"type":"dropShadow","color":{"r":0.0,"g":0.0,"b":0.0,"a":0.3},"offset":[0,12],"radius":blur}])
                };
                s.grouped("Beautify screenshot", |s| {
                    s.execute(
                        "node.set",
                        &json!({"id":frame,"props":{"cornerRadius":radius,"effects":effects}}),
                    )?;
                    s.execute("page.setBackground", &json!({"color":background}))?;
                    Ok(())
                })
                .map_err(|e| e.to_string())
            }
            "capture.addRect" => capture_doc::add_shape_annotation(&mut s, &p, false),
            "capture.addEllipse" => capture_doc::add_shape_annotation(&mut s, &p, true),
            "capture.addLine" => capture_doc::add_line_annotation(&mut s, &p),
            "capture.addArrow" => capture_doc::add_arrow_annotation(&mut s, &p),
            "capture.addFreehand" => capture_doc::add_freehand_annotation(&mut s, &p),
            "capture.addText" => capture_doc::add_text_annotation(&mut s, &p),
            "capture.addMosaic" => {
                let src = self.capture_source();
                capture_doc::add_mosaic_or_blur(&mut s, &p, false, false, src.as_deref())
            }
            "capture.addBlur" => capture_doc::add_mosaic_or_blur(&mut s, &p, true, true, None),
            _ => s.execute(id, &p).map(|_| ()).map_err(|e| e.to_string()),
        }
    }

    fn handle_pointer(&self, event: CanvasPointerEvent, vp: ViewportState) -> Result<bool, String> {
        use CanvasPointerEvent::*;
        let (kind, w, p, shift, alt, ctrl) = match event {
            Down {
                world_pos,
                screen_pos,
                button: 0,
                shift,
                alt,
                ctrl,
            } => (PointerKind::Down, world_pos, screen_pos, shift, alt, ctrl),
            Up {
                world_pos,
                screen_pos,
                button: 0,
                shift,
                alt,
                ctrl,
            } => (PointerKind::Up, world_pos, screen_pos, shift, alt, ctrl),
            Move {
                world_pos,
                screen_pos,
                shift,
                alt,
                ctrl,
            } => (PointerKind::Move, world_pos, screen_pos, shift, alt, ctrl),
            Hover {
                world_pos,
                screen_pos,
                shift,
                alt,
                ctrl,
            } => (PointerKind::Hover, world_pos, screen_pos, shift, alt, ctrl),
            DoubleClick {
                world_pos,
                screen_pos,
                shift,
                alt,
                ctrl,
            } => (
                PointerKind::DoubleClick,
                world_pos,
                screen_pos,
                shift,
                alt,
                ctrl,
            ),
            _ => return Ok(false),
        };
        let mut s = self.lock()?;
        let before = s.ds().map_err(|e| e.to_string())?.revision;
        s.pointer(&PointerEvent {
            kind,
            x: w[0] as f64,
            y: w[1] as f64,
            sx: p[0] as f64,
            sy: p[1] as f64,
            shift,
            alt,
            cmd: ctrl,
            ctrl,
            space: false,
            zoom: vp.zoom as f64,
            pressure: None,
        })
        .map_err(|e| e.to_string())?;
        Ok(before != s.ds().map_err(|e| e.to_string())?.revision)
    }

    fn current_render_input(&self) -> Result<(u64, Arc<Document>, NodeId), String> {
        let s = self.lock()?;
        let d = s.ds().map_err(|e| e.to_string())?;
        Ok((d.revision, d.doc.clone(), d.page))
    }

    fn overlay_snapshot(&self) -> Result<OverlaySnapshot, String> {
        let mut o = self.overlay.lock().map_err(|_| "覆盖层锁损坏")?.clone();
        let s = self.lock()?;
        let doc = s.doc().map_err(|e| e.to_string())?;
        let mut bounds = None::<figcraft_doc::geom::Rect>;
        for id in s.selection() {
            if let Some(b) = doc.world_bounds(id) {
                bounds = Some(bounds.map_or(b, |a| a.union(b)));
            }
        }
        o.selection_bounds = bounds.map(|r| RectF {
            x: r.x0 as f32,
            y: r.y0 as f32,
            w: r.width() as f32,
            h: r.height() as f32,
        });
        o.marquee_rect = s.tool.overlay.marquee.map(|m| RectF {
            x: m[0].min(m[2]) as f32,
            y: m[1].min(m[3]) as f32,
            w: (m[2] - m[0]).abs() as f32,
            h: (m[3] - m[1]).abs() as f32,
        });
        o.measure_box = s.tool.overlay.measure_box.map(|m| RectF {
            x: m[0].min(m[2]) as f32,
            y: m[1].min(m[3]) as f32,
            w: (m[2] - m[0]).abs() as f32,
            h: (m[3] - m[1]).abs() as f32,
        });
        o.snap_guides = s
            .tool
            .overlay
            .guides
            .iter()
            .map(|g| GuideLine {
                start: [g.x0 as f32, g.y0 as f32],
                end: [g.x1 as f32, g.y1 as f32],
                label: g.label.clone(),
                dashed: g.dashed,
            })
            .collect();
        o.cursor_hint = map_engine_cursor(s.tool.overlay.cursor);
        Ok(o)
    }

    fn document_overview(&self) -> Result<DocumentOverview, String> {
        let s = self.lock()?;
        let ds = s.ds().map_err(|e| e.to_string())?;
        let doc = &ds.doc;
        let active_page = ds.page;
        let selected_set: std::collections::HashSet<NodeId> =
            ds.selection.iter().copied().collect();

        let mut pages = Vec::with_capacity(doc.pages.len());
        let mut page_background_hex = "#FFFFFF".to_string();
        for &pid in &doc.pages {
            if let Some(pnode) = doc.node(pid) {
                let bg = match &pnode.kind {
                    NodeKind::Page { background, .. } => format_color_hex(*background),
                    _ => format_color_hex(Color::DEFAULT_PAGE),
                };
                if pid == active_page {
                    page_background_hex = bg.clone();
                }
                pages.push(PageSummary {
                    id: pid.0,
                    name: if pnode.name.is_empty() {
                        format!("Page {}", pid.0)
                    } else {
                        pnode.name.clone()
                    },
                    active: pid == active_page,
                    background_hex: bg,
                });
            }
        }

        let mut layers = Vec::new();
        let mut content_bounds = None::<figcraft_doc::geom::Rect>;
        if let Some(page_node) = doc.node(active_page) {
            for &child_id in page_node.children.iter().rev() {
                if let Some(wb) = doc.world_bounds(child_id) {
                    content_bounds = Some(content_bounds.map_or(wb, |a| a.union(wb)));
                }
                collect_layers(doc, child_id, 0, &selected_set, &mut layers);
            }
        }

        let inspector = ds
            .selection
            .first()
            .and_then(|&id| build_inspector(doc, id));

        let title = if doc.name.trim().is_empty() {
            ds.path
                .as_deref()
                .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
                .unwrap_or("未命名画板")
                .to_string()
        } else {
            doc.name.clone()
        };

        let selection_bounds = ds
            .selection
            .iter()
            .filter_map(|&id| doc.world_bounds(id))
            .reduce(|a, b| a.union(b))
            .map(|r| RectF {
                x: r.x0 as f32,
                y: r.y0 as f32,
                w: r.width() as f32,
                h: r.height() as f32,
            });

        let can_boolean_ops = ds.selection.len() >= 2
            && ds.selection.iter().all(|&id| {
                doc.node(id).is_some_and(|n| {
                    matches!(
                        n.kind,
                        NodeKind::Rectangle
                            | NodeKind::Ellipse { .. }
                            | NodeKind::Polygon { .. }
                            | NodeKind::Star { .. }
                            | NodeKind::Line
                            | NodeKind::Vector { .. }
                            | NodeKind::BooleanOp { .. }
                    )
                })
            });
        let can_ungroup = ds.selection.iter().any(|&id| {
            doc.node(id).is_some_and(|n| {
                matches!(
                    n.kind,
                    NodeKind::Group | NodeKind::Frame | NodeKind::BooleanOp { .. }
                )
            })
        });

        Ok(DocumentOverview {
            title,
            file_path: ds.path.as_ref().map(PathBuf::from),
            dirty: ds.is_dirty(),
            active_tool: s.tool.tool.id().to_string(),
            page_id: active_page.0,
            page_background_hex,
            pages,
            layers,
            selection: ds.selection.iter().map(|id| id.0).collect(),
            inspector,
            can_undo: !ds.history.undo.is_empty(),
            can_redo: !ds.history.redo.is_empty(),
            can_boolean_ops,
            can_ungroup,
            primary_frame_id: find_primary_frame(doc, active_page).map(|id| id.0),
            content_bounds: content_bounds.map(|r| RectF {
                x: r.x0 as f32,
                y: r.y0 as f32,
                w: r.width() as f32,
                h: r.height() as f32,
            }),
            selection_bounds,
        })
    }

    fn hit_select_at_world(&self, world_pos: [f32; 2]) -> Result<bool, String> {
        let mut s = self.lock()?;
        let (wx, wy) = (world_pos[0] as f64, world_pos[1] as f64);
        let (already_in_selection, hit_id, had_selection) = {
            let ds = s.ds().map_err(|e| e.to_string())?;
            let doc = &ds.doc;
            let sel_bounds = ds
                .selection
                .iter()
                .filter_map(|&id| doc.world_bounds(id))
                .reduce(|a, b| a.union(b));
            let in_sel = sel_bounds.is_some_and(|b| {
                wx >= b.x0 && wx <= b.x1 && wy >= b.y0 && wy <= b.y1
            });
            let hit = if in_sel {
                None
            } else {
                hit_topmost_node(doc, ds.page, wx, wy)
            };
            (in_sel, hit, !ds.selection.is_empty())
        };
        if already_in_selection {
            return Ok(false);
        }
        if let Some(id) = hit_id {
            s.execute("select.set", &json!({"ids": [id]}))
                .map_err(|e| e.to_string())?;
            Ok(true)
        } else if had_selection {
            s.execute("select.none", &json!({}))
                .map_err(|e| e.to_string())?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

fn hit_topmost_node(doc: &Document, container: NodeId, wx: f64, wy: f64) -> Option<NodeId> {
    let parent = doc.node(container)?;
    for &child_id in parent.children.iter().rev() {
        let Some(node) = doc.node(child_id) else {
            continue;
        };
        if !node.visible || node.locked {
            continue;
        }
        if !matches!(node.kind, NodeKind::Group) {
            if let Some(wb) = doc.world_bounds(child_id) {
                if wx >= wb.x0 && wx <= wb.x1 && wy >= wb.y0 && wy <= wb.y1 {
                    if matches!(node.kind, NodeKind::Frame) {
                        if let Some(nested) = hit_topmost_node(doc, child_id, wx, wy) {
                            return Some(nested);
                        }
                    }
                    return Some(child_id);
                }
            }
        } else if let Some(wb) = doc.world_bounds(child_id) {
            if wx >= wb.x0 && wx <= wb.x1 && wy >= wb.y0 && wy <= wb.y1 {
                return Some(child_id);
            }
        }
    }
    None
}

fn map_engine_cursor(cursor: figcraft_engine::tools::Cursor) -> CanvasCursorHint {
    use figcraft_engine::tools::Cursor;
    match cursor {
        Cursor::Crosshair => CanvasCursorHint::Crosshair,
        Cursor::Move => CanvasCursorHint::Move,
        Cursor::Resize(deg) => {
            let a = deg.rem_euclid(180.0);
            if !(22.5..157.5).contains(&a) {
                CanvasCursorHint::ResizeH
            } else if (67.5..112.5).contains(&a) {
                CanvasCursorHint::ResizeV
            } else if a < 67.5 {
                CanvasCursorHint::ResizeNwSe
            } else {
                CanvasCursorHint::ResizeNeSw
            }
        }
        Cursor::Rotate(_) => CanvasCursorHint::Rotate,
        Cursor::Grab => CanvasCursorHint::Grab,
        Cursor::Grabbing => CanvasCursorHint::Grabbing,
        Cursor::Text => CanvasCursorHint::Text,
        Cursor::Copy => CanvasCursorHint::Copy,
        _ => CanvasCursorHint::Default,
    }
}

fn format_color_hex(color: Color) -> String {
    let hex = color.to_hex();
    if hex.starts_with('#') {
        hex
    } else {
        format!("#{hex}")
    }
}

fn find_primary_frame(doc: &Document, page: NodeId) -> Option<NodeId> {
    let page_node = doc.node(page)?;
    page_node
        .children
        .iter()
        .copied()
        .find(|&id| {
            doc.node(id)
                .is_some_and(|n| matches!(n.kind, NodeKind::Frame))
        })
}

fn collect_layers(
    doc: &Document,
    id: NodeId,
    depth: usize,
    selected: &std::collections::HashSet<NodeId>,
    out: &mut Vec<LayerItem>,
) {
    let Some(node) = doc.node(id) else {
        return;
    };
    let display_name = if node.name.trim().is_empty() {
        node.kind.label().to_string()
    } else {
        node.name.clone()
    };
    out.push(LayerItem {
        id: id.0,
        parent_id: node.parent.map(|p| p.0),
        name: display_name,
        kind: node.kind.label().to_string(),
        depth,
        visible: node.visible,
        locked: node.locked,
        selected: selected.contains(&id),
        has_children: !node.children.is_empty(),
    });
    for &child in node.children.iter().rev() {
        collect_layers(doc, child, depth + 1, selected, out);
    }
}

fn build_inspector(doc: &Document, id: NodeId) -> Option<InspectorSnapshot> {
    let node = doc.node(id)?;
    let [a, b, _, _, tx, ty] = node.transform.as_coeffs();
    let mut rotation = -b.atan2(a).to_degrees();
    if rotation.abs() < 1e-9 {
        rotation = 0.0;
    } else if rotation <= -180.0 {
        rotation += 360.0;
    }

    let fill_hex = node.fills.iter().find_map(|p| {
        if !p.visible {
            return None;
        }
        match &p.kind {
            PaintKind::Solid { color } => Some(format_color_hex(*color)),
            _ => None,
        }
    });
    let stroke_hex = node.strokes.iter().find_map(|p| {
        if !p.visible {
            return None;
        }
        match &p.kind {
            PaintKind::Solid { color } => Some(format_color_hex(*color)),
            _ => None,
        }
    });

    let mut has_shadow = false;
    let mut shadow_radius = 12.0;
    let mut shadow_offset_y = 6.0;
    let mut has_layer_blur = false;
    let mut layer_blur_radius = 8.0;
    let mut has_background_blur = false;
    let mut background_blur_radius = 16.0;
    let mut effects = Vec::with_capacity(node.effects.len());

    for (index, eff) in node.effects.iter().enumerate() {
        match &eff.kind {
            EffectKind::DropShadow(sh) => {
                if eff.visible {
                    has_shadow = true;
                    shadow_radius = sh.radius;
                    shadow_offset_y = sh.offset.1;
                }
                effects.push(EffectItemSnapshot {
                    index,
                    kind: "dropShadow".to_string(),
                    visible: eff.visible,
                    radius: sh.radius,
                    offset_x: sh.offset.0,
                    offset_y: sh.offset.1,
                    spread: sh.spread,
                    color_hex: Some(format_color_hex(sh.color)),
                    color_alpha: sh.color.a,
                });
            }
            EffectKind::InnerShadow(sh) => {
                effects.push(EffectItemSnapshot {
                    index,
                    kind: "innerShadow".to_string(),
                    visible: eff.visible,
                    radius: sh.radius,
                    offset_x: sh.offset.0,
                    offset_y: sh.offset.1,
                    spread: sh.spread,
                    color_hex: Some(format_color_hex(sh.color)),
                    color_alpha: sh.color.a,
                });
            }
            EffectKind::LayerBlur(bl) => {
                if eff.visible {
                    has_layer_blur = true;
                    layer_blur_radius = bl.radius;
                }
                effects.push(EffectItemSnapshot {
                    index,
                    kind: "layerBlur".to_string(),
                    visible: eff.visible,
                    radius: bl.radius,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    spread: 0.0,
                    color_hex: None,
                    color_alpha: 1.0,
                });
            }
            EffectKind::BackgroundBlur(bl) => {
                if eff.visible {
                    has_background_blur = true;
                    background_blur_radius = bl.radius;
                }
                effects.push(EffectItemSnapshot {
                    index,
                    kind: "backgroundBlur".to_string(),
                    visible: eff.visible,
                    radius: bl.radius,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    spread: 0.0,
                    color_hex: None,
                    color_alpha: 1.0,
                });
            }
            _ => {}
        }
    }

    let is_frame = matches!(node.kind, NodeKind::Frame | NodeKind::Component { .. });
    let supports_corners = matches!(
        node.kind,
        NodeKind::Rectangle
            | NodeKind::Frame
            | NodeKind::Polygon { .. }
            | NodeKind::Star { .. }
            | NodeKind::BooleanOp { .. }
            | NodeKind::Component { .. }
            | NodeKind::Instance { .. }
    );
    let has_parent_frame = node.parent.is_some_and(|pid| {
        doc.node(pid)
            .is_some_and(|p| !matches!(p.kind, NodeKind::Page { .. }))
    });
    let auto_layout = node.layout.as_ref().map(|al| AutoLayoutSnapshot {
        direction: match al.mode {
            LayoutMode::Horizontal => "horizontal",
            LayoutMode::Vertical => "vertical",
            LayoutMode::Grid => "grid",
        }
        .to_string(),
        gap: al.gap,
        padding: al.padding,
        main_align: match al.main_align {
            MainAlign::Min => "min",
            MainAlign::Center => "center",
            MainAlign::Max => "max",
            MainAlign::SpaceBetween => "spaceBetween",
            MainAlign::SpaceAround => "spaceAround",
            MainAlign::SpaceEvenly => "spaceEvenly",
        }
        .to_string(),
        cross_align: match al.cross_align {
            CrossAlign::Min => "min",
            CrossAlign::Center => "center",
            CrossAlign::Max => "max",
            CrossAlign::Baseline => "baseline",
        }
        .to_string(),
    });

    let text = match &node.kind {
        NodeKind::Text(td) => {
            let align = match td.align_h {
                TextAlignH::Left => "left",
                TextAlignH::Center => "center",
                TextAlignH::Right => "right",
                TextAlignH::Justified => "justified",
            };
            Some(TextInspectorSnapshot {
                characters: td.characters.clone(),
                font_family: td.style.font_family.clone(),
                font_style: td.style.font_style.clone(),
                font_size: td.style.font_size,
                text_align: align.to_string(),
            })
        }
        _ => None,
    };

    Some(InspectorSnapshot {
        node_id: id.0,
        name: if node.name.trim().is_empty() {
            node.kind.label().to_string()
        } else {
            node.name.clone()
        },
        kind: node.kind.label().to_string(),
        visible: node.visible,
        locked: node.locked,
        opacity: node.opacity,
        x: tx,
        y: ty,
        width: node.width,
        height: node.height,
        rotation,
        fill_hex,
        stroke_hex,
        stroke_weight: node.stroke.weight,
        corner_radius: node.corners.radii[0],
        corner_radii: node.corners.radii,
        supports_corners,
        is_frame,
        has_parent_frame,
        auto_layout,
        effects,
        has_shadow,
        shadow_radius,
        shadow_offset_y,
        has_layer_blur,
        layer_blur_radius,
        has_background_blur,
        background_blur_radius,
        text,
    })
}
