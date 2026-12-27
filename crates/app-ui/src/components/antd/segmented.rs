//! Ant Design `Segmented` 分段控制器组件。
//!
//! 浅灰凹槽 + 浮起高亮滑块的 2~5 项互斥参数切换器，用于与页面顶部的导航 `TabBar::pill()`
//! 拉开视觉层级（如「浅色 | 深色 | 跟随系统」「纵向 | 横向」「像素 | 模糊」等）。

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex};
use gpui_kit::gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use std::rc::Rc;

type ChangeHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    options: Vec<SharedString>,
    selected: usize,
    small: bool,
    on_change: Option<ChangeHandler>,
}

impl Segmented {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            options: Vec::new(),
            selected: 0,
            small: false,
            on_change: None,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }

    pub fn option(mut self, label: impl Into<SharedString>) -> Self {
        self.options.push(label.into());
        self
    }

    pub fn options(mut self, labels: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.options.extend(labels.into_iter().map(Into::into));
        self
    }

    pub fn on_change(
        mut self,
        handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track_bg = cx.theme().secondary;
        let track_border = cx.theme().border.opacity(0.65);
        let active_bg = cx.theme().background;
        let active_fg = cx.theme().foreground;
        let inactive_fg = cx.theme().muted_foreground;
        let radius = cx.theme().radius;
        let small = self.small;
        let selected = self.selected.min(self.options.len().saturating_sub(1));
        let on_change = self.on_change;

        h_flex()
            .id(self.id.clone())
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(radius)
            .border_1()
            .border_color(track_border)
            .bg(track_bg)
            .children(self.options.into_iter().enumerate().map(move |(idx, label)| {
                let is_active = idx == selected;
                let handler = on_change.clone();
                div()
                    .id((self.id.clone(), SharedString::from(idx.to_string())))
                    .cursor_pointer()
                    .rounded(px(4.0))
                    .when(small, |e| e.px_2().py(px(2.0)).text_xs())
                    .when(!small, |e| e.px_2p5().py(px(3.0)).text_xs())
                    .when(is_active, |e| {
                        e.bg(active_bg)
                            .text_color(active_fg)
                            .font_medium()
                            .border_1()
                            .border_color(track_border)
                    })
                    .when(!is_active, |e| {
                        e.text_color(inactive_fg)
                            .border_1()
                            .border_color(gpui_kit::gpui::transparent_black())
                            .hover(move |s| s.text_color(active_fg))
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        if let Some(cb) = &handler {
                            cb(&idx, window, cx);
                        }
                    })
                    .child(label)
            }))
    }
}
