use crate::components::{make_select_state, SelectOption};
use crate::theme_tokens::{
    confirm_danger, pill_tag, responsive_grid_rows, section_card, setting_row, ResolvedPalette,
};
use dock_mapper_core::{
    network_monitor,
    sys_monitor::SysStatusPayload,
    widget::{
        self, SpeedUnit, UsageScheme, WidgetConfig, WidgetIconStyle, WidgetLayoutMode,
        WidgetLayoutSettings, WidgetMetricKind, WidgetPreset,
    },
    AppContext as CoreContext,
};
use dock_mapper_native_win::taskbar_widget::format_speed;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputState, NumberInput},
    progress::Progress,
    select::{SearchableVec, Select, SelectState},
    switch::Switch,
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;

pub struct WidgetControls {
    pub preset_input: Entity<InputState>,
    pub layout_mode: Entity<SelectState<SearchableVec<SelectOption<WidgetLayoutMode>>>>,
    pub refresh_interval: Entity<SelectState<SearchableVec<SelectOption<u8>>>>,
    pub speed_unit: Entity<SelectState<SearchableVec<SelectOption<SpeedUnit>>>>,
    pub network_adapter: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    pub num_font_size: Entity<InputState>,
    pub num_icon_size: Entity<InputState>,
    pub num_metric_gap: Entity<InputState>,
    pub num_horizontal_padding: Entity<InputState>,
    pub num_task_list_gap: Entity<InputState>,
    pub num_tray_gap: Entity<InputState>,
    pub num_vertical_offset: Entity<InputState>,
}

