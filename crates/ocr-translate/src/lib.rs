pub mod config;
pub mod ocr;
pub mod ocr_engine_state;
pub mod ocr_spacing;
pub mod translation;
pub use ocr::{OcrService, OcrTextBlock as OcrBlock, OcrTextResult, resolve_resource_dir};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};
pub use storage::history;
/// Pure service state. Saves commit to disk before publishing settings.
pub struct TranslationService {
    pub config: Mutex<config::AppConfig>,
    pub config_path: PathBuf,
    mutation: Mutex<()>,
}
pub type AppState = TranslationService;
impl TranslationService {
    pub fn new(
        config: config::AppConfig,
        config_path: PathBuf,
        _history: Arc<history::HistoryStore>,
    ) -> Self {
        Self {
            config: Mutex::new(config),
            config_path,
            mutation: Mutex::new(()),
        }
    }
    pub fn open(config_path: PathBuf) -> Result<Self, String> {
        Ok(Self {
            config: Mutex::new(config::load_for_mutation(&config_path)?),
            config_path,
            mutation: Mutex::new(()),
        })
    }
    pub fn lock_mutation(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.mutation.lock().map_err(|_| "翻译设置锁已损坏".into())
    }
}
