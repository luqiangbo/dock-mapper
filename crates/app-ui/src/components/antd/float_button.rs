//! Ant Design `FloatButton` 右下角悬浮按钮组件（如长列表一键回到顶部）。

use crate::icons::{ActionIcon, icon};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _,
    px,
};
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct FloatButton {
    id: ElementId,
    action_icon: ActionIcon,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl FloatButton {
    pub fn new(id: impl Into<ElementId>, action_icon: ActionIcon) -> Self {
        Self {
            id: id.into(),
            action_icon,
            tooltip: None,
            on_click: None,
        }
    }

    /// 预设的「回到顶部」悬浮按钮。
    pub fn back_top(id: impl Into<ElementId>) -> Self {
        Self::new(id, ActionIcon::ArrowUp).tooltip("回到顶部")
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for FloatButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bg = cx.theme().popover;
        let hover_bg = cx.theme().secondary;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let on_click = self.on_click;

        div()
            .id(self.id)
            .absolute()
            .right_4()
            .bottom_4()
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded_full()
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .when_some(self.tooltip, |el, tip| {
                el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(cb) = &on_click {
                    cb(window, cx);
                }
            })
            .child(Icon::new(icon(self.action_icon)).small().text_color(fg))
    }
}
