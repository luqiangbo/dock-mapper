//! DockMapper v1→v2 Design System: 3-Layer Tonal Depth, 11 Curated Theme Presets,
//! Lucide SVG Icon Helpers, and Cohesive Studio UI Primitives.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::ButtonVariant,
    notification::Notification,
    theme::{Theme, ThemeMode},
    tooltip::Tooltip,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

#[derive(Clone, Copy, Debug)]
pub struct ThemePresetDef {
    pub id: &'static str,
    pub name: &'static str,
    pub english_name: &'static str,
    pub description: &'static str,
    pub is_dark: bool,
    pub bg: u32,
    pub sider: u32,
    pub surface: u32,
    pub border: u32,
    pub primary: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub chart_secondary: u32,
    pub chart_warm: u32,
}

pub const THEME_PRESETS: &[ThemePresetDef] = &[
    // 5 Curated Light Themes (exact v1 tokens from themes.css & themePalette.ts)
    ThemePresetDef {
        id: "crisp-daylight",
        name: "极简专业",
        english_name: "Crisp Daylight",
        description: "冷雾蓝灰画布、雾蓝侧栏与纯白卡片",
        is_dark: false,
        bg: 0xe6edf5,
        sider: 0xd8e3f0,
        surface: 0xffffff,
        border: 0xc2d0e0,
        primary: 0x2563eb,
        text: 0x0f172a,
        text_secondary: 0x42526b,
        chart_secondary: 0x0f766e,
        chart_warm: 0xb45309,
    },
    ThemePresetDef {
        id: "warm-paper",
        name: "暖调纸感",
        english_name: "Warm Paper",
        description: "羊皮宣纸底色、暖棕墨色文字与焦糖点缀",
        is_dark: false,
        bg: 0xe8dcc5,
        sider: 0xddd0b4,
        surface: 0xf5eedc,
        border: 0xccb999,
        primary: 0xb45309,
        text: 0x3b2a1a,
        text_secondary: 0x634c36,
        chart_secondary: 0x2e6f40,
        chart_warm: 0xb45309,
    },
    ThemePresetDef {
        id: "matcha-mist",
        name: "抹茶薄雾",
        english_name: "Matcha Mist",
        description: "低饱和灰绿宣纸与柔和翠绿点缀",
        is_dark: false,
        bg: 0xd4e6da,
        sider: 0xc2dccb,
        surface: 0xecf5ef,
        border: 0xa4c7b1,
        primary: 0x15803d,
        text: 0x123524,
        text_secondary: 0x325b46,
        chart_secondary: 0x0284c7,
        chart_warm: 0xd97706,
    },
    ThemePresetDef {
        id: "rose-dawn",
        name: "玫瑰晨曦",
        english_name: "Rose Dawn",
        description: "淡藕粉画布、柔雾侧栏与莓果主色",
        is_dark: false,
        bg: 0xebd9de,
        sider: 0xe0c6ce,
        surface: 0xf9eff2,
        border: 0xd4b0bc,
        primary: 0xbe185d,
        text: 0x3d1726,
        text_secondary: 0x6b394d,
        chart_secondary: 0x7c3aed,
        chart_warm: 0xea580c,
    },
    ThemePresetDef {
        id: "nord-snow",
        name: "北欧雪境",
        english_name: "Nord Snow",
        description: "清冽冰川蓝灰与深海青色高亮",
        is_dark: false,
        bg: 0xd5e2f0,
        sider: 0xc3d6ea,
        surface: 0xedf4fb,
        border: 0xa7c0db,
        primary: 0x0369a1,
        text: 0x102845,
        text_secondary: 0x335173,
        chart_secondary: 0x0f766e,
        chart_warm: 0xd97706,
    },
    // 6 Curated Dark Themes (exact v1 tokens from themes.css & themePalette.ts)
    ThemePresetDef {
        id: "cool-mist",
        name: "冷雾深海",
        english_name: "Cool Mist",
        description: "深海冷蓝层次与高对比青蓝点缀",
        is_dark: true,
        bg: 0x0a1017,
        sider: 0x101b26,
        surface: 0x162432,
        border: 0x2a4054,
        primary: 0x38bdf8,
        text: 0xe6f1fa,
        text_secondary: 0x95aec2,
        chart_secondary: 0x34d399,
        chart_warm: 0xfbbf24,
    },
    ThemePresetDef {
        id: "linear-carbon",
        name: "碳黑极简",
        english_name: "Linear Carbon",
        description: "极致沉静曜石底色与靛蓝高光",
        is_dark: true,
        bg: 0x07080c,
        sider: 0x0e1018,
        surface: 0x141724,
        border: 0x2a314a,
        primary: 0x818cf8,
        text: 0xeef0ff,
        text_secondary: 0x9da7c9,
        chart_secondary: 0x38bdf8,
        chart_warm: 0xfbbf24,
    },
    ThemePresetDef {
        id: "tokyo-night",
        name: "东京之夜",
        english_name: "Tokyo Night",
        description: "午夜靛蓝画布与柔和霓虹天蓝",
        is_dark: true,
        bg: 0x0f1326,
        sider: 0x171d38,
        surface: 0x1f274a,
        border: 0x3b4982,
        primary: 0x7aa2f7,
        text: 0xdce6ff,
        text_secondary: 0xa4b5e6,
        chart_secondary: 0x73daca,
        chart_warm: 0xe0af68,
    },
    ThemePresetDef {
        id: "dracula-velvet",
        name: "德古拉丝绒",
        english_name: "Dracula Velvet",
        description: "深紫天鹅绒质感与薰衣草亮紫",
        is_dark: true,
        bg: 0x151024,
        sider: 0x1e1733,
        surface: 0x281f42,
        border: 0x4a3b75,
        primary: 0xc084fc,
        text: 0xf2ebff,
        text_secondary: 0xbfaee0,
        chart_secondary: 0x50fa7b,
        chart_warm: 0xffb86c,
    },
    ThemePresetDef {
        id: "matrix-terminal",
        name: "矩阵终端",
        english_name: "Matrix Terminal",
        description: "深邃黑绿终端与荧光绿主色",
        is_dark: true,
        bg: 0x050d08,
        sider: 0x0a1a10,
        surface: 0x102619,
        border: 0x245237,
        primary: 0x22c55e,
        text: 0xd8fce4,
        text_secondary: 0x8ec7a4,
        chart_secondary: 0x38bdf8,
        chart_warm: 0xfacc15,
    },
    ThemePresetDef {
        id: "gruvbox-espresso",
        name: "复古浓缩",
        english_name: "Gruvbox Espresso",
        description: "烘培咖啡暗底与暖金橙复古色调",
        is_dark: true,
        bg: 0x17110d,
        sider: 0x221913,
        surface: 0x2e2219,
        border: 0x523d2e,
        primary: 0xf59e0b,
        text: 0xfae9d3,
        text_secondary: 0xccb193,
        chart_secondary: 0x8ec07c,
        chart_warm: 0xfb4934,
    },
];

