use crate::components::antd::badge::{BadgeStatus, StatusBadge};
use crate::components::antd::empty_state::EmptyState;
use crate::components::autosave::AutoSaveTracker;
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{
    AppServices, GlossaryRow, TranslationLangKind, TranslationProviderKind,
    TranslationSettingsSnapshot, TranslationSettingsUpdate, parse_glossary_rows,
    serialize_glossary_rows,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, ColorName, IndexPath, Sizable as _, Size, StyledExt as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiProviderSpec {
    pub provider: TranslationProviderKind,
    pub label: &'static str,
    pub quota_badge: &'static str,
    pub summary: &'static str,
    pub console_url: &'static str,
    pub console_label: &'static str,
}

pub const BING_CONSOLE_URL: &str = "https://www.bing.com/translator";
pub const BING_CONSOLE_LABEL: &str = "打开必应翻译网页";
pub const NIUTRANS_CONSOLE_URL: &str = "https://niutrans.com/cloud/account_info/info";
pub const NIUTRANS_CONSOLE_LABEL: &str = "打开小牛翻译控制台";
pub const VOLCENGINE_CONSOLE_URL: &str = "https://console.volcengine.com/iam/keymanage/";
pub const VOLCENGINE_CONSOLE_LABEL: &str = "打开火山引擎密钥管理";
pub const ALIYUN_CONSOLE_URL: &str = "https://ram.console.aliyun.com/manage/ak";
pub const ALIYUN_CONSOLE_LABEL: &str = "打开阿里云 AccessKey 管理";
pub const BAIDU_CONSOLE_URL: &str = "https://fanyi-api.baidu.com/manage/developer";
pub const BAIDU_CONSOLE_LABEL: &str = "打开百度翻译开放平台";
pub const DEEPL_CONSOLE_URL: &str = "https://www.deepl.com/pro-api";
pub const DEEPL_CONSOLE_LABEL: &str = "打开 DeepL API 官网";

pub const API_PROVIDER_SPECS: &[ApiProviderSpec] = &[
    ApiProviderSpec {
        provider: TranslationProviderKind::Bing,
        label: "必应翻译",
        quota_badge: "免 Key",
        summary: "微软 Edge 免费翻译通道，国内直连无需注册与密钥，开箱即用。",
        console_url: BING_CONSOLE_URL,
        console_label: BING_CONSOLE_LABEL,
    },
    ApiProviderSpec {
        provider: TranslationProviderKind::Niutrans,
        label: "小牛翻译",
        quota_badge: "20万/天",
        summary: "每日 20 万字符免费（约 600 万/月），单 API Key 极简接入，支持 450+ 语种。",
        console_url: NIUTRANS_CONSOLE_URL,
        console_label: NIUTRANS_CONSOLE_LABEL,
    },
    ApiProviderSpec {
        provider: TranslationProviderKind::Volcengine,
        label: "火山翻译",
        quota_badge: "200万/月",
        summary: "字节跳动机器翻译，每月 200 万字符免费；建议在费用中心设置低额消费预警。",
        console_url: VOLCENGINE_CONSOLE_URL,
        console_label: VOLCENGINE_CONSOLE_LABEL,
    },
    ApiProviderSpec {
        provider: TranslationProviderKind::Aliyun,
        label: "阿里云翻译",
        quota_badge: "100万/月",
        summary: "阿里云机器翻译通用版，每月 100 万字符免费；建议使用子账号最小权限 AK。",
        console_url: ALIYUN_CONSOLE_URL,
        console_label: ALIYUN_CONSOLE_LABEL,
    },
    ApiProviderSpec {
        provider: TranslationProviderKind::Baidu,
        label: "百度翻译",
        quota_badge: "100万/月",
        summary: "个人认证高级版每月 100 万字符免费（标准版 5 万/月），需开通通用文本翻译。",
        console_url: BAIDU_CONSOLE_URL,
        console_label: BAIDU_CONSOLE_LABEL,
    },
    ApiProviderSpec {
        provider: TranslationProviderKind::Deepl,
        label: "DeepL",
        quota_badge: "50万/月",
        summary: "支持 DeepL API Free（每月 50 万字符，末尾带 :fx）与 Pro，欧美语种准确度高。",
        console_url: DEEPL_CONSOLE_URL,
        console_label: DEEPL_CONSOLE_LABEL,
    },
];

pub fn find_api_provider_spec(provider: TranslationProviderKind) -> Option<&'static ApiProviderSpec> {
    API_PROVIDER_SPECS.iter().find(|s| s.provider == provider)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenAiPresetSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub tag: &'static str,
    pub summary: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub console_url: &'static str,
    pub console_label: &'static str,
}

pub const OPENAI_MODEL_PRESETS: &[OpenAiPresetSpec] = &[
    OpenAiPresetSpec {
        id: "deepseek",
        label: "DeepSeek",
        tag: "性价比",
        summary: "deepseek-chat · 英文文档与技术术语最准，国内直连稳定",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
        console_url: "https://platform.deepseek.com/api_keys",
        console_label: "打开 DeepSeek 控制台",
    },
    OpenAiPresetSpec {
        id: "qwen",
        label: "通义千问",
        tag: "极速",
        summary: "qwen-turbo · 阿里云百炼国内直连，响应极快",
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-turbo",
        console_url: "https://bailian.console.aliyun.com/?apiKey=1",
        console_label: "打开阿里云百炼控制台",
    },
    OpenAiPresetSpec {
        id: "zhipu",
        label: "智谱 BigModel",
        tag: "免费",
        summary: "glm-4-flash · 国内直连免代理，官方免费调用",
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        model: "glm-4-flash",
        console_url: "https://open.bigmodel.cn/usercenter/apikeys",
        console_label: "打开智谱 API 控制台",
    },
    OpenAiPresetSpec {
        id: "siliconflow",
        label: "硅基流动",
        tag: "免费模型",
        summary: "Qwen2.5-7B · 国内多模型聚合，支持免费小模型",
        base_url: "https://api.siliconflow.cn/v1",
        model: "Qwen/Qwen2.5-7B-Instruct",
        console_url: "https://cloud.siliconflow.cn/account/ak",
        console_label: "打开硅基流动控制台",
    },
    OpenAiPresetSpec {
        id: "gemini",
        label: "Google Gemini",
        tag: "海外",
        summary: "gemini-2.5-flash-lite · Google AI Studio OpenAI 兼容端点",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash-lite",
        console_url: "https://aistudio.google.com/apikey",
        console_label: "打开 Google AI Studio",
    },
    OpenAiPresetSpec {
        id: "openrouter",
        label: "OpenRouter",
        tag: "免费通道",
        summary: "openrouter/free · 自动路由免费模型，零成本体验",
        base_url: "https://openrouter.ai/api/v1",
        model: "openrouter/free",
        console_url: "https://openrouter.ai/keys",
        console_label: "打开 OpenRouter Keys",
    },
    OpenAiPresetSpec {
        id: "openai",
        label: "OpenAI",
        tag: "官方",
        summary: "gpt-4o-mini · OpenAI 官方接口",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        console_url: "https://platform.openai.com/api-keys",
        console_label: "打开 OpenAI 控制台",
    },
    OpenAiPresetSpec {
        id: "custom",
        label: "自定义兼容",
        tag: "自定义",
        summary: "任意兼容 /chat/completions 的 HTTPS 云端大模型服务",
        base_url: "",
        model: "",
        console_url: "https://platform.deepseek.com/api_keys",
        console_label: "获取参考 API Key",
    },
];

pub fn find_openai_model_preset(id: &str) -> Option<&'static OpenAiPresetSpec> {
    OPENAI_MODEL_PRESETS.iter().find(|p| p.id == id)
}

pub fn infer_openai_preset_id(base_url: &str) -> &'static str {
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("deepseek") {
        "deepseek"
    } else if lower.contains("dashscope") {
        "qwen"
    } else if lower.contains("open.bigmodel.cn") {
        "zhipu"
    } else if lower.contains("siliconflow.cn") {
        "siliconflow"
    } else if lower.contains("generativelanguage.googleapis.com") {
        "gemini"
    } else if lower.contains("openrouter") {
        "openrouter"
    } else if lower.contains("api.openai.com") {
        "openai"
    } else {
        "custom"
    }
}

/// 返回指定提供商与大模型预设（或 Base URL）对应的官方控制台按钮文案与 URL。
pub fn developer_console_link(
    provider: TranslationProviderKind,
    preset_id: &str,
    base_url: &str,
) -> (&'static str, &'static str) {
    if let Some(spec) = find_api_provider_spec(provider) {
        return (spec.console_label, spec.console_url);
    }
    let preset = find_openai_model_preset(preset_id)
        .filter(|p| p.id != "custom")
        .or_else(|| find_openai_model_preset(infer_openai_preset_id(base_url)))
        .unwrap_or(&OPENAI_MODEL_PRESETS[0]);
    (preset.console_label, preset.console_url)
}

#[derive(Clone, Debug)]
struct LangSelectItem {
    lang: TranslationLangKind,
}

impl SelectItem for LangSelectItem {
    type Value = TranslationLangKind;

    fn title(&self) -> SharedString {
        self.lang.label().into()
    }

