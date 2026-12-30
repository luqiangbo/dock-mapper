#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod services_impl;
mod desktop_pet_bridge;
mod widget_icons;
mod window_router;

use app_ui::services::{AppServices, LiveStateHub, RecordOutputFormat};
use ocr_translate::{OcrService, TranslationService};
use platform_win32::clipboard::config::ClipboardConfig as PlatformClipboardConfig;
use platform_win32::clipboard::listener::ClipboardListener;
use platform_win32::events::EventBus;
use platform_win32::pin::PinContext;
use platform_win32::taskbar_widget::TaskbarWidgetService;
use platform_win32::telemetry::sys_monitor::{SysMonitorControl, start_sys_monitor};
use platform_win32::tray::TrayService;
use services_impl::{
    LocalCaptureBridge, LocalKeyMapperBridge, LocalSettingsBridge, LocalTranslationBridge,
    StoragePinRepository, build_and_start_hotkeys, build_clipboard_sink, record_log,
    to_platform_widget_spec,
};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};

const APP_ICON_PNG: &[u8] = include_bytes!("../../../resources/icons/64x64.png");

/// 应用资产源：优先提供嵌入式应用 PNG 图标，其余图标统一委托给 `gpui_kit::assets::AllAssets`。
struct DockMapperAssets;

impl gpui_kit::gpui::AssetSource for DockMapperAssets {
    fn load(&self, path: &str) -> gpui_kit::gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "app-icon.png" {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::gpui::Result<Vec<gpui_kit::gpui::SharedString>> {
        let mut items = gpui_kit::assets::AllAssets.list(path)?;
        if "app-icon.png".starts_with(path) {
            items.push("app-icon.png".into());
        }
        Ok(items)
    }
}
use storage::runtime_logs::{LogLevel, LogSource};
use storage::settings::LocalStorage;
use window_router::{
    ChannelHostRouter, RouterCommand, WindowRouter, apply_theme_and_font_to_app, spawn_event_bridge,
};

fn main() {
    if let Some(code) = platform_win32::desktop_pet::guard::helper_exit_code_from_args(std::env::args()) {
        std::process::exit(code);
    }
    if let Some(code) = platform_win32::input::admin::helper_exit_code_from_args(std::env::args()) {
        std::process::exit(code);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                // 静默上游无害噪音：gpui-kit 启动时的占位字体探测（gpui-kit-font-that-is-not-installed）
                // 及 Lucide SVG 图标水平/垂直线段经 resvg/tiny-skia 渲染时的填充告警；真实 ERROR 仍完整保留。
                tracing_subscriber::EnvFilter::new(
                    "info,tiny_skia::painter=error,gpui::text_system=error",
                )
            }),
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

    let translation_service = match TranslationService::open(local_storage.database.clone()) {
        Ok(service) => Arc::new(service),
        Err(err) => {
            tracing::error!("读取应用设置失败：{err}");
            std::process::exit(1);
        }
    };
    let app_config = translation_service.config.lock().expect("初始化配置锁损坏").clone();
    local_storage.monitor.set_days(app_config.monitor_retention_days);

