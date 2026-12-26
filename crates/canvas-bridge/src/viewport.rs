use crate::protocol::{RectF, RenderBackground, ViewportState};
use figcraft_render::View;

/// 滚轮缩放/平移停止后触发全分辨率清晰重绘的防抖延时（毫秒）。
pub const SETTLE_FULL_RENDER_MS: u64 = 55;
/// 连续缩放期间允许提交中间 LOD 帧的最小间隔（毫秒），防止每格滚轮都阻塞光栅化。
pub const ZOOM_INTERACTIVE_THROTTLE_MS: u64 = 32;
/// 连续缩放期间触发中间 LOD 重绘的倍率漂移阈值（低于此值全程纯 GPU 重投影零 CPU 开销）。
pub const ZOOM_REPROJECT_DRIFT_RATIO: f32 = 1.25;
/// 连续平移期间允许提交局部条带重绘的最小间隔（毫秒，拉升至 60Hz 响应）。
pub const PAN_INTERACTIVE_THROTTLE_MS: u64 = 16;

pub fn compute_reprojection_rect(rendered: &View, current: ViewportState) -> RectF {
    let zoom = current.zoom as f64;
    RectF {
        x: ((rendered.origin.0 - current.origin_world[0] as f64) * zoom) as f32,
        y: ((rendered.origin.1 - current.origin_world[1] as f64) * zoom) as f32,
        w: (rendered.width as f64 / rendered.scale * zoom) as f32,
        h: (rendered.height as f64 / rendered.scale * zoom) as f32,
    }
}

pub fn accept_generation(frame: u64, requested: u64, applied: u64) -> bool {
    frame <= requested && frame > applied
}

/// 判断滚轮缩放期间是否需要向后台提交一次中间 LOD 光栅化；
/// 返回 `false` 时仅在 GPUI 绘制阶段即时重投影现有 GPU 纹理，待停手 80ms 后再执行一次全分辨率清晰重绘。
pub fn should_submit_interactive_zoom(
    rendered_zoom: Option<f32>,
    current_zoom: f32,
    elapsed_since_last_submit_ms: Option<u64>,
) -> bool {
    let Some(rz) = rendered_zoom.filter(|z| z.is_finite() && *z > 0.0) else {
        return true;
    };
    if !current_zoom.is_finite() || current_zoom <= 0.0 {
        return false;
    }
    if elapsed_since_last_submit_ms.is_some_and(|ms| ms < ZOOM_INTERACTIVE_THROTTLE_MS) {
        return false;
    }
    let ratio = (current_zoom / rz).max(rz / current_zoom);
    ratio >= ZOOM_REPROJECT_DRIFT_RATIO
}

/// 判断平移期间是否需要向后台提交局部增量重绘（高频事件节流，防止无谓堆积）。
pub fn should_submit_interactive_pan(
    has_rendered_frame: bool,
    elapsed_since_last_submit_ms: Option<u64>,
) -> bool {
    if !has_rendered_frame {
        return true;
    }
    elapsed_since_last_submit_ms.is_none_or(|ms| ms >= PAN_INTERACTIVE_THROTTLE_MS)
}

