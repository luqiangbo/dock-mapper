use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub const CURRENT_FORMAT_VERSION: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenAiPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub tag: &'static str,
    pub summary: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub console_url: &'static str,
    pub console_label: &'static str,
}

pub const BAIDU_CONSOLE_URL: &str = "https://fanyi-api.baidu.com/manage/developer";
pub const BAIDU_CONSOLE_LABEL: &str = "打开百度翻译开放平台";
pub const DEEPL_CONSOLE_URL: &str = "https://www.deepl.com/pro-api";
pub const DEEPL_CONSOLE_LABEL: &str = "打开 DeepL API 官网";
pub const BING_CONSOLE_URL: &str = "https://www.bing.com/translator";
pub const BING_CONSOLE_LABEL: &str = "了解必应翻译";
pub const NIUTRANS_CONSOLE_URL: &str = "https://niutrans.com/cloud/account_info/info";
pub const NIUTRANS_CONSOLE_LABEL: &str = "打开小牛翻译控制台";
pub const VOLCENGINE_CONSOLE_URL: &str = "https://console.volcengine.com/iam/keymanage/";
pub const VOLCENGINE_CONSOLE_LABEL: &str = "打开火山引擎密钥管理";
pub const ALIYUN_CONSOLE_URL: &str = "https://ram.console.aliyun.com/manage/ak";
pub const ALIYUN_CONSOLE_LABEL: &str = "打开阿里云 AccessKey 管理";

pub const OPENAI_PRESETS: &[OpenAiPreset] = &[
    OpenAiPreset {
        id: "deepseek",
        label: "DeepSeek",
        tag: "性价比推荐",
        summary: "deepseek-chat · 英文文档与技术术语最准，国内直连稳定",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
        console_url: "https://platform.deepseek.com/api_keys",
        console_label: "打开 DeepSeek 控制台",
    },
    OpenAiPreset {
        id: "qwen",
        label: "通义千问",
        tag: "极速推荐",
        summary: "qwen-turbo · 阿里云百炼国内直连，响应极快",
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-turbo",
        console_url: "https://bailian.console.aliyun.com/?apiKey=1",
        console_label: "打开阿里云百炼控制台",
    },
    OpenAiPreset {
        id: "zhipu",
        label: "智谱 BigModel",
        tag: "国内免费",
        summary: "glm-4-flash · 国内直连免代理，官方免费调用",
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        model: "glm-4-flash",
        console_url: "https://open.bigmodel.cn/usercenter/apikeys",
        console_label: "打开智谱 API 控制台",
    },
    OpenAiPreset {
        id: "siliconflow",
        label: "硅基流动",
        tag: "免费可用",
        summary: "Qwen2.5-7B · 国内多模型聚合，支持免费小模型",
        base_url: "https://api.siliconflow.cn/v1",
        model: "Qwen/Qwen2.5-7B-Instruct",
        console_url: "https://cloud.siliconflow.cn/account/ak",
        console_label: "打开硅基流动控制台",
    },
    OpenAiPreset {
        id: "gemini",
        label: "Google Gemini",
        tag: "海外推荐",
        summary: "gemini-2.5-flash-lite · Google AI Studio OpenAI 兼容端点",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash-lite",
        console_url: "https://aistudio.google.com/apikey",
        console_label: "打开 Google AI Studio",
    },
    OpenAiPreset {
        id: "openrouter",
        label: "OpenRouter",
        tag: "免费通道",
        summary: "openrouter/free · 自动路由免费模型，零成本体验",
        base_url: "https://openrouter.ai/api/v1",
        model: "openrouter/free",
        console_url: "https://openrouter.ai/keys",
        console_label: "打开 OpenRouter Keys",
    },
    OpenAiPreset {
        id: "openai",
        label: "OpenAI",
        tag: "官方",
        summary: "gpt-4o-mini · OpenAI 官方接口",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        console_url: "https://platform.openai.com/api-keys",
        console_label: "打开 OpenAI 控制台",
    },
    OpenAiPreset {
        id: "custom",
        label: "自定义兼容",
        tag: "自定义",
        summary: "任意兼容 /chat/completions 的 HTTPS 大模型端点",
        base_url: "",
        model: "",
        console_url: "https://platform.deepseek.com/api_keys",
        console_label: "获取参考 API Key",
    },
];

