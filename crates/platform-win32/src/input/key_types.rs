use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyCode {
    Disabled,
    CapsLock,
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    Alt,
    AltRight,
    AltGr,
    MetaLeft,
    MetaRight,
    Tab,
    Escape,
    Space,
    Return,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Kp0,
    Kp1,
    Kp2,
    Kp3,
    Kp4,
    Kp5,
    Kp6,
    Kp7,
    Kp8,
    Kp9,
}

impl KeyCode {
    pub fn code(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::CapsLock => "CapsLock",
            Self::ShiftLeft => "ShiftLeft",
            Self::ShiftRight => "ShiftRight",
            Self::ControlLeft => "ControlLeft",
            Self::ControlRight => "ControlRight",
            Self::Alt => "Alt",
            Self::AltRight => "AltRight",
            Self::AltGr => "AltGr",
            Self::MetaLeft => "MetaLeft",
            Self::MetaRight => "MetaRight",
            Self::Tab => "Tab",
            Self::Escape => "Escape",
            Self::Space => "Space",
            Self::Return => "Return",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Insert => "Insert",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::KeyA => "KeyA",
            Self::KeyB => "KeyB",
            Self::KeyC => "KeyC",
            Self::KeyD => "KeyD",
            Self::KeyE => "KeyE",
            Self::KeyF => "KeyF",
            Self::KeyG => "KeyG",
            Self::KeyH => "KeyH",
            Self::KeyI => "KeyI",
            Self::KeyJ => "KeyJ",
            Self::KeyK => "KeyK",
            Self::KeyL => "KeyL",
            Self::KeyM => "KeyM",
            Self::KeyN => "KeyN",
            Self::KeyO => "KeyO",
            Self::KeyP => "KeyP",
            Self::KeyQ => "KeyQ",
            Self::KeyR => "KeyR",
            Self::KeyS => "KeyS",
            Self::KeyT => "KeyT",
            Self::KeyU => "KeyU",
            Self::KeyV => "KeyV",
            Self::KeyW => "KeyW",
            Self::KeyX => "KeyX",
            Self::KeyY => "KeyY",
            Self::KeyZ => "KeyZ",
            Self::Num0 => "Num0",
            Self::Num1 => "Num1",
            Self::Num2 => "Num2",
            Self::Num3 => "Num3",
            Self::Num4 => "Num4",
            Self::Num5 => "Num5",
            Self::Num6 => "Num6",
            Self::Num7 => "Num7",
            Self::Num8 => "Num8",
            Self::Num9 => "Num9",
            Self::ArrowUp => "ArrowUp",
            Self::ArrowDown => "ArrowDown",
            Self::ArrowLeft => "ArrowLeft",
            Self::ArrowRight => "ArrowRight",
            Self::Kp0 => "Kp0",
            Self::Kp1 => "Kp1",
            Self::Kp2 => "Kp2",
            Self::Kp3 => "Kp3",
            Self::Kp4 => "Kp4",
            Self::Kp5 => "Kp5",
            Self::Kp6 => "Kp6",
            Self::Kp7 => "Kp7",
            Self::Kp8 => "Kp8",
            Self::Kp9 => "Kp9",
        }
    }

    pub fn vk(self) -> u16 {
        match self {
            Self::Disabled => 0,
            Self::Backspace => 0x08,
            Self::Tab => 0x09,
            Self::Return => 0x0D,
            Self::ShiftLeft => 0xA0,
            Self::ShiftRight => 0xA1,
            Self::ControlLeft => 0xA2,
            Self::ControlRight => 0xA3,
            Self::Alt => 0xA4,
            Self::AltRight => 0xA5,
            Self::AltGr => 0xA5,
            Self::CapsLock => 0x14,
            Self::Escape => 0x1B,
            Self::Space => 0x20,
            Self::PageUp => 0x21,
            Self::PageDown => 0x22,
            Self::End => 0x23,
            Self::Home => 0x24,
            Self::ArrowLeft => 0x25,
            Self::ArrowUp => 0x26,
            Self::ArrowRight => 0x27,
            Self::ArrowDown => 0x28,
            Self::Insert => 0x2D,
            Self::Delete => 0x2E,
            Self::Num0 => 0x30,
            Self::Num1 => 0x31,
            Self::Num2 => 0x32,
            Self::Num3 => 0x33,
            Self::Num4 => 0x34,
            Self::Num5 => 0x35,
            Self::Num6 => 0x36,
            Self::Num7 => 0x37,
            Self::Num8 => 0x38,
            Self::Num9 => 0x39,
            Self::KeyA => 0x41,
            Self::KeyB => 0x42,
            Self::KeyC => 0x43,
            Self::KeyD => 0x44,
            Self::KeyE => 0x45,
            Self::KeyF => 0x46,
            Self::KeyG => 0x47,
            Self::KeyH => 0x48,
            Self::KeyI => 0x49,
            Self::KeyJ => 0x4A,
            Self::KeyK => 0x4B,
            Self::KeyL => 0x4C,
            Self::KeyM => 0x4D,
            Self::KeyN => 0x4E,
            Self::KeyO => 0x4F,
            Self::KeyP => 0x50,
            Self::KeyQ => 0x51,
            Self::KeyR => 0x52,
            Self::KeyS => 0x53,
            Self::KeyT => 0x54,
            Self::KeyU => 0x55,
            Self::KeyV => 0x56,
            Self::KeyW => 0x57,
            Self::KeyX => 0x58,
            Self::KeyY => 0x59,
            Self::KeyZ => 0x5A,
            Self::MetaLeft => 0x5B,
            Self::MetaRight => 0x5C,
            Self::Kp0 => 0x60,
            Self::Kp1 => 0x61,
            Self::Kp2 => 0x62,
            Self::Kp3 => 0x63,
            Self::Kp4 => 0x64,
            Self::Kp5 => 0x65,
            Self::Kp6 => 0x66,
            Self::Kp7 => 0x67,
            Self::Kp8 => 0x68,
            Self::Kp9 => 0x69,
            Self::F1 => 0x70,
            Self::F2 => 0x71,
            Self::F3 => 0x72,
            Self::F4 => 0x73,
            Self::F5 => 0x74,
            Self::F6 => 0x75,
            Self::F7 => 0x76,
            Self::F8 => 0x77,
            Self::F9 => 0x78,
            Self::F10 => 0x79,
            Self::F11 => 0x7A,
            Self::F12 => 0x7B,
        }
    }

    pub fn is_extended(self) -> bool {
        matches!(
            self,
            Self::ControlRight
                | Self::AltRight
                | Self::AltGr
                | Self::MetaLeft
                | Self::MetaRight
                | Self::Insert
                | Self::Delete
                | Self::Home
                | Self::End
                | Self::PageUp
                | Self::PageDown
                | Self::ArrowUp
                | Self::ArrowDown
                | Self::ArrowLeft
                | Self::ArrowRight
        )
    }

    /// 极简短键名（用于 Select 下拉项、已选值与规则表 Kbd 徽章）。
    pub fn short_label(self) -> &'static str {
        let raw = self.code();
        if let Some(letter) = raw.strip_prefix("Key") {
            return letter;
        }
        if let Some(digit) = raw.strip_prefix("Num") {
            return digit;
        }
        match self {
            Self::Disabled => "Disabled",
            Self::CapsLock => "CapsLock",
            Self::ShiftLeft => "左Shift",
            Self::ShiftRight => "右Shift",
            Self::ControlLeft => "左Ctrl",
            Self::ControlRight => "右Ctrl",
            Self::Alt => "左Alt",
            Self::AltRight => "右Alt",
            Self::AltGr => "AltGr",
            Self::MetaLeft => "左Win",
            Self::MetaRight => "右Win",
            Self::Tab => "Tab",
            Self::Escape => "Esc",
            Self::Space => "Space",
            Self::Return => "Enter",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Insert => "Insert",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PgUp",
            Self::PageDown => "PgDn",
            Self::ArrowUp => "Up",
            Self::ArrowDown => "Down",
            Self::ArrowLeft => "Left",
            Self::ArrowRight => "Right",
            Self::Kp0 => "KP0",
            Self::Kp1 => "KP1",
            Self::Kp2 => "KP2",
            Self::Kp3 => "KP3",
            Self::Kp4 => "KP4",
            Self::Kp5 => "KP5",
            Self::Kp6 => "KP6",
            Self::Kp7 => "KP7",
            Self::Kp8 => "KP8",
            Self::Kp9 => "KP9",
            _ => raw,
        }
    }

    /// 常见搜索别名（用于可搜索 Select 保留英文全称与中文俗称匹配）。
    pub fn search_aliases(self) -> &'static [&'static str] {
        match self {
            Self::Disabled => &["disabled", "none", "off", "禁用"],
            Self::CapsLock => &["capslock", "caps", "caps lock", "大写", "大写锁定"],
            Self::ShiftLeft => &["lshift", "shift", "left shift", "shiftleft", "左shift", "左"],
            Self::ShiftRight => &["rshift", "shift", "right shift", "shiftright", "右shift", "右"],
            Self::ControlLeft => &["lctrl", "ctrl", "control", "left ctrl", "controlleft", "左ctrl", "左"],
            Self::ControlRight => &["rctrl", "ctrl", "control", "right ctrl", "controlright", "右ctrl", "右"],
            Self::Alt => &["lalt", "alt", "left alt", "option", "左alt", "左"],
            Self::AltRight => &["ralt", "alt", "right alt", "altright", "右alt", "右"],
            Self::AltGr => &["altgr", "alt"],
            Self::MetaLeft => &["lwin", "win", "windows", "meta", "super", "cmd", "metaleft", "左win", "左"],
            Self::MetaRight => &["rwin", "win", "windows", "meta", "super", "cmd", "metaright", "右win", "右"],
            Self::Tab => &["tab", "制表"],
            Self::Escape => &["esc", "escape", "退出"],
            Self::Space => &["space", "spacebar", "空格"],
            Self::Return => &["enter", "return", "ret", "回车"],
            Self::Backspace => &["backspace", "bs", "bksp", "退格"],
            Self::Delete => &["delete", "del", "删除"],
            Self::Insert => &["insert", "ins", "插入"],
            Self::Home => &["home", "行首"],
            Self::End => &["end", "行末"],
            Self::PageUp => &["pgup", "pageup", "page up", "上翻页"],
            Self::PageDown => &["pgdn", "pagedown", "page down", "下翻页"],
            Self::ArrowUp => &["up", "arrowup", "上", "方向上"],
            Self::ArrowDown => &["down", "arrowdown", "下", "方向下"],
            Self::ArrowLeft => &["left", "arrowleft", "左", "方向左"],
            Self::ArrowRight => &["right", "arrowright", "右", "方向右"],
            Self::Kp0 | Self::Kp1 | Self::Kp2 | Self::Kp3 | Self::Kp4 | Self::Kp5 | Self::Kp6
            | Self::Kp7 | Self::Kp8 | Self::Kp9 => &["numpad", "keypad", "kp", "小键盘"],
            _ => &[],
        }
    }

    /// 判断搜索关键词是否命中短键名、内部键码或常见别名。
    pub fn matches_query(self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if self.short_label().to_lowercase().contains(&q)
            || self.code().to_lowercase().contains(&q)
        {
            return true;
        }
        self.search_aliases()
            .iter()
            .any(|alias| alias.to_lowercase().contains(&q))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyMapping {
    pub id: String,
    pub source_key: KeyCode,
    pub target_key: KeyCode,
    pub enabled: bool,
}

pub fn parse_mappings_values(values: &[serde_json::Value]) -> Vec<KeyMapping> {
    values
        .iter()
        .filter_map(|v| serde_json::from_value::<KeyMapping>(v.clone()).ok())
        .collect()
}

pub fn serialize_mappings_values(mappings: &[KeyMapping]) -> Result<Vec<serde_json::Value>, String> {
    mappings
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("序列化按键映射失败：{e}"))
}

