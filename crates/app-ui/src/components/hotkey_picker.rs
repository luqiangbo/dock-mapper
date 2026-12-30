//! Windows 快捷键多 `Select` 组合器：
//! - 修饰键 1：`Ctrl` / `Shift` / `Alt`
//! - 修饰键 2：`无`（两键组合）或剩余修饰键（三键组合，自动排除修饰键 1）
//! - 主键（可搜索 `Select`）：`A–Z`、`0–9`、`F1–F12`、`Space`、`Tab`、`Insert`、`Delete`、`Home`、`End`、`PageUp`、`PageDown`、`PrintScreen`
//! 解析与序列化保持与 `storage` 与 Win32 `RegisterHotKey` 100% 兼容。

use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, px,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyModifier {
    Ctrl,
    Shift,
    Alt,
}

impl HotkeyModifier {
    pub const ALL: [Self; 3] = [Self::Ctrl, Self::Shift, Self::Alt];

    pub fn token(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
            Self::Alt => "Alt",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "lctrl" | "rctrl" | "lcontrol" | "rcontrol"
            | "controlleft" | "controlright" | "cmdorctrl" | "commandorcontrol" => Some(Self::Ctrl),
            "shift" | "lshift" | "rshift" | "shiftleft" | "shiftright" => Some(Self::Shift),
            "alt" | "lalt" | "ralt" | "altleft" | "altright" | "option" => Some(Self::Alt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeySpec {
    pub mod1: HotkeyModifier,
    pub mod2: Option<HotkeyModifier>,
    pub key: String,
}

impl Default for HotkeySpec {
    fn default() -> Self {
        Self {
            mod1: HotkeyModifier::Ctrl,
            mod2: None,
            key: "1".to_string(),
        }
    }
}

pub const PRIMARY_KEYS: &[(&str, &str)] = &[
    // 数字 0-9
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("7", "7"),
    ("8", "8"),
    ("9", "9"),
    ("0", "0"),
    // 字母 A-Z
    ("A", "A"),
    ("B", "B"),
    ("C", "C"),
    ("D", "D"),
    ("E", "E"),
    ("F", "F"),
    ("G", "G"),
    ("H", "H"),
    ("I", "I"),
    ("J", "J"),
    ("K", "K"),
    ("L", "L"),
    ("M", "M"),
    ("N", "N"),
    ("O", "O"),
    ("P", "P"),
    ("Q", "Q"),
    ("R", "R"),
    ("S", "S"),
    ("T", "T"),
    ("U", "U"),
    ("V", "V"),
    ("W", "W"),
    ("X", "X"),
    ("Y", "Y"),
    ("Z", "Z"),
    // 功能键 F1-F12
    ("F1", "F1"),
    ("F2", "F2"),
    ("F3", "F3"),
    ("F4", "F4"),
    ("F5", "F5"),
    ("F6", "F6"),
    ("F7", "F7"),
    ("F8", "F8"),
    ("F9", "F9"),
    ("F10", "F10"),
    ("F11", "F11"),
    ("F12", "F12"),
    // 常用控制/导航键
    ("Space", "Space (空格)"),
    ("Tab", "Tab"),
    ("Insert", "Insert"),
    ("Delete", "Delete"),
    ("Home", "Home"),
    ("End", "End"),
    ("PageUp", "PageUp"),
    ("PageDown", "PageDown"),
    ("PrintScreen", "PrintScreen (PrtSc)"),
    ("Grave", "` (反引号)"),
];

/// 规范化主键名（匹配标准 Windows 按键表；不区分大小写，兼容 `PrtSc`）。
pub fn normalize_primary_key(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed.to_ascii_lowercase();
    let stripped = lowered
        .strip_prefix("digit")
        .or_else(|| lowered.strip_prefix("key"))
        .unwrap_or(&lowered);
    if stripped.eq_ignore_ascii_case("prtsc") {
        return Some("PrintScreen");
    }
    if stripped == "`" || stripped == "~" || stripped.eq_ignore_ascii_case("backquote") {
        return Some("Grave");
    }
    if stripped.eq_ignore_ascii_case("pgup") {
        return Some("PageUp");
    }
    if stripped.eq_ignore_ascii_case("pgdn") {
        return Some("PageDown");
    }
    PRIMARY_KEYS
        .iter()
        .find(|&&(val, _)| val.eq_ignore_ascii_case(stripped))
        .map(|&(val, _)| val)
}

/// 返回修饰键 2 的可选列表：首位为 `None`（两键组合），其余自动排除 `mod1`。
pub fn mod2_options_for(mod1: HotkeyModifier) -> Vec<(Option<HotkeyModifier>, &'static str)> {
    let mut out = vec![(None, "无")];
    for m in HotkeyModifier::ALL {
        if m != mod1 {
            out.push((Some(m), m.token()));
        }
    }
    out
}

/// 解析持久化热键字符串为 `HotkeySpec`（自动去重修饰键，解析失败时回退到 `fallback`）。
pub fn parse_hotkey_string(raw: &str, fallback: &str) -> HotkeySpec {
    parse_hotkey_strict(raw)
        .or_else(|| parse_hotkey_strict(fallback))
        .unwrap_or_default()
}

fn parse_hotkey_strict(raw: &str) -> Option<HotkeySpec> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods: Vec<HotkeyModifier> = Vec::new();
    let mut key: Option<&'static str> = None;
    for part in trimmed.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some(m) = HotkeyModifier::parse(p) {
            if !mods.contains(&m) {
                mods.push(m);
            }
        } else if let Some(k) = normalize_primary_key(p) {
            key = Some(k);
        }
    }
    let key = key?.to_string();
    let mod1 = mods.first().copied().unwrap_or(HotkeyModifier::Ctrl);
    let mod2 = mods.get(1).copied().filter(|&m| m != mod1);
    Some(HotkeySpec { mod1, mod2, key })
}

/// 将 `HotkeySpec` 序列化为标准 Windows 热键字符串（兼容 Win32 `parse_hotkey_spec`）。
pub fn format_hotkey_spec(spec: &HotkeySpec) -> String {
    let mut parts = vec![spec.mod1.token().to_string()];
    if let Some(m2) = spec.mod2.filter(|&m| m != spec.mod1) {
        parts.push(m2.token().to_string());
    }
    let key = normalize_primary_key(&spec.key).unwrap_or("1");
    parts.push(key.to_string());
    parts.join("+")
}

/// 标准化任意存储热键字符串，用于脏状态比较（例如 `Control+1` 与 `Ctrl+1` 视为一致）。
pub fn canonicalize_hotkey(raw: &str, fallback: &str) -> String {
    format_hotkey_spec(&parse_hotkey_string(raw, fallback))
}

#[derive(Clone, Debug)]
struct Mod1Item {
    value: HotkeyModifier,
    label: SharedString,
}

impl SelectItem for Mod1Item {
    type Value = HotkeyModifier;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone, Debug)]
