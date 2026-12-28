use arboard::{Clipboard, ImageData};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::{borrow::Cow, thread, time::Duration};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::core::PCWSTR;

const CLIPBOARD_RETRY_ATTEMPTS: usize = 5;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(40);

fn with_clipboard_retry<T>(
    attempts: usize,
    delay: Duration,
    mut operation: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let total = attempts.max(1);
    let mut last_error = String::new();
    for attempt in 0..total {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) => {
                last_error = error;
                if attempt + 1 < total && !delay.is_zero() {
                    thread::sleep(delay);
                }
            }
        }
    }
    Err(last_error)
}

fn cf_html_format_id() -> u32 {
    let name: Vec<u16> = OsStr::new("HTML Format")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) }
}

/// 读取当前 Windows 剪贴板中的 `CF_HDROP` 文件路径列表（P13/P14）。
pub fn read_clipboard_files() -> Vec<PathBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
            return Vec::new();
        }
        if OpenClipboard(None).is_err() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) {
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len as usize) + 1];
                    let copied = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if copied > 0 {
                        let s = String::from_utf16_lossy(&buf[..copied as usize]);
                        out.push(PathBuf::from(s));
                    }
                }
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// 读取当前 Windows 剪贴板中的 `CF_HTML` 原始内容（P12）。
pub fn read_clipboard_html() -> Option<String> {
    let fmt = cf_html_format_id();
    if fmt == 0 {
        return None;
    }
    unsafe {
        if IsClipboardFormatAvailable(fmt).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let mut result = None;
        if let Ok(handle) = GetClipboardData(fmt) {
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u8;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < 512 * 1024 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf8_lossy(slice).to_string();
                if !text.trim().is_empty() {
                    result = Some(text);
                }
                let _ = GlobalUnlock(hglobal);
            }
        }
        let _ = CloseClipboard();
        result
    }
}

fn alloc_hdrop_bytes(paths: &[PathBuf]) -> Result<HGLOBAL, String> {
    let mut wide_list: Vec<u16> = Vec::new();
    for p in paths {
        wide_list.extend(OsStr::new(p).encode_wide());
        wide_list.push(0);
    }
    wide_list.push(0);
    let header_sz = std::mem::size_of::<DROPFILES>();
    let total_sz = header_sz + wide_list.len() * 2;
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, total_sz)
            .map_err(|e| format!("分配 CF_HDROP 内存失败：{e}"))?;
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("锁定 CF_HDROP 内存失败".into());
        }
        let dropfiles = DROPFILES {
            pFiles: header_sz as u32,
            pt: Default::default(),
            fNC: false.into(),
            fWide: true.into(),
        };
        std::ptr::write(ptr as *mut DROPFILES, dropfiles);
        std::ptr::copy_nonoverlapping(
            wide_list.as_ptr(),
            ptr.add(header_sz) as *mut u16,
            wide_list.len(),
        );
        let _ = GlobalUnlock(hglobal);
        Ok(hglobal)
    }
}

fn alloc_dib_bytes(width: u32, height: u32, rgba: &[u8]) -> Result<HGLOBAL, String> {
    let header_sz = std::mem::size_of::<BITMAPINFOHEADER>();
    let px_bytes = (width as usize) * (height as usize) * 4;
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, header_sz + px_bytes)
            .map_err(|e| format!("分配 CF_DIB 内存失败：{e}"))?;
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("锁定 CF_DIB 内存失败".into());
        }
        let bih = BITMAPINFOHEADER {
            biSize: header_sz as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: px_bytes as u32,
            ..Default::default()
        };
        std::ptr::write(ptr as *mut BITMAPINFOHEADER, bih);
        let dst = std::slice::from_raw_parts_mut(ptr.add(header_sz), px_bytes);
        for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let _ = GlobalUnlock(hglobal);
        Ok(hglobal)
    }
}

/// 将一个或多个文件路径以 `CF_HDROP` 写入系统剪贴板（P13 复制此文件/全部文件）。
pub fn write_files(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("没有可复制的文件".into());
    }
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败：{e}"))?;
        let _ = EmptyClipboard();
        let hdrop = alloc_hdrop_bytes(paths)?;
        if let Err(e) = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hdrop.0))) {
            let _ = GlobalFree(Some(hdrop));
            let _ = CloseClipboard();
            return Err(format!("写入文件剪贴板失败：{e}"));
        }
        let _ = CloseClipboard();
        Ok(())
    })
}

