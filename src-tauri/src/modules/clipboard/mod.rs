pub mod classifier;
pub mod config;
pub mod listener;
pub mod quick_paste;
pub mod store;

use crate::core::{
    db::{Database, Migration},
    module::{AppModule, ModuleDescriptor},
};
use config::ClipboardConfig;
use listener::ClipboardListener;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};
use store::ClipboardItem;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct ClipboardRuntime {
    config: Arc<Mutex<ClipboardConfig>>,
    media_dir: Mutex<Option<PathBuf>>,
    self_seq: Arc<AtomicU32>,
    listener: Mutex<Option<ClipboardListener>>,
}

impl Default for ClipboardRuntime {
    fn default() -> Self {
        Self {
            config: Arc::new(Mutex::new(ClipboardConfig::default())),
            media_dir: Mutex::new(None),
            self_seq: Arc::new(AtomicU32::new(0)),
            listener: Mutex::new(None),
        }
    }
}

impl ClipboardRuntime {
    pub(crate) fn media_dir(&self) -> Result<PathBuf, String> {
        self.media_dir
            .lock()
            .map_err(|_| "剪贴板媒体目录状态已损坏".to_string())?
            .clone()
            .ok_or_else(|| "剪贴板模块尚未初始化".to_string())
    }
}

pub struct ClipboardModule;

