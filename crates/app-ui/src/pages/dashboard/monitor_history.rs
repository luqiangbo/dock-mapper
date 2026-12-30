use super::*;
use crate::components::antd::empty_state::EmptyState;
use crate::components::antd::statistic::Statistic;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Disableable as _, Selectable as _};
use gpui_kit::gpui::StatefulInteractiveElement as _;
use gpui_kit::gpui::prelude::FluentBuilder as _;
use storage::monitor::{DaySummary, Sample};

pub(super) struct MonitorHistoryState {
    pub retention_days: u16,
    pub loading_days: bool,
    pub loading_samples: bool,
    pub error: Option<String>,
    pub days: Vec<DaySummary>,
    pub selected_idx: usize,
    pub day_chart_samples: Vec<Rc<ChartSample>>,
    pub query_gen: u64,
}

impl Default for MonitorHistoryState {
    fn default() -> Self {
        Self {
            retention_days: storage::monitor::DEFAULT_DAYS,
            loading_days: false,
            loading_samples: false,
            error: None,
            days: Vec::new(),
            selected_idx: 0,
            day_chart_samples: Vec::new(),
            query_gen: 0,
        }
    }
}

fn format_local_hhmm(timestamp_ms: i64) -> String {
    // UTC+8 本地小时分钟（用于历史趋势图 X 轴标签）
    let secs = timestamp_ms.div_euclid(1000) + 8 * 3600;
    let day_secs = secs.rem_euclid(86_400);
    let h = day_secs / 3600;
    let m = (day_secs % 3600) / 60;
    format!("{h:02}:{m:02}")
}

fn samples_to_chart_points(samples: &[Sample], max_points: usize) -> Vec<Rc<ChartSample>> {
    if samples.is_empty() {
        return Vec::new();
    }
    let step = (samples.len() / max_points.max(1)).max(1);
    let mut out = Vec::with_capacity((samples.len() + step - 1) / step);
    for chunk in samples.chunks(step) {
        let n = chunk.len() as f64;
        let last_ts = chunk.last().map(|s| s.timestamp_ms).unwrap_or(0);
        let cpu = chunk.iter().map(|s| s.cpu as f64).sum::<f64>() / n;
        let memory = chunk.iter().map(|s| s.memory as f64).sum::<f64>() / n;
        let mut gpu_sum = 0.0;
        let mut gpu_n = 0usize;
        let mut vram_sum = 0.0;
        let mut vram_n = 0usize;
        for s in chunk {
            if let Some(g) = s.gpu {
                gpu_sum += g as f64;
                gpu_n += 1;
            }
            if let Some(v) = s.vram {
                vram_sum += v as f64;
                vram_n += 1;
            }
        }
        let rx = chunk.iter().map(|s| s.download as f64 / 1024.0).sum::<f64>() / n;
        let tx = chunk.iter().map(|s| s.upload as f64 / 1024.0).sum::<f64>() / n;
        let disk_read = chunk.iter().map(|s| s.disk_read.max(0.0) / 1024.0).sum::<f64>() / n;
        let disk_write = chunk.iter().map(|s| s.disk_write.max(0.0) / 1024.0).sum::<f64>() / n;
        out.push(Rc::new(ChartSample {
            label: format_local_hhmm(last_ts).into(),
            cpu,
            gpu: if gpu_n > 0 { gpu_sum / gpu_n as f64 } else { 0.0 },
            vram: if vram_n > 0 { vram_sum / vram_n as f64 } else { 0.0 },
            memory,
            rx,
            tx,
            disk_read,
            disk_write,
        }));
    }
    out
}