pub const ACCENT_SWATCHES: &[(&str, u32)] = &[
    ("#38bdf8", 0x38bdf8),
    ("#2563eb", 0x2563eb),
    ("#818cf8", 0x818cf8),
    ("#c084fc", 0xc084fc),
    ("#22c55e", 0x22c55e),
    ("#15803d", 0x15803d),
    ("#f59e0b", 0xf59e0b),
    ("#be185d", 0xbe185d),
];

#[derive(Clone, Copy, Debug)]
pub struct ResolvedPalette {
    pub preset_id: &'static str,
    pub is_dark: bool,
    pub bg: Hsla,
    pub sider: Hsla,
    pub sider_head: Hsla,
    pub surface: Hsla,
    pub card_head: Hsla,
    pub control_bg: Hsla,
    pub hover_bg: Hsla,
    pub border: Hsla,
    pub sider_border: Hsla,
    pub primary: Hsla,
    pub primary_soft: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub chart_secondary: Hsla,
    pub chart_warm: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let ar = ((a >> 16) & 0xff) as f32;
    let ag = ((a >> 8) & 0xff) as f32;
    let ab = (a & 0xff) as f32;
    let br = ((b >> 16) & 0xff) as f32;
    let bg = ((b >> 8) & 0xff) as f32;
    let bb = (b & 0xff) as f32;
    let r = (ar * inv + br * t).round().clamp(0.0, 255.0) as u32;
    let g = (ag * inv + bg * t).round().clamp(0.0, 255.0) as u32;
    let bl = (ab * inv + bb * t).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | bl
}

