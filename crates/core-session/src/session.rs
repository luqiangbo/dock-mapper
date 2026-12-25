mod inspector;

use crate::{capture_doc, protocol::*, spotlight_watermark};
use figcraft_doc::{
    Document, EffectKind, HConstraint, NodeId, NodeKind, StrokeCap, StrokeJoin, VConstraint,
    color::{Color, Paint, PaintKind},
    props::{CrossAlign, LayoutMode, MainAlign, Sizing, StrokeAlign},
    text::{LetterSpacing, LineHeight, TextAlignH, TextAlignV, TextAutoResize},
};
use figcraft_engine::{PointerEvent, PointerKind, Session, tools::ToolId};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once};

/// 确保 FigCraft 全局字体库已完成一次本机系统字体扫描（Windows `C:\Windows\Fonts` 与用户字体目录）。
/// 锁定版 `figcraft-text` 在无 `CRAFT_FONTS_DIR` 内嵌字体且未开启 `ON_DEMAND` 时默认字体库为空，
/// 会导致所有文本节点排版宽度退化为 `1px` 且画布渲染空白；通过无副作用只读命令 `text.standIns`
/// 触发一次 `figcraft_text::scan_system_fonts()` 即可永久修复（零额外依赖、零撤销历史污染）。
pub fn ensure_system_fonts_scanned() {
    static SCAN_ONCE: Once = Once::new();
    SCAN_ONCE.call_once(|| {
        let mut s = Session::new();
        if let Err(err) = s.execute("text.standIns", &json!({})) {
            eprintln!("core-session: 初始化 FigCraft 系统字体扫描失败：{err}");
        }
    });
}