impl DashboardPage {
    pub(super) fn load_history_days(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let storage = self.services.storage.clone();
        self.history.retention_days = storage.monitor.days();
        self.history.loading_days = true;
        self.history.error = None;
        self.history.query_gen = self.history.query_gen.wrapping_add(1);
        let req_gen = self.history.query_gen;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let days = storage.monitor.daily()?;
                    let first_samples = if let Some(first) = days.first() {
                        storage.monitor.samples_for_date(&first.date)?
                    } else {
                        Vec::new()
                    };
                    Ok::<(Vec<DaySummary>, Vec<Sample>), String>((days, first_samples))
                })
                .await;

            let _ = this.update_in(cx, |view, _, cx| {
                if view.history.query_gen != req_gen {
                    return;
                }
                view.history.loading_days = false;
                view.history.loading_samples = false;
                match result {
                    Ok((days, samples)) => {
                        view.history.days = days;
                        view.history.selected_idx = 0;
                        view.history.day_chart_samples = samples_to_chart_points(&samples, 120);
                        view.history.error = None;
                    }
                    Err(err) => {
                        view.history.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn select_history_day(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(date) = self.history.days.get(idx).map(|d| d.date.clone()) else {
            return;
        };
        if self.history.selected_idx == idx && !self.history.day_chart_samples.is_empty() {
            return;
        }
        self.history.selected_idx = idx;
        self.history.loading_samples = true;
        self.history.query_gen = self.history.query_gen.wrapping_add(1);
        let req_gen = self.history.query_gen;
        cx.notify();

        let storage = self.services.storage.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { storage.monitor.samples_for_date(&date) })
                .await;

            let _ = this.update_in(cx, |view, _, cx| {
                if view.history.query_gen != req_gen {
                    return;
                }
                view.history.loading_samples = false;
                match result {
                    Ok(samples) => {
                        view.history.day_chart_samples = samples_to_chart_points(&samples, 120);
                        view.history.error = None;
                    }
                    Err(err) => {
                        view.history.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_history_body(
        &self,
        breakpoint: Breakpoint,
        cx: &mut Context<Self>,
    ) -> gpui_kit::gpui::AnyElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let radius = cx.theme().radius;
        let primary = cx.theme().link;
        let [cpu, memory, gpu, rx, tx] = monitor_series(cx.theme());

        let mut container = v_flex()
            .id("dashboard-history-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .px(px(crate::themes::tokens::page_px(cx)))
            .py(px(crate::themes::tokens::page_py(cx)))
            .gap(px(crate::themes::tokens::section_gap(cx)));

        if self.history.loading_days {
            return container
                .child(div().text_sm().text_color(muted).child("正在读取历史监控记录…"))
                .into_any_element();
        }
        if let Some(err) = &self.history.error {
            return container
                .child(div().text_sm().text_color(cx.theme().danger).child(format!("读取历史记录失败：{err}")))
                .into_any_element();
        }
        if self.history.days.is_empty() {
            return container
                .child(
                    crate::themes::tokens::dense_group_box(GroupBox::new(), cx).fill().child(
                        EmptyState::new(ActionIcon::Dashboard, "暂无历史监控记录").description(
                            format!(
                                "系统每分钟自动保存一次快照（当前保留最近 {} 天），稍后即可查看。",
                                self.history.retention_days
                            ),
                        ),
                    ),
                )
                .into_any_element();
        }

        let total_days = self.history.days.len();
        let cur_idx = self.history.selected_idx.min(total_days - 1);
        let cur_day = &self.history.days[cur_idx];
        let has_older = cur_idx + 1 < total_days;
        let has_newer = cur_idx > 0;

        // 1. 日期切换条（上一天 / 下一天 + 日期快捷胶囊）
        let date_pills = h_flex()
            .gap_1p5()
            .flex_wrap()
            .children(self.history.days.iter().enumerate().take(14).map(|(i, day)| {
                let active = i == cur_idx;
                Button::new(("dash-hist-day", i)).cursor_pointer()
                    .with_size(Size::XSmall)
                    .when(active, |b| b.primary())
                    .selected(active)
                    .label(day.date.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_history_day(i, window, cx);
                    }))
            }));

        let nav_card = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .id("dash-hist-nav")
            .fill()
            .child(
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("dash-hist-older").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .secondary()
                                            .icon(icon(ActionIcon::Back))
                                            .tooltip("更早一天")
                                            .disabled(!has_older)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if cur_idx + 1 < this.history.days.len() {
                                                    this.select_history_day(cur_idx + 1, window, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(primary)
                                            .child(cur_day.date.clone()),
                                    )
                                    .child(
                                        Button::new("dash-hist-newer").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .secondary()
                                            .icon(icon(ActionIcon::ArrowRight))
                                            .tooltip("更近一天")
                                            .disabled(!has_newer)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if cur_idx > 0 {
                                                    this.select_history_day(cur_idx - 1, window, cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Tag::color(ColorName::Gray)
                                            .small()
                                            .child(format!("{} 次采样", cur_day.count)),
                                    ),
                            )
                            .child(div().text_xs().text_color(muted).child(format!(
                                "共 {} 天记录（保留期 {} 天 · 每分钟快照）",
                                total_days, self.history.retention_days
                            ))),
                    )
                    .child(date_pills),
            );

        // 2. 当日均值汇总 4 联 Antd Statistic 卡
        let fmt_pct = |v: Option<f64>| v.map_or_else(|| "—".into(), |p| format!("{p:.1}%"));
        let kpi_row = div()
            .grid()
            .gap_3()
            .grid_cols(match breakpoint {
                Breakpoint::Compact => 2,
                _ => 4,
            })
            .child(
                Statistic::new("当日平均 CPU", format!("{:.1}", cur_day.cpu))
                    .suffix("%")
                    .accent(cpu)
                    .subtext(format!("{} 条分钟样本", cur_day.count)),
            )
            .child(
                Statistic::new("当日平均内存", format!("{:.1}", cur_day.memory))
                    .suffix("%")
                    .accent(memory)
                    .subtext("物理内存占用均值"),
            )
            .child(
                Statistic::new(
                    "当日平均 GPU / 显存",
                    format!("{} / {}", fmt_pct(cur_day.gpu), fmt_pct(cur_day.vram)),
                )
                .accent(gpu)
                .subtext("GPU 与显存均值"),
            )
            .child(
                Statistic::new(
                    "当日平均网络",
                    format!("↓ {}", format_rate(cur_day.download.round() as u64)),
                )
                .accent(rx)
                .subtext(format!("↑ {}", format_rate(cur_day.upload.round() as u64))),
            );

        // 3. 当日分钟级曲线图（2×2 网格）
        let chart_data = &self.history.day_chart_samples;
        let legend = |unit: &'static str, series: [(&'static str, gpui_kit::gpui::Hsla); 2]| {
            h_flex().items_center().gap_2().flex_wrap()
                .children(series.map(|(label, color)| {
                    h_flex().items_center().gap_1()
                        .child(div().size_2().rounded_full().bg(color))
                        .child(label)
                }))
                .child(div().text_xs().text_color(muted).child(unit))
        };
        let cpu_mem_chart = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .fill()
            .title(legend("%", [("CPU", cpu), ("内存", memory)]))
            .child(if self.history.loading_samples {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("加载曲线中…").into_any_element()
            } else if chart_data.len() < 2 {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("当日样本不足 2 条，暂无法绘制曲线").into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.cpu)
                            .stroke(cpu)
                            .fill(cpu.opacity(0.22))
                            .y(|d: &Rc<ChartSample>| d.memory)
                            .stroke(memory)
                            .fill(memory.opacity(0.18))
                            .linear()
                            .tick_margin(8),
                    )
                    .into_any_element()
            });

        let net_chart = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .fill()
            .title(legend("KB/s", [("下载", rx), ("上传", tx)]))
            .child(if self.history.loading_samples {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("加载曲线中…").into_any_element()
            } else if chart_data.len() < 2 {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("当日样本不足 2 条").into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.rx)
                            .stroke(rx)
                            .fill(rx.opacity(0.22))
                            .y(|d: &Rc<ChartSample>| d.tx)
                            .stroke(tx)
                            .fill(tx.opacity(0.18))
                            .linear()
                            .tick_margin(8),
                    )
                    .into_any_element()
            });

        let gpu_chart = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .fill()
            .title(legend("%", [("GPU", gpu), ("显存", tx)]))
            .child(if self.history.loading_samples {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("加载曲线中…").into_any_element()
            } else if chart_data.len() < 2 {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("当日样本不足 2 条").into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.gpu)
                            .stroke(gpu)
                            .fill(gpu.opacity(0.22))
                            .y(|d: &Rc<ChartSample>| d.vram)
                            .stroke(tx)
                            .fill(tx.opacity(0.16))
                            .linear()
                            .tick_margin(8),
                    )
                    .into_any_element()
            });

        let disk_chart = crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
            .fill()
            .title(legend("KB/s", [("磁盘读取", memory), ("磁盘写入", cpu)]))
            .child(if self.history.loading_samples {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("加载曲线中…").into_any_element()
            } else if chart_data.len() < 2 {
                div().h(px(190.0)).flex().items_center().justify_center().text_xs().text_color(muted).child("当日样本不足 2 条").into_any_element()
            } else {
                div()
                    .h(px(190.0))
                    .w_full()
                    .child(
                        AreaChart::new(chart_data.iter().cloned())
                            .x(|d: &Rc<ChartSample>| d.label.clone())
                            .y(|d: &Rc<ChartSample>| d.disk_read)
                            .stroke(memory)
                            .fill(memory.opacity(0.22))
                            .y(|d: &Rc<ChartSample>| d.disk_write)
                            .stroke(cpu)
                            .fill(cpu.opacity(0.18))
                            .linear()
                            .tick_margin(8),
                    )
                    .into_any_element()
            });

        let charts_grid = div()
            .grid()
            .items_stretch()
            .gap_4()
            .min_w_0()
            .grid_cols(if breakpoint == Breakpoint::Compact { 1 } else { 2 })
            .child(cpu_mem_chart)
            .child(net_chart)
            .child(gpu_chart)
            .child(disk_chart);

        // 4. 全部历史日期明细列表（点击任意行切换曲线）
        let daily_list = crate::themes::tokens::dense_group_box(GroupBox::new(), cx).fill().title("每日汇总（点击查看当日曲线）").child(
            v_flex().w_full().gap_1().children(self.history.days.iter().enumerate().map(|(i, row)| {
                let active = i == cur_idx;
                let active_bg = cx.theme().tokens.sidebar_accent;
                h_flex()
                    .id(("dash-hist-row", i))
                    .w_full()
                    .px_2p5()
                    .py_2()
                    .rounded(radius)
                    .border_1()
                    .border_color(if active { primary } else { border.opacity(0.4) })
                    .when(active, |el| el.bg(active_bg))
                    .cursor_pointer()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_wrap()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_history_day(i, window, cx);
                    }))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_sm()
                                    .font_medium()
                                    .text_color(if active { primary } else { fg })
                                    .child(row.date.clone()),
                            )
                            .child(div().text_xs().text_color(muted).child(format!("{} 次", row.count))),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .text_xs()
                            .text_color(fg)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(format!("CPU {:.1}%", row.cpu))
                            .child(format!("内存 {:.1}%", row.memory))
                            .child(format!("GPU {}", fmt_pct(row.gpu)))
                            .child(format!("↓ {}", format_rate(row.download.round() as u64)))
                            .child(format!("↑ {}", format_rate(row.upload.round() as u64))),
                    )
            })),
        );

        container = container
            .child(nav_card)
            .child(kpi_row)
            .child(charts_grid)
            .child(daily_list);
        container.into_any_element()
    }
}
