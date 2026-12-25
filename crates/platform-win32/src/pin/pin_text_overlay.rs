//! 贴图内直接划选 OCR 文字与荧光笔/波浪线/直线/删除线高亮叠加（P07）。

use image::RgbaImage;

/// 贴图内识别到的单个 OCR 文本块（基于当前贴图基础像素坐标系）。
#[derive(Clone, Debug, PartialEq)]
pub struct PinOcrBlock {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub text: String,
}

/// 贴图文字高亮标记类型（P07）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinTextMarkKind {
    Highlighter,
    Wave,
    Underline,
    Strikeout,
}

impl PinTextMarkKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Highlighter => "荧光笔高亮",
            Self::Wave => "波浪线标记",
            Self::Underline => "下划线标记",
            Self::Strikeout => "删除线标记",
        }
    }
}

/// 落盘在贴图上的文字标记矩形（图像像素坐标）。
#[derive(Clone, Debug, PartialEq)]
pub struct PinTextMark {
    pub kind: PinTextMarkKind,
    pub rect_img: [f32; 4],
    pub color_rgba: [u8; 4],
}

/// 将贴图客户区坐标映射到图像像素坐标（考虑当前视口裁剪）。
pub fn client_to_image_px(
    cx: i32,
    cy: i32,
    client_w: i32,
    client_h: i32,
    img_w: u32,
    img_h: u32,
    vp: super::pin_viewport::NormalizedViewport,
) -> [f32; 2] {
    let fx = (cx as f64 / client_w.max(1) as f64).clamp(0.0, 1.0);
    let fy = (cy as f64 / client_h.max(1) as f64).clamp(0.0, 1.0);
    let ix = (vp.x + fx * vp.w) * img_w.max(1) as f64;
    let iy = (vp.y + fy * vp.h) * img_h.max(1) as f64;
    [ix as f32, iy as f32]
}

/// 判断图像像素坐标是否落在任一 OCR 文本块上（用于切换 I-Beam 光标）。
pub fn point_over_ocr_block(blocks: &[PinOcrBlock], pt: [f32; 2]) -> bool {
    blocks.iter().any(|b| {
        pt[0] >= b.x - 2.0
            && pt[0] <= b.x + b.width + 2.0
            && pt[1] >= b.y - 2.0
            && pt[1] <= b.y + b.height + 2.0
    })
}

fn char_weight(c: char) -> f32 {
    if c.is_ascii() { 1.0 } else { 2.0 }
}

