use arboard::{Clipboard, ImageData};
use std::ffi::OsStr;
use std::mem::size_of_val;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::{borrow::Cow, thread, time::Duration};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_BITFIELDS, BI_RGB, BITMAPINFOHEADER, BITMAPV5HEADER, LCS_GM_IMAGES,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};
use windows::core::PCWSTR;

mod recent;

struct ClipboardGuard {
    temporary_owner: Option<HWND>,
}

impl ClipboardGuard {
    fn open(owner: Option<HWND>, writing: bool) -> Result<Self, String> {
        // EmptyClipboard 需要有效所有者。非截图操作使用仅在这次写入期间存活的消息窗。
        let temporary_owner = if writing && owner.is_none() {
            Some(
                unsafe {
                    CreateWindowExW(
                        Default::default(),
                        windows::core::w!("STATIC"),
                        None,
                        Default::default(),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        None,
                        None,
                    )
                }
                .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        if let Err(e) = unsafe { OpenClipboard(owner.or(temporary_owner)) } {
            if let Some(hwnd) = temporary_owner {
                drop(unsafe { DestroyWindow(hwnd) });
            }
            return Err(format!("打开剪贴板失败：{e}"));
        }
        Ok(Self { temporary_owner })
    }

    fn read<R>(&self, format: u32, decode: impl FnOnce(&[u8]) -> Option<R>) -> Option<R> {
        // 系统持有句柄；借用不得逃出锁和剪贴板生命周期。
        unsafe {
            let mem = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(mem);
            if size == 0 || size > isize::MAX as usize {
                return None;
            }
            let lock = MemoryLock::new(mem).ok()?;
            decode(std::slice::from_raw_parts(lock.ptr, size))
        }
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        if let Err(err) = unsafe { CloseClipboard() } {
            tracing::warn!(%err, "关闭剪贴板失败");
        }
        if let Some(hwnd) = self.temporary_owner.take()
            && let Err(e) = unsafe { DestroyWindow(hwnd) }
        {
            tracing::warn!(%e, "释放剪贴板消息窗失败");
        }
    }
}

struct MemoryLock {
    mem: HGLOBAL,
    ptr: *mut u8,
}

impl MemoryLock {
    fn new(mem: HGLOBAL) -> Result<Self, String> {
        let ptr = unsafe { GlobalLock(mem) }.cast::<u8>();
        if ptr.is_null() {
            return Err("锁定剪贴板内存失败".into());
        }
        Ok(Self { mem, ptr })
    }
}

impl Drop for MemoryLock {
    fn drop(&mut self) {
        // 最后一次解锁返回零。
        drop(unsafe { GlobalUnlock(self.mem) });
    }
}

struct OwnedBlock(Option<HGLOBAL>);

impl OwnedBlock {
    fn fill(len: usize, fill: impl FnOnce(&mut [u8])) -> Result<Self, String> {
        if len == 0 || len > isize::MAX as usize {
            return Err("剪贴板数据长度无效".into());
        }
        let mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, len) }.map_err(|e| e.to_string())?;
        let block = Self(Some(mem));
        let lock = MemoryLock::new(mem)?;
        // 本次分配的可移动内存在 guard 期间独占。
        fill(unsafe { std::slice::from_raw_parts_mut(lock.ptr, len) });
        Ok(block)
    }
}

impl Drop for OwnedBlock {
    fn drop(&mut self) {
        if let Some(mem) = self.0.take() {
            drop(unsafe { GlobalFree(Some(mem)) });
        }
    }
}

fn publish(owner: Option<HWND>, blocks: &mut [(u32, OwnedBlock)]) -> Result<u32, String> {
    let _clipboard = with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || {
        ClipboardGuard::open(owner, true)
    })?;
    unsafe { EmptyClipboard() }.map_err(|e| e.to_string())?;
    for (format, block) in blocks {
        let mem = block.0.ok_or("剪贴板数据已提交")?;
        unsafe { SetClipboardData(*format, Some(HANDLE(mem.0))) }.map_err(|e| e.to_string())?;
        block.0 = None; // 所有权已转移给 Windows，后续格式失败也不能释放这块内存。
    }
    Ok(crate::clipboard::listener::current_clipboard_sequence())
}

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
        let Ok(_guard) = ClipboardGuard::open(None, false) else {
            return Vec::new();
        };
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
        out
    }
}

/// 读取当前 Windows 剪贴板中的 `CF_HTML` 原始内容（P12）。
pub fn read_clipboard_html() -> Option<String> {
    let fmt = cf_html_format_id();
    if fmt == 0 {
        return None;
    }
    let guard = ClipboardGuard::open(None, false).ok()?;
    guard.read(fmt, |bytes| {
        let bytes = &bytes[..bytes.len().min(512 * 1024)];
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let text = String::from_utf8_lossy(&bytes[..end]).to_string();
        (!text.trim().is_empty()).then_some(text)
    })
}

