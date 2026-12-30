use crate::diagnostics::redact_sensitive_text;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
const MAX_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 500;

#[derive(Clone)]
pub struct LogStore(crate::db::Database);
impl LogStore {
    pub fn new(database: crate::db::Database) -> Result<Self, String> {
        database.apply_migrations(
            "runtime_logs",
            &[crate::db::Migration {
                version: 1,
                sql: "CREATE TABLE runtime_logs(id INTEGER PRIMARY KEY, line TEXT NOT NULL);",
            }],
        )?;
        Ok(Self(database))
    }
    pub fn append(&self, level: LogLevel, source: LogSource, message: &str) -> Result<(), String> {
        let line = frontend_line(level, source, message)?;
        let mut conn = self.0.lock()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO runtime_logs(line) VALUES(?1)", [line])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM runtime_logs WHERE id < (SELECT COALESCE(MAX(id),0)-9999 FROM runtime_logs)", []).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
    pub fn snapshot(&self) -> Result<LogSnapshot, String> {
        let mut lines = self.recent_since(0)?;
        let truncated = lines.len() > MAX_LINES;
        lines.truncate(MAX_LINES);
        lines.reverse();
        Ok(LogSnapshot { lines, truncated })
    }

    /// Update the newest-first UI cache. Include the previous head to detect
    /// clears and SQLite rowid reuse without re-parsing 500 lines per append.
    pub fn refresh_recent(&self, cache: &mut Vec<LogLine>) -> Result<(), String> {
        let since = cache.first().and_then(|line| line.id.parse().ok()).unwrap_or(0);
        let mut delta = self.recent_since(since)?;
        if since > 0 && delta.last() == cache.first() {
            delta.pop();
            if delta.is_empty() {
                return Ok(());
            }
            cache.truncate(MAX_LINES.saturating_sub(delta.len()));
            delta.append(cache);
        } else if since > 0 && delta.len() < MAX_LINES {
            delta = self.recent_since(0)?;
        }
        delta.truncate(MAX_LINES);
        *cache = delta;
        Ok(())
    }

