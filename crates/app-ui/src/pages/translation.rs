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
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::component::{
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    group_box::{GroupBox, GroupBoxVariants as _},
    separator::Separator,
    tab::{Tab, TabBar},
    tag::Tag,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use std::time::Instant;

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

/// 翻译与术语表设置页：支持 Baidu / DeepL / OpenAI 兼容三类翻译源配置、
/// 中英日韩语言选择与互换、双多行富文本试译与长文本样本预设以及术语表管理。
pub struct TranslationSettingsPage {
    services: AppServices,
    snapshot: TranslationSettingsSnapshot,
    provider: TranslationProviderKind,
    source_lang: TranslationLangKind,
    target_lang: TranslationLangKind,
    deepl_free: bool,
    source_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    target_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    sample_select: Entity<SelectState<SearchableVec<SampleSelectItem>>>,
    baidu_app_id: Entity<InputState>,
    baidu_key: Entity<InputState>,
    deepl_key: Entity<InputState>,
    openai_base_url: Entity<InputState>,
    openai_model: Entity<InputState>,
    openai_key: Entity<InputState>,
    test_source_input: Entity<TextareaState>,
    test_result_output: Entity<TextareaState>,
    glossary_rows: Vec<GlossaryRow>,
    glossary_src_input: Entity<InputState>,
    glossary_dst_input: Entity<InputState>,
    editing_glossary_idx: Option<usize>,
    testing: bool,
    keys_visible: [bool; 3],
    tested_config: Option<String>,
    last_test_outcome: Option<TestRunOutcome>,
    _subs: Vec<Subscription>,
}

impl TranslationSettingsPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = services.translation.get_settings().unwrap_or_else(|err| {
            tracing::warn!("读取翻译设置失败：{err}");
            TranslationSettingsSnapshot {
                provider: TranslationProviderKind::Baidu,
                source: TranslationLangKind::Auto,
                target: TranslationLangKind::Zh,
                deepl_free: true,
                baidu_app_id: String::new(),
                openai_base_url: String::new(),
                openai_model: String::new(),
                custom_glossary: String::new(),
                baidu_verified: false,
                deepl_verified: false,
                openai_verified: false,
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

        let baidu_app_id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("百度开放平台数字 App ID")
                .default_value(snapshot.baidu_app_id.clone())
        });
        let baidu_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(if snapshot.baidu_key_configured {
                    "已配置密钥（留空保持不变）"
                } else {
                    "输入百度翻译密钥"
                })
        });
        let deepl_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(if snapshot.deepl_key_configured {
                    "已配置 API Key（留空保持不变）"
                } else {
                    "输入 DeepL Auth Key"
                })
        });
        let openai_base_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 https://api.openai.com/v1")
                .default_value(snapshot.openai_base_url.clone())
        });
        let openai_model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 gpt-4o-mini / deepseek-chat")
                .default_value(snapshot.openai_model.clone())
        });
        let openai_key = cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(
                if snapshot.openai_key_configured {
                    "已配置 API Key（留空保持不变）"
                } else {
                    "输入 OpenAI 兼容 API Key"
                },
            )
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
            &baidu_app_id,
            &baidu_key,
            &deepl_key,
            &openai_base_url,
            &openai_model,
            &openai_key,
            &glossary_src_input,
            &glossary_dst_input,
        ] {
            subs.push(cx.subscribe(input, |_, _, ev, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        let glossary_rows = parse_glossary_rows(&snapshot.custom_glossary);

        Self {
            services,
            provider: snapshot.provider,
            source_lang: snapshot.source,
            target_lang: snapshot.target,
            deepl_free: snapshot.deepl_free,
            snapshot,
            source_select,
            target_select,
            sample_select,
            baidu_app_id,
            baidu_key,
            deepl_key,
            openai_base_url,
            openai_model,
            openai_key,
            test_source_input,
            test_result_output,
            glossary_rows,
            glossary_src_input,
            glossary_dst_input,
            editing_glossary_idx: None,
            testing: false,
            keys_visible: [false; 3],
            tested_config: None,
            last_test_outcome: None,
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

    fn dirty(&self, cx: &Context<Self>) -> bool {
        let update = self.build_update(cx);
        let saved = &self.snapshot;
        update.provider != saved.provider
            || update.source != saved.source
            || update.target != saved.target
            || update.deepl_free != saved.deepl_free
            || update.baidu_app_id != saved.baidu_app_id
            || update.openai_base_url != saved.openai_base_url
            || update.openai_model != saved.openai_model
            || update.custom_glossary
                != serialize_glossary_rows(&parse_glossary_rows(&saved.custom_glossary))
            || update.baidu_key.is_some()
            || update.deepl_key.is_some()
            || update.openai_key.is_some()
            || !self.glossary_src_input.read(cx).value().trim().is_empty()
            || !self.glossary_dst_input.read(cx).value().trim().is_empty()
    }

    fn config_fingerprint(&self, cx: &Context<Self>) -> String {
        format!(
            "{:?}|{:?}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.provider,
            self.source_lang,
            self.target_lang,
            self.deepl_free,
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
        let non_empty = |input: &Entity<InputState>| -> Option<String> {
            let v = input.read(cx).value().trim().to_string();
            if v.is_empty() { None } else { Some(v) }
        };
        TranslationSettingsUpdate {
            provider: self.provider,
            source: self.source_lang,
            target: self.target_lang,
            deepl_free: self.deepl_free,
            baidu_app_id: self.baidu_app_id.read(cx).value().to_string(),
            openai_base_url: self.openai_base_url.read(cx).value().to_string(),
            openai_model: self.openai_model.read(cx).value().to_string(),
            custom_glossary: serialize_glossary_rows(&self.glossary_rows),
            baidu_key: non_empty(&self.baidu_key),
            deepl_key: non_empty(&self.deepl_key),
            openai_key: non_empty(&self.openai_key),
        }
    }

    pub fn reload_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(snap) = self.services.translation.get_settings() {
            self.sync_from_snapshot(snap, window, cx);
        }
    }

    fn sync_from_snapshot(
        &mut self,
        snap: TranslationSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.provider = snap.provider;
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
        self.openai_base_url.update(cx, |i, cx| {
            i.set_value(snap.openai_base_url.clone(), window, cx)
        });
        self.openai_model.update(cx, |i, cx| {
            i.set_value(snap.openai_model.clone(), window, cx)
        });
        self.baidu_key
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.deepl_key
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.openai_key
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        self.glossary_src_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.glossary_dst_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.editing_glossary_idx = None;
        self.last_test_outcome = None;
        self.tested_config = None;
        self.keys_visible = [false; 3];
        for input in [&self.baidu_key, &self.deepl_key, &self.openai_key] {
            input.update(cx, |i, cx| i.set_masked(true, window, cx));
        }
        self.snapshot = snap;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let src = self.glossary_src_input.read(cx).value().trim().to_string();
        let dst = self.glossary_dst_input.read(cx).value().trim().to_string();
        if !src.is_empty() || !dst.is_empty() {
            if src.is_empty() || dst.is_empty() {
                window.push_notification(
                    Notification::warning("请补全术语原文与译文，或取消术语编辑"),
                    cx,
                );
                return;
            }
            self.add_or_update_glossary(window, cx);
        }
        let update = self.build_update(cx);
        match self.services.translation.save_settings(update) {
            Ok(snap) => {
                self.sync_from_snapshot(snap, window, cx);
                window.push_notification(Notification::success("翻译与术语表设置已保存"), cx);
            }
            Err(err) => {
                window
                    .push_notification(Notification::error(format!("保存翻译设置失败：{err}")), cx);
            }
        }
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
                        view.test_result_output.update(cx, |ta, cx| {
                            ta.set_value(translated.clone(), window, cx);
                        });
                        window.push_notification(
                            Notification::success(format!("试译完成（{elapsed_ms} ms）")),
                            cx,
                        );
                    }
                    Err(err) => {
                        window.push_notification(
                            Notification::error(format!("连通性测试失败：{err}")),
                            cx,
                        );
                    }
                }
                view.tested_config = Some(fingerprint);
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
            cx.notify();
        }
    }

    fn provider_verified(&self, p: TranslationProviderKind) -> bool {
        match p {
            TranslationProviderKind::Baidu => self.snapshot.baidu_verified,
            TranslationProviderKind::Deepl => self.snapshot.deepl_verified,
            TranslationProviderKind::Openai => self.snapshot.openai_verified,
        }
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
        let expanded = win_w >= 1280.0;
        let dirty = self.dirty(cx);
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        let provider_bar = TabBar::new("tr-providers")
            .pill()
            .with_size(Size::Small)
            .selected_index(
                TranslationProviderKind::ALL
                    .iter()
                    .position(|p| *p == self.provider)
                    .unwrap_or(0),
            )
            .children(
                TranslationProviderKind::ALL
                    .iter()
                    .map(|p| Tab::new().label(p.label()).disabled(self.testing)),
            )
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                if !this.testing {
                    this.provider = TranslationProviderKind::ALL[*index];
                    cx.notify();
                }
            }));

        let provider_fields = match self.provider {
            TranslationProviderKind::Baidu => v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().font_medium().text_color(fg).child("百度翻译 App ID"))
                        .child(
                            Input::new(&self.baidu_app_id)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().font_medium().text_color(fg).child(
                            if self.snapshot.baidu_key_configured {
                                "百度密钥（已配置，留空保持不变）"
                            } else {
                                "百度密钥（Secret Key）"
                            },
                        ))
                        .child(
                            Input::new(&self.baidu_key)
                                .disabled(self.testing)
                                .suffix(
                                    Button::new("tr-mask-0")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .icon(icon(if self.keys_visible[0] {
                                            ActionIcon::EyeOff
                                        } else {
                                            ActionIcon::Eye
                                        }))
                                        .accessibility_label("切换密钥可见性")
                                        .tooltip(if self.keys_visible[0] {
                                            "隐藏密钥"
                                        } else {
                                            "显示密钥"
                                        })
                                        .disabled(self.testing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.testing {
                                                return;
                                            }
                                            this.keys_visible[0] = !this.keys_visible[0];
                                            this.baidu_key
                                                .update(cx, |i, cx| i.toggle_masked(window, cx));
                                            cx.notify();
                                        })),
                                )
                                .with_size(Size::Small),
                        ),
                )
                .into_any_element(),
            TranslationProviderKind::Deepl => v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().font_medium().text_color(fg).child(
                            if self.snapshot.deepl_key_configured {
                                "DeepL API Key（已配置，留空保持不变）"
                            } else {
                                "DeepL API Key"
                            },
                        ))
                        .child(
                            Input::new(&self.deepl_key)
                                .disabled(self.testing)
                                .suffix(
                                    Button::new("tr-mask-1")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .icon(icon(if self.keys_visible[1] {
                                            ActionIcon::EyeOff
                                        } else {
                                            ActionIcon::Eye
                                        }))
                                        .accessibility_label("切换密钥可见性")
                                        .tooltip(if self.keys_visible[1] {
                                            "隐藏密钥"
                                        } else {
                                            "显示密钥"
                                        })
                                        .disabled(self.testing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.testing {
                                                return;
                                            }
                                            this.keys_visible[1] = !this.keys_visible[1];
                                            this.deepl_key
                                                .update(cx, |i, cx| i.toggle_masked(window, cx));
                                            cx.notify();
                                        })),
                                )
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    Switch::new("tr-deepl-free")
                        .disabled(self.testing)
                        .with_size(Size::Small)
                        .checked(self.deepl_free)
                        .label("使用 DeepL Free API（api-free.deepl.com）")
                        .on_change(cx.listener(|this, val, _, cx| {
                            this.deepl_free = *val;
                            cx.notify();
                        })),
                )
                .into_any_element(),
            TranslationProviderKind::Openai => v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(fg)
                                .child("OpenAI 兼容接口 Base URL"),
                        )
                        .child(
                            Input::new(&self.openai_base_url)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().font_medium().text_color(fg).child("模型名称（Model）"))
                        .child(
                            Input::new(&self.openai_model)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().font_medium().text_color(fg).child(
                            if self.snapshot.openai_key_configured {
                                "API Key（已配置，留空保持不变）"
                            } else {
                                "API Key"
                            },
                        ))
                        .child(
                            Input::new(&self.openai_key)
                                .disabled(self.testing)
                                .suffix(
                                    Button::new("tr-mask-2")
                                        .ghost()
                                        .with_size(Size::XSmall)
                                        .icon(icon(if self.keys_visible[2] {
                                            ActionIcon::EyeOff
                                        } else {
                                            ActionIcon::Eye
                                        }))
                                        .accessibility_label("切换密钥可见性")
                                        .tooltip(if self.keys_visible[2] {
                                            "隐藏密钥"
                                        } else {
                                            "显示密钥"
                                        })
                                        .disabled(self.testing)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.testing {
                                                return;
                                            }
                                            this.keys_visible[2] = !this.keys_visible[2];
                                            this.openai_key
                                                .update(cx, |i, cx| i.toggle_masked(window, cx));
                                            cx.notify();
                                        })),
                                )
                                .with_size(Size::Small),
                        ),
                )
                .into_any_element(),
        };

        let config_card = GroupBox::new()
            .id("tr-config_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().font_semibold().child("翻译服务与语言"))
                    .child(if self.provider_verified(self.provider) && !dirty {
                        Tag::success().small().child("已验证")
                    } else {
                        Tag::warning().small().child("未验证")
                    }),
            )
            .when_some(self.snapshot.format_warning.clone(), |el, warn| {
                el.child(Alert::warning("tr-format-warn", warn).title("配置格式提示"))
            })
            .child(provider_bar)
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
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("源语言"))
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
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("目标语言"))
                            .child(
                                Select::new(&self.target_select)
                                    .disabled(self.testing)
                                    .with_size(Size::Small),
                            ),
                    ),
            )
            .child(provider_fields);

        let src_chars = self.test_source_input.read(cx).value().chars().count();
        let result_entity = self.test_result_output.clone();
        let test_card = GroupBox::new()
            .id("tr-test-card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(div().text_sm().font_semibold().child("试译与连通性测试"))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div().w(px(184.0)).child(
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
                                    .label(if self.testing { "试译中…" } else { "开始试译" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.test_connection(window, cx);
                                    })),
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
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_xs().font_medium().text_color(muted).child("原文"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(format!("{src_chars} 字")),
                                    ),
                            )
                            .child(
                                Textarea::new(&self.test_source_input)
                                    .h(px(164.0))
                                    .with_size(Size::Small)
                                    .disabled(self.testing),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(div().text_xs().font_medium().text_color(muted).child("译文"))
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
                                    .h(px(164.0))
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
                    Alert::error("tr-test-err", format!("{err}（耗时 {} ms）", out.elapsed_ms))
                        .title("连通性测试失败"),
                ),
            });

        let glossary_table = if self.glossary_rows.is_empty() {
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("暂无自定义术语"))
                        .description(
                            EmptyDescription::new().child(
                                "添加专有名词对照后点击顶部「保存设置」，块级翻译将优先遵循术语表。",
                            ),
                        ),
                )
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
                            .child("自定义术语表（草稿，点击「保存设置」后生效）"),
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
                            .tooltip("添加或更新术语草稿；点击顶部「保存设置」后落盘")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .primary()
                            .label(if self.editing_glossary_idx.is_some() {
                                "更新草稿"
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
            .when(dirty, |e| e.child(Tag::warning().small().child("未保存")))
            .child(
                Button::new("tr-discard")
                    .with_size(Size::Small)
                    .ghost()
                    .disabled(self.testing || !dirty)
                    .icon(icon(ActionIcon::Reset))
                    .label("放弃更改")
                    .tooltip("恢复最近保存的配置与术语表")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.testing {
                            this.sync_from_snapshot(this.snapshot.clone(), window, cx);
                        }
                    })),
            )
            .child(
                Button::new("tr-save-btn")
                    .with_size(Size::Small)
                    .primary()
                    .disabled(self.testing || !dirty)
                    .icon(icon(ActionIcon::Save))
                    .label("保存设置")
                    .tooltip("保存配置及全部术语草稿")
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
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
                    .child(if expanded {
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
                                    .child(
                                        div()
                                            .flex_basis(px(460.0))
                                            .flex_grow(1.0)
                                            .min_w_0()
                                            .child(config_card),
                                    )
                                    .child(
                                        div()
                                            .flex_basis(px(560.0))
                                            .flex_grow(1.2)
                                            .min_w_0()
                                            .child(test_card),
                                    ),
                            )
                            .child(glossary_card)
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_4()
                            .child(config_card)
                            .child(test_card)
                            .child(glossary_card)
                            .into_any_element()
                    }),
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
        assert!(LONG_TEXT_SAMPLE_PRESETS.iter().any(|p| p.suggested_source == TranslationLangKind::Ja));
        assert!(LONG_TEXT_SAMPLE_PRESETS.iter().any(|p| p.suggested_source == TranslationLangKind::Ko));
        assert!(LONG_TEXT_SAMPLE_PRESETS.iter().all(|p| p.content.chars().count() >= 60));
    }
}
