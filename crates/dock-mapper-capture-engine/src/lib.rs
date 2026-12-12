//! Craft screenshot backend: annotation state, transactions, geometry and output.
//! GPUI and native Windows operations are supplied by host adapters.
//! The compatible Annotation representation remains the active editing model;
//! the exported FigCraft Document types are available for subsequent model migration.
pub use figcraft_color as color;
pub use figcraft_doc as document;
pub use figcraft_geom as geometry;
pub use figcraft_pathops as pathops;
pub use figcraft_text as text;
pub mod raster;
pub mod interaction;
pub mod annotations;
pub mod platform_text;

#[cfg(test)]
mod tests {
    use super::document::{Document, NodeKind};

    #[test]
    fn craft_document_creates_rectangle_and_serializes_without_platform_state() {
        let mut document = Document::new("截图");
        let page = document.first_page().expect("initial page");
        let rectangle = document.create(page, NodeKind::Rectangle, "矩形", 10., 20., 120., 80.)
            .expect("create rectangle");
        let snapshot = document.clone();
        let encoded = serde_json::to_vec(&document).expect("serialize document");
        let restored: Document = serde_json::from_slice(&encoded).expect("restore document");
        assert_eq!(serde_json::to_value(&restored).unwrap(), serde_json::to_value(&snapshot).unwrap());
        assert!(String::from_utf8(encoded).unwrap().contains("矩形"));
        assert_ne!(rectangle, page);
    }

    #[test]
    fn craft_snapshot_keeps_original_geometry_and_unicode_when_document_changes() {
        use super::document::TextData;
        use super::geometry::Affine;
        let mut document = Document::new("截图");
        let page = document.first_page().unwrap();
        let rectangle = document.create(page, NodeKind::Rectangle, "矩形", 10., 20., 120., 80.).unwrap();
        let text = document.create(page, NodeKind::Text(TextData::new("中文🙂\nText").into()), "文字", 30., 40., 160., 60.).unwrap();
        let line = document.create(page, NodeKind::Line, "箭头基线", 10., 20., 120., 0.).unwrap();
        let before = document.clone();
        document.get_mut(rectangle).unwrap().transform = Affine::translate((200., 300.));
        assert_ne!(document.get(rectangle).unwrap().transform, before.get(rectangle).unwrap().transform);
        assert_eq!(before.get(text).unwrap().kind.text().unwrap().characters, "中文🙂\nText");
        assert!(super::document::geometry::shape_path(document.get(line).unwrap()).is_some());
        assert!(super::document::geometry::shape_path(document.get(rectangle).unwrap()).is_some());
        document = before.clone();
        assert_eq!(document.get(rectangle).unwrap().transform, before.get(rectangle).unwrap().transform);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn craft_outlines_render_rectangle_sharp_arrow_and_real_chinese_to_png() {
        use super::document::{StrokeCap, StrokeProps, TextData};
        use super::geometry::Affine;
        let fonts = std::path::PathBuf::from(std::env::var_os("WINDIR").expect("Windows directory")).join("Fonts");
        let font = ["msyh.ttc", "msyh.ttf", "simhei.ttf"].into_iter().map(|name| fonts.join(name)).find(|p| p.is_file()).expect("A Chinese system font is required for P0");
        let families = figcraft_text::load_font_bytes(std::fs::read(font).unwrap());
        let mut text = TextData::new("中文测试");
        text.style.font_family = families.first().expect("loaded font family").clone();
        text.style.font_size = 24.;
        let layout = figcraft_text::layout(&text, None, None);
        assert_eq!(layout.glyphs.len(), 4);
        assert!(layout.glyphs.iter().all(|g| g.gid != 0 && !g.path().elements().is_empty()));
        let mut document = Document::new("P0");
        let page = document.first_page().unwrap();
        let rect = document.create(page, NodeKind::Rectangle, "矩形", 10., 10., 80., 50.).unwrap();
        let line = document.create(page, NodeKind::Line, "单尖箭头", 20., 90., 150., 0.).unwrap();
        let rectangle = super::document::geometry::shape_path(document.get(rect).unwrap()).unwrap();
        let line_path = super::document::geometry::shape_path(document.get(line).unwrap()).unwrap();
        let arrow = figcraft_pathops::stroke_outline(&line_path, &StrokeProps { weight: 3., cap_end: StrokeCap::TriangleArrow, ..Default::default() }, false);
        assert!(arrow.elements().len() > line_path.elements().len());
        let mut paths = vec![(document.get(rect).unwrap().transform * rectangle, [245, 34, 45, 128]),
            (document.get(line).unwrap().transform * arrow, [245, 34, 45, 255])];
        paths.extend(layout.glyphs.iter().map(|g| (Affine::translate((20., 120.)) * g.path(), [0, 0, 0, 255])));
        let png = super::raster::png(240, 180, &paths).unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        // Converting through 8-bit premultiplied RGBA can round RGB by one level.
        let pixel = image.get_pixel(30, 30).0;
        for (actual, expected) in pixel[..3].iter().zip([245_u8, 34, 45]) {
            assert!(actual.abs_diff(expected) <= 1);
        }
        assert_eq!(pixel[3], 128);
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert!(image.enumerate_pixels().any(|(_, y, p)| y >= 120 && p.0[3] > 0));
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/craft-p0-outlines.png");
        std::fs::write(output, png).unwrap();
    }
}
