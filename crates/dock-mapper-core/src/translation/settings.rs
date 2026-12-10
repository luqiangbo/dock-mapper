use serde::{Deserialize, Deserializer, Serialize};

pub const CURRENT_FORMAT_VERSION: u8 = 2;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Baidu,
    Deepl,
    Openai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawSavedProvider {
    Known(Provider),
    Legacy,
}

impl Default for RawSavedProvider {
    fn default() -> Self {
        Self::Known(Provider::Baidu)
    }
}

fn deserialize_raw_provider<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<RawSavedProvider, D::Error> {
    Ok(match String::deserialize(deserializer)?.as_str() {
        "baidu" => RawSavedProvider::Known(Provider::Baidu),
        "deepl" => RawSavedProvider::Known(Provider::Deepl),
        "openai" => RawSavedProvider::Known(Provider::Openai),
        _ => RawSavedProvider::Legacy,
    })
}

fn serialize_raw_provider<S: serde::Serializer>(
    value: &RawSavedProvider,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        RawSavedProvider::Known(provider) => provider.serialize(serializer),
        RawSavedProvider::Legacy => Provider::Baidu.serialize(serializer),
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Auto,
    #[default]
    Zh,
    En,
    Ja,
    Ko,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TranslationConfig {
    pub format_version: u8,
    #[serde(
        rename = "provider",
        serialize_with = "serialize_raw_provider",
        deserialize_with = "deserialize_raw_provider"
    )]
    raw_provider: RawSavedProvider,
    #[serde(skip)]
    pub provider: Provider,
    pub source: Language,
    pub target: Language,
    pub deepl_free: bool,
    pub baidu_app_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub custom_glossary: String,
    pub baidu_verified: bool,
    pub deepl_verified: bool,
    pub openai_verified: bool,
    pub baidu_key: Option<String>,
    pub deepl_key: Option<String>,
    pub openai_key: Option<String>,
    #[serde(rename = "deeplKeyEncrypted", skip_serializing)]
    legacy_deepl_key_encrypted: Option<String>,
    #[serde(skip)]
    pub format_warning: Option<String>,
}

impl std::fmt::Debug for TranslationConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TranslationConfig")
            .field("format_version", &self.format_version)
            .field("provider", &self.provider)
            .field("source", &self.source)
            .field("target", &self.target)
            .field("baidu_key_configured", &self.baidu_key.is_some())
            .field("deepl_key_configured", &self.deepl_key.is_some())
            .field("openai_key_configured", &self.openai_key.is_some())
            .field("openai_model", &self.openai_model)
            .finish_non_exhaustive()
    }
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            format_version: CURRENT_FORMAT_VERSION,
            raw_provider: RawSavedProvider::Known(Provider::Baidu),
            provider: Provider::Baidu,
            source: Language::Auto,
            target: Language::Zh,
            deepl_free: true,
            baidu_app_id: String::new(),
            openai_base_url: String::new(),
            openai_model: String::new(),
            custom_glossary: String::new(),
            baidu_verified: false,
            deepl_verified: false,
            openai_verified: false,
            baidu_key: None,
            deepl_key: None,
            openai_key: None,
            legacy_deepl_key_encrypted: None,
            format_warning: None,
        }
    }
}

impl TranslationConfig {
    /// Inspects a freshly deserialized config without carrying legacy decryption/migration baggage.
    /// When an incompatible or outdated format is detected, keeps runtime fields safe and surfaces
    /// an explicit warning so the user can reset with one click.
    pub(crate) fn inspect_loaded_format(&mut self) {
        let mut warning_reasons: Vec<&'static str> = Vec::new();
        match self.raw_provider {
            RawSavedProvider::Known(provider) => self.provider = provider,
            RawSavedProvider::Legacy => {
                self.provider = Provider::Baidu;
                self.raw_provider = RawSavedProvider::Known(Provider::Baidu);
                warning_reasons.push("包含已下线的旧翻译服务选项");
            }
        }
        if self.legacy_deepl_key_encrypted.take().is_some() {
            warning_reasons.push("包含旧版加密凭据字段");
        }
        if !self.openai_base_url.trim().is_empty()
            && super::openai::validate_base_url(&self.openai_base_url).is_err()
        {
            self.openai_base_url.clear();
            self.openai_verified = false;
            warning_reasons.push("包含不再支持的大模型接口地址");
        }
        if warning_reasons.is_empty() {
            self.format_version = CURRENT_FORMAT_VERSION;
            self.format_warning = None;
        } else {
            self.format_warning = Some(format!(
                "检测到旧版本或不兼容的翻译配置（{}），点击「一键重置」即可清理并重新配置。",
                warning_reasons.join("、")
            ));
        }
    }

