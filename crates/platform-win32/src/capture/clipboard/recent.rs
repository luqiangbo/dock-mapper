//! 只保留最后一次小选区，绝不持有整屏来源。命中后把像素所有权移交给贴图。
use super::SystemClipboardPayload;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(4);

struct Entry {
    sequence: u32,
    expires: Instant,
    image: SystemClipboardPayload,
}

#[derive(Default)]
struct Recent {
    item: Option<Entry>,
    timer: bool,
}

static CACHE: Mutex<Recent> = Mutex::new(Recent {
    item: None,
    timer: false,
});

impl Recent {
    fn take(&mut self, sequence: u32, now: Instant) -> Option<SystemClipboardPayload> {
        self.item
            .take()
            .filter(|item| sequence != 0 && item.sequence == sequence && now < item.expires)
            .map(|item| item.image)
    }
}

pub fn invalidate_recent(sequence: u32) {
    if let Ok(mut state) = CACHE.lock()
        && state.item.as_ref().is_some_and(|e| e.sequence != sequence)
    {
        state.item = None;
    }
}

pub(super) fn take(sequence: u32) -> Option<SystemClipboardPayload> {
    CACHE.lock().ok()?.take(sequence, Instant::now())
}

// 仅接收 write_capture_bgra 校验过的选区。内存不足时仍可从系统剪贴板读取。
fn copy_selection(width: u32, height: u32, stride: usize, bgra: &[u8]) -> Option<Vec<u8>> {
    let row = (width as usize).checked_mul(4)?;
    let len = row.checked_mul(height as usize)?;
    if len == 0 || len > MAX_BYTES || stride < row {
        return None;
    }
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(len).ok()?;
    rgba.resize(len, 0);
    let mut rows = bgra.chunks(stride);
    for dst in rgba.chunks_exact_mut(row) {
        crate::pin::native_pin::rgba_to_bgra_fast(rows.next()?.get(..row)?, dst);
    }
    Some(rgba)
}

pub(super) fn store_bgra(sequence: u32, width: u32, height: u32, stride: usize, bgra: &[u8]) {
    if sequence == 0 || crate::clipboard::listener::current_clipboard_sequence() != sequence {
        return;
    }
    invalidate_recent(sequence);
    let Some(rgba) = copy_selection(width, height, stride, bgra) else {
        return;
    };
    let Ok(mut state) = CACHE.lock() else {
        return;
    };
    if crate::clipboard::listener::current_clipboard_sequence() != sequence {
        return;
    }
    state.item = Some(Entry {
        sequence,
        expires: Instant::now() + TTL,
        image: SystemClipboardPayload::Image {
            width,
            height,
            rgba,
        },
    });
    if state.timer {
        return;
    }
    state.timer = true;
    drop(state);
    crate::spawn(async {
        let mut wait = TTL;
        loop {
            tokio::time::sleep(wait).await;
            let Ok(mut state) = CACHE.lock() else {
                return;
            };
            if let Some(left) = state
                .item
                .as_ref()
                .and_then(|e| e.expires.checked_duration_since(Instant::now()))
            {
                wait = left;
            } else {
                state.item = None;
                state.timer = false;
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_path_limits_selection_and_skips_stride_padding() {
        assert!(copy_selection(3840, 2160, 15360, &[]).is_none());
        assert!(copy_selection(1, 2, 8, &[0; 11]).is_none());
        let src = [3, 2, 1, 255, 0, 0, 0, 0, 6, 5, 4, 255];
        assert_eq!(
            copy_selection(1, 2, 8, &src).unwrap(),
            [1, 2, 3, 255, 4, 5, 6, 255]
        );
        let full = vec![255; MAX_BYTES];
        assert_eq!(
            copy_selection(2048, 1024, 8192, &full).unwrap().len(),
            MAX_BYTES
        );
        assert!(copy_selection(2048, 1025, 8192, &full).is_none());
    }

    #[test]
    fn single_use_sequence_and_expiry() {
        let now = Instant::now();
        let fresh = || Recent {
            item: Some(Entry {
                sequence: 42,
                expires: now + TTL,
                image: SystemClipboardPayload::Image {
                    width: 1,
                    height: 1,
                    rgba: vec![0; 4],
                },
            }),
            timer: false,
        };
        let mut state = fresh();
        assert!(state.take(42, now).is_some());
        assert!(state.take(42, now).is_none());
        assert!(fresh().take(42, now + TTL).is_none());
        assert!(fresh().take(41, now).is_none());
        assert!(fresh().take(0, now).is_none());
    }
}
