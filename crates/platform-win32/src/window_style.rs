use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_F1,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, GW_HWNDPREV, GWL_EXSTYLE, GWL_STYLE, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW,
    GetWindowRect, HICON, HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, ICON_SMALL, IDC_SIZEALL,
    IMAGE_ICON, IsIconic, IsWindowVisible, LR_DEFAULTCOLOR, LR_DEFAULTSIZE, LR_LOADFROMFILE,
    LR_SHARED, LoadCursorW, LoadImageW, LookupIconIdFromDirectoryEx, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW, SetCursor,
    SetCursorPos, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_SETICON, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

const EMBEDDED_APP_ICO: &[u8] = include_bytes!("../../../resources/icons/icon.ico");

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

/// 与采集工具浮窗的内描边一致，旧系统不支持时保留应用内边框。
pub fn round_capture_tool(hwnd_raw: isize) {
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    let Ok(hwnd) = hwnd_from_raw(hwnd_raw) else { return };
    let pref = DWMWCP_ROUND;
    if let Err(err) = unsafe {
        DwmSetWindowAttribute(
            hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, std::ptr::from_ref(&pref).cast(),
            std::mem::size_of_val(&pref) as u32,
        )
    } {
        tracing::debug!("系统未应用浮窗圆角：{err}");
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

/// 动态开关窗口的 `WDA_EXCLUDEFROMCAPTURE` 属性（用于长截图预览栏与录屏工具栏排除设置，L01/R01）。
pub fn set_window_exclude_from_capture(hwnd_raw: isize, exclude: bool) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        SetWindowDisplayAffinity(hwnd, affinity)
            .map_err(|e| format!("切换窗口防捕获属性失败：{e}"))?;
    }
    Ok(())
}

/// 向 Windows 内存管理器提示回收本进程当前未使用的堆与工作集物理页。
///
/// 仅在主窗口隐藏到托盘、截图窗口关闭或重型推理引擎卸载等低频时机调用，不阻塞常规渲染帧。
pub fn trim_process_working_set() {
    use windows::Win32::System::Memory::{
        GetProcessHeap, HEAP_FLAGS, HeapCompact, SETPROCESSWORKINGSETSIZEEX_FLAGS,
        SetProcessWorkingSetSizeEx,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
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
        // WM_DPICHANGED 可能同步应用 Windows 建议的缩放矩形，导致整张底图被拉伸。
        let mut actual = RECT::default();
        GetWindowRect(hwnd, &mut actual).map_err(|e| format!("读取截图遮罩窗位置失败：{e}"))?;
        if (actual.left, actual.top, actual.right, actual.bottom) != (x, y, x + width, y + height) {
            SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE)
                .map_err(|e| format!("校正跨屏截图遮罩窗失败：{e}"))?;
        }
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

/// 瞬时隐藏窗口（先通过 `DWMWA_TRANSITIONS_FORCEDISABLED` 与 `DWMWA_CLOAK` 在 DWM 合成层瞬间抹除，
/// 彻底跳过 Windows ~150ms 淡出过渡动画，再执行 `SW_HIDE`）。
///
/// 后续重新显示该窗口前必须调用 `uncloak_window` 或 `bring_to_front` 复位 `DWMWA_CLOAK = 0`。
pub fn hide_window_instant(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let one: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &one as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &one as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let _prev = ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

/// 解除窗口的 DWM Cloak 与禁用过渡标记，确保窗口重新显示时正常可见。
pub fn uncloak_window(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        let zero: u32 = 0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &zero as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &zero as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
    Ok(())
}

/// 检查窗口当前是否处于可见且未最小化状态。
pub fn is_window_visible_on_screen(hwnd_raw: isize) -> bool {
    let Ok(hwnd) = hwnd_from_raw(hwnd_raw) else {
        return false;
    };
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

/// 等待 DWM 完成下一帧桌面合成刷新（隐藏本应用窗口后抓屏前调用，防止残留主窗/托盘弹窗）。
pub fn flush_dwm_frame() {
    unsafe {
        let _ = DwmFlush();
    }
}

/// 连续等待多次 DWM 桌面合成刷新（至少 2 次），确保被瞬间隐藏的窗口完全退出桌面合成帧。
pub fn flush_dwm_frames(count: usize) {
    for _ in 0..count.max(1) {
        flush_dwm_frame();
    }
}

/// 使用系统默认浏览器异步打开 `http://` 或 `https://` 外部链接（独立后台线程调用 Win32 `ShellExecuteW`，
/// 避免在 GPUI UI 线程同步运行 COM/DDE 嵌套消息泵导致 `RefCell already borrowed` 崩溃）。
pub fn open_external_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("仅允许打开 http:// 或 https:// 网址".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("网址包含非法控制字符".into());
    }
    let wide = wide_z(trimmed);
    let url_owned = trimmed.to_string();
    std::thread::Builder::new()
        .name("dockmapper-open-url".into())
        .spawn(move || {
            let ret = unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                )
            };
            if (ret.0 as usize) <= 32 {
                tracing::warn!(
                    url = %url_owned,
                    code = ret.0 as usize,
                    "后台线程调用 ShellExecuteW 打开系统浏览器失败"
                );
            }
        })
        .map_err(|e| format!("创建打开浏览器后台线程失败：{e}"))?;
    Ok(())
}

