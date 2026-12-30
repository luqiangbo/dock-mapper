use core_session::CoreSession;
use platform_win32::clipboard::quick_paste::QuickPaste;
use platform_win32::events::TelemetryPoint;
use platform_win32::input::key_types::KeyMapping;
use platform_win32::pin::PinContext;
use recorder::{CropRect, MonitorRect};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use storage::settings::LocalStorage;

/// OCR 单块识别结果（物理像素坐标，不耦合 `ocr-translate` 直接依赖）。
#[derive(Debug, Clone)]
pub struct OcrRecognizedBlock {
    pub text: String,
    pub confidence: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct OcrOutput {
    pub text: String,
    pub blocks: Vec<OcrRecognizedBlock>,
}

#[derive(Debug, Clone)]
pub struct TranslatedBlockItem {
    pub rect_px: [f32; 4],
    pub original: String,
    pub translated: String,
}

#[derive(Debug, Clone)]
pub struct QrDecodedItem {
    pub content: String,
    pub center_x: f64,
    pub center_y: f64,
    /// 相对识别图片的 [x, y, width, height]，范围 0..1。
    pub bounds_normalized: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct QrScanOutput {
    pub items: Vec<QrDecodedItem>,
    pub failed_candidates: usize,
}

/// 由 `apps/dock-mapper` 注入的 OCR / 块级翻译 / 二维码服务窄接口。
pub trait CaptureBridge: Send + Sync {
    fn recognize_png(&self, png: Vec<u8>) -> Result<OcrOutput, String>;
    /// 直接识别冻结底图裁剪，避免 PNG 编解码和标注污染。
    fn recognize_rgba(&self, image: image::RgbaImage) -> Result<OcrOutput, String>;
    fn translate_blocks(
        &self,
        blocks: Vec<OcrRecognizedBlock>,
        target: TranslationLangKind,
    ) -> Result<Vec<TranslatedBlockItem>, String>;
    fn decode_qr_png(&self, png: &[u8]) -> Result<Vec<QrDecodedItem>, String>;
    fn decode_qr_png_detailed(&self, png: &[u8]) -> Result<QrScanOutput, String> {
        self.decode_qr_png(png).map(|items| QrScanOutput {
            items,
            failed_candidates: 0,
        })
    }
}

/// 翻译服务提供商枚举（解耦 `ocr-translate` 直接依赖）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationProviderKind {
    Bing,
    Niutrans,
    Volcengine,
    Aliyun,
    Baidu,
    Deepl,
    Openai,
}

impl TranslationProviderKind {
    /// 传统/专用机器翻译 API 列表（与 AI 大模型明确区分）。
    pub const API_PROVIDERS: &'static [Self] = &[
        Self::Bing,
        Self::Niutrans,
        Self::Volcengine,
        Self::Aliyun,
        Self::Baidu,
        Self::Deepl,
    ];

