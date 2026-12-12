use crate::{capture_doc, protocol::*};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::{PointerEvent, PointerKind, Session};
use serde_json::{Value, json};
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
    pub fn set_overlay(&self, overlay: OverlaySnapshot) -> Result<(), String> {
        *self.overlay.lock().map_err(|_| "覆盖层锁损坏")? = overlay;
        Ok(())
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
        path: &std::path::Path,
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
                    .is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Frame))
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
}
