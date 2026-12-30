use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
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
    CustomCapture,
    QuickPin,
    PinGroups,
    QuickPaste,
    OpenStudio,
    Quit,
}

pub const TRAY_MENU_ITEM_COUNT: usize = 7;
pub const TRAY_MENU_SEPARATOR_COUNT: usize = 2;
pub const TRAY_MENU_BASE_WIDTH: f32 = 216.0;
pub const TRAY_MENU_ROW_HEIGHT: f32 = 26.0;
pub const TRAY_MENU_SEPARATOR_HEIGHT: f32 = 7.0;
pub const TRAY_MENU_OUTER_PADDING: f32 = 4.0;
pub const TRAY_MENU_ROW_GAP: f32 = 1.0;

/// 计算托盘菜单的紧凑动态逻辑尺寸（贴合原生 Win11 / macOS 上下文菜单密度，无多余上下空白）。
pub fn compute_tray_menu_logical_size(
    item_count: usize,
    separator_count: usize,
    font_scale: f32,
) -> (f32, f32) {
    let scale = font_scale.clamp(0.85, 1.75);
    let width = (TRAY_MENU_BASE_WIDTH * scale).clamp(204.0, 304.0);
    let row_h = (TRAY_MENU_ROW_HEIGHT * scale).round();
    let total_children = item_count + separator_count;
    let gaps = total_children.saturating_sub(1) as f32 * TRAY_MENU_ROW_GAP;
    let chrome_v = TRAY_MENU_OUTER_PADDING * 2.0 + 2.0; // 上下内边距 + 1px 顶底边框
    let height = (item_count as f32 * row_h
        + separator_count as f32 * TRAY_MENU_SEPARATOR_HEIGHT
        + gaps
        + chrome_v)
        .ceil();
    (width.ceil(), height)
}

/// 将存储层热键文案标准化为轻量紧凑展示格式（如 `Control+Shift+V` -> `Ctrl+Shift+V`）。
pub fn format_compact_shortcut(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<String> = trimmed
        .split('+')
        .map(|part| {
            let p = part.trim();
            match p.to_ascii_lowercase().as_str() {
                "control" | "ctrl" => "Ctrl".to_string(),
                "shift" => "Shift".to_string(),
                "alt" => "Alt".to_string(),
                "win" | "super" | "meta" => "Win".to_string(),
                "printscreen" | "prtsc" => "PrtSc".to_string(),
                _ => p.to_string(),
            }
        })
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("+"))
    }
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
    format_compact_shortcut(raw)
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
                label: "快速截图",
                shortcut: non_empty_shortcut(&cfg.screenshot_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-custom-shot",
                action: TrayMenuAction::CustomCapture,
                icon: ActionIcon::CaptureSettings,
                label: "自定义 / 延时截图",
                shortcut: non_empty_shortcut(&cfg.custom_capture_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-pin",
                action: TrayMenuAction::QuickPin,
                icon: ActionIcon::Pin,
                label: "快速贴图",
                shortcut: non_empty_shortcut(&cfg.quick_pin_shortcut),
                danger: false,
                separator_after: false,
            },
            TrayMenuItemSpec {
                id: "tray-pin-groups",
                action: TrayMenuAction::PinGroups,
                icon: ActionIcon::Group,
                label: "贴图分组",
                shortcut: non_empty_shortcut(&cfg.pin_prefs.switch_group_shortcut),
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
                separator_after: true,
            },
            TrayMenuItemSpec {
                id: "tray-studio",
                action: TrayMenuAction::OpenStudio,
                icon: ActionIcon::Studio,
                label: "打开主窗口",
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
            TrayMenuAction::CustomCapture => self.services.router.open_custom_capture(),
            TrayMenuAction::QuickPin => self.services.router.trigger_quick_pin(),
            TrayMenuAction::PinGroups => self.services.router.open_pin_groups(),
            TrayMenuAction::QuickPaste => self.services.router.trigger_quick_paste_from_tray(),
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
        let bg = cx.theme().popover;
        let fg = cx.theme().popover_foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let hover_bg = cx.theme().accent;
        let active_bg = cx.theme().accent;
        let danger_hover_bg = danger.opacity(0.12);
        let mono_font = cx.theme().mono_font_family.clone();
        let font_scale = (f32::from(cx.theme().font_size) / 16.0).clamp(0.85, 1.75);
        let row_h = (TRAY_MENU_ROW_HEIGHT * font_scale).round();

        let mut rows = v_flex()
            .id("tray-menu-scroll")
            .flex_1()
            .min_w_0()
            .w_full()
            .gap(px(TRAY_MENU_ROW_GAP))
            .overflow_y_scrollbar();

        for (idx, item) in self.items.iter().enumerate() {
            let selected = idx == self.selected_index;
            let action = item.action;
            let item_fg = if item.danger { danger } else { fg };
            let row_active_bg = if item.danger { danger_hover_bg } else { active_bg };
            let row_hover_bg = if item.danger { danger_hover_bg } else { hover_bg };
            let shortcut = item.shortcut.clone();

            rows = rows.child(
                h_flex()
                    .id(item.id)
                    .w_full()
                    .min_w_0()
                    .h(px(row_h))
                    .px(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .rounded(crate::themes::tokens::small_radius(cx))
                    .when(selected, |el| el.bg(row_active_bg))
                    .hover(move |s| s.bg(row_hover_bg))
                    .cursor_pointer()
                    .text_xs()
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
                            .gap(px(7.0))
                            .items_center()
                            .child(Icon::new(icon(item.icon)).xsmall().text_color(item_fg))
                            .child(div().truncate().font_medium().child(item.label)),
                    )
                    .when_some(shortcut, |el, kbd_text| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono_font.clone())
                                .text_size(px(10.5))
                                .text_color(muted)
                                .child(kbd_text),
                        )
                    }),
            );

            if item.separator_after {
                rows = rows.child(
                    div()
                        .w_full()
                        .px(px(6.0))
                        .py(px(3.0))
                        .child(Separator::horizontal()),
                );
            }
        }

        v_flex()
            .size_full()
            .min_w_0()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius)
            .p(px(TRAY_MENU_OUTER_PADDING))
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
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
        assert!((204.0..=224.0).contains(&w1), "compact tray width: {w1}");
        assert!((178.0..=196.0).contains(&h1), "compact tray height: {h1}");
    }

    #[test]
    fn tray_menu_compact_shortcut_normalizes_modifiers() {
        assert_eq!(
            format_compact_shortcut("Control+Shift+V").as_deref(),
            Some("Ctrl+Shift+V")
        );
        assert_eq!(
            format_compact_shortcut("Ctrl + Alt + PrintScreen").as_deref(),
            Some("Ctrl+Alt+PrtSc")
        );
        assert_eq!(format_compact_shortcut("   "), None);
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
