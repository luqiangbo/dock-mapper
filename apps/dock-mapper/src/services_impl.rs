use app_ui::services::{
    CaptureBridge, CapturePatch, GeneralSettingsSnapshot, KeyMapperBridge, LiveStateHub, OcrOutput,
    OcrRecognizedBlock, OpenAiProfileSnapshot, QrDecodedItem, RecordOutputFormat,
    ScancodeMapStatusInfo, SettingsBridge, TranslatedBlockItem, TranslationBridge,
    TranslationLangKind, TranslationProviderKind, TranslationSettingsSnapshot,
    TranslationSettingsUpdate,
};
use ocr_translate::TranslationService;
use ocr_translate::ocr::{OcrService, decode_qr};
use ocr_translate::translation::settings::{Language, Provider, SettingsDraft, SettingsView};
use ocr_translate::translation::{
    TranslationBlock, get_translation_settings, test_translation_service,
    update_translation_settings,
};
use platform_win32::capture::shortcut::{HotkeyBinding, HotkeyService};
use platform_win32::clipboard::config::ClipboardConfig as PlatformClipboardConfig;
use platform_win32::clipboard::listener::{ClipboardSink, current_clipboard_sequence};
use platform_win32::clipboard::quick_paste::QuickPaste;
use platform_win32::events::{AppEvent, ClipboardContent, EventBus};
use platform_win32::input::admin::{self, AdminAction};
use platform_win32::input::key_types::KeyMapping;
use platform_win32::input::scancode_mapper;
use platform_win32::pin::{PinGroup, PinRepository, PinSnapshot};
use platform_win32::taskbar_widget::TaskbarWidgetService;
use platform_win32::taskbar_widget::layout::{
    TaskbarWidgetSpec, WidgetGroupSpec, WidgetItemKind, WidgetMemoryMode,
};
use platform_win32::telemetry::sys_monitor::SysMonitorControl;
use platform_win32::window_style::{autostart_enabled, parse_hotkey_spec, set_autostart};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use storage::clipboard::config::ClipboardConfig as StorageClipboardConfig;
use storage::clipboard::store as clipboard_store;
use storage::pin_archive::PinRecord;
use storage::runtime_logs::{LogLevel, LogSource};
use storage::settings::LocalStorage;

pub const AUTOSTART_APP_NAME: &str = "DockMapper";

/// 将持久化配置中的贴图偏好与自定义颜色格式同步到 `platform-win32` 原生贴图运行时（P01/P05/P06）。
pub fn sync_pin_runtime_globals(cfg: &storage::config::ScreenshotConfig) {
    let mut prefs = cfg.pin_prefs.clone();
    prefs.normalize();
    platform_win32::pin::native_pin::set_pin_toolbar_position(prefs.toolbar_position.as_u8());
    platform_win32::pin::native_pin::set_pin_runtime_prefs(
        platform_win32::pin::native_pin::PinRuntimePrefs {
            default_opacity: prefs.default_opacity,
            default_always_on_top: prefs.default_always_on_top,
            default_copy_original: prefs.default_copy_original,
            default_save_original: prefs.default_save_original,
            window_shadow: prefs.window_shadow,
            wheel_viewport_zoom_content_only: prefs.wheel_viewport_zoom_content_only,
            lock_blocks_drag: prefs.lock_blocks_drag,
            lock_blocks_close: prefs.lock_blocks_close,
        },
    );
    let mut formats = cfg.color_formats.clone();
    storage::color_format::normalize_color_formats(&mut formats);
    platform_win32::pin::pin_loupe::register_pin_color_formatter(move |rgb, idx| {
        let enabled: Vec<&storage::color_format::ColorFormatEntry> =
            formats.iter().filter(|f| f.enabled).collect();
        let count = enabled.len().max(1);
        if let Some(entry) = enabled.get(idx % count) {
            (entry.name.clone(), entry.format_rgb(rgb), count)
        } else {
            (
                "#HEX".into(),
                format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]),
                1,
            )
        }
    });
}

pub fn to_platform_widget_spec(cfg: &storage::config::TaskbarWidgetConfig) -> TaskbarWidgetSpec {
    let normalized = cfg.clone().normalized();
    let map_kind = |k: storage::config::TaskbarWidgetItemKind| match k {
        storage::config::TaskbarWidgetItemKind::Upload => WidgetItemKind::Upload,
        storage::config::TaskbarWidgetItemKind::Download => WidgetItemKind::Download,
        storage::config::TaskbarWidgetItemKind::Cpu => WidgetItemKind::Cpu,
        storage::config::TaskbarWidgetItemKind::Memory => WidgetItemKind::Memory,
        storage::config::TaskbarWidgetItemKind::Gpu => WidgetItemKind::Gpu,
        storage::config::TaskbarWidgetItemKind::Vram => WidgetItemKind::Vram,
        storage::config::TaskbarWidgetItemKind::DiskRead => WidgetItemKind::DiskRead,
        storage::config::TaskbarWidgetItemKind::DiskWrite => WidgetItemKind::DiskWrite,
    };
    let map_mem_mode = |m: storage::config::MemoryDisplayMode| match m {
        storage::config::MemoryDisplayMode::Percent => WidgetMemoryMode::Percent,
        storage::config::MemoryDisplayMode::UsedGb => WidgetMemoryMode::UsedGb,
    };
    let map_visual = |v: storage::config::TaskbarBottomVisual| match v {
        storage::config::TaskbarBottomVisual::None => {
            platform_win32::taskbar_widget::layout::WidgetBottomVisual::None
        }
        storage::config::TaskbarBottomVisual::Bar => {
            platform_win32::taskbar_widget::layout::WidgetBottomVisual::Bar
        }
        storage::config::TaskbarBottomVisual::Sparkline => {
            platform_win32::taskbar_widget::layout::WidgetBottomVisual::Sparkline
        }
    };
    TaskbarWidgetSpec {
        enabled: normalized.enabled,
        groups: normalized
            .groups
            .iter()
            .map(|g| WidgetGroupSpec {
                items: g.items.iter().copied().map(map_kind).collect(),
            })
            .collect(),
        memory_display_mode: map_mem_mode(normalized.memory_display_mode),
        vram_display_mode: map_mem_mode(normalized.vram_display_mode),
        bottom_visual: map_visual(normalized.bottom_visual),
        dim_zero_speed: normalized.dim_zero_speed,
        compact_units: normalized.compact_units,
        single_row_font_size: normalized.single_row_font_size,
        double_row_font_size: normalized.double_row_font_size,
        font_weight: normalized.font_weight,
        group_gap: normalized.group_gap,
        horizontal_offset: normalized.horizontal_offset,
    }
}

/// 将 `platform-win32` 的 `PinRepository` 契约接到 `storage::LocalStorage`（含 `PinArchive::export_image`）。
pub struct StoragePinRepository {
    storage: Arc<LocalStorage>,
}

impl StoragePinRepository {
    pub fn new(storage: Arc<LocalStorage>) -> Self {
        Self { storage }
    }
}

