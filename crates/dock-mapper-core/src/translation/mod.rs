mod blocks;
mod openai;
mod providers;
pub mod settings;
#[cfg(test)]
mod tests;

use crate::{
    AppState,
    events::{DomainEvent, EventBus},
};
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

/// Frozen credentials, service and languages for one user-confirmed input.
#[derive(Clone)]
pub struct TranslationSnapshot {
    config: TranslationConfig,
}
impl TranslationSnapshot {
    pub fn capture(state: &AppState) -> Result<Self, String> {
        Ok(Self {
            config: snapshot(state)?,
        })
    }
    pub fn provider(&self) -> Provider {
        self.config.provider
    }
    pub fn source(&self) -> Language {
        self.config.source
    }
    pub fn target(&self) -> Language {
        self.config.target
    }
    pub fn disclosure(&self) -> String {
        let provider = match self.provider() {
            Provider::Baidu => "百度翻译",
            Provider::Deepl => "DeepL",
            Provider::Openai => "已配置的 OpenAI 兼容服务",
        };
        format!(
            "在线翻译仅发送 OCR/编辑文字给 {provider}（{:?} → {:?}），不发送图片",
            self.source(),
            self.target()
        )
    }
    pub async fn text(&self, text: String) -> Result<String, String> {
        if !settings::verified(&self.config, self.provider()) {
            return Err("请先在翻译设置中测试并保存此服务".into());
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            providers::translate(
                &self.config,
                TranslationRequest {
                    text,
                    provider: self.provider(),
                    source: self.source(),
                    target: self.target(),
                },
            ),
        )
        .await
        .map_err(|_| "翻译超时，请重试（原文保留）".to_string())?
    }
    pub async fn blocks(
        &self,
        blocks: Vec<TranslationBlock>,
    ) -> Result<Vec<TranslationBlock>, String> {
        if !settings::verified(&self.config, self.provider()) {
            return Err("请先在翻译设置中测试并保存此服务".into());
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            blocks::translate_many(
                &self.config,
                BlockTranslationRequest {
                    blocks,
                    provider: self.provider(),
                    source: self.source(),
                    target: self.target(),
                },
            ),
        )
        .await
        .map_err(|_| "翻译超时，请重试（原文保留）".to_string())?
    }
}

pub fn get_translation_settings(state: &AppState) -> Result<SettingsView, String> {
    Ok(SettingsView::from(&snapshot(state)?))
}

pub fn save_settings(state: &AppState, draft: SettingsDraft) -> Result<SettingsView, String> {
    let _mutation = state.lock_mutation()?;
    let mut next = state.config.lock().map_err(|_| "配置状态已损坏")?.clone();
    if draft.reset {
        next.translation_config = TranslationConfig::default();
    } else {
        let previous_provider = next.translation_config.provider;
        next.translation_config = settings::apply(&next.translation_config, draft)?;
        if !settings::verified(&next.translation_config, next.translation_config.provider) {
            next.translation_config.provider = previous_provider;
        }
    }
    crate::config::save(&state.config_path, &next)?;
    let result = SettingsView::from(&next.translation_config);
    *state.config.lock().map_err(|_| "配置状态已损坏")? = next;
    Ok(result)
}

pub fn update_translation_settings(
    state: &AppState,
    events: &EventBus,
    draft: SettingsDraft,
) -> Result<SettingsView, String> {
    let result = save_settings(state, draft)?;
    events.publish(DomainEvent::TranslationSettingsChanged);
    Ok(result)
}

pub async fn translate_text(
    state: &AppState,
    request: TranslationRequest,
) -> Result<String, String> {
    let config = snapshot(state)?;
    if !settings::verified(&config, request.provider) {
        return Err("请先在翻译设置中测试并保存此服务".into());
    }
    providers::translate(&config, request).await
}

pub async fn test_translation_service(
    state: &AppState,
    draft: SettingsDraft,
    text: String,
) -> Result<String, String> {
    let config = settings::apply(&snapshot(state)?, draft)?;
    let request = trial_request(&config, text)?;
    let result = providers::translate(&config, request).await?;
    if result.trim().is_empty() {
        return Err("翻译服务返回了空译文".into());
    }
    settings::remember_test(&config);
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
    let config = snapshot(state)?;
    if !settings::verified(&config, request.provider) {
        return Err("请先在翻译设置中测试并保存此服务".into());
    }
    blocks::translate_many(&config, request).await
}