/// 解析工作台画布容器底色（永远与文档当前 Page 背景或当前浅/深主题一致，避免缩放露黑底）。
pub fn resolve_canvas_backdrop_rgb(
    background: RenderBackground,
    page_bg_rgba: Option<[u8; 4]>,
    fallback_rgb: u32,
) -> u32 {
    let blend_over = |[r, g, b, a]: [u8; 4], base: u32| -> u32 {
        if a == 0 {
            return base;
        }
        if a == 255 {
            return ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        }
        let br = ((base >> 16) & 0xFF) as u32;
        let bg = ((base >> 8) & 0xFF) as u32;
        let bb = (base & 0xFF) as u32;
        let alpha = a as u32;
        let inv = 255 - alpha;
        let or = (r as u32 * alpha + br * inv + 127) / 255;
        let og = (g as u32 * alpha + bg * inv + 127) / 255;
        let ob = (b as u32 * alpha + bb * inv + 127) / 255;
        (or << 16) | (og << 8) | ob
    };

    match background {
        RenderBackground::SolidRgba8(rgba) => blend_over(rgba, fallback_rgb),
        RenderBackground::PageDefault => match page_bg_rgba {
            Some(rgba) => blend_over(rgba, fallback_rgb),
            None => fallback_rgb,
        },
        RenderBackground::Transparent => fallback_rgb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reprojection_uses_actual_pixel_aligned_view_and_dpi() {
        let r = View {
            origin: (100.25, 50.5),
            scale: 2.0,
            width: 2000,
            height: 1000,
        };
        let vp = ViewportState {
            origin_world: [100.0, 50.0],
            zoom: 1.0,
            viewport_px: [1500, 750],
            scale_factor: 1.5,
        };
        assert_eq!(
            compute_reprojection_rect(&r, vp),
            RectF {
                x: 0.25,
                y: 0.5,
                w: 1000.0,
                h: 500.0
            }
        );
        let r_zoom_in = compute_reprojection_rect(&r, ViewportState { zoom: 2.0, ..vp });
        assert_eq!(
            r_zoom_in,
            RectF {
                x: 0.5,
                y: 1.0,
                w: 2000.0,
                h: 1000.0
            }
        );
        // 缩小至 50% 时旧纹理居中缩小，尺寸仍保持有效正值用于即时重投影
        let r_zoom_out = compute_reprojection_rect(&r, ViewportState { zoom: 0.5, ..vp });
        assert_eq!(
            r_zoom_out,
            RectF {
                x: 0.125,
                y: 0.25,
                w: 500.0,
                h: 250.0
            }
        );
    }

    #[test]
    fn stale_generation_is_rejected() {
        assert!(accept_generation(2, 3, 1));
        assert!(!accept_generation(2, 3, 2));
        assert!(!accept_generation(4, 3, 1));
        assert!(!accept_generation(3, 3, 3));
        assert!(accept_generation(4, 4, 3));
    }

    #[test]
    fn interactive_zoom_and_pan_throttle_avoids_per_tick_cpu_rasterization() {
        // 无首帧时必须立即渲染
        assert!(should_submit_interactive_zoom(None, 1.0, None));
        assert!(should_submit_interactive_pan(false, Some(5)));

        // 小幅滚轮缩放（1.0 -> 1.15）全程依赖 GPU 即时重投影，不触发中间 CPU 光栅化
        assert!(!should_submit_interactive_zoom(Some(1.0), 1.15, Some(100)));
        // 高频连续滚轮（距离上次提交仅 20ms）即使倍率变化大也被节流保护
        assert!(!should_submit_interactive_zoom(Some(1.0), 2.0, Some(20)));
        // 超过节流窗口且倍率漂移 >= 1.35x 时允许一次中间 LOD 刷新
        assert!(should_submit_interactive_zoom(Some(1.0), 1.4, Some(80)));
        assert!(should_submit_interactive_zoom(Some(1.0), 0.7, Some(80)));

        // 平移同样节流
        assert!(!should_submit_interactive_pan(true, Some(10)));
        assert!(should_submit_interactive_pan(true, Some(40)));
    }

    #[test]
    fn canvas_backdrop_follows_page_color_or_theme_fallback_never_black() {
        let light_fallback = 0xF3F4F6;
        // 默认页白色 #FFFFFF 直接匹配页面背景
        assert_eq!(
            resolve_canvas_backdrop_rgb(
                RenderBackground::PageDefault,
                Some([255, 255, 255, 255]),
                light_fallback
            ),
            0xFFFFFF
        );
        // 透明页回退至主题画布柔和底色，绝不露出纯黑
        assert_eq!(
            resolve_canvas_backdrop_rgb(
                RenderBackground::PageDefault,
                Some([0, 0, 0, 0]),
                light_fallback
            ),
            light_fallback
        );
        assert_eq!(
            resolve_canvas_backdrop_rgb(RenderBackground::Transparent, None, 0x1E222B),
            0x1E222B
        );
    }
}
