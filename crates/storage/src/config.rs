use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StudioConfig {
    pub recent_documents: Vec<PathBuf>,
    pub autosave: bool,
}
impl Default for StudioConfig {
    fn default() -> Self {
        Self {
            recent_documents: Vec::new(),
            autosave: true,
        }
    }
}
fn default_recorder_exclude_toolbar() -> bool {
    true
}

/// 单种录屏输出格式的专属参数（帧率 / 画质 / 倒计时）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderFormatProfile {
    pub fps: u32,
    pub quality: f32,
    pub countdown_secs: u8,
}

impl Default for RecorderFormatProfile {
    fn default() -> Self {
        Self::default_mp4()
    }
}

impl RecorderFormatProfile {
    pub fn default_mp4() -> Self {
        Self {
            fps: 60,
            quality: 80.0,
            countdown_secs: 0,
        }
    }

    pub fn default_webp() -> Self {
        Self {
            fps: 30,
            quality: 80.0,
            countdown_secs: 0,
        }
    }

    pub fn default_gif() -> Self {
        Self {
            fps: 15,
            quality: 80.0,
            countdown_secs: 0,
        }
    }

    pub fn normalize(&mut self, min_fps: u32, max_fps: u32) {
        self.fps = self.fps.clamp(min_fps, max_fps);
        self.quality = self.quality.clamp(40.0, 100.0);
        self.countdown_secs = match self.countdown_secs {
            3 => 3,
            5 => 5,
            _ => 0,
        };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    pub fps: u32,
    pub format: String,
    pub quality: f32,
    #[serde(default = "RecorderFormatProfile::default_mp4")]
    pub mp4: RecorderFormatProfile,
    #[serde(default = "RecorderFormatProfile::default_webp")]
    pub webp: RecorderFormatProfile,
    #[serde(default = "RecorderFormatProfile::default_gif")]
    pub gif: RecorderFormatProfile,
    pub include_cursor: bool,
    /// 录屏时是否排除悬浮控制胶囊（默认开启，不出现在录制画面中）。
    #[serde(default = "default_recorder_exclude_toolbar")]
    pub exclude_toolbar_from_capture: bool,
    pub shortcut: String,
}
impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            fps: 60,
            format: "mp4".into(),
            quality: 80.0,
            mp4: RecorderFormatProfile::default_mp4(),
            webp: RecorderFormatProfile::default_webp(),
            gif: RecorderFormatProfile::default_gif(),
            include_cursor: true,
            exclude_toolbar_from_capture: true,
            shortcut: String::new(),
        }
    }
}
/// 截图与录屏的无前缀动态文件命名格式（8 种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FileNamingPattern {
    /// `YYYYMMDD_HHMMSS`
    #[default]
    CompactDateTime,
    /// `YYYY-MM-DD_HH-MM-SS`
    HyphenDateTime,
    /// `YYYYMMDD_HHMMSS_SSS`
    DateTimeMillis,
    /// 13 位 Unix 毫秒时间戳
    UnixMillis,
    /// 10 位 Unix 秒级时间戳
    UnixSeconds,
    /// 8 位小写字母数字随机串
    ShortRandom8,
    /// 标准 UUID v4 小写连字符格式
    UuidV4,
    /// `YYYYMMDD_HHMMSS_xxxx`
    DateTimeShortRandom,
}

impl FileNamingPattern {
    pub const ALL: &'static [Self] = &[
        Self::CompactDateTime,
        Self::HyphenDateTime,
        Self::DateTimeMillis,
        Self::UnixMillis,
        Self::UnixSeconds,
        Self::ShortRandom8,
        Self::UuidV4,
        Self::DateTimeShortRandom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CompactDateTime => "标准时间（紧凑）",
            Self::HyphenDateTime => "标准时间（横杠分隔）",
            Self::DateTimeMillis => "时间 + 毫秒",
            Self::UnixMillis => "毫秒时间戳",
            Self::UnixSeconds => "秒级时间戳",
            Self::ShortRandom8 => "短随机值（8 位）",
            Self::UuidV4 => "UUID 随机值",
            Self::DateTimeShortRandom => "时间 + 短随机",
        }
    }

    pub fn example(self, ext: &str) -> String {
        let ext = ext.trim_start_matches('.');
        let stem = match self {
            Self::CompactDateTime => "20261214_082900",
            Self::HyphenDateTime => "2026-12-14_08-29-00",
            Self::DateTimeMillis => "20261214_082900_123",
            Self::UnixMillis => "1797265740123",
            Self::UnixSeconds => "1797265740",
            Self::ShortRandom8 => "a8f3k92x",
            Self::UuidV4 => "550e8400-e29b-41d4-a716-446655440000",
            Self::DateTimeShortRandom => "20261214_082900_a8f3",
        };
        format!("{stem}.{ext}")
    }
}

/// 默认输出目录：Windows 标准「图片\DockMapper」，若无 USERPROFILE 则安全回退临时目录。
pub fn default_save_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Pictures").join("DockMapper");
        }
    }
    std::env::temp_dir().join("DockMapper")
}

fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

fn format_utc_plus8_components(unix_secs: u64) -> (i32, u32, u32, u32, u32, u32) {
    // Windows 个人环境默认使用东八区（UTC+8）避免引入额外时区 crate。
    let local_secs = unix_secs as i64 + 8 * 3600;
    let days = local_secs.div_euclid(86_400);
    let secs_of_day = local_secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    (year, month, day, hour, minute, second)
}

fn next_random_u128() -> u128 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let now_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u128(now_nanos);
    h1.write_u64(seq);
    let hi = h1.finish();
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(hi.rotate_left(17));
    h2.write_u64(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let lo = h2.finish();
    ((hi as u128) << 64) | (lo as u128)
}

fn random_alnum_lower(len: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut entropy = next_random_u128();
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        if entropy < 36 {
            entropy = next_random_u128();
        }
        let idx = (entropy % 36) as usize;
        entropy /= 36;
        out.push(ALPHABET[idx] as char);
    }
    out
}