    fn value(&self) -> &Self::Value {
        &self.lang
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LongTextSamplePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub suggested_source: TranslationLangKind,
    pub suggested_target: TranslationLangKind,
    pub content: &'static str,
}

pub const LONG_TEXT_SAMPLE_PRESETS: &[LongTextSamplePreset] = &[
    LongTextSamplePreset {
        id: "tech_doc",
        label: "技术文档长段落",
        suggested_source: TranslationLangKind::En,
        suggested_target: TranslationLangKind::Zh,
        content: "DockMapper separates headless vector document editing from GPU presentation. \
Each canvas mutation is committed atomically inside CoreSession, while the background worker \
renders incremental frames using latest-wins coalescing so 4K viewport panning remains responsive.\n\n\
When translating screenshot regions, detected text blocks are converted from physical display \
pixels to logical canvas coordinates before generating editable translation layers.",
    },
    LongTextSamplePreset {
        id: "ui_copy",
        label: "软件界面多行文案",
        suggested_source: TranslationLangKind::En,
        suggested_target: TranslationLangKind::Zh,
        content: "Workspace Settings\n\
• Auto-save active boards before exit\n\
• Hardware-accelerated region recording (MP4 H.264 / Animated WebP)\n\
• Keep mosaic layers strictly beneath all vector annotations\n\
Tip: Press Esc to step back through active overlays before closing.",
    },
    LongTextSamplePreset {
        id: "mixed_error_log",
        label: "中英混排报错日志",
        suggested_source: TranslationLangKind::Auto,
        suggested_target: TranslationLangKind::Zh,
        content: "[WARN] 2026-12-13 10:24:18 media_foundation::sink_writer — Hardware encoder fallback triggered.\n\
Reason: DXGI OutputDuplication returned DXGI_ERROR_ACCESS_LOST after display mode switch (3840x2160 @ 150% DPI).\n\
Action: Re-acquiring D3D11 device manager and 3-slot staging texture ring buffer; 当前已自动重建采集管线，无需重启应用。",
    },
    LongTextSamplePreset {
        id: "ja_feature",
        label: "日语功能说明",
        suggested_source: TranslationLangKind::Ja,
        suggested_target: TranslationLangKind::Zh,
        content: "スクリーンショットの編集モードでは、選択範囲の上下にツールバーが自動的に中央揃えで表示されます。\n\
モザイクやぼかしレイヤーは常に元画像の直上に配置されるため、後から追加した矢印やテキスト注釈が塗りつぶされることはありません。\n\
完了後はクリップボードへのコピー、ピン留め、またはワークベンチでの継続編集をワンクリックで行えます。",
    },
    LongTextSamplePreset {
        id: "ko_dialog",
        label: "韩语日常对话",
        suggested_source: TranslationLangKind::Ko,
        suggested_target: TranslationLangKind::Zh,
        content: "안녕하세요! 방금 공유해 주신 화면 캡처와 번역 결과 잘 확인했습니다.\n\
다크 모드에서도 가독성이 아주 깔끔하고, 긴 문단을 여러 줄로 붙여넣어도 줄바꿈이 그대로 유지되어 읽기 편하네요.\n\
오후 회의 전에 최종 시안만 PNG와 PDF로 내보내서 함께 공유해 주세요.",
    },
];

#[derive(Clone, Debug)]
struct SampleSelectItem {
    idx: usize,
    label: SharedString,
}

impl SelectItem for SampleSelectItem {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.idx
    }
}

/// 一键互换源语言与目标语言（若源语言为自动检测，则将源语言设为原目标语言，目标语言切换为中文或英语）。
pub fn swap_language_pair(
    source: TranslationLangKind,
    target: TranslationLangKind,
) -> (TranslationLangKind, TranslationLangKind) {
    if source == TranslationLangKind::Auto {
        let next_target = if target == TranslationLangKind::Zh {
            TranslationLangKind::En
        } else {
            TranslationLangKind::Zh
        };
        (target, next_target)
    } else {
        (target, source)
    }
}

#[derive(Clone, Debug)]
struct TestRunOutcome {
    elapsed_ms: u128,
    result: Result<String, String>,
}

const KEY_MASK_NIUTRANS: usize = 0;
const KEY_MASK_VOLCENGINE: usize = 1;
const KEY_MASK_ALIYUN: usize = 2;
const KEY_MASK_BAIDU: usize = 3;
const KEY_MASK_DEEPL: usize = 4;
const KEY_MASK_OPENAI: usize = 5;
const MASKED_KEY_SENTINEL: &str = "••••••••••••••••";

fn provider_status_key(provider: TranslationProviderKind, openai_preset: &str) -> String {
    if provider.is_ai() {
        format!("openai:{openai_preset}")
    } else {
        format!("{provider:?}")
    }
}

/// 翻译与术语表设置页：将「翻译 API」与「AI 大模型」明确分栏，支持网格选择、双栏试译与术语表管理。
pub struct TranslationSettingsPage {
    services: AppServices,
    snapshot: TranslationSettingsSnapshot,
    provider: TranslationProviderKind,
    last_api_provider: TranslationProviderKind,
    source_lang: TranslationLangKind,
    target_lang: TranslationLangKind,
    deepl_free: bool,
    editing_config: bool,
    failed_providers: HashSet<String>,
    source_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    target_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    sample_select: Entity<SelectState<SearchableVec<SampleSelectItem>>>,
    niutrans_key: Entity<InputState>,
    volcengine_access_key: Entity<InputState>,
    volcengine_secret_key: Entity<InputState>,
    aliyun_access_key_id: Entity<InputState>,
    aliyun_access_key_secret: Entity<InputState>,
    baidu_app_id: Entity<InputState>,
    baidu_key: Entity<InputState>,
    deepl_key: Entity<InputState>,
    openai_base_url: Entity<InputState>,
    openai_model: Entity<InputState>,
    openai_key: Entity<InputState>,
    active_openai_preset: String,
    openai_drafts: BTreeMap<String, (String, String, String)>,
    test_source_input: Entity<TextareaState>,
    test_result_output: Entity<TextareaState>,
    glossary_rows: Vec<GlossaryRow>,
    glossary_src_input: Entity<InputState>,
    glossary_dst_input: Entity<InputState>,
    editing_glossary_idx: Option<usize>,
    testing: bool,
    keys_visible: [bool; 6],
    tested_config: Option<String>,
    last_test_outcome: Option<TestRunOutcome>,
    autosave: AutoSaveTracker,
    _subs: Vec<Subscription>,
}

