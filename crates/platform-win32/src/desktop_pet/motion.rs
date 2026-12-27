//! Independently authored action phases, shared by mesh, eyes and preview timing.
use super::{
    ball::{BallPhase, BallSim},
    engine::{Action, Pose},
    track::{self, Ease, Key},
};
use glam::Vec3;
pub fn ramp(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a).max(0.001)).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}
fn hold(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    ramp(t, a, b) * (1.0 - ramp(t, c, d))
}
pub fn duration(a: Action) -> f32 {
    match a {
        Action::Wake => 1.50,
        Action::Stretch => 2.1,
        Action::Tilt => 1.35,
        Action::Brake => 0.85,
        Action::Spin => 2.25,
        Action::Roll => 2.8,
        Action::Play => 1.45,
        Action::PawLeft | Action::PawRight => 1.35,
        Action::Sniff => 2.1,
        Action::Scratch => 2.0,
        Action::Shake => 1.25,
        Action::Groom => 2.2,
        Action::Yawn => 1.85,
        Action::Startle => 1.10,
        Action::PetEnjoy => 1.80,
        Action::Pounce => 2.25,
        Action::HappyHop => 1.50,
        Action::LieDown => 2.00,
        Action::StandToSit => 0.85,
        Action::SitToLie => 1.00,
        Action::StandToLie => 1.00,
        Action::LieToStand => 0.85,
        Action::Stalk => 1.50,
        Action::Crouch => 1.00,
        Action::PlayBow => 1.20,
        Action::CurlSettle => 1.35,
        Action::LookBack => 1.00,
        Action::SleepChinPaw => 2.00,
        Action::SleepSide => 2.00,
        Action::StretchMorning => 1.50,
        Action::DigPaw => 1.35,
        Action::SniffHigh => 1.20,
        Action::Sneeze => 1.05,
        Action::TailPlay => 1.35,
        Action::HopTurn => 0.95,
        _ => 0.0,
    }
}
/// Curated, zero-overlap preview modes showcasing realistic fox behaviors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewPreset {
    Locomotion,
    Pounce,
    Petting,
    GroomYawn,
    Rest,
    ShakeRoll,
    Spin,
    Play,
}
impl PreviewPreset {
    pub const ALL: [Self; 8] = [
        Self::Locomotion,
        Self::Pounce,
        Self::Petting,
        Self::GroomYawn,
        Self::Rest,
        Self::ShakeRoll,
        Self::Spin,
        Self::Play,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Locomotion => "散步奔跑",
            Self::Pounce => "潜行扑击",
            Self::Petting => "撸毛互动",
            Self::GroomYawn => "理毛哈欠",
            Self::Rest => "蜷尾熟睡",
            Self::ShakeRoll => "抖毛翻滚",
            Self::Spin => "追尾转圈",
            Self::Play => "玩球互动",
        }
    }
    pub fn sample(self, elapsed: f32, clock: f32, heading: f32) -> Pose {
        match self {
            Self::Locomotion => {
                // 散步 -> 奔跑 -> 急刹停 -> 俏皮小跳转身(HopTurn) -> 优雅回头(LookBack)
                let t = elapsed.rem_euclid(5.7);
                if t < 1.5 {
                    demonstration(Action::Walk, t, clock, heading)
                } else if t < 3.0 {
                    demonstration(Action::Run, t - 1.5, clock, heading)
                } else if t < 3.8 {
                    demonstration(Action::Brake, t - 3.0, clock, heading)
                } else if t < 4.75 {
                    demonstration(Action::HopTurn, t - 3.8, clock, heading)
                } else {
                    demonstration(Action::LookBack, t - 4.75, clock, heading)
                }
            }
            Self::Pounce => {
                // 「空气捕手」微剧情：抬鼻闻空气(SniffHigh) -> 压低潜行(Stalk) -> 蓄力摇臀(Crouch) -> 潜行扑击(Pounce)
                let t = elapsed.rem_euclid(5.95);
                if t < 1.2 {
                    demonstration(Action::SniffHigh, t, clock, heading)
                } else if t < 2.7 {
                    demonstration(Action::Stalk, t - 1.2, clock, heading)
                } else if t < 3.7 {
                    demonstration(Action::Crouch, t - 2.7, clock, heading)
                } else {
                    demonstration(Action::Pounce, t - 3.7, clock, heading)
                }
            }
            Self::Petting => {
                // 撸毛享受 -> 邀玩鞠躬(PlayBow) -> 开心小蹦(HappyHop) -> 好奇歪头(Tilt)
                let t = elapsed.rem_euclid(5.8);
                if t < 1.8 {
                    let mut p = demonstration(Action::PetEnjoy, t, clock, heading);
                    p.eye_open = 0.22;
                    p.ear_perk = -0.85;
                    p.tail_wag = 1.75;
                    p
                } else if t < 3.0 {
                    let mut p = demonstration(Action::PlayBow, t - 1.8, clock, heading);
                    p.tail_wag = 1.65;
                    p
                } else if t < 4.5 {
                    demonstration(Action::HappyHop, t - 3.0, clock, heading)
                } else {
                    demonstration(Action::Tilt, t - 4.5, clock, heading)
                }
            }
            Self::GroomYawn => {
                // 起身落座 -> 舔爪理毛 -> 玩自己大尾巴(TailPlay) -> 打哈欠
                let t = elapsed.rem_euclid(6.35);
                if t < 0.85 {
                    demonstration(Action::StandToSit, t, clock, heading)
                } else if t < 3.05 {
                    let mut p = demonstration(Action::Groom, t - 0.85, clock, heading);
                    p.eye_open = 0.38;
                    p
                } else if t < 4.4 {
                    demonstration(Action::TailPlay, t - 3.05, clock, heading)
                } else {
                    let yt = t - 4.4;
                    let mut p = demonstration(Action::Yawn, yt, clock, heading);
                    p.eye_open = 1.0 - 0.78 * hold(yt, 0.25, 0.65, 1.15, 1.65);
                    p.jaw_open = hold(yt, 0.20, 0.62, 1.15, 1.70);
                    p
                }
            }
            Self::Rest => {
                // 「精致午睡」完整无跳帧闭环：
                // 踩窝(CurlSettle) -> 伏地(StandToLie) -> 垫爪假寐(SleepChinPaw) -> 蜷缩(LieDown) -> 蜷尾熟睡(Sleep) -> 苏醒(Wake) -> 晨起大伸懒腰(StretchMorning)
                let t = elapsed.rem_euclid(11.65);
                if t < 1.35 {
                    demonstration(Action::CurlSettle, t, clock, heading)
                } else if t < 2.35 {
                    demonstration(Action::StandToLie, t - 1.35, clock, heading)
                } else if t < 4.05 {
                    demonstration(Action::SleepChinPaw, t - 2.35, clock, heading)
                } else if t < 6.05 {
                    demonstration(Action::LieDown, t - 4.05, clock, heading)
                } else if t < 8.65 {
                    let mut p = demonstration(Action::Sleep, t - 6.05, clock, heading);
                    p.eye_open = 0.08;
                    p.ear_perk = -0.58;
                    p
                } else if t < 10.15 {
                    demonstration(Action::Wake, t - 8.65, clock, heading)
                } else {
                    demonstration(Action::StretchMorning, t - 10.15, clock, heading)
                }
            }
            Self::ShakeRoll => {
                // 「桌面寻宝」+ 舒压：刨地(DigPaw) -> 打喷嚏(Sneeze) -> 抖毛(Shake) -> 翻滚(Roll)
                let t = elapsed.rem_euclid(6.3);
                if t < 1.35 {
                    demonstration(Action::DigPaw, t, clock, heading)
                } else if t < 2.4 {
                    demonstration(Action::Sneeze, t - 1.35, clock, heading)
                } else if t < 3.65 {
                    demonstration(Action::Shake, t - 2.4, clock, heading)
                } else {
                    demonstration(Action::Roll, t - 3.65, clock, heading)
                }
            }
            Self::Spin => {
                let t = elapsed.rem_euclid(duration(Action::Spin) + 0.55);
                demonstration(Action::Spin, t, clock, heading)
            }
            Self::Play => {
                let (ball_3d, phase, u, look_side) = BallSim::preview_sample(elapsed, heading);
                let mut p = match phase {
                    BallPhase::RollIn => {
                        let mut p = demonstration(Action::Tilt, u * 0.9, clock, heading);
                        p.kind = Action::Idle;
                        p.action = "play";
                        p.look = look_side;
                        p
                    }
                    BallPhase::PlayGround => {
                        // Alternate playful left/right paw bats and crouch bounces on the ground!
                        let beat = (u * 3.0).floor() as u32;
                        let f = (u * 3.0).fract();
                        let mut p = match beat {
                            0 => demonstration(Action::PawLeft, f * 0.95, clock, heading),
                            1 => demonstration(Action::PawRight, f * 0.95, clock, heading),
                            _ => demonstration(Action::Play, f * 1.25, clock, heading),
                        };
                        p.action = "play";
                        p.look = look_side;
                        p
                    }
                    BallPhase::RollOut => {
                        let mut p = demonstration(Action::Play, 0.55 + u * 0.8, clock, heading);
                        p.action = "play";
                        p.look = look_side;
                        p
                    }
                    BallPhase::Wait => {
                        let mut p = demonstration(Action::Idle, u, clock, heading);
                        p.action = "play";
                        p
                    }
                };
                p.ball_3d = ball_3d;
                p.ball = None;
                p
            }
        }
    }
}
pub fn demonstration(selected: Action, elapsed: f32, clock: f32, heading: f32) -> Pose {
    let (action, t) = if selected == Action::Wake && elapsed < 1.0 {
        (Action::Sleep, elapsed)
    } else if selected == Action::Wake {
        (Action::Wake, elapsed - 1.0)
    } else if selected == Action::Brake && elapsed < 0.6 {
        (Action::Walk, elapsed)
    } else if selected == Action::Brake {
        (Action::Brake, elapsed - 0.6)
    } else {
        (selected, elapsed)
    };
    let completed = duration(action) > 0.0 && t > duration(action);
    let mut p = Pose {
        kind: if completed { Action::Idle } else { action },
        action_time: if completed { 0.0 } else { t },
        clock,
        heading,
        ..Default::default()
    };
    p.action = p.kind.name();
    p.gait_hz = match action {
        Action::Walk => 1.0 / 1.066667,
        Action::Run => 1.0 / 0.566667,
        _ => 0.0,
    };
    p.phase = (elapsed * p.gait_hz).fract();
    p.braking = 1.0;
    p.motion = if matches!(action, Action::Walk | Action::Run) {
        1.0
    } else {
        0.0
    };
    if selected == Action::Play {
        let distance = if t > 0.64 {
            45.0 * (1.0 - (-(t - 0.64) * 3.0).exp())
        } else {
            0.0
        };
        p.ball = Some([
            heading.sin() * (38.0 + distance),
            heading.cos() * super::camera::ELEVATION_SIN as f32 * (38.0 + distance),
        ]);
        p.ball_rotation = distance / 8.0;
    }
    p
}
pub struct Layer {
    pub sit: f32,
    pub lie: f32,
    pub hip_pitch: f32,
    pub chest: f32,
    pub head_pitch: f32,
    pub head_roll: f32,
    pub root_offset: Vec3,
    pub yaw: f32,
    pub roll: f32,
    pub eye: f32,
    pub tail: f32,
    pub front_reach: f32,
    pub paw: [f32; 2],
    pub tuck: f32,
    pub breath: f32,
    pub push: f32,
    /// Lateral C-bend across the spine (positive curves head toward +X / left).
    pub spine_yaw: f32,
    /// Head lead yaw aimed back toward the tail during chase spins.
    pub head_lead: f32,
    /// Inward curl / centrifugal whip angle applied across the tail chain.
    pub tail_curl: f32,
    /// Slight body lean into a tight circular turn.
    pub spin_bank: f32,
    /// Tight circular orbit offset on the ground plane while chasing tail.
    pub chase_orbit: Vec3,
    /// Ear droop/flatten factor (positive pins ears back/flat for Sleep/Brake).
    pub ear_fold: f32,
    /// Side-lying roll angle for Donut Curl Sleep (radians).
    pub body_roll: f32,
    /// Donut curl sleep factor (0..1): asymmetric tucked paws + curled spine + chin on paw.
    pub curl: f32,
    /// Uncurls the Shiba's over-the-back tail downward/outward so it is visible when chasing or sleeping.
    pub tail_uncurl: f32,
    /// Staggered wave roll across [Back, Torso, Torso2, Torso3] for organic barrel rolling.
    pub roll_wave: [f32; 4],
    /// Asymmetric belly-up leg paddling amplitude during Roll.
    pub belly_kick: f32,
    /// Head-to-tail shake-off wave across [Back, Torso, Torso2, Head].
    pub shake_wave: [f32; 4],
    /// Live Look-At weight (0..1) locking the head/neck onto the real-time Tail3 world tip.
    pub look_tail: f32,
    /// Enables 4-foot independent procedural SteppingRig during tight turns/spins.
    pub use_stepping: bool,
    /// Hind-leg ear scratching amplitude (0..1) while seated (`Action::Scratch`).
    pub scratch: f32,
}
pub fn layer(p: &Pose) -> Layer {
    let t = p.action_time.max(0.0);
    let mut l = Layer {
        sit: 0.0,
        lie: 0.0,
        hip_pitch: 0.0,
        chest: 0.0,
        head_pitch: 0.0,
        head_roll: p.head_tilt,
        root_offset: Vec3::ZERO,
        yaw: 0.0,
        roll: 0.0,
        eye: 1.0,
        tail: 1.0,
        front_reach: 0.0,
        paw: [0.0; 2],
        tuck: 0.0,
        breath: 0.0,
        push: 0.0,
        spine_yaw: 0.0,
        head_lead: 0.0,
        tail_curl: 0.0,
        spin_bank: 0.0,
        chase_orbit: Vec3::ZERO,
        ear_fold: 0.0,
        body_roll: 0.0,
        curl: 0.0,
        tail_uncurl: 0.0,
        roll_wave: [0.0; 4],
        belly_kick: 0.0,
        shake_wave: [0.0; 4],
        look_tail: 0.0,
        use_stepping: false,
        scratch: 0.0,
    };
    match p.kind {
        Action::Sit => {
            l.sit = 1.0;
            l.hip_pitch = -0.46;
            l.chest = 0.08;
            l.head_pitch = 0.06;
            l.tail_uncurl = 0.20;
            l.tail = 0.5;
        }
        Action::LieDown => {
            // Smooth 2-stage rest: sit stably -> smoothly transition into artist-authored
            // side-lying pose (`Death` final frame) and begin gentle crescent curl.
            const SIT_K: &[Key] = &[
                Key::new(0.0, 0.0, Ease::Linear),
                Key::new(0.34, 1.0, Ease::InOutCubic),
                Key::new(0.92, 0.0, Ease::InOutSine),
            ];
            const LIE_K: &[Key] = &[
                Key::new(0.0, 0.0, Ease::Linear),
                Key::new(0.30, 0.0, Ease::Linear),
                Key::new(0.96, 1.0, Ease::InOutCubic),
            ];
            l.sit = track::eval(SIT_K, t);
            l.lie = track::eval(LIE_K, t);
            l.curl = ramp(t, 0.52, 1.15) * 0.55;
            l.hip_pitch = -0.46 * l.sit;
            l.chest = 0.08 * l.sit;
            l.head_pitch = 0.06 * l.sit;
            l.ear_fold = 0.14 * l.lie;
            l.tail_uncurl = 0.20 * l.sit + 0.35 * l.curl;
            l.tail_curl = 0.45 * l.curl;
            l.tail = 0.12;
        }
        Action::Sleep => {
            // True side-lying crescent sleep built on the artist's grounded `Death` end-frame!
            // Zero floor penetration, zero shoulder twist, cozy inward curl + calm breathing.
            let settle = ramp(t, 0.0, 0.65);
            l.lie = 1.0;
            l.curl = 0.55 + 0.45 * settle;
            l.eye = 1.0 - 0.96 * ramp(t, 0.10, 0.48);
            l.ear_fold = 0.20;
            l.tail_uncurl = 0.45 * l.curl;
            l.tail_curl = 0.65 * l.curl;
            l.tail = 0.03;
            l.breath = (p.clock * 1.15).sin() * 0.026;
        }
        Action::Wake => {
            // Uncurl from side-lying -> push up through sit -> stand & full-body shake-off!
            let stand = ramp(t, 0.60, 1.10);
            let sit_up = ramp(t, 0.22, 0.62);
            l.lie = 1.0 - sit_up;
            l.curl = 1.0 - ramp(t, 0.0, 0.48);
            l.tail_uncurl = 0.45 * l.curl + 0.22 * (sit_up * (1.0 - stand));
            l.tail_curl = 0.65 * l.curl;
            l.sit = sit_up * (1.0 - stand);
            l.hip_pitch = -0.62 * l.sit;
            l.chest = 0.12 * l.sit - 0.12 * hold(t, 0.52, 0.74, 0.96, 1.20);
            l.eye = 0.04 + 0.96 * ramp(t, 0.04, 0.22);
            l.ear_fold = 0.18 * l.lie;
            l.tail = ramp(t, 0.45, 1.20) * 1.25;
            let shake_env = hold(t, 0.78, 0.88, 1.12, 1.25);
            for i in 0..4 {
                let lag = (3 - i) as f32 * 0.055;
                l.shake_wave[i] = ((t - lag) * 29.0).sin() * 0.32 * shake_env;
            }
        }
        Action::Stretch => {
            // Exaggerated Play Bow: rump high, chest nearly kissing the ground, paws stretched far.
            let press = hold(t, 0.20, 0.65, 1.42, 2.04);
            l.hip_pitch = -0.18 * press;
            l.chest = 0.72 * press;
            l.root_offset.y = -0.18 * press;
            l.front_reach = 0.78 * hold(t, 0.0, 0.34, 1.56, 2.08);
            l.head_pitch = -0.35 * press;
            l.tail = 1.65;
        }
        Action::Tilt => {
            l.head_roll =
                0.42 * hold(t, 0.10, 0.32, 0.98, 1.35) * if p.look < -0.05 { -1.0 } else { 1.0 };
            l.head_pitch = -0.08 * hold(t, 0.0, 0.18, 1.0, 1.35);
            l.tail = 0.7;
        }
        Action::Brake => {
            // Expressive game-style skid brake: drop butt sharply, brace front legs far ahead.
            let absorb = hold(t, 0.0, 0.14, 0.34, 0.72) * p.braking;
            l.hip_pitch = -0.26 * absorb;
            l.chest = 0.26 * absorb;
            l.root_offset.y = -0.22 * absorb;
            l.root_offset.z = 0.18 * absorb;
            l.head_pitch = -0.20 * absorb;
            l.front_reach = 0.42 * absorb;
            l.ear_fold = 0.26 * absorb;
            l.tail = 1.3;
        }
        Action::PawLeft | Action::PawRight => {
            // Real dogs sit stably before raising a paw to shake/beg!
            let seat = hold(t, 0.0, 0.24, 1.08, 1.35);
            let lift = hold(t, 0.20, 0.44, 0.92, 1.20);
            let sign = if p.kind == Action::PawLeft { -1.0 } else { 1.0 };
            l.sit = seat;
            l.hip_pitch = -0.46 * seat;
            l.chest = 0.08 * seat;
            l.head_pitch = 0.06 * seat;
            l.tail_uncurl = 0.20 * seat;
            l.paw[usize::from(p.kind == Action::PawRight)] = lift * 1.15;
            l.root_offset.x = 0.07 * sign * lift;
            l.spin_bank = -0.08 * sign * lift;
            l.head_lead = -0.22 * sign * lift;
            l.head_roll = 0.20 * sign * lift;
            l.tail = 1.1;
        }
        Action::Spin => {
            // Directional tail-chasing spin matching the user's mouse circling direction!
            const YAW_K: &[Key] = &[
                Key::new(0.0, 0.0, Ease::Linear),
                Key::new(0.24, 0.12, Ease::InOutSine),
                Key::new(1.05, std::f32::consts::TAU * 0.68, Ease::InOutCubic),
                Key::new(1.26, std::f32::consts::TAU * 0.74, Ease::InOutSine),
                Key::new(1.98, std::f32::consts::TAU * 1.0, Ease::InOutCubic),
                Key::new(2.25, std::f32::consts::TAU * 1.0, Ease::Linear),
            ];
            let dir = if p.spin_dir < 0.0 { -1.0 } else { 1.0 };
            let engage = hold(t, 0.0, 0.22, 1.88, 2.22);
            let chase = hold(t, 0.12, 0.30, 1.78, 2.12);
            l.yaw = dir * track::eval(YAW_K, t);
            l.root_offset.y = -0.15 * engage;
            l.chest = 0.14 * chase;
            l.head_lead = dir * 0.92 * hold(t, 0.0, 0.18, 1.78, 2.15);
            l.look_tail = chase;
            l.spine_yaw = dir * 0.88 * chase;
            l.head_roll = dir * 0.16 * chase;
            l.head_pitch = 0.14 * engage;
            l.spin_bank = -dir * 0.12 * chase;
            l.tail_uncurl = 0.78 * engage;
            let overshoot = -0.36 * hold(t, 1.80, 1.98, 2.08, 2.25);
            l.tail_curl = dir * (0.68 * chase + overshoot);
            l.tail = 1.8;
            let orbit_r = 0.26 * chase;
            l.chase_orbit = Vec3::new(l.yaw.cos() * orbit_r - orbit_r, 0.0, l.yaw.sin() * orbit_r);
            l.use_stepping = false;
        }
        Action::Roll => {
            // Iconic real-dog "Belly Up" (翻身露肚皮求摸摸):
            // Flop onto side -> roll belly-up (~160°) & hold with cozy wiggle/paw tuck -> roll back!
            const TUCK_K: &[Key] = &[
                Key::new(0.0, 0.0, Ease::Linear),
                Key::new(0.32, 1.0, Ease::InOutCubic),
                Key::new(2.15, 1.0, Ease::Linear),
                Key::new(2.55, 0.0, Ease::OutCubic),
            ];
            l.tuck = track::eval(TUCK_K, t);
            let roll_at = |time: f32| {
                const BELLY_K: &[Key] = &[
                    Key::new(0.0, 0.0, Ease::Linear),
                    Key::new(0.28, 0.0, Ease::Linear),
                    Key::new(0.88, 2.75, Ease::InOutCubic),
                    Key::new(1.25, 2.98, Ease::InOutSine),
                    Key::new(1.62, 2.60, Ease::InOutSine),
                    Key::new(2.38, 0.0, Ease::InOutCubic),
                    Key::new(2.80, 0.0, Ease::Linear),
                ];
                track::eval(BELLY_K, time)
            };
            let base_roll = roll_at(t);
            l.roll = base_roll;
            for i in 0..4 {
                let offset = (i as f32 - 1.5) * 0.05;
                l.roll_wave[i] = (roll_at(t + offset) - base_roll) * 0.55;
            }
            l.belly_kick = hold(t, 0.72, 0.96, 1.75, 2.02);
            // Gentle crouch only before/after the roll; `model.rs` handles back-on-ground height.
            l.root_offset.y = -0.18 * l.tuck * (1.0 - (1.0 - l.roll.cos()) * 0.5);
            l.head_pitch = 0.16 * l.tuck;
            l.head_roll = -0.28 * hold(t, 0.65, 0.95, 1.78, 2.15);
            l.tail_uncurl = 0.45 * l.tuck;
            l.tail = 1.35;
            l.eye = 1.0 - 0.45 * hold(t, 0.75, 1.05, 1.75, 2.10);
            // Gentle happy shake-off upon standing back up (2.35..2.80s).
            let shake_env = hold(t, 2.35, 2.46, 2.68, 2.80);
            for i in 0..4 {
                let lag = (3 - i) as f32 * 0.05;
                l.shake_wave[i] = ((t - lag) * 28.0).sin() * 0.28 * shake_env;
            }
        }
        Action::Sniff => {
            // Everyday dog sniffing: nose close to floor sweeping side-to-side, slow happy tail!
            let env = hold(t, 0.0, 0.30, 1.75, 2.10);
            l.chest = 0.28 * env;
            l.root_offset.y = -0.10 * env;
            l.head_pitch = 0.46 * env;
            l.head_lead = (t * 4.8).sin() * 0.42 * env;
            l.spine_yaw = (t * 4.8 - 0.5).sin() * 0.18 * env;
            l.tail = 0.85;
        }
        Action::Scratch => {
            // Iconic seated ear-scratch: rump grounded, head tilted toward hind leg scratching!
            let seat = hold(t, 0.0, 0.28, 1.88, 2.20);
            let sc = hold(t, 0.26, 0.46, 1.68, 1.92);
            l.sit = seat;
            l.hip_pitch = -0.46 * seat;
            l.chest = 0.08 * seat;
            l.scratch = sc;
            l.head_roll = 0.42 * sc;
            l.head_lead = -0.36 * sc;
            l.head_pitch = 0.14 * sc;
            l.spin_bank = -0.10 * sc;
            l.eye = 1.0 - 0.55 * sc;
            l.tail = 0.3;
        }
        Action::Shake => {
            // Stress-relief / post-rain full-body shake-off wave propagating Head -> Tail!
            let env = hold(t, 0.0, 0.14, 0.92, 1.15);
            l.root_offset.y = -0.08 * env;
            l.head_pitch = 0.10 * env;
            l.tail_uncurl = 0.35 * env;
            l.tail = 2.0;
            for i in 0..4 {
                let lag = (3 - i) as f32 * 0.055;
                l.shake_wave[i] = ((t - lag) * 32.0).sin() * 0.42 * env;
            }
        }
        Action::Play => {
            let press = hold(t, 0.24, 0.56, 0.82, 1.32);
            let bounce = (t * 12.0).sin().max(0.0) * 0.08 * hold(t, 0.0, 0.16, 1.05, 1.45);
            l.head_pitch = 0.32 * press;
            l.chest = 0.22 * press;
            l.hip_pitch = -0.10 * press;
            l.root_offset.y = -0.16 * press + bounce;
            l.root_offset.z = 0.14 * hold(t, 0.46, 0.66, 0.86, 1.24);
            l.push = hold(t, 0.18, 0.64, 0.84, 1.22);
            l.tail = 1.8;
        }
        _ => {}
    }
    l
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gestures_prepare_hold_and_recover_instead_of_oscillating_forever() {
        for a in [Action::Tilt, Action::Stretch, Action::Roll, Action::PawLeft] {
            let d = duration(a);
            let l = layer(&Pose {
                kind: a,
                action_time: d,
                ..Default::default()
            });
            assert!(l.head_roll.abs() < 0.001);
            assert!(l.chest.abs() < 0.001);
            assert!(l.front_reach.abs() < 0.001);
            assert!(l.paw.iter().all(|x| *x < 0.001));
        }
        let tilt = |t| {
            layer(&Pose {
                kind: Action::Tilt,
                action_time: t,
                ..Default::default()
            })
            .head_roll
        };
        assert!(tilt(0.5) > 0.25);
        assert!((tilt(0.5) - tilt(0.8)).abs() < 0.001);
    }
    #[test]
    fn spin_chases_tail_with_head_lead_c_bend_and_clean_recovery() {
        let spin = |t| {
            layer(&Pose {
                kind: Action::Spin,
                action_time: t,
                ..Default::default()
            })
        };
        let early = spin(0.12);
        assert!(early.head_lead > 0.3, "head must lead toward the tail");
        let mid = spin(0.95);
        assert!(mid.spine_yaw > 0.5, "spine must form a strong C-bend");
        assert!(mid.tail_curl > 0.3, "tail must curl/whip with the spin");
        assert!(mid.chase_orbit.length() > 0.1, "spin should orbit rather than rotate in place");
        let end = spin(duration(Action::Spin));
        assert!(end.spine_yaw.abs() < 0.01);
        assert!(end.head_lead.abs() < 0.01);
        assert!(end.tail_curl.abs() < 0.01);
        assert!(end.chase_orbit.length() < 0.01);
    }
    #[test]
    fn sit_lie_wake_stretch_and_paw_have_smooth_staged_transitions() {
        let lie_start = layer(&Pose {
            kind: Action::LieDown,
            action_time: 0.0,
            ..Default::default()
        });
        assert!(lie_start.sit < 0.01 && lie_start.lie < 0.01, "lie down must not snap into sit");
        let lie_mid = layer(&Pose {
            kind: Action::LieDown,
            action_time: 0.35,
            ..Default::default()
        });
        assert!(lie_mid.sit > 0.5, "lie down should pass through sit");
        let wake_mid = layer(&Pose {
            kind: Action::Wake,
            action_time: 0.62,
            ..Default::default()
        });
        assert!(wake_mid.sit > 0.5, "wake should push up through sit");
        let stretch = layer(&Pose {
            kind: Action::Stretch,
            action_time: 0.95,
            ..Default::default()
        });
        assert!(stretch.hip_pitch < 0.0 && stretch.chest > 0.4, "stretch must keep rump high");
        let paw_start = layer(&Pose {
            kind: Action::PawLeft,
            action_time: 0.0,
            ..Default::default()
        });
        assert!(paw_start.root_offset.x.abs() < 0.001, "paw shift must start smoothly");
    }
}
