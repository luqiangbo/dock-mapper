use figcraft_doc::{NodeId, color::ImageScaleMode, color::Paint};
use figcraft_engine::{EngineError, Session};
use image::RgbaImage;
use serde::Deserialize;
use serde_json::{Value, json};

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

pub fn inject(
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
    s.grouped("Insert screenshot", |s| {
        let made = s.execute("frame.create", &json!({"name":"Screenshot", "x":origin[0],"y":origin[1],"width":image.width() as f32 / scale,"height":image.height() as f32 / scale,"props":{"clip":true}}))?;
        let id: NodeId = serde_json::from_value(made["id"].clone()).map_err(|e| EngineError::Other(e.to_string()))?;
        let doc = s.doc_mut()?;
        let (hash, _, _) = figcraft_engine::cmd::create::add_readable_image(doc, png.into_inner()).map_err(EngineError::Other)?;
        doc.get_mut(id)?.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        Ok(id)
    }).map_err(|e| e.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
