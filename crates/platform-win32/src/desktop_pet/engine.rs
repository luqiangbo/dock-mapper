//! Screen-space pursuit and interruptible companion behaviour. No input is consumed.
pub use super::camera::ELEVATION_SIN;
use super::ball::{BALL_RADIUS, BallPose3D};
use glam::{Quat, Vec3};
use std::f64::consts::TAU;
#[derive(Debug, Clone, Copy)]
pub enum Input {
    Move(f64, f64),
    Button(bool),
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
}
impl Action {
    pub const ALL: [Self; 18] = [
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
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "待机",
            Self::Walk => "走路",
            Self::Run => "奔跑",
            Self::Sit => "坐下",
            Self::LieDown => "趴下",
            Self::Sleep => "熟睡",
            Self::Wake => "苏醒",
            Self::Stretch => "伸懒腰",
            Self::PawLeft => "左爪握手",
            Self::PawRight => "右爪握手",
            Self::Tilt => "歪头",
            Self::Spin => "追尾转圈",
            Self::Roll => "翻身露肚",
            Self::Brake => "刹停",
            Self::Play => "玩球",
            Self::Sniff => "嗅闻地面",
            Self::Scratch => "挠痒痒",
            Self::Shake => "舒压抖毛",
        }
    }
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
    /// 0 = Sunny, 1 = Rainy, 2 = Snowy, 3 = Night
    pub weather: u8,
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
        }
    }
    pub fn set_weather(&mut self, weather: u8) {
        self.weather = weather;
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
                if near && speed > 450.0 && dot < -40000.0 {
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
                } else if near && speed > 12.0 && speed < 170.0 && now > self.cooldown {
                    self.reaction = Some((Action::Tilt, now + Action::Tilt.duration()));
                    self.cooldown = now + Action::Tilt.duration() + 0.6;
                }
                self.pointer_velocity = [
                    approach(self.pointer_velocity[0], v[0], 24.0, dt),
                    approach(self.pointer_velocity[1], v[1], 24.0, dt),
                ];
                self.pointer = [x, y];
                self.pointer_time = now;
                self.last_move = now;
                if self.held && (x - self.press[0]).hypot(y - self.press[1]) / self.input_dpi > 12.0
                {
                    self.dragged = true;
                    if near {
                        self.ball = Some((self.pointer, [0.0; 2], now + 4.0));
                    }
                }
            }
            Input::Button(down) if down != self.held => {
                self.held = down;
                self.last_move = now;
                if down {
                    self.press = self.pointer;
                    self.dragged = false;
                } else if self.dragged {
                    if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y) / self.input_dpi
                        < 220.0
                    {
                        self.ball = Some((
                            self.pointer,
                            self.pointer_velocity.map(|v| v.clamp(-700.0, 700.0) * 0.35),
                            now + 4.0,
                        ));
                        self.reaction = Some((Action::Play, now + 1.5));
                    }
                } else if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y)
                    / self.input_dpi
                    < 150.0
                {
                    self.reaction = Some((
                        if self.pointer[0] < self.x {
                            Action::PawLeft
                        } else {
                            Action::PawRight
                        },
                        now + Action::PawLeft.duration(),
                    ));
                }
            }
            Input::Wheel(delta)
                if (self.pointer[0] - self.x).hypot(self.pointer[1] - self.y) / self.input_dpi
                    < 180.0 =>
            {
                if now > self.cooldown {
                    let action = if delta.abs() > 1.0 {
                        Action::Roll
                    } else if delta < 0.0 {
                        Action::Scratch
                    } else {
                        Action::Shake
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
        let mouse_distance =
            ((self.pointer[0] - self.x) / dpi).hypot((self.pointer[1] - self.y) / dpi);
        let wake_rate = if mouse_distance > 140.0 { 2.0 } else { 1.0 };
        let wake = self.action == Action::Sleep && idle < 0.5
            || self.action == Action::Wake
                && (now - self.action_start) * wake_rate < Action::Wake.duration();
        let safe_roll =
            self.action == Action::Roll && now - self.action_start < Action::Roll.duration();
        if mouse_distance > 140.0 && !safe_roll {
            self.reaction = None;
        }
        let hold_play = self.action == Action::Play
            && now - self.action_start < Action::Play.duration()
            && idle > 0.18;
        // In Rainy weather (weather == 1), periodically shake off water droplets!
        if self.weather == 1
            && now >= self.next_rain_shake
            && !wake
            && !safe_roll
            && !hold_play
            && self.velocity < 35.0
            && !matches!(self.action, Action::Sleep | Action::Run | Action::Spin)
        {
            self.reaction = Some((Action::Shake, now + Action::Shake.duration()));
            // Deterministic varied interval (~4.2s - 5.8s) so it feels frequent & organic.
            let jitter = ((now * 1.73).sin() * 0.8 + 5.0).clamp(4.0, 6.0);
            self.next_rain_shake = now + jitter;
        }
        let reaction = self.reaction.filter(|(_, until)| *until > now);
        let hold_reaction = mouse_distance < 110.0
            && reaction.is_some_and(|(a, _)| !matches!(a, Action::Play | Action::Tilt));
        let play_target = self
            .ball
            .filter(|(_, _, until)| *until > now && !self.held && idle > 0.18)
            .map(|(p, _, _)| p);
        let target = play_target.unwrap_or(self.pointer);
        let lead = if now - self.pointer_time < 0.07
            && mouse_distance > 100.0
            && !hold_reaction
            && play_target.is_none()
        {
            0.035
        } else {
            0.0
        };
        let target = [
            target[0] + self.pointer_velocity[0].clamp(-1800.0 * dpi, 1800.0 * dpi) * lead,
            target[1] + self.pointer_velocity[1].clamp(-1800.0 * dpi, 1800.0 * dpi) * lead,
        ];
        let gap = (36.0 * scale / dpi).clamp(20.0, 60.0);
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
            if distance > 0.1 {
                desired_heading = dx.atan2(dy / ELEVATION_SIN);
            }
            let turn_locked =
                safe_roll || hold_reaction && reaction.is_some_and(|r| r.0 == Action::Spin);
            let facing = if remaining > 0.8 && !turn_locked {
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
            desired_speed = (remaining * 7.0)
                .min((2.0 * 2100.0 * remaining).sqrt())
                .min(480.0)
                * align;
            if hold_reaction || wake || safe_roll || hold_play {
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
            145.0
        } else {
            215.0
        };
        let braking = ((old_speed - speed) / dt / 1900.0).clamp(0.0, 1.0);
        let action = if wake {
            Action::Wake
        } else if safe_roll {
            Action::Roll
        } else if hold_play {
            Action::Play
        } else if mouse_distance > 140.0 && speed > run_threshold {
            self.reaction = None;
            Action::Run
        } else if hold_reaction {
            reaction.map(|r| r.0).unwrap_or(Action::Idle)
        } else if desired_speed < speed * 0.65 && speed > 15.0 && mouse_distance < 160.0 {
            Action::Brake
        } else if speed > run_threshold {
            Action::Run
        } else if speed > 7.0 || (self.angular_velocity.abs() > 0.5 && mouse_distance > gap + 4.0) {
            Action::Walk
        } else if self.action == Action::Wake
            || self.action == Action::Stretch
                && now - self.action_start < Action::Stretch.duration()
        {
            Action::Stretch
        } else if self.action == Action::Play && now - self.action_start < Action::Play.duration() {
            Action::Play
        } else if play_target.is_some() {
            Action::Play
        } else if let Some((a, _)) = reaction {
            a
        } else if idle > 14.0 {
            Action::Sleep
        } else if idle > 10.5 {
            Action::LieDown
        } else if idle > 7.5 {
            Action::Scratch
        } else if idle > 5.0 {
            Action::Sniff
        } else if idle > 3.0 {
            Action::Sit
        } else if self.action == Action::Brake && now - self.action_start < Action::Brake.duration()
        {
            Action::Brake
        } else {
            Action::Idle
        };
        if action != self.action {
            if action == Action::Stretch || self.action == Action::Stretch {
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
        let hz = if action == Action::Run {
            (ground / dt / (4.0 * 23.0)).clamp(1.35, 3.2)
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
        // Smooth, expressive mouse-gaze tracking (horizontal yaw + vertical pitch)
        // active in almost all awake states so the dog attentively watches the cursor.
        let (target_yaw, target_pitch) = if matches!(action, Action::Sleep | Action::Roll | Action::Spin) {
            (0.0, 0.0)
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
                    assert!(p.gait_hz <= 3.21);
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
        assert_eq!(e.step(4.0, 0.016, 1.0).kind, Action::Sit);
        assert_eq!(e.step(6.0, 0.016, 1.0).kind, Action::Sniff);
        assert_eq!(e.step(8.5, 0.016, 1.0).kind, Action::Scratch);
        assert_eq!(e.step(11.5, 0.016, 1.0).kind, Action::LieDown);
        assert_eq!(e.step(15.0, 0.016, 1.0).kind, Action::Sleep);
        e.input(Input::Move(800.0, 0.0), 15.01);
        assert_eq!(e.step(15.02, 0.016, 1.0).kind, Action::Wake);
        for i in 1..=80 {
            e.step(15.02 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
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
        assert_eq!(e.step(0.21, 0.016, 1.0).kind, Action::PawLeft);
        assert_ne!(e.step(1.65, 0.016, 1.0).kind, Action::PawLeft);
        e.input(Input::Move(900.0, 0.0), 1.75);
        for i in 0..45 {
            e.step(1.75 + i as f64 / 60.0, 1.0 / 60.0, 1.0);
        }
        assert!(e.x > 100.0);
        assert!(e.reaction.is_none());
    }
    #[test]
    fn wheel_has_a_cooldown_and_no_double_paw_action() {
        let mut e = Engine::new(0.0, 0.0, 0.0);
        e.input(Input::Wheel(1.0), 0.1);
        assert_eq!(e.reaction.map(|r| r.0), Some(Action::Shake));
        let first = e.reaction;
        e.input(Input::Wheel(3.0), 0.2);
        assert_eq!(e.reaction, first);
        e.input(Input::Wheel(3.0), 2.5);
        assert_eq!(e.reaction.map(|r| r.0), Some(Action::Roll));
        assert_eq!(Action::ALL.len(), 18);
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
        e.input(Input::Button(false), 0.3);
        assert!(e.step(0.31, 0.016, 1.0).ball.is_some());
        assert!(!e.play_hit);
        assert!(e.step(5.0, 0.016, 1.0).ball.is_none());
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
        e.set_weather(1);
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
}
