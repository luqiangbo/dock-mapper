use crate::events::{DomainEvent, EventBus};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::System;

const HISTORY_CAPACITY: usize = 300;
const MINUTE_ARCHIVE_CAPACITY: usize = 1440;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SysStatusPayload {
    pub upload_speed: f64,
    pub download_speed: f64,
    pub memory_usage: f32,
    pub network_available: bool,
    pub cpu_usage: Option<f32>,
    pub gpu_usage: Option<f32>,
    pub gpu_vram_used_mb: Option<u64>,
    pub gpu_vram_total_mb: Option<u64>,
    pub gpu_vram_percent: Option<f32>,
}

#[derive(Clone)]
struct MonitorSettings {
    interval_secs: u8,
    network_interface: Option<String>,
    shutdown: bool,
    revision: u64,
}

pub struct SysMonitorControl {
    settings: Arc<(Mutex<MonitorSettings>, Condvar)>,
    active_consumers: Arc<AtomicUsize>,
    latest: Arc<Mutex<Option<SysStatusPayload>>>,
    history: Arc<Mutex<VecDeque<SysStatusPayload>>>,
    minute_archive: Arc<Mutex<VecDeque<(u64, SysStatusPayload)>>>,
    archive_path: Option<PathBuf>,
    pub metrics: crate::sampling_metrics::SamplingMetrics,
}

fn load_minute_archive(path: &Path, now_minute: u64) -> VecDeque<(u64, SysStatusPayload)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return VecDeque::with_capacity(MINUTE_ARCHIVE_CAPACITY);
    };
    let Ok(entries) = serde_json::from_str::<Vec<(u64, SysStatusPayload)>>(&raw) else {
        return VecDeque::with_capacity(MINUTE_ARCHIVE_CAPACITY);
    };
    let min_keep = now_minute.saturating_sub(MINUTE_ARCHIVE_CAPACITY as u64);
    let mut deque: VecDeque<_> = entries
        .into_iter()
        .filter(|(m, _)| *m >= min_keep)
        .collect();
    while deque.len() > MINUTE_ARCHIVE_CAPACITY {
        deque.pop_front();
    }
    deque
}

