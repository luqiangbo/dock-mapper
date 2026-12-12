//! Serialized region capture with short metadata locks, versioned commits and owned export snapshots.
use super::{
    capture_limits::{
        self, BoundedOutput, EncodingPermit, Lease, MAX_FRAME_BYTES, MAX_OUTPUT_BYTES,
        MAX_RETAINED_BYTES,
    },
    gif_recorder::{self, TimedFrame},
    stitch::{LongCapture, LongSnapshot, StitchDecision},
};
use image::{ImageEncoder, RgbaImage};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMode {
    ScrollStitch,
    GifRecord,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running,
    Paused,
    Stopped,
    Encoding,
    ReadyToSave,
    Closed,
}
#[derive(Default)]
struct ActiveClock {
    accumulated: Duration,
    since: Option<Instant>,
}
impl ActiveClock {
    fn start(&mut self, now: Instant) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }
    fn elapsed(&self, now: Instant) -> Duration {
        self.accumulated
            + self
                .since
                .map(|t| now.saturating_duration_since(t))
                .unwrap_or_default()
    }
    fn pause(&mut self, now: Instant) {
        self.accumulated = self.elapsed(now);
        self.since = None;
    }
}
impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "准备",
            Self::Running => "采集中",
            Self::Paused => "已暂停",
            Self::Stopped => "已停止",
            Self::Encoding => "编码中",
            Self::ReadyToSave => "待输出",
            Self::Closed => "已关闭",
        }
    }
}
pub struct SessionStatus {
    pub phase: Phase,
    pub message: String,
    pub frames: usize,
    pub retained_bytes: usize,
    pub fps: u16,
    pub fps_frozen: bool,
    pub dimensions: (u32, u32),
    pub worker_exited: bool,
    pub encoding_inflight: bool,
    pub capturing: bool,
    pub has_result: bool,
}
struct State {
    mode: SessionMode,
    phase: Phase,
    generation: u64,
    status: String,
    fps: u16,
    fps_frozen: bool,
    manual: bool,
    failures: usize,
    long: LongCapture,
    gif: Vec<Arc<RgbaImage>>,
    times: Vec<Duration>,
    retained: usize,
    recorded_count: usize,
    frame_budget: usize,
    output_dimensions: (u32, u32),
    clock: ActiveClock,
    cached: Option<Arc<Vec<u8>>>,
    operation: Option<Arc<AtomicBool>>,
    encoding_inflight: bool,
    capturing: bool,
}
impl State {
    fn count(&self) -> usize {
        if self.mode == SessionMode::ScrollStitch {
            self.long.count()
        } else {
            self.recorded_count
        }
    }
}
struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    closed: AtomicBool,
    exited: AtomicBool,
    _lease: Arc<Lease>,
}
pub struct RegionSession {
    inner: Arc<Inner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
enum ExportInput {
    Long(LongSnapshot),
    Gif(Vec<TimedFrame>),
}
pub struct ExportWork {
    input: ExportInput,
    generation: u64,
    cancelled: Arc<AtomicBool>,
    _lease: Arc<Lease>,
}
impl ExportWork {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let _permit = EncodingPermit::acquire()?;
        if self.cancelled.load(Ordering::Acquire) {
            return Err("编码已取消".into());
        }
        match &self.input {
            ExportInput::Gif(frames) => gif_recorder::encode_timed_frames(frames, &self.cancelled),
            ExportInput::Long(snapshot) => {
                let image = snapshot.compose(&self.cancelled)?;
                let mut out = BoundedOutput {
                    bytes: vec![],
                    limit: MAX_OUTPUT_BYTES,
                    cancelled: &self.cancelled,
                };
                image::codecs::png::PngEncoder::new(&mut out)
                    .write_image(
                        image.as_raw(),
                        image.width(),
                        image.height(),
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| format!("编码长图失败：{e}"))?;
                Ok(out.bytes)
            }
        }
    }
}
fn capture_loop(
    inner: &Inner,
    width: u32,
    height: u32,
    capture: &mut impl FnMut() -> Result<RgbaImage, String>,
) {
    let mut due = Instant::now();
    loop {
        let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if inner.closed.load(Ordering::Acquire) {
            break;
        }
        let now = Instant::now();
        let manual = state.manual && state.mode == SessionMode::ScrollStitch;
        if !manual && (state.phase != Phase::Running || now < due) {
            let wait = if state.phase == Phase::Running {
                due.saturating_duration_since(now)
                    .min(Duration::from_millis(100))
            } else {
                Duration::from_millis(100)
            };
            drop(
                inner
                    .wake
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|e| e.into_inner()),
            );
            continue;
        }
        state.manual = false;
        let generation = state.generation;
        let mode = state.mode;
        let fps = state.fps;
        state.capturing = true;
        let timestamp = state.clock.elapsed(now);
        let proposal = state.long.propose();
        let dimensions = state.output_dimensions;
        drop(state);
        // Source, matching and resizing run without the session mutex.
        let frame = capture().and_then(|image| {
            if image.dimensions() != (width, height) {
                Err("捕获尺寸变化，已暂停；已有结果保留".into())
            } else {
                Ok(image)
            }
        });
        let dimension_changed = frame.as_ref().err().is_some_and(|e| e.contains("尺寸变化"));
        let mut stitch_plan = None;
        let prepared = frame.map(|image| {
            if mode == SessionMode::ScrollStitch {
                stitch_plan = Some(proposal.plan(Arc::new(image), &inner.closed));
                None
            } else if image.dimensions() == dimensions {
                Some(image)
            } else {
                Some(image::imageops::resize(
                    &image,
                    dimensions.0,
                    dimensions.1,
                    image::imageops::FilterType::Triangle,
                ))
            }
        });
        let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.capturing = false;
        inner.wake.notify_all();
        if inner.closed.load(Ordering::Acquire) {
            break;
        }
        if state.generation == generation
            && (state.phase == Phase::Running || manual && state.phase == Phase::Paused)
        {
            match prepared {
                Err(error) => {
                    state.failures += 1;
                    state.status =
                        format!("采集失败（连续 {} 次）：{error}；可重试", state.failures);
                    if state.count() == 0 || state.failures >= 3 || dimension_changed {
                        state.phase = Phase::Paused;
                        state.clock.pause(Instant::now());
                        state.generation = state.generation.wrapping_add(1);
                    }
                }
                Ok(frame) => {
                    state.failures = 0;
                    if let Some(plan) = stitch_plan {
                        let decision = state.long.commit(plan);
                        state.status = format!(
                            "{} · 已接受 {} 帧 · {}×{} px",
                            decision.message(),
                            state.long.count(),
                            state.long.snapshot().dimensions().0,
                            state.long.snapshot().dimensions().1
                        );
                        if matches!(
                            decision,
                            StitchDecision::Capacity
                                | StitchDecision::DimensionMismatch
                                | StitchDecision::FixedBarsChanged
                        ) {
                            state.phase = Phase::Paused;
                            state.generation = state.generation.wrapping_add(1);
                        }
                    } else if let Some(frame) = frame {
                        let bytes = frame.as_raw().capacity();
                        if bytes > MAX_FRAME_BYTES
                            || state
                                .retained
                                .checked_add(bytes)
                                .is_none_or(|n| n > state.frame_budget)
                            || state.gif.len() >= 300
                        {
                            state.phase = Phase::Stopped;
                            state.clock.pause(Instant::now());
                            state.generation = state.generation.wrapping_add(1);
                            state.status = "已达 GIF 帧数/字节上限；已停止，可保存已有帧".into();
                        } else {
                            state.retained += bytes;
                            state.gif.push(Arc::new(frame));
                            state.recorded_count += 1;
                            state.times.push(timestamp);
                            state.status=format!("录制中 · {}/300 帧 · {:.1} MiB · 活动 {:.2}s · {} FPS（延迟帧跳过，不突发补帧）",state.gif.len(),state.retained as f64/(1024.*1024.),state.clock.elapsed(Instant::now()).as_secs_f64(),fps);
                            if state.gif.len() >= 300 {
                                state.phase = Phase::Stopped;
                                state.clock.pause(Instant::now());
                                state.generation = state.generation.wrapping_add(1);
                                state.status = "达到 300 帧，已停止，可保存 GIF".into();
                            }
                        }
                    }
                }
            }
        }
        let interval = if mode == SessionMode::ScrollStitch {
            Duration::from_millis(320)
        } else {
            Duration::from_nanos(1_000_000_000 / u64::from(fps))
        };
        due = now + interval;
        if due < Instant::now() {
            due = Instant::now() + interval;
        }
    }
}
impl RegionSession {
    pub fn spawn(
        mode: SessionMode,
        width: u32,
        height: u32,
        capture: impl FnMut() -> Result<RgbaImage, String> + Send + 'static,
    ) -> Result<Arc<Self>, String> {
        capture_limits::validate_source(width, height)?;
        let lease = capture_limits::reserve_session()?;
        Self::spawn_with_lease(mode, width, height, capture, lease)
    }
    fn spawn_with_lease(
        mode: SessionMode,
        width: u32,
        height: u32,
        mut capture: impl FnMut() -> Result<RgbaImage, String> + Send + 'static,
        lease: Lease,
    ) -> Result<Arc<Self>, String> {
        let output_dimensions = if mode == SessionMode::GifRecord {
            capture_limits::gif_dimensions(width, height)
        } else {
            (width, height)
        };
        let inner = Arc::new(Inner {
            state: Mutex::new(State {
                mode,
                phase: if mode == SessionMode::ScrollStitch {
                    Phase::Running
                } else {
                    Phase::Ready
                },
                generation: 0,
                status: if mode == SessionMode::ScrollStitch {
                    "正在后台捕获首帧…".into()
                } else {
                    format!(
                        "就绪：GIF 输出 {}×{}，不含光标；开始后帧率锁定",
                        output_dimensions.0, output_dimensions.1
                    )
                },
                fps: 10,
                fps_frozen: false,
                manual: false,
                failures: 0,
                long: LongCapture::default(),
                gif: vec![],
                times: vec![],
                retained: 0,
                recorded_count: 0,
                frame_budget: MAX_RETAINED_BYTES,
                output_dimensions,
                clock: ActiveClock::default(),
                cached: None,
                operation: None,
                encoding_inflight: false,
                capturing: false,
            }),
            wake: Condvar::new(),
            closed: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            _lease: Arc::new(lease),
        });
        let worker_inner = inner.clone();
        let worker = thread::Builder::new()
            .name("dockmapper-region-capture".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    capture_loop(&worker_inner, width, height, &mut capture);
                }));
                if result.is_err() {
                    let mut state = worker_inner.state.lock().unwrap_or_else(|e| e.into_inner());
                    state.capturing = false;
                    state.phase = Phase::Stopped;
                    state.status = "采集线程异常退出；已有结果保留，请保存并重新进入".into();
                }
                worker_inner.exited.store(true, Ordering::Release);
                worker_inner.wake.notify_all();
            })
            .map_err(|e| format!("启动采集线程失败：{e}"))?;
        Ok(Arc::new(Self {
            inner,
            worker: Mutex::new(Some(worker)),
        }))
    }
    pub fn status(&self) -> SessionStatus {
        let state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        SessionStatus {
            phase: state.phase,
            message: state.status.clone(),
            frames: state.count(),
            retained_bytes: if state.mode == SessionMode::ScrollStitch {
                state.long.retained_bytes()
            } else {
                state.retained
            },
            fps: state.fps,
            fps_frozen: state.fps_frozen,
            dimensions: if state.mode == SessionMode::ScrollStitch {
                state.long.snapshot().dimensions()
            } else {
                state.output_dimensions
            },
            worker_exited: self.inner.exited.load(Ordering::Acquire),
            encoding_inflight: state.encoding_inflight,
            capturing: state.capturing,
            has_result: state.cached.is_some(),
        }
    }
    pub fn set_fps(&self, fps: u16) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.fps_frozen
            && matches!(state.phase, Phase::Ready | Phase::Paused)
            && [5, 10, 15].contains(&fps)
        {
            state.fps = fps;
        }
    }
    pub fn toggle(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.encoding_inflight
            || matches!(state.phase, Phase::Closed | Phase::Encoding)
            || self.inner.exited.load(Ordering::Acquire)
        {
            return;
        }
        if state.phase == Phase::Running {
            state.clock.pause(Instant::now());
            state.phase = Phase::Paused;
            state.status = "已暂停，当前采帧失效；可继续或输出已接受内容".into();
        } else if state.mode == SessionMode::ScrollStitch
            || matches!(state.phase, Phase::Ready | Phase::Paused)
        {
            state.cached = None;
            state.phase = Phase::Running;
            state.status = "正在采集…".into();
            state.fps_frozen = true;
            state.clock.start(Instant::now());
        }
        state.manual = false;
        state.generation = state.generation.wrapping_add(1);
        self.inner.wake.notify_all();
    }
    pub fn manual_step(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.mode == SessionMode::ScrollStitch
            && matches!(state.phase, Phase::Running | Phase::Paused)
            && !state.encoding_inflight
        {
            state.manual = true;
            self.inner.wake.notify_all();
        }
    }
    /// Output/dialog/history jobs keep admission until their last buffer owner exits.
    pub fn hold_budget(&self) -> Arc<Lease> {
        self.inner._lease.clone()
    }
    pub fn cached(&self) -> Option<Arc<Vec<u8>>> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cached
            .clone()
    }
    pub fn prepare_export(&self) -> Result<ExportWork, String> {
        let mut state = self.inner.state.lock().map_err(|_| "采集会话状态损坏")?;
        if state.phase == Phase::Closed || state.encoding_inflight {
            return Err("会话已关闭或编码尚未退出".into());
        }
        if state.cached.is_some() {
            return Err("已有编码结果，请直接重试输出".into());
        }
        state.clock.pause(Instant::now());
        state.phase = Phase::Stopped;
        state.manual = false;
        state.generation = state.generation.wrapping_add(1);
        if state.count() == 0 {
            state.status = "尚无可输出帧，请重试采集".into();
            state.phase = Phase::Paused;
            return Err(state.status.clone());
        }
        let input = if state.mode == SessionMode::ScrollStitch {
            ExportInput::Long(state.long.snapshot())
        } else {
            let end = state.clock.accumulated;
            let delays = match timeline_delays(&state.times, end) {
                Ok(delays) => delays,
                Err(e) => {
                    state.status = e.clone();
                    return Err(e);
                }
            };
            ExportInput::Gif(
                state
                    .gif
                    .iter()
                    .cloned()
                    .zip(delays)
                    .map(|(image, delay_cs)| TimedFrame { image, delay_cs })
                    .collect(),
            )
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        state.operation = Some(cancelled.clone());
        state.encoding_inflight = true;
        state.phase = Phase::Encoding;
        state.status = "正在后台编码；可取消编码，已接受内容保留".into();
        self.inner.wake.notify_all();
        Ok(ExportWork {
            input,
            generation: state.generation,
            cancelled,
            _lease: self.inner._lease.clone(),
        })
    }
    pub fn publish_export(
        &self,
        work: &ExportWork,
        result: Result<Vec<u8>, String>,
    ) -> Result<Arc<Vec<u8>>, String> {
        let mut state = self.inner.state.lock().map_err(|_| "采集会话状态损坏")?;
        state.encoding_inflight = false;
        if state.phase == Phase::Closed
            || state.generation != work.generation
            || work.cancelled.load(Ordering::Acquire)
        {
            if state.phase != Phase::Closed {
                state.status = "编码已退出，已有内容保留，可重试".into();
            }
            return Err("编码结果已取消或过期".into());
        }
        state.operation = None;
        match result {
            Ok(bytes) => {
                let bytes = Arc::new(bytes);
                state.cached = Some(bytes.clone());
                state.phase = Phase::ReadyToSave;
                state.status = "编码完成；取消保存会保留结果".into();
                if state.mode == SessionMode::GifRecord {
                    state.gif.clear();
                    state.times.clear();
                    state.retained = 0;
                }
                Ok(bytes)
            }
            Err(e) => {
                state.phase = Phase::Stopped;
                state.status = format!("{e}；已有内容保留，可重试编码");
                Err(e)
            }
        }
    }
    pub fn encoding_failed(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cancel) = state.operation.take() {
            cancel.store(true, Ordering::Release);
        }
        state.encoding_inflight = false;
        state.generation = state.generation.wrapping_add(1);
        if state.phase != Phase::Closed {
            state.phase = Phase::Stopped;
            state.status = "编码任务异常；已有内容保留，可重试".into();
        }
    }
    pub fn cancel_encoding(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cancel) = state.operation.take() {
            cancel.store(true, Ordering::Release);
            state.generation = state.generation.wrapping_add(1);
            state.phase = Phase::Stopped;
            state.status = "正在取消编码，等待当前量化/压缩调用退出；原始内容保留".into();
        }
    }
    pub fn is_open(&self) -> bool {
        !self.inner.closed.load(Ordering::Acquire)
    }
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::Release);
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.phase = Phase::Closed;
        state.generation = state.generation.wrapping_add(1);
        state.manual = false;
        if let Some(cancel) = state.operation.take() {
            cancel.store(true, Ordering::Release);
        }
        state.gif.clear();
        state.times.clear();
        state.long = LongCapture::default();
        state.cached = None;
        self.inner.wake.notify_all();
    }
    pub fn wait_for_worker(&self) {
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = worker.join();
        }
    }
}
impl Drop for RegionSession {
    fn drop(&mut self) {
        self.close();
    }
}
/// Round cumulative endpoints, exclude pauses, retain a minimum 20ms final frame.
pub fn timeline_delays(times: &[Duration], end: Duration) -> Result<Vec<u16>, String> {
    if times.is_empty() {
        return Ok(vec![]);
    }
    if times.windows(2).any(|pair| pair[0] > pair[1]) {
        return Err("GIF 时间线不单调".into());
    }
    let end = end.max(times.last().copied().unwrap() + Duration::from_millis(20));
    let mut previous_cs = 0_u128;
    times
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let endpoint = times.get(i + 1).copied().unwrap_or(end);
            let endpoint_cs = (endpoint.as_millis() + 5) / 10;
            let delay = endpoint_cs.saturating_sub(previous_cs).max(2);
            let delay = u16::try_from(delay).map_err(|_| {
                "单帧持续时间超过 GIF 的 655.35 秒上限；无法准确表示，未截断时间线".to_string()
            })?;
            previous_cs += u128::from(delay);
            Ok(delay)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn lease() -> Lease {
        capture_limits::ByteBudget::new(1).acquire(1).unwrap()
    }
    #[test]
    fn clock_excludes_pause_and_delays_preserve_measured_timeline() {
        let now = Instant::now();
        let mut clock = ActiveClock::default();
        clock.start(now);
        clock.pause(now + Duration::from_millis(105));
        clock.start(now + Duration::from_secs(4));
        assert_eq!(
            clock.elapsed(now + Duration::from_millis(4205)),
            Duration::from_millis(310)
        );
        let delays = timeline_delays(
            &[
                Duration::ZERO,
                Duration::from_millis(105),
                Duration::from_millis(230),
            ],
            Duration::from_millis(310),
        )
        .unwrap();
        assert_eq!(delays, [11, 12, 8]);
        assert_eq!(delays.iter().map(|d| u32::from(*d)).sum::<u32>(), 31);
    }
    #[test]
    fn late_capture_after_pause_or_export_is_not_committed_and_worker_is_joined() {
        let (started, wait) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let session = RegionSession::spawn_with_lease(
            SessionMode::ScrollStitch,
            48,
            120,
            move || {
                started.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(3)).unwrap();
                Ok(RgbaImage::new(48, 120))
            },
            lease(),
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(3)).unwrap();
        session.toggle();
        assert!(session.prepare_export().is_err());
        release.send(()).unwrap();
        session.close();
        session.wait_for_worker();
        assert_eq!(session.status().frames, 0);
        assert!(session.status().worker_exited);
    }
    #[test]
    fn first_failure_is_visible_and_manual_retry_is_serial() {
        let (tx, rx) = mpsc::channel();
        let mut calls = 0;
        let session = RegionSession::spawn_with_lease(
            SessionMode::ScrollStitch,
            48,
            120,
            move || {
                calls += 1;
                tx.send(calls).unwrap();
                if calls == 1 {
                    Err("fake source unavailable".into())
                } else {
                    Ok(RgbaImage::new(48, 120))
                }
            },
            lease(),
        )
        .unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.status().phase != Phase::Paused {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(session.status().message.contains("fake source unavailable"));
        session.manual_step();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        while session.status().frames != 1 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(session.status().phase, Phase::Paused);
        session.close();
        session.wait_for_worker();
    }
    #[test]
    fn gif_fps_freezes_and_cancelled_encoding_preserves_raw_frames() {
        let session = RegionSession::spawn_with_lease(
            SessionMode::GifRecord,
            8,
            8,
            || Ok(RgbaImage::new(8, 8)),
            lease(),
        )
        .unwrap();
        session.set_fps(15);
        session.toggle();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.status().frames == 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        session.toggle();
        session.set_fps(5);
        assert_eq!(session.status().fps, 15);
        let work = session.prepare_export().unwrap();
        session.cancel_encoding();
        assert!(session.publish_export(&work, work.encode()).is_err());
        assert!(session.status().frames > 0);
        assert!(!session.status().encoding_inflight);
        session.close();
        session.wait_for_worker();
    }
    #[test]
    fn tiny_frame_budget_rejects_without_increasing_counts_and_releases_reservation() {
        let budget = capture_limits::ByteBudget::new(10);
        let lease = budget.acquire(10).unwrap();
        let session = RegionSession::spawn_with_lease(
            SessionMode::GifRecord,
            8,
            8,
            || Ok(RgbaImage::new(8, 8)),
            lease,
        )
        .unwrap();
        session.inner.state.lock().unwrap().frame_budget = 16;
        session.toggle();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.status().phase != Phase::Stopped {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(session.status().frames, 0);
        assert_eq!(session.status().retained_bytes, 0);
        let output_owner = session.hold_budget();
        session.close();
        session.wait_for_worker();
        drop(session);
        assert!(budget.acquire(10).is_err());
        drop(output_owner);
        assert!(budget.acquire(10).is_ok());
    }
    #[test]
    fn stop_freezes_snapshot_while_source_is_in_flight_and_cached_result_releases_raw_frames() {
        let (started, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let mut calls = 0;
        let session = RegionSession::spawn_with_lease(
            SessionMode::GifRecord,
            8,
            8,
            move || {
                calls += 1;
                if calls == 2 {
                    started.send(()).unwrap();
                    gate.recv_timeout(Duration::from_secs(3)).unwrap();
                }
                Ok(RgbaImage::new(8, 8))
            },
            lease(),
        )
        .unwrap();
        session.set_fps(15);
        session.toggle();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let work = session.prepare_export().unwrap();
        let ExportInput::Gif(frames) = &work.input else {
            panic!("expected GIF")
        };
        assert_eq!(frames.len(), 1);
        // Encoding itself is verified in gif_recorder; inject a completed byte result here.
        let bytes = session.publish_export(&work, Ok(vec![1, 2, 3])).unwrap();
        assert_eq!(session.status().frames, 1);
        assert_eq!(session.status().retained_bytes, 0);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while session.status().capturing {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(session.status().frames, 1);
        assert_eq!(session.status().retained_bytes, 0);
        assert!(Arc::ptr_eq(&bytes, &session.cached().unwrap()));
        session.close();
        session.wait_for_worker();
        assert_eq!(&**bytes, &[1, 2, 3]);
        assert!(!session.is_open());
        assert!(session.cached().is_none());
    }
    #[test]
    fn three_consecutive_failures_pause_and_preserve_first_frame() {
        let mut calls = 0;
        let session = RegionSession::spawn_with_lease(
            SessionMode::ScrollStitch,
            48,
            120,
            move || {
                calls += 1;
                if calls == 1 {
                    Ok(RgbaImage::new(48, 120))
                } else {
                    Err("source lost".into())
                }
            },
            lease(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while session.status().phase != Phase::Paused {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(session.status().frames, 1);
        assert!(session.status().message.contains("连续 3 次"));
        let work = session.prepare_export().unwrap();
        assert!(matches!(work.input, ExportInput::Long(_)));
        session.cancel_encoding();
        session.close();
        session.wait_for_worker();
    }
    #[test]
    fn timeline_rejects_unrepresentable_durations_and_non_monotonic_timestamps() {
        assert!(timeline_delays(&[Duration::ZERO], Duration::from_secs(700)).is_err());
        assert!(timeline_delays(
            &[Duration::from_millis(100), Duration::ZERO],
            Duration::from_millis(200)
        )
        .is_err());
    }
}
