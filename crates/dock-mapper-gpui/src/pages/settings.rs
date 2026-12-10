use crate::components::{hex_to_hsla, make_select_state, SelectOption};
use crate::theme_tokens::{
    clean_setting_row, confirm_danger, contrast_foreground_for, lucide, responsive_grid_rows,
    section_card, ResolvedPalette, ACCENT_SWATCHES, THEME_PRESETS,
};
use dock_mapper_core::{diagnostics, AppContext as CoreContext};
use dock_mapper_native_win::shell;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    color_picker::{ColorPicker, ColorPickerState},
    select::{SearchableVec, Select, SelectState},
    switch::Switch,
    tab::{Tab, TabBar},
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

const FONT_PRESETS: &[(&str, &str)] = &[
    ("", "跟随系统默认"),
    ("Microsoft YaHei UI", "微软雅黑 UI"),
    ("Segoe UI Variable Text", "Segoe UI Variable"),
    ("PingFang SC", "苹方 (PingFang SC)"),
    ("Noto Sans SC", "思源黑体 (Noto Sans SC)"),
    ("Consolas", "Consolas 等宽"),
];

pub struct SettingsControls {
    pub accent_picker: Entity<ColorPickerState>,
    pub ui_font_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
}

impl SettingsControls {
    pub fn new(
        current_accent: Option<&str>,
        fallback_primary: Hsla,
        current_font: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let initial_color = current_accent
            .and_then(hex_to_hsla)
            .unwrap_or(fallback_primary);
        let accent_picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial_color));
        let mut font_opts: Vec<_> = vec![SelectOption::new("跟随系统默认", String::new())
            .with_hint("system default 默认")];
        let installed = dock_mapper_native_win::d2d_layered::enumerate_system_fonts();
        if installed.is_empty() {
            for (val, label) in FONT_PRESETS.iter().skip(1) {
                font_opts.push(SelectOption::new(*label, (*val).to_string()).with_hint(*val));
            }
        } else {
            for name in installed {
                font_opts.push(SelectOption::new(name.clone(), name.clone()).with_hint(name));
            }
        }
        let trimmed_font = current_font.trim().to_string();
        if !trimmed_font.is_empty() && !font_opts.iter().any(|o| o.value == trimmed_font) {
            font_opts.push(
                SelectOption::new(format!("{trimmed_font}（当前未安装）"), trimmed_font.clone())
                    .with_hint(trimmed_font.clone()),
            );
        }
        let ui_font_select = make_select_state(font_opts, &trimmed_font, true, window, cx);
        Self {
            accent_picker,
            ui_font_select,
        }
    }
}