fn wide_block(words: &[u16], header: Option<DROPFILES>) -> Result<OwnedBlock, String> {
    let offset = if header.is_some() {
        size_of::<DROPFILES>()
    } else {
        0
    };
    OwnedBlock::fill(offset + size_of_val(words), |bytes| unsafe {
        if let Some(header) = header {
            bytes
                .as_mut_ptr()
                .cast::<DROPFILES>()
                .write_unaligned(header);
        }
        std::ptr::copy_nonoverlapping(
            words.as_ptr().cast::<u8>(),
            bytes.as_mut_ptr().add(offset),
            size_of_val(words),
        );
    })
}

fn file_block(paths: &[PathBuf]) -> Result<OwnedBlock, String> {
    if paths.is_empty() {
        return Err("没有可复制的文件".into());
    }
    let mut words = Vec::new();
    for path in paths {
        words.extend(path.as_os_str().encode_wide());
        words.push(0);
    }
    words.push(0);
    wide_block(
        &words,
        Some(DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        }),
    )
}

pub fn write_files(paths: &[PathBuf]) -> Result<(), String> {
    publish(None, &mut [(CF_HDROP.0 as u32, file_block(paths)?)]).map(|_| ())
}

pub fn write_file_and_rgba(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    let len = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n > 0 && n as usize == rgba.len())
        .ok_or("剪贴板图片尺寸无效")?;
    let offset = size_of::<BITMAPINFOHEADER>();
    let dib = OwnedBlock::fill(offset + rgba.len(), |bytes| {
        let header = BITMAPINFOHEADER {
            biSize: offset as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: len,
            ..Default::default()
        };
        unsafe {
            bytes
                .as_mut_ptr()
                .cast::<BITMAPINFOHEADER>()
                .write_unaligned(header);
        }
        crate::pin::native_pin::rgba_to_bgra_fast(rgba, &mut bytes[offset..]);
    })?;
    publish(
        None,
        &mut [
            (CF_HDROP.0 as u32, file_block(&[path.to_owned()])?),
            (CF_DIB.0 as u32, dib),
        ],
    )
    .map(|_| ())
}

pub fn write_html_and_text(html: &str, plain: &str) -> Result<(), String> {
    let fmt = cf_html_format_id();
    if fmt == 0 {
        return Err("注册 HTML 剪贴板格式失败".into());
    }
    let wide: Vec<_> = plain.encode_utf16().chain([0]).collect();
    let rich = OwnedBlock::fill(html.len() + 1, |bytes| {
        bytes[..html.len()].copy_from_slice(html.as_bytes());
        bytes[html.len()] = 0;
    })?;
    publish(
        None,
        &mut [
            (CF_UNICODETEXT.0 as u32, wide_block(&wide, None)?),
            (fmt, rich),
        ],
    )
    .map(|_| ())
}

fn fill_capture_dib(dst: &mut [u8], row_bytes: usize, bgra: &[u8], stride: usize) {
    // 正高度 DIB 兼容 Office，倒序复制物理行，跳过选区以外的像素。
    for (row, src) in dst.rchunks_exact_mut(row_bytes).zip(bgra.chunks(stride)) {
        row.copy_from_slice(&src[..row_bytes]);
    }
}

