use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect, HBRUSH, HDC, InvalidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::RecordError;

pub const BORDER_THICKNESS_PX: i32 = 2;
/// 边框颜色：亮黄 RGB(250, 204, 21)，Win32 COLORREF 为 0x00BBGGRR。
pub const BORDER_COLOR_REF: COLORREF = COLORREF(0x0015_CCFA);
/// 暂停态边框颜色：中性浅灰 RGB(148, 163, 184)，与录制态亮黄清晰区分。
pub const BORDER_PAUSED_COLOR_REF: COLORREF = COLORREF(0x00B8_A394);

const BORDER_CLASS_NAME: PCWSTR = w!("DockMapperRecorderBorderWindow");

// 每次录制独占采集线程，预览边框留在 UI 线程。
thread_local! {static PAUSED:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}
static CLASS_REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();

/// 计算 4 条外扩细长边框窗口的物理屏幕矩形 `(x, y, width, height)`：上、下、左、右。
pub fn compute_border_rects(
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    thickness: i32,
) -> [(i32, i32, i32, i32); 4] {
    let t = thickness.max(1);
    let w = width as i32;
    let h = height as i32;
    [
        // Top
        (origin_x - t, origin_y - t, w + t * 2, t),
        // Bottom
        (origin_x - t, origin_y + h, w + t * 2, t),
        // Left
        (origin_x - t, origin_y, t, h),
        // Right
        (origin_x + w, origin_y, t, h),
    ]
}

/// 4 条 2px 外扩置顶 Win32 边框窗，全部设置 `WDA_EXCLUDEFROMCAPTURE`，
/// 既穿透鼠标也绝不被录进画面；`Drop` 自动销毁全部 4 个窗口。
pub struct BorderOverlay {
    hwnds: Vec<HWND>,
}

impl BorderOverlay {
    pub fn create(
        screen_origin_x: i32,
        screen_origin_y: i32,
        width: u32,
        height: u32,
    ) -> Result<Self, RecordError> {
        ensure_window_class()?;

        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
        let rects = compute_border_rects(
            screen_origin_x,
            screen_origin_y,
            width,
            height,
            BORDER_THICKNESS_PX,
        );
        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;

        let mut overlay = Self {
            hwnds: Vec::with_capacity(4),
        };

        for (x, y, w, h) in rects {
            let hwnd = unsafe {
                CreateWindowExW(
                    ex_style,
                    BORDER_CLASS_NAME,
                    w!(""),
                    WS_POPUP,
                    x,
                    y,
                    w,
                    h,
                    None,
                    None,
                    Some(hinstance),
                    None,
                )?
            };
            overlay.hwnds.push(hwnd);

            unsafe {
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
                // ShowWindow 返回先前可见状态，不代表错误。
                let _was_visible = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
                if !InvalidateRect(Some(hwnd), None, true).as_bool() {
                    tracing::warn!("InvalidateRect 失败");
                }
            }
        }

        overlay.pump_messages();
        Ok(overlay)
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        if PAUSED.replace(paused) != paused {
            for &hwnd in &self.hwnds {
                // SAFETY: 边框属于当前线程且仍由 self 持有。
                if !unsafe { InvalidateRect(Some(hwnd), None, true) }.as_bool() {
                    tracing::debug!("刷新录制边框失败");
                }
            }
        }
    }

    pub fn hwnd_count(&self) -> usize {
        self.hwnds.len()
    }

    /// 仅排空这 4 个边框窗口自身的消息队列，严禁传 `None` 误派发同线程上的 GPUI 窗口消息导致 `RefCell already borrowed`。
    pub fn pump_messages(&self) {
        unsafe {
            let mut msg = MSG::default();
            for &hwnd in &self.hwnds {
                while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                    // TranslateMessage 返回是否发生按键翻译，非错误码。
                    let _translated = TranslateMessage(&msg);
                    // DispatchMessageW 返回窗口过程返回值，非错误码。
                    let _dispatched = DispatchMessageW(&msg);
                }
            }
        }
    }
}

