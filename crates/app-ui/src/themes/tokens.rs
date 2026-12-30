//! Application defaults. Kit owns the resolved palette and control radius.
use gpui_kit::component::{Size, theme::Theme};
use gpui_kit::gpui::{App, Global, Hsla, px, rgb};
use storage::config::{AppearanceOverrides, UiDensity};

pub const DEFAULT_RADIUS: u8 = 8;

pub fn small_radius(cx: &App) -> gpui_kit::gpui::Pixels {
    Theme::global(cx).radius * 0.75
}

pub fn preview_radius(base: u8, cx: &mut App) {
    let scale = radius_scale(f32::from(base.min(12)));
    Theme::update(cx, |theme| {
        theme.radius = px(scale.control);
        theme.radius_lg = px(scale.lg);
    });
}

pub struct RadiusScale {
    pub xs: f32,
    pub sm: f32,
    pub control: f32,
    pub lg: f32,
    pub xl: f32,
}

pub fn radius_scale(base: f32) -> RadiusScale {
    RadiusScale {
        xs: base * 0.5,
        sm: base * 0.75,
        control: base,
        lg: base * 1.5,
        xl: base * 2.,
    }
}

pub(super) struct Density(pub UiDensity);
impl Global for Density {}

pub fn density(cx: &App) -> UiDensity {
    cx.try_global::<Density>().map(|d| d.0).unwrap_or_default()
}

pub fn form_size(cx: &App) -> Size {
    match density(cx) {
        UiDensity::Compact => Size::XSmall,
        UiDensity::Standard => Size::Small,
        // Kit Large buttons stay at h_8 while Large inputs grow to h_11.
        UiDensity::Spacious => Size::Medium,
    }
}

/// Kit 1.2 uses size_5 for a Small swatch but h_6 for a Small form field.
pub fn swatch_size(size: Size) -> Size {
    match size {
        Size::XSmall => Size::Size(px(20.)),
        Size::Small => Size::Size(px(24.)),
        other => other,
    }
}

pub fn row_padding(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 4.,
        UiDensity::Standard => 6.,
        UiDensity::Spacious => 10.,
    }
}

pub fn page_px(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 12.,
        UiDensity::Standard => 16.,
        UiDensity::Spacious => 20.,
    }
}

pub fn page_py(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 8.,
        UiDensity::Standard => 12.,
        UiDensity::Spacious => 16.,
    }
}

pub fn section_gap(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 8.,
        UiDensity::Standard => 12.,
        UiDensity::Spacious => 16.,
    }
}

pub fn card_px(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 8.,
        UiDensity::Standard | UiDensity::Spacious => 12.,
    }
}

pub fn item_gap(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 10.,
        UiDensity::Standard => 14.,
        UiDensity::Spacious => 16.,
    }
}

pub fn header_px(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 12.,
        UiDensity::Standard => 16.,
        UiDensity::Spacious => 20.,
    }
}

pub fn header_py(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 4.,
        UiDensity::Standard => 8.,
        UiDensity::Spacious => 12.,
    }
}

pub fn group_box_title_gap(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 4.,
        UiDensity::Standard => 6.,
        UiDensity::Spacious => 10.,
    }
}

pub fn group_box_padding(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 8.,
        UiDensity::Standard => 10.,
        UiDensity::Spacious => 14.,
    }
}

pub fn group_box_inner_gap(cx: &App) -> f32 {
    match density(cx) {
        UiDensity::Compact => 6.,
        UiDensity::Standard => 8.,
        UiDensity::Spacious => 12.,
    }
}

/// 为 `GroupBox` 注入随界面密度联动的紧凑内边距与间距，避免上游默认 `p_4()` + `gap_4()` 过松。
pub fn dense_group_box(
    gb: gpui_kit::component::group_box::GroupBox,
    cx: &App,
) -> gpui_kit::component::group_box::GroupBox {
    use gpui_kit::gpui::{StyleRefinement, Styled as _};
    let pad = px(group_box_padding(cx));
    let inner_gap = px(group_box_inner_gap(cx));
    let mut content = StyleRefinement::default();
    content.padding = gpui_kit::gpui::EdgesRefinement {
        top: Some(pad.into()),
        right: Some(pad.into()),
        bottom: Some(pad.into()),
        left: Some(pad.into()),
    };
    content.gap = gpui_kit::gpui::SizeRefinement {
        width: Some(inner_gap.into()),
        height: Some(inner_gap.into()),
    };
    gb.gap(px(group_box_title_gap(cx))).content_style(content)
}