impl PinRepository for StoragePinRepository {
    fn save(&self, snapshot: PinSnapshot) -> Result<(), String> {
        let closed_at = if snapshot.closed {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0)
        } else {
            0
        };
        let record = PinRecord {
            id: snapshot.id,
            closed: snapshot.closed,
            x: snapshot.geometry.x,
            y: snapshot.geometry.y,
            width: snapshot.geometry.width,
            height: snapshot.geometry.height,
            base_width: snapshot.base_width,
            base_height: snapshot.base_height,
            scale: snapshot.geometry.scale,
            sequence: snapshot.geometry.sequence,
            opacity: snapshot.options.opacity,
            locked: snapshot.options.locked,
            passthrough: snapshot.options.passthrough,
            always_on_top: snapshot.options.always_on_top,
            closed_at,
            group_id: None,
        };
        self.storage.pins.save(&record, &snapshot.png)
    }

    fn remove(&self, id: &str) -> Result<(), String> {
        self.storage.pins.remove(id)
    }

    fn image_path(&self, id: &str) -> Result<PathBuf, String> {
        self.storage.pins.export_image(id)
    }

    fn groups(&self) -> Result<Vec<PinGroup>, String> {
        let groups = storage::pin_groups::list_groups_in(&self.storage.database)?;
        let mut out = Vec::with_capacity(groups.len());
        for g in groups {
            let member_pin_ids =
                storage::pin_groups::group_member_ids(&self.storage.database, &g.id)?;
            out.push(PinGroup {
                id: g.id,
                name: g.name,
                color: g.color,
                member_pin_ids,
            });
        }
        Ok(out)
    }

    fn assign_group(&self, id: &str, group: Option<&str>) -> Result<(), String> {
        storage::pin_groups::assign_pin_in(&self.storage.database, id, group)
    }
}

/// 将 `platform-win32::clipboard::listener::ClipboardSink` 接到 `storage::clipboard::store`。
pub fn build_clipboard_sink(
    storage: Arc<LocalStorage>,
    config: Arc<Mutex<StorageClipboardConfig>>,
) -> ClipboardSink {
    let media_dir = storage.root.join("clipboard");
    Arc::new(
        move |content: ClipboardContent| -> Result<Option<String>, String> {
            let cfg = config
                .lock()
                .map_err(|_| "剪贴板配置锁损坏".to_string())?
                .clone();
            match content {
                ClipboardContent::Text(text) => clipboard_store::record_text(
                    &storage.database,
                    &text,
                    None,
                    None,
                    &cfg,
                    &media_dir,
                )
                .map(|opt| opt.map(|item| item.id)),
                ClipboardContent::Image {
                    width,
                    height,
                    rgba,
                } => {
                    let img = image::RgbaImage::from_raw(width, height, rgba)
                        .ok_or_else(|| "剪贴板图像像素长度无效".to_string())?;
                    clipboard_store::record_rgba_image(
                        &storage.database,
                        &media_dir,
                        &img,
                        None,
                        &cfg,
                    )
                    .map(|opt| opt.map(|item| item.id))
                }
            }
        },
    )
}

/// 根据当前 `AppConfig` 构建 4 个全局热键绑定并宽容启动（返回热键服务及冲突告警）。
pub fn build_and_start_hotkeys(
    cfg: &ocr_translate::config::AppConfig,
    events: EventBus,
) -> (Option<HotkeyService>, Vec<String>) {
    let (bindings, mut warnings) = hotkey_bindings(cfg);
    match HotkeyService::start_lenient(bindings, events) {
        Ok((service, failed)) => {
            warnings.extend(failed.into_iter().map(|(_, msg)| msg));
            (Some(service), warnings)
        }
        Err(err) => {
            warnings.push(err);
            (None, warnings)
        }
    }
}

fn hotkey_bindings(cfg: &ocr_translate::config::AppConfig) -> (Vec<HotkeyBinding>, Vec<String>) {
    let mut bindings = Vec::new();
    let mut warnings = Vec::new();

    let mut push_binding =
        |id: i32, name: &str, spec: &str, fallback: Option<&str>, event: AppEvent| {
            let effective = if spec.trim().is_empty() {
                fallback.unwrap_or("")
            } else {
                spec.trim()
            };
            if effective.is_empty() {
                return;
            }
            if let Some((modifiers, key)) = parse_hotkey_spec(effective) {
                bindings.push(HotkeyBinding {
                    id,
                    modifiers,
                    key,
                    event,
                });
            } else {
                warnings.push(format!("{name} 快捷键格式无效：{effective}"));
            }
        };

    push_binding(
        1,
        "快速截图",
        &cfg.screenshot_config.shortcut,
        Some("Control+1"),
        AppEvent::HotkeyScreenshot,
    );
    push_binding(
        2,
        "快速贴图",
        &cfg.screenshot_config.pin_shortcut,
        Some("Control+2"),
        AppEvent::HotkeyQuickPin,
    );
    push_binding(
        3,
        "快捷粘贴",
        &cfg.clipboard.shortcut,
        Some("Control+Shift+U"),
        AppEvent::HotkeyQuickPaste,
    );
    push_binding(
        4,
        "自定义与延时截图",
        &cfg.screenshot_config.custom_shortcut,
        Some("Control+3"),
        AppEvent::HotkeyCustomCapture,
    );
    push_binding(
        5,
        "恢复上次关闭的贴图",
        &cfg.screenshot_config.pin_prefs.restore_pin_shortcut,
        Some("Control+4"),
        AppEvent::HotkeyRestorePin,
    );
    push_binding(
        6,
        "切换贴图分组",
        &cfg.screenshot_config.pin_prefs.switch_group_shortcut,
        Some("Control+5"),
        AppEvent::HotkeySwitchPinGroup,
    );
    push_binding(
        7,
        "切换贴图鼠标穿透",
        &cfg.screenshot_config.pin_prefs.passthrough_shortcut,
        None,
        AppEvent::HotkeyTogglePinPassthrough,
    );

    (bindings, warnings)
}

/// 将 `ocr-translate` 封装为 `app-ui` 的 `CaptureBridge` 窄接口。
pub struct LocalCaptureBridge {
    ocr: Result<Arc<OcrService>, String>,
    translation: Arc<TranslationService>,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl LocalCaptureBridge {
    pub fn new(
        ocr: Result<Arc<OcrService>, String>,
        translation: Arc<TranslationService>,
        runtime: Arc<tokio::runtime::Runtime>,
    ) -> Self {
        Self {
            ocr,
            translation,
            runtime,
        }
    }
}

impl CaptureBridge for LocalCaptureBridge {
    fn recognize_png(&self, png: Vec<u8>) -> Result<OcrOutput, String> {
        let ocr = self
            .ocr
            .as_ref()
            .map_err(|err| format!("PP-OCRv6 服务未就绪：{err}"))?
            .clone();
        let res = self
            .runtime
            .block_on(async move { ocr.recognize(png).await })?;
        Ok(OcrOutput {
            text: res.text,
            blocks: res
                .blocks
                .into_iter()
                .map(|b| OcrRecognizedBlock {
                    text: b.text,
                    confidence: b.confidence,
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                })
                .collect(),
        })
    }