impl WidgetControls {
    pub fn new(cfg: &WidgetConfig, window: &mut Window, cx: &mut App) -> Self {
        let preset_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入新预设名称（如：办公 / 游戏）…")
        });

        let layout_mode = make_select_state(
            vec![
                SelectOption::new("自动适应（推荐）", WidgetLayoutMode::Auto),
                SelectOption::new("标准宽松", WidgetLayoutMode::Standard),
                SelectOption::new("紧凑省宽", WidgetLayoutMode::Compact),
            ],
            &cfg.layout.mode,
            false,
            window,
            cx,
        );
        let refresh_interval = make_select_state(
            vec![
                SelectOption::new("1 秒（实时）", 1u8),
                SelectOption::new("2 秒（均衡）", 2u8),
                SelectOption::new("3 秒（省电）", 3u8),
                SelectOption::new("5 秒（低频）", 5u8),
            ],
            &cfg.refresh_interval_secs,
            false,
            window,
            cx,
        );
        let speed_unit = make_select_state(
            vec![
                SelectOption::new("自动切换（KB/s ↔ MB/s）", SpeedUnit::Auto),
                SelectOption::new("固定 KB/s", SpeedUnit::Kb),
                SelectOption::new("固定 MB/s", SpeedUnit::Mb),
            ],
            &cfg.speed_unit,
            false,
            window,
            cx,
        );

        let adapters = network_monitor::list_network_interfaces().unwrap_or_default();
        let mut nic_opts = vec![SelectOption::new("自动选择默认路由物理网卡", String::new())
            .with_hint("auto default 自动")];
        for nic in adapters {
            let status = if nic.up { "● 在线" } else { "○ 离线" };
            let label = format!("{}  ({status})", nic.name);
            nic_opts.push(SelectOption::new(label, nic.name.clone()).with_hint(nic.name));
        }
        let cur_nic = cfg.network_interface.clone().unwrap_or_default();
        let network_adapter = make_select_state(nic_opts, &cur_nic, true, window, cx);

        let make_num = |val: i32, min: f64, max: f64, step: f64, window: &mut Window, cx: &mut App| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(val.to_string())
                    .min(min)
                    .max(max)
                    .step(step)
            })
        };

        Self {
            preset_input,
            layout_mode,
            refresh_interval,
            speed_unit,
            network_adapter,
            num_font_size: make_num(i32::from(cfg.layout.font_size), 12.0, 18.0, 1.0, window, cx),
            num_icon_size: make_num(i32::from(cfg.layout.icon_size), 14.0, 22.0, 1.0, window, cx),
            num_metric_gap: make_num(i32::from(cfg.layout.metric_gap), 0.0, 20.0, 1.0, window, cx),
            num_horizontal_padding: make_num(
                i32::from(cfg.layout.horizontal_padding),
                0.0,
                16.0,
                1.0,
                window,
                cx,
            ),
            num_task_list_gap: make_num(
                i32::from(cfg.layout.task_list_gap),
                0.0,
                40.0,
                1.0,
                window,
                cx,
            ),
            num_tray_gap: make_num(i32::from(cfg.layout.tray_gap), 0.0, 40.0, 1.0, window, cx),
            num_vertical_offset: make_num(
                i32::from(cfg.layout.vertical_offset),
                -12.0,
                12.0,
                1.0,
                window,
                cx,
            ),
        }
    }

    pub fn sync_from_config(&self, cfg: &WidgetConfig, window: &mut Window, cx: &mut App) {
        self.layout_mode
            .update(cx, |s, cx| s.set_selected_value(&cfg.layout.mode, window, cx));
        self.refresh_interval.update(cx, |s, cx| {
            s.set_selected_value(&cfg.refresh_interval_secs, window, cx);
        });
        self.speed_unit
            .update(cx, |s, cx| s.set_selected_value(&cfg.speed_unit, window, cx));
        let cur_nic = cfg.network_interface.clone().unwrap_or_default();
        self.network_adapter
            .update(cx, |s, cx| s.set_selected_value(&cur_nic, window, cx));
        self.sync_layout_numbers(&cfg.layout, window, cx);
    }

    pub fn sync_layout_numbers(
        &self,
        layout: &WidgetLayoutSettings,
        window: &mut Window,
        cx: &mut App,
    ) {
        let set_i = |ent: &Entity<InputState>, v: i32, w: &mut Window, cx: &mut App| {
            ent.update(cx, |s, cx| s.set_value(v.to_string(), w, cx));
        };
        set_i(&self.num_font_size, i32::from(layout.font_size), window, cx);
        set_i(&self.num_icon_size, i32::from(layout.icon_size), window, cx);
        set_i(&self.num_metric_gap, i32::from(layout.metric_gap), window, cx);
        set_i(
            &self.num_horizontal_padding,
            i32::from(layout.horizontal_padding),
            window,
            cx,
        );
        set_i(&self.num_task_list_gap, i32::from(layout.task_list_gap), window, cx);
        set_i(&self.num_tray_gap, i32::from(layout.tray_gap), window, cx);
        set_i(
            &self.num_vertical_offset,
            i32::from(layout.vertical_offset),
            window,
            cx,
        );
    }
}

fn metric_name(kind: WidgetMetricKind) -> &'static str {
    match kind {
        WidgetMetricKind::Upload => "上传网速",
        WidgetMetricKind::Download => "下载网速",
        WidgetMetricKind::Cpu => "CPU 占用",
        WidgetMetricKind::Memory => "内存占用",
        WidgetMetricKind::GpuUsage => "GPU 负载",
        WidgetMetricKind::GpuVram => "GPU 显存",
        WidgetMetricKind::Network => "网络速率",
        WidgetMetricKind::CpuTemperature => "CPU 温度",
        WidgetMetricKind::Battery => "电池电量",
        WidgetMetricKind::DiskIoLegacy => "磁盘 IO",
    }
}

fn metric_icon(kind: WidgetMetricKind) -> IconName {
    match kind {
        WidgetMetricKind::Upload => IconName::ArrowUp,
        WidgetMetricKind::Download => IconName::ArrowDown,
        WidgetMetricKind::Network => IconName::Wifi,
        WidgetMetricKind::Cpu | WidgetMetricKind::CpuTemperature => IconName::Cpu,
        WidgetMetricKind::Memory => IconName::MemoryStick,
        WidgetMetricKind::GpuUsage | WidgetMetricKind::GpuVram => IconName::Monitor,
        WidgetMetricKind::Battery => IconName::Zap,
        WidgetMetricKind::DiskIoLegacy => IconName::HardDrive,
    }
}