impl TranslationSettingsPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = services.translation.get_settings().unwrap_or_else(|err| {
            tracing::warn!("读取翻译设置失败：{err}");
            TranslationSettingsSnapshot {
                provider: TranslationProviderKind::Bing,
                source: TranslationLangKind::Auto,
                target: TranslationLangKind::Zh,
                deepl_free: true,
                baidu_app_id: String::new(),
                volcengine_access_key: String::new(),
                aliyun_access_key_id: String::new(),
                openai_base_url: String::new(),
                openai_model: String::new(),
                active_openai_preset: "deepseek".into(),
                openai_profiles: BTreeMap::new(),
                custom_glossary: String::new(),
                bing_verified: false,
                niutrans_verified: false,
                volcengine_verified: false,
                aliyun_verified: false,
                baidu_verified: false,
                deepl_verified: false,
                openai_verified: false,
                niutrans_key_configured: false,
                volcengine_key_configured: false,
                aliyun_key_configured: false,
                baidu_key_configured: false,
                deepl_key_configured: false,
                openai_key_configured: false,
                format_warning: Some(err),
            }
        });

        let src_items: Vec<LangSelectItem> = TranslationLangKind::SOURCE_ALL
            .iter()
            .copied()
            .map(|lang| LangSelectItem { lang })
            .collect();
        let dst_items: Vec<LangSelectItem> = TranslationLangKind::TARGET_ALL
            .iter()
            .copied()
            .map(|lang| LangSelectItem { lang })
            .collect();

        let src_idx = src_items
            .iter()
            .position(|i| i.lang == snapshot.source)
            .map(IndexPath::new);
        let dst_idx = dst_items
            .iter()
            .position(|i| i.lang == snapshot.target)
            .map(IndexPath::new);

        let source_select =
            cx.new(|cx| SelectState::new(SearchableVec::new(src_items), src_idx, window, cx));
        let target_select =
            cx.new(|cx| SelectState::new(SearchableVec::new(dst_items), dst_idx, window, cx));

        let sample_items: Vec<SampleSelectItem> = LONG_TEXT_SAMPLE_PRESETS
            .iter()
            .enumerate()
            .map(|(idx, preset)| SampleSelectItem {
                idx,
                label: preset.label.into(),
            })
            .collect();
        let sample_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(sample_items),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });

        let mut subs = Vec::new();
        subs.push(
            cx.subscribe_in(&source_select, window, |this, _, ev, _, cx| {
                if let SelectEvent::Confirm(Some(lang)) = ev {
                    this.source_lang = *lang;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&target_select, window, |this, _, ev, _, cx| {
                if let SelectEvent::Confirm(Some(lang)) = ev {
                    this.target_lang = *lang;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&sample_select, window, |this, _, ev, window, cx| {
                if let SelectEvent::Confirm(Some(idx)) = ev {
                    this.apply_sample_preset(*idx, window, cx);
                }
            }),
        );

        let niutrans_key = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入小牛翻译 API Key");
            if snapshot.niutrans_key_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let volcengine_access_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("请输入火山引擎 Access Key ID")
                .default_value(snapshot.volcengine_access_key.clone())
        });
        let volcengine_secret_key = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入火山引擎 Secret Access Key");
            if snapshot.volcengine_key_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let aliyun_access_key_id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("请输入阿里云 AccessKey ID")
                .default_value(snapshot.aliyun_access_key_id.clone())
        });
        let aliyun_access_key_secret = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入阿里云 AccessKey Secret");
            if snapshot.aliyun_key_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let baidu_app_id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("请输入百度开放平台数字 App ID")
                .default_value(snapshot.baidu_app_id.clone())
        });
        let baidu_key = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入百度翻译密钥");
            if snapshot.baidu_key_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let deepl_key = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入 DeepL Auth Key");
            if snapshot.deepl_key_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let active_openai_preset =
            if find_openai_model_preset(&snapshot.active_openai_preset).is_some() {
                snapshot.active_openai_preset.clone()
            } else {
                infer_openai_preset_id(&snapshot.openai_base_url).to_string()
            };
        let initial_preset_spec =
            find_openai_model_preset(&active_openai_preset).unwrap_or(&OPENAI_MODEL_PRESETS[0]);
        let initial_base_url = if !snapshot.openai_base_url.trim().is_empty() {
            snapshot.openai_base_url.clone()
        } else if let Some(p) = snapshot.openai_profiles.get(&active_openai_preset) {
            p.base_url.clone()
        } else {
            initial_preset_spec.base_url.to_string()
        };
        let initial_model = if !snapshot.openai_model.trim().is_empty() {
            snapshot.openai_model.clone()
        } else if let Some(p) = snapshot.openai_profiles.get(&active_openai_preset) {
            p.model.clone()
        } else {
            initial_preset_spec.model.to_string()
        };
        let openai_base_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 https://api.deepseek.com/v1")
                .default_value(initial_base_url)
        });
        let openai_model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 deepseek-chat / qwen-turbo / gpt-4o-mini")
                .default_value(initial_model)
        });
        let initial_openai_configured = snapshot
            .openai_profiles
            .get(&active_openai_preset)
            .map_or(snapshot.openai_key_configured, |p| p.key_configured);
        let openai_key = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .masked(true)
                .placeholder("请输入大模型 API Key");
            if initial_openai_configured {
                s = s.default_value(MASKED_KEY_SENTINEL);
            }
            s
        });
        let test_source_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入或选择预设长文本进行试译…")
                .default_value(LONG_TEXT_SAMPLE_PRESETS[0].content)
        });
        let test_result_output = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("点击「开始试译」后在此展示多行译文…")
        });
        let glossary_src_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("原文术语，如 Canvas"));
        let glossary_dst_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("固定译文，如 画布"));

        for input in [
            &niutrans_key,
            &volcengine_access_key,
            &volcengine_secret_key,
            &aliyun_access_key_id,
            &aliyun_access_key_secret,
            &baidu_app_id,
            &baidu_key,
            &deepl_key,
            &openai_base_url,
            &openai_model,
            &openai_key,
        ] {
            subs.push(cx.subscribe_in(input, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for input in [&glossary_src_input, &glossary_dst_input] {
            subs.push(cx.subscribe(input, |_, _, ev, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        let glossary_rows = parse_glossary_rows(&snapshot.custom_glossary);
        let last_api_provider = if snapshot.provider.is_ai() {
            TranslationProviderKind::Bing
        } else {
            snapshot.provider
        };
        let init_configured = match snapshot.provider {
            TranslationProviderKind::Bing => true,
            TranslationProviderKind::Niutrans => snapshot.niutrans_key_configured,
            TranslationProviderKind::Volcengine => {
                !snapshot.volcengine_access_key.trim().is_empty()
                    && snapshot.volcengine_key_configured
            }
            TranslationProviderKind::Aliyun => {
                !snapshot.aliyun_access_key_id.trim().is_empty() && snapshot.aliyun_key_configured
            }
            TranslationProviderKind::Baidu => {
                !snapshot.baidu_app_id.trim().is_empty() && snapshot.baidu_key_configured
            }
            TranslationProviderKind::Deepl => snapshot.deepl_key_configured,
            TranslationProviderKind::Openai => initial_openai_configured,
        };

        Self {
            services,
            provider: snapshot.provider,
            last_api_provider,
            source_lang: snapshot.source,
            target_lang: snapshot.target,
            deepl_free: snapshot.deepl_free,
            editing_config: !init_configured,
            failed_providers: HashSet::new(),
            snapshot,
            source_select,
            target_select,
            sample_select,
            niutrans_key,
            volcengine_access_key,
            volcengine_secret_key,
            aliyun_access_key_id,
            aliyun_access_key_secret,
            baidu_app_id,
            baidu_key,
            deepl_key,
            openai_base_url,
            openai_model,
            openai_key,
            active_openai_preset,
            openai_drafts: BTreeMap::new(),
            test_source_input,
            test_result_output,
            glossary_rows,
            glossary_src_input,
            glossary_dst_input,
            editing_glossary_idx: None,
            testing: false,
            keys_visible: [false; 6],
            tested_config: None,
            last_test_outcome: None,
            autosave: AutoSaveTracker::default(),
            _subs: subs,
        }
    }

    fn apply_sample_preset(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = LONG_TEXT_SAMPLE_PRESETS.get(idx) else {
            return;
        };
        self.test_source_input
            .update(cx, |ta, cx| ta.set_value(preset.content, window, cx));
        self.source_lang = preset.suggested_source;
        self.target_lang = preset.suggested_target;
        self.source_select.update(cx, |s, cx| {
            s.set_selected_value(&preset.suggested_source, window, cx)
        });
        self.target_select.update(cx, |s, cx| {
            s.set_selected_value(&preset.suggested_target, window, cx)
        });
        cx.notify();
    }

    fn swap_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let (next_src, next_dst) = swap_language_pair(self.source_lang, self.target_lang);
        self.source_lang = next_src;
        self.target_lang = next_dst;
        self.source_select
            .update(cx, |s, cx| s.set_selected_value(&next_src, window, cx));
        self.target_select
            .update(cx, |s, cx| s.set_selected_value(&next_dst, window, cx));
        cx.notify();
    }

    /// 判断左侧「翻译引擎配置」是否有未保存的修改（与术语表、试译区样本切换彻底解耦）。
    fn config_dirty(&self, cx: &Context<Self>) -> bool {
        let update = self.build_update(cx);
        let saved = &self.snapshot;
        if update.provider != saved.provider
            || update.niutrans_key.is_some()
            || update.volcengine_secret_key.is_some()
            || update.aliyun_access_key_secret.is_some()
            || update.baidu_key.is_some()
            || update.deepl_key.is_some()
            || update.openai_key.is_some()
        {
            return true;
        }
        match self.provider {
            TranslationProviderKind::Bing | TranslationProviderKind::Niutrans => false,
            TranslationProviderKind::Volcengine => {
                update.volcengine_access_key.trim() != saved.volcengine_access_key.trim()
            }
            TranslationProviderKind::Aliyun => {
                update.aliyun_access_key_id.trim() != saved.aliyun_access_key_id.trim()
            }
            TranslationProviderKind::Baidu => {
                update.baidu_app_id.trim() != saved.baidu_app_id.trim()
            }
            TranslationProviderKind::Deepl => update.deepl_free != saved.deepl_free,
            TranslationProviderKind::Openai => {
                let preset_spec = find_openai_model_preset(&self.active_openai_preset)
                    .unwrap_or(&OPENAI_MODEL_PRESETS[0]);
                let saved_profile = saved.openai_profiles.get(&self.active_openai_preset);
                let expected_base = saved_profile
                    .map(|p| p.base_url.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(preset_spec.base_url);
                let expected_model = saved_profile
                    .map(|p| p.model.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(preset_spec.model);
                self.active_openai_preset != saved.active_openai_preset
                    || update.openai_base_url.trim().trim_end_matches('/')
                        != expected_base.trim().trim_end_matches('/')
                    || update.openai_model.trim() != expected_model.trim()
            }
        }
    }

    fn discard_config_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let snap = self.snapshot.clone();
        self.sync_from_snapshot(snap, window, cx);
    }

    /// 单独保存术语表变更，不覆盖左侧尚未保存的引擎配置草稿。
    fn persist_glossary_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = &self.snapshot;
        let update = TranslationSettingsUpdate {
            provider: saved.provider,
            source: saved.source,
            target: saved.target,
            deepl_free: saved.deepl_free,
            baidu_app_id: saved.baidu_app_id.clone(),
            volcengine_access_key: saved.volcengine_access_key.clone(),
            aliyun_access_key_id: saved.aliyun_access_key_id.clone(),
            openai_base_url: saved.openai_base_url.clone(),
            openai_model: saved.openai_model.clone(),
            openai_preset_id: Some(saved.active_openai_preset.clone()),
            custom_glossary: serialize_glossary_rows(&self.glossary_rows),
            niutrans_key: None,
            volcengine_secret_key: None,
            aliyun_access_key_secret: None,
            baidu_key: None,
            deepl_key: None,
            openai_key: None,
        };
        match self.services.translation.save_settings(update) {
            Ok(fresh) => {
                self.snapshot.custom_glossary = fresh.custom_glossary;
                window.push_notification(Notification::success("术语表已更新并生效"), cx);
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(format!("术语表保存失败：{err}")),
                    cx,
                );
            }
        }
    }

    /// 清除当前选中提供商已保存的密钥。
    fn clear_current_provider_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let mut update = self.build_update(cx);
        match self.provider {
            TranslationProviderKind::Bing => return,
            TranslationProviderKind::Niutrans => update.niutrans_key = Some(String::new()),
            TranslationProviderKind::Volcengine => {
                update.volcengine_secret_key = Some(String::new())
            }
            TranslationProviderKind::Aliyun => {
                update.aliyun_access_key_secret = Some(String::new())
            }
            TranslationProviderKind::Baidu => update.baidu_key = Some(String::new()),
            TranslationProviderKind::Deepl => update.deepl_key = Some(String::new()),
            TranslationProviderKind::Openai => update.openai_key = Some(String::new()),
        }
        match self.services.translation.save_settings(update) {
            Ok(snap) => {
                self.sync_from_snapshot(snap, window, cx);
                window.push_notification(Notification::info("已清除当前服务的密钥"), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("清除密钥失败：{err}")), cx);
            }
        }
    }

    fn config_fingerprint(&self, cx: &Context<Self>) -> String {
        format!(
            "{:?}|{:?}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.provider,
            self.source_lang,
            self.target_lang,
            self.deepl_free,
            self.niutrans_key.read(cx).value(),
            self.volcengine_access_key.read(cx).value(),
            self.volcengine_secret_key.read(cx).value(),
            self.aliyun_access_key_id.read(cx).value(),
            self.aliyun_access_key_secret.read(cx).value(),
            self.baidu_app_id.read(cx).value(),
            self.baidu_key.read(cx).value(),
            self.deepl_key.read(cx).value(),
            self.openai_base_url.read(cx).value(),
            self.openai_model.read(cx).value(),
            self.openai_key.read(cx).value(),
            serialize_glossary_rows(&self.glossary_rows)
        )
    }

    fn build_update(&self, cx: &Context<Self>) -> TranslationSettingsUpdate {
        let parse_secret = |input: &Entity<InputState>| -> Option<String> {
            let v = input.read(cx).value().trim().to_string();
            if v.is_empty() || v == MASKED_KEY_SENTINEL {
                None
            } else {
                Some(v)
            }
        };
        TranslationSettingsUpdate {
            provider: self.provider,
            source: self.source_lang,
            target: self.target_lang,
            deepl_free: self.deepl_free,
            baidu_app_id: self.baidu_app_id.read(cx).value().to_string(),
            volcengine_access_key: self.volcengine_access_key.read(cx).value().to_string(),
            aliyun_access_key_id: self.aliyun_access_key_id.read(cx).value().to_string(),
            openai_base_url: self.openai_base_url.read(cx).value().to_string(),
            openai_model: self.openai_model.read(cx).value().to_string(),
            openai_preset_id: Some(self.active_openai_preset.clone()),
            custom_glossary: serialize_glossary_rows(&self.glossary_rows),
            niutrans_key: parse_secret(&self.niutrans_key),
            volcengine_secret_key: parse_secret(&self.volcengine_secret_key),
            aliyun_access_key_secret: parse_secret(&self.aliyun_access_key_secret),
            baidu_key: parse_secret(&self.baidu_key),
            deepl_key: parse_secret(&self.deepl_key),
            openai_key: parse_secret(&self.openai_key),
        }
    }

    fn current_provider_configured(&self) -> bool {
        match self.provider {
            TranslationProviderKind::Bing => true,
            TranslationProviderKind::Niutrans => self.snapshot.niutrans_key_configured,
            TranslationProviderKind::Volcengine => {
                !self.snapshot.volcengine_access_key.trim().is_empty()
                    && self.snapshot.volcengine_key_configured
            }
            TranslationProviderKind::Aliyun => {
                !self.snapshot.aliyun_access_key_id.trim().is_empty()
                    && self.snapshot.aliyun_key_configured
            }
            TranslationProviderKind::Baidu => {
                !self.snapshot.baidu_app_id.trim().is_empty() && self.snapshot.baidu_key_configured
            }
            TranslationProviderKind::Deepl => self.snapshot.deepl_key_configured,
            TranslationProviderKind::Openai => self.current_openai_key_configured(),
        }
    }

    fn validate_before_save(&self, cx: &Context<Self>) -> Result<(), String> {
        let non_empty_field = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        match self.provider {
            TranslationProviderKind::Bing => Ok(()),
            TranslationProviderKind::Niutrans => {
                if !non_empty_field(&self.niutrans_key) {
                    return Err("请填写小牛翻译 API Key".into());
                }
                Ok(())
            }
            TranslationProviderKind::Volcengine => {
                if !non_empty_field(&self.volcengine_access_key)
                    || !non_empty_field(&self.volcengine_secret_key)
                {
                    return Err("请填写火山引擎 Access Key ID 与 Secret Access Key".into());
                }
                Ok(())
            }
            TranslationProviderKind::Aliyun => {
                if !non_empty_field(&self.aliyun_access_key_id)
                    || !non_empty_field(&self.aliyun_access_key_secret)
                {
                    return Err("请填写阿里云 AccessKey ID 与 AccessKey Secret".into());
                }
                Ok(())
            }
            TranslationProviderKind::Baidu => {
                if !non_empty_field(&self.baidu_app_id) || !non_empty_field(&self.baidu_key) {
                    return Err("请填写百度翻译 App ID 与密钥".into());
                }
                Ok(())
            }
            TranslationProviderKind::Deepl => {
                if !non_empty_field(&self.deepl_key) {
                    return Err("请填写 DeepL API Key".into());
                }
                Ok(())
            }
            TranslationProviderKind::Openai => {
                if !non_empty_field(&self.openai_base_url)
                    || !non_empty_field(&self.openai_model)
                    || !non_empty_field(&self.openai_key)
                {
                    return Err("请填写 Base URL、模型名称与 API Key".into());
                }
                Ok(())
            }
        }
    }

    fn enter_edit_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing || self.provider == TranslationProviderKind::Bing {
            return;
        }
        self.editing_config = true;
        // 进入编辑态时清空密码占位符，方便直接粘贴新密钥
        let secret_input = match self.provider {
            TranslationProviderKind::Niutrans => Some(&self.niutrans_key),
            TranslationProviderKind::Volcengine => Some(&self.volcengine_secret_key),
            TranslationProviderKind::Aliyun => Some(&self.aliyun_access_key_secret),
            TranslationProviderKind::Baidu => Some(&self.baidu_key),
            TranslationProviderKind::Deepl => Some(&self.deepl_key),
            TranslationProviderKind::Openai => Some(&self.openai_key),
            TranslationProviderKind::Bing => None,
        };
        if let Some(input) = secret_input {
            if input.read(cx).value() == MASKED_KEY_SENTINEL {
                input.update(cx, |i, cx| {
                    i.set_value(String::new(), window, cx);
                    i.set_masked(true, window, cx);
                });
            }
        }
        self.keys_visible = [false; 6];
        cx.notify();
    }

    pub fn reload_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave.reset_saved();
        match self.services.translation.get_settings() {
            Ok(snap) => self.sync_from_snapshot(snap, window, cx),
            Err(err) => window
                .push_notification(Notification::error(format!("读取翻译设置失败：{err}")), cx),
        }
    }

    fn sync_from_snapshot(
        &mut self,
        snap: TranslationSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.provider = snap.provider;
        if !snap.provider.is_ai() {
            self.last_api_provider = snap.provider;
        }
        self.source_lang = snap.source;
        self.target_lang = snap.target;
        self.deepl_free = snap.deepl_free;
        self.glossary_rows = parse_glossary_rows(&snap.custom_glossary);
        self.source_select
            .update(cx, |s, cx| s.set_selected_value(&snap.source, window, cx));
        self.target_select
            .update(cx, |s, cx| s.set_selected_value(&snap.target, window, cx));
        self.baidu_app_id.update(cx, |i, cx| {
            i.set_value(snap.baidu_app_id.clone(), window, cx)
        });
        self.volcengine_access_key.update(cx, |i, cx| {
            i.set_value(snap.volcengine_access_key.clone(), window, cx)
        });
        self.aliyun_access_key_id.update(cx, |i, cx| {
            i.set_value(snap.aliyun_access_key_id.clone(), window, cx)
        });
        let next_preset = if find_openai_model_preset(&snap.active_openai_preset).is_some() {
            snap.active_openai_preset.clone()
        } else {
            infer_openai_preset_id(&snap.openai_base_url).to_string()
        };
        let preset_spec =
            find_openai_model_preset(&next_preset).unwrap_or(&OPENAI_MODEL_PRESETS[0]);
        let next_base = if !snap.openai_base_url.trim().is_empty() {
            snap.openai_base_url.clone()
        } else {
            preset_spec.base_url.to_string()
        };
        let next_model = if !snap.openai_model.trim().is_empty() {
            snap.openai_model.clone()
        } else {
            preset_spec.model.to_string()
        };
        self.active_openai_preset = next_preset;
        self.openai_drafts.clear();
        self.openai_base_url
            .update(cx, |i, cx| i.set_value(next_base, window, cx));
        self.openai_model
            .update(cx, |i, cx| i.set_value(next_model, window, cx));
        let openai_configured = snap
            .openai_profiles
            .get(&self.active_openai_preset)
            .map_or(snap.openai_key_configured, |p| p.key_configured);
        for (secret, configured) in [
            (&self.niutrans_key, snap.niutrans_key_configured),
            (&self.volcengine_secret_key, snap.volcengine_key_configured),
            (&self.aliyun_access_key_secret, snap.aliyun_key_configured),
            (&self.baidu_key, snap.baidu_key_configured),
            (&self.deepl_key, snap.deepl_key_configured),
            (&self.openai_key, openai_configured),
        ] {
            let val = if configured { MASKED_KEY_SENTINEL } else { "" };
            secret.update(cx, |i, cx| {
                i.set_value(val, window, cx);
                i.set_masked(true, window, cx);
            });
        }
        self.glossary_src_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.glossary_dst_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.editing_glossary_idx = None;
        self.last_test_outcome = None;
        self.tested_config = None;
        self.keys_visible = [false; 6];
        self.snapshot = snap;
        self.editing_config = !self.current_provider_configured();
        self.autosave.reset_saved();
        cx.notify();
    }

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        if let Err(msg) = self.validate_before_save(cx) {
            window.push_notification(Notification::warning(msg), cx);
            return;
        }
        let status_key = provider_status_key(self.provider, &self.active_openai_preset);
        let generation = self.autosave.mark_pending();
        match self
            .services
            .translation
            .save_settings(self.build_update(cx))
        {
            Ok(snap) => {
                self.failed_providers.remove(&status_key);
                self.sync_from_snapshot(snap, window, cx);
                self.editing_config = false;
                self.autosave.mark_saved(generation);
                window.push_notification(Notification::success("翻译配置已保存"), cx);
            }
            Err(err) => {
                self.autosave.mark_conflict(generation, err.clone());
                window
                    .push_notification(Notification::error(format!("翻译设置保存失败：{err}")), cx);
            }
        }
        cx.notify();
    }

    fn test_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let update = self.build_update(cx);
        let fingerprint = self.config_fingerprint(cx);
        let sample = self.test_source_input.read(cx).value().to_string();
        if sample.trim().is_empty() {
            window.push_notification(Notification::warning("请先输入或选择试译原文"), cx);
            return;
        }
        let bridge = self.services.translation.clone();
        self.testing = true;
        self.last_test_outcome = None;
        self.test_result_output
            .update(cx, |ta, cx| ta.set_value("", window, cx));
        cx.notify();

        let started = Instant::now();
        let status_key = provider_status_key(self.provider, &self.active_openai_preset);
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { bridge.test_connection(update, sample) })
                .await;
            let elapsed_ms = started.elapsed().as_millis();
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.testing = false;
                if view.config_fingerprint(cx) != fingerprint {
                    view.last_test_outcome = None;
                    cx.notify();
                    return;
                }
                match &res {
                    Ok(translated) => {
                        view.failed_providers.remove(&status_key);
                        view.test_result_output.update(cx, |ta, cx| {
                            ta.set_value(translated.clone(), window, cx);
                        });
                        match view.services.translation.get_settings() {
                            Ok(fresh) => {
                                view.sync_from_snapshot(fresh, window, cx);
                                view.editing_config = false;
                                view.autosave.reset_saved();
                                window.push_notification(
                                    Notification::success(format!(
                                        "试译完成（{elapsed_ms} ms），配置已保存并验证通过"
                                    )),
                                    cx,
                                );
                            }
                            Err(err) => {
                                window.push_notification(
                                    Notification::warning(format!(
                                        "试译成功，但读取保存结果失败：{err}；请重试保存"
                                    )),
                                    cx,
                                );
                            }
                        }
                    }
                    Err(err) => {
                        view.failed_providers.insert(status_key);
                        window.push_notification(
                            Notification::error(format!("连通性测试失败：{err}")),
                            cx,
                        );
                    }
                }
                view.tested_config = Some(view.config_fingerprint(cx));
                view.last_test_outcome = Some(TestRunOutcome {
                    elapsed_ms,
                    result: res,
                });
                cx.notify();
            }) {
                tracing::debug!("翻译测试回写时视图已释放：{err}");
            }
        })
        .detach();
    }

    fn confirm_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("重置翻译与术语表配置")
                .description(
                    "将清空已保存的翻译 API 密钥、接口地址和术语表并恢复默认值。确认继续吗？",
                )
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("确认重置")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        match this.services.translation.reset_settings() {
                            Ok(snap) => {
                                this.sync_from_snapshot(snap, window, cx);
                                this.last_test_outcome = None;
                                window
                                    .push_notification(Notification::success("已重置翻译配置"), cx);
                            }
                            Err(err) => {
                                window.push_notification(
                                    Notification::error(format!("重置失败：{err}")),
                                    cx,
                                );
                            }
                        }
                    });
                    true
                })
        });
    }

    fn add_or_update_glossary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let src = self.glossary_src_input.read(cx).value().trim().to_string();
        let dst = self.glossary_dst_input.read(cx).value().trim().to_string();
        if src.is_empty() || dst.is_empty() {
            window.push_notification(Notification::warning("原文术语与目标译文均不能为空"), cx);
            return;
        }
        if let Some(idx) = self.editing_glossary_idx.take() {
            if let Some(row) = self.glossary_rows.get_mut(idx) {
                row.source = src;
                row.target = dst;
            }
        } else {
            self.glossary_rows.push(GlossaryRow {
                source: src,
                target: dst,
            });
        }
        self.glossary_src_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.glossary_dst_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.persist_glossary_only(window, cx);
        cx.notify();
    }

    fn edit_glossary_row(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let Some(row) = self.glossary_rows.get(idx).cloned() else {
            return;
        };
        self.editing_glossary_idx = Some(idx);
        self.glossary_src_input
            .update(cx, |i, cx| i.set_value(row.source, window, cx));
        self.glossary_dst_input
            .update(cx, |i, cx| i.set_value(row.target, window, cx));
        cx.notify();
    }

    fn delete_glossary_row(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        if idx < self.glossary_rows.len() {
            if self.editing_glossary_idx == Some(idx) {
                self.glossary_src_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.glossary_dst_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
            }
            self.glossary_rows.remove(idx);
            self.editing_glossary_idx = editing_index_after_delete(self.editing_glossary_idx, idx);
            self.persist_glossary_only(window, cx);
            cx.notify();
        }
    }

    fn select_openai_preset(
        &mut self,
        preset_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.testing || self.active_openai_preset == preset_id {
            return;
        }
        let cur_base = self.openai_base_url.read(cx).value().to_string();
        let cur_model = self.openai_model.read(cx).value().to_string();
        let cur_key = self.openai_key.read(cx).value().to_string();
        self.openai_drafts.insert(
            self.active_openai_preset.clone(),
            (cur_base, cur_model, cur_key),
        );

        let (next_base, next_model, next_key, next_configured) =
            if let Some(draft) = self.openai_drafts.get(preset_id).cloned() {
                let configured = self
                    .snapshot
                    .openai_profiles
                    .get(preset_id)
                    .is_some_and(|p| p.key_configured);
                (draft.0, draft.1, draft.2, configured)
            } else if let Some(saved) = self.snapshot.openai_profiles.get(preset_id) {
                let key = if saved.key_configured {
                    MASKED_KEY_SENTINEL.to_string()
                } else {
                    String::new()
                };
                (
                    saved.base_url.clone(),
                    saved.model.clone(),
                    key,
                    saved.key_configured,
                )
            } else if let Some(spec) = find_openai_model_preset(preset_id) {
                (
                    spec.base_url.to_string(),
                    spec.model.to_string(),
                    String::new(),
                    false,
                )
            } else {
                (String::new(), String::new(), String::new(), false)
            };

        self.active_openai_preset = preset_id.to_string();
        self.editing_config = !next_configured;
        self.openai_base_url
            .update(cx, |i, cx| i.set_value(next_base, window, cx));
        self.openai_model
            .update(cx, |i, cx| i.set_value(next_model, window, cx));
        self.openai_key.update(cx, |i, cx| {
            i.set_value(next_key, window, cx);
            i.set_masked(true, window, cx);
        });
        self.keys_visible[KEY_MASK_OPENAI] = false;
        cx.notify();
    }

    fn current_openai_key_configured(&self) -> bool {
        if let Some(p) = self
            .snapshot
            .openai_profiles
            .get(&self.active_openai_preset)
        {
            p.key_configured
        } else {
            self.snapshot.openai_key_configured
                && self.snapshot.active_openai_preset == self.active_openai_preset
        }
    }

    fn open_console_url(&self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = platform_win32::window_style::open_external_url(url) {
            window.push_notification(
                Notification::error(format!("无法打开浏览器链接：{err}")),
                cx,
            );
        }
    }

    fn api_provider_badge_status(&self, p: TranslationProviderKind) -> BadgeStatus {
        let key = provider_status_key(p, "");
        if self.failed_providers.contains(&key) {
            return BadgeStatus::Danger;
        }
        if self.provider_verified(p) {
            return BadgeStatus::Success;
        }
        let configured = match p {
            TranslationProviderKind::Bing => true,
            TranslationProviderKind::Niutrans => self.snapshot.niutrans_key_configured,
            TranslationProviderKind::Volcengine => {
                !self.snapshot.volcengine_access_key.trim().is_empty()
                    && self.snapshot.volcengine_key_configured
            }
            TranslationProviderKind::Aliyun => {
                !self.snapshot.aliyun_access_key_id.trim().is_empty()
                    && self.snapshot.aliyun_key_configured
            }
            TranslationProviderKind::Baidu => {
                !self.snapshot.baidu_app_id.trim().is_empty() && self.snapshot.baidu_key_configured
            }
            TranslationProviderKind::Deepl => self.snapshot.deepl_key_configured,
            TranslationProviderKind::Openai => self.current_openai_key_configured(),
        };
        if configured {
            BadgeStatus::Info
        } else {
            BadgeStatus::Default
        }
    }

    fn openai_preset_badge_status(&self, preset_id: &str) -> BadgeStatus {
        let key = provider_status_key(TranslationProviderKind::Openai, preset_id);
        if self.failed_providers.contains(&key) {
            return BadgeStatus::Danger;
        }
        if let Some(prof) = self.snapshot.openai_profiles.get(preset_id) {
            if prof.verified {
                BadgeStatus::Success
            } else if prof.key_configured {
                BadgeStatus::Info
            } else {
                BadgeStatus::Default
            }
        } else {
            BadgeStatus::Default
        }
    }

    fn provider_verified(&self, p: TranslationProviderKind) -> bool {
        match p {
            TranslationProviderKind::Bing => self.snapshot.bing_verified,
            TranslationProviderKind::Niutrans => self.snapshot.niutrans_verified,
            TranslationProviderKind::Volcengine => self.snapshot.volcengine_verified,
            TranslationProviderKind::Aliyun => self.snapshot.aliyun_verified,
            TranslationProviderKind::Baidu => self.snapshot.baidu_verified,
            TranslationProviderKind::Deepl => self.snapshot.deepl_verified,
            TranslationProviderKind::Openai => self
                .snapshot
                .openai_profiles
                .get(&self.active_openai_preset)
                .map_or(self.snapshot.openai_verified, |prof| prof.verified),
        }
    }

    fn active_engine_badge_text(&self) -> String {
        if self.provider.is_ai() {
            let label = find_openai_model_preset(&self.active_openai_preset)
                .map_or("AI 大模型", |p| p.label);
            format!("AI 模型 · {label}")
        } else {
            format!("翻译 API · {}", self.provider.label())
        }
    }

    fn secret_input(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        configured: bool,
        input: &Entity<InputState>,
        mask_idx: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let visible = self.keys_visible[mask_idx];
        let val = input.read(cx).value();
        let locked = self.testing || !self.editing_config;
        let can_toggle_eye = self.editing_config && !val.is_empty() && val != MASKED_KEY_SENTINEL;
        let target = input.clone();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().text_xs().font_medium().text_color(fg).child(label.into()))
                            .when(configured && !self.editing_config, |el| {
                                el.child(Tag::color(ColorName::Green).small().child("已保存"))
                            }),
                    )
                    .when(configured && self.editing_config, |el| {
                        el.child(
                            Button::new((id, 1usize))
                                .ghost()
                                .danger()
                                .with_size(Size::XSmall)
                                .disabled(self.testing)
                                .label("清除密钥")
                                .tooltip("清空该服务已保存的密钥")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_current_provider_key(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                Input::new(input)
                    .disabled(locked)
                    .when(can_toggle_eye, |inp| {
                        inp.suffix(
                            Button::new(id)
                                .ghost()
                                .with_size(Size::XSmall)
                                .icon(icon(if visible {
                                    ActionIcon::EyeOff
                                } else {
                                    ActionIcon::Eye
                                }))
                                .accessibility_label("切换密钥可见性")
                                .tooltip(if visible { "隐藏密钥" } else { "显示密钥" })
                                .disabled(self.testing)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.testing {
                                        return;
                                    }
                                    this.keys_visible[mask_idx] = !this.keys_visible[mask_idx];
                                    target.update(cx, |i, cx| i.toggle_masked(window, cx));
                                    cx.notify();
                                })),
                        )
                    })
                    .with_size(Size::Small),
            )
    }
}

