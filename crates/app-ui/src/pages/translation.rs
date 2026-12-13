use crate::services::{
    AppServices, GlossaryRow, TranslationLangKind, TranslationProviderKind,
    TranslationSettingsSnapshot, TranslationSettingsUpdate, parse_glossary_rows,
    serialize_glossary_rows,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};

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

/// 翻译与术语表设置页：支持 Baidu / DeepL / OpenAI 兼容三类翻译源配置、
/// 源/目标语言选择、真实异步连通性测试以及结构化术语表（Glossary）表格增删改。
pub struct TranslationSettingsPage {
    services: AppServices,
    snapshot: TranslationSettingsSnapshot,
    provider: TranslationProviderKind,
    source_lang: TranslationLangKind,
    target_lang: TranslationLangKind,
    deepl_free: bool,
    source_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    target_select: Entity<SelectState<SearchableVec<LangSelectItem>>>,
    baidu_app_id: Entity<InputState>,
    baidu_key: Entity<InputState>,
    deepl_key: Entity<InputState>,
    openai_base_url: Entity<InputState>,
    openai_model: Entity<InputState>,
    openai_key: Entity<InputState>,
    test_text_input: Entity<InputState>,
    glossary_rows: Vec<GlossaryRow>,
    glossary_src_input: Entity<InputState>,
    glossary_dst_input: Entity<InputState>,
    editing_glossary_idx: Option<usize>,
    testing: bool,
    tested_config: Option<String>,
    last_test_output: Option<Result<String, String>>,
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
        let test_text_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("用于连通性测试的文本")
                .default_value("Hello DockMapper")
        });
        let glossary_src_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("原文术语，如 Canvas"));
        let glossary_dst_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("固定译文，如 画布"));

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
            baidu_app_id,
            baidu_key,
            deepl_key,
            openai_base_url,
            openai_model,
            openai_key,
            test_text_input,
            glossary_rows,
            glossary_src_input,
            glossary_dst_input,
            editing_glossary_idx: None,
            testing: false,
            tested_config: None,
            last_test_output: None,
            _subs: subs,
        }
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
        self.snapshot = snap;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let sample = self.test_text_input.read(cx).value().to_string();
        let bridge = self.services.translation.clone();
        self.testing = true;
        self.last_test_output = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { bridge.test_connection(update, sample) })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.testing = false;
                if view.config_fingerprint(cx) != fingerprint {
                    view.last_test_output = None;
                    cx.notify();
                    return;
                }
                match &res {
                    Ok(translated) => {
                        window.push_notification(
                            Notification::success(format!("连通性测试通过：{translated}")),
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
                view.last_test_output = Some(res);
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
                                this.last_test_output = None;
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

    fn delete_glossary_row(&mut self, idx: usize, _window: &mut Window, cx: &mut Context<Self>) {
        if idx < self.glossary_rows.len() {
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self
            .tested_config
            .as_ref()
            .is_some_and(|old| *old != self.config_fingerprint(cx))
        {
            self.last_test_output = None;
            self.tested_config = None;
        }
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let card_bg = cx.theme().secondary;
        let ok_color = cx.theme().success;
        let err_color = cx.theme().danger;

        let provider_bar = h_flex().gap_2().flex_wrap().children(
            TranslationProviderKind::ALL
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let verified = self.provider_verified(p);
                    let label = if verified {
                        format!("{} ✓", p.label())
                    } else {
                        p.label().to_string()
                    };
                    Button::new(("tr-prov", i))
                        .disabled(self.testing)
                        .with_size(Size::Small)
                        .secondary()
                        .toggled(self.provider == p)
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.provider = p;
                            cx.notify();
                        }))
                }),
        );

        let provider_fields = match self.provider {
            TranslationProviderKind::Baidu => v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child("百度翻译 App ID"))
                        .child(
                            Input::new(&self.baidu_app_id)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child(
                            if self.snapshot.baidu_key_configured {
                                "百度密钥（已配置，留空保持不变）"
                            } else {
                                "百度密钥（Secret Key）"
                            },
                        ))
                        .child(
                            Input::new(&self.baidu_key)
                                .disabled(self.testing)
                                .mask_toggle()
                                .with_size(Size::Small),
                        ),
                )
                .into_any_element(),
            TranslationProviderKind::Deepl => v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child(
                            if self.snapshot.deepl_key_configured {
                                "DeepL API Key（已配置，留空保持不变）"
                            } else {
                                "DeepL API Key"
                            },
                        ))
                        .child(
                            Input::new(&self.deepl_key)
                                .disabled(self.testing)
                                .mask_toggle()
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
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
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
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child("模型名称（Model）"))
                        .child(
                            Input::new(&self.openai_model)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(muted).child(
                            if self.snapshot.openai_key_configured {
                                "API Key（已配置，留空保持不变）"
                            } else {
                                "API Key"
                            },
                        ))
                        .child(
                            Input::new(&self.openai_key)
                                .disabled(self.testing)
                                .mask_toggle()
                                .with_size(Size::Small),
                        ),
                )
                .into_any_element(),
        };

        let config_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .child(div().text_sm().font_semibold().child("翻译服务与语言配置"))
            .when_some(self.snapshot.format_warning.clone(), |el, warn| {
                el.child(div().text_xs().text_color(err_color).child(warn))
            })
            .child(provider_bar)
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .w(px(180.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("源语言"))
                            .child(
                                Select::new(&self.source_select)
                                    .disabled(self.testing)
                                    .with_size(Size::Small),
                            ),
                    )
                    .child(
                        v_flex()
                            .w(px(180.0))
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("目标语言"))
                            .child(
                                Select::new(&self.target_select)
                                    .disabled(self.testing)
                                    .with_size(Size::Small),
                            ),
                    ),
            )
            .child(provider_fields)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div().w(px(240.0)).child(
                            Input::new(&self.test_text_input)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                    )
                    .child(
                        Button::new("tr-test-btn")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .secondary()
                            .label(if self.testing {
                                "测试中..."
                            } else {
                                "连通性测试"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.test_connection(window, cx);
                            })),
                    )
                    .child(
                        Button::new("tr-save-btn")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .primary()
                            .label("保存设置")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save(window, cx);
                            })),
                    )
                    .child(
                        Button::new("tr-reset-btn")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .danger()
                            .label("一键重置")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_reset(window, cx);
                            })),
                    ),
            )
            .when_some(self.last_test_output.clone(), |el, out| match out {
                Ok(text) => el.child(div().text_xs().text_color(ok_color).child(format!(
                    "测试成功，译文：{text}（点击「保存设置」即可生效）"
                ))),
                Err(err) => el.child(
                    div()
                        .text_xs()
                        .text_color(err_color)
                        .child(format!("测试失败：{err}")),
                ),
            });

        let glossary_table = if self.glossary_rows.is_empty() {
            div()
                .py_4()
                .text_xs()
                .text_color(muted)
                .child("尚未添加自定义术语，块级翻译时将优先遵循此处配置的专有名词对照。")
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

        let glossary_card = v_flex()
            .p_4()
            .gap_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(card_bg)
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
                    .items_center()
                    .flex_wrap()
                    .child(
                        div().w(px(220.0)).child(
                            Input::new(&self.glossary_src_input)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                    )
                    .child(div().text_xs().text_color(muted).child("→"))
                    .child(
                        div().w(px(220.0)).child(
                            Input::new(&self.glossary_dst_input)
                                .disabled(self.testing)
                                .with_size(Size::Small),
                        ),
                    )
                    .child(
                        Button::new("gl-add-btn")
                            .disabled(self.testing)
                            .with_size(Size::Small)
                            .primary()
                            .label(if self.editing_glossary_idx.is_some() {
                                "保存术语"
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

        v_flex()
            .id("translation-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_lg().font_semibold().child("翻译源与术语表设置"))
                    .child(div().text_xs().text_color(muted).child(
                        "截图 OCR 划词与一键原位译图将使用此处验证通过的翻译源与术语对照。",
                    )),
            )
            .child(config_card)
            .child(glossary_card)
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
}