    fn recognize_rgba(&self, image: image::RgbaImage) -> Result<OcrOutput, String> {
        let ocr = self
            .ocr
            .as_ref()
            .map_err(|e| format!("PP-OCRv6 服务未就绪：{e}"))?
            .clone();
        let result = self.runtime.block_on(async move {
            ocr.recognize_image(image::DynamicImage::ImageRgba8(image))
                .await
        })?;
        Ok(OcrOutput {
            text: result.text,
            blocks: result
                .blocks
                .into_iter()
                .map(|b| OcrRecognizedBlock {
                    text: b.text,
                    confidence: b.confidence,
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                })
                .collect(),
        })
    }

    fn translate_blocks(
        &self,
        blocks: Vec<OcrRecognizedBlock>,
        target: TranslationLangKind,
    ) -> Result<Vec<TranslatedBlockItem>, String> {
        let config = self
            .translation
            .config
            .lock()
            .map_err(|_| "翻译配置锁损坏")?
            .translation_config
            .clone();
        let request = blocks
            .iter()
            .enumerate()
            .map(|(id, b)| TranslationBlock {
                id: id as u32,
                text: b.text.clone(),
                fixed_source: None,
            })
            .collect();
        let translated =
            self.runtime
                .block_on(ocr_translate::translation::screenshot::translate(
                    &config,
                    request,
                    map_lang_from_ui(target),
                ))?;
        translated
            .into_iter()
            .map(|item| {
                let original = blocks
                    .get(item.id as usize)
                    .ok_or("译文文字块标识无效，请重试")?;
                Ok(TranslatedBlockItem {
                    rect_px: [original.x, original.y, original.width, original.height],
                    original: item
                        .fixed_source
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| original.text.clone()),
                    translated: item.text,
                })
            })
            .collect()
    }

    fn decode_qr_png(&self, png: &[u8]) -> Result<Vec<QrDecodedItem>, String> {
        self.decode_qr_png_detailed(png).map(|scan| scan.items)
    }

    fn decode_qr_png_detailed(&self, png: &[u8]) -> Result<app_ui::services::QrScanOutput, String> {
        let decoded = decode_qr(png.to_vec())?;
        let width = f64::from(decoded.width.max(1));
        let height = f64::from(decoded.height.max(1));
        let items = decoded
            .codes
            .into_iter()
            .map(|c| QrDecodedItem {
                content: c.content,
                center_x: c.center_x,
                center_y: c.center_y,
                bounds_normalized: [
                    (c.bounds[0] / width) as f32,
                    (c.bounds[1] / height) as f32,
                    (c.bounds[2] / width) as f32,
                    (c.bounds[3] / height) as f32,
                ],
            })
            .collect();
        Ok(app_ui::services::QrScanOutput {
            items,
            failed_candidates: decoded.failed_candidates,
        })
    }
}

/// 将 `ocr-translate` 翻译设置与连通性测试封装为 `app-ui::services::TranslationBridge`。
pub struct LocalTranslationBridge {
    translation: Arc<TranslationService>,
    runtime: Arc<tokio::runtime::Runtime>,
    storage: Arc<LocalStorage>,
    live: Arc<LiveStateHub>,
}

impl LocalTranslationBridge {
    pub fn new(
        translation: Arc<TranslationService>,
        runtime: Arc<tokio::runtime::Runtime>,
        storage: Arc<LocalStorage>,
        live: Arc<LiveStateHub>,
    ) -> Self {
        Self {
            translation,
            runtime,
            storage,
            live,
        }
    }
}

fn map_provider_to_ui(p: Provider) -> TranslationProviderKind {
    match p {
        Provider::Bing => TranslationProviderKind::Bing,
        Provider::Niutrans => TranslationProviderKind::Niutrans,
        Provider::Volcengine => TranslationProviderKind::Volcengine,
        Provider::Aliyun => TranslationProviderKind::Aliyun,
        Provider::Baidu => TranslationProviderKind::Baidu,
        Provider::Deepl => TranslationProviderKind::Deepl,
        Provider::Openai => TranslationProviderKind::Openai,
    }
}

fn map_provider_from_ui(p: TranslationProviderKind) -> Provider {
    match p {
        TranslationProviderKind::Bing => Provider::Bing,
        TranslationProviderKind::Niutrans => Provider::Niutrans,
        TranslationProviderKind::Volcengine => Provider::Volcengine,
        TranslationProviderKind::Aliyun => Provider::Aliyun,
        TranslationProviderKind::Baidu => Provider::Baidu,
        TranslationProviderKind::Deepl => Provider::Deepl,
        TranslationProviderKind::Openai => Provider::Openai,
    }
}

fn map_lang_to_ui(l: Language) -> TranslationLangKind {
    match l {
        Language::Auto => TranslationLangKind::Auto,
        Language::Zh => TranslationLangKind::Zh,
        Language::En => TranslationLangKind::En,
        Language::Ja => TranslationLangKind::Ja,
        Language::Ko => TranslationLangKind::Ko,
    }
}

fn map_lang_from_ui(l: TranslationLangKind) -> Language {
    match l {
        TranslationLangKind::Auto => Language::Auto,
        TranslationLangKind::Zh => Language::Zh,
        TranslationLangKind::En => Language::En,
        TranslationLangKind::Ja => Language::Ja,
        TranslationLangKind::Ko => Language::Ko,
    }
}

fn map_settings_view(v: SettingsView) -> TranslationSettingsSnapshot {
    let openai_profiles = v
        .openai_profiles
        .into_iter()
        .map(|(k, p)| {
            (
                k,
                OpenAiProfileSnapshot {
                    base_url: p.base_url,
                    model: p.model,
                    key_configured: p.key_configured,
                    verified: p.verified,
                },
            )
        })
        .collect();
    TranslationSettingsSnapshot {
        provider: map_provider_to_ui(v.provider),
        source: map_lang_to_ui(v.source),
        target: map_lang_to_ui(v.target),
        deepl_free: v.deepl_free,
        baidu_app_id: v.baidu_app_id,
        volcengine_access_key: v.volcengine_access_key,
        aliyun_access_key_id: v.aliyun_access_key_id,
        openai_base_url: v.openai_base_url,
        openai_model: v.openai_model,
        active_openai_preset: v.active_openai_preset,
        openai_profiles,
        custom_glossary: v.custom_glossary,
        bing_verified: v.bing_verified,
        niutrans_verified: v.niutrans_verified,
        volcengine_verified: v.volcengine_verified,
        aliyun_verified: v.aliyun_verified,
        baidu_verified: v.baidu_verified,
        deepl_verified: v.deepl_verified,
        openai_verified: v.openai_verified,
        niutrans_key_configured: v.niutrans_key_configured,
        volcengine_key_configured: v.volcengine_key_configured,
        aliyun_key_configured: v.aliyun_key_configured,
        baidu_key_configured: v.baidu_key_configured,
        deepl_key_configured: v.deepl_key_configured,
        openai_key_configured: v.openai_key_configured,
        format_warning: v.format_warning,
    }
}

