use std::path::PathBuf;
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum AppEvent {
    HotkeyScreenshot,
    HotkeyCustomCapture,
    HotkeyQuickPin,
    HotkeyRestorePin,
    HotkeySwitchPinGroup,
    HotkeyTogglePinPassthrough,
    HotkeyQuickPaste,
    ClipboardCaptured {
        item_id: String,
    },
    ClipboardChanged {
        sequence: u32,
        content: ClipboardContent,
    },
    PinAction(PinEvent),
    TelemetrySample(TelemetryPoint),
    TrayMenuRequested {
        screen_x: i32,
        screen_y: i32,
    },
    TaskbarWidgetVisibilityChanged {
        visible: bool,
        reason: String,
    },
    TrayToggleMainWindow,
    TrayOpenStudio,
    TrayQuit,
    ServiceError {
        service: String,
        message: String,
    },
    DiagnosticLog {
        service: String,
        message: String,
    },
    KeyMappingChanged,
}
#[derive(Debug, Clone)]
pub enum ClipboardContent {
    Text(String),
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
}
#[derive(Debug, Clone)]
pub enum PinEvent {
    OpenInStudio {
        pin_id: String,
        image_path: PathBuf,
    },
    Closed {
        pin_id: String,
    },
    AutoOcrRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
    },
    OcrRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
    },
    QrRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
    },
    TranslateRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
    },
    AnnotateRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    MoveToNewGroupRequested {
        pin_ids: Vec<String>,
    },
    SaveRequested {
        pin_id: String,
        png: std::sync::Arc<[u8]>,
    },
}
#[derive(Debug, Clone, Default)]
pub struct TelemetryPoint {
    pub timestamp_ms: i64,
    pub cpu_percent: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub memory_percent: f32,
    pub gpu_percent: Option<f32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub vram_percent: Option<f32>,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
    pub session_upload_bytes: u64,
    pub session_download_bytes: u64,
    pub disk_read_bytes_per_sec: f64,
    pub disk_write_bytes_per_sec: f64,
}
#[derive(Clone)]
pub struct EventBus(broadcast::Sender<AppEvent>);
impl Default for EventBus {
    fn default() -> Self {
        Self(broadcast::channel(256).0)
    }
}
impl EventBus {
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.0.subscribe()
    }
    pub fn send(&self, event: AppEvent) {
        // 启动与退出期间允许没有订阅者；广播接收端必须处理 Lagged。
        // 接收方已取消或退出时，允许丢弃通道通知。
        let _ = self.0.send(event);
    }
    pub fn report(&self, service: &str, message: impl Into<String>) {
        let message = message.into();
        tracing::error!(service, %message);
        self.send(AppEvent::ServiceError {
            service: service.into(),
            message,
        });
    }
    pub fn info(&self, service: &str, message: impl Into<String>) {
        let message = message.into();
        tracing::info!(service, %message);
        self.send(AppEvent::DiagnosticLog {
            service: service.into(),
            message,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broadcasts_pin_action_to_every_subscriber() {
        let bus = EventBus::default();
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.send(AppEvent::PinAction(PinEvent::OpenInStudio {
            pin_id: "p1".into(),
            image_path: "pin.png".into(),
        }));
        for event in [a.try_recv().unwrap(), b.try_recv().unwrap()] {
            assert!(
                matches!(event, AppEvent::PinAction(PinEvent::OpenInStudio { pin_id, image_path }) if pin_id == "p1" && image_path == PathBuf::from("pin.png"))
            );
        }
    }
}