#[derive(Debug, Clone, Serialize)]
pub struct SupportedKey {
    pub code: KeyCode,
    pub label: &'static str,
    pub group: &'static str,
}

pub fn supported_keys() -> Vec<SupportedKey> {
    const KEYS: &[KeyCode] = &[
        KeyCode::Disabled,
        KeyCode::CapsLock,
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::Alt,
        KeyCode::AltRight,
        KeyCode::AltGr,
        KeyCode::MetaLeft,
        KeyCode::MetaRight,
        KeyCode::Tab,
        KeyCode::Escape,
        KeyCode::Space,
        KeyCode::Return,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
        KeyCode::Num0,
        KeyCode::Num1,
        KeyCode::Num2,
        KeyCode::Num3,
        KeyCode::Num4,
        KeyCode::Num5,
        KeyCode::Num6,
        KeyCode::Num7,
        KeyCode::Num8,
        KeyCode::Num9,
        KeyCode::ArrowUp,
        KeyCode::ArrowDown,
        KeyCode::ArrowLeft,
        KeyCode::ArrowRight,
        KeyCode::Kp0,
        KeyCode::Kp1,
        KeyCode::Kp2,
        KeyCode::Kp3,
        KeyCode::Kp4,
        KeyCode::Kp5,
        KeyCode::Kp6,
        KeyCode::Kp7,
        KeyCode::Kp8,
        KeyCode::Kp9,
    ];

    KEYS.iter()
        .copied()
        .map(|code| {
            let raw = code.code();
            let group = if raw.starts_with("Key") {
                "字母"
            } else if raw.starts_with("Num") {
                "数字"
            } else if raw.starts_with("Kp") {
                "数字键盘"
            } else if raw.starts_with('F') && raw[1..].chars().all(|char| char.is_ascii_digit()) {
                "功能键"
            } else {
                match code {
                    KeyCode::Disabled => "特殊操作",
                    KeyCode::ControlLeft
                    | KeyCode::ControlRight
                    | KeyCode::ShiftLeft
                    | KeyCode::ShiftRight
                    | KeyCode::Alt
                    | KeyCode::AltRight
                    | KeyCode::AltGr
                    | KeyCode::MetaLeft
                    | KeyCode::MetaRight => "修饰键",
                    KeyCode::CapsLock
                    | KeyCode::Tab
                    | KeyCode::Escape
                    | KeyCode::Space
                    | KeyCode::Return
                    | KeyCode::Backspace
                    | KeyCode::Delete
                    | KeyCode::Insert => "常用编辑键",
                    KeyCode::Home
                    | KeyCode::End
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::ArrowLeft
                    | KeyCode::ArrowRight => "方向与导航",
                    _ => "控制与导航",
                }
            };
            SupportedKey {
                code,
                label: code.short_label(),
                group,
            }
        })
        .collect()
}

