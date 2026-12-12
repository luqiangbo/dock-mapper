use crate::{sys_monitor::SysStatusPayload, widget::WidgetConfig};
use tokio::sync::broadcast;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageKey {
    Dashboard,
    KeyMapper,
    KeyVisualizer,
    Screenshot,
    Clipboard,
    Widget,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenshotTab {
    Settings,
    History,
    Translation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayAction {
    ShowMain,
    Capture,
    QuickOcr,
    DelayedCapture,
    OpenHistory,
    OpenClipboard,
    OpenWidget,
    PinRecent,
    ToggleLatestPin,
    ToggleAllPins,
    RestorePinInteraction,
    CloseAllPins,
    ToggleMapping,
    Quit,
}

impl TrayAction {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "show" => Some(Self::ShowMain),
            "capture" => Some(Self::Capture),
            "quick_ocr" => Some(Self::QuickOcr),
            "delayed_capture" => Some(Self::DelayedCapture),
            "screenshot_history" => Some(Self::OpenHistory),
            "clipboard_history" => Some(Self::OpenClipboard),
            "widget_settings" => Some(Self::OpenWidget),
            "pin_recent" => Some(Self::PinRecent),
            "toggle_latest_pin" => Some(Self::ToggleLatestPin),
            "toggle_all_pins" => Some(Self::ToggleAllPins),
            "restore_pin_interaction" => Some(Self::RestorePinInteraction),
            "close_all_pins" => Some(Self::CloseAllPins),
            "toggle_mapping" => Some(Self::ToggleMapping),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum KeyHudEvent {
    KeyPressed { label: String, is_modifier: bool, is_combo: bool },
    LockChanged { caps: bool, num: bool, scroll: bool },
    PointerClick { x: i32, y: i32, button: u8 },
    PointerMove { x: i32, y: i32 },
    ConfigChanged(crate::config::KeyVisualizerConfig),
}

#[derive(Clone, Debug)]
pub enum UiCommand {
    ShowMain { page: Option<PageKey>, tab: Option<ScreenshotTab> },
    ToggleMainWindow,
    StartCapture,
    StartQuickOcr,
    StartSavePathCapture,
    StartOcrMarkdown,
    StartDelayedCapture { delay_ms: u64 },
    StartScrollStitch { x: i32, y: i32, width: u32, height: u32 },
    OpenWhiteboard,
    StartGifRecord { x: i32, y: i32, width: u32, height: u32 },
    ToggleQuickPaste,
    OpenHistoryPreview { id: String, session_ids: Vec<String> },
    OpenTrayAction(TrayAction),
    Quit,
}

#[derive(Clone, Debug)]
pub enum DomainEvent {
    SysStatusUpdated(SysStatusPayload),
    WidgetConfigChanged(WidgetConfig),
    KeyMappingChanged { enabled: bool },
    KeyHud(KeyHudEvent),
    ClipboardUpdated,
    HistoryUpdated,
    PinGroupsUpdated,
    PinsChanged,
    TranslationSettingsChanged,
    HotkeysChanged,
    UiFontChanged(String),
    UiCommand(UiCommand),
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<DomainEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(512)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(32));
        Self { tx }
    }

    pub fn publish(&self, event: DomainEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.tx.subscribe()
    }
}
