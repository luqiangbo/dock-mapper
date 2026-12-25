//! 截图聚光灯（`dockmapper.spotlight.v1`）与水印（`dockmapper.watermark.v1`）参数化矢量标注。
//!
//! 严格遵循 `AGENTS.md` 铁律：全部图层节点、几何坐标与 Undo/Redo 由 `figcraft-engine` 统一托管，
//! `app-ui` 仅通过 `SessionPort::run_command` 派发命令并读取只读快照。

use figcraft_doc::{Document, Node, NodeId};
use figcraft_engine::{EngineError, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storage::config::{WatermarkConfig, WatermarkPosition, expand_watermark_time_tokens};

pub const SPOTLIGHT_PLUGIN_KEY: &str = "dockmapper.spotlight.v1";
pub const WATERMARK_PLUGIN_KEY: &str = "dockmapper.watermark.v1";
pub const SPOTLIGHT_GROUP_NAME: &str = "SpotlightAnnotation";
pub const WATERMARK_GROUP_NAME: &str = "WatermarkAnnotation";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightShape {
    Rect,
    Ellipse,
}

impl SpotlightShape {
    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("ellipse") {
            Self::Ellipse
        } else {
            Self::Rect
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotlightHole {
    pub id: u64,
    pub shape: SpotlightShape,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub corner_radius: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotlightMeta {
    pub crop: [f64; 4],
    /// 外围遮罩不透明度 10..=100（默认 70）
    pub opacity: u8,
    pub stroke_enabled: bool,
    pub stroke_width: f64,
    pub stroke_color: String,
    pub next_hole_id: u64,
    pub holes: Vec<SpotlightHole>,
}

impl SpotlightMeta {
    pub fn normalize(&mut self) {
        self.opacity = self.opacity.clamp(10, 100);
        self.stroke_width = self.stroke_width.clamp(1.0, 32.0);
        if !self.stroke_color.trim().starts_with('#') {
            self.stroke_color = "#FFFFFF".into();
        }
        for hole in &mut self.holes {
            hole.width = hole.width.max(4.0);
            hole.height = hole.height.max(4.0);
            let max_r = hole.width.min(hole.height) * 0.5;
            hole.corner_radius = hole.corner_radius.clamp(0.0, max_r);
        }
    }
}

pub fn is_spotlight_root(node: &Node) -> Option<SpotlightMeta> {
    let raw = node.plugin_data.get(SPOTLIGHT_PLUGIN_KEY)?;
    serde_json::from_str(raw).ok()
}

pub fn is_watermark_root(node: &Node) -> Option<WatermarkConfig> {
    let raw = node.plugin_data.get(WATERMARK_PLUGIN_KEY)?;
    serde_json::from_str(raw).ok()
}

pub fn find_spotlight_root(doc: &Document, page: NodeId) -> Option<(NodeId, SpotlightMeta)> {
    let page_node = doc.node(page)?;
    for &child in &page_node.children {
        if let Some(node) = doc.node(child) {
            if let Some(meta) = is_spotlight_root(node) {
                return Some((child, meta));
            }
        }
    }
    None
}

pub fn find_watermark_root(doc: &Document, page: NodeId) -> Option<(NodeId, WatermarkConfig)> {
    let page_node = doc.node(page)?;
    for &child in &page_node.children {
        if let Some(node) = doc.node(child) {
            if let Some(meta) = is_watermark_root(node) {
                return Some((child, meta));
            }
        }
    }
    None
}

fn parse_crop_array(v: &Value) -> Option<[f64; 4]> {
    let arr = v.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let out = [
        arr[0].as_f64()?,
        arr[1].as_f64()?,
        arr[2].as_f64()?,
        arr[3].as_f64()?,
    ];
    if out.iter().all(|n| n.is_finite()) && out[2] > 1.0 && out[3] > 1.0 {
        Some(out)
    } else {
        None
    }
}

fn create_hole_shape(
    s: &mut Session,
    page: NodeId,
    hole: &SpotlightHole,
    props: Value,
) -> Result<NodeId, EngineError> {
    let cmd = match hole.shape {
        SpotlightShape::Rect => "shape.rectangle",
        SpotlightShape::Ellipse => "shape.ellipse",
    };
    let mut final_props = props;
    if hole.shape == SpotlightShape::Rect {
        if let Some(obj) = final_props.as_object_mut() {
            obj.insert("cornerRadius".into(), json!(hole.corner_radius));
        }
    }
    let made = s.execute(
        cmd,
        &json!({
            "name": format!("SpotlightHole_{}", hole.id),
            "parent": page,
            "x": hole.x,
            "y": hole.y,
            "width": hole.width,
            "height": hole.height,
            "props": final_props,
            "select": false
        }),
    )?;
    serde_json::from_value(made["id"].clone()).map_err(|e| EngineError::Other(e.to_string()))
}

fn rebuild_spotlight_group(
    s: &mut Session,
    existing_root: Option<NodeId>,
    mut meta: SpotlightMeta,
    label: &str,
) -> Result<Option<NodeId>, String> {
    meta.normalize();
    let page = s.page().map_err(|e| e.to_string())?;
    let previous_selection = s.selection();

    if meta.holes.is_empty() {
        if let Some(root) = existing_root {
            s.grouped(label, |s| {
                s.execute("edit.delete", &json!({"ids": [root]}))?;
                let next_sel: Vec<NodeId> = previous_selection
                    .iter()
                    .copied()
                    .filter(|&id| id != root)
                    .collect();
                s.set_selection(next_sel);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        }
        return Ok(None);
    }

    let mut created_root = None;
    s.grouped(label, |s| {
        if let Some(old) = existing_root {
            s.execute("edit.delete", &json!({"ids": [old]}))?;
        }

        // 1. 遮罩底框（覆盖选区）+ 所有挖空孔洞 -> bool.subtract
        let outer = s.execute(
            "shape.rectangle",
            &json!({
                "name": "SpotlightDimBase",
                "parent": page,
                "x": meta.crop[0],
                "y": meta.crop[1],
                "width": meta.crop[2],
                "height": meta.crop[3],
                "props": {
                    "fill": "#000000",
                    "opacity": (meta.opacity as f64 / 100.0).clamp(0.1, 1.0),
                    "strokes": []
                },
                "select": false
            }),
        )?;
        let outer_id: NodeId = serde_json::from_value(outer["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;

        let mut subtract_ids = Vec::with_capacity(meta.holes.len() + 1);
        subtract_ids.push(outer_id);
        for hole in &meta.holes {
            let hid = create_hole_shape(
                s,
                page,
                hole,
                json!({
                    "fill": "#000000",
                    "strokes": []
                }),
            )?;
            subtract_ids.push(hid);
        }

        let mask_res = s.execute(
            "bool.subtract",
            &json!({
                "ids": subtract_ids
            }),
        )?;
        let mask_id: NodeId = serde_json::from_value(mask_res["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        s.execute(
            "node.set",
            &json!({
                "id": mask_id,
                "props": {
                    "name": "SpotlightMask",
                    "fill": "#000000",
                    "opacity": (meta.opacity as f64 / 100.0).clamp(0.1, 1.0),
                    "strokes": []
                }
            }),
        )?;

        let mut group_members = vec![mask_id];

        // 2. 可选描边层：单孔直接描边，多孔通过 bool.union 合并外轮廓避免重叠交叉线
        if meta.stroke_enabled && meta.stroke_width >= 0.5 {
            let mut stroke_ids = Vec::with_capacity(meta.holes.len());
            for hole in &meta.holes {
                let sid = create_hole_shape(
                    s,
                    page,
                    hole,
                    json!({
                        "fills": [],
                        "stroke": meta.stroke_color,
                        "strokeWeight": meta.stroke_width,
                        "strokeAlign": "outside",
                        "strokeJoin": "round"
                    }),
                )?;
                stroke_ids.push(sid);
            }
            if stroke_ids.len() == 1 {
                group_members.push(stroke_ids[0]);
            } else {
                let union_res = s.execute(
                    "bool.union",
                    &json!({
                        "ids": stroke_ids
                    }),
                )?;
                let union_id: NodeId = serde_json::from_value(union_res["id"].clone())
                    .map_err(|e| EngineError::Other(e.to_string()))?;
                s.execute(
                    "node.set",
                    &json!({
                        "id": union_id,
                        "props": {
                            "name": "SpotlightStroke",
                            "fills": [],
                            "stroke": meta.stroke_color,
                            "strokeWeight": meta.stroke_width,
                            "strokeAlign": "outside",
                            "strokeJoin": "round"
                        }
                    }),
                )?;
                group_members.push(union_id);
            }
        }

        let grp = s.execute(
            "object.group",
            &json!({
                "ids": group_members,
                "name": SPOTLIGHT_GROUP_NAME
            }),
        )?;
        let root_id: NodeId = serde_json::from_value(grp["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        let encoded = serde_json::to_string(&meta)
            .map_err(|e| EngineError::Other(format!("序列化聚光灯元数据失败：{e}")))?;
        s.doc_mut()?
            .get_mut(root_id)?
            .plugin_data
            .insert(SPOTLIGHT_PLUGIN_KEY.into(), encoded);
        created_root = Some(root_id);

        // 恢复原选区（不强抢焦点）
        let keep_sel: Vec<NodeId> = previous_selection
            .iter()
            .copied()
            .filter(|&id| Some(id) != existing_root)
            .collect();
        s.set_selection(keep_sel);
        Ok(())
    })
    .map_err(|e| e.to_string())?;

    Ok(created_root)
}

/// 添加一个聚光灯明亮区域（自动并入当前页唯一的 `SpotlightAnnotation` 组）。
pub fn add_spotlight_hole(s: &mut Session, p: &Value) -> Result<u64, String> {
    let x = p["x"].as_f64().ok_or("缺少 x")?;
    let y = p["y"].as_f64().ok_or("缺少 y")?;
    let width = p["width"].as_f64().ok_or("缺少 width")?;
    let height = p["height"].as_f64().ok_or("缺少 height")?;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width < 4.0
        || height < 4.0
    {
        return Err("聚光灯选区尺寸过小或无效".into());
    }
    let shape = SpotlightShape::parse(p["shape"].as_str().unwrap_or("rect"));
    let corner_radius = p["cornerRadius"].as_f64().unwrap_or(0.0).max(0.0);
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_spotlight_root(doc, page)
    };

    let (existing_id, mut meta) = match existing {
        Some((id, mut meta)) => {
            if let Some(crop) = parse_crop_array(&p["crop"]) {
                meta.crop = crop;
            }
            if let Some(op) = p["opacity"].as_u64() {
                meta.opacity = op.clamp(10, 100) as u8;
            }
            if let Some(en) = p["strokeEnabled"].as_bool() {
                meta.stroke_enabled = en;
            }
            if let Some(sw) = p["strokeWidth"].as_f64() {
                meta.stroke_width = sw.clamp(1.0, 32.0);
            }
            if let Some(sc) = p["strokeColor"].as_str() {
                meta.stroke_color = sc.to_string();
            }
            (Some(id), meta)
        }
        None => {
            let crop = parse_crop_array(&p["crop"]).unwrap_or([x, y, width, height]);
            (
                None,
                SpotlightMeta {
                    crop,
                    opacity: p["opacity"].as_u64().unwrap_or(70).clamp(10, 100) as u8,
                    stroke_enabled: p["strokeEnabled"].as_bool().unwrap_or(false),
                    stroke_width: p["strokeWidth"].as_f64().unwrap_or(4.0).clamp(1.0, 32.0),
                    stroke_color: p["strokeColor"]
                        .as_str()
                        .unwrap_or("#FFFFFF")
                        .to_string(),
                    next_hole_id: 1,
                    holes: Vec::new(),
                },
            )
        }
    };

    let hole_id = meta.next_hole_id.max(1);
    meta.next_hole_id = hole_id + 1;
    meta.holes.push(SpotlightHole {
        id: hole_id,
        shape,
        x,
        y,
        width,
        height,
        corner_radius,
    });
    rebuild_spotlight_group(s, existing_id, meta, "Add spotlight")?;
    Ok(hole_id)
}

/// 更新所有聚光灯共享的外围遮罩不透明度、描边参数或画布选区范围。
pub fn update_spotlight_style(s: &mut Session, p: &Value) -> Result<(), String> {
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_spotlight_root(doc, page)
    };
    let Some((root_id, mut meta)) = existing else {
        return Ok(());
    };
    if let Some(crop) = parse_crop_array(&p["crop"]) {
        meta.crop = crop;
    }
    if let Some(op) = p["opacity"].as_u64() {
        meta.opacity = op.clamp(10, 100) as u8;
    }
    if let Some(en) = p["strokeEnabled"].as_bool() {
        meta.stroke_enabled = en;
    }
    if let Some(sw) = p["strokeWidth"].as_f64() {
        meta.stroke_width = sw.clamp(1.0, 32.0);
    }
    if let Some(sc) = p["strokeColor"].as_str() {
        meta.stroke_color = sc.to_string();
    }
    rebuild_spotlight_group(s, Some(root_id), meta, "Update spotlight style")?;
    Ok(())
}

/// 调整单个聚光灯孔洞的形状、位置、尺寸或圆角。
pub fn update_spotlight_hole(s: &mut Session, p: &Value) -> Result<(), String> {
    let hole_id = p["holeId"].as_u64().ok_or("缺少 holeId")?;
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_spotlight_root(doc, page)
    };
    let Some((root_id, mut meta)) = existing else {
        return Err("当前画布没有聚光灯".into());
    };
    let Some(hole) = meta.holes.iter_mut().find(|h| h.id == hole_id) else {
        return Err("未找到指定聚光灯区域".into());
    };
    if let Some(shape) = p["shape"].as_str() {
        hole.shape = SpotlightShape::parse(shape);
    }
    if let Some(x) = p["x"].as_f64().filter(|v| v.is_finite()) {
        hole.x = x;
    }
    if let Some(y) = p["y"].as_f64().filter(|v| v.is_finite()) {
        hole.y = y;
    }
    if let Some(w) = p["width"].as_f64().filter(|v| v.is_finite() && *v >= 4.0) {
        hole.width = w;
    }
    if let Some(h) = p["height"].as_f64().filter(|v| v.is_finite() && *v >= 4.0) {
        hole.height = h;
    }
    if let Some(r) = p["cornerRadius"].as_f64().filter(|v| v.is_finite()) {
        hole.corner_radius = r.max(0.0);
    }
    rebuild_spotlight_group(s, Some(root_id), meta, "Edit spotlight hole")?;
    Ok(())
}

/// 删除单个聚光灯孔洞；当最后一个孔洞被删除时自动移除整层暗色遮罩。
pub fn delete_spotlight_hole(s: &mut Session, p: &Value) -> Result<(), String> {
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_spotlight_root(doc, page)
    };
    let Some((root_id, mut meta)) = existing else {
        return Ok(());
    };
    if let Some(hole_id) = p["holeId"].as_u64() {
        meta.holes.retain(|h| h.id != hole_id);
    } else {
        meta.holes.pop();
    }
    rebuild_spotlight_group(s, Some(root_id), meta, "Delete spotlight hole")?;
    Ok(())
}

/// 清空全部聚光灯并恢复原图明暗。
pub fn clear_spotlight(s: &mut Session) -> Result<(), String> {
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_spotlight_root(doc, page)
    };
    let Some((root_id, mut meta)) = existing else {
        return Ok(());
    };
    meta.holes.clear();
    rebuild_spotlight_group(s, Some(root_id), meta, "Clear spotlight")?;
    Ok(())
}

/// 根据文字前景色自动选择高对比描边色（浅字配深描边，深字配浅描边）。
pub fn auto_contrast_stroke_hex(color_hex: &str) -> &'static str {
    let hex = color_hex.trim().trim_start_matches('#');
    let rgb = if hex.len() >= 6 {
        u32::from_str_radix(&hex[..6], 16).unwrap_or(0xFFFFFF)
    } else {
        0xFFFFFF
    };
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    let luma = r * 299 + g * 587 + b * 114;
    if luma >= 145_000 {
        "#0F172A"
    } else {
        "#FFFFFF"
    }
}

/// 估算多行文字的近似排版边界 `(width, height)`（用于水印平铺网格与 7 种固定位布局）。
fn estimate_text_box(text: &str, font_size: f64) -> (f64, f64) {
    let lines: Vec<&str> = text.lines().collect();
    let line_count = lines.len().max(1);
    let max_units = lines
        .iter()
        .map(|line| {
            line.chars()
                .map(|c| if c.is_ascii() { 0.58 } else { 1.02 })
                .sum::<f64>()
        })
        .fold(1.0_f64, f64::max);
    let w = (max_units * font_size).max(font_size * 1.5);
    let h = line_count as f64 * font_size * 1.35;
    (w, h)
}

/// 创建或更新当前截图选区的水印图层（空文本时自动清除水印）。
pub fn set_watermark(s: &mut Session, p: &Value) -> Result<(), String> {
    crate::session::ensure_system_fonts_scanned();
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_watermark_root(doc, page).map(|(id, _)| id)
    };

    let raw_text = p["text"].as_str().unwrap_or("").trim_end();
    if raw_text.trim().is_empty() {
        return clear_watermark(s);
    }

    let crop = parse_crop_array(&p["crop"]).ok_or("缺少有效的 crop 区域")?;
    let mut cfg = WatermarkConfig {
        auto_apply: p["autoApply"].as_bool().unwrap_or(false),
        text: raw_text.to_string(),
        position: WatermarkPosition::parse(p["position"].as_str().unwrap_or("tile")),
        opacity: p["opacity"].as_u64().unwrap_or(30).clamp(10, 100) as u8,
        font_size: p["fontSize"].as_u64().unwrap_or(18).clamp(8, 80) as u8,
        spacing: p["spacing"].as_u64().unwrap_or(20).clamp(0, 100) as u8,
        color: p["color"].as_str().unwrap_or("#FFFFFF").to_string(),
        stroke_enabled: p["strokeEnabled"].as_bool().unwrap_or(false),
        font_family: p["fontFamily"]
            .as_str()
            .unwrap_or("Microsoft YaHei UI")
            .to_string(),
    };
    cfg.normalize();

    let rendered_text = expand_watermark_time_tokens(&cfg.text);
    if rendered_text.trim().is_empty() {
        return clear_watermark(s);
    }

    let font_size = cfg.font_size as f64;
    let opacity = (cfg.opacity as f64 / 100.0).clamp(0.1, 1.0);
    let (est_w, est_h) = estimate_text_box(&rendered_text, font_size);
    let stroke_color = auto_contrast_stroke_hex(&cfg.color);
    let stroke_weight = (font_size * 0.08).clamp(1.0, 2.8);

    let make_text_props = |rotation_deg: f64| -> Value {
        let mut props = json!({
            "fill": cfg.color,
            "opacity": opacity,
            "fontSize": font_size,
            "fontWeight": 600,
            "fontFamily": cfg.font_family,
            "lineHeight": "135%",
            "textAutoResize": "widthAndHeight",
            "rotation": rotation_deg
        });
        if cfg.stroke_enabled {
            if let Some(obj) = props.as_object_mut() {
                obj.insert("stroke".into(), json!(stroke_color));
                obj.insert("strokeWeight".into(), json!(stroke_weight));
                obj.insert("strokeAlign".into(), json!("outside"));
            }
        }
        props
    };

    let previous_selection = s.selection();
    s.grouped("Update watermark", |s| {
        if let Some(old) = existing {
            s.execute("edit.delete", &json!({"ids": [old]}))?;
        }

        // 用裁剪 Frame 承载全部水印文本，天然裁剪至截图选区边界内。
        let frame_res = s.execute(
            "frame.create",
            &json!({
                "parent": page,
                "name": WATERMARK_GROUP_NAME,
                "x": crop[0],
                "y": crop[1],
                "width": crop[2],
                "height": crop[3],
                "props": {
                    "fills": [],
                    "strokes": [],
                    "clip": true
                },
                "select": false
            }),
        )?;
        let frame_id: NodeId = serde_json::from_value(frame_res["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;

        match cfg.position {
            WatermarkPosition::Tile => {
                // 斜向 -30° 平铺网格；限制最大节点数避免极端小间距在 4K 下产生上万节点卡顿。
                let spacing_px = (cfg.spacing as f64) * 3.0;
                let step_x = (est_w + spacing_px + 36.0).max(56.0);
                let step_y = (est_h + spacing_px * 0.85 + 32.0).max(48.0);
                let cols = ((crop[2] + step_x * 2.0) / step_x).ceil() as i32;
                let rows = ((crop[3] + step_y * 2.0) / step_y).ceil() as i32;
                let max_nodes = 140usize;
                let mut count = 0usize;
                let props = make_text_props(-28.0);
                'tile: for r in -1..=rows {
                    let row_offset = if r.rem_euclid(2) == 1 {
                        step_x * 0.5
                    } else {
                        0.0
                    };
                    let ly = r as f64 * step_y;
                    for c in -1..=cols {
                        if count >= max_nodes {
                            break 'tile;
                        }
                        let lx = c as f64 * step_x + row_offset - step_x * 0.25;
                        s.execute(
                            "text.create",
                            &json!({
                                "parent": frame_id,
                                "name": "WatermarkTile",
                                "text": rendered_text,
                                "x": lx,
                                "y": ly,
                                "props": props,
                                "select": false
                            }),
                        )?;
                        count += 1;
                    }
                }
            }
            pos => {
                let margin = (font_size * 0.85).clamp(12.0, 32.0);
                let (lx, ly) = match pos {
                    WatermarkPosition::TopLeft => (margin, margin),
                    WatermarkPosition::TopCenter => (((crop[2] - est_w) * 0.5).max(margin), margin),
                    WatermarkPosition::TopRight => ((crop[2] - est_w - margin).max(margin), margin),
                    WatermarkPosition::Center => (
                        ((crop[2] - est_w) * 0.5).max(margin),
                        ((crop[3] - est_h) * 0.5).max(margin),
                    ),
                    WatermarkPosition::BottomLeft => {
                        (margin, (crop[3] - est_h - margin).max(margin))
                    }
                    WatermarkPosition::BottomCenter => (
                        ((crop[2] - est_w) * 0.5).max(margin),
                        (crop[3] - est_h - margin).max(margin),
                    ),
                    WatermarkPosition::BottomRight => (
                        (crop[2] - est_w - margin).max(margin),
                        (crop[3] - est_h - margin).max(margin),
                    ),
                    WatermarkPosition::Tile => (margin, margin),
                };
                s.execute(
                    "text.create",
                    &json!({
                        "parent": frame_id,
                        "name": "WatermarkText",
                        "text": rendered_text,
                        "x": lx,
                        "y": ly,
                        "props": make_text_props(0.0),
                        "select": false
                    }),
                )?;
            }
        }

        let encoded = serde_json::to_string(&cfg)
            .map_err(|e| EngineError::Other(format!("序列化水印配置失败：{e}")))?;
        s.doc_mut()?
            .get_mut(frame_id)?
            .plugin_data
            .insert(WATERMARK_PLUGIN_KEY.into(), encoded);

        let keep_sel: Vec<NodeId> = previous_selection
            .iter()
            .copied()
            .filter(|&id| Some(id) != existing)
            .collect();
        s.set_selection(keep_sel);
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// 清除当前截图上的水印图层（支持 Ctrl+Z 撤销恢复）。
pub fn clear_watermark(s: &mut Session) -> Result<(), String> {
    let page = s.page().map_err(|e| e.to_string())?;
    let existing = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        find_watermark_root(doc, page).map(|(id, _)| id)
    };
    let Some(root_id) = existing else {
        return Ok(());
    };
    let previous_selection = s.selection();
    s.grouped("Clear watermark", |s| {
        s.execute("edit.delete", &json!({"ids": [root_id]}))?;
        let keep_sel: Vec<NodeId> = previous_selection
            .iter()
            .copied()
            .filter(|&id| id != root_id)
            .collect();
        s.set_selection(keep_sel);
        Ok(())
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_multi_hole_edit_delete_and_undo_lifecycle() {
        let mut s = Session::new();
        let page = s.page().unwrap();

        let h1 = add_spotlight_hole(
            &mut s,
            &json!({
                "crop": [0.0, 0.0, 800.0, 600.0],
                "shape": "rect",
                "x": 100.0,
                "y": 100.0,
                "width": 160.0,
                "height": 90.0,
                "cornerRadius": 12.0,
                "opacity": 70,
                "strokeEnabled": true,
                "strokeWidth": 4.0,
                "strokeColor": "#EF4444"
            }),
        )
        .unwrap();
        let h2 = add_spotlight_hole(
            &mut s,
            &json!({
                "crop": [0.0, 0.0, 800.0, 600.0],
                "shape": "ellipse",
                "x": 200.0,
                "y": 130.0,
                "width": 140.0,
                "height": 140.0
            }),
        )
        .unwrap();

        let (_, meta) = find_spotlight_root(s.doc().unwrap(), page).unwrap();
        assert_eq!(meta.holes.len(), 2);
        assert_eq!(meta.opacity, 70);
        assert!(meta.stroke_enabled);

        update_spotlight_style(&mut s, &json!({"opacity": 45, "strokeWidth": 6.0})).unwrap();
        let (_, meta2) = find_spotlight_root(s.doc().unwrap(), page).unwrap();
        assert_eq!(meta2.opacity, 45);
        assert!((meta2.stroke_width - 6.0).abs() < 1e-4);

        update_spotlight_hole(&mut s, &json!({"holeId": h1, "x": 120.0, "cornerRadius": 20.0}))
            .unwrap();
        let (_, meta3) = find_spotlight_root(s.doc().unwrap(), page).unwrap();
        assert!((meta3.holes[0].x - 120.0).abs() < 1e-4);
        assert!((meta3.holes[0].corner_radius - 20.0).abs() < 1e-4);

        delete_spotlight_hole(&mut s, &json!({"holeId": h1})).unwrap();
        assert_eq!(
            find_spotlight_root(s.doc().unwrap(), page)
                .unwrap()
                .1
                .holes
                .len(),
            1
        );

        // 删除最后一个孔洞后，整个暗色遮罩组应自动移除
        delete_spotlight_hole(&mut s, &json!({"holeId": h2})).unwrap();
        assert!(find_spotlight_root(s.doc().unwrap(), page).is_none());

        // 撤销应恢复最后一个孔洞与遮罩
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(
            find_spotlight_root(s.doc().unwrap(), page)
                .unwrap()
                .1
                .holes
                .len(),
            1
        );
    }

    #[test]
    fn watermark_tile_fixed_positions_and_clear_undo() {
        let mut s = Session::new();
        let page = s.page().unwrap();

        set_watermark(
            &mut s,
            &json!({
                "crop": [0.0, 0.0, 600.0, 400.0],
                "text": "内部草稿 $yyyy-MM-dd$",
                "position": "tile",
                "opacity": 35,
                "fontSize": 18,
                "spacing": 25,
                "color": "#FFFFFF",
                "strokeEnabled": true,
                "fontFamily": "Microsoft YaHei UI"
            }),
        )
        .unwrap();

        let (root_id, cfg) = find_watermark_root(s.doc().unwrap(), page).unwrap();
        assert_eq!(cfg.position, WatermarkPosition::Tile);
        assert!(s.doc().unwrap().node(root_id).unwrap().children.len() > 2);

        set_watermark(
            &mut s,
            &json!({
                "crop": [0.0, 0.0, 600.0, 400.0],
                "text": "右下角说明",
                "position": "bottom_right",
                "opacity": 60,
                "fontSize": 16,
                "color": "#111827",
                "strokeEnabled": false
            }),
        )
        .unwrap();
        let (root_id2, cfg2) = find_watermark_root(s.doc().unwrap(), page).unwrap();
        assert_eq!(cfg2.position, WatermarkPosition::BottomRight);
        assert_eq!(s.doc().unwrap().node(root_id2).unwrap().children.len(), 1);

        clear_watermark(&mut s).unwrap();
        assert!(find_watermark_root(s.doc().unwrap(), page).is_none());

        s.execute("edit.undo", &json!({})).unwrap();
        assert!(find_watermark_root(s.doc().unwrap(), page).is_some());
    }

    #[test]
    fn auto_contrast_stroke_picks_dark_for_light_text_and_light_for_dark_text() {
        assert_eq!(auto_contrast_stroke_hex("#FFFFFF"), "#0F172A");
        assert_eq!(auto_contrast_stroke_hex("#111827"), "#FFFFFF");
    }
}
