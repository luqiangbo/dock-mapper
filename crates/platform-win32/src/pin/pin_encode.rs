//! 有界后台无损 PNG 编码队列（零常驻缓冲区、限并发、空闲自动回收线程）。
//!
//! 策略：
//! - 实时交互全走 GPU，仅原始截图落盘或编辑后保存/复制/归档时按需触发 CPU 无损编码；
//! - 采用 `CompressionType::Fast` + `FilterType::Sub`，4K 图像无损编码提速 3–5×；
//! - 队列容量与最大并发严格受限，避免突发批量操作导致峰值内存失控；
//! - 编码输出缓冲按次分配并随返回值移交，工作线程空闲 5 秒自动退出，零常驻内存。

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};

const MAX_PENDING_JOBS: usize = 4;
const MAX_WORKERS: usize = 2;
const WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(5);

type EncodeJob = Box<dyn FnOnce() + Send + 'static>;

struct QueueState {
    jobs: VecDeque<EncodeJob>,
    workers: usize,
}

struct PinEncodeQueue {
    state: Mutex<QueueState>,
    wake: Condvar,
}

impl PinEncodeQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(QueueState {
                jobs: VecDeque::with_capacity(MAX_PENDING_JOBS),
                workers: 0,
            }),
            wake: Condvar::new(),
        }
    }

    fn try_submit(&self, job: EncodeJob) -> Result<(), String> {
        let spawn_worker = {
            let mut st = self.state.lock().map_err(|_| "编码队列状态锁损坏")?;
            if st.jobs.len() >= MAX_PENDING_JOBS {
                return Err("后台图片编码队列已满，请稍后重试".into());
            }
            st.jobs.push_back(job);
            if st.workers < MAX_WORKERS {
                st.workers += 1;
                true
            } else {
                false
            }
        };

        if spawn_worker {
            if let Err(err) = std::thread::Builder::new()
                .name("pin-png-encode".into())
                .spawn(|| worker_loop(global_queue()))
            {
                if let Ok(mut st) = self.state.lock() {
                    st.workers = st.workers.saturating_sub(1);
                    if st.workers == 0 {
                        let _ = st.jobs.pop_back();
                        return Err(format!("启动后台编码线程失败：{err}"));
                    }
                }
            }
        }
        self.wake.notify_one();
        Ok(())
    }
}

fn worker_loop(queue: &'static PinEncodeQueue) {
    loop {
        let job = {
            let Ok(mut st) = queue.state.lock() else {
                return;
            };
            loop {
                if let Some(job) = st.jobs.pop_front() {
                    break Some(job);
                }
                let Ok((guard, timeout)) = queue.wake.wait_timeout(st, WORKER_IDLE_TIMEOUT) else {
                    return;
                };
                st = guard;
                if let Some(job) = st.jobs.pop_front() {
                    break Some(job);
                }
                if timeout.timed_out() {
                    st.workers = st.workers.saturating_sub(1);
                    break None;
                }
            }
        };
        match job {
            Some(run) => run(),
            None => return,
        }
    }
}

fn global_queue() -> &'static PinEncodeQueue {
    static QUEUE: OnceLock<PinEncodeQueue> = OnceLock::new();
    QUEUE.get_or_init(PinEncodeQueue::new)
}

/// 向有界后台编码队列投递任务（最多排队 4 个、并发 2 线程，空闲自动退出）。
pub fn try_submit_encode<F>(job: F) -> Result<(), String>
where
    F: FnOnce() + Send + 'static,
{
    global_queue().try_submit(Box::new(job))
}

/// 无损快速 PNG 编码（零常驻缓冲区，按需分配并直接移交字节缓冲）。
pub fn encode_rgba_to_png_fast(rgba: &image::RgbaImage) -> Result<Vec<u8>, String> {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("无效的空图像尺寸".into());
    }
    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    encoder
        .write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("编码贴图 PNG 失败：{e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn fast_png_encode_roundtrips_losslessly() {
        let mut img = image::RgbaImage::new(16, 12);
        for y in 0..12 {
            for x in 0..16 {
                img.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        (x * 15) as u8,
                        (y * 20) as u8,
                        ((x + y) * 7) as u8,
                        if (x + y) % 2 == 0 { 255 } else { 128 },
                    ]),
                );
            }
        }
        let bytes = encode_rgba_to_png_fast(&img).expect("encode");
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .expect("decode")
            .into_rgba8();
        assert_eq!(decoded.dimensions(), img.dimensions());
        assert_eq!(decoded.as_raw(), img.as_raw());
    }

    #[test]
    fn bounded_encode_queue_executes_jobs_asynchronously() {
        let (tx, rx) = mpsc::channel();
        try_submit_encode(move || {
            let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
            let res = encode_rgba_to_png_fast(&img).map(|b| b.len());
            let _ = tx.send(res);
        })
        .expect("submit");
        let len = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("recv")
            .expect("encode ok");
        assert!(len > 24);
    }
}
