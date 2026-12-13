use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyledExt as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Task, Window, div, prelude::FluentBuilder as _, px,
    rgb, rgba,
};
use platform_win32::taskbar_widget::layout::{
    format_compact_speed, format_cpu_percent, format_gpu_percent, format_memory_percent,
};
use std::time::Duration;
use storage::config::{TaskbarWidgetConfig, TaskbarWidgetItemKind};

fn item_meta(kind: TaskbarWidgetItemKind) -> (&'static str, &'static str, ActionIcon) {
    match kind {
        TaskbarWidgetItemKind::Network => (
            "上传下载网速",
            "紧凑双行 ↑/↓ 等宽显示，自动换算 KB/s 与 MB/s",
            ActionIcon::Network,
        ),
        TaskbarWidgetItemKind::Cpu => ("CPU 使用率", "实时展示处理器总占用百分比", ActionIcon::Cpu),
        TaskbarWidgetItemKind::Memory => (
            "内存使用率",
            "实时展示物理内存已用占比",
            ActionIcon::Memory,
        ),
        TaskbarWidgetItemKind::Gpu => (
            "GPU 使用率",
            "实时展示显卡核心占用百分比",
            ActionIcon::Gpu,
        ),
        TaskbarWidgetItemKind::ScreenshotAction => (
            "截图快捷图标",
            "任务栏一键触发快速截图（自动隐藏主窗与弹窗）",
            ActionIcon::Capture,
        ),
    }
}

/// 「任务栏挂件」设置页：顶部实时模拟任务栏预览 + 独立显隐开关与上下排序管理。
pub struct TaskbarWidgetPage {
    services: AppServices,
    config: TaskbarWidgetConfig,
    preview_dark: bool,
    active: bool,
    last_telemetry_rev: u64,
    _poll_task: Task<()>,
}

