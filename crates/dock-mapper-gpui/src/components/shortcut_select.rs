//! Structured Shortcut selector (Modifier 1 + optional Modifier 2 + searchable Primary Key),
//! mirroring v1 `ShortcutSelect.tsx` with real-time validation and `EventEmitter`.

use super::{make_select_state, SelectOption};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::Sizable;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Debug)]
pub struct ShortcutChangedEvent(pub String);

const MOD1_OPTIONS: &[(&str, &str)] = &[
    ("Alt", "Alt"),
    ("Ctrl", "Ctrl"),
    ("Shift", "Shift"),
    ("Win", "Win"),
    ("", "无修饰键"),
];

const MOD2_OPTIONS: &[(&str, &str)] = &[
    ("Shift", "Shift"),
    ("Ctrl", "Ctrl"),
    ("Alt", "Alt"),
    ("Win", "Win"),
];

fn primary_key_options() -> Vec<SelectOption<String>> {
    let mut out = Vec::with_capacity(64);
    for ch in 'A'..='Z' {
        let s = ch.to_string();
        out.push(SelectOption::new(s.clone(), s));
    }
    for ch in '0'..='9' {
        let s = ch.to_string();
        out.push(SelectOption::new(s.clone(), s));
    }
    for n in 1..=12 {
        let s = format!("F{n}");
        out.push(SelectOption::new(s.clone(), s));
    }
    for (val, label, hint) in [
        ("PrintScreen", "PrintScreen", "prtsc 截屏键"),
        ("Space", "Space (空格)", "space 空格"),
        ("Tab", "Tab", "tab"),
        ("Enter", "Enter (回车)", "return 回车"),
        ("Escape", "Escape (Esc)", "esc 退出"),
        ("Insert", "Insert", "ins"),
        ("Delete", "Delete", "del 删除"),
        ("Home", "Home", "home"),
        ("End", "End", "end"),
        ("PageUp", "PageUp", "pgup"),
        ("PageDown", "PageDown", "pgdn"),
        ("Up", "Up (↑)", "arrow up 上"),
        ("Down", "Down (↓)", "arrow down 下"),
        ("Left", "Left (←)", "arrow left 左"),
        ("Right", "Right (→)", "arrow right 右"),
    ] {
        out.push(SelectOption::new(label, val.to_string()).with_hint(hint));
    }
    out
}

fn is_function_or_special_standalone(key: &str) -> bool {
    key.eq_ignore_ascii_case("PrintScreen")
        || (key.starts_with('F')
            && key.len() >= 2
            && key[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)))
}

fn normalize_mod(raw: &str) -> &'static str {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("ctrl") || t.eq_ignore_ascii_case("control") {
        "Ctrl"
    } else if t.eq_ignore_ascii_case("alt") {
        "Alt"
    } else if t.eq_ignore_ascii_case("shift") {
        "Shift"
    } else if t.eq_ignore_ascii_case("win")
        || t.eq_ignore_ascii_case("super")
        || t.eq_ignore_ascii_case("meta")
    {
        "Win"
    } else {
        ""
    }
}

fn parse_shortcut(raw: &str) -> (String, Option<String>, String) {
    let parts: Vec<&str> = raw
        .split('+')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return ("Alt".into(), None, "A".into());
    }
    let mut mods: Vec<String> = Vec::new();
    let mut key = String::new();
    for p in parts {
        let m = normalize_mod(p);
        if !m.is_empty() {
            if !mods.iter().any(|x| x == m) && mods.len() < 2 {
                mods.push(m.to_string());
            }
        } else {
            key = if p.len() == 1 {
                p.to_ascii_uppercase()
            } else {
                p.to_string()
            };
        }
    }
    if key.is_empty() {
        key = "A".into();
    }
    let m1 = mods.first().cloned().unwrap_or_default();
    let m2 = mods.get(1).cloned();
    (m1, m2, key)
}

pub struct ShortcutSelect {
    mod1: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    mod2: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    key: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    has_mod2: bool,
    validation_error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ShortcutChangedEvent> for ShortcutSelect {}

impl ShortcutSelect {
    pub fn new(initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (m1, m2, key_val) = parse_shortcut(initial);
        let has_mod2 = m2.is_some();
        let m2_val = m2.unwrap_or_else(|| if m1 == "Shift" { "Ctrl".into() } else { "Shift".into() });

        let mod1_opts: Vec<_> = MOD1_OPTIONS
            .iter()
            .map(|(v, l)| SelectOption::new(*l, (*v).to_string()))
            .collect();
        let mod2_opts: Vec<_> = MOD2_OPTIONS
            .iter()
            .map(|(v, l)| SelectOption::new(*l, (*v).to_string()))
            .collect();
        let key_opts = primary_key_options();

        let mod1 = make_select_state(mod1_opts, &m1, false, window, cx);
        let mod2 = make_select_state(mod2_opts, &m2_val, false, window, cx);
        let key = make_select_state(key_opts, &key_val, true, window, cx);

        let sub1 = cx.subscribe_in(&mod1, window, |this, _, _: &SelectEvent<_>, _, cx| {
            this.try_emit(cx);
        });
        let sub2 = cx.subscribe_in(&mod2, window, |this, _, _: &SelectEvent<_>, _, cx| {
            this.try_emit(cx);
        });
        let sub3 = cx.subscribe_in(&key, window, |this, _, _: &SelectEvent<_>, _, cx| {
            this.try_emit(cx);
        });

        Self {
            mod1,
            mod2,
            key,
            has_mod2,
            validation_error: None,
            _subs: vec![sub1, sub2, sub3],
        }
    }

