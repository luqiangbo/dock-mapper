pub mod config;
pub mod ocr;
pub mod ocr_engine_state;
pub mod ocr_spacing;
pub mod translation;
pub use ocr::{OcrService, OcrTextBlock as OcrBlock, OcrTextResult, resolve_resource_dir};
use std::sync::{Mutex, MutexGuard};
use storage::db::Database;
pub use storage::history;
/// Pure service state. Saves commit to disk before publishing settings.
pub struct TranslationService {
    pub config: Mutex<config::AppConfig>,
    database: Database,
    mutation: Mutex<()>,
}
pub type AppState = TranslationService;
impl TranslationService {
    pub fn open(database: Database) -> Result<Self, String> {
        Ok(Self {
            config: Mutex::new(config::load(&database)?),
            database,
            mutation: Mutex::new(()),
        })
    }

    pub fn persist(&self, config: &config::AppConfig) -> Result<(), String> {
        storage::config::save(&self.database, config)
    }

    pub fn lock_mutation(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.mutation.lock().map_err(|_| "翻译设置锁已损坏".into())
    }
}
