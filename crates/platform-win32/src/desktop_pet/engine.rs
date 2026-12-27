//! Screen-space pursuit and interruptible companion behaviour. No input is consumed.
pub use super::camera::ELEVATION_SIN;
use super::ball::{BALL_RADIUS, BallPose3D};
use glam::{Quat, Vec3};
use std::f64::consts::TAU;
#[derive(Debug, Clone, Copy)]
pub enum Input {
    Move(f64, f64),
    Button(bool),
    RightClick,
    Wheel(f64),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Idle,
    Walk,
    Run,
    Sit,
    LieDown,
    Sleep,
    Wake,
    Stretch,
    PawLeft,
    PawRight,
    Tilt,
    Spin,
    Roll,
    Brake,
    Play,
    Sniff,
    Scratch,
    Shake,
    Groom,
    Yawn,
    Startle,
    PetEnjoy,
    Pounce,
    HappyHop,
    LieAlert,
    StandToSit,
    SitToLie,
    StandToLie,
    LieToStand,
    Stalk,
    Crouch,
    PlayBow,
    CurlSettle,
    LookBack,
    SleepChinPaw,
    SleepSide,
    StretchMorning,
    DigPaw,
    SniffHigh,
    Sneeze,
    TailPlay,
    HopTurn,
}
impl Action {
    pub const ALL: [Self; 42] = [
        Self::Idle,
        Self::Walk,
        Self::Run,
        Self::Sit,
        Self::LieDown,
        Self::Sleep,
        Self::Wake,
        Self::Stretch,
        Self::PawLeft,
        Self::PawRight,
        Self::Tilt,
        Self::Spin,
        Self::Roll,
        Self::Brake,
        Self::Play,
        Self::Sniff,
        Self::Scratch,
        Self::Shake,
        Self::Groom,
        Self::Yawn,
        Self::Startle,
        Self::PetEnjoy,
        Self::Pounce,
        Self::HappyHop,
        Self::LieAlert,
        Self::StandToSit,
        Self::SitToLie,
        Self::StandToLie,
        Self::LieToStand,
        Self::Stalk,
        Self::Crouch,
        Self::PlayBow,
        Self::CurlSettle,
        Self::LookBack,
        Self::SleepChinPaw,
        Self::SleepSide,
        Self::StretchMorning,
        Self::DigPaw,
        Self::SniffHigh,
        Self::Sneeze,
        Self::TailPlay,
        Self::HopTurn,
    ];
    pub fn duration(self) -> f64 {
        super::motion::duration(self) as f64
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk => "walk",
            Self::Run => "run",
            Self::Sit => "sit",
            Self::LieDown => "lieDown",
            Self::Sleep => "sleep",
            Self::Wake => "wake",
            Self::Stretch => "stretch",
            Self::PawLeft => "pawLeft",
            Self::PawRight => "pawRight",
            Self::Tilt => "tilt",
            Self::Spin => "spin",
            Self::Roll => "roll",
            Self::Brake => "brake",
            Self::Play => "play",
            Self::Sniff => "sniff",
            Self::Scratch => "scratch",
            Self::Shake => "shake",
            Self::Groom => "groom",
            Self::Yawn => "yawn",
            Self::Startle => "startle",
            Self::PetEnjoy => "petEnjoy",
            Self::Pounce => "pounce",
            Self::HappyHop => "happyHop",
            Self::LieAlert => "lieAlert",
            Self::StandToSit => "standToSit",
            Self::SitToLie => "sitToLie",
            Self::StandToLie => "standToLie",
            Self::LieToStand => "lieToStand",
            Self::Stalk => "stalk",
            Self::Crouch => "crouch",
            Self::PlayBow => "playBow",
            Self::CurlSettle => "curlSettle",
            Self::LookBack => "lookBack",
            Self::SleepChinPaw => "sleepChinPaw",
            Self::SleepSide => "sleepSide",
            Self::StretchMorning => "stretchMorning",
            Self::DigPaw => "digPaw",
            Self::SniffHigh => "sniffHigh",
            Self::Sneeze => "sneeze",
            Self::TailPlay => "tailPlay",
            Self::HopTurn => "hopTurn",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "待机",
            Self::Walk => "走路",
            Self::Run => "奔跑",
            Self::Sit => "坐下",
            Self::LieDown => "趴下",
            Self::Sleep => "蜷尾熟睡",
            Self::Wake => "苏醒",
            Self::Stretch => "伸懒腰",
            Self::PawLeft => "左爪握手",
            Self::PawRight => "右爪握手",
            Self::Tilt => "好奇歪头",
            Self::Spin => "追尾转圈",
            Self::Roll => "翻身露肚",
            Self::Brake => "急刹停",
            Self::Play => "玩球",
            Self::Sniff => "嗅闻地面",
            Self::Scratch => "挠痒痒",
            Self::Shake => "舒压抖毛",
            Self::Groom => "舔爪理毛",
            Self::Yawn => "打哈欠",
            Self::Startle => "受惊后跳",
            Self::PetEnjoy => "撸毛享受",
            Self::Pounce => "潜行扑击",
            Self::HappyHop => "开心小蹦",
            Self::LieAlert => "趴卧张望",
            Self::StandToSit => "起身落座",
            Self::SitToLie => "由坐伏地",
            Self::StandToLie => "由站伏地",
            Self::LieToStand => "伏地起身",
            Self::Stalk => "压低潜行",
            Self::Crouch => "蓄力摇臀",
            Self::PlayBow => "邀玩鞠躬",
            Self::CurlSettle => "睡前踩窝",
            Self::LookBack => "回头偷瞄",
            Self::SleepChinPaw => "垫爪假寐",
            Self::SleepSide => "侧躺午睡",
            Self::StretchMorning => "晨起懒腰",
            Self::DigPaw => "前爪刨地",
            Self::SniffHigh => "抬鼻闻香",
            Self::Sneeze => "可爱喷嚏",
            Self::TailPlay => "轻拍尾巴",
            Self::HopTurn => "小跳转身",
        }
    }
    /// Single source of truth for posture topology, procedural overlay guards,
    /// breathing profile, and cross-fade timing across all 42 actions.
    pub fn meta(self) -> ActionMeta {
        use BreathProfile as B;
        use Posture as P;
        match self {
            // --- Posture Transition Bridges ---
            Self::StandToSit => ActionMeta::new(P::Stand, P::Sit, true, true, true, B::Sit, 0.14),
            Self::SitToLie => ActionMeta::new(P::Sit, P::Lie, false, false, false, B::Lie, 0.16),
            Self::StandToLie => {
                ActionMeta::new(P::Stand, P::Lie, false, false, false, B::Lie, 0.16)
            }
            Self::LieToStand => {
                ActionMeta::new(P::Lie, P::Stand, true, true, true, B::Stand, 0.14)
            }
            Self::LieDown => {
                ActionMeta::new(P::Lie, P::SleepCurl, false, false, false, B::Lie, 0.18)
            }
            Self::Wake => {
                ActionMeta::new(P::SleepCurl, P::Stand, false, false, false, B::Stand, 0.14)
            }
            // --- Sleep & Grounded Lie States ---
            Self::Sleep => {
                ActionMeta::new(P::SleepCurl, P::SleepCurl, false, false, false, B::Sleep, 0.20)
            }
            Self::SleepSide => {
                ActionMeta::new(P::SleepSide, P::SleepSide, false, false, false, B::Sleep, 0.20)
            }
            Self::SleepChinPaw => {
                ActionMeta::new(P::Lie, P::Lie, false, false, false, B::Lie, 0.18)
            }
            Self::LieAlert => ActionMeta::new(P::Lie, P::Lie, true, true, false, B::Lie, 0.16),
            // --- Seated Actions ---
            Self::Sit | Self::PawLeft | Self::PawRight | Self::TailPlay => {
                ActionMeta::new(P::Sit, P::Sit, true, true, true, B::Sit, 0.14)
            }
            Self::Groom | Self::Scratch => {
                ActionMeta::new(P::Sit, P::Sit, false, false, true, B::Sit, 0.14)
            }
            Self::Yawn => ActionMeta::new(P::Sit, P::Sit, true, false, true, B::Sit, 0.14),
            // --- Special Full-Body Reactions ---
            Self::Roll => ActionMeta::new(P::Stand, P::Stand, false, false, false, B::Stand, 0.14),
            Self::PetEnjoy => {
                ActionMeta::new(P::Stand, P::Stand, true, false, false, B::Stand, 0.14)
            }
            Self::Tilt => ActionMeta::new(P::Stand, P::Stand, true, false, true, B::Stand, 0.12),
            // --- Locomotion & Standing Actions ---
            Self::Walk | Self::Run | Self::Brake | Self::Spin => {
                ActionMeta::new(P::Stand, P::Stand, true, true, true, B::Stand, 0.08)
            }
            _ => ActionMeta::new(P::Stand, P::Stand, true, true, true, B::Stand, 0.12),
        }
    }
}

/// 5 canonical body postures — every action declares its entry & exit posture so
/// `PostureRouter` guarantees mathematically valid, zero-snap transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posture {
    Stand,
    Sit,
    Lie,
    SleepCurl,
    SleepSide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreathProfile {
    Stand,
    Sit,
    Lie,
    Sleep,
}

#[derive(Debug, Clone, Copy)]
pub struct ActionMeta {
    pub entry_posture: Posture,
    pub exit_posture: Posture,
    pub allow_gaze: bool,
    pub allow_ear_radar: bool,
    pub allow_tail_wag: bool,
    pub breath: BreathProfile,
    pub blend_tau: f32,
}

impl ActionMeta {
    const fn new(
        entry_posture: Posture,
        exit_posture: Posture,
        allow_gaze: bool,
        allow_ear_radar: bool,
        allow_tail_wag: bool,
        breath: BreathProfile,
        blend_tau: f32,
    ) -> Self {
        Self {
            entry_posture,
            exit_posture,
            allow_gaze,
            allow_ear_radar,
            allow_tail_wag,
            breath,
            blend_tau,
        }
    }
}

/// Deterministic posture graph router: returns the exact legal sequence of bridge clips
/// needed to transition from `from` to `to` without ever snapping or popping open.
pub struct PostureRouter;