    fn recent_since(&self, since: i64) -> Result<Vec<LogLine>, String> {
        let conn = self.0.lock()?;
        let mut stmt = conn
            .prepare("SELECT id,line FROM runtime_logs WHERE id >= ?1 ORDER BY id DESC LIMIT ?2")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([since, MAX_LINES as i64 + 1], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows
            .map(|r| r.map(|(id, line)| parse_line(id.to_string(), line.trim_end())))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn clear(&self) -> Result<(), String> {
        self.0
            .lock()?
            .execute("DELETE FROM runtime_logs", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn all_text(&self) -> Result<String, String> {
        let conn = self.0.lock()?;
        let mut stmt = conn
            .prepare("SELECT line FROM runtime_logs ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = String::new();
        for row in rows {
            let line = row.map_err(|e| e.to_string())?;
            out.push_str(&redact_sensitive_text(line.trim_end()));
            out.push('\n');
        }
        Ok(out)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}
impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogSource {
    Application,
    Screenshot,
    History,
    Ocr,
    Settings,
    Monitor,
    KeyMapping,
}
impl LogSource {
    fn label(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Screenshot => "screenshot",
            Self::History => "history",
            Self::Ocr => "ocr",
            Self::Settings => "settings",
            Self::Monitor => "monitor",
            Self::KeyMapping => "key_mapping",
        }
    }
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub id: String,
    pub timestamp: String,
    pub level: LogLevel,
    pub source: String,
    pub message: String,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogSnapshot {
    pub lines: Vec<LogLine>,
    pub truncated: bool,
}

fn parse_line(id: String, line: &str) -> LogLine {
    let clean = redact_sensitive_text(line);
    let mut words = clean.splitn(2, ' ');
    let timestamp = words.next().unwrap_or_default();
    let rest = words.next().unwrap_or_default().trim_start();
    let (level, body) = rest.split_once(' ').unwrap_or(("", ""));
    let level = match level {
        "INFO" => Some(LogLevel::Info),
        "WARN" => Some(LogLevel::Warn),
        "ERROR" => Some(LogLevel::Error),
        _ => None,
    };
    if let Some(level) = level {
        let (source, message) = body
            .trim_start()
            .split_once(": ")
            .unwrap_or(("runtime", body));
        let (source, message) = if source == "dock_mapper::frontend" {
            message
                .strip_prefix("source=")
                .and_then(|message| message.split_once(' '))
                .unwrap_or((source, message))
        } else {
            (
                source.strip_prefix("dock_mapper::").unwrap_or(source),
                message,
            )
        };
        LogLine {
            id,
            timestamp: timestamp.to_string(),
            level,
            source: source.to_string(),
            message: message.to_string(),
        }
    } else {
        LogLine {
            id,
            timestamp: String::new(),
            level: LogLevel::Info,
            source: "runtime".into(),
            message: clean,
        }
    }
}
fn read_recent(root: &Path, max_bytes: usize, max_lines: usize) -> Result<LogSnapshot, String> {
    let mut files = fs::read_dir(root)
        .map_err(|error| format!("日志目录读取失败：{error}"))?
        .map(|entry| entry.map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("dockmapper.log"))
        })
        .collect::<Vec<_>>();
    files.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    let mut budget = max_bytes;
    let mut newest = Vec::new();
    let mut truncated = false;
    for entry in files {
        if budget == 0 || newest.len() >= max_lines {
            truncated = true;
            break;
        }
        let mut file =
            fs::File::open(entry.path()).map_err(|error| format!("日志文件读取失败：{error}"))?;
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        let start = length.saturating_sub(budget as u64);
        if start > 0 {
            truncated = true;
        }
        file.seek(SeekFrom::Start(start))
            .map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        file.take(length - start)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("日志读取失败：{error}"))?;
        budget = budget.saturating_sub(bytes.len());
        let mut offset = start;
        let mut complete = Vec::new();
        let mut context: Option<(String, LogLevel, String)> = None;
        for (index, part) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
            let position = offset;
            offset += part.len() as u64;
            if (start > 0 && index == 0) || !part.ends_with(b"\n") {
                continue;
            }
            let text = String::from_utf8_lossy(part);
            let mut row = parse_line(
                format!("{}:{position}", entry.file_name().to_string_lossy()),
                text.trim_end_matches(['\r', '\n']),
            );
            if row.timestamp.is_empty() {
                if let Some((timestamp, level, source)) = &context {
                    row.timestamp = timestamp.clone();
                    row.level = *level;
                    row.source = source.clone();
                }
            } else {
                context = Some((row.timestamp.clone(), row.level, row.source.clone()));
            }
            complete.push(row);
        }
        complete.reverse();
        let remaining = max_lines.saturating_sub(newest.len());
        if complete.len() > remaining {
            truncated = true;
        }
        newest.extend(complete.into_iter().take(remaining));
    }
    newest.reverse();
    newest.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    Ok(LogSnapshot {
        lines: newest,
        truncated,
    })
}
fn stored_log_files(root: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).map_err(|error| format!("日志目录读取失败：{error}"))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name == "dockmapper.log" || name.starts_with("dockmapper.log."))
            && entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn all_log_text(root: &Path) -> Result<String, String> {
    let mut text = String::new();
    for path in stored_log_files(root)? {
        let bytes = fs::read(path).map_err(|error| format!("日志文件读取失败：{error}"))?;
        text.push_str(&String::from_utf8_lossy(&bytes));
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
    }
    Ok(redact_sensitive_text(&text))
}

fn clear_stored_logs(root: &Path) -> Result<(), String> {
    for path in stored_log_files(root)? {
        // Keep open append handles valid on Windows; subsequent records still append normally.
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_len(0))
            .map_err(|error| format!("日志删除失败：{error}"))?;
    }
    Ok(())
}

