//! Windows Keyboard Layout\Scancode Map support.  Unlike a low-level hook this
//! is consumed by the keyboard driver after the next sign-in and remains active
//! when DockMapper is not running.
use crate::KeyMapping;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use windows::{
    Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE,
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW,
    },
    core::w,
};

const KEYBOARD_LAYOUT: windows::core::PCWSTR =
    w!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout");
const VALUE_NAME: windows::core::PCWSTR = w!("Scancode Map");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanCode(pub u16);

impl ScanCode {
    pub fn bytes(self) -> [u8; 2] {
        self.0.to_le_bytes()
    }
}

pub fn scan_code(code: crate::KeyCode) -> Option<ScanCode> {
    use crate::KeyCode::*;
    Some(ScanCode(match code {
        Disabled => 0,
        Backspace => 0x0e,
        Tab => 0x0f,
        Return => 0x1c,
        Escape => 0x01,
        Space => 0x39,
        CapsLock => 0x3a,
        ShiftLeft => 0x2a,
        ShiftRight => 0x36,
        ControlLeft => 0x1d,
        ControlRight => 0xe01d,
        Alt => 0x38,
        AltRight => 0xe038,
        MetaLeft => 0xe05b,
        MetaRight => 0xe05c,
        Insert => 0xe052,
        Delete => 0xe053,
        Home => 0xe047,
        End => 0xe04f,
        PageUp => 0xe049,
        PageDown => 0xe051,
        ArrowUp => 0xe048,
        ArrowDown => 0xe050,
        ArrowLeft => 0xe04b,
        ArrowRight => 0xe04d,
        F1 => 0x3b,
        F2 => 0x3c,
        F3 => 0x3d,
        F4 => 0x3e,
        F5 => 0x3f,
        F6 => 0x40,
        F7 => 0x41,
        F8 => 0x42,
        F9 => 0x43,
        F10 => 0x44,
        F11 => 0x57,
        F12 => 0x58,
        KeyA => 0x1e,
        KeyB => 0x30,
        KeyC => 0x2e,
        KeyD => 0x20,
        KeyE => 0x12,
        KeyF => 0x21,
        KeyG => 0x22,
        KeyH => 0x23,
        KeyI => 0x17,
        KeyJ => 0x24,
        KeyK => 0x25,
        KeyL => 0x26,
        KeyM => 0x32,
        KeyN => 0x31,
        KeyO => 0x18,
        KeyP => 0x19,
        KeyQ => 0x10,
        KeyR => 0x13,
        KeyS => 0x1f,
        KeyT => 0x14,
        KeyU => 0x16,
        KeyV => 0x2f,
        KeyW => 0x11,
        KeyX => 0x2d,
        KeyY => 0x15,
        KeyZ => 0x2c,
        Num1 => 0x02,
        Num2 => 0x03,
        Num3 => 0x04,
        Num4 => 0x05,
        Num5 => 0x06,
        Num6 => 0x07,
        Num7 => 0x08,
        Num8 => 0x09,
        Num9 => 0x0a,
        Num0 => 0x0b,
        Kp0 => 0x52,
        Kp1 => 0x4f,
        Kp2 => 0x50,
        Kp3 => 0x51,
        Kp4 => 0x4b,
        Kp5 => 0x4c,
        Kp6 => 0x4d,
        Kp7 => 0x47,
        Kp8 => 0x48,
        Kp9 => 0x49,
        // Preserve the legacy AltGr identifier as unsupported combination semantics.
        // Ordinary physical right Alt is represented separately by AltRight (E0 38).
        AltGr => return None,
    }))
}

pub fn validate_rules(mappings: &[KeyMapping]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for mapping in mappings {
        if mapping.source_key == crate::KeyCode::Disabled {
            return Err("源按键不能为禁用".into());
        }
        let source = scan_code(mapping.source_key)
            .ok_or("源按键不支持系统映射")?
            .0;
        let target = scan_code(mapping.target_key)
            .ok_or("目标按键不支持系统映射")?
            .0;
        if source == target {
            return Err("源按键和目标按键不能相同".into());
        }
        if !seen.insert(source) {
            return Err("存在重复源按键".into());
        }
    }
    Ok(())
}

