//! 1:1 v1 Dashboard (`Dashboard.tsx` + `components.module.scss`):
//! - Minimal Hero (title + subtitle + live pulse badge)
//! - Clean 4-column Metric Cards (32px neutral icon box + 21px tabular-nums value)
//! - Segmented Time Range (`5 分钟` / `1 小时` / `24 小时` with minute-bucketed local archive)
//! - 2-column 230px interactive area trend charts (exact v1 colors: upload=warm, download=primary, cpu=primary, mem=secondary)
//! - 본机 Runtime Log panel with level filter, search, copy, open dir & clear

use crate::theme_tokens::{
    confirm_danger, lucide, pill_tag, responsive_grid_rows, section_card, toast_success,
    ResolvedPalette,
};
use dock_mapper_core::{
    diagnostics,
    sys_monitor::SysStatusPayload,
    widget::SpeedUnit,
    AppContext as CoreContext,
};
use dock_mapper_native_win::{shell, taskbar_widget::format_speed};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
    tab::{Tab, TabBar},
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartRange {
    Live5m,
    Hour1,
    Day24,
}

impl ChartRange {
    fn label(self) -> &'static str {
        match self {
            Self::Live5m => "5 分钟",
            Self::Hour1 => "1 小时",
            Self::Day24 => "24 小时",
        }
    }

    fn title_suffix(self) -> &'static str {
        match self {
            Self::Live5m => "最近 5 分钟",
            Self::Hour1 => "最近 1 小时",
            Self::Day24 => "最近 24 小时",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevelFilter {
    All,
    Warn,
    Error,
}

impl LogLevelFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

pub struct DashboardControls {
    pub chart_range: ChartRange,
    pub log_filter: LogLevelFilter,
    pub log_search: Entity<InputState>,
    pub net_hover_frac: Option<f32>,
    pub res_hover_frac: Option<f32>,
    pub net_bounds: Rc<Cell<(f32, f32)>>,
    pub res_bounds: Rc<Cell<(f32, f32)>>,
    pub cached_logs: String,
    pub log_load_error: Option<String>,
    pub log_loading: bool,
    pub logs_initialized: bool,
}

impl DashboardControls {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let log_search = cx.new(|cx| InputState::new(window, cx).placeholder("按关键词筛选日志…"));
        Self {
            chart_range: ChartRange::Live5m,
            log_filter: LogLevelFilter::All,
            log_search,
            net_hover_frac: None,
            res_hover_frac: None,
            net_bounds: Rc::new(Cell::new((0.0, 1.0))),
            res_bounds: Rc::new(Cell::new((0.0, 1.0))),
            cached_logs: String::new(),
            log_load_error: None,
            log_loading: false,
            logs_initialized: false,
        }
    }
}

