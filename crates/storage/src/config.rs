use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioConfig {
    pub recent_documents: Vec<PathBuf>,
    pub autosave: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    pub fps: u32,
    pub format: String,
    pub quality: f32,
    pub include_cursor: bool,
    pub shortcut: String,
}
impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            format: "mp4".into(),
            quality: 80.0,
            include_cursor: true,
            shortcut: String::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotConfig {
    pub filename_prefix: String,
    pub shortcut: String,
    pub save_directory: Option<PathBuf>,
    pub pin_shortcut: String,
    pub quick_ocr_shortcut: String,
    pub restore_pins: bool,
    pub pin_history_limit: usize,
    pub auto_translate_after_ocr: bool,
}
impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            filename_prefix: "DockMapper".into(),
            shortcut: "Control+1".into(),
            pin_shortcut: "Control+2".into(),
            quick_ocr_shortcut: String::new(),
            save_directory: None,
            restore_pins: true,
            pin_history_limit: 20,
            auto_translate_after_ocr: false,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorPaletteConfig {
    pub recent: Vec<String>,
    pub favorites: Vec<String>,
}

/// 任务栏挂件可独立开关与排序的 5 个功能项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarWidgetItemKind {
    Network,
    Cpu,
    Memory,
    Gpu,
    ScreenshotAction,
}

impl TaskbarWidgetItemKind {
    pub const ALL: &'static [Self] = &[
        Self::Network,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::ScreenshotAction,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarWidgetItemConfig {
    pub kind: TaskbarWidgetItemKind,
    pub visible: bool,
}

impl Default for TaskbarWidgetItemConfig {
    fn default() -> Self {
        Self {
            kind: TaskbarWidgetItemKind::Network,
            visible: true,
        }
    }
}

/// 任务栏挂件持久化配置（开关 + 有序显隐项列表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarWidgetConfig {
    pub enabled: bool,
    pub items: Vec<TaskbarWidgetItemConfig>,
}

impl Default for TaskbarWidgetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            items: TaskbarWidgetItemKind::ALL
                .iter()
                .map(|&kind| TaskbarWidgetItemConfig {
                    kind,
                    visible: true,
                })
                .collect(),
        }
    }
}