fn random_uuid_v4() -> String {
    let mut bytes = next_random_u128().to_be_bytes();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

/// 生成不含任何固定前缀的动态文件名（不含目录，含扩展名）。
pub fn generate_filename(pattern: FileNamingPattern, ext: &str) -> String {
    let clean_ext = ext.trim().trim_start_matches('.');
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let millis = now.as_millis();
    let subsec_ms = now.subsec_millis();
    let (y, mo, d, h, mi, s) = format_utc_plus8_components(secs);
    let stem = match pattern {
        FileNamingPattern::CompactDateTime => format!("{y:04}{mo:02}{d:02}_{h:02}{mi:02}{s:02}"),
        FileNamingPattern::HyphenDateTime => {
            format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
        }
        FileNamingPattern::DateTimeMillis => {
            format!("{y:04}{mo:02}{d:02}_{h:02}{mi:02}{s:02}_{subsec_ms:03}")
        }
        FileNamingPattern::UnixMillis => format!("{millis}"),
        FileNamingPattern::UnixSeconds => format!("{secs}"),
        FileNamingPattern::ShortRandom8 => random_alnum_lower(8),
        FileNamingPattern::UuidV4 => random_uuid_v4(),
        FileNamingPattern::DateTimeShortRandom => {
            format!(
                "{y:04}{mo:02}{d:02}_{h:02}{mi:02}{s:02}_{}",
                random_alnum_lower(4)
            )
        }
    };
    if clean_ext.is_empty() {
        stem
    } else {
        format!("{stem}.{clean_ext}")
    }
}

/// 在目标目录下解析不重名的输出路径：若已存在同名文件，自动在扩展名前追加 `_1`、`_2` 序号。
pub fn unique_output_path_for_name(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path_ref = Path::new(filename);
    let stem = path_ref
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    let ext = path_ref.extension().and_then(|e| e.to_str());
    for idx in 1u32..=9999 {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{idx}.{e}"),
            _ => format!("{stem}_{idx}"),
        };
        let next = dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}_{}", random_alnum_lower(6)))
}

/// 确保目标目录存在并按当前命名规则返回不重名的完整输出文件路径。
pub fn ensure_unique_output_path(
    dir: &Path,
    pattern: FileNamingPattern,
    ext: &str,
) -> Result<PathBuf, String> {
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建输出目录失败：{e}"))?;
    }
    let filename = generate_filename(pattern, ext);
    Ok(unique_output_path_for_name(dir, &filename))
}

/// 水印显示位置（平铺或 7 种固定位置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkPosition {
    #[default]
    Tile,
    TopLeft,
    TopCenter,
    TopRight,
    Center,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl WatermarkPosition {
    pub const ALL: &'static [Self] = &[
        Self::Tile,
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::Center,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tile => "平铺",
            Self::TopLeft => "左上角",
            Self::TopCenter => "顶部居中",
            Self::TopRight => "右上角",
            Self::Center => "居中",
            Self::BottomLeft => "左下角",
            Self::BottomCenter => "底部居中",
            Self::BottomRight => "右下角",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tile => "tile",
            Self::TopLeft => "top_left",
            Self::TopCenter => "top_center",
            Self::TopRight => "top_right",
            Self::Center => "center",
            Self::BottomLeft => "bottom_left",
            Self::BottomCenter => "bottom_center",
            Self::BottomRight => "bottom_right",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top_left" | "topleft" => Self::TopLeft,
            "top_center" | "topcenter" => Self::TopCenter,
            "top_right" | "topright" => Self::TopRight,
            "center" => Self::Center,
            "bottom_left" | "bottomleft" => Self::BottomLeft,
            "bottom_center" | "bottomcenter" => Self::BottomCenter,
            "bottom_right" | "bottomright" => Self::BottomRight,
            _ => Self::Tile,
        }
    }
}

/// 截图水印持久化配置（记住上次输入内容、样式以及是否自动添加）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatermarkConfig {
    pub auto_apply: bool,
    pub text: String,
    pub position: WatermarkPosition,
    /// 不透明度 10..=100，默认 30。
    pub opacity: u8,
    /// 字号 8..=80，默认 18。
    pub font_size: u8,
    /// 平铺间距 0..=100，默认 20。
    pub spacing: u8,
    pub color: String,
    pub stroke_enabled: bool,
    pub font_family: String,
}

impl Default for WatermarkConfig {
    fn default() -> Self {
        Self {
            auto_apply: false,
            text: "$yyyy-MM-dd HH:mm$".into(),
            position: WatermarkPosition::Tile,
            opacity: 35,
            font_size: 20,
            spacing: 45,
            color: "#64748B".into(),
            stroke_enabled: true,
            font_family: "Microsoft YaHei UI".into(),
        }
    }
}

impl WatermarkConfig {
    pub fn normalize(&mut self) {
        self.opacity = self.opacity.clamp(10, 100);
        self.font_size = self.font_size.clamp(8, 80);
        self.spacing = self.spacing.clamp(0, 100);
        if !self.color.trim().starts_with('#') {
            self.color = "#FFFFFF".into();
        }
        if self.font_family.trim().is_empty() {
            self.font_family = "Microsoft YaHei UI".into();
        }
    }
}

/// 将水印文本中的日期时间占位符按给定 Unix 秒（东八区 UTC+8）展开为实际时间。
pub fn expand_watermark_time_tokens_at(raw: &str, unix_secs: u64) -> String {
    let (y, mo, d, h, mi, s) = format_utc_plus8_components(unix_secs);
    let date = format!("{y:04}-{mo:02}-{d:02}");
    let slash_date = format!("{y:04}/{mo:02}/{d:02}");
    let time_hms = format!("{h:02}:{mi:02}:{s:02}");
    let time_hm = format!("{h:02}:{mi:02}");
    let iso24 = format!("{date} {time_hms}");
    let compact_md = format!("{mo:02}-{d:02} {time_hm}");
    raw.replace("$yyyy-MM-dd HH:mm:ss$", &iso24)
        .replace("$yyyy-MM-dd$", &date)
        .replace("$yyyy/MM/dd$", &slash_date)
        .replace("$HH:mm:ss$", &time_hms)
        .replace("$HH:mm$", &time_hm)
        .replace("$MM-dd HH:mm$", &compact_md)
}

/// 将水印文本中的日期时间占位符按当前本地时间展开。
pub fn expand_watermark_time_tokens(raw: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    expand_watermark_time_tokens_at(raw, secs)
}

/// 贴图外部悬浮工具条默认弹出方位（默认在贴图外侧下方，空间不足时自动翻转）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinToolbarPosition {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl PinToolbarPosition {
    pub const ALL: &'static [Self] = &[Self::Bottom, Self::Top, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bottom => "下方",
            Self::Top => "上方",
            Self::Left => "左侧",
            Self::Right => "右侧",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Bottom => 0,
            Self::Top => 1,
            Self::Left => 2,
            Self::Right => 3,
        }
    }
}

/// 贴图系统偏好配置（P01–P06：快捷键、锁定细项、原图分离、分组工作空间、阴影与默认外观）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PinPreferences {
    pub restore_pin_shortcut: String,
    pub switch_group_shortcut: String,
    pub passthrough_shortcut: String,
    pub default_copy_original: bool,
    pub default_save_original: bool,
    pub window_shadow: bool,
    /// 新贴图默认不透明度（30..=100，默认 100%）。
    pub default_opacity: u8,
    /// 新贴图默认置顶（默认 true）。
    pub default_always_on_top: bool,
    /// 贴图外部工具条默认方位（默认下方，空间不足自动翻转）。
    pub toolbar_position: PinToolbarPosition,
    pub wheel_viewport_zoom_content_only: bool,
    pub lock_blocks_drag: bool,
    pub lock_blocks_close: bool,
    pub default_group_name: String,
    pub default_group_color: String,
    pub active_group_id: String,
}