impl Drop for BorderOverlay {
    fn drop(&mut self) {
        for hwnd in self.hwnds.drain(..) {
            if let Err(err) = unsafe { DestroyWindow(hwnd) } {
                tracing::warn!(%err, "销毁录屏边框窗口失败");
            }
        }
    }
}

fn ensure_window_class() -> Result<(), RecordError> {
    let result = CLASS_REGISTERED.get_or_init(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
        let brush = CreateSolidBrush(BORDER_COLOR_REF);
        if brush.0.is_null() {
            return Err("创建边框画刷失败".into());
        }
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(border_wnd_proc),
            hInstance: hinstance,
            hbrBackground: brush,
            lpszClassName: BORDER_CLASS_NAME,
            ..Default::default()
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0
            && windows::core::Error::from_thread().code()
                != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS.to_hresult()
        {
            return Err(format!(
                "RegisterClassExW 注册录屏边框窗口类失败: {}",
                windows::core::Error::from_thread()
            ));
        }
        Ok(())
    });

    match result {
        Ok(()) => Ok(()),
        Err(msg) => Err(RecordError::Capture(msg.clone())),
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => unsafe {
            let hdc = HDC(wparam.0 as *mut _);
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect).is_ok() {
                let brush: HBRUSH = CreateSolidBrush(if PAUSED.get() {
                    BORDER_PAUSED_COLOR_REF
                } else {
                    BORDER_COLOR_REF
                });
                if !brush.0.is_null() {
                    // FillRect 返回非零表示成功。
                    let _filled = FillRect(hdc, &rect, brush);
                    let _deleted = windows::Win32::Graphics::Gdi::DeleteObject(
                        windows::Win32::Graphics::Gdi::HGDIOBJ(brush.0),
                    );
                }
            }
            LRESULT(1)
        },
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_rects_surround_crop_region_outside_by_2px() {
        let rects = compute_border_rects(100, 200, 640, 480, BORDER_THICKNESS_PX);
        // Top
        assert_eq!(rects[0], (98, 198, 644, 2));
        // Bottom
        assert_eq!(rects[1], (98, 680, 644, 2));
        // Left
        assert_eq!(rects[2], (98, 200, 2, 480));
        // Right
        assert_eq!(rects[3], (740, 200, 2, 480));

        // 确认 4 条边框与选区内部 [100..740, 200..680) 零重叠
        for (bx, by, bw, bh) in rects {
            let overlaps_x = bx < 740 && bx + bw > 100;
            let overlaps_y = by < 680 && by + bh > 200;
            assert!(!(overlaps_x && overlaps_y));
        }
    }

    #[test]
    fn pump_messages_only_drains_border_hwnds_not_unrelated_thread_messages() {
        let overlay = BorderOverlay::create(40, 40, 120, 80).expect("border overlay must create");
        assert_eq!(overlay.hwnd_count(), 4);

        unsafe {
            let tid = windows::Win32::System::Threading::GetCurrentThreadId();
            // 模拟同线程上属于其他子系统（如 GPUI 窗口/事件循环）的待处理消息
            PostThreadMessageW(tid, WM_APP + 77, WPARAM(123), LPARAM(456))
                .expect("PostThreadMessageW should succeed");
            overlay.pump_messages();

            let mut msg = MSG::default();
            let preserved = PeekMessageW(
                &mut msg,
                Some(HWND(-1isize as *mut _)),
                WM_APP + 77,
                WM_APP + 77,
                PM_REMOVE,
            )
            .as_bool();
            assert!(
                preserved,
                "BorderOverlay::pump_messages 不得消费不属于 4 条边框 HWND 的线程/窗口消息"
            );
            assert_eq!(msg.wParam.0, 123);
        }
    }
}
