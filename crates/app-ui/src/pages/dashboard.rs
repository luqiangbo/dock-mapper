mod monitor_history;

use crate::components::antd::badge::{BadgeStatus, StatusBadge};
use crate::components::page_header::page_header;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, TelemetryEntry, format_rate};
use gpui_kit::component::chart::AreaChart;
use gpui_kit::component::progress::{Progress, ProgressCircle};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::ColorName;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::component::{
    Icon,
    group_box::{GroupBox, GroupBoxVariants as _},
};
use gpui_kit::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Render, Styled, Task, Window,
    div, prelude::FluentBuilder as _, px,
};
use std::rc::Rc;
use std::time::Duration;

/// CPU, memory, GPU, receive, transmit. Disk reuses memory/CPU, VRAM uses transmit.
fn monitor_series(theme: &gpui_kit::component::theme::Theme) -> [gpui_kit::gpui::Hsla; 5] {
    [theme.chart_1, theme.chart_2, theme.chart_3, theme.chart_4, theme.chart_5]
}

/// 仪表盘（系统监控）：接入 `platform-win32` 后台遥测 `TelemetryPoint` 环形缓冲，
/// 顶行 4 张等高指标卡 + 下方 2×2 多维实时可视化趋势图（CPU/内存、网络双轨、GPU/VRAM、磁盘读写）。
struct ChartSample {
    label: gpui_kit::gpui::SharedString,
    cpu: f64,
    gpu: f64,
    vram: f64,
    memory: f64,
    rx: f64,
    tx: f64,
    disk_read: f64,
    disk_write: f64,
}

impl From<&TelemetryEntry> for ChartSample {
    fn from(entry: &TelemetryEntry) -> Self {
        let p = &entry.point;
        Self {
            label: entry.label.clone().into(),
            cpu: p.cpu_percent as f64,
            gpu: p.gpu_percent.unwrap_or(0.0) as f64,
            vram: p.vram_percent.unwrap_or(0.0) as f64,
            memory: if p.mem_total_mb > 0 {
                p.mem_used_mb as f64 / p.mem_total_mb as f64 * 100.0
            } else {
                0.0
            },
            rx: p.net_rx_bytes_per_sec as f64 / 1024.0,
            tx: p.net_tx_bytes_per_sec as f64 / 1024.0,
            disk_read: p.disk_read_bytes_per_sec.max(0.0) / 1024.0,
            disk_write: p.disk_write_bytes_per_sec.max(0.0) / 1024.0,
        }
    }
}

fn format_bytes_total(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_kb_tick(v_kb: f64) -> String {
    if v_kb >= 1024.0 {
        format!("{:.1}M", v_kb / 1024.0)
    } else {
        format!("{v_kb:.0}K")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum DashboardViewMode {
    #[default]
    Live,
    History,
}

pub struct DashboardPage {
    services: AppServices,
    mode: DashboardViewMode,
    history: monitor_history::MonitorHistoryState,
    samples: Vec<TelemetryEntry>,
    chart_samples: Vec<Rc<ChartSample>>,
    capacity: usize,
    last_rev: u64,
    poll_task: Option<Task<()>>,
}

impl DashboardPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (rev, samples, capacity) = services.live.telemetry_snapshot();
        let poll_task = Self::watch_live(&services, window, cx);
        Self {
            services,
            mode: DashboardViewMode::Live,
            history: monitor_history::MonitorHistoryState::default(),
            chart_samples: samples
                .iter()
                .map(|entry| Rc::new(ChartSample::from(entry)))
                .collect(),
            samples,
            capacity,
            last_rev: rev,
            poll_task: Some(poll_task),
        }
    }

    fn watch_live(services: &AppServices, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let live = services.live.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                let current_rev = live.telemetry_rev();
                let updated = this.update_in(cx, |view, window, cx| {
                    if !window.is_visible() {
                        return;
                    }
                    if current_rev != view.last_rev {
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
        })
    }

    pub fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !active || self.mode != DashboardViewMode::Live {
            self.poll_task = None;
        } else if self.poll_task.is_none() {
            self.poll_task = Some(Self::watch_live(&self.services, window, cx));
        }
    }

    fn threshold_color(
        percent: f32,
        base: gpui_kit::gpui::Hsla,
        cx: &Context<Self>,
    ) -> gpui_kit::gpui::Hsla {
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
            .h_full()
            .min_w_0()
            .child(
                h_flex()
                    .h(px(24.0))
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
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded_full()
                            .bg(semantic_color)
                            .into_any_element(),
                    }),
            );

        if loading {
            card = card
                .child(Skeleton::new().w(px(96.0)).h(px(26.0)).rounded(cx.theme().radius))
                .child(Skeleton::new().w_full().h(px(8.0)).rounded_full())
                .child(
                    Skeleton::new()
                        .secondary()
                        .w(px(120.0))
                        .h(px(14.0))
                        .rounded(cx.theme().radius),
                );
        } else {
            card = card
                .child(
                    div()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .text_xl()
                        .font_semibold()
                        .font_family(mono.clone())
                        .child(value),
                )
                .child(
                    div().h(px(8.0)).flex().items_center().child(
                        if let Some(p) = percent {
                            Progress::new((id, 1usize))
                                .with_size(Size::Small)
                                .value(p)
                                .color(semantic_color)
                                .accessibility_label(format!("{title} 负载进度"))
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(semantic_color.opacity(0.22))
                                .into_any_element()
                        },
                    ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(mono)
                        .text_color(muted)
                        .truncate()
                        .child(subtitle),
                );
        }
        card
    }
}

