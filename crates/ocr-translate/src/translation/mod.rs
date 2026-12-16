mod blocks;
mod openai;
mod providers;
pub mod screenshot;
pub mod settings;
#[cfg(test)]
mod tests;

use crate::AppState;
use serde::{Deserialize, Serialize};
use settings::{Language, Provider, SettingsDraft, SettingsView, TranslationConfig};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationRequest {
    pub text: String,
    pub provider: Provider,
    pub source: Language,
    pub target: Language,
}

fn snapshot(state: &AppState) -> Result<TranslationConfig, String> {
    Ok(state
        .config
        .lock()
        .map_err(|_| "配置状态已损坏")?
        .translation_config
        .clone())
}

pub fn get_translation_settings(state: &AppState) -> Result<SettingsView, String> {
    Ok(SettingsView::from(&snapshot(&state)?))
}

pub(crate) fn save_settings(
    state: &AppState,
    draft: SettingsDraft,
) -> Result<SettingsView, String> {
    let _mutation = state.lock_mutation()?;
    let mut next = state.config.lock().map_err(|_| "配置状态已损坏")?.clone();
    if draft.reset {
        next.translation_config = TranslationConfig::default();
    } else {
        next.translation_config = settings::apply(&next.translation_config, draft)?;
    }
    crate::config::save(&state.config_path, &next)?;
    let result = SettingsView::from(&next.translation_config);
    *state.config.lock().map_err(|_| "配置状态已损坏")? = next;
    Ok(result)
}

pub fn update_translation_settings(
    state: &AppState,
    draft: SettingsDraft,
) -> Result<SettingsView, String> {
    let result = save_settings(&state, draft)?;
    Ok(result)
}

pub async fn translate_text(
    state: &AppState,
    request: TranslationRequest,
) -> Result<String, String> {
    let config = snapshot(&state)?;
    if !settings::is_ready(&config, request.provider) {
        return Err("当前翻译引擎尚未配置完整凭据，请先在「翻译设置」填写并测试".into());
    }
    providers::translate(&config, request).await
}

pub async fn test_translation_service(
    state: &AppState,
    draft: SettingsDraft,
    text: String,
) -> Result<String, String> {
    let mut config = settings::apply(&snapshot(&state)?, draft)?;
    let request = trial_request(&config, text)?;
    let result = providers::translate(&config, request).await?;
    if result.trim().is_empty() {
        return Err("翻译服务返回了空译文".into());
    }
    settings::remember_test(&config);
    let verified_provider = config.provider;
    settings::mark_verified(&mut config, verified_provider);
    if let Ok(_mutation) = state.lock_mutation() {
        if let Ok(mut guard) = state.config.lock() {
            let mut next = guard.clone();
            next.translation_config = config;
            let _ = crate::config::save(&state.config_path, &next);
            *guard = next;
        }
    }
    Ok(result)
}

fn trial_request(config: &TranslationConfig, text: String) -> Result<TranslationRequest, String> {
    if text.trim().is_empty() {
        return Err("请输入需要测试的文字".into());
    }
    if text.chars().count() > 5000 {
        return Err("测试文本超过 5,000 字符，请缩短后重试".into());
    }
    settings::validate_pair(config.provider, config.source, config.target)?;
    Ok(TranslationRequest {
        text,
        provider: config.provider,
        source: config.source,
        target: config.target,
    })
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationBlock {
    pub id: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_source: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockTranslationRequest {
    pub blocks: Vec<TranslationBlock>,
    pub provider: Provider,
    pub source: Language,
    pub target: Language,
}

pub async fn translate_ocr_blocks(
    state: &AppState,
    request: BlockTranslationRequest,
) -> Result<Vec<TranslationBlock>, String> {
    let config = snapshot(&state)?;
    if !settings::is_ready(&config, request.provider) {
        return Err("当前翻译引擎尚未配置完整凭据，请先在「翻译设置」填写并测试".into());
    }
    blocks::translate_many(&config, request).await
}
