use super::key_mapping_runtime::{Runtime, engine};
use crate::{KeyMapping, events::EventBus};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScancodeMapState {
    NotApplied,
    PendingRestart,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScancodeMapStatus {
    pub state: ScancodeMapState,
    pub backup_available: bool,
}
#[derive(Default)]
pub struct KeyMappingService {
    pub runtime: Runtime,
}
impl KeyMappingService {
    pub fn configure(
        &self,
        events: &EventBus,
        mappings: &[KeyMapping],
        enabled: bool,
    ) -> Result<(), String> {
        let rules = engine::rules(mappings)?;
        self.runtime
            .configure(events, if enabled { rules } else { Default::default() })?;
        events.send(crate::events::AppEvent::KeyMappingChanged);
        Ok(())
    }
    pub fn stop(&self) {
        self.runtime.stop();
    }
}
impl Drop for KeyMappingService {
    fn drop(&mut self) {
        self.runtime.stop();
    }
}
