use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, TelemetryEntry, format_rate};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::{AreaChart, LineChart};
use gpui_kit::component::description_list::{DescriptionItem, DescriptionList};
use gpui_kit::component::progress::{Progress, ProgressCircle};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::component::{
    Icon,
    group_box::{GroupBox, GroupBoxVariants as _},
    tab::TabBar,
    tag::Tag,
    tooltip::Tooltip,
};
use gpui_kit::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Task, Window, div, px,
};
use std::rc::Rc;
use std::time::Duration;

/// 仪表盘（系统监控 + 快捷入口）：接入 `platform-win32` 后台遥测 `TelemetryPoint` 环形缓冲，
/// 使用 `gpui-kit` `AreaChart` / `LineChart` 实时绘制 CPU、GPU、内存、网络上下行曲线。
// Derived once per accepted telemetry revision. Charts own only cheap Rc handles.
struct ChartSample {
    label: gpui_kit::gpui::SharedString,
    cpu: f64,
    gpu: f64,
    memory: f64,
    rx: f64,
    tx: f64,
}
impl From<&TelemetryEntry> for ChartSample {
    fn from(entry: &TelemetryEntry) -> Self {
        let p = &entry.point;
        Self {
            label: entry.label.clone().into(),
            cpu: p.cpu_percent as f64,
            gpu: p.gpu_percent.unwrap_or(0.0) as f64,
            memory: if p.mem_total_mb > 0 {
                p.mem_used_mb as f64 / p.mem_total_mb as f64 * 100.0
            } else {
                0.0
            },
            rx: p.net_rx_bytes_per_sec as f64 / 1024.0,
            tx: p.net_tx_bytes_per_sec as f64 / 1024.0,
        }
    }
}

pub struct DashboardPage {
    services: AppServices,
    samples: Vec<TelemetryEntry>,
    chart_samples: Vec<Rc<ChartSample>>,
    capacity: usize,
    last_rev: u64,
    active: bool,
    interval_secs: u8,
    _poll_task: Task<()>,
}

impl DashboardPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (rev, samples, capacity) = services.live.telemetry_snapshot();
        let interval_secs = services
            .settings
            .load_settings()
            .telemetry_interval_secs
            .clamp(1, 5);
        let live = services.live.clone();

        let poll_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                let current_rev = live.telemetry_rev();
                let updated = this.update_in(cx, |view, window, cx| {
                    if !window.is_visible() {
                        return;
                    }
                    if view.active && current_rev != view.last_rev {
                        let (rev, samples, cap) = view.services.live.telemetry_snapshot();
                        view.last_rev = rev;
                        view.chart_samples = samples
                            .iter()
                            .map(|entry| Rc::new(ChartSample::from(entry)))
                            .collect();
                        view.samples = samples;
                        view.capacity = cap;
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
            chart_samples: samples
                .iter()
                .map(|entry| Rc::new(ChartSample::from(entry)))
                .collect(),
            samples,
            capacity,
            last_rev: rev,
            active: true,
            interval_secs,
            _poll_task: poll_task,
        }
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn set_interval(&mut self, secs: u8, cx: &mut Context<Self>) {
        let clamped = secs.clamp(1, 5);
        self.interval_secs = clamped;
        self.services.settings.set_telemetry_interval(clamped);
        cx.notify();
    }

    fn threshold_color(percent: f32, base: gpui_kit::gpui::Hsla, cx: &Context<Self>) -> gpui_kit::gpui::Hsla {
        if percent >= 85.0 {
            cx.theme().danger
        } else if percent >= 65.0 {
            cx.theme().warning
        } else {
            base
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_metric_card(
        &self,
        id: &'static str,
        title: &'static str,
        action: ActionIcon,
        value: String,
        subtitle: String,
        percent: Option<f32>,
        accent: gpui_kit::gpui::Hsla,
        loading: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let semantic_color = percent.map_or(accent, |p| Self::threshold_color(p, accent, cx));

        let mut card = GroupBox::new()
            .id(title)
            .fill()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(icon(action)).small().text_color(semantic_color))
                            .child(div().text_sm().font_medium().text_color(fg).child(title)),
                    )
                    .child(match (loading, percent) {
                        (true, _) => Skeleton::new()
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded_full()
                            .into_any_element(),
                        (false, Some(p)) => ProgressCircle::new((id, 0usize))
                            .with_size(Size::Large)
                            .value(p)
                            .color(semantic_color)
                            .accessibility_label(format!("{title} {p:.0}%"))
                            .into_any_element(),
                        (false, None) => div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(semantic_color)
                            .into_any_element(),
                    }),
            );

        if loading {
            card = card
                .child(Skeleton::new().w(px(96.0)).h(px(24.0)).rounded(cx.theme().radius))
                .child(Skeleton::new().w_full().h(px(8.0)).rounded_full())
                .child(
                    Skeleton::new()
                        .secondary()
                        .w(px(120.0))
                        .h(px(14.0))
                        .rounded(cx.theme().radius),
                );
        } else {
            card = card.child(
                div()
                    .text_xl()
                    .font_semibold()
                    .font_family(mono.clone())
                    .child(value),
            );
            if let Some(p) = percent {
                card = card.child(
                    Progress::new((id, 1usize))
                        .with_size(Size::Small)
                        .value(p)
                        .color(semantic_color)
                        .accessibility_label(format!("{title} 负载进度")),
                );
            }
            card = card.child(
                div()
                    .text_xs()
                    .font_family(mono)
                    .text_color(muted)
                    .child(subtitle),
            );
        }
        card
    }
}

