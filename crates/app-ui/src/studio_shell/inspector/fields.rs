use super::*;

pub(crate) fn field_error_message(key: &str) -> &'static str {
    match key {
        "width" | "height" => "尺寸必须是大于 0 的有效数值",
        "opacity" => "请输入 0–100 的不透明度百分比",
        "fill" | "stroke" | "pageBg" => "请输入有效 HEX 颜色，例如 #3B82F6",
        "lineHeight" => "行高应为自动、正数或百分比",
        "fontFamily" => "请选择或输入字体名称",
        "cornerRadius" | "cornerRadii" => "圆角必须是非负数",
        "effect" => "请检查效果的偏移、非负半径和颜色",
        _ => "请输入有效数值，并检查字段范围",
    }
}

pub(crate) fn prefix_number_input(
    prefix: &'static str,
    state: &Entity<InputState>,
    muted: Hsla,
    danger: Hsla,
) -> impl IntoElement {
    number_input(prefix, state, false, muted, danger, None)
}

pub(super) fn number_input(
    prefix: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
    muted: Hsla,
    danger: Hsla,
    error: Option<String>,
) -> impl IntoElement {
    let (short_label, a11y_label, unit) = match prefix {
        "X" => ("X", "X 坐标", "px"),
        "Y" => ("Y", "Y 坐标", "px"),
        "W" => ("W", "宽度", "px"),
        "H" => ("H", "高度", "px"),
        "°" => ("角", "旋转", "°"),
        "◐" => ("透明", "不透明度", "%"),
        "╭" => ("圆角", "圆角", "px"),
        "平滑" => ("平滑", "圆角平滑", "%"),
        "左上" => ("左上", "左上圆角", "px"),
        "右上" => ("右上", "右上圆角", "px"),
        "右下" => ("右下", "右下圆角", "px"),
        "左下" => ("左下", "左下圆角", "px"),
        "字" => ("字号", "字号", "px"),
        "行高" => ("行高", "行高", ""),
        "距%" => ("字距", "字距", "%"),
        "段距" | "段" => ("段距", "段间距", "px"),
        "宽" | "粗" => ("粗细", "描边宽度", "px"),
        "实线" => ("实线", "实线段", "px"),
        "间隔" => ("间隔", "虚线间隔", "px"),
        "模糊" | "半径" => ("模糊", "模糊半径", "px"),
        "扩展" => ("扩展", "扩展", "px"),
        "透明" => ("透明", "阴影不透明度", "%"),
        "间距" => ("间距", "间距", "px"),
        "统一内边距" => ("边距", "内边距", "px"),
        "上" => ("上", "上内边距", "px"),
        "右" => ("右", "右内边距", "px"),
        "下" => ("下", "下内边距", "px"),
        "左" => ("左", "左内边距", "px"),
        "起始" => ("起始", "弧形起始角", "°"),
        "扫掠" => ("扫掠", "弧形扫掠比例", "%"),
        "内径" => ("内径", "内径比例", "%"),
        "边数" => ("边数", "多边形/星形边数", ""),
        "倍率" => ("倍率", "等比缩放倍率", "x"),
        _ => (prefix, prefix, "px"),
    };
    let accessibility = if unit.is_empty() {
        a11y_label.to_string()
    } else {
        format!("{a11y_label} ({unit})")
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(
            NumberInput::new(state)
                .small()
                .stepper(false)
                .disabled(disabled)
                .prefix(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(muted)
                        .pr_1()
                        .child(short_label),
                )
                .when(!unit.is_empty(), |el| {
                    el.suffix(div().text_xs().text_color(muted).pl_0p5().child(unit))
                })
                .accessibility_label(accessibility),
        )
        .when_some(error, |el, msg| {
            el.child(div().text_xs().text_color(danger).child(msg))
        })
}

pub(super) fn color_input(
    id: &'static str,
    label: &'static str,
    state: &Entity<InputState>,
    danger: Hsla,
    error: Option<String>,
) -> impl IntoElement {
    use gpui_kit::component::input::{InputGroup, InputGroupInput};
    let invalid = error.is_some();
    v_flex()
        .min_w_0()
        .gap_0p5()
        .child(
            InputGroup::new(id)
                .small()
                .invalid(invalid)
                .input(InputGroupInput::new(state).aria_label(label)),
        )
        .when_some(error, |el, msg| {
            el.child(div().text_xs().text_color(danger).child(msg))
        })
}

pub(super) fn choice_input(
    label: &'static str,
    muted: Hsla,
    control: impl IntoElement,
) -> impl IntoElement {
    if label.is_empty() {
        div().w_full().min_w_0().child(control).into_any_element()
    } else {
        v_flex()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(div().text_xs().text_color(muted).child(label))
            .child(control)
            .into_any_element()
    }
}