impl AppModule for ClipboardModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: "clipboard",
            capabilities: &["main", "quick-paste-window"],
            windows: &["main", "quick-paste"],
            events: &["clipboard-history-changed"],
        }
    }

    fn migrations(&self) -> &'static [Migration] {
        store::CLIPBOARD_MIGRATIONS
    }

    fn init(&self, app: &AppHandle, db: &Database) -> Result<(), String> {
        let runtime = app
            .try_state::<ClipboardRuntime>()
            .ok_or_else(|| "剪贴板运行态尚未注册".to_string())?;
        let app_data_dir = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("获取应用数据目录失败：{error}"))?;
        let media_dir = app_data_dir.join("clipboard-media");
        *runtime
            .media_dir
            .lock()
            .map_err(|_| "剪贴板媒体目录状态已损坏")? = Some(media_dir.clone());

        let mut cfg = db
            .read_module_config::<ClipboardConfig>("clipboard")?
            .unwrap_or_default();
        cfg.normalize();
        quick_paste::initialize(app, &cfg.shortcut);
        *runtime.config.lock().map_err(|_| "剪贴板配置状态已损坏")? = cfg;

        let active = ClipboardListener::start(
            app.clone(),
            db.clone(),
            media_dir,
            runtime.config.clone(),
            runtime.self_seq.clone(),
        );
        *runtime
            .listener
            .lock()
            .map_err(|_| "剪贴板监听状态已损坏")? = Some(active);
        Ok(())
    }

    fn shutdown(&self, app: &AppHandle) -> Result<(), String> {
        if let Some(runtime) = app.try_state::<ClipboardRuntime>() {
            if let Some(active) = runtime
                .listener
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                active.stop();
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub fn list_clipboard_items(
    db: State<'_, Database>,
    filter: Option<String>,
    query: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ClipboardItem>, String> {
    store::list_items(
        &db,
        filter.as_deref().unwrap_or("all"),
        query.as_deref(),
        limit.unwrap_or(200),
    )
}

#[tauri::command]
pub fn get_clipboard_config(
    runtime: State<'_, ClipboardRuntime>,
) -> Result<ClipboardConfig, String> {
    Ok(runtime
        .config
        .lock()
        .map_err(|_| "剪贴板配置状态已损坏")?
        .clone())
}

#[tauri::command]
pub fn update_clipboard_config(
    app: AppHandle,
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    mut config: ClipboardConfig,
) -> Result<ClipboardConfig, String> {
    config.normalize();
    let mut previous = runtime.config.lock().map_err(|_| "剪贴板配置状态已损坏")?;
    let changed = previous.shortcut != config.shortcut;
    if changed {
        quick_paste::bind(&app, &config.shortcut)?;
    }
    if let Err(error) = db.write_module_config("clipboard", &config) {
        if changed {
            quick_paste::initialize(&app, &previous.shortcut);
        }
        return Err(error);
    }
    *previous = config.clone();
    let _ = app.emit("clipboard-history-changed", ());
    Ok(config)
}

#[tauri::command]
pub fn toggle_clipboard_favorite(
    app: AppHandle,
    db: State<'_, Database>,
    id: String,
) -> Result<bool, String> {
    let fav = store::toggle_favorite(&db, &id)?;
    let _ = app.emit("clipboard-history-changed", ());
    Ok(fav)
}

#[tauri::command]
pub fn delete_clipboard_item(
    app: AppHandle,
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    id: String,
) -> Result<(), String> {
    let media_dir = runtime.media_dir()?;
    store::delete_item(&db, &media_dir, &id)?;
    let _ = app.emit("clipboard-history-changed", ());
    Ok(())
}

#[tauri::command]
pub fn clear_unfavorited_clipboard(
    app: AppHandle,
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
) -> Result<usize, String> {
    let media_dir = runtime.media_dir()?;
    let removed = store::clear_unfavorited(&db, &media_dir)?;
    let _ = app.emit("clipboard-history-changed", ());
    Ok(removed)
}

#[tauri::command]
pub async fn copy_clipboard_item(
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    id: String,
) -> Result<bool, String> {
    let db = db.inner().clone();
    let media_dir = runtime.media_dir()?;
    let self_seq = Arc::clone(&runtime.self_seq);
    tokio::task::spawn_blocking(move || {
        let (kind, content, image_path) = store::read_item_for_copy(&db, &id)?;
        let mut clipboard =
            arboard::Clipboard::new().map_err(|error| format!("打开系统剪贴板失败：{error}"))?;
        if kind == "image" {
            let name = image_path.ok_or_else(|| "图片路径缺失".to_string())?;
            let bytes = std::fs::read(media_dir.join(name))
                .map_err(|error| format!("读取剪贴板图片失败：{error}"))?;
            let decoded = image::load_from_memory(&bytes)
                .map_err(|error| format!("解码剪贴板图片失败：{error}"))?
                .to_rgba8();
            let (width, height) = decoded.dimensions();
            clipboard
                .set_image(arboard::ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: std::borrow::Cow::Owned(decoded.into_raw()),
                })
                .map_err(|error| format!("写入图片到剪贴板失败：{error}"))?;
        } else {
            clipboard
                .set_text(content)
                .map_err(|error| format!("写入文本到剪贴板失败：{error}"))?;
        }
        self_seq.store(listener::current_clipboard_sequence(), Ordering::Release);
        Ok(true)
    })
    .await
    .map_err(|error| format!("复制剪贴板条目后台任务失败：{error}"))?
}

#[tauri::command]
pub fn record_ocr_clipboard_entry(
    app: AppHandle,
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    text: String,
    source_app: Option<String>,
) -> Result<Option<ClipboardItem>, String> {
    let cfg = runtime
        .config
        .lock()
        .map_err(|_| "剪贴板配置状态已损坏")?
        .clone();
    let media_dir = runtime.media_dir()?;
    let item = store::record_text(
        &db,
        &text,
        Some("ocr"),
        source_app.as_deref(),
        &cfg,
        &media_dir,
    )?;
    if item.is_some() {
        let _ = app.emit("clipboard-history-changed", ());
    }
    Ok(item)
}

pub(crate) fn record_ocr_entry_internal(
    app: &AppHandle,
    text: &str,
    source_app: Option<&str>,
) -> Result<(), String> {
    let db = app.state::<Database>();
    let runtime = app.state::<ClipboardRuntime>();
    let cfg = runtime
        .config
        .lock()
        .map_err(|_| "剪贴板配置状态已损坏")?
        .clone();
    let media_dir = runtime.media_dir()?;
    if store::record_text(&db, text, Some("ocr"), source_app, &cfg, &media_dir)?.is_some() {
        let _ = app.emit("clipboard-history-changed", ());
    }
    Ok(())
}

#[tauri::command]
pub fn get_clipboard_thumbnail(
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    let bytes = store::read_image_bytes(&db, &runtime.media_dir()?, &id, true)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn get_clipboard_image(
    db: State<'_, Database>,
    runtime: State<'_, ClipboardRuntime>,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    let bytes = store::read_image_bytes(&db, &runtime.media_dir()?, &id, false)?;
    Ok(tauri::ipc::Response::new(bytes))
}