impl Render for DashboardPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let c_cpu = cx.theme().chart_1;
        let c_gpu = cx.theme().chart_3;
        let c_mem = cx.theme().chart_2;
        let c_rx = cx.theme().chart_4;
        let c_tx = cx.theme().chart_5;

        let latest = self.samples.last().map(|e| &e.point);
        let cpu_val = latest.map_or(0.0, |p| p.cpu_percent);
        let gpu_val = latest.and_then(|p| p.gpu_percent);
        let (mem_used_mb, mem_total_mb) =
            latest.map_or((0, 0), |p| (p.mem_used_mb, p.mem_total_mb));
        let mem_pct = if mem_total_mb > 0 {
            (mem_used_mb as f64 / mem_total_mb as f64) * 100.0
        } else {
            0.0
        };
        let rx_bps = latest.map_or(0, |p| p.net_rx_bytes_per_sec);
        let tx_bps = latest.map_or(0, |p| p.net_tx_bytes_per_sec);

        let quick_actions = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_lg().font_semibold().child("系统监控"))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} / {} 点 · {}s",
                        self.samples.len(),
                        self.capacity,
                        self.interval_secs
                    ))),
            );

        let breakpoint = Breakpoint::from_window(window);
        let interval_bar = h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(
                TabBar::new("dash-interval")
                    .segmented()
                    .with_size(Size::Small)
                    .children(["1 秒", "2 秒", "5 秒"])
                    .selected_index(
                        [1, 2, 5]
                            .iter()
                            .position(|s| *s == self.interval_secs)
                            .unwrap_or(0),
                    )
                    .on_click(
                        cx.listener(|this, idx, _, cx| this.set_interval([1, 2, 5][*idx], cx)),
                    ),
            )
            .child(
                Button::new("dash-refresh")
                    .ghost()
                    .with_size(Size::Small)
                    .icon(icon(ActionIcon::Refresh))
                    .label("刷新")
                    .tooltip("立即读取最新遥测样本；窗口不可见时暂停读取")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let (rev, samples, cap) = this.services.live.telemetry_snapshot();
                        this.chart_samples = samples
                            .iter()
                            .map(|entry| Rc::new(ChartSample::from(entry)))
                            .collect();
                        this.samples = samples;
                        this.last_rev = rev;
                        this.capacity = cap;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("dash-live-status")
                    .tooltip(|window, cx| {
                        Tooltip::new("仅在监控页激活且窗口可见时刷新；GPU 无计数器时显示 N/A")
                            .build(window, cx)
                    })
                    .child(Tag::info().child("实时采样")),
            );

        let loading = self.samples.is_empty();
        let kpi_row = div()
            .grid()
            .gap_3()
            .min_w_0()
            .grid_cols(match breakpoint {
                Breakpoint::Compact => 1,
                Breakpoint::Medium => 2,
                Breakpoint::Expanded => 4,
            })
            .child(self.render_metric_card(
                "kpi-cpu",
                "CPU 使用率",
                ActionIcon::Cpu,
                format!("{cpu_val:.1}%"),
                "全局处理器负载".into(),
                Some(cpu_val),
                c_cpu,
                loading,
                cx,
            ))
            .child(self.render_metric_card(
                "kpi-mem",
                "内存占用",
                ActionIcon::Memory,
                format!("{mem_pct:.1}%"),
                format!(
                    "{:.1} GB / {:.1} GB",
                    mem_used_mb as f64 / 1024.0,
                    mem_total_mb as f64 / 1024.0
                ),
                Some(mem_pct as f32),
                c_mem,
                loading,
                cx,
            ))
            .child(self.render_metric_card(
                "kpi-gpu",
                "GPU 使用率",
                ActionIcon::Gpu,
                gpu_val.map_or_else(|| "不可用".into(), |g| format!("{g:.1}%")),
                if gpu_val.is_some() {
                    "3D 引擎负载".into()
                } else {
                    "未检测到计数器".into()
                },
                gpu_val,
                c_gpu,
                loading,
                cx,
            ))
            .child(self.render_metric_card(
                "kpi-net",
                "网络吞吐",
                ActionIcon::Network,
                format!("↓ {}", format_rate(rx_bps)),
                format!("↑ {}", format_rate(tx_bps)),
                None,
                c_rx,
                loading,
                cx,
            ));

        let hw_overview = GroupBox::new()
            .id("dash-hw-overview")
            .fill()
            .title("系统与采样概览")
            .child(
                DescriptionList::horizontal()
                    .with_size(Size::Small)
                    .columns(match breakpoint {
                        Breakpoint::Compact => 1,
                        Breakpoint::Medium => 2,
                        Breakpoint::Expanded => 3,
                    })
                    .label_width(px(88.0))
                    .child(
                        DescriptionItem::new("运行平台")
                            .value(format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH)),
                    )
                    .child(DescriptionItem::new("物理内存").value(if mem_total_mb > 0 {
                        format!(
                            "{:.1} / {:.1} GB",
                            mem_used_mb as f64 / 1024.0,
                            mem_total_mb as f64 / 1024.0
                        )
                    } else {
                        "采集中…".into()
                    }))
                    .child(DescriptionItem::new("GPU 计数器").value(if gpu_val.is_some() {
                        "已就绪（D3D / PDH）"
                    } else if loading {
                        "探测中…"
                    } else {
                        "未检测到"
                    }))
                    .child(
                        DescriptionItem::new("采样周期")
                            .value(format!("每 {} 秒", self.interval_secs)),
                    )
                    .child(
                        DescriptionItem::new("环形缓冲")
                            .value(format!("{} / {} 采样点", self.samples.len(), self.capacity)),
                    )
                    .child(
                        DescriptionItem::new("实时网络")
                            .value(format!("↓ {} · ↑ {}", format_rate(rx_bps), format_rate(tx_bps))),
                    ),
            );

        let chart_data = &self.chart_samples;
        let cap = self.capacity;

        let cpu_gpu_card = GroupBox::new()
            .id("cpu_gpu_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .child(
                        div().text_sm().font_semibold().child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(icon(ActionIcon::Cpu)).small())
                                .child("CPU & GPU 实时负载 (%)"),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .font_family("Consolas")
                            .text_xs()
                            .text_color(muted)
                            .child(format!("CPU {cpu_val:.1}%"))
                            .child(format!(
                                "GPU {}",
                                gpu_val.map_or_else(|| "不可用".into(), |g| format!("{g:.1}%"))
                            )),
                    ),
            )
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(200.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("正在采集系统遥测样本…"),
                    )
                    .into_any_element()
            } else {
                div()
                    .h(px(200.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-cpu-gpu-chart")
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.cpu)
                            .stroke(c_cpu)
                            .fill(c_cpu.opacity(0.22))
                            .name("CPU %")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.gpu)
                            .stroke(c_gpu)
                            .fill(c_gpu.opacity(0.16))
                            .name("GPU %")
                            .natural()
                            .y_domain(0.0, 100.0)
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(5)
                            .y_tick_format(|v| format!("{v:.0}%"))
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            });

        let mem_card = GroupBox::new()
            .id("mem_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .child(
                        div().text_sm().font_semibold().child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(icon(ActionIcon::Memory)).small())
                                .child("内存占用趋势 (%)"),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{mem_used_mb} / {mem_total_mb} MB")),
                    ),
            )
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(200.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(div().text_xs().text_color(muted).child("正在采集内存样本…"))
                    .into_any_element()
            } else {
                div()
                    .h(px(200.0))
                    .w_full()
                    .child(
                        LineChart::new(chart_data.iter().cloned())
                            .id("dashboard-mem-chart")
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.memory)
                            .stroke(c_mem)
                            .name("内存 %")
                            .natural()
                            .y_domain(0.0, 100.0)
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(5)
                            .y_tick_format(|v| format!("{v:.0}%"))
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            });

        let net_card = GroupBox::new()
            .id("net_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .child(
                        div().text_sm().font_semibold().child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(icon(ActionIcon::Network)).small())
                                .child("网络上下行速率 (KB/s)"),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .font_family("Consolas")
                            .text_xs()
                            .text_color(muted)
                            .child(format!("下行 ↓ {}", format_rate(rx_bps)))
                            .child(format!("上行 ↑ {}", format_rate(tx_bps))),
                    ),
            )
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(190.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(110.0)).rounded(cx.theme().radius))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("正在采集网络流量样本…"),
                    )
                    .into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-net-chart")
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.rx)
                            .stroke(c_rx)
                            .fill(c_rx.opacity(0.22))
                            .name("下行 KB/s")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.tx)
                            .stroke(c_tx)
                            .fill(c_tx.opacity(0.18))
                            .name("上行 KB/s")
                            .natural()
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(4)
                            .y_tick_format(|v| {
                                if v >= 1024.0 {
                                    format!("{:.1}M", v / 1024.0)
                                } else {
                                    format!("{v:.0}K")
                                }
                            })
                            .x_tick_count(5)
                            .appear(false),
                    )
                    .into_any_element()
            });

        let body = v_flex()
            .id("dashboard-page-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(quick_actions)
            .child(interval_bar)
            .child(kpi_row)
            .child(hw_overview)
            .child(
                div()
                    .grid()
                    .gap_3()
                    .min_w_0()
                    .grid_cols(match breakpoint {
                        Breakpoint::Compact => 1,
                        Breakpoint::Medium => 2,
                        Breakpoint::Expanded => 3,
                    })
                    .child(cpu_gpu_card)
                    .child(mem_card)
                    .child(
                        div()
                            .min_w_0()
                            .col_span(if breakpoint == Breakpoint::Medium {
                                2
                            } else {
                                1
                            })
                            .child(net_card),
                    ),
            );
        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(page_header(
                "系统监控",
                Some("实时 CPU、内存与网络遥测".into()),
                None,
                None,
                None,
                cx,
            ))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn derived_chart_samples_handle_missing_counters_and_convert_rates() {
        let mut entry = TelemetryEntry {
            seq: 1,
            label: "12:00".into(),
            point: platform_win32::events::TelemetryPoint {
                timestamp_ms: 0,
                cpu_percent: 25.0,
                gpu_percent: None,
                mem_used_mb: 0,
                mem_total_mb: 0,
                net_rx_bytes_per_sec: 2048,
                net_tx_bytes_per_sec: 1024,
            },
        };
        let derived = ChartSample::from(&entry);
        assert_eq!(
            (
                derived.cpu,
                derived.gpu,
                derived.memory,
                derived.rx,
                derived.tx
            ),
            (25.0, 0.0, 0.0, 2.0, 1.0)
        );
        entry.point.mem_used_mb = 1024;
        entry.point.mem_total_mb = 4096;
        entry.point.gpu_percent = Some(40.0);
        let updated = ChartSample::from(&entry);
        assert_eq!((updated.memory, updated.gpu), (25.0, 40.0));
        assert_eq!(derived.memory, 0.0); // The previous revision remains immutable.
    }
}
