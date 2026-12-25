use super::{
    TranslationRequest,
    settings::{Language, Provider, TranslationConfig},
};
use reqwest::{Client, RequestBuilder, Response};
use serde_json::Value;
use std::{sync::OnceLock, time::Duration};
static CRYPTO_INIT: OnceLock<bool> = OnceLock::new();
static SHARED_CLIENT: OnceLock<Client> = OnceLock::new();

pub(super) fn client() -> Result<Client, String> {
    if let Some(cached) = SHARED_CLIENT.get() {
        return Ok(cached.clone());
    }
    let ok = *CRYPTO_INIT.get_or_init(|| {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            // Preserve the explicitly selected ring provider; competing initialization is harmless.
            #[allow(deprecated)]
            let result = rustls::crypto::ring::default_provider().install_default();
            if result.is_err() {
                tracing::debug!("TLS 默认提供者已由其他线程初始化");
            }
        }
        rustls::crypto::CryptoProvider::get_default().is_some()
    });
    if !ok {
        return Err("无法初始化翻译 TLS 服务".into());
    }
    let built = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法初始化翻译网络服务".to_string())?;
    let _ = SHARED_CLIENT.set(built.clone());
    Ok(SHARED_CLIENT.get().cloned().unwrap_or(built))
}

pub(super) fn language_code(provider: Provider, language: Language, target: bool) -> &'static str {
    match (provider, language, target) {
        (_, Language::Auto, _) => "auto",
        (Provider::Bing, Language::Zh, _) => "zh-Hans",
        (Provider::Bing, Language::En, _) => "en",
        (Provider::Bing, Language::Ja, _) => "ja",
        (Provider::Bing, Language::Ko, _) => "ko",
        (Provider::Niutrans | Provider::Volcengine | Provider::Aliyun, Language::Zh, _) => "zh",
        (Provider::Niutrans | Provider::Volcengine | Provider::Aliyun, Language::En, _) => "en",
        (Provider::Niutrans | Provider::Volcengine | Provider::Aliyun, Language::Ja, _) => "ja",
        (Provider::Niutrans | Provider::Volcengine | Provider::Aliyun, Language::Ko, _) => "ko",
        (Provider::Baidu, Language::Zh, _) => "zh",
        (Provider::Baidu, Language::En, _) => "en",
        (Provider::Baidu, Language::Ja, _) => "jp",
        (Provider::Baidu, Language::Ko, _) => "kor",
        (Provider::Deepl, Language::Zh, true) => "ZH-HANS",
        (Provider::Deepl, Language::Zh, false) => "ZH",
        (Provider::Deepl, Language::En, true) => "EN-US",
        (Provider::Deepl, Language::En, false) => "EN",
        (Provider::Deepl, Language::Ja, _) => "JA",
        (Provider::Deepl, Language::Ko, _) => "KO",
        (Provider::Openai, Language::Zh, _) => "zh",
        (Provider::Openai, Language::En, _) => "en",
        (Provider::Openai, Language::Ja, _) => "ja",
        (Provider::Openai, Language::Ko, _) => "ko",
    }
}

#[derive(Debug)]
pub(super) struct TextPart {
    pub text: String,
    pub separator: String,
}

pub(super) fn split_text(text: &str, provider: Provider) -> Result<Vec<TextPart>, String> {
    if text.trim().is_empty() {
        return Err("未发现可翻译的文字".into());
    }
    if text.chars().count() > 5000 {
        return Err("文字超过 5,000 字符，请缩小选区".into());
    }
    let mut parts = Vec::new();
    let max = if provider == Provider::Baidu {
        450
    } else {
        500
    };
    // Baidu defines a query line as a translation unit. Keep every newline in
    // the owner metadata and never recover IDs by splitting translated text.
    for paragraph in text.split_inclusive('\n') {
        let mut remaining = paragraph;
        while !remaining.is_empty() {
            let limit = remaining
                .char_indices()
                .nth(max)
                .map_or(remaining.len(), |(index, _)| index);
            let part = &remaining[..limit];
            let content = part.trim_end_matches(char::is_whitespace);
            parts.push(TextPart {
                text: content.into(),
                separator: part[content.len()..].into(),
            });
            remaining = &remaining[limit..];
        }
    }
    Ok(parts)
}

pub(super) fn extract_openai_error_message(value: &Value) -> Option<String> {
    let error = value.get("error").or_else(|| {
        value
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.get("error"))
    })?;
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(message.chars().take(160).collect())
}

pub(super) fn status_error(status: u16, provider: Provider, value: &Value) -> String {
    if provider == Provider::Openai {
        if let Some(detail) = extract_openai_error_message(value) {
            let lower = detail.to_ascii_lowercase();
            if lower.contains("api key not valid") || lower.contains("api_key_invalid") {
                return "API Key 无效，请检查是否从服务商后台复制了完整密钥".into();
            }
            if lower.contains("user location is not supported") {
                return "当前网络地区不支持该 API（如 Gemini 地区限制），请检查代理或网络环境"
                    .into();
            }
            let base = match status {
                401 | 403 => "API Key 无效或无权限",
                402 => "账户余额不足",
                404 => "接口地址或模型名称不存在",
                429 => "请求频率受限或配额已用完",
                400 => "请求被服务商拒绝",
                _ => "大模型服务返回错误",
            };
            return format!("{base}：{detail}");
        }
        return match status {
            401 | 403 => "API Key 无效或无权限，请检查密钥与模型权限".into(),
            402 => "账户余额不足，请检查服务商配额".into(),
            404 => "接口地址或模型名称不存在，请检查 Base URL 和 Model".into(),
            429 => "请求频率受限或免费通道排队中，请稍后重试".into(),
            400 => "请求参数被拒绝，请检查模型名称与接口地址".into(),
            _ => "大模型服务暂不可用，请稍后重试".into(),
        };
    }
    match status {
        401 | 403 => "凭据无效或权限不足，请检查 App ID、Key 和已开通的翻译服务".into(),
        429 => "请求频率超过服务限制或额度不足，请稍后重试".into(),
        456 => "翻译额度已耗尽，请检查服务账户".into(),
        400 => "请求未被接受，请检查语言和服务设置".into(),
        _ => "服务暂不可用，请稍后重试".into(),
    }
}
fn network_error(error: reqwest::Error) -> String {
    // Do not expose URLs or response bodies: they can contain source text.
    if error.is_timeout() {
        "翻译超时，请重试".into()
    } else {
        "无法连接翻译服务，请检查网络后重试".into()
    }
}
pub(super) async fn send(request: RequestBuilder, provider: Provider) -> Result<Value, String> {
    let mut response: Response = request.send().await.map_err(network_error)?;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() + chunk.len() > 1024 * 1024 {
            return Err("翻译响应过大".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&bytes);
    if !status.is_success() {
        return Err(format!(
            "HTTP {}：{}",
            status.as_u16(),
            status_error(status.as_u16(), provider, &value.unwrap_or(Value::Null))
        ));
    }
    value.map_err(|_| "翻译服务返回了无法识别的数据".into())
}

pub(super) async fn translate(
    config: &TranslationConfig,
    request: TranslationRequest,
) -> Result<String, String> {
    let result = super::blocks::translate_many(
        config,
        super::BlockTranslationRequest {
            blocks: vec![super::TranslationBlock {
                id: 0,
                text: request.text,
                fixed_source: None,
            }],
            provider: request.provider,
            source: request.source,
            target: request.target,
        },
    )
    .await?;
    result
        .into_iter()
        .next()
        .map(|block| block.text)
        .ok_or_else(|| "未发现可翻译的文字".into())
}
