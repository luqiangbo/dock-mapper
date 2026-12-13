use crate::services::{AppServices, TelemetryEntry, format_rate};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::{AreaChart, LineChart};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Render, Styled, Task, Window,
    div, px,
};
use std::time::Duration;

/// 仪表盘（系统监控 + 快捷入口）：接入 `platform-win32` 后台遥测 `TelemetryPoint` 环形缓冲，
/// 使用 `gpui-kit` `AreaChart` / `LineChart` 实时绘制 CPU、GPU、内存、网络上下行曲线。
pub struct DashboardPage {
    services: AppServices,
    samples: Vec<TelemetryEntry>,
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
                let updated = this.update(cx, |view, cx| {
                    if view.active && current_rev != view.last_rev {
                        let (rev, samples, cap) = view.services.live.telemetry_snapshot();
                        view.last_rev = rev;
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

    fn render_metric_card(
        &self,
        title: &'static str,
        value: String,
        subtitle: String,
        accent: gpui_kit::gpui::Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;

        v_flex()
            .flex_1()
            .min_w(px(180.0))
            .p_3()
            .gap_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(muted).child(title))
                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(accent)),
            )
            .child(div().text_xl().font_semibold().child(value))
            .child(div().text_xs().text_color(muted).child(subtitle))
    }
}

impl Render for DashboardPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;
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
                    .child(
                        div()
                            .text_lg()
                            .font_semibold()
                            .child("系统监控与快捷工作台"),
                    )
                    .child(div().text_xs().text_color(muted).child(format!(
                        "实时遥测环形缓冲：{} / {} 采样点 · 周期 {}s",
                        self.samples.len(),
                        self.capacity,
                        self.interval_secs
                    ))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("dash-shot")
                            .with_size(Size::Small)
                            .primary()
                            .label("极速截图")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_screenshot();
                            })),
                    )
                    .child(
                        Button::new("dash-ocr")
                            .with_size(Size::Small)
                            .secondary()
                            .label("快速 OCR")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_quick_ocr();
                            })),
                    )
                    .child(
                        Button::new("dash-rec")
                            .with_size(Size::Small)
                            .secondary()
                            .label("区域录屏")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_record_region();
                            })),
                    )
                    .child(
                        Button::new("dash-board")
                            .with_size(Size::Small)
                            .outline()
                            .label("新建画板")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.open_new_studio_board();
                            })),
                    ),
            );

        let interval_bar = h_flex()
            .items_center()
            .gap_2()
            .child(div().text_xs().text_color(muted).child("采样频率："))
            .children([1u8, 2, 5].into_iter().map(|sec| {
                Button::new(("dash-int", sec as usize))
                    .with_size(Size::XSmall)
                    .ghost()
                    .toggled(self.interval_secs == sec)
                    .label(format!("{sec}s"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_interval(sec, cx);
                    }))
            }));

        let kpi_row = h_flex()
            .gap_3()
            .flex_wrap()
            .child(self.render_metric_card(
                "CPU 使用率",
                format!("{cpu_val:.1}%"),
                "全局处理器负载".into(),
                c_cpu,
                cx,
            ))
            .child(self.render_metric_card(
                "内存占用",
                format!("{mem_pct:.1}%"),
                format!(
                    "{:.1} GB / {:.1} GB",
                    mem_used_mb as f64 / 1024.0,
                    mem_total_mb as f64 / 1024.0
                ),
                c_mem,
                cx,
            ))
            .child(self.render_metric_card(
                "GPU 使用率",
                gpu_val.map_or_else(|| "N/A".into(), |g| format!("{g:.1}%")),
                if gpu_val.is_some() {
                    "3D 引擎活跃负载".into()
                } else {
                    "当前未检测到 GPU 计数器".into()
                },
                c_gpu,
                cx,
            ))
            .child(self.render_metric_card(
                "网络吞吐",
                format!("↓ {}", format_rate(rx_bps)),
                format!("↑ {}", format_rate(tx_bps)),
                c_rx,
                cx,
            ));

        let chart_data = self.samples.clone();
        let cap = self.capacity;

        let cpu_gpu_card = v_flex()
            .flex_1()
            .min_w(px(360.0))
            .p_4()
            .gap_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("CPU & GPU 实时负载 (%)"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("CPU {cpu_val:.1}%"))
                            .child(format!(
                                "GPU {}",
                                gpu_val.map_or_else(|| "N/A".into(), |g| format!("{g:.1}%"))
                            )),
                    ),
            )
            .child(if chart_data.len() < 2 {
                div()
                    .h(px(200.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child("正在采集系统遥测样本...")
                    .into_any_element()
            } else {
                div()
                    .h(px(200.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.clone())
                            .id("dashboard-cpu-gpu-chart")
                            .x(|d: &TelemetryEntry| d.label.clone())
                            .y(|d: &TelemetryEntry| d.point.cpu_percent as f64)
                            .stroke(c_cpu)
                            .fill(c_cpu.opacity(0.22))
                            .name("CPU %")
                            .natural()
                            .y(|d: &TelemetryEntry| d.point.gpu_percent.unwrap_or(0.0) as f64)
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

        let mem_card = v_flex()
            .flex_1()
            .min_w(px(360.0))
            .p_4()
            .gap_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_sm().font_semibold().child("内存占用趋势 (%)"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{mem_used_mb} / {mem_total_mb} MB")),
                    ),
            )
            .child(if chart_data.len() < 2 {
                div()
                    .h(px(200.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child("正在采集内存样本...")
                    .into_any_element()
            } else {
                div()
                    .h(px(200.0))
                    .w_full()
                    .child(
                        LineChart::new(chart_data.clone())
                            .id("dashboard-mem-chart")
                            .x(|d: &TelemetryEntry| d.label.clone())
                            .y(|d: &TelemetryEntry| {
                                if d.point.mem_total_mb > 0 {
                                    (d.point.mem_used_mb as f64 / d.point.mem_total_mb as f64)
                                        * 100.0
                                } else {
                                    0.0
                                }
                            })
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

        let net_card = v_flex()
            .w_full()
            .p_4()
            .gap_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("网络上下行速率 (KB/s)"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("下行 ↓ {}", format_rate(rx_bps)))
                            .child(format!("上行 ↑ {}", format_rate(tx_bps))),
                    ),
            )
            .child(if chart_data.len() < 2 {
                div()
                    .h(px(190.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child("正在采集网络流量样本...")
                    .into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data)
                            .id("dashboard-net-chart")
                            .x(|d: &TelemetryEntry| d.label.clone())
                            .y(|d: &TelemetryEntry| d.point.net_rx_bytes_per_sec as f64 / 1024.0)
                            .stroke(c_rx)
                            .fill(c_rx.opacity(0.22))
                            .name("下行 KB/s")
                            .natural()
                            .y(|d: &TelemetryEntry| d.point.net_tx_bytes_per_sec as f64 / 1024.0)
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

        v_flex()
            .id("dashboard-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(quick_actions)
            .child(interval_bar)
            .child(kpi_row)
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(cpu_gpu_card)
                    .child(mem_card),
            )
            .child(net_card)
    }
}
