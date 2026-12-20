use super::{
    TranslationBlock,
    providers::send,
    settings::{Language, Provider, TranslationConfig, parse_glossary_entries},
};
use reqwest::Client;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) enum LlmBatchError {
    Alignment(String),
    Fatal(String),
}

impl LlmBatchError {
    fn into_message(self) -> String {
        match self {
            Self::Alignment(message) | Self::Fatal(message) => message,
        }
    }
}

pub(super) fn validate_base_url(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请填写大模型接口地址（Base URL）".into());
    }
    if trimmed.len() > 512 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("大模型接口地址格式无效".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") && trimmed.len() > "https://".len() {
        return Ok(trimmed.to_string());
    }
    Err("接口地址必须以 https:// 开头".into())
}

pub(super) fn chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if lower == "https://generativelanguage.googleapis.com/v1beta"
        || lower == "https://generativelanguage.googleapis.com/v1"
    {
        format!("{trimmed}/openai/chat/completions")
    } else {
        format!("{trimmed}/chat/completions")
    }
}

pub(super) fn language_name(language: Language) -> &'static str {
    match language {
        Language::Auto => "auto-detected source language",
        Language::Zh => "Simplified Chinese (简体中文)",
        Language::En => "English",
        Language::Ja => "Japanese",
        Language::Ko => "Korean",
    }
}

fn strip_thinking_tags(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<think>") {
        output.push_str(&rest[..start]);
        let after_start = &rest[start + "<think>".len()..];
        if let Some(end) = after_start.find("</think>") {
            rest = &after_start[end + "</think>".len()..];
        } else {
            return output;
        }
    }
    output.push_str(rest);
    output
}

fn strip_code_fences(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_header = rest.find('\n').map_or(rest, |idx| &rest[idx + 1..]);
        if let Some(closing) = after_header.rfind("```") {
            return after_header[..closing].trim().to_string();
        }
    }
    trimmed.to_string()
}

pub(super) fn extract_json_value(raw: &str) -> Option<Value> {
    let cleaned = strip_code_fences(&strip_thinking_tags(raw));
    if let Ok(value) = serde_json::from_str::<Value>(&cleaned) {
        return Some(value);
    }
    let first_obj = cleaned.find('{');
    let first_arr = cleaned.find('[');
    let (start, open, close) = match (first_obj, first_arr) {
        (Some(o), Some(a)) if a < o => (a, '[', ']'),
        (Some(o), _) => (o, '{', '}'),
        (None, Some(a)) => (a, '[', ']'),
        (None, None) => return None,
    };
    let end = cleaned.rfind(close)?;
    if end <= start {
        return None;
    }
    let slice = &cleaned[start..=end];
    if slice.starts_with(open) {
        serde_json::from_str::<Value>(slice).ok()
    } else {
        None
    }
}