/// 将鼠标光标精确移动到指定物理屏幕坐标（用于截图方向键 1px 微调）。
pub fn set_cursor_screen_pos(x: i32, y: i32) -> Result<(), String> {
    unsafe { SetCursorPos(x, y) }.map_err(|e| format!("移动光标失败：{e}"))
}

/// 将当前 Win32 鼠标光标切换为四向移动箭头（`IDC_SIZEALL`），用于补足 `gpui-pre` 缺失的四向移动光标。
pub fn set_cursor_size_all() {
    unsafe {
        if let Ok(hcursor) = LoadCursorW(None, IDC_SIZEALL) {
            let _ = SetCursor(Some(hcursor));
        }
    }
}

/// 显示（必要时取消最小化并解除 DWM Cloak）并前置唤醒指定窗口。
pub fn bring_to_front(hwnd_raw: isize) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    let _ = uncloak_window(hwnd_raw);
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

/// 判断主窗口当前是否“可见、未最小化且位于桌面业务窗口最前”。
///
/// 点击任务栏托盘图标时，Windows 往往会先将前台焦点短暂切到任务栏（`Shell_TrayWnd` 等），
/// 因此在前台为任务栏/托盘溢出处时，额外沿 Z 序检查是否还有其他普通可见窗口遮挡主窗口。
pub fn is_window_active_on_desktop(hwnd_raw: isize) -> bool {
    let Ok(hwnd) = hwnd_from_raw(hwnd_raw) else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return true;
        }
        if !is_taskbar_or_tray_window(fg) {
            return false;
        }
        let mut cursor = hwnd;
        while let Ok(prev) = GetWindow(cursor, GW_HWNDPREV) {
            if prev.0.is_null() {
                break;
            }
            cursor = prev;
            if !IsWindowVisible(prev).as_bool() || IsIconic(prev).as_bool() {
                continue;
            }
            let ex = GetWindowLongPtrW(prev, GWL_EXSTYLE);
            if (ex & (WS_EX_TOPMOST.0 as isize)) != 0 || (ex & (WS_EX_TOOLWINDOW.0 as isize)) != 0 {
                continue;
            }
            if is_taskbar_or_tray_window(prev) {
                continue;
            }
            let mut rect = RECT::default();
            if GetWindowRect(prev, &mut rect).is_ok()
                && (rect.right - rect.left) > 32
                && (rect.bottom - rect.top) > 32
            {
                return false;
            }
        }
        true
    }
}

fn is_taskbar_or_tray_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&buf[..len as usize]);
    matches!(
        class_name.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Windows.UI.Core.CoreWindow"
    )
}

