use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Task, Window, div, prelude::FluentBuilder as _, px, rgb, rgba,
};
use platform_win32::events::TelemetryPoint;
use platform_win32::taskbar_widget::layout::{
    TaskbarWidgetSpec, WidgetGroupSpec, WidgetItemKind, WidgetMemoryMode,
    estimate_preferred_width, format_item_value,
};
use std::time::Duration;
use storage::config::{
    FIXED_TASKBAR_FONT_FAMILY, MemoryDisplayMode, TaskbarWidgetConfig, TaskbarWidgetItemKind,
    TaskbarWidgetPreset,
};

#[derive(Clone, Debug)]
struct SimpleOption {
    value: String,
    label: SharedString,
}

impl SimpleOption {
    fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

impl SelectItem for SimpleOption {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone, Copy)]
struct DragMetricPayload {
    kind: TaskbarWidgetItemKind,
}

#[derive(Clone, Copy)]
struct DragGroupPayload {
    group_index: usize,
}

struct DragGhostView {
    label: SharedString,
    action_icon: ActionIcon,
}

impl Render for DragGhostView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().primary)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .opacity(0.92)
            .child(Icon::new(icon(self.action_icon)).size(px(14.0)))
            .child(div().text_xs().font_medium().child(self.label.clone()))
    }
}

fn item_meta(kind: TaskbarWidgetItemKind) -> (&'static str, ActionIcon) {
    match kind {
        TaskbarWidgetItemKind::Upload => ("上传网速", ActionIcon::ArrowUp),
        TaskbarWidgetItemKind::Download => ("下载网速", ActionIcon::ArrowDown),
        TaskbarWidgetItemKind::Cpu => ("CPU", ActionIcon::Cpu),
        TaskbarWidgetItemKind::Memory => ("内存", ActionIcon::Memory),
        TaskbarWidgetItemKind::Gpu => ("GPU", ActionIcon::Gpu),
        TaskbarWidgetItemKind::Vram => ("显存", ActionIcon::Studio),
        TaskbarWidgetItemKind::DiskRead => ("磁盘读", ActionIcon::Import),
        TaskbarWidgetItemKind::DiskWrite => ("磁盘写", ActionIcon::Export),
    }
}

fn map_kind(k: TaskbarWidgetItemKind) -> WidgetItemKind {
    match k {
        TaskbarWidgetItemKind::Upload => WidgetItemKind::Upload,
        TaskbarWidgetItemKind::Download => WidgetItemKind::Download,
        TaskbarWidgetItemKind::Cpu => WidgetItemKind::Cpu,
        TaskbarWidgetItemKind::Memory => WidgetItemKind::Memory,
        TaskbarWidgetItemKind::Gpu => WidgetItemKind::Gpu,
        TaskbarWidgetItemKind::Vram => WidgetItemKind::Vram,
        TaskbarWidgetItemKind::DiskRead => WidgetItemKind::DiskRead,
        TaskbarWidgetItemKind::DiskWrite => WidgetItemKind::DiskWrite,
    }
}

fn to_preview_spec(cfg: &TaskbarWidgetConfig) -> TaskbarWidgetSpec {
    let map_m = |m: MemoryDisplayMode| match m {
        MemoryDisplayMode::Percent => WidgetMemoryMode::Percent,
        MemoryDisplayMode::UsedGb => WidgetMemoryMode::UsedGb,
    };
    TaskbarWidgetSpec {
        enabled: cfg.enabled,
        groups: cfg
            .groups
            .iter()
            .map(|g| WidgetGroupSpec {
                items: g.items.iter().copied().map(map_kind).collect(),
            })
            .collect(),
        memory_display_mode: map_m(cfg.memory_display_mode),
        vram_display_mode: map_m(cfg.vram_display_mode),
        show_bottom_bar: cfg.show_bottom_bar,
        dim_zero_speed: cfg.dim_zero_speed,
        compact_units: cfg.compact_units,
        single_row_font_size: cfg.single_row_font_size,
        double_row_font_size: cfg.double_row_font_size,
        font_weight: cfg.font_weight,
        group_gap: cfg.group_gap,
        horizontal_offset: cfg.horizontal_offset,
    }
}

