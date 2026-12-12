//! Main Configuration Center shell (`gpui-kit 0.13`).
//!
//! Faithful v1→v2 3-layer tonal depth layout:
//! - Outer canvas (`p.bg`, 10px padding)
//! - Floating rounded left sidebar (`p.sider`, 10px radius) with real PNG DockMapper logo,
//!   collapsible icon rail (212px / 64px), Lucide SVG nav items, and bottom-pinned Settings
//! - Floating rounded header bar (`p.sider_head`, 56px height) with active page icon + title,
//!   native drag region, GitHub button, Light/Dark quick toggle, and window controls

use crate::components::{hex_to_hsla, hsla_to_hex, shortcut_select::ShortcutChangedEvent};
use crate::pages::{
    clipboard::{render_clipboard_page, ClipFilter, ClipboardControls},
    dashboard::{render_dashboard, DashboardControls},
    key_mapper::{render_key_mapper, KeyMapperControls},
    key_visualizer::{render_key_visualizer, KeyVisualizerControls},
    screenshot::{
        render_screenshot_page, ScreenshotPageInputs, ScreenshotSubTab,
    },
    settings::{render_settings_page, SettingsControls},
    widget_settings::{render_widget_settings, WidgetControls},
};
use crate::state::DockMapperGlobal;
use crate::theme_tokens::{
    icon_button, lucide, resolve_palette, sync_gpui_theme, toast_error, toast_info, toast_success,
    ResolvedPalette,
};
use crate::windows::history_preview::decode_render_image;
use dock_mapper_core::{
    events::{DomainEvent, PageKey},
    translation, widget,
    AppContext as CoreContext,
};
use dock_mapper_native_win::{
    d2d_layered::system_uses_light_theme, key_hud::publish_key_visualizer_config, shell,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    color_picker::ColorPickerEvent,
    input::InputEvent,
    scroll::ScrollableElement,
    select::SelectEvent,
    slider::SliderEvent,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;

const APP_LOGO_PNG: &[u8] = include_bytes!("../../../resources/icons/64x64.png");
const REPOSITORY_URL: &str = "https://github.com/luqiangbo/dock-mapper";

struct NavMeta {
    key: PageKey,
    label: &'static str,
    icon: IconName,
}

const PRIMARY_NAV: &[NavMeta] = &[
    NavMeta {
        key: PageKey::Dashboard,
        label: "仪表盘",
        icon: IconName::LayoutDashboard,
    },
    NavMeta {
        key: PageKey::KeyMapper,
        label: "按键映射",
        icon: IconName::Keyboard,
    },
    NavMeta {
        key: PageKey::KeyVisualizer,
        label: "按键展示",
        icon: IconName::Captions,
    },
    NavMeta {
        key: PageKey::Screenshot,
        label: "截图",
        icon: IconName::Camera,
    },
    NavMeta {
        key: PageKey::Clipboard,
        label: "剪贴板历史",
        icon: IconName::ClipboardList,
    },
    NavMeta {
        key: PageKey::Widget,
        label: "任务栏挂件",
        icon: IconName::PanelBottom,
    },
];

const SETTINGS_NAV: NavMeta = NavMeta {
    key: PageKey::Settings,
    label: "全局设置",
    icon: IconName::Settings,
};

fn nav_meta(key: PageKey) -> &'static NavMeta {
    PRIMARY_NAV
        .iter()
        .find(|n| n.key == key)
        .unwrap_or(&SETTINGS_NAV)
}

pub struct MainShell {
    ctx: Arc<CoreContext>,
    page: PageKey,
    sidebar_width: f32,
    sidebar_user_collapsed: Option<bool>,
    sidebar_dragging: bool,
    logo_image: Option<Arc<RenderImage>>,
    dashboard_controls: DashboardControls,
    clip_filter: ClipFilter,
    clip_compact_list: bool,
    clip_controls: ClipboardControls,
    clip_expanded: HashSet<String>,
    widget_controls: WidgetControls,
    key_mapper_controls: KeyMapperControls,
    key_visualizer_controls: KeyVisualizerControls,
    settings_controls: SettingsControls,
    shot_subtab: ScreenshotSubTab,
    shot_inputs: ScreenshotPageInputs,
    thumb_cache: crate::state::ThumbCache,
    checking_update: bool,
    dark_mode: bool,
    _subs: Vec<Subscription>,
}