pub fn render_dashboard(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    controls: &DashboardControls,
    cx: &App,
    on_edit: impl Fn(Box<dyn FnOnce(&mut DashboardControls)>, &mut App) + Clone + 'static,
    on_refresh_logs: impl Fn(&mut App) + Clone + 'static,
) -> impl IntoElement {
    let latest_opt = ctx.sys_monitor.latest();
    let latest = latest_opt.clone().unwrap_or_default();
    let samples: Vec<SysStatusPayload> = match controls.chart_range {
        ChartRange::Live5m => ctx.sys_monitor.history_snapshot(),
        ChartRange::Hour1 => ctx.sys_monitor.archive_snapshot(60),
        ChartRange::Day24 => ctx.sys_monitor.archive_snapshot(1440),
    };
    let speed_unit = ctx
        .state
        .config
        .lock()
        .ok()
        .map(|c| c.widget_config.speed_unit)
        .unwrap_or(SpeedUnit::Auto);
    // D02: Read cached async log snapshot instead of blocking disk I/O inside render()
    let raw_logs = controls.cached_logs.as_str();
    let log_dir_path = ctx
        .diagnostics
        .as_ref()
        .map(|d| d.log_dir.to_string_lossy().to_string());

    let log_query = controls.log_search.read(cx).value().trim().to_lowercase();
    let filtered_logs: String = raw_logs
        .lines()
        .filter(|line| match controls.log_filter {
            LogLevelFilter::All => true,
            LogLevelFilter::Warn => line.contains("WARN") || line.contains("ERROR"),
            LogLevelFilter::Error => line.contains("ERROR"),
        })
        .filter(|line| log_query.is_empty() || line.to_lowercase().contains(&log_query))
        .collect::<Vec<_>>()
        .join("\n");

    // Exact v1 MetricCard: 32px neutral rounded icon box + secondary label + 21px bold value
    let metric_card = |ic: IconName, label: &str, value: String| {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px_4()
            .py_3()
            .rounded(px(10.0))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .w(px(32.0))
                    .h(px(32.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .bg(p.control_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide(ic, 17.0, p.text_secondary)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(label.to_string()),
                    )
                    .child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(21.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(value),
                    ),
            )
            .into_any_element()
    };

    let cpu_str = latest
        .cpu_usage
        .map(|v| format!("{v:.0}%"))
        .unwrap_or_else(|| "—".into());
    let mem_str = if latest_opt.is_some() {
        format!("{:.0}%", latest.memory_usage)
    } else {
        "—".into()
    };
    let ul_str = if latest_opt.is_some() && latest.network_available {
        format_speed(latest.upload_speed, speed_unit)
    } else {
        "—".into()
    };
    let dl_str = if latest_opt.is_some() && latest.network_available {
        format_speed(latest.download_speed, speed_unit)
    } else {
        "—".into()
    };

    let mut max_up = 0.0_f64;
    let mut max_dl = 0.0_f64;
    let mut max_cpu = 0.0_f32;
    let mut max_mem = 0.0_f32;
    for s in &samples {
        max_up = max_up.max(s.upload_speed);
        max_dl = max_dl.max(s.download_speed);
        if let Some(c) = s.cpu_usage {
            max_cpu = max_cpu.max(c);
        }
        max_mem = max_mem.max(s.memory_usage);
    }
    let net_scale_max = max_up.max(max_dl).max(1024.0);

    // Exact v1 Ant Design Col breakpoints: lg >= 860 -> 4 cols, sm >= 480 -> 2 cols
    let kpi_cols = if workspace_width >= 820.0 {
        4
    } else if workspace_width >= 460.0 {
        2
    } else {
        1
    };
    let chart_cols = if workspace_width >= 760.0 { 2 } else { 1 };

    let primary_kpis = responsive_grid_rows(
        vec![
            metric_card(
                IconName::ArrowUp,
                if latest_opt.is_none() || latest.network_available {
                    "实时上传"
                } else {
                    "上传（网卡不可用）"
                },
                ul_str,
            ),
            metric_card(
                IconName::ArrowDown,
                if latest_opt.is_none() || latest.network_available {
                    "实时下载"
                } else {
                    "下载（网卡不可用）"
                },
                dl_str,
            ),
            metric_card(IconName::Cpu, "CPU 占用", cpu_str),
            metric_card(IconName::MemoryStick, "内存占用", mem_str),
        ],
        kpi_cols,
        12.0,
    );

    let hover_idx = |frac_opt: Option<f32>| -> Option<usize> {
        let f = frac_opt?;
        if samples.len() < 2 {
            return None;
        }
        let idx = (f.clamp(0.0, 1.0) * (samples.len() - 1) as f32).round() as usize;
        Some(idx.min(samples.len() - 1))
    };
    let net_hover_i = hover_idx(controls.net_hover_frac);
    let res_hover_i = hover_idx(controls.res_hover_frac);

    let net_hover_text = net_hover_i.and_then(|i| {
        samples.get(i).map(|s| {
            format!(
                "↓ {} · ↑ {}",
                format_speed(s.download_speed, speed_unit),
                format_speed(s.upload_speed, speed_unit)
            )
        })
    });
    let res_hover_text = res_hover_i.and_then(|i| {
        samples.get(i).map(|s| {
            format!(
                "CPU {:.0}% · 内存 {:.0}%",
                s.cpu_usage.unwrap_or(0.0),
                s.memory_usage
            )
        })
    });

    // Real gpui-component Segmented TabBar (matches Ant Design Segmented)
    let range_idx = match controls.chart_range {
        ChartRange::Live5m => 0,
        ChartRange::Hour1 => 1,
        ChartRange::Day24 => 2,
    };
    let on_range = on_edit.clone();
    let range_bar = TabBar::new("dash-range")
        .segmented()
        .selected_index(range_idx)
        .on_click(move |ix, _, cx| {
            let next = match *ix {
                1 => ChartRange::Hour1,
                2 => ChartRange::Day24,
                _ => ChartRange::Live5m,
            };
            on_range(Box::new(move |c| c.chart_range = next), cx);
        })
        .child(Tab::new().label(ChartRange::Live5m.label()))
        .child(Tab::new().label(ChartRange::Hour1.label()))
        .child(Tab::new().label(ChartRange::Day24.label()));

    let net_bounds_move = controls.net_bounds.clone();
    let on_net_move = on_edit.clone();
    let on_net_leave = on_edit.clone();
    let has_enough_samples = samples.len() >= 2;

    let net_card = section_card(
        p,
        IconName::Wifi,
        format!("网络趋势 · {}", controls.chart_range.title_suffix()),
        Some(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_3()
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_color(p.chart_warm).child("● 上传"))
                        .child(div().text_color(p.primary).child("● 下载")),
                )
                .when_some(net_hover_text, |d, txt| {
                    d.child(pill_tag(txt, None, p.primary, p.primary_soft))
                })
                .when(has_enough_samples && net_hover_i.is_none(), |d| {
                    d.child(
                        div()
                            .text_color(p.text_secondary)
                            .child(format!(
                                "峰值 ↓ {} · ↑ {}",
                                format_speed(max_dl, speed_unit),
                                format_speed(max_up, speed_unit)
                            )),
                    )
                })
                .into_any_element(),
        ),
        if !has_enough_samples {
            div()
                .h(px(230.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(p.text_secondary)
                .child("该时间范围暂无足够采样，等待实时数据写入…")
                .into_any_element()
        } else {
            div()
                .id("dash-net-chart-box")
                .relative()
                .h(px(230.0))
                .w_full()
                .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                    let (x0, w) = net_bounds_move.get();
                    if w > 1.0 {
                        let mx = f32::from(ev.position.x);
                        let frac = ((mx - x0) / w).clamp(0.0, 1.0);
                        on_net_move(Box::new(move |c| c.net_hover_frac = Some(frac)), cx);
                    }
                })
                .on_hover(move |hovered, _, cx| {
                    if !*hovered {
                        on_net_leave(Box::new(|c| c.net_hover_frac = None), cx);
                    }
                })
                .child(render_network_canvas(
                    samples.clone(),
                    net_scale_max,
                    net_hover_i,
                    controls.net_bounds.clone(),
                    p.chart_warm,
                    p.primary,
                    p.border,
                ))
                .child(
                    div()
                        .absolute()
                        .top_1()
                        .bottom_1()
                        .left_1()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_size(px(11.0))
                        .text_color(p.text_secondary)
                        .child(format_speed(net_scale_max, speed_unit))
                        .child(format_speed(net_scale_max * 0.5, speed_unit))
                        .child("0"),
                )
                .child(
                    div()
                        .absolute()
                        .top_1()
                        .right_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(11.0))
                        .child(div().text_color(p.chart_warm).child("● 上传"))
                        .child(div().text_color(p.primary).child("● 下载")),
                )
                .into_any_element()
        },
    )
    .into_any_element();

    let res_bounds_move = controls.res_bounds.clone();
    let on_res_move = on_edit.clone();
    let on_res_leave = on_edit.clone();
    let res_card = section_card(
        p,
        IconName::Gauge,
        format!("资源占用 · {}", controls.chart_range.title_suffix()),
        Some(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_3()
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_color(p.primary).child("● CPU"))
                        .child(div().text_color(p.chart_secondary).child("● 内存")),
                )
                .when_some(res_hover_text, |d, txt| {
                    d.child(pill_tag(txt, None, p.primary, p.primary_soft))
                })
                .when(has_enough_samples && res_hover_i.is_none(), |d| {
                    d.child(
                        div()
                            .text_color(p.text_secondary)
                            .child(format!("峰值 CPU {max_cpu:.0}% · 内存 {max_mem:.0}%")),
                    )
                })
                .into_any_element(),
        ),
        if !has_enough_samples {
            div()
                .h(px(230.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(p.text_secondary)
                .child("该时间范围暂无足够采样，等待实时数据写入…")
                .into_any_element()
        } else {
            div()
                .id("dash-res-chart-box")
                .relative()
                .h(px(230.0))
                .w_full()
                .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                    let (x0, w) = res_bounds_move.get();
                    if w > 1.0 {
                        let mx = f32::from(ev.position.x);
                        let frac = ((mx - x0) / w).clamp(0.0, 1.0);
                        on_res_move(Box::new(move |c| c.res_hover_frac = Some(frac)), cx);
                    }
                })
                .on_hover(move |hovered, _, cx| {
                    if !*hovered {
                        on_res_leave(Box::new(|c| c.res_hover_frac = None), cx);
                    }
                })
                .child(render_resource_canvas(
                    samples,
                    res_hover_i,
                    controls.res_bounds.clone(),
                    p.primary,
                    p.chart_secondary,
                    p.border,
                ))
                .child(
                    div()
                        .absolute()
                        .top_1()
                        .bottom_1()
                        .left_1()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_size(px(11.0))
                        .text_color(p.text_secondary)
                        .child("100%")
                        .child("50%")
                        .child("0%"),
                )
                .child(
                    div()
                        .absolute()
                        .top_1()
                        .right_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(11.0))
                        .child(div().text_color(p.primary).child("● CPU"))
                        .child(div().text_color(p.chart_secondary).child("● 内存")),
                )
                .into_any_element()
        },
    )
    .into_any_element();

    // Real gpui-component Segmented TabBar for log level filtering
    let lvl_idx = match controls.log_filter {
        LogLevelFilter::All => 0,
        LogLevelFilter::Warn => 1,
        LogLevelFilter::Error => 2,
    };
    let on_lvl = on_edit.clone();
    let log_level_bar = TabBar::new("dash-log-lvl")
        .segmented()
        .small()
        .selected_index(lvl_idx)
        .on_click(move |ix, _, cx| {
            let next = match *ix {
                1 => LogLevelFilter::Warn,
                2 => LogLevelFilter::Error,
                _ => LogLevelFilter::All,
            };
            on_lvl(Box::new(move |c| c.log_filter = next), cx);
        })
        .child(Tab::new().label(LogLevelFilter::All.label()))
        .child(Tab::new().label(LogLevelFilter::Warn.label()))
        .child(Tab::new().label(LogLevelFilter::Error.label()));

    let logs_copy = filtered_logs.clone();
    let ctx_clear = ctx.clone();
    let mut pulse_halo = p.success;
    pulse_halo.a = 0.22;

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            // Exact v1 dashboardHero: Title + subtitle on left, glowing green dot liveBadge on right
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_3()
                .px(px(2.0))
                .py(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child("系统概览"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_secondary)
                                .child("系统指标与本机运行日志"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if latest_opt.is_some() {
                            p.success
                        } else {
                            p.text_secondary
                        })
                        .child(
                            div()
                                .w(px(14.0))
                                .h(px(14.0))
                                .rounded_full()
                                .bg(if latest_opt.is_some() {
                                    pulse_halo
                                } else {
                                    hsla(0.0, 0.0, 0.0, 0.0)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded_full()
                                        .bg(if latest_opt.is_some() {
                                            p.success
                                        } else {
                                            p.text_secondary
                                        }),
                                ),
                        )
                        .child(if latest_opt.is_some() {
                            "实时更新"
                        } else {
                            "等待采样"
                        }),
                ),
        )
        .child(primary_kpis)
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_3()
                .child(range_bar)
                .when(controls.chart_range != ChartRange::Live5m, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("应用运行时按分钟聚合保存本机遥测趋势。"),
                    )
                }),
        )
        .child(responsive_grid_rows(vec![net_card, res_card], chart_cols, 12.0))
        .child(section_card(
            p,
            IconName::Terminal,
            "本机运行日志",
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(log_level_bar)
                    .child(
                        div()
                            .w(px(180.0))
                            .child(Input::new(&controls.log_search).small().cleanable(true)),
                    )
                    .child({
                        let on_ref = on_refresh_logs.clone();
                        Button::new("dash-log-refresh")
                            .small()
                            .ghost()
                            .icon(IconName::RotateCcw)
                            .loading(controls.log_loading)
                            .tooltip("异步重新读取本机运行日志")
                            .on_click(move |_, _, cx| on_ref(cx))
                    })
                    .child(
                        Button::new("dash-log-copy")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .tooltip("复制当前筛选的日志内容")
                            .on_click(move |_, w, cx| {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(logs_copy.clone());
                                    toast_success("已复制运行日志", w, cx);
                                }
                            }),
                    )
                    .child({
                        let dir_opt = log_dir_path.clone();
                        let ctx_m = ctx_clear.clone();
                        let on_ref_clear = on_refresh_logs.clone();
                        Button::new("dash-log-manage")
                            .small()
                            .ghost()
                            .icon(IconName::Ellipsis)
                            .tooltip("日志管理（打开目录、清空日志）")
                            .dropdown_menu(move |menu, _, _| {
                                let mut m = menu;
                                if let Some(ref dir) = dir_opt {
                                    let d_open = dir.clone();
                                    m = m.item(
                                        PopupMenuItem::new("打开日志文件夹")
                                            .icon(IconName::FolderOpen)
                                            .on_click(move |_, _, _| {
                                                let _ = shell::open_external_url(&d_open);
                                            }),
                                    );
                                }
                                let ctx_c = ctx_m.clone();
                                let on_rc = on_ref_clear.clone();
                                m.separator().item(
                                    PopupMenuItem::new("清空本机运行日志…")
                                        .icon(IconName::Trash)
                                        .on_click(move |_, w, cx| {
                                            let ctx_d = ctx_c.clone();
                                            let on_rd = on_rc.clone();
                                            confirm_danger(
                                                "清空本机运行日志？",
                                                "将清除当前日志文件记录，不影响应用配置或历史截图。",
                                                "确认清空",
                                                w,
                                                cx,
                                                move |w, cx| {
                                                    if let Some(d) = ctx_d.diagnostics.as_deref() {
                                                        let _ = diagnostics::clear_logs(d);
                                                        on_rd(cx);
                                                        toast_success("运行日志已清空", w, cx);
                                                    }
                                                },
                                            );
                                        }),
                                )
                            })
                    })
                    .into_any_element(),
            ),
            if let Some(ref err) = controls.log_load_error {
                let on_retry = on_refresh_logs.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Alert::error("dash-log-err", format!("读取本机运行日志失败：{err}"))
                            .title("日志加载异常"),
                    )
                    .child(
                        div().flex().child(
                            Button::new("dash-log-retry")
                                .small()
                                .label("重试读取")
                                .on_click(move |_, _, cx| on_retry(cx)),
                        ),
                    )
                    .into_any_element()
            } else {
                div()
                    .id("dash-log-scroll")
                    .p_3()
                    .rounded(px(8.0))
                    .bg(p.control_bg)
                    .border_1()
                    .border_color(p.border)
                    .max_h(px(180.0))
                    .overflow_y_scrollbar()
                    .font_family("Consolas")
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(if controls.log_loading && filtered_logs.trim().is_empty() {
                        "正在后台加载本机运行日志…".to_string()
                    } else if filtered_logs.trim().is_empty() {
                        "暂无匹配的运行日志记录。".to_string()
                    } else {
                        filtered_logs
                    })
                    .into_any_element()
            },
        ))
}

