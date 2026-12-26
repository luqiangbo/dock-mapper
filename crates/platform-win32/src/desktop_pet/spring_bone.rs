//! Second-order Verlet SpringBone physics for organic secondary motion
//! (tail whip/lag, ear flop/bounce) with torso capsule collision and teleport reset.
use glam::{Quat, Vec3};

#[derive(Debug, Clone, Copy)]
pub struct SphereCollider {
    pub center: Vec3,
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub struct SpringBone {
    pub bone_idx: usize,
    pub stiffness: f32,
    pub drag: f32,
    pub gravity: f32,
    pub max_angle: f32,
    pub length: f32,
    pub current_tip: Vec3,
    pub prev_tip: Vec3,
    pub initialized: bool,
}

impl SpringBone {
    pub fn new(bone_idx: usize, stiffness: f32, drag: f32, gravity: f32, max_angle: f32) -> Self {
        Self {
            bone_idx,
            stiffness,
            drag,
            gravity,
            max_angle,
            length: 0.25,
            current_tip: Vec3::ZERO,
            prev_tip: Vec3::ZERO,
            initialized: false,
        }
    }

    pub fn reset(&mut self) {
        self.initialized = false;
    }

    /// Integrate one bone tip in world space and return the world-space delta rotation
    /// needed to swing the bone from its animated rest tip to the simulated physical tip.
    pub fn step(
        &mut self,
        root_world: Vec3,
        rest_tip_world: Vec3,
        dt: f32,
        colliders: &[SphereCollider],
    ) -> Quat {
        let rest_vec = rest_tip_world - root_world;
        let len = rest_vec.length();
        if len < 0.005 {
            return Quat::IDENTITY;
        }
        self.length = len;
        if !self.initialized || (self.current_tip - rest_tip_world).length() > len * 5.0 {
            self.current_tip = rest_tip_world;
            self.prev_tip = rest_tip_world;
            self.initialized = true;
            return Quat::IDENTITY;
        }

        let dt = dt.clamp(0.0005, 0.05);
        // Frame-rate independent drag decay.
        let keep = (-self.drag * dt).exp();
        let velocity = (self.current_tip - self.prev_tip) * keep;
        let pull = (rest_tip_world - self.current_tip) * (self.stiffness * dt * dt);
        let grav = Vec3::new(0.0, -self.gravity * dt * dt, 0.0);

        let mut next = self.current_tip + velocity + pull + grav;

        // Enforce bone length constraint.
        let mut dir = (next - root_world).normalize_or_zero();
        let rest_dir = rest_vec / len;
        if dir.length_squared() < 0.5 {
            dir = rest_dir;
        }

        // Clamp maximum angular deflection relative to animated target.
        let dot = rest_dir.dot(dir).clamp(-1.0, 1.0);
        let angle = dot.acos();
        if angle > self.max_angle {
            let axis = rest_dir.cross(dir).normalize_or_zero();
            if axis.length_squared() > 0.5 {
                dir = Quat::from_axis_angle(axis, self.max_angle) * rest_dir;
            }
        }
        next = root_world + dir * len;

        // Push outside body colliders to prevent clipping into torso/rump.
        for c in colliders {
            let delta = next - c.center;
            let dist = delta.length();
            if dist < c.radius && dist > 1e-4 {
                next = c.center + (delta / dist) * c.radius;
                let pushed_dir = (next - root_world).normalize_or_zero();
                if pushed_dir.length_squared() > 0.5 {
                    next = root_world + pushed_dir * len;
                }
            }
        }

        self.prev_tip = self.current_tip;
        self.current_tip = next;

        let final_dir = (self.current_tip - root_world).normalize_or_zero();
        if final_dir.length_squared() > 0.5 {
            Quat::from_rotation_arc(rest_dir, final_dir)
        } else {
            Quat::IDENTITY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_bone_lags_behind_motion_preserves_length_and_respects_collider() {
        let mut sb = SpringBone::new(0, 180.0, 10.0, 0.2, 0.8);
        let root0 = Vec3::ZERO;
        let tip0 = Vec3::new(0.0, 0.0, -0.5);
        sb.step(root0, tip0, 0.016, &[]);
        // Sudden lateral shift of root should cause physical lag behind rest_tip.
        let root1 = Vec3::new(0.25, 0.0, 0.0);
        let tip1 = Vec3::new(0.25, 0.0, -0.5);
        let q = sb.step(root1, tip1, 0.016, &[]);
        assert!(q.is_finite());
        assert!(sb.current_tip.x < tip1.x, "tip must lag behind sudden root move");
        assert!(((sb.current_tip - root1).length() - 0.5).abs() < 0.001);

        // Teleport far away resets cleanly without exploding.
        let far_root = Vec3::new(50.0, 0.0, 0.0);
        let far_tip = Vec3::new(50.0, 0.0, -0.5);
        let q_reset = sb.step(far_root, far_tip, 0.016, &[]);
        assert!((q_reset.w - 1.0).abs() < 1e-4);

        // Collider beside the bone deflects the tip outside the sphere while keeping bone length.
        let collider = SphereCollider {
            center: Vec3::new(50.15, 0.0, -0.45),
            radius: 0.25,
        };
        sb.step(far_root, far_tip, 0.016, &[collider]);
        assert!((sb.current_tip - collider.center).length() >= collider.radius - 0.02);
        assert!(((sb.current_tip - far_root).length() - 0.5).abs() < 0.001);
    }
}
