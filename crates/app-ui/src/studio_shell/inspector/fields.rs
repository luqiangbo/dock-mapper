use super::*;
use gpui_kit::component::form::{Form, field};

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
    stepper: bool,
    muted: Hsla,
) -> impl IntoElement {
    number_input(prefix, state, stepper, muted, None)
}

pub(super) fn number_input(
    prefix: &'static str,
    state: &Entity<InputState>,
    stepper: bool,
    muted: Hsla,
    error: Option<String>,
) -> impl IntoElement {
    let (label, unit) = match prefix {
        "X" => ("X 坐标", "px"),
        "Y" => ("Y 坐标", "px"),
        "W" => ("宽度", "px"),
        "H" => ("高度", "px"),
        "°" => ("旋转", "°"),
        "◐" => ("不透明度", "%"),
        "╭" => ("圆角", "px"),
        "字" => ("字号", "px"),
        "距%" => ("字距", "%"),
        "段距" | "段" => ("段间距", "px"),
        "宽" | "粗" => ("描边宽度", "px"),
        _ => (prefix, "px"),
    };
    let mut item = field().label(label).child(
        NumberInput::new(state)
            .small()
            .stepper(stepper)
            .suffix(div().text_xs().text_color(muted).child(unit))
            .accessibility_label(format!("{label}，{unit}")),
    );
    if let Some(error) = error {
        item = item.description_fn(move |_, cx| {
            div()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(error.clone())
        });
    }
    div()
        .flex_1()
        .min_w_0()
        .child(Form::new().small().child(item))
}

pub(super) fn color_input(
    id: &'static str,
    label: &'static str,
    state: &Entity<InputState>,
    error: Option<String>,
) -> impl IntoElement {
    use gpui_kit::component::input::{InputGroup, InputGroupInput};
    let invalid = error.is_some();
    let mut item = field().label(label).child(
        InputGroup::new(id)
            .small()
            .invalid(invalid)
            .input(InputGroupInput::new(state).aria_label(label)),
    );
    if let Some(error) = error {
        item = item.description_fn(move |_, cx| {
            div()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(error.clone())
        });
    }
    Form::new().small().child(item)
}

pub(super) fn choice_input(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    Form::new()
        .small()
        .child(field().label(label).child(control))
}

pub(super) fn error_text(message: Option<String>, color: Hsla) -> impl IntoElement {
    div().text_xs().text_color(color).children(message)
}
