//! 截图美化（圆角/阴影/边框）、行为偏好、选区历史与自定义/延时截图预设模型。

use serde::{Deserialize, Serialize};

/// 截图选区阴影/边框模式（S05）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBorderMode {
    #[default]
    None,
    Shadow,
    Border,
}

impl CaptureBorderMode {
    pub const ALL: &'static [Self] = &[Self::None, Self::Shadow, Self::Border];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无效果",
            Self::Shadow => "阴影",
            Self::Border => "边框",
        }
    }
}

/// 截图圆角、阴影与边框配置（支持「每次截图都设置」持久化，S05）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureBeautifyConfig {
    /// 勾选后每次进入截图自动应用本套圆角/阴影/边框参数。
    pub remember_for_next: bool,
    pub rounded_enabled: bool,
    /// 圆角半径（逻辑像素 0..=48，默认 12）。
    pub corner_radius: u32,
    pub effect_mode: CaptureBorderMode,
    /// 强度（0..=100；阴影控制模糊半径/透明，边框控制宽度 1..=16px）。
    pub strength: u8,
    pub color: String,
}

impl Default for CaptureBeautifyConfig {
    fn default() -> Self {
        Self {
            remember_for_next: false,
            rounded_enabled: false,
            corner_radius: 12,
            effect_mode: CaptureBorderMode::None,
            strength: 45,
            color: "#000000".into(),
        }
    }
}

impl CaptureBeautifyConfig {
    pub fn normalize(&mut self) {
        self.corner_radius = self.corner_radius.min(48);
        self.strength = self.strength.min(100);
        if !self.color.trim().starts_with('#') {
            self.color = match self.effect_mode {
                CaptureBorderMode::Border => "#3B82F6".into(),
                _ => "#000000".into(),
            };
        }
    }

    pub fn is_active(&self) -> bool {
        (self.rounded_enabled && self.corner_radius > 0)
            || (self.effect_mode != CaptureBorderMode::None && self.strength > 0)
    }

    pub fn effective_corner_radius(&self) -> u32 {
        if self.rounded_enabled {
            self.corner_radius.min(48)
        } else {
            0
        }
    }
}

/// UI 自动定位检测模式（S02）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiDetectMode {
    #[default]
    Element,
    WindowOnly,
    Disabled,
}

impl UiDetectMode {
    pub const ALL: &'static [Self] = &[Self::Element, Self::WindowOnly, Self::Disabled];

    pub fn label(self) -> &'static str {
        match self {
            Self::Element => "检测界面元素",
            Self::WindowOnly => "仅检测窗口",
            Self::Disabled => "关闭自动检测",
        }
    }

    /// 截图预选态按 Tab 在「仅窗口」与「检测元素」间切换。
    pub fn toggle_tab(self) -> Self {
        match self {
            Self::WindowOnly => Self::Element,
            Self::Element | Self::Disabled => Self::WindowOnly,
        }
    }
}

/// 辅助定位线显示模式（S06）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GuidesMode {
    #[default]
    OnAlt,
    Always,
    Never,
}

impl GuidesMode {
    pub const ALL: &'static [Self] = &[Self::OnAlt, Self::Always, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::OnAlt => "按住 Alt 显示",
            Self::Always => "始终显示",
            Self::Never => "不显示",
        }
    }
}

/// 截图时的鼠标左键双击 / 中键单击动作（S08）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMouseAction {
    None,
    #[default]
    Copy,
    OcrCopy,
    QuickSave,
    Pin,
    Close,
}

impl CaptureMouseAction {
    pub const ALL: &'static [Self] = &[
        Self::Copy,
        Self::Pin,
        Self::QuickSave,
        Self::OcrCopy,
        Self::Close,
        Self::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无动作",
            Self::Copy => "复制到剪贴板",
            Self::OcrCopy => "识别文字并复制",
            Self::QuickSave => "快速保存",
            Self::Pin => "贴图",
            Self::Close => "关闭截图",
        }
    }
}

/// 默认标注样式（颜色 / 线宽 / 字号 / 马赛克 / 橡皮擦 / 步骤 / 聚光灯）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureAnnotationDefaults {
    pub color: String,
    pub stroke_width: u8,
    pub text_font_size: u8,
    pub mosaic_blur: bool,
    pub mosaic_block_size: u8,
    pub eraser_radius: u8,
    pub step_start: u32,
    pub spotlight_ellipse: bool,
    pub spotlight_opacity: u8,
    pub spotlight_stroke_enabled: bool,
}

