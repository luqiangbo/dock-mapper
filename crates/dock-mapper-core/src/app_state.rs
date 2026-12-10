use crate::{config, history, image_store, widget_layout};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

pub struct AppState {
    pub config: Mutex<config::AppConfig>,
    pub images: image_store::ImageStore,
    pub history: Arc<history::HistoryStore>,
    pub config_path: PathBuf,
    pub widget_layout: Mutex<widget_layout::WidgetLayoutController>,
    pub mutation_lock: Mutex<()>,
    pub reset_pending: AtomicBool,
    pub admin_operation_in_progress: AtomicBool,
}

impl AppState {
    pub fn new(
        config: config::AppConfig,
        config_path: PathBuf,
        history: Arc<history::HistoryStore>,
    ) -> Self {
        Self {
            config: Mutex::new(config),
            images: image_store::ImageStore::default(),
            history,
            config_path,
            widget_layout: Mutex::new(widget_layout::WidgetLayoutController::default()),
            mutation_lock: Mutex::new(()),
            reset_pending: AtomicBool::new(false),
            admin_operation_in_progress: AtomicBool::new(false),
        }
    }

    pub fn lock_mutation(&self) -> Result<MutexGuard<'_, ()>, String> {
        let guard = self.mutation_lock.lock().map_err(|_| "配置写入锁已损坏")?;
        if self.reset_pending.load(Ordering::Acquire) {
            return Err("设置已恢复，请重启应用后再修改".into());
        }
        Ok(guard)
    }

    pub fn persist_config(&self) -> Result<(), String> {
        let config = self
            .config
            .lock()
            .map_err(|_| "配置状态已损坏".to_string())?
            .clone();
        config::save(&self.config_path, &config)
    }

    /// Transactional config update: acquires `lock_mutation`, clones latest config,
    /// applies `edit`, atomically persists to disk FIRST, and only commits to memory on success.
    pub fn mutate_config<F, R>(&self, edit: F) -> Result<R, String>
    where
        F: FnOnce(&mut config::AppConfig) -> Result<R, String>,
    {
        let _mutation = self.lock_mutation()?;
        let mut next = self
            .config
            .lock()
            .map_err(|_| "配置状态已损坏".to_string())?
            .clone();
        let output = edit(&mut next)?;
        config::save(&self.config_path, &next)?;
        *self
            .config
            .lock()
            .map_err(|_| "配置状态已损坏".to_string())? = next;
        Ok(output)
    }

    /// Resets user preferences & translation credentials to defaults while preserving
    /// system ScancodeMap recovery metadata and installation identity.
    pub fn reset_to_defaults_preserving_recovery(&self) -> Result<config::AppConfig, String> {
        self.mutate_config(|cfg| {
            let mut fresh = config::AppConfig::default();
            fresh.widget_config.normalize();
            fresh.settings_reset_revision = cfg.settings_reset_revision.saturating_add(1);
            fresh.installation_id = cfg.installation_id.clone();
            fresh.defaults_build_id = cfg.defaults_build_id.clone();
            fresh.scancode_map_backup = cfg.scancode_map_backup.clone();
            fresh.applied_scancode_map = cfg.applied_scancode_map.clone();
            fresh.scancode_write_boot = cfg.scancode_write_boot;
            *cfg = fresh.clone();
            Ok(fresh)
        })
    }
}

pub fn persist(state: &AppState) -> Result<(), String> {
    state.persist_config()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dockmapper-appstate-{name}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mutate_config_preserves_memory_when_disk_save_fails() {
        let root = test_temp_dir("mutate-config-fail");
        // Point config_path at an existing directory so atomic save fails deterministically
        let bad_path = root.join("config-is-dir");
        std::fs::create_dir_all(&bad_path).unwrap();
        let history = Arc::new(history::HistoryStore::new(root.join("history")).unwrap());
        let state = AppState::new(config::AppConfig::default(), bad_path, history);

        let res = state.mutate_config(|c| {
            c.minimize_to_tray = false;
            Ok(())
        });
        assert!(res.is_err());
        assert!(
            state.config.lock().unwrap().minimize_to_tray,
            "failed disk write must not corrupt in-memory config"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reset_preserves_scancode_recovery_and_increments_revision() {
        let root = test_temp_dir("reset-preserve");
        let cfg_path = root.join("config.json");
        let history = Arc::new(history::HistoryStore::new(root.join("history")).unwrap());
        let mut init = config::AppConfig::default();
        init.minimize_to_tray = false;
        init.scancode_map_backup = Some("00000000".into());
        init.applied_scancode_map = Some("11111111".into());
        init.installation_id = Some("inst-42".into());
        let state = AppState::new(init, cfg_path, history);

        let fresh = state.reset_to_defaults_preserving_recovery().unwrap();
        assert!(fresh.minimize_to_tray);
        assert_eq!(fresh.settings_reset_revision, 1);
        assert_eq!(fresh.scancode_map_backup.as_deref(), Some("00000000"));
        assert_eq!(fresh.applied_scancode_map.as_deref(), Some("11111111"));
        assert_eq!(fresh.installation_id.as_deref(), Some("inst-42"));
        let _ = std::fs::remove_dir_all(root);
    }
}