#[cfg(test)]
mod display_tests {
    use super::*;
    #[test]
    fn mapping_names_use_compact_short_labels_and_support_alias_search() {
        let keys = supported_keys();
        for (code, expected, group) in [
            (KeyCode::Escape, "Esc", "常用编辑键"),
            (KeyCode::KeyG, "G", "字母"),
            (KeyCode::KeyA, "A", "字母"),
            (KeyCode::Num0, "0", "数字"),
            (KeyCode::CapsLock, "CapsLock", "常用编辑键"),
            (KeyCode::Tab, "Tab", "常用编辑键"),
            (KeyCode::Space, "Space", "常用编辑键"),
            (KeyCode::Return, "Enter", "常用编辑键"),
            (KeyCode::ControlLeft, "左Ctrl", "修饰键"),
            (KeyCode::ControlRight, "右Ctrl", "修饰键"),
            (KeyCode::Alt, "左Alt", "修饰键"),
            (KeyCode::AltRight, "右Alt", "修饰键"),
            (KeyCode::ShiftLeft, "左Shift", "修饰键"),
            (KeyCode::ShiftRight, "右Shift", "修饰键"),
            (KeyCode::MetaLeft, "左Win", "修饰键"),
            (KeyCode::MetaRight, "右Win", "修饰键"),
            (KeyCode::F1, "F1", "功能键"),
            (KeyCode::F12, "F12", "功能键"),
            (KeyCode::PageUp, "PgUp", "方向与导航"),
            (KeyCode::ArrowUp, "Up", "方向与导航"),
            (KeyCode::Disabled, "Disabled", "特殊操作"),
        ] {
            let key = keys.iter().find(|key| key.code == code).unwrap();
            assert_eq!(key.label, expected);
            assert_eq!(key.group, group);
        }
        assert_eq!(KeyCode::ControlLeft.code(), "ControlLeft");
        assert!(KeyCode::Escape.matches_query("escape"));
        assert!(KeyCode::Escape.matches_query("ESC"));
        assert!(KeyCode::ControlLeft.matches_query("ctrl"));
        assert!(KeyCode::ControlLeft.matches_query("control"));
        assert!(KeyCode::Return.matches_query("return"));
        assert!(KeyCode::Return.matches_query("enter"));
        assert!(KeyCode::CapsLock.matches_query("caps"));
        assert!(KeyCode::MetaLeft.matches_query("win"));
        assert!(!KeyCode::KeyG.matches_query("escape"));
    }
}
