//! 文件贴图卡片渲染（系统图标 + 文件名 + 体积 + 逐行命中与资源管理器交互，P13）。

use image::RgbaImage;
use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FW_NORMAL,
    FW_SEMIBOLD, HGDIOBJ, OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx};
use windows::core::PCWSTR;

/// 文件贴图元数据：保留完整路径列表与每行在图像中的垂直范围 `(top_px, bottom_px, path)`。
#[derive(Clone, Debug)]
pub struct FilePinMeta {
    pub files: Vec<PathBuf>,
    pub row_bands: Vec<(i32, i32, PathBuf)>,
    pub image_height: u32,
}

impl FilePinMeta {
    /// 根据鼠标在贴图客户区的相对纵坐标查找命中的文件项（未命中则回退首项）。
    pub fn hit_file_at(&self, cy: i32, client_h: i32) -> Option<&PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        let img_y = ((cy as f64 / client_h.max(1) as f64) * self.image_height.max(1) as f64)
            .round() as i32;
        self.row_bands
            .iter()
            .find(|(t, b, _)| img_y >= *t && img_y < *b)
            .map(|(_, _, p)| p)
            .or_else(|| self.files.first())
    }
}

pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF((rgb[0] as u32) | ((rgb[1] as u32) << 8) | ((rgb[2] as u32) << 16))
}

