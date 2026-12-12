//! Adjacent-frame matching and deferred, single-allocation downward composition.
use super::capture_limits::{rgba_bytes, MIB};
use image::RgbaImage;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
pub const MAX_LONG_SCREENSHOT_HEIGHT: u32 = 16384;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StitchDecision {
    First,
    Added { delta: u32 },
    Duplicate,
    DimensionMismatch,
    NoOverlap,
    Reverse,
    Ambiguous,
    LowInformation,
    Capacity,
    FixedBarsPending,
    FixedBarsChanged,
    Cancelled,
}
impl StitchDecision {
    pub fn accepted(&self) -> bool {
        matches!(self, Self::First | Self::Added { .. })
    }
    pub fn message(&self) -> &'static str {
        match self {
            Self::First => "首帧已接受",
            Self::Added { .. } => "已追加新内容",
            Self::Duplicate => "画面未运动，等待向下滚动（不表示已到底）",
            Self::DimensionMismatch => "帧尺寸变化，已暂停；已有结果保留",
            Self::NoOverlap => "未找到可靠重叠，请放慢并回到上次位置",
            Self::Reverse => "检测到反向滚动，仅支持向下拼接；已有结果保留",
            Self::Ambiguous => "重复纹理或匹配歧义，拒绝追加；请改变选区",
            Self::LowInformation => "画面信息不足，拒绝猜测拼缝",
            Self::Capacity => "达到长图长度/帧数/字节上限；已有结果可输出",
            Self::FixedBarsPending => "固定栏候选待第二次有效运动确认；请继续缓慢向下滚动",
            Self::FixedBarsChanged => "固定栏发生变化，拒绝追加；可输出已有结果",
            Self::Cancelled => "本次采帧已取消",
        }
    }
}
#[derive(Clone)]
struct Strip {
    frame: Arc<RgbaImage>,
    delta: u32,
}
#[derive(Clone)]
pub struct LongSnapshot {
    strips: Vec<Strip>,
    width: u32,
    height: u32,
    bottom: u32,
}
impl LongSnapshot {
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn compose(&self, cancelled: &AtomicBool) -> Result<RgbaImage, String> {
        if self.strips.is_empty() {
            return Err("尚无已接受图像，请先采帧".into());
        }
        let bytes = rgba_bytes(self.width, self.height)?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(bytes)
            .map_err(|_| "长图缓冲分配失败")?;
        let stride = self.width as usize * 4;
        for (i, strip) in self.strips.iter().enumerate() {
            if cancelled.load(Ordering::Acquire) {
                return Err("长图合成已取消".into());
            }
            let end = strip.frame.height() - self.bottom;
            let start = if i == 0 { 0 } else { end - strip.delta };
            raw.extend_from_slice(
                &strip.frame.as_raw()[start as usize * stride..end as usize * stride],
            );
        }
        if let Some(last) = self.strips.last() {
            let start = (last.frame.height() - self.bottom) as usize * stride;
            raw.extend_from_slice(
                &last.frame.as_raw()[start..last.frame.height() as usize * stride],
            );
        }
        RgbaImage::from_raw(self.width, self.height, raw).ok_or_else(|| "长图片段计划无效".into())
    }
}
pub struct LongCapture {
    snapshot: LongSnapshot,
    retained: usize,
    limit: usize,
    max_height: u32,
    probe: Option<((u32, u32), u32)>,
    fixed: Option<(u32, u32)>,
}
pub struct StitchPlan {
    pub decision: StitchDecision,
    frame: Arc<RgbaImage>,
    bars: (u32, u32),
    delta_hint: u32,
}
impl LongCapture {
    pub fn new(limit: usize, max_height: u32) -> Self {
        Self {
            snapshot: LongSnapshot {
                strips: vec![],
                width: 0,
                height: 0,
                bottom: 0,
            },
            retained: 0,
            limit,
            max_height,
            probe: None,
            fixed: None,
        }
    }
    pub fn snapshot(&self) -> LongSnapshot {
        self.snapshot.clone()
    }
    pub fn count(&self) -> usize {
        self.snapshot.strips.len()
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn plan(&self, frame: Arc<RgbaImage>, cancelled: &AtomicBool) -> StitchPlan {
        let mut bars = (0, 0);
        let mut decision = if let Some(last) = self.snapshot.strips.last() {
            if frame.dimensions() != last.frame.dimensions() {
                StitchDecision::DimensionMismatch
            } else if frames_unchanged(&last.frame, &frame) {
                StitchDecision::Duplicate
            } else {
                bars = fixed_edges(&last.frame, &frame);
                if self.fixed.is_some_and(|fixed| fixed != bars) {
                    StitchDecision::FixedBarsChanged
                } else {
                    match_frames(&last.frame, &frame, bars, cancelled)
                }
            }
        } else {
            StitchDecision::First
        };
        let delta_hint = if let StitchDecision::Added { delta } = decision {
            delta
        } else {
            0
        };
        if let StitchDecision::Added { delta } = decision {
            if bars != (0, 0)
                && self.fixed.is_none()
                && !self.probe.is_some_and(|(b, d)| b == bars && d != delta)
            {
                decision = StitchDecision::FixedBarsPending;
            }
        }
        if decision.accepted() {
            let height = match decision {
                StitchDecision::First => Some(frame.height()),
                StitchDecision::Added { delta } => self.snapshot.height.checked_add(delta),
                _ => None,
            };
            let bytes = height.and_then(|h| rgba_bytes(frame.width(), h).ok());
            let live = bytes
                .and_then(|b| b.checked_mul(2))
                .and_then(|b| b.checked_add(self.retained))
                .and_then(|b| b.checked_add(frame.as_raw().capacity()));
            if height.is_none_or(|h| h > self.max_height)
                || live.is_none_or(|n| n > self.limit)
                || self.count() >= 300
            {
                decision = StitchDecision::Capacity;
            }
        }
        StitchPlan {
            decision,
            frame,
            bars,
            delta_hint,
        }
    }
    /// Only metadata/Arc ownership moves here; matching and pixels stay outside the shared lock.
    pub fn commit(&mut self, plan: StitchPlan) -> StitchDecision {
        let decision = plan.decision;
        if decision == StitchDecision::FixedBarsPending {
            self.probe = Some((plan.bars, plan.delta_hint));
        }
        if decision.accepted() {
            let delta = match decision {
                StitchDecision::Added { delta } => delta,
                _ => 0,
            };
            if self.count() == 0 {
                self.snapshot.width = plan.frame.width();
                self.snapshot.height = plan.frame.height();
            } else {
                self.snapshot.height += delta;
                self.fixed = Some(plan.bars);
                self.snapshot.bottom = plan.bars.1;
            }
            self.retained += plan.frame.as_raw().capacity();
            self.snapshot.strips.push(Strip {
                frame: plan.frame,
                delta,
            });
        }
        decision
    }
    pub fn propose(&self) -> Self {
        Self {
            snapshot: self.snapshot.clone(),
            retained: self.retained,
            limit: self.limit,
            max_height: self.max_height,
            probe: self.probe,
            fixed: self.fixed,
        }
    }
}
fn row_diff(a: &RgbaImage, ay: u32, b: &RgbaImage, by: u32) -> u64 {
    let mut sum = 0;
    let mut count = 0;
    for x in (0..a.width()).step_by((a.width() / 64).max(1) as usize) {
        for c in 0..3 {
            sum += u64::from(a.get_pixel(x, ay)[c].abs_diff(b.get_pixel(x, by)[c]));
            count += 1;
        }
    }
    sum / count.max(1)
}
fn frames_unchanged(a: &RgbaImage, b: &RgbaImage) -> bool {
    (0..a.height()).step_by((a.height() / 32).max(1) as usize)
        .all(|y| row_diff(a, y, b, y) <= 2)
}
fn fixed_edges(a: &RgbaImage, b: &RgbaImage) -> (u32, u32) {
    let limit = a.height() / 4;
    let mut top = 0;
    let mut bottom = 0;
    while top < limit && row_diff(a, top, b, top) <= 2 {
        top += 1;
    }
    while bottom < limit && row_diff(a, a.height() - 1 - bottom, b, b.height() - 1 - bottom) <= 2 {
        bottom += 1;
    }
    (top, bottom)
}
fn match_frames(
    a: &RgbaImage,
    b: &RgbaImage,
    bars: (u32, u32),
    cancelled: &AtomicBool,
) -> StitchDecision {
    let h = a.height();
    if h < 48 || a.width() == 0 {
        return StitchDecision::LowInformation;
    }
    if frames_unchanged(a, b) {
        return StitchDecision::Duplicate;
    }
    let (top, bottom) = bars;
    let body = h - top - bottom;
    if body < 48 {
        return StitchDecision::LowInformation;
    }
    // Require variation along the scroll axis, not merely a vertical stripe.
    let informative = (top..h - bottom - 8)
        .step_by((body / 24).max(1) as usize)
        .filter(|y| row_diff(b, *y, b, *y + 8) > 8)
        .count();
    if informative < 3 {
        return StitchDecision::LowInformation;
    }
    let mut scores = Vec::new();
    let mut reverse = u64::MAX;
    for delta in 8..=body - 32 {
        if delta % 16 == 0 && cancelled.load(Ordering::Acquire) {
            return StitchDecision::Cancelled;
        }
        let overlap = body - delta;
        let step = (overlap / 24).max(1) as usize;
        let mut score = 0;
        let mut back = 0;
        let mut n = 0;
        for y in (top..top + overlap).step_by(step) {
            score += row_diff(a, y + delta, b, y);
            back += row_diff(a, y, b, y + delta);
            n += 1;
        }
        scores.push((delta, score / n.max(1)));
        reverse = reverse.min(back / n.max(1));
    }
    scores.sort_by_key(|(_, score)| *score);
    let Some(&(delta, best)) = scores.first() else {
        return StitchDecision::NoOverlap;
    };
    if best > 6 {
        return if reverse <= 6 {
            StitchDecision::Reverse
        } else {
            StitchDecision::NoOverlap
        };
    }
    if reverse <= best + 2
        || scores
            .iter()
            .any(|(d, s)| d.abs_diff(delta) >= 4 && *s <= best + 2)
    {
        return StitchDecision::Ambiguous;
    }
    StitchDecision::Added { delta }
}
/// Legacy Option adapter. All live consumers use classified sessions.
pub fn stitch_vertical(accumulated: &RgbaImage, next: &RgbaImage) -> Option<RgbaImage> {
    if accumulated.width() != next.width() || accumulated.height() < next.height() {
        return None;
    }
    let tail = image::imageops::crop_imm(
        accumulated,
        0,
        accumulated.height() - next.height(),
        next.width(),
        next.height(),
    )
    .to_image();
    let StitchDecision::Added { delta } =
        match_frames(&tail, next, (0, 0), &AtomicBool::new(false))
    else {
        return None;
    };
    let h = accumulated.height().checked_add(delta)?;
    if h > MAX_LONG_SCREENSHOT_HEIGHT || rgba_bytes(next.width(), h).ok()? > 128 * MIB {
        return None;
    }
    let mut result = RgbaImage::new(next.width(), h);
    let split = accumulated.as_raw().len();
    result.as_mut()[..split].copy_from_slice(accumulated.as_raw());
    let start = (next.height() - delta) as usize * next.width() as usize * 4;
    result.as_mut()[split..].copy_from_slice(&next.as_raw()[start..]);
    Some(result)
}
impl Default for LongCapture {
    fn default() -> Self {
        Self::new(128 * MIB, MAX_LONG_SCREENSHOT_HEIGHT)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stationary_frame_after_motion_keeps_session_ready_to_continue() {
        let full = truth();
        let mut s = LongCapture::default();
        assert_eq!(add(&mut s, slice(&full, 0)), StitchDecision::First);
        assert_eq!(add(&mut s, slice(&full, 40)), StitchDecision::Added { delta: 40 });
        assert_eq!(add(&mut s, slice(&full, 40)), StitchDecision::Duplicate);
        let mut near = (*slice(&full, 40)).clone();
        for p in near.pixels_mut() { for c in &mut p.0[..3] { *c = c.saturating_add(1); } }
        assert_eq!(add(&mut s, Arc::new(near)), StitchDecision::Duplicate);
        assert_eq!(s.count(), 2);
        assert_eq!(add(&mut s, slice(&full, 80)), StitchDecision::Added { delta: 40 });
    }
    fn truth() -> RgbaImage {
        RgbaImage::from_fn(48, 360, |x, y| {
            let n = (y.wrapping_mul(1103515245).wrapping_add(x * 12345)) ^ (y * 97 + x * 31);
            image::Rgba([(n >> 8) as u8, (n >> 16) as u8, n as u8, 255])
        })
    }
    fn slice(full: &RgbaImage, y: u32) -> Arc<RgbaImage> {
        Arc::new(image::imageops::crop_imm(full, 0, y, 48, 120).to_image())
    }
    fn add(session: &mut LongCapture, frame: Arc<RgbaImage>) -> StitchDecision {
        let plan = session.plan(frame, &AtomicBool::new(false));
        session.commit(plan)
    }
    #[test]
    fn classifies_duplicate_reverse_mismatch_no_overlap_and_capacity_without_mutation() {
        let full = truth();
        let mut s = LongCapture::default();
        assert_eq!(add(&mut s, slice(&full, 40)), StitchDecision::First);
        assert_eq!(add(&mut s, slice(&full, 40)), StitchDecision::Duplicate);
        assert_eq!(add(&mut s, slice(&full, 0)), StitchDecision::Reverse);
        assert_eq!(
            add(&mut s, Arc::new(RgbaImage::new(50, 120))),
            StitchDecision::DimensionMismatch
        );
        assert_eq!(add(&mut s, slice(&full, 220)), StitchDecision::NoOverlap);
        assert_eq!(s.count(), 1);
        let mut tiny = LongCapture::new(48 * 120 * 4 * 3, 140);
        add(&mut tiny, slice(&full, 0));
        assert_eq!(add(&mut tiny, slice(&full, 40)), StitchDecision::Capacity);
        assert_eq!(tiny.count(), 1);
        let mut byte_limited = LongCapture::new(48 * 120 * 4 * 3, MAX_LONG_SCREENSHOT_HEIGHT);
        assert_eq!(
            add(&mut byte_limited, slice(&full, 0)),
            StitchDecision::First
        );
        assert_eq!(
            add(&mut byte_limited, slice(&full, 40)),
            StitchDecision::Capacity
        );
        assert_eq!(
            byte_limited
                .snapshot()
                .compose(&AtomicBool::new(false))
                .unwrap(),
            *slice(&full, 0)
        );
    }
    #[test]
    fn adjacent_segments_compose_once_to_exact_truth_and_legacy_adapter_remains() {
        let full = truth();
        let mut s = LongCapture::default();
        add(&mut s, slice(&full, 0));
        assert_eq!(
            add(&mut s, slice(&full, 40)),
            StitchDecision::Added { delta: 40 }
        );
        assert_eq!(
            add(&mut s, slice(&full, 80)),
            StitchDecision::Added { delta: 40 }
        );
        let result = s.snapshot().compose(&AtomicBool::new(false)).unwrap();
        assert_eq!(
            result,
            image::imageops::crop_imm(&full, 0, 0, 48, 200).to_image()
        );
        assert!(stitch_vertical(&slice(&full, 0), &slice(&full, 40)).is_some());
    }
    #[test]
    fn fixed_header_footer_are_confirmed_then_emitted_once() {
        let full = truth();
        let frame = |offset: u32| {
            Arc::new(RgbaImage::from_fn(48, 120, |x, y| {
                if y < 8 {
                    image::Rgba([220, 10, 10, 255])
                } else if y >= 112 {
                    image::Rgba([10, 10, 220, 255])
                } else {
                    *full.get_pixel(x, offset + y - 8)
                }
            }))
        };
        let mut s = LongCapture::default();
        add(&mut s, frame(0));
        assert_eq!(add(&mut s, frame(20)), StitchDecision::FixedBarsPending);
        assert_eq!(s.count(), 1);
        assert_eq!(add(&mut s, frame(20)), StitchDecision::FixedBarsPending);
        assert_eq!(s.count(), 1);
        assert_eq!(add(&mut s, frame(40)), StitchDecision::Added { delta: 40 });
        assert_eq!(add(&mut s, frame(80)), StitchDecision::Added { delta: 40 });
        let output = s.snapshot().compose(&AtomicBool::new(false)).unwrap();
        let expected = RgbaImage::from_fn(48, 200, |x, y| {
            if y < 8 {
                image::Rgba([220, 10, 10, 255])
            } else if y >= 192 {
                image::Rgba([10, 10, 220, 255])
            } else {
                *full.get_pixel(x, y - 8)
            }
        });
        assert_eq!(output, expected);
    }
    #[test]
    fn repeating_texture_is_rejected_and_cancel_preserves_snapshot() {
        let full = RgbaImage::from_fn(48, 240, |x, y| {
            image::Rgba([
                ((y % 16) * 15) as u8,
                (x * 3) as u8,
                ((y % 16) * 7) as u8,
                255,
            ])
        });
        let mut s = LongCapture::default();
        add(&mut s, slice(&full, 0));
        assert_eq!(add(&mut s, slice(&full, 8)), StitchDecision::Ambiguous);
        assert_eq!(s.count(), 1);
        assert!(s.snapshot().compose(&AtomicBool::new(true)).is_err());
        let mut flat = LongCapture::default();
        add(
            &mut flat,
            Arc::new(RgbaImage::from_pixel(
                48,
                120,
                image::Rgba([10, 10, 10, 255]),
            )),
        );
        assert_eq!(
            add(
                &mut flat,
                Arc::new(RgbaImage::from_pixel(
                    48,
                    120,
                    image::Rgba([80, 80, 80, 255])
                ))
            ),
            StitchDecision::LowInformation
        );
        assert_eq!(flat.count(), 1);
    }
}