pub fn parse_hex_color(hex: &str) -> Option<u32> {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        u32::from_str_radix(trimmed, 16).ok()
    } else {
        None
    }
}

pub fn find_preset(id: &str, fallback_dark: bool) -> &'static ThemePresetDef {
    THEME_PRESETS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| {
            if fallback_dark {
                &THEME_PRESETS[5] // cool-mist
            } else {
                &THEME_PRESETS[0] // crisp-daylight
            }
        })
}

pub fn resolve_palette(preset_id: &str, custom_accent: Option<&str>, fallback_dark: bool) -> ResolvedPalette {
    let def = find_preset(preset_id, fallback_dark);
    let primary_u32 = custom_accent.and_then(parse_hex_color).unwrap_or(def.primary);
    let sider_tinted = mix_rgb(def.sider, primary_u32, 0.08);
    let sider_head = mix_rgb(def.sider, primary_u32, 0.12);
    let card_head = mix_rgb(def.surface, primary_u32, 0.08);
    let sider_border = mix_rgb(def.border, primary_u32, 0.22);
    let control_bg = if def.is_dark {
        mix_rgb(def.surface, def.border, 0.36)
    } else {
        mix_rgb(def.surface, def.bg, 0.22)
    };
    let hover_bg = if def.is_dark {
        mix_rgb(def.surface, def.border, 0.62)
    } else {
        mix_rgb(def.bg, def.sider, 0.55)
    };
    let mut primary_soft: Hsla = rgb(primary_u32).into();
    primary_soft.a = if def.is_dark { 0.16 } else { 0.12 };

    ResolvedPalette {
        preset_id: def.id,
        is_dark: def.is_dark,
        bg: rgb(def.bg).into(),
        sider: rgb(sider_tinted).into(),
        sider_head: rgb(sider_head).into(),
        surface: rgb(def.surface).into(),
        card_head: rgb(card_head).into(),
        control_bg: rgb(control_bg).into(),
        hover_bg: rgb(hover_bg).into(),
        border: rgb(def.border).into(),
        sider_border: rgb(sider_border).into(),
        primary: rgb(primary_u32).into(),
        primary_soft,
        text: rgb(def.text).into(),
        text_secondary: rgb(def.text_secondary).into(),
        chart_secondary: rgb(def.chart_secondary).into(),
        chart_warm: rgb(def.chart_warm).into(),
        success: rgb(if def.is_dark { 0x34d399 } else { 0x16a34a }).into(),
        warning: rgb(if def.is_dark { 0xfbbf24 } else { 0xd97706 }).into(),
        danger: rgb(if def.is_dark { 0xf87171 } else { 0xdc2626 }).into(),
    }
}

/// Compute WCAG 2.1 relative luminance for an `Hsla` color (0.0 = black, 1.0 = white).
pub fn hsla_relative_luminance(c: Hsla) -> f32 {
    let rgba: Rgba = c.into();
    let linearize = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linearize(rgba.r) + 0.7152 * linearize(rgba.g) + 0.0722 * linearize(rgba.b)
}

/// Pick a high-contrast foreground color (dark charcoal vs crisp white) for any accent background.
pub fn contrast_foreground_for(bg: Hsla) -> Hsla {
    if hsla_relative_luminance(bg) > 0.36 {
        rgb(0x0b1220).into()
    } else {
        rgb(0xffffff).into()
    }
}