fn paint_area_and_line(window: &mut Window, pts: &[(f32, f32)], baseline_y: f32, color: Hsla) {
    if pts.len() < 2 {
        return;
    }
    let mut fill_col = color;
    fill_col.a = 0.14;
    let mut area = PathBuilder::fill();
    area.move_to(point(px(pts[0].0), px(baseline_y)));
    for &(x, y) in pts {
        area.line_to(point(px(x), px(y)));
    }
    area.line_to(point(px(pts[pts.len() - 1].0), px(baseline_y)));
    area.close();
    if let Ok(path) = area.build() {
        window.paint_path(path, fill_col);
    }

    let mut stroke = PathBuilder::stroke(px(2.0));
    stroke.move_to(point(px(pts[0].0), px(pts[0].1)));
    for &(x, y) in &pts[1..] {
        stroke.line_to(point(px(x), px(y)));
    }
    if let Ok(path) = stroke.build() {
        window.paint_path(path, color);
    }
}

fn paint_hover_guide(
    window: &mut Window,
    x: f32,
    y0: f32,
    h: f32,
    dots: &[(f32, Hsla)],
    guide_col: Hsla,
) {
    let mut gc = guide_col;
    gc.a = 0.7;
    let mut pb = PathBuilder::stroke(px(1.0));
    pb.move_to(point(px(x), px(y0)));
    pb.line_to(point(px(x), px(y0 + h)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, gc);
    }
    for &(dy, col) in dots {
        window.paint_quad(fill(
            Bounds::new(point(px(x - 3.5), px(dy - 3.5)), size(px(7.0), px(7.0))),
            col,
        ));
    }
}

