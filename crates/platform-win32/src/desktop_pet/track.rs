//! Lightweight keyframe & easing helpers built on the `keyframe` crate.
//! Allows individual bones/axes to run staggered, asymmetric curves instead of
//! sharing a single symmetric envelope across the whole skeleton.
use keyframe::{EasingFunction, functions};

#[derive(Debug, Clone, Copy)]
pub enum Ease {
    Linear,
    InOutCubic,
    OutCubic,
    InOutSine,
}

impl Ease {
    pub fn sample(self, x: f32) -> f32 {
        let u = x.clamp(0.0, 1.0) as f64;
        let y = match self {
            Self::Linear => functions::Linear.y(u),
            Self::InOutCubic => functions::EaseInOutCubic.y(u),
            Self::OutCubic => functions::EaseOutCubic.y(u),
            Self::InOutSine => 0.5 - 0.5 * (u * std::f64::consts::PI).cos(),
        };
        y as f32
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub time: f32,
    pub value: f32,
    pub ease: Ease,
}

impl Key {
    pub const fn new(time: f32, value: f32, ease: Ease) -> Self {
        Self { time, value, ease }
    }
}

/// Evaluate a piecewise-eased keyframe track at time `t`.
pub fn eval(keys: &[Key], t: f32) -> f32 {
    if keys.is_empty() {
        return 0.0;
    }
    if t <= keys[0].time {
        return keys[0].value;
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.time {
            let span = (b.time - a.time).max(0.0001);
            let u = ((t - a.time) / span).clamp(0.0, 1.0);
            let w = b.ease.sample(u);
            return a.value + (b.value - a.value) * w;
        }
    }
    keys[keys.len() - 1].value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframe_track_interpolates_and_clamps_smoothly() {
        const TRACK: &[Key] = &[
            Key::new(0.0, 0.0, Ease::Linear),
            Key::new(0.5, 1.0, Ease::InOutCubic),
            Key::new(1.0, 0.2, Ease::InOutSine),
        ];
        assert!((eval(TRACK, -0.5) - 0.0).abs() < 1e-5);
        assert!((eval(TRACK, 0.25) - 0.5).abs() < 1e-4);
        assert!((eval(TRACK, 0.5) - 1.0).abs() < 1e-5);
        assert!((eval(TRACK, 1.5) - 0.2).abs() < 1e-5);
    }
}
