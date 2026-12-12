use crate::protocol::{RectF, ViewportState};
use figcraft_render::View;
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
        let r = compute_reprojection_rect(&r, ViewportState { zoom: 2.0, ..vp });
        assert_eq!(
            r,
            RectF {
                x: 0.5,
                y: 1.0,
                w: 2000.0,
                h: 1000.0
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
}