impl Render for TranslationSettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self
            .tested_config
            .as_ref()
            .is_some_and(|old| *old != self.config_fingerprint(cx))
        {
            self.last_test_outcome = None;
            self.tested_config = None;
        }
        let win_w: f32 = window.viewport_size().width.into();
        let compact = Breakpoint::from_width(win_w).is_compact();
        let wide = win_w >= 1160.0;
        let dirty = self.config_dirty(cx);
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let radius = cx.theme().radius;
        let list_hover = cx.theme().list_hover;
        let list_active = cx.theme().list_active;
        let is_ai_tab = self.provider.is_ai();

        let current_base_url = self.openai_base_url.read(cx).value().to_string();
        let (console_label, console_url) =
            developer_console_link(self.provider, &self.active_openai_preset, &current_base_url);
        let console_link_btn = Button::new("tr-open-console")
            .link()
            .with_size(Size::XSmall)
            .icon(icon(ActionIcon::ExternalLink))
            .label(console_label)
            .tooltip(format!("在系统默认浏览器中打开 {console_url}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_console_url(console_url, window, cx);
            }));

        // 一级引擎模式分栏：翻译 API vs AI 大模型
        let mode_tabs = TabBar::new("tr-engine-mode-tabs")
            .pill()
            .with_size(Size::Small)
            .selected_index(usize::from(is_ai_tab))
            .child(Tab::new().label("翻译 API"))
            .child(Tab::new().label("AI 大模型"))
            .on_click(cx.listener(|this, idx: &usize, _, cx| {
                if this.testing {
                    return;
                }
                match *idx {
                    0 => this.provider = this.last_api_provider,
                    1 => this.provider = TranslationProviderKind::Openai,
                    _ => {}
                }
                this.editing_config = !this.current_provider_configured();
                cx.notify();
            }));

        let status_label = |s: BadgeStatus| -> &'static str {
            match s {
                BadgeStatus::Success => "验证通过",
                BadgeStatus::Info => "已保存，未验证",
                BadgeStatus::Danger => "验证失败",
                BadgeStatus::Warning => "编辑中",
                BadgeStatus::Default => "未配置",
            }
        };

        // 2 列服务商网格选择器（替代混合下拉框）
        let provider_grid = if !is_ai_tab {
            let mut grid = v_flex().gap_2();
            for row_chunk in API_PROVIDER_SPECS.chunks(2) {
                let mut row = h_flex().gap_2().w_full();
                for spec in row_chunk {
                    let selected = self.provider == spec.provider;
                    let is_in_use = self.snapshot.provider == spec.provider;
                    let badge_status = self.api_provider_badge_status(spec.provider);
                    let target_provider = spec.provider;
                    let tip = if is_in_use {
                        format!(
                            "{} · {}（当前使用中）",
                            spec.label,
                            status_label(badge_status)
                        )
                    } else {
                        format!("{} · {}", spec.label, status_label(badge_status))
                    };
                    row = row.child(
                        div()
                            .id(("tr-api-card", target_provider as usize))
                            .flex_1()
                            .min_w_0()
                            .px_2p5()
                            .py_2()
                            .rounded(radius)
                            .border_1()
                            .border_color(if selected { primary } else { border })
                            .bg(if selected {
                                list_active
                            } else {
                                cx.theme().background
                            })
                            .hover(move |s| s.bg(if selected { list_active } else { list_hover }))
                            .cursor_pointer()
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.testing {
                                    return;
                                }
                                this.provider = target_provider;
                                this.last_api_provider = target_provider;
                                this.editing_config = !this.current_provider_configured();
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(StatusBadge::dot(badge_status))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .when(selected, |d| {
                                                        d.font_semibold().text_color(primary)
                                                    })
                                                    .when(!selected, |d| {
                                                        d.font_medium().text_color(fg)
                                                    })
                                                    .truncate()
                                                    .child(spec.label),
                                            ),
                                    )
                                    .child(if is_in_use {
                                        Tag::color(ColorName::Green)
                                            .xsmall()
                                            .child("使用中")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(if selected { primary } else { muted })
                                            .child(spec.quota_badge)
                                            .into_any_element()
                                    }),
                            ),
                    );
                }
                if row_chunk.len() == 1 {
                    row = row.child(div().flex_1());
                }
                grid = grid.child(row);
            }
            grid.into_any_element()
        } else {
            let mut grid = v_flex().gap_2();
            for (row_idx, row_chunk) in OPENAI_MODEL_PRESETS.chunks(2).enumerate() {
                let mut row = h_flex().gap_2().w_full();
                for (col_idx, spec) in row_chunk.iter().enumerate() {
                    let selected = self.active_openai_preset == spec.id;
                    let is_in_use = self.snapshot.provider.is_ai()
                        && self.snapshot.active_openai_preset == spec.id;
                    let badge_status = self.openai_preset_badge_status(spec.id);
                    let preset_id = spec.id;
                    let card_idx = row_idx * 2 + col_idx;
                    let tip = if is_in_use {
                        format!(
                            "{} · {}（当前使用中）",
                            spec.label,
                            status_label(badge_status)
                        )
                    } else {
                        format!("{} · {}", spec.label, status_label(badge_status))
                    };
                    row = row.child(
                        div()
                            .id(("tr-ai-card", card_idx))
                            .flex_1()
                            .min_w_0()
                            .px_2p5()
                            .py_2()
                            .rounded(radius)
                            .border_1()
                            .border_color(if selected { primary } else { border })
                            .bg(if selected {
                                list_active
                            } else {
                                cx.theme().background
                            })
                            .hover(move |s| s.bg(if selected { list_active } else { list_hover }))
                            .cursor_pointer()
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.testing {
                                    return;
                                }
                                this.provider = TranslationProviderKind::Openai;
                                this.select_openai_preset(preset_id, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(StatusBadge::dot(badge_status))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .when(selected, |d| {
                                                        d.font_semibold().text_color(primary)
                                                    })
                                                    .when(!selected, |d| {
                                                        d.font_medium().text_color(fg)
                                                    })
                                                    .truncate()
                                                    .child(spec.label),
                                            ),
                                    )
                                    .child(if is_in_use {
                                        Tag::color(ColorName::Green)
                                            .xsmall()
                                            .child("使用中")
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(if selected { primary } else { muted })
                                            .child(spec.tag)
                                            .into_any_element()
                                    }),
                            ),
                    );
                }
                if row_chunk.len() == 1 {
                    row = row.child(div().flex_1());
                }
                grid = grid.child(row);
            }
            grid.into_any_element()
        };

        // 极简 4 色圆点图例行，帮助用户一眼对应连通与配置状态
        let status_legend = h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .flex_wrap()
            .child(StatusBadge::new(BadgeStatus::Success, "已验证"))
            .child(StatusBadge::new(BadgeStatus::Info, "未验证"))
            .child(StatusBadge::new(BadgeStatus::Danger, "验证失败"))
            .child(StatusBadge::new(BadgeStatus::Default, "未配置"));

        let fields_disabled = self.testing || !self.editing_config;
        let provider_fields = match self.provider {
            TranslationProviderKind::Bing => v_flex()
                .gap_2p5()
                .child(
                    Alert::info(
                        "tr-bing-ready",
                        "必应翻译采用免密免费通道，无需注册或填写 API Key，启用或直接点击右侧「开始试译」即可使用。",
                    )
                    .title("免 Key 开箱即用"),
                )
                .into_any_element(),
            TranslationProviderKind::Niutrans => {
                let spec = find_api_provider_spec(TranslationProviderKind::Niutrans);
                v_flex()
                    .gap_2p5()
                    .when_some(spec, |el, s| {
                        el.child(div().text_xs().text_color(muted).child(s.summary))
                    })
                    .child(self.secret_input(
                        "tr-mask-niutrans",
                        "小牛翻译 API Key",
                        self.snapshot.niutrans_key_configured,
                        &self.niutrans_key,
                        KEY_MASK_NIUTRANS,
                        cx,
                    ))
                    .into_any_element()
            }
            TranslationProviderKind::Volcengine => {
                let spec = find_api_provider_spec(TranslationProviderKind::Volcengine);
                v_flex()
                    .gap_2p5()
                    .when_some(spec, |el, s| {
                        el.child(div().text_xs().text_color(muted).child(s.summary))
                    })
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("Access Key ID"),
                            )
                            .child(
                                Input::new(&self.volcengine_access_key)
                                    .disabled(fields_disabled)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(self.secret_input(
                        "tr-mask-volc",
                        "Secret Access Key",
                        self.snapshot.volcengine_key_configured,
                        &self.volcengine_secret_key,
                        KEY_MASK_VOLCENGINE,
                        cx,
                    ))
                    .into_any_element()
            }
            TranslationProviderKind::Aliyun => {
                let spec = find_api_provider_spec(TranslationProviderKind::Aliyun);
                v_flex()
                    .gap_2p5()
                    .when_some(spec, |el, s| {
                        el.child(div().text_xs().text_color(muted).child(s.summary))
                    })
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("AccessKey ID"),
                            )
                            .child(
                                Input::new(&self.aliyun_access_key_id)
                                    .disabled(fields_disabled)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(self.secret_input(
                        "tr-mask-aliyun",
                        "AccessKey Secret",
                        self.snapshot.aliyun_key_configured,
                        &self.aliyun_access_key_secret,
                        KEY_MASK_ALIYUN,
                        cx,
                    ))
                    .into_any_element()
            }
            TranslationProviderKind::Baidu => {
                let spec = find_api_provider_spec(TranslationProviderKind::Baidu);
                v_flex()
                    .gap_2p5()
                    .when_some(spec, |el, s| {
                        el.child(div().text_xs().text_color(muted).child(s.summary))
                    })
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("百度翻译 App ID"),
                            )
                            .child(
                                Input::new(&self.baidu_app_id)
                                    .disabled(fields_disabled)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(self.secret_input(
                        "tr-mask-baidu",
                        "百度密钥（Secret Key）",
                        self.snapshot.baidu_key_configured,
                        &self.baidu_key,
                        KEY_MASK_BAIDU,
                        cx,
                    ))
                    .into_any_element()
            }
            TranslationProviderKind::Deepl => {
                let spec = find_api_provider_spec(TranslationProviderKind::Deepl);
                v_flex()
                    .gap_2p5()
                    .when_some(spec, |el, s| {
                        el.child(div().text_xs().text_color(muted).child(s.summary))
                    })
                    .child(self.secret_input(
                        "tr-mask-deepl",
                        "DeepL API Key",
                        self.snapshot.deepl_key_configured,
                        &self.deepl_key,
                        KEY_MASK_DEEPL,
                        cx,
                    ))
                    .child(
                        Switch::new("tr-deepl-free")
                            .disabled(fields_disabled)
                            .with_size(Size::Small)
                            .checked(self.deepl_free)
                            .label("使用 DeepL Free API（api-free.deepl.com）")
                            .on_change(cx.listener(|this, val, _, cx| {
                                this.deepl_free = *val;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
            TranslationProviderKind::Openai => {
                let active_spec = find_openai_model_preset(&self.active_openai_preset)
                    .unwrap_or(&OPENAI_MODEL_PRESETS[0]);
                let key_configured = self.current_openai_key_configured();
                v_flex()
                    .gap_2p5()
                    .child(div().text_xs().text_color(muted).child(active_spec.summary))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("OpenAI 兼容接口 Base URL"),
                            )
                            .child(
                                Input::new(&self.openai_base_url)
                                    .disabled(fields_disabled)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("模型名称（Model）"),
                            )
                            .child(
                                Input::new(&self.openai_model)
                                    .disabled(fields_disabled)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(self.secret_input(
                        "tr-mask-openai",
                        "API Key",
                        key_configured,
                        &self.openai_key,
                        KEY_MASK_OPENAI,
                        cx,
                    ))
                    .into_any_element()
            }
        };

        let is_bing = self.provider == TranslationProviderKind::Bing;
        let current_configured = self.current_provider_configured();
        let current_status_key = provider_status_key(self.provider, &self.active_openai_preset);
        let current_failed = self.failed_providers.contains(&current_status_key);
        let is_active_saved_engine = self.provider == self.snapshot.provider
            && (!self.provider.is_ai()
                || self.active_openai_preset == self.snapshot.active_openai_preset);

        let status_tag = if self.editing_config && !is_bing {
            Tag::color(ColorName::Amber).small().child("编辑中")
        } else if current_failed {
            Tag::color(ColorName::Red).small().child("验证失败")
        } else if self.provider_verified(self.provider) {
            Tag::color(ColorName::Green).small().child("验证成功")
        } else if current_configured {
            Tag::color(ColorName::Blue).small().child("未验证")
        } else {
            Tag::color(ColorName::Gray).small().child("未配置")
        };

        let footer_right = if is_bing {
            h_flex().items_center().gap_1p5().child(
                Button::new("tr-save-settings")
                    .with_size(Size::Small)
                    .when(!is_active_saved_engine, |b| b.primary())
                    .disabled(self.testing || is_active_saved_engine)
                    .icon(icon(ActionIcon::Check))
                    .label(if is_active_saved_engine {
                        "当前已启用"
                    } else {
                        "启用必应翻译"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.save_settings(window, cx))),
            )
        } else if self.editing_config {
            h_flex()
                .items_center()
                .gap_1p5()
                .when(current_configured || dirty, |el| {
                    el.child(
                        Button::new("tr-discard-settings")
                            .with_size(Size::Small)
                            .ghost()
                            .disabled(self.testing)
                            .label("取消")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.discard_config_changes(window, cx);
                            })),
                    )
                })
                .child(
                    Button::new("tr-save-settings")
                        .with_size(Size::Small)
                        .primary()
                        .disabled(self.testing)
                        .icon(icon(ActionIcon::Save))
                        .label("保存")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.save_settings(window, cx)),
                        ),
                )
        } else {
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("tr-edit-settings")
                        .with_size(Size::Small)
                        .ghost()
                        .disabled(self.testing)
                        .icon(icon(ActionIcon::Edit))
                        .label("编辑")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.enter_edit_mode(window, cx)),
                        ),
                )
                .child(
                    Button::new("tr-activate-settings")
                        .with_size(Size::Small)
                        .when(!is_active_saved_engine, |b| b.primary())
                        .disabled(self.testing || is_active_saved_engine)
                        .icon(icon(ActionIcon::Check))
                        .label(if is_active_saved_engine {
                            "当前已启用"
                        } else {
                            "设为启用"
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.save_settings(window, cx)),
                        ),
                )
        };

        let config_card = GroupBox::new()
            .id("tr-config_card")
            .fill()
            .min_w_0()
            .bg(cx.theme().tokens.group_box)
            .rounded(radius)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().font_semibold().child("翻译引擎配置"))
                    .child(status_tag),
            )
            .when_some(self.snapshot.format_warning.clone(), |el, warn| {
                el.child(Alert::warning("tr-format-warn", warn).title("配置格式提示"))
            })
            .child(mode_tabs)
            .child(provider_grid)
            .child(status_legend)
            .child(Separator::horizontal())
            .child(provider_fields)
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(console_link_btn)
                    .child(footer_right),
            );

        let src_chars = self.test_source_input.read(cx).value().chars().count();
        let result_entity = self.test_result_output.clone();
        let test_card = GroupBox::new()
            .id("tr-test-card")
            .fill()
            .min_w_0()
            .bg(cx.theme().tokens.group_box)
            .rounded(radius)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_sm().font_semibold().child("试译与连通性测试"))
                            .child(
                                Tag::color(if is_ai_tab {
                                    ColorName::Indigo
                                } else {
                                    ColorName::Blue
                                })
                                .small()
                                .child(self.active_engine_badge_text()),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div().w(px(172.0)).child(
                                    Select::new(&self.sample_select)
                                        .disabled(self.testing)
                                        .with_size(Size::Small)
                                        .placeholder("选择长文本样本"),
                                ),
                            )
                            .child(
                                Button::new("tr-test-btn")
                                    .loading(self.testing)
                                    .icon(icon(ActionIcon::Translation))
                                    .tooltip("使用当前配置试译左侧文本")
                                    .disabled(self.testing)
                                    .with_size(Size::Small)
                                    .primary()
                                    .label(if self.testing {
                                        "试译中…"
                                    } else {
                                        "开始试译"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.test_connection(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .items_end()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_xs().font_medium().text_color(fg).child("源语言"))
                            .child(
                                Select::new(&self.source_select)
                                    .disabled(self.testing)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(
                        Button::new("tr-lang-swap")
                            .ghost()
                            .with_size(Size::Small)
                            .disabled(self.testing)
                            .icon(icon(ActionIcon::Swap))
                            .accessibility_label("互换源语言与目标语言")
                            .tooltip("互换源语言与目标语言")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.swap_languages(window, cx);
                            })),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("目标语言"),
                            )
                            .child(
                                Select::new(&self.target_select)
                                    .disabled(self.testing)
                                    .with_size(Size::Small),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .min_w_0()
                    .items_stretch()
                    .when(compact, |e| e.flex_col())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(muted)
                                            .child("原文"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(format!("{src_chars} 字")),
                                    ),
                            )
                            .child(
                                Textarea::new(&self.test_source_input)
                                    .h(px(340.0))
                                    .with_size(Size::Small)
                                    .disabled(self.testing),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(muted)
                                            .child("译文"),
                                    )
                                    .child(
                                        Clipboard::new("tr-copy-translated")
                                            .with_size(Size::XSmall)
                                            .label("复制译文")
                                            .tooltip("复制右侧全部译文")
                                            .value_fn(move |_, cx| {
                                                result_entity.read(cx).value().clone()
                                            }),
                                    ),
                            )
                            .child(
                                Textarea::new(&self.test_result_output)
                                    .h(px(340.0))
                                    .with_size(Size::Small)
                                    .readonly(true),
                            ),
                    ),
            )
            .when_some(self.last_test_outcome.clone(), |el, out| match out.result {
                Ok(_) => el.child(
                    Alert::success(
                        "tr-test-ok",
                        format!("连接正常，耗时 {} ms", out.elapsed_ms),
                    )
                    .title("连通性测试通过"),
                ),
                Err(err) => el.child(
                    Alert::error(
                        "tr-test-err",
                        format!("{err}（耗时 {} ms）", out.elapsed_ms),
                    )
                    .title("连通性测试失败"),
                ),
            });

        let glossary_table = if self.glossary_rows.is_empty() {
            EmptyState::new(ActionIcon::Translation, "暂无自定义术语")
                .description("添加专有名词对照后立即生效，AI 与块级翻译将优先遵循术语表。")
                .into_any_element()
        } else {
            let mut tbody = TableBody::new();
            for (idx, row) in self.glossary_rows.iter().enumerate() {
                tbody = tbody.child(
                    TableRow::new()
                        .child(TableCell::new().child(row.source.clone()))
                        .child(TableCell::new().child(row.target.clone()))
                        .child(
                            TableCell::new().child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(("gl-edit", idx))
                                            .icon(icon(ActionIcon::Edit))
                                            .tooltip("编辑术语草稿")
                                            .disabled(self.testing)
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .label("编辑")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.edit_glossary_row(idx, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("gl-del", idx))
                                            .icon(icon(ActionIcon::Clear))
                                            .tooltip("从草稿删除术语；保存后落盘")
                                            .disabled(self.testing)
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .danger()
                                            .label("删除")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.delete_glossary_row(idx, window, cx);
                                            })),
                                    ),
                            ),
                        ),
                );
            }
            Table::new()
                .id("translation-glossary-table")
                .with_size(Size::Small)
                .child(
                    TableHeader::new().child(
                        TableRow::new()
                            .child(TableHead::new().child("原文术语"))
                            .child(TableHead::new().child("目标译文"))
                            .child(TableHead::new().child("操作")),
                    ),
                )
                .child(tbody)
                .into_any_element()
        };

        let glossary_card = GroupBox::new()
            .id("tr-glossary_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("自定义术语表"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{} 条术语", self.glossary_rows.len())),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.glossary_src_input)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                    )
                    .child(div().text_xs().text_color(muted).child("→"))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.glossary_dst_input)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                    )
                    .child(
                        Button::new("gl-add-btn")
                            .icon(icon(ActionIcon::Add))
                            .tooltip("添加或更新术语并立即保存生效")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .primary()
                            .label(if self.editing_glossary_idx.is_some() {
                                "更新术语"
                            } else {
                                "添加术语"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_or_update_glossary(window, cx);
                            })),
                    )
                    .when(self.editing_glossary_idx.is_some(), |el| {
                        el.child(
                            Button::new("gl-cancel-edit")
                                .icon(icon(ActionIcon::Close))
                                .tooltip("取消术语编辑")
                                .disabled(self.testing)
                                .with_size(Size::Small)
                                .ghost()
                                .label("取消")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.editing_glossary_idx = None;
                                    this.glossary_src_input
                                        .update(cx, |i, cx| i.set_value(String::new(), window, cx));
                                    this.glossary_dst_input
                                        .update(cx, |i, cx| i.set_value(String::new(), window, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(glossary_table);

        let header_actions = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(Separator::vertical().h(px(18.0)))
            .child(
                Button::new("tr-reset-btn")
                    .with_size(Size::Small)
                    .ghost()
                    .danger()
                    .disabled(self.testing)
                    .icon(icon(ActionIcon::Reset))
                    .label("恢复默认")
                    .tooltip("确认后清空已保存的密钥与术语表")
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_reset(window, cx))),
            )
            .into_any_element();

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(page_header(
                "翻译设置",
                None,
                None,
                None,
                Some(header_actions),
                cx,
            ))
            .child(
                div()
                    .id("translation-page-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .px_6()
                    .py_4()
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_4()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_4()
                                    .items_start()
                                    .when(!wide, |e| e.flex_col().items_stretch())
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .when(wide, |e| e.w(px(404.0)).flex_shrink_0())
                                            .when(!wide, |e| e.w_full())
                                            .child(config_card),
                                    )
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .when(wide, |e| e.flex_1())
                                            .when(!wide, |e| e.w_full())
                                            .child(test_card),
                                    ),
                            )
                            .child(glossary_card),
                    ),
            )
    }
}