impl Default for CaptureAnnotationDefaults {
    fn default() -> Self {
        Self {
            color: "#EF4444".into(),
            stroke_width: 3,
            text_font_size: 20,
            mosaic_blur: false,
            mosaic_block_size: 14,
            eraser_radius: 16,
            step_start: 1,
            spotlight_ellipse: false,
            spotlight_opacity: 70,
            spotlight_stroke_enabled: false,
        }
    }
}

impl CaptureAnnotationDefaults {
    pub fn normalize(&mut self) {
        if !self.color.trim().starts_with('#') {
            self.color = "#EF4444".into();
        }
        self.stroke_width = self.stroke_width.clamp(1, 24);
        self.text_font_size = self.text_font_size.clamp(8, 96);
        self.mosaic_block_size = self.mosaic_block_size.clamp(4, 48);
        self.eraser_radius = self.eraser_radius.clamp(6, 48);
        self.step_start = self.step_start.clamp(1, 99);
        self.spotlight_opacity = self.spotlight_opacity.clamp(10, 100);
    }
}

/// 长截图默认参数（方向 / 自动滚动间隔 / 自动去重头尾）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LongCaptureDefaults {
    /// `false` = 纵向拼接，`true` = 横向拼接。
    pub horizontal: bool,
    /// 自动滚动间隔（毫秒 60..=300，默认 120ms）。
    pub scroll_interval_ms: u32,
    /// 是否自动裁剪重复的固定顶栏/底栏。
    pub auto_trim: bool,
}

impl Default for LongCaptureDefaults {
    fn default() -> Self {
        Self {
            horizontal: false,
            scroll_interval_ms: 120,
            auto_trim: true,
        }
    }
}

impl LongCaptureDefaults {
    pub fn normalize(&mut self) {
        self.scroll_interval_ms = self.scroll_interval_ms.clamp(60, 300);
    }
}

/// 截图主工具栏可选按钮显隐配置（日常不用的工具可隐藏以保持简洁）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureToolbarVisibility {
    pub spotlight: bool,
    pub watermark: bool,
    pub qr: bool,
    pub long_capture: bool,
    pub record: bool,
    pub studio: bool,
}

impl Default for CaptureToolbarVisibility {
    fn default() -> Self {
        Self {
            spotlight: true,
            watermark: true,
            qr: true,
            long_capture: true,
            record: true,
            studio: true,
        }
    }
}

fn default_true() -> bool {
    true
}

/// 截图交互、辅助线、联动操作与历史保留配置（S02 / S04 / S06 / S07 / S08）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureBehaviorConfig {
    pub ui_detect_mode: UiDetectMode,
    /// 元素识别边距（像素 -32..=32，正值外扩、负值内缩）。
    pub element_detect_margin: i32,
    pub show_cursor_default: bool,
    pub show_guides_mode: GuidesMode,
    #[serde(default)]
    pub show_rule_of_thirds: bool,
    /// 截图尺寸信息栏与编辑框默认使用逻辑单位 `dp`（`false` 为物理 `px`，要求 #15）。
    #[serde(default)]
    pub default_unit_dp: bool,
    /// 截图开始时是否隐藏软件主窗口（默认开启）。
    #[serde(default = "default_true")]
    pub hide_main_window_on_capture: bool,
    pub pin_also_copies: bool,
    pub copy_auto_pastes: bool,
    pub auto_save_on_copy: bool,
    pub double_click_action: CaptureMouseAction,
    pub middle_click_action: CaptureMouseAction,
    pub show_shortcut_hints: bool,
    pub crop_history_limit: usize,
    #[serde(default)]
    pub annotation_defaults: CaptureAnnotationDefaults,
    #[serde(default)]
    pub toolbar_visibility: CaptureToolbarVisibility,
    #[serde(default)]
    pub long_capture: LongCaptureDefaults,
}

