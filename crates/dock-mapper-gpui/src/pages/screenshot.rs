use crate::components::detail_sheets::{
    format_date_group, format_record_time, matches_local_date_bounds, open_ocr_result_sheet,
};
use crate::components::glossary_sheet::open_glossary_sheet;
use crate::components::shortcut_select::ShortcutSelect;
use crate::components::{make_select_state, SelectOption};
use crate::theme_tokens::{
    clean_setting_row, confirm_danger, lucide, pill_tag, responsive_grid_rows, section_card,
    setting_row, toast_error, toast_info, toast_success, ResolvedPalette,
};
use crate::windows::history_preview::decode_render_image;
use dock_mapper_core::{
    config::{CaptureSizeUnit, ColorCopyFormat, ScreenshotConfig, ScreenshotToolbarTool},
    events::{DomainEvent, UiCommand},
    modules::pin_groups,
    translation::{
        self,
        settings::{Language, Provider, SettingsDraft, SettingsView},
    },
    AppContext as CoreContext,
};
use dock_mapper_native_win::{native_pin, shell};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    calendar::Date as CalendarDate,
    date_picker::{DatePicker, DatePickerState},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    input::{Input, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    select::{SearchableVec, Select, SelectState},
    switch::Switch,
    tab::{Tab, TabBar},
    Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

pub use dock_mapper_core::events::ScreenshotTab as ScreenshotSubTab;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryFilterMode {
    All,
    Favorites,
    WithOcr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDateRange {
    All,
    Today,
    Last7Days,
    Last30Days,
}

pub struct ScreenshotPageInputs {
    pub history_search: Entity<InputState>,
    pub history_date_start: Entity<DatePickerState>,
    pub history_date_end: Entity<DatePickerState>,
    /// V2-02: Preserves the last valid custom date bounds so reversed selection never wipes results
    pub last_valid_date_bounds: (String, String),
    pub history_filter: HistoryFilterMode,
    pub history_date_range: HistoryDateRange,
    pub history_oldest_first: bool,
    pub history_fav_first: bool,
    pub history_cols: Option<usize>,
    pub history_visible_limit: usize,
    pub ocr_busy_ids: std::collections::HashSet<String>,
    pub ocr_requests: std::collections::HashMap<String,dock_mapper_core::ocr_tasks::TaskOwner>,
    pub pin_group_name: Entity<InputState>,
    pub pin_group_color_idx: usize,
    // Screenshot settings native controls
    pub sc_capture: Entity<ShortcutSelect>,
    pub sc_ocr: Entity<ShortcutSelect>,
    pub sc_pin: Entity<ShortcutSelect>,
    pub sc_toggle_pin: Entity<ShortcutSelect>,
    pub sc_history: Entity<ShortcutSelect>,
    pub filename_prefix: Entity<InputState>,
    pub color_format_select: Entity<SelectState<SearchableVec<SelectOption<ColorCopyFormat>>>>,
    pub size_unit_select: Entity<SelectState<SearchableVec<SelectOption<CaptureSizeUnit>>>>,
    pub fav_font_select: Entity<SelectState<SearchableVec<SelectOption<String>>>>,
    // Translation settings form state
    pub trans_provider_select: Entity<SelectState<SearchableVec<SelectOption<Provider>>>>,
    pub trans_source_select: Entity<SelectState<SearchableVec<SelectOption<Language>>>>,
    pub trans_target_select: Entity<SelectState<SearchableVec<SelectOption<Language>>>>,
    pub trans_provider: Provider,
    pub trans_source: Language,
    pub trans_target: Language,
    pub trans_deepl_free: bool,
    pub baidu_app_id: Entity<InputState>,
    pub api_key: Entity<InputState>,
    pub openai_base_url: Entity<InputState>,
    pub openai_model: Entity<InputState>,
    pub custom_glossary: Entity<TextareaState>,
    pub test_text: Entity<TextareaState>,
    pub test_result: String,
    pub testing_translation: bool,
}

const ANNOTATION_FONT_CANDIDATES: &[(&str, &str)] = &[
    ("Microsoft YaHei UI", "微软雅黑 UI"),
    ("Microsoft YaHei", "微软雅黑"),
    ("Segoe UI", "Segoe UI"),
    ("SimHei", "黑体 (SimHei)"),
    ("SimSun", "宋体 (SimSun)"),
    ("KaiTi", "楷体 (KaiTi)"),
    ("FangSong", "仿宋 (FangSong)"),
    ("Consolas", "Consolas 等宽"),
    ("Cascadia Mono", "Cascadia Mono"),
    ("Arial", "Arial"),
    ("Georgia", "Georgia"),
    ("Impact", "Impact"),
];

impl ScreenshotPageInputs {
    pub fn new(
        shot_cfg: &ScreenshotConfig,
        saved_trans: Option<&SettingsView>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let history_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("按 OCR 识别文本或 ID 筛选历史截图…")
        });
        let history_date_start = cx.new(|cx| DatePickerState::new(window, cx).date_format("%Y-%m-%d"));
        let history_date_end = cx.new(|cx| DatePickerState::new(window, cx).date_format("%Y-%m-%d"));
        let pin_group_name = cx.new(|cx| {
            InputState::new(window, cx).placeholder("新贴图分组名称…")
        });

        let sc_capture = cx.new(|cx| ShortcutSelect::new(&shot_cfg.shortcut, window, cx));
        let sc_ocr = cx.new(|cx| ShortcutSelect::new(&shot_cfg.quick_ocr_shortcut, window, cx));
        let sc_pin = cx.new(|cx| ShortcutSelect::new(&shot_cfg.pin_shortcut, window, cx));
        let sc_toggle_pin =
            cx.new(|cx| ShortcutSelect::new(&shot_cfg.toggle_pin_shortcut, window, cx));
        let sc_history = cx.new(|cx| ShortcutSelect::new(&shot_cfg.history_shortcut, window, cx));

        let filename_prefix = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 DockMapper")
                .default_value(shot_cfg.filename_prefix.clone())
        });
        let color_format_select = make_select_state(
            vec![
                SelectOption::new("HEX (#1677FF)", ColorCopyFormat::Hex),
                SelectOption::new("RGB (rgb(22, 119, 255))", ColorCopyFormat::Rgb),
                SelectOption::new("HSL (hsl(215, 100%, 54%))", ColorCopyFormat::Hsl),
                SelectOption::new("HSV (hsv(215, 91%, 100%))", ColorCopyFormat::Hsv),
                SelectOption::new("CSS 变量格式", ColorCopyFormat::Css),
            ],
            &shot_cfg.color_copy_format,
            false,
            window,
            cx,
        );
        let size_unit_select = make_select_state(
            vec![
                SelectOption::new("物理像素 (PX)", CaptureSizeUnit::Px),
                SelectOption::new("逻辑像素 (DIP)", CaptureSizeUnit::Dip),
            ],
            &shot_cfg.capture_size_unit,
            false,
            window,
            cx,
        );
        let font_opts: Vec<_> = ANNOTATION_FONT_CANDIDATES
            .iter()
            .map(|(val, lbl)| SelectOption::new(*lbl, (*val).to_string()).with_hint(*val))
            .collect();
        let fav_font_select = make_select_state(
            font_opts,
            &"Microsoft YaHei UI".to_string(),
            true,
            window,
            cx,
        );

        let prov = saved_trans.map(|v| v.provider).unwrap_or_default();
        let src = saved_trans.map(|v| v.source).unwrap_or_default();
        let tgt = saved_trans.map(|v| v.target).unwrap_or_default();
        let trans_provider_select = make_select_state(
            vec![
                SelectOption::new("百度翻译 API", Provider::Baidu),
                SelectOption::new("DeepL API", Provider::Deepl),
                SelectOption::new("OpenAI 兼容接口（DeepSeek / 通义 / Gemini 等）", Provider::Openai),
            ],
            &prov,
            false,
            window,
            cx,
        );
        let trans_source_select = make_select_state(
            vec![
                SelectOption::new("自动检测", Language::Auto),
                SelectOption::new("英语", Language::En),
                SelectOption::new("简体中文", Language::Zh),
                SelectOption::new("日语", Language::Ja),
                SelectOption::new("韩语", Language::Ko),
            ],
            &src,
            false,
            window,
            cx,
        );
        let trans_target_select = make_select_state(
            vec![
                SelectOption::new("简体中文", Language::Zh),
                SelectOption::new("英语", Language::En),
                SelectOption::new("日语", Language::Ja),
                SelectOption::new("韩语", Language::Ko),
            ],
            &tgt,
            false,
            window,
            cx,
        );

        let baidu_app_id = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("百度翻译 App ID（纯数字）");
            if let Some(v) = saved_trans {
                if !v.baidu_app_id.is_empty() {
                    s.set_value(v.baidu_app_id.clone(), window, cx);
                }
            }
            s
        });
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入 API Key（留空保留现有密钥）")
                .masked(true)
        });
        let openai_base_url = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("https://api.deepseek.com/v1");
            if let Some(v) = saved_trans {
                if !v.openai_base_url.is_empty() {
                    s.set_value(v.openai_base_url.clone(), window, cx);
                }
            }
            s
        });
        let openai_model = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("deepseek-chat");
            if let Some(v) = saved_trans {
                if !v.openai_model.is_empty() {
                    s.set_value(v.openai_model.clone(), window, cx);
                }
            }
            s
        });
        let custom_glossary = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .placeholder("每行一条术语映射，格式：原文=译文\n例如：DockMapper=任务栏工具")
                .rows(4)
                .soft_wrap(true);
            if let Some(v) = saved_trans {
                if !v.custom_glossary.is_empty() {
                    s.set_value(v.custom_glossary.clone(), window, cx);
                }
            }
            s
        });
        let test_text = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .placeholder("输入单行或多行待测文本…")
                .rows(3)
                .soft_wrap(true);
            s.set_value("Hello DockMapper, testing translation.", window, cx);
            s
        });

        Self {
            history_search,
            history_date_start,
            history_date_end,
            last_valid_date_bounds: (String::new(), String::new()),
            history_filter: HistoryFilterMode::All,
            history_date_range: HistoryDateRange::All,
            history_oldest_first: false,
            history_fav_first: true,
            history_cols: None,
            history_visible_limit: 48,
            ocr_busy_ids: std::collections::HashSet::new(),
            ocr_requests: std::collections::HashMap::new(),
            pin_group_name,
            pin_group_color_idx: 0,
            sc_capture,
            sc_ocr,
            sc_pin,
            sc_toggle_pin,
            sc_history,
            filename_prefix,
            color_format_select,
            size_unit_select,
            fav_font_select,
            trans_provider_select,
            trans_source_select,
            trans_target_select,
            trans_provider: prov,
            trans_source: src,
            trans_target: tgt,
            trans_deepl_free: saved_trans.map(|v| v.deepl_free).unwrap_or(true),
            baidu_app_id,
            api_key,
            openai_base_url,
            openai_model,
            custom_glossary,
            test_text,
            test_result: String::new(),
            testing_translation: false,
        }
    }

    pub fn sync_shortcuts(&self, cfg: &ScreenshotConfig, window: &mut Window, cx: &mut App) {
        self.sc_capture.update(cx, |s, cx| s.set_value(&cfg.shortcut, window, cx));
        self.sc_ocr.update(cx, |s, cx| s.set_value(&cfg.quick_ocr_shortcut, window, cx));
        self.sc_pin.update(cx, |s, cx| s.set_value(&cfg.pin_shortcut, window, cx));
        self.sc_toggle_pin
            .update(cx, |s, cx| s.set_value(&cfg.toggle_pin_shortcut, window, cx));
        self.sc_history
            .update(cx, |s, cx| s.set_value(&cfg.history_shortcut, window, cx));
    }
}