pub fn render_settings_page(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    logo_image: Option<Arc<RenderImage>>,
    controls: &SettingsControls,
    checking_update: bool,
    _cx: &App,
    on_select_mode: impl Fn(&'static str, &mut Window, &mut App) + Clone + 'static,
    on_select_preset: impl Fn(&'static str, &mut Window, &mut App) + Clone + 'static,
    on_select_accent: impl Fn(Option<String>, &mut Window, &mut App) + Clone + 'static,
    on_check_update: impl Fn(&mut Window, &mut App) + Clone + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let (minimize_to_tray, custom_accent, theme_mode) = ctx
        .state
        .config
        .lock()
        .map(|c| {
            let mode = if c.theme_mode.is_empty() {
                "system".to_string()
            } else {
                c.theme_mode.clone()
            };
            (c.minimize_to_tray, c.theme_accent.clone(), mode)
        })
        .unwrap_or((true, None, "system".to_string()));
    let autostart = shell::is_autostart_enabled();
    let logs_text = ctx
        .diagnostics
        .as_ref()
        .and_then(|d| diagnostics::read_recent_log_text(&d.log_dir, 60).ok())
        .unwrap_or_default();
    let log_dir_path = ctx
        .diagnostics
        .as_ref()
        .map(|d| d.log_dir.to_string_lossy().to_string());

    // Build visual mini-window theme preset cards grouped by Light (5) & Dark (6)
    let preset_cols = if workspace_width >= 940.0 {
        5
    } else if workspace_width >= 740.0 {
        4
    } else if workspace_width >= 540.0 {
        3
    } else {
        2
    };
    let build_preset_group = |is_dark_group: bool, group_title: &'static str| {
        let mut cards: Vec<AnyElement> = Vec::new();
        for (p_idx, preset) in THEME_PRESETS
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_dark == is_dark_group)
        {
            let selected = p.preset_id == preset.id;
            let on_sel = on_select_preset.clone();
            let pid = preset.id;
            cards.push(
                div()
                    .id(("theme-preset", p_idx))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(if selected { p.primary_soft } else { p.control_bg })
                    .border_2()
                    .border_color(if selected { p.primary } else { p.border })
                    .on_click(move |_, window, cx| on_sel(pid, window, cx))
                    .child(
                        // Mini-window preview (replicates v1 GeneralSettings visual preview)
                        div()
                            .h(px(62.0))
                            .w_full()
                            .rounded(px(6.0))
                            .p(px(5.0))
                            .bg(rgb(preset.bg))
                            .border_1()
                            .border_color(rgb(preset.border))
                            .flex()
                            .gap(px(4.0))
                            .child(
                                // Mini sidebar
                                div()
                                    .w(px(28.0))
                                    .h_full()
                                    .rounded(px(4.0))
                                    .bg(rgb(preset.sider))
                                    .p(px(4.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(div().h(px(4.0)).w_full().rounded(px(2.0)).bg(rgb(preset.primary)))
                                    .child(div().h(px(3.0)).w(px(14.0)).rounded(px(2.0)).bg(rgb(preset.text_secondary)))
                                    .child(div().h(px(3.0)).w(px(16.0)).rounded(px(2.0)).bg(rgb(preset.text_secondary))),
                            )
                            .child(
                                // Mini workspace cards
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .rounded(px(4.0))
                                            .bg(rgb(preset.surface))
                                            .border_1()
                                            .border_color(rgb(preset.border))
                                            .px(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(div().w(px(26.0)).h(px(6.0)).rounded_full().bg(rgb(preset.primary)))
                                            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(preset.chart_secondary))),
                                    )
                                    .child(
                                        div()
                                            .h(px(18.0))
                                            .rounded(px(4.0))
                                            .bg(rgb(preset.surface))
                                            .border_1()
                                            .border_color(rgb(preset.border))
                                            .px(px(5.0))
                                            .flex()
                                            .items_center()
                                            .child(div().w(px(42.0)).h(px(4.0)).rounded_full().bg(rgb(preset.text_secondary))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .px_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(if selected {
                                                FontWeight::BOLD
                                            } else {
                                                FontWeight::SEMIBOLD
                                            })
                                            .text_color(p.text)
                                            .child(preset.name),
                                    )
                                    .when(selected, |d| {
                                        let badge_bg: Hsla = rgb(preset.primary).into();
                                        let badge_fg = contrast_foreground_for(badge_bg);
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded_full()
                                                .bg(badge_bg)
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(badge_fg)
                                                .child(lucide(IconName::Check, 10.0, badge_fg))
                                                .child("当前"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.text_secondary)
                                    .child(format!("{} · {}", preset.english_name, preset.description)),
                            ),
                    )
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(group_title),
            )
            .child(responsive_grid_rows(cards, preset_cols, 12.0))
    };

    // Native visual ColorPicker + quick curated swatches
    let featured: Vec<Hsla> = ACCENT_SWATCHES.iter().map(|(_, c)| rgb(*c).into()).collect();
    let mut accent_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            ColorPicker::new(&controls.accent_picker)
                .small()
                .featured_colors(featured)
                .label(
                    custom_accent
                        .clone()
                        .unwrap_or_else(|| "自定义取色".to_string()),
                ),
        );
    for (a_idx, &(hex, col_u32)) in ACCENT_SWATCHES.iter().enumerate() {
        let selected = custom_accent
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(hex));
        let on_acc = on_select_accent.clone();
        let swatch_bg: Hsla = rgb(col_u32).into();
        let check_fg = contrast_foreground_for(swatch_bg);
        accent_row = accent_row.child(
            div()
                .id(("set-accent", a_idx))
                .w(px(22.0))
                .h(px(22.0))
                .rounded_full()
                .cursor_pointer()
                .bg(swatch_bg)
                .border_2()
                .border_color(if selected { p.text } else { p.border })
                .flex()
                .items_center()
                .justify_center()
                .on_click(move |_, w, cx| on_acc(Some(hex.to_string()), w, cx))
                .when(selected, |d| d.child(lucide(IconName::Check, 12.0, check_fg))),
        );
    }
    let on_acc_reset = on_select_accent.clone();
    accent_row = accent_row.child(
        Button::new("set-accent-reset")
            .tooltip("清除自定义强调色，恢复主题默认主色")
            .label("恢复方案默认色")
            .on_click(move |_, w, cx| on_acc_reset(None, w, cx)),
    );

    // V2-01: Responsive width on font Select so long CJK font names never squeeze the dropdown arrow at 640px
    let font_select_w = if workspace_width < 680.0 {
        px((workspace_width - 80.0).clamp(200.0, 280.0))
    } else {
        px(240.0)
    };
    let font_bar = div().w(font_select_w).child(
        Select::new(&controls.ui_font_select)
            .small()
            .placeholder("选择界面显示字体")
            .search_placeholder("搜索本机已安装字体…")
            .highlight_matches(true),
    );

    let ctx_min = ctx.clone();
    let cb_min = on_notify.clone();
    let cb_auto = on_notify.clone();
    let ctx_diag = ctx.clone();
    let cb_diag = on_notify.clone();
    let ctx_clear = ctx.clone();
    let cb_clear = on_notify.clone();
    let ctx_reset = ctx.clone();
    let cb_reset = on_notify.clone();
    let logs_copy = logs_text.clone();
    let cb_copy = on_notify.clone();

    // Real gpui-component Segmented TabBar for 3-state appearance mode
    let mode_idx = match theme_mode.as_str() {
        "light" => 1,
        "dark" => 2,
        _ => 0,
    };
    let on_m = on_select_mode.clone();
    let mode_seg = TabBar::new("set-mode")
        .segmented()
        .small()
        .selected_index(mode_idx)
        .on_click(move |ix, w, cx| {
            let val = match *ix {
                1 => "light",
                2 => "dark",
                _ => "system",
            };
            on_m(val, w, cx);
        })
        .child(Tab::new().label("跟随系统"))
        .child(Tab::new().label("浅色"))
        .child(Tab::new().label("深色"));

    let top_cols = if workspace_width >= 760.0 { 2 } else { 1 };
    let general_card = section_card(
        p,
        IconName::SlidersHorizontal,
        "通用",
        None,
        div()
            .flex()
            .flex_col()
            .child(clean_setting_row(
                p,
                "开机自动启动",
                "登录 Windows 后静默运行于系统托盘",
                Switch::new("set-autostart").checked(autostart).on_click(
                    move |val, w, cx| match shell::set_autostart_enabled(*val) {
                        Ok(_) => cb_auto(
                            Some(if *val {
                                "已开启开机自启".into()
                            } else {
                                "已关闭开机自启".into()
                            }),
                            false,
                            w,
                            cx,
                        ),
                        Err(e) => cb_auto(Some(e), true, w, cx),
                    },
                ),
                true,
            ))
            .child(clean_setting_row(
                p,
                "关闭时最小化到托盘",
                "关闭主窗口即释放 GPU 资源，保持挂件与热键运行",
                Switch::new("set-min-tray")
                    .checked(minimize_to_tray)
                    .on_click(move |val, w, cx| {
                        let next_val = *val;
                        match ctx_min.state.mutate_config(|guard| {
                            guard.minimize_to_tray = next_val;
                            Ok(())
                        }) {
                            Ok(_) => cb_min(None, false, w, cx),
                            Err(e) => cb_min(Some(e), true, w, cx),
                        }
                    }),
                true,
            ))
            .child(clean_setting_row(
                p,
                "诊断信息",
                "导出脱敏配置和最近日志，不含截图、OCR 文本或 API 密钥",
                Button::new("set-export-diag")
                    .small()
                    .label("导出诊断信息")
                    .on_click(move |_, w, cx| {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("dock-mapper-diagnostics.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                        {
                            let cfg_sanitized = ctx_diag.state.config.lock().ok().map(|c| {
                                serde_json::json!({
                                    "version": env!("CARGO_PKG_VERSION"),
                                    "theme_mode": c.theme_mode,
                                    "theme_preset": c.theme_preset,
                                    "ui_font": c.ui_font,
                                    "minimize_to_tray": c.minimize_to_tray,
                                    "key_mapping_enabled": c.key_mapping_enabled,
                                    "key_mapping_count": c.key_mappings.len(),
                                    "widget_metrics_enabled": c.widget_config.metrics.iter().filter(|m| m.enabled).count(),
                                    "widget_layout": c.widget_config.layout,
                                    "screenshot_shortcut": c.screenshot_config.shortcut,
                                })
                            });
                            let raw_logs = ctx_diag
                                .diagnostics
                                .as_ref()
                                .and_then(|d| diagnostics::read_recent_log_text(&d.log_dir, 120).ok())
                                .unwrap_or_default();
                            let (recent_logs, redacted_count) = diagnostics::sanitize_log_text(&raw_logs);
                            let report = serde_json::json!({
                                "config": cfg_sanitized,
                                "redacted_count": redacted_count,
                                "recent_logs": recent_logs,
                            });
                            let res = serde_json::to_string_pretty(&report)
                                .map_err(|e| format!("序列化失败：{e}"))
                                .and_then(|s| std::fs::write(&path, s).map_err(|e| format!("写入失败：{e}")));
                            match res {
                                Ok(()) => cb_diag(
                                    Some(format!("诊断信息已导出至 {}", path.display())),
                                    false,
                                    w,
                                    cx,
                                ),
                                Err(e) => cb_diag(Some(e), true, w, cx),
                            }
                        }
                    }),
                false,
            )),
    )
    .into_any_element();

    let font_card = section_card(
        p,
        IconName::Type,
        "字体与显示",
        None,
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(clean_setting_row(
                p,
                "界面显示字体",
                "实时应用于配置中心及原生挂件/托盘排版",
                font_bar,
                false,
            ))
            .child(
                div()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(p.control_bg)
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("排版预览 · DockMapper 桌面效率工具"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 · 中英文清晰对齐"),
                    ),
            ),
    )
    .into_any_element();

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(responsive_grid_rows(vec![general_card, font_card], top_cols, 12.0))
        .child(section_card(
            p,
            IconName::Palette,
            "主题与整体配色",
            Some(mode_seg.into_any_element()),
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(build_preset_group(false, "亮色主题（5 套）"))
                .child(build_preset_group(true, "暗色主题（6 套）"))
                .child(
                    div()
                        .pt_3()
                        .border_t_1()
                        .border_color(p.border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child("微调强调色"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child("在当前配色方案基础上自定义高亮与按钮主色"),
                                ),
                        )
                        .child(accent_row),
                ),
        ))
        .child(
            // 2-column bottom row: Reset + Update/About (exact v1 settingsHalf layout)
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(
                    div().flex_1().min_w(px(300.0)).child(section_card(
                        p,
                        IconName::RotateCcw,
                        "恢复默认设置",
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(format!(
                                        "配置文件与本地数据目录：{}",
                                        ctx.app_data_dir.display()
                                    )),
                            )
                            .child(
                                div().flex().child(
                                    Button::new("set-reset-all")
                                        .danger()
                                        .label("恢复全部默认设置")
                                        .on_click(move |_, w, cx| {
                                            let ctx_r = ctx_reset.clone();
                                            let cb_r = cb_reset.clone();
                                            confirm_danger(
                                                "恢复全部默认设置？",
                                                "这将重置快捷键、挂件布局、主题配色与翻译偏好（不会删除本地截图与剪贴板历史）。",
                                                "确认重置",
                                                w,
                                                cx,
                                                move |w, cx| {
                                                    match ctx_r.state.reset_to_defaults_preserving_recovery() {
                                                        Ok(fresh) => {
                                                            let _ = shell::set_autostart_enabled(false);
                                                            ctx_r.events.publish(
                                                                dock_mapper_core::events::DomainEvent::WidgetConfigChanged(
                                                                    fresh.widget_config,
                                                                ),
                                                            );
                                                            ctx_r.events.publish(
                                                                dock_mapper_core::events::DomainEvent::HotkeysChanged,
                                                            );
                                                            ctx_r.events.publish(
                                                                dock_mapper_core::events::DomainEvent::TranslationSettingsChanged,
                                                            );
                                                            cb_r(
                                                                Some("已恢复默认设置（已保留历史记录与系统按键映射备份）".into()),
                                                                false,
                                                                w,
                                                                cx,
                                                            );
                                                        }
                                                        Err(e) => cb_r(Some(format!("恢复默认失败：{e}")), true, w, cx),
                                                    }
                                                },
                                            );
                                        }),
                                ),
                            ),
                    )),
                )
                .child(
                    div().flex_1().min_w(px(300.0)).child(section_card(
                        p,
                        IconName::Info,
                        "更新与关于",
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .when_some(logo_image, |el, logo| {
                                        el.child(
                                            img(logo)
                                                .w(px(36.0))
                                                .h(px(36.0))
                                                .rounded(px(8.0)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(p.text)
                                                    .child(format!(
                                                        "DockMapper v{}",
                                                        env!("CARGO_PKG_VERSION")
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text_secondary)
                                                    .child("100% 纯 Rust · GPUI + Win32 Direct2D"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        Button::new("set-check-update")
                                            .primary()
                                            .loading(checking_update)
                                            .label(if checking_update {
                                                "正在检查…"
                                            } else {
                                                "检查签名更新"
                                            })
                                            .on_click(move |_, w, cx| {
                                                on_check_update(w, cx);
                                            }),
                                    )
                                    .child(
                                        Button::new("set-open-repo")
                                            .label("GitHub")
                                            .on_click(|_, _, _| {
                                                let _ = shell::open_external_url(
                                                    "https://github.com/luqiangbo/dock-mapper",
                                                );
                                            }),
                                    ),
                            ),
                    )),
                ),
        )
        .child(section_card(
            p,
            IconName::Terminal,
            "运行诊断日志",
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("set-copy-logs")
                            .tooltip("复制最近运行日志")
                            .label("复制")
                            .on_click(move |_, w, cx| {
                                if let Ok(mut cb) = arboard::Clipboard::new() {
                                    let _ = cb.set_text(logs_copy.clone());
                                    cb_copy(Some("已复制运行日志到剪贴板".into()), false, w, cx);
                                } else {
                                    cb_copy(Some("无法访问剪贴板".into()), true, w, cx);
                                }
                            }),
                    )
                    .when_some(log_dir_path, |this, dir| {
                        this.child(
                            Button::new("set-open-logdir")
                                .tooltip("在资源管理器中打开日志文件夹")
                                .label("打开目录")
                                .on_click(move |_, _, _| {
                                    let _ = shell::open_external_url(&dir);
                                }),
                        )
                    })
                    .child(
                        Button::new("set-clear-logs")
                            .danger()
                            .tooltip("清空本地日志文件")
                            .label("清空")
                            .on_click(move |_, w, cx| {
                                let res = ctx_clear
                                    .diagnostics
                                    .as_deref()
                                    .map(diagnostics::clear_logs)
                                    .unwrap_or(Ok(()));
                                match res {
                                    Ok(_) => cb_clear(Some("运行日志已清空".into()), false, w, cx),
                                    Err(e) => cb_clear(Some(e), true, w, cx),
                                }
                            }),
                    )
                    .into_any_element(),
            ),
            div()
                .p_3()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .max_h(px(200.0))
                .overflow_hidden()
                .text_xs()
                .text_color(p.text_secondary)
                .child(if logs_text.trim().is_empty() {
                    "暂无运行日志记录。".to_string()
                } else {
                    logs_text
                }),
        ))
}