impl TaskbarWidgetConfig {
    /// 去重并按默认顺序补齐缺失的挂件项（兼容旧配置升级）。
    pub fn normalize(&mut self) {
        let mut seen = Vec::with_capacity(TaskbarWidgetItemKind::ALL.len());
        let mut normalized = Vec::with_capacity(TaskbarWidgetItemKind::ALL.len());
        for item in std::mem::take(&mut self.items) {
            if !seen.contains(&item.kind) {
                seen.push(item.kind);
                normalized.push(item);
            }
        }
        for &kind in TaskbarWidgetItemKind::ALL {
            if !seen.contains(&kind) {
                normalized.push(TaskbarWidgetItemConfig {
                    kind,
                    visible: true,
                });
            }
        }
        self.items = normalized;
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    pub fn set_item_visible(&mut self, kind: TaskbarWidgetItemKind, visible: bool) -> bool {
        self.normalize();
        if let Some(item) = self.items.iter_mut().find(|item| item.kind == kind) {
            if item.visible != visible {
                item.visible = visible;
                return true;
            }
        }
        false
    }

    pub fn move_item_up(&mut self, index: usize) -> bool {
        self.normalize();
        if index == 0 || index >= self.items.len() {
            return false;
        }
        self.items.swap(index - 1, index);
        true
    }

    pub fn move_item_down(&mut self, index: usize) -> bool {
        self.normalize();
        if index + 1 >= self.items.len() {
            return false;
        }
        self.items.swap(index, index + 1);
        true
    }
}

/// Translation payload is owned by ocr-translate; storage has no reverse dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, bound(deserialize = "T: DeserializeOwned + Default"))]
pub struct AppConfig<T: Default = serde_json::Value> {
    pub screenshot_config: ScreenshotConfig,
    pub translation_config: T,
    pub key_mappings: Vec<serde_json::Value>,
    #[serde(alias = "mapping_enabled")]
    pub key_mapping_enabled: bool,
    pub ui_font: String,
    pub theme: String,
    pub theme_name: String,
    pub light_theme_name: String,
    pub dark_theme_name: String,
    pub autostart: bool,
    pub color_palette: ColorPaletteConfig,
    pub minimize_to_tray: bool,
    pub studio: StudioConfig,
    pub recorder: RecorderConfig,
    pub clipboard: crate::clipboard::config::ClipboardConfig,
    pub taskbar_widget: TaskbarWidgetConfig,
}
impl<T: Default> Default for AppConfig<T> {
    fn default() -> Self {
        Self {
            screenshot_config: Default::default(),
            translation_config: T::default(),
            key_mappings: Vec::new(),
            key_mapping_enabled: false,
            ui_font: "Microsoft YaHei UI".into(),
            theme: "system".into(),
            theme_name: "Default".into(),
            light_theme_name: "GitHub Light".into(),
            dark_theme_name: "GitHub Dark".into(),
            autostart: false,
            color_palette: Default::default(),
            minimize_to_tray: true,
            studio: Default::default(),
            recorder: Default::default(),
            clipboard: Default::default(),
            taskbar_widget: Default::default(),
        }
    }
}
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<AppConfig<T>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let mut cfg: AppConfig<T> = serde_json::from_str(text.trim_start_matches('\u{FEFF}'))
                .map_err(|e| format!("配置损坏：{e}"))?;
            cfg.taskbar_widget.normalize();
            Ok(cfg)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(format!("读取配置失败：{e}")),
    }
}
pub fn save<T: Serialize + Default>(path: &Path, config: &AppConfig<T>) -> Result<(), String> {
    crate::paths::write_atomic(
        path,
        &serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_persists_all_fields_and_keeps_defaults() {
        let dir = crate::test_support::temporary_directory("dockmapper-config-roundtrip");
        let path = dir.join("config.json");

        let mut cfg = AppConfig::<serde_json::Value>::default();
        cfg.theme = "dark".into();
        cfg.theme_name = "Slate Ocean".into();
        cfg.light_theme_name = "Catppuccin Latte".into();
        cfg.dark_theme_name = "Tokyo Night".into();
        cfg.ui_font = "Segoe UI".into();
        cfg.autostart = true;
        cfg.minimize_to_tray = false;
        cfg.screenshot_config.shortcut = "Ctrl+Shift+A".into();
        cfg.screenshot_config.quick_ocr_shortcut = "Ctrl+Alt+O".into();
        cfg.screenshot_config.save_directory = Some(dir.join("shots"));
        cfg.recorder.format = "webp".into();
        cfg.recorder.fps = 24;
        cfg.recorder.quality = 75.0;
        cfg.recorder.shortcut = "Ctrl+Shift+R".into();
        cfg.clipboard.shortcut = "Alt+V".into();
        cfg.key_mapping_enabled = true;

        save(&path, &cfg).unwrap();
        let loaded = load::<serde_json::Value>(&path).unwrap();
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.theme_name, "Slate Ocean");
        assert_eq!(loaded.light_theme_name, "Catppuccin Latte");
        assert_eq!(loaded.dark_theme_name, "Tokyo Night");
        assert_eq!(loaded.ui_font, "Segoe UI");
        assert!(loaded.autostart);
        assert!(!loaded.minimize_to_tray);
        assert_eq!(loaded.screenshot_config.shortcut, "Ctrl+Shift+A");
        assert_eq!(loaded.screenshot_config.quick_ocr_shortcut, "Ctrl+Alt+O");
        assert_eq!(loaded.screenshot_config.save_directory, Some(dir.join("shots")));
        assert_eq!(loaded.recorder.format, "webp");
        assert_eq!(loaded.recorder.fps, 24);
        assert!((loaded.recorder.quality - 75.0).abs() < 1e-4);
        assert_eq!(loaded.recorder.shortcut, "Ctrl+Shift+R");
        assert_eq!(loaded.clipboard.shortcut, "Alt+V");
        assert!(loaded.key_mapping_enabled);

        if let Err(err) = std::fs::remove_dir_all(dir) {
            tracing::warn!(?err, "cleanup temp config dir failed");
        }
    }

    #[test]
    fn loads_config_with_utf8_bom() {
        let dir = crate::test_support::temporary_directory("dockmapper-config-bom");
        let path = dir.join("config.json");

        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(br#"{"minimize_to_tray": false, "theme": "dark"}"#);
        std::fs::write(&path, raw).unwrap();

        let loaded = load::<serde_json::Value>(&path).unwrap();
        assert!(!loaded.minimize_to_tray);
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.theme_name, "Default");
        assert_eq!(loaded.light_theme_name, "GitHub Light");
        assert_eq!(loaded.dark_theme_name, "GitHub Dark");

        if let Err(err) = std::fs::remove_dir_all(dir) {
            tracing::warn!(?err, "cleanup temp bom config dir failed");
        }
    }

    #[test]
    fn default_config_resets_all_modules_to_batch11_defaults() {
        let cfg = AppConfig::<serde_json::Value>::default();
        assert_eq!(cfg.screenshot_config.shortcut, "Control+1");
        assert_eq!(cfg.screenshot_config.pin_shortcut, "Control+2");
        assert!(cfg.screenshot_config.quick_ocr_shortcut.is_empty());
        assert!(cfg.recorder.shortcut.is_empty());
        assert_eq!(cfg.clipboard.shortcut, "Control+Shift+V");
        assert!(cfg.clipboard.enabled);
        assert!(cfg.clipboard.record_images);
        assert_eq!(cfg.theme, "system");
        assert_eq!(cfg.light_theme_name, "GitHub Light");
        assert_eq!(cfg.dark_theme_name, "GitHub Dark");
        assert_eq!(cfg.ui_font, "Microsoft YaHei UI");
        assert!(cfg.minimize_to_tray);
        assert!(!cfg.autostart);
        assert!(cfg.key_mappings.is_empty());
        assert!(!cfg.key_mapping_enabled);
        assert!(cfg.taskbar_widget.enabled);
        assert_eq!(cfg.taskbar_widget.items.len(), 5);
    }

    #[test]
    fn taskbar_widget_config_defaults_normalize_toggle_reorder_and_roundtrip() {
        let mut cfg = TaskbarWidgetConfig::default();
        assert!(cfg.enabled);
        assert_eq!(
            cfg.items.iter().map(|i| i.kind).collect::<Vec<_>>(),
            vec![
                TaskbarWidgetItemKind::Network,
                TaskbarWidgetItemKind::Cpu,
                TaskbarWidgetItemKind::Memory,
                TaskbarWidgetItemKind::Gpu,
                TaskbarWidgetItemKind::ScreenshotAction,
            ]
        );
        assert!(cfg.items.iter().all(|i| i.visible));

        // 边界：首项不可上移，末项不可下移
        assert!(!cfg.move_item_up(0));
        assert!(!cfg.move_item_down(4));
        assert!(!cfg.move_item_up(10));
        assert!(!cfg.move_item_down(10));

        // 合法上移与下移
        assert!(cfg.move_item_down(0));
        assert_eq!(cfg.items[0].kind, TaskbarWidgetItemKind::Cpu);
        assert_eq!(cfg.items[1].kind, TaskbarWidgetItemKind::Network);
        assert!(cfg.move_item_up(4));
        assert_eq!(cfg.items[3].kind, TaskbarWidgetItemKind::ScreenshotAction);
        assert_eq!(cfg.items[4].kind, TaskbarWidgetItemKind::Gpu);

        // 显隐切换
        assert!(cfg.set_item_visible(TaskbarWidgetItemKind::Gpu, false));
        assert!(!cfg.set_item_visible(TaskbarWidgetItemKind::Gpu, false));
        assert!(!cfg.items[4].visible);

        // 序列化往返
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: TaskbarWidgetConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, cfg);

        // 缺失项与重复项自动补齐
        let mut partial: TaskbarWidgetConfig = serde_json::from_str(
            r#"{"enabled": false, "items": [{"kind": "gpu", "visible": false}, {"kind": "gpu", "visible": true}]}"#,
        )
        .unwrap();
        partial.normalize();
        assert!(!partial.enabled);
        assert_eq!(partial.items.len(), 5);
        assert_eq!(partial.items[0].kind, TaskbarWidgetItemKind::Gpu);
        assert!(!partial.items[0].visible);
        assert_eq!(partial.items[1].kind, TaskbarWidgetItemKind::Network);
        assert!(partial.items[1].visible);
        assert_eq!(partial.items[2].kind, TaskbarWidgetItemKind::Cpu);
        assert_eq!(partial.items[3].kind, TaskbarWidgetItemKind::Memory);
        assert_eq!(
            partial.items[4].kind,
            TaskbarWidgetItemKind::ScreenshotAction
        );

        // 旧配置文件缺少 taskbar_widget 字段时自动按默认补齐
        let dir = crate::test_support::temporary_directory("dockmapper-taskbar-legacy");
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"theme": "dark"}"#).unwrap();
        let loaded = load::<serde_json::Value>(&path).unwrap();
        assert_eq!(loaded.taskbar_widget, TaskbarWidgetConfig::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
