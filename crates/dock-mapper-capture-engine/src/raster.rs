//! CPU outline compositor: accepts positioned Craft paths in image pixels.
use figcraft_geom::BezPath;
use std::io::Cursor;
use image::Pixel;
use figcraft_geom::Shape;

#[path = "../../../third_party/figcraft-core/render_functions.rs"]
mod upstream;

/// Composite a positioned Craft outline in bounded tiles, preserving crop alpha.
pub fn paint_outline(image: &mut image::RgbaImage, path: &BezPath, color: [u8; 4]) -> Result<(), String> {
    let bounds = path.bounding_box();
    if ![bounds.x0, bounds.y0, bounds.x1, bounds.y1].iter().all(|v| v.is_finite()) {
        return Err("Non-finite Craft outline bounds".into());
    }
    let left = bounds.x0.floor().max(0.).min(image.width() as f64) as u32;
    let top = bounds.y0.floor().max(0.).min(image.height() as f64) as u32;
    let right = bounds.x1.ceil().max(0.).min(image.width() as f64) as u32;
    let bottom = bounds.y1.ceil().max(0.).min(image.height() as f64) as u32;
    for y in (top..bottom).step_by(256) {
        for x in (left..right).step_by(1024) {
            let local = figcraft_geom::Affine::translate((-(x as f64), -(y as f64))) * path.clone();
            let tile = rgba((right - x).min(1024), (bottom - y).min(256), &[(local, color)])?;
            for (tx, ty, pixel) in tile.enumerate_pixels() {
                image.get_pixel_mut(x + tx, y + ty).blend(pixel);
            }
        }
    }
    Ok(())
}

/// Rasterize ordered solid outlines; unsupported paths and invalid sizes are errors.
/// Higher-level annotation and output state is handled by the annotations module.
pub fn png(width: u32, height: u32, paths: &[(BezPath, [u8; 4])]) -> Result<Vec<u8>, String> {
    let rgba = rgba(width, height, paths)?;
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba).write_to(&mut output, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(output.into_inner())
}

pub fn rgba(width: u32, height: u32, paths: &[(BezPath, [u8; 4])]) -> Result<image::RgbaImage, String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_777_216 {
        return Err("P0 image exceeds the 16 megapixel limit".into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or("Cannot allocate P0 image")?;
    for (path, color) in paths {
        let path = upstream::ts_path(path).ok_or("Empty or invalid Craft outline")?;
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
        paint.anti_alias = true;
        pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
    }
    image::RgbaImage::from_raw(width, height, upstream::to_rgba8(&pixmap)).ok_or_else(|| "Invalid output pixels".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn craft_tiles_preserve_alpha_and_do_not_leave_a_seam() {
        let mut path = crate::geometry::BezPath::new();
        path.move_to((0., 0.)); path.line_to((1100., 0.));
        path.line_to((1100., 300.)); path.line_to((0., 300.)); path.close_path();
        let mut image = image::RgbaImage::new(1100, 300);
        super::paint_outline(&mut image, &path, [255, 0, 0, 128]).unwrap();
        for (x, y) in [(0, 0), (1023, 255), (1024, 256), (1099, 299)] {
            assert_eq!(image.get_pixel(x, y).0, [255, 0, 0, 128]);
        }
    }
}
