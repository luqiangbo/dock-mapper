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
    pub include_cursor: bool,
}
impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            format: "mp4".into(),
            include_cursor: true,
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
    pub color_palette: ColorPaletteConfig,
    pub minimize_to_tray: bool,
    pub studio: StudioConfig,
    pub recorder: RecorderConfig,
    pub clipboard: crate::clipboard::config::ClipboardConfig,
}
impl<T: Default> Default for AppConfig<T> {
    fn default() -> Self {
        Self {
            screenshot_config: Default::default(),
            translation_config: T::default(),
            key_mappings: Vec::new(),
            key_mapping_enabled: false,
            ui_font: "Microsoft YaHei UI".into(),
            color_palette: Default::default(),
            minimize_to_tray: true,
            studio: Default::default(),
            recorder: Default::default(),
            clipboard: Default::default(),
        }
    }
}
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<AppConfig<T>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("配置损坏：{e}")),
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