impl Default for PinPreferences {
    fn default() -> Self {
        Self {
            restore_pin_shortcut: "Control+4".into(),
            switch_group_shortcut: "Control+5".into(),
            passthrough_shortcut: String::new(),
            default_copy_original: false,
            default_save_original: false,
            window_shadow: true,
            default_opacity: 100,
            default_always_on_top: true,
            toolbar_position: PinToolbarPosition::Bottom,
            wheel_viewport_zoom_content_only: false,
            lock_blocks_drag: true,
            lock_blocks_close: true,
            default_group_name: "默认分组".into(),
            default_group_color: "#1677ff".into(),
            active_group_id: crate::pin_groups::DEFAULT_PIN_GROUP_ID.into(),
        }
    }
}

impl PinPreferences {
    pub fn normalize(&mut self) {
        self.default_opacity = self.default_opacity.clamp(30, 100);
        if self.default_group_name.trim().is_empty() {
            self.default_group_name = "默认分组".into();
        }
        if !self.default_group_color.trim().starts_with('#') {
            self.default_group_color = "#1677ff".into();
        }
        if self.active_group_id.trim().is_empty() {
            self.active_group_id = crate::pin_groups::DEFAULT_PIN_GROUP_ID.into();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotConfig {
    pub shortcut: String,
    pub custom_shortcut: String,
    pub save_directory: Option<PathBuf>,
    pub pin_shortcut: String,
    pub quick_ocr_shortcut: String,
    pub restore_pins: bool,
    pub pin_history_limit: usize,
    pub auto_translate_after_ocr: bool,
    pub color_formats: Vec<crate::color_format::ColorFormatEntry>,
    pub watermark: WatermarkConfig,
    pub beautify: crate::capture_presets::CaptureBeautifyConfig,
    pub behavior: crate::capture_presets::CaptureBehaviorConfig,
    pub presets: Vec<crate::capture_presets::CapturePreset>,
    pub crop_region_history: Vec<crate::capture_presets::SavedCropRegion>,
    pub pin_prefs: PinPreferences,
}
impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            shortcut: "Control+1".into(),
            custom_shortcut: "Control+3".into(),
            pin_shortcut: "Control+2".into(),
            quick_ocr_shortcut: String::new(),
            save_directory: None,
            restore_pins: true,
            pin_history_limit: 20,
            auto_translate_after_ocr: false,
            color_formats: crate::color_format::default_color_formats(),
            watermark: WatermarkConfig::default(),
            beautify: crate::capture_presets::CaptureBeautifyConfig::default(),
            behavior: crate::capture_presets::CaptureBehaviorConfig::default(),
            presets: crate::capture_presets::default_capture_presets(),
            crop_region_history: Vec::new(),
            pin_prefs: PinPreferences::default(),
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorPaletteConfig {
    pub recent: Vec<String>,
    pub favorites: Vec<String>,
}

/// 任务栏挂件可自由组合的 8 个独立监控项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarWidgetItemKind {
    Upload,
    Download,
    Cpu,
    Memory,
    Gpu,
    Vram,
    DiskRead,
    DiskWrite,
}

impl TaskbarWidgetItemKind {
    pub const ALL: &'static [Self] = &[
        Self::Upload,
        Self::Download,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Vram,
        Self::DiskRead,
        Self::DiskWrite,
    ];

    fn from_kind_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "upload" => Some(Self::Upload),
            "download" => Some(Self::Download),
            "cpu" => Some(Self::Cpu),
            "memory" => Some(Self::Memory),
            "gpu" => Some(Self::Gpu),
            "vram" => Some(Self::Vram),
            "disk_read" | "diskread" => Some(Self::DiskRead),
            "disk_write" | "diskwrite" => Some(Self::DiskWrite),
            _ => None,
        }
    }
}

/// 任务栏挂件中的单个分组（1 项按单行居中渲染，2 项按上下双行叠放渲染）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskbarWidgetGroup {
    pub items: Vec<TaskbarWidgetItemKind>,
}

impl TaskbarWidgetGroup {
    pub fn single(item: TaskbarWidgetItemKind) -> Self {
        Self { items: vec![item] }
    }

    pub fn pair(top: TaskbarWidgetItemKind, bottom: TaskbarWidgetItemKind) -> Self {
        Self {
            items: vec![top, bottom],
        }
    }
}

/// 内存与显存的展示格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemoryDisplayMode {
    #[default]
    Percent,
    UsedGb,
}

/// 任务栏挂件一键排版预设。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarWidgetPreset {
    CompactDoubleRow,
    SingleRow,
}

fn default_true() -> bool {
    true
}

pub const FIXED_TASKBAR_FONT_FAMILY: &str = "Microsoft YaHei UI";

fn default_single_row_font_size() -> f32 {
    13.0
}

fn default_double_row_font_size() -> f32 {
    10.5
}

fn default_font_weight() -> u16 {
    500
}

fn default_group_gap() -> f32 {
    10.0
}

fn default_taskbar_groups() -> Vec<TaskbarWidgetGroup> {
    vec![
        TaskbarWidgetGroup::pair(
            TaskbarWidgetItemKind::Upload,
            TaskbarWidgetItemKind::Download,
        ),
        TaskbarWidgetGroup::pair(TaskbarWidgetItemKind::Cpu, TaskbarWidgetItemKind::Memory),
    ]
}

/// 任务栏挂件每项的微可视化样式（3 选 1：关闭 / 极细底条 / 迷你折线，默认关闭）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarBottomVisual {
    #[default]
    None,
    Bar,
    Sparkline,
}

impl TaskbarBottomVisual {
    pub const ALL: &'static [Self] = &[Self::None, Self::Bar, Self::Sparkline];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "关闭",
            Self::Bar => "极细底条",
            Self::Sparkline => "迷你折线",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Bar => 1,
            Self::Sparkline => 2,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::None,
            2 => Self::Sparkline,
            _ => Self::Bar,
        }
    }
}

/// 任务栏挂件持久化配置（自由分组 + 全量固定宽度 + 微软雅黑字重 + 3 选 1 底部微可视化）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskbarWidgetConfig {
    pub enabled: bool,
    pub groups: Vec<TaskbarWidgetGroup>,
    pub memory_display_mode: MemoryDisplayMode,
    pub vram_display_mode: MemoryDisplayMode,
    pub bottom_visual: TaskbarBottomVisual,
    pub dim_zero_speed: bool,
    pub compact_units: bool,
    pub single_row_font_size: f32,
    pub double_row_font_size: f32,
    pub font_weight: u16,
    pub group_gap: f32,
    pub horizontal_offset: i32,
}

