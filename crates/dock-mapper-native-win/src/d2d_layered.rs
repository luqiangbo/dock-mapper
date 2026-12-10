//! Reusable Direct2D + DirectWrite 32-bit premultiplied BGRA layered window surface.
//!
//! Renders crisp anti-aliased vector shapes and DirectWrite text into a top-down
//! 32-bit DIB section and presents atomically via `UpdateLayeredWindow` (zero
//! white-flash, zero WebView2, ~1–3 MB memory footprint).

use std::ffi::c_void;
use std::sync::{OnceLock, RwLock};
use windows::core::{Interface, HSTRING, PCWSTR};

static SHARED_UI_FONT: OnceLock<RwLock<String>> = OnceLock::new();

/// N05: Update the shared UI font family used across native Direct2D overlays
/// (taskbar widget, key HUD, and tray card menu). Empty/default falls back to `Segoe UI Variable Text`.
pub fn set_shared_ui_font(font: Option<&str>) {
    let lock = SHARED_UI_FONT.get_or_init(|| RwLock::new("Segoe UI Variable Text".to_string()));
    if let Ok(mut g) = lock.write() {
        let trimmed = font.map(str::trim).unwrap_or("");
        *g = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
            "Segoe UI Variable Text".to_string()
        } else {
            trimmed.to_string()
        };
    }
}

/// N05: Read the active UI font family for native Direct2D overlays.
pub fn shared_ui_font() -> String {
    let lock = SHARED_UI_FONT.get_or_init(|| RwLock::new("Segoe UI Variable Text".to_string()));
    lock.read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Segoe UI Variable Text".to_string())
}
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, MonitorFromPoint,
    ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub struct D2dContext {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    pub target: ID2D1DCRenderTarget,
}