    pub fn set_value(&mut self, shortcut: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (m1, m2, key_val) = parse_shortcut(shortcut);
        self.has_mod2 = m2.is_some();
        let m2_val = m2.unwrap_or_else(|| if m1 == "Shift" { "Ctrl".into() } else { "Shift".into() });
        self.mod1.update(cx, |s, cx| s.set_selected_value(&m1, window, cx));
        self.mod2.update(cx, |s, cx| s.set_selected_value(&m2_val, window, cx));
        self.key.update(cx, |s, cx| s.set_selected_value(&key_val, window, cx));
        self.validation_error = None;
        cx.notify();
    }

    fn current_parts(&self, cx: &App) -> (String, Option<String>, String) {
        let m1 = self
            .mod1
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let m2 = if self.has_mod2 && !m1.is_empty() {
            self.mod2.read(cx).selected_value().cloned()
        } else {
            None
        };
        let key = self
            .key
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "A".into());
        (m1, m2, key)
    }

    fn try_emit(&mut self, cx: &mut Context<Self>) {
        let (m1, m2, key) = self.current_parts(cx);
        if m1.is_empty() && !is_function_or_special_standalone(&key) {
            self.validation_error = Some("非功能键需搭配修饰键".into());
            cx.notify();
            return;
        }
        if let Some(ref m2v) = m2 {
            if !m1.is_empty() && m1.eq_ignore_ascii_case(m2v) {
                self.validation_error = Some("修饰键重复".into());
                cx.notify();
                return;
            }
        }
        self.validation_error = None;
        let mut parts = Vec::new();
        if !m1.is_empty() {
            parts.push(m1);
        }
        if let Some(m2v) = m2 {
            if !m2v.is_empty() {
                parts.push(m2v);
            }
        }
        parts.push(key);
        cx.emit(ShortcutChangedEvent(parts.join("+")));
        cx.notify();
    }
}

impl Render for ShortcutSelect {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m1_empty = self
            .mod1
            .read(cx)
            .selected_value()
            .map(|s| s.is_empty())
            .unwrap_or(false);
        let has_mod2 = self.has_mod2 && !m1_empty;

        let mut row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(div().w(px(96.0)).child(Select::new(&self.mod1).small()));

        if !m1_empty {
            if has_mod2 {
                row = row
                    .child(div().text_xs().text_color(rgb(0x888888)).child("+"))
                    .child(div().w(px(88.0)).child(Select::new(&self.mod2).small()))
                    .child(
                        Button::new("sc-del-m2")
                            .xsmall()
                            .icon(IconName::Minus)
                            .tooltip("移除第二修饰键")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.has_mod2 = false;
                                this.try_emit(cx);
                            })),
                    );
            } else {
                row = row.child(
                    Button::new("sc-add-m2")
                        .xsmall()
                        .icon(IconName::Plus)
                        .tooltip("添加第二修饰键（如 Ctrl+Shift）")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let m1 = this
                                .mod1
                                .read(cx)
                                .selected_value()
                                .cloned()
                                .unwrap_or_default();
                            let default_m2 = if m1 == "Shift" {
                                "Ctrl".to_string()
                            } else {
                                "Shift".to_string()
                            };
                            this.mod2
                                .update(cx, |s, cx| s.set_selected_value(&default_m2, window, cx));
                            this.has_mod2 = true;
                            this.try_emit(cx);
                        })),
                );
            }
            row = row.child(div().text_xs().text_color(rgb(0x888888)).child("+"));
        }

        row = row.child(
            div().w(px(124.0)).child(
                Select::new(&self.key)
                    .small()
                    .search_placeholder("搜索按键…")
                    .highlight_matches(true),
            ),
        );

        let err = self.validation_error.clone();
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(row)
            .when_some(err, |d, msg| {
                d.child(div().text_size(px(11.0)).text_color(rgb(0xef4444)).child(msg))
            })
    }
}