fn scheme_label(s: UsageScheme) -> &'static str {
    match s {
        UsageScheme::Capsule => "胶囊",
        UsageScheme::Ring => "圆环",
        UsageScheme::Number => "数字",
    }
}

fn next_scheme(s: UsageScheme) -> UsageScheme {
    match s {
        UsageScheme::Capsule => UsageScheme::Ring,
        UsageScheme::Ring => UsageScheme::Number,
        UsageScheme::Number => UsageScheme::Capsule,
    }
}

fn icon_style_label(s: WidgetIconStyle) -> &'static str {
    match s {
        WidgetIconStyle::Outline => "描边",
        WidgetIconStyle::Filled => "填充",
        WidgetIconStyle::Text => "文字",
        WidgetIconStyle::None => "无图标",
    }
}

fn next_icon_style(s: WidgetIconStyle) -> WidgetIconStyle {
    match s {
        WidgetIconStyle::Outline => WidgetIconStyle::Filled,
        WidgetIconStyle::Filled => WidgetIconStyle::Text,
        WidgetIconStyle::Text => WidgetIconStyle::None,
        WidgetIconStyle::None => WidgetIconStyle::Outline,
    }
}

fn render_live_preview(
    cfg: &WidgetConfig,
    latest: Option<&SysStatusPayload>,
    p: &ResolvedPalette,
) -> impl IntoElement {
    let unit = cfg.speed_unit;
    let enabled: Vec<_> = cfg.metrics.iter().filter(|m| m.enabled).collect();
    let mut used = HashSet::new();
    let mut cols = div()
        .flex()
        .items_center()
        .gap(px(f32::from(cfg.layout.metric_gap).max(6.0)))
        .px(px(f32::from(cfg.layout.horizontal_padding).max(8.0)))
        .py(px(5.0))
        .rounded(px(7.0))
        .bg(if p.is_dark { rgba(0x1f242dd8) } else { rgba(0xffffffcc) })
        .border_1()
        .border_color(p.border);

    let fmt_val = |kind: WidgetMetricKind| -> String {
        let Some(s) = latest else {
            return match kind {
                WidgetMetricKind::Upload => "↑ 0.0 K/s".into(),
                WidgetMetricKind::Download => "↓ 0.0 K/s".into(),
                WidgetMetricKind::Cpu => "CPU --%".into(),
                WidgetMetricKind::Memory => "MEM --%".into(),
                WidgetMetricKind::GpuUsage => "GPU --%".into(),
                WidgetMetricKind::GpuVram => "VRAM --%".into(),
                _ => "--".into(),
            };
        };
        match kind {
            WidgetMetricKind::Upload => format!("↑ {}", format_speed(s.upload_speed, unit)),
            WidgetMetricKind::Download => format!("↓ {}", format_speed(s.download_speed, unit)),
            WidgetMetricKind::Cpu => format!("CPU {:.0}%", s.cpu_usage.unwrap_or(0.0)),
            WidgetMetricKind::Memory => format!("MEM {:.0}%", s.memory_usage),
            WidgetMetricKind::GpuUsage => format!("GPU {:.0}%", s.gpu_usage.unwrap_or(0.0)),
            WidgetMetricKind::GpuVram => format!("VRAM {:.0}%", s.gpu_vram_percent.unwrap_or(0.0)),
            _ => "--".into(),
        }
    };

    for m in &enabled {
        if !used.insert(m.kind as u8) {
            continue;
        }
        let paired = m.pair_with.and_then(|pair| {
            enabled
                .iter()
                .find(|o| o.kind == pair && !used.contains(&(o.kind as u8)))
                .map(|o| {
                    used.insert(o.kind as u8);
                    o.kind
                })
        });
        let el = if let Some(bot) = paired {
            div()
                .flex()
                .flex_col()
                .text_size(px(11.0))
                .child(div().text_color(p.primary).child(fmt_val(m.kind)))
                .child(div().text_color(p.text).child(fmt_val(bot)))
        } else {
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(fmt_val(m.kind))
        };
        cols = cols.child(el);
    }

    if enabled.is_empty() {
        cols = cols.child(div().text_xs().text_color(p.text_secondary).child("未启用任何显示指标"));
    }

    // Estimate horizontal pixel budget for Windows 11 taskbar safe zone (~320px typical)
    let col_count = {
        let mut seen = HashSet::new();
        let mut count = 0usize;
        for m in &enabled {
            if !seen.insert(m.kind as u8) {
                continue;
            }
            if let Some(pair) = m.pair_with {
                if enabled.iter().any(|o| o.kind == pair && !seen.contains(&(o.kind as u8))) {
                    seen.insert(pair as u8);
                }
            }
            count += 1;
        }
        count
    };
    let est_col_w = 52.0 + f32::from(cfg.layout.font_size) * 1.8 + f32::from(cfg.layout.icon_size) * 0.7;
    let est_width = if col_count == 0 {
        0.0
    } else {
        col_count as f32 * est_col_w
            + (col_count.saturating_sub(1) as f32) * f32::from(cfg.layout.metric_gap)
            + f32::from(cfg.layout.horizontal_padding) * 2.0
    };
    let budget_px = 320.0_f32;
    let ratio = (est_width / budget_px).clamp(0.0, 1.0);
    let over_budget = est_width > budget_px;
    let bar_col = if over_budget { p.warning } else { p.primary };
    let mut tag_bg = if over_budget { p.warning } else { p.success };
    tag_bg.a = 0.14;
    let tag_fg = if over_budget { p.warning } else { p.success };

    // Simulated Windows 11 taskbar strip + Safe-Zone Pixel Budget bar
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(10.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .rounded(px(8.0))
                .bg(if p.is_dark { rgb(0x11151c) } else { rgb(0xdde6f2) })
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(18.0)).h(px(18.0)).rounded(px(4.0)).bg(p.primary_soft))
                        .child(div().w(px(18.0)).h(px(18.0)).rounded(px(4.0)).bg(p.control_bg))
                        .child(div().w(px(18.0)).h(px(18.0)).rounded(px(4.0)).bg(p.control_bg))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .ml_2()
                                .child("任务栏安全区实时预览"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(cols)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("托盘区 ▸ 12:00"),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!(
                            "预估占用 {:.0} px / 建议安全区 {:.0} px",
                            est_width, budget_px
                        ))
                        .child(pill_tag(
                            if over_budget { "偏宽 · 建议配对或开启紧凑" } else { "宽度充裕" },
                            None,
                            tag_fg,
                            tag_bg,
                        )),
                )
                .child(
                    div()
                        .w(px(160.0))
                        .child(Progress::new("wg-budget").value(ratio * 100.0).color(bar_col)),
                ),
        )
}