/// 同时将动图文件（`CF_HDROP`）与当前帧图像（`CF_DIB`）写入剪贴板（P14 `Ctrl+C`）。
pub fn write_file_and_rgba(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let paths = vec![path.to_path_buf()];
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败：{e}"))?;
        let _ = EmptyClipboard();
        let hdrop = alloc_hdrop_bytes(&paths)?;
        if let Err(e) = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hdrop.0))) {
            let _ = GlobalFree(Some(hdrop));
            let _ = CloseClipboard();
            return Err(format!("写入动图文件剪贴板失败：{e}"));
        }
        if let Ok(hdib) = alloc_dib_bytes(width, height, rgba) {
            if SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(hdib.0))).is_err() {
                let _ = GlobalFree(Some(hdib));
            }
        }
        let _ = CloseClipboard();
        Ok(())
    })
}

/// 同时写入 `CF_HTML` 与 `CF_UNICODETEXT`（P12 `Ctrl+Alt+C`）。
pub fn write_html_and_text(html: &str, plain: &str) -> Result<(), String> {
    let fmt = cf_html_format_id();
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || unsafe {
        OpenClipboard(None).map_err(|e| format!("打开剪贴板失败：{e}"))?;
        let _ = EmptyClipboard();
        let wide: Vec<u16> = OsStr::new(plain)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        if let Ok(htext) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let ptr = GlobalLock(htext) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(htext);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(htext.0))).is_err() {
                    let _ = GlobalFree(Some(htext));
                }
            } else {
                let _ = GlobalFree(Some(htext));
            }
        }
        if fmt != 0 {
            let mut bytes = html.as_bytes().to_vec();
            bytes.push(0);
            if let Ok(hhtml) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) {
                let ptr = GlobalLock(hhtml) as *mut u8;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                    let _ = GlobalUnlock(hhtml);
                    if SetClipboardData(fmt, Some(HANDLE(hhtml.0))).is_err() {
                        let _ = GlobalFree(Some(hhtml));
                    }
                } else {
                    let _ = GlobalFree(Some(hhtml));
                }
            }
        }
        let _ = CloseClipboard();
        Ok(())
    })
}

fn fill_capture_dib(dst: &mut [u8], row_bytes: usize, bgra: &[u8], stride: usize) {
    // 正高度 DIB 兼容 Office，倒序复制物理行，跳过选区以外的像素。
    for (row, src) in dst.rchunks_exact_mut(row_bytes).zip(bgra.chunks(stride)) {
        row.copy_from_slice(&src[..row_bytes]);
    }
}

/// 普通不透明截图直接写入无损 DIBV5，避免持有剪贴板期间压缩大幅 PNG。
pub fn write_capture_bgra(
    owner: isize,
    width: u32,
    height: u32,
    stride: usize,
    bgra: &[u8],
) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPV5HEADER, LCS_GM_IMAGES};
    use windows::Win32::System::Ole::CF_DIBV5;

    let byte_len = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .ok_or("截图剪贴板尺寸过大")?;
    let row_bytes = width as usize * 4;
    if owner == 0
        || byte_len == 0
        || stride < row_bytes
        || bgra.len() < row_bytes
        || (bgra.len() - row_bytes) / stride < height as usize - 1
    {
        return Err("截图剪贴板尺寸无效".into());
    }
    let header_len = size_of::<BITMAPV5HEADER>();
    let header = BITMAPV5HEADER {
        bV5Size: header_len as u32,
        bV5Width: width as i32,
        bV5Height: height as i32,
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5SizeImage: byte_len,
        bV5RedMask: 0x00ff0000,
        bV5GreenMask: 0x0000ff00,
        bV5BlueMask: 0x000000ff,
        bV5AlphaMask: 0xff000000,
        bV5CSType: 0x7352_4742, // LCS_sRGB
        bV5Intent: LCS_GM_IMAGES as u32,
        ..Default::default()
    };
    // SAFETY: 分配完整头部和像素区，锁定期间独占写入。仅 SetClipboardData 成功后转移所有权。
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, header_len + byte_len as usize)
            .map_err(|e| e.to_string())?;
        let ptr = GlobalLock(mem).cast::<u8>();
        if ptr.is_null() {
            drop(GlobalFree(Some(mem)));
            return Err("锁定截图剪贴板内存失败".into());
        }
        ptr.cast::<BITMAPV5HEADER>().write(header);
        let pixels = std::slice::from_raw_parts_mut(ptr.add(header_len), byte_len as usize);
        fill_capture_dib(pixels, row_bytes, bgra, stride);
        // 最后一次解锁返回零，不能据此判定失败。
        let _ = GlobalUnlock(mem);
        let result = with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || {
            OpenClipboard(Some(HWND(owner as *mut _))).map_err(|e| e.to_string())?;
            let result = EmptyClipboard()
                .and_then(|()| SetClipboardData(CF_DIBV5.0 as u32, Some(HANDLE(mem.0))))
                .map(|_| ())
                .map_err(|e| e.to_string());
            if let Err(err) = CloseClipboard() {
                tracing::warn!("关闭截图剪贴板失败：{err}");
            }
            result
        });
        if result.is_err() {
            drop(GlobalFree(Some(mem)));
        }
        result
    }
}