pub fn sync_gpui_theme(palette: &ResolvedPalette, window: Option<&mut Window>, cx: &mut App) {
    let mode = if palette.is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);
    let theme = cx.global_mut::<Theme>();
    let mut hover = palette.primary;
    hover.a = 0.88;
    let mut active = palette.primary;
    active.a = 0.78;
    // V2-01: Pick primary button foreground by perceptual luminance so both very bright
    // and very dark custom accent colors remain clearly legible.
    let primary_fg: Hsla = contrast_foreground_for(palette.primary);
    let danger_fg: Hsla = rgb(0xffffff).into();
    let mut danger_hover = palette.danger;
    danger_hover.a = 0.88;
    let mut danger_active = palette.danger;
    danger_active.a = 0.76;
    let mut thumb_col = palette.text_secondary;
    thumb_col.a = 0.36;
    let mut thumb_hover = palette.text_secondary;
    thumb_hover.a = 0.58;
    let mut sel_col = palette.primary;
    sel_col.a = 0.28;

    theme.colors.background = palette.bg;
    theme.colors.foreground = palette.text;
    theme.colors.border = palette.border;
    theme.colors.window_border = palette.sider_border;
    theme.colors.ring = palette.primary;
    theme.colors.caret = palette.primary;
    theme.colors.selection = sel_col;

    theme.colors.primary = palette.primary;
    theme.colors.primary_hover = hover;
    theme.colors.primary_active = active;
    theme.colors.primary_foreground = primary_fg;
    theme.colors.accent = palette.primary_soft;
    theme.colors.accent_foreground = palette.primary;
    theme.colors.link = palette.primary;
    theme.colors.link_hover = hover;
    theme.colors.link_active = active;

    theme.colors.button = palette.control_bg;
    theme.colors.button_hover = palette.hover_bg;
    theme.colors.button_active = palette.primary_soft;
    theme.colors.button_foreground = palette.text;
    theme.colors.button_primary = palette.primary;
    theme.colors.button_primary_hover = hover;
    theme.colors.button_primary_active = active;
    theme.colors.button_primary_foreground = primary_fg;
    theme.colors.button_secondary = palette.control_bg;
    theme.colors.button_secondary_hover = palette.hover_bg;
    theme.colors.button_secondary_active = palette.primary_soft;
    theme.colors.button_secondary_foreground = palette.text;
    theme.colors.button_danger = palette.danger;
    theme.colors.button_danger_hover = danger_hover;
    theme.colors.button_danger_active = danger_active;
    theme.colors.button_danger_foreground = danger_fg;
    theme.colors.danger = palette.danger;
    theme.colors.danger_hover = danger_hover;
    theme.colors.danger_active = danger_active;
    theme.colors.danger_foreground = danger_fg;

    theme.colors.secondary = palette.control_bg;
    theme.colors.secondary_hover = palette.hover_bg;
    theme.colors.secondary_active = palette.primary_soft;
    theme.colors.secondary_foreground = palette.text;
    theme.colors.muted = palette.control_bg;
    theme.colors.muted_foreground = palette.text_secondary;
    theme.colors.input = palette.border;
    theme.colors.popover = palette.surface;
    theme.colors.popover_foreground = palette.text;
    theme.colors.group_box = palette.surface;
    theme.colors.group_box_foreground = palette.text;
    theme.colors.list = palette.surface;
    theme.colors.list_head = palette.card_head;
    theme.colors.list_even = palette.control_bg;
    theme.colors.list_hover = palette.hover_bg;
    theme.colors.list_active = palette.primary_soft;
    theme.colors.list_active_border = palette.primary;
    theme.colors.list_highlight_foreground = palette.primary;
    theme.colors.tab_bar = palette.control_bg;
    theme.colors.tab_bar_segmented = palette.control_bg;
    theme.colors.tab = hsla(0.0, 0.0, 0.0, 0.0);
    theme.colors.tab_foreground = palette.text_secondary;
    theme.colors.tab_active = palette.surface;
    theme.colors.tab_active_foreground = palette.text;
    theme.colors.table = palette.surface;
    theme.colors.table_head = palette.card_head;
    theme.colors.table_head_foreground = palette.text_secondary;
    theme.colors.table_even = palette.control_bg;
    theme.colors.table_hover = palette.hover_bg;
    theme.colors.table_row_border = palette.border;
    theme.colors.switch = palette.border;
    theme.colors.switch_thumb = rgb(0xffffff).into();
    theme.colors.slider_bar = palette.primary;
    theme.colors.slider_thumb = palette.primary;
    theme.colors.progress_bar = palette.primary;
    theme.colors.scrollbar = hsla(0.0, 0.0, 0.0, 0.0);
    theme.colors.scrollbar_thumb = thumb_col;
    theme.colors.scrollbar_thumb_hover = thumb_hover;
    theme.colors.sidebar = palette.sider;
    theme.colors.sidebar_border = palette.sider_border;
    theme.colors.sidebar_foreground = palette.text;
    theme.colors.sidebar_accent = palette.primary_soft;
    theme.colors.sidebar_accent_foreground = palette.primary;
    theme.colors.sidebar_primary = palette.primary;
    theme.colors.sidebar_primary_foreground = primary_fg;
    theme.colors.title_bar = palette.sider_head;
    theme.colors.title_bar_border = palette.sider_border;

    theme.tokens = gpui_kit::component::theme::ThemeTokens::from(theme.colors);
}