    pub const ALL: &'static [Self] = &[
        Self::Bing,
        Self::Niutrans,
        Self::Volcengine,
        Self::Aliyun,
        Self::Baidu,
        Self::Deepl,
        Self::Openai,
    ];

    pub fn is_ai(self) -> bool {
        matches!(self, Self::Openai)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bing => "必应翻译",
            Self::Niutrans => "小牛翻译",
            Self::Volcengine => "火山翻译",
            Self::Aliyun => "阿里云翻译",
            Self::Baidu => "百度翻译",
            Self::Deepl => "DeepL",
            Self::Openai => "AI 大模型",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationLangKind {
    Auto,
    Zh,
    En,
    Ja,
    Ko,
}

impl TranslationLangKind {
    pub const SOURCE_ALL: &'static [Self] = &[Self::Auto, Self::Zh, Self::En, Self::Ja, Self::Ko];
    pub const TARGET_ALL: &'static [Self] = &[Self::Zh, Self::En, Self::Ja, Self::Ko];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动检测",
            Self::Zh => "中文",
            Self::En => "英语",
            Self::Ja => "日语",
            Self::Ko => "韩语",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryRow {
    pub source: String,
    pub target: String,
}

/// 将 `custom_glossary` 文本解析为结构化术语行（支持 `=` / `＝` / `->` / `→`）。
pub fn parse_glossary_rows(raw: &str) -> Vec<GlossaryRow> {
    let mut rows = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let split = trimmed
            .split_once('=')
            .or_else(|| trimmed.split_once('＝'))
            .or_else(|| trimmed.split_once("->"))
            .or_else(|| trimmed.split_once('→'));
        if let Some((src, dst)) = split {
            let src = src.trim();
            let dst = dst.trim();
            if !src.is_empty() && !dst.is_empty() {
                rows.push(GlossaryRow {
                    source: src.to_string(),
                    target: dst.to_string(),
                });
            }
        }
    }
    rows
}

/// 将术语行列表序列化回 `source = target` 多行文本。
pub fn serialize_glossary_rows(rows: &[GlossaryRow]) -> String {
    rows.iter()
        .filter(|r| !r.source.trim().is_empty() && !r.target.trim().is_empty())
        .map(|r| format!("{} = {}", r.source.trim(), r.target.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenAiProfileSnapshot {
    pub base_url: String,
    pub model: String,
    pub key_configured: bool,
    pub verified: bool,
}

#[derive(Debug, Clone)]
pub struct TranslationSettingsSnapshot {
    pub provider: TranslationProviderKind,
    pub source: TranslationLangKind,
    pub target: TranslationLangKind,
    pub deepl_free: bool,
    pub baidu_app_id: String,
    pub volcengine_access_key: String,
    pub aliyun_access_key_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub active_openai_preset: String,
    pub openai_profiles: std::collections::BTreeMap<String, OpenAiProfileSnapshot>,
    pub custom_glossary: String,
    pub bing_verified: bool,
    pub niutrans_verified: bool,
    pub volcengine_verified: bool,
    pub aliyun_verified: bool,
    pub baidu_verified: bool,
    pub deepl_verified: bool,
    pub openai_verified: bool,
    pub niutrans_key_configured: bool,
    pub volcengine_key_configured: bool,
    pub aliyun_key_configured: bool,
    pub baidu_key_configured: bool,
    pub deepl_key_configured: bool,
    pub openai_key_configured: bool,
    pub format_warning: Option<String>,
}

#[derive(Clone)]
pub struct TranslationSettingsUpdate {
    pub provider: TranslationProviderKind,
    pub source: TranslationLangKind,
    pub target: TranslationLangKind,
    pub deepl_free: bool,
    pub baidu_app_id: String,
    pub volcengine_access_key: String,
    pub aliyun_access_key_id: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub openai_preset_id: Option<String>,
    pub custom_glossary: String,
    /// `None` 保持现有密钥；`Some("")` 清除；`Some(val)` 更新。
    pub niutrans_key: Option<String>,
    pub volcengine_secret_key: Option<String>,
    pub aliyun_access_key_secret: Option<String>,
    pub baidu_key: Option<String>,
    pub deepl_key: Option<String>,
    pub openai_key: Option<String>,
}

/// 由 `apps/dock-mapper` 注入的翻译配置与连通性测试窄接口。
pub trait TranslationBridge: Send + Sync {
    fn get_settings(&self) -> Result<TranslationSettingsSnapshot, String>;
    fn save_settings(
        &self,
        update: TranslationSettingsUpdate,
    ) -> Result<TranslationSettingsSnapshot, String>;
    fn test_connection(
        &self,
        update: TranslationSettingsUpdate,
        sample_text: String,
    ) -> Result<String, String>;
    fn reset_settings(&self) -> Result<TranslationSettingsSnapshot, String>;
}

/// Windows 注册表 Scancode Map 当前状态快照。
#[derive(Debug, Clone)]
pub struct ScancodeMapStatusInfo {
    pub active_in_registry: bool,
    pub registry_bytes: usize,
    pub registry_raw: Option<Vec<u8>>,
    pub registry_summary: Vec<String>,
    pub backup_available: bool,
    pub pending_restart: bool,
    pub is_elevated: bool,
}

/// 由 `apps/dock-mapper` 注入的按键映射与 Scancode Map 管理窄接口。
pub trait KeyMapperBridge: Send + Sync {
    fn load_rules(&self) -> (Vec<KeyMapping>, bool);
    fn save_and_apply(&self, mappings: Vec<KeyMapping>, enabled: bool) -> Result<(), String>;
    /// 读取启动时后台线程或上次刷新已缓存的注册表状态（零阻塞）。
    fn cached_scancode_status(&self) -> Option<Result<ScancodeMapStatusInfo, String>> {
        None
    }
    fn scancode_status(&self) -> Result<ScancodeMapStatusInfo, String>;
    fn apply_scancode_map(&self, mappings: &[KeyMapping]) -> Result<ScancodeMapStatusInfo, String>;
    fn restore_scancode_map(&self) -> Result<ScancodeMapStatusInfo, String>;
}

/// 常规设置快照（持久化在 SQLite 并热同步到各后台服务）。
#[derive(Debug, Clone, PartialEq)]
pub struct GeneralSettingsSnapshot {
    pub reset_epoch: u64,
    pub auto_translate_after_ocr: bool,
    pub screenshot_shortcut: String,
    pub custom_capture_shortcut: String,
    pub quick_pin_shortcut: String,
    pub quick_paste_shortcut: String,
    pub save_directory: PathBuf,
    pub file_naming_pattern: storage::config::FileNamingPattern,
    pub record_format: RecordOutputFormat,
    pub record_fps: u32,
    pub record_quality: f32,
    pub record_mp4: storage::config::RecorderFormatProfile,
    pub record_webp: storage::config::RecorderFormatProfile,
    pub record_gif: storage::config::RecorderFormatProfile,
    pub record_include_cursor: bool,
    pub record_exclude_toolbar: bool,
    pub minimize_to_tray: bool,
    pub autostart: bool,
    pub theme_mode: String,
    pub theme_name: String,
    pub light_theme_name: String,
    pub dark_theme_name: String,
    pub ui_font: String,
    pub appearance: storage::config::AppearanceOverrides,
    pub clipboard_enabled: bool,
    pub clipboard_record_images: bool,
    pub clipboard_max_items: u32,
    pub monitor_retention_days: u16,
    pub telemetry_interval_secs: u8,
    pub taskbar_widget: storage::config::TaskbarWidgetConfig,
    pub color_formats: Vec<storage::color_format::ColorFormatEntry>,
    pub watermark: storage::config::WatermarkConfig,
    pub capture_beautify: storage::capture_presets::CaptureBeautifyConfig,
    pub capture_behavior: storage::capture_presets::CaptureBehaviorConfig,
    pub capture_presets: Vec<storage::capture_presets::CapturePreset>,
    pub crop_region_history: Vec<storage::capture_presets::SavedCropRegion>,
    pub pin_prefs: storage::config::PinPreferences,
}

pub enum CapturePatch {
    Region(storage::capture_presets::SavedCropRegion),
    Watermark(storage::config::WatermarkConfig),
    Presets(Vec<storage::capture_presets::CapturePreset>),
}

/// 由 `apps/dock-mapper` 注入的常规设置、剪贴板回写与遥测采样控制接口。
pub trait SettingsBridge: Send + Sync {
    fn patch_capture(&self, epoch: u64, patch: CapturePatch) -> Result<(), String>;
    fn load_settings(&self) -> GeneralSettingsSnapshot;
    fn save_settings(
        &self,
        next: GeneralSettingsSnapshot,
    ) -> Result<(GeneralSettingsSnapshot, Vec<String>), String>;
    fn save_appearance(
        &self,
        theme: Option<String>,
        light_theme_name: Option<String>,
        dark_theme_name: Option<String>,
        font: Option<String>,
        appearance: Option<storage::config::AppearanceOverrides>,
    ) -> Result<GeneralSettingsSnapshot, String>;
    fn save_taskbar_widget(
        &self,
        config: storage::config::TaskbarWidgetConfig,
    ) -> Result<storage::config::TaskbarWidgetConfig, String>;
    fn reset_defaults(&self) -> Result<(GeneralSettingsSnapshot, Vec<String>), String>;
    fn copy_clipboard_item(&self, item_id: &str) -> Result<(), String>;
    fn paste_clipboard_item_to_target(
        &self,
        item_id: &str,
        target: &QuickPaste,
    ) -> Result<bool, String>;
    fn set_telemetry_interval(&self, secs: u8);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOutputFormat {
    Mp4H264,
    AnimatedWebp,
    AnimatedGif,
}

impl RecordOutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            RecordOutputFormat::Mp4H264 => "mp4",
            RecordOutputFormat::AnimatedWebp => "webp",
            RecordOutputFormat::AnimatedGif => "gif",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RecordOutputFormat::Mp4H264 => "MP4 H.264",
            RecordOutputFormat::AnimatedWebp => "WebP 动图",
            RecordOutputFormat::AnimatedGif => "GIF 动图",
        }
    }
}

impl GeneralSettingsSnapshot {
    pub fn active_record_profile(&self) -> storage::config::RecorderFormatProfile {
        match self.record_format {
            RecordOutputFormat::Mp4H264 => self.record_mp4,
            RecordOutputFormat::AnimatedWebp => self.record_webp,
            RecordOutputFormat::AnimatedGif => self.record_gif,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecordLaunchRequest {
    pub monitor: MonitorRect,
    pub crop: CropRect,
    pub save_dir: PathBuf,
    pub fps: u32,
    pub quality: f32,
    pub countdown_secs: u8,
    pub format: RecordOutputFormat,
    pub include_cursor: bool,
}

#[derive(Debug, Clone)]
pub struct LongCaptureLaunchRequest {
    pub monitor: MonitorRect,
    pub crop: CropRect,
    pub save_dir: PathBuf,
}

/// 供仪表盘图表使用的固定容量遥测采样点。
#[derive(Debug, Clone)]
pub struct TelemetryEntry {
    pub seq: u64,
    pub label: String,
    pub point: TelemetryPoint,
}

/// 定长遥测环形缓冲（默认保留最近 90 个采样点）。
#[derive(Debug, Clone)]
pub struct TelemetryRingBuffer {
    capacity: usize,
    next_seq: u64,
    entries: VecDeque<TelemetryEntry>,
}

impl TelemetryRingBuffer {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2);
        Self {
            capacity: cap,
            next_seq: 1,
            entries: VecDeque::with_capacity(cap),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, point: TelemetryPoint) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let label = format_hms_from_ms(point.timestamp_ms);
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(TelemetryEntry { seq, label, point });
    }

    pub fn snapshot(&self) -> Vec<TelemetryEntry> {
        self.entries.iter().cloned().collect()
    }

    pub fn latest(&self) -> Option<&TelemetryEntry> {
        self.entries.back()
    }
}

/// 跨线程共享的实时遥测环形缓冲 + 剪贴板/历史变更版本号（供 UI 低开销响应式刷新）。
pub struct LiveStateHub {
    telemetry: RwLock<TelemetryRingBuffer>,
    telemetry_rev: AtomicU64,
    clipboard_rev: AtomicU64,
    history_rev: AtomicU64,
    log_rev: AtomicU64,
    translation_rev: AtomicU64,
}

impl LiveStateHub {
    pub fn new(telemetry_capacity: usize) -> Self {
        Self {
            telemetry: RwLock::new(TelemetryRingBuffer::new(telemetry_capacity)),
            telemetry_rev: AtomicU64::new(0),
            clipboard_rev: AtomicU64::new(0),
            history_rev: AtomicU64::new(0),
            log_rev: AtomicU64::new(0),
            translation_rev: AtomicU64::new(0),
        }
    }

    pub fn push_telemetry(&self, point: TelemetryPoint) {
        if let Ok(mut guard) = self.telemetry.write() {
            guard.push(point);
        }
        self.telemetry_rev.fetch_add(1, Ordering::Release);
    }

    pub fn telemetry_snapshot(&self) -> (u64, Vec<TelemetryEntry>, usize) {
        let rev = self.telemetry_rev.load(Ordering::Acquire);
        match self.telemetry.read() {
            Ok(guard) => (rev, guard.snapshot(), guard.capacity()),
            Err(_) => (rev, Vec::new(), 90),
        }
    }

    pub fn telemetry_rev(&self) -> u64 {
        self.telemetry_rev.load(Ordering::Acquire)
    }

    pub fn bump_clipboard(&self) {
        self.clipboard_rev.fetch_add(1, Ordering::Release);
    }

    pub fn clipboard_rev(&self) -> u64 {
        self.clipboard_rev.load(Ordering::Acquire)
    }

    pub fn bump_history(&self) {
        self.history_rev.fetch_add(1, Ordering::Release);
    }

    pub fn history_rev(&self) -> u64 {
        self.history_rev.load(Ordering::Acquire)
    }

    pub fn bump_logs(&self) {
        self.log_rev.fetch_add(1, Ordering::Release);
    }

    pub fn log_rev(&self) -> u64 {
        self.log_rev.load(Ordering::Acquire)
    }

    pub fn bump_translation(&self) {
        self.translation_rev.fetch_add(1, Ordering::Release);
    }

    pub fn translation_rev(&self) -> u64 {
        self.translation_rev.load(Ordering::Acquire)
    }
}

fn format_hms_from_ms(ts_ms: i64) -> String {
    let secs = (ts_ms / 1000).rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserNoticeLevel {
    Info,
    Warning,
    Error,
}

/// 由 `apps/dock-mapper/src/window_router.rs` 实现的窗口路由回调。
pub trait HostRouter: Send + Sync {
    fn open_studio(&self);
    fn open_new_studio_board(&self);
    fn open_session_in_studio(&self, title: String, session: Arc<CoreSession>);
    fn open_image_in_studio(&self, title: String, path: PathBuf);
    fn start_region_recording(&self, req: RecordLaunchRequest);
    fn start_long_capture(&self, _req: LongCaptureLaunchRequest) {}
    fn trigger_screenshot(&self);
    fn open_custom_capture(&self);
    fn trigger_custom_capture(
        &self,
        params: storage::capture_presets::CustomCaptureParams,
        delay_ms: u32,
    );
    fn trigger_quick_pin(&self);
    fn restore_closed_pin(&self) {}
    fn open_pin_groups(&self) {}
    fn switch_pin_group(&self, _group_id: String) {}
    fn trigger_quick_paste(&self);
    fn trigger_quick_paste_from_tray(&self) {
        self.trigger_quick_paste();
    }
    fn apply_theme_and_font(
        &self,
        theme_mode: String,
        light_theme_name: String,
        dark_theme_name: String,
        ui_font: String,
    );
    fn notify_user(&self, _level: UserNoticeLevel, _message: String) {}
    fn show_save_toast(&self, _title: String, _path: PathBuf) {}
    fn request_quit(&self);
    fn confirm_quit(&self);
}

#[derive(Clone)]
pub struct AppServices {
    pub storage: Arc<LocalStorage>,
    pub pins: PinContext,
    pub ocr: Arc<dyn CaptureBridge>,
    pub translation: Arc<dyn TranslationBridge>,
    pub key_mapper: Arc<dyn KeyMapperBridge>,
    pub settings: Arc<dyn SettingsBridge>,
    pub desktop_pet: Arc<dyn DesktopPetBridge>,
    pub live: Arc<LiveStateHub>,
    pub router: Arc<dyn HostRouter>,
    pub save_dir: PathBuf,
    pub file_naming_pattern: storage::config::FileNamingPattern,
    pub record_fps: u32,
    pub record_format: RecordOutputFormat,
    pub record_include_cursor: bool,
}

pub struct DesktopPetSnapshot {
    pub config: storage::desktop_pet::DesktopPetConfig,
    pub status: platform_win32::desktop_pet::Status,
}
pub trait DesktopPetBridge: Send + Sync {
    fn snapshot(&self) -> Result<DesktopPetSnapshot, String>;
    fn apply(&self, config: storage::desktop_pet::DesktopPetConfig) -> Result<(), String>;
    fn suspend(&self, reason: &str) -> Result<platform_win32::desktop_pet::Suspension, String>;
}

impl AppServices {
    /// 动态读取最新常规设置中的截图保存目录与录屏默认值。
    pub fn current_save_dir(&self) -> PathBuf {
        self.settings.load_settings().save_directory
    }

    pub fn current_file_naming_pattern(&self) -> storage::config::FileNamingPattern {
        self.settings.load_settings().file_naming_pattern
    }

    /// 写入结构化运行日志并触发日志页增量刷新。
    pub fn record_log(
        &self,
        level: storage::runtime_logs::LogLevel,
        source: storage::runtime_logs::LogSource,
        message: impl AsRef<str>,
    ) {
        if let Err(err) = self.storage.logs.append(level, source, message.as_ref()) {
            tracing::debug!("写入运行日志失败：{err}");
        } else {
            self.live.bump_logs();
        }
    }
}

/// 生成严格符合 `PinContext::create` 字符白名单（仅 ASCII 字母/数字/`-`/`_`）的唯一贴图 ID，
/// 杜绝因携带 `.png` 等后缀字符被校验拒绝。
pub fn make_valid_pin_id(prefix: &str, seq: u64) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let sanitized: String = prefix
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let head = if sanitized.is_empty() {
        "pin"
    } else {
        sanitized.as_str()
    };
    format!("pin-{head}-{millis}-{seq}")
}

/// `Ctrl+2` 历史按新旧顺序贴图游标：
/// - 每次按下沿「最新 → 最旧」推进 1 项；
/// - 检测到历史顶部记录变化（例如新截图入库或最新项被删）时自动重置回索引 0；
/// - 贴到历史末尾后自动回绕至最新项并通过 `wrapped = true` 通知调用方。
#[derive(Debug, Default, Clone)]
pub struct HistoryPinCursor {
    last_top_id: Option<String>,
    next_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPinPick {
    pub id: String,
    pub index: usize,
    pub total: usize,
    pub wrapped: bool,
}

impl HistoryPinCursor {
    pub fn pick_next(&mut self, history_ids_newest_first: &[String]) -> Option<HistoryPinPick> {
        let total = history_ids_newest_first.len();
        if total == 0 {
            self.last_top_id = None;
            self.next_index = 0;
            return None;
        }
        let top_id = &history_ids_newest_first[0];
        if self.last_top_id.as_deref() != Some(top_id.as_str()) {
            self.last_top_id = Some(top_id.clone());
            self.next_index = 0;
        }
        let wrapped = self.next_index >= total;
        if wrapped {
            self.next_index = 0;
        }
        let index = self.next_index;
        self.next_index = index + 1;
        Some(HistoryPinPick {
            id: history_ids_newest_first[index].clone(),
            index,
            total,
            wrapped,
        })
    }

    pub fn reset(&mut self) {
        self.last_top_id = None;
        self.next_index = 0;
    }
}

/// `Ctrl+2` 智能贴图优先级决策结果：新剪贴板内容优先，同一哈希去重后无缝回退截图历史游标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartQuickPinChoice {
    PinClipboard(u64),
    FallbackHistory,
}

#[derive(Debug, Default)]
pub struct SmartQuickPinTracker {
    last_pinned_clipboard_hash: Option<u64>,
}

impl SmartQuickPinTracker {
    pub fn decide(&self, current_clipboard_hash: Option<u64>) -> SmartQuickPinChoice {
        match current_clipboard_hash {
            Some(hash) if self.last_pinned_clipboard_hash != Some(hash) => {
                SmartQuickPinChoice::PinClipboard(hash)
            }
            _ => SmartQuickPinChoice::FallbackHistory,
        }
    }

    pub fn mark_clipboard_pinned(&mut self, hash: u64) {
        self.last_pinned_clipboard_hash = Some(hash);
    }
}

/// 按录屏区域面积与帧率自适应高画质 MP4 H.264 码率（单位 bps，6 Mbps – 40 Mbps）。
pub fn adaptive_mp4_bitrate_bps(width: u32, height: u32, fps: u32) -> u32 {
    let pixels_per_sec = u64::from(width.max(2))
        .saturating_mul(u64::from(height.max(2)))
        .saturating_mul(u64::from(fps.max(1)));
    // 约 0.28 bits/pixel，确保桌面小字、代码与高速滚动画面清晰锐利不糊边。
    (pixels_per_sec.saturating_mul(2) / 7).clamp(6_000_000, 40_000_000) as u32
}

pub fn timestamped_filename(_prefix: &str, ext: &str) -> String {
    storage::config::generate_filename(storage::config::FileNamingPattern::default(), ext)
}

/// 将字节数格式化为人类可读的 `B / KB / MB / GB`。
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 将网络速率（bytes/s）格式化为 `B/s / KB/s / MB/s`。
pub fn format_rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(ts_ms: i64, cpu: f32) -> TelemetryPoint {
        TelemetryPoint {
            timestamp_ms: ts_ms,
            cpu_percent: cpu,
            mem_used_mb: 4096,
            mem_total_mb: 16384,
            gpu_percent: Some(cpu * 0.5),
            net_rx_bytes_per_sec: 1024,
            net_tx_bytes_per_sec: 512,
            ..Default::default()
        }
    }

    #[test]
    fn adaptive_bitrate_scales_with_area_and_clamps() {
        let small = adaptive_mp4_bitrate_bps(320, 240, 30);
        let fhd = adaptive_mp4_bitrate_bps(1920, 1080, 30);
        let uhd = adaptive_mp4_bitrate_bps(3840, 2160, 60);
        assert_eq!(small, 6_000_000);
        assert!(fhd > small && fhd < uhd);
        assert_eq!(uhd, 40_000_000);
    }

    #[test]
    fn telemetry_ring_buffer_caps_length_and_evicts_oldest() {
        let mut ring = TelemetryRingBuffer::new(60);
        assert!(ring.is_empty());
        for i in 0..85 {
            ring.push(sample(i * 1000, i as f32));
        }
        assert_eq!(ring.len(), 60);
        let snap = ring.snapshot();
        assert_eq!(snap.len(), 60);
        assert_eq!(snap.first().unwrap().point.cpu_percent, 25.0);
        assert_eq!(snap.last().unwrap().point.cpu_percent, 84.0);
        assert_eq!(ring.latest().unwrap().seq, 85);
    }

    #[test]
    fn glossary_roundtrip_parses_multiple_separators_and_ignores_comments() {
        let raw = "# comment\nGPU = 图形处理器\nCanvas -> 画布\nLayer → 图层\n无效行\n";
        let rows = parse_glossary_rows(raw);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].source, "GPU");
        assert_eq!(rows[0].target, "图形处理器");
        assert_eq!(rows[1].source, "Canvas");
        assert_eq!(rows[2].target, "图层");

        let serialized = serialize_glossary_rows(&rows);
        assert_eq!(parse_glossary_rows(&serialized), rows);
    }

    #[test]
    fn history_pin_cursor_advances_wraps_resets_on_new_top_and_handles_empty() {
        let mut cursor = HistoryPinCursor::default();
        assert_eq!(cursor.pick_next(&[]), None);

        let ids = vec!["h3".to_string(), "h2".to_string(), "h1".to_string()];
        let p1 = cursor.pick_next(&ids).unwrap();
        assert_eq!((p1.id.as_str(), p1.index, p1.wrapped), ("h3", 0, false));
        let p2 = cursor.pick_next(&ids).unwrap();
        assert_eq!((p2.id.as_str(), p2.index, p2.wrapped), ("h2", 1, false));
        let p3 = cursor.pick_next(&ids).unwrap();
        assert_eq!((p3.id.as_str(), p3.index, p3.wrapped), ("h1", 2, false));
        // 回绕到最新项
        let p4 = cursor.pick_next(&ids).unwrap();
        assert_eq!((p4.id.as_str(), p4.index, p4.wrapped), ("h3", 0, true));

        // 有新截图入库（顶部 ID 变化）时自动重置回最新项
        let updated = vec![
            "h4".to_string(),
            "h3".to_string(),
            "h2".to_string(),
            "h1".to_string(),
        ];
        let p5 = cursor.pick_next(&updated).unwrap();
        assert_eq!((p5.id.as_str(), p5.index, p5.wrapped), ("h4", 0, false));

        // 验证 make_valid_pin_id 仅输出白名单字符（不含 '.'）
        let id = make_valid_pin_id("capture.png", 7);
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "pin id must satisfy PinContext::create charset: {id}"
        );
    }

    #[test]
    fn smart_quick_pin_prioritizes_new_clipboard_hash_and_falls_back_to_history() {
        let mut tracker = SmartQuickPinTracker::default();
        let mut cursor = HistoryPinCursor::default();
        let history = vec!["shot-new".to_string(), "shot-old".to_string()];

        // 1. 新剪贴板图片哈希 -> 优先贴剪贴板
        assert_eq!(
            tracker.decide(Some(0xAAA1)),
            SmartQuickPinChoice::PinClipboard(0xAAA1)
        );
        tracker.mark_clipboard_pinned(0xAAA1);

        // 2. 再次按 Ctrl+2 且剪贴板未变 -> 回退历史游标（最新项）
        assert_eq!(
            tracker.decide(Some(0xAAA1)),
            SmartQuickPinChoice::FallbackHistory
        );
        let p1 = cursor.pick_next(&history).unwrap();
        assert_eq!(p1.id, "shot-new");

        // 3. 复制了新纯文本（哈希变化）-> 优先贴剪贴板文本卡片
        assert_eq!(
            tracker.decide(Some(0xBBB2)),
            SmartQuickPinChoice::PinClipboard(0xBBB2)
        );
        tracker.mark_clipboard_pinned(0xBBB2);

        // 4. 再次按 Ctrl+2 -> 回退历史游标（下一项旧图）
        assert_eq!(
            tracker.decide(Some(0xBBB2)),
            SmartQuickPinChoice::FallbackHistory
        );
        let p2 = cursor.pick_next(&history).unwrap();
        assert_eq!(p2.id, "shot-old");

        // 5. 空剪贴板 -> 直接回退历史游标
        assert_eq!(tracker.decide(None), SmartQuickPinChoice::FallbackHistory);
    }
}
