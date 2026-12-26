//! A child composition surface. Uses exactly the desktop model, lights and shadows.
pub use super::model::{ANCHOR, HEIGHT, WIDTH};
use super::{
    engine::Pose,
    gpu::{Gpu, Surface},
};
use std::cell::Cell;
use windows::{
    Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
    core::w,
};
pub struct Preview {
    gpu: Gpu,
    surface: Surface,
    hwnd: HWND,
    parent: isize,
    visible: Cell<bool>,
    rect: Option<[i32; 4]>,
    frame: Option<(Pose, f32, bool, [f32; 2], [f32; 2])>,
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
impl Preview {
    pub fn new(parent: isize) -> Result<Self, String> {
        unsafe {
            let parent_hwnd = HWND(parent as *mut _);
            if !IsWindow(Some(parent_hwnd)).as_bool() {
                return Err("桌宠预览父窗口无效".into());
            }
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.into(),
                lpszClassName: w!("DockMapper.DesktopPetPreview"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("注册桌宠预览失败".into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
                class.lpszClassName,
                w!("桌宠预览"),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                160,
                144,
                Some(parent_hwnd),
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            let result = (|| {
                let gpu = Gpu::new()?;
                let surface = gpu.surface(hwnd)?;
                Ok(Self {
                    gpu,
                    surface,
                    hwnd,
                    parent,
                    visible: Cell::new(false),
                    rect: None,
                    frame: None,
                })
            })();
            if result.is_err() {
                if let Err(e) = DestroyWindow(hwnd) {
                    tracing::warn!("清理桌宠预览失败：{e}");
                }
            }
            result
        }
    }
    pub fn parent(&self) -> isize {
        self.parent
    }
    /// Coordinates are physical client pixels, never screen pixels or logical DIP.
    pub fn present(
        &mut self,
        pose: &Pose,
        scale: f32,
        x: i32,
        y: i32,
        bones: bool,
        size: [f32; 2],
        anchor: [f32; 2],
    ) -> Result<(), String> {
        let frame = (*pose, scale, bones, size, anchor);
        if self.frame.as_ref() != Some(&frame) {
            self.gpu
                .draw_scene(&mut self.surface, pose, scale, bones, size, anchor, true)?;
            self.frame = Some(frame);
        }
        let w = (size[0] * scale).ceil().max(1.0) as u32;
        let h = (size[1] * scale).ceil().max(1.0) as u32;
        let rect = [x, y, w as i32, h as i32];
        if self.rect == Some(rect) && self.visible.get() {
            return Ok(());
        }
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                x,
                y,
                w as i32,
                h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
        .map_err(|e| format!("定位桌宠预览失败：{e}"))?;
        self.rect = Some(rect);
        self.visible.set(true);
        Ok(())
    }
    pub fn hide(&self) {
        if !self.visible.replace(false) {
            return;
        }
        unsafe {
            let _previous_visibility = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        if let Err(e) = unsafe { DestroyWindow(self.hwnd) } {
            tracing::warn!("关闭桌宠预览失败：{e}");
        }
    }
}