/// 将本机文件列表渲染为高 DPI 文件贴图卡片（含系统真实图标 + 文件名 + 体积，超过 1/3 屏高时折叠尾部）。
pub fn render_file_card_png(
    files: &[PathBuf],
    dark: bool,
    scale_factor: f32,
    screen_height_logical: u32,
) -> Result<(Vec<u8>, u32, u32, FilePinMeta), String> {
    if files.is_empty() {
        return Err("文件列表为空".into());
    }
    let scale = scale_factor.clamp(1.0, 2.5);
    let logical_w = 340u32;
    let row_logical_h = 30u32;
    let pad_logical = 10u32;
    let max_logical_h = (screen_height_logical.max(480) / 3).max(160);
    let max_rows = ((max_logical_h.saturating_sub(pad_logical * 2 + 24)) / row_logical_h)
        .max(2) as usize;
    let truncated = files.len() > max_rows;
    let visible_count = if truncated { max_rows } else { files.len() };
    let footer_logical = if truncated { 24u32 } else { 0 };
    let logical_h = pad_logical * 2 + (visible_count as u32) * row_logical_h + footer_logical;

    let card_w = (logical_w as f32 * scale).round() as u32;
    let card_h = (logical_h as f32 * scale).round() as u32;
    let pad = (pad_logical as f32 * scale).round() as i32;
    let row_h = (row_logical_h as f32 * scale).round() as i32;
    let icon_sz = (16.0 * scale).round() as i32;
    let corner_r = (10.0 * scale).round() as i32;

    let bg = if dark { [0x16u8, 0x1B, 0x22] } else { [0xFFu8, 0xFF, 0xFF] };
    let border = if dark { [0x30u8, 0x36, 0x3D] } else { [0xD0u8, 0xD7, 0xDE] };
    let fg = if dark { [0xE6u8, 0xED, 0xF3] } else { [0x1Fu8, 0x23, 0x28] };
    let muted = if dark { [0x8B, 0x94, 0x9E] } else { [0x57, 0x60, 0x6A] };

    let font_face: Vec<u16> = OsStr::new("Microsoft YaHei UI")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut row_bands = Vec::with_capacity(visible_count);

    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("创建文件卡片 GDI DC 失败".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: card_w as i32,
                biHeight: -(card_h as i32),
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
                format!("创建文件卡片 DIB 失败：{e}")
            },
        )?;
        let old_bmp = SelectObject(dc, HGDIOBJ(dib.0));
        let px_count = (card_w as usize) * (card_h as usize);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, px_count * 4);
        for p in slice.chunks_exact_mut(4) {
            p[0] = bg[2];
            p[1] = bg[1];
            p[2] = bg[0];
            p[3] = 255;
        }

        let bg_brush = CreateSolidBrush(colorref(bg));
        let border_pen = CreatePen(PS_SOLID, (1.0 * scale).round().max(1.0) as i32, colorref(border));
        let ob = SelectObject(dc, HGDIOBJ(bg_brush.0));
        let op = SelectObject(dc, HGDIOBJ(border_pen.0));
        let _ = RoundRect(dc, 0, 0, card_w as i32, card_h as i32, corner_r * 2, corner_r * 2);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));
        let _ = DeleteObject(HGDIOBJ(border_pen.0));

        let name_font = CreateFontW(
            -((13.0 * scale).round() as i32),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(font_face.as_ptr()),
        );
        let meta_font = CreateFontW(
            -((11.5 * scale).round() as i32),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(font_face.as_ptr()),
        );
        let _ = SetBkMode(dc, TRANSPARENT);
        let size_col_w = (72.0 * scale).round() as i32;

        for (i, path) in files.iter().take(visible_count).enumerate() {
            let top = pad + (i as i32) * row_h;
            let bottom = top + row_h;
            row_bands.push((top, bottom, path.clone()));

            // 提取系统真实文件图标
            let path_w: Vec<u16> = OsStr::new(path)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut shfi = SHFILEINFOW::default();
            let ok = SHGetFileInfoW(
                PCWSTR(path_w.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON,
            );
            if ok != 0 && !shfi.hIcon.is_invalid() {
                let icon_y = top + (row_h - icon_sz) / 2;
                let _ = DrawIconEx(
                    dc,
                    pad,
                    icon_y,
                    shfi.hIcon,
                    icon_sz,
                    icon_sz,
                    0,
                    None,
                    DI_NORMAL,
                );
                let _ = DestroyIcon(shfi.hIcon);
            }

            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string());
            let size_label = match std::fs::metadata(path) {
                Ok(m) if m.is_dir() => "文件夹".to_string(),
                Ok(m) => format_file_size(m.len()),
                Err(_) => "缺失".to_string(),
            };

            let prev_f = SelectObject(dc, HGDIOBJ(name_font.0));
            let _ = SetTextColor(dc, colorref(fg));
            let mut wname: Vec<u16> = OsStr::new(&file_name).encode_wide().collect();
            let mut name_rc = RECT {
                left: pad + icon_sz + (8.0 * scale).round() as i32,
                top,
                right: (card_w as i32 - pad - size_col_w - 4).max(pad + icon_sz + 32),
                bottom,
            };
            let _ = DrawTextW(
                dc,
                &mut wname,
                &mut name_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );

            SelectObject(dc, HGDIOBJ(meta_font.0));
            let _ = SetTextColor(dc, colorref(muted));
            let mut wsize: Vec<u16> = OsStr::new(&size_label).encode_wide().collect();
            let mut size_rc = RECT {
                left: card_w as i32 - pad - size_col_w,
                top,
                right: card_w as i32 - pad,
                bottom,
            };
            let _ = DrawTextW(
                dc,
                &mut wsize,
                &mut size_rc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, prev_f);
        }

        if truncated {
            let footer_y = pad + (visible_count as i32) * row_h;
            let prev_f = SelectObject(dc, HGDIOBJ(meta_font.0));
            let _ = SetTextColor(dc, colorref(muted));
            let footer_text = format!("…共 {} 项（右键操作单个或全部文件）", files.len());
            let mut wf: Vec<u16> = OsStr::new(&footer_text).encode_wide().collect();
            let mut frc = RECT {
                left: pad,
                top: footer_y,
                right: card_w as i32 - pad,
                bottom: card_h as i32 - pad / 2,
            };
            let _ = DrawTextW(
                dc,
                &mut wf,
                &mut frc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, prev_f);
        }

        let mut rgba = vec![0u8; px_count * 4];
        for (dst, src) in rgba.chunks_exact_mut(4).zip(slice.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(name_font.0));
        let _ = DeleteObject(HGDIOBJ(meta_font.0));
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(dc);

        let img = RgbaImage::from_raw(card_w, card_h, rgba).ok_or("文件卡片像素无效")?;
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("编码文件卡片 PNG 失败：{e}"))?;
        let meta = FilePinMeta {
            files: files.to_vec(),
            row_bands,
            image_height: card_h,
        };
        Ok((png.into_inner(), logical_w, logical_h, meta))
    }
}