/// Enumerates installed Windows font family names via DirectWrite (prefers zh-CN display name,
/// falls back to en-US / first locale), deduplicated and sorted alphabetically.
pub fn enumerate_system_fonts() -> Vec<String> {
    unsafe {
        let Ok(factory): Result<IDWriteFactory, _> =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
        else {
            return Vec::new();
        };
        let mut collection = None;
        if factory
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return Vec::new();
        }
        let Some(collection) = collection else {
            return Vec::new();
        };
        let count = collection.GetFontFamilyCount();
        let zh = HSTRING::from("zh-CN");
        let en = HSTRING::from("en-US");
        let mut names = std::collections::BTreeSet::new();
        for i in 0..count {
            let Ok(family) = collection.GetFontFamily(i) else {
                continue;
            };
            let Ok(localized) = family.GetFamilyNames() else {
                continue;
            };
            let mut idx = 0u32;
            let mut exists = windows::core::BOOL(0);
            let chosen = if localized.FindLocaleName(&zh, &mut idx, &mut exists).is_ok()
                && exists.as_bool()
            {
                idx
            } else if localized.FindLocaleName(&en, &mut idx, &mut exists).is_ok()
                && exists.as_bool()
            {
                idx
            } else {
                0
            };
            let Ok(len) = localized.GetStringLength(chosen) else {
                continue;
            };
            let mut buf = vec![0u16; (len as usize) + 1];
            if localized.GetString(chosen, &mut buf).is_ok() {
                let s = String::from_utf16_lossy(&buf[..len as usize])
                    .trim()
                    .to_string();
                if !s.is_empty() {
                    names.insert(s);
                }
            }
        }
        names.into_iter().collect()
    }
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("创建 Direct2D Factory 失败：{e}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("创建 DirectWrite Factory 失败：{e}"))?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };
            let target = d2d_factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("创建 Direct2D DC RenderTarget 失败：{e}"))?;
            Ok(Self {
                d2d_factory,
                dwrite_factory,
                target,
            })
        }
    }

    pub fn create_text_format(
        &self,
        family: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Result<IDWriteTextFormat, String> {
        unsafe {
            let fam = HSTRING::from(family);
            let locale = HSTRING::from("zh-CN");
            let fmt = self
                .dwrite_factory
                .CreateTextFormat(
                    &fam,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    &locale,
                )
                .map_err(|e| format!("创建文字样式失败：{e}"))?;
            let _ = fmt.SetTextAlignment(align);
            let _ = fmt.SetParagraphAlignment(valign);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            Ok(fmt)
        }
    }

    pub fn measure_text(&self, text: &str, fmt: &IDWriteTextFormat) -> (f32, f32) {
        unsafe {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let Ok(layout): Result<IDWriteTextLayout, _> =
                self.dwrite_factory
                    .CreateTextLayout(&utf16, fmt, 2048.0, 256.0)
            else {
                return (0.0, 0.0);
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                (metrics.widthIncludingTrailingWhitespace, metrics.height)
            } else {
                (0.0, 0.0)
            }
        }
    }

    pub fn brush(&self, r: f32, g: f32, b: f32, a: f32) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            self.target
                .CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)
                .map_err(|e| format!("创建画刷失败：{e}"))
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let b: ID2D1Brush = brush.cast().unwrap();
            self.target.DrawText(
                &utf16,
                fmt,
                &rect,
                &b,
                Default::default(),
                Default::default(),
            );
        }
    }

    pub fn fill_rounded_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            let b: ID2D1Brush = brush.cast().unwrap();
            self.target.FillRoundedRectangle(&rr, &b);
        }
    }

    pub fn stroke_rounded_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            let b: ID2D1Brush = brush.cast().unwrap();
            self.target
                .DrawRoundedRectangle(&rr, &b, width, None);
        }
    }

    pub fn draw_line(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let b: ID2D1Brush = brush.cast().unwrap();
            let mut p0 = D2D1_ELLIPSE::default().point;
            p0.X = x0;
            p0.Y = y0;
            let mut p1 = p0;
            p1.X = x1;
            p1.Y = y1;
            self.target.DrawLine(p0, p1, &b, width, None);
        }
    }

    pub fn fill_ellipse(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let mut ellipse = D2D1_ELLIPSE {
                radiusX: rx,
                radiusY: ry,
                ..Default::default()
            };
            ellipse.point.X = cx;
            ellipse.point.Y = cy;
            let b: ID2D1Brush = brush.cast().unwrap();
            self.target.FillEllipse(&ellipse, &b);
        }
    }

    pub fn stroke_ellipse(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let mut ellipse = D2D1_ELLIPSE {
                radiusX: rx,
                radiusY: ry,
                ..Default::default()
            };
            ellipse.point.X = cx;
            ellipse.point.Y = cy;
            let b: ID2D1Brush = brush.cast().unwrap();
            self.target.DrawEllipse(&ellipse, &b, width, None);
        }
    }

    /// Draws an anti-aliased circular progress ring (`progress` in `0.0..=1.0`).
    pub fn draw_arc_ring(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        stroke_width: f32,
        progress: f32,
        track_brush: &ID2D1SolidColorBrush,
        fill_brush: &ID2D1SolidColorBrush,
    ) {
        self.stroke_ellipse(cx, cy, radius, radius, stroke_width, track_brush);
        let p = progress.clamp(0.0, 1.0);
        if p <= 0.01 {
            return;
        }
        if p >= 0.995 {
            self.stroke_ellipse(cx, cy, radius, radius, stroke_width, fill_brush);
            return;
        }
        unsafe {
            let Ok(geo) = self.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            let start_angle = -std::f32::consts::FRAC_PI_2;
            let end_angle = start_angle + p * std::f32::consts::TAU;
            let mut start_pt = D2D1_ELLIPSE::default().point;
            start_pt.X = cx + radius * start_angle.cos();
            start_pt.Y = cy + radius * start_angle.sin();
            let mut end_pt = start_pt;
            end_pt.X = cx + radius * end_angle.cos();
            end_pt.Y = cy + radius * end_angle.sin();
            sink.BeginFigure(start_pt, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: end_pt,
                size: D2D_SIZE_F {
                    width: radius,
                    height: radius,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if p > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                let b: ID2D1Brush = fill_brush.cast().unwrap();
                self.target.DrawGeometry(&geo, &b, stroke_width, None);
            }
        }
    }
}

pub struct LayeredSurface {
    hdc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    pub width: i32,
    pub height: i32,
}

