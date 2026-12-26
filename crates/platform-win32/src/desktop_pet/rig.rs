//! Small, bounded FABRIK correction for the actual two/three-segment dog limbs.
//! Original clip poses provide the bend plane and knee/hock side, not a world-axis pole.
use glam::Vec3;

pub fn solve(points: &mut [Vec3], target: Vec3) {
    if points.len() < 3 {
        return;
    }
    let root = points[0];
    let lengths = points
        .windows(2)
        .map(|p| p[0].distance(p[1]).max(0.001))
        .collect::<Vec<_>>();
    let reach = lengths.iter().sum::<f32>();
    let delta = target - root;
    let axis = delta.normalize_or_zero();
    if axis.length_squared() < 0.5 {
        return;
    }
    let mut guide = points[1] - root - axis * (points[1] - root).dot(axis);
    if guide.length_squared() < 0.00001 {
        guide =
            points[points.len() - 2] - root - axis * (points[points.len() - 2] - root).dot(axis);
    }
    if guide.length_squared() < 0.00001 {
        return;
    }
    let guide = guide.normalize();
    let sides = points
        .iter()
        .map(|p| (*p - root).dot(guide).signum())
        .collect::<Vec<_>>();
    // Soften unreachable targets instead of snapping the knee to a singular straight line.
    let target = root + axis * delta.length().min(reach * 0.985);
    let last = points.len() - 1;
    for _ in 0..12 {
        points[last] = target;
        for i in (0..last).rev() {
            points[i] =
                points[i + 1] + (points[i] - points[i + 1]).normalize_or_zero() * lengths[i];
        }
        points[0] = root;
        for i in 1..last {
            let v = points[i] - root;
            let mut bend = v.dot(guide);
            if sides[i] > 0.0 {
                bend = bend.max(0.008);
            } else if sides[i] < 0.0 {
                bend = bend.min(-0.008);
            }
            points[i] = root + axis * v.dot(axis) + guide * bend;
            // Ground-plane guard: prevent intermediate joints (knee/hock) from clipping underground.
            if points[i].y < 0.14 {
                points[i].y = 0.14;
            }
        }
        for i in 0..last {
            let mut direction = (points[i + 1] - points[i]).normalize_or_zero();
            if i > 0 {
                let previous = (points[i] - points[i - 1]).normalize_or_zero();
                let cosine = previous.dot(direction);
                if cosine < -0.94 {
                    let tangent = (direction - previous * cosine).normalize_or_zero();
                    direction = previous * (-0.94) + tangent * (1.0_f32 - 0.94_f32.powi(2)).sqrt();
                }
            }
            points[i + 1] = points[i] + direction * lengths[i];
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hind_knee_and_hock_keep_their_original_sides_and_bone_lengths() {
        let original = [
            Vec3::new(0.0, 1.68, -0.61),
            Vec3::new(0.0, 1.23, -0.32),
            Vec3::new(0.0, 0.59, -1.22),
            Vec3::new(0.0, 0.20, -1.02),
        ];
        for lift in [0.1, 0.3, 0.6, 0.9] {
            let mut p = original.map(|p| p - Vec3::Y * lift);
            solve(&mut p, original[3]);
            assert!(p.iter().all(|p| p.is_finite()));
            assert_eq!(p[0], original[0] - Vec3::Y * lift);
            for i in 0..3 {
                assert!(
                    (p[i].distance(p[i + 1]) - original[i].distance(original[i + 1])).abs()
                        < 0.0001
                );
            }
            assert!(p[1].z > p[2].z, "knee must remain in front of the hock");
        }
    }
    #[test]
    fn unreachable_target_does_not_stretch_or_flip_a_leg() {
        let mut p = [
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.6, -0.2),
            Vec3::ZERO,
        ];
        let length = p[0].distance(p[1]) + p[1].distance(p[2]);
        solve(&mut p, Vec3::new(0.0, -20.0, 0.0));
        assert!(p[0].distance(p[2]) < length);
        assert!(p[1].z < 0.0);
    }
    #[test]
    fn seated_hind_leg_tucks_forward_without_zigzag_or_floor_clip() {
        let mut p = [
            Vec3::new(0.374, 1.687 - 0.62, -0.612),
            Vec3::new(0.365, 1.233 - 0.62, -0.318),
            Vec3::new(0.380, 0.594 - 0.25, -1.226),
            Vec3::new(0.374, 0.204, -1.024),
        ];
        let lengths = p
            .windows(2)
            .map(|w| w[0].distance(w[1]))
            .collect::<Vec<_>>();
        let target = Vec3::new(0.374 + 0.10, 0.204, -1.024 + 0.62);
        solve(&mut p, target);
        assert!(p.iter().all(|v| v.is_finite()));
        for i in 0..3 {
            assert!((p[i].distance(p[i + 1]) - lengths[i]).abs() < 0.001);
        }
        assert!(p[1].z > p[2].z, "knee must stay in front of hock while seated");
        assert!(p[3].y >= 0.0, "seated paw must not sink below floor");
    }
}
