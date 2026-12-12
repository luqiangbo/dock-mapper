//! Checked pixel admission and bounded encoding shared by region sessions.
use std::{
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
pub const MIB: usize = 1024 * 1024;
pub const MAX_SOURCE_BYTES: usize = 32 * MIB;
pub const MAX_FRAME_BYTES: usize = 8 * MIB;
pub const MAX_RETAINED_BYTES: usize = 96 * MIB;
pub const MAX_OUTPUT_BYTES: usize = 32 * MIB;
pub const SESSION_RESERVATION: usize = 256 * MIB;
pub fn rgba_bytes(width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("图像尺寸必须大于零".into());
    }
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "图像尺寸计算溢出".into())
}
pub fn validate_source(width: u32, height: u32) -> Result<(), String> {
    if width < 4
        || height < 4
        || width > 16384
        || height > 16384
        || rgba_bytes(width, height)? > MAX_SOURCE_BYTES
    {
        return Err(
            "采集区域超限：最小 4×4、单边最多 16384、原始 RGBA 最多 32 MiB；请缩小区域".into(),
        );
    }
    Ok(())
}
pub fn gif_dimensions(width: u32, height: u32) -> (u32, u32) {
    let ratio = 1.0_f64.min(720. / width as f64).min(2048. / height as f64);
    (
        ((width as f64 * ratio).round() as u32).max(1),
        ((height as f64 * ratio).round() as u32).max(1),
    )
}
pub struct ByteBudget {
    limit: usize,
    used: Mutex<usize>,
}
pub struct Lease {
    budget: Arc<ByteBudget>,
    bytes: usize,
}
impl ByteBudget {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: Mutex::new(0),
        })
    }
    pub fn acquire(self: &Arc<Self>, bytes: usize) -> Result<Lease, String> {
        let mut used = self.used.lock().map_err(|_| "采集预算状态损坏")?;
        let next = used
            .checked_add(bytes)
            .filter(|v| *v <= self.limit)
            .ok_or("采集会话预算已满，请关闭其他长截图/GIF 会话后重试")?;
        *used = next;
        Ok(Lease {
            budget: self.clone(),
            bytes,
        })
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut used) = self.budget.used.lock() {
            *used = used.saturating_sub(self.bytes);
        }
    }
}
fn shared_budget() -> &'static Arc<ByteBudget> {
    static BUDGET: OnceLock<Arc<ByteBudget>> = OnceLock::new();
    BUDGET.get_or_init(|| ByteBudget::new(384 * MIB))
}
pub fn reserve_session() -> Result<Lease, String> {
    shared_budget().acquire(SESSION_RESERVATION)
}
pub fn reserve_live() -> Result<Lease, String> {
    shared_budget().acquire(64 * MIB)
}
pub fn reserve_canvas() -> Result<Lease, String> {
    shared_budget().acquire(64 * MIB)
}

static ENCODING: AtomicBool = AtomicBool::new(false);
pub struct EncodingPermit;
impl EncodingPermit {
    pub fn acquire() -> Result<Self, String> {
        ENCODING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "其他会话正在编码，请稍后重试".into())
    }
}
impl Drop for EncodingPermit {
    fn drop(&mut self) {
        ENCODING.store(false, Ordering::Release);
    }
}
pub struct BoundedOutput<'a> {
    pub bytes: Vec<u8>,
    pub limit: usize,
    pub cancelled: &'a AtomicBool,
}
impl Write for BoundedOutput<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "编码已取消",
            ));
        }
        if self
            .bytes
            .len()
            .checked_add(data.len())
            .is_none_or(|n| n > self.limit)
        {
            return Err(io::Error::other("编码结果超过 32 MiB 上限"));
        }
        self.bytes
            .try_reserve_exact(data.len())
            .map_err(|_| io::Error::other("编码缓冲分配失败"))?;
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_rejection_keeps_accounting_and_last_owner_releases() {
        let b = ByteBudget::new(10);
        let a = b.acquire(6).unwrap();
        assert!(b.acquire(5).is_err());
        assert_eq!(*b.used.lock().unwrap(), 6);
        drop(a);
        assert!(b.acquire(10).is_ok());
    }
    #[test]
    fn tall_sources_dimensions_and_overflow_are_bounded() {
        assert!(validate_source(720, 4000).is_ok());
        let (w, h) = gif_dimensions(720, 4000);
        assert_eq!(h, 2048);
        assert!(w <= 720);
        assert!(rgba_bytes(w, h).unwrap() <= MAX_FRAME_BYTES);
        assert!(rgba_bytes(u32::MAX, u32::MAX).is_err());
        assert!(validate_source(16384, 16384).is_err());
    }
    #[test]
    fn output_limit_and_cancellation_never_append_rejected_bytes() {
        let cancel = AtomicBool::new(false);
        let mut out = BoundedOutput {
            bytes: vec![],
            limit: 3,
            cancelled: &cancel,
        };
        out.write_all(&[1, 2]).unwrap();
        assert!(out.write_all(&[3, 4]).is_err());
        assert_eq!(out.bytes, [1, 2]);
        cancel.store(true, Ordering::Release);
        assert!(out.write_all(&[3]).is_err());
        assert_eq!(out.bytes, [1, 2]);
    }
}
