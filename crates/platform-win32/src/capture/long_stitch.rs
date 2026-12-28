//! 全新纯 Rust 增量长截图核心引擎（模块 L：L01–L04）。
//!
//! 架构特性：
//! - 彻底独立重写，不复用任何旧版 `stitch.rs` 代码；
//! - 统一主轴/副轴抽象，原生支持纵向（Vertical）与横向（Horizontal）双向实时增量拼接；
//! - 局部 DXGI 显存裁剪采样（`CopySubresourceRegion` 仅拷贝选区到小尺寸 Staging 纹理，零整屏 CPU 回读），
//!   并具备局部 GDI 选区兜底；
//! - 静态页眉/页脚自动检测 + 行特征签名粗搜 + 局部 NCC/MAD 精校，匹配失败时不丢失已拼内容，
//!   用户回滚至绿框重现即可无缝续拼；
//! - 支持手动滚动、回滚续拼、实时带绿框侧边预览图，
//!   以及 >29,000px 超长流式分块无副本落盘（PNG/JPG）。

use crate::capture::dxgi_capture::{MonitorRect, shared_capture_manager};
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};

/// 超长模式触发阈值（PixPin 同款 29,000px 保护线，超过后自动切换流式保存模式，避免 GDI/GPU 纹理越界）。
pub const SUPER_LONG_THRESHOLD_PX: u32 = 29_000;

/// 单行/单列压缩特征采样点数（64 字节，高速缓存友好）。
const SIG_SAMPLES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StitchDirection {
    Vertical,
    Horizontal,
}

impl StitchDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vertical => "纵向长截图",
            Self::Horizontal => "横向长截图",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchStatus {
    FirstFrame,
    Unchanged,
    Refreshed,
    Advanced(i32),
    RolledBack { delta: i32 },
    Mismatch,
}

#[derive(Debug, Clone, Copy)]
pub struct StitchProgress {
    pub status: MatchStatus,
    pub total_width: u32,
    pub total_height: u32,
    pub viewport_start: u32,
    pub viewport_len: u32,
    pub is_super_long: bool,
    pub frame_count: u32,
}

/// 供 GPUI 侧边预览窗口直接渲染的 BGRA 缩略图快照（含绿框/橙框当前视口指示）。
#[derive(Debug, Clone)]
pub struct LongPreviewSnapshot {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub total_width: u32,
    pub total_height: u32,
    pub is_super_long: bool,
    pub status: MatchStatus,
    pub frame_count: u32,
}

#[derive(Clone)]
struct LineSig {
    luma: [u8; SIG_SAMPLES],
    variance: u32,
    /// 行内水平边缘梯度能量（用于 1D 梯度投影全局粗定位，专治大留白与重复卡片）。
    grad_energy: u32,
}

impl LineSig {
    fn from_rgba_line(line: &[u8], cross_len: usize) -> Self {
        let mut luma = [0u8; SIG_SAMPLES];
        if cross_len == 0 || line.len() < cross_len * 4 {
            return Self {
                luma,
                variance: 0,
                grad_energy: 0,
            };
        }
        // 忽略右侧 20px 滚动条/悬浮按钮与左侧 4px 边框，防止评论区滚动条滑块干扰匹配
        let (x_start, x_span) = if cross_len > 120 {
            (4usize, cross_len - 24)
        } else {
            (0usize, cross_len)
        };
        let mut sum: u32 = 0;
        let mut grad_energy: u32 = 0;
        let mut prev_y: Option<u32> = None;
        for (k, slot) in luma.iter_mut().enumerate() {
            let x = x_start + (k * x_span) / SIG_SAMPLES;
            let idx = x * 4;
            // ITU-R BT.601 快速整数亮度
            let y = ((77 * line[idx] as u32)
                + (150 * line[idx + 1] as u32)
                + (29 * line[idx + 2] as u32))
                >> 8;
            if let Some(py) = prev_y {
                grad_energy += y.abs_diff(py);
            }
            prev_y = Some(y);
            *slot = y as u8;
            sum += y;
        }
        let mean = sum / (SIG_SAMPLES as u32);
        let mut var: u32 = 0;
        for &v in &luma {
            let d = (v as i32 - mean as i32).unsigned_abs();
            var += d * d;
        }
        Self {
            luma,
            variance: var / (SIG_SAMPLES as u32),
            grad_energy,
        }
    }