    let ocr_service = match OcrService::new() {
        Ok(s) => Ok(Arc::new(s)),
        Err(err) => {
            tracing::warn!("初始化 PP-OCRv6 服务失败（非致命，OCR 功能将提示缺少模型）：{err}");
            Err(err)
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
    let live = Arc::new(LiveStateHub::new(90));
    let pin_repo = Arc::new(StoragePinRepository::new(local_storage.clone()));
    let pins = PinContext::new(events.clone(), pin_repo);
    services_impl::sync_pin_runtime_globals(&app_config.screenshot_config);

    // 后台遥测采样线程（每秒采集 CPU / 内存 / GPU / 网络，写入环形缓冲供仪表盘渲染）
    let sys_monitor_ctrl = Arc::new(SysMonitorControl::new(1));
    let sys_monitor_join = match start_sys_monitor(events.clone(), &sys_monitor_ctrl) {
        Ok(handle) => Some(handle),
        Err(err) => {
            tracing::warn!("启动后台遥测采样失败（非致命）：{err}");
            record_log(
                &local_storage,
                &live,
                LogLevel::Warn,
                LogSource::Monitor,
                &format!("启动遥测采样失败：{err}"),
            );
            None
        }
    };

    // 按键映射已切换为纯 Windows 注册表 Scancode Map 模式，不再启动运行时低级键盘钩子。
    record_log(
        &local_storage,
        &live,
        LogLevel::Info,
        LogSource::Application,
        &format!(
            "应用配置已加载：外观={}（亮={} / 暗={}），字体={}，截图热键={}，快速贴图={}，快捷粘贴={}",
            app_config.theme,
            app_ui::themes::resolve_light_theme_name(&app_config.light_theme_name),
            app_ui::themes::resolve_dark_theme_name(&app_config.dark_theme_name),
            app_config.ui_font,
            app_config.screenshot_config.shortcut,
            app_config.screenshot_config.pin_shortcut,
            app_config.clipboard.shortcut
        ),
    );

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
    let clipboard_listener = match ClipboardListener::start(
        events.clone(),
        build_clipboard_sink(local_storage.clone(), storage_clip_cfg.clone()),
        platform_clip_cfg.clone(),
        self_clipboard_seq.clone(),
    ) {
        Ok(listener) => Some(listener),
        Err(err) => {
            tracing::warn!("启动剪贴板监听失败（非致命）：{err}");
            record_log(
                &local_storage,
                &live,
                LogLevel::Warn,
                LogSource::Application,
                &format!("剪贴板监听启动失败：{err}"),
            );
            None
        }
    };

    // 全局热键服务（支持在设置页热重载，单个热键冲突不阻塞其他热键）
    let (hotkey_svc, hotkey_warnings) = build_and_start_hotkeys(&app_config, events.clone());
    if hotkey_warnings.is_empty() {
        record_log(
            &local_storage,
            &live,
            LogLevel::Info,
            LogSource::Application,
            "全局热键注册完成（快速截图 / 快速贴图 / 快捷粘贴）",
        );
    } else {
        for warn in hotkey_warnings {
            tracing::warn!("{warn}");
            record_log(
                &local_storage,
                &live,
                LogLevel::Warn,
                LogSource::Application,
                &warn,
            );
        }
    }
    let hotkey_slot = Arc::new(Mutex::new(hotkey_svc));

    // 系统托盘服务
    let tray_service = match TrayService::start(events.clone()) {
        Ok(tray) => Some(tray),
        Err(err) => {
            tracing::warn!("启动系统托盘失败（非致命）：{err}");
            record_log(
                &local_storage,
                &live,
                LogLevel::Warn,
                LogSource::Application,
                &format!("系统托盘启动失败：{err}"),
            );
            None
        }
    };

    // Windows 任务栏挂件服务（消费共享遥测流，无重复采样线程；按 DPI 实时光栅化 gpui-kit 同源单色图标）
    let taskbar_widget_service = match TaskbarWidgetService::start(
        to_platform_widget_spec(&app_config.taskbar_widget),
        events.clone(),
        widget_icons::build_taskbar_icon_provider(),
    ) {
        Ok(svc) => Some(svc),
        Err(err) => {
            tracing::warn!("启动任务栏挂件失败（非致命）：{err}");
            record_log(
                &local_storage,
                &live,
                LogLevel::Warn,
                LogSource::Application,
                &format!("任务栏挂件启动失败：{err}"),
            );
            None
        }
    };
    platform_win32::pin::native_pin::register_pin_toolbar_icons(
        widget_icons::rasterize_pin_toolbar_icons(20),
    );
    let taskbar_widget_slot = Arc::new(Mutex::new(taskbar_widget_service));

    let minimize_to_tray = Arc::new(AtomicBool::new(app_config.minimize_to_tray));
    let (cmd_tx, cmd_rx) = async_channel::bounded::<RouterCommand>(64);
    let host_router = Arc::new(ChannelHostRouter::new(cmd_tx.clone()));
    let capture_bridge = Arc::new(LocalCaptureBridge::new(
        ocr_service,
        translation_service.clone(),
        runtime.clone(),
    ));
    let translation_bridge = Arc::new(LocalTranslationBridge::new(
        translation_service.clone(),
        runtime.clone(),
        local_storage.clone(),
        live.clone(),
    ));
    let key_mapper_bridge = Arc::new(LocalKeyMapperBridge::new(
        translation_service.clone(),
        local_storage.clone(),
        live.clone(),
    ));
    // 启动阶段后台检查系统注册表 Scancode Map 状态并缓存，打开按键映射页即可直接呈现。
    key_mapper_bridge.spawn_startup_registry_check();
    let desktop_pet = Arc::new(desktop_pet_bridge::LocalDesktopPetBridge::new(
        &local_storage,
        translation_service.clone(),
    ));
    if let Err(err) = desktop_pet.restore_saved() {
        tracing::warn!("恢复桌面宠物失败：{err}");
        record_log(
            &local_storage,
            &live,
            LogLevel::Warn,
            LogSource::Application,
            &format!("恢复桌面宠物失败：{err}"),
        );
    }
    let settings_bridge = Arc::new(LocalSettingsBridge::new(
        translation_service.clone(),
        local_storage.clone(),
        storage_clip_cfg,
        platform_clip_cfg,
        self_clipboard_seq,
        minimize_to_tray.clone(),
        hotkey_slot.clone(),
        taskbar_widget_slot.clone(),
        Some(desktop_pet.clone()),
        sys_monitor_ctrl.clone(),
        events.clone(),
        live.clone(),
    ));

    let save_dir = app_config
        .screenshot_config
        .save_directory
        .clone()
        .unwrap_or_else(storage::config::default_save_dir);
    let record_format = if app_config.recorder.format.eq_ignore_ascii_case("webp") {
        RecordOutputFormat::AnimatedWebp
    } else if app_config.recorder.format.eq_ignore_ascii_case("gif") {
        RecordOutputFormat::AnimatedGif
    } else {
        RecordOutputFormat::Mp4H264
    };

    let services = AppServices {
        storage: local_storage.clone(),
        pins: pins.clone(),
        ocr: capture_bridge,
        translation: translation_bridge,
        key_mapper: key_mapper_bridge,
        settings: settings_bridge,
        desktop_pet,
        live: live.clone(),
        router: host_router,
        save_dir,
        file_naming_pattern: app_config.file_naming_pattern,
        record_fps: app_config.recorder.fps.max(10),
        record_format,
        record_include_cursor: app_config.recorder.include_cursor,
    };

    record_log(
        &local_storage,
        &live,
        LogLevel::Info,
        LogSource::Application,
        "DockMapper Pure-Rust 启动完成",
    );

    spawn_event_bridge(
        events,
        cmd_tx.clone(),
        services.clone(),
        taskbar_widget_slot.clone(),
        runtime.clone(),
    );

    if let Err(err) = cmd_tx.try_send(RouterCommand::OpenStudio) {
        tracing::warn!("投递初始工作台路由失败：{err}");
    }

    let initial_theme = app_config.theme.clone();
    let initial_light_theme = app_config.light_theme_name.clone();
    let initial_dark_theme = app_config.dark_theme_name.clone();
    let initial_font = app_config.ui_font.clone();
    let initial_appearance = app_config.appearance.clone();

    let router_cmd_tx = cmd_tx.clone();
    let router_taskbar_widget = taskbar_widget_slot.clone();
    gpui_kit::application()
        .with_assets(DockMapperAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::set_locale("zh-CN");
            apply_theme_and_font_to_app(
                &initial_theme,
                &initial_light_theme,
                &initial_dark_theme,
                &initial_font,
                &initial_appearance,
                cx,
            );
            let router = WindowRouter::new(
                services,
                router_cmd_tx,
                minimize_to_tray,
                router_taskbar_widget,
            );
            cx.spawn(async move |cx| {
                router.run_loop(cmd_rx, cx).await;
            })
            .detach();
        });

    // 优雅停止全部后台线程、热键、剪贴板监听、托盘与原生贴图归档
    sys_monitor_ctrl.shutdown();
    if let Some(handle) = sys_monitor_join {
        if handle.join().is_err() {
            tracing::warn!("后台遥测线程退出异常");
        }
    }
    if let Some(listener) = clipboard_listener {
        listener.stop();
    }
    if let Ok(mut slot) = hotkey_slot.lock() {
        let _dropped = slot.take();
    }
    if let Ok(mut slot) = taskbar_widget_slot.lock() {
        let _dropped = slot.take();
    }
    drop(tray_service);
    if let Err(err) = pins.flush() {
        tracing::warn!("退出收尾刷新贴图归档失败：{err}");
    }
}
