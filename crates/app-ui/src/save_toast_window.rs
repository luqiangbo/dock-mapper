//! 保存成功右下角轻提示条（3 秒自动淡出、不抢前台窗口焦点）。
//!
//! 交互：
//! - 截图 / 长截图 / 录屏静默落盘到默认目录后，在屏幕右下角弹出极简提示条；
//! - 鼠标未悬停时 2.4s 保持不透明，随后 0.6s 平滑淡出并在第 3.0s 自动关闭；
//! - 鼠标悬停时暂停倒计时并恢复完全不透明，支持一键点击「打开位置」精准高亮文件。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _, Size, h_flex};
use gpui_kit::gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Task, Window, div, px, rgb,
};
use std::path::PathBuf;
use std::time::Duration;

pub const SAVE_TOAST_WIDTH: f32 = 316.0;
pub const SAVE_TOAST_HEIGHT: f32 = 46.0;

const TOTAL_MS: u32 = 3000;
const FADE_START_MS: u32 = 2400;
const TICK_MS: u32 = 50;

pub struct SaveToastView {
    title: String,
    path: PathBuf,
    elapsed_ms: u32,
    hovered: bool,
    _timer: Option<Task<()>>,
}

impl SaveToastView {
    pub fn new(title: String, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            title,
            path,
            elapsed_ms: 0,
            hovered: false,
            _timer: None,
        };
        view.start_timer(window, cx);
        view
    }

    fn start_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._timer = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(u64::from(TICK_MS)))
                .await;
            let keep = this
                .update_in(cx, |view, window, cx| {
                    if view.hovered {
                        if view.elapsed_ms > 0 {
                            view.elapsed_ms = 0;
                            cx.notify();
                        }
                        return true;
                    }
                    view.elapsed_ms = view.elapsed_ms.saturating_add(TICK_MS);
                    if view.elapsed_ms >= TOTAL_MS {
                        window.remove_window();
                        return false;
                    }
                    if view.elapsed_ms >= FADE_START_MS {
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        }));
    }

    fn current_opacity(&self) -> f32 {
        if self.hovered || self.elapsed_ms <= FADE_START_MS {
            1.0
        } else {
            let fade_span = (TOTAL_MS - FADE_START_MS).max(1) as f32;
            let progressed = (self.elapsed_ms - FADE_START_MS) as f32;
            (1.0 - progressed / fade_span).clamp(0.0, 1.0)
        }
    }

    fn open_location(&self, window: &mut Window) {
        let path = self.path.clone();
        std::thread::spawn(move || {
            if let Err(err) = platform_win32::pin::file_card::reveal_in_explorer(&path) {
                tracing::warn!("打开保存位置失败：{err}");
            }
        });
        window.remove_window();
    }
}

impl Render for SaveToastView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let opacity = self.current_opacity();
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("已保存文件")
            .to_string();
        let btn_active = hud_theme::active_button_variant(cx);

        h_flex()
            .id("save-toast-root")
            .size_full()
            .px_3()
            .gap_2()
            .items_center()
            .justify_between()
            .rounded(px(10.0))
            .bg(hud_theme::surface())
            .border_1()
            .border_color(hud_theme::border())
            .shadow_lg()
            .opacity(opacity)
            .text_xs()
            .text_color(hud_theme::text())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                if *hovered {
                    this.elapsed_ms = 0;
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(icon(ActionIcon::Check))
                            .size(px(14.0))
                            .text_color(rgb(0x4ADE80)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{} · {file_name}", self.title)),
                    ),
            )
            .child(
                Button::new("save-toast-reveal")
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(btn_active)
                    .icon(Icon::new(icon(ActionIcon::FolderOpen)).size(px(12.0)))
                    .label("打开位置")
                    .on_click(cx.listener(|this, _, window, _| {
                        this.open_location(window);
                    })),
            )
    }
}
