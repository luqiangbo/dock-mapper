use super::{session::Tool, CommunityCaptureView};
use gpui_kit::{
    assets::IconName,
    component::{
        button::{Button, ButtonVariants},
        tooltip::Tooltip,
        Disableable, Sizable,
    },
    *,
};
const COLORS: &[[u8; 4]] = &[
    [245, 34, 45, 255],
    [250, 84, 28, 255],
    [250, 173, 20, 255],
    [250, 219, 20, 255],
    [82, 196, 26, 255],
    [19, 194, 194, 255],
    [22, 119, 255, 255],
    [47, 84, 235, 255],
    [114, 46, 209, 255],
    [235, 47, 150, 255],
    [255, 255, 255, 255],
    [24, 24, 27, 255],
];
fn color(c: [u8; 4]) -> Hsla {
    rgba(((c[0] as u32) << 24) | ((c[1] as u32) << 16) | ((c[2] as u32) << 8) | c[3] as u32).into()
}
impl CommunityCaptureView {
    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let [l, t, r, b] = self.session.crop?;
        if self.session.crop_changing() {
            return None;
        }
        let scale = self.session.scale;
        let cap_w = self.capture.image_width as f64 / scale;
        let cap_h = self.capture.image_height as f64 / scale;
        let width = 372_f64;
        let x = (r as f64 / scale - width).clamp(8., (cap_w - width - 8.).max(8.));
        let y = if b as f64 / scale + 56. < cap_h {
            b as f64 / scale + 12.
        } else if t as f64 / scale > 56. {
            t as f64 / scale - 52.
        } else {
            (t as f64 / scale + 12.).min((cap_h - 52.).max(8.))
        };
        let disabled = self.busy || self.pending_history.is_some();
        let mut row = div()
            .flex()
            .items_center()
            .gap_1()
            .p_1p5()
            .rounded(px(10.))
            .bg(rgba(0x202328f5))
            .border_1()
            .border_color(rgba(0xffffff38))
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (id, tool, icon, tip) in [
            (
                "select",
                Tool::Select,
                IconName::MousePointer2,
                "选择与移动对象 (V)",
            ),
            ("rect", Tool::Rect, IconName::Square, "矩形 (R)"),
            ("arrow", Tool::Arrow, IconName::MoveUpRight, "单尖箭头 (A)"),
            (
                "text",
                Tool::Text,
                IconName::Type,
                "文字：点击输入，Enter 完成，双击编辑 (T)",
            ),
        ] {
            let button = Button::new(id)
                .small()
                .icon(icon)
                .tooltip(tip)
                .disabled(disabled);
            let button = if self.session.tool == tool {
                button.primary()
            } else {
                button.ghost()
            };
            row = row.child(button.on_click(
                cx.listener(move |this, _, window, cx| this.change_tool(tool, window, cx)),
            ));
        }
        let current = self.session.color;
        row = row.child(
            div()
                .id("community-color")
                .size(px(28.))
                .p_1()
                .cursor_pointer()
                .tooltip(|w, cx| Tooltip::new("标注颜色").build(w, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.busy && this.pending_history.is_none() {
                        this.palette = !this.palette;
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .size_full()
                        .rounded(px(4.))
                        .bg(color(current))
                        .border_1()
                        .border_color(rgba(0xffffff88)),
                ),
        );
        let history = self.session.engine.history_state();
        row = row
            .child(
                Button::new("community-undo")
                    .small()
                    .ghost()
                    .icon(IconName::Undo2)
                    .tooltip("撤销 (Ctrl+Z)")
                    .disabled(disabled || !history.can_undo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.commit_text(window, cx) {
                            let result = this
                                .session
                                .engine
                                .undo_with_viewport_changes()
                                .map(|_| ())
                                .map_err(|e| format!("撤销失败：{e:?}"));
                            this.feedback(result, cx);
                            this.focus.focus(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("community-redo")
                    .small()
                    .ghost()
                    .icon(IconName::Redo2)
                    .tooltip("重做 (Ctrl+Y)")
                    .disabled(disabled || !history.can_redo)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.commit_text(window, cx) {
                            let result = this
                                .session
                                .engine
                                .redo_with_viewport_changes()
                                .map(|_| ())
                                .map_err(|e| format!("重做失败：{e:?}"));
                            this.feedback(result, cx);
                            this.focus.focus(window, cx);
                        }
                    })),
            );
        if self.pending_history.is_some() {
            row = row
                .child(
                    Button::new("community-retry-history")
                        .small()
                        .ghost()
                        .icon(IconName::Save)
                        .tooltip("图片已复制，仅重试历史")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.retry_history(window, cx)),
                        ),
                )
                .child(
                    Button::new("community-done")
                        .small()
                        .primary()
                        .icon(IconName::Check)
                        .tooltip("图片已复制，完成退出")
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                );
        } else {
            row = row
                .child(
                    Button::new("community-copy")
                        .small()
                        .primary()
                        .icon(IconName::Copy)
                        .tooltip("复制图片 (Enter / Ctrl+C)")
                        .disabled(disabled)
                        .loading(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                )
                .child(
                    Button::new("community-cancel")
                        .small()
                        .ghost()
                        .icon(IconName::X)
                        .tooltip("取消 (Esc)")
                        .disabled(self.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.cancel_or_close(window, cx)),
                        ),
                );
        }
        let mut root = div()
            .absolute()
            .left(px(x as f32))
            .top(px(y as f32))
            .child(row)
            .child(
                div()
                    .absolute()
                    .top(px(-24.))
                    .right_0()
                    .text_size(px(11.))
                    .text_color(rgb(0xffffff))
                    .bg(rgba(0x202328db))
                    .px_2()
                    .rounded_md()
                    .child(format!("{} × {}", r - l, b - t)),
            );
        if self.palette && !disabled {
            let mut palette = div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .w(px(172.))
                .p_2()
                .rounded_md()
                .bg(rgb(0x202328))
                .border_1()
                .border_color(rgba(0xffffff38))
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for (index, c) in COLORS.iter().copied().enumerate() {
                palette = palette.child(
                    div()
                        .id(("community-swatch", index))
                        .size(px(18.))
                        .rounded(px(4.))
                        .bg(color(c))
                        .border_2()
                        .border_color(if c == current {
                            rgb(0x1677ff)
                        } else {
                            rgba(0xffffff38)
                        })
                        .cursor_pointer()
                        .tooltip(move |w, cx| {
                            Tooltip::new(format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
                                .build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.palette = false;
                            if let Some(edit) = &mut this.edit {
                                edit.style.color = draw_color(c);
                                this.session.color = c;
                                edit.refresh(this.session.scale, window);
                                cx.notify();
                            } else {
                                let result = this.session.set_color(c);
                                this.feedback(result, cx);
                            }
                            this.focus.focus(window, cx);
                        })),
                );
            }
            let py = if y + 150. < cap_h { 46. } else { -106. };
            root = root.child(div().absolute().left(px(132.)).top(px(py)).child(palette));
        }
        Some(root.into_any_element())
    }
}
fn draw_color(c: [u8; 4]) -> snow_draw_engine::ColorRgba8 {
    snow_draw_engine::ColorRgba8 {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}