fn slice_block_x(block: &PinOcrBlock, x0: f32, x1: f32) -> Option<(String, [f32; 4])> {
    let chars: Vec<char> = block.text.chars().collect();
    if chars.is_empty() || block.width <= 0.5 || block.height <= 0.5 {
        return None;
    }
    let lx = x0.min(x1).clamp(block.x, block.x + block.width);
    let rx = x0.max(x1).clamp(block.x, block.x + block.width);
    if rx - lx <= 0.5 {
        return None;
    }
    let f0 = ((lx - block.x) / block.width).clamp(0.0, 1.0);
    let f1 = ((rx - block.x) / block.width).clamp(0.0, 1.0);
    let total: f32 = chars.iter().map(|&c| char_weight(c)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut acc = 0.0_f32;
    let mut start = None;
    let mut end = 0usize;
    let mut sf = 0.0_f32;
    let mut ef = 0.0_f32;
    for (idx, &ch) in chars.iter().enumerate() {
        let cw = char_weight(ch);
        let c0 = acc / total;
        let c1 = (acc + cw) / total;
        let mid = (c0 + c1) * 0.5;
        if mid >= f0 && mid <= f1 {
            if start.is_none() {
                start = Some(idx);
                sf = c0;
            }
            end = idx + 1;
            ef = c1;
        }
        acc += cw;
    }
    let s = start?;
    if s >= end {
        return None;
    }
    let text: String = chars[s..end].iter().collect();
    let rect = [
        block.x + sf * block.width,
        block.y,
        ((ef - sf) * block.width).max(2.0),
        block.height,
    ];
    Some((text, rect))
}

fn sorted_blocks(blocks: &[PinOcrBlock]) -> Vec<&PinOcrBlock> {
    let mut items: Vec<&PinOcrBlock> = blocks.iter().filter(|b| !b.text.is_empty()).collect();
    items.sort_by(|a, b| {
        let ay = a.y + a.height * 0.5;
        let by = b.y + b.height * 0.5;
        let tol = a.height.min(b.height).max(8.0) * 0.5;
        if (ay - by).abs() <= tol {
            a.x.total_cmp(&b.x)
        } else {
            ay.total_cmp(&by)
        }
    });
    items
}

/// 全选贴图内全部识别文字（`Ctrl+A`）。
pub fn select_all_pin_ocr(blocks: &[PinOcrBlock]) -> (String, Vec<[f32; 4]>) {
    let items = sorted_blocks(blocks);
    let mut texts = Vec::with_capacity(items.len());
    let mut rects = Vec::with_capacity(items.len());
    for b in items {
        texts.push(b.text.clone());
        rects.push([b.x, b.y, b.width, b.height]);
    }
    (texts.join("\n"), rects)
}

/// 按鼠标起止拖拽点计算划选中的文字与高亮矩形列表（支持单行字符级切片与跨行连续选择）。
pub fn select_pin_ocr_drag(
    blocks: &[PinOcrBlock],
    start: [f32; 2],
    end: [f32; 2],
) -> (String, Vec<[f32; 4]>) {
    let items = sorted_blocks(blocks);
    if items.is_empty() {
        return (String::new(), Vec::new());
    }
    let (top_pt, bot_pt) =
        if start[1] < end[1] || ((start[1] - end[1]).abs() < 1.0 && start[0] <= end[0]) {
            (start, end)
        } else {
            (end, start)
        };
    let min_x = start[0].min(end[0]);
    let max_x = start[0].max(end[0]);
    let min_y = start[1].min(end[1]);
    let max_y = start[1].max(end[1]);

    let hits: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, b)| b.y + b.height >= min_y && b.y <= max_y)
        .map(|(i, _)| i)
        .collect();
    if hits.is_empty() {
        return (String::new(), Vec::new());
    }
    let is_single_line = hits.len() == 1 || {
        let a = items[hits[0]];
        let b = items[*hits.last().unwrap()];
        (a.y + a.height * 0.5 - (b.y + b.height * 0.5)).abs()
            <= a.height.min(b.height).max(8.0) * 0.5
    };
    let mut texts = Vec::new();
    let mut rects = Vec::new();
    if is_single_line {
        for &idx in &hits {
            let b = items[idx];
            if b.x + b.width < min_x || b.x > max_x {
                continue;
            }
            if let Some((t, r)) = slice_block_x(b, min_x, max_x) {
                texts.push(t);
                rects.push(r);
            }
        }
        return (texts.join(" "), rects);
    }
    let first = hits[0];
    let last = *hits.last().unwrap();
    for &idx in &hits {
        let b = items[idx];
        if idx == first {
            let x0 = top_pt[0].clamp(b.x, b.x + b.width);
            if let Some((t, r)) = slice_block_x(b, x0, b.x + b.width) {
                texts.push(t);
                rects.push(r);
            }
        } else if idx == last {
            let x1 = bot_pt[0].clamp(b.x, b.x + b.width);
            if let Some((t, r)) = slice_block_x(b, b.x, x1) {
                texts.push(t);
                rects.push(r);
            }
        } else {
            texts.push(b.text.clone());
            rects.push([b.x, b.y, b.width, b.height]);
        }
    }
    (texts.join("\n"), rects)
}

