use crate::{KeyMapping, WidgetConfig};
use serde::{Deserialize, Serialize};
mod installation;
mod migration;
mod storage;

pub use installation::load_for_installation;
#[cfg(test)]
pub(crate) use migration::normalize_annotation_tool_style;
pub(crate) use migration::normalize_loaded_config;
pub use migration::{
    clear_recent_palette, normalize_key_visualizer_config, normalize_palette,
    normalize_screenshot_config, record_palette_color, set_palette_favorite,
};
pub use storage::load_for_build;
pub use storage::{load, load_for_mutation, save, save_reset};
pub use storage::write_atomic_file;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ColorCopyFormat {
    Hex,
    Rgb,
    Hsl,
    Hsv,
    Css,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CaptureSizeUnit {
    Px,
    Dip,
}

impl Default for CaptureSizeUnit {
    fn default() -> Self {
        Self::Px
    }
}

/// Persisted colour swatches are deliberately small and canonical.  Keeping
/// them in the existing JSON transaction means they remain available offline
/// without introducing a second storage backend.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ColorPaletteConfig {
    pub recent: Vec<String>,
    pub favorites: Vec<String>,
}

impl Default for ColorCopyFormat {
    fn default() -> Self {
        Self::Hex
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub settings_reset_revision: u64,
    pub ui_font: String,
    #[serde(default)]
    pub theme_mode: String,
    #[serde(default)]
    pub theme_preset: String,
    #[serde(default)]
    pub theme_accent: Option<String>,
    #[serde(rename = "_installation_id")]
    pub installation_id: Option<String>,
    #[serde(default, rename = "_defaults_build_id")]
    pub defaults_build_id: Option<String>,
    pub key_mappings: Vec<KeyMapping>,
    #[serde(default)]
    pub key_mapping_runtime_version: u8,
    pub key_mapping_enabled: bool,
    pub widget_config: WidgetConfig,
    pub minimize_to_tray: bool,
    pub screenshot_config: ScreenshotConfig,
    pub translation_config: crate::translation::settings::TranslationConfig,
    pub color_palette: ColorPaletteConfig,
    pub key_visualizer_config: KeyVisualizerConfig,
    #[serde(default, rename = "presentation_config", skip_serializing)]
    legacy_presentation_config: Option<LegacyPresentationConfig>,
    /// 遗留系统映射恢复资料，保留兼容；运行时映射不读取或覆盖。
    pub scancode_map_backup: Option<String>,
    /// 遗留系统映射的历史标记，显式清理后清空；不参与运行时规则。
    pub applied_scancode_map: Option<String>,
    #[serde(default)]
    pub scancode_write_boot: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
struct LegacyPresentationConfig {
    clicks: bool,
    highlight: bool,
    lock_keys: bool,
}

impl Default for LegacyPresentationConfig {
    fn default() -> Self {
        Self {
            clicks: true,
            highlight: true,
            lock_keys: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct KeyVisualizerConfig {
    pub enabled: bool,
    pub show_modifiers: bool,
    pub show_combinations: bool,
    pub show_characters: bool,
    pub show_other: bool,
    pub clicks: bool,
    pub highlight: bool,
    pub lock_keys: bool,
    pub font_size: u16,
    pub scale_percent: u16,
    pub text_opacity: u8,
}

impl Default for KeyVisualizerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            show_modifiers: true,
            show_combinations: true,
            show_characters: true,
            show_other: true,
            clicks: true,
            highlight: true,
            lock_keys: true,
            font_size: 28,
            scale_percent: 100,
            text_opacity: 100,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotConfig {
    pub experience: CaptureExperience,
    pub toolbar_tools: Vec<ScreenshotToolbarTool>,
    pub shortcut: String,
    pub pin_shortcut: String,
    pub history_shortcut: String,
    pub toggle_pin_shortcut: String,
    pub quick_ocr_shortcut: String,
    pub save_path_shortcut: String,
    pub markdown_shortcut: String,
    pub save_directory: Option<String>,
    pub filename_prefix: String,
    pub color_copy_format: ColorCopyFormat,
    /// Last solid color selected by the screenshot annotation tools.
    pub annotation_color: String,
    pub annotation_outline: AnnotationOutlineConfig,
    pub annotation_styles: ScreenshotAnnotationStyles,
    #[serde(
        default = "annotation_styles_not_initialized",
        rename = "_annotation_styles_initialized"
    )]
    pub annotation_styles_initialized: bool,
    /// The size unit preferred by the capture overlay. PNG export is always
    /// physical pixels; DIP is only an editing/display convenience.
    pub capture_size_unit: CaptureSizeUnit,
    pub text_font_favorites: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureRegion {
    #[serde(default)]
    pub physical: bool,
    pub screen: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturePreset {
    pub name: String,
    pub region: Option<CaptureRegion>,
    pub delay_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureExperience {
    pub hide_main_window: bool,
    pub number_start: u32,
    pub number_appearance: String,
    pub number_palette: String,
    pub number_format: String,
    pub number_renumber: bool,
    pub number_comment: String,
    pub presets: Vec<CapturePreset>,
    pub restore_pins: bool,
    pub pin_history_limit: usize,
    pub detection: String,
    pub grid: bool,
    pub zoom: u32,
    pub hints: bool,
    pub guides: bool,
    pub remember_tool: bool,
    pub shared_color: bool,
    pub last_tool: String,
    pub region_limit: usize,
    pub regions: Vec<CaptureRegion>,
    pub radius: u32,
    pub border: u32,
    pub shadow: u32,
    pub ruler: bool,
    pub auto_translate_after_ocr: bool,
    pub auto_ocr_after_selection: bool,
}

impl Default for CaptureExperience {
    fn default() -> Self {
        Self {
            hide_main_window: true,
            number_start: 1,
            number_appearance: "flat".into(),
            number_palette: "custom".into(),
            number_format: "decimal".into(),
            number_renumber: true,
            number_comment: String::new(),
            presets: Vec::new(),
            restore_pins: true,
            pin_history_limit: 20,
            detection: "elements".into(),
            grid: true,
            zoom: 8,
            hints: true,
            guides: false,
            remember_tool: false,
            shared_color: true,
            last_tool: "select".into(),
            region_limit: 10,
            regions: Vec::new(),
            radius: 0,
            border: 0,
            shadow: 0,
            ruler: false,
            auto_translate_after_ocr: false,
            auto_ocr_after_selection: true,
        }
    }
}

#[cfg(test)]
mod capture_experience_tests {
    use super::*;
    #[test]
    fn existing_settings_gain_safe_capture_defaults() {
        let config: ScreenshotConfig = serde_json::from_str("{}").unwrap();
        assert!(config.experience.hide_main_window);
        assert_eq!(config.experience.detection, "elements");
        assert_eq!(config.experience.region_limit, 10);
        assert_eq!(config.experience.pin_history_limit, 20);
        assert!(!config.experience.ruler);
        assert!(config.experience.restore_pins);
        assert!(!config.experience.remember_tool);
        assert_eq!(config.experience.radius, 0);
        assert_eq!(config.experience.number_appearance, "flat");
        assert_eq!(config.experience.number_palette, "custom");
        let existing: ScreenshotConfig =
            serde_json::from_str(r#"{"experience":{"grid":false}}"#).unwrap();
        assert!(existing.experience.hide_main_window);
        assert!(!existing.experience.grid);
        let value = serde_json::to_value(&existing).unwrap();
        assert_eq!(value["experience"]["auto_ocr_after_selection"], true);
        let disabled: ScreenshotConfig = serde_json::from_str(r#"{"experience":{"auto_ocr_after_selection":false,"grid":false}}"#).unwrap();
        let restored: ScreenshotConfig = serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!restored.experience.auto_ocr_after_selection);
        assert!(!restored.experience.grid);
    }
    #[test]
    fn capture_window_visibility_choice_survives_saving_and_reopening() {
        let directory = std::env::temp_dir().join(format!(
            "dock-mapper-capture-visibility-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("config.json");
        let mut config = AppConfig::default();
        assert!(config.screenshot_config.experience.hide_main_window);
        for hidden in [false, false, true] {
            config.screenshot_config.experience.hide_main_window = hidden;
            save(&path, &config).unwrap();
            config = load_for_mutation(&path).unwrap();
            assert_eq!(config.screenshot_config.experience.hide_main_window, hidden);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn unsupported_number_designs_fall_back_without_losing_other_preferences() {
        let mut config = ScreenshotConfig::default();
        config.experience.number_appearance = "unknown".into();
        config.experience.number_palette = "unknown".into();
        config.experience.number_start = 7;
        config.experience.number_renumber = false;
        normalize_screenshot_config(&mut config);
        assert_eq!(config.experience.number_appearance, "flat");
        assert_eq!(config.experience.number_palette, "custom");
        assert_eq!(config.experience.number_start, 7);
        assert!(!config.experience.number_renumber);
    }

    #[test]
    fn capture_preferences_survive_reopening_and_invalid_ranges_are_bounded() {
        let mut config = ScreenshotConfig::default();
        config.experience.number_format = "roman".into();
        config.experience.number_appearance = "raised".into();
        config.experience.number_palette = "mint".into();
        config.experience.shared_color = false;
        config.experience.zoom = 999;
        config.experience.shadow = 999;
        normalize_screenshot_config(&mut config);
        let restored: ScreenshotConfig =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(restored.experience.zoom, 24);
        assert_eq!(restored.experience.shadow, 64);
        assert_eq!(restored.experience.number_format, "roman");
        assert_eq!(restored.experience.number_appearance, "flat");
        assert_eq!(restored.experience.number_palette, "custom");
        assert!(!restored.experience.shared_color);
        assert_eq!(
            restored.annotation_styles.number.background_color,
            "#bde3cf"
        );
    }
}

fn annotation_styles_not_initialized() -> bool {
    false
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            shortcut: "Control+1".into(),
            experience: CaptureExperience::default(),
            toolbar_tools: default_screenshot_toolbar_tools(),
            pin_shortcut: "Control+2".into(),
            history_shortcut: String::new(),
            toggle_pin_shortcut: "Control+Alt+P".into(),
            quick_ocr_shortcut: String::new(),
            save_path_shortcut: String::new(),
            markdown_shortcut: String::new(),
            save_directory: None,
            filename_prefix: "DockMapper".into(),
            color_copy_format: ColorCopyFormat::Hex,
            annotation_color: "#e03131".into(),
            annotation_outline: AnnotationOutlineConfig::default(),
            annotation_styles: ScreenshotAnnotationStyles::default(),
            annotation_styles_initialized: true,
            capture_size_unit: CaptureSizeUnit::Px,
            text_font_favorites: [
                "microsoft-yahei",
                "segoe-ui",
                "dengxian",
                "simhei",
                "kaiti",
                "consolas",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenshotToolbarTool {
    pub id: String,
    pub visible: bool,
}

pub fn default_screenshot_toolbar_tools() -> Vec<ScreenshotToolbarTool> {
    [
        "select",
        "rect",
        "arrow",
        "text",
        "mosaic",
        "number",
        "translate",
        "pen",
        "highlight",
        "ellipse",
        "diamond",
        "eraser",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, id)| ScreenshotToolbarTool {
        id: id.into(),
        visible: index < 7,
    })
    .collect()
}

pub fn normalize_screenshot_toolbar_tools(tools: &mut Vec<ScreenshotToolbarTool>) {
    let defaults = default_screenshot_toolbar_tools();
    let mut seen = std::collections::HashSet::new();
    tools.retain(|tool| {
        defaults.iter().any(|known| known.id == tool.id) && seen.insert(tool.id.clone())
    });
    tools.extend(defaults.into_iter().filter(|tool| !seen.contains(&tool.id)));
}

#[cfg(test)]
mod screenshot_toolbar_tests {
    use super::*;
    #[test]
    fn removed_tools_are_filtered_and_last_tool_returns_to_selection() {
        let mut config = ScreenshotConfig::default();
        config.toolbar_tools.insert(
            0,
            ScreenshotToolbarTool {
                id: "spotlight".into(),
                visible: true,
            },
        );
        config.toolbar_tools.insert(
            1,
            ScreenshotToolbarTool {
                id: "magnifier".into(),
                visible: true,
            },
        );
        config.toolbar_tools.insert(
            2,
            ScreenshotToolbarTool {
                id: "line".into(),
                visible: true,
            },
        );
        config.experience.last_tool = "line".into();
        normalize_screenshot_config(&mut config);
        assert_eq!(config.experience.last_tool, "select");
        assert!(config
            .toolbar_tools
            .iter()
            .all(|t| t.id != "spotlight" && t.id != "magnifier" && t.id != "line"));
        assert_eq!(config.toolbar_tools[0].id, "select");
    }
    #[test]
    fn wheel_width_seven_survives_normalization_and_reopening() {
        let mut config = ScreenshotConfig::default();
        config.annotation_styles.arrow.stroke_width = 7.0;
        config.annotation_styles.pen.stroke_width = 7.0;
        normalize_screenshot_config(&mut config);
        let mut reopened: ScreenshotConfig =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        normalize_screenshot_config(&mut reopened);
        assert_eq!(reopened.annotation_styles.arrow.stroke_width, 7.0);
        assert_eq!(reopened.annotation_styles.pen.stroke_width, 7.0);
    }
    #[test]
    fn translation_is_added_to_old_toolbar_but_never_restored_as_a_drawing_tool() {
        let mut config = ScreenshotConfig::default();
        config.toolbar_tools.retain(|tool| tool.id != "translate");
        config.experience.last_tool = "translate".into();
        normalize_screenshot_config(&mut config);
        assert!(config
            .toolbar_tools
            .iter()
            .any(|tool| tool.id == "translate" && tool.visible));
        assert_eq!(config.experience.last_tool, "select");
        let index = config
            .toolbar_tools
            .iter()
            .position(|tool| tool.id == "translate")
            .unwrap();
        config.toolbar_tools.swap(0, index);
        config.toolbar_tools[0].visible = false;
        let mut read: ScreenshotConfig =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        normalize_screenshot_config(&mut read);
        assert_eq!(read.toolbar_tools[0].id, "translate");
        assert!(!read.toolbar_tools[0].visible);
    }
    #[test]
    fn old_settings_keep_original_tools_and_gain_visible_translation() {
        let config: ScreenshotConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(
            config
                .toolbar_tools
                .iter()
                .filter(|tool| tool.visible)
                .map(|tool| tool.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "select",
                "rect",
                "arrow",
                "text",
                "mosaic",
                "number",
                "translate"
            ]
        );
    }
    #[test]
    fn default_config_includes_left_alt_to_left_ctrl_mapping() {
        let config = AppConfig::default();
        assert_eq!(config.key_mappings.len(), 1);
        assert_eq!(
            config.key_mappings[0].source_key,
            crate::key_types::KeyCode::Alt
        );
        assert_eq!(
            config.key_mappings[0].target_key,
            crate::key_types::KeyCode::ControlLeft
        );
        assert!(config.key_mappings[0].enabled);
    }
    #[test]
    fn tool_order_and_visibility_survive_save_and_read() {
        let mut config = ScreenshotConfig::default();
        let ellipse_index = config
            .toolbar_tools
            .iter()
            .position(|tool| tool.id == "ellipse")
            .unwrap();
        config.toolbar_tools.swap(0, ellipse_index);
        config.toolbar_tools[0].visible = true;
        config.toolbar_tools[1].visible = false;
        normalize_screenshot_config(&mut config);
        let read: ScreenshotConfig =
            serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(config.toolbar_tools, read.toolbar_tools);
        assert_eq!(read.toolbar_tools[0].id, "ellipse");
        assert!(!read.toolbar_tools[1].visible);
    }
    #[test]
    fn unknown_and_repeated_tools_do_not_remove_other_tools() {
        let mut tools = vec![
            ScreenshotToolbarTool {
                id: "pen".into(),
                visible: false,
            },
            ScreenshotToolbarTool {
                id: "pen".into(),
                visible: true,
            },
            ScreenshotToolbarTool {
                id: "unknown".into(),
                visible: true,
            },
        ];
        normalize_screenshot_toolbar_tools(&mut tools);
        assert_eq!(tools.len(), default_screenshot_toolbar_tools().len());
        assert_eq!(tools[0].id, "pen");
        assert!(!tools[0].visible);
        assert_eq!(tools.iter().filter(|tool| tool.id == "pen").count(), 1);
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStrokeStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationFillStyle {
    #[default]
    None,
    Solid,
    Hachure,
    CrossHatch,
    Zigzag,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationArrowType {
    #[default]
    Sharp,
    Round,
    Elbow,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationArrowhead {
    #[default]
    None,
    Arrow,
    Triangle,
    TriangleOutline,
    Circle,
    CircleOutline,
    Dot,
    Diamond,
    DiamondOutline,
    Bar,
    CrowfootOne,
    CrowfootMany,
    CrowfootOneOrMany,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MosaicEffect {
    Pixelate,
    RandomPixelate,
    Blur,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnnotationToolStyleConfig {
    pub stroke_color: String,
    pub background_color: String,
    pub stroke_width: f64,
    pub stroke_style: AnnotationStrokeStyle,
    pub fill_style: AnnotationFillStyle,
    pub roughness: u8,
    pub opacity: f64,
    pub arrow_type: AnnotationArrowType,
    pub start_arrowhead: AnnotationArrowhead,
    pub end_arrowhead: AnnotationArrowhead,
    pub pressure: bool,
    pub block_size: u32,
    pub mosaic_effect: MosaicEffect,
    pub blur_radius: u32,
    pub font_size: u32,
    pub font_family: String,
    pub marker_size: u32,
    pub outline_enabled: bool,
    pub outline_color: String,
    pub outline_width: f64,
}

impl Default for AnnotationToolStyleConfig {
    fn default() -> Self {
        Self {
            stroke_color: "#e03131".into(),
            background_color: "#e03131".into(),
            stroke_width: 6.0,
            stroke_style: AnnotationStrokeStyle::Solid,
            fill_style: AnnotationFillStyle::None,
            roughness: 2,
            opacity: 1.0,
            arrow_type: AnnotationArrowType::Sharp,
            start_arrowhead: AnnotationArrowhead::None,
            end_arrowhead: AnnotationArrowhead::Arrow,
            pressure: true,
            block_size: 12,
            mosaic_effect: MosaicEffect::Pixelate,
            blur_radius: 12,
            font_size: 24,
            font_family: "microsoft-yahei".into(),
            marker_size: 36,
            outline_enabled: true,
            outline_color: "#ffffff".into(),
            outline_width: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScreenshotAnnotationStyles {
    pub shape: AnnotationToolStyleConfig,
    pub line: AnnotationToolStyleConfig,
    pub arrow: AnnotationToolStyleConfig,
    pub pen: AnnotationToolStyleConfig,
    pub highlight: AnnotationToolStyleConfig,
    pub text: AnnotationToolStyleConfig,
    pub number: AnnotationToolStyleConfig,
    pub mosaic: AnnotationToolStyleConfig,
}

impl Default for ScreenshotAnnotationStyles {
    fn default() -> Self {
        let base = AnnotationToolStyleConfig::default();
        let mut highlight = base.clone();
        highlight.stroke_width = 24.0;
        highlight.opacity = 0.32;
        highlight.pressure = false;
        let mut text = base.clone();
        text.background_color = "#000000".into();
        let mut number = base.clone();
        number.background_color = "#e03131".into();
        number.stroke_color = "#ffffff".into();
        number.marker_size = 28;
        Self {
            shape: base.clone(),
            line: base.clone(),
            arrow: base.clone(),
            pen: base.clone(),
            highlight,
            text,
            number,
            mosaic: base,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnnotationOutlineConfig {
    pub enabled: bool,
    pub color: String,
    pub width: f64,
}

impl Default for AnnotationOutlineConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            color: "#ffffff".into(),
            width: 1.0,
        }
    }
}

pub fn default_key_mappings() -> Vec<KeyMapping> {
    vec![KeyMapping {
        id: "default-alt-to-ctrl".into(),
        source_key: crate::key_types::KeyCode::Alt,
        target_key: crate::key_types::KeyCode::ControlLeft,
        enabled: true,
    }]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            settings_reset_revision: 0,
            ui_font: String::new(),
            theme_mode: "system".to_string(),
            theme_preset: String::new(),
            theme_accent: None,
            key_mappings: default_key_mappings(),
            key_mapping_runtime_version: 1,
            key_mapping_enabled: true,
            installation_id: None,
            defaults_build_id: None,
            widget_config: WidgetConfig::default(),
            minimize_to_tray: true,
            screenshot_config: ScreenshotConfig::default(),
            translation_config: Default::default(),
            color_palette: ColorPaletteConfig::default(),
            key_visualizer_config: KeyVisualizerConfig::default(),
            legacy_presentation_config: None,
            scancode_map_backup: None,
            applied_scancode_map: None,
            scancode_write_boot: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn screenshot_defaults_have_red_handdrawn_lines_and_bounded_system_fonts() {
        let mut config = ScreenshotConfig::default();
        assert_eq!(config.annotation_styles.line.stroke_color, "#e03131");
        assert_eq!(config.annotation_styles.line.roughness, 2);
        for style in [
            &config.annotation_styles.shape,
            &config.annotation_styles.line,
            &config.annotation_styles.arrow,
            &config.annotation_styles.pen,
        ] {
            assert_eq!(style.stroke_width, 6.0);
            assert_eq!(style.stroke_color, "#e03131");
            assert_eq!(style.roughness, 2);
        }
        assert_eq!(config.annotation_styles.text.font_size, 24);
        assert_eq!(config.annotation_styles.highlight.stroke_width, 24.0);
        assert_eq!(config.annotation_styles.highlight.opacity, 0.32);
        assert_eq!(config.annotation_styles.number.marker_size, 28);
        assert_eq!(
            config.annotation_styles.shape.fill_style,
            AnnotationFillStyle::None
        );
        config.text_font_favorites = (0..20)
            .map(|_| "arial".to_owned())
            .chain(["unknown".to_owned(), "simsun".to_owned()])
            .collect();
        normalize_screenshot_config(&mut config);
        assert_eq!(config.text_font_favorites, vec!["arial", "simsun"]);
        assert_eq!(config.annotation_styles.text.font_family, "arial");
        let restored: ScreenshotConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(restored.annotation_styles.text.font_family, "arial");
        assert_eq!(restored.text_font_favorites, config.text_font_favorites);
    }

    #[test]
    fn round_trip_preserves_disabled_mapping() {
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-config-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos()
        ));
        let config = AppConfig {
            applied_scancode_map: Some("AQIDBA==".into()),
            widget_config: WidgetConfig {
                refresh_interval_secs: 4,
                layout: crate::widget::WidgetLayoutSettings {
                    metric_gap: 17,
                    tray_gap: 24,
                    ..Default::default()
                },
                metrics: vec![
                    crate::WidgetMetricConfig {
                        pair_with: Some(crate::WidgetMetricKind::Memory),
                        kind: crate::WidgetMetricKind::Cpu,
                        enabled: true,
                        usage_scheme: crate::UsageScheme::Number,
                        icon_style: crate::widget::WidgetIconStyle::Filled,
                        row_layout: crate::widget::WidgetRowLayout::Single,
                    },
                    crate::WidgetMetricConfig {
                        pair_with: Some(crate::WidgetMetricKind::Cpu),
                        kind: crate::WidgetMetricKind::Memory,
                        row_layout: crate::widget::WidgetRowLayout::Single,
                        ..Default::default()
                    },
                ],
                ..WidgetConfig::default()
            },
            key_mappings: vec![KeyMapping {
                id: "stable-id".into(),
                source_key: crate::KeyCode::KeyA,
                target_key: crate::KeyCode::KeyB,
                enabled: false,
            }],
            ..AppConfig::default()
        };

        save(&path, &config).expect("save config");
        let loaded = load(&path);
        assert_eq!(loaded.key_mappings[0].id, "stable-id");
        assert!(!loaded.key_mappings[0].enabled);
        assert_eq!(loaded.widget_config.refresh_interval_secs, 3);
        assert_eq!(loaded.widget_config.layout.metric_gap, 17);
        assert_eq!(loaded.widget_config.layout.tray_gap, 24);
        assert_eq!(
            loaded.widget_config.metrics[0].pair_with,
            Some(crate::WidgetMetricKind::Memory)
        );
        assert_eq!(
            loaded.widget_config.metrics[1].pair_with,
            Some(crate::WidgetMetricKind::Cpu)
        );
        assert_eq!(
            loaded.widget_config.metrics[0].usage_scheme,
            crate::UsageScheme::Number
        );
        assert_eq!(
            loaded.widget_config.metrics[0].icon_style,
            crate::widget::WidgetIconStyle::Filled
        );
        assert_eq!(loaded.applied_scancode_map.as_deref(), Some("AQIDBA=="));
        let _ = fs::remove_file(storage::test_backup_path(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn falls_back_to_last_valid_backup_when_primary_is_corrupt() {
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-config-fallback-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos()
        ));
        let mut first = AppConfig::default();
        first.screenshot_config.filename_prefix = "backup-value".into();
        save(&path, &first).expect("initial config");
        let mut second = first.clone();
        second.screenshot_config.filename_prefix = "current-value".into();
        save(&path, &second).expect("replacement config");
        fs::write(&path, "{not-json").expect("corrupt primary");

        let loaded = load(&path);
        assert_eq!(loaded.screenshot_config.filename_prefix, "backup-value");

        let _ = fs::remove_file(storage::test_backup_path(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn saving_after_backup_recovery_does_not_replace_backup_with_corrupt_bytes() {
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-config-preserve-backup-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos()
        ));
        let mut backup = AppConfig::default();
        backup.screenshot_config.filename_prefix = "last-good".into();
        save(&path, &backup).expect("initial config");
        let mut current = backup.clone();
        current.screenshot_config.filename_prefix = "current".into();
        save(&path, &current).expect("create backup");
        fs::write(&path, "{corrupt").expect("corrupt primary");

        let mut replacement = backup.clone();
        replacement.screenshot_config.filename_prefix = "replacement".into();
        save(&path, &replacement).expect("replace corrupt primary");

        assert_eq!(
            storage::test_read_config(&storage::test_backup_path(&path))
                .unwrap()
                .screenshot_config
                .filename_prefix,
            "last-good"
        );
        assert_eq!(load(&path).screenshot_config.filename_prefix, "replacement");
        let _ = fs::remove_file(storage::test_backup_path(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn screenshot_defaults_are_normalized_for_safe_file_names() {
        let mut config = AppConfig {
            screenshot_config: ScreenshotConfig {
                filename_prefix: " <Dock:Mapper?> ".into(),
                save_directory: Some("   ".into()),
                ..ScreenshotConfig::default()
            },
            ..AppConfig::default()
        };
        normalize_loaded_config(&mut config);
        assert_eq!(config.screenshot_config.filename_prefix, "DockMapper");
        assert_eq!(config.screenshot_config.save_directory, None);
    }

    #[test]
    fn screenshot_size_unit_defaults_to_px_for_existing_config() {
        let mut config: ScreenshotConfig = serde_json::from_str(
            r##"{"shortcut":"Control+1","color_copy_format":"hex","annotation_color":"#1971c2"}"##,
        )
        .expect("old screenshot config remains readable");
        assert_eq!(config.capture_size_unit, CaptureSizeUnit::Px);
        assert!(!config.annotation_styles_initialized);
        normalize_screenshot_config(&mut config);
        assert!(config.annotation_styles_initialized);
        assert_eq!(config.annotation_styles.shape.stroke_color, "#1971c2");
        assert_eq!(config.annotation_styles.arrow.stroke_color, "#1971c2");
    }

    #[test]
    fn screenshot_annotation_color_is_normalized_and_invalid_values_fall_back() {
        let mut valid = ScreenshotConfig {
            annotation_color: " #A1B2C3 ".into(),
            ..ScreenshotConfig::default()
        };
        normalize_screenshot_config(&mut valid);
        assert_eq!(valid.annotation_color, "#a1b2c3");

        valid.annotation_color = "linear-gradient(red, blue)".into();
        normalize_screenshot_config(&mut valid);
        assert_eq!(valid.annotation_color, "#e03131");
    }

    #[test]
    fn screenshot_annotation_outline_uses_fixed_one_pixel_width() {
        let mut config = ScreenshotConfig {
            annotation_outline: AnnotationOutlineConfig {
                enabled: false,
                color: " #AABBCC ".into(),
                width: 20.0,
            },
            ..ScreenshotConfig::default()
        };
        normalize_screenshot_config(&mut config);
        assert_eq!(config.annotation_outline.color, "#aabbcc");
        assert_eq!(config.annotation_outline.width, 1.0);
        assert!(!config.annotation_outline.enabled);
    }

    #[test]
    fn screenshot_size_unit_round_trips_through_config_json() {
        let config = ScreenshotConfig {
            capture_size_unit: CaptureSizeUnit::Dip,
            ..ScreenshotConfig::default()
        };
        let restored: ScreenshotConfig = serde_json::from_str(
            &serde_json::to_string(&config).expect("serialize screenshot config"),
        )
        .expect("deserialize screenshot config");
        assert_eq!(restored.capture_size_unit, CaptureSizeUnit::Dip);
    }

    #[test]
    fn old_screenshot_config_migrates_shared_colour_into_tool_styles() {
        let mut config: ScreenshotConfig =
            serde_json::from_str(r##"{"annotation_color":"#1971c2"}"##)
                .expect("old screenshot config remains readable");
        normalize_screenshot_config(&mut config);
        assert_eq!(config.annotation_styles.shape.stroke_color, "#1971c2");
        assert_eq!(config.annotation_styles.arrow.stroke_color, "#1971c2");
        assert_eq!(config.annotation_styles.text.stroke_color, "#1971c2");
    }

    #[test]
    fn old_mosaic_settings_keep_block_size_and_default_to_pixelate() {
        let mut config: ScreenshotConfig =
            serde_json::from_str(r#"{"annotation_styles":{"mosaic":{"block_size":24}}}"#)
                .expect("old mosaic preset remains readable");
        normalize_screenshot_config(&mut config);
        assert_eq!(config.annotation_styles.mosaic.block_size, 24);
        assert_eq!(
            config.annotation_styles.mosaic.mosaic_effect,
            MosaicEffect::Pixelate
        );
        assert_eq!(config.annotation_styles.mosaic.blur_radius, 12);
    }

    #[test]
    fn random_pixelate_survives_normalization_and_roundtrip_and_can_return_to_classic() {
        let mut config: ScreenshotConfig = serde_json::from_str(
            r#"{"annotation_styles":{"mosaic":{"mosaic_effect":"random_pixelate","block_size":24}}}"#,
        ).unwrap();
        normalize_screenshot_config(&mut config);
        let mut reopened: ScreenshotConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(
            reopened.annotation_styles.mosaic.mosaic_effect,
            MosaicEffect::RandomPixelate
        );
        reopened.annotation_styles.mosaic.mosaic_effect = MosaicEffect::Pixelate;
        normalize_screenshot_config(&mut reopened);
        assert_eq!(
            reopened.annotation_styles.mosaic.mosaic_effect,
            MosaicEffect::Pixelate
        );
        assert_eq!(reopened.annotation_styles.mosaic.block_size, 24);
    }

    #[test]
    fn invalid_mosaic_effect_and_strength_fall_back_to_supported_values() {
        let mut config: ScreenshotConfig = serde_json::from_str(
            r#"{"annotation_styles":{"mosaic":{"mosaic_effect":"unknown","blur_radius":999}}}"#,
        )
        .expect("unknown effects are handled by normalization");
        normalize_screenshot_config(&mut config);
        assert_eq!(
            config.annotation_styles.mosaic.mosaic_effect,
            MosaicEffect::Pixelate
        );
        assert_eq!(config.annotation_styles.mosaic.blur_radius, 32);
        config.annotation_styles.mosaic.blur_radius = 0;
        normalize_screenshot_config(&mut config);
        assert_eq!(config.annotation_styles.mosaic.blur_radius, 2);
    }

    #[test]
    fn changing_mosaic_effect_keeps_both_strengths_after_saving_and_reopening() {
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-mosaic-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos(),
        ));
        let mut config = AppConfig::default();
        config.screenshot_config.annotation_styles.mosaic.block_size = 24;
        config
            .screenshot_config
            .annotation_styles
            .mosaic
            .blur_radius = 16;
        config
            .screenshot_config
            .annotation_styles
            .mosaic
            .mosaic_effect = MosaicEffect::Blur;
        save(&path, &config).expect("save blur preset");
        let mut loaded = load(&path);
        assert_eq!(
            loaded
                .screenshot_config
                .annotation_styles
                .mosaic
                .mosaic_effect,
            MosaicEffect::Blur
        );
        loaded
            .screenshot_config
            .annotation_styles
            .mosaic
            .mosaic_effect = MosaicEffect::Pixelate;
        save(&path, &loaded).expect("replace blur with pixelate");
        let restored = load(&path);
        let mosaic = &restored.screenshot_config.annotation_styles.mosaic;
        assert_eq!(mosaic.mosaic_effect, MosaicEffect::Pixelate);
        assert_eq!(mosaic.block_size, 24);
        assert_eq!(mosaic.blur_radius, 16);
        let _ = fs::remove_file(storage::test_backup_path(&path));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn screenshot_annotation_styles_normalize_invalid_values_and_ranges() {
        let mut config: ScreenshotConfig = serde_json::from_str(
            r##"{
              "annotation_styles": {
                "shape": {
                  "stroke_color": "bad",
                  "stroke_width": 999,
                  "stroke_style": "wave",
                  "fill_style": "spray",
                  "roughness": 9,
                  "opacity": -2,
                  "arrow_type": "spiral",
                  "start_arrowhead": "hook",
                  "end_arrowhead": "hook",
                  "block_size": 1000,
                  "font_size": 2,
                  "marker_size": 200
                }
              }
            }"##,
        )
        .expect("unknown style enums fall back during normalization");
        normalize_screenshot_config(&mut config);
        let shape = &config.annotation_styles.shape;
        assert_eq!(shape.stroke_color, "#e03131");
        assert_eq!(shape.stroke_width, 32.0);
        assert_eq!(shape.stroke_style, AnnotationStrokeStyle::Solid);
        assert_eq!(shape.fill_style, AnnotationFillStyle::None);
        assert_eq!(shape.roughness, 2);
        assert_eq!(shape.opacity, 0.05);
        assert_eq!(shape.arrow_type, AnnotationArrowType::Sharp);
        assert_eq!(shape.start_arrowhead, AnnotationArrowhead::None);
        assert_eq!(shape.end_arrowhead, AnnotationArrowhead::Arrow);
        assert_eq!(shape.block_size, 64);
        assert_eq!(shape.font_size, 8);
        assert_eq!(shape.marker_size, 64);
    }

    #[test]
    fn excalidraw_fill_and_arrowhead_values_round_trip() {
        let mut style = AnnotationToolStyleConfig {
            fill_style: AnnotationFillStyle::Zigzag,
            start_arrowhead: AnnotationArrowhead::CircleOutline,
            end_arrowhead: AnnotationArrowhead::CrowfootOneOrMany,
            ..AnnotationToolStyleConfig::default()
        };
        normalize_annotation_tool_style(&mut style);
        let restored: AnnotationToolStyleConfig = serde_json::from_str(
            &serde_json::to_string(&style).expect("serialize Excalidraw style"),
        )
        .expect("deserialize Excalidraw style");
        assert_eq!(restored.fill_style, AnnotationFillStyle::Zigzag);
        assert_eq!(restored.start_arrowhead, AnnotationArrowhead::CircleOutline);
        assert_eq!(
            restored.end_arrowhead,
            AnnotationArrowhead::CrowfootOneOrMany
        );
    }

    #[test]
    fn key_visualizer_defaults_opacity_and_drops_legacy_window_controls() {
        let config: KeyVisualizerConfig = serde_json::from_str(
            r#"{"enabled":true,"mouse_passthrough":false,"position":{"x":120,"y":240}}"#,
        )
        .expect("legacy key visualizer config remains readable");
        assert_eq!(config.text_opacity, 100);
        let serialized = serde_json::to_value(config).expect("serialize key visualizer config");
        assert!(serialized.get("mouse_passthrough").is_none());
        assert!(serialized.get("position").is_none());
    }

    #[test]
    fn legacy_presentation_effects_migrate_into_the_single_visualizer_config() {
        let mut config: AppConfig = serde_json::from_str(
            r#"{
                "key_visualizer_config": { "enabled": true, "highlight": true },
                "presentation_config": {
                    "clicks": false,
                    "highlight": false,
                    "lock_keys": true,
                    "toggle_shortcut": "Ctrl+Alt+P"
                }
            }"#,
        )
        .expect("legacy presentation settings remain readable");
        normalize_loaded_config(&mut config);
        assert!(config.key_visualizer_config.enabled);
        assert!(!config.key_visualizer_config.clicks);
        assert!(!config.key_visualizer_config.highlight);
        assert!(config.key_visualizer_config.lock_keys);
        let serialized = serde_json::to_value(config).expect("serialize migrated config");
        assert!(serialized.get("presentation_config").is_none());
    }

    #[test]
    fn key_visualizer_opacity_is_normalized_to_supported_range() {
        let mut low = KeyVisualizerConfig {
            text_opacity: 1,
            ..KeyVisualizerConfig::default()
        };
        normalize_key_visualizer_config(&mut low);
        assert_eq!(low.text_opacity, 20);
        let mut high = KeyVisualizerConfig {
            text_opacity: 255,
            ..KeyVisualizerConfig::default()
        };
        normalize_key_visualizer_config(&mut high);
        assert_eq!(high.text_opacity, 100);
    }

    #[test]
    fn mutation_load_refuses_missing_or_corrupt_configuration() {
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-config-mutation-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos()
        ));
        assert!(load_for_mutation(&path).is_err());
        fs::write(&path, "{corrupt").expect("write corrupt config");
        assert!(load_for_mutation(&path).is_err());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn palette_normalization_uppercases_deduplicates_and_limits() {
        let mut palette = ColorPaletteConfig {
            recent: vec!["#aabbcc".into(), "AABBCC".into(), "invalid".into()],
            favorites: (0..20).map(|index| format!("#{index:06x}")).collect(),
        };
        normalize_palette(&mut palette);
        assert_eq!(palette.recent, vec!["#AABBCC"]);
        assert_eq!(palette.favorites.len(), 20);
    }

    #[test]
    fn recording_palette_colors_moves_duplicates_to_the_front_and_caps_recent() {
        let mut palette = ColorPaletteConfig::default();
        for index in 0..22 {
            record_palette_color(&mut palette, &format!("#{index:06x}"))
                .expect("record valid color");
        }
        record_palette_color(&mut palette, "#000005").expect("record duplicate");

        assert_eq!(palette.recent.len(), 5);
        assert_eq!(palette.recent[0], "#000005");
        assert_eq!(
            palette
                .recent
                .iter()
                .filter(|color| *color == "#000005")
                .count(),
            1
        );
        assert!(!palette.recent.contains(&"#000000".to_string()));
    }

    #[test]
    fn favorites_survive_recent_history_clear_and_can_be_removed() {
        let mut palette = ColorPaletteConfig::default();
        record_palette_color(&mut palette, "#aabbcc").expect("record color");
        set_palette_favorite(&mut palette, "#aabbcc", true).expect("favorite color");
        clear_recent_palette(&mut palette);

        assert!(palette.recent.is_empty());
        assert_eq!(palette.favorites, vec!["#AABBCC"]);

        set_palette_favorite(&mut palette, "#AABBCC", false).expect("remove favorite");
        assert!(palette.favorites.is_empty());
    }

    #[test]
    fn more_than_one_hundred_favorites_survive_save_reload_and_repeat_favorite_keeps_order() {
        let mut config = AppConfig::default();
        for index in 0..128 {
            set_palette_favorite(&mut config.color_palette, &format!("#{index:06x}"), true)
                .unwrap();
        }
        let before = config.color_palette.favorites.clone();
        set_palette_favorite(&mut config.color_palette, "#000001", true).unwrap();
        assert_eq!(config.color_palette.favorites, before);
        let path = std::env::temp_dir().join(format!(
            "dock-mapper-palette-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save(&path, &config).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.color_palette.favorites, before);
        let _ = fs::remove_file(storage::test_backup_path(&path));
        let _ = fs::remove_file(path);
    }
}