/// Renders a crisp Lucide SVG icon from `gpui_kit::assets::AllAssets`.
pub fn lucide(name: IconName, size_px: f32, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .flex_shrink_0()
        .size(px(size_px))
        .text_color(color)
}

/// Signature v1 surface card with 10px radius, primary-tinted header strip + Lucide icon + optional right slot.
pub fn section_card(
    p: &ResolvedPalette,
    icon_name: IconName,
    title: impl Into<String>,
    right: Option<AnyElement>,
    body: impl IntoElement,
) -> Div {
    let title_str = title.into();
    div()
        .flex()
        .flex_col()
        .rounded(px(10.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .px_4()
                .py_3()
                .bg(p.card_head)
                .border_b_1()
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(lucide(icon_name, 16.0, p.primary))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(title_str),
                        ),
                )
                .when_some(right, |el, r| el.child(r)),
        )
        .child(div().p_4().child(body))
}

/// V2-01: Clean borderless setting row inside a `section_card`.
/// Eliminates redundant inner borders/icon tiles so users read left-to-right effortlessly:
/// 14px medium title + 12px secondary description on the left, right-aligned control,
/// separated by a subtle 1px hairline divider when `show_divider` is true.
pub fn clean_setting_row(
    p: &ResolvedPalette,
    title: impl Into<String>,
    desc: impl Into<String>,
    control: impl IntoElement,
    show_divider: bool,
) -> Div {
    let desc_s = desc.into();
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_x_4()
        .gap_y_2()
        .py(px(10.0));
    if show_divider {
        row = row.border_b_1().border_color(p.border);
    }
    row.child(
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_w(px(160.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(title.into()),
            )
            .when(!desc_s.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.text_secondary)
                        .child(desc_s),
                )
            }),
    )
    .child(div().flex_shrink_0().child(control))
}

/// Clean horizontal setting row with icon tile, title, optional subtitle, and right-aligned control.
pub fn setting_row(
    p: &ResolvedPalette,
    icon_name: IconName,
    title: impl Into<String>,
    desc: impl Into<String>,
    control: impl IntoElement,
) -> Div {
    let desc_s = desc.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(px(8.0))
        .bg(p.control_bg)
        .border_1()
        .border_color(p.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_1()
                .min_w(px(220.0))
                .child(
                    div()
                        .w(px(30.0))
                        .h(px(30.0))
                        .flex_shrink_0()
                        .rounded(px(7.0))
                        .bg(p.primary_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide(icon_name, 15.0, p.primary)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(title.into()),
                        )
                        .when(!desc_s.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(desc_s),
                            )
                        }),
                ),
        )
        .child(control)
}

/// Arrange `items` into equal-width flex rows of exact column count `cols` (clamped ≥ 1),
/// padding any incomplete last row with invisible flex spacers so cards never leave jagged edges
/// or stretch disproportionately across any viewport width.
pub fn responsive_grid_rows(items: Vec<AnyElement>, cols: usize, gap_px: f32) -> Div {
    let cols = cols.max(1);
    let mut outer = div().flex().flex_col().gap(px(gap_px)).w_full();
    let mut iter = items.into_iter();
    loop {
        let mut row = div().flex().items_stretch().gap(px(gap_px)).w_full();
        let mut count = 0usize;
        for _ in 0..cols {
            if let Some(el) = iter.next() {
                row = row.child(div().flex_1().min_w_0().child(el));
                count += 1;
            } else if count > 0 {
                row = row.child(div().flex_1().min_w_0());
            }
        }
        if count == 0 {
            break;
        }
        outer = outer.child(row);
    }
    outer
}