impl PostureRouter {
    pub fn bridge(from: Posture, to: Posture) -> &'static [Action] {
        use Action as A;
        use Posture as P;
        match (from, to) {
            (a, b) if a == b => &[],
            (P::Stand, P::Sit) => &[A::StandToSit],
            (P::Stand, P::Lie) => &[A::StandToLie],
            (P::Stand, P::SleepCurl) => &[A::StandToLie, A::LieDown],
            (P::Stand, P::SleepSide) => &[A::StandToLie, A::SleepChinPaw],
            (P::Sit, P::Stand) => &[],
            (P::Sit, P::Lie) => &[A::SitToLie],
            (P::Sit, P::SleepCurl) => &[A::SitToLie, A::LieDown],
            (P::Sit, P::SleepSide) => &[A::SitToLie, A::SleepChinPaw],
            (P::Lie, P::Stand) => &[A::LieToStand],
            (P::Lie, P::Sit) => &[A::LieToStand, A::StandToSit],
            (P::Lie, P::SleepCurl) => &[A::LieDown],
            (P::Lie, P::SleepSide) => &[A::SleepChinPaw],
            (P::SleepCurl, P::Stand) | (P::SleepSide, P::Stand) => &[A::Wake],
            (P::SleepCurl, P::Sit) | (P::SleepSide, P::Sit) => &[A::Wake, A::StandToSit],
            (P::SleepCurl, P::Lie) | (P::SleepSide, P::Lie) => &[A::Wake, A::StandToLie],
            (P::SleepCurl, P::SleepSide) => &[A::Wake, A::StandToLie, A::SleepChinPaw],
            (P::SleepSide, P::SleepCurl) => &[A::Wake, A::StandToLie, A::LieDown],
            _ => &[],
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyZone {
    Head,
    Back,
    Tail,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub action: &'static str,
    pub kind: Action,
    pub action_time: f32,
    pub hz: u32,
    pub heading: f32,
    pub phase: f32,
    pub motion: f32,
    pub running: f32,
    pub resting: f32,
    pub look: f32,
    pub look_pitch: f32,
    pub clock: f32,
    pub ball: Option<[f32; 2]>,
    pub ball_rotation: f32,
    /// True 3D ball snapshot in model units (shares the D3D11 depth buffer with the dog).
    pub ball_3d: Option<BallPose3D>,
    pub ground_position: [f32; 2],
    pub plant_feet: bool,
    pub gait_hz: f32,
    pub turn_rate: f32,
    pub braking: f32,
    pub head_tilt: f32,
    /// Direction of tail-chase spin (+1.0 or -1.0), matching the user's mouse circling direction.
    pub spin_dir: f32,
    /// 0 = None, 1 = Sunny, 2 = Rainy, 3 = Snowy, 4 = Night, 5 = Sakura
    pub weather: u8,
    /// Eyelid openness (0.08 = closed, 0.25..0.38 = happy squint, 1.0 = wide open).
    pub eye_open: f32,
    /// Ear posture (-1.0 = airplane/flattened happy or shy, 0.0 = neutral, +1.0 = alert perked).
    pub ear_perk: f32,
    /// Independent [left, right] ear radar swivel toward cursor/sound (radians).
    pub ear_swivel: [f32; 2],
    /// Lower jaw opening (0.0 = closed, 0.15 = happy pant, 1.0 = wide yawn).
    pub jaw_open: f32,
    /// Tail wag intensity multiplier (0.0..2.0).
    pub tail_wag: f32,
    /// Petting affection level (0.0..1.0).
    pub affection: f32,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            action: "idle",
            kind: Action::Idle,
            action_time: 0.0,
            hz: 60,
            heading: -0.65,
            phase: 0.0,
            motion: 0.0,
            running: 0.0,
            resting: 0.0,
            look: 0.0,
            look_pitch: 0.0,
            clock: 0.0,
            ball: None,
            ball_rotation: 0.0,
            ball_3d: None,
            ground_position: [0.0; 2],
            plant_feet: false,
            gait_hz: 0.0,
            turn_rate: 0.0,
            braking: 1.0,
            head_tilt: 0.0,
            spin_dir: 1.0,
            weather: 0,
            eye_open: 1.0,
            ear_perk: 0.25,
            ear_swivel: [0.0; 2],
            jaw_open: 0.0,
            tail_wag: 0.5,
            affection: 0.0,
        }
    }
}
impl Pose {
    pub fn demonstration(action: Action, elapsed: f32, clock: f32, heading: f32) -> Self {
        super::motion::demonstration(action, elapsed, clock, heading)
    }
}
pub struct Engine {
    pub x: f64,
    pub y: f64,
    pub pointer: [f64; 2],
    pointer_velocity: [f64; 2],
    pointer_speed_ema: f64,
    pointer_time: f64,
    velocity: f64,
    acceleration: f64,
    angular_velocity: f64,
    gait_hz: f64,
    play_hit: bool,
    phase: f64,
    heading: f64,
    last_move: f64,
    motion: f64,
    running: f64,
    rest: f64,
    action: Action,
    action_start: f64,
    reaction: Option<(Action, f64)>,
    cooldown: f64,
    reversals: u8,
    last_reversal: f64,
    orbit_angle: f64,
    orbit_accum: f64,
    orbit_time: f64,
    spin_dir: f32,
    weather: u8,
    next_rain_shake: f64,
    held: bool,
    press: [f64; 2],
    dragged: bool,
    ball: Option<([f64; 2], [f64; 2], f64)>,
    ball_turn: f64,
    input_dpi: f64,
    gaze_yaw: f64,
    gaze_pitch: f64,
    pet_strokes: u8,
    last_pet_stroke: f64,
    pet_since: Option<f64>,
    affection: f64,
    startle_cooldown: f64,
    last_click_time: f64,
    tease_wiggles: u8,
    last_tease: f64,
    ear_perk: f64,
    eye_open: f64,
    work_bounds: Option<[f64; 4]>,
    rest_corner: Option<[f64; 2]>,
    corner_settled: bool,
    corner_arrived_at: Option<f64>,
    sleep_facing: f64,
    nap_seed: u64,
    /// 亲密停驻区相对狐狸身长的倍数（1.0..=3.0，默认 1.5）。
    pet_zone_ratio: f64,
    /// 迟滞停驻态：进圈后锁定原地陪伴，允许鼠标在头顶/背/尾自由点击，出圈才重新追随。
    in_pet_zone: bool,
    idle_behavior: Option<(Action, f64)>,
    story_queue: Vec<(Action, f64)>,
    /// Posture-safe nap sequencer: built once via `PostureRouter` when entering nap,
    /// advancing strictly on clip completion (eliminates magic wall-clock offsets & snaps).
    nap_queue: Vec<(Action, f64)>,
    nap_active: Option<(Action, f64)>,
    nap_terminal: Option<Action>,
    idle_last_action: Option<Action>,
    idle_seq: u32,
    idle_wander_target: Option<[f64; 2]>,
    idle_wander_until: f64,
    long_away: bool,
    reunion_pending: bool,
    last_zone: BodyZone,
}
fn approach(v: f64, t: f64, rate: f64, dt: f64) -> f64 {
    v + (t - v) * (1.0 - (-rate * dt).exp())
}
fn angle_delta(t: f64, c: f64) -> f64 {
    (t - c).sin().atan2((t - c).cos())
}
impl Engine {
    /// Preview the same contact/push/pursuit loop used on the desktop.
    pub fn start_play(&mut self, now: f64, scale: f64) {
        let scale = scale.max(0.1);
        self.ball = Some((
            [
                self.x + self.heading.sin() * 36.0 * scale,
                self.y + self.heading.cos() * ELEVATION_SIN * 36.0 * scale,
            ],
            [0.0; 2],
            now + 4.0,
        ));
        self.velocity = 0.0;
        self.acceleration = 0.0;
        self.play_hit = false;
        self.action = Action::Play;
        self.action_start = now;
        self.last_move = now - 0.3;
        self.reaction = Some((Action::Play, now + Action::Play.duration()));
    }
    pub fn new(x: f64, y: f64, now: f64) -> Self {
        Self {
            x: x + 30.0,
            y: y - 18.0,
            pointer: [x, y],
            pointer_velocity: [0.0; 2],
            pointer_speed_ema: 0.0,
            pointer_time: now,
            velocity: 0.0,
            acceleration: 0.0,
            angular_velocity: 0.0,
            gait_hz: 0.0,
            play_hit: false,
            phase: 0.0,
            heading: -0.65,
            last_move: now,
            motion: 0.0,
            running: 0.0,
            rest: 0.0,
            action: Action::Idle,
            action_start: now,
            reaction: None,
            cooldown: now,
            reversals: 0,
            last_reversal: now,
            orbit_angle: 0.0,
            orbit_accum: 0.0,
            orbit_time: now,
            spin_dir: 1.0,
            weather: 0,
            next_rain_shake: now + 3.5,
            held: false,
            press: [x, y],
            dragged: false,
            ball: None,
            ball_turn: 0.0,
            input_dpi: 1.0,
            gaze_yaw: 0.0,
            gaze_pitch: 0.0,
            pet_strokes: 0,
            last_pet_stroke: now,
            pet_since: None,
            affection: 0.0,
            startle_cooldown: now,
            last_click_time: now - 10.0,
            tease_wiggles: 0,
            last_tease: now,
            ear_perk: 0.25,
            eye_open: 1.0,
            work_bounds: None,
            rest_corner: None,
            corner_settled: false,
            corner_arrived_at: None,
            sleep_facing: -2.95,
            nap_seed: 1,
            pet_zone_ratio: 1.5,
            in_pet_zone: false,
            idle_behavior: None,
            story_queue: Vec::new(),
            nap_queue: Vec::new(),
            nap_active: None,
            nap_terminal: None,
            idle_last_action: None,
            idle_seq: 0,
            idle_wander_target: None,
            idle_wander_until: now,
            long_away: false,
            reunion_pending: false,
            last_zone: BodyZone::Back,
        }
    }
    pub fn set_weather(&mut self, weather: u8) {
        self.weather = weather;
    }
    pub fn set_pet_zone_ratio(&mut self, ratio: f64) {
        self.pet_zone_ratio = ratio.clamp(1.0, 3.0);
    }
    /// Provide the active monitor's work area (excluding taskbar) so the fox can quietly
    /// wander nearby and later trot to the bottom-right corner to nap when the user is idle.
    pub fn set_work_bounds(&mut self, left: f64, top: f64, right: f64, bottom: f64, dpi: f64) {
        let dpi = dpi.max(0.5);
        self.work_bounds = Some([left, top, right, bottom]);
        let cx = (right - 108.0 * dpi).clamp(left + 40.0 * dpi, right - 40.0 * dpi);
        let cy = (bottom - 96.0 * dpi).clamp(top + 40.0 * dpi, bottom - 40.0 * dpi);
        self.rest_corner = Some([cx, cy]);
    }
    /// Pick a natural, posture-coherent idle action for the current idle stage:
    /// - Standing stage (`seated == false`): calm standing behaviors (`Sniff`, `Tilt`, `Idle`),
    ///   never randomly shaking or abruptly flopping down and standing back up.
    /// - Seated stage (`seated == true`): calm seated behaviors (`Sit`, `Groom`, `Scratch`, `Yawn`),
    ///   staying seated cleanly until transitioning into corner walk or lying down.
    /// 为每次打盹挑选面向镜头的更大范围随机朝向（混入真实系统纳秒熵，每次启动/打盹都不同）：
    /// `Sleep` 蜷尾团子在模型空间内 5 节脊柱+3 节脖颈+头部共向左蜷曲约 `+3.32 rad (+190°)`，
    /// `SleepSide` 侧躺约 `+1.74 rad (+100°)`；
    /// 因此将 `heading` 设为 `-2.95 ± 0.85 rad`（侧躺 `-1.75 ± 0.78 rad`），
    /// 脸部在正面 ±50° 扇区内大幅随机变化，既充满新鲜感又始终能看清萌脸！
    fn pick_sleep_facing(&mut self, now: f64) -> f64 {
        self.nap_seed = self.nap_seed.wrapping_add(1);
        #[cfg(not(test))]
        let wall_entropy = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        #[cfg(test)]
        let wall_entropy = 0u64;
        let mut h = self
            .nap_seed
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ wall_entropy.rotate_left(7)
            ^ now.to_bits().rotate_left(13)
            ^ self.x.to_bits().rotate_left(29)
            ^ self.y.to_bits();
        h ^= h >> 30;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 27;
        h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        let unit = ((h & 0xFFFF) as f64 / 65535.0) * 2.0 - 1.0;
        let (base, spread) = if self.nap_seed >= 4 && self.nap_seed % 4 == 0 {
            (-1.75, 0.78)
        } else {
            (-2.95, 0.85)
        };
        angle_delta(base + unit * spread, 0.0)
    }

