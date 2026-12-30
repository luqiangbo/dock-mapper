//! 截图文字交互。GPUI 的窗口级原生文本选择负责字符选择，不复制第二份文档节点。
use super::*;
use gpui_kit::base::TextSelection;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::gpui::{
    ElementId, KeyUpEvent, Stateful, StatefulInteractiveElement as _, TextRun, font, rems,
};

fn html_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\n', "<br>")
}

fn selectable(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::html(id, format!("<p>{}</p>", html_text(text)))
        .selectable(true)
        .style(TextViewStyle::default().paragraph_gap(rems(0.0)))
}

#[derive(Debug, PartialEq, Eq)]
enum TextKeyAction {
    None,
    Selected,
    All,
    Hovered,
    Ocr,
    Peek,
}
#[derive(Clone, Copy)]
struct TextKeyContext {
    has_selection: bool,
    hovered: bool,
    visible: bool,
    has_blocks: bool,
}
fn text_key_action(key: &str, ctrl: bool, shift: bool, state: TextKeyContext) -> TextKeyAction {
    match key {
        "c" if ctrl && state.has_selection => TextKeyAction::Selected,
        "c" if ctrl && shift && state.visible && state.has_blocks => TextKeyAction::All,
        "c" if !ctrl && !state.has_selection && state.hovered => TextKeyAction::Hovered,
        "c" if !ctrl && shift => TextKeyAction::Ocr,
        "space" | " " if !ctrl && state.visible => TextKeyAction::Peek,
        _ => TextKeyAction::None,
    }
}

impl CaptureShell {
    pub(super) fn hide_translation(&mut self) {
        self.translate_requested = false;
        self.translation_overlay.visible = false;
        self.translation_overlay.peeking_original = false;
        self.hovered_translation = None;
        self.hover_card_visible = false;
        self.hover_generation.advance();
        self.clear_text_selection = true;
        if self.active_async_op == Some(CaptureAsyncOp::Translate) {
            self.request_generation.advance();
            self.ocr_busy = false;
            self.active_async_op = None;
        }
    }