/// Compact pill status/type tag with optional Lucide icon.
pub fn pill_tag(label: impl Into<String>, icon_opt: Option<IconName>, fg: Hsla, bg: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.0))
        .rounded(px(6.0))
        .bg(bg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when_some(icon_opt, |el, ic| el.child(lucide(ic, 12.0, fg)))
        .child(label.into())
}

/// Tactile keyboard keycap visual (`CapsLock`, `Ctrl+Shift+A`).
pub fn keycap(label: impl Into<String>, p: &ResolvedPalette) -> Div {
    div()
        .px_2()
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child(label.into())
}

/// Pushes a floating success toast notification without shifting page layout.
pub fn toast_success(msg: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::success(msg), cx);
}

/// Pushes a floating error toast notification.
pub fn toast_error(msg: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::error(msg), cx);
}

/// Pushes a floating info toast notification.
pub fn toast_info(msg: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::info(msg), cx);
}

/// Opens a centered destructive confirmation `AlertDialog`.
pub fn confirm_danger(
    title: impl Into<String>,
    description: impl Into<String>,
    ok_label: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let title_s = title.into();
    let desc_s = description.into();
    let ok_s = ok_label.into();
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let cb = on_confirm.clone();
        alert
            .confirm()
            .centered()
            .title(title_s.clone())
            .description(desc_s.clone())
            .ok_text(ok_s.clone())
            .cancel_text("取消")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                cb(window, cx);
                true
            })
    });
}

/// Clickable pill tab item inside a segmented control strip (matches v1 Ant Design `Segmented`).
pub fn tab_pill(
    id: impl Into<ElementId>,
    icon_name: IconName,
    label: &'static str,
    active: bool,
    p: &ResolvedPalette,
) -> Stateful<Div> {
    let hover = p.hover_bg;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .px_3()
        .py(px(5.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_sm()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .bg(if active {
            p.surface
        } else {
            hsla(0.0, 0.0, 0.0, 0.0)
        })
        .border_1()
        .border_color(if active {
            p.border
        } else {
            hsla(0.0, 0.0, 0.0, 0.0)
        })
        .text_color(if active { p.text } else { p.text_secondary })
        .hover(move |s| if active { s } else { s.bg(hover) })
        .child(lucide(
            icon_name,
            14.0,
            if active { p.primary } else { p.text_secondary },
        ))
        .child(label)
}

/// Borderless ghost header icon button (matches v1 `34×32px` `type="text"` window controls).
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: IconName,
    tooltip_text: &'static str,
    p: &ResolvedPalette,
    danger: bool,
) -> Stateful<Div> {
    let hover_bg = if danger {
        let mut d = p.danger;
        d.a = 0.22;
        d
    } else {
        p.hover_bg
    };
    let fg = if danger { p.danger } else { p.text_secondary };
    div()
        .id(id)
        .w(px(34.0))
        .h(px(32.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tooltip(move |window, cx| Tooltip::new(tooltip_text).build(window, cx))
        .child(lucide(icon_name, 15.0, fg))
}

#[cfg(test)]
mod tests {
    use super::{contrast_foreground_for, hsla_relative_luminance};
    use gpui_kit::{rgb, Hsla};

    #[test]
    fn accent_foreground_adapts_to_very_bright_and_very_dark_accents() {
        let bright_yellow: Hsla = rgb(0xfacc15).into();
        let dark_indigo: Hsla = rgb(0x1e1b4b).into();
        let fg_on_bright = contrast_foreground_for(bright_yellow);
        let fg_on_dark = contrast_foreground_for(dark_indigo);
        assert!(hsla_relative_luminance(fg_on_bright) < 0.1);
        assert!(hsla_relative_luminance(fg_on_dark) > 0.9);
    }
}
