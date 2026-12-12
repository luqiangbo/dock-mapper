use crate::{capture_doc, protocol::*};
use figcraft_doc::{
    Document, EffectKind, NodeId, NodeKind,
    color::{Color, PaintKind},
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
        }
    }

    pub fn new_named(name: &str) -> Result<Self, String> {
        let s = Self::new();
        if !name.trim().is_empty() {
            s.lock()?
                .execute("file.rename", &json!({"name": name}))
                .map_err(|e| format!("重命名文档失败：{e}"))?;
        }
        Ok(s)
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
                let (radius, blur, background) = match preset {
                    "soft" => (24, 32, "#E8EDF5"),
                    "dark" => (16, 40, "#171B24"),
                    "flat" => (0, 0, "#FFFFFF"),
                    _ => return Err("未知美化预设".into()),
                };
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
            "capture.addBlur" => {
                let x = p["x"].as_f64().ok_or("缺少 x")?;
                let y = p["y"].as_f64().ok_or("缺少 y")?;
                let width = p["width"].as_f64().ok_or("缺少 width")?;
                let height = p["height"].as_f64().ok_or("缺少 height")?;
                let radius = p["radius"].as_f64().unwrap_or(18.0).clamp(1.0, 128.0);
                if !x.is_finite()
                    || !y.is_finite()
                    || !width.is_finite()
                    || !height.is_finite()
                    || width <= 0.0
                    || height <= 0.0
                {
                    return Err("模糊区域尺寸无效".into());
                }
                s.execute(
                    "shape.rectangle",
                    &json!({
                        "name": "BlurMask",
                        "x": x,
                        "y": y,
                        "width": width,
                        "height": height,
                        "props": {
                            "fill": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 0.14},
                            "cornerRadius": 6.0,
                            "effects": [{"type": "backgroundBlur", "radius": radius}]
                        }
                    }),
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
            _ => s.execute(id, &p).map(|_| ()).map_err(|e| e.to_string()),
        }
    }

    fn handle_pointer(&self, event: CanvasPointerEvent, vp: ViewportState) -> Result<bool, String> {
        use CanvasPointerEvent::*;
        let (kind, w, p, shift) = match event {
            Down {
                world_pos,
                screen_pos,
                button: 0,
                shift,
            } => (PointerKind::Down, world_pos, screen_pos, shift),
            Up {
                world_pos,
                screen_pos,
                button: 0,
            } => (PointerKind::Up, world_pos, screen_pos, false),
            Move {
                world_pos,
                screen_pos,
                shift,
            } => (PointerKind::Move, world_pos, screen_pos, shift),
            Hover {
                world_pos,
                screen_pos,
                shift,
            } => (PointerKind::Hover, world_pos, screen_pos, shift),
            DoubleClick {
                world_pos,
                screen_pos,
                shift,
            } => (PointerKind::DoubleClick, world_pos, screen_pos, shift),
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
            alt: false,
            cmd: false,
            ctrl: false,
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
            primary_frame_id: find_primary_frame(doc, active_page).map(|id| id.0),
            content_bounds: content_bounds.map(|r| RectF {
                x: r.x0 as f32,
                y: r.y0 as f32,
                w: r.width() as f32,
                h: r.height() as f32,
            }),
        })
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

    for eff in &node.effects {
        if !eff.visible {
            continue;
        }
        match &eff.kind {
            EffectKind::DropShadow(sh) => {
                has_shadow = true;
                shadow_radius = sh.radius;
                shadow_offset_y = sh.offset.1;
            }
            EffectKind::LayerBlur(bl) => {
                has_layer_blur = true;
                layer_blur_radius = bl.radius;
            }
            EffectKind::BackgroundBlur(bl) => {
                has_background_blur = true;
                background_blur_radius = bl.radius;
            }
            _ => {}
        }
    }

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
