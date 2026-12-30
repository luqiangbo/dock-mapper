//! 统一的 Antd Spinner 风格数字步进组件：`[ − | 12 px | + ]`。
//!
//! 特性：
//! - 一体化圆角边框与内部细分割线，`hover` 边框高亮主题 `primary` 色；
//! - 等宽数字 + 弱化单位后缀，到达 `min`/`max` 边界时对应按钮自动置灰禁用；
//! - 支持点击 `− / +` 步进与鼠标悬停滚轮微调；
//! - 无状态 `RenderOnce` 组件，调用处无需维护额外 `Entity<InputState>` 与防递归订阅。

use crate::icons::{ActionIcon, icon};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement, Pixels, RenderOnce,
    ScrollDelta, ScrollEvent, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use std::rc::Rc;

pub fn step_clamped(value: i32, delta: i32, min: i32, max: i32) -> i32 {
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    value.saturating_add(delta).clamp(lo, hi)
}

#[derive(IntoElement)]
pub struct NumberStepper {
    id: ElementId,
    value: i32,
    min: i32,
    max: i32,
    step: i32,
    unit: Option<SharedString>,
    disabled: bool,
    width: Option<Pixels>,
    on_change: Option<Rc<dyn Fn(&i32, &mut Window, &mut App) + 'static>>,
}

impl NumberStepper {
    pub fn new(id: impl Into<ElementId>, value: i32) -> Self {
        Self {
            id: id.into(),
            value,
            min: i32::MIN,
            max: i32::MAX,
            step: 1,
            unit: None,
            disabled: false,
            width: None,
            on_change: None,
        }
    }

    pub fn range(mut self, min: i32, max: i32) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    pub fn step(mut self, step: i32) -> Self {
        self.step = step.max(1);
        self
    }

    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn on_change<F>(mut self, f: F) -> Self
    where
        F: Fn(&i32, &mut Window, &mut App) + 'static,
    {
        self.on_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for NumberStepper {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (lo, hi) = if self.min <= self.max {
            (self.min, self.max)
        } else {
            (self.max, self.min)
        };
        let cur = self.value.clamp(lo, hi);
        let step = self.step.max(1);
        let can_dec = !self.disabled && cur > lo;
        let can_inc = !self.disabled && cur < hi;

        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let radius = cx.theme().radius;
        let mono = cx.theme().mono_font_family.clone();

        let id_str = self.id.to_string();
        let dec_id = SharedString::from(format!("{id_str}-dec"));
        let inc_id = SharedString::from(format!("{id_str}-inc"));

        let on_dec = self.on_change.clone();
        let on_inc = self.on_change.clone();
        let on_wheel = self.on_change;

        let ctrl_size = crate::themes::tokens::form_size(cx);
        let btn_size = match ctrl_size {
            Size::XSmall => Size::XSmall,
            _ => Size::Small,
        };

        h_flex()
            .id(self.id)
            .map(|row| match ctrl_size {
                Size::XSmall => row.h(px(22.0)),
                Size::Small => row.h_6(),
                _ => row.h_8(),
            })
            .when_some(self.width, |el, w| el.w(w))
            .when(self.width.is_none(), |el| el.min_w(px(104.0)))
            .items_center()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .overflow_hidden()
            .when(self.disabled, |el| el.opacity(0.5))
            .when(!self.disabled, |el| {
                el.hover(move |s| s.border_color(primary))
            })
            .on_scroll(move |ev: &ScrollEvent, window, cx| {
                if self.disabled {
                    return;
                }
                let dy: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 40.0,
                };
                if dy.abs() <= f32::EPSILON {
                    return;
                }
                let delta = if dy > 0.0 { step } else { -step };
                let next = step_clamped(cur, delta, lo, hi);
                if next != cur {
                    cx.stop_propagation();
                    if let Some(cb) = on_wheel.as_ref() {
                        cb(&next, window, cx);
                    }
                }
            })
            // 左侧减号区
            .child(
                Button::new(dec_id)
                    .ghost()
                    .with_size(btn_size)
                    .disabled(!can_dec)
                    .accessibility_label("减小")
                    .w(px(26.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_r_1()
                    .border_color(border.opacity(0.65))
                    .text_color(if can_dec { fg } else { muted.opacity(0.4) })
                    .when(can_dec, |el| {
                        el.on_click(move |_, window, cx| {
                            let next = step_clamped(cur, -step, lo, hi);
                            if next != cur {
                                if let Some(cb) = on_dec.as_ref() {
                                    cb(&next, window, cx);
                                }
                            }
                        })
                    })
                    .icon(icon(ActionIcon::Minus)),
            )
            // 中间数值 + 弱化单位
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(48.0))
                    .h_full()
                    .px_2()
                    .gap_0p5()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .font_family(mono)
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child(cur.to_string()),
                    )
                    .when_some(self.unit, |el, u| {
                        el.child(div().text_xs().text_color(muted).child(u))
                    }),
            )
            // 右侧加号区
            .child(
                Button::new(inc_id)
                    .ghost()
                    .with_size(btn_size)
                    .disabled(!can_inc)
                    .accessibility_label("增大")
                    .w(px(26.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_l_1()
                    .border_color(border.opacity(0.65))
                    .text_color(if can_inc { fg } else { muted.opacity(0.4) })
                    .when(can_inc, |el| {
                        el.on_click(move |_, window, cx| {
                            let next = step_clamped(cur, step, lo, hi);
                            if next != cur {
                                if let Some(cb) = on_inc.as_ref() {
                                    cb(&next, window, cx);
                                }
                            }
                        })
                    })
                    .icon(icon(ActionIcon::Add)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_clamped_respects_bounds_and_saturation() {
        assert_eq!(step_clamped(12, 2, 0, 48), 14);
        assert_eq!(step_clamped(48, 2, 0, 48), 48);
        assert_eq!(step_clamped(0, -2, 0, 48), 0);
        assert_eq!(step_clamped(-64, -2, -64, 64), -64);
        assert_eq!(step_clamped(10, -5, 10, 100), 10);
        assert_eq!(step_clamped(98, 5, 10, 100), 100);
    }
}