impl Default for CaptureBehaviorConfig {
    fn default() -> Self {
        Self {
            ui_detect_mode: UiDetectMode::Element,
            element_detect_margin: 0,
            show_cursor_default: false,
            show_guides_mode: GuidesMode::OnAlt,
            show_rule_of_thirds: false,
            default_unit_dp: false,
            hide_main_window_on_capture: true,
            pin_also_copies: false,
            copy_auto_pastes: false,
            auto_save_on_copy: false,
            double_click_action: CaptureMouseAction::Copy,
            middle_click_action: CaptureMouseAction::Pin,
            show_shortcut_hints: true,
            crop_history_limit: 100,
            annotation_defaults: CaptureAnnotationDefaults::default(),
            toolbar_visibility: CaptureToolbarVisibility::default(),
            long_capture: LongCaptureDefaults::default(),
        }
    }
}

impl CaptureBehaviorConfig {
    pub fn normalize(&mut self) {
        self.element_detect_margin = self.element_detect_margin.clamp(-32, 32);
        self.crop_history_limit = self.crop_history_limit.min(500);
        self.annotation_defaults.normalize();
        self.long_capture.normalize();
    }
}

/// 单条历史截图选区记录（物理像素，跨 DPI 保持精确，S07）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedCropRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 追加一条选区到历史队列前端（与最近一条相同则去重，按上限截断）。
pub fn push_crop_region_history(
    history: &mut Vec<SavedCropRegion>,
    region: SavedCropRegion,
    limit: usize,
) {
    if limit == 0 || region.width < 8 || region.height < 8 {
        if limit == 0 {
            history.clear();
        }
        return;
    }
    if history.first() == Some(&region) {
        return;
    }
    history.retain(|item| item != &region);
    history.insert(0, region);
    if history.len() > limit {
        history.truncate(limit);
    }
}

/// 自定义/延时截图预设条目（S12）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapturePreset {
    pub id: String,
    pub title: String,
    pub description: String,
    pub use_fixed_size: bool,
    pub width: u32,
    pub height: u32,
    pub lock_aspect: bool,
    pub use_fixed_pos: bool,
    pub x: i32,
    pub y: i32,
    /// 延迟毫秒（0 / 500 / 1000 / 3000 / 5000 / 10000 / 30000 / 60000）。
    pub delay_ms: u32,
    pub builtin: bool,
}

impl Default for CapturePreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            description: String::new(),
            use_fixed_size: true,
            width: 1080,
            height: 1080,
            lock_aspect: false,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: false,
        }
    }
}

impl CapturePreset {
    pub fn normalize(&mut self) {
        self.width = self.width.clamp(16, 16384);
        self.height = self.height.clamp(16, 16384);
        self.delay_ms = self.delay_ms.min(60_000);
    }
}

/// PixPin 风格的 5 组内置常用尺寸预设。
pub fn default_capture_presets() -> Vec<CapturePreset> {
    vec![
        CapturePreset {
            id: "builtin-social-square".into(),
            title: "社交帖子（方形）".into(),
            description: "1:1 通用社媒方图".into(),
            use_fixed_size: true,
            width: 1080,
            height: 1080,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: true,
        },
        CapturePreset {
            id: "builtin-social-portrait".into(),
            title: "社交帖子（竖版）".into(),
            description: "4:5 竖版动态配图".into(),
            use_fixed_size: true,
            width: 1080,
            height: 1350,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: true,
        },
        CapturePreset {
            id: "builtin-story-vertical".into(),
            title: "限时动态/短视频".into(),
            description: "9:16 竖屏封面与短视频".into(),
            use_fixed_size: true,
            width: 1080,
            height: 1920,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: true,
        },
        CapturePreset {
            id: "builtin-social-landscape".into(),
            title: "社交帖子（横版）".into(),
            description: "1.91:1 横版文章与卡片封面".into(),
            use_fixed_size: true,
            width: 1200,
            height: 628,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: true,
        },
        CapturePreset {
            id: "builtin-fhd".into(),
            title: "全高清视频".into(),
            description: "16:9 标准全高清画面".into(),
            use_fixed_size: true,
            width: 1920,
            height: 1080,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
            delay_ms: 0,
            builtin: true,
        },
    ]
}

pub fn normalize_capture_presets(presets: &mut Vec<CapturePreset>) {
    if presets.is_empty() {
        *presets = default_capture_presets();
        return;
    }
    for p in presets.iter_mut() {
        p.normalize();
    }
    presets.retain(|p| !p.title.trim().is_empty() && (p.use_fixed_size || p.use_fixed_pos));
    if presets.is_empty() {
        *presets = default_capture_presets();
    }
}