/// 纯内存解析标准 `.ico` 字节，通过 `LookupIconIdFromDirectoryEx` + `CreateIconFromResourceEx`
/// 生成指定像素尺寸的 Win32 `HICON`（调用方负责在不再需要时调用 `DestroyIcon`）。
pub fn create_hicon_from_ico_bytes(
    ico_bytes: &[u8],
    desired_w: i32,
    desired_h: i32,
) -> Result<HICON, String> {
    if ico_bytes.len() < 6 {
        return Err("ICO 数据过短，缺少文件头".into());
    }
    let reserved = u16::from_le_bytes([ico_bytes[0], ico_bytes[1]]);
    let res_type = u16::from_le_bytes([ico_bytes[2], ico_bytes[3]]);
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    if reserved != 0 || res_type != 1 || count == 0 {
        return Err("ICO 文件头格式无效".into());
    }
    let dir_end = 6usize
        .checked_add(count.saturating_mul(16))
        .ok_or_else(|| "ICO 目录长度溢出".to_string())?;
    if ico_bytes.len() < dir_end {
        return Err("ICO 目录表不完整".into());
    }

    // LookupIconIdFromDirectoryEx 要求资源格式的 GRPICONDIR（每项 14 字节，末尾 2 字节为 1-based 资源 ID）。
    let mut grp_dir = Vec::with_capacity(6 + count * 14);
    grp_dir.extend_from_slice(&ico_bytes[0..6]);
    for idx in 0..count {
        let entry_offset = 6 + idx * 16;
        grp_dir.extend_from_slice(&ico_bytes[entry_offset..entry_offset + 12]);
        let res_id = (idx + 1) as u16;
        grp_dir.extend_from_slice(&res_id.to_le_bytes());
    }

    let w = desired_w.max(16);
    let h = desired_h.max(16);
    let picked_id =
        unsafe { LookupIconIdFromDirectoryEx(grp_dir.as_ptr(), true, w, h, LR_DEFAULTCOLOR) };
    if picked_id <= 0 || (picked_id as usize) > count {
        return Err(format!("LookupIconIdFromDirectoryEx 未匹配到有效图标项（id={picked_id}）"));
    }

    let entry_offset = 6 + (picked_id as usize - 1) * 16;
    let bytes_in_res = u32::from_le_bytes([
        ico_bytes[entry_offset + 8],
        ico_bytes[entry_offset + 9],
        ico_bytes[entry_offset + 10],
        ico_bytes[entry_offset + 11],
    ]) as usize;
    let image_offset = u32::from_le_bytes([
        ico_bytes[entry_offset + 12],
        ico_bytes[entry_offset + 13],
        ico_bytes[entry_offset + 14],
        ico_bytes[entry_offset + 15],
    ]) as usize;
    let image_end = image_offset
        .checked_add(bytes_in_res)
        .ok_or_else(|| "ICO 图像偏移溢出".to_string())?;
    if bytes_in_res == 0 || image_end > ico_bytes.len() {
        return Err("ICO 图像数据越界".into());
    }

    let hicon = unsafe {
        CreateIconFromResourceEx(
            &ico_bytes[image_offset..image_end],
            true,
            0x0003_0000,
            w,
            h,
            LR_DEFAULTCOLOR,
        )
    }
    .map_err(|e| format!("CreateIconFromResourceEx 创建 HICON 失败：{e}"))?;

    if hicon.is_invalid() {
        return Err("CreateIconFromResourceEx 返回空 HICON".into());
    }
    Ok(hicon)
}

/// 从编译内嵌的 `resources/icons/icon.ico` 创建系统小图标尺寸（`SM_CXSMICON`×`SM_CYSMICON`）`HICON`。
pub fn create_embedded_small_icon() -> Result<HICON, String> {
    let w = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let h = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);
    create_hicon_from_ico_bytes(EMBEDDED_APP_ICO, w, h)
}

/// 从编译内嵌的 `resources/icons/icon.ico` 创建系统大图标尺寸（`SM_CXICON`×`SM_CYICON`）`HICON`。
pub fn create_embedded_big_icon() -> Result<HICON, String> {
    let w = unsafe { GetSystemMetrics(SM_CXICON) }.max(32);
    let h = unsafe { GetSystemMetrics(SM_CYICON) }.max(32);
    create_hicon_from_ico_bytes(EMBEDDED_APP_ICO, w, h)
}

fn cached_window_icons() -> Option<(isize, isize)> {
    static CACHED: OnceLock<Option<(isize, isize)>> = OnceLock::new();
    *CACHED.get_or_init(|| {
        let small = create_embedded_small_icon().ok()?;
        let big = match create_embedded_big_icon() {
            Ok(icon) => icon,
            Err(_) => {
                unsafe {
                    let _ = DestroyIcon(small);
                }
                return None;
            }
        };
        Some((small.0 as isize, big.0 as isize))
    })
}