const PIN_GROUP_COLORS: &[&str] = &[
    "#1677ff", "#10b981", "#f59e0b", "#ef4444", "#8b5cf6", "#ec4899",
];

const OPENAI_PRESETS: &[(&str, &str, &str, &str)] = &[
    ("DeepSeek", "https://api.deepseek.com/v1", "deepseek-chat", "https://platform.deepseek.com/api_keys"),
    ("通义千问", "https://dashscope.aliyuncs.com/compatible-mode/v1", "qwen-plus", "https://bailian.console.aliyun.com/"),
    ("智谱 GLM", "https://open.bigmodel.cn/api/paas/v4", "glm-4-flash", "https://open.bigmodel.cn/usercenter/apikeys"),
    ("硅基流动", "https://api.siliconflow.cn/v1", "Qwen/Qwen2.5-7B-Instruct", "https://cloud.siliconflow.cn/account/ak"),
    ("Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", "gemini-2.5-flash", "https://aistudio.google.com/apikey"),
    ("OpenRouter", "https://openrouter.ai/api/v1", "openai/gpt-4o-mini", "https://openrouter.ai/keys"),
];

const FILENAME_PREFIXES: &[&str] = &["DockMapper", "Screenshot", "Capture"];

fn toolbar_tool_label(id: &str) -> &'static str {
    match id {
        "select" => "选择/调整",
        "rect" | "rectangle" => "矩形",
        "ellipse" => "椭圆",
        "arrow" => "箭头",
        "line" => "直线",
        "pen" | "brush" => "画笔",
        "highlighter" => "荧光笔",
        "mosaic" => "马赛克",
        "text" => "文字",
        "number" => "序号",
        "ocr" => "OCR",
        "translate" => "翻译",
        "pin" => "贴图",
        _ => "工具",
    }
}

pub fn render_screenshot_page(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    tab: ScreenshotSubTab,
    inputs: &ScreenshotPageInputs,
    thumb_cache: &mut crate::state::ThumbCache,
    cx: &App,
    on_tab: impl Fn(ScreenshotSubTab, &mut App) + Clone + 'static,
    on_state_edit: impl Fn(Box<dyn FnOnce(&mut ScreenshotPageInputs, &mut Window, &mut App)>, &mut Window, &mut App)
        + Clone
        + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let tab_idx = match tab {
        ScreenshotSubTab::Settings => 0,
        ScreenshotSubTab::History => 1,
        ScreenshotSubTab::Translation => 2,
    };
    let on_t = on_tab.clone();
    let tab_bar = TabBar::new("shot-tabs")
        .underline()
        .selected_index(tab_idx)
        .on_click(move |ix, _, cx| {
            let next = match *ix {
                1 => ScreenshotSubTab::History,
                2 => ScreenshotSubTab::Translation,
                _ => ScreenshotSubTab::Settings,
            };
            on_t(next, cx);
        })
        .child(Tab::new().label("截图设置"))
        .child(Tab::new().label("截图历史"))
        .child(Tab::new().label("翻译设置"));

    let ev_cap = ctx.events.clone();

    let body: AnyElement = match tab {
        ScreenshotSubTab::Settings => {
            render_shot_settings(ctx, p, inputs, cx, on_state_edit, on_notify).into_any_element()
        }
        ScreenshotSubTab::History => {
            render_shot_history(ctx, p, workspace_width, inputs, thumb_cache, cx, on_state_edit, on_notify)
                .into_any_element()
        }
        ScreenshotSubTab::Translation => {
            render_translation_settings(ctx, p, inputs, cx, on_state_edit, on_notify)
                .into_any_element()
        }
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_3()
                .child(tab_bar)
                .child(
                    Button::new("shot-page-cap")
                        .primary()
                        .label("立即截屏")
                        .on_click(move |_, _, _| {
                            ev_cap.publish(DomainEvent::UiCommand(UiCommand::StartCapture));
                        }),
                ),
        )
        .child(body)
}

