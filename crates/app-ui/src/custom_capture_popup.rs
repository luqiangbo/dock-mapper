//! 自定义截图与延时截图浮窗（`Alt+1`，Class ③ 轻量工具浮窗）及倒计时 HUD（S12）。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, Size, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement, Render, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use storage::capture_presets::{
    CAPTURE_DELAY_OPTIONS_MS, CapturePreset, CustomCaptureParams, SavedCropRegion,
    default_capture_presets, normalize_capture_presets,
};

pub const CUSTOM_CAPTURE_POPUP_WIDTH: f32 = 460.0;
pub const CUSTOM_CAPTURE_POPUP_HEIGHT: f32 = 520.0;
pub const COUNTDOWN_HUD_WIDTH: f32 = 220.0;
pub const COUNTDOWN_HUD_HEIGHT: f32 = 56.0;

pub struct CustomCapturePopup {
    services: AppServices,
    reset_epoch: u64,
    presets: Vec<CapturePreset>,
    selected_preset_id: Option<String>,
    managing_presets: bool,
    naming_preset: bool,
    starting: bool,
    input_error: Option<&'static str>,
    last_crop: Option<SavedCropRegion>,

    use_fixed_size: bool,
    width_input: Entity<InputState>,
    height_input: Entity<InputState>,
    lock_aspect: bool,
    aspect_ratio: f64,
    syncing_size: bool,

    use_fixed_pos: bool,
    x_input: Entity<InputState>,
    y_input: Entity<InputState>,

    delay_ms: u32,
    preset_title_input: Entity<InputState>,
    notice: Option<String>,

    focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl CustomCapturePopup {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cfg = services.settings.load_settings();
        let mut presets = cfg.capture_presets;
        normalize_capture_presets(&mut presets);
        let last_crop = cfg.crop_region_history.first().copied();

        let (init_w, init_h, init_x, init_y) = if let Some(last) = last_crop {
            (last.width.max(16), last.height.max(16), last.x, last.y)
        } else {
            (1080, 1080, 120, 80)
        };

        let width_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("宽")
                .default_value(init_w.to_string())
        });
        let height_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("高")
                .default_value(init_h.to_string())
        });
        let x_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("X")
                .default_value(init_x.to_string())
        });
        let y_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Y")
                .default_value(init_y.to_string())
        });
        let preset_title_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入预设名称，如「文章封面」")
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &width_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if this.syncing_size || !matches!(ev, InputEvent::Change) {
                    return;
                }
                if this.lock_aspect && this.aspect_ratio > 0.01 {
                    if let Ok(w) = state.read(cx).value().trim().parse::<u32>() {
                        if w >= 16 {
                            let h = ((w as f64 / this.aspect_ratio).round() as u32).clamp(16, 16384);
                            this.syncing_size = true;
                            this.height_input
                                .update(cx, |i, cx| i.set_value(h.to_string(), window, cx));
                            this.syncing_size = false;
                        }
                    }
                }
                cx.notify();
            },
        ));
        subs.push(cx.subscribe_in(
            &height_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if this.syncing_size || !matches!(ev, InputEvent::Change) {
                    return;
                }
                if this.lock_aspect && this.aspect_ratio > 0.01 {
                    if let Ok(h) = state.read(cx).value().trim().parse::<u32>() {
                        if h >= 16 {
                            let w = ((h as f64 * this.aspect_ratio).round() as u32).clamp(16, 16384);
                            this.syncing_size = true;
                            this.width_input
                                .update(cx, |i, cx| i.set_value(w.to_string(), window, cx));
                            this.syncing_size = false;
                        }
                    }
                }
                cx.notify();
            },
        ));

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        Self {
            services,
            reset_epoch: cfg.reset_epoch,
            presets,
            selected_preset_id: None,
            managing_presets: false,
            naming_preset: false,
            starting: false,
            input_error: None,
            last_crop,
            use_fixed_size: true,
            width_input,
            height_input,
            lock_aspect: false,
            aspect_ratio: (init_w as f64 / init_h.max(1) as f64).max(0.05),
            syncing_size: false,
            use_fixed_pos: false,
            x_input,
            y_input,
            delay_ms: 0,
            preset_title_input,
            notice: None,
            focus_handle,
            _subs: subs,
        }
    }

    fn parsed_size(&self, cx: &Context<Self>) -> (u32, u32) {
        let w = self
            .width_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(1080)
            .clamp(16, 16384);
        let h = self
            .height_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(1080)
            .clamp(16, 16384);
        (w, h)
    }

    fn parsed_pos(&self, cx: &Context<Self>) -> (i32, i32) {
        let x = self
            .x_input
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        let y = self
            .y_input
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .unwrap_or(0);
        (x, y)
    }

    fn apply_preset(&mut self, preset: &CapturePreset, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_preset_id = Some(preset.id.clone());
        self.use_fixed_size = preset.use_fixed_size;
        self.use_fixed_pos = preset.use_fixed_pos;
        self.lock_aspect = preset.lock_aspect;
        self.aspect_ratio = (preset.width.max(16) as f64 / preset.height.max(16) as f64).max(0.05);
        self.delay_ms = preset.delay_ms;
        self.syncing_size = true;
        self.width_input
            .update(cx, |i, cx| i.set_value(preset.width.to_string(), window, cx));
        self.height_input
            .update(cx, |i, cx| i.set_value(preset.height.to_string(), window, cx));
        self.x_input
            .update(cx, |i, cx| i.set_value(preset.x.to_string(), window, cx));
        self.y_input
            .update(cx, |i, cx| i.set_value(preset.y.to_string(), window, cx));
        self.syncing_size = false;
        self.notice = Some(format!("已载入预设「{}」", preset.title));
        cx.notify();
    }

    fn apply_last_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.last_crop else {
            self.notice = Some("暂无上次截图区域记录".into());
            cx.notify();
            return;
        };
        self.selected_preset_id = None;
        self.use_fixed_size = true;
        self.use_fixed_pos = true;
        self.aspect_ratio = (last.width.max(16) as f64 / last.height.max(16) as f64).max(0.05);
        self.syncing_size = true;
        self.width_input
            .update(cx, |i, cx| i.set_value(last.width.to_string(), window, cx));
        self.height_input
            .update(cx, |i, cx| i.set_value(last.height.to_string(), window, cx));
        self.x_input
            .update(cx, |i, cx| i.set_value(last.x.to_string(), window, cx));
        self.y_input
            .update(cx, |i, cx| i.set_value(last.y.to_string(), window, cx));
        self.syncing_size = false;
        self.notice = Some(format!(
            "已载入上次区域：{}×{} ({}, {})",
            last.width, last.height, last.x, last.y
        ));
        cx.notify();
    }

    fn swap_width_height(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.parsed_size(cx);
        self.aspect_ratio = (h as f64 / w.max(1) as f64).max(0.05);
        self.syncing_size = true;
        self.width_input
            .update(cx, |i, cx| i.set_value(h.to_string(), window, cx));
        self.height_input
            .update(cx, |i, cx| i.set_value(w.to_string(), window, cx));
        self.syncing_size = false;
        cx.notify();
    }

    fn persist_presets(&self, cx: &mut Context<Self>) {
        let settings = self.services.settings.clone();
        let epoch = self.reset_epoch;
        let presets = self.presets.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(err) =
                    settings.patch_capture(epoch, crate::services::CapturePatch::Presets(presets))
                {
                    tracing::warn!("保存截图预设失败：{err}");
                }
            })
            .detach();
    }

    fn save_current_as_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.validate_region(cx) {
            return;
        }
        if !self.use_fixed_size && !self.use_fixed_pos {
            self.notice = Some("保存预设至少需要启用固定尺寸或固定位置之一".into());
            cx.notify();
            return;
        }
        let title = self
            .preset_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if title.is_empty() {
            self.notice = Some("请先输入预设名称".into());
            cx.notify();
            return;
        }
        let (w, h) = self.parsed_size(cx);
        let (x, y) = self.parsed_pos(cx);
        let id = format!(
            "preset-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.presets.push(CapturePreset {
            id: id.clone(),
            title: title.clone(),
            description: format!("{w} × {h}"),
            use_fixed_size: self.use_fixed_size,
            width: w,
            height: h,
            lock_aspect: self.lock_aspect,
            use_fixed_pos: self.use_fixed_pos,
            x,
            y,
            delay_ms: self.delay_ms,
            builtin: false,
        });
        self.selected_preset_id = Some(id);
        self.naming_preset = false;
        self.preset_title_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.persist_presets(cx);
        self.notice = Some(format!("已保存预设「{title}」"));
        cx.notify();
    }

    fn validate_region(&mut self, cx: &mut Context<Self>) -> bool {
        self.input_error = region_error(
            self.use_fixed_size.then(|| [self.width_input.read(cx).value(), self.height_input.read(cx).value()]),
            self.use_fixed_pos.then(|| [self.x_input.read(cx).value(), self.y_input.read(cx).value()]),
        );
        cx.notify();
        self.input_error.is_none()
    }

    fn start_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting || !self.validate_region(cx) {
            return;
        }
        self.starting = true;
        let (w, h) = self.parsed_size(cx);
        let (x, y) = self.parsed_pos(cx);
        let params = CustomCaptureParams {
            use_fixed_size: self.use_fixed_size,
            width: w,
            height: h,
            lock_aspect: self.lock_aspect,
            use_fixed_pos: self.use_fixed_pos,
            x,
            y,
        };
        let delay_ms = self.delay_ms;
        self.services
            .router
            .trigger_custom_capture(params, delay_ms);
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            window.remove_window();
        } else if event.keystroke.key == "enter" && event.keystroke.modifiers.control {
            cx.stop_propagation();
            self.start_capture(window, cx);
        }
    }
}