pub fn write_rgba(width: u32, height: u32, raw: &[u8]) -> Result<(), String> {
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || {
        Clipboard::new()
            .map_err(|error| error.to_string())?
            .set_image(ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(raw),
            })
            .map_err(|error| error.to_string())
    })
}

pub fn write_png(data: &[u8]) -> Result<(), String> {
    let rgba = image::load_from_memory(data)
        .map_err(|error| error.to_string())?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    write_rgba(width, height, raw.as_slice())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemClipboardPayload {
    Files(Vec<PathBuf>),
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Text {
        plain: String,
        html: Option<String>,
    },
}

/// 读取当前系统剪贴板内容（优先级：`CF_HDROP` 文件列表 > 位图图片 > 非空文本/富文本）。
pub fn read_current_clipboard() -> Option<SystemClipboardPayload> {
    let files = read_clipboard_files();
    if !files.is_empty() {
        return Some(SystemClipboardPayload::Files(files));
    }
    let mut cb = Clipboard::new().ok()?;
    if let Ok(img) = cb.get_image() {
        let expected = img.width.saturating_mul(img.height).saturating_mul(4);
        if img.width > 0 && img.height > 0 && img.bytes.len() == expected {
            return Some(SystemClipboardPayload::Image {
                width: img.width as u32,
                height: img.height as u32,
                rgba: img.bytes.into_owned(),
            });
        }
    }
    if let Ok(text) = cb.get_text() {
        if !text.trim().is_empty() {
            let html = read_clipboard_html();
            return Some(SystemClipboardPayload::Text { plain: text, html });
        }
    }
    None
}

/// 计算剪贴板内容的 FNV-1a 64-bit 去重哈希（用于 `Ctrl+2` 区分同一剪贴板内容是否刚被贴出过）。
pub fn compute_clipboard_payload_hash(payload: &SystemClipboardPayload) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01B3;
    let mut hash = OFFSET_BASIS;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(PRIME);
        }
    };
    match payload {
        SystemClipboardPayload::Files(paths) => {
            feed(b"files:");
            for p in paths {
                feed(p.to_string_lossy().as_bytes());
                feed(&[0]);
            }
        }
        SystemClipboardPayload::Image {
            width,
            height,
            rgba,
        } => {
            feed(b"img:");
            feed(&width.to_le_bytes());
            feed(&height.to_le_bytes());
            feed(rgba);
        }
        SystemClipboardPayload::Text { plain, html } => {
            feed(b"txt:");
            feed(plain.as_bytes());
            if let Some(h) = html {
                feed(b"|html:");
                feed(h.as_bytes());
            }
        }
    }
    hash
}

pub fn write_text(value: String) -> Result<(), String> {
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || {
        Clipboard::new()
            .map_err(|error| error.to_string())?
            .set_text(value.as_str())
            .map_err(|error| error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_capture_is_rejected_before_opening_clipboard() {
        assert!(write_capture_bgra(1, 1, 2, 8, &[0; 11]).is_err());
        assert!(write_capture_bgra(1, 2, 1, 4, &[0; 8]).is_err());
    }

    #[test]
    fn capture_dib_preserves_colors_and_bottom_up_rows() {
        let mut out = [0; 8];
        fill_capture_dib(&mut out, 4, &[1, 2, 3, 255, 0, 0, 0, 0, 7, 8, 9, 255], 8);
        assert_eq!(out, [7, 8, 9, 255, 1, 2, 3, 255]);
    }

    #[test]
    fn retries_transient_clipboard_lock_until_success() {
        let mut tries = 0;
        let result = with_clipboard_retry(4, Duration::ZERO, || {
            tries += 1;
            if tries < 3 {
                Err("clipboard busy".into())
            } else {
                Ok("copied")
            }
        });
        assert_eq!(result.unwrap(), "copied");
        assert_eq!(tries, 3);
    }

    #[test]
    fn returns_last_error_when_clipboard_remains_locked() {
        let mut tries = 0;
        let result = with_clipboard_retry(3, Duration::ZERO, || {
            tries += 1;
            Err::<(), String>(format!("locked-{tries}"))
        });
        assert_eq!(result.unwrap_err(), "locked-3");
        assert_eq!(tries, 3);
    }
}
