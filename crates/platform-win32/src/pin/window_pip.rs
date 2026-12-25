//! 窗口贴图 / 画中画（DWM Thumbnail 硬件合成实时同步 + 最小化/关闭检测 + `P` 固化为静图，P15）。

use image::RgbaImage;
use std::io::Cursor;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize,
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindow,
    IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, WindowFromPoint,
};

#[derive(Clone, Debug)]
pub struct PipSourceSpec {
    pub source_hwnd: isize,
    pub source_title: String,
    /// 源窗口内的裁剪子区域（相对于源窗口左上角的物理像素坐标）。
    pub source_crop: [i32; 4],
    pub hide_source_window: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipStatus {
    Live,
    Minimized,
    Closed,
}

/// 按屏幕物理坐标查找位于选区中心的顶层业务源窗口（排除截图遮罩窗自身，P15）。
pub fn find_pip_source_window(
    phys_center_x: i32,
    phys_center_y: i32,
    exclude_hwnd: Option<isize>,
    crop_phys: [i32; 4],
) -> Result<PipSourceSpec, String> {
    unsafe {
        // 先临时隐藏截图遮罩窗以便 WindowFromPoint 命中下层真实窗口
        if let Some(ex) = exclude_hwnd {
            let _ = ShowWindow(HWND(ex as *mut _), SW_HIDE);
        }
        let hit = WindowFromPoint(POINT {
            x: phys_center_x,
            y: phys_center_y,
        });
        if let Some(ex) = exclude_hwnd {
            let _ = ShowWindow(HWND(ex as *mut _), SW_SHOWNOACTIVATE);
        }
        if hit.is_invalid() {
            return Err("选区中心未检测到有效目标窗口".into());
        }
        let root = GetAncestor(hit, GA_ROOT);
        let target = if root.is_invalid() { hit } else { root };
        if exclude_hwnd.is_some_and(|ex| target.0 as isize == ex) {
            return Err("无法锁定截图窗口自身作为画中画源窗口".into());
        }
        let mut wr = RECT::default();
        GetWindowRect(target, &mut wr).map_err(|e| format!("读取源窗口位置失败：{e}"))?;
        let win_w = (wr.right - wr.left).max(1);
        let win_h = (wr.bottom - wr.top).max(1);
        let sx = (crop_phys[0] - wr.left).clamp(0, win_w - 1);
        let sy = (crop_phys[1] - wr.top).clamp(0, win_h - 1);
        let sw = crop_phys[2].clamp(16, (win_w - sx).max(16));
        let sh = crop_phys[3].clamp(16, (win_h - sy).max(16));
        let title = read_window_title(target);
        Ok(PipSourceSpec {
            source_hwnd: target.0 as isize,
            source_title: if title.is_empty() {
                "未命名窗口".into()
            } else {
                title
            },
            source_crop: [sx, sy, sw, sh],
            hide_source_window: false,
        })
    }
}

fn read_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize]).trim().to_string()
    }
}

pub fn query_pip_status(source_hwnd: isize) -> PipStatus {
    let hwnd = HWND(source_hwnd as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return PipStatus::Closed;
        }
        if IsIconic(hwnd).as_bool() {
            return PipStatus::Minimized;
        }
        PipStatus::Live
    }
}

pub fn set_source_window_hidden(source_hwnd: isize, hidden: bool) {
    let hwnd = HWND(source_hwnd as *mut _);
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
    }
}

