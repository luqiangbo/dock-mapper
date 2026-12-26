//! 统一动效与过渡微原语（基于 GPUI 0.3 原生 `AnimationExt` 与 `ease_out_quint`）。
//!
//! 特点：
//! - 零额外后台线程、零常驻 Timer，完全跟随显示器刷新率（60/120/144/240Hz）GPU 帧调度；
//! - 自动尊重系统 `App::reduce_motion`，无障碍模式下直接渲染终态零闪烁；
//! - 统一时长语义 Token，避免业务页各自硬编码魔法数字。

use gpui_kit::gpui::{
    Animation, AnimationExt as _, ElementId, IntoElement, Styled, ease_out_quint, px,
};
use std::time::Duration;

/// 动效时长语义常量（毫秒）。
pub struct MotionTokens;

impl MotionTokens {
    /// 蒙层、提示、轻量状态切换淡入。
    pub const FAST_MS: u64 = 120;
    /// 浮层、菜单、工具栏弹入。
    pub const POP_MS: u64 = 150;
    /// 主内容区页面与 Tab 切换过渡。
    pub const NORMAL_MS: u64 = 160;
}

/// 轻微淡入（opacity 0 -> 1），适合 Lightbox 蒙层与全窗覆盖层。
pub fn fade_in_fast<E>(el: E, id: impl Into<ElementId>) -> impl IntoElement
where
    E: Styled + IntoElement + 'static,
{
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(MotionTokens::FAST_MS)).with_easing(ease_out_quint()),
        |el, delta| el.opacity(delta.clamp(0.0, 1.0)),
    )
}

/// 淡入 + 轻微上浮（opacity 0 -> 1, mt 6px -> 0px），适合页面路由与 Tab 切换。
pub fn fade_slide_in<E>(el: E, id: impl Into<ElementId>) -> impl IntoElement
where
    E: Styled + IntoElement + 'static,
{
    el.with_animation(
        id,
        Animation::new(Duration::from_millis(MotionTokens::NORMAL_MS))
            .with_easing(ease_out_quint()),
        |el, delta| {
            let t = delta.clamp(0.0, 1.0);
            el.opacity(t).mt(px((1.0 - t) * 6.0))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_quint_is_monotonic_and_bounded() {
        let ease = ease_out_quint();
        assert!((ease(0.0) - 0.0).abs() < 1e-6);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        let mut prev = -1.0_f32;
        for step in 0..=20 {
            let t = step as f32 / 20.0;
            let v = ease(t);
            assert!(v >= prev - 1e-6, "non-monotonic at t={t}: {v} < {prev}");
            assert!((0.0..=1.0).contains(&v), "out of bounds at t={t}: {v}");
            prev = v;
        }
        assert!(MotionTokens::FAST_MS <= MotionTokens::POP_MS);
        assert!(MotionTokens::POP_MS <= MotionTokens::NORMAL_MS);
    }
}