fn map_settings_draft(u: TranslationSettingsUpdate, reset: bool) -> SettingsDraft {
    SettingsDraft {
        reset,
        provider: map_provider_from_ui(u.provider),
        source: map_lang_from_ui(u.source),
        target: map_lang_from_ui(u.target),
        deepl_free: u.deepl_free,
        baidu_app_id: u.baidu_app_id,
        volcengine_access_key: u.volcengine_access_key,
        aliyun_access_key_id: u.aliyun_access_key_id,
        openai_base_url: u.openai_base_url,
        openai_model: u.openai_model,
        openai_preset_id: u.openai_preset_id,
        custom_glossary: u.custom_glossary,
        niutrans_key: u.niutrans_key,
        volcengine_secret_key: u.volcengine_secret_key,
        aliyun_access_key_secret: u.aliyun_access_key_secret,
        baidu_key: u.baidu_key,
        deepl_key: u.deepl_key,
        openai_key: u.openai_key,
    }
}

impl TranslationBridge for LocalTranslationBridge {
    fn get_settings(&self) -> Result<TranslationSettingsSnapshot, String> {
        get_translation_settings(&self.translation).map(map_settings_view)
    }

    fn save_settings(
        &self,
        update: TranslationSettingsUpdate,
    ) -> Result<TranslationSettingsSnapshot, String> {
        let res = update_translation_settings(&self.translation, map_settings_draft(update, false))
            .map(map_settings_view)?;
        self.live.bump_translation();
        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::Settings,
            "已更新翻译与术语表设置",
        );
        Ok(res)
    }

    fn test_connection(
        &self,
        update: TranslationSettingsUpdate,
        sample_text: String,
    ) -> Result<String, String> {
        let state = self.translation.clone();
        let draft = map_settings_draft(update, false);
        let result = self
            .runtime
            .block_on(async move { test_translation_service(&state, draft, sample_text).await })?;
        self.live.bump_translation();
        Ok(result)
    }

    fn reset_settings(&self) -> Result<TranslationSettingsSnapshot, String> {
        let draft = SettingsDraft {
            reset: true,
            provider: Provider::Bing,
            source: Language::Auto,
            target: Language::Zh,
            deepl_free: true,
            baidu_app_id: String::new(),
            volcengine_access_key: String::new(),
            aliyun_access_key_id: String::new(),
            openai_base_url: String::new(),
            openai_model: String::new(),
            openai_preset_id: None,
            custom_glossary: String::new(),
            niutrans_key: None,
            volcengine_secret_key: None,
            aliyun_access_key_secret: None,
            baidu_key: None,
            deepl_key: None,
            openai_key: None,
        };
        let res = update_translation_settings(&self.translation, draft).map(map_settings_view)?;
        self.live.bump_translation();
        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::Settings,
            "已重置翻译设置",
        );
        Ok(res)
    }
}

/// 按键映射与 Windows 注册表 Scancode Map 桥接实现。
pub struct LocalKeyMapperBridge {
    translation: Arc<TranslationService>,
    storage: Arc<LocalStorage>,
    live: Arc<LiveStateHub>,
    pending_restart: AtomicBool,
    cached_scancode: Arc<std::sync::RwLock<Option<Result<ScancodeMapStatusInfo, String>>>>,
}

impl LocalKeyMapperBridge {
    pub fn new(
        translation: Arc<TranslationService>,
        storage: Arc<LocalStorage>,
        live: Arc<LiveStateHub>,
    ) -> Self {
        Self {
            translation,
            storage,
            live,
            pending_restart: AtomicBool::new(false),
            cached_scancode: Arc::new(std::sync::RwLock::new(None)),
        }
    }

    /// 启动阶段在后台线程主动读取当前 Windows `Scancode Map` 注册表状态并缓存。
    pub fn spawn_startup_registry_check(self: &Arc<Self>) {
        let bridge = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("scancode-startup-check".into())
            .spawn(move || {
                let res = bridge.scancode_status();
                match &res {
                    Ok(st) if st.active_in_registry => {
                        let summary = if st.registry_summary.is_empty() {
                            format!("{} 字节", st.registry_bytes)
                        } else {
                            st.registry_summary.join("、")
                        };
                        tracing::info!("启动检测：系统注册表存在 Scancode Map（{summary}）");
                        record_log(
                            &bridge.storage,
                            &bridge.live,
                            LogLevel::Info,
                            LogSource::KeyMapping,
                            &format!("启动检测到系统注册表已有键位映射：{summary}"),
                        );
                    }
                    Ok(_) => {
                        tracing::debug!("启动检测：系统注册表未配置 Scancode Map");
                    }
                    Err(err) => {
                        tracing::warn!("启动检测 Scancode Map 失败：{err}");
                    }
                }
            })
        {
            tracing::warn!("启动 Scancode Map 检查线程失败：{err}");
        }
    }
}

impl KeyMapperBridge for LocalKeyMapperBridge {
    fn load_rules(&self) -> (Vec<KeyMapping>, bool) {
        match self.translation.config.lock() {
            Ok(cfg) => (
                platform_win32::input::key_types::parse_mappings_values(&cfg.key_mappings),
                cfg.key_mapping_enabled,
            ),
            Err(_) => (Vec::new(), false),
        }
    }

    fn save_and_apply(&self, mappings: Vec<KeyMapping>, _enabled: bool) -> Result<(), String> {
        let serialized = platform_win32::input::key_types::serialize_mappings_values(&mappings)?;

        let _guard = self.translation.lock_mutation()?;
        let mut config_guard = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置状态锁损坏".to_string())?;
        let mut next = config_guard.clone();
        next.key_mappings = serialized;
        next.key_mapping_enabled = false;
        self.translation.persist(&next)?;
        *config_guard = next;
        drop(config_guard);

        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::KeyMapping,
            &format!(
                "按键映射本地规则已保存（共 {} 条，纯注册表模式）",
                mappings.len()
            ),
        );
        Ok(())
    }

    fn cached_scancode_status(&self) -> Option<Result<ScancodeMapStatusInfo, String>> {
        self.cached_scancode.read().ok().and_then(|g| g.clone())
    }

    fn scancode_status(&self) -> Result<ScancodeMapStatusInfo, String> {
        let recovery_dir = self.storage.root.join("keyboard-recovery");
        let res = scancode_mapper::inspect_status(&recovery_dir).map(|(raw, backup_available)| {
            let registry_summary = raw
                .as_deref()
                .map(scancode_mapper::decode_summary)
                .unwrap_or_default();
            ScancodeMapStatusInfo {
                active_in_registry: raw.is_some(),
                registry_bytes: raw.as_ref().map_or(0, Vec::len),
                registry_raw: raw,
                registry_summary,
                backup_available,
                pending_restart: self.pending_restart.load(Ordering::Acquire),
                is_elevated: admin::is_elevated(),
            }
        });
        if let Ok(mut guard) = self.cached_scancode.write() {
            *guard = Some(res.clone());
        }
        res
    }

    fn apply_scancode_map(&self, mappings: &[KeyMapping]) -> Result<ScancodeMapStatusInfo, String> {
        let encoded_bytes = scancode_mapper::encode(mappings)?;
        let current = scancode_mapper::read()?;
        let action = AdminAction::ApplyScancodeMap {
            encoded: scancode_mapper::backup_encode(Some(&encoded_bytes))
                .ok_or_else(|| "编码 Scancode Map 失败".to_string())?,
            expected_value: scancode_mapper::backup_encode(current.as_deref()),
        };
        let _status = admin::invoke_helper(action)?;
        self.pending_restart.store(true, Ordering::Release);
        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::KeyMapping,
            "已通过管理员助手写入注册表 Scancode Map",
        );
        self.scancode_status()
    }

    fn restore_scancode_map(&self) -> Result<ScancodeMapStatusInfo, String> {
        let current = scancode_mapper::read()?;
        let action = AdminAction::ClearScancodeMap {
            expected_value: scancode_mapper::backup_encode(current.as_deref()),
        };
        let _status = admin::invoke_helper(action)?;
        self.pending_restart.store(true, Ordering::Release);
        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::KeyMapping,
            "已通过管理员助手清除注册表 Scancode Map",
        );
        self.scancode_status()
    }
}