/// 延时截图可选延迟档位（毫秒 + 显示文案）。
pub const CAPTURE_DELAY_OPTIONS_MS: &[(u32, &str)] = &[
    (0, "无延迟"),
    (500, "0.5 秒"),
    (1_000, "1 秒"),
    (3_000, "3 秒"),
    (5_000, "5 秒"),
    (10_000, "10 秒"),
    (30_000, "30 秒"),
    (60_000, "60 秒"),
];

/// 启动自定义截图时传入 `CaptureShell` 的固定选区与参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CustomCaptureParams {
    pub use_fixed_size: bool,
    pub width: u32,
    pub height: u32,
    pub lock_aspect: bool,
    pub use_fixed_pos: bool,
    pub x: i32,
    pub y: i32,
}

impl CustomCaptureParams {
    /// 将自定义参数换算为在目标屏幕物理区域 `(origin_x, origin_y, screen_w, screen_h)` 内的逻辑选区 `(x, y, w, h)`。
    /// 若设定尺寸超出屏幕范围，按 PixPin 规则等比缩小至完整落入屏幕内。
    pub fn resolve_logical_crop(
        self,
        origin_x: i32,
        origin_y: i32,
        screen_w_px: u32,
        screen_h_px: u32,
        scale_factor: f32,
    ) -> Option<[f32; 4]> {
        if !self.use_fixed_size && !self.use_fixed_pos {
            return None;
        }
        let scale = scale_factor.max(0.5);
        let max_w = screen_w_px.max(16) as f32;
        let max_h = screen_h_px.max(16) as f32;

        let (mut w_px, mut h_px) = if self.use_fixed_size {
            (self.width.max(16) as f32, self.height.max(16) as f32)
        } else {
            ((max_w * 0.4).clamp(160.0, max_w), (max_h * 0.4).clamp(120.0, max_h))
        };

        if w_px > max_w || h_px > max_h {
            let ratio = (max_w / w_px).min(max_h / h_px).clamp(0.05, 1.0);
            w_px = (w_px * ratio).max(16.0);
            h_px = (h_px * ratio).max(16.0);
        }

        let (x_px, y_px) = if self.use_fixed_pos {
            let rel_x = (self.x - origin_x) as f32;
            let rel_y = (self.y - origin_y) as f32;
            (
                rel_x.clamp(0.0, (max_w - w_px).max(0.0)),
                rel_y.clamp(0.0, (max_h - h_px).max(0.0)),
            )
        } else {
            (((max_w - w_px) * 0.5).max(0.0), ((max_h - h_px) * 0.5).max(0.0))
        };

        Some([x_px / scale, y_px / scale, w_px / scale, h_px / scale])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_history_dedupes_and_caps_cleanly() {
        let mut hist = Vec::new();
        let r1 = SavedCropRegion {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        };
        let r2 = SavedCropRegion {
            x: 50,
            y: 60,
            width: 400,
            height: 240,
        };
        let r3 = SavedCropRegion {
            x: 80,
            y: 90,
            width: 500,
            height: 300,
        };
        push_crop_region_history(&mut hist, r1, 2);
        push_crop_region_history(&mut hist, r2, 2);
        push_crop_region_history(&mut hist, r1, 2);
        assert_eq!(hist, vec![r1, r2]);
        push_crop_region_history(&mut hist, r3, 2);
        assert_eq!(hist, vec![r3, r1]);
        push_crop_region_history(&mut hist, r2, 0);
        assert!(hist.is_empty());
    }

    #[test]
    fn custom_params_scales_down_oversized_preset_proportionally() {
        let params = CustomCaptureParams {
            use_fixed_size: true,
            width: 1080,
            height: 1920,
            lock_aspect: true,
            use_fixed_pos: false,
            x: 0,
            y: 0,
        };
        let rect = params
            .resolve_logical_crop(0, 0, 1920, 1080, 1.0)
            .expect("should produce crop");
        assert!((rect[3] - 1080.0).abs() < 0.5);
        assert!((rect[2] / rect[3] - 1080.0 / 1920.0).abs() < 0.01);
    }

    #[test]
    fn ui_detect_mode_tab_toggles_between_window_and_element() {
        assert_eq!(UiDetectMode::Element.toggle_tab(), UiDetectMode::WindowOnly);
        assert_eq!(UiDetectMode::WindowOnly.toggle_tab(), UiDetectMode::Element);
        assert_eq!(UiDetectMode::Disabled.toggle_tab(), UiDetectMode::WindowOnly);
    }
}