fn save_minute_archive(path: &Path, entries: &VecDeque<(u64, SysStatusPayload)>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let slice: Vec<_> = entries.iter().cloned().collect();
    if let Ok(json) = serde_json::to_string(&slice) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

impl SysMonitorControl {
    pub fn new(interval_secs: u8, network_interface: Option<String>) -> Self {
        Self::with_archive_path(interval_secs, network_interface, None)
    }

    pub fn with_archive_path(
        interval_secs: u8,
        network_interface: Option<String>,
        archive_path: Option<PathBuf>,
    ) -> Self {
        let settings = Arc::new((
            Mutex::new(MonitorSettings {
                interval_secs: interval_secs.clamp(1, 5),
                network_interface,
                shutdown: false,
                revision: 0,
            }),
            Condvar::new(),
        ));
        let now_min = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() / 60)
            .unwrap_or(0);
        let loaded = archive_path
            .as_deref()
            .map(|p| load_minute_archive(p, now_min))
            .unwrap_or_else(|| VecDeque::with_capacity(MINUTE_ARCHIVE_CAPACITY));
        Self {
            settings,
            active_consumers: Arc::new(AtomicUsize::new(1)),
            latest: Arc::new(Mutex::new(None)),
            history: Arc::new(Mutex::new(VecDeque::with_capacity(HISTORY_CAPACITY))),
            minute_archive: Arc::new(Mutex::new(loaded)),
            archive_path,
            metrics: crate::sampling_metrics::SamplingMetrics::default(),
        }
    }

    pub fn set_interval(&self, interval_secs: u8) {
        self.update(|settings| settings.interval_secs = interval_secs.clamp(1, 5));
    }

    pub fn set_network_interface(&self, iface: Option<String>) {
        self.update(|settings| settings.network_interface = iface);
    }

    pub fn set_active_consumers(&self, count: usize) {
        self.active_consumers.store(count, Ordering::Relaxed);
        if count > 0 {
            self.wake();
        }
    }

    pub fn latest(&self) -> Option<SysStatusPayload> {
        self.latest.lock().ok().and_then(|g| g.clone())
    }

    pub fn history_snapshot(&self) -> Vec<SysStatusPayload> {
        self.history
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn archive_snapshot(&self, max_minutes: usize) -> Vec<SysStatusPayload> {
        let Ok(guard) = self.minute_archive.lock() else {
            return Vec::new();
        };
        let keep = max_minutes.min(guard.len());
        guard
            .iter()
            .skip(guard.len().saturating_sub(keep))
            .map(|(_, payload)| payload.clone())
            .collect()
    }

    fn update(&self, update: impl FnOnce(&mut MonitorSettings)) {
        let (settings, wake) = &*self.settings;
        let mut settings = settings.lock().unwrap_or_else(|e| e.into_inner());
        update(&mut settings);
        settings.revision += 1;
        wake.notify_all();
    }

    pub fn wake(&self) {
        self.update(|_| {});
    }

    pub fn is_shutdown(&self) -> bool {
        self.settings
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .shutdown
    }

    pub fn shutdown(&self) {
        if let (Some(path), Ok(arch)) = (self.archive_path.as_deref(), self.minute_archive.lock()) {
            save_minute_archive(path, &arch);
        }
        self.update(|settings| settings.shutdown = true);
    }

    pub fn start(&self, events: EventBus) -> Result<(), String> {
        let mut sys = System::new().map_err(|error| format!("初始化系统采集失败：{error}"))?;
        tracing::info!(target: "dock_mapper::monitor", "system sampling started");
        let settings = self.settings.clone();
        let active_consumers = self.active_consumers.clone();
        let latest = self.latest.clone();
        let history = self.history.clone();
        let minute_archive = self.minute_archive.clone();
        let archive_path = self.archive_path.clone();
        let metrics = self.metrics.clone();

        std::thread::Builder::new()
            .name("dockmapper-sampling".into())
            .spawn(move || {
                let mut cpu_baseline = false;
                let mut networks = crate::network_monitor::NetworkMonitor::default();
                let mut hardware = crate::hardware_telemetry::HardwareSampler::default();
                let mut hw_sample = crate::hardware_telemetry::HardwareSample::default();
                let mut last_resources: Option<Instant> = None;
                let mut memory_usage = 0.0;
                let mut cpu_usage = None;
                let mut last_network_error = None;

                loop {
                    let current = settings.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if current.shutdown {
                        break;
                    }
                    let sample_started = Instant::now();
                    let active = active_consumers.load(Ordering::Relaxed) > 0;
                    networks.set_preferred_interface(current.network_interface.clone());

                    let now = Instant::now();
                    let (upload_speed, download_speed, network_available) =
                        match networks.sample(now) {
                            Ok(value) => {
                                last_network_error = None;
                                value
                            }
                            Err(error) => {
                                if last_network_error.as_ref() != Some(&error) {
                                    tracing::warn!(
                                        target: "dock_mapper::monitor",
                                        %error,
                                        "网络采样不可用"
                                    );
                                }
                                last_network_error = Some(error);
                                (0.0, 0.0, false)
                            }
                        };

                    if last_resources.is_none_or(|at| {
                        now.duration_since(at) >= Duration::from_secs(current.interval_secs.into())
                    }) {
                        sys.refresh_memory();
                        sys.refresh_cpu_usage();
                        let total = sys.total_memory() as f32;
                        memory_usage = if total > 0.0 {
                            sys.used_memory() as f32 / total * 100.0
                        } else {
                            0.0
                        };
                        cpu_usage = cpu_baseline.then(|| sys.global_cpu_usage());
                        cpu_baseline = true;
                        if active {
                            hw_sample = hardware.sample();
                        } else {
                            hw_sample = crate::hardware_telemetry::HardwareSample::default();
                        }
                        last_resources = Some(now);
                    }

                    let payload = SysStatusPayload {
                        upload_speed,
                        download_speed,
                        network_available,
                        memory_usage,
                        cpu_usage,
                        gpu_usage: hw_sample.gpu_usage,
                        gpu_vram_used_mb: hw_sample.gpu_vram_used_mb,
                        gpu_vram_total_mb: hw_sample.gpu_vram_total_mb,
                        gpu_vram_percent: hw_sample.gpu_vram_percent,
                    };

                    if let Ok(mut guard) = latest.lock() {
                        *guard = Some(payload.clone());
                    }
                    if let Ok(mut hist) = history.lock() {
                        if hist.len() >= HISTORY_CAPACITY {
                            hist.pop_front();
                        }
                        hist.push_back(payload.clone());
                    }
                    let minute_bucket = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs() / 60)
                        .unwrap_or(0);
                    if let Ok(mut arch) = minute_archive.lock() {
                        if let Some((last_min, last_p)) = arch.back_mut() {
                            if *last_min == minute_bucket {
                                last_p.upload_speed = last_p.upload_speed.max(payload.upload_speed);
                                last_p.download_speed =
                                    last_p.download_speed.max(payload.download_speed);
                                last_p.memory_usage = last_p.memory_usage.max(payload.memory_usage);
                                last_p.cpu_usage = match (last_p.cpu_usage, payload.cpu_usage) {
                                    (Some(a), Some(b)) => Some(a.max(b)),
                                    (a, b) => a.or(b),
                                };
                                last_p.network_available |= payload.network_available;
                            } else {
                                if arch.len() >= MINUTE_ARCHIVE_CAPACITY {
                                    arch.pop_front();
                                }
                                arch.push_back((minute_bucket, payload.clone()));
                                if let Some(path) = archive_path.as_deref() {
                                    save_minute_archive(path, &arch);
                                }
                            }
                        } else {
                            arch.push_back((minute_bucket, payload.clone()));
                            if let Some(path) = archive_path.as_deref() {
                                save_minute_archive(path, &arch);
                            }
                        }
                    }

                    events.publish(DomainEvent::SysStatusUpdated(payload));
                    metrics.record(sample_started.elapsed());

                    let interval = if active {
                        Duration::from_secs(u64::from(current.interval_secs.max(1)))
                    } else {
                        Duration::from_secs(10)
                    };
                    let (lock, wake) = &*settings;
                    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    drop(wake.wait_timeout_while(guard, interval, |value| {
                        !value.shutdown && value.revision == current.revision
                    }));
                }
                tracing::info!(target: "dock_mapper::monitor", "system monitor stopped");
            })
            .map_err(|error| format!("创建系统采样线程失败：{error}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_wakes_sleeping_monitor_immediately() {
        let control = SysMonitorControl::new(1, None);
        let settings = control.settings.clone();
        let (ready, waiting) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let (lock, wake) = &*settings;
            let guard = lock.lock().unwrap();
            ready.send(()).unwrap();
            let (guard, timeout) = wake
                .wait_timeout_while(guard, Duration::from_secs(10), |value| !value.shutdown)
                .unwrap();
            assert!(!timeout.timed_out());
            assert!(guard.shutdown);
        });
        waiting.recv_timeout(Duration::from_secs(1)).unwrap();
        control.shutdown();
        worker.join().unwrap();
    }

    #[test]
    fn minute_archive_persists_and_prunes_entries_older_than_24h() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("dockmapper-arch-{nanos}.json"));
        let now_min = 20_000u64;
        let mut seed = VecDeque::new();
        seed.push_back((
            now_min - 2000,
            SysStatusPayload {
                memory_usage: 10.0,
                ..Default::default()
            },
        ));
        seed.push_back((
            now_min - 5,
            SysStatusPayload {
                memory_usage: 55.0,
                network_available: true,
                ..Default::default()
            },
        ));
        save_minute_archive(&path, &seed);
        let loaded = load_minute_archive(&path, now_min);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].0, now_min - 5);
        assert_eq!(loaded[0].1.memory_usage, 55.0);
        let _ = std::fs::remove_file(path);
    }
}