fn weight_options() -> Vec<SimpleOption> {
    vec![
        SimpleOption::new("300", "细体 300"),
        SimpleOption::new("400", "常规 400"),
        SimpleOption::new("500", "中等 500"),
        SimpleOption::new("600", "半粗 600"),
        SimpleOption::new("700", "粗体 700"),
    ]
}

fn memory_mode_options() -> Vec<SimpleOption> {
    vec![
        SimpleOption::new("percent", "百分比 (54%)"),
        SimpleOption::new("used_gb", "已用 GB (17.2G)"),
    ]
}

fn weight_to_row(w: u16) -> usize {
    match w {
        0..=349 => 0,
        350..=449 => 1,
        450..=549 => 2,
        550..=649 => 3,
        _ => 4,
    }
}

fn mem_mode_to_row(m: MemoryDisplayMode) -> usize {
    match m {
        MemoryDisplayMode::Percent => 0,
        MemoryDisplayMode::UsedGb => 1,
    }
}

/// 「任务栏挂件」设置页：原生 GPUI 拖拽自由分组 + 5 张模块化 `GroupBox` 卡片 + 全宽 3 档响应式布局。
pub struct TaskbarWidgetPage {
    services: AppServices,
    config: TaskbarWidgetConfig,
    preview_dark: bool,
    active: bool,
    last_telemetry_rev: u64,
    weight_select: Entity<SelectState<SearchableVec<SimpleOption>>>,
    mem_mode_select: Entity<SelectState<SearchableVec<SimpleOption>>>,
    vram_mode_select: Entity<SelectState<SearchableVec<SimpleOption>>>,
    _subs: Vec<Subscription>,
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

        let w_row = weight_to_row(config.font_weight);
        let weight_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(weight_options()),
                Some(IndexPath::default().row(w_row)),
                window,
                cx,
            )
        });
        let m_row = mem_mode_to_row(config.memory_display_mode);
        let mem_mode_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(memory_mode_options()),
                Some(IndexPath::default().row(m_row)),
                window,
                cx,
            )
        });
        let v_row = mem_mode_to_row(config.vram_display_mode);
        let vram_mode_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(memory_mode_options()),
                Some(IndexPath::default().row(v_row)),
                window,
                cx,
            )
        });

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&weight_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(val)) = ev {
                    if let Ok(w) = val.parse::<u16>() {
                        this.update_config(|c| c.font_weight = w, window, cx);
                    }
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&mem_mode_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(val)) = ev {
                    let mode = if val == "used_gb" {
                        MemoryDisplayMode::UsedGb
                    } else {
                        MemoryDisplayMode::Percent
                    };
                    this.update_config(|c| c.memory_display_mode = mode, window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&vram_mode_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(val)) = ev {
                    let mode = if val == "used_gb" {
                        MemoryDisplayMode::UsedGb
                    } else {
                        MemoryDisplayMode::Percent
                    };
                    this.update_config(|c| c.vram_display_mode = mode, window, cx);
                }
            }),
        );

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
            weight_select,
            mem_mode_select,
            vram_mode_select,
            _subs: subs,
            _poll_task: poll_task,
        }
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn reload_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config = self
            .services
            .settings
            .load_settings()
            .taskbar_widget
            .normalized();
        self.sync_selects(window, cx);
        cx.notify();
    }

    fn sync_selects(&self, window: &mut Window, cx: &mut Context<Self>) {
        let w_row = weight_to_row(self.config.font_weight);
        self.weight_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(w_row)), window, cx);
        });
        let m_row = mem_mode_to_row(self.config.memory_display_mode);
        self.mem_mode_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(m_row)), window, cx);
        });
        let v_row = mem_mode_to_row(self.config.vram_display_mode);
        self.vram_mode_select.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(v_row)), window, cx);
        });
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

    fn update_config(
        &mut self,
        mutate: impl FnOnce(&mut TaskbarWidgetConfig),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.config.clone();
        mutate(&mut next);
        next.normalize();
        self.persist_and_apply(next, window, cx);
    }

    fn latest_telemetry(&self) -> TelemetryPoint {
        let (_, entries, _) = self.services.live.telemetry_snapshot();
        if let Some(latest) = entries.last() {
            latest.point.clone()
        } else {
            TelemetryPoint {
                cpu_percent: 18.0,
                mem_used_mb: 17_612,
                mem_total_mb: 32_768,
                memory_used_bytes: 17_612 * 1_048_576,
                memory_total_bytes: 32_768 * 1_048_576,
                memory_percent: 54.0,
                gpu_percent: Some(12.0),
                vram_used_bytes: Some(4_300 * 1_048_576),
                vram_total_bytes: Some(12_288 * 1_048_576),
                vram_percent: Some(35.0),
                net_tx_bytes_per_sec: 45 * 1024,
                net_rx_bytes_per_sec: 1_280 * 1024,
                disk_read_bytes_per_sec: 2_400_000.0,
                disk_write_bytes_per_sec: 0.0,
                ..Default::default()
            }
        }
    }
}