/// 将原位译文覆盖块以 FigCraft 高清排版合成到给定的 RGBA 图像上（截图导出与贴图翻译共用）。
pub fn paint_translation_overlays_onto_rgba(
    base: &mut image::RgbaImage,
    crop_world: RectF,
    scale: f64,
    overlays: &[crate::protocol::TranslationOverlayBlock],
) -> Result<(), String> {
    if overlays.is_empty() {
        return Ok(());
    }
    ensure_system_fonts_scanned();
    let mut temp = Session::new();
    let page = temp.page().map_err(|e| e.to_string())?;
    for blk in overlays {
        let masks = if blk.masks_world.is_empty() {
            std::slice::from_ref(&blk.bounds_world)
        } else {
            &blk.masks_world
        };
        for mask in masks {
            temp.execute(
                "shape.rectangle",
                &json!({
                    "parent": page,
                    "x": mask.x, "y": mask.y,
                    "width": mask.w.max(1.0), "height": mask.h.max(1.0),
                    "props": {
                        "fill": format!("#{:02X}{:02X}{:02X}", blk.bg_rgba[0], blk.bg_rgba[1], blk.bg_rgba[2]),
                        "opacity": blk.bg_rgba[3] as f64 / 255.0,
                    },
                    "select": false,
                }),
            )
            .map_err(|error| format!("创建译文遮罩失败：{error}"))?;
        }
    }
    for blk in overlays {
        temp.execute(
            "text.create",
            &json!({
                "parent": page,
                "x": blk.bounds_world.x as f64 + 3.0, "y": blk.bounds_world.y as f64 + 2.0,
                "width": (blk.bounds_world.w as f64 - 6.0).max(1.0),
                "characters": blk.translated,
                "props": {
                    "height": (blk.bounds_world.h as f64 - 4.0).max(1.0),
                    "fontSize": blk.font_size_px.max(4.0),
                    "fontFamily": "Microsoft YaHei UI",
                    "fontWeight": if blk.is_heading { 600 } else { 400 },
                    "lineHeight": blk.font_size_px * 1.32,
                    "fill": format!("#{:02X}{:02X}{:02X}", blk.text_rgba[0], blk.text_rgba[1], blk.text_rgba[2]),
                    "textAutoResize": "none",
                },
                "select": false,
            }),
        )
        .map_err(|error| format!("创建译文文字失败：{error}"))?;
    }
    let doc = temp.doc().map_err(|e| e.to_string())?;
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
    let mut pix = figcraft_render::render_view(&doc, page, &view, &opts)
        .ok_or("译文导出渲染失败，请缩小选区后重试")?;
    figcraft_render::to_srgb(&mut pix, doc.color_profile);
    let src = pix.data();
    let bw = base.width() as usize;
    let bh = base.height() as usize;
    let raw = base.as_mut();
    for y in 0..bh {
        for x in 0..bw {
            let idx = (y * bw + x) * 4;
            let src_px = &src[idx..idx + 4];
            let a = src_px[3] as u32;
            if a == 0 {
                continue;
            }
            let dst = &mut raw[idx..idx + 4];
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
    Ok(())
}

pub type RenderInput = (u64, Arc<Document>, NodeId);
pub type LayerId = NodeId;

const DEFAULT_STUDIO_RED_RGBA: u32 = 0xEF44_44FF;

fn default_studio_red() -> Color {
    Color::from_rgba8(0xEF, 0x44, 0x44, 0xFF)
}

fn configure_studio_session_defaults(session: &mut Session) {
    session.tool.pencil_ink.color = Some(default_studio_red());
    session.tool.pencil_ink.weight = capture_doc::DEFAULT_LINE_STROKE_WIDTH;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndpointDragKind {
    Bend,
    Start,
    End,
    Body,
}

#[derive(Debug, Clone, Copy)]
struct EndpointDragState {
    node_id: NodeId,
    kind: EndpointDragKind,
    down_world: [f32; 2],
    orig_bend: capture_doc::Bend,
    bend: capture_doc::Bend,
    orig_start: [f32; 2],
    orig_end: [f32; 2],
    cur_start: [f32; 2],
    cur_end: [f32; 2],
    moved: bool,
}

pub struct CoreSession {
    session: Mutex<Session>,
    inspector_gesture: Mutex<Option<inspector::Gesture>>,
    overlay: Mutex<OverlaySnapshot>,
    last_zoom: Mutex<f64>,
    tool_defaults: Mutex<ToolDefaults>,
    capture_source: Mutex<Option<Arc<dyn CaptureBgraSource>>>,
    studio_arrow_drag: Mutex<Option<([f32; 2], [f32; 2])>>,
    endpoint_drag: Mutex<Option<EndpointDragState>>,
    editing_text_node: Mutex<Option<NodeId>>,
    hidden_preview_nodes: Mutex<Vec<NodeId>>,
    rotating_gesture: Mutex<bool>,
}

impl Default for CoreSession {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreSession {
    pub fn new() -> Self {
        let mut session = Session::new();
        configure_studio_session_defaults(&mut session);
        Self {
            session: Mutex::new(session),
            inspector_gesture: Mutex::new(None),
            overlay: Mutex::new(OverlaySnapshot::default()),
            last_zoom: Mutex::new(1.0),
            tool_defaults: Mutex::new(ToolDefaults::default()),
            capture_source: Mutex::new(None),
            studio_arrow_drag: Mutex::new(None),
            endpoint_drag: Mutex::new(None),
            editing_text_node: Mutex::new(None),
            hidden_preview_nodes: Mutex::new(Vec::new()),
            rotating_gesture: Mutex::new(false),
        }
    }

    pub fn new_named(name: &str) -> Result<Self, String> {
        let trimmed = name.trim();
        let mut session = if trimmed.is_empty() {
            Session::new()
        } else {
            Session::with_document(Document::new(trimmed))
        };
        configure_studio_session_defaults(&mut session);
        Ok(Self {
            session: Mutex::new(session),
            inspector_gesture: Mutex::new(None),
            overlay: Mutex::new(OverlaySnapshot::default()),
            last_zoom: Mutex::new(1.0),
            tool_defaults: Mutex::new(ToolDefaults::default()),
            capture_source: Mutex::new(None),
            studio_arrow_drag: Mutex::new(None),
            endpoint_drag: Mutex::new(None),
            editing_text_node: Mutex::new(None),
            hidden_preview_nodes: Mutex::new(Vec::new()),
            rotating_gesture: Mutex::new(false),
        })
    }

    /// 绑定只读零拷贝截屏 BGRA 像素源（极速截图分层渲染期无需把 4K 底图编码进 figcraft-doc）。
    pub fn set_capture_source(&self, source: Arc<dyn CaptureBgraSource>) -> Result<(), String> {
        *self.capture_source.lock().map_err(|_| "截屏像素源锁损坏")? = Some(source);
        Ok(())
    }

    fn capture_source(&self) -> Option<Arc<dyn CaptureBgraSource>> {
        self.capture_source.lock().ok().and_then(|g| g.clone())
    }

    /// 读取截屏底图在物理像素 `(phys_x, phys_y)` 处的 RGB 值（零拷贝，用于截图取色放大镜）。
    pub fn sample_capture_pixel(&self, phys_x: i32, phys_y: i32) -> Option<[u8; 3]> {
        let src = self.capture_source()?;
        let bgra = src.bgra_bytes()?;
        let w = src.width() as i32;
        let h = src.height() as i32;
        if w <= 0 || h <= 0 {
            return None;
        }
        let cx = phys_x.clamp(0, w - 1) as usize;
        let cy = phys_y.clamp(0, h - 1) as usize;
        let idx = (cy * (w as usize) + cx) * 4;
        if idx + 3 >= bgra.len() {
            return None;
        }
        Some([bgra[idx + 2], bgra[idx + 1], bgra[idx]])
    }

    /// 采样以物理像素 `(center_x, center_y)` 为中心、边长 `2*radius + 1` 的局部 RGB 像素网格。
    pub fn sample_capture_patch(
        &self,
        center_x: i32,
        center_y: i32,
        radius: i32,
    ) -> Option<Vec<[u8; 3]>> {
        let src = self.capture_source()?;
        let bgra = src.bgra_bytes()?;
        let w = src.width() as i32;
        let h = src.height() as i32;
        if w <= 0 || h <= 0 || radius < 0 || radius > 16 {
            return None;
        }
        let side = (radius * 2 + 1) as usize;
        let mut out = Vec::with_capacity(side * side);
        for dy in -radius..=radius {
            let py = center_y + dy;
            for dx in -radius..=radius {
                let px = center_x + dx;
                if px < 0 || py < 0 || px >= w || py >= h {
                    out.push([0x18, 0x1B, 0x22]);
                } else {
                    let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                    if idx + 3 < bgra.len() {
                        out.push([bgra[idx + 2], bgra[idx + 1], bgra[idx]]);
                    } else {
                        out.push([0x18, 0x1B, 0x22]);
                    }
                }
            }
        }
        Some(out)
    }

    /// 滑动橡皮擦实时预览：沿轨迹检测命中的标注图层并临时隐藏（绝不触碰底图 Frame）。
    pub fn preview_erase_annotations(
        &self,
        path: &[[f32; 2]],
        radius: f32,
    ) -> Result<Vec<u64>, String> {
        let s = self.lock()?;
        let ds = s.ds().map_err(|e| e.to_string())?;
        let hit = capture_doc::find_annotations_hit_by_eraser(&ds.doc, ds.page, path, radius);
        if let Ok(mut guard) = self.hidden_preview_nodes.lock() {
            *guard = hit.clone();
        }
        Ok(hit.into_iter().map(|id| id.0).collect())
    }

    /// 清除橡皮擦拖动期临时隐藏的节点列表。
    pub fn clear_erase_preview(&self) {
        if let Ok(mut guard) = self.hidden_preview_nodes.lock() {
            guard.clear();
        }
    }

    /// 提交橡皮擦单次滑动命中的全部标注删除（合并为单步 Undo 记录）。
    pub fn commit_erase_annotations(&self, node_ids: &[u64]) -> Result<usize, String> {
        self.clear_erase_preview();
        if node_ids.is_empty() {
            return Ok(0);
        }
        let mut s = self.lock()?;
        let ids: Vec<NodeId> = node_ids.iter().copied().map(NodeId).collect();
        capture_doc::delete_nodes_single_undo(&mut s, &ids)
    }

    /// 读取当前页聚光灯只读快照（`app-ui` 禁止缓存可写副本，仅消费只读状态）。
    pub fn spotlight_snapshot(&self) -> Option<spotlight_watermark::SpotlightMeta> {
        let s = self.lock().ok()?;
        let ds = s.ds().ok()?;
        spotlight_watermark::find_spotlight_root(&ds.doc, ds.page).map(|(_, meta)| meta)
    }

    /// 读取当前页水印只读配置快照。
    pub fn watermark_snapshot(&self) -> Option<storage::config::WatermarkConfig> {
        let s = self.lock().ok()?;
        let ds = s.ds().ok()?;
        spotlight_watermark::find_watermark_root(&ds.doc, ds.page).map(|(_, cfg)| cfg)
    }

    /// 当前是否有选中的标注/图层节点。
    pub fn has_selection(&self) -> bool {
        self.lock().ok().is_some_and(|s| !s.selection().is_empty())
    }

    /// 清空当前选区。
    pub fn clear_selection(&self) -> Result<(), String> {
        let mut s = self.lock()?;
        s.execute("select.none", &json!({}))
            .map(|_| ())
            .map_err(|e| e.to_string())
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
        ensure_system_fonts_scanned();
        let path_str = path.to_str().ok_or("文件路径包含非 UTF-8 字符")?;
        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": path_str}))
            .map_err(|e| format!("打开文件失败：{e}"))?;
        configure_studio_session_defaults(&mut s);
        Ok(Self {
            session: Mutex::new(s),
            inspector_gesture: Mutex::new(None),
            overlay: Mutex::new(OverlaySnapshot::default()),
            last_zoom: Mutex::new(1.0),
            tool_defaults: Mutex::new(ToolDefaults::default()),
            capture_source: Mutex::new(None),
            studio_arrow_drag: Mutex::new(None),
            endpoint_drag: Mutex::new(None),
            editing_text_node: Mutex::new(None),
            hidden_preview_nodes: Mutex::new(Vec::new()),
            rotating_gesture: Mutex::new(false),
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
        ensure_system_fonts_scanned();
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
                std::fs::create_dir_all(parent).map_err(|e| format!("创建输出目录失败：{e}"))?;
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
                img.save_with_format(path, fmt).map_err(|e| {
                    format!(
                        "保存 {} 失败：{e}",
                        config.format.extension().to_uppercase()
                    )
                })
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
                s.execute(cmd, &params).map(|_| ()).map_err(|e| {
                    format!(
                        "导出 {} 失败：{e}",
                        config.format.extension().to_uppercase()
                    )
                })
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

    /// OCR/译文采样始终读取冻结原图，独立于标注、译文和选区覆盖层。
    pub fn capture_original_rgba(&self, crop: RectF) -> Result<image::RgbaImage, String> {
        if ![crop.x, crop.y, crop.w, crop.h]
            .iter()
            .all(|v| v.is_finite())
            || crop.w <= 0.0
            || crop.h <= 0.0
        {
            return Err("OCR 选区无效".into());
        }
        let source = self
            .capture_source()
            .ok_or("截图原始像素已释放，请重新截图")?;
        capture_doc::crop_rgba_from_bgra_source(
            source.as_ref(),
            crop.x as f64,
            crop.y as f64,
            crop.w as f64,
            crop.h as f64,
        )
        .ok_or_else(|| "读取截图原始选区失败，请重新截图".into())
    }

    /// 按世界坐标矩形导出当前页面内容为 straight sRGB RGBA（用于极速截图选区复制/保存/贴图）。
    pub fn export_crop_rgba(
        &self,
        crop_world: RectF,
        scale: f64,
    ) -> Result<image::RgbaImage, String> {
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
                    let has_annotations = doc.node(page).is_some_and(|n| !n.children.is_empty());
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
                        for (dst, src_px) in
                            base_raw.chunks_exact_mut(4).zip(overlay.chunks_exact(4))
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
                                dst[0] = (src_px[0] as u32 + (dst[0] as u32 * inv_a + 127) / 255)
                                    .min(255) as u8;
                                dst[1] = (src_px[1] as u32 + (dst[1] as u32 * inv_a + 127) / 255)
                                    .min(255) as u8;
                                dst[2] = (src_px[2] as u32 + (dst[2] as u32 * inv_a + 127) / 255)
                                    .min(255) as u8;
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

    /// 导出选区 RGBA 并在有只读译文覆盖层时将其平滑合成到输出图像（绝不修改文档树）。
    pub fn export_crop_rgba_with_translations(
        &self,
        crop_world: RectF,
        scale: f64,
        overlays: &[crate::protocol::TranslationOverlayBlock],
    ) -> Result<image::RgbaImage, String> {
        let mut base = self.export_crop_rgba(crop_world, scale)?;
        paint_translation_overlays_onto_rgba(&mut base, crop_world, scale, overlays)?;
        Ok(base)
    }

    pub fn export_crop_png_bytes_with_translations(
        &self,
        crop_world: RectF,
        scale: f64,
        overlays: &[crate::protocol::TranslationOverlayBlock],
    ) -> Result<Vec<u8>, String> {
        self.export_crop_png_bytes_with_effects(crop_world, scale, overlays, None)
    }

    /// 导出选区 RGBA（含译文覆盖层与可选圆角/阴影/边框美化，S05）。
    pub fn export_crop_rgba_with_effects(
        &self,
        crop_world: RectF,
        scale: f64,
        overlays: &[crate::protocol::TranslationOverlayBlock],
        beautify: Option<&storage::capture_presets::CaptureBeautifyConfig>,
    ) -> Result<image::RgbaImage, String> {
        let mut rgba = self.export_crop_rgba_with_translations(crop_world, scale, overlays)?;
        if let Some(cfg) = beautify.filter(|c| c.is_active()) {
            rgba = capture_doc::apply_capture_beautify_rgba(rgba, cfg, scale);
        }
        Ok(rgba)
    }

    /// 导出选区 PNG 字节（含译文覆盖层与可选圆角/阴影/边框美化，S05）。
    pub fn export_crop_png_bytes_with_effects(
        &self,
        crop_world: RectF,
        scale: f64,
        overlays: &[crate::protocol::TranslationOverlayBlock],
        beautify: Option<&storage::capture_presets::CaptureBeautifyConfig>,
    ) -> Result<Vec<u8>, String> {
        let rgba = self.export_crop_rgba_with_effects(crop_world, scale, overlays, beautify)?;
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

    pub fn export_png(&self, node: NodeId, scale: f64, path: &Path) -> Result<(), String> {
        self.export_rgba(node, scale)?
            .save_with_format(path, image::ImageFormat::Png)
            .map_err(|e| e.to_string())
    }
}

impl SessionPort for CoreSession {
    fn run_command(&self, id: &str, params: &str) -> Result<(), String> {
        let p: Value = serde_json::from_str(params).map_err(|e| format!("命令 JSON 无效：{e}"))?;
        let mut s = self.lock()?;
        let mut gesture = self
            .inspector_gesture
            .lock()
            .map_err(|_| "属性编辑锁损坏")?;
        if matches!(
            id,
            "inspector.set"
                | "inspector.preview"
                | "node.set"
                | "transform.move"
                | "transform.resize"
                | "transform.scale"
                | "frame.swapOrientation"
                | "object.resizeToFit"
                | "layout.add"
                | "layout.remove"
        ) {
            if let Ok(ds) = s.ds() {
                let mut target_ids: Vec<NodeId> = Vec::new();
                if let Some(single) = p.get("id").and_then(|v| v.as_u64()) {
                    target_ids.push(NodeId(single));
                } else if let Some(arr) = p.get("ids").and_then(|v| v.as_array()) {
                    for v in arr {
                        if let Some(nid) = v.as_u64() {
                            target_ids.push(NodeId(nid));
                        }
                    }
                } else {
                    target_ids.extend(ds.selection.iter().copied());
                }
                if target_ids
                    .iter()
                    .any(|&nid| is_frame_with_content(&ds.doc, nid))
                {
                    return Err("画框内已有内容，已禁止编辑".to_string());
                }
            }
        }
        if id.starts_with("inspector.") {
            return inspector::execute(&mut s, &mut gesture, id, &p);
        }
        inspector::finish(&mut s, &mut gesture)?;
        drop(gesture);
        match id {
            "capture.translate" => {
                ensure_system_fonts_scanned();
                capture_doc::translate(&mut s, &p)
            }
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
            "capture.updateText" => {
                let source = self.capture_source();
                capture_doc::update_text_annotation(&mut s, &p, source.as_deref())
            }
            "capture.addText" => {
                let source = self.capture_source();
                capture_doc::add_text_annotation_with_source(&mut s, &p, source.as_deref())
            }
            "capture.addMosaic" => {
                let src = self.capture_source();
                capture_doc::add_mosaic_or_blur(&mut s, &p, false, false, src.as_deref())
            }
            "capture.addBlur" => capture_doc::add_mosaic_or_blur(&mut s, &p, true, true, None),
            "capture.addSpotlight" => {
                spotlight_watermark::add_spotlight_hole(&mut s, &p).map(|_| ())
            }
            "capture.updateSpotlightStyle" => {
                spotlight_watermark::update_spotlight_style(&mut s, &p)
            }
            "capture.updateSpotlightHole" => {
                spotlight_watermark::update_spotlight_hole(&mut s, &p)
            }
            "capture.deleteSpotlightHole" => {
                spotlight_watermark::delete_spotlight_hole(&mut s, &p)
            }
            "capture.clearSpotlight" => spotlight_watermark::clear_spotlight(&mut s),
            "capture.setWatermark" => spotlight_watermark::set_watermark(&mut s, &p),
            "capture.clearWatermark" => spotlight_watermark::clear_watermark(&mut s),
            "shape.line" => execute_line_with_defaults(&mut s, "shape.line", &p),
            "shape.arrow" => execute_arrow_with_defaults(&mut s, &p),
            "text.create" => execute_text_create_with_defaults(&mut s, &p),
            "node.create" if p["type"].as_str() == Some("line") => {
                execute_line_with_defaults(&mut s, "node.create", &p)
            }
            "node.create" if p["type"].as_str() == Some("arrow") => {
                execute_arrow_with_defaults(&mut s, &p)
            }
            "edit.delete" | "node.delete" => {
                let ids: Vec<NodeId> = if !p["ids"].is_null() {
                    serde_json::from_value(p["ids"].clone())
                        .map_err(|e| format!("删除目标无效：{e}"))?
                } else if let Some(id) = p["id"].as_u64() {
                    vec![NodeId(id)]
                } else {
                    s.selection()
                };
                capture_doc::delete_nodes_single_undo(&mut s, &ids).map(|_| ())
            }
            "node.set" => {
                execute_node_set_with_stroke_support(&mut s, &p)?;
                if let Some(source) = self.capture_source() {
                    let ids = if let Some(id) = p["id"].as_u64() {
                        vec![NodeId(id)]
                    } else if let Some(ids) = p["ids"].as_array() {
                        ids.iter().filter_map(Value::as_u64).map(NodeId).collect()
                    } else {
                        s.selection()
                    };
                    capture_doc::refresh_mosaic_samples(&mut s, &ids, source.as_ref())?;
                    capture_doc::refresh_text_glass_samples(&mut s, &ids, Some(source.as_ref()))?;
                }
                Ok(())
            }
            "tool.setDefaults" => {
                let tool = p["tool"].as_str().unwrap_or("");
                let props = p.get("props").and_then(|v| v.as_object());
                if let (Ok(mut defs), Some(props)) = (self.tool_defaults.lock(), props) {
                    match tool {
                        "text" => {
                            if let Some(f) = props.get("fontFamily").and_then(|v| v.as_str()) {
                                if !f.trim().is_empty() {
                                    defs.text_font_family = f.to_string();
                                }
                            }
                            if let Some(st) = props.get("fontStyle").and_then(|v| v.as_str()) {
                                if !st.trim().is_empty() {
                                    defs.text_font_style = st.to_string();
                                }
                            }
                            if let Some(sz) = props.get("fontSize").and_then(|v| v.as_f64()) {
                                if sz.is_finite() {
                                    defs.text_font_size = sz.clamp(6.0, 256.0);
                                }
                            }
                            if let Some(hex) = props.get("fill").and_then(|v| v.as_str()) {
                                if parse_solid_hex_color(hex).is_some() {
                                    defs.text_color_hex = hex.to_uppercase();
                                }
                            }
                        }
                        "rectangle" | "ellipse" | "polygon" | "star" => {
                            if let Some(hex) = props.get("fill").and_then(|v| v.as_str()) {
                                if hex.eq_ignore_ascii_case("none") {
                                    defs.shape_fill_hex = None;
                                } else if parse_solid_hex_color(hex).is_some() {
                                    defs.shape_fill_hex = Some(hex.to_uppercase());
                                }
                            }
                            if let Some(hex) = props.get("stroke").and_then(|v| v.as_str()) {
                                if hex.eq_ignore_ascii_case("none") {
                                    defs.shape_stroke_hex = None;
                                } else if parse_solid_hex_color(hex).is_some() {
                                    defs.shape_stroke_hex = Some(hex.to_uppercase());
                                }
                            }
                            if let Some(sw) = props.get("strokeWeight").and_then(|v| v.as_f64()) {
                                if sw.is_finite() {
                                    defs.shape_stroke_weight = sw.clamp(0.5, 64.0);
                                }
                            }
                            if let Some(cr) = props.get("cornerRadius").and_then(|v| v.as_f64()) {
                                if cr.is_finite() {
                                    defs.shape_corner_radius = cr.max(0.0);
                                }
                            }
                        }
                        "line" | "arrow" => {
                            if let Some(hex) = props.get("stroke").and_then(|v| v.as_str()) {
                                if parse_solid_hex_color(hex).is_some() {
                                    defs.line_color_hex = hex.to_uppercase();
                                }
                            }
                            if let Some(sw) = props.get("strokeWeight").and_then(|v| v.as_f64()) {
                                if sw.is_finite() {
                                    defs.line_stroke_weight = sw.clamp(0.5, 64.0);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(())
            }
            "selection.replaceColor" => {
                let color_hex = p["color"]
                    .as_str()
                    .ok_or_else(|| "缺少目标颜色".to_string())?;
                let color = parse_solid_hex_color(color_hex)
                    .ok_or_else(|| "请输入有效 HEX 颜色，例如 #3B82F6".to_string())?;
                let targets = p
                    .get("targets")
                    .cloned()
                    .ok_or_else(|| "缺少选区颜色目标".to_string())?;
                let paint = serde_json::to_value(Paint::solid(color)).map_err(|e| e.to_string())?;
                s.execute(
                    "selection.setPaint",
                    &json!({"targets": targets, "paint": paint}),
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
            cmd if cmd.starts_with("tool.") => {
                if let Ok(mut drag) = self.studio_arrow_drag.lock() {
                    *drag = None;
                }
                if let Ok(mut ov) = self.overlay.lock() {
                    ov.draft_preview = None;
                }
                s.execute(cmd, &p).map(|_| ()).map_err(|e| e.to_string())
            }
            _ => s.execute(id, &p).map(|_| ()).map_err(|e| e.to_string()),
        }
    }

    fn handle_pointer(&self, event: CanvasPointerEvent, vp: ViewportState) -> Result<bool, String> {
        use CanvasPointerEvent::*;
        if let Ok(mut z) = self.last_zoom.lock() {
            *z = vp.zoom.max(0.05) as f64;
        }
        if matches!(event, Down { .. }) {
            let mut s = self.lock()?;
            let mut gesture = self
                .inspector_gesture
                .lock()
                .map_err(|_| "属性编辑锁损坏")?;
            inspector::finish(&mut s, &mut gesture)?;
        }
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
        let tool_before = s.tool.tool;

        // 工作台「箭头」工具：复用与截图一致的流线型燕尾箭头造型（默认 #EF4444、2px，Shift 45° 吸附）
        if tool_before == ToolId::Arrow {
            match kind {
                PointerKind::Down => {
                    if let Ok(mut drag) = self.studio_arrow_drag.lock() {
                        *drag = Some((w, w));
                    }
                    if let Ok(mut ov) = self.overlay.lock() {
                        ov.draft_preview = Some(DraftPreview::Arrow {
                            start: w,
                            end: w,
                            color_rgba: DEFAULT_STUDIO_RED_RGBA,
                            stroke_width: capture_doc::DEFAULT_LINE_STROKE_WIDTH as f32,
                        });
                    }
                    return Ok(false);
                }
                PointerKind::Move => {
                    let preview = self.studio_arrow_drag.lock().ok().and_then(|mut g| {
                        let (start, last) = g.as_mut()?;
                        let end = capture_doc::snap_endpoint_angle(*start, w, shift);
                        *last = end;
                        Some(DraftPreview::Arrow {
                            start: *start,
                            end,
                            color_rgba: DEFAULT_STUDIO_RED_RGBA,
                            stroke_width: capture_doc::DEFAULT_LINE_STROKE_WIDTH as f32,
                        })
                    });
                    if let Ok(mut ov) = self.overlay.lock() {
                        ov.draft_preview = preview;
                    }
                    return Ok(false);
                }
                PointerKind::Up => {
                    if let Ok(mut ov) = self.overlay.lock() {
                        ov.draft_preview = None;
                    }
                    let taken = self
                        .studio_arrow_drag
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some((start, _)) = taken {
                        let snapped = capture_doc::snap_endpoint_angle(start, w, shift);
                        let end = if (snapped[0] - start[0]).hypot(snapped[1] - start[1]) < 3.0 {
                            [start[0] + 100.0, start[1]]
                        } else {
                            snapped
                        };
                        capture_doc::create_streamlined_arrow_node(
                            &mut s,
                            start,
                            end,
                            capture_doc::DEFAULT_ANNOTATION_COLOR,
                            capture_doc::DEFAULT_LINE_STROKE_WIDTH,
                            "Arrow",
                            true,
                        )?;
                        s.execute("tool.move", &json!({}))
                            .map_err(|e| e.to_string())?;
                        return Ok(true);
                    }
                    return Ok(false);
                }
                _ => {}
            }
        }

        // 参数化箭头/直线选中态：双端点编辑（禁止 8 向拉伸把箭头/线段拉宽拉扁）+ 线身整体平移。
        if tool_before == ToolId::Move {
            let active_ep = self.endpoint_drag.lock().ok().and_then(|g| *g);
            if let Some(mut drag) = active_ep {
                match kind {
                    PointerKind::Move => {
                        let (next_start, next_end) = match drag.kind {
                            EndpointDragKind::Start => {
                                let ns = capture_doc::snap_endpoint_angle(drag.orig_end, w, shift);
                                (ns, drag.orig_end)
                            }
                            EndpointDragKind::End => {
                                let ne =
                                    capture_doc::snap_endpoint_angle(drag.orig_start, w, shift);
                                (drag.orig_start, ne)
                            }
                            EndpointDragKind::Bend => {
                                let dx = drag.orig_end[0] - drag.orig_start[0];
                                let dy = drag.orig_end[1] - drag.orig_start[1];
                                let normal = dx * (w[1] - drag.down_world[1])
                                    - dy * (w[0] - drag.down_world[0]);
                                let parallel = dx * (w[0] - drag.down_world[0])
                                    + dy * (w[1] - drag.down_world[1]);
                                let limit = (12.0 / (vp.zoom * dx.hypot(dy))).clamp(0.1, 0.49);
                                drag.bend.at = (drag.orig_bend.at
                                    + parallel / (dx * dx + dy * dy).max(1.0))
                                .clamp(limit, 1.0 - limit);
                                drag.bend.offset = (drag.orig_bend.offset
                                    + normal / (dx * dx + dy * dy).max(1.0))
                                .clamp(-1.0, 1.0);
                                (drag.orig_start, drag.orig_end)
                            }
                            EndpointDragKind::Body => {
                                let dx = w[0] - drag.down_world[0];
                                let dy = w[1] - drag.down_world[1];
                                (
                                    [drag.orig_start[0] + dx, drag.orig_start[1] + dy],
                                    [drag.orig_end[0] + dx, drag.orig_end[1] + dy],
                                )
                            }
                        };
                        drag.cur_start = next_start;
                        drag.cur_end = next_end;
                        drag.moved = true;
                        if let Ok(mut g) = self.endpoint_drag.lock() {
                            *g = Some(drag);
                        }
                        if let Ok(doc) = s.doc_mut() {
                            if capture_doc::apply_parametric_endpoints_world(
                                doc,
                                drag.node_id,
                                next_start,
                                next_end,
                                drag.bend,
                            ) {
                                return Ok(true);
                            }
                        }
                        return Ok(false);
                    }
                    PointerKind::Up => {
                        if let Ok(mut g) = self.endpoint_drag.lock() {
                            *g = None;
                        }
                        if drag.moved {
                            // 先还原至初始几何，再在单步 grouped 事务中写入最终端点，保证 Ctrl+Z 一步撤销。
                            let orig_s = drag.orig_start;
                            let orig_e = drag.orig_end;
                            let final_s = drag.cur_start;
                            let final_e = drag.cur_end;
                            let node_id = drag.node_id;
                            if let Ok(doc) = s.doc_mut() {
                                capture_doc::apply_parametric_endpoints_world(
                                    doc,
                                    node_id,
                                    orig_s,
                                    orig_e,
                                    drag.orig_bend,
                                );
                            }
                            s.grouped("Edit endpoints", |s| {
                                let doc = s.doc_mut()?;
                                capture_doc::apply_parametric_endpoints_world(
                                    doc, node_id, final_s, final_e, drag.bend,
                                );
                                Ok(())
                            })
                            .map_err(|err| err.to_string())?;
                            return Ok(true);
                        }
                        return Ok(false);
                    }
                    _ => {}
                }
            } else if matches!(kind, PointerKind::Down) {
                let sel = s.selection();
                if sel.len() == 1 {
                    let node_id = sel[0];
                    let ep_info = s
                        .ds()
                        .ok()
                        .and_then(|ds| capture_doc::parametric_endpoints_world(&ds.doc, node_id));
                    if let Some((orig_start, orig_end, sw, _)) = ep_info {
                        let hit_r = (10.0 / vp.zoom.max(0.1)).clamp(4.0, 20.0);
                        let d_start = (w[0] - orig_start[0]).hypot(w[1] - orig_start[1]);
                        let d_end = (w[0] - orig_end[0]).hypot(w[1] - orig_end[1]);
                        let bend =
                            capture_doc::node_bend(s.doc().map_err(|e| e.to_string())?, node_id);
                        let mid = capture_doc::curve_point(
                            orig_start,
                            orig_end,
                            bend.unwrap_or_default(),
                            bend.unwrap_or_default().at,
                        );
                        let d_mid = (w[0] - mid[0]).hypot(w[1] - mid[1]);
                        let mut prev = orig_start;
                        let mut d_body = f32::INFINITY;
                        for pt in capture_doc::curve_samples(
                            orig_start,
                            orig_end,
                            bend.unwrap_or_default(),
                        )
                        .skip(1)
                        {
                            d_body =
                                d_body.min(capture_doc::point_to_segment_distance(w, prev, pt));
                            prev = pt;
                        }
                        let drag_kind = if d_start <= hit_r && d_start <= d_end {
                            Some(EndpointDragKind::Start)
                        } else if d_end <= hit_r {
                            Some(EndpointDragKind::End)
                        } else if bend.is_some() && d_mid <= hit_r {
                            Some(EndpointDragKind::Bend)
                        } else if d_body <= (sw * 0.6 + 6.0 / vp.zoom.max(0.1)).max(8.0) {
                            Some(EndpointDragKind::Body)
                        } else {
                            None
                        };
                        if let Some(dk) = drag_kind {
                            if let Ok(mut g) = self.endpoint_drag.lock() {
                                *g = Some(EndpointDragState {
                                    node_id,
                                    kind: dk,
                                    orig_bend: bend.unwrap_or_default(),
                                    bend: bend.unwrap_or_default(),
                                    down_world: w,
                                    orig_start,
                                    orig_end,
                                    cur_start: orig_start,
                                    cur_end: orig_end,
                                    moved: false,
                                });
                            }
                            return Ok(false);
                        }
                    }
                }
            }
        }

        // 记录选中矩形/椭圆的原始描边粗细与圆角，防止拉伸后边框变粗或圆角漂移。
        let shape_invariants: Vec<(NodeId, f64, Option<[f64; 4]>)> =
            if tool_before == ToolId::Move && matches!(kind, PointerKind::Move | PointerKind::Up) {
                s.ds()
                    .ok()
                    .map(|ds| {
                        ds.selection
                            .iter()
                            .filter_map(|&id| {
                                let n = ds.doc.node(id)?;
                                match n.kind {
                                    NodeKind::Rectangle => {
                                        Some((id, n.stroke.weight, Some(n.corners.radii)))
                                    }
                                    NodeKind::Ellipse { .. } => Some((id, n.stroke.weight, None)),
                                    _ => None,
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

        let locked_frames: Vec<(NodeId, figcraft_doc::geom::Affine, f64, f64)> = s
            .ds()
            .ok()
            .map(|ds| {
                ds.selection
                    .iter()
                    .copied()
                    .filter(|&id| is_frame_with_content(&ds.doc, id))
                    .filter_map(|id| {
                        let n = ds.doc.node(id)?;
                        Some((id, n.transform, n.width, n.height))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Frame labels are hit targets on press/hover. During a drag the engine
        // already owns the gesture; avoid a full page scan on each mouse packet.
        if !matches!(kind, PointerKind::Move) {
            let ds = s.ds().map_err(|e| e.to_string())?;
            s.tool.labels =
                collect_top_level_frame_labels(&ds.doc, ds.page, &ds.selection, vp.zoom as f64).0;
        }
        let had_shape_drag = s.tool.overlay.shape.is_some();
        let before = s.ds().map_err(|e| e.to_string())?.revision;
        if matches!(kind, PointerKind::Down)
            && matches!(
                s.tool.overlay.cursor,
                figcraft_engine::tools::Cursor::Rotate(_)
            )
        {
            if let Ok(mut rot) = self.rotating_gesture.lock() {
                *rot = true;
            }
        } else if matches!(kind, PointerKind::Up) {
            if let Ok(mut rot) = self.rotating_gesture.lock() {
                *rot = false;
            }
        }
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
        let has_shape_drag = s.tool.overlay.shape.is_some();
        if !locked_frames.is_empty() {
            if let Ok(doc) = s.doc_mut() {
                for (id, transform, width, height) in locked_frames {
                    if let Some(node) = doc.node_mut(id) {
                        node.transform = transform;
                        node.width = width;
                        node.height = height;
                    }
                }
            }
        }

        // 1. 矩形/椭圆拉伸保持描边粗细与圆角恒定（圆角/星形控制点拖拽期间跳过，避免回滚用户调整）；
        // 2. 文字节点拖动/缩放严禁生成负尺寸或镜像翻转矩阵。
        if tool_before == ToolId::Move && matches!(kind, PointerKind::Move | PointerKind::Up) {
            let sel_after = s.selection();
            if let Ok(doc) = s.doc_mut() {
                if !(had_shape_drag || has_shape_drag) {
                    for (id, orig_sw, orig_cr) in shape_invariants {
                        if let Some(node) = doc.node_mut(id) {
                            capture_doc::preserve_shape_stroke_and_radius(node, orig_sw, orig_cr);
                        }
                    }
                }
                for id in sel_after {
                    if let Some(node) = doc.node_mut(id) {
                        capture_doc::sanitize_text_node_transform(node);
                    }
                }
            }
        }

        if tool_before == ToolId::Move && matches!(kind, PointerKind::Move | PointerKind::Up) {
            if let Some(source) = self.capture_source() {
                let ids = s.selection();
                capture_doc::refresh_mosaic_samples(&mut s, &ids, source.as_ref())?;
                capture_doc::refresh_text_glass_samples(&mut s, &ids, Some(source.as_ref()))?;
            }
        }

        // 工作台「直线」工具拖动预览与落盘：应用用户当前默认线条样式
        if tool_before == ToolId::Line && matches!(kind, PointerKind::Move | PointerKind::Up) {
            let sel = s.selection();
            let (line_color, line_w) = self
                .tool_defaults
                .lock()
                .map(|d| {
                    (
                        parse_solid_hex_color(&d.line_color_hex).unwrap_or_else(default_studio_red),
                        d.line_stroke_weight,
                    )
                })
                .unwrap_or_else(|_| (default_studio_red(), capture_doc::DEFAULT_LINE_STROKE_WIDTH));
            if let Ok(doc) = s.doc_mut() {
                for id in sel {
                    if let Some(node) = doc.node_mut(id) {
                        if matches!(node.kind, NodeKind::Line) && is_engine_default_black_line(node)
                        {
                            node.strokes = vec![Paint::solid(line_color)];
                            node.stroke.weight = line_w;
                        }
                    }
                }
            }
        }
        // 工作台形状工具（矩形/椭圆/多边形/星形）：新建后自动应用当前工具默认填充/描边/圆角
        if matches!(
            tool_before,
            ToolId::Rectangle | ToolId::Ellipse | ToolId::Polygon | ToolId::Star
        ) && matches!(kind, PointerKind::Up)
        {
            let sel = s.selection();
            if let Ok(defs) = self.tool_defaults.lock() {
                if let Ok(doc) = s.doc_mut() {
                    for id in sel {
                        if let Some(node) = doc.node_mut(id) {
                            match &defs.shape_fill_hex {
                                Some(hex) => {
                                    if let Some(c) = parse_solid_hex_color(hex) {
                                        node.fills = vec![Paint::solid(c)];
                                    }
                                }
                                None => {
                                    node.fills.clear();
                                }
                            }
                            if let Some(hex) = &defs.shape_stroke_hex {
                                if let Some(c) = parse_solid_hex_color(hex) {
                                    node.strokes = vec![Paint::solid(c)];
                                    node.stroke.weight = defs.shape_stroke_weight;
                                }
                            }
                            if node.kind.has_corner_radius() && defs.shape_corner_radius > 0.0 {
                                node.corners.radii = [defs.shape_corner_radius; 4];
                            }
                        }
                    }
                }
            }
        }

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
        let ds = s.ds().map_err(|e| e.to_string())?;
        let doc = &ds.doc;
        let sel = &ds.selection;
        let single_endpoints = if sel.len() == 1 {
            capture_doc::parametric_endpoints_world(doc, sel[0]).map(|(s_w, e_w, _, _)| (s_w, e_w))
        } else {
            None
        };
        o.bend_handle = single_endpoints.and_then(|(a, b)| {
            capture_doc::node_bend(doc, sel[0])
                .map(|bend| capture_doc::curve_point(a, b, bend, bend.at))
        });
        if let Some(ep) = single_endpoints {
            o.endpoint_handles = Some(ep);
            o.selection_bounds = None;
        } else {
            o.endpoint_handles = None;
            let mut bounds = None::<figcraft_doc::geom::Rect>;
            for &id in sel {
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
        }
        o.hover_bounds = ds
            .hover
            .filter(|id| !sel.contains(id))
            .and_then(|id| doc.world_bounds(id))
            .map(|r| RectF {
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

        o.shape_builder_regions.clear();
        o.shape_builder_remove = false;
        let zoom = self.last_zoom.lock().map(|z| *z).unwrap_or(1.0);
        o.selection_corner_radii = if o.capture_crop.is_none() && sel.len() == 1 {
            doc.node(sel[0]).and_then(|node| {
                if node.kind.has_corner_radius() && node_rotation_degrees(node).abs() < 0.01 {
                    let r = node.corners.radii;
                    Some([r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32])
                } else {
                    None
                }
            })
        } else {
            None
        };
        o.shape_handles =
            if o.capture_crop.is_none() && sel.len() == 1 && s.tool.tool == ToolId::Move {
                figcraft_engine::shape_handles::handles(doc, sel, zoom)
                    .into_iter()
                    .map(|(handle, at)| ShapeHandleDot {
                        pos_world: [at[0] as f32, at[1] as f32],
                        active: s.tool.overlay.shape_hover == Some(handle)
                            || s.tool.overlay.shape.is_some_and(|sh| sh.handle == handle),
                    })
                    .collect()
            } else {
                Vec::new()
            };
        o.shape_badge = s.tool.overlay.shape.map(|sh| {
            let label = match sh.handle {
                figcraft_engine::shape_handles::ShapeHandle::Radius { .. } => {
                    if (sh.value - sh.value.round()).abs() < 0.05 {
                        format!("半径 {:.0}", sh.value)
                    } else {
                        format!("半径 {:.1}", sh.value)
                    }
                }
                figcraft_engine::shape_handles::ShapeHandle::Ratio => {
                    format!("内径 {:.0}%", sh.value)
                }
                figcraft_engine::shape_handles::ShapeHandle::Count => {
                    format!("边数 {:.0}", sh.value)
                }
                figcraft_engine::shape_handles::ShapeHandle::FontSize => {
                    format!("字号 {:.0}", sh.value)
                }
            };
            ShapeBadge {
                anchor_world: [sh.at[0] as f32, sh.at[1] as f32],
                label,
            }
        });
        o.frame_labels = if o.capture_crop.is_none() {
            collect_top_level_frame_labels(doc, ds.page, sel, zoom).1
        } else {
            Vec::new()
        };
        if sel.iter().any(|&id| is_frame_with_content(doc, id)) {
            o.show_resize_handles = false;
            o.shape_handles.clear();
        }
        if s.tool.tool == ToolId::ShapeBuilder {
            if let Some(arrangement) = s.tool.shape_builder.as_ref() {
                o.shape_builder_remove = s.tool.overlay.builder_remove;
                o.shape_builder_regions = s
                    .tool
                    .overlay
                    .builder_regions
                    .iter()
                    .filter_map(|&i| arrangement.regions.get(i))
                    .map(|region| {
                        region
                            .polys
                            .iter()
                            .map(|poly| poly.iter().map(|p| [p.x as f32, p.y as f32]).collect())
                            .collect()
                    })
                    .collect();
            }
        }

        // 实时尺寸徽章：优先取交互草稿框，其次取当前选中节点包围盒（截图裁切期不叠加避免干扰选区框）。
        o.size_badge = if let Some(preview) = &o.draft_preview {
            draft_preview_size_badge(preview)
        } else if o.capture_crop.is_none() {
            o.selection_bounds.and_then(|b| {
                let (w, h) = if sel.len() == 1 {
                    doc.node(sel[0])
                        .map(|n| (n.width as f32, n.height as f32))
                        .unwrap_or((b.w, b.h))
                } else {
                    (b.w, b.h)
                };
                if w > 0.5 || h > 0.5 {
                    Some(SizeBadge {
                        bounds_world: b,
                        width: w,
                        height: h,
                    })
                } else {
                    None
                }
            })
        } else {
            None
        };

        // 旋转拖动时的实时角度浮标
        let is_rotating = self.rotating_gesture.lock().map(|g| *g).unwrap_or(false);
        o.rotation_badge = if is_rotating {
            o.selection_bounds.map(|b| {
                let deg = if sel.len() == 1 {
                    doc.node(sel[0])
                        .map(node_rotation_degrees)
                        .unwrap_or_else(|| {
                            figcraft_engine::tools::shared_rotation_degrees(doc, sel)
                        })
                } else {
                    figcraft_engine::tools::shared_rotation_degrees(doc, sel)
                };
                RotationBadge {
                    angle_deg: deg as f32,
                    anchor_world: [b.x + b.w, b.y],
                }
            })
        } else {
            None
        };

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

        let mut inspector = inspector::aggregate(doc, &ds.selection);
        if let Some(insp) = &mut inspector {
            if ds.selection.len() > 1 || insp.is_group || insp.is_frame {
                insp.selection_colors =
                    figcraft_engine::selection_colors::collect(doc, &ds.selection)
                        .into_iter()
                        .filter_map(|group| match group.paint.kind {
                            PaintKind::Solid { color } => Some(SelectionColorSnapshot {
                                hex: format_color_hex(color),
                                count: group.targets.len(),
                                targets_json: serde_json::to_string(&group.targets)
                                    .unwrap_or_default(),
                            }),
                            _ => None,
                        })
                        .take(12)
                        .collect();
            }
        }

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
            tool_defaults: self
                .tool_defaults
                .lock()
                .map(|d| d.clone())
                .unwrap_or_default(),
            page_id: active_page.0,
            page_background_hex,
            pages,
            layers,
            selection: ds.selection.iter().map(|id| id.0).collect(),
            inspector,
            can_undo: !ds.history.undo.is_empty(),
            can_redo: !ds.history.redo.is_empty(),
            undo_labels: ds
                .history
                .undo
                .iter()
                .rev()
                .filter(|entry| entry.page == active_page)
                .take(50)
                .map(|entry| entry.label.clone())
                .collect(),
            redo_labels: ds
                .history
                .redo
                .iter()
                .rev()
                .filter(|entry| entry.page == active_page)
                .take(50)
                .map(|entry| entry.label.clone())
                .collect(),
            hovered_node_id: ds.hover.map(|id| id.0),
            in_vector_edit: ds.vector_edit.is_some(),
            version_count: ds.versions.len(),
            is_version_preview: ds.preview.is_some(),
            is_text_preview: ds.text_preview.is_some(),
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
            let in_sel =
                sel_bounds.is_some_and(|b| wx >= b.x0 && wx <= b.x1 && wy >= b.y0 && wy <= b.y1);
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

    fn text_node_at_world(&self, world_pos: [f32; 2]) -> Result<Option<TextNodeEditInfo>, String> {
        let s = self.lock()?;
        let ds = s.ds().map_err(|e| e.to_string())?;
        let (wx, wy) = (world_pos[0] as f64, world_pos[1] as f64);
        let Some(hit_id) = hit_topmost_text_node(&ds.doc, ds.page, wx, wy) else {
            return Ok(None);
        };
        Ok(build_text_edit_info(&ds.doc, hit_id))
    }

    fn text_node_info(&self, node_id: u64) -> Result<Option<TextNodeEditInfo>, String> {
        let s = self.lock()?;
        let ds = s.ds().map_err(|e| e.to_string())?;
        Ok(build_text_edit_info(&ds.doc, NodeId(node_id)))
    }

    fn set_editing_text_node(&self, node_id: Option<u64>) -> Result<(), String> {
        *self
            .editing_text_node
            .lock()
            .map_err(|_| "文本编辑态锁损坏")? = node_id.map(NodeId);
        Ok(())
    }

    fn skip_render_nodes(&self) -> Result<Vec<NodeId>, String> {
        let mut out = Vec::new();
        if let Ok(guard) = self.editing_text_node.lock() {
            if let Some(id) = *guard {
                out.push(id);
            }
        }
        if let Ok(guard) = self.hidden_preview_nodes.lock() {
            for &id in guard.iter() {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        Ok(out)
    }
}

fn hit_topmost_text_node(doc: &Document, container: NodeId, wx: f64, wy: f64) -> Option<NodeId> {
    let parent = doc.node(container)?;
    for &child_id in parent.children.iter().rev() {
        let Some(node) = doc.node(child_id) else {
            continue;
        };
        if !node.visible || node.locked {
            continue;
        }
        if matches!(node.kind, NodeKind::Text(_))
            || capture_doc::text_annotation_meta(node).is_some()
        {
            if let Some(wb) = doc.world_bounds(child_id) {
                let pad = if capture_doc::text_annotation_meta(node).is_some() {
                    0.0
                } else {
                    6.0
                };
                if wx >= wb.x0 - pad && wx <= wb.x1 + pad && wy >= wb.y0 - pad && wy <= wb.y1 + pad
                {
                    return Some(child_id);
                }
            }
        } else if !node.children.is_empty() {
            if let Some(nested) = hit_topmost_text_node(doc, child_id, wx, wy) {
                return Some(nested);
            }
        }
    }
    None
}

fn build_text_edit_info(doc: &Document, id: NodeId) -> Option<TextNodeEditInfo> {
    let node = doc.node(id)?;
    let annotation = capture_doc::text_annotation_meta(node);
    let text_node = if let Some(meta) = &annotation {
        doc.node(serde_json::from_value(meta["textId"].clone()).ok()?)?
    } else {
        node
    };
    let NodeKind::Text(td) = &text_node.kind else {
        return None;
    };
    let wb = doc.world_bounds(id)?;
    let world_tf = doc.world_transform(id);
    let [_, _, _, _, tx, ty] = world_tf.as_coeffs();
    let color_hex = text_node
        .fills
        .iter()
        .find_map(|p| match &p.kind {
            PaintKind::Solid { color } if p.visible => Some(format_color_hex(*color)),
            _ => None,
        })
        .unwrap_or_else(|| "#111827".to_string());
    let auto_resize = match td.auto_resize {
        TextAutoResize::WidthAndHeight => "widthAndHeight",
        TextAutoResize::Height => "height",
        TextAutoResize::None => "none",
        TextAutoResize::Truncate => "truncate",
    }
    .to_string();
    Some(TextNodeEditInfo {
        node_id: id.0,
        world_pos: [tx as f32, ty as f32],
        world_size: [wb.width() as f32, wb.height() as f32],
        characters: td.characters.clone(),
        font_family: td.style.font_family.clone(),
        font_style: td.style.font_style.clone(),
        font_size: td.style.font_size,
        color_hex: annotation
            .as_ref()
            .and_then(|m| m["color"].as_str())
            .map(str::to_owned)
            .unwrap_or(color_hex),
        annotation_style: annotation
            .as_ref()
            .and_then(|m| m["style"].as_str())
            .map(str::to_owned),
        auto_resize,
    })
}

fn draft_preview_size_badge(preview: &DraftPreview) -> Option<SizeBadge> {
    let rect = match preview {
        DraftPreview::Rect { rect, .. }
        | DraftPreview::Ellipse { rect, .. }
        | DraftPreview::Blur { rect } => *rect,
        DraftPreview::Line { start, end, .. } | DraftPreview::Arrow { start, end, .. } => {
            let min_x = start[0].min(end[0]);
            let min_y = start[1].min(end[1]);
            RectF {
                x: min_x,
                y: min_y,
                w: (end[0] - start[0]).abs(),
                h: (end[1] - start[1]).abs(),
            }
        }
        DraftPreview::Freehand { .. } => return None,
    };
    if rect.w < 1.0 && rect.h < 1.0 {
        return None;
    }
    Some(SizeBadge {
        bounds_world: rect,
        width: rect.w,
        height: rect.h,
    })
}

fn node_rotation_degrees(node: &figcraft_doc::Node) -> f64 {
    let [a, b, _, _, _, _] = node.transform.as_coeffs();
    let mut rotation = -b.atan2(a).to_degrees();
    if rotation.abs() < 1e-9 {
        rotation = 0.0;
    } else if rotation <= -180.0 {
        rotation += 360.0;
    }
    rotation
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
                    if matches!(node.kind, NodeKind::Frame)
                        && capture_doc::text_annotation_meta(node).is_none()
                    {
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

pub fn studio_frame_presets() -> Vec<FramePresetItem> {
    figcraft_engine::cmd::create::FRAME_PRESETS
        .iter()
        .filter_map(|&(cat, name, width, height)| {
            let category = match cat {
                "Phone" => "移动端",
                "Tablet" => "平板",
                "Desktop" => "桌面",
                "Presentation" => "演示",
                "Paper" => "纸张",
                _ => return None,
            };
            Some(FramePresetItem {
                category,
                name,
                width,
                height,
            })
        })
        .collect()
}

fn parse_solid_hex_color(raw: &str) -> Option<Color> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color::from_rgba8(r, g, b, 255))
}

fn format_color_hex(color: Color) -> String {
    let hex = color.to_hex();
    if hex.starts_with('#') {
        hex
    } else {
        format!("#{hex}")
    }
}

fn localize_default_frame_name(name: &str) -> String {
    if name == "Frame" {
        return "画框".to_string();
    }
    if let Some(rest) = name.strip_prefix("Frame ") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return format!("画框 {rest}");
        }
    }
    name.to_string()
}

fn is_frame_with_content(doc: &Document, id: NodeId) -> bool {
    doc.node(id)
        .is_some_and(|n| n.kind.is_frame_like() && !n.children.is_empty())
}

fn collect_top_level_frame_labels(
    doc: &Document,
    page: NodeId,
    sel: &[NodeId],
    zoom: f64,
) -> (
    Vec<(NodeId, [figcraft_doc::geom::Point; 4])>,
    Vec<FrameLabelOverlay>,
) {
    let z = zoom.max(0.05);
    let mut engine_labels = Vec::new();
    let mut overlay_labels = Vec::new();
    let Some(page_node) = doc.node(page) else {
        return (engine_labels, overlay_labels);
    };
    for &id in &page_node.children {
        let Some(node) = doc.node(id) else {
            continue;
        };
        if !node.visible
            || !(node.kind.is_frame_like() || matches!(node.kind, NodeKind::Section { .. }))
        {
            continue;
        }
        let Some(b) = doc.world_bounds(id) else {
            continue;
        };
        let raw_name = if node.name.trim().is_empty() {
            node.kind.label()
        } else {
            node.name.as_str()
        };
        let name = localize_default_frame_name(raw_name);
        if node.children.is_empty() {
            let est_w = (name.chars().count() as f64 * 8.0 + 16.0).clamp(48.0, 240.0);
            let label_h = 20.0;
            let gap = 4.0;
            let x0 = b.x0;
            let x1 = b.x0 + est_w / z;
            let y1 = b.y0 - gap / z;
            let y0 = y1 - label_h / z;
            engine_labels.push((
                id,
                [
                    figcraft_doc::geom::Point::new(x0, y0),
                    figcraft_doc::geom::Point::new(x1, y0),
                    figcraft_doc::geom::Point::new(x1, y1),
                    figcraft_doc::geom::Point::new(x0, y1),
                ],
            ));
        }
        overlay_labels.push(FrameLabelOverlay {
            node_id: id.0,
            name,
            anchor_world: [b.x0 as f32, b.y0 as f32],
            selected: sel.contains(&id),
        });
    }
    (engine_labels, overlay_labels)
}

fn find_primary_frame(doc: &Document, page: NodeId) -> Option<NodeId> {
    let page_node = doc.node(page)?;
    page_node.children.iter().copied().find(|&id| {
        doc.node(id).is_some_and(|n| {
            matches!(n.kind, NodeKind::Frame)
                && capture_doc::text_annotation_meta(n).is_none()
                && spotlight_watermark::is_watermark_root(n).is_none()
        })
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
    let display_kind = if capture_doc::is_parametric_arrow(node).is_some() {
        "Arrow".to_string()
    } else {
        node.kind.label().to_string()
    };
    let display_name = if node.name.trim().is_empty() {
        display_kind.clone()
    } else {
        node.name.clone()
    };
    out.push(LayerItem {
        id: id.0,
        parent_id: node.parent.map(|p| p.0),
        name: display_name,
        kind: display_kind,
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

    let arrow_meta = capture_doc::is_parametric_arrow(node);
    let (fill_hex, fill_visible) = node
        .fills
        .iter()
        .find_map(|p| match &p.kind {
            PaintKind::Solid { color } => Some((Some(format_color_hex(*color)), p.visible)),
            _ => None,
        })
        .unwrap_or((None, true));
    let (stroke_hex, stroke_visible) = if arrow_meta.is_some() {
        (fill_hex.clone(), fill_visible)
    } else {
        node.strokes
            .iter()
            .find_map(|p| match &p.kind {
                PaintKind::Solid { color } => Some((Some(format_color_hex(*color)), p.visible)),
                _ => None,
            })
            .unwrap_or((None, true))
    };
    let effective_stroke_weight = arrow_meta
        .map(|m| m.stroke_width as f64)
        .unwrap_or(node.stroke.weight);
    let stroke_align = match node.stroke.align {
        StrokeAlign::Inside => "inside",
        StrokeAlign::Center => "center",
        StrokeAlign::Outside => "outside",
    }
    .to_string();
    let map_cap = |cap: StrokeCap| match cap {
        StrokeCap::None => "none",
        StrokeCap::Round => "round",
        StrokeCap::Square => "square",
        StrokeCap::LineArrow => "lineArrow",
        StrokeCap::TriangleArrow => "triangleArrow",
        StrokeCap::DiamondFilled => "diamondFilled",
        StrokeCap::CircleFilled => "circleFilled",
        _ => "round",
    };
    let stroke_cap_start = map_cap(node.stroke.cap_start).to_string();
    let stroke_cap = map_cap(node.stroke.cap_end).to_string();
    let stroke_join = match node.stroke.join {
        StrokeJoin::Miter => "miter",
        StrokeJoin::Bevel => "bevel",
        StrokeJoin::Round => "round",
    }
    .to_string();
    let stroke_dashed = !node.stroke.dashes.is_empty();
    let stroke_dash = node.stroke.dashes.first().copied().unwrap_or(0.0);
    let stroke_gap = node
        .stroke
        .dashes
        .get(1)
        .copied()
        .or_else(|| node.stroke.dashes.first().copied())
        .unwrap_or(0.0);
    let is_arrow = arrow_meta.is_some();
    let is_line = matches!(node.kind, NodeKind::Line);
    let effective_kind = if is_arrow {
        "Arrow".to_string()
    } else {
        node.kind.label().to_string()
    };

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
    let is_group = matches!(node.kind, NodeKind::Group);
    let supports_fill = !is_line && !is_arrow && !is_group;
    let supports_stroke = !is_group;
    let supports_independent_corners = node.kind.has_independent_corners();
    let supports_corners = node.kind.has_corner_radius();
    let ellipse_arc = match node.kind {
        NodeKind::Ellipse {
            start,
            sweep,
            inner,
        } => Some(EllipseArcSnapshot {
            start_deg: (start.to_degrees().rem_euclid(360.0) * 100.0).round() / 100.0,
            sweep_pct: ((sweep / std::f64::consts::TAU * 100.0) * 100.0).round() / 100.0,
            inner_pct: ((inner * 100.0) * 100.0).round() / 100.0,
        }),
        _ => None,
    };
    let polygon_star = match node.kind {
        NodeKind::Polygon { count } => Some(PolygonStarSnapshot {
            is_star: false,
            point_count: count,
            inner_ratio_pct: None,
        }),
        NodeKind::Star { count, inner_ratio } => Some(PolygonStarSnapshot {
            is_star: true,
            point_count: count,
            inner_ratio_pct: Some((inner_ratio * 1000.0).round() / 10.0),
        }),
        _ => None,
    };
    let has_parent_frame = node.parent.is_some_and(|pid| {
        doc.node(pid)
            .is_some_and(|p| !matches!(p.kind, NodeKind::Page { .. }))
    });
    let parent_has_auto_layout = node
        .parent
        .is_some_and(|pid| doc.node(pid).is_some_and(|p| p.layout.is_some()));
    let absolute_position = node.child_layout.absolute;
    let supports_constraints = node.parent.is_some_and(|pid| {
        doc.node(pid)
            .is_some_and(|p| p.kind.is_frame_like() && (p.layout.is_none() || absolute_position))
    });
    let constraint_h = match node.constraints.horizontal {
        HConstraint::Left => "left",
        HConstraint::Right => "right",
        HConstraint::LeftRight => "leftRight",
        HConstraint::Center => "center",
        HConstraint::Scale => "scale",
    }
    .to_string();
    let constraint_v = match node.constraints.vertical {
        VConstraint::Top => "top",
        VConstraint::Bottom => "bottom",
        VConstraint::TopBottom => "topBottom",
        VConstraint::Center => "center",
        VConstraint::Scale => "scale",
    }
    .to_string();
    let sizing_label = |s: Sizing| match s {
        Sizing::Fixed => "fixed",
        Sizing::Hug => "hug",
        Sizing::Fill => "fill",
    };
    let sizing_h = sizing_label(node.child_layout.sizing_h).to_string();
    let sizing_v = sizing_label(node.child_layout.sizing_v).to_string();
    let is_mask = node.is_mask;
    let auto_layout = node.layout.as_ref().map(|al| AutoLayoutSnapshot {
        direction: match al.mode {
            LayoutMode::Horizontal => "horizontal",
            LayoutMode::Vertical => "vertical",
            LayoutMode::Grid => "grid",
        }
        .to_string(),
        wrap: al.wrap,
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
            let align_v = match td.align_v {
                TextAlignV::Top => "top",
                TextAlignV::Middle => "middle",
                TextAlignV::Bottom => "bottom",
            };
            let auto_resize = match td.auto_resize {
                TextAutoResize::WidthAndHeight => "widthAndHeight",
                TextAutoResize::Height => "height",
                TextAutoResize::None => "none",
                TextAutoResize::Truncate => "truncate",
            };
            let (line_height_mode, line_height_value) = match td.style.line_height {
                LineHeight::Auto => ("auto", None),
                LineHeight::Pixels(v) => ("pixels", Some(v)),
                LineHeight::Percent(p) => ("percent", Some(p)),
            };
            let (letter_spacing_percent, letter_spacing_pixels) = match td.style.letter_spacing {
                LetterSpacing::Percent(p) => (p, None),
                LetterSpacing::Pixels(px) => {
                    let pct = if td.style.font_size > 1e-6 {
                        px / td.style.font_size * 100.0
                    } else {
                        0.0
                    };
                    (pct, Some(px))
                }
            };
            Some(TextInspectorSnapshot {
                characters: td.characters.clone(),
                font_family: td.style.font_family.clone(),
                font_style: td.style.font_style.clone(),
                font_size: td.style.font_size,
                line_height_mode: line_height_mode.to_string(),
                line_height_value,
                line_height_label: td.style.line_height.label(),
                letter_spacing_percent,
                letter_spacing_pixels,
                paragraph_spacing: td.paragraph_spacing,
                auto_resize: auto_resize.to_string(),
                text_align: align.to_string(),
                text_align_v: align_v.to_string(),
            })
        }
        _ => None,
    };

    Some(InspectorSnapshot {
        mixed_fields: Vec::new(),
        unsupported_fields: Vec::new(),
        node_id: id.0,
        name: if node.name.trim().is_empty() {
            effective_kind.clone()
        } else {
            node.name.clone()
        },
        kind: effective_kind,
        visible: node.visible,
        locked: node.locked,
        opacity: node.opacity,
        blend_mode: node.blend.label().to_string(),
        x: tx,
        y: ty,
        width: node.width,
        height: node.height,
        rotation,
        fill_hex,
        fill_visible,
        stroke_hex,
        stroke_visible,
        stroke_weight: effective_stroke_weight,
        stroke_align,
        stroke_cap_start,
        stroke_cap,
        stroke_join,
        stroke_dashed,
        stroke_dash,
        stroke_gap,
        corner_radius: node.corners.radii[0],
        corner_radii: node.corners.radii,
        corner_smoothing: node.corners.smoothing,
        supports_corners,
        supports_independent_corners,
        supports_fill,
        supports_stroke,
        is_group,
        is_frame,
        has_children: !node.children.is_empty(),
        clip_content: node.clip,
        is_arrow,
        is_line,
        is_mask,
        has_parent_frame,
        parent_has_auto_layout,
        absolute_position,
        supports_constraints,
        constraint_h,
        constraint_v,
        sizing_h,
        sizing_v,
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
        ellipse_arc,
        polygon_star,
        selection_colors: Vec::new(),
    })
}

fn is_engine_default_black_line(node: &figcraft_doc::Node) -> bool {
    (node.stroke.weight - 1.0).abs() < 1e-6
        && node.strokes.len() == 1
        && matches!(
            node.strokes[0].kind,
            PaintKind::Solid { color } if color == Color::BLACK
        )
}

fn execute_line_with_defaults(s: &mut Session, cmd: &str, p: &Value) -> Result<(), String> {
    let mut patched = p.clone();
    if let Some(obj) = patched.as_object_mut() {
        let props = obj
            .entry("props")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(pmap) = props.as_object_mut() {
            if !pmap.contains_key("stroke") && !pmap.contains_key("strokes") {
                pmap.insert(
                    "stroke".into(),
                    json!(capture_doc::DEFAULT_ANNOTATION_COLOR),
                );
            }
            if !pmap.contains_key("strokeWeight") {
                pmap.insert(
                    "strokeWeight".into(),
                    json!(capture_doc::DEFAULT_LINE_STROKE_WIDTH),
                );
            }
            if !pmap.contains_key("strokeCap")
                && !pmap.contains_key("startCap")
                && !pmap.contains_key("endCap")
            {
                pmap.insert("strokeCap".into(), json!("round"));
            }
            if !pmap.contains_key("strokeJoin") {
                pmap.insert("strokeJoin".into(), json!("round"));
            }
        }
    }
    s.execute(cmd, &patched)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn execute_arrow_with_defaults(s: &mut Session, p: &Value) -> Result<(), String> {
    let x = p["x"].as_f64().unwrap_or(0.0) as f32;
    let y = p["y"].as_f64().unwrap_or(0.0) as f32;
    let width = p["width"].as_f64().unwrap_or(100.0).max(8.0) as f32;
    let height = p["height"].as_f64().unwrap_or(0.0) as f32;
    let props = p["props"].as_object();
    let color = props
        .and_then(|m| {
            m.get("stroke")
                .or_else(|| m.get("fill"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or(capture_doc::DEFAULT_ANNOTATION_COLOR);
    let stroke_width = props
        .and_then(|m| m.get("strokeWeight").and_then(|v| v.as_f64()))
        .unwrap_or(capture_doc::DEFAULT_LINE_STROKE_WIDTH);
    let name = p["name"].as_str().unwrap_or("Arrow");
    let select = p["select"].as_bool().unwrap_or(true);
    let start = [x, y];
    let end = [x + width, y + height];
    capture_doc::create_streamlined_arrow_node(s, start, end, color, stroke_width, name, select)?;
    Ok(())
}

fn resolve_node_set_targets(s: &Session, p: &Value) -> Vec<NodeId> {
    if let Ok(id) = serde_json::from_value::<NodeId>(p["id"].clone()) {
        return vec![id];
    }
    if let Ok(ids) = serde_json::from_value::<Vec<NodeId>>(p["ids"].clone()) {
        if !ids.is_empty() {
            return ids;
        }
    }
    s.selection()
}

fn default_readable_studio_text_hex(s: &Session) -> &'static str {
    let dark_page = s
        .ds()
        .ok()
        .and_then(|ds| {
            ds.doc.node(ds.page).and_then(|p| match p.kind {
                NodeKind::Page { background, .. } => {
                    let luma =
                        0.2126 * background.r + 0.7152 * background.g + 0.0722 * background.b;
                    Some(luma < 0.42 && background.a > 0.2)
                }
                _ => None,
            })
        })
        .unwrap_or(false);
    if dark_page { "#F8FAFC" } else { "#111827" }
}

fn execute_text_create_with_defaults(s: &mut Session, p: &Value) -> Result<(), String> {
    ensure_system_fonts_scanned();
    let mut patched = p.clone();
    let default_fill = default_readable_studio_text_hex(s);
    if let Some(obj) = patched.as_object_mut() {
        let has_explicit_width = obj
            .get("width")
            .and_then(|v| v.as_f64())
            .is_some_and(|w| w.is_finite() && w > 0.0);
        let props = obj
            .entry("props")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(pmap) = props.as_object_mut() {
            if !pmap.contains_key("fontFamily") {
                pmap.insert("fontFamily".into(), json!("Microsoft YaHei UI"));
            }
            if !pmap.contains_key("fontSize") {
                pmap.insert("fontSize".into(), json!(18.0));
            }
            if !pmap.contains_key("fill") && !pmap.contains_key("fills") {
                pmap.insert("fill".into(), json!(default_fill));
            }
            if !pmap.contains_key("textAutoResize") && !has_explicit_width {
                pmap.insert("textAutoResize".into(), json!("widthAndHeight"));
            }
        }
    }
    s.execute("text.create", &patched)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn execute_node_set_with_stroke_support(s: &mut Session, p: &Value) -> Result<(), String> {
    let Some(props_obj) = p.get("props").and_then(|v| v.as_object()) else {
        return s
            .execute("node.set", p)
            .map(|_| ())
            .map_err(|e| e.to_string());
    };
    let targets = resolve_node_set_targets(s, p);
    if targets.is_empty() {
        return s
            .execute("node.set", p)
            .map(|_| ())
            .map_err(|e| e.to_string());
    }

    // 处理自定义填充/描边显隐开关（保留色值本身不丢弃）
    let fill_vis = props_obj.get("fillVisible").and_then(|v| v.as_bool());
    let stroke_vis = props_obj.get("strokeVisible").and_then(|v| v.as_bool());
    if fill_vis.is_some() || stroke_vis.is_some() {
        let mut rest = props_obj.clone();
        rest.remove("fillVisible");
        rest.remove("strokeVisible");
        return s
            .grouped("Toggle paint visibility", |s| {
                if !rest.is_empty() {
                    let mut next = p.clone();
                    next["props"] = Value::Object(rest);
                    s.execute("node.set", &next)?;
                }
                let doc = s.doc_mut()?;
                for tid in &targets {
                    if let Ok(node) = doc.get_mut(*tid) {
                        let is_arrow = capture_doc::is_parametric_arrow(node).is_some();
                        if let Some(vis) = fill_vis {
                            if let Some(paint) = node.fills.first_mut() {
                                paint.visible = vis;
                            }
                        }
                        if let Some(vis) = stroke_vis {
                            if is_arrow {
                                if let Some(paint) = node.fills.first_mut() {
                                    paint.visible = vis;
                                }
                            } else if let Some(paint) = node.strokes.first_mut() {
                                paint.visible = vis;
                            }
                        }
                    }
                }
                Ok(())
            })
            .map_err(|e| e.to_string());
    }

    let has_arrow_target = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        targets.iter().any(|&id| {
            doc.node(id)
                .is_some_and(|n| capture_doc::is_parametric_arrow(n).is_some())
        })
    };

    if has_arrow_target {
        return s
            .grouped("Update node properties", |s| {
                for tid in &targets {
                    let is_arrow = s
                        .doc()?
                        .node(*tid)
                        .is_some_and(|n| capture_doc::is_parametric_arrow(n).is_some());
                    if is_arrow {
                        let mut pmap = props_obj.clone();
                        let new_weight = pmap
                            .remove("strokeWeight")
                            .and_then(|v| v.as_f64())
                            .filter(|w| w.is_finite() && *w > 0.0);
                        if let Some(stroke_val) = pmap.remove("stroke") {
                            let is_none = stroke_val.is_null()
                                || stroke_val
                                    .as_str()
                                    .is_some_and(|s| s.eq_ignore_ascii_case("none"));
                            if !is_none && !pmap.contains_key("fill") && !pmap.contains_key("fills")
                            {
                                pmap.insert("fill".into(), stroke_val);
                            }
                        }
                        if !pmap.is_empty() {
                            s.execute(
                                "node.set",
                                &json!({"id": tid, "props": Value::Object(pmap)}),
                            )?;
                        }
                        if let Some(weight) = new_weight {
                            let doc = s.doc_mut()?;
                            if let Ok(node) = doc.get_mut(*tid) {
                                capture_doc::update_parametric_arrow_stroke_weight(node, weight);
                            }
                        }
                    } else {
                        let patched = patch_stroke_weight_props(s, *tid, props_obj);
                        s.execute(
                            "node.set",
                            &json!({"id": tid, "props": Value::Object(patched)}),
                        )?;
                    }
                }
                Ok(())
            })
            .map_err(|e| e.to_string());
    }

    if props_obj.contains_key("strokeWeight")
        && !props_obj.contains_key("stroke")
        && !props_obj.contains_key("strokes")
    {
        let wants_weight = props_obj
            .get("strokeWeight")
            .and_then(|v| v.as_f64())
            .is_some_and(|w| w.is_finite() && w > 0.0);
        if wants_weight && targets.len() == 1 {
            let tid = targets[0];
            let patched = patch_stroke_weight_props(s, tid, props_obj);
            let mut next = p.clone();
            next["props"] = Value::Object(patched);
            return s
                .execute("node.set", &next)
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
    }

    s.execute("node.set", p)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn patch_stroke_weight_props(
    s: &Session,
    tid: NodeId,
    props_obj: &serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    let mut pmap = props_obj.clone();
    let wants_weight = pmap
        .get("strokeWeight")
        .and_then(|v| v.as_f64())
        .is_some_and(|w| w.is_finite() && w > 0.0);
    if wants_weight && !pmap.contains_key("stroke") && !pmap.contains_key("strokes") {
        if let Ok(doc) = s.doc() {
            if let Some(node) = doc.node(tid) {
                let has_visible_stroke = node.strokes.iter().any(|st| st.visible);
                if !has_visible_stroke {
                    let default_stroke =
                        if matches!(node.kind, NodeKind::Line | NodeKind::Vector { .. }) {
                            capture_doc::DEFAULT_ANNOTATION_COLOR
                        } else {
                            "#111827"
                        };
                    pmap.insert("stroke".into(), json!(default_stroke));
                }
            }
        }
    }
    pmap
}

#[cfg(test)]
mod batch10_text_tests {
    use super::*;

    #[test]
    fn text_create_defaults_to_auto_width_visible_and_explicit_newline_expands_height() {
        let session = CoreSession::new();
        let long_line = "DockMapper 工作台自动宽度单行文本测试不会自动换行";
        session
            .run_command(
                "text.create",
                &json!({
                    "text": long_line,
                    "x": 100.0,
                    "y": 120.0,
                    "select": true
                })
                .to_string(),
            )
            .expect("text.create should succeed");

        let overview = session.document_overview().unwrap();
        assert_eq!(overview.selection.len(), 1);
        let id = overview.selection[0];

        let insp = overview.inspector.expect("inspector snapshot must exist");
        assert_eq!(insp.kind, "Text");
        assert!(
            insp.fill_visible,
            "newly created Studio text must have visible fill"
        );
        assert_eq!(insp.fill_hex.as_deref(), Some("#111827"));
        let txt = insp.text.expect("text inspector must exist");
        assert_eq!(txt.auto_resize, "widthAndHeight");
        assert_eq!(txt.font_family, "Microsoft YaHei UI");
        assert!(
            insp.width > 180.0,
            "AutoWidth long single line must expand horizontally, got width={}",
            insp.width
        );
        let single_line_h = insp.height;
        assert!(single_line_h > 0.0);

        let overlay = session.overlay_snapshot().unwrap();
        let badge = overlay
            .size_badge
            .expect("selected text should show live size badge");
        assert_eq!(badge.width.round() as i32, insp.width.round() as i32);
        assert_eq!(badge.height.round() as i32, insp.height.round() as i32);

        // Explicit Enter (`\n`) expands height without forcing narrow auto-wrap
        session
            .run_command(
                "node.set",
                &json!({
                    "id": id,
                    "props": {
                        "characters": "第一行文本\n第二行文本\n第三行文本"
                    }
                })
                .to_string(),
            )
            .unwrap();
        let insp2 = session
            .document_overview()
            .unwrap()
            .inspector
            .expect("inspector snapshot must exist");
        assert_eq!(insp2.text.unwrap().auto_resize, "widthAndHeight");
        assert!(
            insp2.height > single_line_h * 1.8,
            "explicit newlines must expand height: before={single_line_h}, after={}",
            insp2.height
        );
    }

    #[test]
    fn text_hit_test_hide_while_editing_and_reedit_roundtrip() {
        let session = CoreSession::new();
        session
            .run_command(
                "text.create",
                &json!({
                    "text": "Hello DockMapper",
                    "x": 200.0,
                    "y": 150.0,
                    "props": {
                        "fill": "#EF4444",
                        "fontSize": 22.0
                    },
                    "select": true
                })
                .to_string(),
            )
            .unwrap();

        let id = session.document_overview().unwrap().selection[0];
        let hit = session
            .text_node_at_world([210.0, 160.0])
            .unwrap()
            .expect("should hit text node inside its bounds");
        assert_eq!(hit.node_id, id);
        assert_eq!(hit.characters, "Hello DockMapper");
        assert_eq!(hit.color_hex, "#EF4444");
        assert!((hit.font_size - 22.0).abs() < 0.01);
        assert!((hit.world_pos[0] - 200.0).abs() < 0.01);
        assert!((hit.world_pos[1] - 150.0).abs() < 0.01);

        // Hide-while-editing skip list
        session.set_editing_text_node(Some(id)).unwrap();
        assert_eq!(session.skip_render_nodes().unwrap(), vec![NodeId(id)]);
        session.set_editing_text_node(None).unwrap();
        assert!(session.skip_render_nodes().unwrap().is_empty());

        // Re-edit preserves original position, color, and fontSize
        session
            .run_command(
                "node.set",
                &json!({
                    "id": id,
                    "props": { "characters": "Updated\nSecond Line" }
                })
                .to_string(),
            )
            .unwrap();
        let after = session.text_node_info(id).unwrap().unwrap();
        assert_eq!(after.characters, "Updated\nSecond Line");
        assert_eq!(after.color_hex, "#EF4444");
        assert!((after.font_size - 22.0).abs() < 0.01);
        assert!((after.world_pos[0] - 200.0).abs() < 0.01);
        assert!((after.world_pos[1] - 150.0).abs() < 0.01);
    }

    #[test]
    fn fill_visibility_toggle_preserves_paint_color() {
        let session = CoreSession::new();
        session
            .run_command(
                "node.create",
                &json!({
                    "type": "rectangle",
                    "x": 10.0,
                    "y": 20.0,
                    "width": 120.0,
                    "height": 80.0,
                    "props": { "fill": "#3B82F6" }
                })
                .to_string(),
            )
            .unwrap();
        let id = session.document_overview().unwrap().selection[0];
        let before = session
            .document_overview()
            .unwrap()
            .inspector
            .expect("inspector snapshot must exist");
        assert!(before.fill_visible);
        assert_eq!(before.fill_hex.as_deref(), Some("#3B82F6"));

        session
            .run_command(
                "node.set",
                &json!({"id": id, "props": {"fillVisible": false}}).to_string(),
            )
            .unwrap();
        let hidden = session
            .document_overview()
            .unwrap()
            .inspector
            .expect("inspector snapshot must exist");
        assert!(!hidden.fill_visible);
        assert_eq!(hidden.fill_hex.as_deref(), Some("#3B82F6"));

        session
            .run_command(
                "node.set",
                &json!({"id": id, "props": {"fillVisible": true}}).to_string(),
            )
            .unwrap();
        let restored = session
            .document_overview()
            .unwrap()
            .inspector
            .expect("inspector snapshot must exist");
        assert!(restored.fill_visible);
        assert_eq!(restored.fill_hex.as_deref(), Some("#3B82F6"));
    }
}