    fn copy_capture_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            self.status_is_error = true;
            self.status_message = Some(format!("暂无可复制的{label}"));
        } else {
            match platform_win32::capture::clipboard::write_text(text) {
                Ok(()) => {
                    self.status_is_error = false;
                    self.status_message = Some(format!("已复制{label}"));
                }
                Err(error) => {
                    self.status_is_error = true;
                    self.status_message = Some(format!("复制{label}失败：{error}"));
                }
            }
        }
        self.copy_feedback_generation.advance();
        let generation = self.copy_feedback_generation.0;
        let message = self.status_message.clone();
        let delay = if self.status_is_error { 2800 } else { 1500 };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            if let Err(error) = this.update(cx, |view, cx| {
                if view.copy_feedback_generation.accepts(generation)
                    && view.status_message == message
                {
                    view.status_is_error = false;
                    view.status_message = Some(if view.translation_overlay.visible {
                        "空格看原图 · C 单块 / Ctrl+Shift+C 全文复制".into()
                    } else {
                        "选字后 Ctrl+C 复制 · Shift+C 查看全文".into()
                    });
                    cx.notify();
                }
            }) {
                tracing::debug!("复制提示所属窗口已关闭：{error}");
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn copy_ocr_full(&mut self, markdown: bool, cx: &mut Context<Self>) {
        let text = if markdown {
            ocr_markdown(&self.ocr_blocks, &self.ocr_text)
        } else {
            self.ocr_text.clone()
        };
        self.copy_capture_text(text, if markdown { " Markdown" } else { " OCR 全文" }, cx);
    }

    fn copy_all_translated(&mut self, cx: &mut Context<Self>) {
        let text = self
            .translation_items
            .iter()
            .map(|b| b.translated.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        self.copy_capture_text(text, "全部译文", cx);
    }

    fn open_ocr_panel(&mut self, copy: bool, cx: &mut Context<Self>) {
        self.ocr_panel_open = true;
        if self.ocr_pending || self.ocr_elapsed_ms.is_none() {
            self.copy_ocr_on_ready = copy;
            self.schedule_auto_ocr(cx);
        } else if copy && self.ocr_error.is_none() {
            self.copy_ocr_full(false, cx);
        }
        cx.notify();
    }

    fn retry_ocr(&mut self, cx: &mut Context<Self>) {
        self.hide_translation();
        self.translation_overlay.clear();
        self.translation_items.clear();
        self.ocr_blocks.clear();
        self.ocr_text.clear();
        self.ocr_elapsed_ms = None;
        self.ocr_rgba = None;
        self.ocr_enabled = false;
        self.sync_ocr_overlay(cx);
        self.schedule_auto_ocr(cx);
    }

    pub(super) fn handle_text_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if !self.crop_confirmed || self.export_busy || m.alt || m.platform {
            return false;
        }
        let hovered = self
            .hovered_translation
            .and_then(|i| self.translation_overlay.active_blocks().get(i))
            .cloned();
        let context = TextKeyContext {
            has_selection: TextSelection::has_selection(window, cx),
            hovered: hovered.is_some(),
            visible: self.translation_overlay.visible,
            has_blocks: !self.translation_items.is_empty(),
        };
        match text_key_action(key, m.control, m.shift, context) {
            TextKeyAction::Selected => {
                let selected = TextSelection::selected_text(window, cx);
                self.copy_capture_text(selected, "所选文字", cx);
            }
            TextKeyAction::All => self.copy_all_translated(cx),
            TextKeyAction::Hovered => {
                if let Some(block) = hovered {
                    self.copy_capture_text(
                        if m.shift {
                            block.original
                        } else {
                            block.translated
                        },
                        if m.shift {
                            "当前原文"
                        } else {
                            "当前译文"
                        },
                        cx,
                    );
                }
            }
            TextKeyAction::Ocr => self.open_ocr_panel(true, cx),
            TextKeyAction::Peek => {
                if !self.translation_overlay.peeking_original {
                    self.translation_overlay.peeking_original = true;
                    self.clear_text_selection = true;
                    self.hovered_translation = None;
                    self.hover_card_visible = false;
                    self.hover_generation.advance();
                    cx.notify();
                }
            }
            TextKeyAction::None => return false,
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn on_text_key_up(
        &mut self,
        event: &KeyUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event.keystroke.key.as_str(), "space" | " ")
            && self.translation_overlay.peeking_original
        {
            self.translation_overlay.peeking_original = false;
            self.clear_text_selection = true;
            cx.notify();
        }
    }

    fn hover_translation(&mut self, index: usize, entering: bool, cx: &mut Context<Self>) {
        self.hover_generation.advance();
        let generation = self.hover_generation.0;
        self.hovered_translation = entering.then_some(index);
        self.hover_card_visible = false;
        cx.notify();
        if entering {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                if let Err(error) = this.update_in(cx, |view, window, cx| {
                    if view.hover_generation.accepts(generation)
                        && !TextSelection::has_selection(window, cx)
                    {
                        view.hover_card_visible = true;
                        cx.notify();
                    }
                }) {
                    tracing::debug!("译文悬浮卡所属窗口已关闭：{error}");
                }
            })
            .detach();
        }
    }

    pub(super) fn render_capture_text(
        &mut self,
        mut root: Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.clear_text_selection {
            TextSelection::clear(window, cx);
            self.clear_text_selection = false;
        }
        let size = window.viewport_size();
        let win_w = f32::from(size.width);
        let win_h = f32::from(size.height);
        let can_select = self.crop_confirmed
            && !self.export_busy
            && self.pending_text.is_none()
            && self.crop_interaction.is_none()
            && matches!(self.active_tool, CaptureTool::Crop | CaptureTool::Select)
            && !self.session.has_selection();
        let showing_translated =
            self.translation_overlay.visible && !self.translation_overlay.peeking_original;
        // 所有原行遮罩先于所有译文，成员框之间保留原图像素。
        for block in self.translation_overlay.active_blocks() {
            let masks = if block.masks_world.is_empty() {
                std::slice::from_ref(&block.bounds_world)
            } else {
                &block.masks_world
            };
            for mask in masks {
                let mut el = div()
                    .absolute()
                    .left(px(mask.x))
                    .top(px(mask.y))
                    .w(px(mask.w))
                    .h(px(mask.h));
                if let Some(end_rgba) = block.bg_gradient_end_rgba {
                    el = el.bg(gpui_kit::gpui::linear_gradient(
                        block.bg_gradient_angle_deg,
                        gpui_kit::gpui::linear_color_stop(
                            rgba(u32::from_be_bytes(block.bg_rgba)),
                            0.0,
                        ),
                        gpui_kit::gpui::linear_color_stop(
                            rgba(u32::from_be_bytes(end_rgba)),
                            1.0,
                        ),
                    ));
                } else {
                    el = el.bg(rgba(u32::from_be_bytes(block.bg_rgba)));
                }
                root = root.child(el);
            }
        }
        for (index, block) in self.translation_overlay.active_blocks().iter().enumerate() {
            let fg = u32::from_be_bytes(block.text_rgba);
            root = root.child(
                div()
                    // 只遮挡底层画布的命中框，保留窗口级 TextSelection 的事件传播。
                    .occlude()
                    .absolute()
                    .left(px(block.bounds_world.x))
                    .top(px(block.bounds_world.y))
                    .w(px(block.bounds_world.w))
                    .h(px(block.bounds_world.h))
                    .overflow_hidden()
                    .child(
                        selectable(("cap-trans-text", index), &block.translated)
                            .selectable(can_select)
                            .px(px(3.0))
                            .py(px(2.0))
                            .font_family("Microsoft YaHei UI")
                            .text_size(px(block.font_size_px))
                            .line_height(px(block.font_size_px * 1.32))
                            .text_color(rgba(fg))
                            .when(block.is_heading, |t| t.font_semibold()),
                    )
                    .id(("cap-trans-hover", index))
                    .on_hover(cx.listener(move |this, entered: &bool, _, cx| {
                        this.hover_translation(index, *entered, cx)
                    })),
            );
        }
        // 原图态（如按住空格看原图或切回原图）且当前选区已有缓存译文时，挂载轻量悬停热区（不遮挡、不重调接口），
        // 鼠标移到原文上时浮窗展示已缓存的译文用于对比。
        if !showing_translated
            && !self.ocr_select_mode
            && self.crop_confirmed
            && self.translation_overlay.has_valid_cache(self.selection_generation)
        {
            for (index, block) in self.translation_overlay.blocks.iter().enumerate() {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(block.bounds_world.x))
                        .top(px(block.bounds_world.y))
                        .w(px(block.bounds_world.w))
                        .h(px(block.bounds_world.h))
                        .id(("cap-orig-hover", index))
                        .on_hover(cx.listener(move |this, entered: &bool, _, cx| {
                            this.hover_translation(index, *entered, cx)
                        })),
                );
            }
        }
        // 非译文态的 OCR 选字由显式「OCR 选字模式」（IBeam 自由划选 + overlay 高亮）接管，
        // 默认选区态不再覆盖透明 TextView，确保选区内部拖动平移与 8 向缩放零冲突。
        if false && can_select && !showing_translated {
            for (index, block) in self.ocr_blocks.iter().enumerate() {
                let [x, y, width, height] = ocr_physical_px_to_world_rect(
                    block.x,
                    block.y,
                    block.width,
                    block.height,
                    self.scale_factor,
                    self.ocr_origin_world,
                );
                // 原文字形由截图提供；原生文本层只负责选字，不再单击写剪贴板。
                let target_font = height * 0.86;
                let measured = block
                    .text
                    .lines()
                    .map(|line| {
                        let run = TextRun {
                            len: line.len(),
                            font: font("Microsoft YaHei UI"),
                            color: transparent_black(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        f32::from(
                            window
                                .text_system()
                                .shape_line(line.to_owned().into(), px(target_font), &[run], None)
                                .width,
                        )
                    })
                    .fold(1.0_f32, f32::max);
                let font_size = (target_font * (width / measured).min(1.0)).max(1.0);
                root = root.child(
                    div()
                        .occlude()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(width))
                        .h(px(height))
                        .overflow_hidden()
                        .cursor(CursorStyle::IBeam)
                        .child(
                            selectable(("cap-ocr-text", index), &block.text)
                                .text_color(transparent_black())
                                .font_family("Microsoft YaHei UI")
                                .text_size(px(font_size))
                                .line_height(px(height)),
                        ),
                );
            }
        }
        if self.crop_confirmed
            && (self.translation_overlay.visible || self.ocr_busy || self.translate_requested)
        {
            let crop = self.effective_crop_logical();
            let layout = compute_capture_toolbar_layout(
                crop,
                win_w.max(320.0),
                win_h.max(240.0),
                CAPTURE_TOOLBAR_BUTTONS,
                CAPTURE_TOOLBAR_SEPARATORS,
                false,
            );
            let bar_h = 34.0_f32;
            let bar_top = match layout.placement {
                ToolbarPlacement::Below
                    if layout.top + layout.stack_height + bar_h + 12.0 <= win_h =>
                {
                    layout.top + layout.stack_height + 6.0
                }
                _ => {
                    if layout.top >= bar_h + 14.0 {
                        layout.top - bar_h - 6.0
                    } else {
                        (layout.top + layout.stack_height + 6.0)
                            .min((win_h - bar_h - 8.0).max(8.0))
                    }
                }
            };
            let hud_ghost = hud_theme::ghost_button_variant(cx);
            let hud_active = hud_theme::active_button_variant(cx);
            let mut bar = h_flex()
                .occlude()
                .absolute()
                .left(px(
                    (crop.x + crop.w / 2.0 - 110.0).clamp(8.0, (win_w - 228.0).max(8.0))
                ))
                .top(px(bar_top))
                .px_2()
                .py_1()
                .gap_1()
                .items_center()
                .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                .bg(hud_theme::surface())
                .border_1()
                .border_color(hud_theme::border())
                .text_xs()
                .text_color(hud_theme::text());
            for (index, (target, label)) in [
                (TranslationLangKind::Zh, "中"),
                (TranslationLangKind::En, "英"),
                (TranslationLangKind::Ja, "日"),
                (TranslationLangKind::Ko, "韩"),
            ]
            .into_iter()
            .enumerate()
            {
                let active = target == self.translation_target;
                bar = bar.child(
                    Button::new(("cap-target", index)).cursor_pointer()
                        .label(label)
                        .with_size(Size::XSmall)
                        .compact()
                        .w(px(24.0))
                        .h(px(24.0))
                        .p_0()
                        .rounded(crate::themes::tokens::small_radius(cx))
                        .custom(if active { hud_active } else { hud_ghost })
                        .selected(active)
                        .disabled(self.ocr_busy || self.translate_requested)
                        .tooltip(format!("临时翻译为{}，不修改默认设置", target.label()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.translation_target != target {
                                this.hide_translation();
                                this.translation_overlay.clear();
                                this.translation_items.clear();
                                this.translation_target = target;
                                this.run_inline_translate(cx);
                            } else if !this.translation_overlay.visible {
                                this.run_inline_translate(cx);
                            }
                            window.focus(&this.focus_handle, cx);
                        })),
                );
            }
            bar = bar
                .child(
                    Separator::vertical()
                        .h(px(16.0))
                        .mx(px(2.0))
                        .color(hud_theme::separator()),
                )
                .child(
                    Button::new("cap-copy-translation").cursor_pointer()
                        .label("复制全文")
                        .with_size(Size::XSmall)
                        .compact()
                        .h(px(24.0))
                        .rounded(crate::themes::tokens::small_radius(cx))
                        .custom(hud_ghost)
                        .disabled(
                            self.ocr_busy
                                || !self.translation_overlay.visible
                                || self.translation_items.is_empty(),
                        )
                        .tooltip("复制全部译文 (Ctrl+Shift+C)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.copy_all_translated(cx);
                            window.focus(&this.focus_handle, cx);
                        })),
                );
            root = root.child(bar);
        }
        if self.ocr_panel_open && self.crop_confirmed {
            let mut panel = v_flex()
                .occlude()
                .absolute()
                .right(px(18.0))
                .top(px(18.0))
                .w(px(480.0_f32.min((win_w - 36.0).max(1.0))))
                .max_h(px((win_h * 0.58).min(460.0)))
                .p_3()
                .gap_2()
                .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                .bg(hud_theme::surface())
                .border_1()
                .border_color(hud_theme::border())
                .text_color(hud_theme::text());
            panel = panel.child(
                h_flex()
                    .justify_between()
                    .child(format!(
                        "识别文字{}",
                        self.ocr_elapsed_ms
                            .map(|ms| format!(" · {ms}ms"))
                            .unwrap_or_default()
                    ))
                    .child(
                        Button::new("cap-ocr-close").cursor_pointer()
                            .label("关闭")
                            .with_size(Size::Small)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ocr_panel_open = false;
                                this.clear_text_selection = true;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            })),
                    ),
            );
            if self.ocr_pending {
                panel = panel.child(h_flex().gap_2().child(Spinner::new()).child("识别中…"));
            } else if let Some(error) = &self.ocr_error {
                panel = panel.child(
                    div()
                        .text_color(hud_theme::danger())
                        .child(format!("识别失败：{error}")),
                );
            } else if self.ocr_text.trim().is_empty() {
                panel = panel.child("未识别到文字");
            } else {
                panel = panel.child(
                    div()
                        .id("cap-ocr-panel-scroll")
                        .overflow_y_scroll()
                        .max_h(px(win_h * 0.35))
                        .child(
                            selectable("cap-ocr-full-text", &self.ocr_text)
                                .text_size(px(13.0))
                                .line_height(px(20.0)),
                        ),
                );
            }
            panel = panel.child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("cap-ocr-retry").cursor_pointer()
                            .label("重新识别")
                            .with_size(Size::Small)
                            .disabled(self.ocr_pending || self.ocr_busy || self.export_busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.retry_ocr(cx);
                                window.focus(&this.focus_handle, cx);
                            })),
                    )
                    .child(
                        Button::new("cap-ocr-copy").cursor_pointer()
                            .label("复制全文")
                            .with_size(Size::Small)
                            .disabled(self.ocr_pending || self.ocr_text.trim().is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.copy_ocr_full(false, cx))),
                    )
                    .child(
                        Button::new("cap-ocr-markdown").cursor_pointer()
                            .label("复制 Markdown")
                            .with_size(Size::Small)
                            .disabled(self.ocr_pending || self.ocr_text.trim().is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.copy_ocr_full(true, cx))),
                    ),
            );
            root = root.child(panel);
        }
        root
    }

    /// 渲染在最高层级（尺寸角标与工具栏之后）的翻译对比悬停浮窗：
    /// 自动避让悬停文本块、左上角尺寸角标与底部/顶部工具栏，且不截断鼠标事件防闪动。
    pub(super) fn render_capture_hover_card(
        &self,
        mut root: Stateful<Div>,
        size_badge: Option<RectF>,
        toolbar_rect: Option<RectF>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let showing_translated =
            self.translation_overlay.visible && !self.translation_overlay.peeking_original;
        if !(self.hover_card_visible
            && !self.ocr_select_mode
            && self.translation_overlay.has_valid_cache(self.selection_generation)
            && !TextSelection::has_selection(window, cx))
        {
            return root;
        }
        let Some(block) = self
            .hovered_translation
            .and_then(|i| self.translation_overlay.blocks.get(i))
        else {
            return root;
        };

        let size = window.viewport_size();
        let win_w = f32::from(size.width).max(320.0);
        let win_h = f32::from(size.height).max(240.0);

        let (badge_label, compare_text) = if showing_translated {
            ("原文", block.original.as_str())
        } else {
            ("译文", block.translated.as_str())
        };
        let card_w = 320.0_f32.min((win_w - 16.0).max(120.0));
        let char_count = compare_text.chars().count();
        let est_lines = ((char_count as f32 / 22.0).ceil()).clamp(1.0, 6.0);
        let card_h = (est_lines * 18.0 + 44.0).clamp(64.0, 168.0);
        let b = block.bounds_world;
        let gap = 10.0_f32;

        let overlaps = |a: RectF, o: RectF| -> bool {
            a.x < o.x + o.w && a.x + a.w > o.x && a.y < o.y + o.h && a.y + a.h > o.y
        };
        let candidates = [
            // 1. 文本块上方
            (
                b.x.clamp(8.0, (win_w - card_w - 8.0).max(8.0)),
                b.y - card_h - gap,
            ),
            // 2. 文本块下方
            (
                b.x.clamp(8.0, (win_w - card_w - 8.0).max(8.0)),
                b.y + b.h + gap,
            ),
            // 3. 文本块右侧
            (
                b.x + b.w + gap,
                b.y.clamp(8.0, (win_h - card_h - 8.0).max(8.0)),
            ),
            // 4. 文本块左侧
            (
                b.x - card_w - gap,
                b.y.clamp(8.0, (win_h - card_h - 8.0).max(8.0)),
            ),
        ];

        let mut best = (
            b.x.clamp(8.0, (win_w - card_w - 8.0).max(8.0)),
            (b.y - card_h - gap).clamp(8.0, (win_h - card_h - 8.0).max(8.0)),
        );
        let mut best_penalty = i32::MAX;
        for (cx_pos, cy_pos) in candidates {
            let clamped_x = cx_pos.clamp(8.0, (win_w - card_w - 8.0).max(8.0));
            let clamped_y = cy_pos.clamp(8.0, (win_h - card_h - 8.0).max(8.0));
            let cand = RectF {
                x: clamped_x,
                y: clamped_y,
                w: card_w,
                h: card_h,
            };
            let mut penalty = 0_i32;
            if cx_pos < 8.0 || cx_pos + card_w > win_w - 8.0 || cy_pos < 8.0 || cy_pos + card_h > win_h - 8.0 {
                penalty += 2;
            }
            if overlaps(cand, b) {
                penalty += 100;
            }
            if size_badge.is_some_and(|sb| overlaps(cand, sb)) {
                penalty += 20;
            }
            if toolbar_rect.is_some_and(|tb| overlaps(cand, tb)) {
                penalty += 20;
            }
            if penalty < best_penalty {
                best_penalty = penalty;
                best = (clamped_x, clamped_y);
            }
        }

        root = root.child(
            v_flex()
                .absolute()
                .left(px(best.0))
                .top(px(best.1))
                .w(px(card_w))
                .max_h(px(168.0))
                .overflow_hidden()
                .px_3()
                .py_2()
                .gap_1()
                .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
                .bg(hud_theme::surface())
                .border_1()
                .border_color(hud_theme::border())
                .shadow_lg()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_semibold()
                        .text_color(hud_theme::secondary_text())
                        .child(badge_label),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(hud_theme::text())
                        .child(compare_text.to_string()),
                ),
        );
        root
    }
}

