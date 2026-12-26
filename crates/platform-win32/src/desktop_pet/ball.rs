//! True 3D ground-rolling ball physics and multi-beat play choreography.
//! Preview loop: ball rolls in from afar (small -> normal) -> dog bats & plays on the ground
//! with per-cycle variation -> ball rolls away into the distance (normal -> small) -> loops!
use glam::{Quat, Vec3};

pub const BALL_RADIUS: f32 = 0.36;
const GRAVITY: f32 = 15.5;
const RESTITUTION: f32 = 0.62;
const GROUND_DRAG: f32 = 1.45;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallPose3D {
    /// Position relative to the dog's ground anchor in model-space world axes (before heading).
    pub pos: Vec3,
    /// Cumulative 3D rolling rotation.
    pub rot: Quat,
    /// Subtle perspective scale factor (kept realistic ~0.84..1.0 so it never looks like a shrink-ray).
    pub scale: f32,
    /// Smooth edge fade-in / fade-out opacity (0.0..1.0) when entering/exiting the scene.
    pub opacity: f32,
    /// Whether the ball is currently held in the dog's mouth socket.
    pub carried: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BallPhase {
    RollIn,
    PlayGround,
    RollOut,
    Wait,
}

pub struct BallSim {
    pub pos: Vec3,
    pub vel: Vec3,
    pub rot: Quat,
    pub carried: bool,
    pub phase: BallPhase,
    pub phase_time: f32,
}

impl Default for BallSim {
    fn default() -> Self {
        Self {
            pos: Vec3::new(0.0, BALL_RADIUS, 1.8),
            vel: Vec3::ZERO,
            rot: Quat::IDENTITY,
            carried: false,
            phase: BallPhase::RollIn,
            phase_time: 0.0,
        }
    }
}

impl BallSim {
    pub fn spawn_in_front(heading: f32, distance: f32) -> Self {
        let dir = Vec3::new(heading.sin(), 0.0, heading.cos());
        Self {
            pos: dir * distance + Vec3::Y * (BALL_RADIUS + 0.9),
            vel: Vec3::new(0.0, 1.2, 0.0),
            rot: Quat::IDENTITY,
            carried: false,
            phase: BallPhase::RollIn,
            phase_time: 0.0,
        }
    }

    pub fn kick(&mut self, impulse: Vec3) {
        self.carried = false;
        self.vel = impulse;
    }

    pub fn step_physics(&mut self, dt: f32) {
        if self.carried {
            return;
        }
        let dt = dt.clamp(0.0005, 0.05);
        self.vel.y -= GRAVITY * dt;
        self.pos += self.vel * dt;

        if self.pos.y < BALL_RADIUS {
            self.pos.y = BALL_RADIUS;
            if self.vel.y < -0.6 {
                self.vel.y = -self.vel.y * RESTITUTION;
            } else {
                self.vel.y = 0.0;
            }
            let keep = (-GROUND_DRAG * dt).exp();
            self.vel.x *= keep;
            self.vel.z *= keep;
        }

        let horiz = Vec3::new(self.vel.x, 0.0, self.vel.z);
        let speed = horiz.length();
        if speed > 0.01 {
            let axis = Vec3::Y.cross(horiz / speed).normalize_or_zero();
            if axis.length_squared() > 0.5 {
                let angle = speed * dt / BALL_RADIUS;
                self.rot = (Quat::from_axis_angle(axis, angle) * self.rot).normalize();
            }
        }
    }

    /// Ground-only 3D rolling play preview loop (5.8s per cycle, randomized direction per cycle):
    /// 0.00..1.35s RollIn:     rolls in on the ground from afar, growing small -> full size
    /// 1.35..4.25s PlayGround: dog bats & nudges ball back-and-forth on the ground
    /// 4.25..5.35s RollOut:    final bat sends ball rolling away, shrinking full -> small
    /// 5.35..5.80s Wait:       short pause before next ball rolls in from a new angle
    pub fn preview_sample(elapsed: f32, heading: f32) -> (Option<BallPose3D>, BallPhase, f32, f32) {
        let cycle = 5.8_f32;
        let round = (elapsed / cycle).floor().max(0.0) as u32;
        let t = elapsed.rem_euclid(cycle);

        // Deterministic pseudo-random variation per cycle so every round feels lively.
        let h1 = ((round.wrapping_mul(1103515245).wrapping_add(12345)) & 0xffff) as f32 / 65535.0;
        let h2 = ((round.wrapping_mul(2654435761).wrapping_add(97)) & 0xffff) as f32 / 65535.0;
        let in_side = if round % 2 == 0 { 1.0 } else { -1.0 } * (0.45 + 0.55 * h1);
        let out_side = -in_side.signum() * (0.35 + 0.65 * h2);

        let forward = Vec3::new(heading.sin(), 0.0, heading.cos());
        let right = Vec3::new(heading.cos(), 0.0, -heading.sin());

        if t < 1.35 {
            // Roll in naturally from outside the frame: mild perspective scale (0.84 -> 1.0),
            // smooth edge fade-in, and two gentle decaying bounces as it decelerates to a stop.
            let u = t / 1.35;
            let ease = 1.0 - (1.0 - u).powf(2.4);
            let dist = 8.4 * (1.0 - ease) + 1.55 * ease;
            let lat = in_side * 3.4 * (1.0 - ease);
            let scale = 0.84 + 0.16 * ease;
            let opacity = (u / 0.28).clamp(0.0, 1.0);
            let opacity = opacity * opacity * (3.0 - 2.0 * opacity);
            let hop = if u < 0.42 {
                ((u / 0.42) * std::f32::consts::PI).sin() * 0.46
            } else if u < 0.72 {
                (((u - 0.42) / 0.30) * std::f32::consts::PI).sin() * 0.16
            } else {
                0.0
            };
            let pos = forward * dist + right * lat + Vec3::Y * (BALL_RADIUS * scale + hop);
            let spin_axis = (right + forward * (in_side * 0.35)).normalize_or_zero();
            let rot = Quat::from_axis_angle(spin_axis, -ease * 13.5);
            let look_side = (lat / dist.max(0.5)).clamp(-0.65, 0.65);
            (
                Some(BallPose3D {
                    pos,
                    rot,
                    scale,
                    opacity,
                    carried: false,
                }),
                BallPhase::RollIn,
                u,
                look_side,
            )
        } else if t < 4.25 {
            // Play on the ground: 3 lively randomized bats/rolls in front of the dog.
            let u = (t - 1.35) / 2.90;
            let beat = u * 3.0;
            let seg = beat.floor() as u32;
            let f = beat.fract();
            let smooth = f * f * (3.0 - 2.0 * f);

            let (d0, l0, d1, l1) = match seg {
                0 => (1.55, 0.0, 2.15 + h1 * 0.45, -0.78 * in_side.signum()),
                1 => (
                    2.15 + h1 * 0.45,
                    -0.78 * in_side.signum(),
                    1.70 + h2 * 0.35,
                    0.82 * in_side.signum(),
                ),
                _ => (1.70 + h2 * 0.35, 0.82 * in_side.signum(), 1.60, 0.15 * out_side),
            };
            let dist = d0 + (d1 - d0) * smooth;
            let lat = l0 + (l1 - l0) * smooth;
            let hop = (f * std::f32::consts::PI).sin().powi(2) * 0.14;
            let pos = forward * dist + right * lat + Vec3::Y * (BALL_RADIUS + hop);
            let roll_angle = -13.5 + u * 11.0;
            let rot = (Quat::from_axis_angle(right, roll_angle)
                * Quat::from_axis_angle(forward, -lat * 2.2))
            .normalize();
            let look_side = (lat / dist.max(0.5)).clamp(-0.65, 0.65);
            (
                Some(BallPose3D {
                    pos,
                    rot,
                    scale: 1.0,
                    opacity: 1.0,
                    carried: false,
                }),
                BallPhase::PlayGround,
                u,
                look_side,
            )
        } else if t < 5.35 {
            // Final bat sends the ball rolling smoothly off-stage with subtle perspective (1.0 -> 0.84)
            // and soft fade-out near the edge instead of shrinking unnaturally.
            let u = (t - 4.25) / 1.10;
            let ease = u * (1.35 - 0.35 * u);
            let dist = 1.60 + 7.4 * ease;
            let lat = 0.15 * out_side + out_side * 3.0 * ease;
            let scale = (1.0 - 0.16 * ease).clamp(0.82, 1.0);
            let fade = ((1.0 - u) / 0.34).clamp(0.0, 1.0);
            let opacity = fade * fade * (3.0 - 2.0 * fade);
            let hop = if u < 0.40 {
                ((u / 0.40) * std::f32::consts::PI).sin() * 0.42
            } else if u < 0.68 {
                (((u - 0.40) / 0.28) * std::f32::consts::PI).sin() * 0.15
            } else {
                0.0
            };
            let pos = forward * dist + right * lat + Vec3::Y * (BALL_RADIUS * scale + hop);
            let rot = Quat::from_axis_angle(right, -2.5 + ease * 15.5);
            let look_side = (lat / dist.max(0.5)).clamp(-0.65, 0.65);
            (
                Some(BallPose3D {
                    pos,
                    rot,
                    scale,
                    opacity,
                    carried: false,
                }),
                BallPhase::RollOut,
                u,
                look_side,
            )
        } else {
            // Brief wait before the next ball rolls in from afar.
            let u = (t - 5.35) / 0.45;
            (None, BallPhase::Wait, u, 0.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ball_bounces_with_gravity_and_settles_on_ground() {
        let mut b = BallSim::spawn_in_front(0.0, 2.0);
        b.kick(Vec3::new(0.0, 5.5, 4.0));
        let mut max_y = 0.0_f32;
        for _ in 0..240 {
            b.step_physics(1.0 / 60.0);
            assert!(b.pos.is_finite() && b.rot.is_finite());
            assert!(b.pos.y >= BALL_RADIUS - 1e-4);
            max_y = max_y.max(b.pos.y);
        }
        assert!(max_y > BALL_RADIUS + 0.6, "kicked ball must arc upward");
        assert!(
            (b.pos.y - BALL_RADIUS).abs() < 0.05,
            "ball must settle back onto ground plane"
        );
    }

    #[test]
    fn preview_play_rolls_in_plays_on_ground_and_rolls_out_without_head_carry() {
        let (b_in, p_in, _, _) = BallSim::preview_sample(0.15, 0.0);
        let (b_play, p_play, _, _) = BallSim::preview_sample(2.5, 0.0);
        let (b_out, p_out, _, _) = BallSim::preview_sample(5.1, 0.0);
        let (b_wait, p_wait, _, _) = BallSim::preview_sample(5.55, 0.0);
        assert_eq!(p_in, BallPhase::RollIn);
        assert_eq!(p_play, BallPhase::PlayGround);
        assert_eq!(p_out, BallPhase::RollOut);
        assert_eq!(p_wait, BallPhase::Wait);
        let b_in = b_in.expect("ball visible while rolling in");
        let b_play = b_play.expect("ball visible while playing");
        let b_out = b_out.expect("ball visible while rolling out");
        assert!(
            b_in.scale >= 0.82 && b_in.scale < 1.0 && b_in.opacity < 0.7,
            "entering ball should keep natural size and fade in softly"
        );
        assert!(b_play.scale > 0.98 && b_play.opacity > 0.99);
        assert!(
            b_out.scale >= 0.82 && b_out.scale < 1.0 && b_out.opacity < 0.8,
            "exiting ball should keep natural size and fade out softly"
        );
        assert!(!b_in.carried && !b_play.carried && !b_out.carried);
        assert!(b_play.pos.y < 0.8, "ball must stay on the ground, never on the head");
        assert!(b_wait.is_none());
    }
}