impl MainShell {
    pub fn new(
        ctx: Arc<CoreContext>,
        initial_page: PageKey,
        initial_tab: Option<dock_mapper_core::events::ScreenshotTab>,
        dark_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let logo_image = decode_render_image(APP_LOGO_PNG).ok().map(|(img, _, _)| img);
        let cfg_snapshot = ctx
            .state
            .config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let clip_cfg = ctx.clipboard.get_config().unwrap_or_default();
        let saved_trans = translation::get_translation_settings(&ctx.state).ok();
        let init_palette = resolve_palette(
            &cfg_snapshot.theme_preset,
            cfg_snapshot.theme_accent.as_deref(),
            dark_mode,
        );

        let dashboard_controls = DashboardControls::new(window, cx);
        let clip_controls = ClipboardControls::new(&clip_cfg, window, cx);
        let widget_controls = WidgetControls::new(&cfg_snapshot.widget_config, window, cx);
        let key_mapper_controls = KeyMapperControls::new(window, cx);
        let key_visualizer_controls =
            KeyVisualizerControls::new(&cfg_snapshot.key_visualizer_config, cx);
        let settings_controls = SettingsControls::new(
            cfg_snapshot.theme_accent.as_deref(),
            init_palette.primary,
            &cfg_snapshot.ui_font,
            window,
            cx,
        );
        let shot_inputs = ScreenshotPageInputs::new(
            &cfg_snapshot.screenshot_config,
            saved_trans.as_ref(),
            window,
            cx,
        );

        let mut subs: Vec<Subscription> = Vec::new();

        // W06: Follow Windows system light/dark theme switches automatically when theme_mode == "system"
        subs.push(cx.observe_window_appearance(window, |this, window, cx| {
            let (mode, preset, accent) = this
                .ctx
                .state
                .config
                .lock()
                .ok()
                .map(|c| {
                    (
                        c.theme_mode.clone(),
                        c.theme_preset.clone(),
                        c.theme_accent.clone(),
                    )
                })
                .unwrap_or_else(|| ("system".into(), "default".into(), None));
            if mode.eq_ignore_ascii_case("system") {
                let sys_dark = matches!(
                    window.appearance(),
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                );
                if this.dark_mode != sys_dark {
                    this.dark_mode = sys_dark;
                    if let Some(g) = cx.try_global::<DockMapperGlobal>() {
                        if let Ok(mut d) = g.dark_mode.lock() {
                            *d = sys_dark;
                        }
                    }
                    let pal = resolve_palette(&preset, accent.as_deref(), sys_dark);
                    sync_gpui_theme(&pal, Some(window), cx);
                    cx.notify();
                }
            }
        }));

        // Search inputs refresh on change
        subs.push(cx.subscribe(&dashboard_controls.log_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&clip_controls.search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&shot_inputs.history_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(
            &shot_inputs.history_date_start,
            |this, _, ev: &gpui_kit::component::date_picker::DatePickerEvent, cx| {
                if matches!(ev, gpui_kit::component::date_picker::DatePickerEvent::Change(_)) {
                    let s = match this.shot_inputs.history_date_start.read(cx).date() {
                        gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
                        _ => String::new(),
                    };
                    let e = match this.shot_inputs.history_date_end.read(cx).date() {
                        gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
                        _ => String::new(),
                    };
                    if crate::components::detail_sheets::matches_local_date_bounds(0, &s, &e).is_ok() {
                        this.shot_inputs.last_valid_date_bounds = (s, e);
                    }
                    this.save_ui_prefs(cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.history_date_end,
            |this, _, ev: &gpui_kit::component::date_picker::DatePickerEvent, cx| {
                if matches!(ev, gpui_kit::component::date_picker::DatePickerEvent::Change(_)) {
                    let s = match this.shot_inputs.history_date_start.read(cx).date() {
                        gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
                        _ => String::new(),
                    };
                    let e = match this.shot_inputs.history_date_end.read(cx).date() {
                        gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
                        _ => String::new(),
                    };
                    if crate::components::detail_sheets::matches_local_date_bounds(0, &s, &e).is_ok() {
                        this.shot_inputs.last_valid_date_bounds = (s, e);
                    }
                    this.save_ui_prefs(cx);
                    cx.notify();
                }
            },
        ));

        // B05: Clipboard ShortcutSelect & NumberInputs (validate on Blur/Enter, allow transient empty, real error feedback)
        subs.push(cx.subscribe_in(
            &clip_controls.shortcut,
            window,
            |this, _, ev: &ShortcutChangedEvent, w, cx| {
                if !ev.0.trim().is_empty() && shell::parse_hotkey(&ev.0).is_none() {
                    toast_error(format!("快捷键格式无效：{}", ev.0), w, cx);
                    return;
                }
                let mut next = this.ctx.clipboard.get_config().unwrap_or_default();
                next.shortcut = ev.0.clone();
                match this
                    .ctx
                    .clipboard
                    .update_config(&this.ctx.db, &this.ctx.events, next)
                {
                    Ok(_) => {
                        this.ctx.events.publish(DomainEvent::HotkeysChanged);
                        toast_success(format!("快速粘贴快捷键已更新为 {}", ev.0), w, cx);
                        cx.notify();
                    }
                    Err(e) => toast_error(e, w, cx),
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &clip_controls.max_items,
            window,
            |this, ent, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let raw = ent.read(cx).value().trim().to_string();
                    match raw.parse::<u32>() {
                        Ok(val) if (50..=5000).contains(&val) => {
                            let mut next = this.ctx.clipboard.get_config().unwrap_or_default();
                            if next.max_items != val {
                                next.max_items = val;
                                match this.ctx.clipboard.update_config(&this.ctx.db, &this.ctx.events, next) {
                                    Ok(_) => {
                                        toast_success(format!("剪贴板最大保留条数已更新为 {val} 条"), w, cx);
                                        cx.notify();
                                    }
                                    Err(e) => toast_error(e, w, cx),
                                }
                            }
                        }
                        _ => {
                            let fallback = this.ctx.clipboard.get_config().unwrap_or_default().max_items;
                            ent.update(cx, |s, cx| s.set_value(fallback.to_string(), w, cx));
                            toast_error("最大保留条数须在 50–5000 之间，已恢复原值", w, cx);
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &clip_controls.max_age_days,
            window,
            |this, ent, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let raw = ent.read(cx).value().trim().to_string();
                    match raw.parse::<u32>() {
                        Ok(val) if (1..=365).contains(&val) => {
                            let mut next = this.ctx.clipboard.get_config().unwrap_or_default();
                            if next.max_age_days != val {
                                next.max_age_days = val;
                                match this.ctx.clipboard.update_config(&this.ctx.db, &this.ctx.events, next) {
                                    Ok(_) => {
                                        toast_success(format!("剪贴板最大保留天数已更新为 {val} 天"), w, cx);
                                        cx.notify();
                                    }
                                    Err(e) => toast_error(e, w, cx),
                                }
                            }
                        }
                        _ => {
                            let fallback = this.ctx.clipboard.get_config().unwrap_or_default().max_age_days;
                            ent.update(cx, |s, cx| s.set_value(fallback.to_string(), w, cx));
                            toast_error("最大保留天数须在 1–365 之间，已恢复原值", w, cx);
                        }
                    }
                }
            },
        ));

        // Key Visualizer Sliders (live preview + immediate HUD sync)
        subs.push(cx.subscribe(
            &key_visualizer_controls.font_size_slider,
            |this, _, ev: &SliderEvent, cx| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = ev;
                let px_val = (v.start().round() as u16).clamp(16, 48);
                this.update_key_visualizer(cx, |c| c.font_size = px_val);
            },
        ));
        subs.push(cx.subscribe(
            &key_visualizer_controls.scale_slider,
            |this, _, ev: &SliderEvent, cx| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = ev;
                let pct = (v.start().round() as u16).clamp(75, 200);
                this.update_key_visualizer(cx, |c| c.scale_percent = pct);
            },
        ));
        subs.push(cx.subscribe(
            &key_visualizer_controls.opacity_slider,
            |this, _, ev: &SliderEvent, cx| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = ev;
                let op = (v.start().round() as u8).clamp(20, 100);
                this.update_key_visualizer(cx, |c| c.text_opacity = op);
            },
        ));

        // Widget Selects & 7 Layout NumberInputs
        subs.push(cx.subscribe_in(
            &widget_controls.layout_mode,
            window,
            |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(mode)) = ev {
                    this.update_widget_cfg(w, cx, None, |c| c.layout.mode = *mode);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &widget_controls.refresh_interval,
            window,
            |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(secs)) = ev {
                    this.update_widget_cfg(w, cx, None, |c| c.refresh_interval_secs = *secs);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &widget_controls.speed_unit,
            window,
            |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(unit)) = ev {
                    this.update_widget_cfg(w, cx, None, |c| c.speed_unit = *unit);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &widget_controls.network_adapter,
            window,
            |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(name)) = ev {
                    let next_nic = (!name.trim().is_empty()).then(|| name.clone());
                    let msg = match &next_nic {
                        Some(n) => format!("已锁定监测网卡：{n}"),
                        None => "已切换为自动选择默认路由物理网卡".into(),
                    };
                    this.update_widget_cfg(w, cx, Some(msg), |c| c.network_interface = next_nic);
                }
            },
        ));
        macro_rules! sub_wg_num {
            ($ent:expr, $ty:ty, $apply:expr) => {
                subs.push(cx.subscribe_in(&$ent, window, |this, ent, ev: &InputEvent, w, cx| {
                    if matches!(ev, InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        if let Ok(v) = ent.read(cx).value().trim().parse::<$ty>() {
                            this.update_widget_cfg(w, cx, None, |c| $apply(c, v));
                        }
                    }
                }));
            };
        }
        sub_wg_num!(widget_controls.num_font_size, u8, |c: &mut widget::WidgetConfig, v| {
            c.layout.font_size = v;
        });
        sub_wg_num!(widget_controls.num_icon_size, u8, |c: &mut widget::WidgetConfig, v| {
            c.layout.icon_size = v;
        });
        sub_wg_num!(widget_controls.num_metric_gap, u8, |c: &mut widget::WidgetConfig, v| {
            c.layout.metric_gap = v;
        });
        sub_wg_num!(
            widget_controls.num_horizontal_padding,
            u8,
            |c: &mut widget::WidgetConfig, v| {
                c.layout.horizontal_padding = v;
            }
        );
        sub_wg_num!(widget_controls.num_task_list_gap, u8, |c: &mut widget::WidgetConfig, v| {
            c.layout.task_list_gap = v;
        });
        sub_wg_num!(widget_controls.num_tray_gap, u8, |c: &mut widget::WidgetConfig, v| {
            c.layout.tray_gap = v;
        });
        sub_wg_num!(widget_controls.num_vertical_offset, i8, |c: &mut widget::WidgetConfig, v| {
            c.layout.vertical_offset = v;
        });

        // Settings ColorPicker & UI Font Select
        subs.push(cx.subscribe_in(
            &settings_controls.accent_picker,
            window,
            |this, _, ev: &ColorPickerEvent, w, cx| {
                let ColorPickerEvent::Change(col_opt) = ev;
                let hex = col_opt.map(hsla_to_hex);
                this.apply_accent_color(hex, w, cx);
            },
        ));
        subs.push(cx.subscribe_in(
            &settings_controls.ui_font_select,
            window,
            |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(font_val)) = ev {
                    if let Ok(mut guard) = this.ctx.state.config.lock() {
                        guard.ui_font = font_val.clone();
                    }
                    match this.ctx.state.persist_config() {
                        Ok(_) => {
                            let label = if font_val.is_empty() {
                                "跟随系统默认"
                            } else {
                                font_val.as_str()
                            };
                            toast_success(format!("界面字体已设为：{label}"), w, cx);
                            cx.notify();
                        }
                        Err(e) => toast_error(e, w, cx),
                    }
                }
            },
        ));