impl Render for CustomCapturePopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;

        let mut preset_pills = h_flex().w_full().flex_wrap().gap_1p5();
        preset_pills = preset_pills.child(
            Button::new("cc-preset-last")
                .with_size(Size::Small)
                .disabled(self.last_crop.is_none())
                .label("上次区域")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.apply_last_crop(window, cx);
                })),
        );
        for (idx, preset) in self.presets.iter().cloned().enumerate() {
            let active = self.selected_preset_id.as_deref() == Some(preset.id.as_str());
            let short_title: String = preset.title.chars().take(10).collect();
            let label = if short_title.len() < preset.title.len() {
                format!("{short_title}…")
            } else {
                short_title
            };
            let preset_for_apply = preset.clone();
            let preset_for_dup = preset.clone();
            let id_for_del = preset.id.clone();
            let is_builtin = preset.builtin;
            let mut item = h_flex().items_center().gap_0p5().child(
                Button::new(("cc-preset", idx)).cursor_pointer()
                    .with_size(Size::Small)
                    .tooltip(format!("{} · {} × {}", preset.title, preset.width, preset.height))
                    .selected(active)
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_preset(&preset_for_apply, window, cx);
                    })),
            );
            if self.managing_presets {
                item = item.child(
                    Button::new(("cc-preset-dup", idx)).cursor_pointer()
                        .with_size(Size::XSmall)
                        .ghost()
                        .icon(icon(ActionIcon::Copy))
                        .tooltip("复制此预设")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut copy = preset_for_dup.clone();
                            copy.id = format!(
                                "preset-dup-{}",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0)
                            );
                            copy.title = format!("{} 副本", copy.title);
                            copy.builtin = false;
                            this.selected_preset_id = Some(copy.id.clone());
                            this.presets.push(copy);
                            this.persist_presets(cx);
                            this.notice = Some("已复制预设".into());
                            cx.notify();
                        })),
                );
                if !is_builtin {
                    item = item.child(
                        Button::new(("cc-preset-del", idx)).cursor_pointer()
                            .with_size(Size::XSmall)
                            .ghost()
                            .icon(icon(ActionIcon::Clear))
                            .tooltip("删除此预设")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.presets.retain(|p| p.id != id_for_del);
                                this.selected_preset_id = None;
                                this.persist_presets(cx);
                                this.notice = Some("已删除预设".into());
                                cx.notify();
                            })),
                    );
                }
            }
            preset_pills = preset_pills.child(item);
        }

        let delay_pills = v_flex().gap_1p5().children(
            CAPTURE_DELAY_OPTIONS_MS.chunks(4).map(|row| {
                h_flex().w_full().gap_1p5().children(row.iter().map(|&(ms, label)| {
                    Button::new(("cc-delay", ms as usize))
                        .flex_1()
                        .with_size(Size::Small)
                        .selected(self.delay_ms == ms)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.delay_ms = ms;
                            cx.notify();
                        }))
                }))
            }),
        );

        v_flex()
            .id("custom-capture-popup")
            .size_full()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius_lg)
            .p_4()
            .gap_3()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ActionIcon::Capture))
                            .child(div().text_base().font_semibold().child("自定义与延时截图")),
                    )
                    .child(
                        Button::new("cc-close").cursor_pointer()
                            .with_size(Size::XSmall)
                            .ghost()
                            .icon(icon(ActionIcon::Close))
                            .tooltip("关闭 (Esc)")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(Separator::horizontal())
            .child(
                div()
                    .id("cc-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_3()
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_medium()
                                                    .child("截图预设"),
                                            )
                                            .child(Button::new("cc-manage").ghost().with_size(Size::Small)
                                                .label(if self.managing_presets { "完成" } else { "管理" })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.managing_presets = !this.managing_presets;
                                                    cx.notify();
                                                })))
                                            .when(self.managing_presets, |row| row.child(
                                                Button::new("cc-restore-presets").cursor_pointer()
                                                    .with_size(Size::XSmall)
                                                    .label("恢复默认预设")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.presets = default_capture_presets();
                                                        this.selected_preset_id = None;
                                                        this.persist_presets(cx);
                                                        this.notice =
                                                            Some("已恢复默认预设列表".into());
                                                        cx.notify();
                                                    })),
                                            )),
                                    )
                                    .child(preset_pills),
                            )
                            .child(Separator::horizontal())
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        Switch::new("cc-fixed-size").cursor_pointer()
                                            .with_size(Size::Small)
                                            .checked(self.use_fixed_size)
                                            .label("固定尺寸（物理像素）")
                                            .on_change(cx.listener(|this, v, _, cx| {
                                                this.use_fixed_size = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .when(!self.use_fixed_size, |e| e.opacity(0.5))
                                            .child(
                                                div()
                                                    .w(px(110.0))
                                                    .child(
                                                        Input::new(&self.width_input)
                                                            .with_size(Size::Small)
                                                            .disabled(!self.use_fixed_size),
                                                    ),
                                            )
                                            .child(div().text_sm().text_color(muted).child("×"))
                                            .child(
                                                div()
                                                    .w(px(110.0))
                                                    .child(
                                                        Input::new(&self.height_input)
                                                            .with_size(Size::Small)
                                                            .disabled(!self.use_fixed_size),
                                                    ),
                                            )
                                            .child(
                                                Button::new("cc-lock-aspect").cursor_pointer()
                                                    .with_size(Size::Small)
                                                    .disabled(!self.use_fixed_size)
                                                    .selected(self.lock_aspect)
                                                    .when(self.lock_aspect, |b| b.primary())
                                                    .icon(icon(if self.lock_aspect {
                                                        ActionIcon::Link
                                                    } else {
                                                        ActionIcon::Unlink
                                                    }))
                                                    .tooltip("锁定纵横比")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.lock_aspect = !this.lock_aspect;
                                                        if this.lock_aspect {
                                                            let (w, h) = this.parsed_size(cx);
                                                            this.aspect_ratio =
                                                                (w as f64 / h.max(1) as f64)
                                                                    .max(0.05);
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("cc-swap-wh").cursor_pointer()
                                                    .with_size(Size::Small)
                                                    .disabled(!self.use_fixed_size)
                                                    .icon(icon(ActionIcon::Swap))
                                                    .tooltip("交换宽高（横竖版切换）")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.swap_width_height(window, cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        Switch::new("cc-fixed-pos").cursor_pointer()
                                            .with_size(Size::Small)
                                            .checked(self.use_fixed_pos)
                                            .label("固定左上角位置")
                                            .on_change(cx.listener(|this, v, _, cx| {
                                                this.use_fixed_pos = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .when(!self.use_fixed_pos, |e| e.opacity(0.5))
                                            .child(div().text_xs().text_color(muted).child("X"))
                                            .child(
                                                div()
                                                    .w(px(110.0))
                                                    .child(
                                                        Input::new(&self.x_input)
                                                            .with_size(Size::Small)
                                                            .disabled(!self.use_fixed_pos),
                                                    ),
                                            )
                                            .child(div().text_xs().text_color(muted).child("Y"))
                                            .child(
                                                div()
                                                    .w(px(110.0))
                                                    .child(
                                                        Input::new(&self.y_input)
                                                            .with_size(Size::Small)
                                                            .disabled(!self.use_fixed_pos),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(div().text_sm().font_medium().child("截图延迟"))
                                    .child(delay_pills),
                            )
                            .child(Separator::horizontal())
                            .child(h_flex().gap_2().items_center()
                                .when(self.naming_preset, |row| row
                                    .child(div().flex_1().min_w_0().child(
                                        Input::new(&self.preset_title_input).with_size(Size::Small),
                                    ))
                                    .child(Button::new("cc-stop-naming").ghost().with_size(Size::Small)
                                        .label("取消")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.naming_preset = false;
                                            cx.notify();
                                        }))))
                                .child(Button::new("cc-save-preset").with_size(Size::Small)
                                    .label(if self.naming_preset { "保存" } else { "存为预设" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.naming_preset {
                                            this.save_current_as_preset(window, cx);
                                        } else {
                                            this.naming_preset = true;
                                            cx.notify();
                                        }
                                    }))))
                            .when_some(self.notice.clone(), |el, msg| {
                                el.child(div().text_xs().text_color(muted).child(msg))
                            }),
                    ),
            )
            .child(Separator::horizontal())
            .child(
                h_flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .when_some(self.input_error, |row, error| {
                        row.child(div().flex_1().text_xs().text_color(cx.theme().danger).child(error))
                    })
                    .child(
                        Button::new("cc-cancel-btn").cursor_pointer()
                            .with_size(Size::Medium)
                            .ghost()
                            .label("取消")
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .child(
                        Button::new("cc-start-btn").cursor_pointer()
                            .with_size(Size::Medium)
                            .primary()
                            .label(capture_label(self.delay_ms))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_capture(window, cx);
                            })),
                    ),
            )
    }
}

