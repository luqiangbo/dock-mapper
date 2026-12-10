use crate::{
    config,
    core::db::Database,
    diagnostics::{self, DiagnosticsState},
    events::EventBus,
    history::HistoryStore,
    legacy_key_mapping,
    modules::{
        clipboard::{self, ClipboardRuntime},
        pin_groups,
    },
    ocr::OcrService,
    paths,
    sys_monitor::SysMonitorControl,
    AppState,
};
use std::path::PathBuf;
use std::sync::Arc;

/// Unified process-wide runtime context shared directly in memory by both
/// `dock-mapper-gpui` and `dock-mapper-native-win` (zero IPC serialization).
pub struct AppContext {
    pub app_data_dir: PathBuf,
    pub state: Arc<AppState>,
    pub db: Database,
    pub clipboard: Arc<ClipboardRuntime>,
    pub sys_monitor: Arc<SysMonitorControl>,
    pub ocr: Option<Arc<OcrService>>,
    pub diagnostics: Option<Arc<DiagnosticsState>>,
    pub events: EventBus,
    pub tokio_rt: Arc<tokio::runtime::Runtime>,
}

impl AppContext {
    pub fn initialize() -> Result<Arc<Self>, String> {
        let log_dir = paths::app_log_dir()?;
        let diagnostics = diagnostics::initialize(log_dir).ok().map(Arc::new);

        let app_data_dir = paths::app_data_dir()?;
        std::fs::create_dir_all(&app_data_dir)
            .map_err(|error| format!("创建应用数据目录失败：{error}"))?;
        let config_path = app_data_dir.join("config.json");

        let mut legacy_config = config::load(&config_path);
        legacy_key_mapping::migrate(&config_path, &mut legacy_config)?;
        let token_path = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("settings-reset.token");
        let (loaded_config, _, _) = config::load_for_installation(&config_path, &token_path)
            .map_err(|e| e.to_string())?;

        let db = Database::open(&app_data_dir.join("dockmapper.db"))?;
        db.apply_migrations("clipboard", clipboard::store::CLIPBOARD_MIGRATIONS)?;
        db.apply_migrations("pin_groups", pin_groups::PIN_GROUP_MIGRATIONS)?;

        let history = Arc::new(HistoryStore::deferred(app_data_dir.join("history")));
        let monitor_interval = loaded_config.widget_config.refresh_interval_secs;
        let network_interface = loaded_config.widget_config.network_interface.clone();
        let state = Arc::new(AppState::new(loaded_config, config_path, history));
        let events = EventBus::default();

        let clipboard = Arc::new(ClipboardRuntime::default());
        let _ = clipboard.init(&app_data_dir, &db, events.clone());

        let sys_monitor = Arc::new(SysMonitorControl::with_archive_path(
            monitor_interval,
            network_interface,
            Some(app_data_dir.join("telemetry_archive.json")),
        ));
        sys_monitor.start(events.clone())?;

        let ocr = match OcrService::new() {
            Ok(service) => Some(Arc::new(service)),
            Err(error) => {
                tracing::warn!(%error, "OCR 服务初始化失败，截图基础功能仍可用");
                None
            }
        };

        let tokio_rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("dockmapper-async")
                .build()
                .map_err(|e| format!("初始化异步运行时失败：{e}"))?,
        );

        Ok(Arc::new(Self {
            app_data_dir,
            state,
            db,
            clipboard,
            sys_monitor,
            ocr,
            diagnostics,
            events,
            tokio_rt,
        }))
    }

    pub fn shutdown(&self) {
        self.sys_monitor.shutdown();
        self.clipboard.shutdown();
    }
}
