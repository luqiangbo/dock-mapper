use crate::events::{AppEvent, EventBus, TelemetryPoint};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use sysinfo::System;

#[derive(Clone)]
struct MonitorSettings {
    interval_secs: u8,
    shutdown: bool,
    revision: u64,
}

pub struct SysMonitorControl {
    settings: Arc<(Mutex<MonitorSettings>, Condvar)>,
    pub metrics: crate::sampling_metrics::SamplingMetrics,
}

impl SysMonitorControl {
    pub fn new(interval_secs: u8) -> Self {
        let settings = Arc::new((
            Mutex::new(MonitorSettings {
                interval_secs: interval_secs.clamp(1, 5),
                shutdown: false,
                revision: 0,
            }),
            Condvar::new(),
        ));
        Self {
            settings,
            metrics: crate::sampling_metrics::SamplingMetrics::default(),
        }
    }

    pub fn set_interval(&self, interval_secs: u8) {
        self.update(|settings| settings.interval_secs = interval_secs.clamp(1, 5));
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
        self.update(|settings| settings.shutdown = true);
    }
}

pub fn start_sys_monitor(
    events: EventBus,
    control: &SysMonitorControl,
) -> Result<std::thread::JoinHandle<()>, String> {
    let mut sys = System::new().map_err(|e| format!("初始化系统采集失败：{e}"))?;
    let settings = control.settings.clone();
    let metrics = control.metrics.clone();
    std::thread::Builder::new()
        .name("dockmapper-sampling".into())
        .spawn(move || {
            let mut networks = crate::network_monitor::NetworkMonitor::default();
            let mut hardware = crate::hardware_telemetry::HardwareSampler::default();
            let mut cpu_baseline = false;
            let mut last_sample_at: Option<Instant> = None;
            let mut session_upload_bytes: u64 = 0;
            let mut session_download_bytes: u64 = 0;
            loop {
                let current = settings.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if current.shutdown {
                    break;
                }
                let started = Instant::now();
                let dt_secs = last_sample_at
                    .map(|prev| started.saturating_duration_since(prev).as_secs_f64().clamp(0.0, 10.0))
                    .unwrap_or(0.0);
                last_sample_at = Some(started);
                let (upload, download, _) = match networks.sample(started) {
                    Ok(sample) => sample,
                    Err(error) => {
                        events.report("network-monitor", error);
                        (0.0, 0.0, false)
                    }
                };
                if let Some(diag) = networks.take_diagnostic_log() {
                    events.info("network-monitor", diag);
                }
                if dt_secs > 0.0 {
                    session_upload_bytes = session_upload_bytes
                        .saturating_add((upload.max(0.0) * dt_secs).round() as u64);
                    session_download_bytes = session_download_bytes
                        .saturating_add((download.max(0.0) * dt_secs).round() as u64);
                }
                sys.refresh_memory();
                sys.refresh_cpu_usage();
                let hw = hardware.sample();
                let mem_used_bytes = sys.used_memory();
                let mem_total_bytes = sys.total_memory();
                let mem_percent = if mem_total_bytes > 0 {
                    ((mem_used_bytes as f64 / mem_total_bytes as f64) * 100.0).clamp(0.0, 100.0)
                        as f32
                } else {
                    0.0
                };
                events.send(AppEvent::TelemetrySample(TelemetryPoint {
                    timestamp_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64,
                    cpu_percent: if cpu_baseline {
                        sys.global_cpu_usage()
                    } else {
                        0.0
                    },
                    mem_used_mb: mem_used_bytes / 1_048_576,
                    mem_total_mb: mem_total_bytes / 1_048_576,
                    memory_used_bytes: mem_used_bytes,
                    memory_total_bytes: mem_total_bytes,
                    memory_percent: mem_percent,
                    gpu_percent: hw.gpu_usage,
                    vram_used_bytes: hw.vram_used_bytes,
                    vram_total_bytes: hw.vram_total_bytes,
                    vram_percent: hw.gpu_vram_percent,
                    net_rx_bytes_per_sec: download.max(0.0) as u64,
                    net_tx_bytes_per_sec: upload.max(0.0) as u64,
                    session_upload_bytes,
                    session_download_bytes,
                    disk_read_bytes_per_sec: hw.disk_read_bytes_per_sec,
                    disk_write_bytes_per_sec: hw.disk_write_bytes_per_sec,
                }));
                cpu_baseline = true;
                metrics.record(started.elapsed());
                let guard = settings.0.lock().unwrap_or_else(|e| e.into_inner());
                drop(settings.1.wait_timeout_while(
                    guard,
                    Duration::from_secs(current.interval_secs.into()),
                    |s| !s.shutdown && s.revision == current.revision,
                ));
            }
        })
        .map_err(|e| format!("创建采样线程失败：{e}"))
}

#[cfg(test)]
fn should_emit_main_telemetry(
    visible: bool,
    last_visible_emit: Option<Instant>,
    last_hidden_emit: Option<Instant>,
    now: Instant,
) -> bool {
    if visible {
        last_visible_emit.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
    } else {
        last_hidden_emit.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(10))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_wakes_a_hidden_monitor_without_waiting_for_its_sampling_interval() {
        let control = SysMonitorControl::new(1);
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
    fn hidden_main_keeps_collecting_samples_at_low_frequency() {
        let now = Instant::now();
        assert!(should_emit_main_telemetry(false, None, None, now));
        assert!(!should_emit_main_telemetry(
            false,
            None,
            Some(now),
            now + Duration::from_secs(9)
        ));
        assert!(should_emit_main_telemetry(
            false,
            None,
            Some(now),
            now + Duration::from_secs(10)
        ));
        assert!(should_emit_main_telemetry(true, None, Some(now), now));
        assert!(!should_emit_main_telemetry(
            true,
            Some(now),
            Some(now),
            now + Duration::from_millis(500)
        ));
        assert!(should_emit_main_telemetry(
            true,
            Some(now),
            Some(now),
            now + Duration::from_secs(1)
        ));
    }

    #[test]
    fn monitor_interval_is_clamped_and_shutdown_is_observable() {
        let control = SysMonitorControl::new(0);
        assert_eq!(control.settings.0.lock().unwrap().interval_secs, 1);
        control.set_interval(9);
        assert_eq!(control.settings.0.lock().unwrap().interval_secs, 5);
        control.shutdown();
        assert!(control.settings.0.lock().unwrap().shutdown);
    }
}
