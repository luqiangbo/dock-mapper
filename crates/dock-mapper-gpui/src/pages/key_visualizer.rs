use crate::theme_tokens::{clean_setting_row, keycap, pill_tag, section_card, ResolvedPalette};
use dock_mapper_core::{config::KeyVisualizerConfig, AppContext as CoreContext};
use dock_mapper_native_win::key_hud::publish_key_visualizer_config;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::Button,
    slider::{Slider, SliderState},
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

pub struct KeyVisualizerControls {
    pub font_size_slider: Entity<SliderState>,
    pub scale_slider: Entity<SliderState>,
    pub opacity_slider: Entity<SliderState>,
}

impl KeyVisualizerControls {
    pub fn new(cfg: &KeyVisualizerConfig, cx: &mut App) -> Self {
        let font_size_slider = cx.new(|_| {
            SliderState::new()
                .min(16.0)
                .max(48.0)
                .step(1.0)
                .default_value(f32::from(cfg.font_size.clamp(16, 48)))
        });
        let scale_slider = cx.new(|_| {
            SliderState::new()
                .min(75.0)
                .max(200.0)
                .step(5.0)
                .default_value(f32::from(cfg.scale_percent.clamp(75, 200)))
        });
        let opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(20.0)
                .max(100.0)
                .step(5.0)
                .default_value(f32::from(cfg.text_opacity.clamp(20, 100)))
        });
        Self {
            font_size_slider,
            scale_slider,
            opacity_slider,
        }
    }
}