impl Render for TaskbarWidgetPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_w = f32::from(window.viewport_size().width);
        let telemetry = self.latest_telemetry();
        let preview_spec = to_preview_spec(&self.config);
        let est_width = estimate_preferred_width(&preview_spec).round() as i32;
        let enabled = self.config.enabled;
        let active_count = self.config.active_item_count();
        let group_count = self.config.groups.len();
        let primary_color = cx.theme().primary;
        let border_color = cx.theme().border;
        let secondary_bg = cx.theme().secondary;
        let muted_fg = cx.theme().muted_foreground;

        let status_badge = if enabled && active_count > 0 {
            Tag::success()
                .small()
                .child(format!("已启用 · {group_count} 组 / {active_count} 项"))
        } else if enabled {
            Tag::warning().small().child("无可见项（自动隐藏）")
        } else {
            Tag::secondary().small().child("已关闭")
        };

        let header = page_header(
            "任务栏挂件",
            Some("拖拽自由组合 1~2 项单/双行分组，支持固定宽度防晃动、微软雅黑多字重与带底色底部进度条。".into()),
            Some(status_badge.into_any_element()),
            None,
            Some(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().text_xs().font_medium().child("启用挂件"))
                            .child(
                                Switch::new("taskbar-widget-master-switch")
                                    .checked(enabled)
                                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                        let v = *checked;
                                        this.update_config(|c| c.enabled = v, window, cx);
                                    })),
                            ),
                    )
                    .child(Separator::vertical().h(px(16.0)))
                    .child(
                        Button::new("taskbar-widget-reset")
                            .ghost()
                            .with_size(Size::XSmall)
                            .icon(icon(ActionIcon::Reset))
                            .label("恢复默认")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.persist_and_apply(TaskbarWidgetConfig::default(), window, cx);
                                this.sync_selects(window, cx);
                                window.push_notification(
                                    Notification::info("已恢复任务栏挂件默认配置"),
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            ),
            cx,
        );

        // ====================================================================
        // 卡片 1（全宽）：实时效果预览
        // ====================================================================
        let preview_dark = self.preview_dark;
        let bar_bg = if preview_dark { rgb(0x1C2128) } else { rgb(0xEEF2F7) };
        let bar_border = if preview_dark { rgba(0xFFFFFF22) } else { rgba(0x00000018) };
        let bar_text = if preview_dark { rgb(0xF4F4F5) } else { rgb(0x18181B) };
        let bar_muted = if preview_dark { rgb(0xD4D4D8) } else { rgb(0x3F3F46) };
        let bar_track = if preview_dark { rgba(0xFFFFFF42) } else { rgba(0x00000038) };
        let taskbar_slot_pill = if preview_dark { rgba(0xFFFFFF14) } else { rgba(0x00000010) };

        let font_weight = match self.config.font_weight {
            0..=349 => FontWeight::LIGHT,
            350..=449 => FontWeight::NORMAL,
            450..=549 => FontWeight::MEDIUM,
            550..=649 => FontWeight::SEMIBOLD,
            _ => FontWeight::BOLD,
        };

        let mut preview_groups = h_flex().items_center().gap(px(self.config.group_gap));
        if !enabled {
            preview_groups = preview_groups.child(
                div()
                    .text_xs()
                    .text_color(bar_muted)
                    .child("挂件已关闭（打开右上角「启用挂件」立即显示）"),
            );
        } else if self.config.groups.is_empty() {
            preview_groups = preview_groups.child(
                div()
                    .text_xs()
                    .text_color(bar_muted)
                    .child("未添加任何监控项，任务栏挂件自动隐藏"),
            );
        } else {
            for group in &self.config.groups {
                let is_double = group.items.len() >= 2;
                let font_size = if is_double {
                    self.config.double_row_font_size
                } else {
                    self.config.single_row_font_size
                };
                let icon_size = if is_double { 12.5 } else { 15.5 };

                let mut col = v_flex().justify_center().gap(px(1.5));

                for &kind in &group.items {
                    let (_, action_icon) = item_meta(kind);
                    let (val_text, pct, dimmed) =
                        format_item_value(map_kind(kind), &telemetry, &preview_spec);
                    let mut row_el = v_flex().gap(px(1.0)).child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(3.0))
                            .text_color(bar_text)
                            .when(dimmed, |el| el.opacity(0.45))
                            .child(Icon::new(icon(action_icon)).size(px(icon_size)))
                            .child(
                                div()
                                    .font_family(FIXED_TASKBAR_FONT_FAMILY)
                                    .text_size(px(font_size))
                                    .line_height(px(font_size * 1.15))
                                    .font_weight(font_weight)
                                    .child(val_text),
                            ),
                    );
                    if self.config.show_bottom_bar {
                        if let Some(p) = pct {
                            let fill_ratio = (p.clamp(0.0, 100.0) / 100.0).max(0.06);
                            row_el = row_el.child(
                                div()
                                    .w_full()
                                    .h(px(2.0))
                                    .rounded_full()
                                    .bg(bar_track)
                                    .child(
                                        div()
                                            .w(px(36.0 * fill_ratio))
                                            .h(px(2.0))
                                            .rounded_full()
                                            .bg(bar_text),
                                    ),
                            );
                        }
                    }
                    col = col.child(row_el);
                }
                preview_groups = preview_groups.child(col);
            }
        }

        let preview_card = GroupBox::new().outline().title("实时效果预览").child(
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(Tag::secondary().small().child(format!("{group_count} 组")))
                                .child(Tag::secondary().small().child("固定宽度"))
                                .child(Tag::secondary().small().child(format!("预计宽 {est_width}px"))),
                        )
                        .child(
                            TabBar::new("preview-theme-tabs")
                                .pill()
                                .xsmall()
                                .selected_index(if preview_dark { 0 } else { 1 })
                                .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                    this.preview_dark = *idx == 0;
                                    cx.notify();
                                }))
                                .child(Tab::new().label("深色任务栏"))
                                .child(Tab::new().label("浅色任务栏")),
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
                                .child(preview_groups)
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

        // ====================================================================
        // 卡片 2（全宽）：原生拖拽自由分组编排
        // ====================================================================
        let make_insert_slot = |slot_idx: usize, cx: &mut Context<Self>| {
            div()
                .id(("insert-slot", slot_idx))
                .w(px(14.0))
                .min_h(px(74.0))
                .rounded_md()
                .border_1()
                .border_color(rgba(0x00000000))
                .drag_over::<DragMetricPayload>(move |s, _, _, _| {
                    s.border_color(primary_color).bg(rgba(0x3B82F622))
                })
                .drag_over::<DragGroupPayload>(move |s, _, _, _| {
                    s.border_color(primary_color).bg(rgba(0x3B82F622))
                })
                .on_drop(cx.listener(move |this, payload: &DragMetricPayload, window, cx| {
                    this.update_config(
                        |c| {
                            c.insert_item_as_new_group(payload.kind, slot_idx);
                        },
                        window,
                        cx,
                    );
                }))
                .on_drop(cx.listener(move |this, payload: &DragGroupPayload, window, cx| {
                    let target = slot_idx.min(this.config.groups.len().saturating_sub(1));
                    this.update_config(
                        |c| {
                            c.move_group_to(payload.group_index, target);
                        },
                        window,
                        cx,
                    );
                }))
        };

        let mut groups_board = h_flex().items_stretch().flex_wrap().gap_y_2();
        groups_board = groups_board.child(make_insert_slot(0, cx));

        for (g_idx, group) in self.config.groups.iter().enumerate() {
            let is_double = group.items.len() == 2;
            let group_items_snapshot = group.items.clone();

            let mut item_stack = v_flex().gap_1p5().w_full();
            for (i_pos, &item_kind) in group.items.iter().enumerate() {
                let (title, action_icon) = item_meta(item_kind);
                let place_top = i_pos == 0;
                let allow_items = group_items_snapshot.clone();
                let item_chip = h_flex()
                    .id(("group-item", g_idx * 10 + item_kind as usize))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(secondary_bg)
                    .border_1()
                    .border_color(rgba(0x00000000))
                    .cursor_grab()
                    .on_drag(DragMetricPayload { kind: item_kind }, move |_, _, _, cx| {
                        cx.new(|_| DragGhostView {
                            label: title.into(),
                            action_icon,
                        })
                    })
                    .can_drop(move |any, _window, _cx| {
                        if let Some(p) = any.downcast_ref::<DragMetricPayload>() {
                            allow_items.len() < 2 || allow_items.contains(&p.kind)
                        } else {
                            false
                        }
                    })
                    .drag_over::<DragMetricPayload>(move |s, _, _, _| {
                        s.border_color(primary_color)
                    })
                    .on_drop(cx.listener(move |this, payload: &DragMetricPayload, window, cx| {
                        this.update_config(
                            |c| {
                                c.drop_item_into_group(payload.kind, g_idx, place_top);
                            },
                            window,
                            cx,
                        );
                    }))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(Icon::new(icon(action_icon)).size(px(14.0)))
                            .child(div().text_xs().font_medium().child(title)),
                    )
                    .child(
                        Button::new(("rm-item", g_idx * 10 + item_kind as usize))
                            .ghost()
                            .with_size(Size::XSmall)
                            .icon(icon(ActionIcon::Close))
                            .tooltip("移出到未启用池")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.update_config(
                                    |c| {
                                        c.remove_item(item_kind);
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    );
                item_stack = item_stack.child(item_chip);
            }

            // 单行组底部提供显式“拖入合并为双行”落点
            if !is_double {
                let single_item = group.items[0];
                item_stack = item_stack.child(
                    div()
                        .id(("merge-bottom-slot", g_idx))
                        .w_full()
                        .py_1()
                        .px_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(border_color)
                        .text_size(px(11.0))
                        .text_color(muted_fg)
                        .text_center()
                        .child("拖入指标合并为双行")
                        .can_drop(move |any, _, _| {
                            any.downcast_ref::<DragMetricPayload>()
                                .is_some_and(|p| p.kind != single_item)
                        })
                        .drag_over::<DragMetricPayload>(move |s, _, _, _| {
                            s.border_color(primary_color).bg(rgba(0x3B82F61A))
                        })
                        .on_drop(cx.listener(
                            move |this, payload: &DragMetricPayload, window, cx| {
                                this.update_config(
                                    |c| {
                                        c.drop_item_into_group(payload.kind, g_idx, false);
                                    },
                                    window,
                                    cx,
                                );
                            },
                        )),
                );
            }

            let group_card = v_flex()
                .id(("group-card", g_idx))
                .w(px(164.0))
                .p_2()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(border_color)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .id(("group-drag-handle", g_idx))
                                .items_center()
                                .gap_1()
                                .cursor_grab()
                                .on_drag(DragGroupPayload { group_index: g_idx }, move |_, _, _, cx| {
                                    cx.new(|_| DragGhostView {
                                        label: format!("分组 {}", g_idx + 1).into(),
                                        action_icon: ActionIcon::DragHandle,
                                    })
                                })
                                .child(Icon::new(icon(ActionIcon::DragHandle)).size(px(13.0)))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(format!(
                                            "分组 {} · {}",
                                            g_idx + 1,
                                            if is_double { "双行" } else { "单行" }
                                        )),
                                ),
                        )
                        .when(is_double, |row| {
                            row.child(
                                Button::new(("swap-group", g_idx))
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icon(ActionIcon::Swap))
                                    .tooltip("上下互换")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.update_config(
                                            |c| {
                                                c.swap_group_items(g_idx);
                                            },
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        }),
                )
                .child(item_stack);

            groups_board = groups_board
                .child(group_card)
                .child(make_insert_slot(g_idx + 1, cx));
        }

        let unused = self.config.unused_items();
        let mut unused_pool = h_flex()
            .id("unused-metrics-pool")
            .w_full()
            .min_h(px(44.0))
            .p_2()
            .gap_2()
            .flex_wrap()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .drag_over::<DragMetricPayload>(move |s, _, _, _| {
                s.border_color(primary_color).bg(rgba(0x3B82F614))
            })
            .on_drop(cx.listener(|this, payload: &DragMetricPayload, window, cx| {
                this.update_config(
                    |c| {
                        c.remove_item(payload.kind);
                    },
                    window,
                    cx,
                );
            }));

        if unused.is_empty() {
            unused_pool = unused_pool.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("全部 8 项监控指标均已启用（将上方指标拖回此处即可禁用）"),
            );
        } else {
            for kind in unused {
                let (title, action_icon) = item_meta(kind);
                unused_pool = unused_pool.child(
                    h_flex()
                        .id(("unused-item", kind as usize))
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(secondary_bg)
                        .cursor_grab()
                        .on_drag(DragMetricPayload { kind }, move |_, _, _, cx| {
                            cx.new(|_| DragGhostView {
                                label: title.into(),
                                action_icon,
                            })
                        })
                        .child(Icon::new(icon(action_icon)).size(px(14.0)))
                        .child(div().text_xs().font_medium().child(title))
                        .child(
                            Button::new(("quick-add", kind as usize))
                                .ghost()
                                .with_size(Size::XSmall)
                                .icon(icon(ActionIcon::Add))
                                .tooltip("添加为单行分组")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.update_config(
                                        |c| {
                                            c.add_item_as_group(kind);
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        let groups_card = GroupBox::new().outline().title("自由分组编排").child(
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child("拖拽指标并入未满分组、拖入组间插入槽拆分为单行、拖动手柄重排整组，或拖回下方池中禁用。"),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("preset-compact-double")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label("紧凑双行")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.update_config(
                                                |c| c.apply_preset(TaskbarWidgetPreset::CompactDoubleRow),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("preset-single-row")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .label("全单行")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.update_config(
                                                |c| c.apply_preset(TaskbarWidgetPreset::SingleRow),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .child(groups_board)
                .child(Separator::horizontal())
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_xs().font_medium().child("未启用指标池（可拖出启用或拖回禁用）"))
                        .child(unused_pool),
                ),
        );

        // ====================================================================
        // 卡片 3：排版与间距
        // ====================================================================
        let layout_card = GroupBox::new().outline().title("排版与间距").child(
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            v_flex()
                                .child(div().text_xs().font_medium().child("字体粗细"))
                                .child(div().text_size(px(11.0)).text_color(muted_fg).child("固定字体：微软雅黑 · 固定宽度防晃动")),
                        )
                        .child(
                            div()
                                .w(px(136.0))
                                .child(Select::new(&self.weight_select).with_size(Size::Small)),
                        ),
                )
                .child(Separator::horizontal())
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().child("单行字号"))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("single-font-dec")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("-")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.single_row_font_size -= 0.5,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(div().w(px(36.0)).text_center().font_family("Consolas").text_xs().child(format!("{:.1}", self.config.single_row_font_size)))
                                        .child(
                                            Button::new("single-font-inc")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("+")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.single_row_font_size += 0.5,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().child("双行字号"))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("double-font-dec")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("-")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.double_row_font_size -= 0.5,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(div().w(px(36.0)).text_center().font_family("Consolas").text_xs().child(format!("{:.1}", self.config.double_row_font_size)))
                                        .child(
                                            Button::new("double-font-inc")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("+")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.double_row_font_size += 0.5,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().child("分组间距"))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("gap-dec")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("-")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.group_gap -= 1.0,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(div().w(px(36.0)).text_center().font_family("Consolas").text_xs().child(format!("{:.0}px", self.config.group_gap)))
                                        .child(
                                            Button::new("gap-inc")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("+")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.group_gap += 1.0,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().child("水平偏移"))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("offset-dec")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("-8")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.horizontal_offset -= 8,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(div().w(px(42.0)).text_center().font_family("Consolas").text_xs().child(format!("{}px", self.config.horizontal_offset)))
                                        .child(
                                            Button::new("offset-inc")
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .label("+8")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.update_config(
                                                        |c| c.horizontal_offset += 8,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        ),
                ),
        );

        // ====================================================================
        // 卡片 4：指标与进度条
        // ====================================================================
        let metrics_card = GroupBox::new().outline().title("指标与进度条").child(
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_xs().font_medium().child("内存显示模式"))
                        .child(
                            div()
                                .w(px(148.0))
                                .child(Select::new(&self.mem_mode_select).with_size(Size::Small)),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().text_xs().font_medium().child("显存显示模式"))
                        .child(
                            div()
                                .w(px(148.0))
                                .child(Select::new(&self.vram_mode_select).with_size(Size::Small)),
                        ),
                )
                .child(Separator::horizontal())
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().child("带底色底部进度条"))
                        .child(
                            Switch::new("widget-bottom-bar")
                                .checked(self.config.show_bottom_bar)
                                .on_click(cx.listener(|this, v: &bool, window, cx| {
                                    let b = *v;
                                    this.update_config(|c| c.show_bottom_bar = b, window, cx);
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().child("极简单位（0K / 45K / 1.2M）"))
                        .child(
                            Switch::new("widget-compact-units")
                                .checked(self.config.compact_units)
                                .on_click(cx.listener(|this, v: &bool, window, cx| {
                                    let b = *v;
                                    this.update_config(|c| c.compact_units = b, window, cx);
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().child("零速弱化（< 1 KB/s 半透明）"))
                        .child(
                            Switch::new("widget-dim-zero")
                                .checked(self.config.dim_zero_speed)
                                .on_click(cx.listener(|this, v: &bool, window, cx| {
                                    let b = *v;
                                    this.update_config(|c| c.dim_zero_speed = b, window, cx);
                                })),
                        ),
                ),
        );

        // 2 张平衡参数卡片：宽屏等宽双列并排，窄屏单列堆叠
        let params_section = if viewport_w >= 840.0 {
            h_flex()
                .w_full()
                .items_start()
                .gap_4()
                .child(div().flex_1().min_w_0().child(layout_card))
                .child(div().flex_1().min_w_0().child(metrics_card))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap_4()
                .child(layout_card)
                .child(metrics_card)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(
                v_flex()
                    .id("taskbar-widget-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .child(preview_card)
                    .child(groups_card)
                    .child(params_section),
            )
    }
}