impl LayeredSurface {
    pub fn create(width: i32, height: i32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            let screen_dc = GetDC(None);
            let hdc = CreateCompatibleDC(Some(screen_dc));
            let _ = ReleaseDC(None, screen_dc);
            if hdc.is_invalid() {
                return Err("创建兼容 DC 失败".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| {
                    let _ = DeleteDC(hdc);
                    format!("创建 32 位透明 DIB 失败：{e}")
                })?;
            if !bits.is_null() {
                std::ptr::write_bytes(bits.cast::<u8>(), 0, (w as usize) * (h as usize) * 4);
            }
            let old_obj = SelectObject(hdc, HGDIOBJ(hbmp.0));
            Ok(Self {
                hdc,
                hbmp,
                old_obj,
                bits: bits.cast::<u8>(),
                width: w,
                height: h,
            })
        }
    }

    pub fn pixels_mut(&mut self) -> Option<&mut [u8]> {
        if self.bits.is_null() {
            return None;
        }
        let len = (self.width as usize) * (self.height as usize) * 4;
        Some(unsafe { std::slice::from_raw_parts_mut(self.bits, len) })
    }

    pub fn draw_only(
        &self,
        d2d: &D2dContext,
        draw: impl FnOnce(&D2dContext),
    ) -> Result<(), String> {
        unsafe {
            let subrect = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            d2d.target
                .BindDC(self.hdc, &subrect)
                .map_err(|e| format!("BindDC 失败：{e}"))?;
            d2d.target.BeginDraw();
            d2d.target.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            draw(d2d);
            d2d.target
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw 失败：{e}"))?;
            Ok(())
        }
    }

    pub fn present(
        &self,
        hwnd: HWND,
        d2d: &D2dContext,
        x: i32,
        y: i32,
        draw: impl FnOnce(&D2dContext),
    ) -> Result<(), String> {
        self.present_with_options(hwnd, d2d, x, y, 255, true, draw)
    }

    pub fn present_with_options(
        &self,
        hwnd: HWND,
        d2d: &D2dContext,
        x: i32,
        y: i32,
        source_alpha: u8,
        clear_first: bool,
        draw: impl FnOnce(&D2dContext),
    ) -> Result<(), String> {
        unsafe {
            let subrect = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            d2d.target
                .BindDC(self.hdc, &subrect)
                .map_err(|e| format!("BindDC 失败：{e}"))?;
            d2d.target.BeginDraw();
            if clear_first {
                d2d.target.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
            }
            draw(d2d);
            d2d.target
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw 失败：{e}"))?;

            let dst_pt = POINT { x, y };
            let src_pt = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: source_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&sz),
                Some(self.hdc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow 失败：{e}"))?;
            Ok(())
        }
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                SelectObject(self.hdc, self.old_obj);
                let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

pub fn weight_normal() -> DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT_NORMAL
}
pub fn weight_medium() -> DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT_MEDIUM
}
pub fn weight_semibold() -> DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT_SEMI_BOLD
}

pub fn monitor_scale_at(x: i32, y: i32) -> f32 {
    #[link(name = "shcore")]
    extern "system" {
        fn GetDpiForMonitor(
            hmonitor: HMONITOR,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }
    unsafe {
        let hm = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
        let mut dx = 96_u32;
        let mut dy = 96_u32;
        if GetDpiForMonitor(hm, 0, &mut dx, &mut dy) == 0 && dx > 0 {
            (dx as f32 / 96.0).max(1.0)
        } else {
            1.0
        }
    }
}

/// G3-02: Return the physical work area `(left, top, width, height)` (excluding taskbar) of the
/// monitor containing physical desktop point `(x, y)`. Supports negative-coordinate monitors.
pub fn monitor_work_area_at(x: i32, y: i32) -> (i32, i32, u32, u32) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let hm = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hm, &mut info).as_bool() {
            let r = info.rcWork;
            let w = (r.right - r.left).max(1) as u32;
            let h = (r.bottom - r.top).max(1) as u32;
            return (r.left, r.top, w, h);
        }
    }
    (0, 0, 1920, 1080)
}

/// Returns `true` when Windows 11 taskbar / system shell is using Light mode.
pub fn system_uses_light_theme() -> bool {
    unsafe {
        let subkey = HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = HSTRING::from("SystemUsesLightTheme");
        let mut data: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        );
        status.is_ok() && data == 1
    }
}