pub fn render_key_visualizer(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    controls: &KeyVisualizerControls,
    _cx: &App,
    on_mutated: impl Fn(&mut App) + Clone + 'static,
) -> impl IntoElement {
    let cfg = ctx
        .state
        .config
        .lock()
        .map(|c| c.key_visualizer_config.clone())
        .unwrap_or_default();

    let save_cfg = {
        let ctx = ctx.clone();
        let on_mutated = on_mutated.clone();
        move |next: KeyVisualizerConfig, cx: &mut App| {
            if let Ok(mut guard) = ctx.state.config.lock() {
                guard.key_visualizer_config = next.clone();
            }
            let _ = ctx.state.persist_config();
            publish_key_visualizer_config(&ctx.events, next);
            on_mutated(cx);
        }
    };

    let make_toggle = |id: &'static str,
                       _ic: IconName,
                       title: &'static str,
                       desc: &'static str,
                       checked: bool,
                       updater: fn(&mut KeyVisualizerConfig, bool)| {
        let cfg_c = cfg.clone();
        let save_c = save_cfg.clone();
        clean_setting_row(
            p,
            title,
            desc,
            Switch::new(id).checked(checked).on_click(move |val, _, cx| {
                let mut next = cfg_c.clone();
                updater(&mut next, *val);
                save_c(next, cx);
            }),
            true,
        )
    };

    let make_slider_row = |_ic: IconName,
                           title: &'static str,
                           desc: &'static str,
                           val_label: String,
                           slider: &Entity<SliderState>| {
        clean_setting_row(
            p,
            title,
            desc,
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(div().w(px(190.0)).child(Slider::new(slider)))
                .child(
                    div()
                        .w(px(58.0))
                        .px_2()
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(p.control_bg)
                        .border_1()
                        .border_color(p.border)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.primary)
                        .text_center()
                        .child(val_label),
                ),
            true,
        )
    };

    let mut status_bg = if cfg.enabled { p.success } else { p.text_secondary };
    status_bg.a = 0.14;
    let status_fg = if cfg.enabled { p.success } else { p.text_secondary };
    let preview_alpha = (f32::from(cfg.text_opacity).clamp(20.0, 100.0)) / 100.0;

    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_2()
        .child(section_card(
            p,
            IconName::Captions,
            "屏幕按键与鼠标演示 HUD",
            Some(
                pill_tag(
                    if cfg.enabled { "运行中" } else { "已关闭" },
                    Some(IconName::Activity),
                    status_fg,
                    status_bg,
                )
                .into_any_element(),
            ),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(make_toggle(
                    "kv-enabled",
                    IconName::Power,
                    "启用屏幕按键展示",
                    "关闭时零钩子、零窗口、零内存占用；开启后以原生 Direct2D 点击穿透分层窗显示",
                    cfg.enabled,
                    |c, v| c.enabled = v,
                ))
                .child(
                    // Live HUD preview bar inside page
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_3()
                        .rounded(px(8.0))
                        .bg(p.control_bg)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("HUD 样式预览"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .opacity(preview_alpha)
                                .when(cfg.lock_keys, |d| {
                                    d.child(
                                        div()
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .bg(p.warning)
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(0x18181b))
                                            .child("CAPS"),
                                    )
                                })
                                .child(keycap("Ctrl + Shift + A", p))
                                .when(cfg.clicks, |d| d.child(keycap("左键", p))),
                        ),
                ),
        ))
        .child(section_card(
            p,
            IconName::SlidersHorizontal,
            "显示内容与鼠标特效",
            None,
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(make_toggle(
                    "kv-combo",
                    IconName::Zap,
                    "组合快捷键",
                    "显示如 Ctrl + Shift + S 等组合快捷键",
                    cfg.show_combinations,
                    |c, v| c.show_combinations = v,
                ))
                .child(make_toggle(
                    "kv-mod",
                    IconName::Keyboard,
                    "修饰键",
                    "单独按下 Ctrl、Shift、Alt、Win 时也展示",
                    cfg.show_modifiers,
                    |c, v| c.show_modifiers = v,
                ))
                .child(make_toggle(
                    "kv-char",
                    IconName::Type,
                    "字符键",
                    "显示字母、数字与空格键输入",
                    cfg.show_characters,
                    |c, v| c.show_characters = v,
                ))
                .child(make_toggle(
                    "kv-other",
                    IconName::Terminal,
                    "其他功能键",
                    "显示 Enter、Tab、Esc、方向键与 F1–F12 功能键",
                    cfg.show_other,
                    |c, v| c.show_other = v,
                ))
                .child(make_toggle(
                    "kv-clicks",
                    IconName::MousePointerClick,
                    "鼠标点击波纹",
                    "以天蓝（左键）、琥珀（右键）、紫色（中键）展示扩散点击波纹",
                    cfg.clicks,
                    |c, v| c.clicks = v,
                ))
                .child(make_toggle(
                    "kv-highlight",
                    IconName::Sparkles,
                    "鼠标高亮光圈",
                    "演示录屏时为指针添加实时跟随柔和光圈",
                    cfg.highlight,
                    |c, v| c.highlight = v,
                ))
                .child(make_toggle(
                    "kv-lock",
                    IconName::Lock,
                    "锁定键状态芯片",
                    "高亮展示 CapsLock / NumLock / ScrollLock 开启状态",
                    cfg.lock_keys,
                    |c, v| c.lock_keys = v,
                )),
        ))
        .child(section_card(
            p,
            IconName::Palette,
            "尺寸与透明度",
            Some({
                let cfg_rst = cfg.clone();
                let save_rst = save_cfg.clone();
                let s_font = controls.font_size_slider.clone();
                let s_scale = controls.scale_slider.clone();
                let s_op = controls.opacity_slider.clone();
                Button::new("kv-reset-sliders")
                    .tooltip("恢复默认字号、缩放与透明度")
                    .label("恢复默认")
                    .on_click(move |_, w, cx| {
                        let def = KeyVisualizerConfig::default();
                        let mut next = cfg_rst.clone();
                        next.font_size = def.font_size;
                        next.scale_percent = def.scale_percent;
                        next.text_opacity = def.text_opacity;
                        s_font.update(cx, |s, cx| s.set_value(f32::from(def.font_size), w, cx));
                        s_scale.update(cx, |s, cx| s.set_value(f32::from(def.scale_percent), w, cx));
                        s_op.update(cx, |s, cx| s.set_value(f32::from(def.text_opacity), w, cx));
                        save_rst(next, cx);
                    })
                    .into_any_element()
            }),
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(make_slider_row(
                    IconName::Type,
                    "文字字号",
                    "平滑拖动调整按键胶囊文字大小（16–48 px）",
                    format!("{} px", cfg.font_size),
                    &controls.font_size_slider,
                ))
                .child(make_slider_row(
                    IconName::Maximize2,
                    "HUD 整体缩放",
                    "按比例缩放胶囊边距与图标尺寸（75%–200%）",
                    format!("{}%", cfg.scale_percent),
                    &controls.scale_slider,
                ))
                .child(make_slider_row(
                    IconName::Eye,
                    "胶囊不透明度",
                    "调整屏幕按键浮层背景与文字透明度（20%–100%）",
                    format!("{}%", cfg.text_opacity),
                    &controls.opacity_slider,
                )),
        ))
}
