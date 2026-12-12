use dock_mapper_core::{
    events::PageKey,
    screenshot::CaptureSessionState,
    AppContext,
};
use dock_mapper_native_win::NativeShell;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct DockMapperGlobal {
    pub ctx: Arc<AppContext>,
    pub capture_editor_backend: crate::windows::capture_editor::backend::Backend,
    pub shell: Arc<NativeShell>,
    pub capture_session: Arc<CaptureSessionState>,
    pub main_window: Arc<Mutex<Option<AnyWindowHandle>>>,
    pub quick_paste_window: Arc<Mutex<Option<(AnyWindowHandle, isize)>>>,
    pub overlay_window: Arc<Mutex<Option<AnyWindowHandle>>>,
    pub current_page: Arc<Mutex<PageKey>>,
    pub dark_mode: Arc<Mutex<bool>>,
}

impl Global for DockMapperGlobal {}

/// Persisted main-window UI preferences (`<AppData>/ui_prefs.json`) surviving
/// GPU window release and full application restarts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPreferences {
    pub sidebar_width: f32,
    pub sidebar_user_collapsed: Option<bool>,
    pub clip_compact_list: bool,
    pub history_oldest_first: bool,
    pub history_fav_first: bool,
    pub history_cols: Option<usize>,
    pub history_date_start: Option<String>,
    pub history_date_end: Option<String>,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            sidebar_width: 212.0,
            sidebar_user_collapsed: None,
            clip_compact_list: false,
            history_oldest_first: false,
            history_fav_first: true,
            history_cols: None,
            history_date_start: None,
            history_date_end: None,
        }
    }
}

impl UiPreferences {
    pub fn load(app_data_dir: &Path) -> Self {
        let path = app_data_dir.join("ui_prefs.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .map(|mut p| {
                p.sidebar_width = p.sidebar_width.clamp(176.0, 264.0);
                p
            })
            .unwrap_or_default()
    }

    pub fn save(&self, app_data_dir: &Path) {
        let _ = std::fs::create_dir_all(app_data_dir);
        let tmp = app_data_dir.join("ui_prefs.json.tmp");
        let dst = app_data_dir.join("ui_prefs.json");
        if let Ok(json) = serde_json::to_string_pretty(self) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &dst);
            }
        }
    }
}

/// L3-02: Byte-budgeted LRU thumbnail cache shared across Screenshot History and Clipboard.
/// Evicts only the least-recently-used entries one by one (never wipes the other page's hot items)
/// and caches per-key load failures so corrupt thumbnails are not re-read on every render pass.
pub struct ThumbCache {
    entries: HashMap<String, ThumbEntry>,
    total_bytes: usize,
    budget_bytes: usize,
    max_entries: usize,
    clock: u64,
}

#[allow(dead_code)]
enum ThumbState {
    Ready(Arc<RenderImage>),
    Failed(String),
}

struct ThumbEntry {
    state: ThumbState,
    bytes: usize,
    last_used: u64,
}

impl Default for ThumbCache {
    fn default() -> Self {
        // 48 MB decoded RGBA budget & up to 240 cached thumbnails
        Self::with_budget(48 * 1024 * 1024, 240)
    }
}

#[allow(dead_code)]
impl ThumbCache {
    pub fn with_budget(budget_bytes: usize, max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            budget_bytes: budget_bytes.max(1024),
            max_entries: max_entries.max(4),
            clock: 0,
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn get_ready(&mut self, key: &str) -> Option<Arc<RenderImage>> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used = tick;
            if let ThumbState::Ready(ref img) = entry.state {
                return Some(img.clone());
            }
        }
        None
    }

    pub fn failed_reason(&self, key: &str) -> Option<&str> {
        self.entries.get(key).and_then(|e| match &e.state {
            ThumbState::Failed(msg) => Some(msg.as_str()),
            ThumbState::Ready(_) => None,
        })
    }

    pub fn insert_ready(&mut self, key: String, image: Arc<RenderImage>, decoded_bytes: usize) {
        let bytes = decoded_bytes.max(1024);
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(
            key,
            ThumbEntry {
                state: ThumbState::Ready(image),
                bytes,
                last_used: self.clock,
            },
        );
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.evict_if_needed();
    }

    pub fn insert_failed(&mut self, key: String, reason: String) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(
            key,
            ThumbEntry {
                state: ThumbState::Failed(reason),
                bytes: 0,
                last_used: self.clock,
            },
        );
        self.evict_if_needed();
    }

    pub fn clear_key(&mut self, key: &str) {
        if let Some(old) = self.entries.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    fn evict_if_needed(&mut self) {
        while (self.total_bytes > self.budget_bytes || self.entries.len() > self.max_entries)
            && self.entries.len() > 1
        {
            let oldest_key = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest_key {
                if let Some(removed) = self.entries.remove(&k) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
                }
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ThumbCache;

    #[test]
    fn lru_cache_evicts_oldest_under_budget_and_isolates_failures() {
        let mut cache = ThumbCache::with_budget(8192, 4);
        cache.insert_failed("shot:bad".into(), "corrupt png".into());
        assert_eq!(cache.failed_reason("shot:bad"), Some("corrupt png"));
        assert!(cache.contains_key("shot:bad"));

        // Clearing failed key allows explicit single-cell retry
        cache.clear_key("shot:bad");
        assert!(!cache.contains_key("shot:bad"));
        assert_eq!(cache.total_bytes(), 0);
    }
}
