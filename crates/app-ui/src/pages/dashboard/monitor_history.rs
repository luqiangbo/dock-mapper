use super::*;
use gpui_kit::component::WindowExt as _;
use gpui_kit::gpui::AppContext as _;
use storage::monitor::DaySummary;

struct HistoryView {
    days: u16,
    result: Option<Result<Vec<DaySummary>, String>>,
}

impl DashboardPage {
    pub(super) fn open_history(&self, window: &mut Window, cx: &mut Context<Self>) {
        let storage = self.services.storage.clone();
        let days = storage.monitor.days();
        let view = cx.new(|cx: &mut Context<HistoryView>| {
            cx.spawn(async move |view, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { storage.monitor.daily() })
                    .await;
                if let Err(error) = view.update(cx, |view, cx| {
                    view.result = Some(result);
                    cx.notify();
                }) {
                    tracing::debug!(?error, "监控历史窗口已关闭");
                }
            })
            .detach();
            HistoryView { days, result: None }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("监控历史")
                .width(px(660.0))
                .centered()
                .overlay_closable(true)
                .keyboard(true)
                .child(view.clone())
        });
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let body = v_flex()
            .w_full()
            .gap_3()
            .child(div().text_xs().text_color(muted).child(format!(
                "最近 {} 天 · 每分钟一条快照 · 按本地日期显示采样平均值",
                self.days
            )));
        let rows = match &self.result {
            None => return body.child("正在读取监控记录…"),
            Some(Err(error)) => return body.child(format!("读取失败，请关闭后重试。{error}")),
            Some(Ok(rows)) if rows.is_empty() => {
                return body.child("还没有监控记录，采样后重新打开即可查看。");
            }
            Some(Ok(rows)) => rows,
        };
        let percent = |v: Option<f64>| v.map_or_else(|| "—".into(), |p| format!("{p:.1}%"));
        let rate = |v: f64| format_rate(v.round() as u64);
        body.child(
            v_flex()
                .id("monitor-daily-history")
                .max_h(px(
                    (f32::from(window.viewport_size().height) * 0.58).min(520.0)
                ))
                .overflow_y_scrollbar()
                .children(rows.iter().map(|row| {
                    v_flex()
                        .gap_1()
                        .py_2()
                        .pr_3()
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(div().text_sm().font_medium().child(row.date.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{} 次采样", row.count)),
                                ),
                        )
                        .child(div().text_sm().child(format!(
                            "CPU {:.1}%    内存 {:.1}%    GPU {}    显存 {}",
                            row.cpu,
                            row.memory,
                            percent(row.gpu),
                            percent(row.vram)
                        )))
                        .child(div().text_xs().text_color(muted).child(format!(
                            "下载 {}    上传 {}    磁盘读取 {}    写入 {}",
                            rate(row.download),
                            rate(row.upload),
                            rate(row.disk_read),
                            rate(row.disk_write)
                        )))
                })),
        )
    }
}