        // Screenshot 5 ShortcutSelects, filename_prefix, color_format, size_unit & Translation Selects
        macro_rules! sub_shot_sc {
            ($ent:expr, $title:literal, $setter:expr) => {
                subs.push(cx.subscribe_in(&$ent, window, |this, _, ev: &ShortcutChangedEvent, w, cx| {
                    if let Ok(mut guard) = this.ctx.state.config.lock() {
                        $setter(&mut guard.screenshot_config, ev.0.clone());
                    }
                    match this.ctx.state.persist_config() {
                        Ok(_) => {
                            this.ctx.events.publish(DomainEvent::HotkeysChanged);
                            toast_success(format!("{}已更新为 {}", $title, ev.0), w, cx);
                            cx.notify();
                        }
                        Err(e) => toast_error(e, w, cx),
                    }
                }));
            };
        }
        sub_shot_sc!(shot_inputs.sc_capture, "区域截图快捷键", |c: &mut dock_mapper_core::config::ScreenshotConfig, v| c.shortcut = v);
        sub_shot_sc!(shot_inputs.sc_ocr, "快速 OCR 快捷键", |c: &mut dock_mapper_core::config::ScreenshotConfig, v| c.quick_ocr_shortcut = v);
        sub_shot_sc!(shot_inputs.sc_pin, "贴图快捷键", |c: &mut dock_mapper_core::config::ScreenshotConfig, v| c.pin_shortcut = v);
        sub_shot_sc!(shot_inputs.sc_toggle_pin, "显隐贴图快捷键", |c: &mut dock_mapper_core::config::ScreenshotConfig, v| c.toggle_pin_shortcut = v);
        sub_shot_sc!(shot_inputs.sc_history, "截图历史快捷键", |c: &mut dock_mapper_core::config::ScreenshotConfig, v| c.history_shortcut = v);