/// 常规设置持久化、热键热重载、剪贴板防自环回写与遥测采样周期控制桥接。
pub struct LocalSettingsBridge {
    reset_epoch: AtomicU64,
    // 将进程外副作用隔离，测试可使用内存设置而不触碰用户注册表或快捷键。
    read_autostart: fn(&str) -> bool,
    write_autostart: fn(&str, bool) -> Result<(), String>,
    sync_hotkeys: fn(&Self, &ocr_translate::config::AppConfig, &mut Vec<String>),
    translation: Arc<TranslationService>,
    storage: Arc<LocalStorage>,
    storage_clip_cfg: Arc<Mutex<StorageClipboardConfig>>,
    platform_clip_cfg: Arc<Mutex<PlatformClipboardConfig>>,
    self_clipboard_seq: Arc<AtomicU32>,
    minimize_to_tray: Arc<AtomicBool>,
    hotkey_slot: Arc<Mutex<Option<HotkeyService>>>,
    taskbar_widget: Arc<Mutex<Option<TaskbarWidgetService>>>,
    desktop_pet: Option<Arc<crate::desktop_pet_bridge::LocalDesktopPetBridge>>,
    sys_monitor: Arc<SysMonitorControl>,
    telemetry_interval: AtomicU8,
    events: EventBus,
    live: Arc<LiveStateHub>,
}