    fn set_provider(&mut self, provider: Provider) {
        self.provider = provider;
        self.raw_provider = RawSavedProvider::Known(provider);
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub provider: Provider,
    pub source: Language,
    pub target: Language,
    pub deepl_free: bool,
    pub baidu_app_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub custom_glossary: String,
    pub baidu_verified: bool,
    pub deepl_verified: bool,
    pub openai_verified: bool,
    pub baidu_key_configured: bool,
    pub deepl_key_configured: bool,
    pub openai_key_configured: bool,
    pub format_warning: Option<String>,
}

impl From<&TranslationConfig> for SettingsView {
    fn from(config: &TranslationConfig) -> Self {
        Self {
            provider: config.provider,
            source: config.source,
            target: config.target,
            deepl_free: config.deepl_free,
            baidu_app_id: config.baidu_app_id.clone(),
            openai_base_url: config.openai_base_url.clone(),
            openai_model: config.openai_model.clone(),
            custom_glossary: config.custom_glossary.clone(),
            baidu_verified: config.baidu_verified,
            deepl_verified: config.deepl_verified,
            openai_verified: config.openai_verified,
            baidu_key_configured: config.baidu_key.is_some(),
            deepl_key_configured: config.deepl_key.is_some(),
            openai_key_configured: config.openai_key.is_some(),
            format_warning: config.format_warning.clone(),
        }
    }
}

// None preserves the stored key; an empty string explicitly clears it.
// No Debug implementation: drafts contain user credentials.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDraft {
    #[serde(default)]
    pub reset: bool,
    pub provider: Provider,
    pub source: Language,
    pub target: Language,
    pub deepl_free: bool,
    pub baidu_app_id: String,
    #[serde(default)]
    pub openai_base_url: String,
    #[serde(default)]
    pub openai_model: String,
    #[serde(default)]
    pub custom_glossary: String,
    pub baidu_key: Option<String>,
    pub deepl_key: Option<String>,
    #[serde(default)]
    pub openai_key: Option<String>,
}

fn update_key(current: &Option<String>, value: &Option<String>) -> Result<Option<String>, String> {
    match value {
        None => Ok(current.clone()),
        Some(value) if value.trim().is_empty() => Ok(None),
        Some(value) => {
            let value = value.trim();
            if value.len() > 4096 || value.chars().any(char::is_control) {
                return Err("API Key 格式无效".into());
            }
            Ok(Some(value.into()))
        }
    }
}

