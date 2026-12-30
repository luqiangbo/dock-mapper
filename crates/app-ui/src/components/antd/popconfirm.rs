//! Ant Design `Popconfirm` 风格的就地气泡确认微胶囊。
//!
//! 适用于删除单条记录、删除分组等高频轻量危险操作：
//! - 非确认态渲染常规触发按钮；
//! - 确认态就地展开为紧凑红色边框确认胶囊（`确认删除? [✓] [✕]`），不弹出全屏居中遮罩，不打断视线。

use crate::icons::{ActionIcon, icon};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, h_flex};
use gpui_kit::gpui::{
    App, ClickEvent, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder as _, px, rgba,
};
use std::rc::Rc;

#[derive(IntoElement)]
pub struct InlinePopconfirm {
    id: ElementId,
    confirming: bool,
    dark_hud: bool,
    prompt: SharedString,
    trigger_tooltip: SharedString,
    trigger_label: Option<SharedString>,
    trigger_icon: ActionIcon,
    on_request: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_confirm: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_cancel: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl InlinePopconfirm {
    pub fn new(id: impl Into<ElementId>, confirming: bool) -> Self {
        Self {
            id: id.into(),
            confirming,
            dark_hud: false,
            prompt: "确认删除？".into(),
            trigger_tooltip: "删除".into(),
            trigger_label: None,
            trigger_icon: ActionIcon::Clear,
            on_request: None,
            on_confirm: None,
            on_cancel: None,
        }
    }

    pub fn dark_hud(mut self) -> Self {
        self.dark_hud = true;
        self
    }

    pub fn prompt(mut self, prompt: impl Into<SharedString>) -> Self {
        self.prompt = prompt.into();
        self
    }

    pub fn trigger_tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.trigger_tooltip = tip.into();
        self
    }

    pub fn trigger_label(mut self, label: impl Into<SharedString>) -> Self {
        self.trigger_label = Some(label.into());
        self
    }

    pub fn trigger_icon(mut self, action: ActionIcon) -> Self {
        self.trigger_icon = action;
        self
    }

    pub fn on_request<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_request = Some(Rc::new(f));
        self
    }

    pub fn on_confirm<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_confirm = Some(Rc::new(f));
        self
    }

    pub fn on_cancel<F>(mut self, f: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        self.on_cancel = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for InlinePopconfirm {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id_str = self.id.to_string();
        if !self.confirming {
            let on_req = self.on_request;
            let mut btn = Button::new(SharedString::from(format!("{id_str}-trigger")))
                .cursor_pointer()
                .with_size(Size::XSmall)
                .compact()
                .tooltip(self.trigger_tooltip);
            if self.dark_hud {
                btn = btn
                    .h(px(22.0))
                    .rounded(crate::themes::tokens::small_radius(cx))
                    .custom(crate::hud_theme::ghost_button_variant(cx));
                if let Some(lbl) = self.trigger_label {
                    btn = btn
                        .px(px(6.0))
                        .child(crate::hud_theme::hud_label(lbl));
                } else {
                    btn = btn.w(px(24.0)).p_0().icon(icon(self.trigger_icon));
                }
            } else if let Some(lbl) = self.trigger_label {
                btn = btn.danger().label(lbl);
            } else {
                btn = btn.icon(icon(self.trigger_icon));
                btn = btn.ghost().danger().w(px(26.0)).h(px(26.0)).p_0();
            }
            return btn
                .on_click(move |ev, window, cx| {
                    if let Some(cb) = on_req.as_ref() {
                        cb(ev, window, cx);
                    }
                })
                .into_any_element();
        }

        let danger = cx.theme().danger;
        let bg: Hsla = if self.dark_hud {
            rgba(0x7F1D_1DCC).into()
        } else {
            danger.opacity(0.10)
        };
        let text_color: Hsla = if self.dark_hud {
            rgba(0xFFFF_FFF0).into()
        } else {
            danger
        };
        let on_ok = self.on_confirm;
        let on_cancel = self.on_cancel;

        h_flex()
            .id(self.id)
            .h(px(if self.dark_hud { 24.0 } else { 28.0 }))
            .px(px(if self.dark_hud { 6.0 } else { 8.0 }))
            .gap_1()
            .items_center()
            .rounded_full()
            .bg(bg)
            .border_1()
            .border_color(danger.opacity(0.6))
            .child(
                div()
                    .text_size(px(if self.dark_hud { 11.0 } else { 12.0 }))
                    .whitespace_nowrap()
                    .text_color(text_color)
                    .child(self.prompt),
            )
            .child(
                Button::new(SharedString::from(format!("{id_str}-ok")))
                    .cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .w(px(if self.dark_hud { 20.0 } else { 22.0 }))
                    .h(px(if self.dark_hud { 20.0 } else { 22.0 }))
                    .p_0()
                    .rounded_full()
                    .danger()
                    .icon(icon(ActionIcon::Check))
                    .tooltip("确认")
                    .on_click(move |ev, window, cx| {
                        if let Some(cb) = on_ok.as_ref() {
                            cb(ev, window, cx);
                        }
                    }),
            )
            .child(
                Button::new(SharedString::from(format!("{id_str}-cancel")))
                    .cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .w(px(if self.dark_hud { 20.0 } else { 22.0 }))
                    .h(px(if self.dark_hud { 20.0 } else { 22.0 }))
                    .p_0()
                    .rounded_full()
                    .when(self.dark_hud, |b| {
                        b.custom(crate::hud_theme::ghost_button_variant(cx))
                    })
                    .when(!self.dark_hud, |b| b.ghost())
                    .icon(icon(ActionIcon::Close))
                    .tooltip("取消")
                    .on_click(move |ev, window, cx| {
                        if let Some(cb) = on_cancel.as_ref() {
                            cb(ev, window, cx);
                        }
                    }),
            )
            .into_any_element()
    }
}
