use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, ScancodeMapStatusInfo};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Sizable as _, Size, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::component::{
    Disableable as _,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    group_box::{GroupBox, GroupBoxVariants as _},
    kbd::Kbd,
    tag::Tag,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _,
};
use platform_win32::input::key_types::{KeyCode, KeyMapping, supported_keys};
use platform_win32::input::scancode_mapper;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub(crate) struct KeySelectItem {
    pub(crate) code: KeyCode,
    pub(crate) label: SharedString,
}

impl SelectItem for KeySelectItem {
    type Value = KeyCode;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.code
    }

    fn matches(&self, query: &str) -> bool {
        self.code.matches_query(query)
    }
}

pub(crate) fn key_display_label(code: KeyCode) -> String {
    code.short_label().to_string()
}

pub(crate) fn source_key_items() -> Vec<KeySelectItem> {
    supported_keys()
        .into_iter()
        .filter(|k| k.code != KeyCode::Disabled)
        .map(|k| KeySelectItem {
            code: k.code,
            label: k.code.short_label().into(),
        })
        .collect()
}

pub(crate) fn target_key_items() -> Vec<KeySelectItem> {
    supported_keys()
        .into_iter()
        .map(|k| KeySelectItem {
            code: k.code,
            label: k.code.short_label().into(),
        })
        .collect()
}

pub(crate) const DEFAULT_NEW_RULE_SOURCE: KeyCode = KeyCode::Alt;
pub(crate) const DEFAULT_NEW_RULE_TARGET: KeyCode = KeyCode::ControlLeft;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RegistryMappingRow {
    pub(crate) source_label: String,
    pub(crate) target_label: String,
}

pub(crate) fn decode_registry_mapping_rows(raw: Option<&[u8]>) -> Vec<RegistryMappingRow> {
    let Some(bytes) = raw else {
        return Vec::new();
    };
    scancode_mapper::decode_pairs(bytes)
        .into_iter()
        .map(|(src, dst)| {
            let source_label = scancode_mapper::key_code_from_scan_code(src)
                .map(key_display_label)
                .unwrap_or_else(|| format!("0x{:04X}", src.0));
            let target_label = scancode_mapper::key_code_from_scan_code(dst)
                .map(key_display_label)
                .unwrap_or_else(|| format!("0x{:04X}", dst.0));
            RegistryMappingRow {
                source_label,
                target_label,
            }
        })
        .collect()
}

/// 按键映射配置页（纯 Windows 注册表 `Scancode Map` 模式）：
/// 规则统一写入系统注册表并在重启电脑后生效，顶部/注册表区以只读禁用 `Select` 展示当前系统注册表条目。
pub struct KeyMapperPage {
    services: AppServices,
    rules: Vec<KeyMapping>,
    editing_rule_id: Option<String>,
    source_select: Entity<SelectState<SearchableVec<KeySelectItem>>>,
    target_select: Entity<SelectState<SearchableVec<KeySelectItem>>>,
    registry_rows: Vec<(Entity<SelectState<Vec<SharedString>>>, Entity<SelectState<Vec<SharedString>>>)>,
    scancode_status: Option<ScancodeMapStatusInfo>,
    scancode_error: Option<String>,
    just_written_reboot_hint: bool,
    elevated_busy: bool,
    saving: bool,
    rule_error: Option<String>,
}