pub fn apply(
    current: &TranslationConfig,
    draft: SettingsDraft,
) -> Result<TranslationConfig, String> {
    if draft.reset {
        return Ok(TranslationConfig::default());
    }
    validate_pair(draft.provider, draft.source, draft.target)?;
    let app_id = draft.baidu_app_id.trim();
    if draft.provider == Provider::Baidu
        && (app_id.len() > 64 || !app_id.chars().all(|c| c.is_ascii_digit()))
    {
        return Err("百度 App ID 应为数字，请从开放平台复制".into());
    }
    let openai_base_url = draft.openai_base_url.trim().trim_end_matches('/');
    let openai_model = draft.openai_model.trim();
    if draft.provider == Provider::Openai {
        if !openai_base_url.is_empty() {
            super::openai::validate_base_url(openai_base_url)?;
        }
        if openai_model.len() > 256 || openai_model.chars().any(char::is_control) {
            return Err("大模型名称格式无效".into());
        }
    }
    let custom_glossary = draft.custom_glossary.replace("\r\n", "\n");
    if custom_glossary.chars().count() > 4000 {
        return Err("自定义术语表不能超过 4,000 字符".into());
    }
    let mut next = current.clone();
    next.format_version = CURRENT_FORMAT_VERSION;
    next.legacy_deepl_key_encrypted = None;
    next.format_warning = None;
    next.set_provider(draft.provider);
    next.source = draft.source;
    next.target = draft.target;
    next.deepl_free = draft.deepl_free;
    next.baidu_app_id = app_id.into();
    next.openai_base_url = openai_base_url.into();
    next.openai_model = openai_model.into();
    next.custom_glossary = custom_glossary;
    next.baidu_key = update_key(&next.baidu_key, &draft.baidu_key)?;
    next.deepl_key = update_key(&next.deepl_key, &draft.deepl_key)?;
    next.openai_key = update_key(&next.openai_key, &draft.openai_key)?;
    next.baidu_verified = (current.baidu_verified
        && current.baidu_app_id == next.baidu_app_id
        && current.baidu_key == next.baidu_key)
        || tested(&next, Provider::Baidu);
    next.deepl_verified = (current.deepl_verified
        && current.deepl_free == next.deepl_free
        && current.deepl_key == next.deepl_key)
        || tested(&next, Provider::Deepl);
    next.openai_verified = (current.openai_verified
        && current.openai_base_url == next.openai_base_url
        && current.openai_model == next.openai_model
        && current.openai_key == next.openai_key)
        || tested(&next, Provider::Openai);
    Ok(next)
}

impl Provider {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Baidu => "百度翻译",
            Self::Deepl => "DeepL",
            Self::Openai => "大模型 (OpenAI 兼容)",
        }
    }
}

pub(super) fn validate_pair(
    _provider: Provider,
    _source: Language,
    target: Language,
) -> Result<(), String> {
    if target == Language::Auto {
        return Err("请选择目标语言".into());
    }
    Ok(())
}

// Only fingerprints of successful requests are retained; no text or credentials are cached.
static TESTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
fn fingerprint(config: &TranslationConfig, provider: Provider) -> String {
    let values = match provider {
        Provider::Baidu => serde_json::json!(["baidu", config.baidu_app_id, config.baidu_key]),
        Provider::Deepl => serde_json::json!(["deepl", config.deepl_free, config.deepl_key]),
        Provider::Openai => serde_json::json!([
            "openai",
            config.openai_base_url,
            config.openai_model,
            config.openai_key
        ]),
    };
    format!("{:x}", md5::compute(values.to_string().as_bytes()))
}
fn tested(config: &TranslationConfig, provider: Provider) -> bool {
    TESTED
        .lock()
        .map(|values| values.contains(&fingerprint(config, provider)))
        .unwrap_or(false)
}
pub(super) fn remember_test(config: &TranslationConfig) {
    if let Ok(mut values) = TESTED.lock() {
        let value = fingerprint(config, config.provider);
        if !values.contains(&value) {
            if values.len() >= 256 {
                values.remove(0);
            }
            values.push(value);
        }
    }
}
pub(super) fn parse_glossary_entries(raw: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let split = trimmed
            .split_once('=')
            .or_else(|| trimmed.split_once('＝'))
            .or_else(|| trimmed.split_once("->"))
            .or_else(|| trimmed.split_once('→'));
        if let Some((src, dst)) = split {
            let src = src.trim();
            let dst = dst.trim();
            if !src.is_empty() && !dst.is_empty() {
                entries.push((src.to_string(), dst.to_string()));
                if entries.len() >= 100 {
                    break;
                }
            }
        }
    }
    entries
}

pub(super) fn verified(config: &TranslationConfig, provider: Provider) -> bool {
    match provider {
        Provider::Baidu => config.baidu_verified,
        Provider::Deepl => config.deepl_verified,
        Provider::Openai => config.openai_verified,
    }
}