fn region_error(
    size: Option<[gpui_kit::gpui::SharedString; 2]>,
    position: Option<[gpui_kit::gpui::SharedString; 2]>,
) -> Option<&'static str> {
    if size.is_some_and(|pair| pair.iter().any(|s| {
        !s.trim().parse::<u32>().is_ok_and(|n| (16..=16384).contains(&n))
    })) {
        return Some("宽高须为 16–16384 的整数");
    }
    if position.is_some_and(|pair| pair.iter().any(|s| s.trim().parse::<i32>().is_err())) {
        return Some("X、Y 须为整数，可为负数");
    }
    None
}

#[test]
fn capture_validates_only_enabled_fields() {
    assert_eq!(region_error(None, None), None);
    assert_eq!(region_error(Some(["16".into(), "16384".into()]), Some(["-1920".into(), "0".into()])), None);
    assert!(region_error(Some(["15".into(), "600".into()]), None).is_some());
    assert!(region_error(None, Some(["".into(), "0".into()])).is_some());
}

fn capture_label(ms: u32) -> String {
    if ms == 0 {
        "开始截图".to_owned()
    } else {
        format!("{} 秒后截图", f64::from(ms) / 1000.)
    }
}

#[test]
fn capture_delay_labels() {
    assert_eq!(CAPTURE_DELAY_OPTIONS_MS.len(), 8);
    for &(ms, label) in CAPTURE_DELAY_OPTIONS_MS {
        let expected = if ms == 0 { "开始截图".to_owned() } else { format!("{label}后截图") };
        assert_eq!(capture_label(ms), expected);
    }
}

