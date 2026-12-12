use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_F1,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, SW_RESTORE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WDA_EXCLUDEFROMCAPTURE, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

fn hwnd_from_raw(hwnd_raw: isize) -> Result<HWND, String> {
    if hwnd_raw == 0 {
        return Err("无效的 Win32 窗口句柄".into());
    }
    Ok(HWND(hwnd_raw as *mut std::ffi::c_void))
}

/// 为轻量工具浮窗补设 `WS_EX_TOOLWINDOW`（避免出现在任务栏与 Alt+Tab），可选置顶与防录屏捕获。
pub fn apply_tool_window(
    hwnd_raw: isize,
    topmost: bool,
    exclude_from_capture: bool,
) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut next = (ex & !(WS_EX_APPWINDOW.0 as isize)) | (WS_EX_TOOLWINDOW.0 as isize);
        if topmost {
            next |= WS_EX_TOPMOST.0 as isize;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .map_err(|e| format!("更新工具浮窗样式失败：{e}"))?;
        if exclude_from_capture {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)
                .map_err(|e| format!("设置浮窗防录屏属性失败：{e}"))?;
        }
    }
    Ok(())
}

/// 将全屏截图遮罩窗设为无边框置顶工具窗并精确覆盖目标物理像素矩形。
pub fn apply_capture_overlay(
    hwnd_raw: isize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    if width <= 0 || height <= 0 {
        return Err("截图遮罩窗尺寸无效".into());
    }
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let style = (WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN).0 as isize;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next_ex = (ex & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )
        .map_err(|e| format!("设置截图遮罩窗几何失败：{e}"))?;
        let _activated = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// 恢复并前置唤醒指定窗口。
pub fn bring_to_front(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let _prev = ShowWindow(hwnd, SW_RESTORE);
        let _activated = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// 解析配置中的快捷键字符串（例如 `"Control+1"`、`"Alt+Shift+R"`、`"Ctrl+Alt+O"`）。
pub fn parse_hotkey_spec(spec: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut vk: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            return None;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            other => {
                if vk.is_some() {
                    return None;
                }
                vk = parse_virtual_key(other);
                if vk.is_none() {
                    return None;
                }
            }
        }
    }

    let key = vk?;
    if mods.0 == 0 && !(VK_F1.0 as u32..=(VK_F1.0 as u32 + 11)).contains(&key) {
        return None;
    }
    Some((mods, key))
}

fn parse_virtual_key(token: &str) -> Option<u32> {
    if token.len() == 1 {
        let ch = token.as_bytes()[0].to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
    }
    if let Some(rest) = token.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(VK_F1.0 as u32 + (n - 1));
            }
        }
    }
    match token {
        "printscreen" | "prtsc" => Some(0x2C),
        "space" => Some(0x20),
        "insert" => Some(0x2D),
        "delete" => Some(0x2E),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkey_specs() {
        let (mods, key) = parse_hotkey_spec("Control+1").unwrap();
        assert_eq!(mods, MOD_CONTROL);
        assert_eq!(key, b'1' as u32);

        let (mods, key) = parse_hotkey_spec("Ctrl+Shift+R").unwrap();
        assert_eq!(mods, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(key, b'R' as u32);

        let (mods, key) = parse_hotkey_spec("F4").unwrap();
        assert_eq!(mods, HOT_KEY_MODIFIERS(0));
        assert_eq!(key, VK_F1.0 as u32 + 3);

        assert!(parse_hotkey_spec("").is_none());
        assert!(parse_hotkey_spec("A").is_none());
    }
}
