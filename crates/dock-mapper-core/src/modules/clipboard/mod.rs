pub mod classifier;
pub mod config;
pub mod listener;
pub mod store;

use crate::core::db::Database;
use crate::events::{DomainEvent, EventBus};
use config::ClipboardConfig;
use listener::ClipboardListener;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
};
pub use store::ClipboardItem;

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
    pub fn init(
        &self,
        app_data_dir: &std::path::Path,
        db: &Database,
        events: EventBus,
    ) -> Result<ClipboardConfig, String> {
        let media_dir = app_data_dir.join("clipboard-media");
        *self
            .media_dir
            .lock()
            .map_err(|_| "剪贴板媒体目录状态已损坏")? = Some(media_dir.clone());

        let mut cfg = db
            .read_module_config::<ClipboardConfig>("clipboard")?
            .unwrap_or_default();
        cfg.normalize();
        *self.config.lock().map_err(|_| "剪贴板配置状态已损坏")? = cfg.clone();

        let active = ClipboardListener::start(
            events,
            db.clone(),
            media_dir,
            self.config.clone(),
            self.self_seq.clone(),
        );
        *self
            .listener
            .lock()
            .map_err(|_| "剪贴板监听状态已损坏")? = Some(active);
        Ok(cfg)
    }

    pub fn shutdown(&self) {
        if let Some(active) = self
            .listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            active.stop();
        }
    }

    pub fn media_dir(&self) -> Result<PathBuf, String> {
        self.media_dir
            .lock()
            .map_err(|_| "剪贴板媒体目录状态已损坏".to_string())?
            .clone()
            .ok_or_else(|| "剪贴板模块尚未初始化".to_string())
    }

    pub fn get_config(&self) -> Result<ClipboardConfig, String> {
        Ok(self
            .config
            .lock()
            .map_err(|_| "剪贴板配置状态已损坏")?
            .clone())
    }

    pub fn update_config(
        &self,
        db: &Database,
        events: &EventBus,
        mut config: ClipboardConfig,
    ) -> Result<ClipboardConfig, String> {
        config.normalize();
        let mut guard = self.config.lock().map_err(|_| "剪贴板配置状态已损坏")?;
        db.write_module_config("clipboard", &config)?;
        *guard = config.clone();
        drop(guard);
        events.publish(DomainEvent::ClipboardUpdated);
        Ok(config)
    }

    pub fn list_items(
        &self,
        db: &Database,
        filter: &str,
        query: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ClipboardItem>, String> {
        store::list_items(db, filter, query, limit)
    }

    pub fn toggle_favorite(
        &self,
        db: &Database,
        events: &EventBus,
        id: &str,
    ) -> Result<bool, String> {
        let fav = store::toggle_favorite(db, id)?;
        events.publish(DomainEvent::ClipboardUpdated);
        Ok(fav)
    }

    pub fn delete_item(&self, db: &Database, events: &EventBus, id: &str) -> Result<(), String> {
        let media_dir = self.media_dir()?;
        store::delete_item(db, &media_dir, id)?;
        events.publish(DomainEvent::ClipboardUpdated);
        Ok(())
    }

    pub fn clear_unfavorited(&self, db: &Database, events: &EventBus) -> Result<usize, String> {
        let media_dir = self.media_dir()?;
        let removed = store::clear_unfavorited(db, &media_dir)?;
        events.publish(DomainEvent::ClipboardUpdated);
        Ok(removed)
    }

    pub fn copy_item_blocking(&self, db: &Database, id: &str) -> Result<bool, String> {
        let media_dir = self.media_dir()?;
        let (kind, content, image_path) = store::read_item_for_copy(db, id)?;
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
        self.self_seq
            .store(listener::current_clipboard_sequence(), Ordering::Release);
        Ok(true)
    }

    pub fn record_ocr_entry(
        &self,
        db: &Database,
        events: &EventBus,
        text: &str,
        source_app: Option<&str>,
    ) -> Result<Option<ClipboardItem>, String> {
        let cfg = self.get_config()?;
        let media_dir = self.media_dir()?;
        let item = store::record_text(db, text, Some("ocr"), source_app, &cfg, &media_dir)?;
        if item.is_some() {
            events.publish(DomainEvent::ClipboardUpdated);
        }
        Ok(item)
    }

    /// Record an OCR clipboard item only after the system write succeeds.
    pub fn deliver_ocr_text(
        &self,
        db: &Database,
        events: &EventBus,
        text: &str,
    ) -> crate::ocr_delivery::OcrDelivery {
        crate::ocr_delivery::deliver(
            || {
                let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
                clipboard.set_text(text.to_string()).map_err(|e| e.to_string())?;
                self.self_seq.store(listener::current_clipboard_sequence(), Ordering::Release);
                Ok(())
            },
            || self.record_ocr_entry(db, events, text, Some("DockMapper OCR")).map(|_| ()),
        )
    }

    pub fn read_image_bytes(
        &self,
        db: &Database,
        id: &str,
        thumbnail: bool,
    ) -> Result<Vec<u8>, String> {
        store::read_image_bytes(db, &self.media_dir()?, id, thumbnail)
    }
}
