use crate::services::AppServices;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, v_flex};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, Styled, Subscription, Window, div, px,
};
use std::time::Instant;

/// 自定义系统托盘弹出菜单轻量工具浮窗：
/// - 响应 `AppEvent::TrayMenuRequested { screen_x, screen_y }`；
/// - 失焦或按下 `Esc` 自动关闭；提供极速截图 / 快速 OCR / 快捷粘贴 / 区域录屏 / 打开工作台 / 退出。
pub struct TrayMenuPopup {
    services: AppServices,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    _activation_sub: Subscription,
}

impl TrayMenuPopup {
    pub const LOGICAL_WIDTH: f32 = 212.0;
    pub const LOGICAL_HEIGHT: f32 = 258.0;

    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let activation_sub = cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active || this.opened_at.elapsed().as_millis() > 220 {
                window.remove_window();
            }
        });

        Self {
            services,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            _activation_sub: activation_sub,
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "escape" {
            cx.stop_propagation();
            window.remove_window();
        }
    }
}

impl Render for TrayMenuPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(px(8.0))
            .p_1p5()
            .gap_1()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child("DockMapper"),
            )
            .child(
                Button::new("tray-shot")
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .label("极速截图")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.trigger_screenshot();
                    })),
            )
            .child(
                Button::new("tray-ocr")
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .label("快速 OCR")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.trigger_quick_ocr();
                    })),
            )
            .child(
                Button::new("tray-paste")
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .label("快捷粘贴 (Quick Paste)")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.trigger_quick_paste();
                    })),
            )
            .child(
                Button::new("tray-rec")
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .label("区域录屏")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.trigger_record_region();
                    })),
            )
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(
                Button::new("tray-studio")
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .label("打开工作台")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.open_studio();
                    })),
            )
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(
                Button::new("tray-quit")
                    .with_size(Size::Small)
                    .ghost()
                    .danger()
                    .w_full()
                    .label("退出 DockMapper")
                    .on_click(cx.listener(|this, _, window, _| {
                        window.remove_window();
                        this.services.router.request_quit();
                    })),
            )
    }
}