/// 将荧光笔/波浪线/下划线/删除线标记合成到 RGBA 图像上（纯 Rust，支持直接导出与显示）。
pub fn render_text_marks_onto_rgba(img: &mut RgbaImage, marks: &[PinTextMark]) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let blend_px = |img: &mut RgbaImage, x: i32, y: i32, c: [u8; 4]| {
        if x < 0 || y < 0 || x >= w || y >= h {
            return;
        }
        let dst = img.get_pixel_mut(x as u32, y as u32);
        let a = c[3] as f32 / 255.0;
        let inv = 1.0 - a;
        dst.0[0] = (c[0] as f32 * a + dst.0[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        dst.0[1] = (c[1] as f32 * a + dst.0[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        dst.0[2] = (c[2] as f32 * a + dst.0[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        dst.0[3] = dst.0[3].max(c[3]);
    };

    for m in marks {
        let x0 = (m.rect_img[0].floor() as i32).clamp(0, w);
        let y0 = (m.rect_img[1].floor() as i32).clamp(0, h);
        let x1 = ((m.rect_img[0] + m.rect_img[2]).ceil() as i32).clamp(0, w);
        let y1 = ((m.rect_img[1] + m.rect_img[3]).ceil() as i32).clamp(0, h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        match m.kind {
            PinTextMarkKind::Highlighter => {
                for y in y0..y1 {
                    for x in x0..x1 {
                        blend_px(img, x, y, m.color_rgba);
                    }
                }
            }
            PinTextMarkKind::Underline => {
                let thickness = ((y1 - y0) / 10).clamp(2, 4);
                let ly0 = (y1 - thickness).max(y0);
                for y in ly0..y1 {
                    for x in x0..x1 {
                        blend_px(img, x, y, m.color_rgba);
                    }
                }
            }
            PinTextMarkKind::Strikeout => {
                let thickness = ((y1 - y0) / 10).clamp(2, 4);
                let mid = (y0 + y1) / 2;
                let ly0 = (mid - thickness / 2).max(y0);
                let ly1 = (ly0 + thickness).min(y1);
                for y in ly0..ly1 {
                    for x in x0..x1 {
                        blend_px(img, x, y, m.color_rgba);
                    }
                }
            }
            PinTextMarkKind::Wave => {
                let base_y = (y1 - 2).max(y0) as f32;
                let amp = ((y1 - y0) as f32 * 0.1).clamp(1.5, 3.0);
                for x in x0..x1 {
                    let phase = (x - x0) as f32 * 0.65;
                    let cy = (base_y + phase.sin() * amp).round() as i32;
                    for dy in -1..=1 {
                        blend_px(img, x, cy + dy, m.color_rgba);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_drag_selection_and_highlighter_marks_work() {
        let blocks = vec![
            PinOcrBlock {
                x: 10.0,
                y: 10.0,
                width: 100.0,
                height: 20.0,
                text: "HelloWorld".into(),
            },
            PinOcrBlock {
                x: 10.0,
                y: 36.0,
                width: 100.0,
                height: 20.0,
                text: "SecondLine".into(),
            },
        ];
        assert!(point_over_ocr_block(&blocks, [20.0, 20.0]));
        assert!(!point_over_ocr_block(&blocks, [200.0, 200.0]));

        let (sel, rects) = select_pin_ocr_drag(&blocks, [10.0, 20.0], [60.0, 20.0]);
        assert_eq!(sel, "Hello");
        assert_eq!(rects.len(), 1);

        let (all, all_rects) = select_all_pin_ocr(&blocks);
        assert_eq!(all, "HelloWorld\nSecondLine");
        assert_eq!(all_rects.len(), 2);

        let mut img = RgbaImage::from_pixel(120, 70, image::Rgba([255, 255, 255, 255]));
        render_text_marks_onto_rgba(
            &mut img,
            &[
                PinTextMark {
                    kind: PinTextMarkKind::Highlighter,
                    rect_img: [10.0, 10.0, 50.0, 20.0],
                    color_rgba: [250, 204, 21, 110],
                },
                PinTextMark {
                    kind: PinTextMarkKind::Wave,
                    rect_img: [10.0, 36.0, 50.0, 20.0],
                    color_rgba: [239, 68, 68, 220],
                },
            ],
        );
        assert_ne!(img.get_pixel(20, 20).0, [255, 255, 255, 255]);
    }
}