pub fn encode(mappings: &[KeyMapping]) -> Result<Vec<u8>, String> {
    let enabled: Vec<_> = mappings.iter().filter(|item| item.enabled).collect();
    let mut seen = std::collections::HashSet::new();
    let mut value = vec![0; 8];
    value.extend_from_slice(&((enabled.len() as u32) + 1).to_le_bytes());
    for item in enabled {
        let source = scan_code(item.source_key)
            .ok_or_else(|| format!("{} 不支持系统扫描码映射", item.source_key.code()))?;
        if source.0 == 0 {
            return Err("源按键不能设为禁用".into());
        }
        let target = scan_code(item.target_key)
            .ok_or_else(|| format!("{} 不支持系统扫描码映射", item.target_key.code()))?;
        if source == target {
            return Err(format!("规则 {} 的源按键和目标按键相同", item.id));
        }
        if !seen.insert(source.0) {
            return Err(format!("存在重复源按键：{}", item.source_key.code()));
        }
        value.extend_from_slice(&target.bytes());
        value.extend_from_slice(&source.bytes());
    }
    value.extend_from_slice(&[0, 0, 0, 0]);
    Ok(value)
}

fn open(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Result<HKEY, String> {
    let mut key = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, KEYBOARD_LAYOUT, None, access, &mut key) }
        .ok()
        .map_err(|error| error.to_string())?;
    Ok(key)
}

pub fn read() -> Result<Option<Vec<u8>>, String> {
    let key = open(KEY_READ)?;
    let result = (|| {
        let mut size = 0;
        let mut kind = REG_BINARY;
        let result = unsafe {
            RegQueryValueExW(
                key,
                VALUE_NAME,
                None,
                Some(&mut kind),
                None,
                Some(&mut size),
            )
        };
        if result.0 == 2 {
            return Ok(None);
        }
        result.ok().map_err(|error| error.to_string())?;
        if kind != REG_BINARY {
            return Err("Scancode Map 类型异常，不能视为没有映射；请先检查注册表值类型".into());
        }
        if size > 1024 * 1024 {
            return Err("Scancode Map 超出可读取范围，请核对系统映射".into());
        }
        let mut bytes = vec![0; size as usize];
        unsafe {
            RegQueryValueExW(
                key,
                VALUE_NAME,
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut size),
            )
        }
        .ok()
        .map_err(|error| error.to_string())?;
        if kind != REG_BINARY {
            return Err("系统映射在读取期间发生变化，请刷新后重试".into());
        }
        bytes.truncate(size as usize);
        Ok(Some(bytes))
    })();
    unsafe {
        if let Err(error) = RegCloseKey(key).ok() {
            tracing::warn!(?error, "RegCloseKey failed");
        }
    }
    result
}

pub fn write(value: Option<&[u8]>) -> Result<(), String> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            KEYBOARD_LAYOUT,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
    }
    .ok()
    .map_err(|error| error.to_string())?;
    let result = unsafe {
        match value {
            Some(bytes) => RegSetValueExW(key, VALUE_NAME, None, REG_BINARY, Some(bytes)),
            None => RegDeleteValueW(key, VALUE_NAME),
        }
    };
    unsafe {
        if let Err(error) = RegCloseKey(key).ok() {
            tracing::warn!(?error, "RegCloseKey failed");
        }
    }
    if value.is_none() && result.0 == 2 {
        return Ok(());
    }
    result.ok().map_err(|error| error.to_string())
}

pub fn backup_encode(value: Option<&[u8]>) -> Option<String> {
    value.map(|bytes| BASE64.encode(bytes))
}
pub fn backup_decode(value: Option<&str>) -> Result<Option<Vec<u8>>, String> {
    match value {
        None => Ok(None),
        Some(value) => BASE64
            .decode(value)
            .map(Some)
            .map_err(|error| error.to_string()),
    }
}

/// 将注册表 `Scancode Map` 原始字节解析为 `(源扫描码, 目标扫描码)` 列表。
pub fn decode_pairs(bytes: &[u8]) -> Vec<(ScanCode, ScanCode)> {
    if bytes.len() < 16 {
        return Vec::new();
    }
    let count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let max_entries = count.saturating_sub(1);
    let mut out = Vec::new();
    for i in 0..max_entries {
        let offset = 12 + i * 4;
        if offset + 4 > bytes.len() {
            break;
        }
        let target = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let source = u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]);
        if source == 0 && target == 0 {
            break;
        }
        out.push((ScanCode(source), ScanCode(target)));
    }
    out
}

/// 根据扫描码反查对应的 `KeyCode`。
pub fn key_code_from_scan_code(sc: ScanCode) -> Option<crate::KeyCode> {
    crate::input::key_types::supported_keys()
        .into_iter()
        .find(|k| scan_code(k.code) == Some(sc))
        .map(|k| k.code)
}

/// 将注册表 `Scancode Map` 原始字节格式化为人类可读的映射摘要（如 `CapsLock → Esc`）。
pub fn decode_summary(bytes: &[u8]) -> Vec<String> {
    decode_pairs(bytes)
        .into_iter()
        .map(|(src, dst)| {
            let src_name = key_code_from_scan_code(src)
                .map(|k| k.short_label().to_string())
                .unwrap_or_else(|| format!("0x{:04X}", src.0));
            let dst_name = key_code_from_scan_code(dst)
                .map(|k| k.short_label().to_string())
                .unwrap_or_else(|| format!("0x{:04X}", dst.0));
            format!("{src_name} → {dst_name}")
        })
        .collect()
}

