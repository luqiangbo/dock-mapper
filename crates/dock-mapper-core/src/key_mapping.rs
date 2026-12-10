use crate::{
    admin, config,
    events::{DomainEvent, EventBus},
    legacy_key_mapping::{self, Preview},
    scancode_mapper, AppState, KeyMapping, SupportedKey,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScancodeMapState {
    NotApplied,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScancodeMapStatus {
    pub state: ScancodeMapState,
    pub backup_available: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct MappingStatus {
    pub state: &'static str,
    pub enabled: bool,
    pub rule_count: usize,
    pub error: Option<String>,
    pub legacy: Option<Preview>,
    pub registry_applied: bool,
    pub pending_restart: bool,
    pub pending_write: bool,
    pub draft_value: String,
}

pub fn get_supported_keys() -> Vec<SupportedKey> {
    crate::supported_keys()
        .into_iter()
        .filter(|key| scancode_mapper::scan_code(key.code).is_some())
        .collect()
}

pub fn get_key_mappings(state: &AppState) -> Result<Vec<KeyMapping>, String> {
    Ok(state
        .config
        .lock()
        .map_err(|_| "配置状态已损坏")?
        .key_mappings
        .clone())
}

fn owns_scancode_map(config: &config::AppConfig, legacy: &Preview) -> bool {
    match (&config.applied_scancode_map, &legacy.value) {
        (Some(applied), Some(current)) => applied == current,
        (None, None) => true,
        _ => false,
    }
}

fn draft_bytes(config: &config::AppConfig) -> Result<Vec<u8>, String> {
    scancode_mapper::encode(if config.key_mapping_enabled {
        &config.key_mappings
    } else {
        &[]
    })
}

fn draft_pending(config: &config::AppConfig, preview: &Preview) -> Result<bool, String> {
    let encoded = draft_bytes(config)?;
    if !preview.present && encoded == scancode_mapper::encode(&[])? {
        return Ok(false);
    }
    Ok(scancode_mapper::backup_encode(Some(&encoded)) != preview.value)
}

pub fn notify(state: &AppState, events: &EventBus) {
    legacy_key_mapping::invalidate_preview();
    let enabled = state
        .config
        .lock()
        .map(|cfg| cfg.key_mapping_enabled)
        .unwrap_or(true);
    events.publish(DomainEvent::KeyMappingChanged { enabled });
}

pub fn mapping_status(state: &AppState, force: bool) -> Result<MappingStatus, String> {
    let _mutation = state.lock_mutation()?;
    let config = state.config.lock().map_err(|_| "配置状态已损坏")?.clone();
    let (legacy, error) = match legacy_key_mapping::preview_cached(&state.config_path, force) {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error)),
    };
    let registry_applied = legacy
        .as_ref()
        .is_some_and(|p| p.present && owns_scancode_map(&config, p));
    let pending_write = legacy
        .as_ref()
        .map(|p| draft_pending(&config, p))
        .transpose()?
        .unwrap_or(false);
    let pending_restart = legacy.as_ref().is_some_and(|p| p.waiting_restart);
    let mode = if error.is_some() {
        "error"
    } else if legacy
        .as_ref()
        .is_some_and(|p| p.present && !registry_applied)
    {
        "legacy_blocked"
    } else if pending_write {
        "pending_write"
    } else if pending_restart {
        "restart_required"
    } else if !config.key_mapping_enabled {
        "paused"
    } else if config.key_mappings.iter().all(|rule| !rule.enabled) {
        "no_rules"
    } else {
        "running"
    };
    Ok(MappingStatus {
        state: mode,
        enabled: config.key_mapping_enabled,
        rule_count: config.key_mappings.iter().filter(|rule| rule.enabled).count(),
        error,
        legacy,
        registry_applied,
        pending_restart,
        pending_write,
        draft_value: scancode_mapper::backup_encode(Some(&draft_bytes(&config)?))
            .unwrap_or_default(),
    })
}

fn change(
    state: &AppState,
    events: &EventBus,
    edit: impl FnOnce(&mut config::AppConfig),
) -> Result<(), String> {
    let _mutation = state.lock_mutation()?;
    if state.admin_operation_in_progress.load(Ordering::Acquire) {
        return Err("遗留映射清理进行中，请稍候".into());
    }
    let mut next = state.config.lock().map_err(|_| "配置状态已损坏")?.clone();
    edit(&mut next);
    config::save(&state.config_path, &next)?;
    *state.config.lock().map_err(|_| "配置状态已损坏")? = next;
    drop(_mutation);
    notify(state, events);
    Ok(())
}

pub fn sync_key_mappings(
    state: &AppState,
    events: &EventBus,
    mappings: Vec<KeyMapping>,
) -> Result<(), String> {
    scancode_mapper::validate_rules(&mappings)?;
    change(state, events, |config| config.key_mappings = mappings)
}

pub fn set_key_mapping_enabled(
    state: &AppState,
    events: &EventBus,
    enabled: bool,
) -> Result<(), String> {
    change(state, events, |config| config.key_mapping_enabled = enabled)
}

pub fn toggle_mapping(state: &AppState, events: &EventBus) -> Result<bool, String> {
    let mut next_val = true;
    change(state, events, |config| {
        config.key_mapping_enabled = !config.key_mapping_enabled;
        next_val = config.key_mapping_enabled;
    })?;
    Ok(next_val)
}

pub fn apply_scancode_map_blocking(
    state: &AppState,
    events: &EventBus,
    expected_value: Option<String>,
    expected_draft: String,
) -> Result<(), String> {
    let encoded_b64 = {
        let _mutation = state.lock_mutation()?;
        if state.admin_operation_in_progress.load(Ordering::Acquire) {
            return Err("管理员操作进行中，请稍候".into());
        }
        let config = state.config.lock().map_err(|_| "配置状态已损坏")?.clone();
        let encoded =
            scancode_mapper::backup_encode(Some(&draft_bytes(&config)?)).unwrap_or_default();
        if encoded != expected_draft {
            return Err("待写入规则已变化，请刷新后重新确认".into());
        }
        legacy_key_mapping::prepare_apply(
            &state.config_path,
            scancode_mapper::backup_decode(expected_value.as_deref())?.as_deref(),
        )?;
        state
            .admin_operation_in_progress
            .store(true, Ordering::Release);
        encoded
    };
    let action = admin::AdminAction::ApplyScancodeMap {
        encoded: encoded_b64,
        expected_value,
    };
    let result = admin::invoke_helper(action);
    {
        let _mutation = state.lock_mutation()?;
        state
            .admin_operation_in_progress
            .store(false, Ordering::Release);
        if let Ok(config) = config::load_for_mutation(&state.config_path) {
            *state.config.lock().map_err(|_| "配置状态已损坏")? = config;
        }
    }
    notify(state, events);
    result.map(|_| ())
}

pub fn clear_legacy_key_mappings_blocking(
    state: &AppState,
    events: &EventBus,
    expected_value: Option<String>,
) -> Result<(), String> {
    {
        let _mutation = state.lock_mutation()?;
        if state.admin_operation_in_progress.load(Ordering::Acquire) {
            return Err("已有管理员操作正在进行".into());
        }
        let expected = scancode_mapper::backup_decode(expected_value.as_deref())?;
        legacy_key_mapping::prepare_clear(&state.config_path, expected.as_deref())?;
        state
            .admin_operation_in_progress
            .store(true, Ordering::Release);
    }
    let result = admin::invoke_helper(admin::AdminAction::ClearLegacy { expected_value });
    {
        let _mutation = state.lock_mutation()?;
        state
            .admin_operation_in_progress
            .store(false, Ordering::Release);
        if let Ok(config) = config::load_for_mutation(&state.config_path) {
            *state.config.lock().map_err(|_| "配置状态已损坏")? = config;
        }
    }
    notify(state, events);
    result.map(|_| ())
}