impl LocalSettingsBridge {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        translation: Arc<TranslationService>,
        storage: Arc<LocalStorage>,
        storage_clip_cfg: Arc<Mutex<StorageClipboardConfig>>,
        platform_clip_cfg: Arc<Mutex<PlatformClipboardConfig>>,
        self_clipboard_seq: Arc<AtomicU32>,
        minimize_to_tray: Arc<AtomicBool>,
        hotkey_slot: Arc<Mutex<Option<HotkeyService>>>,
        taskbar_widget: Arc<Mutex<Option<TaskbarWidgetService>>>,
        desktop_pet: Option<Arc<crate::desktop_pet_bridge::LocalDesktopPetBridge>>,
        sys_monitor: Arc<SysMonitorControl>,
        events: EventBus,
        live: Arc<LiveStateHub>,
    ) -> Self {
        Self {
            translation,
            storage,
            storage_clip_cfg,
            platform_clip_cfg,
            self_clipboard_seq,
            minimize_to_tray,
            hotkey_slot,
            taskbar_widget,
            desktop_pet,
            sys_monitor,
            reset_epoch: AtomicU64::new(0),
            read_autostart: autostart_enabled,
            write_autostart: set_autostart,
            sync_hotkeys: Self::sync_hotkeys,
            telemetry_interval: AtomicU8::new(1),
            events,
            live,
        }
    }

    // 调用方持有 mutation。持久化失败时补偿先前的注册表修改。
    fn commit_settings(
        &self,
        next: &ocr_translate::config::AppConfig,
        reset: bool,
    ) -> Result<Vec<String>, String> {
        let mut current = self.translation.config.lock().map_err(|_| "配置锁损坏")?;
        let old_start = (self.read_autostart)(AUTOSTART_APP_NAME);
        if old_start != next.autostart {
            (self.write_autostart)(AUTOSTART_APP_NAME, next.autostart)?;
        }
        if let Err(err) = self.translation.persist(next) {
            if old_start != next.autostart
                && let Err(rollback) = (self.write_autostart)(AUTOSTART_APP_NAME, old_start)
            {
                return Err(format!("{err}，恢复开机自启失败：{rollback}"));
            }
            return Err(err);
        }
        *current = next.clone();
        if reset {
            self.reset_epoch.fetch_add(1, Ordering::Release);
        }
        drop(current);
        let mut warnings = Vec::new();

        sync_pin_runtime_globals(&next.screenshot_config);
        self.minimize_to_tray
            .store(next.minimize_to_tray, Ordering::Release);
        self.storage.monitor.set_days(next.monitor_retention_days);
        self.sync_taskbar_widget(&next.taskbar_widget);
        if let Some(pet) = &self.desktop_pet {
            if let Err(err) = pet.sync_runtime(&next.desktop_pet) {
                warnings.push(format!("同步桌面宠物状态失败：{err}"));
            }
        }
        if let Ok(mut guard) = self.storage_clip_cfg.lock() {
            *guard = next.clipboard.clone();
        } else {
            warnings.push("剪贴板存储配置锁损坏".into());
        }
        if let Ok(mut guard) = self.platform_clip_cfg.lock() {
            guard.enabled = next.clipboard.enabled;
            guard.record_images = next.clipboard.record_images;
            guard.max_items = next.clipboard.max_items;
            guard.max_age_days = next.clipboard.max_age_days;
            guard.shortcut = next.clipboard.shortcut.clone();
        } else {
            warnings.push("剪贴板监听配置锁损坏".into());
        }
        (self.sync_hotkeys)(self, next, &mut warnings);
        for warning in &warnings {
            record_log(
                &self.storage,
                &self.live,
                LogLevel::Warn,
                LogSource::Settings,
                warning,
            );
        }
        Ok(warnings)
    }

    fn sync_hotkeys(&self, next: &ocr_translate::config::AppConfig, warnings: &mut Vec<String>) {
        if let Ok(mut slot) = self.hotkey_slot.lock() {
            if let Some(service) = slot.as_mut() {
                let (bindings, invalid) = hotkey_bindings(next);
                warnings.extend(invalid);
                match service.reconfigure(bindings) {
                    Ok(failed) => warnings.extend(failed.into_iter().map(|(_, msg)| msg)),
                    Err(err) => warnings.push(err),
                }
            } else {
                let (service, failed) = build_and_start_hotkeys(next, self.events.clone());
                *slot = service;
                warnings.extend(failed);
            }
        } else {
            warnings.push("热键服务锁损坏，未能更新快捷键".into());
        }
    }

    fn sync_taskbar_widget(&self, cfg: &storage::config::TaskbarWidgetConfig) {
        if let Ok(guard) = self.taskbar_widget.lock() {
            if let Some(svc) = guard.as_ref() {
                svc.update_spec(to_platform_widget_spec(cfg));
            }
        }
    }

    fn snapshot_from_config(
        &self,
        cfg: &ocr_translate::config::AppConfig,
    ) -> GeneralSettingsSnapshot {
        let save_directory = cfg
            .screenshot_config
            .save_directory
            .clone()
            .unwrap_or_else(storage::config::default_save_dir);
        let record_format = if cfg.recorder.format.eq_ignore_ascii_case("webp") {
            RecordOutputFormat::AnimatedWebp
        } else if cfg.recorder.format.eq_ignore_ascii_case("gif") {
            RecordOutputFormat::AnimatedGif
        } else {
            RecordOutputFormat::Mp4H264
        };
        GeneralSettingsSnapshot {
            reset_epoch: self.reset_epoch.load(Ordering::Acquire),
            auto_translate_after_ocr: cfg.screenshot_config.auto_translate_after_ocr,
            screenshot_shortcut: if cfg.screenshot_config.shortcut.trim().is_empty() {
                "Control+1".into()
            } else {
                cfg.screenshot_config.shortcut.clone()
            },
            custom_capture_shortcut: if cfg.screenshot_config.custom_shortcut.trim().is_empty() {
                "Control+3".into()
            } else {
                cfg.screenshot_config.custom_shortcut.clone()
            },
            quick_pin_shortcut: if cfg.screenshot_config.pin_shortcut.trim().is_empty() {
                "Control+2".into()
            } else {
                cfg.screenshot_config.pin_shortcut.clone()
            },
            quick_paste_shortcut: cfg.clipboard.shortcut.clone(),
            save_directory,
            file_naming_pattern: cfg.file_naming_pattern,
            record_format,
            record_fps: cfg.recorder.fps.clamp(10, 120),
            record_quality: cfg.recorder.quality.clamp(40.0, 100.0),
            record_mp4: cfg.recorder.mp4,
            record_webp: cfg.recorder.webp,
            record_gif: cfg.recorder.gif,
            record_include_cursor: cfg.recorder.include_cursor,
            record_exclude_toolbar: cfg.recorder.exclude_toolbar_from_capture,
            minimize_to_tray: cfg.minimize_to_tray,
            autostart: (self.read_autostart)(AUTOSTART_APP_NAME),
            theme_mode: if cfg.theme.trim().is_empty() {
                "system".into()
            } else {
                cfg.theme.clone()
            },
            theme_name: if cfg.theme_name.trim().is_empty() {
                "Default".into()
            } else {
                cfg.theme_name.clone()
            },
            light_theme_name: app_ui::themes::resolve_light_theme_name(&cfg.light_theme_name)
                .to_string(),
            dark_theme_name: app_ui::themes::resolve_dark_theme_name(&cfg.dark_theme_name)
                .to_string(),
            appearance: cfg.appearance.clone(),
            ui_font: if cfg.ui_font.trim().is_empty() {
                "Microsoft YaHei UI".into()
            } else {
                cfg.ui_font.clone()
            },
            clipboard_enabled: cfg.clipboard.enabled,
            clipboard_record_images: cfg.clipboard.record_images,
            clipboard_max_items: cfg.clipboard.max_items,
            monitor_retention_days: cfg.monitor_retention_days,
            telemetry_interval_secs: self.telemetry_interval.load(Ordering::Acquire),
            taskbar_widget: cfg.taskbar_widget.clone().normalized(),
            color_formats: {
                let mut formats = cfg.screenshot_config.color_formats.clone();
                storage::color_format::normalize_color_formats(&mut formats);
                formats
            },
            watermark: {
                let mut wm = cfg.screenshot_config.watermark.clone();
                wm.normalize();
                wm
            },
            capture_beautify: {
                let mut b = cfg.screenshot_config.beautify.clone();
                b.normalize();
                b
            },
            capture_behavior: {
                let mut beh = cfg.screenshot_config.behavior.clone();
                beh.normalize();
                beh
            },
            capture_presets: {
                let mut p = cfg.screenshot_config.presets.clone();
                storage::capture_presets::normalize_capture_presets(&mut p);
                p
            },
            crop_region_history: cfg.screenshot_config.crop_region_history.clone(),
            pin_prefs: {
                let mut pp = cfg.screenshot_config.pin_prefs.clone();
                pp.normalize();
                pp
            },
        }
    }

    fn write_clipboard_item_impl(&self, item_id: &str) -> Result<(), String> {
        let (kind, content, _img_path) =
            clipboard_store::read_item_for_copy(&self.storage.database, item_id)?;
        if kind == "image" {
            let media_dir = self.storage.root.join("clipboard");
            let png = clipboard_store::read_image_bytes(
                &self.storage.database,
                &media_dir,
                item_id,
                false,
            )?;
            platform_win32::capture::clipboard::write_png(&png)?;
        } else {
            platform_win32::capture::clipboard::write_text(content)?;
        }
        // 记录本次主动写入的剪贴板序号，避免 ClipboardListener 重复捕获自身写入。
        self.self_clipboard_seq
            .store(current_clipboard_sequence(), Ordering::Release);
        Ok(())
    }
}

impl SettingsBridge for LocalSettingsBridge {
    fn patch_capture(&self, epoch: u64, patch: CapturePatch) -> Result<(), String> {
        let _guard = self.translation.lock_mutation()?;
        if epoch != self.reset_epoch.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut current = self.translation.config.lock().map_err(|_| "配置锁损坏")?;
        let mut capture = current.screenshot_config.clone();
        match patch {
            CapturePatch::Region(region) => {
                let limit = capture.behavior.crop_history_limit;
                storage::capture_presets::push_crop_region_history(
                    &mut capture.crop_region_history,
                    region,
                    limit,
                );
            }
            CapturePatch::Watermark(mut watermark) => {
                watermark.normalize();
                capture.watermark = watermark;
            }
            CapturePatch::Presets(mut presets) => {
                storage::capture_presets::normalize_capture_presets(&mut presets);
                capture.presets = presets;
            }
        }
        self.storage.database.write_module_config("settings.screenshot_config", &capture)?;
        current.screenshot_config = capture;
        Ok(())
    }

    fn load_settings(&self) -> GeneralSettingsSnapshot {
        match self.translation.config.lock() {
            Ok(cfg) => self.snapshot_from_config(&cfg),
            Err(_) => self.snapshot_from_config(&ocr_translate::config::AppConfig::default()),
        }
    }

