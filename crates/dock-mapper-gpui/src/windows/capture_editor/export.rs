//! Read-only projection of the community document into the existing output renderer.
use super::session::Crop;
use crate::windows::annotations::{
    decorate_output_rgba, rasterize_annotations_onto_crop, Annotation, AnnotationShape,
    OutputDecoration,
};
use dock_mapper_core::config::{AnnotationArrowType, AnnotationArrowhead};
use image::RgbaImage;
use snow_draw_engine as draw;

pub fn rgba(c: draw::ColorRgba8) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}
pub fn annotations(
    items: &[draw::SceneDisplayItem],
    scale: f64,
    skip: Option<draw::ElementId>,
) -> Result<Vec<Annotation>, String> {
    if !scale.is_finite() || scale <= 0. {
        return Err("截图缩放无效".into());
    }
    let d = scale as f32;
    let f = |v: f64| v as f32 / d;
    let mut result = Vec::new();
    for item in items {
        let (id, shape, color, stroke, opacity) = match item {
            draw::SceneDisplayItem::Rectangle(r) => {
                if r.rotation.abs() > 0.0001 {
                    return Err("原型尚不支持旋转矩形的导出".into());
                }
                (
                    r.id,
                    AnnotationShape::Rect {
                        x0: f(r.center_x - r.width / 2.),
                        y0: f(r.center_y - r.height / 2.),
                        x1: f(r.center_x + r.width / 2.),
                        y1: f(r.center_y + r.height / 2.),
                        round: false,
                    },
                    rgba(r.stroke),
                    f(r.stroke_width),
                    r.opacity,
                )
            }
            draw::SceneDisplayItem::Arrow(a) => {
                let (Some(first), Some(last)) = (a.points.first(), a.points.last()) else {
                    continue;
                };
                if a.arrow_type != draw::ArrowType::Straight || a.is_free_draw {
                    return Err("原型只支持直线单尖箭头".into());
                }
                (
                    a.id,
                    AnnotationShape::Arrow {
                        x0: f(first[0]),
                        y0: f(first[1]),
                        x1: f(last[0]),
                        y1: f(last[1]),
                        arrow_type: AnnotationArrowType::Sharp,
                        start_head: AnnotationArrowhead::None,
                        end_head: AnnotationArrowhead::Arrow,
                    },
                    rgba(a.stroke),
                    f(a.stroke_width),
                    a.opacity,
                )
            }
            draw::SceneDisplayItem::Text(t) => {
                if skip.is_some_and(|id| id.index == t.id.index && id.generation == t.id.generation)
                {
                    continue;
                }
                if t.rotation.abs() > 0.0001 {
                    return Err("原型尚不支持旋转文字的导出".into());
                }
                (
                    t.id,
                    AnnotationShape::Text {
                        x: f(t.center_x - t.width / 2.),
                        y: f(t.center_y - t.height / 2.),
                        content: t.text.clone(),
                        font_size: f(t.font_size),
                        font_family: t
                            .font_family
                            .clone()
                            .unwrap_or_else(|| "Microsoft YaHei UI".into()),
                        bold: t.bold,
                        backdrop: false,
                    },
                    rgba(t.color),
                    0.,
                    t.opacity,
                )
            }
            _ => return Err("社区画布包含首批原型尚不支持的对象".into()),
        };
        let mut annotation = Annotation::new(
            ((id.generation as u64) << 32) | id.index as u64,
            shape,
            color,
            stroke,
        );
        annotation.opacity = opacity as f32;
        result.push(annotation);
    }
    Ok(result)
}
pub fn pixels(
    bgra: &[u8],
    width: u32,
    height: u32,
    crop: Crop,
    scale: f64,
    scene: &[Annotation],
    decoration: OutputDecoration,
) -> Result<RgbaImage, String> {
    let [l, t, r, b] = crop;
    if l < 0
        || t < 0
        || r - l < 2
        || b - t < 2
        || r > width as i32
        || b > height as i32
        || bgra.len()
            < (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
    {
        return Err("截图选区或像素缓冲无效".into());
    }
    let mut out = RgbaImage::new((r - l) as u32, (b - t) as u32);
    for y in t..b {
        for x in l..r {
            let i = (y as usize * width as usize + x as usize) * 4;
            out.put_pixel(
                (x - l) as u32,
                (y - t) as u32,
                image::Rgba([bgra[i + 2], bgra[i + 1], bgra[i], 255]),
            );
        }
    }
    rasterize_annotations_onto_crop(&mut out, scene, l, t, scale as f32);
    Ok(decorate_output_rgba(out, decoration, scale as f32))
}
/// Cancellation is checked at both side-effect boundaries. A finished clipboard write
/// remains a partial success when the owning capture closes before history storage.
pub fn deliver_if_current(
    current: impl Fn() -> bool,
    primary: impl FnOnce() -> Result<(), String>,
    history: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    super::super::screenshot_output::run_output(
        || {
            if !current() {
                return Err("截图会话已结束，取消迟到的复制".into());
            }
            primary()
        },
        || {
            if !current() {
                return Err("截图会话已结束，未写入迟到的历史".into());
            }
            history()
        },
    )
}
#[cfg(test)]
mod tests {
    use super::super::session::{Session, Tool};
    use super::{annotations, pixels};
    use crate::windows::annotations::{AnnotationShape, OutputDecoration};
    #[test]
    fn engine_snapshot_preserves_physical_arrow_endpoints_in_export_at_each_dpi() {
        for scale in [1., 1.5, 2.] {
            let mut s = Session::new(400, 300, scale).unwrap();
            s.crop = Some([0, 0, 400, 300]);
            s.set_tool(Tool::Arrow).unwrap();
            s.down([30., 40.]).unwrap();
            s.moved([100., 80.], false, false).unwrap();
            s.up([100., 80.]).unwrap();
            let items = annotations(&s.scene().unwrap(), scale, None).unwrap();
            assert_eq!(items.len(), 1);
            match items[0].shape {
                AnnotationShape::Arrow { x0, y0, x1, y1, .. } => {
                    assert!((x0 - 30.).abs() < 1.);
                    assert!((y0 - 40.).abs() < 1.);
                    assert!((x1 - 100.).abs() < 1.);
                    assert!((y1 - 80.).abs() < 1.);
                }
                _ => panic!("arrow expected"),
            }
            let bgra = vec![255; 400 * 300 * 4];
            let image = pixels(
                &bgra,
                400,
                300,
                [10, 10, 350, 250],
                scale,
                &items,
                OutputDecoration::default(),
            )
            .unwrap();
            assert_eq!(image.dimensions(), (340, 240));
            assert!(image
                .pixels()
                .any(|p| p[0] > 200 && p[1] < 100 && p[2] < 100));
        }
    }
    #[test]
    fn invalid_snapshot_fails_without_touching_clipboard() {
        assert!(pixels(
            &[],
            100,
            100,
            [0, 0, 50, 50],
            1.,
            &[],
            OutputDecoration::default()
        )
        .is_err());
        assert!(pixels(
            &vec![0; 400],
            10,
            10,
            [-1, 0, 5, 5],
            1.,
            &[],
            OutputDecoration::default()
        )
        .is_err());
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::deliver_if_current;
    use std::cell::Cell;
    #[test]
    fn closed_capture_never_copies_and_close_after_copy_never_writes_history() {
        assert!(deliver_if_current(
            || false,
            || panic!("stale copy"),
            || panic!("stale history")
        )
        .is_err());
        let current = Cell::new(true);
        let copies = Cell::new(0);
        let partial = deliver_if_current(
            || current.get(),
            || {
                copies.set(copies.get() + 1);
                current.set(false);
                Ok(())
            },
            || panic!("history after close"),
        );
        assert!(partial.unwrap().is_some());
        assert_eq!(copies.get(), 1);
    }
}