fn capture_header(width: u32, height: u32, byte_len: u32) -> BITMAPV5HEADER {
    BITMAPV5HEADER {
        bV5Size: size_of::<BITMAPV5HEADER>() as u32,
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
    let block = capture_block(width, height, stride, bgra, byte_len)?;
    let seq = publish(
        Some(HWND(owner as *mut _)),
        &mut [(CF_DIBV5.0 as u32, block)],
    )?;
    recent::store_bgra(seq, width, height, stride, bgra);
    Ok(())
}

fn capture_block(
    width: u32,
    height: u32,
    stride: usize,
    bgra: &[u8],
    byte_len: u32,
) -> Result<OwnedBlock, String> {
    let row_bytes = width as usize * 4;
    let header_len = size_of::<BITMAPV5HEADER>();
    let header = capture_header(width, height, byte_len);
    OwnedBlock::fill(header_len + byte_len as usize, |bytes| {
        unsafe {
            bytes
                .as_mut_ptr()
                .cast::<BITMAPV5HEADER>()
                .write_unaligned(header);
        }
        fill_capture_dib(&mut bytes[header_len..], row_bytes, bgra, stride);
    })
}

#[cfg(test)]
pub(crate) fn synthetic_toolbar_copy() -> SystemClipboardPayload {
    // 使用和工具栏相同的系统内存、DIB 和缓存代码，不清空用户的系统剪贴板。
    let (w, h) = (666u32, 1020u32);
    let stride = 4 * (w as usize + 8);
    let src = [11u8, 22, 33, 255].repeat(stride * h as usize / 4);
    let block = capture_block(w, h, stride, &src, w * h * 4).unwrap();
    let mem = block.0.unwrap();
    let lock = MemoryLock::new(mem).unwrap();
    let data = unsafe { std::slice::from_raw_parts(lock.ptr, GlobalSize(mem)) };
    let dib = decode_dib(data).unwrap();
    let seq = crate::clipboard::listener::current_clipboard_sequence();
    assert_ne!(seq, 0);
    recent::store_bgra(seq, w, h, stride, &src);
    let payload = recent::take(seq).expect("命中刚复制的截图");
    assert!(recent::take(seq).is_none());
    let SystemClipboardPayload::Image { rgba, .. } = &payload else {
        panic!("期待图片")
    };
    assert_eq!(&rgba[..4], &[33, 22, 11, 255]);
    assert_eq!(rgba.as_slice(), dib.bytes.as_ref());
    payload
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

// image 0.25.10 对 V5 位域固定跳过 12 字节。按实际头长和掩码选择像素起点。
// 仅处理已知的无压缩布局，不猜测带调色板、颜色配置文件或非标准掩码的数据。
fn decode_dib(bytes: &[u8]) -> Option<ImageData<'static>> {
    fn word(data: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            data.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }
    const MASKS: [u8; 12] = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0];
    let size = word(bytes, 0)? as usize;
    if !matches!(size, 40 | 108 | 124)
        || bytes.len() < size
        || word(bytes, 32)? != 0
        || (size == 124 && (word(bytes, 112)? != 0 || word(bytes, 116)? != 0))
    {
        return None;
    }
    let width = usize::try_from(word(bytes, 4)? as i32).ok()?;
    let signed_h = word(bytes, 8)? as i32;
    let height = signed_h.checked_abs()? as usize;
    let planes_bits = word(bytes, 12)?;
    let bpp = match planes_bits {
        0x00200001 => 4,
        0x00180001 => 3,
        _ => return None,
    };
    let compression = word(bytes, 16)?;
    let fields = compression == BI_BITFIELDS.0;
    let stride = (width.checked_mul(bpp)?.checked_add(3)?) & !3;
    let len = stride.checked_mul(height)?;
    let output = width.checked_mul(height)?.checked_mul(4)?;
    let reported = word(bytes, 20)? as usize;
    if output == 0 || output > 256 * 1024 * 1024 || (reported != 0 && reported != len) {
        return None;
    }
    let mut offset = size;
    if fields {
        if bpp != 4 || bytes.get(40..52)? != MASKS {
            return None;
        }
        if size == 40 || (bytes.len() >= size + 12 + len && bytes.get(size..size + 12)? == MASKS) {
            offset += 12;
        }
    } else if compression != BI_RGB.0 {
        return None;
    }
    let alpha = if size >= 108 { word(bytes, 52)? } else { 0 };
    if !matches!(alpha, 0 | 0xff000000) {
        return None;
    }
    let src = bytes.get(offset..offset + len)?;
    let mut rgba = vec![0; output];
    for (i, row) in rgba.chunks_exact_mut(width * 4).enumerate() {
        let y = if signed_h < 0 { i } else { height - 1 - i };
        let line = &src[y * stride..(y + 1) * stride];
        if bpp == 4 {
            crate::pin::native_pin::rgba_to_bgra_fast(line, row);
            if alpha == 0 {
                for a in row[3..].iter_mut().step_by(4) {
                    *a = 255;
                }
            }
        } else {
            for (pixel, rgb) in row.chunks_exact_mut(4).zip(line.chunks_exact(3)) {
                pixel.copy_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
            }
        }
    }
    Some(ImageData {
        width,
        height,
        bytes: Cow::Owned(rgba),
    })
}

pub(crate) fn read_clipboard_image(
    cb: &mut Clipboard,
) -> Result<ImageData<'static>, arboard::Error> {
    let png = unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) };
    let available = |fmt| unsafe { IsClipboardFormatAvailable(fmt).is_ok() };
    if png != 0 && available(png) {
        if let Ok(img) = cb.get_image() {
            return Ok(img);
        }
    }
    if (available(CF_DIBV5.0 as u32) || available(CF_DIB.0 as u32))
        && let Ok(guard) = ClipboardGuard::open(None, false)
    {
        for fmt in [CF_DIBV5, CF_DIB] {
            if available(fmt.0 as u32)
                && let Some(img) = guard.read(fmt.0 as u32, decode_dib)
            {
                return Ok(img);
            }
        }
    }
    cb.get_image()
}

pub use recent::invalidate_recent;

/// 读取当前系统剪贴板内容（优先级：`CF_HDROP` 文件列表 > 位图图片 > 非空文本/富文本）。
pub fn read_current_clipboard() -> Result<Option<SystemClipboardPayload>, String> {
    read_clipboard_snapshot().map(|(_, payload, _)| payload)
}

