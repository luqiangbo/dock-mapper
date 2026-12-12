mod services_impl;
mod window_router;

use app_ui::services::{AppServices, RecordOutputFormat};
use ocr_translate::{OcrService, TranslationService};
use platform_win32::capture::shortcut::{HotkeyBinding, HotkeyService};
use platform_win32::clipboard::config::ClipboardConfig as PlatformClipboardConfig;
use platform_win32::clipboard::listener::ClipboardListener;
use platform_win32::events::{AppEvent, EventBus};
use platform_win32::pin::PinContext;
use platform_win32::tray::TrayService;
use platform_win32::window_style::parse_hotkey_spec;
use services_impl::{LocalCaptureBridge, StoragePinRepository, build_clipboard_sink};
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};
use storage::settings::LocalStorage;
use window_router::{ChannelHostRouter, RouterCommand, WindowRouter, spawn_event_bridge};

fn main() {
    if let Some(code) = platform_win32::input::admin::helper_exit_code_from_args(std::env::args()) {
        std::process::exit(code);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let data_root = match storage::paths::data_dir() {
        Ok(dir) => dir,
        Err(err) => {
            tracing::error!("解析数据目录失败：{err}");
            std::process::exit(1);
        }
    };
    let local_storage = match LocalStorage::open(data_root.clone()) {
        Ok(s) => Arc::new(s),
        Err(err) => {
            tracing::error!("初始化 LocalStorage 失败：{err}");
            std::process::exit(1);
        }
    };

    let config_path = data_root.join("config.json");
    let app_config: ocr_translate::config::AppConfig =
        match storage::config::load(&config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::warn!("读取配置失败，回退默认配置：{err}");
                ocr_translate::config::AppConfig::default()
            }
        };

    let history_for_translation = Arc::new(storage::history::HistoryStore::with_database(
        local_storage.root.join("history"),
        local_storage.database.clone(),
    ));
    let translation_service = Arc::new(TranslationService::new(
        app_config.clone(),
        config_path,
        history_for_translation,
    ));

    let ocr_service = match OcrService::new() {
        Ok(s) => Arc::new(s),
        Err(err) => {
            tracing::error!("初始化 PP-OCRv6 服务失败：{err}");
            std::process::exit(1);
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .thread_name("dockmapper-bg")
        .build()
    {
        Ok(rt) => Arc::new(rt),
        Err(err) => {
            tracing::error!("创建后台 tokio 运行时失败：{err}");
            std::process::exit(1);
        }
    };

    let events = EventBus::default();
    let pin_repo = Arc::new(StoragePinRepository::new(local_storage.clone()));
    let pins = PinContext::new(events.clone(), pin_repo);

    // 剪贴板监听服务（注入 ClipboardSink 落盘到 storage）
    let storage_clip_cfg = Arc::new(Mutex::new(app_config.clipboard.clone()));
    let platform_clip_cfg = Arc::new(Mutex::new(PlatformClipboardConfig {
        enabled: app_config.clipboard.enabled,
        record_images: app_config.clipboard.record_images,
        max_items: app_config.clipboard.max_items,
        max_age_days: app_config.clipboard.max_age_days,
        shortcut: app_config.clipboard.shortcut.clone(),
    }));
    let self_clipboard_seq = Arc::new(AtomicU32::new(0));
    let _clipboard_listener = match ClipboardListener::start(
        events.clone(),
        build_clipboard_sink(local_storage.clone(), storage_clip_cfg),
        platform_clip_cfg,
        self_clipboard_seq,
    ) {
        Ok(listener) => Some(listener),
        Err(err) => {
            tracing::warn!("启动剪贴板监听失败（非致命）：{err}");
            None
        }
    };

    // 全局热键服务：截屏、快速 OCR、区域录屏（冲突时降级记录，不阻塞工作台启动）
    let mut bindings = Vec::new();
    if let Some((mods, key)) = parse_hotkey_spec(&app_config.screenshot_config.shortcut) {
        bindings.push(HotkeyBinding {
            id: 1,
            modifiers: mods,
            key,
            event: AppEvent::HotkeyScreenshot,
        });
    }
    if let Some((mods, key)) = parse_hotkey_spec(&app_config.screenshot_config.quick_ocr_shortcut) {
        bindings.push(HotkeyBinding {
            id: 2,
            modifiers: mods,
            key,
            event: AppEvent::HotkeyQuickOcr,
        });
    } else if let Some((mods, key)) = parse_hotkey_spec("Ctrl+Alt+O") {
        bindings.push(HotkeyBinding {
            id: 2,
            modifiers: mods,
            key,
            event: AppEvent::HotkeyQuickOcr,
        });
    }
    if let Some((mods, key)) = parse_hotkey_spec("Ctrl+Alt+R") {
        bindings.push(HotkeyBinding {
            id: 3,
            modifiers: mods,
            key,
            event: AppEvent::HotkeyRecordRegion,
        });
    }
    let _hotkey_service = if bindings.is_empty() {
        None
    } else {
        match HotkeyService::start(bindings, events.clone()) {
            Ok(svc) => Some(svc),
            Err(err) => {
                tracing::warn!("注册全局热键失败（可能已被其他程序占用）：{err}");
                None
            }
        }
    };

    // 系统托盘服务
    let _tray_service = match TrayService::start(events.clone()) {
        Ok(tray) => Some(tray),
        Err(err) => {
            tracing::warn!("启动系统托盘失败（非致命）：{err}");
            None
        }
    };

    let (cmd_tx, cmd_rx) = async_channel::bounded::<RouterCommand>(64);
    let host_router = Arc::new(ChannelHostRouter::new(cmd_tx.clone()));
    let capture_bridge = Arc::new(LocalCaptureBridge::new(
        ocr_service,
        translation_service,
        runtime.clone(),
    ));

    let save_dir = app_config
        .screenshot_config
        .save_directory
        .clone()
        .unwrap_or_else(|| data_root.join("captures"));
    let record_format = if app_config.recorder.format.eq_ignore_ascii_case("webp") {
        RecordOutputFormat::AnimatedWebp
    } else {
        RecordOutputFormat::Mp4H264
    };

    let services = AppServices {
        storage: local_storage,
        pins,
        ocr: capture_bridge,
        router: host_router,
        save_dir,
        filename_prefix: app_config.screenshot_config.filename_prefix.clone(),
        record_fps: app_config.recorder.fps.max(10),
        record_format,
        record_include_cursor: app_config.recorder.include_cursor,
    };

    spawn_event_bridge(events, cmd_tx.clone(), services.clone(), runtime);

    // 启动即打开主工作台窗口（同时可通过热键/托盘随时唤醒截图、录屏与贴图编辑）
    if let Err(err) = cmd_tx.try_send(RouterCommand::OpenStudio) {
        tracing::warn!("投递初始工作台路由失败：{err}");
    }

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let router = WindowRouter::new(services);
            cx.spawn(async move |cx| {
                router.run_loop(cmd_rx, cx).await;
            })
            .detach();
        });
}
