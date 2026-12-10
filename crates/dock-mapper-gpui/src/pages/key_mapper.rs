//! 1:1 v1 KeyMapper (`KeyMapper.tsx`):
//! - Status & Master Toggle Card + UAC Apply / Legacy ScancodeMap Backup & Clear
//! - Table-style Rules List (Source Key | Target Key | Status | Switch + Edit + Delete)
//! - Native Modal `Dialog` for both Adding AND Editing rules with searchable Key `Select`s

use crate::components::{make_select_state, SelectOption};
use crate::theme_tokens::{
    clean_setting_row, confirm_danger, keycap, lucide, pill_tag, section_card, toast_error,
    ResolvedPalette,
};
use dock_mapper_core::{key_mapping, AppContext as CoreContext, KeyCode, KeyMapping};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    select::{SearchableVec, Select, SelectState},
    switch::Switch,
    Disableable, Sizable, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub struct KeyMapperControls {
    pub source_select: Entity<SelectState<SearchableVec<SelectOption<KeyCode>>>>,
    pub target_select: Entity<SelectState<SearchableVec<SelectOption<KeyCode>>>>,
    pub admin_busy: Arc<AtomicBool>,
}

impl KeyMapperControls {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let supported = key_mapping::get_supported_keys();
        // K01: Source key excludes Disabled; target key keeps Disabled so users can disable keys
        let source_opts: Vec<_> = supported
            .iter()
            .filter(|k| k.code != KeyCode::Disabled)
            .map(|k| {
                SelectOption::new(k.label.to_string(), k.code)
                    .with_hint(format!("{:?} {}", k.code, k.label))
            })
            .collect();
        let target_opts: Vec<_> = supported
            .iter()
            .map(|k| {
                SelectOption::new(k.label.to_string(), k.code)
                    .with_hint(format!("{:?} {}", k.code, k.label))
            })
            .collect();
        Self {
            source_select: make_select_state(source_opts, &KeyCode::CapsLock, true, window, cx),
            target_select: make_select_state(target_opts, &KeyCode::Escape, true, window, cx),
            admin_busy: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn open_rule_modal(
    ctx: Arc<CoreContext>,
    controls: (&Entity<SelectState<SearchableVec<SelectOption<KeyCode>>>>, &Entity<SelectState<SearchableVec<SelectOption<KeyCode>>>>),
    editing_rule: Option<KeyMapping>,
    p: ResolvedPalette,
    window: &mut Window,
    cx: &mut App,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) {
    let (src_ent, dst_ent) = (controls.0.clone(), controls.1.clone());
    let editing_id = editing_rule.as_ref().map(|r| r.id.clone());
    if let Some(ref rule) = editing_rule {
        let s = rule.source_key;
        let t = rule.target_key;
        src_ent.update(cx, |st, cx| st.set_selected_value(&s, window, cx));
        dst_ent.update(cx, |st, cx| st.set_selected_value(&t, window, cx));
    }
    let title_str = if editing_id.is_some() {
        "编辑按键映射规则"
    } else {
        "添加按键映射规则"
    };

    window.open_dialog(cx, move |dialog, _, _| {
        let src_ok = src_ent.clone();
        let dst_ok = dst_ent.clone();
        let ctx_ok = ctx.clone();
        let edit_id_ok = editing_id.clone();
        let cb_ok = on_notify.clone();

        let src_pre1 = src_ent.clone();
        let dst_pre1 = dst_ent.clone();
        let src_pre2 = src_ent.clone();
        let dst_pre2 = dst_ent.clone();

        dialog
            .centered()
            .w(px(500.0))
            .title(title_str)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .py_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_secondary)
                                            .child("按下源按键"),
                                    )
                                    .child(
                                        Select::new(&src_ent)
                                            .placeholder("选择源按键…")
                                            .search_placeholder("搜索键名，如 Caps / Ctrl…")
                                            .highlight_matches(true),
                                    ),
                            )
                            .child(
                                div()
                                    .pt_4()
                                    .child(lucide(IconName::ArrowUpRight, 18.0, p.primary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text_secondary)
                                            .child("映射为目标按键"),
                                    )
                                    .child(
                                        Select::new(&dst_ent)
                                            .placeholder("选择目标按键…")
                                            .search_placeholder("搜索键名，如 Esc / Alt…")
                                            .highlight_matches(true),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child("快速填入："),
                            )
                            .child(
                                Button::new("km-dlg-pre-caps")
                                    .xsmall()
                                    .icon(IconName::Zap)
                                    .label("CapsLock → Esc")
                                    .on_click(move |_, w, cx| {
                                        src_pre1.update(cx, |s, cx| {
                                            s.set_selected_value(&KeyCode::CapsLock, w, cx);
                                        });
                                        dst_pre1.update(cx, |s, cx| {
                                            s.set_selected_value(&KeyCode::Escape, w, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("km-dlg-pre-alt")
                                    .xsmall()
                                    .icon(IconName::Zap)
                                    .label("左 Alt → 左 Ctrl")
                                    .on_click(move |_, w, cx| {
                                        src_pre2.update(cx, |s, cx| {
                                            s.set_selected_value(&KeyCode::Alt, w, cx);
                                        });
                                        dst_pre2.update(cx, |s, cx| {
                                            s.set_selected_value(&KeyCode::ControlLeft, w, cx);
                                        });
                                    }),
                            ),
                    ),
            )
            .on_ok(move |_, w, cx| {
                let src_code = src_ok
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(KeyCode::CapsLock);
                let dst_code = dst_ok
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(KeyCode::Escape);
                if src_code == dst_code {
                    toast_error("源按键与目标按键不能相同", w, cx);
                    return false;
                }
                // K04: Always read latest mappings and match by stable rule ID to avoid stale-snapshot overwrite
                let mut next = match key_mapping::get_key_mappings(&ctx_ok.state) {
                    Ok(list) => list,
                    Err(e) => {
                        toast_error(format!("读取最新规则列表失败：{e}"), w, cx);
                        return false;
                    }
                };
                if let Some(ref target_id) = edit_id_ok {
                    if let Some(rule) = next.iter_mut().find(|r| &r.id == target_id) {
                        rule.source_key = src_code;
                        rule.target_key = dst_code;
                    } else {
                        toast_error("目标映射规则已不存在，请重新操作", w, cx);
                        return false;
                    }
                } else {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    next.push(KeyMapping {
                        id: format!("rule-{ts}-{}", next.len() + 1),
                        source_key: src_code,
                        target_key: dst_code,
                        enabled: true,
                    });
                }
                let msg = if edit_id_ok.is_some() {
                    "已更新按键映射规则"
                } else {
                    "已添加按键映射规则"
                };
                match key_mapping::sync_key_mappings(&ctx_ok.state, &ctx_ok.events, next) {
                    Ok(_) => {
                        cb_ok(Some(msg.into()), false, w, cx);
                        true
                    }
                    Err(e) => {
                        toast_error(e, w, cx);
                        false
                    }
                }
            })
    });
}

pub fn render_key_mapper(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    controls: &KeyMapperControls,
    _cx: &App,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let status_res = key_mapping::mapping_status(&ctx.state, false);
    let status_err = status_res.as_ref().err().cloned().or_else(|| {
        status_res
            .as_ref()
            .ok()
            .and_then(|s| s.error.clone())
            .or_else(|| {
                status_res
                    .as_ref()
                    .ok()
                    .and_then(|s| s.legacy.as_ref())
                    .and_then(|l| l.parse_error.clone())
            })
    });
    let status = status_res.ok();
    let mappings_res = key_mapping::get_key_mappings(&ctx.state);
    let mappings_err = mappings_res.as_ref().err().cloned();
    let mappings = mappings_res.unwrap_or_default();
    let supported = key_mapping::get_supported_keys();
    let enabled = status.as_ref().map(|s| s.enabled).unwrap_or(true);
    let pending_restart = status.as_ref().map(|s| s.pending_restart).unwrap_or(false);
    let pending_write = status.as_ref().map(|s| s.pending_write).unwrap_or(false);
    let legacy_present = status
        .as_ref()
        .and_then(|s| s.legacy.as_ref())
        .map(|l| l.present)
        .unwrap_or(false);
    let expected_value = status
        .as_ref()
        .and_then(|s| s.legacy.as_ref())
        .and_then(|l| l.value.clone());
    let expected_draft = status
        .as_ref()
        .map(|s| s.draft_value.clone())
        .unwrap_or_default();

    let key_name = |code: KeyCode| -> String {
        supported
            .iter()
            .find(|k| k.code == code)
            .map(|k| k.label.to_string())
            .unwrap_or_else(|| format!("{code:?}"))
    };

    // Table-style rules list (Source | Target | Status | Actions: Switch + Edit + Delete)
    let mut table = div()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border)
        .overflow_hidden();

    table = table.child(
        div()
            .flex()
            .items_center()
            .px_4()
            .py_2()
            .bg(p.card_head)
            .border_b_1()
            .border_color(p.border)
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text_secondary)
            .child(div().flex_1().child("源按键 → 目标按键"))
            .child(div().w(px(90.0)).child("状态"))
            .child(div().w(px(190.0)).text_right().child("操作")),
    );

    if let Some(err) = mappings_err.or(status_err) {
        table = table.child(
            div().p_4().bg(p.surface).child(
                Alert::error("km-err-alert", format!("读取按键映射状态失败：{err}"))
                    .title("系统状态读取异常"),
            ),
        );
    } else if mappings.is_empty() {
        table = table.child(
            div().py_6().bg(p.surface).child(
                Empty::new().header(
                    EmptyHeader::new()
                        .media(EmptyMedia::new().child(lucide(IconName::Keyboard, 26.0, p.text_secondary)))
                        .title(EmptyTitle::new().child("暂无按键映射规则"))
                        .description(EmptyDescription::new().child(
                            "点击右上角「添加规则」创建键位映射，完成后点击「应用到系统」写入注册表。",
                        )),
                ),
            ),
        );
    } else {
        for (idx, rule) in mappings.iter().enumerate() {
            let ctx_toggle = ctx.clone();
            let ctx_del = ctx.clone();
            let ctx_edit = ctx.clone();
            let cb_toggle = on_notify.clone();
            let cb_del = on_notify.clone();
            let cb_edit = on_notify.clone();
            let rule_id_toggle = rule.id.clone();
            let rule_id_del = rule.id.clone();
            let rule_for_edit = rule.clone();
            let src_ent = controls.source_select.clone();
            let dst_ent = controls.target_select.clone();
            let pal = *p;
            let src_name = key_name(rule.source_key);
            let dst_name = key_name(rule.target_key);
            let row_bg = if idx % 2 == 1 { p.control_bg } else { p.surface };

            let mut st_bg = if rule.enabled { p.success } else { p.text_secondary };
            st_bg.a = 0.14;
            let st_fg = if rule.enabled { p.success } else { p.text_secondary };

            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_y_2()
                    .px_4()
                    .py_2()
                    .bg(row_bg)
                    .when(idx + 1 < mappings.len(), |d| {
                        d.border_b_1().border_color(p.border)
                    })
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(keycap(src_name, p))
                            .child(lucide(IconName::ArrowUpRight, 15.0, p.primary))
                            .child(keycap(dst_name, p)),
                    )
                    .child(
                        div().w(px(90.0)).flex().child(pill_tag(
                            if rule.enabled { "生效中" } else { "已停用" },
                            None,
                            st_fg,
                            st_bg,
                        )),
                    )
                    .child(
                        div()
                            .w(px(190.0))
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                Switch::new(("km-rule", idx))
                                    .checked(rule.enabled)
                                    .on_click(move |checked, w, cx| {
                                        let mut next = match key_mapping::get_key_mappings(&ctx_toggle.state) {
                                            Ok(list) => list,
                                            Err(e) => {
                                                cb_toggle(Some(e), true, w, cx);
                                                return;
                                            }
                                        };
                                        if let Some(item) = next.iter_mut().find(|r| r.id == rule_id_toggle) {
                                            item.enabled = *checked;
                                        }
                                        match key_mapping::sync_key_mappings(
                                            &ctx_toggle.state,
                                            &ctx_toggle.events,
                                            next,
                                        ) {
                                            Ok(_) => cb_toggle(None, false, w, cx),
                                            Err(e) => cb_toggle(Some(e), true, w, cx),
                                        }
                                    }),
                            )
                            .child(
                                Button::new(("km-edit", idx))
                                    .ghost()
                                    .label("编辑")
                                    .on_click(move |_, w, cx| {
                                        open_rule_modal(
                                            ctx_edit.clone(),
                                            (&src_ent, &dst_ent),
                                            Some(rule_for_edit.clone()),
                                            pal,
                                            w,
                                            cx,
                                            cb_edit.clone(),
                                        );
                                    }),
                            )
                            .child(
                                Button::new(("km-del", idx))
                                    .ghost()
                                    .danger()
                                    .label("删除")
                                    .on_click(move |_, w, cx| {
                                        let mut next = match key_mapping::get_key_mappings(&ctx_del.state) {
                                            Ok(list) => list,
                                            Err(e) => {
                                                cb_del(Some(e), true, w, cx);
                                                return;
                                            }
                                        };
                                        next.retain(|r| r.id != rule_id_del);
                                        match key_mapping::sync_key_mappings(
                                            &ctx_del.state,
                                            &ctx_del.events,
                                            next,
                                        ) {
                                            Ok(_) => cb_del(Some("已删除映射规则".into()), false, w, cx),
                                            Err(e) => cb_del(Some(e), true, w, cx),
                                        }
                                    }),
                            ),
                    ),
            );
        }
    }

    let ctx_master = ctx.clone();
    let cb_master = on_notify.clone();
    let ctx_apply = ctx.clone();
    let cb_apply = on_notify.clone();
    let ctx_refresh = ctx.clone();
    let cb_refresh = on_notify.clone();
    let ctx_clear = ctx.clone();
    let cb_clear = on_notify.clone();

    let ctx_add = ctx.clone();
    let cb_add = on_notify.clone();
    let ctx_clear_draft = ctx.clone();
    let cb_clear_draft = on_notify.clone();
    let src_add = controls.source_select.clone();
    let dst_add = controls.target_select.clone();
    let pal_add = *p;
    let admin_busy_flag = controls.admin_busy.clone();
    let is_admin_busy = admin_busy_flag.load(Ordering::SeqCst);
    let active_rules_count = mappings.iter().filter(|r| r.enabled).count();
    let has_any_rules = !mappings.is_empty();

    let mut status_bg = if enabled { p.success } else { p.text_secondary };
    status_bg.a = 0.14;
    let status_fg = if enabled { p.success } else { p.text_secondary };
    let state_tag = if pending_restart {
        "已写入，待重启"
    } else if pending_write {
        "待写入系统注册表"
    } else if enabled {
        "系统映射已生效"
    } else {
        "已暂停"
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(section_card(
            p,
            IconName::Keyboard,
            "系统级按键映射（Windows ScancodeMap）",
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(pill_tag(state_tag, Some(IconName::Shield), status_fg, status_bg))
                    .child(
                        Button::new("km-refresh")
                            .tooltip("重新读取系统注册表 ScancodeMap 状态")
                            .label("刷新状态")
                            .on_click(move |_, w, cx| {
                                match key_mapping::mapping_status(&ctx_refresh.state, true) {
                                    Ok(_) => cb_refresh(Some("已同步最新系统注册表状态".into()), false, w, cx),
                                    Err(e) => cb_refresh(Some(e), true, w, cx),
                                }
                            }),
                    )
                    .into_any_element(),
            ),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(clean_setting_row(
                    p,
                    "启用按键映射总开关",
                    "将规则编码写入 HKLM ScancodeMap，不驻留任何键盘钩子、不增加输入延迟",
                    Switch::new("km-master").checked(enabled).on_click(move |_, w, cx| {
                        match key_mapping::toggle_mapping(&ctx_master.state, &ctx_master.events) {
                            Ok(_) => cb_master(None, false, w, cx),
                            Err(e) => cb_master(Some(e), true, w, cx),
                        }
                    }),
                    true,
                ))
                .when(pending_restart, |d| {
                    d.child(
                        Alert::info(
                            "km-pending-restart",
                            "新的 ScancodeMap 已写入系统注册表，重启 Windows 后将全局生效。",
                        )
                        .title("等待系统重启"),
                    )
                })
                .when(!pending_restart && pending_write, |d| {
                    d.child(
                        Alert::warning(
                            "km-pending-write",
                            "当前草稿规则与 Windows 注册表不一致，尚未生效；请点击下方「应用到系统」完成写入。",
                        )
                        .title("草稿未写入系统"),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child({
                            let ev_apply = expected_value.clone();
                            let ed_apply = expected_draft.clone();
                            let busy_a = admin_busy_flag.clone();
                            let summary_desc = if enabled && active_rules_count > 0 {
                                format!(
                                    "即将请求 UAC 管理员权限，把当前 {active_rules_count} 条已启用规则写入 HKLM ScancodeMap 并替换原有系统键位映射。若取消 UAC，草稿与注册表均保持不变。"
                                )
                            } else {
                                "当前总开关已关闭或无启用规则。确认后将请求 UAC 管理员权限清除 DockMapper 写入的 ScancodeMap，重启后恢复系统默认键位。".to_string()
                            };
                            Button::new("km-apply")
                                .primary()
                                .loading(is_admin_busy)
                                .disabled(is_admin_busy)
                                .label(if is_admin_busy {
                                    "正在等待 UAC / 写入系统…"
                                } else {
                                    "应用到系统（需 UAC 管理员权限）"
                                })
                                .on_click(move |_, w, cx| {
                                    let ctx_bg = ctx_apply.clone();
                                    let cb_bg = cb_apply.clone();
                                    let ev_bg = ev_apply.clone();
                                    let ed_bg = ed_apply.clone();
                                    let busy_bg = busy_a.clone();
                                    confirm_danger(
                                        "确认写入系统 ScancodeMap？",
                                        summary_desc.clone(),
                                        "确认应用",
                                        w,
                                        cx,
                                        move |w, cx| {
                                            if busy_bg.swap(true, Ordering::SeqCst) {
                                                return;
                                            }
                                            cb_bg(None, false, w, cx);
                                            let win_h = w.window_handle();
                                            let rt = ctx_bg.tokio_rt.clone();
                                            let ctx_run = ctx_bg.clone();
                                            let cb_done = cb_bg.clone();
                                            let ev_run = ev_bg.clone();
                                            let ed_run = ed_bg.clone();
                                            let busy_done = busy_bg.clone();
                                            cx.spawn(async move |cx: &mut AsyncApp| {
                                                let res = rt
                                                    .spawn_blocking(move || {
                                                        key_mapping::apply_scancode_map_blocking(
                                                            &ctx_run.state,
                                                            &ctx_run.events,
                                                            ev_run,
                                                            ed_run,
                                                        )
                                                    })
                                                    .await;
                                                busy_done.store(false, Ordering::SeqCst);
                                                let _ = cx.update_window(win_h, |_, w, cx| match res {
                                                    Ok(Ok(_)) => cb_done(
                                                        Some("已写入系统注册表，重启电脑后完全生效".into()),
                                                        false,
                                                        w,
                                                        cx,
                                                    ),
                                                    Ok(Err(e)) => cb_done(Some(e), true, w, cx),
                                                    Err(e) => cb_done(
                                                        Some(format!("管理员写入任务异常：{e}")),
                                                        true,
                                                        w,
                                                        cx,
                                                    ),
                                                });
                                            })
                                            .detach();
                                        },
                                    );
                                })
                        })
                        .when(legacy_present, |this| {
                            let ev_clear = expected_value.clone();
                            let busy_c = admin_busy_flag.clone();
                            this.child(
                                Button::new("km-clear-legacy")
                                    .danger()
                                    .disabled(is_admin_busy)
                                    .label("备份并清除遗留 ScancodeMap")
                                    .on_click(move |_, w, cx| {
                                        let ctx_c = ctx_clear.clone();
                                        let cb_c = cb_clear.clone();
                                        let ev_c = ev_clear.clone();
                                        let busy_bg = busy_c.clone();
                                        confirm_danger(
                                            "备份并清除系统 ScancodeMap？",
                                            "将通过管理员权限备份并移除 HKLM 下的 ScancodeMap 注册表键值，重启后恢复系统默认键位。",
                                            "确认清除",
                                            w,
                                            cx,
                                            move |w, cx| {
                                                if busy_bg.swap(true, Ordering::SeqCst) {
                                                    return;
                                                }
                                                cb_c(None, false, w, cx);
                                                let win_h = w.window_handle();
                                                let rt = ctx_c.tokio_rt.clone();
                                                let ctx_run = ctx_c.clone();
                                                let cb_done = cb_c.clone();
                                                let ev_run = ev_c.clone();
                                                let busy_done = busy_bg.clone();
                                                cx.spawn(async move |cx: &mut AsyncApp| {
                                                    let res = rt
                                                        .spawn_blocking(move || {
                                                            key_mapping::clear_legacy_key_mappings_blocking(
                                                                &ctx_run.state,
                                                                &ctx_run.events,
                                                                ev_run,
                                                            )
                                                        })
                                                        .await;
                                                    busy_done.store(false, Ordering::SeqCst);
                                                    let _ = cx.update_window(win_h, |_, w, cx| match res {
                                                        Ok(Ok(_)) => cb_done(
                                                            Some("已备份并清除系统 ScancodeMap".into()),
                                                            false,
                                                            w,
                                                            cx,
                                                        ),
                                                        Ok(Err(e)) => cb_done(Some(e), true, w, cx),
                                                        Err(e) => cb_done(
                                                            Some(format!("清除任务异常：{e}")),
                                                            true,
                                                            w,
                                                            cx,
                                                        ),
                                                    });
                                                })
                                                .detach();
                                            },
                                        );
                                    }),
                            )
                        }),
                ),
        ))
        .child(section_card(
            p,
            IconName::List,
            format!("映射规则列表（{} 条）", mappings.len()),
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(has_any_rules, |d| {
                        d.child(
                            Button::new("km-clear-draft")
                                .danger()
                                .ghost()
                                .label("清空草稿")
                                .on_click(move |_, w, cx| {
                                    let ctx_cd = ctx_clear_draft.clone();
                                    let cb_cd = cb_clear_draft.clone();
                                    confirm_danger(
                                        "清空全部按键映射草稿？",
                                        "将移除列表中的所有映射草稿规则（不会立即改动 Windows 注册表，需再次点击「应用到系统」才会写入）。",
                                        "确认清空",
                                        w,
                                        cx,
                                        move |w, cx| {
                                            match key_mapping::sync_key_mappings(
                                                &ctx_cd.state,
                                                &ctx_cd.events,
                                                Vec::new(),
                                            ) {
                                                Ok(_) => cb_cd(
                                                    Some("已清空映射规则草稿".into()),
                                                    false,
                                                    w,
                                                    cx,
                                                ),
                                                Err(e) => cb_cd(Some(e), true, w, cx),
                                            }
                                        },
                                    );
                                }),
                        )
                    })
                    .child(
                        Button::new("km-open-add")
                            .primary()
                            .label("添加规则")
                            .on_click(move |_, w, cx| {
                                open_rule_modal(
                                    ctx_add.clone(),
                                    (&src_add, &dst_add),
                                    None,
                                    pal_add,
                                    w,
                                    cx,
                                    cb_add.clone(),
                                );
                            }),
                    )
                    .into_any_element(),
            ),
            table,
        ))
}