/// 返回经过前后校验的剪贴板序列号、内容和本进程截图缓存命中状态。
pub fn read_clipboard_snapshot() -> Result<(u32, Option<SystemClipboardPayload>, bool), String> {
    with_clipboard_retry(CLIPBOARD_RETRY_ATTEMPTS, CLIPBOARD_RETRY_DELAY, || {
        let before = crate::clipboard::listener::current_clipboard_sequence();
        let (result, cached) = match recent::take(before) {
            Some(image) => (Some(image), true),
            None => (read_payload()?, false),
        };
        if before != crate::clipboard::listener::current_clipboard_sequence() {
            return Err("剪贴板内容正在变化，请重试".into());
        }
        Ok((before, result, cached))
    })
}

fn read_payload() -> Result<Option<SystemClipboardPayload>, String> {
    let available = |format| unsafe { IsClipboardFormatAvailable(format).is_ok() };
    if available(CF_HDROP.0 as u32) {
        let files = read_clipboard_files();
        if files.is_empty() {
            return Err("无法读取剪贴板文件列表".into());
        }
        return Ok(Some(SystemClipboardPayload::Files(files)));
    }
    let mut cb = Clipboard::new().map_err(|e| format!("打开剪贴板失败：{e}"))?;
    match read_clipboard_image(&mut cb) {
        Ok(img) => {
            let expected = img.width.saturating_mul(img.height).saturating_mul(4);
            if img.width == 0 || img.height == 0 || img.bytes.len() != expected {
                return Err("剪贴板图片像素无效".into());
            }
            return Ok(Some(SystemClipboardPayload::Image {
                width: img.width as u32,
                height: img.height as u32,
                rgba: img.bytes.into_owned(),
            }));
        }
        Err(e) if available(CF_DIB.0 as u32) || available(CF_DIBV5.0 as u32) => {
            return Err(format!("读取剪贴板图片失败：{e}"));
        }
        Err(_) => {}
    }
    if available(CF_UNICODETEXT.0 as u32) {
        let plain = cb
            .get_text()
            .map_err(|e| format!("读取剪贴板文本失败：{e}"))?;
        if !plain.trim().is_empty() {
            return Ok(Some(SystemClipboardPayload::Text {
                plain,
                html: read_clipboard_html(),
            }));
        }
    }
    Ok(None)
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
    fn toolbar_dib_roundtrip_preserves_first_and_last_pixels() {
        fn decode_capture_dib(
            header: &BITMAPV5HEADER,
            pixels: &[u8],
        ) -> Option<ImageData<'static>> {
            let mut bytes = vec![0; size_of::<BITMAPV5HEADER>()];
            unsafe {
                bytes
                    .as_mut_ptr()
                    .cast::<BITMAPV5HEADER>()
                    .write_unaligned(*header);
            }
            bytes.extend_from_slice(pixels);
            decode_dib(&bytes)
        }
        let mut header = capture_header(2, 2, 16);
        let mut pixels = [0; 16];
        fill_capture_dib(
            &mut pixels,
            8,
            &[
                1, 2, 3, 255, 4, 5, 6, 255, 0, 0, 0, 0, 7, 8, 9, 255, 10, 11, 12, 255,
            ],
            12,
        );
        let image = decode_capture_dib(&header, &pixels).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(
            image.bytes.as_ref(),
            &[3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
        assert!(decode_capture_dib(&header, &pixels[..15]).is_none());
        let mut duplicate = vec![0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0];
        duplicate.extend_from_slice(&pixels);
        assert_eq!(
            decode_capture_dib(&header, &duplicate).unwrap().bytes,
            image.bytes
        );
        header.bV5Height = -2;
        assert_eq!(
            &decode_capture_dib(&header, &pixels).unwrap().bytes[..4],
            &[9, 8, 7, 255]
        );
        header.bV5Height = 2;
        header.bV5RedMask = 0;
        assert!(decode_capture_dib(&header, &pixels).is_none());
    }

    #[test]
    fn top_down_rgb_accepts_row_padding_and_ignores_reserved_alpha() {
        for bits in [24u8, 32] {
            let mut dib = vec![0; 40];
            dib[0] = 40;
            dib[4] = 1;
            dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
            dib[12] = 1;
            dib[14] = bits;
            dib.extend_from_slice(&[3, 2, 1, 0, 6, 5, 4, 9]);
            assert_eq!(
                decode_dib(&dib).unwrap().bytes.as_ref(),
                &[1, 2, 3, 255, 4, 5, 6, 255]
            );
            assert!(decode_dib(&dib[..47]).is_none());
            dib[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
            assert!(decode_dib(&dib).is_none());
        }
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
