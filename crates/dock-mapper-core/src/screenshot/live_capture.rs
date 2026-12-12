//! Read-only, bounded desktop-region experiment. No window-follow or input forwarding.
use super::capture_limits::{self, Lease, MIB};
use image::RgbaImage;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl SourceRegion {
    pub fn validate(self) -> Result<(), String> {
        capture_limits::validate_source(self.width, self.height)?;
        if capture_limits::rgba_bytes(self.width, self.height)? > 8 * MIB {
            return Err("实时区域 RGBA 上限为 8 MiB，请缩小选区".into());
        }
        let (w, h) = self.output_dimensions();
        if w < 64 || h < 64 {
            return Err("实时区域缩小后两边须至少64px；当前区域过小或过窄，请重新框选".into());
        }
        Ok(())
    }
    pub fn intersects(self, x: i32, y: i32, width: i32, height: i32) -> bool {
        i64::from(self.x) < i64::from(x) + i64::from(width)
            && i64::from(self.y) < i64::from(y) + i64::from(height)
            && i64::from(x) < i64::from(self.x) + i64::from(self.width)
            && i64::from(y) < i64::from(self.y) + i64::from(self.height)
    }
    pub fn contained(self, area: (i32, i32, i32, i32)) -> bool {
        i64::from(self.x) >= i64::from(area.0)
            && i64::from(self.y) >= i64::from(area.1)
            && i64::from(self.x) + i64::from(self.width) <= i64::from(area.2)
            && i64::from(self.y) + i64::from(self.height) <= i64::from(area.3)
    }
    pub fn output_dimensions(self) -> (u32, u32) {
        let ratio = 1_f64
            .min(720. / self.width as f64)
            .min(720. / self.height as f64);
        (
            (self.width as f64 * ratio).round().max(1.) as u32,
            (self.height as f64 * ratio).round().max(1.) as u32,
        )
    }
}
#[derive(Clone, Debug)]
pub struct LiveStatus {
    pub session_id: u64,
    pub running: bool,
    pub visible: bool,
    pub status: String,
    pub accepted: u64,
    pub replaced: u64,
    pub exited: bool,
    pub capturing: bool,
}
pub struct LiveFrame {
    pub session_id: u64,
    pub generation: u64,
    pub image: RgbaImage,
}
struct State {
    paused: bool,
    visible: bool,
    closed: bool,
    generation: u64,
    status: String,
    latest: Option<LiveFrame>,
    accepted: u64,
    replaced: u64,
    capturing: bool,
}
struct Inner {
    id: u64,
    state: Mutex<State>,
    wake: Condvar,
    exited: AtomicBool,
    _lease: Lease,
    _permit: Option<SinglePermit>,
}
pub struct LiveSession {
    source: SourceRegion,
    inner: Arc<Inner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
struct SinglePermit;
impl Drop for SinglePermit {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}
impl LiveSession {
    pub fn has_active_session() -> bool {
        ACTIVE.load(Ordering::Acquire)
    }
    pub fn spawn(
        source: SourceRegion,
        capture: impl FnMut() -> Result<RgbaImage, String> + Send + 'static,
    ) -> Result<Arc<Self>, String> {
        source.validate()?;
        ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "仅允许一个实时贴图；请关闭或转静态后重试")?;
        let permit = SinglePermit;
        let lease = capture_limits::reserve_live()?;
        Self::with_lease(source, capture, lease, Some(permit))
    }
    fn with_lease(
        source: SourceRegion,
        mut capture: impl FnMut() -> Result<RgbaImage, String> + Send + 'static,
        lease: Lease,
        permit: Option<SinglePermit>,
    ) -> Result<Arc<Self>, String> {
        let inner = Arc::new(Inner {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            state: Mutex::new(State {
                paused: true,
                visible: true,
                closed: false,
                generation: 0,
                status: "已准备（暂停）；只读 GDI 桌面区域，右键或管理页启动".into(),
                latest: None,
                accepted: 0,
                replaced: 0,
                capturing: false,
            }),
            wake: Condvar::new(),
            exited: AtomicBool::new(false),
            _lease: lease,
            _permit: permit,
        });
        let worker_inner = inner.clone();
        let worker = thread::Builder::new()
            .name("dockmapper-live-region".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_worker(&worker_inner, source, &mut capture)
                }));
                if result.is_err() {
                    let mut s = worker_inner.state.lock().unwrap_or_else(|e| e.into_inner());
                    s.paused = true;
                    s.capturing = false;
                    s.status = "实时采集线程异常退出；最后一帧已过期，请转静态或关闭".into();
                    s.latest = None;
                }
                worker_inner.exited.store(true, Ordering::Release);
                worker_inner.wake.notify_all();
            })
            .map_err(|e| format!("启动实时采集失败：{e}"))?;
        Ok(Arc::new(Self {
            source,
            inner,
            worker: Mutex::new(Some(worker)),
        }))
    }
    pub fn source(&self) -> SourceRegion {
        self.source
    }
    pub fn status(&self) -> LiveStatus {
        let s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        LiveStatus {
            session_id: self.inner.id,
            running: !s.paused
                && s.visible
                && !s.closed
                && !self.inner.exited.load(Ordering::Acquire),
            visible: s.visible,
            status: s.status.clone(),
            accepted: s.accepted,
            replaced: s.replaced,
            exited: self.inner.exited.load(Ordering::Acquire),
            capturing: s.capturing,
        }
    }
    pub fn pause(&self, reason: impl Into<String>) {
        let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed || self.inner.exited.load(Ordering::Acquire) {
            return;
        }
        s.paused = true;
        s.generation = s.generation.wrapping_add(1);
        s.latest = None;
        s.status = reason.into();
        self.inner.wake.notify_all();
    }
    pub fn resume(&self) -> Result<(), String> {
        let mut s = self.inner.state.lock().map_err(|_| "实时会话状态损坏")?;
        if s.closed || self.inner.exited.load(Ordering::Acquire) {
            return Err("实时源已关闭，请重新创建".into());
        }
        if !s.visible {
            return Err("贴图隐藏中，未开始采集".into());
        }
        s.paused = false;
        s.generation = s.generation.wrapping_add(1);
        s.status = "实时桌面区域 · 最高 4 FPS · 不含光标/音频 · 8位 SDR 输出（HDR未验证）".into();
        self.inner.wake.notify_all();
        Ok(())
    }
    pub fn set_visible(&self, visible: bool) {
        let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed || self.inner.exited.load(Ordering::Acquire) {
            return;
        }
        if s.visible != visible {
            s.visible = visible;
            s.generation = s.generation.wrapping_add(1);
            s.latest = None;
            if !visible {
                s.paused = true;
                s.status = "贴图已隐藏，采集暂停；显示后需手动启动".into();
            } else {
                s.status = "贴图已显示（暂停）；检查源区域后手动启动".into();
            }
            self.inner.wake.notify_all();
        }
    }
    pub fn take_latest(&self) -> Option<LiveFrame> {
        let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed || s.paused || !s.visible {
            return None;
        }
        s.latest
            .take()
            .filter(|frame| frame.session_id == self.inner.id && frame.generation == s.generation)
    }
    pub fn invalidate(&self, reason: impl Into<String>) {
        let mut s = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        s.closed = true;
        s.paused = true;
        s.generation = s.generation.wrapping_add(1);
        s.latest = None;
        s.status = reason.into();
        self.inner.wake.notify_all();
    }
    pub fn close(&self) {
        self.invalidate("实时采集已关闭");
    }
    pub fn wait_for_worker(&self) {
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = worker.join();
        }
    }
}
impl Drop for LiveSession {
    fn drop(&mut self) {
        self.close();
    }
}
fn run_worker(
    inner: &Inner,
    source: SourceRegion,
    capture: &mut impl FnMut() -> Result<RgbaImage, String>,
) {
    let mut due = Instant::now();
    loop {
        let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed {
            break;
        }
        if s.paused || !s.visible || Instant::now() < due {
            let wait = if s.paused || !s.visible {
                Duration::from_millis(250)
            } else {
                due.saturating_duration_since(Instant::now())
            };
            drop(
                inner
                    .wake
                    .wait_timeout(s, wait)
                    .unwrap_or_else(|e| e.into_inner()),
            );
            continue;
        }
        let generation = s.generation;
        s.capturing = true;
        drop(s);
        let started = Instant::now();
        let result = capture().and_then(|image| {
            if image.dimensions() != (source.width, source.height) {
                return Err("源尺寸发生变化，请重新选择区域".into());
            }
            let (w, h) = source.output_dimensions();
            Ok(if image.dimensions() == (w, h) {
                image
            } else {
                image::imageops::resize(&image, w, h, image::imageops::FilterType::Triangle)
            })
        });
        let mut s = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        s.capturing = false;
        if s.closed {
            break;
        }
        if s.generation == generation && !s.paused && s.visible {
            match result {
                Ok(image) => {
                    if s.latest.is_some() {
                        s.replaced += 1;
                    }
                    s.accepted += 1;
                    s.latest = Some(LiveFrame {
                        session_id: inner.id,
                        generation,
                        image,
                    });
                }
                Err(e) => {
                    s.paused = true;
                    s.generation = s.generation.wrapping_add(1);
                    s.latest = None;
                    s.status = format!("采集失败，已暂停：{e}；最后显示帧已过期，可重试/转静态");
                }
            }
        }
        due = (started + Duration::from_millis(250)).max(Instant::now());
        inner.wake.notify_all();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn source() -> SourceRegion {
        SourceRegion {
            x: -800,
            y: 100,
            width: 8,
            height: 8,
        }
    }
    fn lease() -> Lease {
        capture_limits::ByteBudget::new(1).acquire(1).unwrap()
    }
    fn wait(session: &LiveSession, predicate: impl Fn(&LiveStatus) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !predicate(&session.status()) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }
    #[test]
    fn source_geometry_and_sizes_are_checked_in_physical_coordinates() {
        let s = source();
        assert!(s.intersects(-804, 100, 6, 8));
        assert!(!s.intersects(-792, 100, 8, 8));
        assert!(s.contained((-1920, 0, 0, 1080)));
        assert!(!s.contained((0, 0, 1920, 1080)));
        assert!(SourceRegion {
            width: 3000,
            height: 3000,
            ..s
        }
        .validate()
        .is_err());
        assert_eq!(
            SourceRegion {
                width: 1440,
                height: 900,
                ..s
            }
            .output_dimensions(),
            (720, 450)
        );
    }
    #[test]
    fn pause_hide_and_close_drop_late_frames_and_join_releases_budget() {
        let (started, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let budget = capture_limits::ByteBudget::new(1);
        let session = LiveSession::with_lease(
            source(),
            move || {
                started.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(3)).unwrap();
                Ok(RgbaImage::new(8, 8))
            },
            budget.acquire(1).unwrap(),
            None,
        )
        .unwrap();
        session.resume().unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        session.set_visible(false);
        release.send(()).unwrap();
        wait(&session, |s| !s.capturing);
        assert!(session.take_latest().is_none());
        assert_eq!(session.status().accepted, 0);
        assert!(session.resume().is_err());
        session.close();
        session.wait_for_worker();
        assert!(session.status().exited);
        drop(session);
        assert!(budget.acquire(1).is_ok());
    }
    #[test]
    fn latest_slot_replaces_frames_and_failure_pauses_without_faking_freshness() {
        let mut count = 0;
        let (release_failure, failure_gate) = mpsc::channel();
        let session = LiveSession::with_lease(
            source(),
            move || {
                count += 1;
                if count == 4 {
                    failure_gate.recv_timeout(Duration::from_secs(3)).unwrap();
                    Err("device lost".into())
                } else {
                    Ok(RgbaImage::from_pixel(8, 8, image::Rgba([count, 0, 0, 255])))
                }
            },
            lease(),
            None,
        )
        .unwrap();
        session.resume().unwrap();
        wait(&session, |s| s.accepted >= 3);
        let frame = session.take_latest().unwrap();
        assert_eq!(frame.image.get_pixel(0, 0)[0], 3);
        assert!(session.status().replaced >= 2);
        release_failure.send(()).unwrap();
        wait(&session, |s| !s.running);
        assert!(session.status().status.contains("device lost"));
        assert!(session.take_latest().is_none());
        session.close();
        session.wait_for_worker();
    }
    #[test]
    fn manual_pause_invalidates_in_flight_and_resuming_keeps_same_source() {
        let (tx, rx) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let session = LiveSession::with_lease(
            source(),
            move || {
                tx.send(()).unwrap();
                gate.recv_timeout(Duration::from_secs(3)).unwrap();
                Ok(RgbaImage::new(8, 8))
            },
            lease(),
            None,
        )
        .unwrap();
        let id = session.status().session_id;
        session.resume().unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        session.pause("位置变化，暂停");
        release.send(()).unwrap();
        wait(&session, |s| !s.capturing);
        assert_eq!(session.status().accepted, 0);
        assert!(session.take_latest().is_none());
        assert_eq!(session.status().session_id, id);
        session.resume().unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(session.source(), source());
        session.invalidate("source topology changed");
        assert!(session.resume().is_err());
        assert!(session.status().status.contains("topology changed"));
        release.send(()).unwrap();
        session.wait_for_worker();
        assert!(session.take_latest().is_none());
        assert!(session.status().exited);
    }
    #[test]
    fn public_admission_keeps_initial_pause_single_session_and_releases_on_last_owner() {
        use std::sync::atomic::AtomicUsize;
        let source = SourceRegion {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let session = LiveSession::spawn(source, move || {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(RgbaImage::new(64, 64))
        })
        .unwrap();
        assert!(LiveSession::has_active_session());
        assert!(LiveSession::spawn(source, || Ok(RgbaImage::new(64, 64))).is_err());
        session.close();
        session.wait_for_worker();
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        drop(session);
        assert!(!LiveSession::has_active_session());
        let again = LiveSession::spawn(source, || Ok(RgbaImage::new(64, 64))).unwrap();
        again.close();
        again.wait_for_worker();
        drop(again);
    }
}
