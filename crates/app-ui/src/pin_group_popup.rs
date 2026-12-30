//! 贴图分组工作空间快速切换器（`Ctrl+\``）与分组管理浮窗（P04）。

use crate::components::antd::badge::CountBadge;
use crate::components::antd::kbd::KeyCap;
use crate::components::antd::popconfirm::InlinePopconfirm;
use crate::icons::{ActionIcon, icon};
use crate::services::AppServices;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, Selectable as _, Sizable as _, Size, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement, Render, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use platform_win32::pin::native_pin;
use std::collections::HashSet;
use std::time::Instant;
use storage::pin_groups::{
    DEFAULT_PIN_GROUP_ID, PinGroupSortMode, clear_group_in, create_group_in,
    delete_group_with_migration_in, list_groups_sorted_in, rename_group_in, reorder_groups_in,
    update_group_color_in,
};

pub const PIN_GROUP_POPUP_WIDTH: f32 = 420.0;
pub const PIN_GROUP_POPUP_HEIGHT: f32 = 430.0;

const GROUP_COLOR_SWATCHES: [&str; 6] = [
    "#1677ff", "#10b981", "#f59e0b", "#ef4444", "#8b5cf6", "#ec4899",
];

#[derive(Clone, Debug)]
struct GroupDisplayRow {
    id: String,
    name: String,
    color: String,
    is_default: bool,
    open_count: usize,
    total_count: usize,
}

/// 贴图分组工作空间浮窗：
/// - `Ctrl+\`` 快速弹出，支持键盘上下/Tab 切换分组并即时切换屏幕可见贴图；
/// - 内置「默认分组」（不可删，可改名调色）；
/// - 支持新建、改名、调色、排序（手动/名称/时间）、统计「未关闭/总数」、清空与迁移删除。
pub struct PinGroupSwitcherPopup {
    services: AppServices,
    rows: Vec<GroupDisplayRow>,
    active_group_id: String,
    selected_idx: usize,
    sort_mode: PinGroupSortMode,
    new_name_input: Entity<InputState>,
    new_color: String,
    editing_group_id: Option<String>,
    confirming_delete_id: Option<String>,
    rename_input: Entity<InputState>,
    status_msg: Option<String>,
    focus_handle: FocusHandle,
    opened_at: Instant,
    was_active: bool,
    embedded: bool,
    _activation_sub: Option<Subscription>,
}

impl PinGroupSwitcherPopup {
    pub fn new(
        services: AppServices,
        cycle_next_on_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_mode(services, cycle_next_on_open, false, window, cx)
    }

    pub fn new_embedded(
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_mode(services, false, true, window, cx)
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_rows();
        cx.notify();
    }