    #[inline]
    fn dist_l1(&self, other: &Self) -> u32 {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: SIG_SAMPLES == 64 (2 × 32 bytes), runtime check guarantees AVX2.
                return unsafe { dist_l1_64_avx2(&self.luma, &other.luma) };
            }
            // SAFETY: x86_64 baseline guarantees SSE2; SIG_SAMPLES == 64 (4 × 16 bytes).
            return unsafe { dist_l1_64_sse2(&self.luma, &other.luma) };
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let mut acc = 0u32;
            for i in 0..SIG_SAMPLES {
                acc += (self.luma[i] as i32 - other.luma[i] as i32).unsigned_abs();
            }
            acc
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dist_l1_64_avx2(a: &[u8; SIG_SAMPLES], b: &[u8; SIG_SAMPLES]) -> u32 {
    use std::arch::x86_64::*;
    let a0 = unsafe { _mm256_loadu_si256(a.as_ptr() as *const __m256i) };
    let b0 = unsafe { _mm256_loadu_si256(b.as_ptr() as *const __m256i) };
    let a1 = unsafe { _mm256_loadu_si256(a.as_ptr().add(32) as *const __m256i) };
    let b1 = unsafe { _mm256_loadu_si256(b.as_ptr().add(32) as *const __m256i) };
    let sum = _mm256_add_epi64(_mm256_sad_epu8(a0, b0), _mm256_sad_epu8(a1, b1));
    let hi = _mm256_extracti128_si256(sum, 1);
    let lo = _mm256_castsi256_si128(sum);
    let s128 = _mm_add_epi64(lo, hi);
    let total = _mm_cvtsi128_si64(s128) + _mm_extract_epi64(s128, 1);
    total as u32
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn dist_l1_64_sse2(a: &[u8; SIG_SAMPLES], b: &[u8; SIG_SAMPLES]) -> u32 {
    use std::arch::x86_64::*;
    let mut sum = _mm_setzero_si128();
    for offset in [0usize, 16, 32, 48] {
        let va = unsafe { _mm_loadu_si128(a.as_ptr().add(offset) as *const __m128i) };
        let vb = unsafe { _mm_loadu_si128(b.as_ptr().add(offset) as *const __m128i) };
        sum = _mm_add_epi64(sum, _mm_sad_epu8(va, vb));
    }
    let hi = _mm_unpackhi_epi64(sum, sum);
    _mm_cvtsi128_si64(_mm_add_epi64(sum, hi)) as u32
}

/// 1D 水平梯度能量曲线全局互相关定位（专治大留白、极小重叠区 15% 与重复卡片）：
/// 将每行压成 1 个标量 `grad_energy`，对整个重叠活动区做快速 1D 归一化互相关，返回 Top-8 尖峰偏移。
fn find_gradient_projection_candidates(
    canvas_sigs: &[LineSig],
    frame_sigs: &[LineSig],
    effective_canvas_end: usize,
    vp_start: usize,
    active_start: usize,
    active_end: usize,
) -> Vec<(u64, usize)> {
    let active_len = active_end.saturating_sub(active_start);
    let min_ov = (active_len / 7).clamp(16, 48);
    if active_len < min_ov || effective_canvas_end <= active_start + min_ov {
        return Vec::new();
    }
    let max_pos = effective_canvas_end.saturating_sub(active_start + min_ov);
    let start_pos = vp_start.saturating_sub(active_len.saturating_mul(2)).min(max_pos);

    let mut scored: Vec<(f64, usize)> = Vec::new();
    let stride = if max_pos.saturating_sub(start_pos) > 800 { 2 } else { 1 };
    let mut pos = start_pos;
    while pos <= max_pos {
        let ov = (effective_canvas_end - (pos + active_start)).min(active_len);
        if ov >= min_ov {
            let step = (ov / 64).max(1);
            let mut n = 0.0f64;
            let mut sa = 0.0f64;
            let mut sb = 0.0f64;
            let mut saa = 0.0f64;
            let mut sbb = 0.0f64;
            let mut sab = 0.0f64;
            let mut k = 0usize;
            while k < ov {
                let a = frame_sigs[active_start + k].grad_energy as f64;
                let b = canvas_sigs[pos + active_start + k].grad_energy as f64;
                sa += a;
                sb += b;
                saa += a * a;
                sbb += b * b;
                sab += a * b;
                n += 1.0;
                k += step;
            }
            if n >= 8.0 {
                let ma = sa / n;
                let mb = sb / n;
                let va = (saa - n * ma * ma).max(0.0);
                let vb = (sbb - n * mb * mb).max(0.0);
                let denom = (va * vb).sqrt();
                if denom > 1e-2 {
                    let ncc = (sab - n * ma * mb) / denom;
                    if ncc >= 0.55 {
                        scored.push((ncc, pos));
                    }
                }
            }
        }
        pos += stride;
    }
    scored.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<(u64, usize)> = Vec::with_capacity(12);
    for &(score, best_p) in scored.iter().take(6) {
        let lo = best_p.saturating_sub(stride);
        let hi = (best_p + stride).min(max_pos);
        for p in lo..=hi {
            if !out.iter().any(|&(_, q)| q == p) {
                let rank_key = ((1.0 - score.clamp(-1.0, 1.0)) * 10000.0) as u64;
                out.push((rank_key, p));
            }
        }
    }
    out
}

/// 局部精确 1px 步长搜索（多条带联合投票，零相移、O(帧高) 恒定耗时）：
/// 只要 4 条探测带中任意一条避开懒加载头像/悬浮按钮，即可精准锁定唯一滚动偏移。
fn find_local_exact_candidates(
    canvas_sigs: &[LineSig],
    frame_sigs: &[LineSig],
    effective_canvas_end: usize,
    vp_start: usize,
    frame_len: usize,
    probes: &[usize],
    probe_len: usize,
) -> Vec<(u64, usize)> {
    const TOP_K: usize = 16;
    let mut top: Vec<(u64, usize)> = Vec::with_capacity(TOP_K);
    let mut worst_idx = 0usize;
    let mut worst_val = u64::MAX;

    let search_min = vp_start.saturating_sub(frame_len.saturating_mul(2));

    for &probe_in_frame in probes {
        let max_pos = effective_canvas_end as isize - probe_in_frame as isize - probe_len as isize;
        if max_pos < 0 {
            continue;
        }
        let max_pos = max_pos as usize;
        let start_pos = search_min.min(max_pos);
        for pos in start_pos..=max_pos {
            let canvas_probe = pos + probe_in_frame;
            let limit = if top.len() == TOP_K { worst_val } else { u64::MAX };
            let mut l1 = 0u64;
            for k in 0..probe_len {
                l1 += frame_sigs[probe_in_frame + k].dist_l1(&canvas_sigs[canvas_probe + k]) as u64;
                if l1 >= limit {
                    break;
                }
            }
            if l1 < limit {
                if let Some(existing) = top.iter_mut().find(|c| c.1 == pos) {
                    if l1 < existing.0 {
                        existing.0 = l1;
                        let mut wi = 0usize;
                        let mut wv = top[0].0;
                        for (i, c) in top.iter().enumerate().skip(1) {
                            if c.0 > wv {
                                wv = c.0;
                                wi = i;
                            }
                        }
                        worst_idx = wi;
                        worst_val = wv;
                    }
                } else if top.len() < TOP_K {
                    top.push((l1, pos));
                    if top.len() == TOP_K {
                        let mut wi = 0usize;
                        let mut wv = top[0].0;
                        for (i, c) in top.iter().enumerate().skip(1) {
                            if c.0 > wv {
                                wv = c.0;
                                wi = i;
                            }
                        }
                        worst_idx = wi;
                        worst_val = wv;
                    }
                } else {
                    top[worst_idx] = (l1, pos);
                    let mut wi = 0usize;
                    let mut wv = top[0].0;
                    for (i, c) in top.iter().enumerate().skip(1) {
                        if c.0 > wv {
                            wv = c.0;
                            wi = i;
                        }
                    }
                    worst_idx = wi;
                    worst_val = wv;
                }
            }
        }
    }
    top.sort_unstable_by_key(|c| c.0);
    top
}

/// 全画布兜底粗到精 + 早退 L1 + 原地 Top-K 搜索（用于用户拖滚动条大幅回跳时恢复匹配）。
fn find_top_stitch_candidates(
    canvas_sigs: &[LineSig],
    frame_sigs: &[LineSig],
    effective_canvas_end: usize,
    head_probe: usize,
    tail_probe: usize,
    probe_len: usize,
) -> Vec<(u64, usize)> {
    const TOP_K: usize = 16;
    const COARSE_STRIDE: usize = 2;
    const COARSE_POOL: usize = 48;

    let mut top: Vec<(u64, usize)> = Vec::with_capacity(TOP_K);
    let mut worst_idx = 0usize;
    let mut worst_val = u64::MAX;

    let insert_top = |l1: u64, pos: usize, top: &mut Vec<(u64, usize)>, worst_idx: &mut usize, worst_val: &mut u64| {
        if let Some(existing) = top.iter_mut().find(|c| c.1 == pos) {
            if l1 < existing.0 {
                existing.0 = l1;
                if *worst_idx < top.len() {
                    let mut wi = 0usize;
                    let mut wv = top[0].0;
                    for (i, c) in top.iter().enumerate().skip(1) {
                        if c.0 > wv {
                            wv = c.0;
                            wi = i;
                        }
                    }
                    *worst_idx = wi;
                    *worst_val = wv;
                }
            }
            return;
        }
        if top.len() < TOP_K {
            top.push((l1, pos));
            if top.len() == TOP_K {
                let mut wi = 0usize;
                let mut wv = top[0].0;
                for (i, c) in top.iter().enumerate().skip(1) {
                    if c.0 > wv {
                        wv = c.0;
                        wi = i;
                    }
                }
                *worst_idx = wi;
                *worst_val = wv;
            }
        } else if l1 < *worst_val {
            top[*worst_idx] = (l1, pos);
            let mut wi = 0usize;
            let mut wv = top[0].0;
            for (i, c) in top.iter().enumerate().skip(1) {
                if c.0 > wv {
                    wv = c.0;
                    wi = i;
                }
            }
            *worst_idx = wi;
            *worst_val = wv;
        }
    };

    let probes: &[usize] = if head_probe == tail_probe {
        std::slice::from_ref(&head_probe)
    } else {
        &[head_probe, tail_probe]
    };

    // 短画布直接精确全搜（带早退 L1）；长画布（>= 512px）走 stride=4 粗搜 + ±3 局部精搜。
    for &probe_in_frame in probes {
        let max_pos = effective_canvas_end as isize - probe_in_frame as isize - probe_len as isize;
        if max_pos < 0 {
            continue;
        }
        let max_pos = max_pos as usize;
        if max_pos < 512 {
            for pos in 0..=max_pos {
                let canvas_probe = pos + probe_in_frame;
                let limit = if top.len() == TOP_K { worst_val } else { u64::MAX };
                let mut l1 = 0u64;
                for k in 0..probe_len {
                    l1 += frame_sigs[probe_in_frame + k].dist_l1(&canvas_sigs[canvas_probe + k]) as u64;
                    if l1 >= limit {
                        break;
                    }
                }
                if l1 < limit {
                    insert_top(l1, pos, &mut top, &mut worst_idx, &mut worst_val);
                }
            }
        } else {
            // 阶段 1：stride=2 采样 1/2 的探测行（避免 1px 锐利文字相位错位）筛选最优粗候选
            let mut coarse: Vec<(u64, usize)> = Vec::with_capacity(COARSE_POOL);
            let mut c_worst_idx = 0usize;
            let mut c_worst_val = u64::MAX;
            let k_step = 2usize;
            let mut pos = 0usize;
            while pos <= max_pos {
                let canvas_probe = pos + probe_in_frame;
                let limit = if coarse.len() == COARSE_POOL {
                    c_worst_val
                } else {
                    u64::MAX
                };
                let mut l1 = 0u64;
                let mut k = 0usize;
                while k < probe_len {
                    l1 += frame_sigs[probe_in_frame + k].dist_l1(&canvas_sigs[canvas_probe + k]) as u64;
                    if l1 >= limit {
                        break;
                    }
                    k += k_step;
                }
                if l1 < limit {
                    if coarse.len() < COARSE_POOL {
                        coarse.push((l1, pos));
                        if coarse.len() == COARSE_POOL {
                            let mut wi = 0usize;
                            let mut wv = coarse[0].0;
                            for (i, c) in coarse.iter().enumerate().skip(1) {
                                if c.0 > wv {
                                    wv = c.0;
                                    wi = i;
                                }
                            }
                            c_worst_idx = wi;
                            c_worst_val = wv;
                        }
                    } else {
                        coarse[c_worst_idx] = (l1, pos);
                        let mut wi = 0usize;
                        let mut wv = coarse[0].0;
                        for (i, c) in coarse.iter().enumerate().skip(1) {
                            if c.0 > wv {
                                wv = c.0;
                                wi = i;
                            }
                        }
                        c_worst_idx = wi;
                        c_worst_val = wv;
                    }
                }
                pos += COARSE_STRIDE;
            }
            // 阶段 2：在粗候选 ±3 邻域做全探测行早退 L1 精搜
            for &(_, cpos) in &coarse {
                let start = cpos.saturating_sub(COARSE_STRIDE - 1);
                let end = (cpos + COARSE_STRIDE - 1).min(max_pos);
                for pos in start..=end {
                    let canvas_probe = pos + probe_in_frame;
                    let limit = if top.len() == TOP_K { worst_val } else { u64::MAX };
                    let mut l1 = 0u64;
                    for k in 0..probe_len {
                        l1 += frame_sigs[probe_in_frame + k].dist_l1(&canvas_sigs[canvas_probe + k]) as u64;
                        if l1 >= limit {
                            break;
                        }
                    }
                    if l1 < limit {
                        insert_top(l1, pos, &mut top, &mut worst_idx, &mut worst_val);
                    }
                }
            }
        }
    }
    top.sort_unstable_by_key(|c| c.0);
    top
}

/// 局部选区矩形（相对于目标显示器左上角的物理像素坐标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongCropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 纯 Rust 增量拼接器：内部将纵向与横向统一映射为 `(cross_len, axis_len)` 扫描线缓冲。
/// - 纵向模式：`cross_len = width`，`axis_len = total_height`，`lines` 直接为标准行优先 RGBA8，
///   超长模式可直接零拷贝流式落盘！
/// - 横向模式：`cross_len = height`，`axis_len = total_width`，每条扫描线为一列像素。
pub struct IncrementalStitcher {
    direction: StitchDirection,
    cross_len: u32,
    frame_axis_len: u32,
    /// 按主轴逐行（或逐列）紧密存放的 RGBA8 像素：`axis_len * cross_len * 4` 字节。
    lines: Vec<u8>,
    sigs: Vec<LineSig>,
    /// 上一帧的扫描线缓存（用于自动探测静态页眉/页脚）。
    last_frame_lines: Vec<u8>,
    last_frame_sigs: Vec<LineSig>,
    /// 当前画面在已拼总图中的主轴起始位置。
    viewport_start: u32,
    /// 检测到的静态尾边（固定底栏/右侧边栏）厚度，追加新内容时自动覆写旧尾边并重放。
    sticky_tail_len: u32,
    frame_count: u32,
    last_status: MatchStatus,
}

impl IncrementalStitcher {
    pub fn new(direction: StitchDirection) -> Self {
        Self {
            direction,
            cross_len: 0,
            frame_axis_len: 0,
            lines: Vec::new(),
            sigs: Vec::new(),
            last_frame_lines: Vec::new(),
            last_frame_sigs: Vec::new(),
            viewport_start: 0,
            sticky_tail_len: 0,
            frame_count: 0,
            last_status: MatchStatus::FirstFrame,
        }
    }

    pub fn direction(&self) -> StitchDirection {
        self.direction
    }

    pub fn set_direction(&mut self, direction: StitchDirection) {
        if self.direction != direction {
            self.direction = direction;
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.cross_len = 0;
        self.frame_axis_len = 0;
        self.lines.clear();
        self.sigs.clear();
        self.last_frame_lines.clear();
        self.last_frame_sigs.clear();
        self.viewport_start = 0;
        self.sticky_tail_len = 0;
        self.frame_count = 0;
        self.last_status = MatchStatus::FirstFrame;
    }

    pub fn axis_len(&self) -> u32 {
        self.sigs.len() as u32
    }

    pub fn dimensions(&self) -> (u32, u32) {
        let axis = self.axis_len();
        match self.direction {
            StitchDirection::Vertical => (self.cross_len, axis),
            StitchDirection::Horizontal => (axis, self.cross_len),
        }
    }

    pub fn is_super_long(&self) -> bool {
        self.axis_len() > SUPER_LONG_THRESHOLD_PX || self.cross_len > SUPER_LONG_THRESHOLD_PX
    }

    pub fn progress(&self) -> StitchProgress {
        let (total_width, total_height) = self.dimensions();
        StitchProgress {
            status: self.last_status,
            total_width,
            total_height,
            viewport_start: self.viewport_start,
            viewport_len: self.frame_axis_len.min(self.axis_len()),
            is_super_long: self.is_super_long(),
            frame_count: self.frame_count,
        }
    }

    fn line_stride(&self) -> usize {
        (self.cross_len as usize) * 4
    }

    /// 把输入 RGBA 帧按当前拼接方向整理为扫描线数组 + 特征签名。
    fn extract_frame_lines(&self, frame: &RgbaImage) -> (u32, u32, Vec<u8>, Vec<LineSig>) {
        let (w, h) = frame.dimensions();
        match self.direction {
            StitchDirection::Vertical => {
                let cross = w;
                let axis = h;
                let lines = frame.as_raw().clone();
                let stride = (cross as usize) * 4;
                let mut sigs = Vec::with_capacity(axis as usize);
                for y in 0..axis as usize {
                    sigs.push(LineSig::from_rgba_line(
                        &lines[y * stride..(y + 1) * stride],
                        cross as usize,
                    ));
                }
                (cross, axis, lines, sigs)
            }
            StitchDirection::Horizontal => {
                // 转置为按列存储，每列长 height 像素
                let cross = h;
                let axis = w;
                let stride = (cross as usize) * 4;
                let mut lines = vec![0u8; (axis as usize) * stride];
                let raw = frame.as_raw();
                let row_stride = (w as usize) * 4;
                for x in 0..w as usize {
                    let col_base = x * stride;
                    for y in 0..h as usize {
                        let src = y * row_stride + x * 4;
                        let dst = col_base + y * 4;
                        lines[dst..dst + 4].copy_from_slice(&raw[src..src + 4]);
                    }
                }
                let mut sigs = Vec::with_capacity(axis as usize);
                for x in 0..axis as usize {
                    sigs.push(LineSig::from_rgba_line(
                        &lines[x * stride..(x + 1) * stride],
                        cross as usize,
                    ));
                }
                (cross, axis, lines, sigs)
            }
        }
    }

    /// 喂入一帧最新选区 RGBA 图像，增量对齐并更新拼接画布（L01/L02/L03）。
    pub fn feed_frame(&mut self, frame: &RgbaImage) -> StitchProgress {
        let (cross, axis, frame_lines, frame_sigs) = self.extract_frame_lines(frame);
        if cross < 4 || axis < 8 {
            self.last_status = MatchStatus::Mismatch;
            return self.progress();
        }

        // 首帧或选区尺寸改变时初始化（避免重复 clone）
        if self.sigs.is_empty() || self.cross_len != cross || self.frame_axis_len != axis {
            self.cross_len = cross;
            self.frame_axis_len = axis;
            self.last_frame_lines.clone_from(&frame_lines);
            self.last_frame_sigs.clone_from(&frame_sigs);
            self.lines = frame_lines;
            self.sigs = frame_sigs;
            self.viewport_start = 0;
            self.sticky_tail_len = 0;
            self.frame_count = 1;
            self.last_status = MatchStatus::FirstFrame;
            return self.progress();
        }

        let stride = self.line_stride();
        let total_len = self.sigs.len();
        let flen = axis as usize;

        // 1. 快速判重：与当前视口对应区间比对
        let vp_start = (self.viewport_start as usize).min(total_len.saturating_sub(flen));
        // 评论区触底后，加载占位可能在原位置变成正文。仅在拼接末端、前两
        // 段稳定且中段有足够纹理时更新末段，避免把固定顶栏或大片空白当作定位依据。
        let tail = flen * 2 / 3;
        if vp_start + flen == total_len
            && frame_sigs[..tail]
                .iter()
                .zip(&self.last_frame_sigs)
                .all(|(new, old)| new.luma == old.luma)
            && frame_sigs[tail..]
                .iter()
                .zip(&self.last_frame_sigs[tail..])
                .any(|(new, old)| new.luma != old.luma)
            && frame_sigs[flen / 3..tail]
                .iter()
                .filter(|line| line.variance >= 50)
                .take(8)
                .count() == 8
        {
            self.lines[(vp_start + tail) * stride..].copy_from_slice(&frame_lines[tail * stride..]);
            self.sigs[vp_start + tail..].clone_from_slice(&frame_sigs[tail..]);
            self.last_frame_lines = frame_lines;
            self.last_frame_sigs = frame_sigs;
            self.last_status = MatchStatus::Refreshed;
            return self.progress();
        }
        if vp_start + flen <= total_len {
            let mad = self.region_mad(&frame_lines, 0, vp_start, flen);
            if mad < 1.8 {
                self.last_status = MatchStatus::Unchanged;
                return self.progress();
            }
        }

        // 2. 自动检测固定页眉/页脚（连续多行与上一帧几乎完全一致，兼容纯色栏与带文字固定栏）
        let max_sticky = (flen / 4).min(160);
        let mut sticky_head = 0usize;
        while sticky_head < max_sticky
            && self.line_mad_raw(
                &frame_lines[sticky_head * stride..(sticky_head + 1) * stride],
                &self.last_frame_lines[sticky_head * stride..(sticky_head + 1) * stride],
            ) < 1.5
        {
            sticky_head += 1;
        }
        let mut sticky_tail = 0usize;
        while sticky_tail < max_sticky
            && sticky_head + sticky_tail + 32 < flen
            && self.line_mad_raw(
                &frame_lines[(flen - 1 - sticky_tail) * stride..(flen - sticky_tail) * stride],
                &self.last_frame_lines
                    [(flen - 1 - sticky_tail) * stride..(flen - sticky_tail) * stride],
            ) < 1.5
        {
            sticky_tail += 1;
        }
        // 若超过 85% 都没动，说明不是固定栏而是基本静止
        if sticky_head + sticky_tail >= (flen * 85) / 100 {
            self.last_status = MatchStatus::Unchanged;
            return self.progress();
        }

        // 仅在活动滚动区间 [active_start..active_end] 内选取多条高纹理探测带（抗懒加载/悬浮按钮）
        let active_start = sticky_head;
        let active_end = flen - sticky_tail;
        let active_len = active_end.saturating_sub(active_start);
        if active_len < 16 {
            self.last_status = MatchStatus::Mismatch;
            return self.progress();
        }

        // 3. 在活动区的 4 个分区内各选 1 条高纹理探测带，兼顾大幅前滚、评论区局部变化与回滚恢复
        let probe_len = (active_len / 6).clamp(16, 40).min(active_len);
        let max_probe_start = active_end.saturating_sub(probe_len);
        let mut probes: Vec<usize> = Vec::with_capacity(4);
        let mut best_probe_var = 0u64;
        for sector in 0..4usize {
            let sec_start = active_start + (active_len * sector) / 4;
            let sec_end = (active_start + (active_len * (sector + 1)) / 4).min(max_probe_start);
            if sec_start > max_probe_start {
                continue;
            }
            let mut chosen = sec_start.min(max_probe_start);
            let mut chosen_var: u64 = frame_sigs[chosen..chosen + probe_len]
                .iter()
                .map(|s| s.variance as u64)
                .sum();
            let mut cand = sec_start;
            while cand <= sec_end {
                let v: u64 = frame_sigs[cand..cand + probe_len]
                    .iter()
                    .map(|s| s.variance as u64)
                    .sum();
                if v > chosen_var {
                    chosen_var = v;
                    chosen = cand;
                    if chosen_var >= (probe_len as u64) * 50 {
                        break;
                    }
                }
                cand += 4;
            }
            best_probe_var = best_probe_var.max(chosen_var);
            if !probes.contains(&chosen) {
                probes.push(chosen);
            }
        }
        if probes.is_empty() {
            probes.push(active_start);
        }
        let head_probe = probes[0];
        let tail_probe = *probes.last().unwrap_or(&head_probe);

        // 4. 先在当前视口附近做 1px 精确局部多带搜索（恒定耗时、零相移、不受前文重复内容干扰）；
        // 若局部未命中（例如用户大幅回滚到页面很靠前位置），再回退全画布粗到精搜索。
        let effective_sticky_tail = if sticky_tail == 0 {
            0
        } else {
            sticky_tail.min(max_sticky)
        };
        let effective_canvas_end = total_len.saturating_sub(effective_sticky_tail);
        let motion_cross =
            self.detect_motion_cross_range(&frame_lines, active_start, active_end);

        let verify_candidates = |candidates: &[(u64, usize)]| -> Option<(usize, f64, f64)> {
            let mut best_match: Option<(usize, f64, f64)> = None;
            for &(_l1, pos) in candidates {
                let ov_frame_start = active_start;
                let ov_canvas_start = pos + active_start;
                if ov_canvas_start >= effective_canvas_end {
                    continue;
                }
                let max_ov =
                    (effective_canvas_end - ov_canvas_start).min(active_end - ov_frame_start);
                if max_ov < 16 {
                    continue;
                }
                let (ncc, mad) = self.compute_overlap_ncc_mad(
                    &frame_lines,
                    ov_frame_start,
                    ov_canvas_start,
                    max_ov,
                    motion_cross,
                );
                // 鲁棒门限（已剔除 20% 离群行，容忍评论区懒加载头像/悬浮按钮/ClearType 亚像素微抖）
                let passes = if best_probe_var < (probe_len as u64) * 12 {
                    mad <= 6.0 && ncc >= 0.65
                } else {
                    (ncc >= 0.78 && mad <= 22.0) || (mad <= 8.0 && ncc >= 0.68)
                };
                if !passes {
                    continue;
                }
                let replace = match best_match {
                    None => true,
                    Some((prev_pos, prev_ncc, prev_mad)) => {
                        if (ncc - prev_ncc).abs() > 0.02 {
                            ncc > prev_ncc
                        } else if (mad - prev_mad).abs() > 1.8 {
                            mad < prev_mad
                        } else {
                            pos.abs_diff(vp_start) < prev_pos.abs_diff(vp_start)
                        }
                    }
                };
                if replace {
                    best_match = Some((pos, ncc, mad));
                }
            }
            best_match
        };

        let local_candidates = find_local_exact_candidates(
            &self.sigs,
            &frame_sigs,
            effective_canvas_end,
            vp_start,
            flen,
            &probes,
            probe_len,
        );
        let best_match = verify_candidates(&local_candidates)
            .or_else(|| {
                // 局部多带未命中时，用 1D 水平梯度能量曲线做全局互相关（专治 15% 极小重叠区/大留白）
                let grad_candidates = find_gradient_projection_candidates(
                    &self.sigs,
                    &frame_sigs,
                    effective_canvas_end,
                    vp_start,
                    active_start,
                    active_end,
                );
                verify_candidates(&grad_candidates)
            })
            .or_else(|| {
                if vp_start > flen * 2 {
                    let global_candidates = find_top_stitch_candidates(
                        &self.sigs,
                        &frame_sigs,
                        effective_canvas_end,
                        head_probe,
                        tail_probe,
                        probe_len,
                    );
                    verify_candidates(&global_candidates)
                } else {
                    None
                }
            });

        let Some((matched_pos, _ncc, _mad)) = best_match else {
            // 匹配失败：严禁丢弃或污染已拼接内容，保留当前绿框等待用户回滚重现（L02）
            self.last_status = MatchStatus::Mismatch;
            return self.progress();
        };

        // 6. 应用匹配结果
        self.last_frame_lines = frame_lines.clone();
        self.last_frame_sigs = frame_sigs.clone();

        let delta = matched_pos as i32 - self.viewport_start as i32;
        if delta == 0 {
            self.last_status = MatchStatus::Unchanged;
            return self.progress();
        }

        if matched_pos > self.viewport_start as usize {
            // 向前滚动：若有新露出的尾部内容则增量追加
            let target_end = matched_pos + flen;
            if target_end > total_len {
                // 如果尾部含静态固定栏（含首帧已收录的旧底栏），先截掉旧尾栏再拼接新内容（含最新尾栏）
                let old_sticky = effective_sticky_tail.min(total_len);
                let mut keep_canvas_lines = total_len.saturating_sub(old_sticky);
                // 最小误差最佳接缝切割（Minimum-Error Seam Cut）：
                // 在重叠区底部回退最多 32 行内寻找新旧两帧差异最小的行（通常是两行文字间的空白缝），
                // 避免硬切在文字中间导致 ClearType 亚像素发虚或重影。
                let overlap_start = matched_pos.saturating_add(active_start);
                if keep_canvas_lines > overlap_start + 8 {
                    let search_span = (keep_canvas_lines - overlap_start).min(32);
                    let mut best_cut = keep_canvas_lines;
                    let mut best_mad = f64::MAX;
                    for back in 0..search_span {
                        let cand_canvas = keep_canvas_lines - back;
                        let cand_frame = cand_canvas - matched_pos;
                        if cand_canvas == 0 || cand_canvas >= self.sigs.len() || cand_frame >= flen {
                            continue;
                        }
                        let c_row = &self.lines[cand_canvas * stride..(cand_canvas + 1) * stride];
                        let f_row = &frame_lines[cand_frame * stride..(cand_frame + 1) * stride];
                        let mad = self.line_mad_raw(c_row, f_row);
                        if mad < best_mad {
                            best_mad = mad;
                            best_cut = cand_canvas;
                            if best_mad < 0.5 {
                                break;
                            }
                        }
                    }
                    keep_canvas_lines = best_cut;
                }
                let append_from_in_frame = keep_canvas_lines.saturating_sub(matched_pos);
                if append_from_in_frame < flen {
                    self.truncate_lines(keep_canvas_lines);
                    let src_start = append_from_in_frame * stride;
                    self.lines.extend_from_slice(&frame_lines[src_start..]);
                    self.sigs
                        .extend_from_slice(&frame_sigs[append_from_in_frame..]);
                }
                self.sticky_tail_len = sticky_tail as u32;
                self.frame_count = self.frame_count.saturating_add(1);
            }
            self.viewport_start = matched_pos as u32;
            self.last_status = MatchStatus::Advanced(delta);
        } else {
            // 回滚只移动视口，保留已经拼接的内容。
            self.viewport_start = matched_pos as u32;
            self.last_status = MatchStatus::RolledBack { delta };
        }

        self.progress()
    }

    fn truncate_lines(&mut self, keep_lines: usize) {
        let keep = keep_lines.min(self.sigs.len());
        self.sigs.truncate(keep);
        self.lines.truncate(keep * self.line_stride());
    }

    fn line_mad_raw(&self, a: &[u8], b: &[u8]) -> f64 {
        let cross = self.cross_len as usize;
        let step = (cross / 64).max(1);
        let mut sum = 0u64;
        let mut cnt = 0u64;
        let mut x = 0;
        while x < cross {
            let i = x * 4;
            sum += (a[i] as i32 - b[i] as i32).unsigned_abs() as u64
                + (a[i + 1] as i32 - b[i + 1] as i32).unsigned_abs() as u64
                + (a[i + 2] as i32 - b[i + 2] as i32).unsigned_abs() as u64;
            cnt += 3;
            x += step;
        }
        if cnt == 0 { 0.0 } else { sum as f64 / cnt as f64 }
    }

    fn region_mad(
        &self,
        frame_lines: &[u8],
        frame_start: usize,
        canvas_start: usize,
        len: usize,
    ) -> f64 {
        let stride = self.line_stride();
        let row_step = (len / 48).max(1);
        let mut sum = 0.0;
        let mut rows = 0usize;
        let mut r = 0;
        while r < len {
            let fa = &frame_lines[(frame_start + r) * stride..(frame_start + r + 1) * stride];
            let ca = &self.lines[(canvas_start + r) * stride..(canvas_start + r + 1) * stride];
            sum += self.line_mad_raw(fa, ca);
            rows += 1;
            r += row_step;
        }
        if rows == 0 { 0.0 } else { sum / rows as f64 }
    }

    /// 帧差动态列掩码（Motion Mask）：按 32 个副轴分桶计算当前帧与上一帧的像素差分，
    /// 自动剔除左右两侧完全静止的固定导航栏/目录栏/滚动条，仅保留真实发生滚动的活跃列区间。
    fn detect_motion_cross_range(
        &self,
        frame_lines: &[u8],
        active_start: usize,
        active_end: usize,
    ) -> Option<(usize, usize)> {
        let cross = self.cross_len as usize;
        if cross < 96 || active_end <= active_start + 8 || self.last_frame_lines.len() < frame_lines.len() {
            return None;
        }
        const BUCKETS: usize = 32;
        let stride = self.line_stride();
        let rows = active_end - active_start;
        let row_step = (rows / 24).max(1);
        let mut bucket_mad = [0.0f64; BUCKETS];
        let mut bucket_cnt = [0u64; BUCKETS];

        let mut r = active_start;
        while r < active_end {
            let fa = &frame_lines[r * stride..(r + 1) * stride];
            let la = &self.last_frame_lines[r * stride..(r + 1) * stride];
            for b in 0..BUCKETS {
                let bx0 = (b * cross) / BUCKETS;
                let bx1 = (((b + 1) * cross) / BUCKETS).max(bx0 + 1);
                let mid = (bx0 + bx1) / 2;
                let i = mid * 4;
                let diff = (fa[i] as i32 - la[i] as i32).unsigned_abs() as u64
                    + (fa[i + 1] as i32 - la[i + 1] as i32).unsigned_abs() as u64
                    + (fa[i + 2] as i32 - la[i + 2] as i32).unsigned_abs() as u64;
                bucket_mad[b] += diff as f64 / 3.0;
                bucket_cnt[b] += 1;
            }
            r += row_step;
        }

        let is_moving = |b: usize| -> bool {
            bucket_cnt[b] > 0 && (bucket_mad[b] / bucket_cnt[b] as f64) >= 1.5
        };
        let first_moving = (0..BUCKETS).find(|&b| is_moving(b))?;
        let last_moving = (0..BUCKETS).rev().find(|&b| is_moving(b))?;
        if first_moving == 0 && last_moving + 1 == BUCKETS {
            return None;
        }
        let x_start = (first_moving * cross) / BUCKETS;
        let x_end = (((last_moving + 1) * cross) / BUCKETS).min(cross);
        if x_end.saturating_sub(x_start) >= (cross / 4).max(32) {
            Some((x_start, x_end))
        } else {
            None
        }
    }

    /// 2D 网格分块 Trimmed-NCC + MAD（最多 8×8 = 64 个局部块）：
    /// 1. 优先采用帧差动态列掩码自动剔除静止侧边栏/悬浮条，否则忽略右侧 20px（滚动条）与左侧 4px；
    /// 2. 按 2D 网格分块统计并自动剔除差异最大的 25% 离群块，
    ///    即使左侧存在大面积播放中 GIF/懒加载大图，同一行右侧的文字块依然 100% 参与对齐！
    fn compute_overlap_ncc_mad(
        &self,
        frame_lines: &[u8],
        frame_start: usize,
        canvas_start: usize,
        len: usize,
        motion_cross: Option<(usize, usize)>,
    ) -> (f64, f64) {
        let cross = self.cross_len as usize;
        let stride = self.line_stride();
        let (x_start, x_end) = if let Some((ms, me)) = motion_cross {
            (ms, me)
        } else if cross > 120 {
            (4usize, cross - 20)
        } else {
            (0usize, cross)
        };
        let x_span = x_end.saturating_sub(x_start).max(1);
        let row_step = (len / 64).max(1);
        let col_step = (x_span / 96).max(1);

        const GRID_Y: usize = 8;
        const GRID_X: usize = 8;
        #[derive(Clone, Copy, Default)]
        struct BlockStats {
            n: f64,
            sum_a: f64,
            sum_b: f64,
            sum_aa: f64,
            sum_bb: f64,
            sum_ab: f64,
            mad_sum: f64,
        }
        let mut grid = [BlockStats::default(); GRID_Y * GRID_X];

        let mut r = 0;
        while r < len {
            let gy = ((r * GRID_Y) / len.max(1)).min(GRID_Y - 1);
            let f_off = (frame_start + r) * stride;
            let c_off = (canvas_start + r) * stride;
            let mut x = x_start;
            while x < x_end {
                let gx = (((x - x_start) * GRID_X) / x_span).min(GRID_X - 1);
                let p = x * 4;
                let fr = frame_lines[f_off + p] as f64;
                let fg = frame_lines[f_off + p + 1] as f64;
                let fb = frame_lines[f_off + p + 2] as f64;
                let cr = self.lines[c_off + p] as f64;
                let cg = self.lines[c_off + p + 1] as f64;
                let cb = self.lines[c_off + p + 2] as f64;

                let cell = &mut grid[gy * GRID_X + gx];
                cell.mad_sum += ((fr - cr).abs() + (fg - cg).abs() + (fb - cb).abs()) / 3.0;
                let a = 0.299 * fr + 0.587 * fg + 0.114 * fb;
                let b = 0.299 * cr + 0.587 * cg + 0.114 * cb;
                cell.sum_a += a;
                cell.sum_b += b;
                cell.sum_aa += a * a;
                cell.sum_bb += b * b;
                cell.sum_ab += a * b;
                cell.n += 1.0;
                x += col_step;
            }
            r += row_step;
        }

        let mut blocks: Vec<(f64, BlockStats)> = grid
            .into_iter()
            .filter(|b| b.n > 0.0)
            .map(|b| (b.mad_sum / b.n, b))
            .collect();
        if blocks.is_empty() {
            return (0.0, 255.0);
        }
        // 有效块充足时剔除最差 25% 离群 2D 局部块（动图/懒加载/悬浮按钮）
        if blocks.len() >= 8 {
            blocks.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let keep = (blocks.len() * 3) / 4;
            blocks.truncate(keep.max(6));
        }

        let mut n = 0.0f64;
        let mut sum_a = 0.0f64;
        let mut sum_b = 0.0f64;
        let mut sum_aa = 0.0f64;
        let mut sum_bb = 0.0f64;
        let mut sum_ab = 0.0f64;
        let mut mad_sum = 0.0f64;
        for (_, b) in &blocks {
            n += b.n;
            sum_a += b.sum_a;
            sum_b += b.sum_b;
            sum_aa += b.sum_aa;
            sum_bb += b.sum_bb;
            sum_ab += b.sum_ab;
            mad_sum += b.mad_sum;
        }

        if n < 1.0 {
            return (0.0, 255.0);
        }
        let mad = mad_sum / n;
        let mean_a = sum_a / n;
        let mean_b = sum_b / n;
        let cov = sum_ab - n * mean_a * mean_b;
        let var_a = (sum_aa - n * mean_a * mean_a).max(0.0);
        let var_b = (sum_bb - n * mean_b * mean_b).max(0.0);
        let denom = (var_a * var_b).sqrt();
        let ncc = if denom < 1e-3 {
            if mad < 2.0 { 1.0 } else { 0.0 }
        } else {
            (cov / denom).clamp(-1.0, 1.0)
        };
        (ncc, mad)
    }

    /// 渲染实时侧边缩略图（BGRA8，供 GPUI `RenderImage` 直接上屏），并用 2px 绿框标出当前视口位置（L01）。
    /// 当总图过长导致整图缩略图宽度 < 72px 时，自动切换为「跟随当前视口的局部清晰预览窗」（覆盖约 4 屏高度），
    /// 避免超长图被压成细丝看不清绿框位置。
    pub fn render_preview_bgra(&self, max_w: u32, max_h: u32) -> Option<LongPreviewSnapshot> {
        let (total_w, total_h) = self.dimensions();
        if total_w == 0 || total_h == 0 || self.sigs.is_empty() {
            return None;
        }
        let axis_total = self.axis_len().max(1);
        let mw = max_w.max(32) as f64;
        let mh = max_h.max(32) as f64;

        // 判断是否需要局部跟随窗口（避免极端长宽比把预览图压成 16px 细条）
        let full_scale = (mw / total_w as f64).min(mh / total_h as f64).min(1.0);
        let full_minor = match self.direction {
            StitchDirection::Vertical => (total_w as f64 * full_scale).round() as u32,
            StitchDirection::Horizontal => (total_h as f64 * full_scale).round() as u32,
        };
        let (win_start, win_len) = if full_minor < 72 && axis_total > self.frame_axis_len * 3 {
            let desired = (self.frame_axis_len.saturating_mul(4)).min(axis_total);
            let vp_center = self.viewport_start.saturating_add(self.frame_axis_len / 2);
            let start = vp_center
                .saturating_sub(desired / 2)
                .min(axis_total.saturating_sub(desired));
            (start, desired.max(1))
        } else {
            (0u32, axis_total)
        };

        let (src_w, src_h) = match self.direction {
            StitchDirection::Vertical => (self.cross_len, win_len),
            StitchDirection::Horizontal => (win_len, self.cross_len),
        };
        let scale = (mw / src_w as f64).min(mh / src_h as f64).min(1.0);
        let pw = ((src_w as f64 * scale).round() as u32).clamp(16, max_w.max(16));
        let ph = ((src_h as f64 * scale).round() as u32).clamp(16, max_h.max(16));
        let mut bgra = vec![0u8; (pw as usize) * (ph as usize) * 4];
        let stride = self.line_stride();

        for py in 0..ph {
            let ly = (((py as f64 + 0.5) / ph as f64) * src_h as f64)
                .floor()
                .clamp(0.0, (src_h - 1) as f64) as usize;
            for px in 0..pw {
                let lx = (((px as f64 + 0.5) / pw as f64) * src_w as f64)
                    .floor()
                    .clamp(0.0, (src_w - 1) as f64) as usize;
                let src_idx = match self.direction {
                    StitchDirection::Vertical => (win_start as usize + ly) * stride + lx * 4,
                    StitchDirection::Horizontal => (win_start as usize + lx) * stride + ly * 4,
                };
                let dst_idx = ((py as usize) * (pw as usize) + (px as usize)) * 4;
                // RGBA -> BGRA（GPUI RenderImage 契约）
                bgra[dst_idx] = self.lines[src_idx + 2];
                bgra[dst_idx + 1] = self.lines[src_idx + 1];
                bgra[dst_idx + 2] = self.lines[src_idx];
                bgra[dst_idx + 3] = 255;
            }
        }

        // 绘制 2px 实时视口指示框（正常为鲜绿 #22C55E，匹配失败提示为橙色 #F59E0B）
        let (box_b, box_g, box_r) = if self.last_status == MatchStatus::Mismatch {
            (0x0Bu8, 0x9Eu8, 0xF5u8)
        } else {
            (0x5Eu8, 0xC5u8, 0x22u8)
        };
        let win_len_f = win_len.max(1) as f64;
        let vp_s = self.viewport_start.saturating_sub(win_start) as f64;
        let vp_e = (self.viewport_start + self.frame_axis_len)
            .min(axis_total)
            .saturating_sub(win_start)
            .min(win_len) as f64;
        let (rx0, ry0, rx1, ry1) = match self.direction {
            StitchDirection::Vertical => {
                let y0 = ((vp_s / win_len_f) * ph as f64).floor() as u32;
                let y1 = (((vp_e / win_len_f) * ph as f64).ceil() as u32).clamp(y0 + 3, ph);
                (0u32, y0.min(ph.saturating_sub(3)), pw, y1)
            }
            StitchDirection::Horizontal => {
                let x0 = ((vp_s / win_len_f) * pw as f64).floor() as u32;
                let x1 = (((vp_e / win_len_f) * pw as f64).ceil() as u32).clamp(x0 + 3, pw);
                (x0.min(pw.saturating_sub(3)), 0u32, x1, ph)
            }
        };
        let mut plot = |x: u32, y: u32| {
            if x < pw && y < ph {
                let i = ((y as usize) * (pw as usize) + (x as usize)) * 4;
                bgra[i] = box_b;
                bgra[i + 1] = box_g;
                bgra[i + 2] = box_r;
                bgra[i + 3] = 255;
            }
        };
        for t in 0..2u32 {
            for x in rx0..rx1 {
                plot(x, (ry0 + t).min(ph - 1));
                plot(x, ry1.saturating_sub(1 + t));
            }
            for y in ry0..ry1 {
                plot((rx0 + t).min(pw - 1), y);
                plot(rx1.saturating_sub(1 + t), y);
            }
        }

        Some(LongPreviewSnapshot {
            width: pw,
            height: ph,
            bgra,
            total_width: total_w,
            total_height: total_h,
            is_super_long: self.is_super_long(),
            status: self.last_status,
            frame_count: self.frame_count,
        })
    }

    /// 常规模式导出完整 `RgbaImage`（供编辑、OCR、贴图与复制）。
    pub fn materialize_rgba(&self) -> Result<RgbaImage, String> {
        let (w, h) = self.dimensions();
        if w == 0 || h == 0 {
            return Err("长截图内容为空".into());
        }
        match self.direction {
            StitchDirection::Vertical => RgbaImage::from_raw(w, h, self.lines.clone())
                .ok_or_else(|| "纵向长截图缓冲区尺寸异常".into()),
            StitchDirection::Horizontal => {
                let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
                let col_stride = (h as usize) * 4;
                let row_stride = (w as usize) * 4;
                for x in 0..w as usize {
                    let cbase = x * col_stride;
                    for y in 0..h as usize {
                        let src = cbase + y * 4;
                        let dst = y * row_stride + x * 4;
                        out[dst..dst + 4].copy_from_slice(&self.lines[src..src + 4]);
                    }
                }
                RgbaImage::from_raw(w, h, out).ok_or_else(|| "横向长截图缓冲区尺寸异常".into())
            }
        }
    }

    /// 流式保存长截图（支持 >29,000px 超长模式零副本直写 PNG / JPG，L04）。
    pub fn save_streaming(&self, path: &Path, as_jpeg: bool) -> Result<(u32, u32), String> {
        let (w, h) = self.dimensions();
        if w == 0 || h == 0 {
            return Err("长截图内容为空，无法保存".into());
        }
        if as_jpeg && (w > 65_500 || h > 65_500) {
            return Err(format!(
                "图像尺寸 {w}×{h} 超出 JPEG 65,500px 格式上限，请改用流式 PNG 保存"
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建保存目录失败：{e}"))?;
        }
        let file = File::create(path).map_err(|e| format!("创建长截图文件失败：{e}"))?;
        let writer = BufWriter::with_capacity(256 * 1024, file);

        if !as_jpeg {
            let encoder = image::codecs::png::PngEncoder::new_with_quality(
                writer,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Sub,
            );
            match self.direction {
                StitchDirection::Vertical => {
                    // 纵向模式 `self.lines` 已是标准行优先 RGBA8，直接零副本流式编码落盘
                    encoder
                        .write_image(&self.lines, w, h, ExtendedColorType::Rgba8)
                        .map_err(|e| format!("流式写入 PNG 失败：{e}"))?;
                }
                StitchDirection::Horizontal => {
                    let img = self.materialize_rgba()?;
                    encoder
                        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
                        .map_err(|e| format!("写入横向 PNG 失败：{e}"))?;
                }
            }
        } else {
            // JPEG 需要 RGB8：仅转换 3 通道后直接流式编码
            let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
            match self.direction {
                StitchDirection::Vertical => {
                    for px in self.lines.chunks_exact(4) {
                        rgb.push(px[0]);
                        rgb.push(px[1]);
                        rgb.push(px[2]);
                    }
                }
                StitchDirection::Horizontal => {
                    let col_stride = (h as usize) * 4;
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let i = x * col_stride + y * 4;
                            rgb.push(self.lines[i]);
                            rgb.push(self.lines[i + 1]);
                            rgb.push(self.lines[i + 2]);
                        }
                    }
                }
            }
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(writer, 92);
            encoder
                .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
                .map_err(|e| format!("流式写入 JPG 失败：{e}"))?;
        }

        Ok((w, h))
    }
}

/// 局部 DXGI 显存裁剪采样器（仅将选区拷入小尺寸 `D3D11_USAGE_STAGING` 纹理，零整屏 CPU 回读）。
pub struct LocalCropSampler {
    monitor: MonitorRect,
    crop: LongCropRect,
    staging: Option<ID3D11Texture2D>,
    staging_device_ptr: usize,
}

impl LocalCropSampler {
    pub fn new(monitor: MonitorRect, crop: LongCropRect) -> Self {
        Self {
            monitor,
            crop,
            staging: None,
            staging_device_ptr: 0,
        }
    }

    /// 采集一帧选区 RGBA8：
    /// - 优先走 DXGI `CopySubresourceRegion` 仅回读选区（屏幕未变超时返回 `Ok(None)` 零开销）；
    /// - `force_gdi_fallback == true` 时（如首帧初始化）若 DXGI 无新帧则用局部 GDI `BitBlt` 即时采集选区。
    pub fn sample_rgba(&mut self, timeout_ms: u32, force_gdi_fallback: bool) -> Result<Option<RgbaImage>, String> {
        let crop = self.crop;
        let monitor = self.monitor;
        let dxgi_res = (|| -> Result<Option<RgbaImage>, String> {
            let mut mgr = shared_capture_manager()
                .lock()
                .map_err(|_| "DXGI 采集管理器锁损坏".to_string())?;
            mgr.with_desktop_texture(monitor, timeout_ms, |device, ctx, desktop_tex| {
                let staging = self.ensure_staging(device)?;
                let src_box = D3D11_BOX {
                    left: crop.x,
                    top: crop.y,
                    front: 0,
                    right: (crop.x + crop.width).min(monitor.width),
                    bottom: (crop.y + crop.height).min(monitor.height),
                    back: 1,
                };
                if src_box.right <= src_box.left || src_box.bottom <= src_box.top {
                    return Err("长截图选区超出显示器边界".into());
                }
                unsafe {
                    ctx.CopySubresourceRegion(
                        &staging,
                        0,
                        0,
                        0,
                        0,
                        desktop_tex,
                        0,
                        Some(&src_box),
                    );
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .map_err(|e| format!("映射长截图 Staging 纹理失败：{e}"))?;
                    let w = src_box.right - src_box.left;
                    let h = src_box.bottom - src_box.top;
                    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
                    let row_pitch = mapped.RowPitch as usize;
                    let base = mapped.pData as *const u8;
                    for y in 0..h as usize {
                        let src_row = std::slice::from_raw_parts(
                            base.add(y * row_pitch),
                            (w as usize) * 4,
                        );
                        let dst_row = &mut rgba[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
                        for (d, s) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(4)) {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = 255;
                        }
                    }
                    ctx.Unmap(&staging, 0);
                    RgbaImage::from_raw(w, h, rgba)
                        .ok_or_else(|| "DXGI 选区采样像素长度无效".into())
                }
            })
            .map(Some)
        })();

        match dxgi_res {
            Ok(Some(img)) => Ok(Some(img)),
            Ok(None) => {
                if force_gdi_fallback {
                    capture_crop_gdi(monitor, crop).map(Some)
                } else {
                    Ok(None)
                }
            }
            Err(err) => {
                // 仅在真正超时且非强制首帧时静默跳过，避免空闲 CPU 占用
                if !force_gdi_fallback && (err.contains("WAIT_TIMEOUT") || err.contains("超时")) {
                    return Ok(None);
                }
                capture_crop_gdi(monitor, crop).map(Some)
            }
        }
    }

    fn ensure_staging(&mut self, device: &ID3D11Device) -> Result<ID3D11Texture2D, String> {
        let dev_ptr = windows::core::Interface::as_raw(device) as usize;
        if let Some(tex) = &self.staging {
            if self.staging_device_ptr == dev_ptr {
                return Ok(tex.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.crop.width.max(1),
            Height: self.crop.height.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .map_err(|e| format!("创建长截图局部 Staging 纹理失败：{e}"))?;
        let tex = tex.ok_or("创建长截图局部 Staging 纹理返回空")?;
        self.staging = Some(tex.clone());
        self.staging_device_ptr = dev_ptr;
        Ok(tex)
    }
}

/// 局部 GDI 选区兜底采集（仅拷贝 `crop.width × crop.height`，绝不整屏拷贝）。
pub fn capture_crop_gdi(monitor: MonitorRect, crop: LongCropRect) -> Result<RgbaImage, String> {
    let w = crop.width.max(1);
    let h = crop.height.max(1);
    let sx = monitor.x.saturating_add(crop.x as i32);
    let sy = monitor.y.saturating_add(crop.y as i32);
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("获取屏幕 DC 失败".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("创建兼容 DC 失败".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(
            |e| {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                format!("创建长截图 GDI DIB 失败：{e}")
            },
        )?;
        let old = SelectObject(mem_dc, HGDIOBJ(dib.0));
        let blt_ok = BitBlt(mem_dc, 0, 0, w as i32, h as i32, Some(screen_dc), sx, sy, SRCCOPY);
        let px_count = (w as usize) * (h as usize);
        let src = std::slice::from_raw_parts(bits as *const u8, px_count * 4);
        let mut rgba = vec![0u8; px_count * 4];
        for (dst, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            dst[0] = s[2];
            dst[1] = s[1];
            dst[2] = s[0];
            dst[3] = 255;
        }
        SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        blt_ok.map_err(|e| format!("局部 GDI BitBlt 失败：{e}"))?;
        RgbaImage::from_raw(w, h, rgba).ok_or_else(|| "局部 GDI 采样像素长度无效".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// 生成带丰富非重复纹理的合成长图，用于验证纵向/横向拼接、固定栏和回滚。
    fn make_synthetic_strip(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let band = (y / 23) as u32;
            let r = ((x.wrapping_mul(13) ^ y.wrapping_mul(37) ^ band.wrapping_mul(71)) & 0xFF) as u8;
            let g = ((x.wrapping_mul(29)
                .wrapping_add(y.wrapping_mul(19))
                .wrapping_add(band.wrapping_mul(53)))
                & 0xFF) as u8;
            let b = (((x + y).wrapping_mul(17) ^ (y / 7).wrapping_mul(97)) & 0xFF) as u8;
            Rgba([r, g, b, 255])
        })
    }

    fn slice_frame(src: &RgbaImage, x: u32, y: u32, w: u32, h: u32) -> RgbaImage {
        image::imageops::crop_imm(src, x, y, w, h).to_image()
    }

    #[test]
    fn vertical_rollback_preserves_all_pixels_and_can_resume() {
        let full = make_synthetic_strip(160, 460);
        let mut stitcher = IncrementalStitcher::new(StitchDirection::Vertical);

        // 帧 1：y = 0..160
        let p1 = stitcher.feed_frame(&slice_frame(&full, 0, 0, 160, 160));
        assert_eq!(p1.status, MatchStatus::FirstFrame);
        assert_eq!((p1.total_width, p1.total_height), (160, 160));

        // 帧 2：向下滚 80px（y = 80..240）
        let p2 = stitcher.feed_frame(&slice_frame(&full, 0, 80, 160, 160));
        assert_eq!(p2.status, MatchStatus::Advanced(80));
        assert_eq!((p2.total_width, p2.total_height), (160, 240));
        assert_eq!(p2.viewport_start, 80);

        // 帧 3：滚过头导致完全无重叠 -> 匹配失败，但已拼 240px 不丢失（L02）
        let p3 = stitcher.feed_frame(&slice_frame(&full, 0, 300, 160, 160));
        assert_eq!(p3.status, MatchStatus::Mismatch);
        assert_eq!(p3.total_height, 240);

        // 帧 4：回滚至 y = 140..300（重现重叠）-> 无缝续拼到 300px！
        let p4 = stitcher.feed_frame(&slice_frame(&full, 0, 140, 160, 160));
        assert_eq!(p4.status, MatchStatus::Advanced(60));
        assert_eq!(p4.total_height, 300);

        // 验证合成结果与原长图 0..300 逐像素完全一致
        let stitched = stitcher.materialize_rgba().expect("materialize");
        assert_eq!(stitched.dimensions(), (160, 300));
        assert_eq!(stitched.as_raw(), slice_frame(&full, 0, 0, 160, 300).as_raw());

        let p5 = stitcher.feed_frame(&slice_frame(&full, 0, 220, 160, 160));
        assert_eq!(p5.total_height, 380);
        let back = stitcher.feed_frame(&slice_frame(&full, 0, 170, 160, 160));
        assert_eq!(back.status, MatchStatus::RolledBack { delta: -50 });
        assert_eq!(back.viewport_start, 170);
        assert_eq!(back.total_height, 380);
        assert_eq!(stitcher.materialize_rgba().unwrap(), slice_frame(&full, 0, 0, 160, 380));

        let resumed = stitcher.feed_frame(&slice_frame(&full, 0, 280, 160, 160));
        assert_eq!(resumed.total_height, 440);
        assert_eq!(stitcher.materialize_rgba().unwrap(), slice_frame(&full, 0, 0, 160, 440));

        // 实时预览缩略图生成（含绿框）
        let preview = stitcher
            .render_preview_bgra(180, 400)
            .expect("preview snapshot");
        assert!(preview.width >= 16 && preview.height >= 16);
        assert_eq!(
            preview.bgra.len(),
            (preview.width as usize) * (preview.height as usize) * 4
        );
    }

    #[test]
    fn horizontal_incremental_stitch_and_streaming_save() {
        let full = make_synthetic_strip(360, 120);
        let mut stitcher = IncrementalStitcher::new(StitchDirection::Horizontal);

        let p1 = stitcher.feed_frame(&slice_frame(&full, 0, 0, 140, 120));
        assert_eq!(p1.status, MatchStatus::FirstFrame);
        let p2 = stitcher.feed_frame(&slice_frame(&full, 70, 0, 140, 120));
        assert_eq!(p2.status, MatchStatus::Advanced(70));
        let p3 = stitcher.feed_frame(&slice_frame(&full, 150, 0, 140, 120));
        assert_eq!(p3.status, MatchStatus::Advanced(80));
        assert_eq!((p3.total_width, p3.total_height), (290, 120));

        let mat = stitcher.materialize_rgba().expect("horizontal materialize");
        assert_eq!(mat.as_raw(), slice_frame(&full, 0, 0, 290, 120).as_raw());

        // 测试流式保存 PNG 与 JPG
        let tmp_dir = std::env::temp_dir().join("dock_mapper_long_stitch_test");
        let png_path = tmp_dir.join("test_horiz.png");
        let jpg_path = tmp_dir.join("test_horiz.jpg");
        assert_eq!(stitcher.save_streaming(&png_path, false).expect("png"), (290, 120));
        assert_eq!(stitcher.save_streaming(&jpg_path, true).expect("jpg"), (290, 120));
        let decoded = image::open(&png_path).expect("reopen png");
        assert_eq!(decoded.width(), 290);
        assert_eq!(decoded.height(), 120);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn loaded_comments_replace_placeholder_without_extra_scroll() {
        let full = make_synthetic_strip(160, 320);
        let mut stitcher = IncrementalStitcher::new(StitchDirection::Vertical);
        stitcher.feed_frame(&slice_frame(&full, 0, 0, 160, 160));
        let loaded = slice_frame(&full, 0, 80, 160, 160);
        let mut loading = loaded.clone();
        for y in 128..160 {
            for x in 0..160 {
                loading.put_pixel(x, y, Rgba([245, 245, 245, 255]));
            }
        }
        assert_eq!(stitcher.feed_frame(&loading).total_height, 240);
        let refreshed = stitcher.feed_frame(&loaded);
        assert_eq!(refreshed.status, MatchStatus::Refreshed);
        assert_eq!(refreshed.viewport_start, 80);
        assert_eq!(refreshed.total_height, 240);
        assert_eq!(stitcher.materialize_rgba().unwrap(), slice_frame(&full, 0, 0, 160, 240));
        stitcher.feed_frame(&slice_frame(&full, 0, 160, 160, 160));
        assert_eq!(stitcher.materialize_rgba().unwrap(), full);
    }

    #[test]
    fn sticky_header_and_footer_do_not_break_stitching() {
        let content = make_synthetic_strip(160, 420);
        let make_frame_with_sticky = |scroll_y: u32| -> RgbaImage {
            let mut img = slice_frame(&content, 0, scroll_y, 160, 180);
            // 顶部 20px 固定蓝灰标题栏，底部 16px 固定状态栏
            for y in 0..20 {
                for x in 0..160 {
                    img.put_pixel(x, y, Rgba([30, 40, 60, 255]));
                }
            }
            for y in 164..180 {
                for x in 0..160 {
                    img.put_pixel(x, y, Rgba([22, 26, 34, 255]));
                }
            }
            img
        };

        let mut stitcher = IncrementalStitcher::new(StitchDirection::Vertical);
        let _ = stitcher.feed_frame(&make_frame_with_sticky(0));
        let p2 = stitcher.feed_frame(&make_frame_with_sticky(60));
        assert_eq!(p2.status, MatchStatus::Advanced(60));
        assert_eq!(p2.total_height, 240);
        let p3 = stitcher.feed_frame(&make_frame_with_sticky(120));
        assert_eq!(p3.status, MatchStatus::Advanced(60));
        assert_eq!(p3.total_height, 300);
    }

    #[test]
    fn multi_page_non_aligned_scroll_never_mismatches() {
        // 模拟 4,000px 长页面、非 4 的倍数步长（每步 97px）连续滚动 35 次，验证局部精确搜索零失配
        let full = make_synthetic_strip(180, 4000);
        let mut stitcher = IncrementalStitcher::new(StitchDirection::Vertical);
        let mut y = 0u32;
        let frame_h = 220u32;
        let p0 = stitcher.feed_frame(&slice_frame(&full, 0, y, 180, frame_h));
        assert_eq!(p0.status, MatchStatus::FirstFrame);
        while y + 97 + frame_h <= 4000 {
            y += 97;
            let p = stitcher.feed_frame(&slice_frame(&full, 0, y, 180, frame_h));
            assert_eq!(p.status, MatchStatus::Advanced(97), "failed at y={y}");
        }
        assert_eq!(stitcher.axis_len(), y + frame_h);
        // 超长视口跟随预览图宽度保持可读（不压成 16px 细条）
        let snap = stitcher.render_preview_bgra(264, 340).expect("preview");
        assert!(snap.width >= 60, "preview width too narrow: {}", snap.width);
    }

    #[test]
    fn comment_feed_with_scrollbar_and_lazy_overlay_stitches_robustly() {
        // 模拟真实评论区：右侧移动滚动条 + 局部懒加载头像突变 + 底部悬浮按钮
        let full = make_synthetic_strip(320, 2400);
        let mut stitcher = IncrementalStitcher::new(StitchDirection::Vertical);
        let frame_h = 260u32;
        let mut y = 0u32;
        for step in 0..20u32 {
            let mut f = slice_frame(&full, 0, y, 320, frame_h);
            // 右侧 14px 动态移动滚动条滑块
            let thumb_y = ((step * 10) % (frame_h - 40)) as u32;
            for py in 0..frame_h {
                for px in 306..320 {
                    let c = if py >= thumb_y && py < thumb_y + 36 {
                        Rgba([140, 145, 155, 255])
                    } else {
                        Rgba([242, 244, 247, 255])
                    };
                    f.put_pixel(px, py, c);
                }
            }
            // 每帧在局部注入一块 24×24 突发变化的“懒加载头像/悬停高亮”干扰块
            let oy = 40 + (step % 3) * 30;
            for py in oy..(oy + 24).min(frame_h) {
                for px in 16..40 {
                    f.put_pixel(px, py, Rgba([(step * 37) as u8, 200, 120, 255]));
                }
            }
            let p = stitcher.feed_frame(&f);
            if step == 0 {
                assert_eq!(p.status, MatchStatus::FirstFrame);
            } else {
                assert_eq!(p.status, MatchStatus::Advanced(95), "mismatch at step {step}");
            }
            y += 95;
        }
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_long_stitch_dist_l1() {
        let mut a = LineSig {
            luma: [0u8; SIG_SAMPLES],
            variance: 0,
            grad_energy: 0,
        };
        let mut b = LineSig {
            luma: [0u8; SIG_SAMPLES],
            variance: 0,
            grad_energy: 0,
        };
        for i in 0..SIG_SAMPLES {
            a.luma[i] = (i * 7 + 11) as u8;
            b.luma[i] = (i * 13 + 3) as u8;
        }
        let iters = 500_000usize;
        let t0 = std::time::Instant::now();
        let mut s_acc = 0u64;
        for _ in 0..iters {
            let mut acc = 0u32;
            let la = std::hint::black_box(&a.luma);
            let lb = std::hint::black_box(&b.luma);
            for i in 0..SIG_SAMPLES {
                acc += (la[i] as i32 - lb[i] as i32).unsigned_abs();
            }
            s_acc += acc as u64;
        }
        let old_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let mut f_acc = 0u64;
        for _ in 0..iters {
            f_acc += std::hint::black_box(&a).dist_l1(std::hint::black_box(&b)) as u64;
        }
        let new_ms = t1.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(s_acc, f_acc);
        println!(
            "[BENCH] 500k LineSig::dist_l1 (64B): scalar={old_ms:.3} ms, avx2_vpsadbw={new_ms:.3} ms, speedup={:.2}x",
            old_ms / new_ms.max(1e-6)
        );
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_long_stitch_coarse_search() {
        let canvas_len = 20_000usize;
        let probe_len = 48usize;
        let mut canvas = Vec::with_capacity(canvas_len);
        for row in 0..canvas_len {
            let mut luma = [0u8; SIG_SAMPLES];
            let mut h = (row as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            for slot in &mut luma {
                h ^= h >> 30;
                h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                h ^= h >> 27;
                *slot = (h & 0xFF) as u8;
            }
            canvas.push(LineSig {
                luma,
                variance: 500,
                grad_energy: 800,
            });
        }
        let target_pos = 14_320usize;
        let frame_sigs: Vec<LineSig> = canvas[target_pos..target_pos + 600].to_vec();
        let head_probe = 12usize;
        let tail_probe = 520usize;

        let t0 = std::time::Instant::now();
        let mut naive_best = (u64::MAX, 0usize);
        for &probe_in_frame in &[head_probe, tail_probe] {
            let max_pos = canvas_len - probe_in_frame - probe_len;
            for pos in 0..=max_pos {
                let mut l1 = 0u64;
                for k in 0..probe_len {
                    l1 += frame_sigs[probe_in_frame + k].dist_l1(&canvas[pos + probe_in_frame + k]) as u64;
                }
                if l1 < naive_best.0 {
                    naive_best = (l1, pos);
                }
            }
        }
        let naive_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let fast = find_top_stitch_candidates(&canvas, &frame_sigs, canvas_len, head_probe, tail_probe, probe_len);
        let fast_ms = t1.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(naive_best.1, target_pos);
        assert_eq!(fast[0].1, target_pos);
        println!(
            "[BENCH] 20k-px stitch offset search: full_scan={naive_ms:.3} ms, coarse_to_fine={fast_ms:.3} ms, speedup={:.2}x",
            naive_ms / fast_ms.max(1e-6)
        );
    }
}
