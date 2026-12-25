//! 国内免费翻译 API 适配器（零新增第三方加密依赖）：
//! - 必应翻译（Edge 免 Key 接口，自动缓存临时 JWT）
//! - 小牛翻译（NiuTrans，单 API Key，每日 20 万字符免费）
//! - 火山翻译（字节跳动，Volcengine V4 HMAC-SHA256 签名，每月 200 万字符免费）
//! - 阿里云机器翻译（通用版，RPC HMAC-SHA1 签名，每月 100 万字符免费）

use super::{
    providers::{language_code, send},
    settings::{Language, Provider, TranslationConfig},
};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

// ---------------------------------------------------------------------------
// 轻量纯 Rust 密码学与编码原语（SHA-256 / HMAC-SHA256 / SHA-1 / HMAC-SHA1 / Base64 / RFC3986）
// ---------------------------------------------------------------------------

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut buf = Vec::with_capacity(data.len() + 72);
    buf.extend_from_slice(data);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    for b in key_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(data);
    let inner_hash = sha256(&inner);

    let mut outer = [0u8; 64 + 32];
    for (i, b) in key_block.iter().enumerate() {
        outer[i] = b ^ 0x5c;
    }
    outer[64..].copy_from_slice(&inner_hash);
    sha256(&outer)
}

pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut buf = Vec::with_capacity(data.len() + 72);
    buf.extend_from_slice(data);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a827999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdcu32),
                _ => (b ^ c ^ d, 0xca62c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub(crate) fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1(key);
        key_block[..20].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    for b in key_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(data);
    let inner_hash = sha1(&inner);

    let mut outer = [0u8; 64 + 20];
    for (i, b) in key_block.iter().enumerate() {
        outer[i] = b ^ 0x5c;
    }
    outer[64..].copy_from_slice(&inner_hash);
    sha1(&outer)
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// RFC 3986 百分比编码（阿里云 RPC 规范：保留 `A-Z a-z 0-9 - _ . ~`）。
pub(crate) fn percent_encode_rfc3986(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Howard Hinnant 算法：将 Unix 秒数转换为 UTC `(year, month, day, hour, minute, second)`。
pub(crate) fn utc_date_parts(unix_secs: u64) -> (i32, u32, u32, u32, u32, u32) {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = (unix_secs % 86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32, hour, minute, second)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// ---------------------------------------------------------------------------
// 1. 必应翻译（Microsoft Edge 免 Key 直连新接口 translatetext）
// ---------------------------------------------------------------------------

pub(super) async fn translate_bing_batch(
    client: &Client,
    source: Language,
    target: Language,
    texts: &[String],
) -> Result<Vec<String>, String> {
    let from_code = if source == Language::Auto {
        ""
    } else {
        language_code(Provider::Bing, source, false)
    };
    let to_code = language_code(Provider::Bing, target, true);
    let url = format!(
        "https://edge.microsoft.com/translate/translatetext?from={from_code}&to={to_code}"
    );

    let req = client
        .post(&url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
        )
        .json(texts);
    let value = send(req, Provider::Bing)
        .await
        .map_err(|err| format!("翻译请求：{err}"))?;

    let arr = value
        .as_array()
        .ok_or_else(|| "解析译文：必应返回数据格式异常".to_string())?;
    if arr.len() != texts.len() {
        return Err("解析译文：必应返回的译文条数不匹配，请重试".into());
    }
    arr.iter()
        .map(|entry| {
            entry
                .get("translations")
                .and_then(Value::as_array)
                .and_then(|t| t.first())
                .and_then(|t| t.get("text"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| "解析译文：必应返回了空译文".to_string())
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 2. 小牛翻译（NiuTrans，每日 20 万字符免费）
// ---------------------------------------------------------------------------

fn niutrans_error_message(code: &str, msg: Option<&str>) -> String {
    let base = match code {
        "10000" => "输入文本为空",
        "10001" => "请求频率过高，请稍后重试",
        "10003" => "单次请求文本过长",
        "13001" => "小牛翻译积分或免费额度不足",
        "13002" => "API Key 为空或无效，请检查密钥",
        "13003" => "单次翻译字符数超限",
        "13007" => "当前语言方向不受支持",
        "13008" => "请求超时，请重试",
        _ => "小牛翻译请求被拒绝",
    };
    match msg.map(str::trim).filter(|s| !s.is_empty()) {
        Some(detail) => format!("{base}（{code}: {detail}）"),
        None => format!("{base}（错误码 {code}）"),
    }
}

pub(super) async fn translate_niutrans_batch(
    client: &Client,
    config: &TranslationConfig,
    source: Language,
    target: Language,
    texts: &[String],
) -> Result<Vec<String>, String> {
    let apikey = config
        .niutrans_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or("请在翻译设置中填写小牛翻译 API Key")?;
    let from = language_code(Provider::Niutrans, source, false);
    let to = language_code(Provider::Niutrans, target, true);

    let mut results = Vec::with_capacity(texts.len());
    for text in texts {
        let req = client
            .post("https://api.niutrans.com/NiuTransServer/translation")
            .json(&json!({
                "from": from,
                "to": to,
                "apikey": apikey,
                "src_text": text,
            }));
        let value = send(req, Provider::Niutrans)
            .await
            .map_err(|e| format!("翻译请求：{e}"))?;
        if let Some(err_code) = value.get("error_code") {
            let code = err_code
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| err_code.to_string());
            let msg = value.get("error_msg").and_then(Value::as_str);
            return Err(niutrans_error_message(&code, msg));
        }
        let tgt = value
            .get("tgt_text")
            .and_then(Value::as_str)
            .ok_or_else(|| "解析译文：小牛翻译未返回译文".to_string())?;
        results.push(tgt.to_string());
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// 3. 火山翻译（字节跳动，每月 200 万字符免费，V4 HMAC-SHA256 签名）
// ---------------------------------------------------------------------------

pub(super) async fn translate_volcengine_batch(
    client: &Client,
    config: &TranslationConfig,
    source: Language,
    target: Language,
    texts: &[String],
) -> Result<Vec<String>, String> {
    let ak = config.volcengine_access_key.trim();
    if ak.is_empty() {
        return Err("请在翻译设置中填写火山引擎 Access Key ID".into());
    }
    let sk = config
        .volcengine_secret_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or("请在翻译设置中填写火山引擎 Secret Access Key")?;

    let to_code = language_code(Provider::Volcengine, target, true);
    let mut payload = json!({
        "TargetLanguage": to_code,
        "TextList": texts,
    });
    if source != Language::Auto {
        payload["SourceLanguage"] = json!(language_code(Provider::Volcengine, source, false));
    }
    let body_str = payload.to_string();
    let body_hash = hex_lower(&sha256(body_str.as_bytes()));

    let (y, m, d, hh, mm, ss) = utc_date_parts(now_unix_secs());
    let short_date = format!("{y:04}{m:02}{d:02}");
    let x_date = format!("{short_date}T{hh:02}{mm:02}{ss:02}Z");

    let host = "translate.volcengineapi.com";
    let query = "Action=TranslateText&Version=2020-06-01";
    let region = "cn-north-1";
    let service = "translate";
    let signed_headers = "content-type;host;x-content-sha256;x-date";
    let canonical_headers = format!(
        "content-type:application/json\nhost:{host}\nx-content-sha256:{body_hash}\nx-date:{x_date}\n"
    );
    let canonical_request =
        format!("POST\n/\n{query}\n{canonical_headers}\n{signed_headers}\n{body_hash}");
    let credential_scope = format!("{short_date}/{region}/{service}/request");
    let string_to_sign = format!(
        "HMAC-SHA256\n{x_date}\n{credential_scope}\n{}",
        hex_lower(&sha256(canonical_request.as_bytes()))
    );

    let k_date = hmac_sha256(sk.as_bytes(), short_date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "HMAC-SHA256 Credential={ak}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    let req = client
        .post(format!("https://{host}/?{query}"))
        .header("Content-Type", "application/json")
        .header("Host", host)
        .header("X-Date", &x_date)
        .header("X-Content-Sha256", &body_hash)
        .header("Authorization", authorization)
        .body(body_str);

    let value = send(req, Provider::Volcengine)
        .await
        .map_err(|e| format!("翻译请求：{e}"))?;

    if let Some(err) = value
        .get("ResponseMetadata")
        .and_then(|m| m.get("Error"))
        .filter(|e| !e.is_null())
    {
        let code = err
            .get("Code")
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let msg = err
            .get("Message")
            .and_then(Value::as_str)
            .unwrap_or("请检查 AccessKey / SecretKey 及机器翻译服务开通状态");
        return Err(format!("火山翻译错误（{code}）：{msg}"));
    }

    let list = value
        .get("TranslationList")
        .and_then(Value::as_array)
        .ok_or_else(|| "解析译文：火山翻译未返回译文列表".to_string())?;
    if list.len() != texts.len() {
        return Err("解析译文：火山翻译返回的条数不匹配，请重试".into());
    }
    list.iter()
        .map(|item| {
            item.get("Translation")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| "解析译文：火山翻译返回了空译文".to_string())
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 4. 阿里云机器翻译通用版（每月 100 万字符免费，RPC HMAC-SHA1 签名）
// ---------------------------------------------------------------------------

pub(super) async fn translate_aliyun_batch(
    client: &Client,
    config: &TranslationConfig,
    source: Language,
    target: Language,
    texts: &[String],
) -> Result<Vec<String>, String> {
    let ak_id = config.aliyun_access_key_id.trim();
    if ak_id.is_empty() {
        return Err("请在翻译设置中填写阿里云 AccessKey ID".into());
    }
    let ak_secret = config
        .aliyun_access_key_secret
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or("请在翻译设置中填写阿里云 AccessKey Secret")?;

    let from = language_code(Provider::Aliyun, source, false);
    let to = language_code(Provider::Aliyun, target, true);
    static NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

    let mut results = Vec::with_capacity(texts.len());
    for text in texts {
        let secs = now_unix_secs();
        let (y, m, d, hh, mm, ss) = utc_date_parts(secs);
        let timestamp = format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z");
        let nonce = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            NONCE_SEQ.fetch_add(1, Ordering::Relaxed)
        );

        let mut params: BTreeMap<&str, String> = BTreeMap::new();
        params.insert("AccessKeyId", ak_id.to_string());
        params.insert("Action", "TranslateGeneral".to_string());
        params.insert("Format", "JSON".to_string());
        params.insert("FormatType", "text".to_string());
        params.insert("Scene", "general".to_string());
        params.insert("SignatureMethod", "HMAC-SHA1".to_string());
        params.insert("SignatureNonce", nonce);
        params.insert("SignatureVersion", "1.0".to_string());
        params.insert("SourceLanguage", from.to_string());
        params.insert("SourceText", text.clone());
        params.insert("TargetLanguage", to.to_string());
        params.insert("Timestamp", timestamp);
        params.insert("Version", "2018-10-12".to_string());

        let canonical_query = params
            .iter()
            .map(|(k, v)| format!("{}={}", percent_encode_rfc3986(k), percent_encode_rfc3986(v)))
            .collect::<Vec<_>>()
            .join("&");
        let string_to_sign = format!("POST&%2F&{}", percent_encode_rfc3986(&canonical_query));
        let sig_key = format!("{ak_secret}&");
        let signature = base64_encode(&hmac_sha1(sig_key.as_bytes(), string_to_sign.as_bytes()));

        let body = format!(
            "{canonical_query}&Signature={}",
            percent_encode_rfc3986(&signature)
        );
        let req = client
            .post("https://mt.cn-hangzhou.aliyuncs.com/")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body);

        let value = send(req, Provider::Aliyun)
            .await
            .map_err(|e| format!("翻译请求：{e}"))?;

        let code = value
            .get("Code")
            .and_then(|c| {
                c.as_str()
                    .map(str::to_owned)
                    .or_else(|| c.as_i64().map(|n| n.to_string()))
            })
            .unwrap_or_default();
        if !code.is_empty() && code != "200" {
            let msg = value
                .get("Message")
                .and_then(Value::as_str)
                .unwrap_or("请检查 AccessKey 与机器翻译通用版开通状态");
            return Err(format!("阿里云翻译错误（{code}）：{msg}"));
        }
        let translated = value
            .get("Data")
            .and_then(|d| d.get("Translated"))
            .and_then(Value::as_str)
            .ok_or_else(|| "解析译文：阿里云未返回译文".to_string())?;
        results.push(translated.to_string());
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_primitives_match_standard_test_vectors() {
        // FIPS 180-4 SHA-256("abc")
        assert_eq!(
            hex_lower(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 HMAC-SHA256 Test Case 2 ("Jefe", "what do ya want for nothing?")
        assert_eq!(
            hex_lower(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // RFC 2202 HMAC-SHA1 Test Case 2 ("Jefe", "what do ya want for nothing?")
        assert_eq!(
            hex_lower(&hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(percent_encode_rfc3986("a b+c~d/e"), "a%20b%2Bc~d%2Fe");
        assert_eq!(utc_date_parts(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc_date_parts(1_700_000_000), (2023, 11, 14, 22, 13, 20));
    }
}
