use app_ui::services::{DesktopPetBridge, DesktopPetSnapshot};
use ocr_translate::TranslationService;
use platform_win32::desktop_pet::{DesktopPet, Spec, Status, Suspension};
use std::sync::Arc;
use storage::{desktop_pet::DesktopPetConfig, settings::LocalStorage};

pub struct LocalDesktopPetBridge {
    runtime: Result<DesktopPet, String>,
    translation: Arc<TranslationService>,
}
fn spec(c: &DesktopPetConfig) -> Spec {
    Spec {
        enabled: c.enabled,
        size: c.size,
        replace_pointer: c.replace_pointer,
        weather: c.weather.as_u8(),
        hide_on_capture: c.hide_on_capture,
        pet_zone_percent: c.pet_zone_percent,
    }
}
impl LocalDesktopPetBridge {
    pub fn new(storage: &LocalStorage, translation: Arc<TranslationService>) -> Self {
        Self {
            runtime: DesktopPet::start(storage.root.join("desktop-pet/runtime")),
            translation,
        }
    }
    pub fn restore_saved(&self) -> Result<(), String> {
        let config = self.snapshot()?.config;
        if config.enabled {
            self.runtime
                .as_ref()
                .map_err(Clone::clone)?
                .apply(spec(&config))?;
        }
        Ok(())
    }

    pub fn sync_runtime(&self, config: &DesktopPetConfig) -> Result<(), String> {
        let mut normalized = config.clone();
        normalized.normalize();
        match &self.runtime {
            Ok(runtime) => runtime.apply(spec(&normalized)),
            Err(e) if normalized.enabled => Err(e.clone()),
            Err(_) => Ok(()),
        }
    }
}
impl DesktopPetBridge for LocalDesktopPetBridge {
    fn snapshot(&self) -> Result<DesktopPetSnapshot, String> {
        let mut config = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置锁损坏")?
            .desktop_pet
            .clone();
        config.normalize();
        let status = match &self.runtime {
            Ok(r) => r.status(),
            Err(e) => Status {
                error: Some(e.clone()),
                ..Default::default()
            },
        };
        Ok(DesktopPetSnapshot { config, status })
    }
    fn apply(&self, mut next: DesktopPetConfig) -> Result<(), String> {
        next.normalize();
        let _mutation = self.translation.lock_mutation()?;
        let previous = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置锁损坏")?
            .clone();
        match &self.runtime {
            Ok(runtime) => runtime.apply(spec(&next))?,
            Err(e) if next.enabled => return Err(e.clone()),
            Err(_) => {}
        }
        let mut updated = previous.clone();
        updated.desktop_pet = next;
        if let Err(error) = self.translation.persist(&updated) {
            if let Ok(runtime) = &self.runtime {
                if let Err(rollback) = runtime.apply(spec(&previous.desktop_pet)) {
                    return Err(format!("{error}；运行状态回滚失败：{rollback}"));
                }
            }
            return Err(error);
        }
        *self.translation.config.lock().map_err(|_| "配置锁损坏")? = updated;
        Ok(())
    }
    fn suspend(&self, reason: &str) -> Result<Suspension, String> {
        match &self.runtime {
            Ok(runtime) => runtime.suspend(reason),
            Err(_) => Ok(Suspension::inactive()),
        }
    }
}