        subs.push(cx.subscribe(
            &shot_inputs.filename_prefix,
            |this, ent, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. } | InputEvent::Change) {
                    let raw = ent.read(cx).value().trim().to_string();
                    if !raw.is_empty() {
                        let changed = this
                            .ctx
                            .state
                            .config
                            .lock()
                            .map(|mut g| {
                                if g.screenshot_config.filename_prefix != raw {
                                    g.screenshot_config.filename_prefix = raw;
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap_or(false);
                        if changed {
                            let _ = this.ctx.state.persist_config();
                            cx.notify();
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.color_format_select,
            |this, _, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = ev {
                    if let Ok(mut g) = this.ctx.state.config.lock() {
                        g.screenshot_config.color_copy_format = *fmt;
                    }
                    let _ = this.ctx.state.persist_config();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.size_unit_select,
            |this, _, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(Some(unit)) = ev {
                    if let Ok(mut g) = this.ctx.state.config.lock() {
                        g.screenshot_config.capture_size_unit = *unit;
                    }
                    let _ = this.ctx.state.persist_config();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.trans_provider_select,
            |this, _, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(Some(prov)) = ev {
                    this.shot_inputs.trans_provider = *prov;
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.trans_source_select,
            |this, _, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(Some(lang)) = ev {
                    this.shot_inputs.trans_source = *lang;
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &shot_inputs.trans_target_select,
            |this, _, ev: &SelectEvent<_>, cx| {
                if let SelectEvent::Confirm(Some(lang)) = ev {
                    this.shot_inputs.trans_target = *lang;
                    cx.notify();
                }
            },
        ));

        // Subscribe to real-time core telemetry/clipboard/history updates while main window is open.
        let mut rx = ctx.events.subscribe();
        let tokio_rt = ctx.tokio_rt.clone();
        cx.spawn(async move |this: WeakEntity<MainShell>, cx: &mut AsyncApp| {
            loop {
                let recv = tokio_rt.spawn({
                    let mut rx_opt = None;
                    std::mem::swap(&mut rx_opt, &mut Some(rx));
                    async move {
                        let mut r = rx_opt.unwrap();
                        let res = r.recv().await;
                        (res, r)
                    }
                });
                let Ok((res, next_rx)) = recv.await else { break };
                rx = next_rx;
                match res {
                    Ok(
                        DomainEvent::SysStatusUpdated(_)
                        | DomainEvent::ClipboardUpdated
                        | DomainEvent::HistoryUpdated
                        | DomainEvent::PinsChanged
                        | DomainEvent::PinGroupsUpdated
                        | DomainEvent::KeyMappingChanged { .. }
                        | DomainEvent::WidgetConfigChanged(_),
                    ) => {
                        let keep = this.update(cx, |_, cx| cx.notify()).is_ok();
                        if !keep {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
        })
        .detach();

        let ui_prefs = crate::state::UiPreferences::load(&ctx.app_data_dir);
        let mut shot_inputs = shot_inputs;
        shot_inputs.history_oldest_first = ui_prefs.history_oldest_first;
        shot_inputs.history_fav_first = ui_prefs.history_fav_first;
        shot_inputs.history_cols = ui_prefs.history_cols;
        if let Some(ref ds) = ui_prefs.history_date_start {
            if let Ok(parsed) = ds.trim().parse() {
                shot_inputs.history_date_start.update(cx, |s, cx| {
                    s.set_date(
                        gpui_kit::component::calendar::Date::Single(Some(parsed)),
                        window,
                        cx,
                    );
                });
                shot_inputs.last_valid_date_bounds.0 = ds.clone();
            }
        }
        if let Some(ref de) = ui_prefs.history_date_end {
            if let Ok(parsed) = de.trim().parse() {
                shot_inputs.history_date_end.update(cx, |s, cx| {
                    s.set_date(
                        gpui_kit::component::calendar::Date::Single(Some(parsed)),
                        window,
                        cx,
                    );
                });
                shot_inputs.last_valid_date_bounds.1 = de.clone();
            }
        }
        let mut shell = Self {
            ctx,
            page: initial_page,
            sidebar_width: ui_prefs.sidebar_width,
            sidebar_user_collapsed: ui_prefs.sidebar_user_collapsed,
            sidebar_dragging: false,
            logo_image,
            dashboard_controls,
            clip_filter: ClipFilter::All,
            clip_compact_list: ui_prefs.clip_compact_list,
            clip_controls,
            clip_expanded: HashSet::new(),
            widget_controls,
            key_mapper_controls,
            key_visualizer_controls,
            settings_controls,
            shot_subtab: match initial_tab {
                Some(dock_mapper_core::events::ScreenshotTab::History) => ScreenshotSubTab::History,
                Some(dock_mapper_core::events::ScreenshotTab::Translation) => {
                    ScreenshotSubTab::Translation
                }
                _ => ScreenshotSubTab::Settings,
            },
            shot_inputs,
            thumb_cache: crate::state::ThumbCache::default(),
            checking_update: false,
            dark_mode,
            _subs: subs,
        };
        if shell.page == PageKey::Dashboard {
            shell.refresh_dashboard_logs(cx);
        }
        shell
    }

    /// D02: Load local diagnostic logs off the UI thread so telemetry refreshes never stall rendering.
    fn refresh_dashboard_logs(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_controls.log_loading {
            return;
        }
        self.dashboard_controls.logs_initialized = true;
        let Some(diag) = self.ctx.diagnostics.clone() else {
            self.dashboard_controls.cached_logs.clear();
            self.dashboard_controls.log_load_error = Some("诊断日志服务未初始化".into());
            cx.notify();
            return;
        };
        self.dashboard_controls.log_loading = true;
        self.dashboard_controls.log_load_error = None;
        cx.notify();
        let rt = self.ctx.tokio_rt.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let res = rt
                .spawn_blocking(move || {
                    dock_mapper_core::diagnostics::read_recent_log_text(&diag.log_dir, 80)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.dashboard_controls.log_loading = false;
                match res {
                    Ok(Ok(text)) => {
                        this.dashboard_controls.cached_logs = text;
                        this.dashboard_controls.log_load_error = None;
                    }
                    Ok(Err(e)) => {
                        this.dashboard_controls.log_load_error = Some(e);
                    }
                    Err(e) => {
                        this.dashboard_controls.log_load_error = Some(format!("后台日志任务异常：{e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_ui_prefs(&self, cx: &App) {
        let start_val = match self.shot_inputs.history_date_start.read(cx).date() {
            gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
            _ => String::new(),
        };
        let end_val = match self.shot_inputs.history_date_end.read(cx).date() {
            gpui_kit::component::calendar::Date::Single(Some(d)) => d.to_string(),
            _ => String::new(),
        };
        let valid_dates = crate::components::detail_sheets::matches_local_date_bounds(
            0, &start_val, &end_val,
        )
        .is_ok();
        let prev = crate::state::UiPreferences::load(&self.ctx.app_data_dir);
        let (history_date_start, history_date_end) = if valid_dates {
            (
                (!start_val.is_empty()).then_some(start_val),
                (!end_val.is_empty()).then_some(end_val),
            )
        } else {
            (prev.history_date_start, prev.history_date_end)
        };
        crate::state::UiPreferences {
            sidebar_width: self.sidebar_width,
            sidebar_user_collapsed: self.sidebar_user_collapsed,
            clip_compact_list: self.clip_compact_list,
            history_oldest_first: self.shot_inputs.history_oldest_first,
            history_fav_first: self.shot_inputs.history_fav_first,
            history_cols: self.shot_inputs.history_cols,
            history_date_start,
            history_date_end,
        }
        .save(&self.ctx.app_data_dir);
    }

    pub fn navigate(
        &mut self,
        page: PageKey,
        tab: Option<dock_mapper_core::events::ScreenshotTab>,
        cx: &mut Context<Self>,
    ) {
        self.page = page;
        if page == PageKey::Screenshot {
            if let Some(tab) = tab {
                self.shot_subtab = match tab {
                    dock_mapper_core::events::ScreenshotTab::Settings => ScreenshotSubTab::Settings,
                    dock_mapper_core::events::ScreenshotTab::History => ScreenshotSubTab::History,
                    dock_mapper_core::events::ScreenshotTab::Translation => {
                        ScreenshotSubTab::Translation
                    }
                };
            }
        }
        cx.notify();
    }

    fn update_key_visualizer(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut dock_mapper_core::config::KeyVisualizerConfig),
    ) {
        let next = self
            .ctx
            .state
            .config
            .lock()
            .map(|mut g| {
                edit(&mut g.key_visualizer_config);
                g.key_visualizer_config.clone()
            })
            .ok();
        if let Some(cfg) = next {
            let _ = self.ctx.state.persist_config();
            publish_key_visualizer_config(&self.ctx.events, cfg);
            cx.notify();
        }
    }

    fn update_widget_cfg(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        toast: Option<String>,
        edit: impl FnOnce(&mut widget::WidgetConfig),
    ) {
        let mut next = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| c.widget_config.clone())
            .unwrap_or_default();
        edit(&mut next);
        next.normalize();
        match widget::update_widget_config(
            &self.ctx.state,
            &self.ctx.sys_monitor,
            &self.ctx.events,
            next,
        ) {
            Ok(_) => {
                if let Some(msg) = toast {
                    toast_success(msg, window, cx);
                }
                cx.notify();
            }
            Err(e) => toast_error(e, window, cx),
        }
    }

    fn apply_accent_color(
        &mut self,
        accent_opt: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut guard) = self.ctx.state.config.lock() {
            guard.theme_accent = accent_opt.clone();
        }
        let _ = self.ctx.state.persist_config();
        let pal = self.current_palette();
        sync_gpui_theme(&pal, Some(window), cx);
        let picker_color = accent_opt
            .as_deref()
            .and_then(hex_to_hsla)
            .unwrap_or(pal.primary);
        self.settings_controls
            .accent_picker
            .update(cx, |s, cx| s.set_value(picker_color, window, cx));
        cx.notify();
    }

    pub fn current_palette(&self) -> ResolvedPalette {
        let (preset, accent) = self
            .ctx
            .state
            .config
            .lock()
            .map(|c| (c.theme_preset.clone(), c.theme_accent.clone()))
            .unwrap_or_default();
        resolve_palette(&preset, accent.as_deref(), self.dark_mode)
    }

    fn apply_theme_mode(
        &mut self,
        mode: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let want_dark = match mode {
            "light" => false,
            "dark" => true,
            _ => !system_uses_light_theme(),
        };
        let next_preset = if want_dark {
            "cool-mist"
        } else {
            "crisp-daylight"
        };
        if let Ok(mut guard) = self.ctx.state.config.lock() {
            guard.theme_mode = mode.to_string();
            let cur_is_dark = crate::theme_tokens::find_preset(&guard.theme_preset, want_dark).is_dark;
            if guard.theme_preset.is_empty() || cur_is_dark != want_dark {
                guard.theme_preset = next_preset.to_string();
            }
        }
        let _ = self.ctx.state.persist_config();
        let pal = self.current_palette();
        self.dark_mode = pal.is_dark;
        sync_gpui_theme(&pal, Some(window), cx);
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut g) = global.dark_mode.lock() {
                *g = pal.is_dark;
            }
        }
        cx.notify();
    }

    fn apply_theme_preset(
        &mut self,
        preset_id: &str,
        clear_accent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut guard) = self.ctx.state.config.lock() {
            guard.theme_preset = preset_id.to_string();
            if clear_accent {
                guard.theme_accent = None;
            }
        }
        let _ = self.ctx.state.persist_config();
        let pal = self.current_palette();
        self.dark_mode = pal.is_dark;
        sync_gpui_theme(&pal, Some(window), cx);
        if let Some(global) = cx.try_global::<DockMapperGlobal>() {
            if let Ok(mut g) = global.dark_mode.lock() {
                *g = pal.is_dark;
            }
        }
        cx.notify();
    }

    fn render_nav_row(
        &self,
        item: &'static NavMeta,
        collapsed: bool,
        p: &ResolvedPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.page == item.key;
        let key = item.key;
        let hover = p.hover_bg;
        let tip_label = item.label;
        div()
            .id(("nav-row", item.key as usize))
            .relative()
            .flex()
            .items_center()
            .when(collapsed, |d| d.justify_center())
            .gap_3()
            .h(px(38.0))
            .px(if collapsed { px(0.0) } else { px(12.0) })
            .rounded(px(6.0))
            .cursor_pointer()
            .bg(if active {
                p.primary_soft
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            })
            .hover(move |s| if active { s } else { s.bg(hover) })
            .when(active && !collapsed, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(8.0))
                        .bottom(px(8.0))
                        .w(px(3.0))
                        .rounded_full()
                        .bg(p.primary),
                )
            })
            .when(collapsed, |d| {
                d.tooltip(move |w, cx| Tooltip::new(tip_label).build(w, cx))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = key;
                if let Some(global) = cx.try_global::<DockMapperGlobal>() {
                    if let Ok(mut g) = global.current_page.lock() {
                        *g = key;
                    }
                }
                cx.notify();
            }))
            .child(lucide(
                item.icon.clone(),
                17.0,
                if active { p.primary } else { p.text_secondary },
            ))
            .when(!collapsed, |d| {
                d.child(
                    div()
                        .text_sm()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { p.primary } else { p.text })
                        .child(item.label),
                )
            })
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current_palette();
        let active_meta = nav_meta(self.page);
        let viewport_w = f32::from(window.viewport_size().width).max(600.0);
        // Auto-collapse sidebar to 64px icon rail below 860px unless manually overridden
        let collapsed = self
            .sidebar_user_collapsed
            .unwrap_or(viewport_w < 860.0);
        let active_sider_w = if collapsed {
            64.0
        } else {
            self.sidebar_width.clamp(176.0, 264.0)
        };
        let workspace_width = (viewport_w - active_sider_w - 48.0).max(320.0);
        let logo_img = self.logo_image.clone();

        // Sidebar primary navigation list
        let mut nav_list = div().flex().flex_col().gap_1().flex_1().p_2();
        for item in PRIMARY_NAV {
            nav_list = nav_list.child(self.render_nav_row(item, collapsed, &p, cx));
        }
        let settings_row = div()
            .p_2()
            .border_t_1()
            .border_color(p.sider_border)
            .child(self.render_nav_row(&SETTINGS_NAV, collapsed, &p, cx));

        // Floating rounded left sidebar (resizable 176–264px + responsive auto-collapse)
        let sidebar = div()
            .w(px(active_sider_w))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .bg(p.sider)
            .border_1()
            .border_color(p.sider_border)
            .overflow_hidden()
            .child(
                // Brand header (56px, exact v1 layout: 32x32 logo + 15px bold DockMapper)
                div()
                    .h(px(56.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(collapsed, |d| d.justify_center())
                    .when(!collapsed, |d| d.px_4())
                    .bg(p.sider_head)
                    .border_b_1()
                    .border_color(p.sider_border)
                    .child(
                        div()
                            .id("brand-toggle")
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .cursor_pointer()
                            .tooltip(|w, cx| Tooltip::new("点击折叠/展开侧边栏").build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sidebar_user_collapsed = Some(!collapsed);
                                cx.notify();
                            }))
                            .when_some(logo_img, |el, logo| {
                                el.child(
                                    img(logo)
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .rounded(px(7.0))
                                        .flex_shrink_0(),
                                )
                            })
                            .when(!collapsed, |el| {
                                el.child(
                                    div()
                                        .text_size(px(15.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text)
                                        .child("DockMapper"),
                                )
                            }),
                    ),
            )
            .child(nav_list)
            .child(settings_row);

        // Floating rounded workspace header bar (56px, exact v1 layout)
        let header = div()
            .h(px(56.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .rounded(px(10.0))
            .bg(p.sider_head)
            .border_1()
            .border_color(p.sider_border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(lucide(active_meta.icon.clone(), 19.0, p.primary))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(active_meta.label),
                    ),
            )
            .child(
                // Native draggable window area between title and action buttons
                div()
                    .flex_1()
                    .h_full()
                    .mx_2()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        icon_button("hdr-github", IconName::Github, "打开 GitHub 仓库", &p, false)
                            .on_click(|_, _, _| {
                                let _ = shell::open_external_url(REPOSITORY_URL);
                            }),
                    )
                    .child(
                        icon_button(
                            "hdr-theme",
                            if p.is_dark {
                                IconName::Sun
                            } else {
                                IconName::Moon
                            },
                            if p.is_dark {
                                "切换浅色主题"
                            } else {
                                "切换深色主题"
                            },
                            &p,
                            false,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next_preset = if this.current_palette().is_dark {
                                "crisp-daylight"
                            } else {
                                "cool-mist"
                            };
                            this.apply_theme_preset(next_preset, false, window, cx);
                        })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(p.border).mx_1())
                    .child(
                        icon_button("hdr-min", IconName::Minus, "最小化", &p, false).on_click(
                            |_, window, _| {
                                window.minimize_window();
                            },
                        ),
                    )
                    .child(
                        icon_button("hdr-max", IconName::Maximize2, "最大化 / 还原", &p, false)
                            .on_click(|_, window, _| {
                                window.zoom_window();
                            }),
                    )
                    .child({
                        let ctx_close = self.ctx.clone();
                        let minimize_to_tray = ctx_close
                            .state
                            .config
                            .lock()
                            .map(|c| c.minimize_to_tray)
                            .unwrap_or(true);
                        icon_button(
                            "hdr-close",
                            IconName::X,
                            if minimize_to_tray {
                                "关闭窗口（退回系统托盘）"
                            } else {
                                "关闭并退出 DockMapper"
                            },
                            &p,
                            true,
                        )
                        .on_click(move |_, window, _| {
                            let to_tray = ctx_close
                                .state
                                .config
                                .lock()
                                .map(|c| c.minimize_to_tray)
                                .unwrap_or(true);
                            if to_tray {
                                window.remove_window();
                            } else {
                                ctx_close
                                    .events
                                    .publish(DomainEvent::UiCommand(
                                        dock_mapper_core::events::UiCommand::Quit,
                                    ));
                            }
                        })
                    }),
            );

        // Active page body
        let this_entity = cx.entity().clone();
        let notify_fn = {
            let ent = this_entity.clone();
            move |msg: Option<String>, is_err: bool, window: &mut Window, cx: &mut App| {
                if let Some(text) = msg {
                    if !text.trim().is_empty() {
                        if is_err {
                            toast_error(text, window, cx);
                        } else {
                            toast_success(text, window, cx);
                        }
                    }
                }
                ent.update(cx, |_, cx| cx.notify());
            }
        };

        let content_el: AnyElement = match self.page {
            PageKey::Dashboard => {
                if !self.dashboard_controls.logs_initialized && !self.dashboard_controls.log_loading {
                    self.refresh_dashboard_logs(cx);
                }
                let ent_d = this_entity.clone();
                let ent_log = this_entity.clone();
                render_dashboard(
                    &self.ctx,
                    &p,
                    workspace_width,
                    &self.dashboard_controls,
                    cx,
                    move |edit, cx| {
                        ent_d.update(cx, |this, cx| {
                            edit(&mut this.dashboard_controls);
                            cx.notify();
                        });
                    },
                    move |cx| {
                        ent_log.update(cx, |this, cx| {
                            this.refresh_dashboard_logs(cx);
                        });
                    },
                )
                .into_any_element()
            }
            PageKey::KeyMapper => {
                let n = notify_fn.clone();
                render_key_mapper(&self.ctx, &p, &self.key_mapper_controls, cx, n)
                    .into_any_element()
            }
            PageKey::KeyVisualizer => {
                let ent = this_entity.clone();
                render_key_visualizer(
                    &self.ctx,
                    &p,
                    &self.key_visualizer_controls,
                    cx,
                    move |cx| {
                        ent.update(cx, |_, cx| cx.notify());
                    },
                )
                .into_any_element()
            }
            PageKey::Screenshot => {
                let ent_t = this_entity.clone();
                let ent_s = this_entity.clone();
                let n = notify_fn.clone();
                render_screenshot_page(
                    &self.ctx,
                    &p,
                    workspace_width,
                    self.shot_subtab,
                    &self.shot_inputs,
                    &mut self.thumb_cache,
                    cx,
                    move |tab, cx| {
                        ent_t.update(cx, |this, cx| {
                            this.shot_subtab = tab;
                            cx.notify();
                        });
                    },
                    move |edit, w, cx| {
                        ent_s.update(cx, |this, cx| {
                            edit(&mut this.shot_inputs, w, cx);
                            this.save_ui_prefs(cx);
                            cx.notify();
                        });
                    },
                    n,
                )
                .into_any_element()
            }
            PageKey::Clipboard => {
                let ent_f = this_entity.clone();
                let ent_v = this_entity.clone();
                let ent_e = this_entity.clone();
                let ent_m = this_entity.clone();
                let n = notify_fn.clone();
                render_clipboard_page(
                    &self.ctx,
                    &p,
                    workspace_width,
                    &self.clip_controls,
                    self.clip_filter,
                    self.clip_compact_list,
                    &self.clip_expanded,
                    &mut self.thumb_cache,
                    cx,
                    move |f, cx| {
                        ent_f.update(cx, |this, cx| {
                            this.clip_filter = f;
                            cx.notify();
                        });
                    },
                    move |compact, cx| {
                        ent_v.update(cx, |this, cx| {
                            this.clip_compact_list = compact;
                            this.save_ui_prefs(cx);
                            cx.notify();
                        });
                    },
                    move |id, cx| {
                        ent_e.update(cx, |this, cx| {
                            if !this.clip_expanded.remove(&id) {
                                this.clip_expanded.insert(id);
                            }
                            cx.notify();
                        });
                    },
                    move |cx| {
                        ent_m.update(cx, |this, cx| {
                            this.clip_controls.visible_limit =
                                this.clip_controls.visible_limit.saturating_add(120);
                            cx.notify();
                        });
                    },
                    n,
                )
                .into_any_element()
            }
            PageKey::Widget => {
                let ent_w = this_entity.clone();
                let n = notify_fn.clone();
                render_widget_settings(
                    &self.ctx,
                    &p,
                    workspace_width,
                    &self.widget_controls,
                    cx,
                    move |cfg, w, cx| {
                        ent_w.update(cx, |this, cx| {
                            this.widget_controls.sync_from_config(&cfg, w, cx);
                        });
                    },
                    n,
                )
                .into_any_element()
            }
            PageKey::Settings => {
                let ent_m = this_entity.clone();
                let ent_p = this_entity.clone();
                let ent_a = this_entity.clone();
                let ent_u = this_entity.clone();
                let n = notify_fn.clone();
                render_settings_page(
                    &self.ctx,
                    &p,
                    workspace_width,
                    self.logo_image.clone(),
                    &self.settings_controls,
                    self.checking_update,
                    cx,
                    move |mode_val, window, cx| {
                        ent_m.update(cx, |this, cx| {
                            this.apply_theme_mode(mode_val, window, cx);
                        });
                    },
                    move |preset_id, window, cx| {
                        ent_p.update(cx, |this, cx| {
                            this.apply_theme_preset(preset_id, false, window, cx);
                        });
                    },
                    move |accent_opt, window, cx| {
                        ent_a.update(cx, |this, cx| {
                            this.apply_accent_color(accent_opt, window, cx);
                        });
                    },
                    move |window, cx| {
                        let win_h = window.window_handle();
                        ent_u.update(cx, |this, cx| {
                            if this.checking_update {
                                return;
                            }
                            this.checking_update = true;
                            cx.notify();
                            let rt = this.ctx.tokio_rt.clone();
                            cx.spawn(async move |weak: WeakEntity<MainShell>, cx: &mut AsyncApp| {
                                let res = rt
                                    .spawn(async {
                                        shell::check_for_updates(env!("CARGO_PKG_VERSION")).await
                                    })
                                    .await;
                                let _ = weak.update(cx, |this, cx| {
                                    this.checking_update = false;
                                    cx.notify();
                                });
                                let _ = cx.update_window(win_h, |_, window, cx| match res {
                                    Ok(Ok(Some(manifest))) => {
                                        let ver = manifest.version.clone();
                                        let notes = manifest
                                            .notes
                                            .clone()
                                            .unwrap_or_else(|| "包含稳定性与性能改进。".into());
                                        let rt_dl = rt.clone();
                                        let win_dl = win_h;
                                        crate::theme_tokens::confirm_danger(
                                            format!("发现新版本 v{ver}，立即下载并校验签名？"),
                                            notes,
                                            "下载并校验",
                                            window,
                                            cx,
                                            move |w, cx| {
                                                toast_info(
                                                    format!("正在下载 v{ver} 并执行 Minisign 签名校验…"),
                                                    w,
                                                    cx,
                                                );
                                                let m_clone = manifest.clone();
                                                let rt_bg = rt_dl.clone();
                                                cx.spawn(async move |cx: &mut AsyncApp| {
                                                    let dl_res = rt_bg
                                                        .spawn(async move {
                                                            shell::download_and_verify_update(&m_clone).await
                                                        })
                                                        .await;
                                                    let _ = cx.update_window(win_dl, |_, w, cx| {
                                                        match dl_res {
                                                            Ok(Ok(path)) => {
                                                                let p_str = path.to_string_lossy().to_string();
                                                                crate::theme_tokens::confirm_danger(
                                                                    "签名校验通过，是否立即启动安装？",
                                                                    format!("已通过 Minisign 校验：{p_str}"),
                                                                    "启动安装程序",
                                                                    w,
                                                                    cx,
                                                                    move |w, cx| {
                                                                        if let Err(e) = shell::open_external_url(&p_str) {
                                                                            toast_error(e, w, cx);
                                                                        }
                                                                    },
                                                                );
                                                            }
                                                            Ok(Err(e)) => toast_error(e, w, cx),
                                                            Err(e) => toast_error(format!("下载任务异常：{e}"), w, cx),
                                                        }
                                                    });
                                                })
                                                .detach();
                                            },
                                        );
                                    }
                                    Ok(Ok(None)) => toast_success("当前已是最新版本", window, cx),
                                    Ok(Err(e)) => toast_error(e, window, cx),
                                    Err(e) => toast_error(format!("检查更新异常：{e}"), window, cx),
                                });
                            })
                            .detach();
                        });
                    },
                    n,
                )
                .into_any_element()
            }
        };

        let dragging = self.sidebar_dragging;
        let drag_accent = p.primary;
        let active_font = self
            .ctx
            .state
            .config
            .lock()
            .ok()
            .map(|c| c.ui_font.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Microsoft YaHei UI".to_string());

        // Root 3-layer tonal canvas (10px outer padding, resizable floating sidebar + floating workspace)
        div()
            .id("root-shell")
            .size_full()
            .flex()
            .p(px(10.0))
            .bg(p.bg)
            .text_color(p.text)
            .font_family(active_font)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.sidebar_dragging {
                    let next_w = (f32::from(ev.position.x) - 10.0).clamp(176.0, 264.0);
                    if (next_w - this.sidebar_width).abs() >= 1.0 {
                        this.sidebar_width = next_w;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.sidebar_dragging {
                        this.sidebar_dragging = false;
                        cx.notify();
                    }
                }),
            )
            .child(sidebar)
            .child(
                // Interactive vertical resize handle (draggable when sidebar expanded)
                div()
                    .id("sider-resize-handle")
                    .w(px(8.0))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!collapsed, |d| {
                        d.cursor(CursorStyle::ResizeLeftRight)
                            .tooltip(|w, cx| Tooltip::new("拖拽调整侧边栏宽度（双击复位）").build(w, cx))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    if ev.click_count >= 2 {
                                        this.sidebar_width = 212.0;
                                        this.sidebar_dragging = false;
                                    } else {
                                        this.sidebar_dragging = true;
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(2.0))
                                    .h(px(if dragging { 64.0 } else { 32.0 }))
                                    .rounded_full()
                                    .bg(if dragging {
                                        drag_accent
                                    } else {
                                        let mut c = p.border;
                                        c.a = 0.6;
                                        c
                                    }),
                            )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(header)
                    .child(
                        div()
                            .id("workspace-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .px_5()
                            .pt_3()
                            .pb_6()
                            .child(content_el),
                    ),
            )
    }
}