    fn clear_nap_plan(&mut self) {
        self.nap_queue.clear();
        self.nap_active = None;
        self.nap_terminal = None;
    }

    /// Posture-safe nap sequencer powered by `PostureRouter`:
    /// Builds the exact legal transition chain once when entering nap, then advances
    /// strictly on clip completion — eliminating all magic wall-clock offsets and pops!
    fn advance_nap_plan(&mut self, now: f64, corner: bool, idle: f64) -> Action {
        if self.nap_terminal.is_none() {
            if !corner && idle > 32.0 {
                // Fast-forward straight into Sleep if resuming after long suspend/idle jump
                self.nap_queue.clear();
                self.nap_active = None;
                self.nap_terminal = Some(Action::Sleep);
                return Action::Sleep;
            }
            let from = self.action.meta().exit_posture;
            let use_side_nap = corner && self.nap_seed >= 4 && self.nap_seed % 4 == 0;
            self.nap_queue.clear();
            if corner && from == Posture::Stand && self.nap_seed % 3 == 0 {
                self.nap_queue
                    .push((Action::CurlSettle, Action::CurlSettle.duration()));
            }
            for &bridge in PostureRouter::bridge(from, Posture::Lie) {
                self.nap_queue.push((bridge, bridge.duration()));
            }
            if corner && from != Posture::SleepCurl && from != Posture::SleepSide {
                self.nap_queue.push((Action::LieAlert, 1.4));
            }
            if use_side_nap {
                // SleepSide: Lie -> SleepChinPaw -> SleepSide (NEVER plays LieDown!)
                self.nap_queue.push((Action::SleepChinPaw, 1.7));
                self.nap_terminal = Some(Action::SleepSide);
            } else {
                // SleepCurl: Lie -> SleepChinPaw -> LieDown -> Sleep
                if from != Posture::SleepCurl {
                    self.nap_queue.push((Action::SleepChinPaw, 1.7));
                    self.nap_queue
                        .push((Action::LieDown, Action::LieDown.duration()));
                }
                self.nap_terminal = Some(Action::Sleep);
            }
            self.nap_active = None;
        }
        if let Some((act, until)) = self.nap_active {
            if now < until {
                return act;
            }
            self.nap_active = None;
        }
        if !self.nap_queue.is_empty() {
            let (next_act, dur) = self.nap_queue.remove(0);
            self.nap_active = Some((next_act, now + dur));
            return next_act;
        }
        self.nap_terminal.unwrap_or(Action::Sleep)
    }