fn message_content(value: &Value) -> Option<String> {
    let content = value.pointer("/choices/0/message/content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    if let Some(parts) = content.as_array() {
        let joined = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

fn parse_item_id(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
}

pub(super) fn parse_llm_batch_response(
    value: &Value,
    expected_ids: &[u32],
) -> Result<Vec<(u32, String, Option<String>)>, LlmBatchError> {
    if let Some(sanitized) = super::providers::extract_openai_error_message(value) {
        return Err(LlmBatchError::Fatal(format!("大模型返回错误：{sanitized}")));
    }
    let content = message_content(value)
        .ok_or_else(|| LlmBatchError::Fatal("大模型未返回有效文本内容".into()))?;
    let cleaned_content = strip_code_fences(&strip_thinking_tags(&content));
    if cleaned_content.trim().is_empty() {
        return Err(LlmBatchError::Fatal("大模型返回了空译文".into()));
    }

    let parsed = extract_json_value(&content);
    let Some(json_value) = parsed else {
        if expected_ids.len() == 1 {
            return Ok(vec![(
                expected_ids[0],
                cleaned_content.trim().to_string(),
                None,
            )]);
        }
        return Err(LlmBatchError::Alignment(
            "大模型未返回结构化 JSON，正在自动拆分重试".into(),
        ));
    };

    let items = json_value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| json_value.as_array())
        .ok_or_else(|| {
            if expected_ids.len() == 1 {
                if let Some(text) = json_value
                    .get("translation")
                    .or_else(|| json_value.get("translated"))
                    .or_else(|| json_value.get("text"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let source = json_value
                        .get("source")
                        .or_else(|| json_value.get("fixedSource"))
                        .or_else(|| json_value.get("fixed_source"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    return LlmBatchError::Alignment(format!(
                        "__SINGLE__{text}\0{}",
                        source.unwrap_or_default()
                    ));
                }
            }
            LlmBatchError::Alignment("大模型返回的 JSON 缺少 items 列表".into())
        });

    let items = match items {
        Ok(list) => list,
        Err(LlmBatchError::Alignment(ref encoded)) if encoded.starts_with("__SINGLE__") => {
            let body = &encoded["__SINGLE__".len()..];
            let (tr, src) = body.split_once('\0').unwrap_or((body, ""));
            return Ok(vec![(
                expected_ids[0],
                tr.trim().to_string(),
                (!src.trim().is_empty()).then(|| src.trim().to_string()),
            )]);
        }
        Err(err) => return Err(err),
    };

    let mut by_id: HashMap<u32, (String, Option<String>)> = HashMap::with_capacity(items.len());
    for item in items {
        let Some(id) = item.get("id").and_then(parse_item_id) else {
            continue;
        };
        let Some(translation) = item
            .get("translation")
            .or_else(|| item.get("translated"))
            .or_else(|| item.get("text"))
            .or_else(|| item.get("dst"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let fixed_source = item
            .get("source")
            .or_else(|| item.get("fixedSource"))
            .or_else(|| item.get("fixed_source"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        by_id.insert(id, (translation.to_string(), fixed_source));
    }

    let mut ordered = Vec::with_capacity(expected_ids.len());
    for &id in expected_ids {
        let Some((translation, fixed_source)) = by_id.remove(&id) else {
            return Err(LlmBatchError::Alignment(
                "大模型返回的文字块 ID 不完整，请重试".into(),
            ));
        };
        ordered.push((id, translation, fixed_source));
    }
    Ok(ordered)
}

pub(super) fn build_llm_batches(blocks: &[TranslationBlock]) -> Vec<Vec<TranslationBlock>> {
    let mut batches = Vec::new();
    let mut current = Vec::new();
    let mut chars = 0usize;
    for block in blocks {
        let len = block.text.chars().count();
        if !current.is_empty() && (current.len() >= 40 || chars + len > 3600) {
            batches.push(std::mem::take(&mut current));
            chars = 0;
        }
        chars += len;
        current.push(block.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

fn build_messages(
    blocks: &[TranslationBlock],
    source: Language,
    target: Language,
    glossary: &[(String, String)],
) -> Value {
    let source_desc = language_name(source);
    let target_desc = language_name(target);
    let glossary_section = if glossary.is_empty() {
        String::new()
    } else {
        let rules = glossary
            .iter()
            .map(|(src, dst)| format!("- \"{src}\" => \"{dst}\""))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "\n6. Strictly apply this user terminology glossary whenever these terms appear:\n{rules}"
        )
    };
    let system_prompt = format!(
        "You are a precise desktop screenshot translator.\n\
         Input: a JSON array of OCR lines from a software UI, checklist, or technical document, each with an integer `id` and `text`.\n\
         Tasks:\n\
         1. Translate each item from {source_desc} into natural, concise, idiomatic {target_desc} (use standard software/technical terminology).\n\
         2. Use the full array as context, but NEVER merge, split, drop, or reorder items. Keep exact 1-to-1 `id` correspondence.\n\
         3. Preserve code identifiers, repo names (owner/repo), programming languages, URLs, file paths, and shortcuts (e.g. Ctrl+C) unchanged.\n\
         4. Strip/ignore emojis and decorative UI icon symbols (e.g. ☆, ★, ●, ✓, 🚀, 🔥); NEVER invent, translate, or include icon symbols or emojis in `translation`—output clean natural language text only.{glossary_section}\n\
         Output STRICT JSON ONLY with no markdown fences or explanation:\n\
         {{\"items\":[{{\"id\":0,\"translation\":\"translated text\"}}]}}"
    );
    let input_items = blocks
        .iter()
        .map(|block| json!({ "id": block.id, "text": block.text }))
        .collect::<Vec<_>>();
    let user_content = serde_json::to_string(&input_items).unwrap_or_else(|_| "[]".into());
    json!([
        { "role": "system", "content": system_prompt },
        { "role": "user", "content": user_content }
    ])
}

pub(super) async fn resolve_llm_batches<F, Fut>(
    batch: &[TranslationBlock],
    mut fetch: F,
) -> Result<Vec<TranslationBlock>, String>
where
    F: FnMut(Vec<TranslationBlock>) -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let mut pending = vec![batch.to_vec()];
    let mut resolved_map: HashMap<u32, TranslationBlock> = HashMap::with_capacity(batch.len());

    while let Some(current) = pending.pop() {
        let expected_ids = current.iter().map(|b| b.id).collect::<Vec<_>>();
        let value = fetch(current.clone()).await?;
        match parse_llm_batch_response(&value, &expected_ids) {
            Ok(results) => {
                for (id, text, fixed_source) in results {
                    resolved_map.insert(
                        id,
                        TranslationBlock {
                            id,
                            text,
                            fixed_source,
                        },
                    );
                }
            }
            Err(LlmBatchError::Alignment(_)) if current.len() > 1 => {
                let mid = current.len() / 2;
                let right = current[mid..].to_vec();
                let left = current[..mid].to_vec();
                tracing::warn!(
                    target: "dock_mapper::translation",
                    batch_len = current.len(),
                    "大模型翻译批次结构不匹配，自动二分降级重试"
                );
                pending.push(right);
                pending.push(left);
            }
            Err(error) => return Err(format!("解析译文：{}", error.into_message())),
        }
    }

    batch
        .iter()
        .map(|block| {
            resolved_map
                .remove(&block.id)
                .ok_or_else(|| "解析译文：大模型返回的文字块不完整，请重试".to_string())
        })
        .collect()
}

pub(super) async fn translate_openai_blocks(
    client: &Client,
    config: &TranslationConfig,
    source: Language,
    target: Language,
    blocks: &[TranslationBlock],
) -> Result<Vec<TranslationBlock>, String> {
    let base_url = validate_base_url(&config.openai_base_url)?;
    let model = config.openai_model.trim();
    if model.is_empty() {
        return Err("请在翻译设置中填写大模型名称（Model）".into());
    }
    let key = config
        .openai_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or("请在翻译设置中填写大模型 API Key")?;

    let endpoint = chat_completions_url(&base_url);
    let is_openrouter = base_url.to_ascii_lowercase().contains("openrouter.ai");
    let glossary = parse_glossary_entries(&config.custom_glossary);
    let batches = build_llm_batches(blocks);
    let mut output = Vec::with_capacity(blocks.len());
    if batches.len() <= 1 {
        if let Some(batch) = batches.into_iter().next() {
            let translated = resolve_llm_batches(&batch, |slice| {
                let endpoint = endpoint.clone();
                let model = model.to_string();
                let token = key.to_string();
                let glossary = glossary.clone();
                async move {
                    let payload = json!({
                        "model": model,
                        "temperature": 0.1,
                        "response_format": { "type": "json_object" },
                        "messages": build_messages(&slice, source, target, &glossary),
                    });
                    let mut http = client
                        .post(&endpoint)
                        .header("Authorization", format!("Bearer {token}"))
                        .json(&payload);
                    if is_openrouter {
                        http = http
                            .header("HTTP-Referer", "https://github.com/luqiangbo/dock-mapper")
                            .header("X-Title", "DockMapper");
                    }
                    send(http, Provider::Openai)
                        .await
                        .map_err(|error| format!("翻译请求：{error}"))
                }
            })
            .await?;
            output.extend(translated);
        }
        return Ok(output);
    }

    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(3));
    let mut join_set = tokio::task::JoinSet::new();
    for batch in batches {
        let client = client.clone();
        let endpoint = endpoint.clone();
        let model = model.to_string();
        let token = key.to_string();
        let glossary = glossary.clone();
        let sem = semaphore.clone();
        join_set.spawn(async move {
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|_| "翻译并发调度失败".to_string())?;
            resolve_llm_batches(&batch, |slice| {
                let client = client.clone();
                let endpoint = endpoint.clone();
                let model = model.clone();
                let token = token.clone();
                let glossary = glossary.clone();
                async move {
                    let payload = json!({
                        "model": model,
                        "temperature": 0.1,
                        "response_format": { "type": "json_object" },
                        "messages": build_messages(&slice, source, target, &glossary),
                    });
                    let mut http = client
                        .post(&endpoint)
                        .header("Authorization", format!("Bearer {token}"))
                        .json(&payload);
                    if is_openrouter {
                        http = http
                            .header("HTTP-Referer", "https://github.com/luqiangbo/dock-mapper")
                            .header("X-Title", "DockMapper");
                    }
                    send(http, Provider::Openai)
                        .await
                        .map_err(|error| format!("翻译请求：{error}"))
                }
            })
            .await
        });
    }
    while let Some(res) = join_set.join_next().await {
        let translated = res.map_err(|_| "翻译任务执行异常".to_string())??;
        output.extend(translated);
    }

    Ok(output)
}