fn ocr_markdown(blocks: &[OcrRecognizedBlock], fallback: &str) -> String {
    let mut sorted: Vec<_> = blocks
        .iter()
        .filter(|b| !b.text.trim().is_empty())
        .collect();
    sorted.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut lines: Vec<Vec<&OcrRecognizedBlock>> = Vec::new();
    for b in sorted {
        if let Some(row) = lines
            .last_mut()
            .filter(|r| (r[0].y - b.y).abs() <= r[0].height.max(b.height) * 0.55)
        {
            row.push(b);
        } else {
            lines.push(vec![b]);
        }
    }
    for row in &mut lines {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    if lines.is_empty() {
        return fallback.trim().into();
    }
    let median = crate::capture_translate_layout::compute_median_line_height(
        &blocks.iter().map(|b| b.height).collect::<Vec<_>>(),
    );
    let mut output = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let row = &lines[i];
        if row.len() >= 2 && i + 1 < lines.len() && lines[i + 1].len() == row.len() {
            let columns = row.len();
            let table_row = |row: &[&OcrRecognizedBlock]| {
                format!(
                    "| {} |",
                    row.iter()
                        .map(|b| b.text.trim().replace('|', "\\|"))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            };
            output.push(table_row(row));
            output.push(format!("| {} |", vec!["---"; columns].join(" | ")));
            i += 1;
            while i < lines.len() && lines[i].len() == columns {
                output.push(table_row(&lines[i]));
                i += 1;
            }
            continue;
        }
        let text = row
            .iter()
            .map(|b| b.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        if is_code_line(&text) {
            output.push("```".into());
            while i < lines.len() {
                let code = lines[i]
                    .iter()
                    .map(|b| b.text.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !is_code_line(&code) {
                    break;
                }
                output.push(code);
                i += 1;
            }
            output.push("```".into());
            continue;
        }
        if row.len() == 1 && row[0].height >= median * 1.45 && text.chars().count() <= 80 {
            output.push(format!(
                "{} {text}",
                if row[0].height >= median * 1.8 {
                    "#"
                } else {
                    "##"
                }
            ));
        } else if text.starts_with(['•', '·', '▪', '◦']) {
            output.push(format!(
                "- {}",
                text.trim_start_matches(['•', '·', '▪', '◦']).trim_start()
            ));
        } else {
            output.push(text);
        }
        i += 1;
    }
    output.join("\n")
}

fn is_code_line(text: &str) -> bool {
    [
        "const ",
        "let ",
        "var ",
        "fn ",
        "pub fn ",
        "function ",
        "import ",
        "export ",
        "class ",
        "def ",
        "SELECT ",
        "INSERT ",
        "CREATE ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
        || text.ends_with([';', '{', '}'])
        || text.contains("=>")
        || text.contains("::")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copying_selected_text_precedes_all_translation_and_hover_precedes_ocr() {
        let mut state = TextKeyContext {
            has_selection: true,
            hovered: true,
            visible: true,
            has_blocks: true,
        };
        assert_eq!(
            text_key_action("c", true, true, state),
            TextKeyAction::Selected
        );
        state.has_selection = false;
        assert_eq!(text_key_action("c", true, true, state), TextKeyAction::All);
        assert_eq!(
            text_key_action("c", false, true, state),
            TextKeyAction::Hovered
        );
        state.hovered = false;
        assert_eq!(text_key_action("c", false, true, state), TextKeyAction::Ocr);
        assert_eq!(
            text_key_action("space", false, false, state),
            TextKeyAction::Peek
        );
        state.visible = false;
        assert_eq!(
            text_key_action("space", false, false, state),
            TextKeyAction::None
        );
    }
    #[test]
    fn recognized_markup_stays_plain_text() {
        assert_eq!(
            html_text("<img src=x> &\n你好"),
            "&lt;img src=x&gt; &amp;<br>你好"
        );
    }
    #[test]
    fn markdown_empty_blocks_preserve_recognized_text() {
        assert_eq!(ocr_markdown(&[], "  原文\n第二行  "), "原文\n第二行");
    }
}