    fn save_settings(
        &self,
        next_ui: GeneralSettingsSnapshot,
    ) -> Result<(GeneralSettingsSnapshot, Vec<String>), String> {
        let _guard = self.translation.lock_mutation()?;
        let mut next = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置锁损坏")?
            .clone();
        if next_ui.reset_epoch != self.reset_epoch.load(Ordering::Acquire) {
            return Err("设置已重置，请重新编辑".into());
        }

        next.screenshot_config.auto_translate_after_ocr = next_ui.auto_translate_after_ocr;
        next.screenshot_config.shortcut = next_ui.screenshot_shortcut.trim().to_string();
        next.screenshot_config.custom_shortcut = next_ui.custom_capture_shortcut.trim().to_string();
        next.screenshot_config.pin_shortcut = next_ui.quick_pin_shortcut.trim().to_string();
        next.screenshot_config.quick_ocr_shortcut.clear();
        next.screenshot_config.save_directory = Some(next_ui.save_directory.clone());
        next.screenshot_config.color_formats = next_ui.color_formats.clone();
        storage::color_format::normalize_color_formats(&mut next.screenshot_config.color_formats);
        next.screenshot_config.watermark = next_ui.watermark.clone();
        next.screenshot_config.watermark.normalize();
        next.screenshot_config.beautify = next_ui.capture_beautify.clone();
        next.screenshot_config.beautify.normalize();
        next.screenshot_config.behavior = next_ui.capture_behavior.clone();
        next.screenshot_config.behavior.normalize();
        next.screenshot_config.presets = next_ui.capture_presets.clone();
        storage::capture_presets::normalize_capture_presets(&mut next.screenshot_config.presets);
        next.screenshot_config.pin_prefs = next_ui.pin_prefs.clone();
        next.screenshot_config.pin_prefs.normalize();
        if next.screenshot_config.behavior.crop_history_limit == 0 {
            next.screenshot_config.crop_region_history.clear();
        } else if next.screenshot_config.crop_region_history.len()
            > next.screenshot_config.behavior.crop_history_limit
        {
            next.screenshot_config
                .crop_region_history
                .truncate(next.screenshot_config.behavior.crop_history_limit);
        }
        next.monitor_retention_days = storage::monitor::retention_days(next_ui.monitor_retention_days);
        next.file_naming_pattern = next_ui.file_naming_pattern;
        next.recorder.format = match next_ui.record_format {
            RecordOutputFormat::Mp4H264 => "mp4".into(),
            RecordOutputFormat::AnimatedWebp => "webp".into(),
            RecordOutputFormat::AnimatedGif => "gif".into(),
        };
        next.recorder.mp4 = next_ui.record_mp4;
        next.recorder.mp4.normalize(60, 120);
        next.recorder.webp = next_ui.record_webp;
        next.recorder.webp.normalize(15, 60);
        next.recorder.gif = next_ui.record_gif;
        next.recorder.gif.normalize(10, 24);
        let active = match next_ui.record_format {
            RecordOutputFormat::Mp4H264 => next.recorder.mp4,
            RecordOutputFormat::AnimatedWebp => next.recorder.webp,
            RecordOutputFormat::AnimatedGif => next.recorder.gif,
        };
        next.recorder.fps = active.fps;
        next.recorder.quality = active.quality;
        next.recorder.include_cursor = next_ui.record_include_cursor;
        next.recorder.exclude_toolbar_from_capture = next_ui.record_exclude_toolbar;
        next.recorder.shortcut.clear();

        next.clipboard.enabled = next_ui.clipboard_enabled;
        next.clipboard.record_images = next_ui.clipboard_record_images;
        next.clipboard.max_items = next_ui.clipboard_max_items;
        next.clipboard.shortcut = next_ui.quick_paste_shortcut.trim().to_string();
        next.clipboard.normalize();

        next.minimize_to_tray = next_ui.minimize_to_tray;
        next.autostart = next_ui.autostart;
        // Presets and design overrides are owned by save_appearance. Other pages
        // can submit a snapshot taken before the most recent theme change.
        next.ui_font = if next_ui.ui_font.trim().is_empty() {
            "Microsoft YaHei UI".into()
        } else {
            next_ui.ui_font.trim().to_string()
        };
        next.taskbar_widget = next_ui.taskbar_widget.clone().normalized();

        let warnings = self.commit_settings(&next, false)?;

        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::Settings,
            "常规设置已保存并热同步到后台服务",
        );

        Ok((self.snapshot_from_config(&next), warnings))
    }

    fn save_appearance(
        &self,
        theme: Option<String>,
        light_theme_name: Option<String>,
        dark_theme_name: Option<String>,
        font: Option<String>,
        appearance: Option<storage::config::AppearanceOverrides>,
    ) -> Result<GeneralSettingsSnapshot, String> {
        let _guard = self.translation.lock_mutation()?;
        let mut config = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置锁损坏".to_string())?;
        let mut next = config.clone();
        if let Some(theme) = theme {
            next.theme = theme;
        }
        if let Some(light) = light_theme_name {
            next.light_theme_name = app_ui::themes::resolve_light_theme_name(&light).to_string();
        }
        if let Some(dark) = dark_theme_name {
            next.dark_theme_name = app_ui::themes::resolve_dark_theme_name(&dark).to_string();
        }
        if let Some(font) = font {
            next.ui_font = font;
        }
        if let Some(appearance) = appearance {
            next.appearance = appearance.normalized();
        }
        self.translation.persist(&next)?;
        *config = next;
        Ok(self.snapshot_from_config(&config))
    }

    fn save_taskbar_widget(
        &self,
        mut widget_cfg: storage::config::TaskbarWidgetConfig,
    ) -> Result<storage::config::TaskbarWidgetConfig, String> {
        widget_cfg.normalize();
        let _guard = self.translation.lock_mutation()?;
        let mut config = self
            .translation
            .config
            .lock()
            .map_err(|_| "配置锁损坏".to_string())?;
        let mut next = config.clone();
        next.taskbar_widget = widget_cfg.clone();
        self.translation.persist(&next)?;
        *config = next;
        drop(config);

        self.sync_taskbar_widget(&widget_cfg);
        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::Settings,
            &format!(
                "任务栏挂件配置已更新（启用={}，可见项={}）",
                widget_cfg.enabled,
                widget_cfg.active_item_count()
            ),
        );
        Ok(widget_cfg)
    }

    fn reset_defaults(&self) -> Result<(GeneralSettingsSnapshot, Vec<String>), String> {
        let _guard = self.translation.lock_mutation()?;
        let mut defaults = ocr_translate::config::AppConfig::default();
        defaults.screenshot_config.save_directory = Some(storage::config::default_save_dir());
        defaults.file_naming_pattern = storage::config::FileNamingPattern::default();
        defaults.clipboard.normalize();
        defaults.taskbar_widget.normalize();
        defaults.desktop_pet.normalize();

        let warnings = self.commit_settings(&defaults, true)?;
        self.set_telemetry_interval(1);
        self.live.bump_translation();

        record_log(
            &self.storage,
            &self.live,
            LogLevel::Info,
            LogSource::Settings,
            "已一键重置全应用所有设置（含桌面宠物、翻译配置与术语表），保留历史记录",
        );

        Ok((self.snapshot_from_config(&defaults), warnings))
    }

    fn copy_clipboard_item(&self, item_id: &str) -> Result<(), String> {
        self.write_clipboard_item_impl(item_id)
    }

    fn paste_clipboard_item_to_target(
        &self,
        item_id: &str,
        target: &QuickPaste,
    ) -> Result<bool, String> {
        target.paste(|| self.write_clipboard_item_impl(item_id))
    }

    fn set_telemetry_interval(&self, secs: u8) {
        let clamped = secs.clamp(1, 5);
        self.telemetry_interval.store(clamped, Ordering::Release);
        self.sys_monitor.set_interval(clamped);
    }
}