/// 用系统默认程序打开指定文件（P13）。
pub fn open_file_default(path: &Path) -> Result<(), String> {
    let verb: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
    let h = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if (h.0 as isize) <= 32 {
        return Err(format!("打开文件失败（错误码 {}）", h.0 as isize));
    }
    Ok(())
}

/// 规范化供 `explorer.exe /select,"..."` 使用的 Windows 路径：
/// 优先 `canonicalize`，剥离 `\\?\` 扩展前缀并将正斜杠统一为反斜杠。
fn normalize_explorer_path(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or_else(|| raw.into_owned());
    stripped.replace('/', r"\")
}

/// 在 Windows 资源管理器中准确打开所在文件夹并高亮选中指定文件（P13）。
///
/// 使用 `CommandExt::raw_arg` 避免 Rust 对 `/select,"..."` 中的双引号做反斜杠转义，
/// 防止 `explorer.exe` 解析失败回落到「此电脑/文档」。
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let mut cmd = std::process::Command::new("explorer.exe");
    if path.exists() {
        let normalized = normalize_explorer_path(path);
        cmd.raw_arg(format!("/select,\"{normalized}\""));
    } else if let Some(parent) = path.parent().filter(|p| p.exists()) {
        let normalized = normalize_explorer_path(parent);
        cmd.raw_arg(format!("\"{normalized}\""));
    } else {
        return Err(format!("文件或目录不存在：{}", path.display()));
    }
    cmd.spawn()
        .map_err(|e| format!("打开资源管理器失败：{e}"))?;
    Ok(())
}

/// 打开原生 Windows 文件夹选择对话框，并直接定位到 `initial_dir`（解决 GPUI `PathPromptOptions` 无初始目录字段的问题）。
pub fn pick_folder_with_initial(title: &str, initial_dir: Option<&Path>) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
        IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();
        let picked = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                .ok()?;
            let title_w: Vec<u16> = OsStr::new(title).encode_wide().chain(Some(0)).collect();
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));

            if let Some(dir) = initial_dir {
                // 若目标目录尚不存在则优先尝试创建，或回退到最近的已存在父目录
                let resolved = if dir.exists() {
                    Some(dir.to_path_buf())
                } else if std::fs::create_dir_all(dir).is_ok() {
                    Some(dir.to_path_buf())
                } else {
                    dir.ancestors().find(|p| p.exists()).map(Path::to_path_buf)
                };
                if let Some(existing) = resolved {
                    let norm = normalize_explorer_path(&existing);
                    let dir_w: Vec<u16> =
                        OsStr::new(&norm).encode_wide().chain(Some(0)).collect();
                    if let Ok(item) =
                        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(dir_w.as_ptr()), None)
                    {
                        let _ = dialog.SetFolder(&item);
                    }
                }
            }

            dialog.Show(None).ok()?;
            let result = dialog.GetResult().ok()?;
            let raw_name = result.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path_str = raw_name.to_string().ok();
            CoTaskMemFree(Some(raw_name.0 as *const std::ffi::c_void));
            path_str.map(PathBuf::from)
        })();

        if should_uninit {
            CoUninitialize();
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_renders_file_card_with_row_hit_testing() {
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(2048), "2.0 KB");
        assert_eq!(format_file_size(5 * 1024 * 1024), "5.0 MB");

        let files = vec![PathBuf::from(r"C:\Windows\notepad.exe"), PathBuf::from(r"C:\Windows\explorer.exe")];
        let (png, w, h, meta) = render_file_card_png(&files, false, 1.0, 1080).expect("render file card");
        assert!(!png.is_empty());
        assert_eq!(w, 340);
        assert!(h >= 60);
        assert_eq!(meta.row_bands.len(), 2);
        assert_eq!(meta.hit_file_at(15, h as i32), Some(&files[0]));
        assert_eq!(meta.hit_file_at((h - 15) as i32, h as i32), Some(&files[1]));
    }
}