impl KeyMapperPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (rules, _legacy_enabled) = services.key_mapper.load_rules();
        let src_items = source_key_items();
        let dst_items = target_key_items();

        let default_src_idx = src_items
            .iter()
            .position(|k| k.code == DEFAULT_NEW_RULE_SOURCE)
            .map(IndexPath::new);
        let default_dst_idx = dst_items
            .iter()
            .position(|k| k.code == DEFAULT_NEW_RULE_TARGET)
            .map(IndexPath::new);

        let source_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(src_items), default_src_idx, window, cx)
                .searchable(true)
        });
        let target_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(dst_items), default_dst_idx, window, cx)
                .searchable(true)
        });

        // 优先直接读取启动时后台线程缓存的系统注册表状态；若仍在检查则后台异步补读。
        let (scancode_status, scancode_error, needs_async_fetch) =
            match services.key_mapper.cached_scancode_status() {
                Some(Ok(st)) => (Some(st), None, false),
                Some(Err(err)) => (None, Some(err), false),
                None => (None, None, true),
            };

        let registry_rows = Self::build_registry_selects(
            scancode_status
                .as_ref()
                .and_then(|st| st.registry_raw.as_deref()),
            window,
            cx,
        );

        let page = Self {
            services,
            rules,
            editing_rule_id: None,
            source_select,
            target_select,
            registry_rows,
            scancode_status,
            scancode_error,
            just_written_reboot_hint: false,
            elevated_busy: false,
            saving: false,
            rule_error: None,
        };
        if needs_async_fetch {
            let bridge = page.services.key_mapper.clone();
            cx.spawn_in(window, async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { bridge.scancode_status() })
                    .await;
                if let Err(err) = this.update_in(cx, |view, window, cx| {
                    match res {
                        Ok(st) => {
                            view.sync_registry_rows(st.registry_raw.as_deref(), window, cx);
                            view.scancode_status = Some(st);
                            view.scancode_error = None;
                        }
                        Err(err) => {
                            view.registry_rows.clear();
                            view.scancode_status = None;
                            view.scancode_error = Some(err);
                        }
                    }
                    cx.notify();
                }) {
                    tracing::debug!("启动注册表状态回写时视图已释放：{err}");
                }
            })
            .detach();
        }
        page
    }

    pub fn reload_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (rules, _) = self.services.key_mapper.load_rules();
        self.rules = rules;
        self.editing_rule_id = None;
        self.rule_error = None;
        self.source_select.update(cx, |s, cx| {
            s.set_selected_value(&DEFAULT_NEW_RULE_SOURCE, window, cx);
        });
        self.target_select.update(cx, |s, cx| {
            s.set_selected_value(&DEFAULT_NEW_RULE_TARGET, window, cx);
        });
        self.refresh_scancode_status(window, cx);
    }

    fn build_registry_selects(
        raw: Option<&[u8]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(Entity<SelectState<Vec<SharedString>>>, Entity<SelectState<Vec<SharedString>>>)> {
        decode_registry_mapping_rows(raw)
            .into_iter()
            .map(|row| {
                let src = cx.new(|cx| {
                    SelectState::new(
                        vec![SharedString::from(row.source_label)],
                        Some(IndexPath::new(0)),
                        window,
                        cx,
                    )
                });
                let dst = cx.new(|cx| {
                    SelectState::new(
                        vec![SharedString::from(row.target_label)],
                        Some(IndexPath::new(0)),
                        window,
                        cx,
                    )
                });
                (src, dst)
            })
            .collect()
    }

    fn sync_registry_rows(
        &mut self,
        raw: Option<&[u8]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.registry_rows = Self::build_registry_selects(raw, window, cx);
    }

    fn persist_rules(
        &mut self,
        clear_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.elevated_busy {
            return;
        }
        self.saving = true;
        let bridge = self.services.key_mapper.clone();
        let rules = self.rules.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (result, rollback) = cx
                .background_executor()
                .spawn(async move {
                    let result = bridge.save_and_apply(rules, false);
                    let rollback = result.is_err().then(|| bridge.load_rules());
                    (result, rollback)
                })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.saving = false;
                match result {
                    Ok(()) => {
                        if clear_editor {
                            view.editing_rule_id = None;
                            view.source_select.update(cx, |s, cx| {
                                s.set_selected_value(&DEFAULT_NEW_RULE_SOURCE, window, cx);
                            });
                            view.target_select.update(cx, |s, cx| {
                                s.set_selected_value(&DEFAULT_NEW_RULE_TARGET, window, cx);
                            });
                        }
                        window.push_notification(
                            Notification::success("本地规则已保存，点击「应用到系统」写入注册表（重启电脑生效）"),
                            cx,
                        );
                    }
                    Err(err) => {
                        if let Some((rules, _)) = rollback {
                            view.rules = rules;
                        }
                        window.push_notification(
                            Notification::error(format!("保存按键映射规则失败：{err}")),
                            cx,
                        );
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("映射保存回写时视图已释放：{err}");
            }
        })
        .detach();
    }

    fn add_or_update_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.elevated_busy {
            return;
        }
        self.rule_error = None;
        let Some(src) = self.source_select.read(cx).selected_value().copied() else {
            window.push_notification(Notification::warning("请先选择源按键"), cx);
            return;
        };
        let Some(dst) = self.target_select.read(cx).selected_value().copied() else {
            window.push_notification(Notification::warning("请先选择目标按键"), cx);
            return;
        };
        if src == KeyCode::Disabled {
            window.push_notification(Notification::warning("源按键不能为禁用"), cx);
            return;
        }
        if src == dst {
            window.push_notification(Notification::warning("源按键和目标按键不能相同"), cx);
            return;
        }

        let duplicate = self
            .rules
            .iter()
            .any(|r| r.source_key == src && self.editing_rule_id.as_deref() != Some(r.id.as_str()));
        if duplicate {
            self.rule_error = Some("源按键冲突：请编辑或删除已有规则".into());
            cx.notify();
            window.push_notification(
                Notification::warning("该源按键已存在映射规则，请先编辑或删除原规则"),
                cx,
            );
            return;
        }

        if let Some(edit_id) = self.editing_rule_id.clone() {
            if let Some(rule) = self.rules.iter_mut().find(|r| r.id == edit_id) {
                rule.source_key = src;
                rule.target_key = dst;
            }
        } else {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            self.rules.push(KeyMapping {
                id: format!("map-{ts}-{}", self.rules.len() + 1),
                source_key: src,
                target_key: dst,
                enabled: true,
            });
        }
        self.persist_rules(true, window, cx);
    }

    fn start_edit_rule(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.elevated_busy {
            return;
        }
        let Some(rule) = self.rules.get(idx).cloned() else {
            return;
        };
        self.rule_error = None;
        self.editing_rule_id = Some(rule.id);
        self.source_select.update(cx, |s, cx| {
            s.set_selected_value(&rule.source_key, window, cx);
        });
        self.target_select.update(cx, |s, cx| {
            s.set_selected_value(&rule.target_key, window, cx);
        });
        cx.notify();
    }

    fn toggle_rule(
        &mut self,
        idx: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.elevated_busy {
            return;
        }
        if let Some(rule) = self.rules.get_mut(idx) {
            rule.enabled = checked;
            self.persist_rules(false, window, cx);
        }
    }

    fn delete_rule(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.elevated_busy {
            return;
        }
        if idx < self.rules.len() {
            let removed = self.rules.remove(idx);
            let clear_editor = self.editing_rule_id.as_deref() == Some(removed.id.as_str());
            self.persist_rules(clear_editor, window, cx);
        }
    }

    fn refresh_scancode_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.services.key_mapper.scancode_status() {
            Ok(st) => {
                self.sync_registry_rows(st.registry_raw.as_deref(), window, cx);
                self.scancode_status = Some(st);
                self.scancode_error = None;
            }
            Err(err) => {
                self.registry_rows.clear();
                self.scancode_status = None;
                self.scancode_error = Some(err);
            }
        }
        cx.notify();
    }

    fn confirm_apply_scancode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.elevated_busy || self.saving {
            return;
        }
        let enabled_rules: Vec<KeyMapping> =
            self.rules.iter().filter(|r| r.enabled).cloned().collect();
        if enabled_rules.is_empty() {
            window.push_notification(
                Notification::warning("当前没有已启用的规则可写入注册表"),
                cx,
            );
            return;
        }
        if let Err(err) = platform_win32::scancode_mapper::validate_rules(&enabled_rules) {
            window.push_notification(Notification::error(format!("规则校验失败：{err}")), cx);
            return;
        }
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let rules_clone = enabled_rules.clone();
            alert
                .confirm()
                .title("写入 Windows 注册表 Scancode Map")
                .description("将通过 UAC 管理员助手把当前启用的按键映射写入 HKLM Keyboard Layout\\Scancode Map（自动备份原值），重启或重新登录系统后生效。确认继续吗？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("确认写入")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.run_scancode_apply(rules_clone.clone(), window, cx);
                    });
                    true
                })
        });
    }

    fn run_scancode_apply(
        &mut self,
        rules: Vec<KeyMapping>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.elevated_busy = true;
        cx.notify();
        let bridge = self.services.key_mapper.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { bridge.apply_scancode_map(&rules) })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.elevated_busy = false;
                match res {
                    Ok(st) => {
                        view.sync_registry_rows(st.registry_raw.as_deref(), window, cx);
                        view.scancode_status = Some(st);
                        view.scancode_error = None;
                        view.just_written_reboot_hint = true;
                        window.push_notification(
                            Notification::success("已写入系统键位映射表，重启电脑后生效"),
                            cx,
                        );
                    }
                    Err(err) => {
                        view.scancode_error = Some(err.clone());
                        window.push_notification(
                            Notification::error(format!("写入 Scancode Map 失败：{err}")),
                            cx,
                        );
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("Scancode Map 写入回写时视图已释放：{err}");
            }
        })
        .detach();
    }

    fn confirm_restore_scancode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.elevated_busy || self.saving {
            return;
        }
        let entity = cx.entity().clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            alert
                .confirm()
                .title("清除并还原 Windows Scancode Map")
                .description("将通过 UAC 管理员助手删除注册表中的 Scancode Map 项并备份当前状态，重启后恢复系统默认键位。确认继续吗？")
                .show_cancel(true)
                .cancel_text("取消")
                .ok_text("确认还原")
                .on_ok(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.run_scancode_restore(window, cx);
                    });
                    true
                })
        });
    }

    fn run_scancode_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.elevated_busy = true;
        cx.notify();
        let bridge = self.services.key_mapper.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { bridge.restore_scancode_map() })
                .await;
            if let Err(err) = this.update_in(cx, |view, window, cx| {
                view.elevated_busy = false;
                match res {
                    Ok(st) => {
                        view.sync_registry_rows(st.registry_raw.as_deref(), window, cx);
                        view.scancode_status = Some(st);
                        view.scancode_error = None;
                        view.just_written_reboot_hint = true;
                        window.push_notification(
                            Notification::success("已还原系统默认键位映射表，重启电脑后生效"),
                            cx,
                        );
                    }
                    Err(err) => {
                        view.scancode_error = Some(err.clone());
                        window.push_notification(
                            Notification::error(format!("还原 Scancode Map 失败：{err}")),
                            cx,
                        );
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("Scancode Map 还原回写时视图已释放：{err}");
            }
        })
        .detach();
    }
}