/// 比较当前注册表 `Scancode Map` 与本地已启用规则集合是否一致（忽略顺序）。
pub fn registry_matches_local(raw: Option<&[u8]>, rules: &[KeyMapping]) -> bool {
    let mut local_pairs: Vec<(u16, u16)> = Vec::new();
    for rule in rules.iter().filter(|r| r.enabled) {
        let (Some(src), Some(dst)) = (scan_code(rule.source_key), scan_code(rule.target_key)) else {
            return false;
        };
        local_pairs.push((src.0, dst.0));
    }
    local_pairs.sort_unstable();

    let mut reg_pairs: Vec<(u16, u16)> = raw
        .map(|bytes| {
            decode_pairs(bytes)
                .into_iter()
                .map(|(s, d)| (s.0, d.0))
                .collect()
        })
        .unwrap_or_default();
    reg_pairs.sort_unstable();

    local_pairs == reg_pairs
}

/// 读取当前注册表 Scancode Map 存在状态、原始字节与本地备份目录是否存在恢复文件。
pub fn inspect_status(recovery_dir: &std::path::Path) -> Result<(Option<Vec<u8>>, bool), String> {
    let raw = read()?;
    let backup_available = std::fs::read_dir(recovery_dir)
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .any(|e| e.path().extension().is_some_and(|ext| ext == "json"))
        })
        .unwrap_or(false);
    Ok((raw, backup_available))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KeyCode;
    #[test]
    fn empty_registry_value_remains_distinct_from_missing_value_for_cleanup_confirmation() {
        assert_eq!(
            backup_decode(backup_encode(Some(&[])).as_deref()).unwrap(),
            Some(vec![])
        );
        assert_eq!(backup_decode(backup_encode(None).as_deref()).unwrap(), None);
        assert!(backup_decode(Some("invalid!")).is_err());
    }
    #[test]
    fn scancode_map_has_header_and_terminator() {
        let mapping = KeyMapping {
            id: "one".into(),
            source_key: KeyCode::CapsLock,
            target_key: KeyCode::Escape,
            enabled: true,
        };
        let bytes = encode(&[mapping]).unwrap();
        assert_eq!(&bytes[..8], &[0; 8]);
        assert_eq!(&bytes[8..12], &[2, 0, 0, 0]);
        assert_eq!(&bytes[12..16], &[1, 0, 0x3a, 0]);
        assert_eq!(&bytes[16..], &[0; 4]);
    }

    #[test]
    fn disabled_target_writes_zero_destination() {
        let mapping = KeyMapping {
            id: "disable-caps".into(),
            source_key: KeyCode::CapsLock,
            target_key: KeyCode::Disabled,
            enabled: true,
        };
        let bytes = encode(&[mapping]).unwrap();
        assert_eq!(&bytes[12..16], &[0, 0, 0x3a, 0]);
    }

    #[test]
    fn disabled_source_is_rejected() {
        let mapping = KeyMapping {
            id: "invalid".into(),
            source_key: KeyCode::Disabled,
            target_key: KeyCode::Escape,
            enabled: true,
        };
        assert!(encode(&[mapping]).is_err());
    }

    #[test]
    fn decode_pairs_summary_and_local_matching() {
        let m1 = KeyMapping {
            id: "caps-esc".into(),
            source_key: KeyCode::CapsLock,
            target_key: KeyCode::Escape,
            enabled: true,
        };
        let m2 = KeyMapping {
            id: "ralt-rc".into(),
            source_key: KeyCode::AltRight,
            target_key: KeyCode::ControlRight,
            enabled: true,
        };
        let disabled = KeyMapping {
            id: "off".into(),
            source_key: KeyCode::Tab,
            target_key: KeyCode::Space,
            enabled: false,
        };
        let bytes = encode(&[m1.clone(), m2.clone()]).unwrap();
        let pairs = decode_pairs(&bytes);
        assert_eq!(pairs.len(), 2);
        let summary = decode_summary(&bytes);
        assert_eq!(summary, vec!["CapsLock → Esc", "右Alt → 右Ctrl"]);
        // Order-insensitive and ignores disabled local rules.
        assert!(registry_matches_local(
            Some(&bytes),
            &[m2.clone(), disabled.clone(), m1.clone()]
        ));
        assert!(!registry_matches_local(Some(&bytes), &[m1]));
        assert!(registry_matches_local(None, &[disabled]));
        assert!(!registry_matches_local(Some(&bytes), &[]));
    }
}