pub fn record_log(
    storage: &LocalStorage,
    live: &LiveStateHub,
    level: LogLevel,
    source: LogSource,
    message: &str,
) {
    if let Err(err) = storage.logs.append(level, source, message) {
        tracing::debug!("写入运行日志表失败：{err}");
    } else {
        live.bump_logs();
    }
}

#[cfg(test)]
#[path = "shell_probe.rs"]
mod shell_probe;

#[cfg(test)]
mod settings_tests {
    use super::*;

    pub(super) fn settings() -> LocalSettingsBridge {
        let db = storage::db::Database::open(std::path::Path::new(":memory:")).unwrap();
        let storage = LocalStorage {
            database: db.clone(),
            history: storage::history::HistoryStore::with_database(PathBuf::new(), db.clone()),
            pins: storage::pin_archive::PinArchive::new(db.clone(), PathBuf::new()).unwrap(),
            logs: storage::runtime_logs::LogStore::new(db.clone()).unwrap(),
            monitor: storage::monitor::MonitorStore::new(db.clone()).unwrap(),
            root: PathBuf::new(),
        };
        let mut bridge = LocalSettingsBridge::new(
            Arc::new(TranslationService::open(db).unwrap()),
            Arc::new(storage),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            None,
            Arc::new(SysMonitorControl::new(1)),
            EventBus::default(),
            Arc::new(LiveStateHub::new(90)),
        );
        bridge.read_autostart = |_| false;
        bridge.write_autostart = |_, _| Err("禁止修改系统启动项".into());
        bridge.sync_hotkeys = |_, _, _| {};
        bridge
    }

    #[test]
    fn stress_reset_and_inflight_capture_writes() {
        let bridge = settings();
        for i in 0..50 {
            let mut old = bridge.load_settings();
            old.pin_prefs.window_shadow = false;
            bridge.save_settings(old.clone()).unwrap();
            assert!(!platform_win32::pin::native_pin::pin_runtime_prefs().window_shadow);
            let region = storage::capture_presets::SavedCropRegion {
                x: i,
                y: 0,
                width: 128,
                height: 96,
            };
            bridge
                .patch_capture(old.reset_epoch, CapturePatch::Region(region))
                .unwrap();
            assert_eq!(bridge.load_settings().crop_region_history, vec![region]);
            let before = ocr_translate::config::load(&bridge.storage.database).unwrap();
            assert_eq!(before.screenshot_config.crop_region_history, vec![region]);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    bridge
                        .patch_capture(old.reset_epoch, CapturePatch::Region(region))
                        .unwrap()
                });
                let (new, warnings) = bridge.reset_defaults().unwrap();
                assert!(warnings.is_empty());
                assert_eq!(new.reset_epoch, old.reset_epoch + 1);
            });
            bridge
                .patch_capture(old.reset_epoch, CapturePatch::Region(region))
                .unwrap();
            assert!(bridge.save_settings(old).is_err());
            assert!(platform_win32::pin::native_pin::pin_runtime_prefs().window_shadow);
            assert!(bridge.load_settings().crop_region_history.is_empty());
            let disk = ocr_translate::config::load(&bridge.storage.database).unwrap();
            assert!(disk.screenshot_config.crop_region_history.is_empty());
            assert!(disk.screenshot_config.pin_prefs.window_shadow);
        }
    }

    #[test]
    fn appearance_save_failure_preserves_last_success() {
        let bridge = settings();
        let saved = bridge.save_appearance(
            Some("dark".into()), None, None, None,
            Some(storage::config::AppearanceOverrides {
                radius: Some(4),
                ..Default::default()
            }),
        ).unwrap();
        // The bridge fixture owns an isolated in-memory SQLite connection.
        bridge.storage.database.lock().unwrap()
            .execute_batch("PRAGMA query_only = ON;").unwrap();
        assert!(bridge.save_appearance(
            Some("light".into()), None, None, None, Some(Default::default()),
        ).is_err());
        let actual = bridge.load_settings();
        assert_eq!(actual.theme_mode, saved.theme_mode);
        assert_eq!(actual.appearance, saved.appearance);
        let disk = ocr_translate::config::load(&bridge.storage.database).unwrap();
        assert_eq!(disk.appearance, saved.appearance);
    }

    #[test]
    fn appearance_save_order() {
        let bridge = settings();
        let stale = bridge.load_settings();
        let appearance = storage::config::AppearanceOverrides {
            radius: Some(4),
            accent: Some("#8040FF".into()),
            density: storage::config::UiDensity::Compact,
        };
        bridge.save_appearance(
            Some("dark".into()), None, None, None, Some(appearance.clone()),
        ).unwrap();
        bridge.save_settings(stale).unwrap();
        let disk = ocr_translate::config::load(&bridge.storage.database).unwrap();
        assert_eq!(disk.theme, "dark");
        assert_eq!(disk.appearance, appearance);
        let reset = bridge.save_appearance(
            Some("system".into()), None, None, None, Some(Default::default()),
        ).unwrap();
        assert_eq!(reset.appearance, Default::default());
        assert_eq!(reset.screenshot_shortcut, disk.screenshot_config.shortcut);
    }

    #[test]
    fn reset_defaults_resets_desktop_pet_and_translation_config() {
        let bridge = settings();
        {
            let mut cfg = bridge.translation.config.lock().unwrap();
            cfg.desktop_pet.enabled = true;
            cfg.desktop_pet.size = 132;
            cfg.desktop_pet.replace_pointer = true;
            cfg.translation_config.custom_glossary = "foo=bar".into();
            cfg.translation_config.openai_key = Some("sk-test".into());
            cfg.taskbar_widget.enabled = !storage::config::TaskbarWidgetConfig::default().enabled;
            bridge.translation.persist(&cfg).unwrap();
        }
        let (_, warnings) = bridge.reset_defaults().unwrap();
        assert!(warnings.is_empty());
        let disk = ocr_translate::config::load(&bridge.storage.database).unwrap();
        assert_eq!(disk.desktop_pet, storage::desktop_pet::DesktopPetConfig::default());
        assert!(disk.translation_config.custom_glossary.is_empty());
        assert!(disk.translation_config.openai_key.is_none());
        assert_eq!(
            disk.taskbar_widget.enabled,
            storage::config::TaskbarWidgetConfig::default().enabled
        );
    }
}