pub fn is_source_window_visible(source_hwnd: isize) -> bool {
    let hwnd = HWND(source_hwnd as *mut _);
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

/// 在贴图窗口上注册 DWM 硬件缩略图实时合成。
pub fn register_dwm_pip(dst_hwnd: HWND, source_hwnd: isize) -> Result<isize, String> {
    unsafe {
        DwmRegisterThumbnail(dst_hwnd, HWND(source_hwnd as *mut _))
            .map_err(|e| format!("注册 DWM 画中画缩略图失败：{e}"))
    }
}

pub fn unregister_dwm_pip(thumb_id: isize) {
    if thumb_id != 0 {
        unsafe {
            let _ = DwmUnregisterThumbnail(thumb_id);
        }
    }
}

/// 更新 DWM 缩略图目标区域、源裁剪区域、透明度与可见性。
pub fn update_dwm_pip(
    thumb_id: isize,
    dst_w: i32,
    dst_h: i32,
    source_crop: [i32; 4],
    visible: bool,
    opacity: u8,
) {
    if thumb_id == 0 {
        return;
    }
    unsafe {
        let src_sz = DwmQueryThumbnailSourceSize(thumb_id).ok();
        let (max_w, max_h) = src_sz
            .map(|s| (s.cx.max(1), s.cy.max(1)))
            .unwrap_or((source_crop[0] + source_crop[2], source_crop[1] + source_crop[3]));
        let sl = source_crop[0].clamp(0, max_w - 1);
        let st = source_crop[1].clamp(0, max_h - 1);
        let sr = (source_crop[0] + source_crop[2]).clamp(sl + 1, max_w);
        let sb = (source_crop[1] + source_crop[3]).clamp(st + 1, max_h);
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: 2,
                top: 2,
                right: (dst_w - 2).max(4),
                bottom: (dst_h - 2).max(4),
            },
            rcSource: RECT {
                left: sl,
                top: st,
                right: sr,
                bottom: sb,
            },
            opacity,
            fVisible: visible.into(),
            fSourceClientAreaOnly: false.into(),
        };
        let _ = DwmUpdateThumbnailProperties(thumb_id, &props);
    }
}

/// 抓取源窗口裁剪区域的实时帧为 PNG（用于 `P` 键固化为普通图片贴图或旋转翻转渲染，P15）。
pub fn capture_pip_source_png(source_hwnd: isize, source_crop: [i32; 4]) -> Result<Vec<u8>, String> {
    let hwnd = HWND(source_hwnd as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err("源窗口已关闭，无法固化图像".into());
        }
        let mut wr = RECT::default();
        GetWindowRect(hwnd, &mut wr).map_err(|e| format!("读取源窗口尺寸失败：{e}"))?;
        let win_w = (wr.right - wr.left).max(1) as u32;
        let win_h = (wr.bottom - wr.top).max(1) as u32;

        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("创建源窗口抓帧 DC 失败".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: win_w as i32,
                biHeight: -(win_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(
            |e| {
                let _ = DeleteDC(dc);
                format!("创建抓帧 DIB 失败：{e}")
            },
        )?;
        let old = SelectObject(dc, HGDIOBJ(dib.0));
        // PW_RENDERFULLCONTENT = 2，兼容硬件加速/DWM 现代应用窗口
        let _ = PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(2));
        let px_count = (win_w as usize) * (win_h as usize);
        let src = std::slice::from_raw_parts(bits as *const u8, px_count * 4);
        let mut rgba = vec![0u8; px_count * 4];
        for (dst, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            dst[0] = s[2];
            dst[1] = s[1];
            dst[2] = s[0];
            dst[3] = 255;
        }
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(dc);

        let full = RgbaImage::from_raw(win_w, win_h, rgba).ok_or("抓帧像素无效")?;
        let sx = (source_crop[0].max(0) as u32).min(win_w.saturating_sub(1));
        let sy = (source_crop[1].max(0) as u32).min(win_h.saturating_sub(1));
        let sw = (source_crop[2].max(1) as u32).min(win_w - sx);
        let sh = (source_crop[3].max(1) as u32).min(win_h - sy);
        let cropped = image::imageops::crop_imm(&full, sx, sy, sw, sh).to_image();
        let mut png = Cursor::new(Vec::new());
        cropped
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("编码固化贴图 PNG 失败：{e}"))?;
        Ok(png.into_inner())
    }
}