/// 延时截图倒计时紧凑浮窗（Class ③ 轻量工具浮窗，S12）。
pub struct CountdownHudPopup {
    total_ms: u32,
    remaining_ms: u32,
    cancelled: Arc<AtomicBool>,
    focus_handle: FocusHandle,
}

impl CountdownHudPopup {
    pub fn new(
        total_delay_ms: u32,
        cancelled: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        // 只设置窗口内的键盘目标，保持倒计时窗不抢占其他应用的前台焦点。
        window.focus(&focus_handle, cx);
        let cancel_bg = cancelled.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut rem = total_delay_ms;
            let step = 100u32;
            while rem > 0 {
                if cancel_bg.load(Ordering::Acquire) {
                    let _ = this.update_in(cx, |_, window, _| window.remove_window());
                    return;
                }
                let sleep_ms = rem.min(step);
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms as u64))
                    .await;
                rem = rem.saturating_sub(sleep_ms);
                let alive = this.update_in(cx, |view, window, cx| {
                    view.remaining_ms = rem;
                    if rem == 0 {
                        window.remove_window();
                    } else {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();

        Self {
            total_ms: total_delay_ms.max(1),
            remaining_ms: total_delay_ms,
            cancelled,
            focus_handle,
        }
    }
}

impl Render for CountdownHudPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let secs = (self.remaining_ms as f32 / 1000.0).max(0.0);
        let display = if secs >= 1.0 {
            format!("{:.0}s", secs.ceil())
        } else {
            format!("{secs:.1}s")
        };
        let cancel = self.cancelled.clone();

        h_flex()
            .id("countdown-hud-root")
            .size_full()
            .px_3()
            .gap_3()
            .items_center()
            .justify_between()
            .rounded(cx.theme().radius_lg)
            .bg(hud_theme::surface())
            .border_1()
            .border_color(hud_theme::border())
            .text_color(rgb(0xF8FAFC))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, _| {
                if ev.keystroke.key == "escape" {
                    this.cancelled.store(true, Ordering::Release);
                    window.remove_window();
                }
            }))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        gpui_kit::component::progress::ProgressCircle::new("capture-countdown")
                            .with_size(Size::Large)
                            .value(self.remaining_ms as f32 / self.total_ms as f32 * 100.)
                            .color(hud_theme::accent())
                            .accessibility_label(format!("距离截图 {display}")),
                    )
                    .child(div().font_family("Consolas").text_sm().font_bold().child(display))
                    .child(div().text_xs().child("后截图")),
            )
            .child(
                Button::new("countdown-cancel").cursor_pointer()
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(hud_theme::ghost_button_variant(cx))
                    .label("取消")
                    .on_click(move |_, window, _| {
                        cancel.store(true, Ordering::Release);
                        window.remove_window();
                    }),
            )
    }
}
