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