/// 为指定 Win32 窗口设置大小图标：优先使用编译内嵌的纯内存 `HICON`（零依赖 `rc.exe` 与工作目录），
/// 失败时再回退 EXE 资源 ID=1 或本地 `icon.ico`。
pub fn set_window_icon(hwnd_raw: isize, fallback_ico: Option<&std::path::Path>) -> Result<(), String> {
    let hwnd = hwnd_from_raw(hwnd_raw)?;
    unsafe {
        if let Some((small_raw, big_raw)) = cached_window_icons() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(small_raw)),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(big_raw)),
            );
            return Ok(());
        }

        let mut hicon = None;
        if let Ok(hmod) = GetModuleHandleW(None) {
            let res_id = PCWSTR(1usize as *const u16);
            if let Ok(handle) = LoadImageW(
                Some(hmod.into()),
                res_id,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            ) {
                if !handle.is_invalid() {
                    hicon = Some(handle);
                }
            }
        }
        if hicon.is_none() {
            if let Some(path) = fallback_ico.filter(|p| p.is_file()) {
                let wide: Vec<u16> = path
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(handle) = LoadImageW(
                    None,
                    PCWSTR(wide.as_ptr()),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_LOADFROMFILE | LR_DEFAULTSIZE,
                ) {
                    if !handle.is_invalid() {
                        hicon = Some(handle);
                    }
                }
            }
        }
        let Some(handle) = hicon else {
            return Err("未找到可用的 Windows 窗口图标资源".into());
        };
        let lparam = LPARAM(handle.0 as isize);
        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(lparam));
        let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(lparam));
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
            "ctrl" | "control" | "lctrl" | "rctrl" | "lcontrol" | "rcontrol"
            | "controlleft" | "controlright" | "cmdorctrl" | "commandorcontrol" => {
                mods |= MOD_CONTROL
            }
            "alt" | "lalt" | "ralt" | "altleft" | "altright" | "option" => mods |= MOD_ALT,
            "shift" | "lshift" | "rshift" | "shiftleft" | "shiftright" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" | "lwin" | "rwin" | "cmd" | "command" => mods |= MOD_WIN,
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
    let normalized = token
        .strip_prefix("digit")
        .or_else(|| token.strip_prefix("key"))
        .unwrap_or(token);
    if normalized.len() == 1 {
        let ch = normalized.as_bytes()[0].to_ascii_uppercase();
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
        "tab" => Some(0x09),
        "insert" => Some(0x2D),
        "delete" => Some(0x2E),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" | "pgup" => Some(0x21),
        "pagedown" | "pgdn" => Some(0x22),
        "grave" | "backquote" | "`" | "~" => Some(0xC0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::DeleteObject;
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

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
    fn open_external_url_rejects_invalid_schemes_without_blocking() {
        assert!(open_external_url("javascript:alert(1)").is_err());
        assert!(open_external_url("file:///C:/Windows/win.ini").is_err());
        assert!(open_external_url("https://example.com\nfoo").is_err());
    }

    #[test]
    fn parses_common_hotkey_specs() {
        let (mods, key) = parse_hotkey_spec("Control+1").unwrap();
        assert_eq!(mods, MOD_CONTROL);
        assert_eq!(key, b'1' as u32);

        let (mods, key) = parse_hotkey_spec("CommandOrControl+Digit1").unwrap();
        assert_eq!(mods, MOD_CONTROL);
        assert_eq!(key, b'1' as u32);

        let (mods, key) = parse_hotkey_spec("LCtrl+1").unwrap();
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

    #[test]
    fn embedded_ico_constructs_valid_small_and_big_hicons() {
        let small = create_embedded_small_icon().expect("应能从内嵌 icon.ico 构造小图标 HICON");
        let big = create_embedded_big_icon().expect("应能从内嵌 icon.ico 构造大图标 HICON");
        assert!(!small.is_invalid());
        assert!(!big.is_invalid());

        unsafe {
            let mut info = ICONINFO::default();
            assert!(GetIconInfo(small, &mut info).is_ok());
            assert!(info.fIcon.as_bool());
            if !info.hbmMask.is_invalid() {
                let _ = DeleteObject(info.hbmMask.into());
            }
            if !info.hbmColor.is_invalid() {
                let _ = DeleteObject(info.hbmColor.into());
            }

            let mut info_big = ICONINFO::default();
            assert!(GetIconInfo(big, &mut info_big).is_ok());
            assert!(info_big.fIcon.as_bool());
            if !info_big.hbmMask.is_invalid() {
                let _ = DeleteObject(info_big.hbmMask.into());
            }
            if !info_big.hbmColor.is_invalid() {
                let _ = DeleteObject(info_big.hbmColor.into());
            }

            assert!(DestroyIcon(small).is_ok());
            assert!(DestroyIcon(big).is_ok());
        }

        assert!(create_hicon_from_ico_bytes(&[], 16, 16).is_err());
        assert!(create_hicon_from_ico_bytes(&[0, 0, 2, 0, 1, 0], 16, 16).is_err());
    }
}