fn render_resource_canvas(
    samples: Vec<SysStatusPayload>,
    hover_idx: Option<usize>,
    bounds_out: Rc<Cell<(f32, f32)>>,
    cpu_col: Hsla,
    mem_col: Hsla,
    grid_col: Hsla,
) -> impl IntoElement {
    canvas(
        move |_, _, _| (),
        move |bounds, _, window, _| {
            let x0 = f32::from(bounds.origin.x) + 46.0;
            let y0 = f32::from(bounds.origin.y) + 12.0;
            let w = (f32::from(bounds.size.width) - 56.0).max(1.0);
            let h = (f32::from(bounds.size.height) - 24.0).max(1.0);
            bounds_out.set((x0, w));

            let mut g_line = grid_col;
            g_line.a = 0.35;
            for frac in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                let gy = y0 + h * frac;
                let mut pb = PathBuilder::stroke(px(1.0));
                pb.move_to(point(px(x0), px(gy)));
                pb.line_to(point(px(x0 + w), px(gy)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, g_line);
                }
            }

            if samples.len() < 2 {
                return;
            }
            let step_x = w / ((samples.len() - 1) as f32);
            let mut cpu_pts = Vec::with_capacity(samples.len());
            let mut mem_pts = Vec::with_capacity(samples.len());
            for (idx, s) in samples.iter().enumerate() {
                let px_x = x0 + (idx as f32) * step_x;
                let cpu_y = y0 + h * (1.0 - s.cpu_usage.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0);
                let mem_y = y0 + h * (1.0 - s.memory_usage.clamp(0.0, 100.0) / 100.0);
                cpu_pts.push((px_x, cpu_y));
                mem_pts.push((px_x, mem_y));
            }
            paint_area_and_line(window, &mem_pts, y0 + h, mem_col);
            paint_area_and_line(window, &cpu_pts, y0 + h, cpu_col);

            if let Some(hi) = hover_idx {
                if let (Some(&(cx_p, cy)), Some(&(_, my))) = (cpu_pts.get(hi), mem_pts.get(hi)) {
                    paint_hover_guide(window, cx_p, y0, h, &[(cy, cpu_col), (my, mem_col)], cpu_col);
                }
            }
        },
    )
    .size_full()
}

