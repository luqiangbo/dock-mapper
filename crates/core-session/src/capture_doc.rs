use crate::protocol::CaptureBgraSource;
use figcraft_doc::{
    Document, NodeId, NodeKind, VectorNetwork,
    color::{ImageScaleMode, Paint},
    geom::{Affine, Point},
};
use figcraft_engine::{EngineError, Session};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DEFAULT_ANNOTATION_COLOR: &str = "#EF4444";
pub const DEFAULT_LINE_STROKE_WIDTH: f64 = 2.0;
pub const ARROW_PLUGIN_KEY: &str = "dockmapper.arrow.v1";
pub const LINE_PLUGIN_KEY: &str = "dockmapper.line.v1";
const MOSAIC_PLUGIN_KEY: &str = "dockmapper.mosaic.v1";
const MOSAIC_LAYER_PREFIX: &str = "CaptureMosaic";
const GLASS_BACKDROP_NAME: &str = "AnnotationGlassBackdrop";

/// 参数化直线的本地端点元数据，写入 `node.plugin_data`，支持选中后双端点编辑且保持线宽恒定。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ParametricLineMeta {
    pub start_local: [f32; 2],
    pub end_local: [f32; 2],
    pub stroke_width: f32,
    pub ref_width: f64,
    pub ref_height: f64,
    #[serde(default)]
    pub bend: f32,
    #[serde(default = "middle")]
    pub bend_at: f32,
}

pub fn is_parametric_line(node: &figcraft_doc::Node) -> Option<ParametricLineMeta> {
    let raw = node.plugin_data.get(LINE_PLUGIN_KEY)?;
    serde_json::from_str(raw).ok()
}

/// 参数化流线型燕尾箭头的本地几何元数据，写入 `node.plugin_data`，
/// 使工作台在修改箭头粗细时能按中轴线原地重生成箭头多边形且头部随粗细等比缩放。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ParametricArrowMeta {
    pub start_local: [f32; 2],
    pub end_local: [f32; 2],
    pub stroke_width: f32,
    pub ref_width: f64,
    pub ref_height: f64,
    #[serde(default)]
    pub bend: f32,
    #[serde(default = "middle")]
    pub bend_at: f32,
}

/// 读取节点的参数化箭头元数据（兼容截图转入与工作台直接绘制的流线型箭头）。
pub fn is_parametric_arrow(node: &figcraft_doc::Node) -> Option<ParametricArrowMeta> {
    let raw = node.plugin_data.get(ARROW_PLUGIN_KEY)?;
    serde_json::from_str(raw).ok()
}