fn frontend_line(level: LogLevel, source: LogSource, message: &str) -> Result<String, String> {
    use std::fmt::Write;
    use tracing_subscriber::fmt::{
        format::Writer,
        time::{FormatTime, SystemTime},
    };
    if message.len() > 2048 {
        return Err("日志消息超过长度限制".into());
    }
    if message.trim().is_empty() {
        return Err("日志内容不能为空".into());
    }
    let message = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    let mut line = String::new();
    SystemTime
        .format_time(&mut Writer::new(&mut line))
        .map_err(|_| "日志时间格式化失败")?;
    writeln!(
        &mut line,
        " {} dock_mapper::frontend: source={} {}",
        level.label(),
        source.label(),
        redact_sensitive_text(&message)
    )
    .map_err(|_| "日志格式化失败")?;
    Ok(line)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_logs_merge_new_rows_and_recover_after_clear() {
        let store = LogStore::new(crate::db::Database::open(Path::new(":memory:")).unwrap()).unwrap();
        let mut lines = Vec::new();
        for message in ["first", "second"] {
            store.append(LogLevel::Info, LogSource::Settings, message).unwrap();
            store.refresh_recent(&mut lines).unwrap();
        }
        store.refresh_recent(&mut lines).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].message, "second");
        store.clear().unwrap();
        store.append(LogLevel::Info, LogSource::Settings, "new").unwrap();
        store.refresh_recent(&mut lines).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].message, "new");
        store.clear().unwrap();
        store.refresh_recent(&mut lines).unwrap();
        assert!(lines.is_empty());
    }

    #[test]
    fn recent_log_burst_matches_bounded_snapshot() {
        let store = LogStore::new(crate::db::Database::open(Path::new(":memory:")).unwrap()).unwrap();
        let mut lines = Vec::new();
        for n in 0..(MAX_LINES + 3) {
            store.append(LogLevel::Info, LogSource::Settings, &n.to_string()).unwrap();
            if n == 0 {
                store.refresh_recent(&mut lines).unwrap();
            }
        }
        store.refresh_recent(&mut lines).unwrap();
        assert_eq!(lines.len(), MAX_LINES);
        let mut expected = store.snapshot().unwrap().lines;
        expected.reverse();
        assert_eq!(lines, expected);
    }
    fn fixture() -> std::path::PathBuf {
        crate::test_support::temporary_directory("dockmapper-logs")
    }
    #[test]
    fn copying_all_logs_includes_records_beyond_the_visible_limit_and_redacts_paths() {
        let root = fixture();
        fs::write(root.join("dockmapper.log.2026-10-17"), "old record\n").unwrap();
        fs::write(
            root.join("dockmapper.log.2026-10-18"),
            format!(
                "{}error C:\\Users\\someone\\private.png\n",
                "new record\n".repeat(600)
            ),
        )
        .unwrap();
        fs::write(root.join("other-app.log"), "unrelated secret").unwrap();
        let text = all_log_text(&root).unwrap();
        assert!(text.starts_with("old record\n"));
        assert_eq!(text.matches("new record").count(), 600);
        assert!(!text.contains("private.png"));
        assert!(!text.contains("unrelated secret"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_all_logs_keeps_unrelated_files_and_allows_the_open_writer_to_continue() {
        use std::io::Write;
        let root = fixture();
        let current = root.join("dockmapper.log.2026-10-18");
        fs::write(&current, "old\n").unwrap();
        fs::write(root.join("dockmapper.log.2026-10-17"), "older\n").unwrap();
        fs::write(root.join("other-app.log"), "keep").unwrap();
        let mut writer = fs::OpenOptions::new().append(true).open(&current).unwrap();
        clear_stored_logs(&root).unwrap();
        assert!(all_log_text(&root).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(root.join("other-app.log")).unwrap(),
            "keep"
        );
        writer.write_all(b"new\n").unwrap();
        assert_eq!(all_log_text(&root).unwrap(), "new");
        clear_stored_logs(&root).unwrap();
        assert!(all_log_text(&root).unwrap().is_empty());
        drop(writer);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn log_actions_report_an_unreadable_directory_instead_of_claiming_success() {
        let root = fixture();
        let missing = root.join("missing");
        assert!(all_log_text(&missing).is_err());
        assert!(clear_stored_logs(&missing).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn logs_survive_reopening_and_rotate_in_chronological_order_with_limits() {
        let root = fixture();
        fs::write(
            root.join("dockmapper.log.2026-10-16"),
            "2026-10-16T00:00:00Z INFO dock_mapper: old\n",
        )
        .unwrap();
        fs::write(root.join("dockmapper.log.2026-10-17"), "2026-10-17T00:00:00Z WARN dock_mapper: new\n2026-10-17T00:00:01Z ERROR dock_mapper: last\n").unwrap();
        let report = read_recent(&root, 4096, 500).unwrap();
        assert_eq!(report.lines.len(), 3);
        assert_eq!(report.lines[0].message, "old");
        assert_eq!(
            read_recent(&root, 4096, 1).unwrap().lines[0].message,
            "last"
        );
        assert!(read_recent(&root, 4096, 1).unwrap().truncated);
        assert_eq!(
            read_recent(&root, 4096, 500).unwrap().lines[2].message,
            "last"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn partial_utf8_and_unfinished_last_line_are_not_shown() {
        let root = fixture();
        let text = "2026-10-17T00:00:00Z INFO dock_mapper: 中文记录\n2026-10-17T00:00:01Z INFO dock_mapper: complete\nunfinished";
        fs::write(root.join("dockmapper.log.2026-10-17"), text).unwrap();
        let report = read_recent(&root, text.len() - text.find("中文").unwrap() - 1, 500).unwrap();
        assert!(report.truncated);
        assert_eq!(report.lines.len(), 1);
        assert_eq!(report.lines[0].message, "complete");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn empty_logs_and_read_failures_are_different() {
        let root = fixture();
        assert!(
            read_recent(&root, MAX_BYTES, MAX_LINES)
                .unwrap()
                .lines
                .is_empty()
        );
        fs::remove_dir_all(&root).unwrap();
        assert!(read_recent(&root, MAX_BYTES, MAX_LINES).is_err());
    }
    #[test]
    fn frontend_logs_are_bounded_single_line_and_redact_quoted_and_unc_paths() {
        let line = frontend_line(
            LogLevel::Error,
            LogSource::History,
            "读取失败 path=\"C:\\private\\a.png\" share=\\\\server\\secret\n伪造行",
        )
        .unwrap();
        assert_eq!(line.lines().count(), 1);
        assert!(!line.contains("private") && !line.contains("server"));
        assert!(frontend_line(LogLevel::Info, LogSource::Application, &"x".repeat(2049)).is_err());
        assert!(frontend_line(LogLevel::Info, LogSource::Application, " ").is_err());
    }
    #[test]
    fn snapshot_sorts_timestamps_and_preserves_multiline_error_context() {
        let root = fixture();
        fs::write(root.join("dockmapper.log.2026-10-17"), "2026-10-17T00:00:02Z INFO dock_mapper: later\n2026-10-17T00:00:01Z ERROR dock_mapper::ocr: earlier\ncontinued error detail\n").unwrap();
        let report = read_recent(&root, MAX_BYTES, MAX_LINES).unwrap();
        assert_eq!(report.lines[0].message, "earlier");
        assert_eq!(report.lines[1].message, "continued error detail");
        assert!(matches!(report.lines[1].level, LogLevel::Error));
        assert_eq!(report.lines[1].source, "ocr");
        assert_eq!(report.lines[2].message, "later");
        fs::remove_dir_all(root).unwrap();
    }
}

pub fn get_runtime_logs(root: &Path) -> Result<LogSnapshot, String> {
    read_recent(root, MAX_BYTES, MAX_LINES)
}
pub fn get_runtime_log_text(root: &Path) -> Result<String, String> {
    all_log_text(root)
}
pub fn clear_runtime_logs(root: &Path) -> Result<(), String> {
    clear_stored_logs(root)
}
pub fn append_runtime_log(
    root: &Path,
    level: LogLevel,
    source: LogSource,
    message: &str,
) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let line = frontend_line(level, source, message)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("dockmapper.log"))
        .map_err(|e| e.to_string())?;
    file.write_all(line.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|e| e.to_string())
}
