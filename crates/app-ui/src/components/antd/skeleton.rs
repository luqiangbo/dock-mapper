//! Ant Design `Skeleton` 骨架屏占位组件。
//!
//! 用于历史列表、剪贴板瀑布流与监控图表首次异步加载时的柔和占位。

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px, relative};

#[derive(Debug, Clone, Copy)]
enum SkeletonKind {
    Paragraph { lines: usize },
    Card,
    Line { width_ratio: f32, height: f32 },
}

#[derive(IntoElement)]
pub struct Skeleton {
    kind: SkeletonKind,
}

impl Skeleton {
    pub fn paragraph(lines: usize) -> Self {
        Self {
            kind: SkeletonKind::Paragraph {
                lines: lines.clamp(1, 8),
            },
        }
    }

    pub fn card() -> Self {
        Self {
            kind: SkeletonKind::Card,
        }
    }

    pub fn line(width_ratio: f32, height: f32) -> Self {
        Self {
            kind: SkeletonKind::Line {
                width_ratio: width_ratio.clamp(0.1, 1.0),
                height: height.max(6.0),
            },
        }
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bar_bg = cx.theme().secondary;
        let border = cx.theme().border.opacity(0.5);
        let radius = cx.theme().radius;

        match self.kind {
            SkeletonKind::Line {
                width_ratio,
                height,
            } => div()
                .w(relative(width_ratio))
                .h(px(height))
                .rounded(radius * 0.5)
                .bg(bar_bg)
                .into_any_element(),
            SkeletonKind::Paragraph { lines } => v_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .children((0..lines).map(|i| {
                    let ratio = if i + 1 == lines && lines > 1 {
                        0.62
                    } else if i == 0 {
                        0.45
                    } else {
                        1.0
                    };
                    div()
                        .w(relative(ratio))
                        .h(px(if i == 0 { 14.0 } else { 11.0 }))
                        .rounded(radius * 0.5)
                        .bg(bar_bg)
                }))
                .into_any_element(),
            SkeletonKind::Card => v_flex()
                .w_full()
                .min_w_0()
                .p_3()
                .gap_2p5()
                .rounded(radius)
                .border_1()
                .border_color(border)
                .bg(cx.theme().background.opacity(0.55))
                .child(div().w_full().h(px(96.0)).rounded(radius * 0.5).bg(bar_bg))
                .child(div().w(relative(0.65)).h(px(12.0)).rounded(radius * 0.5).bg(bar_bg))
                .child(div().w(relative(0.40)).h(px(10.0)).rounded(radius * 0.5).bg(bar_bg))
                .into_any_element(),
        }
    }
}
