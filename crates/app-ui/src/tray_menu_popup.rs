use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement,
    Render, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    Screenshot,
    QuickOcr,
    QuickPaste,
    RecordRegion,
    OpenStudio,
    Quit,
}

pub const TRAY_MENU_ITEM_COUNT: usize = 6;
pub const TRAY_MENU_SEPARATOR_COUNT: usize = 2;

/// 计算托盘菜单的动态逻辑尺寸（随条目数、分割线数与字体缩放比例自适应）。
pub fn compute_tray_menu_logical_size(
    item_count: usize,
    separator_count: usize,
    font_scale: f32,
) -> (f32, f32) {
    let scale = font_scale.clamp(0.85, 2.0);
    let width = (256.0 * scale).clamp(240.0, 380.0);
    let header_h = 28.0 * scale;
    let row_h = 32.0 * scale;
    let sep_h = 9.0;
    let chrome_v = 22.0 + item_count.saturating_sub(1) as f32 * 2.0;
    let height = (header_h
        + item_count as f32 * row_h
        + separator_count as f32 * sep_h
        + chrome_v)
        .ceil();
    (width.ceil(), height)
}

/// 托盘菜单键盘循环导航索引计算（纯函数，便于单测）。
pub fn step_tray_menu_index(current: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let cur = current % count;
    if delta < 0 {
        let step = delta.unsigned_abs() % count;
        (cur + count - step) % count
    } else {
        (cur + delta as usize) % count
    }
}

struct TrayMenuItemSpec {
    id: &'static str,
    action: TrayMenuAction,
    icon: ActionIcon,
    label: &'static str,
    shortcut: Option<String>,
    danger: bool,
    separator_after: bool,
}