fn luminance(color: Hsla) -> f32 {
    let c = color.to_rgb();
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(mut color: Hsla, surface: Hsla, ratio: f32) -> Hsla {
    let delta = if luminance(surface) > 0.179 {
        -0.025
    } else {
        0.025
    };
    for _ in 0..41 {
        if contrast(color, surface) >= ratio {
            break;
        }
        color.l = (color.l + delta).clamp(0., 1.);
    }
    color
}

fn shifted(color: Hsla, amount: f32) -> Hsla {
    let direction = if luminance(color) > 0.179 { 1. } else { -1. };
    let next = color.l + direction * amount;
    let l = if (0.0..=1.0).contains(&(color.l + direction * 0.10)) {
        next
    } else {
        color.l - direction * amount
    };
    Hsla { l, ..color }
}

pub(super) fn apply(theme: &mut Theme, appearance: &AppearanceOverrides, font: &str) {
    let scale = radius_scale(appearance.radius.unwrap_or(DEFAULT_RADIUS).min(12) as f32);
    theme.radius = px(scale.control);
    theme.radius_lg = px(scale.lg);
    if !font.trim().is_empty() {
        theme.font_family = font.trim().to_owned().into();
    }

    let c = &mut theme.colors;
    let override_color = appearance
        .accent
        .as_deref()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| s.len() == 6)
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .map(|v| Hsla::from(rgb(v)));
    let primary = override_color.unwrap_or(c.primary);
    let ink = readable(primary, c.background, 4.5);
    let foreground = if luminance(primary) > 0.179 {
        rgb(0)
    } else {
        rgb(0xffffff)
    };
    c.primary = primary;
    c.primary_foreground = foreground.into();
    c.primary_hover = shifted(primary, 0.045);
    c.primary_active = shifted(primary, 0.09);
    c.link = ink;
    let link_direction = if luminance(c.background) > 0.179 {
        -1.
    } else {
        1.
    };
    let link_step = if (0.0..=1.0).contains(&(ink.l + link_direction * 0.09)) {
        link_direction * 0.045
    } else {
        -link_direction * 0.045
    };
    c.link_hover = Hsla {
        l: ink.l + link_step,
        ..ink
    };
    c.link_active = Hsla {
        l: ink.l + 2. * link_step,
        ..ink
    };
    c.ring = ink;
    c.sidebar_primary = primary;
    c.sidebar_primary_foreground = c.primary_foreground;
    c.sidebar_accent_foreground = readable(primary, c.sidebar_accent, 4.5);
    c.tab_active_foreground = readable(primary, c.tab_active, 4.5);
    c.list_highlight_foreground = ink;
    c.progress_bar = ink;
    c.slider_bar = ink;
    c.drag_border = ink;

    let series = |offset: f32| {
        let color = Hsla {
            h: (primary.h + offset).fract(),
            s: primary.s.clamp(0.55, 0.85),
            l: if theme.mode.is_dark() { 0.65 } else { 0.45 },
            a: 1.,
        };
        readable(color, c.group_box, 3.)
    };
    c.chart_1 = readable(primary, c.group_box, 3.);
    c.chart_2 = series(0.38);
    c.chart_3 = series(0.78);
    c.chart_4 = series(0.19);
    c.chart_5 = series(0.59);
    c.chart_grid = c.border;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_accents_keep_text_and_charts_readable() {
        for bg in [0xffffff, 0x151515] {
            for accent in ["#FFFFFF", "#000000", "#FFFF00", "#007AFF"] {
                let mut theme = Theme::default();
                theme.background = rgb(bg).into();
                theme.group_box = theme.background;
                let prefs = AppearanceOverrides {
                    accent: Some(accent.into()),
                    ..Default::default()
                };
                apply(&mut theme, &prefs, "");
                assert!(contrast(theme.primary, theme.primary_foreground) >= 4.5);
                assert!(contrast(theme.link, theme.background) >= 4.5);
                for line in [
                    theme.chart_1,
                    theme.chart_2,
                    theme.chart_3,
                    theme.chart_4,
                    theme.chart_5,
                ] {
                    assert!(contrast(line, theme.group_box) >= 3.);
                }
            }
        }
    }
}
