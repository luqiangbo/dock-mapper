use crate::AppState;
use serde::Serialize;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

const LOG_RETENTION_FILES: usize = 7;

pub struct DiagnosticsState {
    _guard: WorkerGuard,
    pub log_dir: PathBuf,
    pub writer: SharedLogWriter,
}

#[derive(Clone)]
pub struct SharedLogWriter(Arc<Mutex<tracing_appender::rolling::RollingFileAppender>>);
impl Write for SharedLogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("日志写入锁不可用"))?
            .write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("日志写入锁不可用"))?
            .flush()
    }
}
impl SharedLogWriter {
    pub fn exclusive<T>(
        &self,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _writer = self.0.lock().map_err(|_| "日志写入锁不可用")?;
        operation()
    }

    pub fn write_line(&self, line: &str) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "日志写入锁不可用")?
            .write_all(line.as_bytes())
            .map_err(|error| format!("日志写入失败：{error}"))
    }
}

pub fn initialize(log_dir: PathBuf) -> Result<DiagnosticsState, String> {
    fs::create_dir_all(&log_dir).map_err(|error| format!("创建日志目录失败：{error}"))?;
    prune_logs(&log_dir);
    let appender = tracing_appender::rolling::daily(&log_dir, "dockmapper.log");
    let shared = SharedLogWriter(Arc::new(Mutex::new(appender)));
    let (writer, guard) = tracing_appender::non_blocking(shared.clone());
    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::new("dock_mapper=info"))
        .with(fmt::layer().with_ansi(false).with_writer(writer));
    let _ = subscriber.try_init();
    Ok(DiagnosticsState {
        _guard: guard,
        log_dir,
        writer: shared,
    })
}

fn prune_logs(log_dir: &Path) {
    let Ok(entries) = fs::read_dir(log_dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dockmapper.log"))
        })
        .collect();
    files.sort();
    while files.len() > LOG_RETENTION_FILES {
        if let Some(oldest) = files.first().cloned() {
            let _ = fs::remove_file(oldest);
            files.remove(0);
        }
    }
}

pub fn read_recent_log_text(log_dir: &Path, max_lines: usize) -> Result<String, String> {
    let Ok(entries) = fs::read_dir(log_dir) else {
        return Ok(String::new());
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dockmapper.log"))
        })
        .collect();
    files.sort();
    let Some(latest) = files.last() else {
        return Ok(String::new());
    };
    let content = fs::read_to_string(latest).unwrap_or_default();
    let lines: Vec<_> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    Ok(lines[start..].join("\n"))
}

/// Redacts API keys, Bearer tokens, and secret query/header values from diagnostic logs.
/// Returns `(sanitized_text, redacted_count)`.
pub fn sanitize_log_text(raw: &str) -> (String, usize) {
    let mut count = 0usize;
    let mut out_lines = Vec::new();
    for line in raw.lines() {
        let mut tokens: Vec<String> = Vec::new();
        let mut iter = line.split_whitespace().peekable();
        while let Some(tok) = iter.next() {
            let lower = tok.to_ascii_lowercase();
            if lower == "bearer" {
                tokens.push("Bearer".into());
                if iter.next().is_some() {
                    tokens.push("[REDACTED]".into());
                    count += 1;
                }
                continue;
            }
            if lower.starts_with("sk-") && tok.len() >= 12 {
                tokens.push("[REDACTED]".into());
                count += 1;
                continue;
            }
            let mut redacted_kv = None;
            for key in [
                "api_key=",
                "apikey=",
                "api-key=",
                "authorization=",
                "authorization:",
                "secret=",
                "token=",
                "sign=",
                "appid=",
                "password=",
            ] {
                if let Some(pos) = lower.find(key) {
                    let prefix_end = pos + key.len();
                    if tok.len() > prefix_end {
                        redacted_kv = Some(format!("{}[REDACTED]", &tok[..prefix_end]));
                        break;
                    }
                }
            }
            if let Some(r) = redacted_kv {
                tokens.push(r);
                count += 1;
            } else {
                tokens.push(tok.to_string());
            }
        }
        out_lines.push(tokens.join(" "));
    }
    (out_lines.join("\n"), count)
}

#[cfg(test)]
mod redaction_tests {
    use super::sanitize_log_text;

    #[test]
    fn sanitize_log_text_redacts_keys_tokens_and_counts() {
        let sample = "INFO req Authorization: Bearer eyJhbGciOi123456\nWARN api_key=abc12345 sk-proj1234567890 ok";
        let (clean, n) = sanitize_log_text(sample);
        assert_eq!(n, 3);
        assert!(!clean.contains("eyJhbGciOi123456"));
        assert!(!clean.contains("abc12345"));
        assert!(!clean.contains("sk-proj1234567890"));
        assert!(clean.contains("[REDACTED]"));
        assert!(clean.contains("ok"));
    }
}

pub fn clear_logs(diagnostics: &DiagnosticsState) -> Result<(), String> {
    diagnostics.writer.exclusive(|| {
        let Ok(entries) = fs::read_dir(&diagnostics.log_dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dockmapper.log"))
            {
                let _ = fs::write(&path, b"");
            }
        }
        Ok(())
    })
}

pub fn redact_sensitive_text(text: &str) -> String {
    let mut redacted = text.to_string();
    for env_key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
        if let Ok(value) = std::env::var(env_key) {
            if !value.is_empty() {
                redacted = redacted.replace(
                    &value,
                    if env_key == "TEMP" || env_key == "TMP" {
                        "<temp-dir>"
                    } else {
                        "<user-dir>"
                    },
                );
            }
        }
    }
    redacted
        .lines()
        .map(|line| {
            line.split_whitespace()
                .map(|token| {
                    let bytes = token.as_bytes();
                    let drive = bytes.windows(3).any(|part| {
                        part[0].is_ascii_alphabetic()
                            && part[1] == b':'
                            && matches!(part[2], b'\\' | b'/')
                    });
                    if drive || token.contains("\\\\") {
                        "<path>"
                    } else {
                        token
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSummary {
    pub log_dir: String,
    pub mapping_count: usize,
    pub screenshot_history_count: usize,
}

pub fn summary(state: &AppState, diagnostics: &DiagnosticsState) -> Result<DiagnosticsSummary, String> {
    let cfg = state.config.lock().map_err(|_| "配置状态已损坏")?;
    let history_count = state.history.list().map(|items| items.len()).unwrap_or(0);
    Ok(DiagnosticsSummary {
        log_dir: diagnostics.log_dir.to_string_lossy().to_string(),
        mapping_count: cfg.key_mappings.len(),
        screenshot_history_count: history_count,
    })
}