    fn pick_next_idle_action(&mut self, now: f64, seated: bool) -> (Action, f64) {
        // 若正在演绎微剧情链，优先按顺序弹出下一幕！
        if !self.story_queue.is_empty() {
            let next = self.story_queue.remove(0);
            self.idle_last_action = Some(next.0);
            return next;
        }
        const STAND_POOL: [Action; 6] = [
            Action::Sniff,
            Action::SniffHigh,
            Action::Tilt,
            Action::LookBack,
            Action::HopTurn,
            Action::Idle,
        ];
        const SIT_POOL: [Action; 5] = [
            Action::Sit,
            Action::Groom,
            Action::TailPlay,
            Action::Scratch,
            Action::Yawn,
        ];
        self.idle_seq = self.idle_seq.wrapping_add(1);
        let mix = (self.idle_seq as u64)
            .wrapping_mul(2_654_435_761)
            .wrapping_add((now * 100.0) as u64);

        // 天气专属互动微剧情链：0=无（经典寻宝），1=晴天，2=小雨，3=飘雪，4=夜晚，5=樱花
        if !seated && self.idle_seq % 3 == 2 {
            match self.weather {
                0 => {
                    // 无天气：经典「桌面寻宝」
                    if (mix >> 4) % 2 == 0 {
                        self.story_queue.push((Action::DigPaw, Action::DigPaw.duration()));
                        self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                        self.story_queue.push((Action::Sneeze, Action::Sneeze.duration()));
                        self.idle_last_action = Some(Action::Sniff);
                        return (Action::Sniff, 1.5);
                    }
                }
                1 => {
                    // ☀️ 晴天：追蝶捕手 / 桌面寻宝
                    if (mix >> 4) % 2 == 0 {
                        self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                        self.story_queue.push((Action::Stalk, Action::Stalk.duration()));
                        self.story_queue.push((Action::Pounce, Action::Pounce.duration()));
                        self.idle_last_action = Some(Action::SniffHigh);
                        return (Action::SniffHigh, Action::SniffHigh.duration());
                    } else {
                        self.story_queue.push((Action::DigPaw, Action::DigPaw.duration()));
                        self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                        self.story_queue.push((Action::Sneeze, Action::Sneeze.duration()));
                        self.idle_last_action = Some(Action::Sniff);
                        return (Action::Sniff, 1.5);
                    }
                }
                2 => {
                    // 🌧️ 小雨：低头嗅小蘑菇伞 -> 好奇歪头
                    self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                    self.idle_last_action = Some(Action::Sniff);
                    return (Action::Sniff, 1.8);
                }
                3 => {
                    // ❄️ 飘雪：对着小雪人刨雪 -> 冷到可爱打喷嚏（震晃小雪人）-> 开心小蹦
                    self.story_queue.push((Action::Sneeze, Action::Sneeze.duration()));
                    self.story_queue.push((Action::HappyHop, Action::HappyHop.duration()));
                    self.idle_last_action = Some(Action::DigPaw);
                    return (Action::DigPaw, Action::DigPaw.duration());
                }
                4 => {
                    // 🌙 夜晚：抬头追看萤火虫 -> 困倦打哈欠
                    self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                    self.story_queue.push((Action::Yawn, Action::Yawn.duration()));
                    self.idle_last_action = Some(Action::SniffHigh);
                    return (Action::SniffHigh, Action::SniffHigh.duration());
                }
                5 => {
                    // 🌸 樱花：抬鼻闻花香 -> 追飘落樱花瓣开心小蹦 -> 歪头
                    self.story_queue.push((Action::HappyHop, Action::HappyHop.duration()));
                    self.story_queue.push((Action::Tilt, Action::Tilt.duration()));
                    self.idle_last_action = Some(Action::SniffHigh);
                    return (Action::SniffHigh, Action::SniffHigh.duration());
                }
                _ => {}
            }
        }
        if seated && self.idle_seq % 5 == 4 {
            // 「和尾巴较劲」：TailPlay -> Yawn
            self.story_queue.push((Action::Yawn, Action::Yawn.duration()));
            self.idle_last_action = Some(Action::TailPlay);
            return (Action::TailPlay, Action::TailPlay.duration());
        }

        let pool: &[Action] = if seated { &SIT_POOL } else { &STAND_POOL };
        let mut idx = (mix as usize) % pool.len();
        let mut chosen = pool[idx];
        if Some(chosen) == self.idle_last_action {
            idx = (idx + 1) % pool.len();
            chosen = pool[idx];
        }
        self.idle_last_action = Some(chosen);
        let dur = match chosen {
            Action::Sit | Action::Idle => 2.6 + ((mix >> 8) % 12) as f64 * 0.1,
            Action::Sniff | Action::Groom => 2.2 + ((mix >> 8) % 10) as f64 * 0.1,
            _ => chosen.duration().max(1.4),
        };
        (chosen, dur)
    }
    /// Occasionally pick a lively patrol spot (nearby stroll or edge/taskbar peek) during standing idle.
    fn maybe_pick_idle_wander(&mut self, now: f64, dpi: f64) {
        let mix = (self.idle_seq as u64)
            .wrapping_mul(1_103_515_245)
            .wrapping_add((now * 60.0) as u64);
        let mut tx;
        let mut ty;
        if let Some([left, top, right, bottom]) = self.work_bounds {
            let pad_x = 96.0 * dpi;
            let pad_y = 88.0 * dpi;
            // 1/3 概率去任务栏上方或左右边缘巡视领地，2/3 概率在附近随意溜达
            if (mix >> 5) % 3 == 0 && right - left > pad_x * 2.4 {
                let edge_pick = (mix >> 7) % 3;
                tx = match edge_pick {
                    0 => left + pad_x + (((mix >> 11) % 60) as f64) * dpi,
                    1 => right - pad_x - (((mix >> 11) % 60) as f64) * dpi,
                    _ => left + (right - left) * (0.25 + (((mix >> 11) % 50) as f64) / 100.0),
                };
                ty = (bottom - pad_y - (((mix >> 17) % 36) as f64) * dpi)
                    .clamp(top + pad_y, bottom - pad_y);
            } else {
                let angle = ((mix % 360) as f64).to_radians();
                let dist = (60.0 + ((mix >> 9) % 55) as f64) * dpi;
                tx = self.x + angle.cos() * dist;
                ty = self.y + angle.sin() * dist * ELEVATION_SIN;
            }
            if right - left > pad_x * 2.0 {
                tx = tx.clamp(left + pad_x, right - pad_x);
            }
            if bottom - top > pad_y * 2.0 {
                ty = ty.clamp(top + pad_y, bottom - pad_y);
            }
        } else {
            let angle = ((mix % 360) as f64).to_radians();
            let dist = (55.0 + ((mix >> 9) % 45) as f64) * dpi;
            tx = self.x + angle.cos() * dist;
            ty = self.y + angle.sin() * dist * ELEVATION_SIN;
        }
        if ((tx - self.x) / dpi).hypot((ty - self.y) / dpi) >= 28.0 {
            self.idle_wander_target = Some([tx, ty]);
            self.idle_wander_until = now + 3.6;
        }
    }
    /// Classify where the cursor sits relative to the fox's facing direction (Head / Back / Tail).
    pub fn pointer_body_zone(&self, x: f64, y: f64) -> BodyZone {
        let fx = self.heading.sin();
        let fy = self.heading.cos() * ELEVATION_SIN;
        let norm = fx.hypot(fy).max(0.001);
        let proj = ((x - self.x) * (fx / norm) + (y - self.y) * (fy / norm)) / self.input_dpi;
        if proj > 12.0 {
            BodyZone::Head
        } else if proj < -16.0 {
            BodyZone::Tail
        } else {
            BodyZone::Back
        }
    }
    pub fn input(&mut self, input: Input, now: f64) {
        match input {
            Input::Move(x, y) if [x, y] != self.pointer => {
                let dt = (now - self.pointer_time).clamp(0.004, 0.1);
                let v = [(x - self.pointer[0]) / dt, (y - self.pointer[1]) / dt];
                let speed = v[0].hypot(v[1]) / self.input_dpi;
                let near = (x - self.x).hypot(y - self.y) / self.input_dpi < 180.0;
                // Detect mouse circling around the dog to trigger directional tail-chasing spin!
                let dist_dip = (x - self.x).hypot(y - self.y) / self.input_dpi;
                if dist_dip > 16.0 && dist_dip < 240.0 {
                    let ang = (y - self.y).atan2(x - self.x);
                    if now - self.orbit_time > 0.45 {
                        self.orbit_accum = 0.0;
                    } else {
                        let d_ang = angle_delta(ang, self.orbit_angle);
                        if d_ang.abs() < 1.8 {
                            if self.orbit_accum * d_ang < 0.0 {
                                self.orbit_accum = d_ang;
                            } else {
                                self.orbit_accum += d_ang;
                            }
                        }
                    }
                    self.orbit_angle = ang;
                    self.orbit_time = now;
                    if self.orbit_accum.abs() >= 4.8 && now > self.cooldown {
                        self.spin_dir = if self.orbit_accum >= 0.0 { 1.0 } else { -1.0 };
                        self.reaction = Some((Action::Spin, now + Action::Spin.duration()));
                        self.cooldown = now + Action::Spin.duration() + 1.0;
                        self.orbit_accum = 0.0;
                    }
                } else {
                    self.orbit_accum = 0.0;
                }
                let dot = (v[0] * self.pointer_velocity[0] + v[1] * self.pointer_velocity[1])
                    / self.input_dpi.powi(2);
                let zone = self.pointer_body_zone(x, y);
                self.last_zone = zone;
                // 1. Body-zone aware petting / tail-teasing detection:
                //    - Head: extra-cozy squint & faster affection
                //    - Back: cozy PetEnjoy, sustained strokes -> happy belly-up Roll
                //    - Tail: playful look-back Tilt / tail-chase Spin!
                if dist_dip < 85.0 && speed > 24.0 && speed < 720.0 && dot < -600.0 {
                    if now - self.last_pet_stroke < 1.1 {
                        self.pet_strokes = self.pet_strokes.saturating_add(1);
                    } else {
                        self.pet_strokes = 1;
                    }
                    self.last_pet_stroke = now;
                    if zone == BodyZone::Tail && self.action != Action::PetEnjoy {
                        if self.pet_strokes >= 2 && now > self.cooldown {
                            self.spin_dir = if (x - self.x) >= 0.0 { 1.0 } else { -1.0 };
                            self.reaction = Some((Action::Spin, now + Action::Spin.duration()));
                            self.cooldown = now + Action::Spin.duration() + 0.8;
                            self.pet_strokes = 0;
                        } else if now > self.cooldown {
                            self.reaction = Some((Action::Tilt, now + Action::Tilt.duration()));
                        }
                    } else if self.pet_strokes >= 2 {
                        let start = *self.pet_since.get_or_insert(now);
                        let boost = if zone == BodyZone::Head { 0.24 } else { 0.16 };
                        self.affection = (self.affection + boost).min(1.0);
                        if now - start >= 2.2 && now > self.cooldown {
                            // Sustained petting makes the fox happily flop belly-up!
                            self.reaction = Some((Action::Roll, now + Action::Roll.duration()));
                            self.cooldown = now + Action::Roll.duration() + 0.8;
                            self.pet_since = None;
                            self.pet_strokes = 0;
                        } else if !matches!(self.reaction.map(|r| r.0), Some(Action::Roll)) {
                            self.reaction =
                                Some((Action::PetEnjoy, now + Action::PetEnjoy.duration()));
                        }
                    }
                } else if dist_dip > 110.0 {
                    self.pet_strokes = 0;
                    self.pet_since = None;
                }
                // 2. Sudden close slash startles a calm/resting fox (with generous cooldown).
                let calm_state = matches!(
                    self.action,
                    Action::Idle | Action::Sit | Action::Sniff | Action::Groom | Action::LieDown
                );
                if calm_state
                    && dist_dip < 58.0
                    && speed > 1800.0
                    && self.reversals == 0
                    && now > self.startle_cooldown
                    && now > self.cooldown
                {
                    self.reaction = Some((Action::Startle, now + Action::Startle.duration()));
                    self.startle_cooldown = now + 4.5;
                    self.cooldown = now + Action::Startle.duration() + 0.4;
                }
                // 3. Teasing wiggle at medium stalking range triggers Fox Pounce!
                if dist_dip >= 88.0
                    && dist_dip <= 185.0
                    && speed > 110.0
                    && speed < 440.0
                    && dot < -1800.0
                    && calm_state
                {
                    self.tease_wiggles = if now - self.last_tease < 0.75 {
                        self.tease_wiggles.saturating_add(1)
                    } else {
                        1
                    };
                    self.last_tease = now;
                    if self.tease_wiggles >= 3 && now > self.cooldown {
                        self.reaction = Some((Action::Pounce, now + Action::Pounce.duration()));
                        self.cooldown = now + Action::Pounce.duration() + 1.2;
                        self.tease_wiggles = 0;
                    }
                }
                if near
                    && speed > 680.0
                    && dot < -40000.0
                    && self.pet_strokes < 2
                    && self.action != Action::PetEnjoy
                {
                    self.reversals = if now - self.last_reversal < 0.4 {
                        self.reversals + 1
                    } else {
                        1
                    };
                    self.last_reversal = now;
                    if self.reversals >= 3 && now > self.cooldown {
                        self.spin_dir = 1.0;
                        self.reaction = Some((Action::Spin, now + Action::Spin.duration()));
                        self.cooldown = now + 3.5;
                        self.reversals = 0;
                    }
                } else if matches!(self.action, Action::Sleep | Action::SleepSide)
                    && dist_dip < 130.0
                    && speed < 140.0
                    && now > self.cooldown
                {
                    // 熟睡时轻轻靠近光标：先半睁眼垫爪假寐偷看你，不直接惊醒
                    self.reaction = Some((Action::SleepChinPaw, now + 1.8));
                    self.cooldown = now + 2.2;
                } else if matches!(self.action, Action::Idle | Action::Sit | Action::Sniff)
                    && ((x - self.x) / self.input_dpi).abs() < 46.0
                    && (-125.0..-30.0).contains(&((y - self.y) / self.input_dpi))
                    && speed < 48.0
                    && now > self.cooldown
                {
                    // 光标悬停在头顶上方：抬鼻闻香 (SniffHigh)
                    self.reaction = Some((Action::SniffHigh, now + Action::SniffHigh.duration()));
                    self.cooldown = now + Action::SniffHigh.duration() + 1.4;
                } else if dist_dip > 165.0
                    && dist_dip < 360.0
                    && speed > 950.0
                    && dot < -1800.0
                    && matches!(self.action, Action::Idle | Action::Walk)
                    && now > self.cooldown
                {
                    // 反向急甩鼠标：用俏皮小跳转身 (HopTurn) 帅气掉头
                    self.reaction = Some((Action::HopTurn, now + Action::HopTurn.duration()));
                    self.cooldown = now + Action::HopTurn.duration() + 1.2;
                } else if near
                    && dist_dip > 52.0
                    && speed > 12.0
                    && speed < 170.0
                    && now > self.cooldown
                    && self.pet_strokes < 2
                {
                    self.reaction = Some((Action::Tilt, now + Action::Tilt.duration()));
                    self.cooldown = now + Action::Tilt.duration() + 0.6;
                }
                self.pointer_velocity = [
                    approach(self.pointer_velocity[0], v[0], 24.0, dt),
                    approach(self.pointer_velocity[1], v[1], 24.0, dt),
                ];
                // Track smoothed pointer speed (dip/s) so fast flicks make the fox sprint faster
                // while gentle slow pointer drifts keep the fox trotting calmly.
                let capped_speed = speed.min(1800.0);
                let ema_rate = if capped_speed > self.pointer_speed_ema {
                    14.0
                } else {
                    6.0
                };
                self.pointer_speed_ema = approach(self.pointer_speed_ema, capped_speed, ema_rate, dt);
                self.pointer = [x, y];
                self.pointer_time = now;
                self.last_move = now;
                self.corner_settled = false;
                self.corner_arrived_at = None;
                self.clear_nap_plan();
                self.idle_behavior = None;
                self.story_queue.clear();
                self.idle_wander_target = None;
                if self.held
                    && (x - self.press[0]).hypot(y - self.press[1]) / self.input_dpi > 22.0
                {
                    self.dragged = true;
                }
            }
            Input::Button(down) if down != self.held => {
                self.held = down;
                self.last_move = now;
                if down {
                    self.press = self.pointer;
                    self.dragged = false;
                } else if self.dragged {
                    // Only spawn & throw a ball if the drag intentionally started right on/near
                    // the fox (so normal text selection or window dragging never pops a random ball).
                    let press_near = (self.press[0] - self.x).hypot(self.press[1] - self.y)
                        / self.input_dpi
                        < 85.0;
                    let release_near = (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y)
                        / self.input_dpi
                        < 240.0;
                    if press_near && release_near {
                        self.ball = Some((
                            self.pointer,
                            self.pointer_velocity.map(|v| v.clamp(-700.0, 700.0) * 0.42),
                            now + 4.5,
                        ));
                        self.play_hit = false;
                    }
                } else if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y)
                    / self.input_dpi
                    < 150.0
                {
                    if now - self.last_click_time < 0.42 {
                        // Quick double-click near the fox triggers playful Fox Pounce!
                        self.reaction = Some((Action::Pounce, now + Action::Pounce.duration()));
                        self.cooldown = now + Action::Pounce.duration() + 0.5;
                        self.last_click_time = now - 10.0;
                    } else {
                        self.last_click_time = now;
                        let click_zone = self.pointer_body_zone(self.pointer[0], self.pointer[1]);
                        let click_action = match click_zone {
                            BodyZone::Head => {
                                if ((now * 10.0) as u64) % 3 == 0 {
                                    Action::Sneeze
                                } else {
                                    Action::HappyHop
                                }
                            }
                            BodyZone::Tail => Action::LookBack,
                            BodyZone::Back => {
                                if self.pointer[0] < self.x {
                                    Action::PawLeft
                                } else {
                                    Action::PawRight
                                }
                            }
                        };
                        self.reaction =
                            Some((click_action, now + click_action.duration().max(1.0)));
                    }
                }
            }
            Input::RightClick
                if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y) / self.input_dpi
                    < 150.0 =>
            {
                if now > self.cooldown {
                    let action = if matches!(self.action, Action::Sleep | Action::SleepSide) {
                        // 熟睡时轻点右键：半睁眼垫爪假寐偷看你一下，不吵醒它
                        Action::SleepChinPaw
                    } else {
                        // 清醒时右键：经典的犬科「邀玩鞠躬」
                        Action::PlayBow
                    };
                    self.reaction = Some((action, now + action.duration().max(1.2)));
                    self.cooldown = now + action.duration().max(1.2) + 0.4;
                }
            }
            Input::Wheel(delta)
                if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y) / self.input_dpi
                    < 180.0 =>
            {
                if now > self.cooldown {
                    let toggle = ((now * 4.0) as u64) % 2 == 0;
                    let action = if delta.abs() > 1.0 {
                        Action::Roll
                    } else if delta < 0.0 {
                        if toggle { Action::DigPaw } else { Action::Scratch }
                    } else if toggle {
                        Action::SniffHigh
                    } else {
                        Action::HopTurn
                    };
                    self.reaction = Some((action, now + action.duration()));
                    self.cooldown = now + action.duration() + 0.4;
                }
            }
            _ => {}
        }
    }
    /// Pursuit uses physical-pixels / DPI, independently of pet size and perspective.
    pub fn step_with_dpi(&mut self, now: f64, dt: f64, scale: f64, dpi: f64) -> Pose {
        let dt = dt.clamp(0.0001, 0.12);
        let scale = scale.max(0.1);
        let dpi = dpi.max(0.5);
        self.input_dpi = dpi;
        let idle = now - self.last_move;
        // Track long user absence (>= 90s) so returning triggers an excited reunion greeting!
        if idle >= 90.0 {
            self.long_away = true;
        } else if self.long_away && idle < 0.5 {
            self.long_away = false;
            self.reunion_pending = true;
        }
        let mouse_distance =
            ((self.pointer[0] - self.x) / dpi).hypot((self.pointer[1] - self.y) / dpi);
        let wake_rate = if mouse_distance > 140.0 { 2.0 } else { 1.0 };
        let wake = matches!(self.action, Action::Sleep | Action::SleepSide) && idle < 0.5
            || self.action == Action::Wake
                && (now - self.action_start) * wake_rate < Action::Wake.duration();
        let safe_roll =
            self.action == Action::Roll && now - self.action_start < Action::Roll.duration();
        let safe_pounce =
            self.action == Action::Pounce && now - self.action_start < Action::Pounce.duration();
        let safe_startle =
            self.action == Action::Startle && now - self.action_start < Action::Startle.duration();
        let safe_hop =
            self.action == Action::HappyHop && now - self.action_start < Action::HappyHop.duration();
        if mouse_distance > 140.0 && !safe_roll && !safe_pounce && !safe_startle && !safe_hop {
            self.reaction = None;
        }
        // Decay smoothed pointer speed gently after pointer stops so a fast flick carries
        // sprint momentum for a moment while chasing, then settles smoothly.
        if now - self.pointer_time > 0.14 {
            self.pointer_speed_ema = approach(self.pointer_speed_ema, 0.0, 3.8, dt);
        }
        // Focused-work avoidance: after 22s idle (at the end of the seated stage, BEFORE lying down,
        // so the fox never lies down, stands back up, and lies down again), trot quietly to the
        // bottom-right corner and lock `corner_settled = true` on arrival.
        // 夜晚更容易犯困：更早靠在温暖灯笼旁蜷成毛球熟睡（16s vs 白天 22s）
        let nap_idle_secs: f64 = if self.weather == 4 { 16.0 } else { 22.0 };
        let corner_phase = idle > nap_idle_secs && self.rest_corner.is_some();
        let corner_target = if corner_phase && !self.corner_settled {
            if let Some(c) = self.rest_corner {
                let d_corner = ((c[0] - self.x) / dpi).hypot((c[1] - self.y) / dpi);
                if d_corner <= 24.0 {
                    self.corner_settled = true;
                    self.corner_arrived_at = Some(now);
                    self.sleep_facing = self.pick_sleep_facing(now);
                    // 每次打盹后微调下次角落落脚点，增加新鲜感
                    if let Some([left, top, right, bottom]) = self.work_bounds {
                        let jitter_x = ((self.sleep_facing * 17.3).sin() * 28.0) * dpi;
                        let jitter_y = ((self.sleep_facing * 11.7).cos() * 14.0) * dpi;
                        let cx = (right - 104.0 * dpi + jitter_x)
                            .clamp(left + 48.0 * dpi, right - 56.0 * dpi);
                        let cy = (bottom - 96.0 * dpi + jitter_y)
                            .clamp(top + 40.0 * dpi, bottom - 48.0 * dpi);
                        self.rest_corner = Some([cx, cy]);
                    }
                    None
                } else {
                    Some(c)
                }
            } else {
                None
            }
        } else {
            None
        };
        // Clear any temporary idle stroll target once arrived, timed out, or leaving standing stage.
        if let Some(wt) = self.idle_wander_target {
            let d_wander = ((wt[0] - self.x) / dpi).hypot((wt[1] - self.y) / dpi);
            if idle < 2.0 || idle > 11.5 || corner_phase || d_wander <= 18.0 || now >= self.idle_wander_until {
                self.idle_wander_target = None;
            }
        }
        let idle_wander_target = if !corner_phase && idle > 2.5 && idle <= 11.5 {
            self.idle_wander_target
        } else {
            None
        };
        let hold_play = self.action == Action::Play
            && now - self.action_start < Action::Play.duration()
            && idle > 0.18;
        // In Rainy weather (weather == 2), occasionally shake off water droplets (only when awake & upright).
        if self.weather == 2
            && now >= self.next_rain_shake
            && !wake
            && !safe_roll
            && !hold_play
            && self.velocity < 35.0
            && !matches!(
                self.action,
                Action::Sleep | Action::LieDown | Action::LieAlert | Action::Run | Action::Spin
            )
        {
            self.reaction = Some((Action::Shake, now + Action::Shake.duration()));
            // Calm, infrequent interval (~14s - 18s) so it never looks twitchy.
            let jitter = ((now * 1.73).sin() * 2.0 + 16.0).clamp(14.0, 18.0);
            self.next_rain_shake = now + jitter;
        }
        let reaction = self.reaction.filter(|(_, until)| *until > now);
        let hold_reaction = mouse_distance < 110.0
            && reaction.is_some_and(|(a, _)| !matches!(a, Action::Play | Action::Tilt));
        let play_target = self
            .ball
            .filter(|(_, _, until)| *until > now && !self.held)
            .map(|(p, _, _)| p);
        let ball_close = play_target.is_some_and(|p| {
            ((p[0] - self.x) / dpi).hypot((p[1] - self.y) / dpi) < 62.0
        });
        let settled_in_corner = corner_phase && self.corner_settled;
        let auto_target = corner_target.or(idle_wander_target);
        let target = if settled_in_corner {
            [self.x, self.y]
        } else {
            auto_target.or(play_target).unwrap_or(self.pointer)
        };
        let chasing_pointer = !settled_in_corner && auto_target.is_none() && play_target.is_none();
        let lead = if chasing_pointer
            && now - self.pointer_time < 0.09
            && mouse_distance > 85.0
            && !hold_reaction
        {
            0.045
        } else {
            0.0
        };
        let target = [
            target[0] + self.pointer_velocity[0].clamp(-1800.0 * dpi, 1800.0 * dpi) * lead,
            target[1] + self.pointer_velocity[1].clamp(-1800.0 * dpi, 1800.0 * dpi) * lead,
        ];
        // 迟滞亲密停驻区（按小狐狸当前尺寸比例缩放）：
        // - 追到身旁 `enter_radius` 内停稳后锁定 `in_pet_zone = true`，脚下不动、只转头和耳朵看你，
        //   让你可以轻松把鼠标移到头顶/背部/尾巴点击或抚摸；
        // - 光标拉远超过 `exit_radius`（`pet_zone_ratio` 倍身长）才解锁重新追跑。
        let fox_unit = (56.0 * scale / dpi).clamp(32.0, 120.0);
        let enter_radius = (fox_unit * 1.05).clamp(38.0, 130.0);
        let exit_radius =
            (fox_unit * self.pet_zone_ratio.clamp(1.0, 3.0)).clamp(enter_radius + 18.0, 360.0);
        if !chasing_pointer {
            self.in_pet_zone = false;
        } else if self.in_pet_zone {
            if mouse_distance > exit_radius {
                self.in_pet_zone = false;
            }
        } else if mouse_distance <= enter_radius {
            self.in_pet_zone = true;
        }
        let gap = if auto_target.is_some() || settled_in_corner {
            0.0
        } else {
            (36.0 * scale / dpi).clamp(20.0, 60.0)
        };
        // Dynamic speed cap: faster mouse movement -> faster fox sprint (up to 900 dip/s);
        // slow gentle mouse drift -> calm walk/trot; autonomous corner/wander -> unhurried walk.
        let fast_factor = ((self.pointer_speed_ema - 240.0) / 960.0).clamp(0.0, 1.0);
        let max_chase_speed = if corner_target.is_some() {
            165.0
        } else if idle_wander_target.is_some() {
            125.0
        } else if self.pointer_speed_ema > 10.0 && self.pointer_speed_ema < 180.0 && mouse_distance < 220.0 {
            // Gentle slow cursor movement: stay relaxed and match pace
            (220.0 + self.pointer_speed_ema * 0.9).min(380.0)
        } else {
            480.0 + fast_factor * 420.0
        };
        let chase_gain = 7.0 + fast_factor * 3.5;
        let mut desired_heading = self.heading;
        let mut desired_speed = 0.0;
        let mut ground = 0.0;
        let old_speed = self.velocity;
        let steps = (dt / (1.0 / 120.0)).ceil() as usize;
        let h = dt / steps as f64;
        for _ in 0..steps {
            let dx = (target[0] - self.x) / dpi;
            let dy = (target[1] - self.y) / dpi;
            let distance = dx.hypot(dy);
            let remaining = (distance - gap).max(0.0);
            if distance > 0.1 && !settled_in_corner {
                desired_heading = dx.atan2(dy / ELEVATION_SIN);
            }
            // When settling into corner nap or resting in place, turn cleanly while still
            // upright (before lying down) so the fox never spins on its belly, and gently
            // settle into its randomized camera-facing angle (`[-1.05, +1.05]` rad).
            let turn_toward_camera = settled_in_corner
                && matches!(self.action, Action::Idle | Action::Walk)
                && angle_delta(self.sleep_facing, self.heading).abs() > 0.08
                || (idle > 11.0
                    && remaining <= 0.8
                    && !settled_in_corner
                    && matches!(self.action, Action::Idle | Action::Sit)
                    && self.heading.cos() < 0.35);
            let turn_locked = (settled_in_corner && !turn_toward_camera)
                || self.in_pet_zone
                || safe_roll
                || hold_reaction && reaction.is_some_and(|r| r.0 == Action::Spin);
            let facing = if turn_toward_camera {
                self.sleep_facing
            } else if remaining > 0.8 && !turn_locked {
                desired_heading
            } else {
                self.heading
            };
            let mut turn = angle_delta(facing, self.heading);
            // Keep an established turning direction at the ambiguous 180° line;
            // tiny pointer noise must not flip the dog's turn on every frame.
            if turn.abs() > 2.7
                && self.angular_velocity.abs() > 0.4
                && turn * self.angular_velocity < 0.0
            {
                turn += self.angular_velocity.signum() * TAU;
            }
            let mut heading = self.heading;
            super::damping::spring(
                &mut heading,
                &mut self.angular_velocity,
                self.heading + turn,
                0.045,
                h,
            );
            self.angular_velocity = self.angular_velocity.clamp(-8.0, 8.0);
            self.heading = angle_delta(
                self.heading + (heading - self.heading).clamp(-8.0 * h, 8.0 * h),
                0.0,
            );
            let align = angle_delta(desired_heading, self.heading)
                .cos()
                .max(0.0)
                .powi(2);
            desired_speed = (remaining * chase_gain)
                .min((2.0 * 2100.0 * remaining).sqrt())
                .min(max_chase_speed)
                * align;
            if settled_in_corner
                || self.in_pet_zone
                || hold_reaction
                || wake
                || safe_roll
                || safe_pounce
                || safe_startle
                || safe_hop
                || hold_play
            {
                desired_speed = 0.0;
            }
            let mut next = self.velocity;
            super::damping::spring(&mut next, &mut self.acceleration, desired_speed, 0.035, h);
            self.velocity += (next - self.velocity).clamp(-3000.0 * h, 2400.0 * h);
            self.velocity = self.velocity.max(0.0);
            let travel = (self.velocity * h).min(remaining);
            let (sx, cz) = (self.heading.sin(), self.heading.cos() * ELEVATION_SIN);
            let norm = sx.hypot(cz).max(0.001);
            let mx = sx / norm * travel * dpi;
            let my = cz / norm * travel * dpi;
            self.x += mx;
            self.y += my;
            ground += (mx / scale).hypot(my / (scale * ELEVATION_SIN));
        }
        let speed = self.velocity;
        let run_threshold = if self.action == Action::Run {
            145.0 - fast_factor * 25.0
        } else {
            215.0 - fast_factor * 55.0
        };
        let braking = ((old_speed - speed) / dt / 1900.0).clamp(0.0, 1.0);
        let action = if wake {
            Action::Wake
        } else if safe_hop {
            Action::HappyHop
        } else if self.reunion_pending && !matches!(self.action, Action::Sleep | Action::Wake) {
            self.reunion_pending = false;
            // 久别重逢彩蛋：在「开心小蹦」与「邀玩鞠躬」间交替迎接主人
            if self.nap_seed % 2 == 0 {
                Action::PlayBow
            } else {
                Action::HappyHop
            }
        } else if safe_roll {
            Action::Roll
        } else if safe_startle {
            Action::Startle
        } else if safe_pounce {
            Action::Pounce
        } else if hold_play {
            Action::Play
        } else if auto_target.is_some() && speed > 7.0 {
            Action::Walk
        } else if chasing_pointer && mouse_distance > 140.0 && speed > run_threshold {
            self.reaction = None;
            Action::Run
        } else if hold_reaction {
            reaction.map(|r| r.0).unwrap_or(Action::Idle)
        } else if chasing_pointer && desired_speed < speed * 0.65 && speed > 15.0 && mouse_distance < 160.0 {
            Action::Brake
        } else if speed > run_threshold {
            Action::Run
        } else if speed > 7.0 || (self.angular_velocity.abs() > 0.5 && chasing_pointer && mouse_distance > gap + 4.0) {
            Action::Walk
        } else if self.action == Action::Wake
            || self.action == Action::StretchMorning
                && now - self.action_start < Action::StretchMorning.duration()
        {
            Action::StretchMorning
        } else if self.action == Action::Play && now - self.action_start < Action::Play.duration() {
            Action::Play
        } else if ball_close {
            Action::Play
        } else if let Some((a, _)) = reaction {
            a
        } else if settled_in_corner {
            let since = now - self.corner_arrived_at.unwrap_or(now);
            let still_turning = self.nap_terminal.is_none()
                && angle_delta(self.sleep_facing, self.heading).abs() > 0.14
                && since < 0.65;
            if still_turning {
                Action::Idle
            } else {
                self.advance_nap_plan(now, true, idle)
            }
        } else if idle > nap_idle_secs {
            self.advance_nap_plan(now, false, idle)
        } else if idle > 11.5 {
            self.clear_nap_plan();
            // Stage 2 (11.5s..22s): StandToSit 过渡桥 -> 坐姿放松池 (Sit / Groom / TailPlay / Scratch / Yawn)
            if idle < 12.35 {
                Action::StandToSit
            } else {
                let active_idle = self
                    .idle_behavior
                    .filter(|(a, until)| {
                        *until > now
                            && matches!(
                                a,
                                Action::Sit
                                    | Action::Groom
                                    | Action::TailPlay
                                    | Action::Scratch
                                    | Action::Yawn
                            )
                    });
                if let Some((a, _)) = active_idle {
                    a
                } else {
                    let (next_action, dur) = self.pick_next_idle_action(now, true);
                    self.idle_behavior = Some((next_action, now + dur));
                    next_action
                }
            }
        } else if idle > 2.5 {
            // Stage 1 (2.5s..11.5s): 站立探索 + 桌面寻宝/空气捕手微剧情链
            let active_idle = self.idle_behavior.filter(|(a, until)| {
                *until > now
                    && matches!(
                        a,
                        Action::Sniff
                            | Action::SniffHigh
                            | Action::Tilt
                            | Action::LookBack
                            | Action::HopTurn
                            | Action::DigPaw
                            | Action::Sneeze
                            | Action::Stalk
                            | Action::Crouch
                            | Action::Pounce
                            | Action::Idle
                    )
            });
            if let Some((a, _)) = active_idle {
                a
            } else {
                if self.work_bounds.is_some() && self.idle_seq == 1 {
                    self.maybe_pick_idle_wander(now, dpi);
                }
                let (next_action, dur) = self.pick_next_idle_action(now, false);
                self.idle_behavior = Some((next_action, now + dur));
                next_action
            }
        } else if self.action == Action::Brake && now - self.action_start < Action::Brake.duration()
        {
            Action::Brake
        } else {
            Action::Idle
        };
        if action != self.action {
            // Only reset `last_move` when finishing a post-wake stretch (not an idle stretch!).
            if self.action == Action::Wake && action == Action::Stretch {
                self.last_move = now;
            }
            self.action = action;
            self.action_start = now;
            if action == Action::Play {
                self.play_hit = false;
            }
        }
        // Cadence is bounded. Large pointer jumps cannot fast-forward an entire
        // gallop between adjacent displayed frames; the source clips retain their gait.
        self.motion = approach(
            self.motion,
            ((ground / dt) / 55.0).clamp(0.0, 1.0),
            14.0,
            dt,
        );
        self.running = approach(
            self.running,
            if action == Action::Run { 1.0 } else { 0.0 },
            10.0,
            dt,
        );
        let max_run_hz = 3.2 + fast_factor * 0.65;
        let hz = if action == Action::Run {
            (ground / dt / (4.0 * 23.0)).clamp(1.35, max_run_hz)
        } else if action == Action::Walk || action == Action::Brake {
            (ground / dt / (3.2 * 23.0))
                .clamp(0.0, 1.7)
                .max(if self.angular_velocity.abs() > 0.5 {
                    0.65
                } else {
                    0.0
                })
        } else {
            0.0
        };
        self.gait_hz = approach(self.gait_hz, hz, 16.0, dt);
        if ground < 0.001 && self.angular_velocity.abs() < 0.5 {
            self.gait_hz = 0.0;
        }
        self.phase = (self.phase + self.gait_hz * dt).rem_euclid(1.0);
        if let Some((p, v, until)) = &mut self.ball {
            if action == Action::Play && !self.play_hit && now - self.action_start >= 0.64 {
                let muzzle = [
                    self.x + self.heading.sin() * 28.0 * scale,
                    self.y + self.heading.cos() * ELEVATION_SIN * 28.0 * scale,
                ];
                if (p[0] - muzzle[0]).hypot(p[1] - muzzle[1]) < 22.0 * scale {
                    let d = [p[0] - self.x, p[1] - self.y];
                    let n = d[0].hypot(d[1]).max(1.0);
                    *v = [d[0] / n * 150.0 * dpi, d[1] / n * 150.0 * dpi];
                    self.play_hit = true;
                }
            }
            self.ball_turn += v[0].hypot(v[1]) * dt / (8.0 * scale);
            p[0] += v[0] * dt;
            p[1] += v[1] * dt;
            *v = v.map(|v| v * (-2.8 * dt).exp());
            if now > *until {
                self.ball = None;
            }
        }
        self.rest = approach(
            self.rest,
            if matches!(action, Action::Sit | Action::LieDown | Action::Sleep) {
                1.0
            } else {
                0.0
            },
            8.0,
            dt,
        );
        let tilt_elapsed = reaction
            .filter(|r| r.0 == Action::Tilt)
            .map(|(_, until)| now - (until - Action::Tilt.duration()));
        let head_tilt = tilt_elapsed
            .map(|t| {
                let envelope = super::motion::ramp(t as f32, 0.10, 0.35)
                    * (1.0 - super::motion::ramp(t as f32, 0.95, 1.35));
                envelope
                    * 0.27
                    * if angle_delta(desired_heading, self.heading) < -0.05 {
                        -1.0
                    } else {
                        1.0
                    }
            })
            .unwrap_or(0.0);
        // Smooth, expressive gaze tracking:
        // - During autonomous stroll / walking to corner / LieAlert, use realistic animal
        //   "saccade-fixate" glances (fixate ~1.5s -> quick look to new target -> fixate)
        //   instead of robotic sine-wave head shaking!
        let (target_yaw, target_pitch) = if matches!(action, Action::Sleep | Action::Roll | Action::Spin) {
            (0.0, 0.0)
        } else if auto_target.is_some() || (settled_in_corner && action == Action::LieAlert) {
            let bucket = (now / 1.55).floor() as u64;
            let mut h = bucket.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x517C_C1B7_2722_0A95;
            h ^= h >> 30;
            h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let u1 = ((h & 0xFFFF) as f64 / 65535.0) * 2.0 - 1.0;
            let u2 = (((h >> 16) & 0xFFFF) as f64 / 65535.0) * 2.0 - 1.0;
            ((u1 * 0.72).clamp(-0.78, 0.78), (-0.04 + u2 * 0.14).clamp(-0.22, 0.16))
        } else {
            let pdx = (self.pointer[0] - self.x) / dpi;
            let pdy = (self.pointer[1] - self.y) / dpi;
            let pdist = pdx.hypot(pdy);
            if pdist > 4.0 {
                let ptr_heading = pdx.atan2(pdy / ELEVATION_SIN);
                let rel_yaw = angle_delta(ptr_heading, self.heading).clamp(-1.18, 1.18);
                let rel_pitch = (pdy / 260.0).clamp(-0.34, 0.34);
                (rel_yaw, rel_pitch)
            } else {
                (0.0, 0.0)
            }
        };
        self.gaze_yaw = approach(self.gaze_yaw, target_yaw, 14.0, dt);
        self.gaze_pitch = approach(self.gaze_pitch, target_pitch, 12.0, dt);
        // Gentle affection decay when not actively petting
        if action != Action::PetEnjoy {
            self.affection = (self.affection - 0.08 * dt).max(0.0);
        }
        let act_t = (now - self.action_start) as f32;
        // Organic automatic blinking every ~3.8s with occasional quick double-blink
        let blink_cycle = now.rem_euclid(4.1);
        let single_blink = if blink_cycle < 0.16 {
            1.0 - (blink_cycle / 0.16 * std::f64::consts::PI).sin() * 0.90
        } else if blink_cycle > 0.24 && blink_cycle < 0.38 && (now / 4.1).floor() as u64 % 3 == 0 {
            1.0 - ((blink_cycle - 0.24) / 0.14 * std::f64::consts::PI).sin() * 0.86
        } else {
            1.0
        };
        let target_eye = match action {
            Action::Sleep => 0.08,
            Action::PetEnjoy => if self.last_zone == BodyZone::Head { 0.20 } else { 0.26 },
            Action::Groom => 0.38,
            Action::Scratch => 0.32,
            Action::Yawn => {
                let yw = super::motion::ramp(act_t, 0.25, 0.65)
                    * (1.0 - super::motion::ramp(act_t, 1.15, 1.65));
                1.0 - 0.78 * yw as f64
            }
            Action::Roll => 0.35,
            Action::LieDown => 0.68 * single_blink,
            Action::LieAlert => 0.95 * single_blink,
            Action::HappyHop => 0.80,
            _ => single_blink,
        };
        self.eye_open = approach(self.eye_open, target_eye, 22.0, dt);
        let proximity_alert = ((180.0 - mouse_distance) / 140.0).clamp(0.0, 1.0) * 0.35;
        let target_ear_perk = match action {
            Action::PetEnjoy => if self.last_zone == BodyZone::Head { -0.88 } else { -0.78 },
            Action::Sleep => -0.58,
            Action::LieDown => -0.32,
            Action::LieAlert => 0.62 + proximity_alert * 0.6,
            Action::Brake => -0.52,
            Action::Groom => -0.18,
            Action::Yawn => -0.35,
            Action::Startle | Action::Pounce | Action::Run | Action::HappyHop => 0.95,
            Action::Tilt | Action::Sniff | Action::Play => 0.68,
            _ => 0.25 + proximity_alert,
        };
        self.ear_perk = approach(self.ear_perk, target_ear_perk, 12.0, dt);
        // Independent left/right ear radar + subtle micro-twitches + sleeping dream twitch
        let mood_phase = ((now / 32.0).floor() as u64).wrapping_mul(7) % 3;
        let mood_energy: f32 = match mood_phase {
            0 => 1.12, // 好奇活泼
            1 => 0.86, // 慵懒惬意
            _ => 1.0,  // 黏人平衡
        };
        let twitch_l = ((now * 1.9).sin().powi(9)) * 0.18 * mood_energy as f64;
        let twitch_r = ((now * 1.43 + 2.1).sin().powi(9)) * 0.18 * mood_energy as f64;
        let dream_ear_l = ((now * 0.31 + 0.7).sin().powi(17)) * 0.24;
        let dream_ear_r = ((now * 0.27 + 2.4).sin().powi(17)) * 0.22;
        let ear_swivel = if action == Action::Sleep {
            [dream_ear_l as f32, dream_ear_r as f32]
        } else if action == Action::PetEnjoy {
            [0.0, 0.0]
        } else {
            // 异步双耳雷达：光标在左侧时左耳优先转向，右耳略微柔和跟进，更有活物感
            let lead_l = if self.gaze_yaw >= 0.0 { 0.56 } else { 0.36 };
            let lead_r = if self.gaze_yaw < 0.0 { 0.56 } else { 0.36 };
            [
                (self.gaze_yaw.clamp(-0.65, 0.85) * lead_l + twitch_l) as f32,
                (self.gaze_yaw.clamp(-0.85, 0.65) * lead_r + twitch_r) as f32,
            ]
        };
        let jaw_open = match action {
            Action::Yawn => {
                super::motion::ramp(act_t, 0.20, 0.62)
                    * (1.0 - super::motion::ramp(act_t, 1.15, 1.70))
            }
            Action::PetEnjoy => {
                let zone_bonus = if self.last_zone == BodyZone::Head { 0.06 } else { 0.0 };
                0.14 + zone_bonus + (self.affection as f32) * 0.10
            }
            Action::Run | Action::Play | Action::Pounce => 0.16,
            _ => 0.0,
        };
        let walk_sway_mod = 0.78 + 0.35 * (now * 0.53 + 1.1).sin() as f32;
        let tail_wag = match action {
            Action::PetEnjoy | Action::HappyHop => 1.75,
            Action::Play | Action::Pounce | Action::PawLeft | Action::PawRight => 1.45,
            Action::Spin | Action::Run => 1.35 * mood_energy,
            Action::Walk => ((0.52 + self.affection as f32 * 0.65) * walk_sway_mod * mood_energy).clamp(0.25, 1.45),
            Action::Sleep => 0.04,
            Action::LieDown => 0.15,
            Action::LieAlert => 0.35 * mood_energy,
            Action::Startle => 0.20,
            _ => ((0.45 + self.affection as f32 * 0.85) * mood_energy).min(1.4),
        };
        Pose {
            action: action.name(),
            kind: action,
            action_time: ((if action == Action::Tilt {
                tilt_elapsed.unwrap_or(now - self.action_start)
            } else {
                now - self.action_start
            }) * if action == Action::Wake {
                wake_rate
            } else {
                1.0
            }) as f32,
            hz: 60,
            heading: self.heading as f32,
            phase: self.phase as f32,
            motion: self.motion as f32,
            running: self.running as f32,
            resting: self.rest as f32,
            look: self.gaze_yaw as f32,
            look_pitch: self.gaze_pitch as f32,
            clock: now.rem_euclid(TAU * 1000.0) as f32,
            ball: self.ball.map(|(p, _, _)| {
                [
                    ((p[0] - self.x) / scale) as f32,
                    ((p[1] - self.y) / scale) as f32,
                ]
            }),
            ball_rotation: self.ball_turn as f32,
            ball_3d: self.ball.map(|(p, v, _)| {
                let dx = ((p[0] - self.x) / (scale * 23.0)) as f32;
                let dz = ((p[1] - self.y) / (scale * 23.0 * ELEVATION_SIN)) as f32;
                let speed = (v[0].hypot(v[1]) / (scale * 23.0)) as f32;
                let hop = (speed * 0.06).min(0.45) * (now as f32 * 9.0).sin().abs();
                BallPose3D {
                    pos: Vec3::new(dx, BALL_RADIUS + hop, dz),
                    rot: Quat::from_rotation_x(self.ball_turn as f32),
                    scale: 1.0,
                    opacity: 1.0,
                    carried: false,
                }
            }),
            ground_position: [
                (self.x / scale) as f32,
                (self.y / (scale * ELEVATION_SIN)) as f32,
            ],
            plant_feet: true,
            gait_hz: self.gait_hz as f32,
            turn_rate: self.angular_velocity as f32,
            braking: braking as f32,
            head_tilt,
            spin_dir: self.spin_dir,
            weather: self.weather,
            eye_open: self.eye_open as f32,
            ear_perk: self.ear_perk as f32,
            ear_swivel,
            jaw_open,
            tail_wag,
            affection: self.affection as f32,
        }
    }

    pub fn step(&mut self, now: f64, dt: f64, scale: f64) -> Pose {
        self.step_with_dpi(now, dt, scale, 1.0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrives_without_unbounded_gait_or_acceleration_at_every_dpi() {
        for dpi in [1.0, 1.5, 2.0] {
            for (dx, dy) in [(600.0, 0.0), (0.0, 600.0), (-600.0, 0.0), (0.0, -600.0)] {
                let mut e = Engine::new(0.0, 0.0, 0.0);
                e.x = 0.0;
                e.y = 0.0;
                e.input(Input::Move(dx * dpi, dy * dpi), 0.0);
                let mut last_speed = 0.0;
                for i in 1..=180 {
                    let old = [e.x, e.y];
                    let p = e.step_with_dpi(i as f64 / 60.0, 1.0 / 60.0, 0.78 * dpi, dpi);
                    assert!(p.gait_hz <= 3.9);
                    assert!((e.velocity - last_speed).abs() <= 3000.0 / 60.0 + 0.01);
                    last_speed = e.velocity;
                    let step = [e.x - old[0], e.y - old[1]];
                    let facing = [
                        p.heading.sin() as f64,
                        p.heading.cos() as f64 * ELEVATION_SIN,
                    ];
                    assert!(
                        (step[0] * facing[1] - step[1] * facing[0]).abs() / dpi < 1.3,
                        "movement must turn with the body"
                    );
                }
                let gap = (e.pointer[0] - e.x).hypot(e.pointer[1] - e.y) / dpi;
                assert!(gap < 40.0, "{dx},{dy} DPI {dpi}: gap {gap}");
            }
        }
    }
    #[test]
    fn turn_reacts_immediately_without_strafing_or_snapping_velocity() {
        let mut e = Engine::new(-500.0, -200.0, 0.0);
        let heading = e.heading;
        e.input(Input::Move(600.0, -200.0), 0.0);
        let p = e.step(0.016, 0.016, 1.0);
        assert_ne!(e.heading, heading);
        assert!(p.look.abs() > 0.1);
        assert!(e.velocity < 45.0);
        for i in 2..240 {
            e.step(i as f64 / 60.0, 1.0 / 60.0, 1.0);
            assert!(e.x.is_finite() && e.y.is_finite());
        }
        assert!((e.pointer[0] - e.x).hypot(e.pointer[1] - e.y) < 38.0);
    }
    #[test]
    fn idle_sits_lies_sleeps_then_recovers_before_chasing() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        // Idle progression: standing (2.5..11.5s) -> seated (11.5..22s) -> lying -> sleep,
        // with NO random shaking and NO standing back up once lying down.
        let mut seen = Vec::new();
        let mut entered_lying = false;
        for i in 1..=200 {
            let t = 2.6 + i as f64 * 0.14;
            let k = e.step(t, 0.016, 1.0).kind;
            assert_ne!(k, Action::Shake, "sunny idle must not randomly shake");
            if matches!(k, Action::LieAlert | Action::LieDown | Action::Sleep) {
                entered_lying = true;
            } else if entered_lying {
                panic!("fox must not stand/sit back up after lying down, got {k:?} at t={t:.2}");
            }
            if !seen.contains(&k) {
                seen.push(k);
            }
        }
        assert!(
            seen.len() >= 4,
            "idle should naturally mix multiple varied behaviors, only saw {seen:?}"
        );
        // Final state past 28s must be deep Sleep.
        assert_eq!(e.step(31.0, 0.016, 1.0).kind, Action::Sleep);
        e.input(Input::Move(800.0, 0.0), 31.01);
        assert_eq!(e.step(31.02, 0.016, 1.0).kind, Action::Wake);
        for i in 1..=80 {
            e.step(31.02 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > 80.0);
        assert!(matches!(
            e.action,
            Action::Run | Action::Brake | Action::Walk
        ));
    }
    #[test]
    fn reactions_have_complete_recovery_and_far_pointer_interrupts_them() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.input(Input::Button(true), 0.1);
        e.input(Input::Button(false), 0.2);
        let clicked = e.step(0.21, 0.016, 1.0).kind;
        assert!(matches!(
            clicked,
            Action::HappyHop | Action::Sneeze | Action::PawLeft | Action::PawRight | Action::LookBack
        ));
        assert_ne!(e.step(2.0, 0.016, 1.0).kind, clicked);
        e.input(Input::Move(900.0, 0.0), 2.1);
        for i in 0..45 {
            e.step(2.1 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > 100.0);
        assert!(e.reaction.is_none());
    }
    #[test]
    fn wheel_has_a_cooldown_and_no_double_paw_action() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.input(Input::Wheel(1.0), 0.1);
        assert!(matches!(
            e.reaction.map(|r| r.0),
            Some(Action::SniffHigh | Action::HopTurn)
        ));
        let first = e.reaction;
        e.input(Input::Wheel(3.0), 0.2);
        assert_eq!(e.reaction, first);
        e.input(Input::Wheel(3.0), 2.5);
        assert_eq!(e.reaction.map(|r| r.0), Some(Action::Roll));
        // 右键靠近触发犬科「邀玩鞠躬」
        e.input(Input::RightClick, 6.2);
        assert_eq!(e.reaction.map(|r| r.0), Some(Action::PlayBow));
        assert_eq!(Action::ALL.len(), 42);
    }
    #[test]
    fn circling_mouse_around_dog_triggers_directional_spin() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        for i in 0..=24 {
            let ang = i as f64 / 24.0 * TAU * 1.1;
            e.input(Input::Move(ang.cos() * 90.0, ang.sin() * 90.0), 0.1 + i as f64 * 0.03);
        }
        let pose = e.step(0.9, 0.016, 1.0);
        assert_eq!(pose.kind, Action::Spin);
        assert!(pose.spin_dir > 0.0);
    }
    #[test]
    fn nearby_drag_creates_a_ball_but_push_waits_for_contact_phase() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.input(Input::Button(true), 0.1);
        e.input(Input::Move(25.0, 0.0), 0.2);
        // Mid-drag must not prematurely pop a ball before release.
        assert!(e.step(0.21, 0.016, 1.0).ball.is_none());
        e.input(Input::Button(false), 0.3);
        assert!(e.step(0.31, 0.016, 1.0).ball.is_some());
        assert!(!e.play_hit);
        assert!(e.step(5.5, 0.016, 1.0).ball.is_none());

        // Dragging from far away (e.g. selecting text / moving a window) into fox's area must NOT spawn a ball.
        let mut e2 = Engine::new(0.0, 0.0, 0.0);
        e2.input(Input::Move(300.0, 0.0), 0.1);
        e2.input(Input::Button(true), 0.2);
        e2.input(Input::Move(30.0, -10.0), 0.3);
        e2.input(Input::Button(false), 0.4);
        assert!(e2.step(0.41, 0.016, 1.0).ball.is_none());
    }
    #[test]
    fn play_preview_pushes_on_contact_then_follows_the_rolling_ball() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        let origin = [e.x, e.y];
        e.start_play(0.0, 1.0);
        for i in 1..=35 {
            e.step(i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(!e.play_hit);
        for i in 36..=100 {
            e.step(i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.play_hit);
        for i in 101..=210 {
            e.step(i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!((e.x - origin[0]).hypot(e.y - origin[1]) > 8.0);
    }
    #[test]
    fn planted_paws_do_not_accumulate_phase_when_still() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        let phase = e.phase;
        e.step(1.0, 0.016, 1.0);
        assert_eq!(phase, e.phase);
    }
    #[test]
    fn gentle_pointer_motion_can_tilt_the_head_without_freezing_locomotion() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.x = -90.0;
        e.y = 0.0;
        e.heading = std::f64::consts::FRAC_PI_2;
        e.input(Input::Move(10.0, 0.0), 0.1);
        let mut pose = Pose::default();
        for i in 1..=12 {
            pose = e.step(0.1 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > -85.0);
        assert!(matches!(
            pose.kind,
            Action::Walk | Action::Run | Action::Brake
        ));
        assert!(pose.head_tilt > 0.0);
    }
    #[test]
    fn nearby_fast_reversals_react_and_can_be_cancelled() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        for (i, x) in [80.0, -60.0, 80.0, -60.0].into_iter().enumerate() {
            e.input(Input::Move(x, 0.0), (i + 1) as f64 * 0.06);
        }
        assert_eq!(e.step(0.25, 0.016, 1.0).kind, Action::Spin);
        e.input(Input::Move(1000.0, 0.0), 0.26);
        for i in 0..45 {
            e.step(0.27 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > 80.0);
        assert_ne!(e.action, Action::Spin);
    }
    #[test]
    fn variable_render_intervals_keep_the_same_pursuit_path() {
        let mut a = Engine::new(0.0, 0.0, 0.0);
        let mut b = Engine::new(0.0, 0.0, 0.0);
        a.input(Input::Move(600.0, 200.0), 0.0);
        b.input(Input::Move(600.0, 200.0), 0.0);
        for i in 1..=240 {
            a.step(i as f64 / 120.0, 1.0 / 120.0, 0.78);
        }
        for i in 1..=60 {
            b.step(i as f64 / 30.0, 1.0 / 30.0, 0.78);
        }
        assert!((a.x - b.x).hypot(a.y - b.y) < 6.0);
    }
    #[test]
    fn awake_dog_tracks_mouse_horizontally_and_vertically() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        e.heading = 0.0;
        // Pointer above and to the right -> looks right and up (negative pitch).
        e.input(Input::Move(120.0, -180.0), 0.1);
        let mut pose = Pose::default();
        for i in 1..=20 {
            pose = e.step(0.1 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(pose.look.abs() > 0.25, "head must turn noticeably toward cursor");
        assert!(pose.look_pitch < -0.15, "head must tilt up when cursor is above");
    }
    #[test]
    fn rainy_weather_triggers_periodic_shake_off() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.set_weather(2);
        let mut shook = false;
        for i in 1..=320 {
            let p = e.step(i as f64 / 60.0, 1.0 / 60.0, 1.0);
            if p.kind == Action::Shake {
                shook = true;
                break;
            }
        }
        assert!(shook, "dog must periodically shake off rain when weather is Rainy");
    }
    #[test]
    fn gentle_petting_triggers_pet_enjoy_and_sustained_petting_rolls_belly_up() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        let mut saw_pet_enjoy = false;
        let mut saw_roll = false;
        for i in 0..24 {
            let t = 0.1 + i as f64 * 0.16;
            let x = if i % 2 == 0 { 26.0 } else { -26.0 };
            e.input(Input::Move(x, 0.0), t);
            let p = e.step(t + 0.01, 0.016, 1.0);
            if p.kind == Action::PetEnjoy {
                saw_pet_enjoy = true;
                assert!(p.affection > 0.0);
            }
            if p.kind == Action::Roll {
                saw_roll = true;
                break;
            }
        }
        assert!(saw_pet_enjoy, "gentle strokes over fox must trigger PetEnjoy");
        assert!(e.ear_perk < 0.0, "petting should fold airplane ears");
        assert!(saw_roll, "sustained petting must trigger happy belly-up Roll");
    }
    #[test]
    fn sudden_close_slash_startles_with_cooldown_and_double_click_pounces() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.x = 0.0;
        e.y = 0.0;
        e.input(Input::Move(-25.0, 0.0), 0.10);
        e.input(Input::Move(25.0, 0.0), 0.12); // speed = 2500 dip/s at dist 25
        let p = e.step(0.13, 0.016, 1.0);
        assert_eq!(p.kind, Action::Startle);
        assert!(p.ear_perk > 0.3);

        let mut e2 = Engine::new(0.0, 0.0, 0.0);
        e2.x = 0.0;
        e2.y = 0.0;
        e2.input(Input::Move(60.0, 0.0), 0.10);
        e2.input(Input::Button(true), 0.20);
        e2.input(Input::Button(false), 0.24);
        e2.input(Input::Button(true), 0.36);
        e2.input(Input::Button(false), 0.40);
        assert_eq!(e2.step(0.41, 0.016, 1.0).kind, Action::Pounce);
    }
    #[test]
    fn corner_sleep_reunion_hop_and_tail_zone_tease_work() {
        // 1. Corner sleep: fox trots toward bottom-right work corner when idle > 22s,
        //    arrives cleanly without circling, turns to face camera, and settles into Sleep.
        let mut e = Engine::new(200.0, 200.0, 0.0);
        e.set_work_bounds(0.0, 0.0, 1920.0, 1040.0, 1.0);
        let start_x = e.x;
        for i in 0..90 {
            e.step(22.5 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > start_x + 40.0, "idle fox should trot toward corner to avoid blocking work");

        // Place fox near the corner facing away (heading = PI) at large scale (1.6x):
        // must turn to face camera (heading.cos() > 0.4) and settle into Sleep without circling.
        let mut e_corner = Engine::new(200.0, 200.0, 0.0);
        e_corner.set_work_bounds(0.0, 0.0, 1920.0, 1040.0, 1.0);
        e_corner.x = 1760.0;
        e_corner.y = 920.0;
        e_corner.heading = std::f64::consts::PI;
        let mut pose = Pose::default();
        for i in 0..560 {
            pose = e_corner.step(22.5 + i as f64 / 60.0, 1.0 / 60.0, 1.6);
        }
        assert!(
            matches!(pose.kind, Action::Sleep | Action::SleepSide),
            "fox must settle into Sleep/SleepSide at corner (got {:?})",
            pose.kind
        );
        // Verify PostureRouter & Nap Sequencer invariants across 20 consecutive naps:
        // SleepSide naps must NEVER play LieDown (zero curl-then-pop bug!), and SleepCurl
        // naps must ALWAYS go through LieDown and terminate in Sleep.
        for seed in 1..=20u64 {
            let mut en = Engine::new(200.0, 200.0, 0.0);
            en.nap_seed = seed;
            let mut seen = Vec::new();
            let mut cur = Action::Idle;
            for step in 0..500 {
                let t = step as f64 / 30.0;
                cur = en.advance_nap_plan(t, true, 25.0);
                if seen.last().copied() != Some(cur) {
                    seen.push(cur);
                }
            }
            if cur == Action::SleepSide {
                assert!(
                    !seen.contains(&Action::LieDown),
                    "seed={seed}: SleepSide nap must NEVER play LieDown (seen={seen:?})"
                );
            } else {
                assert_eq!(cur, Action::Sleep, "seed={seed}: curl nap must end in Sleep");
                assert!(
                    seen.contains(&Action::LieDown),
                    "seed={seed}: curl nap must transition smoothly via LieDown (seen={seen:?})"
                );
            }
        }
        // Exhaustively verify PostureRouter bridges never jump across incompatible postures.
        for from in [
            Posture::Stand,
            Posture::Sit,
            Posture::Lie,
            Posture::SleepCurl,
            Posture::SleepSide,
        ] {
            for to in [
                Posture::Stand,
                Posture::Sit,
                Posture::Lie,
                Posture::SleepCurl,
                Posture::SleepSide,
            ] {
                let bridges = PostureRouter::bridge(from, to);
                let mut p = from;
                for &b in bridges {
                    let m = b.meta();
                    if p != Posture::SleepSide || b != Action::Wake {
                        assert_eq!(
                            m.entry_posture, p,
                            "bridge {b:?} from {from:?}->{to:?} has mismatched entry posture"
                        );
                    }
                    p = m.exit_posture;
                }
            }
        }
        let curl_yaw = if pose.kind == Action::SleepSide {
            1.74
        } else {
            3.32
        };
        let face_world = angle_delta(e_corner.heading + curl_yaw, 0.0);
        assert!(
            face_world.cos() > 0.5,
            "sleeping fox face (heading={:.2} + curl={:.2} -> {:.2}) should face camera instead of showing its back",
            e_corner.heading,
            curl_yaw,
            face_world
        );
        assert!(e_corner.velocity < 0.1 && e_corner.angular_velocity.abs() < 0.05, "fox must not circle in corner");

        // 2. Fast mouse movement makes the fox sprint noticeably faster than gentle slow movement.
        let mut slow = Engine::new(0.0, 0.0, 0.0);
        slow.x = 0.0;
        slow.y = 0.0;
        let mut slow_peak = 0.0_f64;
        for i in 1..=90 {
            let t = i as f64 / 60.0;
            slow.input(Input::Move(t * 110.0, 0.0), t);
            slow.step(t, 1.0 / 60.0, 1.0);
            slow_peak = slow_peak.max(slow.velocity);
        }
        let mut fast = Engine::new(0.0, 0.0, 0.0);
        fast.x = 0.0;
        fast.y = 0.0;
        let mut fast_peak = 0.0_f64;
        for i in 1..=90 {
            let t = i as f64 / 60.0;
            fast.input(Input::Move(t * 1100.0, 0.0), t);
            fast.step(t, 1.0 / 60.0, 1.0);
            fast_peak = fast_peak.max(fast.velocity);
        }
        assert!(
            fast_peak > slow_peak * 2.2 && fast_peak > 620.0,
            "fast mouse ({fast_peak:.1}) should make fox sprint much faster than slow mouse ({slow_peak:.1})"
        );

        // 3. Reunion greeting: returning after >= 90s idle triggers HappyHop after Wake
        let mut e2 = Engine::new(100.0, 100.0, 0.0);
        assert_eq!(e2.step(95.0, 0.016, 1.0).kind, Action::Sleep);
        e2.input(Input::Move(110.0, 100.0), 95.1);
        let mut saw_hop = false;
        for i in 1..=140 {
            let p = e2.step(95.1 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
            if p.kind == Action::HappyHop {
                saw_hop = true;
                break;
            }
        }
        assert!(saw_hop, "returning after long absence must trigger excited HappyHop greeting");

        // 4. Body zone classification: head (+facing) vs tail (-facing)
        let mut e3 = Engine::new(0.0, 0.0, 0.0);
        e3.x = 0.0;
        e3.y = 0.0;
        e3.heading = std::f64::consts::FRAC_PI_2; // facing +X
        assert_eq!(e3.pointer_body_zone(30.0, 0.0), BodyZone::Head);
        assert_eq!(e3.pointer_body_zone(0.0, 0.0), BodyZone::Back);
        assert_eq!(e3.pointer_body_zone(-30.0, 0.0), BodyZone::Tail);
    }
}