impl Default for TaskbarWidgetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            groups: default_taskbar_groups(),
            memory_display_mode: MemoryDisplayMode::Percent,
            vram_display_mode: MemoryDisplayMode::Percent,
            bottom_visual: TaskbarBottomVisual::None,
            dim_zero_speed: true,
            compact_units: true,
            single_row_font_size: default_single_row_font_size(),
            double_row_font_size: default_double_row_font_size(),
            font_weight: default_font_weight(),
            group_gap: default_group_gap(),
            horizontal_offset: 0,
        }
    }
}

#[derive(Deserialize)]
struct RawLegacyItem {
    kind: String,
    #[serde(default = "default_true")]
    visible: bool,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    items: Vec<String>,
}

#[derive(Deserialize)]
#[serde(default)]
struct RawTaskbarWidgetConfig {
    enabled: bool,
    groups: Option<Vec<RawGroup>>,
    items: Option<Vec<RawLegacyItem>>,
    memory_display_mode: MemoryDisplayMode,
    vram_display_mode: MemoryDisplayMode,
    bottom_visual: Option<TaskbarBottomVisual>,
    show_bottom_bar: Option<bool>,
    // 兼容旧配置字段（宽容反序列化，升级后自动迁移或忽略）
    visual_indicator: Option<String>,
    #[serde(rename = "width_mode")]
    _legacy_width_mode: Option<String>,
    #[serde(rename = "show_hover_pill")]
    _legacy_show_hover_pill: Option<bool>,
    #[serde(rename = "show_hover_flyout")]
    _legacy_show_hover_flyout: Option<bool>,
    #[serde(rename = "font_family")]
    _legacy_font_family: Option<String>,
    dim_zero_speed: bool,
    compact_units: bool,
    single_row_font_size: f32,
    double_row_font_size: f32,
    font_weight: u16,
    group_gap: f32,
    horizontal_offset: i32,
}

impl Default for RawTaskbarWidgetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            groups: None,
            items: None,
            memory_display_mode: MemoryDisplayMode::Percent,
            vram_display_mode: MemoryDisplayMode::Percent,
            bottom_visual: None,
            show_bottom_bar: None,
            visual_indicator: None,
            _legacy_width_mode: None,
            _legacy_show_hover_pill: None,
            _legacy_show_hover_flyout: None,
            _legacy_font_family: None,
            dim_zero_speed: true,
            compact_units: true,
            single_row_font_size: default_single_row_font_size(),
            double_row_font_size: default_double_row_font_size(),
            font_weight: default_font_weight(),
            group_gap: default_group_gap(),
            horizontal_offset: 0,
        }
    }
}

impl<'de> Deserialize<'de> for TaskbarWidgetConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = RawTaskbarWidgetConfig::deserialize(deserializer)?;
        let groups = if let Some(raw_groups) = raw.groups {
            raw_groups
                .into_iter()
                .filter_map(|g| {
                    let parsed: Vec<TaskbarWidgetItemKind> = g
                        .items
                        .iter()
                        .filter_map(|s| TaskbarWidgetItemKind::from_kind_str(s))
                        .collect();
                    (!parsed.is_empty()).then_some(TaskbarWidgetGroup { items: parsed })
                })
                .collect()
        } else if let Some(legacy_items) = raw.items {
            let mut migrated = Vec::new();
            for item in legacy_items {
                if !item.visible {
                    continue;
                }
                match item.kind.trim().to_ascii_lowercase().as_str() {
                    "network" => migrated.push(TaskbarWidgetGroup::pair(
                        TaskbarWidgetItemKind::Upload,
                        TaskbarWidgetItemKind::Download,
                    )),
                    other => {
                        if let Some(kind) = TaskbarWidgetItemKind::from_kind_str(other) {
                            migrated.push(TaskbarWidgetGroup::single(kind));
                        }
                    }
                }
            }
            migrated
        } else {
            default_taskbar_groups()
        };

        let bottom_visual = match raw.bottom_visual {
            Some(v) => v,
            None => match raw.show_bottom_bar {
                Some(true) => TaskbarBottomVisual::Bar,
                Some(false) => TaskbarBottomVisual::None,
                None => match raw.visual_indicator.as_deref() {
                    Some(s) if s.eq_ignore_ascii_case("none") => TaskbarBottomVisual::None,
                    _ => TaskbarBottomVisual::Bar,
                },
            },
        };

        let mut cfg = Self {
            enabled: raw.enabled,
            groups,
            memory_display_mode: raw.memory_display_mode,
            vram_display_mode: raw.vram_display_mode,
            bottom_visual,
            dim_zero_speed: raw.dim_zero_speed,
            compact_units: raw.compact_units,
            single_row_font_size: raw.single_row_font_size,
            double_row_font_size: raw.double_row_font_size,
            font_weight: raw.font_weight,
            group_gap: raw.group_gap,
            horizontal_offset: raw.horizontal_offset,
        };
        cfg.normalize();
        Ok(cfg)
    }
}