fn render_shot_settings(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    inputs: &ScreenshotPageInputs,
    cx: &App,
    on_state_edit: impl Fn(Box<dyn FnOnce(&mut ScreenshotPageInputs, &mut Window, &mut App)>, &mut Window, &mut App)
        + Clone
        + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let cfg = ctx
        .state
        .config
        .lock()
        .map(|c| c.screenshot_config.clone())
        .unwrap_or_default();
    let ocr_ready = ctx.ocr.is_some();
    let (groups, group_error) = match pin_groups::list_groups(&ctx.db) {
        Ok(groups) => (groups, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let pin_status = native_pin::runtime_status();

    let save_shot = {
        let ctx = ctx.clone();
        let on_notify = on_notify.clone();
        move |edit: Box<dyn FnOnce(&mut ScreenshotConfig)>,
              note: Option<String>,
              w: &mut Window,
              cx: &mut App| {
            match ctx.state.mutate_config(|guard| {
                edit(&mut guard.screenshot_config);
                Ok(())
            }) {
                Ok(_) => {
                    ctx.events.publish(DomainEvent::HotkeysChanged);
                    on_notify(note, false, w, cx);
                }
                Err(e) => on_notify(Some(e), true, w, cx),
            }
        }
    };

    // Editable filename prefix input + quick preset chips
    let mut prefix_chips = div().flex().items_center().gap_1();
    for (idx, &pref) in FILENAME_PREFIXES.iter().enumerate() {
        let on_se = on_state_edit.clone();
        let sv = save_shot.clone();
        let active = cfg.filename_prefix == pref;
        let mut b = Button::new(("shot-pref", idx)).xsmall().label(pref);
        if active {
            b = b.primary();
        }
        prefix_chips = prefix_chips.child(b.on_click(move |_, w, cx| {
            on_se(
                Box::new(move |st, w, cx| {
                    st.filename_prefix
                        .update(cx, |s, cx| s.set_value(pref, w, cx));
                }),
                w,
                cx,
            );
            sv(
                Box::new(move |c| c.filename_prefix = pref.to_string()),
                None,
                w,
                cx,
            );
        }));
    }
    let prefix_bar = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .w(px(160.0))
                .child(Input::new(&inputs.filename_prefix).small().cleanable(true)),
        )
        .child(prefix_chips);

    let fmt_bar = div()
        .w(px(210.0))
        .child(Select::new(&inputs.color_format_select).small());
    let unit_bar = div()
        .w(px(210.0))
        .child(Select::new(&inputs.size_unit_select).small());

    // Favorite annotation fonts (1–10 fonts, synced to screenshot_config.text_font_favorites)
    let selected_font_to_add = inputs
        .fav_font_select
        .read(cx)
        .selected_value()
        .cloned()
        .unwrap_or_else(|| "Microsoft YaHei UI".into());
    let mut fav_font_chips = div().flex().flex_wrap().gap_2();
    for (idx, font_name) in cfg.text_font_favorites.iter().enumerate() {
        let sv_rm = save_shot.clone();
        let fname = font_name.clone();
        fav_font_chips = fav_font_chips.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(7.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .child(div().text_xs().text_color(p.text).child(fname.clone()))
                .child(
                    Button::new(("fav-font-rm", idx))
                        .xsmall()
                        .ghost()
                        .icon(IconName::X)
                        .tooltip("从常用标注字体移除")
                        .on_click(move |_, w, cx| {
                            let f = fname.clone();
                            sv_rm(
                                Box::new(move |c| {
                                    if c.text_font_favorites.len() > 1 {
                                        c.text_font_favorites.retain(|x| x != &f);
                                    }
                                }),
                                None,
                                w,
                                cx,
                            );
                        }),
                ),
        );
    }
    let sv_add_font = save_shot.clone();
    let cur_fav_len = cfg.text_font_favorites.len();

    let make_exp_toggle = |id: &'static str,
                           ic: IconName,
                           title: &'static str,
                           desc: &'static str,
                           val: bool,
                           edit: fn(&mut ScreenshotConfig, bool)| {
        let sv = save_shot.clone();
        setting_row(
            p,
            ic,
            title,
            desc,
            Switch::new(id).checked(val).on_click(move |checked, w, cx| {
                let c = *checked;
                sv(Box::new(move |cfg| edit(cfg, c)), None, w, cx);
            }),
        )
    };

    // Screenshot Toolbar tool visibility & ordering editor
    let mut tools_list = div().flex().flex_wrap().gap_2();
    let tools: Vec<(usize, ScreenshotToolbarTool)> = cfg.toolbar_tools.iter().cloned().enumerate()
        .filter(|(_, tool)| !matches!(tool.id.as_str(), "ellipse" | "diamond" | "line" | "picker" | "ocr" | "qr"))
        .collect();
    let tool_len = tools.len();
    for (position, (idx, tool)) in tools.iter().enumerate() {
        let idx = *idx;
        let prev = position.checked_sub(1).map(|i| tools[i].0);
        let next = tools.get(position + 1).map(|t| t.0);
        let sv_t = save_shot.clone();
        let sv_u = save_shot.clone();
        let sv_d = save_shot.clone();
        let tid = tool.id.clone();
        let vis = tool.visible;
        tools_list = tools_list.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(if vis { p.primary } else { p.border })
                .child(Switch::new(("tb-vis", idx)).checked(vis).on_click(
                    move |checked, w, cx| {
                        let c = *checked;
                        sv_t(
                            Box::new(move |cfg| {
                                if let Some(item) = cfg.toolbar_tools.get_mut(idx) {
                                    item.visible = c;
                                }
                            }),
                            None,
                            w,
                            cx,
                        );
                    },
                ))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(toolbar_tool_label(&tid)),
                )
                .when(position > 0, |d| {
                    d.child(
                        Button::new(("tb-up", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::ChevronUp)
                            .tooltip("前移此工具")
                            .on_click(move |_, w, cx| {
                                sv_u(
                                    Box::new(move |cfg| {
                                        if let Some(prev) = prev.filter(|&prev| prev < cfg.toolbar_tools.len() && idx < cfg.toolbar_tools.len()) {
                                            cfg.toolbar_tools.swap(idx, prev);
                                        }
                                    }),
                                    None,
                                    w,
                                    cx,
                                );
                            }),
                    )
                })
                .when(position + 1 < tool_len, |d| {
                    d.child(
                        Button::new(("tb-dn", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::ChevronDown)
                            .tooltip("后移此工具")
                            .on_click(move |_, w, cx| {
                                sv_d(
                                    Box::new(move |cfg| {
                                        if let Some(next) = next.filter(|&next| next < cfg.toolbar_tools.len() && idx < cfg.toolbar_tools.len()) {
                                            cfg.toolbar_tools.swap(idx, next);
                                        }
                                    }),
                                    None,
                                    w,
                                    cx,
                                );
                            }),
                    )
                }),
        );
    }

    // P04: Pin groups list with member count, show/hide/close group actions, and delete confirmation
    let mut group_chips = div().flex().flex_wrap().gap_2();
    for (idx, g) in groups.iter().enumerate() {
        let gid = g.id.clone();
        let gname = g.name.clone();
        let member_ids_show = g.member_pin_ids.clone();
        let member_ids_hide = g.member_pin_ids.clone();
        let member_ids_close = g.member_pin_ids.clone();
        let member_count = g.member_pin_ids.len();
        let open_count = g.member_pin_ids.iter().filter(|id| pin_status.open_ids.contains(id)).count();
        let ctx_del = ctx.clone();
        let cb_del = on_notify.clone();
        let cb_show = on_notify.clone();
        let cb_hide = on_notify.clone();
        let cb_close = on_notify.clone();
        let dot_rgb = u32::from_str_radix(g.color.trim_start_matches('#'), 16).unwrap_or(0x1677ff);
        group_chips = group_chips.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(rgb(dot_rgb)))
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(p.text).child(g.name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!("{member_count} 张 / 已打开 {open_count}")),
                )
                .child(
                    Button::new(("pg-show", idx))
                        .xsmall()
                        .ghost()
                        .icon(IconName::Eye)
                        .tooltip("显示该分组内所有贴图")
                        .on_click(move |_, w, cx| {
                            match native_pin::set_pins_visibility(member_ids_show.clone(), true) {
                                Ok(()) => cb_show(Some("显示请求已提交，请查看贴图执行结果".into()), false, w, cx),
                                Err(e) => cb_show(Some(e), true, w, cx),
                            }
                        }),
                )
                .child(
                    Button::new(("pg-hide", idx))
                        .xsmall()
                        .ghost()
                        .icon(IconName::EyeOff)
                        .tooltip("隐藏该分组内所有贴图")
                        .on_click(move |_, w, cx| {
                            match native_pin::set_pins_visibility(member_ids_hide.clone(), false) {
                                Ok(()) => cb_hide(Some("隐藏请求已提交，请查看贴图执行结果".into()), false, w, cx),
                                Err(e) => cb_hide(Some(e), true, w, cx),
                            }
                        }),
                )
                .child(
                    Button::new(("pg-close-all", idx))
                        .xsmall()
                        .ghost()
                        .icon(IconName::Minus)
                        .tooltip("关闭该分组内打开的贴图（可恢复）")
                        .on_click(move |_, w, cx| {
                            match native_pin::close_pins_by_ids(member_ids_close.clone()) {
                                Ok(()) => cb_close(Some("关闭请求已提交，请查看贴图执行结果".into()), false, w, cx),
                                Err(e) => cb_close(Some(e), true, w, cx),
                            }
                        }),
                )
                .child(
                    Button::new(("pg-del", idx))
                        .xsmall()
                        .ghost()
                        .danger()
                        .icon(IconName::X)
                        .tooltip("删除此分组（不删除贴图 PNG 文件）")
                        .on_click(move |_, w, cx| {
                            let ctx_d = ctx_del.clone();
                            let cb_d = cb_del.clone();
                            let gid_d = gid.clone();
                            confirm_danger(
                                format!("删除贴图分组「{gname}」？"),
                                "仅删除分组标签和成员归属关系，不会删除已打开的贴图或本地 PNG 文件。",
                                "确认删除",
                                w,
                                cx,
                                move |w, cx| {
                                    match pin_groups::delete_group(&ctx_d.db, &ctx_d.events, &gid_d) {
                                        Ok(_) => cb_d(Some("已删除贴图分组".into()), false, w, cx),
                                        Err(e) => cb_d(Some(e), true, w, cx),
                                    }
                                },
                            );
                        }),
                ),
        );
    }

    let mut color_swatches = div().flex().items_center().gap_1();
    for (idx, hex) in PIN_GROUP_COLORS.iter().enumerate() {
        let col_u32 = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x1677ff);
        let active = inputs.pin_group_color_idx == idx;
        let on_se = on_state_edit.clone();
        color_swatches = color_swatches.child(
            div()
                .id(("pg-col", idx))
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(col_u32))
                .border_2()
                .border_color(if active { p.text } else { p.border })
                .on_click(move |_, w, cx| {
                    on_se(Box::new(move |st, _, _| st.pin_group_color_idx = idx), w, cx);
                }),
        );
    }

    let pg_name = inputs.pin_group_name.read(cx).value().to_string();
    let pg_color = PIN_GROUP_COLORS
        .get(inputs.pin_group_color_idx)
        .copied()
        .unwrap_or("#1677ff");
    let ctx_pg = ctx.clone();
    let cb_pg = on_notify.clone();
    let on_se_clear = on_state_edit.clone();
    let sv_dir = save_shot.clone();
    let sv_low = save_shot.clone();
    let sv_rst = save_shot.clone();
    let dir_display = cfg
        .save_directory
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "默认图片目录（保存时可自由选择）".into());

    let mut ocr_bg = if ocr_ready { p.success } else { p.warning };
    ocr_bg.a = 0.14;
    let ocr_fg = if ocr_ready { p.success } else { p.warning };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(section_card(
            p,
            IconName::Keyboard,
            "全局截图与贴图快捷键（实时生效）",
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(pill_tag(
                        if ocr_ready { "INT8 离线 OCR 就绪" } else { "OCR 模型未就绪" },
                        Some(IconName::ScanText),
                        ocr_fg,
                        ocr_bg,
                    ))
                    .child({
                        let on_se_low = on_state_edit.clone();
                        Button::new("shot-sc-low")
                            .tooltip("一键切换为 Ctrl+Shift 系列低冲突热键")
                            .label("低冲突方案")
                            .on_click(move |_, w, cx| {
                                let mut next_cfg = ScreenshotConfig::default();
                                next_cfg.shortcut = "Ctrl+Shift+A".into();
                                next_cfg.quick_ocr_shortcut = "Ctrl+Shift+O".into();
                                next_cfg.pin_shortcut = "Ctrl+Shift+T".into();
                                next_cfg.toggle_pin_shortcut = "Ctrl+Shift+H".into();
                                next_cfg.history_shortcut = "Ctrl+Shift+E".into();
                                let sync_cfg = next_cfg.clone();
                                sv_low(
                                    Box::new(move |c| {
                                        c.shortcut = next_cfg.shortcut;
                                        c.quick_ocr_shortcut = next_cfg.quick_ocr_shortcut;
                                        c.pin_shortcut = next_cfg.pin_shortcut;
                                        c.toggle_pin_shortcut = next_cfg.toggle_pin_shortcut;
                                        c.history_shortcut = next_cfg.history_shortcut;
                                    }),
                                    Some("已应用低冲突全局快捷键并实时生效".into()),
                                    w,
                                    cx,
                                );
                                on_se_low(
                                    Box::new(move |st, w, cx| st.sync_shortcuts(&sync_cfg, w, cx)),
                                    w,
                                    cx,
                                );
                            })
                    })
                    .child({
                        let on_se_rst = on_state_edit.clone();
                        Button::new("shot-sc-reset")
                            .tooltip("恢复出厂默认截图热键")
                            .label("恢复默认")
                            .on_click(move |_, w, cx| {
                                let def = ScreenshotConfig::default();
                                let sync_def = def.clone();
                                sv_rst(
                                    Box::new(move |c| {
                                        c.shortcut = def.shortcut;
                                        c.quick_ocr_shortcut = def.quick_ocr_shortcut;
                                        c.pin_shortcut = def.pin_shortcut;
                                        c.toggle_pin_shortcut = def.toggle_pin_shortcut;
                                        c.history_shortcut = def.history_shortcut;
                                    }),
                                    Some("已恢复默认截图快捷键并实时生效".into()),
                                    w,
                                    cx,
                                );
                                on_se_rst(
                                    Box::new(move |st, w, cx| st.sync_shortcuts(&sync_def, w, cx)),
                                    w,
                                    cx,
                                );
                            })
                    })
                    .into_any_element(),
            ),
            {
                let sc_badge = |shortcut: &str| {
                    match shell::is_hotkey_registered(shortcut) {
                        Some(true) => {
                            let mut bg = p.success;
                            bg.a = 0.14;
                            pill_tag("已生效", Some(IconName::Check), p.success, bg)
                        }
                        Some(false) => {
                            let mut bg = p.danger;
                            bg.a = 0.14;
                            pill_tag("冲突占用", Some(IconName::Info), p.danger, bg)
                        }
                        None => pill_tag("未注册", None, p.text_secondary, p.control_bg),
                    }
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(setting_row(
                        p,
                        IconName::Keyboard,
                        "区域截图",
                        "唤起零拷贝 GPUI 全屏截图标注浮层",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(sc_badge(&cfg.shortcut))
                            .child(inputs.sc_capture.clone()),
                    ))
                    .child(setting_row(
                        p,
                        IconName::Keyboard,
                        "快速离线 OCR",
                        "框选文字区域后直接离线识别并复制到剪贴板",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(sc_badge(&cfg.quick_ocr_shortcut))
                            .child(inputs.sc_ocr.clone()),
                    ))
                    .child(setting_row(
                        p,
                        IconName::Keyboard,
                        "贴图最近截图",
                        "将最近一张截图以原生 Win32 透明分层窗置顶",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(sc_badge(&cfg.pin_shortcut))
                            .child(inputs.sc_pin.clone()),
                    ))
                    .child(setting_row(
                        p,
                        IconName::Keyboard,
                        "显隐贴图 / 解除穿透",
                        "一键切换全部贴图可见性或解除鼠标穿透",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(sc_badge(&cfg.toggle_pin_shortcut))
                            .child(inputs.sc_toggle_pin.clone()),
                    ))
                    .child(setting_row(
                        p,
                        IconName::Keyboard,
                        "打开截图历史",
                        "快速唤起主窗口并切换到截图历史页",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(sc_badge(&cfg.history_shortcut))
                            .child(inputs.sc_history.clone()),
                    ))
            },
        ))
        .child(section_card(
            p,
            IconName::SlidersHorizontal,
            "截图体验、保存路径与取色格式",
            None,
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(setting_row(
                    p,
                    IconName::FolderOpen,
                    "默认保存目录",
                    dir_display,
                    Button::new("shot-pick-dir")
                        .label("选择目录")
                        .on_click(move |_, w, cx| {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                let pstr = folder.to_string_lossy().to_string();
                                sv_dir(
                                    Box::new(move |c| c.save_directory = Some(pstr)),
                                    Some("已更新默认截图保存目录".into()),
                                    w,
                                    cx,
                                );
                            }
                        }),
                ))
                .child(setting_row(p, IconName::FileText, "导出文件名前缀", "保存 PNG 时自动拼入时间戳", prefix_bar))
                .child(setting_row(p, IconName::Palette, "取色器复制格式（按 C 复制）", "支持 HEX / RGB / HSL / HSV / CSS", fmt_bar))
                .child(setting_row(p, IconName::Maximize2, "选区尺寸显示单位", "导出 PNG 始终保持原始物理像素", unit_bar))
                .child(make_exp_toggle(
                    "exp-hide",
                    IconName::EyeOff,
                    "截屏时自动隐藏主窗口",
                    "避免配置中心遮挡待截取桌面区域",
                    cfg.experience.hide_main_window,
                    |c, v| c.experience.hide_main_window = v,
                ))
                .child(make_exp_toggle(
                    "exp-grid",
                    IconName::Search,
                    "显示 11×11 像素放大镜与十字准星",
                    "框选时精确定位像素边缘与实时取色",
                    cfg.experience.grid,
                    |c, v| c.experience.grid = v,
                ))
                .child(make_exp_toggle(
                    "exp-hints",
                    IconName::Info,
                    "显示顶部操作提示与色值条",
                    "展示当前选区尺寸、色值与快捷键提示",
                    cfg.experience.hints,
                    |c, v| c.experience.hints = v,
                ))
                .child(make_exp_toggle(
                    "exp-rem",
                    IconName::Brush,
                    "记住上次使用的标注工具",
                    "下次截图自动恢复上次常用标注工具",
                    cfg.experience.remember_tool,
                    |c, v| c.experience.remember_tool = v,
                ))
                .child(make_exp_toggle(
                    "exp-auto-tr",
                    IconName::Languages,
                    "OCR 识别后自动调用翻译服务",
                    "启用后仅发送 OCR 文字给下方已配置服务，不发送图片",
                    cfg.experience.auto_translate_after_ocr,
                    |c, v| c.experience.auto_translate_after_ocr = v,
                ))
                .child(make_exp_toggle(
                    "exp-auto-ocr", IconName::ScanText,
                    "框选后自动识别文字", "离线后台识别；不自动复制、不展开面板、不触发翻译",
                    cfg.experience.auto_ocr_after_selection,
                    |c, v| c.experience.auto_ocr_after_selection = v,
                ))
                .child(div().text_xs().text_color(p.text_secondary).child(translation::TranslationSnapshot::capture(&ctx.state).map(|s|s.disclosure()).unwrap_or_else(|e|e))),
        ))
        .child(section_card(
            p,
            IconName::Brush,
            "常用标注工具栏显隐与排序",
            None,
            tools_list,
        ))
        .child(section_card(
            p,
            IconName::Type,
            format!("常用标注文字字体（{cur_fav_len} / 10）"),
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div().w(px(210.0)).child(
                            Select::new(&inputs.fav_font_select)
                                .small()
                                .search_placeholder("搜索字体…")
                                .highlight_matches(true),
                        ),
                    )
                    .child(
                        Button::new("fav-font-add")
                            .primary()
                            .label("添加字体")
                            .on_click(move |_, w, cx| {
                                let font = selected_font_to_add.clone();
                                if cur_fav_len >= 10 {
                                    toast_error("最多保留 10 个常用标注字体", w, cx);
                                    return;
                                }
                                sv_add_font(
                                    Box::new(move |c| {
                                        if !c.text_font_favorites.iter().any(|x| x == &font) {
                                            c.text_font_favorites.push(font);
                                        }
                                    }),
                                    Some("已添加到常用标注字体".into()),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .into_any_element(),
            ),
            fav_font_chips,
        ))
        .child(section_card(
            p,
            IconName::Pin,
            "桌面贴图全局控制与贴图分组",
            None,
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(make_exp_toggle(
                    "pin-restore-startup",
                    IconName::Pin,
                    "重启恢复桌面贴图",
                    "下次启动恢复未关闭贴图；关闭此开关不会删除已保存的快照",
                    cfg.experience.restore_pins,
                    |c, v| c.experience.restore_pins = v,
                ))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_secondary)
                        .child(format!("已打开 {} 张 · {}", pin_status.open_ids.len(), pin_status.message)),
                )
                .child(Button::new("open-static-whiteboard").label("打开静态演示白板（新建空白）")
                    .on_click({let ctx=ctx.clone();move|_,_,_|ctx.events.publish(DomainEvent::UiCommand(dock_mapper_core::events::UiCommand::OpenWhiteboard))}))
                .child(div().text_xs().text_color(p.text_secondary).child("区域实时贴图：截图选区工具条点‘实时’，初始暂停，最高4 FPS；只读可见桌面，不跟随窗口。独立窗口采集、最小化保活和HDR未开放。"))
                .children(pin_status.live_pins.iter().enumerate().map(|(index,live)|{
                    let id=live.id.clone();let static_id=id.clone();
                    div().flex().flex_col().gap_2()
                        .child(div().text_sm().child(format!("区域 ({},{}) {}×{} · 已采集{}帧 / 覆盖丢弃{}帧 · {}",live.source.x,live.source.y,live.source.width,live.source.height,live.frames,live.replaced,live.message)))
                        .child(div().flex().gap_2()
                            .child(Button::new(("live-toggle",index)).label(if live.running{"暂停实时"}else{"启动 / 重试实时"})
                                .on_click(move|_,w,cx|match native_pin::toggle_live_pin(id.clone()){Ok(())=>toast_info("请求已提交，请查看实时贴图执行状态",w,cx),Err(e)=>toast_error(e,w,cx)}))
                            .child(Button::new(("live-static",index)).label("停止并转静态")
                                .on_click(move|_,w,cx|match native_pin::make_live_pin_static(static_id.clone()){Ok(())=>toast_info("转静态请求已提交，请查看执行状态",w,cx),Err(e)=>toast_error(e,w,cx)})))
                }))
                .children(pin_status.ocr_results.iter().enumerate().map(|(index,(id,text))| {
                    let text=text.clone();let ctx=ctx.clone();let p=*p;
                    Button::new(("pin-ocr-result",index)).label(format!("编辑 / 复制贴图 OCR：{id}"))
                        .on_click(move |_,w,cx|crate::components::detail_sheets::open_ocr_result_sheet(ctx.clone(),text.clone(),p,w,cx))
                }))
                .when(group_error.is_some() || !pin_status.errors.is_empty(), |d| {
                    let mut errors = pin_status.errors.clone();
                    if let Some(error) = &group_error {
                        errors.push(error.clone());
                    }
                    d.child(div().text_sm().text_color(p.text).child(errors.join("\n")))
                })
                .child(
                    Button::new("pin-retry-state")
                        .label("重试读取与保存贴图")
                        .on_click({
                            let cb = on_notify.clone();
                            move |_, w, cx| match native_pin::retry_persistence() {
                                Ok(()) => cb(Some("重试请求已提交，请查看贴图执行结果".into()), false, w, cx),
                                Err(e) => cb(Some(e), true, w, cx),
                            }
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("分组总数保留已关闭成员；关闭组不移除归属，删除组不关闭贴图。重启后隐藏和穿透会恢复为可操作。"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("pin-toggle-all")
                                .label("显示 / 隐藏全部贴图")
                                .on_click(|_, _, _| native_pin::toggle_all_pins()),
                        )
                        .child(
                            Button::new("pin-restore-int")
                                .label("解除全部鼠标穿透")
                                .on_click(|_, _, _| native_pin::disable_all_passthrough()),
                        )
                        .child(
                            Button::new("pin-restore-closed")
                                .label("恢复上一个关闭贴图")
                                .on_click(|_, _, _| native_pin::restore_last_closed_pin()),
                        )
                        .child(
                            Button::new("pin-close-all")
                                .danger()
                                .label("关闭全部贴图")
                                .on_click(|_, w, cx| {
                                    confirm_danger(
                                        "关闭全部桌面贴图？",
                                        "全部贴图将关闭；本次会话最近 10 张可通过「恢复上一个关闭贴图」找回。",
                                        "确认关闭",
                                        w,
                                        cx,
                                        |w, cx| {
                                            native_pin::close_all_pins();
                                            toast_info("关闭请求已提交，请查看贴图执行结果", w, cx);
                                        },
                                    );
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(div().flex_1().min_w(px(180.0)).child(Input::new(&inputs.pin_group_name)))
                        .child(color_swatches)
                        .child(
                            Button::new("pg-create")
                                .primary()
                                .label("新建分组")
                                .on_click(move |_, w, cx| {
                                    let trimmed = pg_name.trim().to_string();
                                    if trimmed.is_empty() {
                                        cb_pg(Some("请输入贴图分组名称".into()), true, w, cx);
                                        return;
                                    }
                                    match pin_groups::create_group(
                                        &ctx_pg.db,
                                        &ctx_pg.events,
                                        &trimmed,
                                        Some(pg_color),
                                    ) {
                                        Ok(_) => {
                                            on_se_clear(
                                                Box::new(|st, w, cx| {
                                                    st.pin_group_name
                                                        .update(cx, |s, cx| s.set_value("", w, cx));
                                                }),
                                                w,
                                                cx,
                                            );
                                            cb_pg(Some(format!("已创建贴图分组「{trimmed}」")), false, w, cx);
                                        }
                                        Err(e) => cb_pg(Some(e), true, w, cx),
                                    }
                                }),
                        ),
                )
                .when(!groups.is_empty(), |d| d.child(group_chips)),
        ))
}

fn render_shot_history(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    inputs: &ScreenshotPageInputs,
    thumb_cache: &mut crate::state::ThumbCache,
    cx: &App,
    on_state_edit: impl Fn(Box<dyn FnOnce(&mut ScreenshotPageInputs, &mut Window, &mut App)>, &mut Window, &mut App)
        + Clone
        + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let query = inputs.history_search.read(cx).value().trim().to_lowercase();
    let custom_start = match inputs.history_date_start.read(cx).date() {
        CalendarDate::Single(Some(d)) => d.to_string(),
        _ => String::new(),
    };
    let custom_end = match inputs.history_date_end.read(cx).date() {
        CalendarDate::Single(Some(d)) => d.to_string(),
        _ => String::new(),
    };
    let has_custom_date = !custom_start.trim().is_empty() || !custom_end.trim().is_empty();
    let custom_date_error = if has_custom_date {
        matches_local_date_bounds(0, &custom_start, &custom_end).err()
    } else {
        None
    };
    // V2-02: When date range is reversed, keep filtering with the last valid bounds instead of wiping the list
    let (eff_start, eff_end) = if custom_date_error.is_some() {
        (
            inputs.last_valid_date_bounds.0.as_str(),
            inputs.last_valid_date_bounds.1.as_str(),
        )
    } else {
        (custom_start.as_str(), custom_end.as_str())
    };
    let eff_has_custom_date = !eff_start.trim().is_empty() || !eff_end.trim().is_empty();

    let entries_res = ctx.state.history.list();
    let history_load_error = entries_res.as_ref().err().cloned();
    let mut entries = entries_res.unwrap_or_default();
    let total_raw_entries = entries.len();
    if inputs.history_oldest_first {
        entries.reverse();
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let filtered: Vec<_> = entries
        .into_iter()
        .filter(|e| match inputs.history_filter {
            HistoryFilterMode::All => true,
            HistoryFilterMode::Favorites => e.favorite,
            HistoryFilterMode::WithOcr => !e.ocr_text.trim().is_empty(),
        })
        .filter(|e| {
            if eff_has_custom_date {
                matches_local_date_bounds(e.created_at_ms as i64, eff_start, eff_end)
                    .unwrap_or(true)
            } else {
                match inputs.history_date_range {
                    HistoryDateRange::All => true,
                    HistoryDateRange::Today => format_date_group(e.created_at_ms as i64) == "今天",
                    HistoryDateRange::Last7Days => {
                        now_ms.saturating_sub(e.created_at_ms) <= 7 * 86_400_000
                    }
                    HistoryDateRange::Last30Days => {
                        now_ms.saturating_sub(e.created_at_ms) <= 30 * 86_400_000
                    }
                }
            }
        })
        .filter(|e| {
            query.is_empty()
                || e.id.to_lowercase().contains(&query)
                || e.ocr_text.to_lowercase().contains(&query)
        })
        .collect();

    let visible_limit = inputs.history_visible_limit.max(48);
    for entry in filtered.iter().take(visible_limit) {
        let key = format!("shot:{}", entry.id);
        if !thumb_cache.contains_key(&key) {
            match ctx.state.history.thumbnail(&entry.id).and_then(|bytes| decode_render_image(&bytes)) {
                Ok((img_data, w, h)) => {
                    thumb_cache.insert_ready(key, img_data, (w as usize) * (h as usize) * 4);
                }
                Err(err) => {
                    thumb_cache.insert_failed(key, err);
                }
            }
        }
    }

    let type_idx = match inputs.history_filter {
        HistoryFilterMode::All => 0,
        HistoryFilterMode::Favorites => 1,
        HistoryFilterMode::WithOcr => 2,
    };
    let on_se_type = on_state_edit.clone();
    let type_pills = TabBar::new("hist-type-tabs")
        .segmented()
        .small()
        .selected_index(type_idx)
        .on_click(move |ix, w, cx| {
            let mode = match *ix {
                1 => HistoryFilterMode::Favorites,
                2 => HistoryFilterMode::WithOcr,
                _ => HistoryFilterMode::All,
            };
            on_se_type(Box::new(move |st, _, _| st.history_filter = mode), w, cx);
        })
        .child(Tab::new().label("全部"))
        .child(Tab::new().label("仅收藏"))
        .child(Tab::new().label("含 OCR 文本"));

    let dr_idx = match inputs.history_date_range {
        HistoryDateRange::All => 0,
        HistoryDateRange::Today => 1,
        HistoryDateRange::Last7Days => 2,
        HistoryDateRange::Last30Days => 3,
    };
    let on_se_dr = on_state_edit.clone();
    let date_pills = TabBar::new("hist-date-tabs")
        .segmented()
        .small()
        .selected_index(dr_idx)
        .on_click(move |ix, w, cx| {
            let dr = match *ix {
                1 => HistoryDateRange::Today,
                2 => HistoryDateRange::Last7Days,
                3 => HistoryDateRange::Last30Days,
                _ => HistoryDateRange::All,
            };
            on_se_dr(Box::new(move |st, _, _| st.history_date_range = dr), w, cx);
        })
        .child(Tab::new().label("全部时间"))
        .child(Tab::new().label("今天"))
        .child(Tab::new().label("近 7 天"))
        .child(Tab::new().label("近 30 天"));

    let oldest = inputs.history_oldest_first;
    let fav_first = inputs.history_fav_first;
    let cur_cols = inputs.history_cols;
    let ctx_clear = ctx.clone();
    let cb_clear = on_notify.clone();
    let ocr_busy_ids = inputs.ocr_busy_ids.clone();

    let mut groups_container = div().flex().flex_col().gap_4();
    if let Some(load_err) = history_load_error {
        let cb_retry = on_notify.clone();
        groups_container = groups_container.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Alert::error("hist-load-alert", format!("读取截图历史失败：{load_err}"))
                        .title("历史记录加载异常"),
                )
                .child(
                    div().flex().child(
                        Button::new("hist-load-retry")
                            .small()
                            .label("重试加载")
                            .on_click(move |_, w, cx| cb_retry(None, false, w, cx)),
                    ),
                ),
        );
    } else if filtered.is_empty() {
        let empty_el = if total_raw_entries == 0 {
            let ev_cap = ctx.events.clone();
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .media(EmptyMedia::new().child(lucide(IconName::Camera, 28.0, p.text_secondary)))
                        .title(EmptyTitle::new().child("还没有历史截图"))
                        .description(EmptyDescription::new().child(
                            "按下截屏快捷键或点击下方按钮，完成复制、保存或贴图后将自动保存在这里。",
                        )),
                )
                .content(
                    EmptyContent::new().child(
                        Button::new("hist-empty-capture")
                            .primary()
                            .small()
                            .label("立即截屏")
                            .on_click(move |_, _, _| {
                                ev_cap.publish(DomainEvent::UiCommand(UiCommand::StartCapture));
                            }),
                    ),
                )
        } else {
            let on_reset_filters = on_state_edit.clone();
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .media(EmptyMedia::new().child(lucide(IconName::Search, 28.0, p.text_secondary)))
                        .title(EmptyTitle::new().child("没有匹配的截图记录"))
                        .description(EmptyDescription::new().child(
                            "当前搜索词、类型或日期条件未命中任何记录，可调整条件或一键重置筛选。",
                        )),
                )
                .content(
                    EmptyContent::new().child(
                        Button::new("hist-empty-reset")
                            .small()
                            .label("清除全部筛选")
                            .on_click(move |_, w, cx| {
                                on_reset_filters(
                                    Box::new(|st, w, cx| {
                                        st.history_search.update(cx, |s, cx| s.set_value("", w, cx));
                                        st.history_date_start.update(cx, |s, cx| {
                                            s.set_date(CalendarDate::Single(None), w, cx);
                                        });
                                        st.history_date_end.update(cx, |s, cx| {
                                            s.set_date(CalendarDate::Single(None), w, cx);
                                        });
                                        st.last_valid_date_bounds = (String::new(), String::new());
                                        st.history_filter = HistoryFilterMode::All;
                                        st.history_date_range = HistoryDateRange::All;
                                    }),
                                    w,
                                    cx,
                                );
                            }),
                    ),
                )
        };
        groups_container = groups_container.child(
            div()
                .w_full()
                .py_6()
                .rounded(px(10.0))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(empty_el),
        );
    } else {
        let session_ids: Vec<String> = filtered.iter().map(|e| e.id.clone()).collect();
        let mut date_groups: Vec<(
            String,
            Vec<(usize, &dock_mapper_core::history::ScreenshotHistorySummary)>,
        )> = Vec::new();
        for (idx, entry) in filtered.iter().take(visible_limit).enumerate() {
            let bucket = format_date_group(entry.created_at_ms as i64);
            if let Some((_, list)) = date_groups.iter_mut().find(|(k, _)| k == &bucket) {
                list.push((idx, entry));
            } else {
                date_groups.push((bucket, vec![(idx, entry)]));
            }
        }

        if inputs.history_fav_first {
            for (_, list) in &mut date_groups {
                list.sort_by_key(|(_, e)| !e.favorite);
            }
        }

        let hist_cols = inputs.history_cols.unwrap_or_else(|| {
            if workspace_width >= 1120.0 {
                4
            } else if workspace_width >= 820.0 {
                3
            } else if workspace_width >= 520.0 {
                2
            } else {
                1
            }
        });

        for (group_label, items) in date_groups {
            let group_count = items.len();
            let mut cards: Vec<AnyElement> = Vec::with_capacity(group_count);
            for (idx, entry) in items {
            let id_prev = entry.id.clone();
            let id_pin = entry.id.clone();
            let id_copy = entry.id.clone();
            let id_ocr = entry.id.clone();

            let id_fav = entry.id.clone();
            let id_del = entry.id.clone();
            let fav = entry.favorite;
            let ev_prev = ctx.events.clone();
            let ctx_pin = ctx.clone();
            let ctx_copy = ctx.clone();
            let ctx_ocr = ctx.clone();

            let ctx_fav = ctx.clone();
            let ctx_del = ctx.clone();
            let cb_pin = on_notify.clone();
            let cb_copy = on_notify.clone();

            let cb_fav = on_notify.clone();
            let cb_del = on_notify.clone();
            let on_se_ocr = on_state_edit.clone();
            let is_ocr_busy = ocr_busy_ids.contains(&entry.id);
            let thumb = thumb_cache.get_ready(&format!("shot:{}", entry.id));
            let ocr_preview = (!entry.ocr_text.trim().is_empty())
                .then(|| entry.ocr_text.replace('\n', " "));

            cards.push(
                div()
                    .w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(10.0))
                    .bg(p.surface)
                    .border_1()
                    .border_color(if fav { p.warning } else { p.border })
                    .child(
                        div()
                            .id(("hist-thumb-btn", idx))
                            .h(px(156.0))
                            .w_full()
                            .rounded(px(7.0))
                            .bg(p.control_bg)
                            .border_1()
                            .border_color(p.border)
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .on_click({
                                let sess = session_ids.clone();
                                move |_, _, _| {
                                    ev_prev.publish(DomainEvent::UiCommand(
                                        UiCommand::OpenHistoryPreview {
                                            id: id_prev.clone(),
                                            session_ids: sess.clone(),
                                        },
                                    ));
                                }
                            })
                            .child(if let Some(img_data) = thumb {
                                img(img_data)
                                    .max_h(px(152.0))
                                    .max_w_full()
                                    .into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(lucide(IconName::Image, 22.0, p.text_secondary))
                                    .child("缩略图加载失败")
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(format!("{}×{}", entry.width, entry.height)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.text_secondary)
                                    .child(format!(
                                        "{} · {:.1} KB",
                                        format_record_time(entry.created_at_ms as i64),
                                        entry.total_bytes as f64 / 1024.0
                                    )),
                            ),
                    )
                    .when_some(ocr_preview, |d, txt| {
                        let ctx_sh = ctx.clone();
                        let full_ocr = txt.clone();
                        let pal = *p;
                        d.child(
                            div()
                                .id(("hist-ocr-chip", idx))
                                .px_2()
                                .py_1()
                                .rounded(px(5.0))
                                .bg(p.control_bg)
                                .border_1()
                                .border_color(p.border)
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(p.text_secondary)
                                .on_click(move |_, w, cx| {
                                    open_ocr_result_sheet(ctx_sh.clone(), full_ocr.clone(), pal, w, cx);
                                })
                                .child(txt.chars().take(48).collect::<String>()),
                        )
                    })
                    .child({
                        let pal_menu = *p;
                        let show_pin_inline = hist_cols <= 3;
                        let ctx_pin_menu = ctx_pin.clone();
                        let id_pin_menu = id_pin.clone();
                        let cb_pin_menu = cb_pin.clone();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(("hist-copy", idx))
                                            .small()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .tooltip("复制到剪贴板")
                                            .on_click(move |_, w, cx| {
                                                match ctx_copy
                                                    .state
                                                    .history
                                                    .image(&id_copy)
                                                    .and_then(|bytes| {
                                                        image::load_from_memory(&bytes)
                                                            .map(|i| i.to_rgba8())
                                                            .map_err(|e| format!("解码失败：{e}"))
                                                    }) {
                                                    Ok(rgba) => {
                                                        let (rw, rh) = rgba.dimensions();
                                                        let copy_res = arboard::Clipboard::new()
                                                            .map_err(|e| format!("无法访问剪贴板：{e}"))
                                                            .and_then(|mut cb| {
                                                                cb.set_image(arboard::ImageData {
                                                                    width: rw as usize,
                                                                    height: rh as usize,
                                                                    bytes: std::borrow::Cow::Owned(rgba.into_raw()),
                                                                })
                                                                .map_err(|e| format!("写入剪贴板失败：{e}"))
                                                            });
                                                        match copy_res {
                                                            Ok(()) => cb_copy(Some("已复制截图到剪贴板".into()), false, w, cx),
                                                            Err(e) => cb_copy(Some(e), true, w, cx),
                                                        }
                                                    }
                                                    Err(e) => cb_copy(Some(e), true, w, cx),
                                                }
                                            }),
                                    )
                                    .when(show_pin_inline, |d| {
                                        d.child(
                                            Button::new(("hist-pin", idx))
                                                .small()
                                                .ghost()
                                                .icon(IconName::Pin)
                                                .tooltip("贴图到桌面")
                                                .on_click(move |_, w, cx| {
                                                    match ctx_pin
                                                        .state
                                                        .history
                                                        .image(&id_pin)
                                                        .and_then(|bytes| native_pin::pin_png_bytes(&bytes, None, None))
                                                    {
                                                        Ok(_) => cb_pin(Some("已贴图到桌面".into()), false, w, cx),
                                                        Err(e) => cb_pin(Some(e), true, w, cx),
                                                    }
                                                }),
                                        )
                                    })
                                    .child(
                                        Button::new(("hist-fav", idx))
                                            .small()
                                            .ghost()
                                            .icon(IconName::Star)
                                            .tooltip(if fav { "取消收藏" } else { "加入收藏" })
                                            .on_click(move |_, w, cx| {
                                                let res = ctx_fav.state.history.set_favorite(&id_fav, !fav);
                                                ctx_fav.events.publish(DomainEvent::HistoryUpdated);
                                                match res {
                                                    Ok(_) => cb_fav(None, false, w, cx),
                                                    Err(e) => cb_fav(Some(e), true, w, cx),
                                                }
                                            }),
                                    ),
                            )
                            .child(
                                Button::new(("hist-more", idx))
                                    .small()
                                    .ghost()
                                    .icon(IconName::Ellipsis)
                                    .loading(is_ocr_busy)
                                    .tooltip("更多操作（OCR、删除）")
                                    .dropdown_menu(move |menu, _, _| {
                                        let mut m = menu;
                                        if !show_pin_inline {
                                            let ctx_p = ctx_pin_menu.clone();
                                            let id_p = id_pin_menu.clone();
                                            let cb_p = cb_pin_menu.clone();
                                            m = m.item(
                                                PopupMenuItem::new("贴图到桌面")
                                                    .icon(IconName::Pin)
                                                    .on_click(move |_, w, cx| {
                                                        match ctx_p
                                                            .state
                                                            .history
                                                            .image(&id_p)
                                                            .and_then(|bytes| native_pin::pin_png_bytes(&bytes, None, None))
                                                        {
                                                            Ok(_) => cb_p(Some("已贴图到桌面".into()), false, w, cx),
                                                            Err(e) => cb_p(Some(e), true, w, cx),
                                                        }
                                                    }),
                                            );
                                        }
                                        let ctx_o = ctx_ocr.clone();
                                        let id_o = id_ocr.clone();
                                        let on_o = on_se_ocr.clone();

                                        let ctx_d = ctx_del.clone();
                                        let id_d = id_del.clone();
                                        let cb_d = cb_del.clone();
                                        m.item(
                                            PopupMenuItem::new(if is_ocr_busy {
                                                "取消 OCR"
                                            } else {
                                                "离线文字识别 (OCR)"
                                            })
                                            .icon(IconName::ScanText)
                                            .on_click(move |_, w, cx| {
                                                if is_ocr_busy {
                                                    let id_cancel=id_o.clone();
                                                    on_o(Box::new(move |st,_,_| {st.ocr_requests.remove(&id_cancel);st.ocr_busy_ids.remove(&id_cancel);}),w,cx);
                                                    toast_info("已取消此图片的 OCR",w,cx);return;
                                                }
                                                let Some(ocr_svc) = ctx_o.ocr.clone() else {
                                                    toast_error("离线 OCR 引擎未就绪", w, cx);
                                                    return;
                                                };
                                                let owner=ocr_svc.request(dock_mapper_core::ocr_tasks::OcrSource::History(id_o.clone()),0);
                                                let token=owner.token();
                                                let id_set = id_o.clone();
                                                on_o(
                                                    Box::new(move |st, _, _| {st.ocr_busy_ids.insert(id_set.clone());st.ocr_requests.insert(id_set,owner);}),
                                                    w,
                                                    cx,
                                                );
                                                let win_h = w.window_handle();
                                                let ctx_bg = ctx_o.clone();
                                                let id_bg = id_o.clone();
                                                let on_se_done = on_o.clone();
                                                cx.spawn(async move |cx: &mut AsyncApp| {
                                                    let id_job = id_bg.clone();
                                                    let ctx_job = ctx_bg.clone();
                                                    let task_token=token.clone();
                                                    let res = ctx_bg
                                                        .tokio_rt
                                                        .spawn(async move {
                                                            let bytes = ctx_job.state.history.image(&id_job)?;
                                                            ocr_svc.recognize_for(task_token,bytes).await
                                                        })
                                                        .await;
                                                    let _ = cx.update_window(win_h, |_, w, cx| {
                                                        on_se_done(
                                                            Box::new({let id=id_bg.clone();let request_id=token.id;move |st,_,_| {
                                                                if st.ocr_requests.get(&id).is_some_and(|o|o.token().id==request_id) {st.ocr_busy_ids.remove(&id);}
                                                            }}),
                                                            w,
                                                            cx,
                                                        );
                                                        if !token.is_current() {return;}
                                                        match res {
                                                            Ok(Ok(r)) if !r.text.trim().is_empty() => {
                                                                let saved=ctx_bg.state.history.save_ocr_text(&id_bg,&r.text);
                                                                if saved.is_ok() {ctx_bg.events.publish(DomainEvent::HistoryUpdated);}
                                                                let delivery=ctx_bg.clipboard.deliver_ocr_text(&ctx_bg.db,&ctx_bg.events,&r.text);
                                                                let mut notice=delivery.message();
                                                                if let Err(e)=saved {notice.push_str(&format!("；截图历史 OCR 保存失败：{e}"));}
                                                                toast_info(notice.clone(),w,cx);
                                                                crate::components::detail_sheets::open_history_ocr_result_sheet(ctx_bg.clone(),r.text,pal_menu,notice,id_bg.clone(),w,cx);
                                                            }
                                                            Ok(Ok(_)) => toast_info("未在截图中识别到文字", w, cx),
                                                            Ok(Err(e)) => toast_error(e, w, cx),
                                                            Err(e) => toast_error(format!("OCR 异常：{e}"), w, cx),
                                                        }
                                                    });
                                                })
                                                .detach();
                                            }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new("删除此条截图")
                                                .icon(IconName::Trash)
                                                .on_click(move |_, w, cx| {
                                                    let ctx_c = ctx_d.clone();
                                                    let id_c = id_d.clone();
                                                    let cb_c = cb_d.clone();
                                                    confirm_danger(
                                                        "删除此条截图记录？",
                                                        "将永久删除该截图及其缩略图，此操作不可撤销。",
                                                        "确认删除",
                                                        w,
                                                        cx,
                                                        move |w, cx| {
                                                            let res = ctx_c.state.history.delete(&id_c);
                                                            ctx_c.events.publish(DomainEvent::HistoryUpdated);
                                                            match res {
                                                                Ok(_) => cb_c(Some("已删除截图记录".into()), false, w, cx),
                                                                Err(e) => cb_c(Some(e), true, w, cx),
                                                            }
                                                        },
                                                    );
                                                }),
                                        )
                                    }),
                            )
                    })
                    .into_any_element(),
            );
            }
            groups_container = groups_container.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .child(lucide(IconName::Calendar, 14.0, p.primary))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(group_label),
                            )
                            .child(pill_tag(
                                format!("{group_count} 张"),
                                None,
                                p.text_secondary,
                                p.control_bg,
                            )),
                    )
                    .child(responsive_grid_rows(cards, hist_cols, 12.0)),
            );
        }
        if filtered.len() > visible_limit {
            let on_more = on_state_edit.clone();
            let shown = visible_limit;
            let total = filtered.len();
            groups_container = groups_container.child(
                div()
                    .flex()
                    .justify_center()
                    .pt_2()
                    .child(
                        Button::new("hist-load-more")
                            .label(format!("加载更多（已显示 {shown} / 共 {total} 张）"))
                            .on_click(move |_, w, cx| {
                                on_more(
                                    Box::new(|st, _, _| {
                                        st.history_visible_limit = st.history_visible_limit.saturating_add(48);
                                    }),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(
                    // V2-02 Row 1: Search (priority width) + Type TabBar + View menu + Manage menu
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(lucide(IconName::Search, 16.0, p.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .child(Input::new(&inputs.history_search).small().cleanable(true)),
                        )
                        .child(type_pills)
                        .child({
                            let on_view = on_state_edit.clone();
                            Button::new("hist-view-menu")
                                .small()
                                .icon(IconName::SlidersHorizontal)
                                .label("视图")
                                .tooltip("排序、收藏优先与列数设置")
                                .dropdown_menu(move |menu, _, _| {
                                    let on1 = on_view.clone();
                                    let on2 = on_view.clone();
                                    let on3 = on_view.clone();
                                    let on_c0 = on_view.clone();
                                    let on_c2 = on_view.clone();
                                    let on_c3 = on_view.clone();
                                    let on_c4 = on_view.clone();
                                    menu.label("排序方式")
                                        .item(
                                            PopupMenuItem::new("最新优先")
                                                .checked(!oldest)
                                                .on_click(move |_, w, cx| {
                                                    on1(Box::new(|st, _, _| st.history_oldest_first = false), w, cx);
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("最早优先")
                                                .checked(oldest)
                                                .on_click(move |_, w, cx| {
                                                    on2(Box::new(|st, _, _| st.history_oldest_first = true), w, cx);
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("当日收藏优先")
                                                .checked(fav_first)
                                                .on_click(move |_, w, cx| {
                                                    on3(Box::new(|st, _, _| st.history_fav_first = !st.history_fav_first), w, cx);
                                                }),
                                        )
                                        .separator()
                                        .label("每行列数")
                                        .item(
                                            PopupMenuItem::new("自动适配")
                                                .checked(cur_cols.is_none())
                                                .on_click(move |_, w, cx| {
                                                    on_c0(Box::new(|st, _, _| st.history_cols = None), w, cx);
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("2 列")
                                                .checked(cur_cols == Some(2))
                                                .on_click(move |_, w, cx| {
                                                    on_c2(Box::new(|st, _, _| st.history_cols = Some(2)), w, cx);
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("3 列")
                                                .checked(cur_cols == Some(3))
                                                .on_click(move |_, w, cx| {
                                                    on_c3(Box::new(|st, _, _| st.history_cols = Some(3)), w, cx);
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("4 列")
                                                .checked(cur_cols == Some(4))
                                                .on_click(move |_, w, cx| {
                                                    on_c4(Box::new(|st, _, _| st.history_cols = Some(4)), w, cx);
                                                }),
                                        )
                                })
                        })
                        .child({
                            let ctx_m = ctx_clear.clone();
                            let cb_m = cb_clear.clone();
                            Button::new("hist-manage-menu")
                                .small()
                                .ghost()
                                .icon(IconName::Ellipsis)
                                .tooltip("批量管理")
                                .dropdown_menu(move |menu, _, _| {
                                    let ctx_c = ctx_m.clone();
                                    let cb_c = cb_m.clone();
                                    menu.item(
                                        PopupMenuItem::new("清空所有非收藏截图…")
                                            .icon(IconName::Trash)
                                            .on_click(move |_, w, cx| {
                                                let ctx_d = ctx_c.clone();
                                                let cb_d = cb_c.clone();
                                                confirm_danger(
                                                    "清空所有非收藏截图历史？",
                                                    "将永久删除所有未加星标的本地截图与缩略图，收藏截图与当前筛选条件不受影响。",
                                                    "确认清空",
                                                    w,
                                                    cx,
                                                    move |w, cx| {
                                                        match ctx_d.state.history.clear_unfavorited() {
                                                            Ok(_) => {
                                                                ctx_d.events.publish(DomainEvent::HistoryUpdated);
                                                                cb_d(Some("已清空所有非收藏截图历史".into()), false, w, cx);
                                                            }
                                                            Err(e) => cb_d(Some(e), true, w, cx),
                                                        }
                                                    },
                                                );
                                            }),
                                    )
                                })
                        }),
                )
                .child(
                    // V2-02 Row 2: Quick date pills + Two cleanable Kit DatePickers (single-sided supported)
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(date_pills)
                        .child(div().w(px(1.0)).h(px(16.0)).bg(p.border).mx_1())
                        .child(
                            div().w(px(142.0)).child(
                                DatePicker::new(&inputs.history_date_start)
                                    .small()
                                    .cleanable(true)
                                    .placeholder("起始日期"),
                            ),
                        )
                        .child(div().text_xs().text_color(p.text_secondary).child("至"))
                        .child(
                            div().w(px(142.0)).child(
                                DatePicker::new(&inputs.history_date_end)
                                    .small()
                                    .cleanable(true)
                                    .placeholder("结束日期"),
                            ),
                        )
                        .when_some(custom_date_error.clone(), |d, err| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger)
                                    .child(format!("{err}（已保留上次有效筛选）")),
                            )
                        }),
                ),
        )
        .child(groups_container)
}

fn render_translation_settings(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    inputs: &ScreenshotPageInputs,
    cx: &App,
    on_state_edit: impl Fn(Box<dyn FnOnce(&mut ScreenshotPageInputs, &mut Window, &mut App)>, &mut Window, &mut App)
        + Clone
        + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let view = translation::get_translation_settings(&ctx.state).ok();
    let provider = inputs.trans_provider;
    let source = inputs.trans_source;
    let target = inputs.trans_target;
    let deepl_free = inputs.trans_deepl_free;

    let verified = view.as_ref().is_some_and(|v| match provider {
        Provider::Baidu => v.baidu_verified,
        Provider::Deepl => v.deepl_verified,
        Provider::Openai => v.openai_verified,
    });
    let mut ver_bg = if verified { p.success } else { p.text_secondary };
    ver_bg.a = 0.14;
    let ver_fg = if verified { p.success } else { p.text_secondary };
    let provider_bar = setting_row(
        p,
        IconName::Languages,
        "当前翻译服务商",
        "支持百度翻译、DeepL 及所有 OpenAI 兼容模型接口",
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(pill_tag(
                if verified { "已验证" } else { "未验证" },
                Some(if verified { IconName::Check } else { IconName::Info }),
                ver_fg,
                ver_bg,
            ))
            .child(
                div()
                    .w(px(270.0))
                    .child(Select::new(&inputs.trans_provider_select).small()),
            ),
    );

    let mut openai_presets_bar = div().flex().flex_wrap().gap_1();
    for (idx, &(name, base_url, model, _url)) in OPENAI_PRESETS.iter().enumerate() {
        let on_se = on_state_edit.clone();
        openai_presets_bar = openai_presets_bar.child(
            Button::new(("oai-pre", idx)).label(name).on_click(move |_, w, cx| {
                on_se(
                    Box::new(move |st, w, cx| {
                        st.openai_base_url
                            .update(cx, |s, cx| s.set_value(base_url, w, cx));
                        st.openai_model
                            .update(cx, |s, cx| s.set_value(model, w, cx));
                    }),
                    w,
                    cx,
                );
            }),
        );
    }

    let baidu_id_val = inputs.baidu_app_id.read(cx).value().to_string();
    let api_key_val = inputs.api_key.read(cx).value().to_string();
    let base_url_val = inputs.openai_base_url.read(cx).value().to_string();
    let model_val = inputs.openai_model.read(cx).value().to_string();
    let glossary_val = inputs.custom_glossary.read(cx).value().to_string();
    let test_text_val = inputs.test_text.read(cx).value().to_string();

    let build_draft = move || -> SettingsDraft {
        let key_opt = (!api_key_val.trim().is_empty()).then(|| api_key_val.trim().to_string());
        SettingsDraft {
            reset: false,
            provider,
            source,
            target,
            deepl_free,
            baidu_app_id: baidu_id_val.trim().to_string(),
            openai_base_url: base_url_val.trim().to_string(),
            openai_model: model_val.trim().to_string(),
            custom_glossary: glossary_val.clone(),
            baidu_key: (provider == Provider::Baidu).then(|| key_opt.clone()).flatten(),
            deepl_key: (provider == Provider::Deepl).then(|| key_opt.clone()).flatten(),
            openai_key: (provider == Provider::Openai).then(|| key_opt.clone()).flatten(),
        }
    };

    let build_for_save = build_draft.clone();
    let build_for_test = build_draft;
    let ctx_save = ctx.clone();
    let cb_save = on_notify.clone();
    let ctx_test = ctx.clone();
    let on_se_test = on_state_edit.clone();
    let ctx_reset = ctx.clone();
    let cb_reset = on_notify.clone();
    let on_se_deepl = on_state_edit.clone();
    let testing = inputs.testing_translation;

    let signup_url = match provider {
        Provider::Baidu => "https://fanyi-api.baidu.com/manage/developer",
        Provider::Deepl => "https://www.deepl.com/pro-api",
        Provider::Openai => "https://platform.deepseek.com/api_keys",
    };

    let active_saved = translation::get_translation_settings(&ctx.state).ok();
    let active_provider_name = active_saved.as_ref().map(|s| match s.provider {
        Provider::Baidu => "百度翻译",
        Provider::Deepl => "DeepL",
        Provider::Openai => "OpenAI 兼容接口",
    });
    let editing_differs = active_saved
        .as_ref()
        .is_some_and(|s| s.provider != provider);

    div()
        .flex()
        .flex_col()
        .gap_4()
        .when(editing_differs, |d| {
            d.child(
                Alert::info(
                    "tr-provider-diff",
                    format!(
                        "当前已生效服务商为「{}」；您正在编辑其他服务商草稿，需点击下方「测试并保存」或「保存配置」后才会切换生效。",
                        active_provider_name.unwrap_or("默认")
                    ),
                )
                .title("编辑中（未切换生效服务商）"),
            )
        })
        .child(section_card(
            p,
            IconName::Languages,
            "翻译服务商与凭证配置",
            Some(
                Button::new("tr-signup")
                    .small()
                    .label("申请 API Key")
                    .on_click(move |_, _, _| {
                        let _ = shell::open_external_url(signup_url);
                    })
                    .into_any_element(),
            ),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(provider_bar)
                .when(provider == Provider::Baidu, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(p.text_secondary).child("百度翻译 App ID"))
                            .child(Input::new(&inputs.baidu_app_id)),
                    )
                })
                .when(provider == Provider::Deepl, |d| {
                    d.child(clean_setting_row(
                        p,
                        "使用 DeepL Free 免费 API 端点",
                        "api-free.deepl.com（关闭则使用 Pro 端点）",
                        Switch::new("tr-deepl-free").checked(deepl_free).on_click(
                            move |val, w, cx| {
                                let v = *val;
                                on_se_deepl(Box::new(move |st, _, _| st.trans_deepl_free = v), w, cx);
                            },
                        ),
                        false,
                    ))
                })
                .when(provider == Provider::Openai, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_xs().text_color(p.text_secondary).child("一键填入常用服务商预设："))
                            .child(openai_presets_bar)
                            .child(div().text_xs().text_color(p.text_secondary).child("API Base URL"))
                            .child(Input::new(&inputs.openai_base_url))
                            .child(div().text_xs().text_color(p.text_secondary).child("模型名称（Model）"))
                            .child(Input::new(&inputs.openai_model)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_xs().text_color(p.text_secondary).child("API Key / 密钥（留空保留已保存密钥）"))
                        .child(Input::new(&inputs.api_key).mask_toggle().cleanable(true)),
                ),
        ))
        .child(section_card(
            p,
            IconName::SlidersHorizontal,
            "默认翻译语言对与自定义术语表",
            Some({
                let glossary_init = inputs.custom_glossary.read(cx).value().to_string();
                let on_se_gl = on_state_edit.clone();
                let pal_gl = *p;
                Button::new("tr-open-glossary")
                    .tooltip("打开双模式侧边抽屉（支持列表增删改查、批量粘贴与领域词包）")
                    .label("打开高级术语表编辑器")
                    .on_click(move |_, w, cx| {
                        let on_se = on_se_gl.clone();
                        open_glossary_sheet(glossary_init.clone(), pal_gl, w, cx, move |next_raw, w, cx| {
                            on_se(
                                Box::new(move |st, w, cx| {
                                    st.custom_glossary
                                        .update(cx, |s, cx| s.set_value(next_raw, w, cx));
                                }),
                                w,
                                cx,
                            );
                            toast_success("已同步自定义术语表（记得保存翻译配置）", w, cx);
                        });
                    })
                    .into_any_element()
            }),
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(setting_row(
                    p,
                    IconName::Languages,
                    "源语言",
                    "待翻译文本语言",
                    div()
                        .w(px(200.0))
                        .child(Select::new(&inputs.trans_source_select).small()),
                ))
                .child(setting_row(
                    p,
                    IconName::Languages,
                    "目标语言",
                    "输出译文语言",
                    div()
                        .w(px(200.0))
                        .child(Select::new(&inputs.trans_target_select).small()),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child("自定义专业术语表（多行编辑，每行：原文=译文）"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_secondary)
                                        .child(format!(
                                            "{} / 4000 字符",
                                            inputs.custom_glossary.read(cx).value().chars().count()
                                        )),
                                ),
                        )
                        .child(Textarea::new(&inputs.custom_glossary).h(px(112.0))),
                ),
        ))
        .child(section_card(
            p,
            IconName::Sparkles,
            "在线联通测试与保存",
            None,
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(Textarea::new(&inputs.test_text).h(px(90.0)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("tr-test")
                                .primary()
                                .loading(testing)
                                .label(if testing {
                                    "正在测试…"
                                } else {
                                    "测试翻译并自动保存"
                                })
                                .on_click(move |_, w, cx| {
                                    if testing {
                                        return;
                                    }
                                    on_se_test(
                                        Box::new(|st, _, _| st.testing_translation = true),
                                        w,
                                        cx,
                                    );
                                    let win_h = w.window_handle();
                                    let ctx_bg = ctx_test.clone();
                                    let draft_bg = build_for_test();
                                    let draft_save = build_for_test();
                                    let txt_bg = test_text_val.clone();
                                    let on_se_done = on_se_test.clone();
                                    cx.spawn(async move |cx: &mut AsyncApp| {
                                        let ctx_job = ctx_bg.clone();
                                        let res = ctx_bg
                                            .tokio_rt
                                            .spawn(async move {
                                                translation::test_translation_service(
                                                    &ctx_job.state,
                                                    draft_bg,
                                                    txt_bg,
                                                )
                                                .await
                                            })
                                            .await;
                                        let _ = cx.update_window(win_h, |_, w, cx| {
                                            match res {
                                                Ok(Ok(translated)) => {
                                                    let save_res = translation::update_translation_settings(
                                                        &ctx_bg.state,
                                                        &ctx_bg.events,
                                                        draft_save,
                                                    );
                                                    let (out, save_err) = match save_res {
                                                        Ok(_) => (format!("译文：{translated}"), None),
                                                        Err(se) => (
                                                            format!("测试已通过，但保存配置失败（{se}）。\n译文：{translated}"),
                                                            Some(se),
                                                        ),
                                                    };
                                                    on_se_done(
                                                        Box::new(move |st, _, _| {
                                                            st.testing_translation = false;
                                                            st.test_result = out;
                                                        }),
                                                        w,
                                                        cx,
                                                    );
                                                    if let Some(se) = save_err {
                                                        toast_error(
                                                            format!("翻译测试通过，但保存失败：{se}（可点击「仅保存配置」重试）"),
                                                            w,
                                                            cx,
                                                        );
                                                    } else {
                                                        toast_success("翻译服务测试通过并已自动保存", w, cx);
                                                    }
                                                }
                                                Ok(Err(e)) => {
                                                    let out = format!("测试失败：{e}");
                                                    on_se_done(
                                                        Box::new(move |st, _, _| {
                                                            st.testing_translation = false;
                                                            st.test_result = out;
                                                        }),
                                                        w,
                                                        cx,
                                                    );
                                                    toast_error(e, w, cx);
                                                }
                                                Err(e) => {
                                                    on_se_done(
                                                        Box::new(|st, _, _| st.testing_translation = false),
                                                        w,
                                                        cx,
                                                    );
                                                    toast_error(format!("翻译测试异常：{e}"), w, cx);
                                                }
                                            }
                                        });
                                    })
                                    .detach();
                                }),
                        )
                        .child(Button::new("tr-save").label("仅保存配置").on_click(
                            move |_, w, cx| {
                                match translation::update_translation_settings(
                                    &ctx_save.state,
                                    &ctx_save.events,
                                    build_for_save(),
                                ) {
                                    Ok(_) => cb_save(Some("翻译配置已保存".into()), false, w, cx),
                                    Err(e) => cb_save(Some(e), true, w, cx),
                                }
                            },
                        ))
                        .child(Button::new("tr-reset").danger().label("重置翻译设置").on_click(
                            move |_, w, cx| {
                                let ctx_r = ctx_reset.clone();
                                let cb_r = cb_reset.clone();
                                confirm_danger(
                                    "重置翻译服务设置？",
                                    "将清除已保存的翻译 API Key、服务商偏好与自定义术语表。",
                                    "确认重置",
                                    w,
                                    cx,
                                    move |w, cx| {
                                        match translation::update_translation_settings(
                                            &ctx_r.state,
                                            &ctx_r.events,
                                            SettingsDraft {
                                                reset: true,
                                                provider: Provider::Baidu,
                                                source: Language::Auto,
                                                target: Language::Zh,
                                                deepl_free: true,
                                                baidu_app_id: String::new(),
                                                openai_base_url: String::new(),
                                                openai_model: String::new(),
                                                custom_glossary: String::new(),
                                                baidu_key: None,
                                                deepl_key: None,
                                                openai_key: None,
                                            },
                                        ) {
                                            Ok(_) => cb_r(Some("已重置翻译服务设置".into()), false, w, cx),
                                            Err(e) => cb_r(Some(e), true, w, cx),
                                        }
                                    },
                                );
                            },
                        )),
                )
                .when(!inputs.test_result.is_empty(), |d| {
                    d.child(
                        div()
                            .p_3()
                            .rounded(px(8.0))
                            .bg(p.control_bg)
                            .border_1()
                            .border_color(p.primary)
                            .text_xs()
                            .text_color(p.text)
                            .child(inputs.test_result.clone()),
                    )
                }),
        ))
}
