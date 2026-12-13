use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_F1,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST,
    IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// 某台显示器的工作区物理像素边界与 DPI 缩放比。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub scale_factor: f32,
}

impl WorkArea {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(1)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(1)
    }
}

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
        let insert_after = if topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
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

/// 精确定位并显示置顶工具浮窗（物理像素坐标，补设 `WS_EX_TOOLWINDOW` / `WS_EX_TOPMOST`）。
pub fn position_tool_window(
    hwnd_raw: isize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    topmost: bool,
    exclude_from_capture: bool,
) -> Result<(), String> {
    apply_tool_window(hwnd_raw, topmost, exclude_from_capture)?;
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    unsafe {
        SetWindowPos(
            hwnd,
            Some(insert_after),
            x,
            y,
            width.max(1),
            height.max(1),
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )
        .map_err(|e| format!("定位工具浮窗失败：{e}"))?;
        let _activated = SetForegroundWindow(hwnd);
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

/// 隐藏窗口到系统托盘（不销毁窗口实体）。
pub fn hide_window(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let _prev = ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

/// 显示（必要时取消最小化）并前置唤醒指定窗口。
pub fn bring_to_front(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let cmd = if IsIconic(hwnd).as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _prev = ShowWindow(hwnd, cmd);
        let _activated = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// 获取当前鼠标光标的物理屏幕坐标。
pub fn cursor_screen_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        (pt.x, pt.y)
    } else {
        (0, 0)
    }
}

/// 查询包含 `(screen_x, screen_y)` 的显示器工作区（去除任务栏）及 DPI 缩放比。
pub fn monitor_work_area_at(screen_x: i32, screen_y: i32) -> WorkArea {
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: screen_x,
                y: screen_y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x >= 48
        {
            dpi_x as f32 / 96.0
        } else {
            1.0
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let r = info.rcWork;
            WorkArea {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
                scale_factor: scale,
            }
        } else {
            WorkArea {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
                scale_factor: scale,
            }
        }
    }
}

/// 返回浮窗的物理像素 `(x, y, width, height)`；超大尺寸先缩小至工作区：
/// - 优先贴近光标右侧/下方弹出；若右侧或底边溢出（例如右下角任务栏托盘），自动向左侧/上方翻转；
/// - 最终严格钳制在显示器工作区 `[work_left, work_right - popup_w]` × `[work_top, work_bottom - popup_h]` 内。
pub fn clamp_popup_rect(
    anchor_x: i32,
    anchor_y: i32,
    popup_w: i32,
    popup_h: i32,
    area: WorkArea,
) -> (i32, i32, i32, i32) {
    let margin = 8
        .min((area.right.saturating_sub(area.left).max(1) - 1) / 2)
        .min((area.bottom.saturating_sub(area.top).max(1) - 1) / 2);
    let w = popup_w.max(1).min(
        area.right
            .saturating_sub(area.left)
            .saturating_sub(margin * 2)
            .max(1),
    );
    let h = popup_h.max(1).min(
        area.bottom
            .saturating_sub(area.top)
            .saturating_sub(margin * 2)
            .max(1),
    );

    let min_x = area.left + margin;
    let max_x = (area.right - margin - w).max(min_x);
    let min_y = area.top + margin;
    let max_y = (area.bottom - margin - h).max(min_y);

    let mut x = anchor_x;
    if x + w > area.right - margin {
        x = anchor_x - w;
    }
    let mut y = anchor_y;
    if y + h > area.bottom - margin {
        y = anchor_y - h;
    }

    (x.clamp(min_x, max_x), y.clamp(min_y, max_y), w, h)
}

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn wide_z(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 读取当前用户开机自启状态（`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`）。
pub fn autostart_enabled(app_name: &str) -> bool {
    let mut key = HKEY::default();
    let open_ok =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, None, KEY_READ, &mut key) }.is_ok();
    if !open_ok {
        return false;
    }
    let name_w = wide_z(app_name);
    let mut size = 0u32;
    let exists = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
    }
    .is_ok()
        && size > 2;
    unsafe {
        if let Err(err) = RegCloseKey(key).ok() {
            tracing::warn!(?err, "RegCloseKey failed");
        }
    }
    exists
}

/// 设置或取消当前用户开机自启。
pub fn set_autostart(app_name: &str, enabled: bool) -> Result<(), String> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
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
    .map_err(|e| format!("打开开机自启注册表项失败：{e}"))?;

    let name_w = wide_z(app_name);
    let result = if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
        let quoted = format!("\"{}\"", exe.display());
        let val_w = wide_z(&quoted);
        let bytes =
            unsafe { std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2) };
        unsafe { RegSetValueExW(key, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(bytes)) }
    } else {
        unsafe { RegDeleteValueW(key, PCWSTR(name_w.as_ptr())) }
    };

    unsafe {
        if let Err(err) = RegCloseKey(key).ok() {
            tracing::warn!(?err, "RegCloseKey failed");
        }
    }
    if !enabled && result.0 == 2 {
        return Ok(());
    }
    result
        .ok()
        .map_err(|e| format!("更新开机自启设置失败：{e}"))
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
    fn oversized_popup_shrinks_to_work_area() {
        let area = WorkArea {
            left: -800,
            top: 0,
            right: 0,
            bottom: 600,
            scale_factor: 1.5,
        };
        let (x, y, w, h) = clamp_popup_rect(-10, 590, 1200, 900, area);
        assert_eq!((x, y, w, h), (-792, 8, 784, 584));
        assert!(x + w <= area.right && y + h <= area.bottom);
        let tiny = WorkArea {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
            scale_factor: 1.0,
        };
        assert_eq!(clamp_popup_rect(0, 0, 100, 100, tiny), (0, 0, 1, 1));
    }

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

    #[test]
    fn tray_popup_clamps_within_monitor_work_area_and_flips_at_edges() {
        let area = WorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
            scale_factor: 1.0,
        };
        // 右下角托盘点击（接近任务栏）：向左、向上翻转并保留 8px 屏幕边缘留白
        let (x, y, _, _) = clamp_popup_rect(1900, 1035, 220, 260, area);
        assert!(x >= area.left + 8 && x + 220 <= area.right - 8);
        assert!(y >= area.top + 8 && y + 260 <= area.bottom - 8);
        assert_eq!(x, 1900 - 220);
        assert_eq!(y, area.bottom - 8 - 260);

        // 左上角越界：钳制到留白边缘
        let (x2, y2, _, _) = clamp_popup_rect(-20, -10, 220, 260, area);
        assert_eq!((x2, y2), (8, 8));

        // 多屏负坐标副屏（左侧屏）同样严格限制在副屏工作区内
        let left_screen = WorkArea {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
            scale_factor: 1.25,
        };
        let (x3, y3, _, _) = clamp_popup_rect(-20, 1070, 240, 260, left_screen);
        assert!(x3 >= left_screen.left + 8 && x3 + 240 <= left_screen.right - 8);
        assert!(y3 >= left_screen.top + 8 && y3 + 260 <= left_screen.bottom - 8);
    }
}