fn render_network_canvas(
    samples: Vec<SysStatusPayload>,
    max_bps: f64,
    hover_idx: Option<usize>,
    bounds_out: Rc<Cell<(f32, f32)>>,
    up_col: Hsla,
    dl_col: Hsla,
    grid_col: Hsla,
) -> impl IntoElement {
    canvas(
        move |_, _, _| (),
        move |bounds, _, window, _| {
            let x0 = f32::from(bounds.origin.x) + 64.0;
            let y0 = f32::from(bounds.origin.y) + 12.0;
            let w = (f32::from(bounds.size.width) - 74.0).max(1.0);
            let h = (f32::from(bounds.size.height) - 24.0).max(1.0);
            bounds_out.set((x0, w));

            let mut g_line = grid_col;
            g_line.a = 0.35;
            for frac in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                let gy = y0 + h * frac;
                let mut pb = PathBuilder::stroke(px(1.0));
                pb.move_to(point(px(x0), px(gy)));
                pb.line_to(point(px(x0 + w), px(gy)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, g_line);
                }
            }

            if samples.len() < 2 {
                return;
            }
            let step_x = w / ((samples.len() - 1) as f32);
            let mut up_pts = Vec::with_capacity(samples.len());
            let mut dl_pts = Vec::with_capacity(samples.len());
            for (idx, s) in samples.iter().enumerate() {
                let px_x = x0 + (idx as f32) * step_x;
                let up_y = y0 + h * (1.0 - (s.upload_speed / max_bps).clamp(0.0, 1.0) as f32);
                let dl_y = y0 + h * (1.0 - (s.download_speed / max_bps).clamp(0.0, 1.0) as f32);
                up_pts.push((px_x, up_y));
                dl_pts.push((px_x, dl_y));
            }
            paint_area_and_line(window, &dl_pts, y0 + h, dl_col);
            paint_area_and_line(window, &up_pts, y0 + h, up_col);

            if let Some(hi) = hover_idx {
                if let (Some(&(hx, uy)), Some(&(_, dy))) = (up_pts.get(hi), dl_pts.get(hi)) {
                    paint_hover_guide(window, hx, y0, h, &[(uy, up_col), (dy, dl_col)], dl_col);
                }
            }
        },
    )
    .size_full()
}