impl Render for KeyMapperPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = Breakpoint::from_window(window).is_compact();
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        let state = if self.elevated_busy {
            Tag::info().child("正在写入系统注册表")
        } else if self.saving {
            Tag::info().child("正在保存规则")
        } else {
            Tag::secondary().child("系统注册表模式 · 重启生效")
        };
        let header_actions = h_flex()
            .gap_2()
            .flex_wrap()
            .items_center()
            .child(
                Button::new("sc-refresh")
                    .icon(icon(ActionIcon::Refresh))
                    .tooltip("刷新系统注册表状态")
                    .disabled(self.elevated_busy || self.saving)
                    .with_size(Size::Small)
                    .secondary()
                    .label("刷新状态")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.refresh_scancode_status(window, cx);
                    })),
            )
            .child(
                Button::new("sc-apply")
                    .loading(self.elevated_busy)
                    .icon(icon(ActionIcon::Check))
                    .tooltip("请求管理员授权并写入 Windows Scancode Map 注册表（重启电脑生效）")
                    .disabled(self.elevated_busy || self.saving)
                    .with_size(Size::Small)
                    .primary()
                    .label("写入系统注册表")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_apply_scancode(window, cx);
                    })),
            )
            .child(
                Button::new("sc-restore")
                    .loading(self.elevated_busy)
                    .icon(icon(ActionIcon::Reset))
                    .tooltip("请求管理员授权并还原系统默认键位")
                    .disabled(self.elevated_busy || self.saving)
                    .with_size(Size::Small)
                    .danger()
                    .label("还原系统默认")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_restore_scancode(window, cx);
                    })),
            )
            .into_any_element();

        let header = page_header(
            "按键映射",
            None,
            Some(state.into_any_element()),
            None,
            Some(header_actions),
            cx,
        );

        let editor_bar = GroupBox::new()
            .id("km-editor_bar")
            .fill()
            .min_w_0()
            .when_some(self.rule_error.clone(), |e, error| {
                e.child(Alert::warning("km-rule-conflict", error).title("规则冲突"))
            })
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child(if self.editing_rule_id.is_some() {
                        "编辑映射规则"
                    } else {
                        "新增映射规则"
                    }),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .gap_3()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("源按键（按下）"))
                            .child(
                                Select::new(&self.source_select)
                                    .disabled(self.elevated_busy || self.saving)
                                    .with_size(Size::Small)
                                    .placeholder("选择源按键"),
                            ),
                    )
                    .child(div().pt_5().text_sm().text_color(muted).child("→"))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("目标按键（输出）"))
                            .child(
                                Select::new(&self.target_select)
                                    .disabled(self.elevated_busy || self.saving)
                                    .with_size(Size::Small)
                                    .placeholder("选择目标按键"),
                            ),
                    )
                    .child(
                        h_flex()
                            .pt_4()
                            .gap_2()
                            .child(
                                Button::new("km-add-btn")
                                    .loading(self.saving)
                                    .icon(icon(ActionIcon::Save))
                                    .tooltip("保存并应用当前规则")
                                    .disabled(self.elevated_busy || self.saving)
                                    .with_size(Size::Small)
                                    .primary()
                                    .label(if self.editing_rule_id.is_some() {
                                        "保存修改"
                                    } else {
                                        "添加规则"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_or_update_rule(window, cx);
                                    })),
                            )
                            .when(self.editing_rule_id.is_some(), |el| {
                                el.child(
                                    Button::new("km-cancel-edit")
                                        .icon(icon(ActionIcon::Close))
                                        .tooltip("取消编辑")
                                        .disabled(self.elevated_busy || self.saving)
                                        .with_size(Size::Small)
                                        .ghost()
                                        .label("取消编辑")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.editing_rule_id = None;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            );

        let rules_table = GroupBox::new()
            .id("km-rules_table")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_sm().font_semibold().child("待写入系统的映射规则"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("共 {} 条规则", self.rules.len())),
                    ),
            )
            .child(if self.rules.is_empty() {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .title(EmptyTitle::new().child("暂无映射规则"))
                            .description(
                                EmptyDescription::new()
                                    .child("在上方选择源按键与目标按键，然后添加规则。"),
                            ),
                    )
                    .into_any_element()
            } else {
                let mut tbody = TableBody::new();
                for (idx, rule) in self.rules.iter().enumerate() {
                    let src_text = key_display_label(rule.source_key);
                    let dst_text = key_display_label(rule.target_key);
                    let enabled = rule.enabled;
                    tbody = tbody.child(
                        TableRow::new()
                            .child(TableCell::new().child(Kbd::label(src_text.clone())))
                            .child(TableCell::new().child(Kbd::label(dst_text.clone())))
                            .child(
                                TableCell::new().child(
                                    Switch::new(("km-row-sw", idx))
                                        .accessibility_label(format!(
                                            "启用 {} 到 {} 的映射",
                                            src_text, dst_text
                                        ))
                                        .disabled(self.elevated_busy || self.saving)
                                        .with_size(Size::Small)
                                        .checked(enabled)
                                        .on_change(cx.listener(move |this, val, window, cx| {
                                            this.toggle_rule(idx, *val, window, cx);
                                        })),
                                ),
                            )
                            .child(
                                TableCell::new().child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new(("km-row-edit", idx))
                                                .icon(icon(ActionIcon::Edit))
                                                .tooltip("编辑此规则")
                                                .disabled(self.elevated_busy || self.saving)
                                                .with_size(Size::XSmall)
                                                .ghost()
                                                .label("编辑")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.start_edit_rule(idx, window, cx);
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new(("km-row-del", idx))
                                                .icon(icon(ActionIcon::Clear))
                                                .tooltip("删除并应用规则")
                                                .disabled(self.elevated_busy || self.saving)
                                                .with_size(Size::XSmall)
                                                .ghost()
                                                .danger()
                                                .label("删除")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.delete_rule(idx, window, cx);
                                                    },
                                                )),
                                        ),
                                ),
                            ),
                    );
                }

                Table::new()
                    .id("key-mapper-rules-table")
                    .with_size(Size::Small)
                    .child(
                        TableHeader::new().child(
                            TableRow::new()
                                .child(TableHead::new().child("源按键"))
                                .child(TableHead::new().child("目标按键"))
                                .child(TableHead::new().child("启用状态"))
                                .child(TableHead::new().child("操作")),
                        ),
                    )
                    .child(tbody)
                    .into_any_element()
            });

        let status_summary = if let Some(st) = &self.scancode_status {
            format!(
                "注册表状态：{}（{} 字节） · 本地恢复备份：{} · 当前进程权限：{}{}",
                if st.active_in_registry {
                    "已存在 Scancode Map"
                } else {
                    "未配置系统映射"
                },
                st.registry_bytes,
                if st.backup_available {
                    "已有备份"
                } else {
                    "无"
                },
                if st.is_elevated {
                    "管理员"
                } else {
                    "标准用户（写入时自动请求 UAC）"
                },
                if st.pending_restart {
                    " · 待重启生效"
                } else {
                    ""
                }
            )
        } else if let Some(err) = &self.scancode_error {
            format!("状态读取失败：{err}")
        } else {
            "未知状态".into()
        };

        let enabled_local_count = self.rules.iter().filter(|r| r.enabled).count();
        let registry_sync_tag = match &self.scancode_status {
            Some(st) => {
                let matches = scancode_mapper::registry_matches_local(
                    st.registry_raw.as_deref(),
                    &self.rules,
                );
                if st.active_in_registry && matches {
                    Some(Tag::success().small().child("系统已同步"))
                } else if st.active_in_registry && !matches {
                    Some(Tag::warning().small().child("系统映射与本地不一致"))
                } else if enabled_local_count > 0 {
                    Some(Tag::info().small().child("本地规则未写入系统"))
                } else {
                    Some(Tag::secondary().small().child("系统未配置"))
                }
            }
            None if self.scancode_error.is_some() => {
                Some(Tag::danger().small().child("注册表检查失败"))
            }
            None => Some(Tag::secondary().small().child("正在检查系统注册表…")),
        };

        let registry_diff_alert = self.scancode_status.as_ref().and_then(|st| {
            let matches =
                scancode_mapper::registry_matches_local(st.registry_raw.as_deref(), &self.rules);
            if st.active_in_registry && !matches {
                let reg_desc = if st.registry_summary.is_empty() {
                    format!("共 {} 字节原始映射", st.registry_bytes)
                } else {
                    st.registry_summary.join("、")
                };
                Some(
                    Alert::warning(
                        "km-scancode-diff",
                        format!(
                            "当前 Windows 注册表已存在映射（{reg_desc}），与本地已启用的 {} 条规则不一致；可点击顶部「应用到系统」覆盖或「还原」清除。",
                            enabled_local_count
                        ),
                    )
                    .title("检测到系统注册表映射差异"),
                )
            } else if st.active_in_registry {
                let reg_desc = if st.registry_summary.is_empty() {
                    format!("{} 字节", st.registry_bytes)
                } else {
                    st.registry_summary.join("、")
                };
                Some(
                    Alert::info(
                        "km-scancode-active",
                        format!("系统注册表当前映射：{reg_desc}（与本地已启用规则一致）。"),
                    )
                    .title("系统级键位映射已配置"),
                )
            } else {
                None
            }
        });

        let registry_rows_view = if self.registry_rows.is_empty() {
            div()
                .text_xs()
                .text_color(muted)
                .child("当前 Windows 注册表未配置 Scancode Map 映射条目。")
                .into_any_element()
        } else {
            let mut list = v_flex().w_full().min_w_0().gap_2();
            for (idx, (src_sel, dst_sel)) in self.registry_rows.iter().enumerate() {
                list = list.child(
                    h_flex()
                        .id(("km-reg-row", idx))
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Select::new(src_sel).disabled(true).with_size(Size::Small)),
                        )
                        .child(div().text_sm().text_color(muted).child("→"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Select::new(dst_sel).disabled(true).with_size(Size::Small)),
                        ),
                );
            }
            list.into_any_element()
        };

        let scancode_card = GroupBox::new()
            .id("km-scancode_card")
            .fill()
            .min_w_0()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().font_semibold().child("当前系统注册表映射（只读）"))
                    .children(registry_sync_tag),
            )
            .child(div().text_xs().text_color(muted).child(status_summary))
            .child(registry_rows_view)
            .children(registry_diff_alert)
            .when(
                self.just_written_reboot_hint
                    || self
                        .scancode_status
                        .as_ref()
                        .is_some_and(|st| st.pending_restart),
                |e| {
                    e.child(
                        Alert::warning(
                            "km-scancode-restart",
                            "已写入系统键位映射表，重启电脑后生效。",
                        )
                        .title("重启电脑生效"),
                    )
                },
            )
            .when_some(self.scancode_error.clone(), |e, err| {
                e.child(Alert::error("km-scancode-err", err).title("操作失败"))
            });

        let body = v_flex()
            .id("key-mapper-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .child(editor_bar)
            .child(rules_table)
            .child(scancode_card);
        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(header)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_select_items_use_short_labels_and_match_aliases() {
        let items = source_key_items();
        let esc = items
            .iter()
            .find(|i| i.code == KeyCode::Escape)
            .expect("Escape must exist");
        assert_eq!(esc.title().as_ref(), "Esc");
        assert!(esc.matches("esc"));
        assert!(esc.matches("escape"));
        assert!(!esc.title().contains("0x"));

        let g = items
            .iter()
            .find(|i| i.code == KeyCode::KeyG)
            .expect("G must exist");
        assert_eq!(g.title().as_ref(), "G");
        assert!(g.matches("g"));

        let lctrl = items
            .iter()
            .find(|i| i.code == KeyCode::ControlLeft)
            .expect("左Ctrl must exist");
        assert_eq!(lctrl.title().as_ref(), "左Ctrl");
        assert!(lctrl.matches("ctrl"));
        assert!(lctrl.matches("control"));
        assert!(lctrl.matches("左"));

        let lalt = items
            .iter()
            .find(|i| i.code == KeyCode::Alt)
            .expect("左Alt must exist");
        assert_eq!(lalt.title().as_ref(), "左Alt");
        assert!(lalt.matches("alt"));
        assert!(lalt.matches("lalt"));
        assert!(lalt.matches("左alt"));

        assert_eq!(DEFAULT_NEW_RULE_SOURCE, KeyCode::Alt);
        assert_eq!(DEFAULT_NEW_RULE_TARGET, KeyCode::ControlLeft);

        let caps = items
            .iter()
            .find(|i| i.code == KeyCode::CapsLock)
            .expect("CapsLock must exist");
        assert_eq!(caps.title().as_ref(), "CapsLock");
        assert!(caps.matches("caps"));
    }

    #[test]
    fn registry_readonly_rows_decode_scancode_map_with_chinese_modifier_labels() {
        let rules = vec![KeyMapping {
            id: "r1".into(),
            source_key: KeyCode::Alt,
            target_key: KeyCode::ControlLeft,
            enabled: true,
        }];
        let bytes = scancode_mapper::encode(&rules).expect("encode scancode map");
        let rows = decode_registry_mapping_rows(Some(&bytes));
        assert_eq!(
            rows,
            vec![RegistryMappingRow {
                source_label: "左Alt".into(),
                target_label: "左Ctrl".into(),
            }]
        );
        assert!(decode_registry_mapping_rows(None).is_empty());
    }
}