impl TaskbarWidgetConfig {
    /// 规范化分组不变量（每组 1~2 项、全局去重、移除空组）并钳制排版参数范围。
    pub fn normalize(&mut self) {
        let mut seen = Vec::with_capacity(TaskbarWidgetItemKind::ALL.len());
        let mut normalized = Vec::new();
        for group in std::mem::take(&mut self.groups) {
            let mut valid = Vec::with_capacity(2);
            for item in group.items {
                if !seen.contains(&item) {
                    seen.push(item);
                    valid.push(item);
                    if valid.len() == 2 {
                        normalized.push(TaskbarWidgetGroup {
                            items: std::mem::take(&mut valid),
                        });
                    }
                }
            }
            if !valid.is_empty() {
                normalized.push(TaskbarWidgetGroup { items: valid });
            }
        }
        self.groups = normalized;

        self.single_row_font_size = if self.single_row_font_size.is_finite() {
            self.single_row_font_size.clamp(10.0, 16.0)
        } else {
            default_single_row_font_size()
        };
        self.double_row_font_size = if self.double_row_font_size.is_finite() {
            self.double_row_font_size.clamp(8.5, 13.0)
        } else {
            default_double_row_font_size()
        };
        self.font_weight = match self.font_weight {
            0..=349 => 300,
            350..=449 => 400,
            450..=549 => 500,
            550..=649 => 600,
            _ => 700,
        };
        self.group_gap = if self.group_gap.is_finite() {
            self.group_gap.clamp(2.0, 16.0)
        } else {
            default_group_gap()
        };
        self.horizontal_offset = self.horizontal_offset.clamp(-400, 400);
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    pub fn active_item_count(&self) -> usize {
        self.groups.iter().map(|g| g.items.len()).sum()
    }

    pub fn unused_items(&self) -> Vec<TaskbarWidgetItemKind> {
        TaskbarWidgetItemKind::ALL
            .iter()
            .copied()
            .filter(|kind| !self.groups.iter().any(|g| g.items.contains(kind)))
            .collect()
    }

    pub fn move_group_left(&mut self, index: usize) -> bool {
        self.normalize();
        if index == 0 || index >= self.groups.len() {
            return false;
        }
        self.groups.swap(index - 1, index);
        true
    }

    pub fn move_group_right(&mut self, index: usize) -> bool {
        self.normalize();
        if index + 1 >= self.groups.len() {
            return false;
        }
        self.groups.swap(index, index + 1);
        true
    }

    pub fn swap_group_items(&mut self, group_index: usize) -> bool {
        self.normalize();
        let Some(group) = self.groups.get_mut(group_index) else {
            return false;
        };
        if group.items.len() != 2 {
            return false;
        }
        group.items.swap(0, 1);
        true
    }

    pub fn split_group(&mut self, group_index: usize) -> bool {
        self.normalize();
        let Some(group) = self.groups.get_mut(group_index) else {
            return false;
        };
        if group.items.len() != 2 {
            return false;
        }
        let second = group.items.pop().unwrap();
        self.groups
            .insert(group_index + 1, TaskbarWidgetGroup::single(second));
        true
    }

    /// 将单行分组并入相邻的未满（1 项）分组，优先向左合并，否则向右合并。
    pub fn merge_group_into_neighbor(&mut self, group_index: usize) -> bool {
        self.normalize();
        if self.groups.get(group_index).map(|g| g.items.len()) != Some(1) {
            return false;
        }
        if group_index > 0 && self.groups[group_index - 1].items.len() == 1 {
            let item = self.groups.remove(group_index).items[0];
            self.groups[group_index - 1].items.push(item);
            return true;
        }
        if group_index + 1 < self.groups.len() && self.groups[group_index + 1].items.len() == 1 {
            let next_item = self.groups.remove(group_index + 1).items[0];
            self.groups[group_index].items.push(next_item);
            return true;
        }
        false
    }

    pub fn can_merge_group(&self, group_index: usize) -> bool {
        if self.groups.get(group_index).map(|g| g.items.len()) != Some(1) {
            return false;
        }
        (group_index > 0 && self.groups[group_index - 1].items.len() == 1)
            || (group_index + 1 < self.groups.len()
                && self.groups[group_index + 1].items.len() == 1)
    }

    pub fn remove_item(&mut self, kind: TaskbarWidgetItemKind) -> bool {
        self.normalize();
        let mut removed = false;
        for group in &mut self.groups {
            if let Some(pos) = group.items.iter().position(|&k| k == kind) {
                group.items.remove(pos);
                removed = true;
                break;
            }
        }
        if removed {
            self.groups.retain(|g| !g.items.is_empty());
        }
        removed
    }

    pub fn add_item_as_group(&mut self, kind: TaskbarWidgetItemKind) -> bool {
        self.normalize();
        if self.groups.iter().any(|g| g.items.contains(&kind)) {
            return false;
        }
        self.groups.push(TaskbarWidgetGroup::single(kind));
        true
    }

    pub fn add_item_to_group(&mut self, kind: TaskbarWidgetItemKind, group_index: usize) -> bool {
        self.normalize();
        if self.groups.iter().any(|g| g.items.contains(&kind)) {
            return false;
        }
        let Some(group) = self.groups.get_mut(group_index) else {
            return false;
        };
        if group.items.len() >= 2 {
            return false;
        }
        group.items.push(kind);
        true
    }

    /// 拖拽指标到指定插入槽，拆分为独立单行分组（若已在某组中则先从原组移除）。
    pub fn insert_item_as_new_group(
        &mut self,
        kind: TaskbarWidgetItemKind,
        mut insert_index: usize,
    ) -> bool {
        self.normalize();
        if let Some(src_g) = self.groups.iter().position(|g| g.items.contains(&kind)) {
            let src_len = self.groups[src_g].items.len();
            self.groups[src_g].items.retain(|&k| k != kind);
            if src_len == 1 {
                self.groups.remove(src_g);
                if src_g < insert_index {
                    insert_index = insert_index.saturating_sub(1);
                }
            }
        }
        let clamped = insert_index.min(self.groups.len());
        self.groups
            .insert(clamped, TaskbarWidgetGroup::single(kind));
        true
    }

    /// 拖拽指标并入目标分组的上槽或下槽：
    /// - 若目标组已有 2 个其他指标，拒绝并入返回 `false`；
    /// - 若目标组含 1 项（且不是自身），按 `place_top` 合并为上下双行；
    /// - 若目标组是自身所在的 2 项组，按 `place_top` 调整上下顺序。
    pub fn drop_item_into_group(
        &mut self,
        kind: TaskbarWidgetItemKind,
        mut target_group_index: usize,
        place_top: bool,
    ) -> bool {
        self.normalize();
        let Some(target_snapshot) = self.groups.get(target_group_index).cloned() else {
            return false;
        };
        if target_snapshot.items.contains(&kind) {
            if target_snapshot.items.len() == 2 {
                let desired_pos = if place_top { 0 } else { 1 };
                let cur_pos = target_snapshot
                    .items
                    .iter()
                    .position(|&k| k == kind)
                    .unwrap_or(0);
                if cur_pos != desired_pos {
                    self.groups[target_group_index].items.swap(0, 1);
                    return true;
                }
            }
            return false;
        }
        if target_snapshot.items.len() >= 2 {
            return false;
        }
        if let Some(src_g) = self.groups.iter().position(|g| g.items.contains(&kind)) {
            let src_len = self.groups[src_g].items.len();
            self.groups[src_g].items.retain(|&k| k != kind);
            if src_len == 1 {
                self.groups.remove(src_g);
                if src_g < target_group_index {
                    target_group_index = target_group_index.saturating_sub(1);
                }
            }
        }
        if let Some(group) = self.groups.get_mut(target_group_index) {
            if place_top {
                group.items.insert(0, kind);
            } else {
                group.items.push(kind);
            }
            return true;
        }
        false
    }

    /// 拖拽整组到目标位置重排左右顺序。
    pub fn move_group_to(&mut self, from_index: usize, to_index: usize) -> bool {
        self.normalize();
        if from_index >= self.groups.len()
            || to_index >= self.groups.len()
            || from_index == to_index
        {
            return false;
        }
        let group = self.groups.remove(from_index);
        self.groups.insert(to_index, group);
        true
    }

    pub fn apply_preset(&mut self, preset: TaskbarWidgetPreset) {
        self.groups = match preset {
            TaskbarWidgetPreset::CompactDoubleRow => default_taskbar_groups(),
            TaskbarWidgetPreset::SingleRow => vec![
                TaskbarWidgetGroup::single(TaskbarWidgetItemKind::Upload),
                TaskbarWidgetGroup::single(TaskbarWidgetItemKind::Download),
                TaskbarWidgetGroup::single(TaskbarWidgetItemKind::Cpu),
                TaskbarWidgetGroup::single(TaskbarWidgetItemKind::Memory),
                TaskbarWidgetGroup::single(TaskbarWidgetItemKind::Gpu),
            ],
        };
        self.normalize();
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiDensity {
    Compact,
    Spacious,
    #[default]
    #[serde(other)]
    Standard,
}

/// Invalid individual preferences must never prevent loading the rest of the settings.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct AppearanceOverrides {
    pub accent: Option<String>,
    pub radius: Option<u8>,
    pub density: UiDensity,
}

impl From<serde_json::Value> for AppearanceOverrides {
    fn from(value: serde_json::Value) -> Self {
        Self {
            accent: value["accent"].as_str().map(str::to_owned),
            radius: value["radius"].as_i64().map(|r| r.clamp(0, 12) as u8),
            density: serde_json::from_value(value["density"].clone()).unwrap_or_default(),
        }
        .normalized()
    }
}

impl AppearanceOverrides {
    pub fn normalized(mut self) -> Self {
        self.radius = self.radius.map(|r| r.min(12));
        self.accent = self.accent.filter(|s| {
            s.strip_prefix('#').is_some_and(|hex| {
                hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
            })
        });
        self
    }
}

/// Translation payload is owned by ocr-translate; storage has no reverse dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, bound(deserialize = "T: DeserializeOwned + Default"))]
pub struct AppConfig<T: Default = serde_json::Value> {
    pub screenshot_config: ScreenshotConfig,
    pub translation_config: T,
    pub key_mappings: Vec<serde_json::Value>,
    pub key_mapping_enabled: bool,
    pub ui_font: String,
    pub appearance: AppearanceOverrides,
    pub theme: String,
    pub theme_name: String,
    pub light_theme_name: String,
    pub dark_theme_name: String,
    pub autostart: bool,
    pub color_palette: ColorPaletteConfig,
    pub minimize_to_tray: bool,
    pub studio: StudioConfig,
    pub recorder: RecorderConfig,
    pub monitor_retention_days: u16,
    pub clipboard: crate::clipboard::config::ClipboardConfig,
    pub taskbar_widget: TaskbarWidgetConfig,
    pub desktop_pet: crate::desktop_pet::DesktopPetConfig,
    pub file_naming_pattern: FileNamingPattern,
}
impl<T: Default> Default for AppConfig<T> {
    fn default() -> Self {
        Self {
            screenshot_config: Default::default(),
            translation_config: T::default(),
            key_mappings: Vec::new(),
            key_mapping_enabled: false,
            ui_font: "Microsoft YaHei UI".into(),
            appearance: AppearanceOverrides::default(),
            theme: "system".into(),
            theme_name: "Default".into(),
            light_theme_name: "Default Light".into(),
            dark_theme_name: "Default Dark".into(),
            autostart: false,
            color_palette: Default::default(),
            minimize_to_tray: true,
            studio: Default::default(),
            recorder: Default::default(),
            monitor_retention_days: crate::monitor::DEFAULT_DAYS,
            clipboard: Default::default(),
            taskbar_widget: Default::default(),
            desktop_pet: Default::default(),
            file_naming_pattern: FileNamingPattern::default(),
        }
    }
}
use crate::db::{Database, now_ms};

pub fn load<T: DeserializeOwned + Default>(db: &Database) -> Result<AppConfig<T>, String> {
    let mut fields = serde_json::Map::new();
    {
        let conn = db.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT module_id, payload FROM module_configs WHERE module_id GLOB 'settings.*'",
            )
            .map_err(|e| format!("查询设置失败：{e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| format!("读取设置失败：{e}"))?;
        for row in rows {
            let (key, payload) = row.map_err(|e| format!("读取设置失败：{e}"))?;
            let value =
                serde_json::from_str(&payload).map_err(|e| format!("设置 {key} 损坏：{e}"))?;
            fields.insert(key["settings.".len()..].to_owned(), value);
        }
    }
    let mut cfg: AppConfig<T> =
        serde_json::from_value(fields.into()).map_err(|e| format!("解析应用设置失败：{e}"))?;
    cfg.monitor_retention_days = crate::monitor::retention_days(cfg.monitor_retention_days);
    cfg.taskbar_widget.normalize();
    cfg.desktop_pet.normalize();
    crate::color_format::normalize_color_formats(&mut cfg.screenshot_config.color_formats);
    cfg.screenshot_config.watermark.normalize();
    cfg.screenshot_config.beautify.normalize();
    cfg.screenshot_config.behavior.normalize();
    crate::capture_presets::normalize_capture_presets(&mut cfg.screenshot_config.presets);
    if cfg.screenshot_config.behavior.crop_history_limit == 0 {
        cfg.screenshot_config.crop_region_history.clear();
    } else if cfg.screenshot_config.crop_region_history.len()
        > cfg.screenshot_config.behavior.crop_history_limit
    {
        cfg.screenshot_config
            .crop_region_history
            .truncate(cfg.screenshot_config.behavior.crop_history_limit);
    }
    Ok(cfg)
}

pub fn save<T: Serialize + Default>(db: &Database, config: &AppConfig<T>) -> Result<(), String> {
    let serde_json::Value::Object(fields) =
        serde_json::to_value(config).map_err(|e| format!("序列化设置失败：{e}"))?
    else {
        return Err("应用设置必须为对象".into());
    };
    let mut conn = db.lock()?;
    let tx = conn
        .transaction()
        .map_err(|e| format!("开启设置事务失败：{e}"))?;
    {
        let mut stmt = tx
            .prepare(crate::db::UPSERT_MODULE_CONFIG)
            .map_err(|e| format!("准备保存设置失败：{e}"))?;
        let timestamp = now_ms();
        for (key, value) in fields {
            stmt.execute(rusqlite::params![
                format!("settings.{key}"),
                value.to_string(),
                timestamp
            ])
            .map_err(|e| format!("保存设置 {key} 失败：{e}"))?;
        }
    }
    tx.commit().map_err(|e| format!("提交设置失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_legacy_roundtrip() {
        let mut cfg: AppConfig = serde_json::from_str(
            r##"{"theme":"dark","ui_font":"Segoe UI","autostart":true}"##,
        ).unwrap();
        assert_eq!(cfg.appearance, AppearanceOverrides::default());
        cfg.appearance = AppearanceOverrides {
            accent: Some("#007AFF".into()),
            radius: Some(0),
            density: UiDensity::Compact,
        };
        let restored: AppConfig = serde_json::from_value(serde_json::to_value(&cfg).unwrap()).unwrap();
        assert_eq!(restored.appearance, cfg.appearance);
        assert_eq!(restored.theme, "dark");
        assert_eq!(restored.ui_font, "Segoe UI");
        assert!(restored.autostart);
    }

    #[test]
    fn appearance_invalid_overrides() {
        let cfg: AppConfig = serde_json::from_str(
            r#"{"theme":"dark","appearance":{"radius":300,"accent":"bad","density":"other"}}"#,
        ).unwrap();
        assert_eq!(cfg.theme, "dark");
        assert_eq!(cfg.appearance.radius, Some(12));
        assert_eq!(cfg.appearance.accent, None);
        assert_eq!(cfg.appearance.density, UiDensity::Standard);
    }

    #[test]
    fn settings_roundtrip_persists_all_fields_and_keeps_defaults() {
        let dir = crate::test_support::temporary_directory("dockmapper-config-roundtrip");
        let path = dir.join("dockmapper.db");

        let mut cfg = AppConfig::<serde_json::Value>::default();
        cfg.theme = "dark".into();
        cfg.appearance.radius = Some(6);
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
        cfg.monitor_retention_days = 14;
        cfg.clipboard.shortcut = "Alt+V".into();
        cfg.key_mapping_enabled = true;
        cfg.desktop_pet.enabled = true;
        cfg.desktop_pet.size = 116;
        cfg.desktop_pet.replace_pointer = true;

        save(&Database::open(&path).unwrap(), &cfg).unwrap();
        let loaded = load::<serde_json::Value>(&Database::open(&path).unwrap()).unwrap();
        assert_eq!(loaded.desktop_pet, cfg.desktop_pet);
        assert_eq!(loaded.theme, "dark");
        assert_eq!(loaded.theme_name, "Slate Ocean");
        assert_eq!(loaded.light_theme_name, "Catppuccin Latte");
        assert_eq!(loaded.dark_theme_name, "Tokyo Night");
        assert_eq!(loaded.ui_font, "Segoe UI");
        assert_eq!(loaded.appearance, cfg.appearance);
        assert!(loaded.autostart);
        assert!(!loaded.minimize_to_tray);
        assert_eq!(loaded.screenshot_config.shortcut, "Ctrl+Shift+A");
        assert_eq!(loaded.screenshot_config.quick_ocr_shortcut, "Ctrl+Alt+O");
        assert_eq!(
            loaded.screenshot_config.save_directory,
            Some(dir.join("shots"))
        );
        assert_eq!(loaded.recorder.format, "webp");
        assert_eq!(loaded.recorder.fps, 24);
        assert!((loaded.recorder.quality - 75.0).abs() < 1e-4);
        assert_eq!(loaded.recorder.shortcut, "Ctrl+Shift+R");
        assert_eq!(loaded.monitor_retention_days, 14);
        assert_eq!(loaded.clipboard.shortcut, "Alt+V");
        assert!(loaded.key_mapping_enabled);

        if let Err(err) = std::fs::remove_dir_all(dir) {
            tracing::warn!(?err, "cleanup temp config dir failed");
        }
    }

    #[test]
    fn fresh_settings_and_atomic_updates() {
        let db = Database::open_in_memory().unwrap();
        let mut cfg = load::<serde_json::Value>(&db).unwrap();
        assert_eq!(cfg.monitor_retention_days, 30);
        assert_eq!(cfg.clipboard.shortcut, "Control+Shift+U");
        save(&db, &cfg).unwrap();
        db.lock()
            .unwrap()
            .execute_batch(
                "
            CREATE TRIGGER reject_update BEFORE UPDATE ON module_configs
            WHEN OLD.module_id IN ('settings.theme', 'settings.clipboard')
            BEGIN SELECT RAISE(ABORT, 'blocked'); END;
        ",
            )
            .unwrap();
        cfg.monitor_retention_days = 14;
        save(&db, &cfg).unwrap();
        cfg.monitor_retention_days = 7;
        cfg.theme = "custom".into();
        assert!(save(&db, &cfg).is_err());
        assert_eq!(
            load::<serde_json::Value>(&db)
                .unwrap()
                .monitor_retention_days,
            14
        );
        db.write_module_config("settings.monitor_retention_days", &"bad")
            .unwrap();
        assert!(load::<serde_json::Value>(&db).is_err());
    }

    #[test]
    fn default_config_resets_all_modules_to_batch11_defaults() {
        let cfg = AppConfig::<serde_json::Value>::default();
        assert_eq!(cfg.screenshot_config.shortcut, "Control+1");
        assert_eq!(cfg.screenshot_config.pin_shortcut, "Control+2");
        assert!(cfg.screenshot_config.quick_ocr_shortcut.is_empty());
        assert_eq!(cfg.monitor_retention_days, 30);
        assert!(cfg.recorder.shortcut.is_empty());
        assert_eq!(cfg.clipboard.shortcut, "Control+Shift+U");
        assert!(cfg.clipboard.enabled);
        assert!(cfg.clipboard.record_images);
        assert_eq!(cfg.theme, "system");
        assert_eq!(cfg.light_theme_name, "Default Light");
        assert_eq!(cfg.dark_theme_name, "Default Dark");
        assert_eq!(cfg.ui_font, "Microsoft YaHei UI");
        assert!(cfg.minimize_to_tray);
        assert!(!cfg.autostart);
        assert!(cfg.key_mappings.is_empty());
        assert!(!cfg.key_mapping_enabled);
        assert!(cfg.studio.autosave);
        assert!(cfg.taskbar_widget.enabled);
        assert_eq!(cfg.taskbar_widget.groups.len(), 2);
        assert_eq!(cfg.taskbar_widget.active_item_count(), 4);
        assert_eq!(cfg.taskbar_widget.bottom_visual, TaskbarBottomVisual::None);
        assert!(cfg.taskbar_widget.dim_zero_speed);
    }

    #[test]
    fn taskbar_widget_config_groups_invariants_operations_and_legacy_migration() {
        let mut cfg = TaskbarWidgetConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.groups.len(), 2);
        assert_eq!(cfg.bottom_visual, TaskbarBottomVisual::None);
        assert!(cfg.dim_zero_speed);
        assert_eq!(
            cfg.groups[0].items,
            vec![
                TaskbarWidgetItemKind::Upload,
                TaskbarWidgetItemKind::Download
            ]
        );
        assert_eq!(
            cfg.groups[1].items,
            vec![TaskbarWidgetItemKind::Cpu, TaskbarWidgetItemKind::Memory]
        );
        assert_eq!(
            cfg.unused_items(),
            vec![
                TaskbarWidgetItemKind::Gpu,
                TaskbarWidgetItemKind::Vram,
                TaskbarWidgetItemKind::DiskRead,
                TaskbarWidgetItemKind::DiskWrite,
            ]
        );

        // 组间移动
        assert!(!cfg.move_group_left(0));
        assert!(!cfg.move_group_right(1));
        assert!(cfg.move_group_right(0));
        assert_eq!(cfg.groups[0].items[0], TaskbarWidgetItemKind::Cpu);
        assert!(cfg.move_group_left(1));
        assert_eq!(cfg.groups[0].items[0], TaskbarWidgetItemKind::Upload);

        // 组内交换
        assert!(cfg.swap_group_items(0));
        assert_eq!(
            cfg.groups[0].items,
            vec![
                TaskbarWidgetItemKind::Download,
                TaskbarWidgetItemKind::Upload
            ]
        );

        // 拆分与合并
        assert!(cfg.split_group(1)); // [Cpu, Memory] -> [Cpu], [Memory]
        assert_eq!(cfg.groups.len(), 3);
        assert!(cfg.can_merge_group(2));
        assert!(cfg.merge_group_into_neighbor(2)); // 合并回 [Cpu, Memory]
        assert_eq!(cfg.groups.len(), 2);

        // 预设切换
        cfg.apply_preset(TaskbarWidgetPreset::SingleRow);
        assert_eq!(cfg.groups.len(), 5);
        assert!(cfg.groups.iter().all(|g| g.items.len() == 1));
        cfg.apply_preset(TaskbarWidgetPreset::CompactDoubleRow);
        assert_eq!(cfg.groups.len(), 2);
        assert_eq!(
            cfg.groups[1].items,
            vec![TaskbarWidgetItemKind::Cpu, TaskbarWidgetItemKind::Memory]
        );

        // 序列化往返
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: TaskbarWidgetConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, cfg);

        // 旧版 width_mode / show_hover_flyout / show_hover_pill / visual_indicator 平滑兼容
        let migrated_legacy: TaskbarWidgetConfig = serde_json::from_str(
            r#"{"width_mode": "compact", "show_hover_flyout": true, "show_hover_pill": true, "font_family": "Consolas", "visual_indicator": "sparkline", "font_weight": 310}"#,
        )
        .unwrap();
        assert_eq!(migrated_legacy.bottom_visual, TaskbarBottomVisual::Bar);
        assert_eq!(migrated_legacy.font_weight, 300);

        // 原生拖拽分组纯函数校验
        let mut dnd = TaskbarWidgetConfig::default();
        assert!(!dnd.drop_item_into_group(TaskbarWidgetItemKind::DiskRead, 0, true));
        assert!(dnd.insert_item_as_new_group(TaskbarWidgetItemKind::DiskRead, 0));
        assert_eq!(dnd.groups[0].items, vec![TaskbarWidgetItemKind::DiskRead]);
        assert!(dnd.drop_item_into_group(TaskbarWidgetItemKind::DiskWrite, 0, false));
        assert_eq!(
            dnd.groups[0].items,
            vec![
                TaskbarWidgetItemKind::DiskRead,
                TaskbarWidgetItemKind::DiskWrite
            ]
        );
        assert!(dnd.move_group_to(0, 2));
        assert!(dnd.remove_item(TaskbarWidgetItemKind::DiskRead));
    }

    #[test]
    fn file_naming_patterns_have_no_fixed_prefix_and_dedupe_duplicates() {
        for &pattern in FileNamingPattern::ALL {
            let name = generate_filename(pattern, "png");
            assert!(name.ends_with(".png"), "expected .png suffix, got {name}");
            assert!(
                !name.starts_with("DockMapper_") && !name.starts_with("Capture_"),
                "must not contain fixed prefix: {name}"
            );
            let stem = name.strip_suffix(".png").unwrap();
            match pattern {
                FileNamingPattern::CompactDateTime => {
                    assert_eq!(stem.len(), 15, "YYYYMMDD_HHMMSS: {stem}");
                    assert_eq!(stem.as_bytes()[8], b'_');
                }
                FileNamingPattern::HyphenDateTime => {
                    assert_eq!(stem.len(), 19, "YYYY-MM-DD_HH-MM-SS: {stem}");
                    assert_eq!(stem.as_bytes()[10], b'_');
                }
                FileNamingPattern::DateTimeMillis => {
                    assert_eq!(stem.len(), 19, "YYYYMMDD_HHMMSS_SSS: {stem}");
                }
                FileNamingPattern::UnixMillis => {
                    assert!(stem.len() >= 13 && stem.chars().all(|c| c.is_ascii_digit()));
                }
                FileNamingPattern::UnixSeconds => {
                    assert!(stem.len() >= 10 && stem.chars().all(|c| c.is_ascii_digit()));
                }
                FileNamingPattern::ShortRandom8 => {
                    assert_eq!(stem.len(), 8);
                    assert!(
                        stem.chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    );
                }
                FileNamingPattern::UuidV4 => {
                    assert_eq!(stem.len(), 36);
                    assert_eq!(stem.as_bytes()[14], b'4');
                }
                FileNamingPattern::DateTimeShortRandom => {
                    assert_eq!(stem.len(), 20, "YYYYMMDD_HHMMSS_xxxx: {stem}");
                }
            }
        }

        // 旧配置中残留 file_prefix / filename_prefix 时宽容反序列化不报错
        let legacy: AppConfig = serde_json::from_str(
            r#"{"screenshot_config": {"filename_prefix": "DockMapper", "file_prefix": "Capture"}}"#,
        )
        .unwrap();
        assert_eq!(
            legacy.file_naming_pattern,
            FileNamingPattern::CompactDateTime
        );

        // 同名文件自动追加 _1 / _2 序号防覆盖
        let dir = crate::test_support::temporary_directory("dockmapper-unique-name");
        std::fs::create_dir_all(&dir).unwrap();
        let p0 = unique_output_path_for_name(&dir, "20261214_082900.png");
        assert_eq!(p0.file_name().unwrap(), "20261214_082900.png");
        std::fs::write(&p0, b"a").unwrap();
        let p1 = unique_output_path_for_name(&dir, "20261214_082900.png");
        assert_eq!(p1.file_name().unwrap(), "20261214_082900_1.png");
        std::fs::write(&p1, b"b").unwrap();
        let p2 = unique_output_path_for_name(&dir, "20261214_082900.png");
        assert_eq!(p2.file_name().unwrap(), "20261214_082900_2.png");

        // 默认输出目录指向 Windows 标准图片目录下的 DockMapper 子目录
        let def_dir = default_save_dir();
        assert_eq!(def_dir.file_name().unwrap(), "DockMapper");
    }
}