impl Render for DashboardPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let [c_cpu, c_mem, c_gpu, c_rx, c_tx] = monitor_series(cx.theme());
        let mono = cx.theme().mono_font_family.clone();

        let latest = self.samples.last().map(|e| &e.point);
        let cpu_val = latest.map_or(0.0, |p| p.cpu_percent);
        let gpu_val = latest.and_then(|p| p.gpu_percent);
        let vram_pct = latest.and_then(|p| p.vram_percent);
        let vram_used_b = latest.and_then(|p| p.vram_used_bytes);
        let vram_total_b = latest.and_then(|p| p.vram_total_bytes);

        let (mem_used_mb, mem_total_mb) =
            latest.map_or((0, 0), |p| (p.mem_used_mb, p.mem_total_mb));
        let mem_avail_mb = mem_total_mb.saturating_sub(mem_used_mb);
        let mem_pct = if mem_total_mb > 0 {
            (mem_used_mb as f64 / mem_total_mb as f64) * 100.0
        } else {
            0.0
        };
        let rx_bps = latest.map_or(0, |p| p.net_rx_bytes_per_sec);
        let tx_bps = latest.map_or(0, |p| p.net_tx_bytes_per_sec);
        let session_rx = latest.map_or(0, |p| p.session_download_bytes);
        let session_tx = latest.map_or(0, |p| p.session_upload_bytes);
        let disk_read_bps = latest.map_or(0.0, |p| p.disk_read_bytes_per_sec.max(0.0));
        let disk_write_bps = latest.map_or(0.0, |p| p.disk_write_bytes_per_sec.max(0.0));

        let peak_rx_bps = self
            .samples
            .iter()
            .map(|e| e.point.net_rx_bytes_per_sec)
            .max()
            .unwrap_or(0);
        let peak_tx_bps = self
            .samples
            .iter()
            .map(|e| e.point.net_tx_bytes_per_sec)
            .max()
            .unwrap_or(0);
        let peak_disk_read = self
            .samples
            .iter()
            .map(|e| e.point.disk_read_bytes_per_sec.max(0.0))
            .fold(0.0_f64, f64::max);
        let peak_disk_write = self
            .samples
            .iter()
            .map(|e| e.point.disk_write_bytes_per_sec.max(0.0))
            .fold(0.0_f64, f64::max);

        let breakpoint = Breakpoint::from_window(window);
        let loading = self.samples.is_empty();

        // 顶行 4 张等高指标卡（items_stretch + h_full + 统一三段垂直排布）
        let kpi_row = div()
            .grid()
            .items_stretch()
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

        let chart_data = &self.chart_samples;
        let cap = self.capacity;

        // 统一 4 张大可视化图表卡的标题栏与色点图例，保证等高与视觉协调
        let make_chart_header =
            |ic: ActionIcon,
             ic_color: gpui_kit::gpui::Hsla,
             title: &'static str,
             tag1_color: gpui_kit::gpui::Hsla,
             tag1_text: String,
             tag2_color: gpui_kit::gpui::Hsla,
             tag2_text: String| {
                h_flex()
                    .h(px(28.0))
                    .gap_2()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(cx.theme().radius * 0.75)
                                    .bg(ic_color.opacity(0.14))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(Icon::new(icon(ic)).xsmall().text_color(ic_color)),
                            )
                            .child(div().text_sm().font_semibold().truncate().child(title)),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_shrink_0()
                            .child(
                                Tag::color(ColorName::Gray).xsmall().child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(tag1_color),
                                        )
                                        .child(tag1_text),
                                ),
                            )
                            .child(
                                Tag::color(ColorName::Gray).xsmall().child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(tag2_color),
                                        )
                                        .child(tag2_text),
                                ),
                            ),
                    )
            };

        // 1. CPU 与内存实时趋势图 + 底部内存占用细分条
        let cpu_mem_card = GroupBox::new()
            .id("dash-cpu-mem-card")
            .fill()
            .h_full()
            .min_w_0()
            .child(make_chart_header(
                ActionIcon::Cpu,
                c_cpu,
                "CPU 与内存实时趋势",
                c_cpu,
                format!("CPU {cpu_val:.1}%"),
                c_mem,
                format!("内存 {mem_pct:.1}%"),
            ))
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(180.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(div().text_xs().text_color(muted).child("正在采集系统遥测样本…"))
                    .into_any_element()
            } else {
                div()
                    .h(px(180.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-cpu-mem-chart")
                            .tooltip_value(|_, _, value| format!("{value:.2}").into())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.cpu)
                            .stroke(c_cpu)
                            .fill(c_cpu.opacity(0.22))
                            .name("CPU %")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.memory)
                            .stroke(c_mem)
                            .fill(c_mem.opacity(0.16))
                            .name("内存 %")
                            .natural()
                            .y_domain(0.0, 100.0)
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(3)
                            .y_tick_format(|v| format!("{v:.0}%"))
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            })
            .child(
                v_flex()
                    .h(px(56.0))
                    .justify_end()
                    .gap_1()
                    .pt_1()
                    .child(
                        Progress::new("dash-cpu-usage")
                            .with_size(Size::Small)
                            .value(cpu_val as f32)
                            .color(c_cpu),
                    )
                    .child(
                        Progress::new("dash-mem-breakdown")
                            .with_size(Size::Small)
                            .value(mem_pct as f32)
                            .color(c_mem),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(format!("已用 {:.1} GB", mem_used_mb as f64 / 1024.0))
                            .child(format!("可用 {:.1} GB", mem_avail_mb as f64 / 1024.0))
                            .child(format!("总量 {:.1} GB", mem_total_mb as f64 / 1024.0)),
                    ),
            );

        // 2. 网络上传与下载双轨吞吐图
        let net_card = GroupBox::new()
            .id("dash-net-card")
            .fill()
            .h_full()
            .min_w_0()
            .child(make_chart_header(
                ActionIcon::Network,
                c_rx,
                "网络上传与下载吞吐",
                c_rx,
                format!("↓ {}", format_rate(rx_bps)),
                c_tx,
                format!("↑ {}", format_rate(tx_bps)),
            ))
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(196.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(div().text_xs().text_color(muted).child("正在采集网络流量样本…"))
                    .into_any_element()
            } else {
                div()
                    .h(px(196.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-net-chart")
                            .tooltip_value(|_, _, value| format!("{value:.2}").into())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.rx)
                            .stroke(c_rx)
                            .fill(c_rx.opacity(0.22))
                            .name("下载")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.tx)
                            .stroke(c_tx)
                            .fill(c_tx.opacity(0.18))
                            .name("上传")
                            .natural()
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(4)
                            .y_tick_format(format_kb_tick)
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            })
            .child(
                v_flex()
                    .h(px(40.0))
                    .justify_end()
                    .pt_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(format!(
                                "累计 ↓ {} · ↑ {}",
                                format_bytes_total(session_rx),
                                format_bytes_total(session_tx)
                            ))
                            .child(format!(
                                "峰值 ↓ {} · ↑ {}",
                                format_rate(peak_rx_bps),
                                format_rate(peak_tx_bps)
                            )),
                    ),
            );

        // 3. GPU 核心与显存（VRAM）趋势图
        let gpu_vram_card = GroupBox::new()
            .id("dash-gpu-vram-card")
            .fill()
            .h_full()
            .min_w_0()
            .child(make_chart_header(
                ActionIcon::Gpu,
                c_gpu,
                "GPU 核心与显存（VRAM）",
                c_gpu,
                format!(
                    "GPU {}",
                    gpu_val.map_or_else(|| "不可用".into(), |g| format!("{g:.1}%"))
                ),
                c_tx,
                format!(
                    "VRAM {}",
                    vram_pct.map_or_else(|| "不可用".into(), |v| format!("{v:.1}%"))
                ),
            ))
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(196.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(div().text_xs().text_color(muted).child("正在探测 GPU 计数器…"))
                    .into_any_element()
            } else if gpu_val.is_none() && vram_pct.is_none() {
                v_flex()
                    .h(px(196.0))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(Icon::new(icon(ActionIcon::Gpu)).large().text_color(muted))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("当前设备未暴露 GPU / VRAM 性能计数器"),
                    )
                    .into_any_element()
            } else {
                div()
                    .h(px(196.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-gpu-vram-chart")
                            .tooltip_value(|_, _, value| format!("{value:.2}").into())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.gpu)
                            .stroke(c_gpu)
                            .fill(c_gpu.opacity(0.22))
                            .name("GPU %")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.vram)
                            .stroke(c_tx)
                            .fill(c_tx.opacity(0.16))
                            .name("VRAM %")
                            .natural()
                            .y_domain(0.0, 100.0)
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(3)
                            .y_tick_format(|v| format!("{v:.0}%"))
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            })
            .child(
                v_flex()
                    .h(px(40.0))
                    .justify_end()
                    .gap_1()
                    .pt_1()
                    .child(
                        Progress::new("dash-vram-breakdown")
                            .with_size(Size::Small)
                            .value(vram_pct.unwrap_or(0.0))
                            .color(c_gpu),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(muted)
                            .child(match (vram_used_b, vram_total_b) {
                                (Some(u), Some(t)) if t > 0 => format!(
                                    "显存 {} / {}",
                                    format_bytes_total(u),
                                    format_bytes_total(t)
                                ),
                                _ => "显存计数暂不可用".into(),
                            })
                            .child(
                                vram_pct.map_or_else(
                                    || "--".into(),
                                    |v| format!("占用 {v:.1}%"),
                                ),
                            ),
                    ),
            );

        // 4. 磁盘实时读写速率趋势图
        let disk_card = GroupBox::new()
            .id("dash-disk-card")
            .fill()
            .h_full()
            .min_w_0()
            .child(make_chart_header(
                ActionIcon::Memory,
                c_mem,
                "磁盘实时读写速率",
                c_mem,
                format!("读 {}", format_rate(disk_read_bps.round() as u64)),
                c_cpu,
                format!("写 {}", format_rate(disk_write_bps.round() as u64)),
            ))
            .child(if chart_data.len() < 2 {
                v_flex()
                    .h(px(196.0))
                    .justify_center()
                    .gap_2p5()
                    .px_2()
                    .child(Skeleton::new().w_full().h(px(120.0)).rounded(cx.theme().radius))
                    .child(div().text_xs().text_color(muted).child("正在采集磁盘读写样本…"))
                    .into_any_element()
            } else {
                div()
                    .h(px(196.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .id("dashboard-disk-chart")
                            .tooltip_value(|_, _, value| format!("{value:.2}").into())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.disk_read)
                            .stroke(c_mem)
                            .fill(c_mem.opacity(0.22))
                            .name("读取")
                            .natural()
                            .y(|d: &Rc<ChartSample>| d.disk_write)
                            .stroke(c_cpu)
                            .fill(c_cpu.opacity(0.18))
                            .name("写入")
                            .natural()
                            .point_count(cap)
                            .y_axis(true)
                            .y_tick_count(4)
                            .y_tick_format(format_kb_tick)
                            .x_tick_count(4)
                            .appear(false),
                    )
                    .into_any_element()
            })
            .child(
                v_flex()
                    .h(px(40.0))
                    .justify_end()
                    .pt_1()
                    .child(
                        h_flex()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .text_xs()
                            .font_family(mono)
                            .text_color(muted)
                            .child(format!(
                                "峰值读取 {}",
                                format_rate(peak_disk_read.round() as u64)
                            ))
                            .child(format!(
                                "峰值写入 {}",
                                format_rate(peak_disk_write.round() as u64)
                            )),
                    ),
            );

        let body = v_flex()
            .id("dashboard-page-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(kpi_row)
            .child(
                div()
                    .grid()
                    .items_stretch()
                    .gap_4()
                    .min_w_0()
                    .grid_cols(if breakpoint == Breakpoint::Compact {
                        1
                    } else {
                        2
                    })
                    .child(cpu_mem_card)
                    .child(net_card)
                    .child(gpu_vram_card)
                    .child(disk_card),
            );

        let header_actions = h_flex()
            .gap_3()
            .items_center()
            .when(self.mode == DashboardViewMode::Live, |el| {
                el.child(StatusBadge::new(BadgeStatus::Success, "实时采集中"))
            })
            .child(
                TabBar::new("dashboard-mode-tabs")
                    .pill()
                    .with_size(Size::Small)
                    .selected_index(usize::from(self.mode == DashboardViewMode::History))
                    .child(Tab::new().cursor_pointer().label("实时监控"))
                    .child(Tab::new().cursor_pointer().label("历史记录"))
                    .on_click(cx.listener(|this, idx: &usize, window, cx| {
                        let next = if *idx == 1 {
                            DashboardViewMode::History
                        } else {
                            DashboardViewMode::Live
                        };
                        if this.mode != next {
                            this.mode = next;
                            this.set_active(true, window, cx);
                            if next == DashboardViewMode::History {
                                this.load_history_days(window, cx);
                            } else {
                                cx.notify();
                            }
                        }
                    })),
            )
            .when(self.mode == DashboardViewMode::History, |el| {
                el.child(
                    Button::new("dashboard-history-refresh").cursor_pointer()
                        .with_size(Size::Small)
                        .ghost()
                        .icon(icon(ActionIcon::Refresh))
                        .tooltip("刷新历史记录")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.load_history_days(window, cx);
                        })),
                )
            })
            .into_any_element();

        let content_body = match self.mode {
            DashboardViewMode::Live => body.into_any_element(),
            DashboardViewMode::History => self.render_history_body(breakpoint, cx),
        };

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(page_header(
                "系统监控",
                Some(if self.mode == DashboardViewMode::Live {
                    "CPU、内存、GPU / VRAM、网络与磁盘实时监控".into()
                } else {
                    "按本地日期切换查看每分钟采集的历史趋势与每日汇总".into()
                }),
                None,
                None,
                Some(header_actions),
                cx,
            ))
            .child(content_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_series_consistency() {
        let theme = gpui_kit::component::theme::Theme::default();
        let [cpu, memory, gpu, rx, tx] = monitor_series(&theme);
        assert_eq!((cpu, memory), (theme.chart_1, theme.chart_2));
        assert_eq!((gpu, rx, tx), (theme.chart_3, theme.chart_4, theme.chart_5));
    }

    #[test]
    fn derived_chart_samples_handle_missing_counters_and_convert_rates() {
        let mut entry = TelemetryEntry {
            seq: 1,
            label: "12:00".into(),
            point: platform_win32::events::TelemetryPoint {
                timestamp_ms: 0,
                cpu_percent: 25.0,
                gpu_percent: None,
                vram_percent: None,
                mem_used_mb: 0,
                mem_total_mb: 0,
                net_rx_bytes_per_sec: 2048,
                net_tx_bytes_per_sec: 1024,
                disk_read_bytes_per_sec: 4096.0,
                disk_write_bytes_per_sec: 1024.0,
                ..Default::default()
            },
        };
        let derived = ChartSample::from(&entry);
        assert_eq!(
            (
                derived.cpu,
                derived.gpu,
                derived.vram,
                derived.memory,
                derived.rx,
                derived.tx,
                derived.disk_read,
                derived.disk_write,
            ),
            (25.0, 0.0, 0.0, 0.0, 2.0, 1.0, 4.0, 1.0)
        );
        entry.point.mem_used_mb = 1024;
        entry.point.mem_total_mb = 4096;
        entry.point.gpu_percent = Some(40.0);
        entry.point.vram_percent = Some(55.0);
        let updated = ChartSample::from(&entry);
        assert_eq!((updated.memory, updated.gpu, updated.vram), (25.0, 40.0, 55.0));
        assert_eq!(derived.memory, 0.0);
    }
}