    fn new_with_mode(
        services: AppServices,
        cycle_next_on_open: bool,
        embedded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        if !embedded {
            window.focus(&focus_handle, cx);
        }
        let activation_sub = (!embedded).then(|| {
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active || this.opened_at.elapsed().as_millis() > 260 {
                    // 如果正在输入新组名或改名，不因短暂焦点变化误关
                    let editing = this.new_name_input.focus_handle(cx).is_focused(window)
                        || this.rename_input.focus_handle(cx).is_focused(window);
                    if !editing {
                        window.remove_window();
                    }
                }
            })
        });

        let new_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("新分组名称…"));
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入新名称…"));
        let active_group_id = services
            .settings
            .load_settings()
            .pin_prefs
            .active_group_id;

        let mut popup = Self {
            services,
            rows: Vec::new(),
            active_group_id,
            selected_idx: 0,
            sort_mode: PinGroupSortMode::Manual,
            new_name_input,
            new_color: GROUP_COLOR_SWATCHES[0].into(),
            editing_group_id: None,
            confirming_delete_id: None,
            rename_input,
            status_msg: None,
            focus_handle,
            opened_at: Instant::now(),
            was_active: window.is_window_active(),
            embedded,
            _activation_sub: activation_sub,
        };
        popup.reload_rows();
        if let Some(pos) = popup.rows.iter().position(|r| r.id == popup.active_group_id) {
            popup.selected_idx = if cycle_next_on_open && popup.rows.len() > 1 {
                (pos + 1) % popup.rows.len()
            } else {
                pos
            };
        }
        popup
    }

    fn reload_rows(&mut self) {
        let cfg = self.services.settings.load_settings();
        let active_ids: HashSet<String> = native_pin::active_pin_ids().into_iter().collect();
        let all_records = self.services.storage.pins.list().unwrap_or_default();
        let user_groups =
            list_groups_sorted_in(&self.services.storage.database, self.sort_mode)
                .unwrap_or_default();

        let assigned_set: HashSet<String> = user_groups
            .iter()
            .flat_map(|g| g.member_pin_ids.iter().cloned())
            .collect();

        let default_open = active_ids
            .iter()
            .filter(|id| !assigned_set.contains(*id))
            .count();
        let mut default_all: HashSet<String> = all_records
            .iter()
            .filter(|r| !assigned_set.contains(&r.id))
            .map(|r| r.id.clone())
            .collect();
        for id in &active_ids {
            if !assigned_set.contains(id) {
                default_all.insert(id.clone());
            }
        }

        let mut rows = Vec::with_capacity(user_groups.len() + 1);
        rows.push(GroupDisplayRow {
            id: DEFAULT_PIN_GROUP_ID.into(),
            name: cfg.pin_prefs.default_group_name,
            color: cfg.pin_prefs.default_group_color,
            is_default: true,
            open_count: default_open,
            total_count: default_all.len(),
        });

        for g in user_groups {
            let open_count = g
                .member_pin_ids
                .iter()
                .filter(|id| active_ids.contains(*id))
                .count();
            rows.push(GroupDisplayRow {
                id: g.id,
                name: g.name,
                color: g.color,
                is_default: false,
                open_count,
                total_count: g.member_pin_ids.len(),
            });
        }
        self.rows = rows;
        if self.selected_idx >= self.rows.len() {
            self.selected_idx = 0;
        }
    }

    fn activate_group(&mut self, group_id: String, close_after: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active_group_id = group_id.clone();
        self.services.router.switch_pin_group(group_id);
        if close_after && !self.embedded {
            window.remove_window();
        } else {
            self.reload_rows();
            cx.notify();
        }
    }

    fn create_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status_msg = Some("请输入分组名称".into());
            cx.notify();
            return;
        }
        match create_group_in(&self.services.storage.database, &name, Some(&self.new_color)) {
            Ok(g) => {
                self.new_name_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.status_msg = Some(format!("已创建分组「{}」", g.name));
                self.reload_rows();
                window.focus(&self.focus_handle, cx);
            }
            Err(err) => {
                self.status_msg = Some(err);
            }
        }
        cx.notify();
    }

    fn commit_rename(&mut self, group_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let next_name = self.rename_input.read(cx).value().trim().to_string();
        if next_name.is_empty() {
            self.editing_group_id = None;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        if group_id == DEFAULT_PIN_GROUP_ID {
            let mut snap = self.services.settings.load_settings();
            snap.pin_prefs.default_group_name = next_name.clone();
            if let Err(err) = self.services.settings.save_settings(snap) {
                self.status_msg = Some(err);
            } else {
                self.status_msg = Some(format!("默认分组已更名为「{next_name}」"));
            }
        } else if let Err(err) = rename_group_in(&self.services.storage.database, group_id, &next_name) {
            self.status_msg = Some(err);
        } else {
            self.status_msg = Some(format!("已更名为「{next_name}」"));
        }
        self.editing_group_id = None;
        self.reload_rows();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cycle_group_color(&mut self, group_id: &str, current_color: &str, cx: &mut Context<Self>) {
        let idx = GROUP_COLOR_SWATCHES
            .iter()
            .position(|c| c.eq_ignore_ascii_case(current_color))
            .unwrap_or(0);
        let next_color = GROUP_COLOR_SWATCHES[(idx + 1) % GROUP_COLOR_SWATCHES.len()];
        if group_id == DEFAULT_PIN_GROUP_ID {
            let mut snap = self.services.settings.load_settings();
            snap.pin_prefs.default_group_color = next_color.into();
            let _ = self.services.settings.save_settings(snap);
        } else {
            let _ = update_group_color_in(&self.services.storage.database, group_id, next_color);
        }
        self.reload_rows();
        cx.notify();
    }

    fn move_group_order(&mut self, group_id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut user_ids: Vec<String> = self
            .rows
            .iter()
            .filter(|r| !r.is_default)
            .map(|r| r.id.clone())
            .collect();
        let Some(pos) = user_ids.iter().position(|id| id == group_id) else {
            return;
        };
        let next_pos = (pos as isize + delta).clamp(0, user_ids.len().saturating_sub(1) as isize) as usize;
        if pos == next_pos {
            return;
        }
        user_ids.swap(pos, next_pos);
        if reorder_groups_in(&self.services.storage.database, &user_ids).is_ok() {
            self.sort_mode = PinGroupSortMode::Manual;
            self.reload_rows();
        }
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_name_input.focus_handle(cx).is_focused(window) {
            match ev.keystroke.key.as_str() {
                "enter" => {
                    cx.stop_propagation();
                    self.create_new_group(window, cx);
                }
                "escape" => {
                    cx.stop_propagation();
                    window.focus(&self.focus_handle, cx);
                }
                _ => {}
            }
            return;
        }
        if let Some(editing_id) = self.editing_group_id.clone() {
            if self.rename_input.focus_handle(cx).is_focused(window) {
                match ev.keystroke.key.as_str() {
                    "enter" => {
                        cx.stop_propagation();
                        self.commit_rename(&editing_id, window, cx);
                    }
                    "escape" => {
                        cx.stop_propagation();
                        self.editing_group_id = None;
                        window.focus(&self.focus_handle, cx);
                        cx.notify();
                    }
                    _ => {}
                }
                return;
            }
        }
        match ev.keystroke.key.as_str() {
            "escape" => {
                if !self.embedded {
                    cx.stop_propagation();
                    window.remove_window();
                }
            }
            "down" | "tab" | "`" => {
                cx.stop_propagation();
                if !self.rows.is_empty() {
                    self.selected_idx = (self.selected_idx + 1) % self.rows.len();
                    cx.notify();
                }
            }
            "up" => {
                cx.stop_propagation();
                if !self.rows.is_empty() {
                    self.selected_idx = (self.selected_idx + self.rows.len() - 1) % self.rows.len();
                    cx.notify();
                }
            }
            "enter" => {
                cx.stop_propagation();
                if let Some(row) = self.rows.get(self.selected_idx).cloned() {
                    self.activate_group(row.id, true, window, cx);
                }
            }
            _ => {}
        }
    }
}

impl Render for PinGroupSwitcherPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = if self.embedded {
            cx.theme().background
        } else {
            cx.theme().popover
        };
        let fg = if self.embedded {
            cx.theme().foreground
        } else {
            cx.theme().popover_foreground
        };
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let accent = cx.theme().accent;

        let sort_bar = h_flex().gap_1().items_center().children(
            [
                (PinGroupSortMode::Manual, "手动"),
                (PinGroupSortMode::Name, "名称"),
                (PinGroupSortMode::CreatedAt, "时间"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (mode, label))| {
                let active = self.sort_mode == mode;
                Button::new(("pg-sort", i)).cursor_pointer()
                    .with_size(Size::XSmall)
                    .when(active, |b| b.primary())
                    .selected(active)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sort_mode = mode;
                        this.reload_rows();
                        cx.notify();
                    }))
            }),
        );

        let mut list = v_flex().w_full().gap_1();
        for (idx, row) in self.rows.iter().cloned().enumerate() {
            let is_active = row.id == self.active_group_id;
            let is_selected = idx == self.selected_idx;
            let is_editing = self.editing_group_id.as_deref() == Some(row.id.as_str());
            let dot_color = Hsla::parse_hex(&row.color).unwrap_or(accent);
            let gid_click = row.id.clone();
            let gid_color = row.id.clone();
            let cur_color = row.color.clone();
            let gid_edit = row.id.clone();
            let cur_name = row.name.clone();
            let gid_up = row.id.clone();
            let gid_dn = row.id.clone();
            let gid_clear = row.id.clone();
            let gid_del = row.id.clone();

            let row_el = h_flex()
                .id(("pg-row", idx))
                .cursor_pointer()
                .w_full()
                .px_2p5()
                .py_1p5()
                .gap_2()
                .items_center()
                .justify_between()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(if is_selected { accent } else { border })
                .when(is_active, |el| el.bg(accent.opacity(0.12)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected_idx = idx;
                    this.activate_group(gid_click.clone(), true, window, cx);
                }))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new(("pg-color", idx)).cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .p_0()
                                .w(px(18.0))
                                .h(px(18.0))
                                .tooltip("点击切换分组颜色")
                                .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(dot_color))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.cycle_group_color(&gid_color, &cur_color, cx);
                                })),
                        )
                        .when(is_editing, |el| {
                            el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.rename_input).with_size(Size::XSmall)),
                            )
                        })
                        .when(!is_editing, |el| {
                            el.child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_medium()
                                                    .truncate()
                                                    .text_color(fg)
                                                    .child(row.name.clone()),
                                            )
                                            .when(is_active, |h| {
                                                h.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(accent)
                                                        .child("当前"),
                                                )
                                            }),
                                    )
                                    .child(div().text_xs().text_color(muted).child(format!(
                                        "未关闭 {} / 总计 {}",
                                        row.open_count, row.total_count
                                    ))),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_0p5()
                        .items_center()
                        .child(
                            Button::new(("pg-rename", idx)).cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .icon(icon(ActionIcon::Edit))
                                .tooltip("重命名分组")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.editing_group_id = Some(gid_edit.clone());
                                    this.rename_input.update(cx, |i, cx| {
                                        i.set_value(cur_name.clone(), window, cx);
                                        i.focus(window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                        .when(!row.is_default, |h| {
                            h.child(
                                Button::new(("pg-up", idx)).cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .icon(icon(ActionIcon::ArrowUp))
                                    .tooltip("上移排序")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.move_group_order(&gid_up, -1, cx);
                                    })),
                            )
                            .child(
                                Button::new(("pg-dn", idx)).cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .icon(icon(ActionIcon::ArrowDown))
                                    .tooltip("下移排序")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.move_group_order(&gid_dn, 1, cx);
                                    })),
                            )
                            .child(
                                Button::new(("pg-clear", idx)).cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .icon(icon(ActionIcon::ClearAll))
                                    .tooltip("清空分组（成员退回默认分组）")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        match clear_group_in(&this.services.storage.database, &gid_clear) {
                                            Ok(n) => {
                                                this.status_msg = Some(format!("已清空分组（移出 {} 张贴图）", n.len()));
                                                this.reload_rows();
                                            }
                                            Err(e) => this.status_msg = Some(e),
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child({
                                let is_confirming =
                                    self.confirming_delete_id.as_deref() == Some(gid_del.as_str());
                                let gid_req = gid_del.clone();
                                InlinePopconfirm::new(("pg-del", idx), is_confirming)
                                    .prompt("确认删组？")
                                    .trigger_tooltip("删除分组（贴图自动迁移至默认分组）")
                                    .on_request(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.confirming_delete_id = Some(gid_req.clone());
                                        cx.notify();
                                    }))
                                    .on_cancel(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.confirming_delete_id = None;
                                        cx.notify();
                                    }))
                                    .on_confirm(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.confirming_delete_id = None;
                                        match delete_group_with_migration_in(
                                            &this.services.storage.database,
                                            &gid_del,
                                            Some(DEFAULT_PIN_GROUP_ID),
                                        ) {
                                            Ok(()) => {
                                                this.status_msg = Some("已删除分组并迁移贴图至默认分组".into());
                                                if this.active_group_id == gid_del {
                                                    this.activate_group(
                                                        DEFAULT_PIN_GROUP_ID.into(),
                                                        false,
                                                        window,
                                                        cx,
                                                    );
                                                } else {
                                                    this.reload_rows();
                                                }
                                            }
                                            Err(e) => this.status_msg = Some(e),
                                        }
                                        cx.notify();
                                    }))
                            })
                        }),
                );
            list = list.child(row_el);
        }

        let mut swatch_row = h_flex().gap_1().items_center();
        for (i, hex) in GROUP_COLOR_SWATCHES.iter().enumerate() {
            let active = self.new_color.eq_ignore_ascii_case(hex);
            let hex_owned = (*hex).to_string();
            let col = Hsla::parse_hex(hex).unwrap_or(accent);
            swatch_row = swatch_row.child(
                Button::new(("pg-new-c", i)).cursor_pointer()
                    .with_size(Size::XSmall)
                    .p_0()
                    .w(px(18.0))
                    .h(px(18.0))
                    .when(active, |b| b.secondary())
                    .when(!active, |b| b.ghost())
                    .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(col))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_color = hex_owned.clone();
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .id("pin-group-switcher-root")
            .size_full()
            .bg(bg)
            .text_color(fg)
            .when(!self.embedded, |el| {
                el.border_1().border_color(border).rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg).p_3()
            })
            .when(self.embedded, |el| el.px_6().py_4())
            .gap_2p5()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_sm().font_semibold().child("贴图分组工作空间"))
                                    .child(CountBadge::new(self.rows.len())),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("点击或")
                                    .child(KeyCap::new("Enter"))
                                    .child("切换分组 ·")
                                    .child(KeyCap::combo("Ctrl+5"))
                                    .child("循环切换"),
                            ),
                    )
                    .child(sort_bar),
            )
            .child(Separator::horizontal())
            .child(
                div()
                    .id("pg-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(list),
            )
            .child(Separator::horizontal())
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.new_name_input).with_size(Size::Small)),
                            )
                            .child(
                                Button::new("pg-create-btn").cursor_pointer()
                                    .with_size(Size::Small)
                                    .primary()
                                    .label("新建")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_new_group(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(swatch_row)
                            .when_some(self.status_msg.clone(), |h, msg| {
                                h.child(div().text_xs().text_color(muted).truncate().child(msg))
                            }),
                    ),
            )
    }
}
