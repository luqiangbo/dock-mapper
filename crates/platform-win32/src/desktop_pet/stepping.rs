//! Procedural 4-leg stepping controller (`Planted` <-> parabolic `Stepping` arc).
//! Operates directly in world space from the actual live shoulder/hip ground projections
//! so all four paws naturally keep up with tight turns, C-bends, and tail-chasing spins.
use glam::{Quat, Vec3};

#[derive(Debug, Clone, Copy)]
enum FootState {
    Planted(Vec3),
    Stepping {
        from: Vec3,
        to: Vec3,
        t: f32,
        duration: f32,
        height: f32,
    },
}

pub struct SteppingRig {
    feet: [FootState; 4],
    initialized: bool,
    last_center: Vec3,
}

impl SteppingRig {
    pub fn new() -> Self {
        Self {
            feet: [FootState::Planted(Vec3::ZERO); 4],
            initialized: false,
            last_center: Vec3::ZERO,
        }
    }

    pub fn reset(&mut self) {
        self.initialized = false;
    }

    /// Advance all 4 feet in world space given each foot's current live ideal world position
    /// (`ideals_world`), the spin center (`center_world`), and body `angular_vel`.
    /// Returns the 4 desired **world-space** foot positions.
    pub fn update(
        &mut self,
        ideals_world: [Vec3; 4],
        center_world: Vec3,
        angular_vel: f32,
        dt: f32,
        step_distance: f32,
        step_height: f32,
        step_duration: f32,
    ) -> [Vec3; 4] {
        let dt = dt.clamp(0.0005, 0.08);

        if !self.initialized || (center_world - self.last_center).length() > 6.0 {
            for i in 0..4 {
                self.feet[i] = FootState::Planted(ideals_world[i]);
            }
            self.initialized = true;
            self.last_center = center_world;
        }
        self.last_center = center_world;

        for foot in &mut self.feet {
            if let FootState::Stepping {
                to,
                t,
                duration,
                ..
            } = foot
            {
                *t += dt / (*duration).max(0.04);
                if *t >= 1.0 {
                    *foot = FootState::Planted(*to);
                }
            }
        }

        // Diagonal gait balance: avoid lifting two same-side legs simultaneously.
        let stepping = self.feet.map(|f| matches!(f, FootState::Stepping { .. }));
        let lead_angle = (angular_vel * step_duration * 0.55).clamp(-0.65, 0.65);
        let lead_rot = Quat::from_rotation_y(lead_angle);

        for i in 0..4 {
            let FootState::Planted(planted) = self.feet[i] else {
                continue;
            };
            let ideal = ideals_world[i];
            let err = (ideal - planted).length();
            let same_side_peer = match i {
                0 => 2,
                1 => 3,
                2 => 0,
                _ => 1,
            };
            let peer_stepping = stepping[same_side_peer];
            if err > step_distance && (!peer_stepping || err > step_distance * 1.75) {
                let rel = ideal - center_world;
                let mut target = center_world + lead_rot * rel;
                target.y = ideal.y;
                self.feet[i] = FootState::Stepping {
                    from: planted,
                    to: target,
                    t: 0.0,
                    duration: step_duration,
                    height: step_height,
                };
            }
        }

        let mut out = [Vec3::ZERO; 4];
        for i in 0..4 {
            out[i] = match self.feet[i] {
                FootState::Planted(p) => p,
                FootState::Stepping {
                    from,
                    to,
                    t,
                    height,
                    ..
                } => {
                    let s = t.clamp(0.0, 1.0);
                    let smooth = s * s * (3.0 - 2.0 * s);
                    let lift = 4.0 * height * s * (1.0 - s);
                    from.lerp(to, smooth) + Vec3::Y * lift
                }
            };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spinning_in_place_triggers_alternating_parabolic_steps() {
        let rest = [
            Vec3::new(0.33, 0.21, 1.05),
            Vec3::new(-0.33, 0.21, 1.05),
            Vec3::new(0.37, 0.20, -1.02),
            Vec3::new(-0.37, 0.20, -1.02),
        ];
        let mut rig = SteppingRig::new();
        let mut lifted = [false; 4];
        let mut max_lift = 0.0_f32;
        for step in 0..90 {
            let t = step as f32 / 60.0;
            let yaw = t * std::f32::consts::TAU;
            let rot = Quat::from_rotation_y(yaw);
            let ideals = rest.map(|r| rot * r);
            let world = rig.update(
                ideals,
                Vec3::ZERO,
                std::f32::consts::TAU,
                1.0 / 60.0,
                0.32,
                0.28,
                0.14,
            );
            for i in 0..4 {
                assert!(world[i].is_finite());
                if world[i].y > rest[i].y + 0.05 {
                    lifted[i] = true;
                    max_lift = max_lift.max(world[i].y - rest[i].y);
                }
            }
        }
        assert!(lifted.iter().all(|v| *v), "all 4 paws must step during a 360 spin");
        assert!(max_lift > 0.15, "steps must lift cleanly in an arc");
    }
}