fn middle() -> f32 {
    0.5
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bend {
    pub offset: f32,
    pub at: f32,
}
impl Default for Bend {
    fn default() -> Self {
        Self {
            offset: 0.0,
            at: middle(),
        }
    }
}
impl Bend {
    // Two parabolic arcs meet with a common tangent at the movable handle.
    fn displacement(self, t: f32) -> f32 {
        let at = self.at.clamp(0.1, 0.9);
        let u = (t - at) / if t < at { at } else { 1.0 - at };
        self.offset * (1.0 - u * u)
    }
}

pub fn node_bend(doc: &Document, id: NodeId) -> Option<Bend> {
    let node = doc.node(id)?;
    is_parametric_arrow(node)
        .map(|m| Bend {
            offset: m.bend,
            at: m.bend_at,
        })
        .or_else(|| {
            is_parametric_line(node).map(|m| Bend {
                offset: m.bend,
                at: m.bend_at,
            })
        })
}

// Signed midpoint displacement as a fraction of chord length.
pub fn curve_point(a: [f32; 2], b: [f32; 2], bend: Bend, t: f32) -> [f32; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let k = bend.displacement(t);
    [a[0] + dx * t - dy * k, a[1] + dy * t + dx * k]
}

pub fn curve_samples(a: [f32; 2], b: [f32; 2], bend: Bend) -> impl Iterator<Item = [f32; 2]> {
    let steps = if bend.offset == 0.0 { 1 } else { 64 };
    (0..=steps).map(move |i| curve_point(a, b, bend, i as f32 / steps as f32))
}

/// 由端点与线宽构建局部坐标系 `[0..w, 0..h]` 内的流线型燕尾箭头 `VectorNetwork`、外接框原点偏移与元数据。
pub fn build_arrow_geometry_local(
    start: [f32; 2],
    end: [f32; 2],
    stroke_width: f32,
    bend: Bend,
) -> Option<(VectorNetwork, [f64; 2], [f64; 2], ParametricArrowMeta)> {
    let sw = stroke_width.clamp(1.0, 32.0);
    let outline = compute_arrow_polygon(start, end, sw)?;
    let mut poly = Vec::new();
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    for (i, pair) in outline.windows(2).enumerate() {
        let steps = if bend.offset != 0.0 && matches!(i, 0 | 5) {
            64
        } else {
            1
        };
        for j in 0..steps {
            let u = j as f32 / steps as f32;
            poly.push(curve_point(pair[0], pair[1], Bend::default(), u));
        }
    }
    poly.push(outline[6]);
    if bend.offset != 0.0 {
        for pt in &mut poly {
            let t = ((pt[0] - start[0]) * dx + (pt[1] - start[1]) * dy) / (dx * dx + dy * dy);
            let k = bend.displacement(t);
            pt[0] -= dy * k;
            pt[1] += dx * k;
        }
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for pt in &poly {
        let x = pt[0] as f64;
        let y = pt[1] as f64;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let w = (max_x - min_x).max(1e-3);
    let h = (max_y - min_y).max(1e-3);
    let local_pts: Vec<Point> = poly
        .iter()
        .map(|pt| Point::new(pt[0] as f64 - min_x, pt[1] as f64 - min_y))
        .collect();
    let network = VectorNetwork::from_points(&local_pts, true);
    let meta = ParametricArrowMeta {
        bend: bend.offset,
        bend_at: bend.at,
        start_local: [start[0] - min_x as f32, start[1] - min_y as f32],
        end_local: [end[0] - min_x as f32, end[1] - min_y as f32],
        stroke_width: sw,
        ref_width: w,
        ref_height: h,
    };
    Some((network, [min_x, min_y], [w, h], meta))
}

/// 原地更新参数化箭头的粗细：按当前缩放比例恢复起止端点并重新生成流线型燕尾几何体，
/// 同时平移 `transform` 保持箭头中轴线起止点在世界坐标中纹丝不动。
pub fn update_parametric_arrow_stroke_weight(
    node: &mut figcraft_doc::Node,
    new_weight: f64,
) -> bool {
    let Some(meta) = is_parametric_arrow(node) else {
        return false;
    };
    let sw = (new_weight as f32).clamp(1.0, 32.0);
    let sx = if meta.ref_width > 1e-3 {
        (node.width / meta.ref_width) as f32
    } else {
        1.0
    };
    let sy = if meta.ref_height > 1e-3 {
        (node.height / meta.ref_height) as f32
    } else {
        1.0
    };
    let start_scaled = [meta.start_local[0] * sx, meta.start_local[1] * sy];
    let end_scaled = [meta.end_local[0] * sx, meta.end_local[1] * sy];
    let Some((network, [dx, dy], [new_w, new_h], next_meta)) = build_arrow_geometry_local(
        start_scaled,
        end_scaled,
        sw,
        Bend {
            offset: meta.bend,
            at: meta.bend_at,
        },
    ) else {
        return false;
    };
    node.kind = NodeKind::Vector {
        network: network.into(),
    };
    node.width = new_w;
    node.height = new_h;
    node.transform = node.transform * Affine::translate((dx, dy));
    node.stroke.weight = sw as f64;
    if let Ok(encoded) = serde_json::to_string(&next_meta) {
        node.plugin_data.insert(ARROW_PLUGIN_KEY.into(), encoded);
    }
    true
}

/// 在当前页创建参数化流线型燕尾箭头（截图与工作台共用，保证视觉一致且粗细/颜色均可在工作台实时调节）。
pub fn create_streamlined_arrow_node(
    s: &mut Session,
    start: [f32; 2],
    end: [f32; 2],
    color: &str,
    stroke_width: f64,
    name: &str,
    select: bool,
) -> Result<NodeId, String> {
    let sw = stroke_width.clamp(1.0, 32.0);
    let path = build_arrow_svg_path(start, end, sw as f32).ok_or("箭头过短")?;
    let (_, [min_x, min_y], _, mut meta) =
        build_arrow_geometry_local(start, end, sw as f32, Bend::default())
            .ok_or("箭头几何构造失败")?;
    let page = s.page().map_err(|e| e.to_string())?;
    let mut created_id = None;
    s.grouped("Create arrow", |s| {
        let made = s.execute(
            "vector.create",
            &json!({
                "name": name,
                "parent": page,
                "path": path,
                "closed": true,
                "x": 0.0,
                "y": 0.0,
                "props": {
                    "fill": color,
                    "strokes": []
                },
                "select": select
            }),
        )?;
        let id: NodeId = serde_json::from_value(made["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        let doc = s.doc_mut()?;
        let node = doc.get_mut(id)?;
        let [_, _, _, _, tx, ty] = node.transform.as_coeffs();
        // 与 vector.create 的外接框偏移对齐，保证后续调整粗细时世界坐标不漂移
        let ox = if (tx - min_x).abs() < 1.0 { tx } else { min_x };
        let oy = if (ty - min_y).abs() < 1.0 { ty } else { min_y };
        meta.start_local = [start[0] - ox as f32, start[1] - oy as f32];
        meta.end_local = [end[0] - ox as f32, end[1] - oy as f32];
        meta.ref_width = node.width.max(1e-3);
        meta.ref_height = node.height.max(1e-3);
        node.stroke.weight = sw;
        if let Ok(encoded) = serde_json::to_string(&meta) {
            node.plugin_data.insert(ARROW_PLUGIN_KEY.into(), encoded);
        }
        created_id = Some(id);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    created_id.ok_or_else(|| "创建箭头失败".into())
}

/// 判断是否为截图马赛克/模糊层（始终固定置于底图之上、全部矢量标注之下）。
pub fn is_capture_mosaic_node(node: &figcraft_doc::Node) -> bool {
    node.name.starts_with(MOSAIC_LAYER_PREFIX) || node.name.starts_with("BlurMask")
}

/// 计算马赛克/模糊层在当前页面中的插入索引：
/// 严格保证顺序为 `[底层截屏原图] -> [全部马赛克/模糊层] -> [全部矢量标注]`。
pub fn mosaic_insert_index(doc: &Document, page: NodeId) -> usize {
    mosaic_insert_index_scoped(doc, page, false)
}

/// 分层截图模式（`layered_capture == true`）下底图常驻 GPU 尚未写入 `figcraft-doc`：
/// 此时马赛克层固定置于 `0..mosaic_count`（全部矢量标注下方），待底图延迟注入索引 0 后仍保持严格 Z-Order。
pub fn mosaic_insert_index_scoped(doc: &Document, page: NodeId, layered_capture: bool) -> usize {
    let Some(page_node) = doc.node(page) else {
        return 0;
    };
    let children = &page_node.children;
    let screenshot_idx = children
        .iter()
        .position(|&id| {
            doc.node(id)
                .is_some_and(|n| matches!(n.kind, NodeKind::Frame) && n.name == "Screenshot")
        })
        .or_else(|| {
            children.iter().position(|&id| {
                doc.node(id).is_some_and(|n| {
                    matches!(n.kind, NodeKind::Frame) && text_annotation_meta(n).is_none()
                })
            })
        });

    let mut idx = match screenshot_idx {
        Some(base_idx) => base_idx + 1,
        None if layered_capture => 0,
        // 非截图文档（如 Studio 画板无底图 Frame）时置于顶层，确保模糊层能覆盖下方图形。
        None => return children.len(),
    };

    while idx < children.len() {
        if doc
            .node(children[idx])
            .is_some_and(|n| is_capture_mosaic_node(n) || n.name == GLASS_BACKDROP_NAME)
        {
            idx += 1;
        } else {
            break;
        }
    }
    idx
}

/// 对手绘指针轨迹执行点距抽稀，消除抖动噪点，同时始终保留首尾端点。
pub fn smooth_freehand_points(raw: &[[f32; 2]], min_dist: f32) -> Vec<[f32; 2]> {
    if raw.len() <= 2 {
        return raw.to_vec();
    }
    let min_sq = (min_dist.max(0.5)) * (min_dist.max(0.5));
    let mut out = Vec::with_capacity(raw.len());
    out.push(raw[0]);
    for &pt in &raw[1..raw.len() - 1] {
        let last = *out.last().unwrap();
        let dx = pt[0] - last[0];
        let dy = pt[1] - last[1];
        if dx * dx + dy * dy >= min_sq {
            out.push(pt);
        }
    }
    let end = *raw.last().unwrap();
    let last = *out.last().unwrap();
    if (end[0] - last[0]).hypot(end[1] - last[1]) > 0.25 || out.len() == 1 {
        out.push(end);
    }
    out
}

/// 将抽稀后的手绘轨迹转为中点二次贝塞尔 SVG 路径（自然顺滑，无生硬折角）。
pub fn build_smooth_svg_path(points: &[[f32; 2]]) -> Option<String> {
    if points.len() < 2 {
        return None;
    }
    use std::fmt::Write as _;
    let mut d = String::with_capacity(points.len() * 24);
    let _ = write!(&mut d, "M {:.2} {:.2}", points[0][0], points[0][1]);
    if points.len() == 2 {
        let _ = write!(&mut d, " L {:.2} {:.2}", points[1][0], points[1][1]);
        return Some(d);
    }
    for i in 1..points.len() - 1 {
        let mid_x = (points[i][0] + points[i + 1][0]) * 0.5;
        let mid_y = (points[i][1] + points[i + 1][1]) * 0.5;
        let _ = write!(
            &mut d,
            " Q {:.2} {:.2} {:.2} {:.2}",
            points[i][0], points[i][1], mid_x, mid_y
        );
    }
    let last = points[points.len() - 1];
    let _ = write!(&mut d, " L {:.2} {:.2}", last[0], last[1]);
    Some(d)
}

/// 按住 `Shift` 时将直线/箭头终点吸附至最近的 45° 整数倍角度（0° / 45° / 90° / 135° / 180°…）。
pub fn snap_endpoint_angle(start: [f32; 2], end: [f32; 2], shift: bool) -> [f32; 2] {
    if !shift {
        return end;
    }
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 1e-4 {
        return end;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    [
        start[0] + len * snapped.cos(),
        start[1] + len * snapped.sin(),
    ]
}

/// 构造流线型实心燕尾箭头轮廓多边形（7 顶点闭合，预览与落盘共享完全一致的几何形态）：
/// 细窄尾部柔和渐变到箭头颈部，双翼略微内凹收口，衔接处无突兀方角。
pub fn compute_arrow_polygon(
    start: [f32; 2],
    end: [f32; 2],
    stroke_width: f32,
) -> Option<[[f32; 2]; 7]> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 2.0 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let sw = stroke_width.clamp(1.0, 24.0);
    let head_len = (sw * 4.2 + 4.0).clamp(13.0, 34.0).min(len * 0.48);
    let wing_half = head_len * 0.44;
    let notch_len = head_len * 0.78;
    let tail_half = (sw * 0.36).clamp(0.9, 6.0);
    let neck_half = (sw * 0.58).clamp(1.4, 9.0).min(wing_half * 0.52);

    let notch_x = end[0] - ux * notch_len;
    let notch_y = end[1] - uy * notch_len;
    let wing_base_x = end[0] - ux * head_len;
    let wing_base_y = end[1] - uy * head_len;

    Some([
        [start[0] + px * tail_half, start[1] + py * tail_half],
        [notch_x + px * neck_half, notch_y + py * neck_half],
        [wing_base_x + px * wing_half, wing_base_y + py * wing_half],
        end,
        [wing_base_x - px * wing_half, wing_base_y - py * wing_half],
        [notch_x - px * neck_half, notch_y - py * neck_half],
        [start[0] - px * tail_half, start[1] - py * tail_half],
    ])
}

/// 将实心流线型燕尾箭头轮廓转为闭合 SVG 路径。
pub fn build_arrow_svg_path(start: [f32; 2], end: [f32; 2], stroke_width: f32) -> Option<String> {
    let pts = compute_arrow_polygon(start, end, stroke_width)?;
    Some(format!(
        "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z",
        pts[0][0],
        pts[0][1],
        pts[1][0],
        pts[1][1],
        pts[2][0],
        pts[2][1],
        pts[3][0],
        pts[3][1],
        pts[4][0],
        pts[4][1],
        pts[5][0],
        pts[5][1],
        pts[6][0],
        pts[6][1],
    ))
}

/// 在当前页顶层添加矩形或椭圆标注（永远位于马赛克层之上）。
pub fn add_shape_annotation(s: &mut Session, p: &Value, is_ellipse: bool) -> Result<(), String> {
    let x = p["x"].as_f64().ok_or("缺少 x")?;
    let y = p["y"].as_f64().ok_or("缺少 y")?;
    let width = p["width"].as_f64().ok_or("缺少 width")?;
    let height = p["height"].as_f64().ok_or("缺少 height")?;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.5
        || height <= 0.5
    {
        return Err("标注尺寸无效".into());
    }
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let stroke_width = p["strokeWidth"]
        .as_f64()
        .unwrap_or(DEFAULT_LINE_STROKE_WIDTH)
        .clamp(1.0, 32.0);
    let filled = p["filled"].as_bool().unwrap_or(false);
    let corner_radius = p["cornerRadius"].as_f64().unwrap_or(4.0).clamp(0.0, 64.0);
    let page = s.page().map_err(|e| e.to_string())?;

    let mut props = if filled {
        json!({
            "fill": color,
            "strokes": []
        })
    } else {
        json!({
            "fills": [],
            "stroke": color,
            "strokeWeight": stroke_width,
            "strokeJoin": "round"
        })
    };
    if !is_ellipse {
        if let Some(obj) = props.as_object_mut() {
            obj.insert("cornerRadius".into(), json!(corner_radius));
        }
    }

    let cmd = if is_ellipse {
        "shape.ellipse"
    } else {
        "shape.rectangle"
    };
    let name = if is_ellipse {
        "EllipseAnnotation"
    } else {
        "RectAnnotation"
    };
    s.execute(
        cmd,
        &json!({
            "name": name,
            "parent": page,
            "x": x,
            "y": y,
            "width": width,
            "height": height,
            "props": props,
            "select": false
        }),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 在当前页顶层添加独立直线/线段标注（圆角端帽）。
pub fn add_line_annotation(s: &mut Session, p: &Value) -> Result<(), String> {
    let start_arr = p["start"].as_array().ok_or("缺少 start")?;
    let end_arr = p["end"].as_array().ok_or("缺少 end")?;
    if start_arr.len() != 2 || end_arr.len() != 2 {
        return Err("直线端点坐标无效".into());
    }
    let start = [
        start_arr[0].as_f64().ok_or("start.x 无效")? as f32,
        start_arr[1].as_f64().ok_or("start.y 无效")? as f32,
    ];
    let end = [
        end_arr[0].as_f64().ok_or("end.x 无效")? as f32,
        end_arr[1].as_f64().ok_or("end.y 无效")? as f32,
    ];
    let len = (end[0] - start[0]).hypot(end[1] - start[1]);
    if !len.is_finite() || len < 1.5 {
        return Err("直线过短".into());
    }
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let stroke_width = p["strokeWidth"]
        .as_f64()
        .unwrap_or(DEFAULT_LINE_STROKE_WIDTH)
        .clamp(1.0, 32.0);
    let path = format!(
        "M {:.2} {:.2} L {:.2} {:.2}",
        start[0], start[1], end[0], end[1]
    );
    let page = s.page().map_err(|e| e.to_string())?;

    s.grouped("Create line", |s| {
        let made = s.execute(
            "vector.create",
            &json!({
                "name": "LineAnnotation",
                "parent": page,
                "path": path,
                "closed": false,
                "x": 0.0,
                "y": 0.0,
                "props": {
                    "fills": [],
                    "stroke": color,
                    "strokeWeight": stroke_width,
                    "strokeCap": "round",
                    "strokeJoin": "round"
                },
                "select": false
            }),
        )?;
        let id: NodeId = serde_json::from_value(made["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        let doc = s.doc_mut()?;
        let node = doc.get_mut(id)?;
        let [_, _, _, _, tx, ty] = node.transform.as_coeffs();
        let meta = ParametricLineMeta {
            bend: 0.0,
            bend_at: middle(),
            start_local: [start[0] - tx as f32, start[1] - ty as f32],
            end_local: [end[0] - tx as f32, end[1] - ty as f32],
            stroke_width: stroke_width as f32,
            ref_width: node.width.max(1e-3),
            ref_height: node.height.max(1e-3),
        };
        if let Ok(encoded) = serde_json::to_string(&meta) {
            node.plugin_data.insert(LINE_PLUGIN_KEY.into(), encoded);
        }
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// 读取参数化箭头或直线在文档世界坐标系下的 `(start, end, stroke_width, is_arrow)`。
pub fn parametric_endpoints_world(
    doc: &Document,
    id: NodeId,
) -> Option<([f32; 2], [f32; 2], f32, bool)> {
    let node = doc.node(id)?;
    let world_xf = doc.world_transform(id);
    if let Some(meta) = is_parametric_arrow(node) {
        let sx = if meta.ref_width > 1e-3 {
            node.width / meta.ref_width
        } else {
            1.0
        };
        let sy = if meta.ref_height > 1e-3 {
            node.height / meta.ref_height
        } else {
            1.0
        };
        let p0 = world_xf
            * Point::new(
                meta.start_local[0] as f64 * sx,
                meta.start_local[1] as f64 * sy,
            );
        let p1 =
            world_xf * Point::new(meta.end_local[0] as f64 * sx, meta.end_local[1] as f64 * sy);
        return Some((
            [p0.x as f32, p0.y as f32],
            [p1.x as f32, p1.y as f32],
            meta.stroke_width,
            true,
        ));
    }
    if let Some(meta) = is_parametric_line(node) {
        let sx = if meta.ref_width > 1e-3 {
            node.width / meta.ref_width
        } else {
            1.0
        };
        let sy = if meta.ref_height > 1e-3 {
            node.height / meta.ref_height
        } else {
            1.0
        };
        let p0 = world_xf
            * Point::new(
                meta.start_local[0] as f64 * sx,
                meta.start_local[1] as f64 * sy,
            );
        let p1 =
            world_xf * Point::new(meta.end_local[0] as f64 * sx, meta.end_local[1] as f64 * sy);
        return Some((
            [p0.x as f32, p0.y as f32],
            [p1.x as f32, p1.y as f32],
            meta.stroke_width,
            false,
        ));
    }
    if matches!(node.kind, NodeKind::Line) {
        let p0 = world_xf * Point::new(0.0, 0.0);
        let p1 = world_xf * Point::new(node.width, 0.0);
        return Some((
            [p0.x as f32, p0.y as f32],
            [p1.x as f32, p1.y as f32],
            node.stroke.weight.clamp(1.0, 32.0) as f32,
            false,
        ));
    }
    None
}

/// 按新世界坐标起止端点原地重建参数化箭头或直线，严格保持原始 `stroke_width` 不变，绝不拉宽拉扁。
pub fn apply_parametric_endpoints_world(
    doc: &mut Document,
    id: NodeId,
    start_world: [f32; 2],
    end_world: [f32; 2],
    bend: Bend,
) -> bool {
    let len = (end_world[0] - start_world[0]).hypot(end_world[1] - start_world[1]);
    if !len.is_finite() || len < 2.0 {
        return false;
    }
    let Some(node) = doc.node(id) else {
        return false;
    };
    // 关键修复：将世界坐标起止点先转换到父容器局部坐标系（逆父级世界变换），
    // 防止位于 Frame / Group 内的线段与箭头在移动或编辑端点时重复叠加父级偏移导致漂移。
    let parent_inv = node
        .parent
        .map(|pid| doc.world_transform(pid).inverse())
        .unwrap_or(Affine::IDENTITY);
    let p0_in_parent = parent_inv * Point::new(start_world[0] as f64, start_world[1] as f64);
    let p1_in_parent = parent_inv * Point::new(end_world[0] as f64, end_world[1] as f64);
    let start_p = [p0_in_parent.x as f32, p0_in_parent.y as f32];
    let end_p = [p1_in_parent.x as f32, p1_in_parent.y as f32];
    let len_p = (end_p[0] - start_p[0]).hypot(end_p[1] - start_p[1]);
    if !len_p.is_finite() || len_p < 2.0 {
        return false;
    }

    let arrow_sw = is_parametric_arrow(node).map(|m| m.stroke_width);
    let line_sw = is_parametric_line(node).map(|m| m.stroke_width);
    let is_plain_line = matches!(node.kind, NodeKind::Line);

    if let Some(sw) = arrow_sw {
        let Some((network, [min_x, min_y], [w, h], next_meta)) =
            build_arrow_geometry_local(start_p, end_p, sw, bend)
        else {
            return false;
        };
        if let Some(node_mut) = doc.node_mut(id) {
            node_mut.kind = NodeKind::Vector {
                network: network.into(),
            };
            node_mut.width = w;
            node_mut.height = h;
            node_mut.transform = Affine::translate((min_x, min_y));
            node_mut.stroke.weight = sw as f64;
            if let Ok(encoded) = serde_json::to_string(&next_meta) {
                node_mut
                    .plugin_data
                    .insert(ARROW_PLUGIN_KEY.into(), encoded);
            }
            return true;
        }
        return false;
    }

    if let Some(sw) = line_sw {
        let points: Vec<_> = curve_samples(start_p, end_p, bend).collect();
        let limits = |axis: usize| {
            points
                .iter()
                .map(|p| p[axis] as f64)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), n| {
                    (lo.min(n), hi.max(n))
                })
        };
        let (min_x, max_x) = limits(0);
        let (min_y, max_y) = limits(1);
        let w = (max_x - min_x).max(1e-3);
        let h = (max_y - min_y).max(1e-3);
        let s_loc = [start_p[0] - min_x as f32, start_p[1] - min_y as f32];
        let e_loc = [end_p[0] - min_x as f32, end_p[1] - min_y as f32];
        let local: Vec<_> = points
            .iter()
            .map(|p| Point::new(p[0] as f64 - min_x, p[1] as f64 - min_y))
            .collect();
        let network = VectorNetwork::from_points(&local, false);
        let next_meta = ParametricLineMeta {
            bend: bend.offset,
            bend_at: bend.at,
            start_local: s_loc,
            end_local: e_loc,
            stroke_width: sw,
            ref_width: w,
            ref_height: h,
        };
        if let Some(node_mut) = doc.node_mut(id) {
            node_mut.kind = NodeKind::Vector {
                network: network.into(),
            };
            node_mut.width = w;
            node_mut.height = h;
            node_mut.transform = Affine::translate((min_x, min_y));
            node_mut.stroke.weight = sw as f64;
            if let Ok(encoded) = serde_json::to_string(&next_meta) {
                node_mut.plugin_data.insert(LINE_PLUGIN_KEY.into(), encoded);
            }
            return true;
        }
        return false;
    }

    if is_plain_line {
        let angle = ((end_p[1] - start_p[1]) as f64).atan2((end_p[0] - start_p[0]) as f64);
        if let Some(node_mut) = doc.node_mut(id) {
            let sw = node_mut.stroke.weight;
            node_mut.width = len_p as f64;
            node_mut.height = 0.0;
            node_mut.transform =
                Affine::translate((start_p[0] as f64, start_p[1] as f64)) * Affine::rotate(angle);
            node_mut.stroke.weight = sw;
            return true;
        }
    }
    false
}

/// 防止矩形/椭圆拉伸时因非等比缩放导致边框变粗或圆角异常变化：
/// 若变换矩阵携带缩放分量则吸收到 `width`/`height`，并严格还原原始 `stroke_weight` 与 `corner_radius`。
pub fn preserve_shape_stroke_and_radius(
    node: &mut figcraft_doc::Node,
    orig_stroke_weight: f64,
    orig_corner_radii: Option<[f64; 4]>,
) {
    let [a, b, c, d, tx, ty] = node.transform.as_coeffs();
    let sx = a.hypot(b);
    let sy = c.hypot(d);
    if (sx - 1.0).abs() > 1e-3 || (sy - 1.0).abs() > 1e-3 {
        if sx > 1e-4 && sy > 1e-4 {
            let new_w = (node.width * sx).abs().max(2.0);
            let new_h = (node.height * sy).abs().max(2.0);
            let cos_a = a / sx;
            let sin_a = b / sx;
            node.width = new_w;
            node.height = new_h;
            node.transform = Affine::new([cos_a, sin_a, -sin_a, cos_a, tx, ty]);
        }
    }
    if node.width < 2.0 {
        node.width = node.width.abs().max(2.0);
    }
    if node.height < 2.0 {
        node.height = node.height.abs().max(2.0);
    }
    node.stroke.weight = orig_stroke_weight;
    if let Some(radii) = orig_corner_radii {
        node.corners.radii = radii;
    }
}

/// 防止文字节点在反向越界拖动/缩放时出现负宽度、负高度或镜像翻转矩阵。
pub fn sanitize_text_node_transform(node: &mut figcraft_doc::Node) -> bool {
    if !matches!(node.kind, NodeKind::Text(_)) && text_annotation_meta(node).is_none() {
        return false;
    }
    let [a, b, c, d, tx, ty] = node.transform.as_coeffs();
    let det = a * d - b * c;
    let mirrored = det < 0.0 || (b.abs() < 1e-4 && c.abs() < 1e-4 && (a < 0.0 || d < 0.0));
    let neg_size = node.width < 12.0 || node.height < 12.0;
    if !mirrored && !neg_size {
        return false;
    }

    // 计算当前四个角点的世界坐标包围盒，归一化为正向无镜像的平移矩形
    let w = node.width;
    let h = node.height;
    let corners = [
        node.transform * Point::new(0.0, 0.0),
        node.transform * Point::new(w, 0.0),
        node.transform * Point::new(0.0, h),
        node.transform * Point::new(w, h),
    ];
    let min_x = corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let min_y = corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_x = corners
        .iter()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = corners
        .iter()
        .map(|p| p.y)
        .fold(f64::NEG_INFINITY, f64::max);

    node.width = (max_x - min_x).abs().max(16.0);
    node.height = (max_y - min_y).abs().max(16.0);
    node.transform = Affine::translate((
        if min_x.is_finite() { min_x } else { tx },
        if min_y.is_finite() { min_y } else { ty },
    ));
    true
}

/// 点到线段的欧氏距离。
pub fn point_to_segment_distance(pt: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;
    if len_sq < 1e-6 {
        return (pt[0] - a[0]).hypot(pt[1] - a[1]);
    }
    let t = (((pt[0] - a[0]) * abx + (pt[1] - a[1]) * aby) / len_sq).clamp(0.0, 1.0);
    let proj_x = a[0] + abx * t;
    let proj_y = a[1] + aby * t;
    (pt[0] - proj_x).hypot(pt[1] - proj_y)
}

fn segment_intersects_rect_expanded(
    a: [f32; 2],
    b: [f32; 2],
    r: figcraft_doc::geom::Rect,
    pad: f32,
) -> bool {
    let min_x = r.x0 as f32 - pad;
    let min_y = r.y0 as f32 - pad;
    let max_x = r.x1 as f32 + pad;
    let max_y = r.y1 as f32 + pad;
    // 快速包围盒拒绝
    if a[0].max(b[0]) < min_x
        || a[0].min(b[0]) > max_x
        || a[1].max(b[1]) < min_y
        || a[1].min(b[1]) > max_y
    {
        return false;
    }
    // 沿线段按步长采样，保证高速滑动也不漏检
    let len = (b[0] - a[0]).hypot(b[1] - a[1]);
    let steps = ((len / (pad.max(4.0) * 0.5)).ceil() as usize).clamp(1, 64);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = a[0] + (b[0] - a[0]) * t;
        let py = a[1] + (b[1] - a[1]) * t;
        if px >= min_x && px <= max_x && py >= min_y && py <= max_y {
            return true;
        }
    }
    false
}

/// 滑动橡皮擦轨迹碰撞检测：仅命中可擦除的标注图层（含自由画笔、直线、箭头、矩形、椭圆、文字、马赛克），
/// **严格跳过底层截屏原图 Frame**，绝不破坏底图。
pub fn find_annotations_hit_by_eraser(
    doc: &Document,
    page: NodeId,
    path: &[[f32; 2]],
    radius: f32,
) -> Vec<NodeId> {
    if path.is_empty() {
        return Vec::new();
    }
    let Some(page_node) = doc.node(page) else {
        return Vec::new();
    };
    let r = radius.clamp(2.0, 96.0);
    let segments: Vec<([f32; 2], [f32; 2])> = if path.len() == 1 {
        vec![(path[0], path[0])]
    } else {
        path.windows(2).map(|w| (w[0], w[1])).collect()
    };

    let mut hit = Vec::new();
    for &child_id in &page_node.children {
        let Some(node) = doc.node(child_id) else {
            continue;
        };
        // 严禁擦除底层截屏原图 Frame、聚光灯与水印容器
        if matches!(node.kind, NodeKind::Frame) && node.name == "Screenshot" {
            continue;
        }
        if crate::spotlight_watermark::is_spotlight_root(node).is_some()
            || crate::spotlight_watermark::is_watermark_root(node).is_some()
        {
            continue;
        }
        if matches!(node.kind, NodeKind::Frame)
            && !is_capture_mosaic_node(node)
            && text_annotation_meta(node).is_none()
        {
            continue;
        }

        let matched = if let Some((s_w, e_w, sw, _)) = parametric_endpoints_world(doc, child_id) {
            let threshold = r + sw * 0.5 + 3.0;
            segments.iter().any(|&(pa, pb)| {
                let len = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
                let steps = ((len / 6.0).ceil() as usize).clamp(1, 32);
                (0..=steps).any(|i| {
                    let t = i as f32 / steps as f32;
                    let sample = [pa[0] + (pb[0] - pa[0]) * t, pa[1] + (pb[1] - pa[1]) * t];
                    point_to_segment_distance(sample, s_w, e_w) <= threshold
                })
            })
        } else if let NodeKind::Vector { network } = &node.kind {
            let xf = doc.world_transform(child_id);
            let sw = node.stroke.weight.max(2.0) as f32;
            let threshold = r + sw * 0.5 + 3.0;
            let world_pts: Vec<[f32; 2]> = network
                .vertices
                .iter()
                .map(|v| {
                    let wp = xf * Point::new(v.x, v.y);
                    [wp.x as f32, wp.y as f32]
                })
                .collect();
            if world_pts.len() >= 2 {
                segments.iter().any(|&(pa, pb)| {
                    let len = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
                    let steps = ((len / 6.0).ceil() as usize).clamp(1, 32);
                    (0..=steps).any(|i| {
                        let t = i as f32 / steps as f32;
                        let sample = [pa[0] + (pb[0] - pa[0]) * t, pa[1] + (pb[1] - pa[1]) * t];
                        world_pts.windows(2).any(|seg| {
                            point_to_segment_distance(sample, seg[0], seg[1]) <= threshold
                        })
                    })
                })
            } else {
                doc.world_bounds(child_id).is_some_and(|b| {
                    segments
                        .iter()
                        .any(|&(pa, pb)| segment_intersects_rect_expanded(pa, pb, b, r))
                })
            }
        } else {
            doc.world_bounds(child_id).is_some_and(|b| {
                segments
                    .iter()
                    .any(|&(pa, pb)| segment_intersects_rect_expanded(pa, pb, b, r))
            })
        };

        if matched {
            hit.push(child_id);
        }
    }
    hit
}

/// 将一次橡皮擦滑动命中的全部标注节点合并为单步 Undo 记录删除。
pub fn delete_nodes_single_undo(s: &mut Session, ids: &[NodeId]) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let mut existing: Vec<NodeId> = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        ids.iter()
            .copied()
            .filter(|id| doc.node(*id).is_some())
            .collect()
    };
    if existing.is_empty() {
        return Ok(0);
    }
    let count = existing.len();
    let attached = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        let mut pending = existing.clone();
        let mut attached = Vec::new();
        while let Some(id) = pending.pop() {
            if let Some(node) = doc.node(id) {
                pending.extend(node.children.iter().copied());
                if let Some(tile_id) = text_annotation_meta(node)
                    .and_then(|meta| meta["backdropId"].as_u64())
                    .map(NodeId)
                {
                    if doc.node(tile_id).is_some() {
                        attached.push(tile_id);
                    }
                }
            }
        }
        attached
    };
    for id in attached {
        if !existing.contains(&id) {
            existing.push(id);
        }
    }
    s.execute("edit.delete", &json!({ "ids": existing }))
        .map_err(|e| e.to_string())?;
    Ok(count)
}

/// 在当前页顶层添加实心流线型燕尾矢量箭头标注（线身与箭头一体化无接缝，且附带参数化元数据支持工作台调粗细）。
pub fn add_arrow_annotation(s: &mut Session, p: &Value) -> Result<(), String> {
    let start_arr = p["start"].as_array().ok_or("缺少 start")?;
    let end_arr = p["end"].as_array().ok_or("缺少 end")?;
    if start_arr.len() != 2 || end_arr.len() != 2 {
        return Err("箭头端点坐标无效".into());
    }
    let start = [
        start_arr[0].as_f64().ok_or("start.x 无效")? as f32,
        start_arr[1].as_f64().ok_or("start.y 无效")? as f32,
    ];
    let end = [
        end_arr[0].as_f64().ok_or("end.x 无效")? as f32,
        end_arr[1].as_f64().ok_or("end.y 无效")? as f32,
    ];
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let stroke_width = p["strokeWidth"]
        .as_f64()
        .unwrap_or(DEFAULT_LINE_STROKE_WIDTH)
        .clamp(1.0, 32.0);
    create_streamlined_arrow_node(s, start, end, color, stroke_width, "ArrowAnnotation", false)?;
    Ok(())
}

/// 在当前页顶层添加平滑自由手绘笔迹（点距抽稀 + 中点二次贝塞尔 + round cap/join）。
pub fn add_freehand_annotation(s: &mut Session, p: &Value) -> Result<(), String> {
    let raw_pts = p["points"].as_array().ok_or("缺少 points")?;
    let mut pts = Vec::with_capacity(raw_pts.len());
    for item in raw_pts {
        let pair = item.as_array().ok_or("轨迹点格式无效")?;
        if pair.len() != 2 {
            return Err("轨迹点必须为 [x, y]".into());
        }
        let x = pair[0].as_f64().ok_or("轨迹点 x 无效")? as f32;
        let y = pair[1].as_f64().ok_or("轨迹点 y 无效")? as f32;
        if x.is_finite() && y.is_finite() {
            pts.push([x, y]);
        }
    }
    if pts.len() < 2 {
        return Err("手绘笔迹点数不足".into());
    }
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let stroke_width = p["strokeWidth"]
        .as_f64()
        .unwrap_or(DEFAULT_LINE_STROKE_WIDTH)
        .clamp(1.0, 32.0);
    let smoothed = smooth_freehand_points(&pts, (stroke_width as f32 * 0.7).clamp(1.8, 4.5));
    let path = build_smooth_svg_path(&smoothed).ok_or("无法构造平滑路径")?;
    let page = s.page().map_err(|e| e.to_string())?;

    s.execute(
        "vector.create",
        &json!({
            "name": "FreehandAnnotation",
            "parent": page,
            "path": path,
            "closed": false,
            "x": 0.0,
            "y": 0.0,
            "props": {
                "fills": [],
                "stroke": color,
                "strokeWeight": stroke_width,
                "strokeCap": "round",
                "strokeJoin": "round"
            },
            "select": false
        }),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

pub const TEXT_ANNOTATION_KEY: &str = "dockmapper.text.v1";

pub fn text_annotation_meta(node: &figcraft_doc::Node) -> Option<Value> {
    serde_json::from_str(node.plugin_data.get(TEXT_ANNOTATION_KEY)?).ok()
}

const STEP_DIAMETER: f64 = 28.0;

fn step_number(p: &Value) -> Result<u16, String> {
    p["text"]
        .as_str()
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|v| (1..=999).contains(v))
        .ok_or_else(|| "编号请输入 1 到 999 的整数".into())
}

fn frame_props(size: f64, style: &str, color: &str) -> Value {
    if style == "step" {
        return json!({
            "layout":"horizontal", "sizingH":"fixed", "sizingV":"fixed",
            "mainAlign":"center", "crossAlign":"center", "padding":[0,0,0,0],
            "cornerRadius":STEP_DIAMETER/2.0, "fill":color, "strokes":[],
            "effects":[{"type":"dropShadow","color":{"r":0,"g":0,"b":0,"a":0.22},"offset":[0,1],"radius":3}]
        });
    }
    annotation_frame_props(size, style != "plain")
}

fn annotation_frame_props(size: f64, background: bool) -> Value {
    json!({
        "layout": "horizontal", "sizingH": "hug", "sizingV": "hug", "gap": 0,
        "padding": if background { vec![size * 0.25, size * 0.5, size * 0.25, size * 0.5] } else { vec![0.0; 4] },
        "fills": if background { json!([{"type":"solid", "color":"#FFFFFF24"}]) } else { json!([]) },
        "strokes": [], "clip": false,
        "cornerRadius": if background { size * 0.35 } else { 0.0 },
        "effects": if background { json!([
            {"type":"glass","lightAngle":-45,"lightIntensity":0.55,"refraction":0.18,"depth":6,"dispersion":0.04,"frost":4,"splay":0.1},
            {"type":"dropShadow", "color":{"r":0,"g":0,"b":0,"a":0.16},"offset":[0,2],"radius":6}
        ]) } else { json!([]) }
    })
}
fn annotation_glyph_props(p: &Value) -> Value {
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let size = p["fontSize"].as_f64().unwrap_or(18.0).clamp(10.0, 192.0);
    if p["textStyle"] == "step" {
        let rgb = u32::from_str_radix(color.trim_start_matches('#').get(..6).unwrap_or(""), 16)
            .unwrap_or(0);
        let light = ((rgb >> 16) * 299 + ((rgb >> 8) & 255) * 587 + (rgb & 255) * 114) > 150000;
        let digits = p["text"].as_str().unwrap_or_default().len();
        return json!({"fill":if light {"#111827"} else {"#FFFFFF"},
            "fontSize": if digits >= 3 {14} else {18}, "fontWeight":700,
            "fontFamily":"Microsoft YaHei UI","lineHeight":"110%","textAutoResize":"widthAndHeight"});
    }
    let background = p["textStyle"].as_str() != Some("plain");
    json!({
        "fill": color,
        "fontSize": size, "fontWeight": 600,
        "fontFamily": p["fontFamily"].as_str().unwrap_or("Microsoft YaHei UI"),
        "lineHeight": "135%", "textAutoResize": "widthAndHeight",
        "effects": if background { json!([]) } else { json!([{"type":"dropShadow", "color":{"r":0,"g":0,"b":0,"a":0.45},"offset":[0,1],"radius":3}]) }
    })
}

/// 一个自动包裹的 Frame 承载背景与文字；原生边界、命中及导出共用同一几何。
pub fn add_text_annotation(s: &mut Session, p: &Value) -> Result<(), String> {
    add_text_annotation_with_source(s, p, None)
}

pub fn add_text_annotation_with_source(
    s: &mut Session,
    p: &Value,
    source: Option<&dyn CaptureBgraSource>,
) -> Result<(), String> {
    crate::session::ensure_system_fonts_scanned();
    let x = p["x"].as_f64().ok_or("缺少 x")?;
    let y = p["y"].as_f64().ok_or("缺少 y")?;
    let text = p["text"].as_str().unwrap_or("");
    if !x.is_finite() || !y.is_finite() || text.trim().is_empty() {
        return Err("文字标注坐标或内容无效".into());
    }
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let size = p["fontSize"].as_f64().unwrap_or(18.0).clamp(10.0, 192.0);
    let style = p["textStyle"].as_str().unwrap_or("background");
    let page = s.page().map_err(|e| e.to_string())?;
    let previous_selection = s.selection();
    let side = if style == "step" {
        step_number(p)?;
        STEP_DIAMETER
    } else {
        1.0
    };
    let inset = if style == "step" { side * 0.5 } else { 0.0 };
    s.grouped("Add text annotation", |s| {
        let made = s.execute(
            "frame.create",
            &json!({
                "parent": page, "name": p["name"].as_str().unwrap_or("TextAnnotation"),
                "x": x-inset, "y": y-inset, "width": side, "height": side,
                "props": frame_props(size, style, color),
                "select": p["select"].as_bool().unwrap_or(false)
            }),
        )?;
        let id: NodeId = serde_json::from_value(made["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        let child = s.execute(
            "text.create",
            &json!({
                "parent": id, "name": "AnnotationText", "text": text,
                "props": annotation_glyph_props(p), "select": false
            }),
        )?;
        // 顶层 Frame 在上游被视作画板；组合后普通单击始终选中整个文字标注。
        let group = s.execute(
            "object.group",
            &json!({"ids":[id], "name":p["name"].as_str().unwrap_or("TextAnnotation")}),
        )?;
        let root: NodeId = serde_json::from_value(group["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        s.doc_mut()?.get_mut(root)?.plugin_data.insert(
            TEXT_ANNOTATION_KEY.into(),
            json!({
                "textId": child["id"], "frameId": id, "color":color, "style":style
            })
            .to_string(),
        );
        refresh_text_glass_samples(s, &[root], source).map_err(EngineError::Other)?;
        if !p["select"].as_bool().unwrap_or(false) {
            s.set_selection(previous_selection.clone());
        }
        Ok(())
    })
    .map_err(|e| e.to_string())
}

pub fn update_text_annotation(
    s: &mut Session,
    p: &Value,
    source: Option<&dyn CaptureBgraSource>,
) -> Result<(), String> {
    let id: NodeId = serde_json::from_value(p["id"].clone()).map_err(|e| e.to_string())?;
    let meta = s
        .doc()
        .map_err(|e| e.to_string())?
        .node(id)
        .and_then(text_annotation_meta);
    let Some(mut meta) = meta else {
        let mut props = annotation_glyph_props(p);
        props["characters"] = p["text"].clone();
        return s
            .execute("node.set", &json!({"id":id, "props":props}))
            .map(|_| ())
            .map_err(|e| e.to_string());
    };
    let color = p["color"].as_str().unwrap_or(DEFAULT_ANNOTATION_COLOR);
    let size = p["fontSize"].as_f64().unwrap_or(18.0).clamp(10.0, 192.0);
    let style = p["textStyle"].as_str().unwrap_or("background");
    let mut edited = p.clone();
    let style = if meta["style"] == "step" {
        step_number(p)?;
        edited["textStyle"] = json!("step");
        "step"
    } else {
        style
    };
    let frame_id = meta["frameId"].as_u64().map(NodeId).unwrap_or(id);
    s.grouped("Edit text annotation", |s| {
        s.execute(
            "node.set",
            &json!({"id":frame_id, "props":frame_props(size,style,color)}),
        )?;
        let mut props = annotation_glyph_props(&edited);
        props["characters"] = p["text"].clone();
        s.execute("node.set", &json!({"id":meta["textId"], "props":props}))?;
        meta["color"] = json!(color);
        meta["style"] = json!(style);
        s.doc_mut()?
            .get_mut(id)?
            .plugin_data
            .insert(TEXT_ANNOTATION_KEY.into(), meta.to_string());
        refresh_text_glass_samples(s, &[id], source).map_err(EngineError::Other)?;
        s.doc_mut()?.fit_to_children(id)?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// 底图留在 GPU 时提供局部背景给玻璃效果；采样层放在马赛克之下，保持遮挡关系。
/// 采样层由文字元数据持有，移动时重采样，删除时随文字一起清理。
pub fn refresh_text_glass_samples(
    s: &mut Session,
    ids: &[NodeId],
    source: Option<&dyn CaptureBgraSource>,
) -> Result<(), String> {
    for &id in ids {
        let Some((mut meta, world)) = ({
            let doc = s.doc().map_err(|e| e.to_string())?;
            doc.node(id)
                .and_then(text_annotation_meta)
                .and_then(|meta| {
                    let frame = NodeId(meta["frameId"].as_u64()?);
                    let r = doc.world_bounds(frame)?;
                    Some((meta, [r.x0, r.y0, r.width(), r.height()]))
                })
        }) else {
            continue;
        };
        let backdrop_id = meta["backdropId"]
            .as_u64()
            .map(NodeId)
            .filter(|&tile| s.doc().ok().is_some_and(|doc| doc.node(tile).is_some()));
        if meta["style"] == "plain" || meta["style"] == "step" {
            if let Some(tile_id) = backdrop_id {
                let selection = s
                    .selection()
                    .into_iter()
                    .filter(|&selected| selected != tile_id)
                    .collect();
                s.execute("edit.delete", &json!({"ids":[tile_id]}))
                    .map_err(|e| e.to_string())?;
                s.set_selection(selection);
                let fields = meta.as_object_mut().ok_or("文字样式元数据无效")?;
                fields.remove("backdropId");
                fields.remove("sampled");
                s.doc_mut()
                    .map_err(|e| e.to_string())?
                    .get_mut(id)
                    .map_err(|e| e.to_string())?
                    .plugin_data
                    .insert(TEXT_ANNOTATION_KEY.into(), meta.to_string());
            }
            continue;
        }
        let Some(source) = source else {
            continue;
        };
        if backdrop_id.is_some() && meta["sampled"] == json!(world) {
            continue;
        }
        let [x, y, w, h] = world;
        let crop =
            crop_rgba_from_bgra_source(source, x, y, w, h).ok_or("文字玻璃背景超出截图范围")?;
        let mut encoded = std::io::Cursor::new(Vec::new());
        crop.write_to(&mut encoded, image::ImageFormat::Png)
            .map_err(|e| format!("编码文字玻璃背景失败：{e}"))?;
        let tile_id = if let Some(tile_id) = backdrop_id {
            s.execute(
                "node.set",
                &json!({"id":tile_id,"props":{"x":x,"y":y,"width":w,"height":h}}),
            )
            .map_err(|e| e.to_string())?;
            tile_id
        } else {
            let page = s.page().map_err(|e| e.to_string())?;
            let index = {
                let doc = s.doc().map_err(|e| e.to_string())?;
                doc.node(page)
                    .ok_or("截图页不存在")?
                    .children
                    .iter()
                    .position(|&node_id| {
                        doc.node(node_id).is_some_and(|n| {
                            matches!(n.kind, NodeKind::Frame) && n.name == "Screenshot"
                        })
                    })
                    .map(|index| index + 1)
                    .unwrap_or(0)
            };
            let made = s.execute("shape.rectangle", &json!({"parent":page,"index":index,"name":GLASS_BACKDROP_NAME,"x":x,"y":y,"width":w,"height":h,"props":{"fills":[],"strokes":[],"locked":true},"select":false})).map_err(|e|e.to_string())?;
            serde_json::from_value(made["id"].clone())
                .map_err(|e| format!("玻璃底图节点无效：{e}"))?
        };
        let doc = s.doc_mut().map_err(|e| e.to_string())?;
        let (hash, _, _) =
            figcraft_engine::cmd::create::add_readable_image(doc, encoded.into_inner())?;
        doc.get_mut(tile_id).map_err(|e| e.to_string())?.fills =
            vec![Paint::image(hash, ImageScaleMode::Fill)];
        meta["backdropId"] = json!(tile_id);
        meta["sampled"] = json!(world);
        doc.get_mut(id)
            .map_err(|e| e.to_string())?
            .plugin_data
            .insert(TEXT_ANNOTATION_KEY.into(), meta.to_string());
    }
    Ok(())
}

/// 添加马赛克或高斯模糊层，并**强制插入到底图正上方、所有矢量标注最下方**。
pub fn add_mosaic_or_blur(
    s: &mut Session,
    p: &Value,
    default_blur: bool,
    select_created: bool,
    bgra_source: Option<&dyn CaptureBgraSource>,
) -> Result<(), String> {
    let x = p["x"].as_f64().ok_or("缺少 x")?;
    let y = p["y"].as_f64().ok_or("缺少 y")?;
    let width = p["width"].as_f64().ok_or("缺少 width")?;
    let height = p["height"].as_f64().ok_or("缺少 height")?;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.5
        || height <= 0.5
    {
        return Err("马赛克/模糊区域尺寸无效".into());
    }
    let mode = p["mode"]
        .as_str()
        .unwrap_or(if default_blur { "blur" } else { "mosaic" });
    let block_size = p["blockSize"].as_f64().unwrap_or(12.0).clamp(4.0, 48.0);
    let radius = p["radius"]
        .as_f64()
        .unwrap_or(block_size * 1.35)
        .clamp(2.0, 96.0);

    let page = s.page().map_err(|e| e.to_string())?;
    let layered_capture = !default_blur && bgra_source.is_some();
    let insert_idx = {
        let doc = s.doc().map_err(|e| e.to_string())?;
        mosaic_insert_index_scoped(doc, page, layered_capture)
    };

    // 优先直接从内存 BGRA 源局部采样（零 4K PNG 解码，耗时 < 2ms），像素马赛克与高斯模糊均直出贴片，完美兼容透明分层叠加。
    if let Some(src) = bgra_source {
        let tile_png = if mode == "blur" {
            build_blurred_tile_from_bgra(src, x, y, width, height, radius)?
        } else {
            build_pixelated_mosaic_from_bgra(src, x, y, width, height, block_size)?
        };
        if let Some(png_bytes) = tile_png {
            let layer_name = if mode == "blur" {
                format!("{MOSAIC_LAYER_PREFIX}Blur")
            } else {
                MOSAIC_LAYER_PREFIX.to_string()
            };
            return s
                .grouped("Add mosaic", |s| {
                    let made = s.execute(
                        "shape.rectangle",
                        &json!({
                            "name": layer_name,
                            "parent": page,
                            "index": insert_idx,
                            "x": x,
                            "y": y,
                            "width": width,
                            "height": height,
                            "props": {
                                "fills": [],
                                "strokes": []
                            },
                            "select": select_created
                        }),
                    )?;
                    let id: NodeId = serde_json::from_value(made["id"].clone())
                        .map_err(|e| EngineError::Other(e.to_string()))?;
                    let doc = s.doc_mut()?;
                    let (hash, _, _) =
                        figcraft_engine::cmd::create::add_readable_image(doc, png_bytes)
                            .map_err(EngineError::Other)?;
                    doc.get_mut(id)?.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
                    doc.get_mut(id)?.plugin_data.insert(
                        MOSAIC_PLUGIN_KEY.into(),
                        json!({
                            "mode": mode, "blockSize": block_size, "radius": radius,
                            "sampled": [x, y, width, height]
                        })
                        .to_string(),
                    );
                    Ok(())
                })
                .map_err(|e| e.to_string());
        }
    }

    if mode != "blur" {
        if let Some(mosaic_png) =
            build_pixelated_mosaic_png(s, page, x, y, width, height, block_size)?
        {
            return s
                .grouped("Add mosaic", |s| {
                    let made = s.execute(
                        "shape.rectangle",
                        &json!({
                            "name": MOSAIC_LAYER_PREFIX,
                            "parent": page,
                            "index": insert_idx,
                            "x": x,
                            "y": y,
                            "width": width,
                            "height": height,
                            "props": {
                                "fills": [],
                                "strokes": []
                            },
                            "select": select_created
                        }),
                    )?;
                    let id: NodeId = serde_json::from_value(made["id"].clone())
                        .map_err(|e| EngineError::Other(e.to_string()))?;
                    let doc = s.doc_mut()?;
                    let (hash, _, _) =
                        figcraft_engine::cmd::create::add_readable_image(doc, mosaic_png)
                            .map_err(EngineError::Other)?;
                    doc.get_mut(id)?.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
                    doc.get_mut(id)?.plugin_data.insert(
                        MOSAIC_PLUGIN_KEY.into(),
                        json!({
                            "mode": mode, "blockSize": block_size, "radius": radius,
                            "sampled": [x, y, width, height]
                        })
                        .to_string(),
                    );
                    Ok(())
                })
                .map_err(|e| e.to_string());
        }
    }

    let blur_name = if default_blur {
        "BlurMask".to_string()
    } else {
        format!("{MOSAIC_LAYER_PREFIX}Blur")
    };
    s.execute(
        "shape.rectangle",
        &json!({
            "name": blur_name,
            "parent": page,
            "index": insert_idx,
            "x": x,
            "y": y,
            "width": width,
            "height": height,
            "props": {
                "fills": [],
                "strokes": [],
                "effects": [{"type": "backgroundBlur", "radius": radius}]
            },
            "select": select_created
        }),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 返回物理宽高、行距和从首个选区像素开始的借用切片。
pub(crate) fn bgra_crop(
    src: &dyn CaptureBgraSource,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(u32, u32, usize, &[u8])> {
    let bgra = src.bgra_bytes()?;
    let src_w = src.width();
    let src_h = src.height();
    let scale = src.scale_factor().max(0.5) as f64;
    let stride = (src_w as usize).checked_mul(4)?;
    if src_w == 0
        || src_h == 0
        || bgra.len() < stride.checked_mul(src_h as usize)?
        || ![x, y, width, height].iter().all(|n| n.is_finite())
        || width <= 0.0
        || height <= 0.0
    {
        return None;
    }
    // GPUI 逻辑坐标经过 f32 往返后可能略偏离整数像素，向外取整会多截相邻像素。
    let px_x0 = (x * scale).round().clamp(0.0, (src_w - 1) as f64) as u32;
    let px_y0 = (y * scale).round().clamp(0.0, (src_h - 1) as f64) as u32;
    let px_x1 = ((x + width) * scale)
        .round()
        .clamp((px_x0 + 1) as f64, src_w as f64) as u32;
    let px_y1 = ((y + height) * scale)
        .round()
        .clamp((px_y0 + 1) as f64, src_h as f64) as u32;
    let out_w = px_x1.saturating_sub(px_x0).max(1);
    let out_h = px_y1.saturating_sub(px_y0).max(1);
    let start = px_y0 as usize * stride + px_x0 as usize * 4;
    let end = (px_y1 - 1) as usize * stride + px_x1 as usize * 4;
    Some((out_w, out_h, stride, &bgra[start..end]))
}

/// 从内存 BGRA 截屏源局部裁剪为 straight RGBA8（零整屏解码、零整屏克隆）。
pub fn crop_rgba_from_bgra_source(
    src: &dyn CaptureBgraSource,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<RgbaImage> {
    let (out_w, out_h, src_stride, bgra) = bgra_crop(src, x, y, width, height)?;
    let mut out = vec![0u8; out_w as usize * out_h as usize * 4];
    let dst_stride = out_w as usize * 4;
    for row in 0..out_h as usize {
        let src_row_start = row * src_stride;
        let dst_row_start = row * dst_stride;
        let src_slice = &bgra[src_row_start..src_row_start + dst_stride];
        let dst_slice = &mut out[dst_row_start..dst_row_start + dst_stride];
        for (dst_px, src_px) in dst_slice.chunks_exact_mut(4).zip(src_slice.chunks_exact(4)) {
            dst_px[0] = src_px[2];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[0];
            dst_px[3] = 255;
        }
    }
    RgbaImage::from_raw(out_w, out_h, out)
}

/// 选中马赛克位移/缩放后按新的世界坐标重新采样，保留同一节点与撤销记录。
pub fn refresh_mosaic_samples(
    s: &mut Session,
    ids: &[NodeId],
    source: &dyn CaptureBgraSource,
) -> Result<(), String> {
    for &id in ids {
        let Some((mut meta, rect)) = ({
            let doc = s.doc().map_err(|e| e.to_string())?;
            doc.node(id).filter(|n| is_capture_mosaic_node(n)).and_then(|node| {
                let meta = node.plugin_data.get(MOSAIC_PLUGIN_KEY)
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .unwrap_or_else(|| json!({"mode": if node.name.contains("Blur") { "blur" } else { "mosaic" }, "blockSize": 14.0, "radius": 19.6}));
                doc.world_bounds(id).map(|r| (meta, [r.x0, r.y0, r.width(), r.height()]))
            })
        }) else {
            continue;
        };
        if meta["sampled"] == json!(rect) {
            continue;
        }
        let [x, y, w, h] = rect;
        let tile = if meta["mode"] == "blur" {
            build_blurred_tile_from_bgra(
                source,
                x,
                y,
                w,
                h,
                meta["radius"].as_f64().unwrap_or(19.6),
            )?
        } else {
            build_pixelated_mosaic_from_bgra(
                source,
                x,
                y,
                w,
                h,
                meta["blockSize"].as_f64().unwrap_or(14.0),
            )?
        }
        .ok_or("马赛克移动后超出截图范围")?;
        let doc = s.doc_mut().map_err(|e| e.to_string())?;
        let (hash, _, _) = figcraft_engine::cmd::create::add_readable_image(doc, tile)?;
        meta["sampled"] = json!(rect);
        let node = doc.get_mut(id).map_err(|e| e.to_string())?;
        node.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        node.plugin_data
            .insert(MOSAIC_PLUGIN_KEY.into(), meta.to_string());
    }
    Ok(())
}

fn build_pixelated_mosaic_from_bgra(
    src: &dyn CaptureBgraSource,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    block_size_logical: f64,
) -> Result<Option<Vec<u8>>, String> {
    let Some(crop) = crop_rgba_from_bgra_source(src, x, y, width, height) else {
        return Ok(None);
    };
    let out_w = crop.width();
    let out_h = crop.height();
    let cell = (block_size_logical * src.scale_factor().max(0.5) as f64)
        .round()
        .clamp(4.0, 96.0) as u32;
    let mut out = RgbaImage::new(out_w, out_h);
    let mut cy = 0u32;
    while cy < out_h {
        let h_cell = cell.min(out_h - cy);
        let mut cx = 0u32;
        while cx < out_w {
            let w_cell = cell.min(out_w - cx);
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for dy in 0..h_cell {
                for dx in 0..w_cell {
                    let p = crop.get_pixel(cx + dx, cy + dy);
                    for c in 0..4 {
                        sum[c] += u64::from(p[c]);
                    }
                    count += 1;
                }
            }
            let avg = image::Rgba([
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                (sum[3] / count) as u8,
            ]);
            for dy in 0..h_cell {
                for dx in 0..w_cell {
                    out.put_pixel(cx + dx, cy + dy, avg);
                }
            }
            cx += w_cell;
        }
        cy += h_cell;
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    out.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("编码马赛克块失败：{e}"))?;
    Ok(Some(buf.into_inner()))
}

fn build_blurred_tile_from_bgra(
    src: &dyn CaptureBgraSource,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius_logical: f64,
) -> Result<Option<Vec<u8>>, String> {
    let Some(crop) = crop_rgba_from_bgra_source(src, x, y, width, height) else {
        return Ok(None);
    };
    let sigma =
        ((radius_logical * src.scale_factor().max(0.5) as f64) * 0.45).clamp(1.5, 24.0) as f32;
    let blurred = image::imageops::blur(&crop, sigma);
    let mut buf = std::io::Cursor::new(Vec::new());
    blurred
        .write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("编码模糊块失败：{e}"))?;
    Ok(Some(buf.into_inner()))
}

/// 从底图 Screenshot Frame 采样指定逻辑区域并按 `block_size` 生成真马赛克 PNG 贴图。
fn build_pixelated_mosaic_png(
    s: &Session,
    page: NodeId,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    block_size_logical: f64,
) -> Result<Option<Vec<u8>>, String> {
    let doc = s.doc().map_err(|e| e.to_string())?;
    let Some(page_node) = doc.node(page) else {
        return Ok(None);
    };
    let Some(frame_id) = page_node.children.iter().copied().find(|&id| {
        doc.node(id)
            .is_some_and(|n| matches!(n.kind, NodeKind::Frame) && text_annotation_meta(n).is_none())
    }) else {
        return Ok(None);
    };
    let Some(frame_node) = doc.node(frame_id) else {
        return Ok(None);
    };
    let Some(bounds) = doc.world_bounds(frame_id) else {
        return Ok(None);
    };
    let Some(bytes) = frame_node.fills.iter().find_map(|f| match &f.kind {
        figcraft_doc::color::PaintKind::Image(i) => {
            doc.images.get(&i.image).and_then(|img| img.bytes())
        }
        _ => None,
    }) else {
        return Ok(None);
    };
    let source = image::load_from_memory(&bytes)
        .map_err(|e| format!("解码底图失败：{e}"))?
        .to_rgba8();
    if source.width() == 0
        || source.height() == 0
        || bounds.width() <= 0.0
        || bounds.height() <= 0.0
    {
        return Ok(None);
    }

    let sx = source.width() as f64 / bounds.width();
    let sy = source.height() as f64 / bounds.height();
    let px_x0 = ((x - bounds.x0) * sx)
        .floor()
        .clamp(0.0, (source.width() - 1) as f64) as u32;
    let px_y0 = ((y - bounds.y0) * sy)
        .floor()
        .clamp(0.0, (source.height() - 1) as f64) as u32;
    let px_x1 = ((x + width - bounds.x0) * sx)
        .ceil()
        .clamp((px_x0 + 1) as f64, source.width() as f64) as u32;
    let px_y1 = ((y + height - bounds.y0) * sy)
        .ceil()
        .clamp((px_y0 + 1) as f64, source.height() as f64) as u32;
    let out_w = px_x1.saturating_sub(px_x0).max(1);
    let out_h = px_y1.saturating_sub(px_y0).max(1);
    let cell = (block_size_logical * sx.max(sy)).round().clamp(4.0, 96.0) as u32;

    let mut out = RgbaImage::new(out_w, out_h);
    let mut cy = 0u32;
    while cy < out_h {
        let h_cell = cell.min(out_h - cy);
        let mut cx = 0u32;
        while cx < out_w {
            let w_cell = cell.min(out_w - cx);
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for dy in 0..h_cell {
                for dx in 0..w_cell {
                    let p = source.get_pixel(px_x0 + cx + dx, px_y0 + cy + dy);
                    for c in 0..4 {
                        sum[c] += u64::from(p[c]);
                    }
                    count += 1;
                }
            }
            let avg = image::Rgba([
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                (sum[3] / count) as u8,
            ]);
            for dy in 0..h_cell {
                for dx in 0..w_cell {
                    out.put_pixel(cx + dx, cy + dy, avg);
                }
            }
            cx += w_cell;
        }
        cy += h_cell;
    }

    let mut buf = std::io::Cursor::new(Vec::new());
    out.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("编码马赛克块失败：{e}"))?;
    Ok(Some(buf.into_inner()))
}

/// OCR 坐标相对截图左上角，Frame 原点为文档逻辑坐标。
pub fn ocr_physical_px_to_world_rect(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    origin: [f32; 2],
) -> [f32; 4] {
    let inv = 1.0 / scale.max(0.5);
    [origin[0] + x * inv, origin[1] + y * inv, w * inv, h * inv]
}

pub fn inject_at_bottom(
    s: &mut Session,
    image: &RgbaImage,
    scale: f32,
    origin: [f32; 2],
) -> Result<NodeId, String> {
    if !scale.is_finite()
        || scale < 0.5
        || image.width() == 0
        || image.height() == 0
        || !origin.iter().all(|x| x.is_finite())
    {
        return Err("截图尺寸、DPI 或原点无效".into());
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    let page = s.page().map_err(|e| e.to_string())?;
    s.grouped("Insert screenshot", |s| {
        let made = s.execute(
            "frame.create",
            &json!({
                "name": "Screenshot",
                "parent": page,
                "index": 0,
                "x": origin[0],
                "y": origin[1],
                "width": image.width() as f32 / scale,
                "height": image.height() as f32 / scale,
                "props": {"clip": true},
                "select": false
            }),
        )?;
        let id: NodeId = serde_json::from_value(made["id"].clone())
            .map_err(|e| EngineError::Other(e.to_string()))?;
        let doc = s.doc_mut()?;
        let (hash, _, _) = figcraft_engine::cmd::create::add_readable_image(doc, png.into_inner())
            .map_err(EngineError::Other)?;
        doc.get_mut(id)?.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        Ok(id)
    })
    .map_err(|e| e.to_string())
}

pub fn inject(
    s: &mut Session,
    image: &RgbaImage,
    scale: f32,
    origin: [f32; 2],
) -> Result<NodeId, String> {
    inject_at_bottom(s, image, scale, origin)
}

/// 包含固定宽度文本与采样底色遮罩；整个列表一个撤销步骤。
#[derive(Deserialize)]
pub struct TranslationBlock {
    pub rect_px: [f32; 4],
    pub original: String,
    pub translated: String,
}

pub fn translate(s: &mut Session, p: &Value) -> Result<(), String> {
    let frame: NodeId = serde_json::from_value(p["frame"].clone()).map_err(|e| e.to_string())?;
    let scale = p["scale_factor"].as_f64().ok_or("缺少 scale_factor")? as f32;
    if !scale.is_finite() || scale < 0.5 {
        return Err("DPI 无效".into());
    }
    let blocks: Vec<TranslationBlock> =
        serde_json::from_value(p["blocks"].clone()).map_err(|e| e.to_string())?;
    if blocks.is_empty() {
        return Err("翻译块为空".into());
    }
    let doc = s.doc().map_err(|e| e.to_string())?;
    let bounds = doc.world_bounds(frame).ok_or("底图 Frame 不存在")?;
    let node = doc.node(frame).ok_or("底图不存在")?;
    if !matches!(node.kind, figcraft_doc::NodeKind::Frame) {
        return Err("目标必须是截图 Frame".into());
    }
    let origin = [bounds.x0 as f32, bounds.y0 as f32];
    let bytes = node
        .fills
        .iter()
        .find_map(|f| match &f.kind {
            figcraft_doc::color::PaintKind::Image(i) => {
                doc.images.get(&i.image).and_then(|i| i.bytes())
            }
            _ => None,
        })
        .ok_or("Frame 缺少截图底图")?;
    let source = image::load_from_memory(&bytes)
        .map_err(|e| e.to_string())?
        .to_rgba8();
    let mut children = Vec::new();
    for b in blocks {
        if !b.rect_px.iter().all(|v| v.is_finite())
            || b.rect_px[0] < 0.0
            || b.rect_px[1] < 0.0
            || b.rect_px[2] <= 0.0
            || b.rect_px[3] <= 0.0
            || b.rect_px[0] + b.rect_px[2] > source.width() as f32
            || b.rect_px[1] + b.rect_px[3] > source.height() as f32
            || b.translated.trim().is_empty()
        {
            return Err("翻译块尺寸或内容无效".into());
        }
        let [x, y, w, h] = ocr_physical_px_to_world_rect(
            b.rect_px[0],
            b.rect_px[1],
            b.rect_px[2],
            b.rect_px[3],
            scale,
            origin,
        );
        // 从文字框外一圈采样，避免将原文字颜色当成背景。
        let [r, g, bl, _] = sample_surrounding(&source, b.rect_px);
        let fill = figcraft_doc::color::ColorProfile::Srgb
            .conversion_to(doc.color_profile)
            .apply(figcraft_doc::color::Color::from_rgba8(r, g, bl, 255));
        let ink = if u32::from(r) * 299 + u32::from(g) * 587 + u32::from(bl) * 114 > 128000 {
            "#111111"
        } else {
            "#FFFFFF"
        };
        let ratio = (b.original.chars().count().max(1) as f32
            / b.translated.chars().count().max(1) as f32)
            .sqrt()
            .clamp(0.55, 1.0);
        children.push(
            json!({"type":"rectangle","x":x,"y":y,"width":w,"height":h,"props":{"fill":fill}}),
        );
        children.push(json!({"type":"text","text":b.translated,"x":x,"y":y,"width":w,"props":{"fill":ink,"fontSize":(h*0.75*ratio).max(6.0),"textAutoResize":"height"}}));
    }
    s.grouped("TranslationLayer", |s| {
        let page = s.page()?;
        let doc = s.doc_mut()?;
        let group = doc.alloc_id();
        doc.insert(
            figcraft_doc::Node::new(
                group,
                figcraft_doc::NodeKind::Group,
                "TranslationLayer",
                0.0,
                0.0,
            ),
            page,
            None,
        )?;
        for mut child in children {
            child["parent"] = json!(group);
            s.execute("node.create", &child)?;
        }
        s.set_selection(vec![group]);
        Ok(())
    })
    .map_err(|e| e.to_string())
}

impl TranslationBlock {
    pub fn from_ocr(block: &ocr_translate::ocr::OcrTextBlock, translated: String) -> Self {
        Self {
            rect_px: [block.x, block.y, block.width, block.height],
            original: block.text.clone(),
            translated,
        }
    }
}

fn sample_surrounding(image: &RgbaImage, r: [f32; 4]) -> [u8; 4] {
    let x0 = (r[0] - 2.0).max(0.0) as u32;
    let y0 = (r[1] - 2.0).max(0.0) as u32;
    let x1 = ((r[0] + r[2] + 2.0).max(0.0) as u32).min(image.width() - 1);
    let y1 = ((r[1] + r[3] + 2.0).max(0.0) as u32).min(image.height() - 1);
    let mut sum = [0u64; 3];
    let mut n = 0;
    for (x, y) in (x0.min(x1)..=x1)
        .flat_map(|x| [(x, y0.min(y1)), (x, y1)])
        .chain((y0.min(y1)..=y1).flat_map(|y| [(x0.min(x1), y), (x1, y)]))
    {
        let p = image.get_pixel(x, y);
        for i in 0..3 {
            sum[i] += u64::from(p[i]);
        }
        n += 1;
    }
    [
        (sum[0] / n) as u8,
        (sum[1] / n) as u8,
        (sum[2] / n) as u8,
        255,
    ]
}

/// 对导出的截图 RGBA8 施加圆角裁剪、纯色边框或柔和投影（S05，后台线程执行、零主线程阻塞）。
pub fn apply_capture_beautify_rgba(
    mut img: RgbaImage,
    cfg: &storage::capture_presets::CaptureBeautifyConfig,
    scale: f64,
) -> RgbaImage {
    use storage::capture_presets::CaptureBorderMode;
    if !cfg.is_active() {
        return img;
    }
    let scale = scale.clamp(0.5, 4.0);
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return img;
    }

    let radius = (cfg.effective_corner_radius() as f64 * scale)
        .clamp(0.0, (w.min(h) as f64) * 0.5);

    // 1. 圆角抗锯齿 SDF 蒙版
    if radius > 0.5 {
        let wf = w as f64;
        let hf = h as f64;
        let edge = radius.ceil() as u32;
        for y in (0..edge).chain((h - edge).max(edge)..h) {
            let py = y as f64 + 0.5;
            let dy = if py < radius {
                radius - py
            } else if py > hf - radius {
                py - (hf - radius)
            } else {
                0.0
            };
            if dy == 0.0 {
                continue;
            }
            for x in (0..edge).chain((w - edge).max(edge)..w) {
                let px = x as f64 + 0.5;
                let dx = if px < radius {
                    radius - px
                } else if px > wf - radius {
                    px - (wf - radius)
                } else {
                    0.0
                };
                if dx == 0.0 {
                    continue;
                }
                let dist = dx.hypot(dy) - radius;
                if dist >= 0.5 {
                    img.get_pixel_mut(x, y).0[3] = 0;
                } else if dist > -0.5 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let px_mut = img.get_pixel_mut(x, y);
                    px_mut.0[3] = (px_mut.0[3] as f64 * cov).round() as u8;
                }
            }
        }
    }

    let parse_rgb = |hex: &str, fallback: [u8; 3]| -> [u8; 3] {
        let s = hex.trim().trim_start_matches('#');
        if s.len() >= 6 {
            if let Ok(v) = u32::from_str_radix(&s[..6], 16) {
                return [((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8];
            }
        }
        fallback
    };

    match cfg.effect_mode {
        CaptureBorderMode::None => img,
        CaptureBorderMode::Border => {
            if cfg.strength == 0 {
                return img;
            }
            let bw = ((1.0 + (cfg.strength as f64 / 100.0) * 11.0) * scale)
                .round()
                .clamp(1.0, 48.0) as u32;
            let border_rgb = parse_rgb(&cfg.color, [0x3B, 0x82, 0xF6]);
            let out_w = w + bw * 2;
            let out_h = h + bw * 2;
            let outer_r = if radius > 0.5 {
                radius + bw as f64
            } else {
                0.0
            };
            let mut out = RgbaImage::from_pixel(
                out_w, out_h, image::Rgba([border_rgb[0], border_rgb[1], border_rgb[2], 255]),
            );
            let edge = outer_r.ceil() as u32;
            let owf = out_w as f64;
            let ohf = out_h as f64;
            for y in (0..edge).chain((out_h - edge).max(edge)..out_h) {
                let py = y as f64 + 0.5;
                let dy = if outer_r > 0.5 {
                    if py < outer_r {
                        outer_r - py
                    } else if py > ohf - outer_r {
                        py - (ohf - outer_r)
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };
                for x in (0..edge).chain((out_w - edge).max(edge)..out_w) {
                    let px = x as f64 + 0.5;
                    let dx = if outer_r > 0.5 {
                        if px < outer_r {
                            outer_r - px
                        } else if px > owf - outer_r {
                            px - (owf - outer_r)
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                    let alpha = if outer_r > 0.5 && dx > 0.0 && dy > 0.0 {
                        let dist = dx.hypot(dy) - outer_r;
                        ((0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u8
                    } else {
                        255
                    };
                    out.get_pixel_mut(x, y).0[3] = alpha;
                }
            }
            for y in 0..h {
                for x in 0..w {
                    let src = img.get_pixel(x, y).0;
                    if src[3] == 0 {
                        continue;
                    }
                    let dst = out.get_pixel_mut(x + bw, y + bw);
                    if src[3] == 255 {
                        *dst = image::Rgba(src);
                    } else {
                        let a = src[3] as u32;
                        let inv = 255 - a;
                        for ch in 0..3 {
                            dst.0[ch] = ((src[ch] as u32 * a + dst.0[ch] as u32 * inv) / 255) as u8;
                        }
                        dst.0[3] = (a + (dst.0[3] as u32 * inv) / 255).min(255) as u8;
                    }
                }
            }
            out
        }
        CaptureBorderMode::Shadow => {
            if cfg.strength == 0 {
                return img;
            }
            let blur_r = ((3.0 + (cfg.strength as f64 / 100.0) * 21.0) * scale)
                .round()
                .clamp(2.0, 48.0) as usize;
            let offset_y = ((2.0 + (cfg.strength as f64 / 100.0) * 10.0) * scale)
                .round()
                .clamp(1.0, 24.0) as usize;
            let pad = blur_r * 2 + offset_y;
            let out_w = w as usize + pad * 2;
            let out_h = h as usize + pad * 2;
            let shadow_rgb = parse_rgb(&cfg.color, [0, 0, 0]);
            let shadow_alpha = (0.18 + (cfg.strength as f64 / 100.0) * 0.44).clamp(0.1, 0.72);

            let mut mask = vec![0.0_f32; out_w * out_h];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let a = img.get_pixel(x as u32, y as u32).0[3] as f32 / 255.0;
                    mask[(y + pad + offset_y) * out_w + (x + pad)] = a;
                }
            }
            // 两遍可分离滑动窗口盒滤波模拟高斯柔和投影（O(W*H) 零额外依赖）
            let box_r = (blur_r / 2).max(1);
            let mut tmp = vec![0.0_f32; out_w * out_h];
            for _ in 0..2 {
                // 水平模糊
                let win = (box_r * 2 + 1) as f32;
                for y in 0..out_h {
                    let row = y * out_w;
                    let mut sum = 0.0_f32;
                    for i in 0..=box_r.min(out_w - 1) {
                        sum += mask[row + i];
                    }
                    for x in 0..out_w {
                        tmp[row + x] = sum / win;
                        let add_x = x + box_r + 1;
                        if add_x < out_w {
                            sum += mask[row + add_x];
                        }
                        if x >= box_r {
                            sum -= mask[row + x - box_r];
                        }
                    }
                }
                // 垂直模糊
                for x in 0..out_w {
                    let mut sum = 0.0_f32;
                    for i in 0..=box_r.min(out_h - 1) {
                        sum += tmp[i * out_w + x];
                    }
                    for y in 0..out_h {
                        mask[y * out_w + x] = sum / win;
                        let add_y = y + box_r + 1;
                        if add_y < out_h {
                            sum += tmp[add_y * out_w + x];
                        }
                        if y >= box_r {
                            sum -= tmp[(y - box_r) * out_w + x];
                        }
                    }
                }
            }

            let mut out = RgbaImage::from_pixel(out_w as u32, out_h as u32, image::Rgba([0, 0, 0, 0]));
            for y in 0..out_h {
                for x in 0..out_w {
                    let sa = (mask[y * out_w + x] as f64 * shadow_alpha * 255.0)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if sa > 0 {
                        out.put_pixel(
                            x as u32,
                            y as u32,
                            image::Rgba([shadow_rgb[0], shadow_rgb[1], shadow_rgb[2], sa]),
                        );
                    }
                }
            }
            for y in 0..h {
                for x in 0..w {
                    let src = img.get_pixel(x, y).0;
                    if src[3] == 0 {
                        continue;
                    }
                    let dst = out.get_pixel_mut(x + pad as u32, y + pad as u32);
                    if src[3] == 255 {
                        *dst = image::Rgba(src);
                    } else {
                        let a = src[3] as f64 / 255.0;
                        let da = dst.0[3] as f64 / 255.0;
                        let out_a = a + da * (1.0 - a);
                        if out_a > 1e-6 {
                            for ch in 0..3 {
                                let c = (src[ch] as f64 * a + dst.0[ch] as f64 * da * (1.0 - a))
                                    / out_a;
                                dst.0[ch] = c.round().clamp(0.0, 255.0) as u8;
                            }
                            dst.0[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreSession;
    use crate::protocol::SessionPort;

    #[test]
    fn step_marker_is_centered_and_stays_round_after_edit() {
        let core = CoreSession::new();
        core.run_command(
            "capture.addText",
            r#"{"x":80,"y":60,"text":"1","textStyle":"step","select":true}"#,
        )
        .unwrap();
        let info = core.text_node_at_world([80.0, 60.0]).unwrap().unwrap();
        assert_eq!(info.annotation_style.as_deref(), Some("step"));
        assert_eq!(info.world_size, [28.0, 28.0]);
        assert_eq!(info.world_pos, [66.0, 46.0]);
        let id = info.node_id;
        core.run_command(
            "capture.updateText",
            &json!({"id":id,"text":"123"}).to_string(),
        )
        .unwrap();
        let info = core.text_node_info(id).unwrap().unwrap();
        assert_eq!(info.characters, "123");
        assert_eq!(info.world_size, [28.0, 28.0]);
        assert!(
            core.run_command(
                "capture.updateText",
                &json!({"id":id,"text":"abc"}).to_string()
            )
            .is_err()
        );
        core.run_command("edit.undo", "{}").unwrap();
        assert_eq!(core.text_node_info(id).unwrap().unwrap().characters, "1");
    }

    #[test]
    fn text_background_wraps_padding_and_reedit_preserves_identity() {
        let core = CoreSession::new();
        core.run_command("capture.addText", &json!({"x":30,"y":40,"text":"Long first line\nHi","fontSize":20,"color":"#FFFF00","select":true}).to_string()).unwrap();
        let (_, doc, _) = core.current_render_input().unwrap();
        let id = NodeId(core.document_overview().unwrap().selection[0]);
        let root = doc.node(id).unwrap();
        let meta = text_annotation_meta(root).unwrap();
        assert!(matches!(root.kind, NodeKind::Group));
        let frame_id: NodeId = serde_json::from_value(meta["frameId"].clone()).unwrap();
        let frame = doc.node(frame_id).unwrap();
        let text_id: NodeId = serde_json::from_value(meta["textId"].clone()).unwrap();
        let child = doc.node(text_id).unwrap();
        assert_eq!(
            frame.layout.as_ref().unwrap().padding,
            [5.0, 10.0, 5.0, 10.0]
        );
        assert!((frame.width - child.width - 20.0).abs() < 0.1);
        assert!((frame.height - child.height - 10.0).abs() < 0.1);
        assert_eq!(frame.corners.radii, [7.0; 4]);
        let hit = core.text_node_at_world([31.0, 41.0]).unwrap().unwrap();
        assert_eq!(hit.node_id, id.0);
        assert!(core.text_node_at_world([29.0, 41.0]).unwrap().is_none());
        assert_eq!(hit.color_hex, "#FFFF00");
        assert_eq!(hit.annotation_style.as_deref(), Some("background"));
        core.run_command("capture.updateText", &json!({"id":id,"text":"Updated\nSecond line","fontSize":24,"color":"#3B82F6","textStyle":"plain"}).to_string()).unwrap();
        let (_, after, _) = core.current_render_input().unwrap();
        let frame = after.node(frame_id).unwrap();
        assert_eq!(frame.layout.as_ref().unwrap().padding, [0.0; 4]);
        assert!(frame.fills.is_empty());
        let group_bounds = after.world_bounds(id).unwrap();
        assert!((group_bounds.width() - frame.width).abs() < 0.1);
        assert!((group_bounds.height() - frame.height).abs() < 0.1);

        assert_eq!(
            core.text_node_info(id.0)
                .unwrap()
                .unwrap()
                .annotation_style
                .as_deref(),
            Some("plain")
        );
        core.run_command("edit.undo", "{}").unwrap();
        assert_eq!(
            core.text_node_info(id.0)
                .unwrap()
                .unwrap()
                .annotation_style
                .as_deref(),
            Some("background")
        );
    }

    #[test]
    fn text_annotation_pointer_selects_and_moves_background_with_glyphs() {
        use crate::protocol::{CanvasPointerEvent, ViewportState};
        let core = CoreSession::new();
        core.run_command(
            "capture.addText",
            &json!({"x":30,"y":40,"text":"Move me","fontSize":20,"select":true}).to_string(),
        )
        .unwrap();
        let id = core.document_overview().unwrap().selection[0];
        core.run_command("select.set", &json!({"ids":[]}).to_string())
            .unwrap();
        core.run_command("tool.move", "{}").unwrap();
        let vp = ViewportState {
            origin_world: [0.0, 0.0],
            zoom: 1.0,
            viewport_px: [640, 480],
            scale_factor: 1.0,
        };
        core.handle_pointer(
            CanvasPointerEvent::Down {
                world_pos: [50.0, 60.0],
                screen_pos: [50.0, 60.0],
                button: 0,
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
        assert_eq!(core.document_overview().unwrap().selection, vec![id]);
        core.handle_pointer(
            CanvasPointerEvent::Move {
                world_pos: [60.0, 70.0],
                screen_pos: [60.0, 70.0],
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
        core.handle_pointer(
            CanvasPointerEvent::Up {
                world_pos: [60.0, 70.0],
                screen_pos: [60.0, 70.0],
                button: 0,
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
        let after = core.text_node_info(id).unwrap().unwrap();
        assert_eq!(after.world_pos, [40.0, 50.0]);
        assert_eq!(after.annotation_style.as_deref(), Some("background"));
    }

    #[test]
    fn text_annotation_export_keeps_raw_screenshot_and_background_padding() {
        let core = CoreSession::new();
        core.set_capture_source(std::sync::Arc::new(MosaicTestSource {
            bytes: [0, 0, 255, 255].repeat(120 * 80),
            scale: 1.0,
        }))
        .unwrap();
        core.run_command(
            "capture.addText",
            &json!({"x":20,"y":20,"text":"Hi","fontSize":16,"color":"#FFFF00"}).to_string(),
        )
        .unwrap();
        assert_eq!(core.primary_frame_id().unwrap(), None);
        let image = core
            .export_crop_rgba(
                crate::protocol::RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 120.0,
                    h: 80.0,
                },
                1.0,
            )
            .unwrap();
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
        let glass_pixel = image.get_pixel(35, 22).0;
        assert!(glass_pixel[0] > glass_pixel[1] && glass_pixel[1] > 0);
        assert_eq!(glass_pixel[1], glass_pixel[2]);
        let id = core
            .text_node_at_world([21.0, 21.0])
            .unwrap()
            .unwrap()
            .node_id;
        core.run_command(
            "capture.updateText",
            &json!({"id":id,"text":"Hi","fontSize":16,"color":"#3B82F6","textStyle":"background"})
                .to_string(),
        )
        .unwrap();
        let after = core
            .export_crop_rgba(
                crate::protocol::RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 120.0,
                    h: 80.0,
                },
                1.0,
            )
            .unwrap();
        assert_eq!(after.get_pixel(35, 22).0, glass_pixel);
    }

    #[test]
    fn glass_backdrop_resamples_on_move_and_plain_removes_it_in_one_undo_step() {
        let core = CoreSession::new();
        let mut bytes = Vec::new();
        for _ in 0..80 {
            for x in 0..120 {
                bytes.extend_from_slice(if x < 60 {
                    &[0, 0, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
        }
        core.set_capture_source(std::sync::Arc::new(MosaicTestSource { bytes, scale: 1.0 }))
            .unwrap();
        core.run_command(
            "capture.addText",
            &json!({"x":5,"y":5,"text":"Hi","fontSize":12,"select":true}).to_string(),
        )
        .unwrap();
        let id = NodeId(core.document_overview().unwrap().selection[0]);
        core.run_command("node.set", &json!({"id":id,"props":{"x":75}}).to_string())
            .unwrap();
        let (_, doc, _) = core.current_render_input().unwrap();
        let meta = text_annotation_meta(doc.node(id).unwrap()).unwrap();
        let tile_id = NodeId(meta["backdropId"].as_u64().unwrap());
        let tile = doc.node(tile_id).unwrap();
        assert!(tile.locked);
        let figcraft_doc::color::PaintKind::Image(paint) = &tile.fills[0].kind else {
            panic!("glass requires screenshot sampling");
        };
        let bytes = doc.images.get(&paint.image).unwrap().bytes().unwrap();
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(5, 5).0, [0, 0, 255, 255]);
        core.run_command(
            "capture.addMosaic",
            &json!({"x":75,"y":5,"width":24,"height":20}).to_string(),
        )
        .unwrap();
        let (_, layered, page) = core.current_render_input().unwrap();
        let children = &layered.node(page).unwrap().children;
        let tile_index = children
            .iter()
            .position(|&node_id| node_id == tile_id)
            .unwrap();
        let mosaic_index = children
            .iter()
            .position(|&node_id| is_capture_mosaic_node(layered.node(node_id).unwrap()))
            .unwrap();
        let text_index = children.iter().position(|&node_id| node_id == id).unwrap();
        assert!(tile_index < mosaic_index && mosaic_index < text_index);

        core.run_command(
            "capture.updateText",
            &json!({"id":id,"text":"Hi","fontSize":12,"textStyle":"plain","color":"#22C55E"})
                .to_string(),
        )
        .unwrap();
        let (_, plain, _) = core.current_render_input().unwrap();
        assert!(plain.node(tile_id).is_none());
        assert_eq!(core.document_overview().unwrap().selection, vec![id.0]);
        assert_eq!(plain.node(id).unwrap().children.len(), 1);
        core.run_command("edit.undo", "{}").unwrap();
        let (_, restored, _) = core.current_render_input().unwrap();
        assert!(restored.node(tile_id).is_some());
        assert_eq!(
            core.text_node_info(id.0)
                .unwrap()
                .unwrap()
                .annotation_style
                .as_deref(),
            Some("background")
        );
        assert_eq!(core.commit_erase_annotations(&[id.0]).unwrap(), 1);
        let (_, erased, _) = core.current_render_input().unwrap();
        assert!(erased.node(id).is_none() && erased.node(tile_id).is_none());
        core.run_command("edit.undo", "{}").unwrap();
        let (_, undo, _) = core.current_render_input().unwrap();
        assert!(undo.node(id).is_some() && undo.node(tile_id).is_some());
    }

    #[test]
    fn glass_background_is_neutral_and_colour_only_changes_glyphs() {
        let frame = annotation_frame_props(20.0, true);
        assert_eq!(frame["fills"][0]["color"], "#FFFFFF24");
        assert_eq!(frame["effects"][0]["type"], "glass");
        for style in ["background", "plain"] {
            for color in ["#EF4444", "#3B82F6", "#FFFF00"] {
                assert_eq!(
                    annotation_glyph_props(&json!({"color":color,"textStyle":style}))["fill"],
                    color
                );
            }
        }
        assert_eq!(DEFAULT_LINE_STROKE_WIDTH, 2.0);
    }

    struct MosaicTestSource {
        bytes: Vec<u8>,
        scale: f32,
    }
    impl CaptureBgraSource for MosaicTestSource {
        fn width(&self) -> u32 {
            120
        }
        fn height(&self) -> u32 {
            80
        }
        fn scale_factor(&self) -> f32 {
            self.scale
        }
        fn bgra_bytes(&self) -> Option<&[u8]> {
            Some(&self.bytes)
        }
    }

    #[test]
    fn fractional_dpi_crop_preserves_exact_pixel_edges() {
        for scale in [1.0_f32, 1.25, 1.5] {
            let source = MosaicTestSource {
                bytes: (0..80).flat_map(|y| (0..120).flat_map(move |x| [0, y, x, 255])).collect(),
                scale,
            };
            let dp = |px: f32| (px / scale) as f64;
            let image = crop_rgba_from_bgra_source(&source, dp(61.), dp(13.), dp(39.), dp(27.)).unwrap();
            assert_eq!(image.dimensions(), (39, 27));
            assert_eq!(image.get_pixel(0, 0).0, [61, 13, 0, 255]);
            assert_eq!(image.get_pixel(38, 26).0, [99, 39, 0, 255]);
        }
    }

    #[test]
    fn moving_mosaic_resamples_destination_and_keeps_single_node_at_multiple_dpis() {
        for scale in [1.0, 1.5, 2.0] {
            let mut bytes = Vec::new();
            for _ in 0..80 {
                for x in 0..120 {
                    bytes.extend_from_slice(if x < 60 {
                        &[0, 0, 255, 255]
                    } else {
                        &[255, 0, 0, 255]
                    });
                }
            }
            let source = MosaicTestSource { bytes, scale };
            let mut session = Session::new();
            add_mosaic_or_blur(&mut session, &json!({"x":5.0/scale,"y":5.0/scale,"width":20.0/scale,"height":20.0/scale,"blockSize":8}), false, true, Some(&source)).unwrap();
            let id = session.selection()[0];
            session
                .execute("node.set", &json!({"id":id, "props":{"x":75.0/scale}}))
                .unwrap();
            refresh_mosaic_samples(&mut session, &[id], &source).unwrap();
            let doc = session.doc().unwrap();
            let node = doc.node(id).unwrap();
            let figcraft_doc::color::PaintKind::Image(paint) = &node.fills[0].kind else {
                panic!("mosaic must contain sampled image");
            };
            let data = doc.images.get(&paint.image).unwrap().bytes().unwrap();
            let image = image::load_from_memory(&data).unwrap().to_rgba8();
            assert_eq!(image.get_pixel(5, 5).0, [0, 0, 255, 255]);
            assert_eq!(doc.node(session.page().unwrap()).unwrap().children.len(), 1);
        }
    }

    #[test]
    fn dpi_and_frame_origin() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            assert_eq!(
                ocr_physical_px_to_world_rect(
                    20.0 * scale,
                    30.0 * scale,
                    80.0 * scale,
                    40.0 * scale,
                    scale,
                    [100.0, -50.0]
                ),
                [120.0, -20.0, 80.0, 40.0]
            );
        }
    }

    #[test]
    fn mosaic_always_stays_below_vector_annotations_in_both_orders() {
        // Order A: draw arrow & rect first, then add mosaic -> mosaic must slip underneath annotations.
        let s_a = CoreSession::new();
        let img = image::RgbaImage::from_pixel(120, 80, image::Rgba([40, 80, 120, 255]));
        s_a.inject_screenshot(&img, 1.0, [0.0, 0.0]).unwrap();
        s_a.run_command(
            "capture.addArrow",
            &json!({"start": [10.0, 10.0], "end": [90.0, 60.0], "color": "#EF4444", "strokeWidth": 4.0}).to_string(),
        )
        .unwrap();
        s_a.run_command(
            "capture.addRect",
            &json!({"x": 15.0, "y": 15.0, "width": 50.0, "height": 30.0, "color": "#EF4444", "strokeWidth": 3.0, "filled": false}).to_string(),
        )
        .unwrap();
        s_a.run_command(
            "capture.addMosaic",
            &json!({"x": 20.0, "y": 20.0, "width": 40.0, "height": 30.0, "blockSize": 8.0, "mode": "mosaic"}).to_string(),
        )
        .unwrap();

        let (_, doc_a, page_a) = s_a.current_render_input().unwrap();
        let names_a: Vec<&str> = doc_a
            .node(page_a)
            .unwrap()
            .children
            .iter()
            .map(|id| doc_a.node(*id).unwrap().name.as_str())
            .collect();
        assert_eq!(
            names_a,
            vec![
                "Screenshot",
                "CaptureMosaic",
                "ArrowAnnotation",
                "RectAnnotation"
            ]
        );

        // Order B: add mosaic first, then draw freehand & arrow & blur -> all mosaics stay grouped right above Screenshot.
        let s_b = CoreSession::new();
        s_b.inject_screenshot(&img, 1.0, [0.0, 0.0]).unwrap();
        s_b.run_command(
            "capture.addMosaic",
            &json!({"x": 10.0, "y": 10.0, "width": 40.0, "height": 30.0, "blockSize": 10.0, "mode": "mosaic"}).to_string(),
        )
        .unwrap();
        s_b.run_command(
            "capture.addFreehand",
            &json!({"points": [[5.0, 5.0], [15.0, 18.0], [32.0, 26.0], [55.0, 40.0]], "color": "#EF4444", "strokeWidth": 4.0}).to_string(),
        )
        .unwrap();
        s_b.run_command(
            "capture.addMosaic",
            &json!({"x": 50.0, "y": 30.0, "width": 30.0, "height": 20.0, "mode": "blur", "radius": 14.0}).to_string(),
        )
        .unwrap();
        s_b.run_command(
            "capture.addText",
            &json!({"x": 12.0, "y": 48.0, "text": "重点标注", "color": "#EF4444", "fontSize": 18.0}).to_string(),
        )
        .unwrap();

        let (_, doc_b, page_b) = s_b.current_render_input().unwrap();
        let names_b: Vec<&str> = doc_b
            .node(page_b)
            .unwrap()
            .children
            .iter()
            .map(|id| doc_b.node(*id).unwrap().name.as_str())
            .collect();
        assert_eq!(
            names_b,
            vec![
                "Screenshot",
                "CaptureMosaic",
                "CaptureMosaicBlur",
                "FreehandAnnotation",
                "TextAnnotation"
            ]
        );
    }

    #[test]
    fn new_named_blank_board_starts_clean_not_dirty() {
        let s = CoreSession::new_named("画板 1").unwrap();
        let ov = s.document_overview().unwrap();
        assert_eq!(ov.title, "画板 1");
        assert!(!ov.dirty, "新建空白画板初始不应被判为 dirty");
        assert!(!ov.can_undo);
    }

    #[test]
    fn freehand_smoothing_decimates_jitter_and_builds_quadratic_path() {
        let raw = [
            [0.0, 0.0],
            [0.3, 0.2],
            [5.0, 4.0],
            [5.2, 4.1],
            [12.0, 10.0],
            [20.0, 14.0],
        ];
        let smoothed = smooth_freehand_points(&raw, 2.5);
        assert_eq!(smoothed.len(), 4);
        assert_eq!(smoothed[0], [0.0, 0.0]);
        assert_eq!(*smoothed.last().unwrap(), [20.0, 14.0]);
        let path = build_smooth_svg_path(&smoothed).unwrap();
        assert!(path.starts_with("M "));
        assert!(path.contains(" Q "));
        assert!(path.contains(" L "));
    }

    #[test]
    fn sliding_eraser_deletes_hit_annotations_in_single_undo_and_never_deletes_screenshot_frame() {
        let core = crate::CoreSession::new();
        let bg = image::RgbaImage::from_pixel(200, 200, image::Rgba([240, 240, 240, 255]));
        let frame_id = core.inject_screenshot(&bg, 1.0, [0.0, 0.0]).unwrap();
        core.run_command(
            "capture.addRect",
            &json!({"x": 20.0, "y": 20.0, "width": 40.0, "height": 40.0, "color": "#EF4444", "strokeWidth": 3.0}).to_string(),
        )
        .unwrap();
        core.run_command(
            "capture.addLine",
            &json!({"start": [20.0, 100.0], "end": [120.0, 100.0], "color": "#3B82F6", "strokeWidth": 4.0}).to_string(),
        )
        .unwrap();

        let hits = core
            .preview_erase_annotations(&[[30.0, 30.0], [50.0, 100.0]], 12.0)
            .unwrap();
        assert_eq!(hits.len(), 2, "must hit both annotations");
        assert!(
            !hits.contains(&frame_id.0),
            "must NEVER hit base screenshot frame"
        );

        let deleted = core.commit_erase_annotations(&hits).unwrap();
        assert_eq!(deleted, 2);
        let (_, doc_after, page) = core.current_render_input().unwrap();
        assert_eq!(doc_after.node(page).unwrap().children, vec![frame_id]);

        // 单步 Undo 恢复两处被擦除的标注
        core.run_command("edit.undo", "{}").unwrap();
        let (_, doc_undone, page2) = core.current_render_input().unwrap();
        assert_eq!(doc_undone.node(page2).unwrap().children.len(), 3);
    }

    #[test]
    fn midpoint_drag_bends_annotations_and_undo_restores_chord() {
        use crate::protocol::{CanvasPointerEvent as Event, ViewportState};
        let vp = ViewportState {
            origin_world: [0.0; 2],
            zoom: 1.0,
            viewport_px: [640, 480],
            scale_factor: 1.0,
        };
        for cmd in ["capture.addLine", "capture.addArrow"] {
            let core = CoreSession::new();
            core.run_command(cmd, r#"{"start":[20,100],"end":[120,100]}"#)
                .unwrap();
            let (_, doc, page) = core.current_render_input().unwrap();
            let id = *doc.node(page).unwrap().children.last().unwrap();
            core.run_command("tool.move", "{}").unwrap();
            core.run_command("select.set", &json!({"ids":[id.0]}).to_string())
                .unwrap();
            let before = core.overlay_snapshot().unwrap();
            assert!(before.selection_bounds.is_none());
            let m = before.bend_handle.unwrap();
            let p = [m[0] + 20.0, m[1] + 25.0];
            for event in [
                Event::Down {
                    world_pos: m,
                    screen_pos: m,
                    button: 0,
                    shift: false,
                    alt: false,
                    ctrl: false,
                },
                Event::Move {
                    world_pos: p,
                    screen_pos: p,
                    shift: false,
                    alt: false,
                    ctrl: false,
                },
                Event::Up {
                    world_pos: p,
                    screen_pos: p,
                    button: 0,
                    shift: false,
                    alt: false,
                    ctrl: false,
                },
            ] {
                core.handle_pointer(event, vp).unwrap();
            }
            assert!((core.overlay_snapshot().unwrap().bend_handle.unwrap()[0] - p[0]).abs() < 0.01);
            assert!((core.overlay_snapshot().unwrap().bend_handle.unwrap()[1] - p[1]).abs() < 0.01);
            core.run_command("edit.undo", "{}").unwrap();
            let (_, doc, _) = core.current_render_input().unwrap();
            assert_eq!(node_bend(&doc, id), Some(Bend::default()));
        }
    }

    #[test]
    fn parametric_arrow_and_line_endpoint_edit_preserves_stroke_width() {
        let mut s = Session::new();
        let arrow_id = create_streamlined_arrow_node(
            &mut s,
            [10.0, 10.0],
            [110.0, 10.0],
            "#EF4444",
            5.0,
            "Arrow",
            true,
        )
        .unwrap();
        let (s0, e0, sw0, is_arrow) =
            parametric_endpoints_world(s.doc().unwrap(), arrow_id).unwrap();
        assert!(is_arrow);
        assert!((sw0 - 5.0).abs() < 0.01);
        assert!((s0[0] - 10.0).abs() < 0.5 && (e0[0] - 110.0).abs() < 0.5);

        assert!(apply_parametric_endpoints_world(
            s.doc_mut().unwrap(),
            arrow_id,
            [10.0, 10.0],
            [260.0, 160.0],
            Bend {
                offset: 0.25,
                at: 0.5
            }
        ));
        assert_eq!(
            node_bend(s.doc().unwrap(), arrow_id).map(|b| b.offset),
            Some(0.25)
        );
        let (_, e1, sw1, _) = parametric_endpoints_world(s.doc().unwrap(), arrow_id).unwrap();
        assert!(
            (sw1 - 5.0).abs() < 0.01,
            "arrow stroke width must remain constant"
        );
        assert!((e1[0] - 260.0).abs() < 0.5 && (e1[1] - 160.0).abs() < 0.5);
    }

    #[test]
    fn text_sanitize_prevents_negative_size_and_mirror_flip() {
        let mut s = Session::new();
        add_text_annotation(
            &mut s,
            &json!({"x": 40.0, "y": 50.0, "text": "Hello", "fontSize": 20.0, "color": "#EF4444"}),
        )
        .unwrap();
        let page = s.page().unwrap();
        let text_id = *s
            .doc()
            .unwrap()
            .node(page)
            .unwrap()
            .children
            .last()
            .unwrap();
        {
            let node = s.doc_mut().unwrap().node_mut(text_id).unwrap();
            // 模拟反向越界拉伸产生负缩放镜像矩阵
            node.transform = Affine::new([-1.0, 0.0, 0.0, -1.0, 120.0, 90.0]);
            node.width = 80.0;
            node.height = 30.0;
            assert!(sanitize_text_node_transform(node));
            let [a, b, c, d, _, _] = node.transform.as_coeffs();
            assert!(
                a * d - b * c > 0.0,
                "text transform determinant must be positive"
            );
            assert!(a > 0.0 && d > 0.0, "text must not be mirrored");
            assert!(node.width >= 16.0 && node.height >= 16.0);
        }
    }

    #[test]
    fn shape_resize_preserves_stroke_weight_and_corner_radius() {
        let mut s = Session::new();
        add_shape_annotation(
            &mut s,
            &json!({"x": 10.0, "y": 10.0, "width": 100.0, "height": 60.0, "color": "#EF4444", "strokeWidth": 4.0, "cornerRadius": 8.0}),
            false,
        )
        .unwrap();
        let page = s.page().unwrap();
        let rect_id = *s
            .doc()
            .unwrap()
            .node(page)
            .unwrap()
            .children
            .last()
            .unwrap();
        let node = s.doc_mut().unwrap().node_mut(rect_id).unwrap();
        let orig_radii = node.corners.radii;
        // 模拟引擎非等比缩放把边框粗细和缩放矩阵拉变形
        node.transform = Affine::new([2.5, 0.0, 0.0, 0.5, 10.0, 10.0]);
        node.stroke.weight = 10.0;
        node.corners.radii = [20.0; 4];

        preserve_shape_stroke_and_radius(node, 4.0, Some(orig_radii));
        assert!((node.stroke.weight - 4.0).abs() < 1e-4);
        assert_eq!(node.corners.radii, orig_radii);
        assert!((node.width - 250.0).abs() < 1e-3);
        assert!((node.height - 30.0).abs() < 1e-3);
    }

    #[test]
    fn beautify_applies_rounded_corners_border_and_shadow() {
        use storage::capture_presets::{CaptureBeautifyConfig, CaptureBorderMode};
        let src = RgbaImage::from_pixel(64, 48, image::Rgba([200, 100, 50, 255]));

        // 1. 圆角裁剪：四角像素应变为透明，中心保持不透明
        let rounded_cfg = CaptureBeautifyConfig {
            rounded_enabled: true,
            corner_radius: 12,
            effect_mode: CaptureBorderMode::None,
            ..Default::default()
        };
        let rounded = apply_capture_beautify_rgba(src.clone(), &rounded_cfg, 1.0);
        assert_eq!(rounded.get_pixel(0, 0).0[3], 0);
        assert_eq!(rounded.get_pixel(32, 24).0[3], 255);

        // 2. 边框模式：尺寸外扩且边缘像素呈现边框色
        let border_cfg = CaptureBeautifyConfig {
            rounded_enabled: false,
            effect_mode: CaptureBorderMode::Border,
            strength: 50,
            color: "#3B82F6".into(),
            ..Default::default()
        };
        let bordered = apply_capture_beautify_rgba(src.clone(), &border_cfg, 1.0);
        assert!(bordered.width() > 64 && bordered.height() > 48);
        assert_eq!(bordered.get_pixel(0, 0).0, [0x3B, 0x82, 0xF6, 255]);

        // 3. 阴影模式：画布外扩并包含半透明阴影晕染
        let shadow_cfg = CaptureBeautifyConfig {
            rounded_enabled: true,
            corner_radius: 8,
            effect_mode: CaptureBorderMode::Shadow,
            strength: 50,
            color: "#000000".into(),
            ..Default::default()
        };
        let shadowed = apply_capture_beautify_rgba(src, &shadow_cfg, 1.0);
        assert!(shadowed.width() > 64 && shadowed.height() > 48);
        assert!(shadowed.pixels().any(|p| p.0[3] > 0 && p.0[3] < 255));
    }
}