struct Mod2Item {
    value: Option<HotkeyModifier>,
    label: SharedString,
}

impl SelectItem for Mod2Item {
    type Value = Option<HotkeyModifier>;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.value
    }
}

#[derive(Clone, Debug)]
struct KeyItem {
    value: String,
    label: SharedString,
}

impl SelectItem for KeyItem {
    type Value = String;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.value
    }
}

fn build_mod1_items() -> Vec<Mod1Item> {
    HotkeyModifier::ALL
        .into_iter()
        .map(|m| Mod1Item {
            value: m,
            label: m.token().into(),
        })
        .collect()
}

fn build_mod2_items(mod1: HotkeyModifier) -> Vec<Mod2Item> {
    mod2_options_for(mod1)
        .into_iter()
        .map(|(value, label)| Mod2Item {
            value,
            label: label.into(),
        })
        .collect()
}

fn build_key_items() -> Vec<KeyItem> {
    PRIMARY_KEYS
        .iter()
        .map(|&(value, label)| KeyItem {
            value: value.to_string(),
            label: label.into(),
        })
        .collect()
}

#[derive(Clone, Debug)]
pub enum HotkeyPickerEvent {
    Changed(String),
}

pub struct HotkeyPicker {
    spec: HotkeySpec,
    fallback: String,
    mod1_select: Entity<SelectState<Vec<Mod1Item>>>,
    mod2_select: Entity<SelectState<Vec<Mod2Item>>>,
    key_select: Entity<SelectState<SearchableVec<KeyItem>>>,
    syncing: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<HotkeyPickerEvent> for HotkeyPicker {}

impl HotkeyPicker {
    pub fn new(
        initial: &str,
        fallback: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let spec = parse_hotkey_string(initial, fallback);

        let mod1_items = build_mod1_items();
        let mod1_idx = mod1_items
            .iter()
            .position(|it| it.value == spec.mod1)
            .map(gpui_kit::component::IndexPath::new);
        let mod1_select = cx.new(|cx| SelectState::new(mod1_items, mod1_idx, window, cx));

        let mod2_items = build_mod2_items(spec.mod1);
        let mod2_idx = mod2_items
            .iter()
            .position(|it| it.value == spec.mod2)
            .map(gpui_kit::component::IndexPath::new);
        let mod2_select = cx.new(|cx| SelectState::new(mod2_items, mod2_idx, window, cx));

        let key_items = build_key_items();
        let key_idx = key_items
            .iter()
            .position(|it| it.value == spec.key)
            .map(gpui_kit::component::IndexPath::new);
        let key_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(key_items), key_idx, window, cx)
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &mod1_select,
            window,
            |this, _, ev: &SelectEvent<Vec<Mod1Item>>, window, cx| {
                if this.syncing {
                    return;
                }
                if let SelectEvent::Confirm(Some(next_mod1)) = ev {
                    this.spec.mod1 = *next_mod1;
                    if this.spec.mod2 == Some(*next_mod1) {
                        this.spec.mod2 = None;
                    }
                    let next_mod2 = this.spec.mod2;
                    let next_items = build_mod2_items(*next_mod1);
                    this.syncing = true;
                    this.mod2_select.update(cx, |sel, cx| {
                        sel.set_items(next_items, window, cx);
                        sel.set_selected_value(&next_mod2, window, cx);
                    });
                    this.syncing = false;
                    let formatted = format_hotkey_spec(&this.spec);
                    cx.emit(HotkeyPickerEvent::Changed(formatted));
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &mod2_select,
            window,
            |this, _, ev: &SelectEvent<Vec<Mod2Item>>, _, cx| {
                if this.syncing {
                    return;
                }
                if let SelectEvent::Confirm(Some(next_mod2)) = ev {
                    let dedup = next_mod2.filter(|&m| m != this.spec.mod1);
                    this.spec.mod2 = dedup;
                    let formatted = format_hotkey_spec(&this.spec);
                    cx.emit(HotkeyPickerEvent::Changed(formatted));
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &key_select,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<KeyItem>>, _, cx| {
                if this.syncing {
                    return;
                }
                if let SelectEvent::Confirm(Some(next_key)) = ev {
                    this.spec.key = next_key.clone();
                    let formatted = format_hotkey_spec(&this.spec);
                    cx.emit(HotkeyPickerEvent::Changed(formatted));
                    cx.notify();
                }
            },
        ));

        Self {
            spec,
            fallback: fallback.to_string(),
            mod1_select,
            mod2_select,
            key_select,
            syncing: false,
            _subs: subs,
        }
    }

    pub fn value(&self) -> String {
        format_hotkey_spec(&self.spec)
    }

    pub fn set_value(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        let next = parse_hotkey_string(raw, &self.fallback);
        let mod1_changed = self.spec.mod1 != next.mod1;
        self.spec = next.clone();
        self.syncing = true;
        self.mod1_select.update(cx, |sel, cx| {
            sel.set_selected_value(&next.mod1, window, cx);
        });
        let next_mod2_items = build_mod2_items(next.mod1);
        self.mod2_select.update(cx, |sel, cx| {
            if mod1_changed {
                sel.set_items(next_mod2_items, window, cx);
            }
            sel.set_selected_value(&next.mod2, window, cx);
        });
        self.key_select.update(cx, |sel, cx| {
            sel.set_selected_value(&next.key, window, cx);
        });
        self.syncing = false;
        cx.notify();
    }
}

impl Render for HotkeyPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(
                div()
                    .w(px(82.0))
                    .flex_shrink_0()
                    .child(Select::new(&self.mod1_select).cursor_pointer().with_size(crate::themes::tokens::form_size(cx))),
            )
            .child(div().text_xs().text_color(muted).child("+"))
            .child(
                div()
                    .w(px(82.0))
                    .flex_shrink_0()
                    .child(Select::new(&self.mod2_select).cursor_pointer().with_size(crate::themes::tokens::form_size(cx))),
            )
            .child(div().text_xs().text_color(muted).child("+"))
            .child(
                div().flex_1().min_w(px(96.0)).max_w(px(176.0)).child(
                    Select::new(&self.key_select).cursor_pointer()
                        .with_size(crate::themes::tokens::form_size(cx))
                        .placeholder("选择主键"),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_key_and_three_key_windows_hotkeys() {
        let two = parse_hotkey_string("Control+1", "Ctrl+1");
        assert_eq!(two.mod1, HotkeyModifier::Ctrl);
        assert_eq!(two.mod2, None);
        assert_eq!(two.key, "1");
        assert_eq!(format_hotkey_spec(&two), "Ctrl+1");

        let three = parse_hotkey_string("Ctrl+Shift+V", "Ctrl+Shift+V");
        assert_eq!(three.mod1, HotkeyModifier::Ctrl);
        assert_eq!(three.mod2, Some(HotkeyModifier::Shift));
        assert_eq!(three.key, "V");
        assert_eq!(format_hotkey_spec(&three), "Ctrl+Shift+V");

        let alt_key = parse_hotkey_string("ctrl + alt + prtsc", "Ctrl+Alt+O");
        assert_eq!(alt_key.mod1, HotkeyModifier::Ctrl);
        assert_eq!(alt_key.mod2, Some(HotkeyModifier::Alt));
        assert_eq!(alt_key.key, "PrintScreen");
        assert_eq!(format_hotkey_spec(&alt_key), "Ctrl+Alt+PrintScreen");
    }

    #[test]
    fn deduplicates_modifiers_and_excludes_mod1_from_mod2_options() {
        let dup = parse_hotkey_string("Ctrl+Control+A", "Ctrl+1");
        assert_eq!(dup.mod1, HotkeyModifier::Ctrl);
        assert_eq!(dup.mod2, None);
        assert_eq!(format_hotkey_spec(&dup), "Ctrl+A");

        for m1 in HotkeyModifier::ALL {
            let opts = mod2_options_for(m1);
            assert_eq!(opts.len(), 3);
            assert_eq!(opts[0].0, None);
            assert!(!opts.iter().any(|(m, _)| *m == Some(m1)));
        }
    }

    #[test]
    fn falls_back_safely_on_empty_or_invalid_spec() {
        let empty = parse_hotkey_string("", "Ctrl+Alt+O");
        assert_eq!(format_hotkey_spec(&empty), "Ctrl+Alt+O");

        let bad = parse_hotkey_string("UnknownKey+???", "Ctrl+Alt+R");
        assert_eq!(format_hotkey_spec(&bad), "Ctrl+Alt+R");
    }

    #[test]
    fn all_primary_keys_are_accepted_by_win32_parser() {
        for &(key, _) in PRIMARY_KEYS {
            let formatted = format_hotkey_spec(&HotkeySpec {
                mod1: HotkeyModifier::Ctrl,
                mod2: Some(HotkeyModifier::Shift),
                key: key.to_string(),
            });
            assert!(
                platform_win32::window_style::parse_hotkey_spec(&formatted).is_some(),
                "Win32 parser rejected hotkey: {formatted}"
            );
        }
    }
}