fn editing_index_after_delete(editing: Option<usize>, removed: usize) -> Option<usize> {
    editing.and_then(|index| {
        if index == removed {
            None
        } else if index > removed {
            Some(index - 1)
        } else {
            Some(index)
        }
    })
}

#[cfg(test)]
mod index_tests {
    use super::*;

    #[test]
    fn deleting_glossary_row_preserves_edit_target() {
        assert_eq!(editing_index_after_delete(Some(3), 1), Some(2));
        assert_eq!(editing_index_after_delete(Some(1), 1), None);
        assert_eq!(editing_index_after_delete(Some(0), 1), Some(0));
        assert_eq!(editing_index_after_delete(None, 1), None);
    }

    #[test]
    fn language_swap_and_long_text_presets_cover_cjk_and_en() {
        assert_eq!(
            swap_language_pair(TranslationLangKind::En, TranslationLangKind::Zh),
            (TranslationLangKind::Zh, TranslationLangKind::En)
        );
        assert_eq!(
            swap_language_pair(TranslationLangKind::Ja, TranslationLangKind::Ko),
            (TranslationLangKind::Ko, TranslationLangKind::Ja)
        );
        assert_eq!(
            swap_language_pair(TranslationLangKind::Auto, TranslationLangKind::Zh),
            (TranslationLangKind::Zh, TranslationLangKind::En)
        );
        assert_eq!(
            swap_language_pair(TranslationLangKind::Auto, TranslationLangKind::Ja),
            (TranslationLangKind::Ja, TranslationLangKind::Zh)
        );
        assert!(LONG_TEXT_SAMPLE_PRESETS.len() >= 5);
        assert!(
            LONG_TEXT_SAMPLE_PRESETS
                .iter()
                .any(|p| p.suggested_source == TranslationLangKind::Ja)
        );
        assert!(
            LONG_TEXT_SAMPLE_PRESETS
                .iter()
                .any(|p| p.suggested_source == TranslationLangKind::Ko)
        );
        assert!(
            LONG_TEXT_SAMPLE_PRESETS
                .iter()
                .all(|p| p.content.chars().count() >= 60)
        );
    }

