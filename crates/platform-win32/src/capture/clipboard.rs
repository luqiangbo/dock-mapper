use arboard::{Clipboard, ImageData};
use std::{borrow::Cow, thread, time::Duration};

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
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Text(String),
}

/// 读取当前系统剪贴板内容（图片优先于非空纯文本）。
pub fn read_current_clipboard() -> Option<SystemClipboardPayload> {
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
            return Some(SystemClipboardPayload::Text(text));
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
        SystemClipboardPayload::Text(text) => {
            feed(b"txt:");
            feed(text.as_bytes());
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
