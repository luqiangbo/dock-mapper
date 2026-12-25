//! 贴图上按住 Alt 呼出的高对比取色放大镜与相对坐标（P05）。
//!
//! 通过宿主注册的格式化回调复用 `storage::color_format` 自定义模板引擎，
//! 保持 `platform-win32` 零依赖 `storage` / `gpui` / `figcraft`。

use std::sync::{Arc, RwLock};

type ColorFormatterFn = dyn Fn([u8; 3], usize) -> (String, String, usize) + Send + Sync;

static PIN_COLOR_FORMATTER: RwLock<Option<Arc<ColorFormatterFn>>> = RwLock::new(None);

/// 注册贴图取色格式化器：`fn(rgb, format_index) -> (format_name, formatted_value, total_enabled_formats)`。
pub fn register_pin_color_formatter<F>(formatter: F)
where
    F: Fn([u8; 3], usize) -> (String, String, usize) + Send + Sync + 'static,
{
    if let Ok(mut guard) = PIN_COLOR_FORMATTER.write() {
        *guard = Some(Arc::new(formatter));
    }
}

/// 按当前格式索引格式化贴图采样色值，返回 `(格式名, 格式化色值, 可用格式总数)`。
pub fn format_pin_loupe_color(rgb: [u8; 3], format_index: usize) -> (String, String, usize) {
    if let Ok(guard) = PIN_COLOR_FORMATTER.read() {
        if let Some(f) = guard.as_ref() {
            return f(rgb, format_index);
        }
    }
    let builtins: [(&str, String); 3] = [
        ("#HEX", format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])),
        ("RGB", format!("rgb({}, {}, {})", rgb[0], rgb[1], rgb[2])),
        ("HEX", format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])),
    ];
    let idx = format_index % builtins.len();
    (builtins[idx].0.into(), builtins[idx].1.clone(), builtins.len())
}

/// 从贴图 RGBA 缓冲中以 `(center_x, center_y)` 为中心采样 11×11 像素块（超出边界自动钳制）。
pub fn sample_pin_patch_11x11(
    img: &image::RgbaImage,
    center_x: i32,
    center_y: i32,
) -> [[u8; 3]; 121] {
    let w = img.width().max(1) as i32;
    let h = img.height().max(1) as i32;
    let mut patch = [[0u8; 3]; 121];
    for dy in -5..=5 {
        let py = (center_y + dy).clamp(0, h - 1) as u32;
        for dx in -5..=5 {
            let px = (center_x + dx).clamp(0, w - 1) as u32;
            let p = img.get_pixel(px, py).0;
            let idx = ((dy + 5) * 11 + (dx + 5)) as usize;
            patch[idx] = [p[0], p[1], p[2]];
        }
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_formatter_and_patch_sampling_work() {
        let (name, val, count) = format_pin_loupe_color([4, 133, 247], 0);
        assert!(!name.is_empty());
        assert!(!val.is_empty());
        assert!(count >= 1);

        let mut img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        img.put_pixel(2, 2, image::Rgba([255, 0, 128, 255]));
        let patch = sample_pin_patch_11x11(&img, 2, 2);
        assert_eq!(patch[5 * 11 + 5], [255, 0, 128]);
        assert_eq!(patch[0], [10, 20, 30]);
    }
}