impl TaskbarWidgetPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = services
            .settings
            .load_settings()
            .taskbar_widget
            .normalized();
        let preview_dark = cx.theme().is_dark();
        let live = services.live.clone();
        let last_telemetry_rev = live.telemetry_rev();

        let poll_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(900))
                    .await;
                let rev = live.telemetry_rev();
                let updated = this.update_in(cx, |view, window, cx| {
                    if window.is_visible() && view.active && rev != view.last_telemetry_rev {
                        view.last_telemetry_rev = rev;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        Self {
            services,
            config,
            preview_dark,
            active: true,
            last_telemetry_rev,
            _poll_task: poll_task,
        }
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn reload_from_store(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.config = self
            .services
            .settings
            .load_settings()
            .taskbar_widget
            .normalized();
        cx.notify();
    }

    fn persist_and_apply(
        &mut self,
        next: TaskbarWidgetConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.services.settings.save_taskbar_widget(next) {
            Ok(saved) => {
                self.config = saved;
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(format!("保存任务栏挂件设置失败：{err}")),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn toggle_enabled(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.config.clone();
        next.enabled = enabled;
        self.persist_and_apply(next, window, cx);
    }

    fn toggle_item_visible(
        &mut self,
        kind: TaskbarWidgetItemKind,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.config.clone();
        if next.set_item_visible(kind, visible) {
            self.persist_and_apply(next, window, cx);
        }
    }

    fn move_item_up(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.config.clone();
        if next.move_item_up(index) {
            self.persist_and_apply(next, window, cx);
        }
    }

    fn move_item_down(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.config.clone();
        if next.move_item_down(index) {
            self.persist_and_apply(next, window, cx);
        }
    }

    fn reset_widget_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.persist_and_apply(TaskbarWidgetConfig::default(), window, cx);
        window.push_notification(Notification::info("已恢复任务栏挂件默认顺序与显隐"), cx);
    }

    fn sample_values(&self) -> (String, String, String, String, String) {
        let (_, entries, _) = self.services.live.telemetry_snapshot();
        if let Some(latest) = entries.last() {
            let p = &latest.point;
            (
                format!("↑{}", format_compact_speed(p.net_tx_bytes_per_sec)),
                format!("↓{}", format_compact_speed(p.net_rx_bytes_per_sec)),
                format_cpu_percent(p),
                format_memory_percent(p),
                format_gpu_percent(p),
            )
        } else {
            (
                "↑12.4 KB/s".into(),
                "↓1.25 MB/s".into(),
                "CPU 18%".into(),
                "MEM 54%".into(),
                "GPU 12%".into(),
            )
        }
    }
}

impl Render for TaskbarWidgetPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (up_text, down_text, cpu_text, mem_text, gpu_text) = self.sample_values();
        let enabled = self.config.enabled;
        let visible_count = self.config.items.iter().filter(|i| i.visible).count();

        let status_badge = if enabled && visible_count > 0 {
            Tag::success().small().child(format!("已启用 · {visible_count} 项"))
        } else if enabled {
            Tag::warning().small().child("无可见项（自动隐藏）")
        } else {
            Tag::secondary().small().child("已关闭")
        };

        let header = page_header(
            "任务栏挂件",
            Some(
                "在 Windows 任务栏右侧安全区展示网速、CPU/内存/GPU 使用率与截图快捷图标；修改开关与顺序即时生效。"
                    .into(),
            ),
            Some(status_badge.into_any_element()),
            None,
            Some(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_sm().font_medium().child("启用挂件"))
                            .child(
                                Switch::new("taskbar-widget-master-switch")
                                    .checked(enabled)
                                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                        this.toggle_enabled(*checked, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        Button::new("taskbar-widget-reset")
                            .ghost()
                            .with_size(Size::Small)
                            .icon(icon(ActionIcon::Reset))
                            .label("恢复默认")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_widget_defaults(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            cx,
        );

        // 顶部模拟任务栏配色
        let preview_dark = self.preview_dark;
        let bar_bg = if preview_dark {
            rgb(0x1C2128)
        } else {
            rgb(0xEEF2F7)
        };
        let bar_border = if preview_dark {
            rgba(0xFFFFFF22)
        } else {
            rgba(0x00000018)
        };
        let bar_text = if preview_dark {
            rgb(0xF3F6FA)
        } else {
            rgb(0x1A1F29)
        };
        let bar_muted = if preview_dark {
            rgb(0x9CA3AF)
        } else {
            rgb(0x64748B)
        };
        let up_color = if preview_dark {
            rgb(0x7DD3FC)
        } else {
            rgb(0x0D6EFD)
        };
        let down_color = if preview_dark {
            rgb(0x6EE7B7)
        } else {
            rgb(0x0F766E)
        };
        let icon_pill_bg = if preview_dark {
            rgba(0xFFFFFF18)
        } else {
            rgba(0x00000012)
        };
        let taskbar_slot_pill = if preview_dark {
            rgba(0xFFFFFF14)
        } else {
            rgba(0x00000010)
        };

        let mut preview_items = h_flex().items_center().gap_2();
        if !enabled {
            preview_items = preview_items.child(
                div()
                    .text_xs()
                    .text_color(bar_muted)
                    .child("挂件已关闭（打开右上角「启用挂件」立即显示）"),
            );
        } else if visible_count == 0 {
            preview_items = preview_items.child(
                div()
                    .text_xs()
                    .text_color(bar_muted)
                    .child("未启用任何项目，任务栏挂件自动隐藏"),
            );
        } else {
            for item in self.config.items.iter().filter(|i| i.visible) {
                match item.kind {
                    TaskbarWidgetItemKind::Network => {
                        preview_items = preview_items.child(
                            v_flex()
                                .w(px(88.0))
                                .items_end()
                                .justify_center()
                                .font_family("Consolas")
                                .text_size(px(11.0))
                                .line_height(px(14.0))
                                .child(div().text_color(up_color).child(up_text.clone()))
                                .child(div().text_color(down_color).child(down_text.clone())),
                        );
                    }
                    TaskbarWidgetItemKind::Cpu => {
                        preview_items = preview_items.child(
                            div()
                                .w(px(62.0))
                                .text_center()
                                .font_family("Consolas")
                                .text_xs()
                                .font_semibold()
                                .text_color(bar_text)
                                .child(cpu_text.clone()),
                        );
                    }
                    TaskbarWidgetItemKind::Memory => {
                        preview_items = preview_items.child(
                            div()
                                .w(px(66.0))
                                .text_center()
                                .font_family("Consolas")
                                .text_xs()
                                .font_semibold()
                                .text_color(bar_text)
                                .child(mem_text.clone()),
                        );
                    }
                    TaskbarWidgetItemKind::Gpu => {
                        preview_items = preview_items.child(
                            div()
                                .w(px(62.0))
                                .text_center()
                                .font_family("Consolas")
                                .text_xs()
                                .font_semibold()
                                .text_color(bar_text)
                                .child(gpu_text.clone()),
                        );
                    }
                    TaskbarWidgetItemKind::ScreenshotAction => {
                        preview_items = preview_items.child(
                            h_flex()
                                .id("preview-screenshot-btn")
                                .w(px(28.0))
                                .h(px(26.0))
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .bg(icon_pill_bg)
                                .cursor_pointer()
                                .text_color(bar_text)
                                .child(Icon::new(icon(ActionIcon::Capture)).size(px(14.0)))
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.services.router.trigger_screenshot();
                                })),
                        );
                    }
                }
            }
        }

        let preview_card = GroupBox::new().outline().title("任务栏实时预览").child(
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("按当前显隐与排序实时模拟；实际挂件将自动适配 Windows 深/浅任务栏与 DPI，全屏应用时自动隐藏。"),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("preview-mode-dark")
                                        .with_size(Size::XSmall)
                                        .icon(icon(ActionIcon::Moon))
                                        .label("深色任务栏")
                                        .when(preview_dark, |b| b.primary())
                                        .when(!preview_dark, |b| b.ghost())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preview_dark = true;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("preview-mode-light")
                                        .with_size(Size::XSmall)
                                        .icon(icon(ActionIcon::Sun))
                                        .label("浅色任务栏")
                                        .when(!preview_dark, |b| b.primary())
                                        .when(preview_dark, |b| b.ghost())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preview_dark = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .h(px(46.0))
                        .px_3()
                        .items_center()
                        .justify_between()
                        .rounded_md()
                        .border_1()
                        .border_color(bar_border)
                        .bg(bar_bg)
                        .child(
                            // 模拟左侧/居中任务栏图标占位
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().w(px(22.0)).h(px(22.0)).rounded_sm().bg(taskbar_slot_pill))
                                .child(div().w(px(22.0)).h(px(22.0)).rounded_sm().bg(taskbar_slot_pill))
                                .child(div().w(px(22.0)).h(px(22.0)).rounded_sm().bg(taskbar_slot_pill)),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_3()
                                .child(preview_items)
                                .child(div().w(px(1.0)).h(px(22.0)).bg(bar_border))
                                .child(
                                    v_flex()
                                        .items_end()
                                        .text_size(px(10.0))
                                        .line_height(px(13.0))
                                        .text_color(bar_muted)
                                        .child("12:00")
                                        .child("2026/12/14"),
                                ),
                        ),
                ),
        );

        let total = self.config.items.len();
        let mut item_rows = v_flex().w_full();
        for (idx, item) in self.config.items.iter().enumerate() {
            let kind = item.kind;
            let visible = item.visible;
            let (title, desc, action_icon) = item_meta(kind);
            let sample = match kind {
                TaskbarWidgetItemKind::Network => format!("{up_text}  {down_text}"),
                TaskbarWidgetItemKind::Cpu => cpu_text.clone(),
                TaskbarWidgetItemKind::Memory => mem_text.clone(),
                TaskbarWidgetItemKind::Gpu => gpu_text.clone(),
                TaskbarWidgetItemKind::ScreenshotAction => "快捷按钮".into(),
            };

            if idx > 0 {
                item_rows = item_rows.child(Separator::horizontal());
            }

            item_rows = item_rows.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_2p5()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(
                                h_flex()
                                    .w(px(32.0))
                                    .h(px(32.0))
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .bg(cx.theme().secondary)
                                    .text_color(cx.theme().foreground)
                                    .child(Icon::new(icon(action_icon)).size(px(16.0))),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_sm().font_medium().child(title))
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(cx.theme().secondary)
                                                    .font_family("Consolas")
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(sample),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(desc),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .child(
                                Switch::new(("taskbar-item-switch", idx))
                                    .checked(visible)
                                    .on_click(cx.listener(
                                        move |this, checked: &bool, window, cx| {
                                            this.toggle_item_visible(kind, *checked, window, cx);
                                        },
                                    )),
                            )
                            .child(
                                Button::new(("taskbar-item-up", idx))
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icon(ActionIcon::ArrowUp))
                                    .tooltip("上移")
                                    .accessibility_label(format!("上移{title}"))
                                    .disabled(idx == 0)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.move_item_up(idx, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("taskbar-item-down", idx))
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icon(ActionIcon::ArrowDown))
                                    .tooltip("下移")
                                    .accessibility_label(format!("下移{title}"))
                                    .disabled(idx + 1 >= total)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.move_item_down(idx, window, cx);
                                    })),
                            ),
                    ),
            );
        }

        let items_card = GroupBox::new()
            .outline()
            .title("挂件项目显隐与排序")
            .child(item_rows);

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(
                v_flex()
                    .id("taskbar-widget-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_4()
                    .gap_4()
                    .child(preview_card)
                    .child(items_card),
            )
    }
}
