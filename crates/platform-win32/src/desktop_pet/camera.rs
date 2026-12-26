//! Shared camera basis for GPU geometry, bone overlays and ground-plane pursuit.
//! Screen right × screen up points towards the viewer. D3D depth decreases in
//! that direction; flipping only the Z term exposes the far/underside surfaces.
pub const ELEVATION_SIN: f64 = 0.374606593415912; // 22 degrees above the ground.
pub const ELEVATION_COS: f64 = 0.9271838545667874;
pub const GPU_BASIS: [f32; 4] = [ELEVATION_SIN as f32, ELEVATION_COS as f32, 0.035, 0.0];

/// Screen X, screen Y (downwards), and D3D depth before scaling/anchoring.
#[cfg(test)]
pub fn project(position: [f32; 3], heading: f32) -> [f32; 3] {
    let (s, c) = heading.sin_cos();
    let x = c * position[0] + s * position[2];
    let z = -s * position[0] + c * position[2];
    let [elevation_sin, elevation_cos, depth_scale, _] = GPU_BASIS;
    [
        x,
        z * elevation_sin - position[1] * elevation_cos,
        0.5 - (z * elevation_cos + position[1] * elevation_sin) * depth_scale,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearer_points_on_the_same_camera_ray_win_the_depth_test() {
        // Two points project to the same pixel. The upper, viewer-facing point
        // must occlude the far one, rather than reveal the dog's belly through its back.
        for heading in [0.0_f32, 0.8, 1.6, 3.14] {
            let (s, c) = heading.sin_cos();
            let point = |distance: f32| {
                [
                    -s * GPU_BASIS[1] * distance,
                    GPU_BASIS[0] * distance,
                    c * GPU_BASIS[1] * distance,
                ]
            };
            let near = project(point(1.0), heading);
            let far = project(point(-1.0), heading);
            assert!((near[0] - far[0]).abs() < 1e-6);
            assert!((near[1] - far[1]).abs() < 1e-6);
            assert!(near[2] < far[2]);
        }
    }
    #[test]
    fn height_projects_up_and_ground_forward_projects_down() {
        assert!(project([0.0, 1.0, 0.0], 0.0)[1] < 0.0);
        assert!(project([0.0, 0.0, 1.0], 0.0)[1] > 0.0);
    }
}