pub fn find_openai_preset(id: &str) -> Option<&'static OpenAiPreset> {
    OPENAI_PRESETS.iter().find(|p| p.id == id)
}

pub fn infer_openai_preset_id(base_url: &str) -> &'static str {
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("deepseek") {
        "deepseek"
    } else if lower.contains("dashscope") {
        "qwen"
    } else if lower.contains("open.bigmodel.cn") {
        "zhipu"
    } else if lower.contains("siliconflow.cn") {
        "siliconflow"
    } else if lower.contains("generativelanguage.googleapis.com") {
        "gemini"
    } else if lower.contains("openrouter") {
        "openrouter"
    } else if lower.contains("api.openai.com") {
        "openai"
    } else {
        "custom"
    }
}

/// 返回指定翻译提供商与大模型预设（或 Base URL）对应的官方控制台按钮文案与 URL。
pub fn developer_console_url(
    provider: Provider,
    preset_id_or_base_url: &str,
) -> (&'static str, &'static str) {
    match provider {
        Provider::Bing => (BING_CONSOLE_LABEL, BING_CONSOLE_URL),
        Provider::Niutrans => (NIUTRANS_CONSOLE_LABEL, NIUTRANS_CONSOLE_URL),
        Provider::Volcengine => (VOLCENGINE_CONSOLE_LABEL, VOLCENGINE_CONSOLE_URL),
        Provider::Aliyun => (ALIYUN_CONSOLE_LABEL, ALIYUN_CONSOLE_URL),
        Provider::Baidu => (BAIDU_CONSOLE_LABEL, BAIDU_CONSOLE_URL),
        Provider::Deepl => (DEEPL_CONSOLE_LABEL, DEEPL_CONSOLE_URL),
        Provider::Openai => {
            let preset = find_openai_preset(preset_id_or_base_url)
                .or_else(|| find_openai_preset(infer_openai_preset_id(preset_id_or_base_url)))
                .unwrap_or(&OPENAI_PRESETS[0]);
            (preset.console_label, preset.console_url)
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpenAiProfile {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub verified: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiProfileView {
    pub base_url: String,
    pub model: String,
    pub key_configured: bool,
    pub verified: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Bing,
    Niutrans,
    Volcengine,
    Aliyun,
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
        Self::Known(Provider::Bing)
    }
}

fn deserialize_raw_provider<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<RawSavedProvider, D::Error> {
    Ok(match String::deserialize(deserializer)?.as_str() {
        "bing" => RawSavedProvider::Known(Provider::Bing),
        "niutrans" => RawSavedProvider::Known(Provider::Niutrans),
        "volcengine" => RawSavedProvider::Known(Provider::Volcengine),
        "aliyun" => RawSavedProvider::Known(Provider::Aliyun),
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
    pub volcengine_access_key: String,
    pub aliyun_access_key_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub active_openai_preset: String,
    pub openai_profiles: BTreeMap<String, OpenAiProfile>,
    pub custom_glossary: String,
    pub bing_verified: bool,
    pub niutrans_verified: bool,
    pub volcengine_verified: bool,
    pub aliyun_verified: bool,
    pub baidu_verified: bool,
    pub deepl_verified: bool,
    pub openai_verified: bool,
    pub niutrans_key: Option<String>,
    pub volcengine_secret_key: Option<String>,
    pub aliyun_access_key_secret: Option<String>,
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
            raw_provider: RawSavedProvider::Known(Provider::Bing),
            provider: Provider::Bing,
            source: Language::Auto,
            target: Language::Zh,
            deepl_free: true,
            baidu_app_id: String::new(),
            volcengine_access_key: String::new(),
            aliyun_access_key_id: String::new(),
            openai_base_url: String::new(),
            openai_model: String::new(),
            active_openai_preset: "deepseek".into(),
            openai_profiles: BTreeMap::new(),
            custom_glossary: String::new(),
            bing_verified: false,
            niutrans_verified: false,
            volcengine_verified: false,
            aliyun_verified: false,
            baidu_verified: false,
            deepl_verified: false,
            openai_verified: false,
            niutrans_key: None,
            volcengine_secret_key: None,
            aliyun_access_key_secret: None,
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
        if self.active_openai_preset.trim().is_empty()
            || find_openai_preset(&self.active_openai_preset).is_none()
        {
            self.active_openai_preset = infer_openai_preset_id(&self.openai_base_url).into();
        }
        // 兼容旧配置：将顶级 openai_* 同步到对应预设档案中，确保切换预设不丢已有配置。
        if !self.openai_base_url.trim().is_empty()
            || !self.openai_model.trim().is_empty()
            || self.openai_key.is_some()
        {
            let pid = self.active_openai_preset.clone();
            self.openai_profiles.entry(pid).or_insert_with(|| OpenAiProfile {
                base_url: self.openai_base_url.clone(),
                model: self.openai_model.clone(),
                api_key: self.openai_key.clone(),
                verified: self.openai_verified,
            });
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

    /// 全局一键重置时使用：将默认翻译引擎与语言方向恢复为「必应免密（自动 → 中文）」，
    /// 同时保留用户已配置的第三方 API 密钥、预设档案与自定义术语表，避免误删资产。
    pub fn reset_preferences_preserving_credentials(&self) -> Self {
        let mut next = self.clone();
        next.format_version = CURRENT_FORMAT_VERSION;
        next.set_provider(Provider::Bing);
        next.source = Language::Auto;
        next.target = Language::Zh;
        next.deepl_free = true;
        next.format_warning = None;
        next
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
    pub volcengine_access_key: String,
    pub aliyun_access_key_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub active_openai_preset: String,
    pub openai_profiles: BTreeMap<String, OpenAiProfileView>,
    pub custom_glossary: String,
    pub bing_verified: bool,
    pub niutrans_verified: bool,
    pub volcengine_verified: bool,
    pub aliyun_verified: bool,
    pub baidu_verified: bool,
    pub deepl_verified: bool,
    pub openai_verified: bool,
    pub niutrans_key_configured: bool,
    pub volcengine_key_configured: bool,
    pub aliyun_key_configured: bool,
    pub baidu_key_configured: bool,
    pub deepl_key_configured: bool,
    pub openai_key_configured: bool,
    pub format_warning: Option<String>,
}

impl From<&TranslationConfig> for SettingsView {
    fn from(config: &TranslationConfig) -> Self {
        let active_preset = if find_openai_preset(&config.active_openai_preset).is_some() {
            config.active_openai_preset.clone()
        } else {
            infer_openai_preset_id(&config.openai_base_url).into()
        };
        let mut profiles = BTreeMap::new();
        for preset in OPENAI_PRESETS {
            if let Some(saved) = config.openai_profiles.get(preset.id) {
                profiles.insert(
                    preset.id.to_string(),
                    OpenAiProfileView {
                        base_url: if saved.base_url.trim().is_empty() {
                            preset.base_url.to_string()
                        } else {
                            saved.base_url.clone()
                        },
                        model: if saved.model.trim().is_empty() {
                            preset.model.to_string()
                        } else {
                            saved.model.clone()
                        },
                        key_configured: saved.api_key.is_some(),
                        verified: saved.verified,
                    },
                );
            } else {
                profiles.insert(
                    preset.id.to_string(),
                    OpenAiProfileView {
                        base_url: preset.base_url.to_string(),
                        model: preset.model.to_string(),
                        key_configured: false,
                        verified: false,
                    },
                );
            }
        }
        Self {
            provider: config.provider,
            source: config.source,
            target: config.target,
            deepl_free: config.deepl_free,
            baidu_app_id: config.baidu_app_id.clone(),
            volcengine_access_key: config.volcengine_access_key.clone(),
            aliyun_access_key_id: config.aliyun_access_key_id.clone(),
            openai_base_url: config.openai_base_url.clone(),
            openai_model: config.openai_model.clone(),
            active_openai_preset: active_preset,
            openai_profiles: profiles,
            custom_glossary: config.custom_glossary.clone(),
            bing_verified: config.bing_verified,
            niutrans_verified: config.niutrans_verified,
            volcengine_verified: config.volcengine_verified,
            aliyun_verified: config.aliyun_verified,
            baidu_verified: config.baidu_verified,
            deepl_verified: config.deepl_verified,
            openai_verified: config.openai_verified,
            niutrans_key_configured: config.niutrans_key.is_some(),
            volcengine_key_configured: config.volcengine_secret_key.is_some(),
            aliyun_key_configured: config.aliyun_access_key_secret.is_some(),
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
    pub volcengine_access_key: String,
    #[serde(default)]
    pub aliyun_access_key_id: String,
    #[serde(default)]
    pub openai_base_url: String,
    #[serde(default)]
    pub openai_model: String,
    #[serde(default)]
    pub openai_preset_id: Option<String>,
    #[serde(default)]
    pub custom_glossary: String,
    #[serde(default)]
    pub niutrans_key: Option<String>,
    #[serde(default)]
    pub volcengine_secret_key: Option<String>,
    #[serde(default)]
    pub aliyun_access_key_secret: Option<String>,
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
    let preset_id = draft
        .openai_preset_id
        .as_deref()
        .filter(|id| find_openai_preset(id).is_some())
        .unwrap_or_else(|| infer_openai_preset_id(openai_base_url))
        .to_string();
    let prev_profile = current.openai_profiles.get(&preset_id);
    let prev_key_for_preset = prev_profile
        .map(|p| &p.api_key)
        .unwrap_or(if current.active_openai_preset == preset_id {
            &current.openai_key
        } else {
            &None
        });
    let resolved_openai_key = update_key(prev_key_for_preset, &draft.openai_key)?;

    next.baidu_app_id = app_id.into();
    next.volcengine_access_key = draft.volcengine_access_key.trim().into();
    next.aliyun_access_key_id = draft.aliyun_access_key_id.trim().into();
    next.openai_base_url = openai_base_url.into();
    next.openai_model = openai_model.into();
    next.active_openai_preset = preset_id.clone();
    next.custom_glossary = custom_glossary;
    next.niutrans_key = update_key(&next.niutrans_key, &draft.niutrans_key)?;
    next.volcengine_secret_key =
        update_key(&next.volcengine_secret_key, &draft.volcengine_secret_key)?;
    next.aliyun_access_key_secret = update_key(
        &next.aliyun_access_key_secret,
        &draft.aliyun_access_key_secret,
    )?;
    next.baidu_key = update_key(&next.baidu_key, &draft.baidu_key)?;
    next.deepl_key = update_key(&next.deepl_key, &draft.deepl_key)?;
    next.openai_key = resolved_openai_key.clone();
    next.bing_verified = current.bing_verified || tested(&next, Provider::Bing);
    next.niutrans_verified =
        (current.niutrans_verified && current.niutrans_key == next.niutrans_key)
            || tested(&next, Provider::Niutrans);
    next.volcengine_verified = (current.volcengine_verified
        && current.volcengine_access_key == next.volcengine_access_key
        && current.volcengine_secret_key == next.volcengine_secret_key)
        || tested(&next, Provider::Volcengine);
    next.aliyun_verified = (current.aliyun_verified
        && current.aliyun_access_key_id == next.aliyun_access_key_id
        && current.aliyun_access_key_secret == next.aliyun_access_key_secret)
        || tested(&next, Provider::Aliyun);
    next.baidu_verified = (current.baidu_verified
        && current.baidu_app_id == next.baidu_app_id
        && current.baidu_key == next.baidu_key)
        || tested(&next, Provider::Baidu);
    next.deepl_verified = (current.deepl_verified
        && current.deepl_free == next.deepl_free
        && current.deepl_key == next.deepl_key)
        || tested(&next, Provider::Deepl);
    let prev_preset_verified = prev_profile.is_some_and(|p| {
        p.verified
            && p.base_url == next.openai_base_url
            && p.model == next.openai_model
            && p.api_key == next.openai_key
    });
    next.openai_verified = prev_preset_verified
        || (current.openai_verified
            && current.openai_base_url == next.openai_base_url
            && current.openai_model == next.openai_model
            && current.openai_key == next.openai_key)
        || tested(&next, Provider::Openai);
    next.openai_profiles.insert(
        preset_id,
        OpenAiProfile {
            base_url: next.openai_base_url.clone(),
            model: next.openai_model.clone(),
            api_key: resolved_openai_key,
            verified: next.openai_verified,
        },
    );
    Ok(next)
}

impl Provider {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Bing => "必应翻译",
            Self::Niutrans => "小牛翻译",
            Self::Volcengine => "火山翻译",
            Self::Aliyun => "阿里云翻译",
            Self::Baidu => "百度翻译",
            Self::Deepl => "DeepL",
            Self::Openai => "AI 大模型",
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
        Provider::Bing => serde_json::json!(["bing"]),
        Provider::Niutrans => serde_json::json!(["niutrans", config.niutrans_key]),
        Provider::Volcengine => serde_json::json!([
            "volcengine",
            config.volcengine_access_key,
            config.volcengine_secret_key
        ]),
        Provider::Aliyun => serde_json::json!([
            "aliyun",
            config.aliyun_access_key_id,
            config.aliyun_access_key_secret
        ]),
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
        Provider::Bing => config.bing_verified,
        Provider::Niutrans => config.niutrans_verified,
        Provider::Volcengine => config.volcengine_verified,
        Provider::Aliyun => config.aliyun_verified,
        Provider::Baidu => config.baidu_verified,
        Provider::Deepl => config.deepl_verified,
        Provider::Openai => config.openai_verified,
    }
}

pub(super) fn has_credentials(config: &TranslationConfig, provider: Provider) -> bool {
    match provider {
        Provider::Bing => true,
        Provider::Niutrans => config
            .niutrans_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty()),
        Provider::Volcengine => {
            !config.volcengine_access_key.trim().is_empty()
                && config
                    .volcengine_secret_key
                    .as_deref()
                    .is_some_and(|k| !k.trim().is_empty())
        }
        Provider::Aliyun => {
            !config.aliyun_access_key_id.trim().is_empty()
                && config
                    .aliyun_access_key_secret
                    .as_deref()
                    .is_some_and(|k| !k.trim().is_empty())
        }
        Provider::Baidu => {
            !config.baidu_app_id.trim().is_empty()
                && config
                    .baidu_key
                    .as_deref()
                    .is_some_and(|k| !k.trim().is_empty())
        }
        Provider::Deepl => config
            .deepl_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty()),
        Provider::Openai => {
            !config.openai_base_url.trim().is_empty()
                && !config.openai_model.trim().is_empty()
                && config
                    .openai_key
                    .as_deref()
                    .is_some_and(|k| !k.trim().is_empty())
        }
    }
}

pub(super) fn is_ready(config: &TranslationConfig, provider: Provider) -> bool {
    verified(config, provider) || has_credentials(config, provider)
}

pub(super) fn mark_verified(config: &mut TranslationConfig, provider: Provider) {
    match provider {
        Provider::Bing => config.bing_verified = true,
        Provider::Niutrans => config.niutrans_verified = true,
        Provider::Volcengine => config.volcengine_verified = true,
        Provider::Aliyun => config.aliyun_verified = true,
        Provider::Baidu => config.baidu_verified = true,
        Provider::Deepl => config.deepl_verified = true,
        Provider::Openai => {
            config.openai_verified = true;
            if let Some(profile) = config.openai_profiles.get_mut(&config.active_openai_preset) {
                profile.verified = true;
            }
        }
    }
}