fn non_empty_shortcut(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// 自定义系统托盘弹出菜单轻量工具浮窗：
/// - 响应 `AppEvent::TrayMenuRequested { screen_x, screen_y }`；
/// - 失焦或按下 `Esc` 自动关闭；支持 `↑`/`↓`/`Enter`/`Esc` 键盘导航；
/// - 展示来自真实设置的快捷键，动态高度并带 `overflow_y_scrollbar()` 极小工作区兜底；
/// - 退出走统一 `request_quit` 守卫。
pub struct TrayMenuPopup {
    services: AppServices,
    items: Vec<TrayMenuItemSpec>,
    selected_index: usize,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    _activation_sub: Subscription,
}

impl TrayMenuPopup {
    pub fn logical_size_for_scale(font_scale: f32) -> (f32, f32) {
        compute_tray_menu_logical_size(TRAY_MENU_ITEM_COUNT, TRAY_MENU_SEPARATOR_COUNT, font_scale)
    }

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

        let cfg = services.settings.load_settings();
        let items = vec![
            TrayMenuItemSpec {
                id: "tray-shot",
                action: TrayMenuAction::Screenshot,
                icon: ActionIcon::Capture,
                label: "极速截图",
                shortcut: non_empty_shortcut(&cfg.screenshot_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-ocr",
                action: TrayMenuAction::QuickOcr,
                icon: ActionIcon::Ocr,
                label: "快速 OCR",
                shortcut: non_empty_shortcut(&cfg.quick_ocr_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-paste",
                action: TrayMenuAction::QuickPaste,
                icon: ActionIcon::Clipboard,
                label: "快捷粘贴",
                shortcut: non_empty_shortcut(&cfg.quick_paste_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-rec",
                action: TrayMenuAction::RecordRegion,
                icon: ActionIcon::Record,
                label: "区域录屏",
                shortcut: non_empty_shortcut(&cfg.record_region_shortcut),
                danger: false,
                separator_after: true,
            },
            TrayMenuItemSpec {
                id: "tray-studio",
                action: TrayMenuAction::OpenStudio,
                icon: ActionIcon::Studio,
                label: "打开工作台",
                shortcut: None,
                danger: false,
                separator_after: true,
            },
            TrayMenuItemSpec {
                id: "tray-quit",
                action: TrayMenuAction::Quit,
                icon: ActionIcon::Quit,
                label: "退出 DockMapper",
                shortcut: None,
                danger: true,
                separator_after: false,
            },
        ];

        Self {
            services,
            items,
            selected_index: 0,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            _activation_sub: activation_sub,
        }
    }

    fn execute_action(&self, action: TrayMenuAction, window: &mut Window) {
        window.remove_window();
        match action {
            TrayMenuAction::Screenshot => self.services.router.trigger_screenshot(),
            TrayMenuAction::QuickOcr => self.services.router.trigger_quick_ocr(),
            TrayMenuAction::QuickPaste => self.services.router.trigger_quick_paste_from_tray(),
            TrayMenuAction::RecordRegion => self.services.router.trigger_record_region(),
            TrayMenuAction::OpenStudio => self.services.router.open_studio(),
            TrayMenuAction::Quit => self.services.router.request_quit(),
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                window.remove_window();
            }
            "down" => {
                cx.stop_propagation();
                self.selected_index = step_tray_menu_index(self.selected_index, 1, self.items.len());
                cx.notify();
            }
            "up" => {
                cx.stop_propagation();
                self.selected_index =
                    step_tray_menu_index(self.selected_index, -1, self.items.len());
                cx.notify();
            }
            "enter" => {
                cx.stop_propagation();
                if let Some(item) = self.items.get(self.selected_index) {
                    self.execute_action(item.action, window);
                }
            }
            _ => {}
        }
    }
}

impl Render for TrayMenuPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let active_bg = cx.theme().list_active;
        let active_border = cx.theme().list_active_border;

        let mut rows = v_flex()
            .id("tray-menu-scroll")
            .flex_1()
            .min_w_0()
            .w_full()
            .gap_0p5()
            .overflow_y_scrollbar();

        for (idx, item) in self.items.iter().enumerate() {
            let selected = idx == self.selected_index;
            let action = item.action;
            let item_fg = if item.danger { danger } else { fg };
            let shortcut = item.shortcut.clone();

            rows = rows.child(
                h_flex()
                    .id(item.id)
                    .w_full()
                    .min_w_0()
                    .h(px(32.0))
                    .px_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(if selected {
                        active_border
                    } else {
                        cx.theme().transparent
                    })
                    .when(selected, |el| el.bg(active_bg))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(item_fg)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.selected_index != idx {
                            this.selected_index = idx;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, _| {
                        this.execute_action(action, window);
                    }))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(icon(item.icon)).small().text_color(item_fg))
                            .child(div().truncate().child(item.label)),
                    )
                    .when_some(shortcut, |el, kbd_text| {
                        el.child(div().flex_shrink_0().child(Kbd::label(kbd_text)))
                    }),
            );

            if item.separator_after {
                rows = rows.child(div().py_1().child(Separator::horizontal()));
            }
        }

        v_flex()
            .size_full()
            .min_w_0()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius_lg)
            .p_1p5()
            .gap_1()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(muted)
                            .child("DockMapper"),
                    )
                    .child(Kbd::label("↑↓")),
            )
            .child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_dynamic_height_scales_with_items_and_font_scale() {
        let (w1, h1) = compute_tray_menu_logical_size(6, 2, 1.0);
        let (w2, h2) = compute_tray_menu_logical_size(6, 2, 1.25);
        let (_, h_more) = compute_tray_menu_logical_size(8, 2, 1.0);
        assert!(w2 > w1);
        assert!(h2 > h1);
        assert!(h_more > h1);
        assert!(h1 >= 240.0);
    }

    #[test]
    fn tray_menu_keyboard_nav_wraps_both_directions() {
        assert_eq!(step_tray_menu_index(0, 1, 6), 1);
        assert_eq!(step_tray_menu_index(5, 1, 6), 0);
        assert_eq!(step_tray_menu_index(0, -1, 6), 5);
        assert_eq!(step_tray_menu_index(3, -1, 6), 2);
        assert_eq!(step_tray_menu_index(0, 1, 0), 0);
    }
}