pub fn render_widget_settings(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    controls: &WidgetControls,
    cx: &App,
    on_sync_controls: impl Fn(WidgetConfig, &mut Window, &mut App) + Clone + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let cfg = ctx
        .state
        .config
        .lock()
        .map(|c| c.widget_config.clone())
        .unwrap_or_default();
    let latest = ctx.sys_monitor.latest();

    let save_cfg = {
        let ctx = ctx.clone();
        let on_notify = on_notify.clone();
        move |mut next: WidgetConfig, note: Option<String>, w: &mut Window, cx: &mut App| {
            next.normalize();
            match widget::update_widget_config(&ctx.state, &ctx.sys_monitor, &ctx.events, next) {
                Ok(_) => on_notify(note, false, w, cx),
                Err(e) => on_notify(Some(e), true, w, cx),
            }
        }
    };

    // Metric list with ordering, pairing, scheme, icon style
    let mut metrics_list = div().flex().flex_col().gap_2();
    let metric_count = cfg.metrics.len();
    for (idx, m) in cfg.metrics.iter().enumerate() {
        let is_usage_metric = matches!(
            m.kind,
            WidgetMetricKind::Cpu
                | WidgetMetricKind::Memory
                | WidgetMetricKind::GpuUsage
                | WidgetMetricKind::GpuVram
        );
        let cfg_t = cfg.clone();
        let save_t = save_cfg.clone();
        let cfg_up = cfg.clone();
        let save_up = save_cfg.clone();
        let cfg_dn = cfg.clone();
        let save_dn = save_cfg.clone();
        let cfg_sc = cfg.clone();
        let save_sc = save_cfg.clone();
        let cfg_ic = cfg.clone();
        let save_ic = save_cfg.clone();
        let cfg_pr = cfg.clone();
        let save_pr = save_cfg.clone();

        let next_kind = cfg.metrics.get(idx + 1).map(|o| o.kind);
        let is_paired = m.pair_with.is_some();

        metrics_list = metrics_list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Switch::new(("wg-m", idx))
                                .checked(m.enabled)
                                .on_click(move |checked, w, cx| {
                                    let mut next = cfg_t.clone();
                                    if let Some(item) = next.metrics.get_mut(idx) {
                                        item.enabled = *checked;
                                    }
                                    save_t(next, None, w, cx);
                                }),
                        )
                        .child(
                            div()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .bg(p.primary_soft)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::theme_tokens::lucide(
                                    metric_icon(m.kind),
                                    14.0,
                                    p.primary,
                                )),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(metric_name(m.kind)),
                        )
                        .when_some(m.pair_with, |d, pair| {
                            d.child(pill_tag(
                                format!("双行配对 {}", metric_name(pair)),
                                Some(IconName::Link2),
                                p.primary,
                                p.primary_soft,
                            ))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .when(is_usage_metric, |d| {
                            d.child(
                                Button::new(("wg-scheme", idx))
                                    .label(format!("样式:{}", scheme_label(m.usage_scheme)))
                                    .on_click(move |_, w, cx| {
                                        let mut next = cfg_sc.clone();
                                        if let Some(item) = next.metrics.get_mut(idx) {
                                            item.usage_scheme = next_scheme(item.usage_scheme);
                                        }
                                        save_sc(next, None, w, cx);
                                    }),
                            )
                        })
                        .child(
                            Button::new(("wg-icon", idx))
                                .label(format!("图标:{}", icon_style_label(m.icon_style)))
                                .on_click(move |_, w, cx| {
                                    let mut next = cfg_ic.clone();
                                    if let Some(item) = next.metrics.get_mut(idx) {
                                        item.icon_style = next_icon_style(item.icon_style);
                                    }
                                    save_ic(next, None, w, cx);
                                }),
                        )
                        .when(next_kind.is_some() || is_paired, |d| {
                            d.child(
                                Button::new(("wg-pair", idx))
                                    .label(if is_paired { "拆分" } else { "配对下项" })
                                    .on_click(move |_, w, cx| {
                                        let mut next = cfg_pr.clone();
                                        if let Some(item) = next.metrics.get_mut(idx) {
                                            if item.pair_with.is_some() {
                                                item.pair_with = None;
                                            } else if let Some(nk) = next_kind {
                                                item.pair_with = Some(nk);
                                            }
                                        }
                                        save_pr(next, None, w, cx);
                                    }),
                            )
                        })
                        .when(idx > 0, |d| {
                            d.child(
                                Button::new(("wg-up", idx))
                                    .small()
                                    .ghost()
                                    .icon(IconName::ChevronUp)
                                    .tooltip("上移此指标")
                                    .on_click(move |_, w, cx| {
                                        let mut next = cfg_up.clone();
                                        next.metrics.swap(idx, idx - 1);
                                        save_up(next, None, w, cx);
                                    }),
                            )
                        })
                        .when(idx + 1 < metric_count, |d| {
                            d.child(
                                Button::new(("wg-dn", idx))
                                    .small()
                                    .ghost()
                                    .icon(IconName::ChevronDown)
                                    .tooltip("下移此指标")
                                    .on_click(move |_, w, cx| {
                                        let mut next = cfg_dn.clone();
                                        next.metrics.swap(idx, idx + 1);
                                        save_dn(next, None, w, cx);
                                    }),
                            )
                        }),
                ),
        );
    }

    // Structured viewport-responsive px NumberInput grid for all 7 WidgetLayoutSettings fields
    let layout_cols = if workspace_width >= 960.0 {
        3
    } else if workspace_width >= 600.0 {
        2
    } else {
        1
    };
    let make_px_field = |label: &'static str, range: &'static str, input: &Entity<InputState>| {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(px(8.0))
            .bg(p.control_bg)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(label),
                    )
                    .child(div().text_size(px(11.0)).text_color(p.text_secondary).child(range)),
            )
            .child(
                div().w(px(112.0)).child(
                    NumberInput::new(input)
                        .small()
                        .suffix(div().text_xs().text_color(p.text_secondary).child("px")),
                ),
            )
            .into_any_element()
    };

    let layout_grid = responsive_grid_rows(
        vec![
            make_px_field("挂件字号", "12–18 px", &controls.num_font_size),
            make_px_field("图标尺寸", "14–22 px", &controls.num_icon_size),
            make_px_field("指标列间距", "0–20 px", &controls.num_metric_gap),
            make_px_field("左右内边距", "0–16 px", &controls.num_horizontal_padding),
            make_px_field("距任务列表安全距", "0–40 px", &controls.num_task_list_gap),
            make_px_field("距系统托盘安全距", "0–40 px", &controls.num_tray_gap),
            make_px_field("垂直微调偏移", "-12–12 px", &controls.num_vertical_offset),
        ],
        layout_cols,
        8.0,
    );

    let cfg_reset_layout = cfg.clone();
    let save_reset_layout = save_cfg.clone();
    let sync_reset_layout = on_sync_controls.clone();

    // Presets
    let preset_name_val = controls.preset_input.read(cx).value().to_string();
    let cfg_save_preset = cfg.clone();
    let save_preset_fn = save_cfg.clone();
    let on_notify_preset = on_notify.clone();
    let mut presets_row = div().flex().flex_wrap().gap_2();
    for (idx, preset) in cfg.presets.iter().enumerate() {
        let c_apply = cfg.clone();
        let s_apply = save_cfg.clone();
        let sync_apply = on_sync_controls.clone();
        let c_del = cfg.clone();
        let s_del = save_cfg.clone();
        let preset_clone = preset.clone();
        let pname = preset.name.clone();
        let pname_del = pname.clone();
        presets_row = presets_row.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .child(
                    Button::new(("wg-pre-app", idx))
                        .ghost()
                        .label(pname.clone())
                        .on_click(move |_, w, cx| {
                            let mut next = c_apply.clone();
                            next.metrics = preset_clone.metrics.clone();
                            next.layout = preset_clone.layout;
                            next.speed_unit = preset_clone.speed_unit;
                            next.refresh_interval_secs = preset_clone.refresh_interval_secs;
                            let synced = next.clone();
                            s_apply(next, Some(format!("已应用挂件预设「{pname}」")), w, cx);
                            sync_apply(synced, w, cx);
                        }),
                )
                .child(
                    Button::new(("wg-pre-del", idx))
                        .xsmall()
                        .ghost()
                        .icon(IconName::X)
                        .tooltip("删除此预设")
                        .on_click(move |_, w, cx| {
                            let c_del_c = c_del.clone();
                            let s_del_c = s_del.clone();
                            let del_name = pname_del.clone();
                            confirm_danger(
                                format!("删除挂件预设「{del_name}」？"),
                                "删除后无法恢复该预设配置。",
                                "确认删除",
                                w,
                                cx,
                                move |w, cx| {
                                    let mut next = c_del_c.clone();
                                    if idx < next.presets.len() {
                                        next.presets.remove(idx);
                                    }
                                    s_del_c(next, Some(format!("已删除挂件预设「{del_name}」")), w, cx);
                                },
                            );
                        }),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_2()
        .child(render_live_preview(&cfg, latest.as_ref(), p))
        .child(section_card(
            p,
            IconName::Layers,
            "显示指标、排序、双行配对与胶囊/圆环样式",
            None,
            metrics_list,
        ))
        .child(section_card(
            p,
            IconName::SlidersHorizontal,
            "布局尺寸、采样频率与网卡绑定",
            Some(
                Button::new("wg-reset-layout")
                    .tooltip("将字号、图标与各项间距恢复为系统推荐默认值")
                    .label("恢复默认布局")
                    .on_click(move |_, w, cx| {
                        let mut next = cfg_reset_layout.clone();
                        next.layout = WidgetLayoutSettings::default();
                        let synced = next.clone();
                        save_reset_layout(next, Some("已恢复挂件默认布局参数".into()), w, cx);
                        sync_reset_layout(synced, w, cx);
                    })
                    .into_any_element(),
            ),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(setting_row(
                    p,
                    IconName::LayoutGrid,
                    "布局密度模式",
                    "自动适应任务栏剩余宽度，或锁定标准/紧凑模式",
                    div().w(px(210.0)).child(Select::new(&controls.layout_mode).small()),
                ))
                .child(setting_row(
                    p,
                    IconName::Clock,
                    "采样刷新周期",
                    "推荐 1 秒实时刷新，降低 CPU 占用可选 2–5 秒",
                    div()
                        .w(px(210.0))
                        .child(Select::new(&controls.refresh_interval).small()),
                ))
                .child(setting_row(
                    p,
                    IconName::Gauge,
                    "网速显示单位",
                    "自动在 KB/s 与 MB/s 之间切换或固定单位",
                    div().w(px(210.0)).child(Select::new(&controls.speed_unit).small()),
                ))
                .child(setting_row(
                    p,
                    IconName::Wifi,
                    "网络监测适配器",
                    "支持按网卡名称搜索，在线网卡标记绿点",
                    div().w(px(280.0)).child(
                        Select::new(&controls.network_adapter)
                            .small()
                            .search_placeholder("搜索网卡名称…")
                            .highlight_matches(true),
                    ),
                ))
                .child(
                    div()
                        .pt_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_secondary)
                                .child("精细像素布局控制（全部 7 项）"),
                        )
                        .child(layout_grid),
                ),
        ))
        .child(section_card(
            p,
            IconName::Star,
            "挂件方案预设（最多 8 套）",
            None,
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .child(Input::new(&controls.preset_input).cleanable(true)),
                        )
                        .child(
                            Button::new("wg-pre-save")
                                .primary()
                                .label("保存当前为预设")
                                .on_click(move |_, w, cx| {
                                    let name = preset_name_val.trim().to_string();
                                    if name.is_empty() {
                                        return;
                                    }
                                    let mut next = cfg_save_preset.clone();
                                    let preset = WidgetPreset {
                                        name: name.clone(),
                                        metrics: next.metrics.clone(),
                                        layout: next.layout,
                                        speed_unit: next.speed_unit,
                                        refresh_interval_secs: next.refresh_interval_secs,
                                    };
                                    let exists = next.presets.iter().any(|x| x.name == name);
                                    if !exists && next.presets.len() >= 8 {
                                        on_notify_preset(
                                            Some("最多保存 8 套挂件预设，请先删除不需要的预设".into()),
                                            true,
                                            w,
                                            cx,
                                        );
                                        return;
                                    }
                                    next.presets.retain(|x| x.name != name);
                                    next.presets.push(preset);
                                    save_preset_fn(next, Some(format!("已保存预设「{name}」")), w, cx);
                                }),
                        ),
                )
                .when(!cfg.presets.is_empty(), |d| d.child(presets_row)),
        ))
}