    #[test]
    fn openai_presets_and_developer_console_urls_cover_all_providers() {
        let ids: Vec<&str> = OPENAI_MODEL_PRESETS.iter().map(|p| p.id).collect();
        for expected in [
            "deepseek",
            "qwen",
            "zhipu",
            "siliconflow",
            "gemini",
            "openrouter",
            "openai",
            "custom",
        ] {
            assert!(ids.contains(&expected), "missing preset: {expected}");
        }
        assert_eq!(API_PROVIDER_SPECS.len(), 6);
        assert_eq!(
            developer_console_link(TranslationProviderKind::Bing, "", "").1,
            BING_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Niutrans, "", "").1,
            NIUTRANS_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Volcengine, "", "").1,
            VOLCENGINE_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Aliyun, "", "").1,
            ALIYUN_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Baidu, "", "").1,
            BAIDU_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Deepl, "", "").1,
            DEEPL_CONSOLE_URL
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Openai, "deepseek", "").1,
            "https://platform.deepseek.com/api_keys"
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Openai, "qwen", "").1,
            "https://bailian.console.aliyun.com/?apiKey=1"
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Openai, "zhipu", "").1,
            "https://open.bigmodel.cn/usercenter/apikeys"
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Openai, "siliconflow", "").1,
            "https://cloud.siliconflow.cn/account/ak"
        );
        assert_eq!(
            developer_console_link(TranslationProviderKind::Openai, "openai", "").1,
            "https://platform.openai.com/api-keys"
        );
        assert_eq!(
            infer_openai_preset_id("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            "qwen"
        );
        assert_eq!(
            infer_openai_preset_id("https://my.proxy.example/v1"),
            "custom"
        );
    }
}
