use crate::components::detail_sheets::{
    detect_code_language, format_record_time, open_clipboard_detail_sheet,
};
use crate::components::shortcut_select::ShortcutSelect;
use crate::theme_tokens::{
    confirm_danger, keycap, lucide, pill_tag, responsive_grid_rows, setting_row, ResolvedPalette,
};
use crate::windows::history_preview::decode_render_image;
use dock_mapper_core::{
    modules::clipboard::config::ClipboardConfig, AppContext as CoreContext,
};
use dock_mapper_native_win::native_pin;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonGroup, ButtonVariants},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    input::{Input, InputState, NumberInput},
    menu::{DropdownMenu, PopupMenuItem},
    switch::Switch,
    tab::{Tab, TabBar},
    Sizable, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::sync::Arc;

pub struct ClipboardControls {
    pub search_input: Entity<InputState>,
    pub shortcut: Entity<ShortcutSelect>,
    pub max_items: Entity<InputState>,
    pub max_age_days: Entity<InputState>,
    pub visible_limit: u32,
}

impl ClipboardControls {
    pub fn new(cfg: &ClipboardConfig, window: &mut Window, cx: &mut App) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("全文检索剪贴板历史（FTS5）…")
        });
        let shortcut = cx.new(|cx| ShortcutSelect::new(&cfg.shortcut, window, cx));
        let max_items = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(cfg.max_items.to_string())
                .min(50.0)
                .max(5000.0)
                .step(50.0)
        });
        let max_age_days = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(cfg.max_age_days.to_string())
                .min(1.0)
                .max(365.0)
                .step(1.0)
        });
        Self {
            search_input,
            shortcut,
            max_items,
            max_age_days,
            visible_limit: 120,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipFilter {
    All,
    Text,
    Image,
    Code,
    Ocr,
    Favorite,
}

impl ClipFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Text => "text",
            Self::Image => "image",
            Self::Code => "code",
            Self::Ocr => "ocr",
            Self::Favorite => "favorite",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Text => "文本",
            Self::Image => "图片",
            Self::Code => "代码片段",
            Self::Ocr => "OCR 结果",
            Self::Favorite => "收藏",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::All => IconName::Layers,
            Self::Text => IconName::FileText,
            Self::Image => IconName::FileImage,
            Self::Code => IconName::Code,
            Self::Ocr => IconName::ScanText,
            Self::Favorite => IconName::Star,
        }
    }
}

pub fn render_clipboard_page(
    ctx: &Arc<CoreContext>,
    p: &ResolvedPalette,
    workspace_width: f32,
    controls: &ClipboardControls,
    filter: ClipFilter,
    compact_list: bool,
    expanded_ids: &HashSet<String>,
    thumb_cache: &mut crate::state::ThumbCache,
    cx: &App,
    on_filter: impl Fn(ClipFilter, &mut App) + Clone + 'static,
    on_toggle_view: impl Fn(bool, &mut App) + Clone + 'static,
    on_toggle_expand: impl Fn(String, &mut App) + Clone + 'static,
    on_load_more: impl Fn(&mut App) + Clone + 'static,
    on_notify: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let query_str = controls.search_input.read(cx).value().to_string();
    let query_opt = (!query_str.trim().is_empty()).then_some(query_str.trim());
    let limit = controls.visible_limit.max(120);
    let items_res = ctx
        .clipboard
        .list_items(&ctx.db, filter.as_str(), query_opt, limit);
    let items_err = items_res.as_ref().err().cloned();
    let items = items_res.unwrap_or_default();
    let has_more = items.len() as u32 >= limit;
    let clip_cfg = ctx.clipboard.get_config().unwrap_or_default();

    // B04 + L3-02: Byte-budgeted LRU thumbnail cache with per-key failure isolation
    for item in items.iter().filter(|i| i.kind == "image") {
        let key = format!("clip:{}", item.id);
        if !thumb_cache.contains_key(&key) {
            match ctx
                .clipboard
                .read_image_bytes(&ctx.db, &item.id, true)
                .and_then(|bytes| decode_render_image(&bytes))
            {
                Ok((img_data, w, h)) => {
                    thumb_cache.insert_ready(key, img_data, (w as usize) * (h as usize) * 4);
                }
                Err(err) => {
                    thumb_cache.insert_failed(key, err);
                }
            }
        }
    }

    let filter_idx = match filter {
        ClipFilter::All => 0,
        ClipFilter::Text => 1,
        ClipFilter::Image => 2,
        ClipFilter::Code => 3,
        ClipFilter::Ocr => 4,
        ClipFilter::Favorite => 5,
    };
    let on_f = on_filter.clone();
    let filter_bar = TabBar::new("clip-filter-bar")
        .segmented()
        .small()
        .selected_index(filter_idx)
        .on_click(move |ix, _, cx| {
            let next = match *ix {
                1 => ClipFilter::Text,
                2 => ClipFilter::Image,
                3 => ClipFilter::Code,
                4 => ClipFilter::Ocr,
                5 => ClipFilter::Favorite,
                _ => ClipFilter::All,
            };
            on_f(next, cx);
        })
        .child(Tab::new().icon(ClipFilter::All.icon()).label(ClipFilter::All.label()))
        .child(Tab::new().icon(ClipFilter::Text.icon()).label(ClipFilter::Text.label()))
        .child(Tab::new().icon(ClipFilter::Image.icon()).label(ClipFilter::Image.label()))
        .child(Tab::new().icon(ClipFilter::Code.icon()).label(ClipFilter::Code.label()))
        .child(Tab::new().icon(ClipFilter::Ocr.icon()).label(ClipFilter::Ocr.label()))
        .child(Tab::new().icon(ClipFilter::Favorite.icon()).label(ClipFilter::Favorite.label()));

    let clip_cols = if compact_list {
        1
    } else if workspace_width >= 1020.0 {
        3
    } else if workspace_width >= 640.0 {
        2
    } else {
        1
    };

    let list_box: Div = if let Some(err) = items_err {
        let cb_retry = on_notify.clone();
        div().child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Alert::error("clip-load-alert", format!("读取剪贴板数据库失败：{err}"))
                        .title("剪贴板加载异常"),
                )
                .child(
                    div().flex().child(
                        Button::new("clip-retry-load")
                            .small()
                            .label("重试加载")
                            .on_click(move |_, w, cx| cb_retry(None, false, w, cx)),
                    ),
                ),
        )
    } else if items.is_empty() {
        let is_filtered = filter != ClipFilter::All || query_opt.is_some();
        div().child(
            div()
                .w_full()
                .py_6()
                .rounded(px(10.0))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(
                    Empty::new().header(
                        EmptyHeader::new()
                            .media(EmptyMedia::new().child(lucide(
                                if is_filtered {
                                    IconName::Search
                                } else {
                                    IconName::ClipboardList
                                },
                                28.0,
                                p.text_secondary,
                            )))
                            .title(EmptyTitle::new().child(if is_filtered {
                                "没有匹配的剪贴板记录"
                            } else {
                                "剪贴板历史为空"
                            }))
                            .description(EmptyDescription::new().child(if is_filtered {
                                "当前搜索词或类型筛选未命中任何记录，可清空搜索词或切回「全部」。"
                            } else {
                                "复制文字、代码或图片后将自动建立本地 SQLite + FTS5 索引。"
                            })),
                    ),
                ),
        )
    } else {
        let mut cards: Vec<AnyElement> = Vec::with_capacity(items.len());
        for (idx, item) in items.iter().enumerate() {
            let id_copy = item.id.clone();
            let id_fav = item.id.clone();
            let id_del = item.id.clone();
            let id_exp = item.id.clone();
            let id_pin = item.id.clone();
            let ctx_copy = ctx.clone();
            let ctx_fav = ctx.clone();
            let ctx_del = ctx.clone();
            let ctx_pin = ctx.clone();
            let cb_copy = on_notify.clone();
            let cb_fav = on_notify.clone();
            let cb_del = on_notify.clone();
            let cb_pin = on_notify.clone();
            let on_exp = on_toggle_expand.clone();
            let is_fav = item.favorite;
            let is_image = item.kind == "image";
            let is_code = item.kind == "code";
            let is_expanded = expanded_ids.contains(&item.id);
            let thumb = is_image
                .then(|| thumb_cache.get_ready(&format!("clip:{}", item.id)))
                .flatten();

            let full_text = if !item.content.is_empty() {
                item.content.as_str()
            } else {
                item.preview.as_str()
            };
            let detected_lang = if is_code {
                item.language
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| detect_code_language(full_text))
            } else {
                ""
            };
            let long_text = !is_image && full_text.chars().count() > 140;
            let display_text = if is_image {
                format!(
                    "图像 {}×{}",
                    item.width.unwrap_or(0),
                    item.height.unwrap_or(0)
                )
            } else if is_expanded || !long_text {
                full_text.to_string()
            } else {
                format!("{}…", full_text.chars().take(140).collect::<String>())
            };

            let (tag_label, tag_icon, tag_fg) = match item.kind.as_str() {
                "image" => ("图片", IconName::FileImage, p.chart_secondary),
                "code" => (detected_lang, IconName::Code, p.primary),
                "ocr" => ("OCR", IconName::ScanText, p.success),
                _ => ("文本", IconName::FileText, p.text_secondary),
            };
            let mut tag_bg = tag_fg;
            tag_bg.a = 0.14;

            let item_for_sheet = item.clone();
            let ctx_sheet = ctx.clone();
            let cb_sheet = on_notify.clone();
            let pal_sheet = *p;
            let item_for_body = item.clone();
            let ctx_body = ctx.clone();
            let cb_body = on_notify.clone();

            let card = div()
                .w_full()
                .h_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .bg(p.surface)
                .border_1()
                .border_color(if is_fav { p.warning } else { p.border })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(pill_tag(tag_label, Some(tag_icon), tag_fg, tag_bg))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.text_secondary)
                                        .child(format_record_time(item.updated_at)),
                                )
                                .when_some(item.source_app.clone(), |d, app| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(p.text_secondary)
                                            .child(app),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(("clip-copy", idx))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Copy)
                                        .tooltip("复制到系统剪贴板")
                                        .on_click(move |_, w, cx| {
                                            match ctx_copy
                                                .clipboard
                                                .copy_item_blocking(&ctx_copy.db, &id_copy)
                                            {
                                                Ok(_) => cb_copy(Some("已写回系统剪贴板".into()), false, w, cx),
                                                Err(e) => cb_copy(Some(e), true, w, cx),
                                            }
                                        }),
                                )
                                .child(
                                    Button::new(("clip-fav", idx))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Star)
                                        .tooltip(if is_fav { "取消收藏" } else { "收藏此记录" })
                                        .on_click(move |_, w, cx| {
                                            match ctx_fav
                                                .clipboard
                                                .toggle_favorite(&ctx_fav.db, &ctx_fav.events, &id_fav)
                                            {
                                                Ok(_) => cb_fav(None, false, w, cx),
                                                Err(e) => cb_fav(Some(e), true, w, cx),
                                            }
                                        }),
                                )
                                .child(
                                    Button::new(("clip-more", idx))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Ellipsis)
                                        .tooltip("更多操作（查看详情、贴图、删除）")
                                        .dropdown_menu(move |menu, _, _| {
                                            let ctx_s = ctx_sheet.clone();
                                            let it_s = item_for_sheet.clone();
                                            let cb_s = cb_sheet.clone();
                                            let ctx_d = ctx_del.clone();
                                            let id_d = id_del.clone();
                                            let cb_d = cb_del.clone();
                                            let mut m = menu.item(
                                                PopupMenuItem::new("查看详情")
                                                    .icon(IconName::Maximize2)
                                                    .on_click(move |_, w, cx| {
                                                        open_clipboard_detail_sheet(
                                                            ctx_s.clone(),
                                                            it_s.clone(),
                                                            pal_sheet,
                                                            w,
                                                            cx,
                                                            cb_s.clone(),
                                                        );
                                                    }),
                                            );
                                            if is_image {
                                                let ctx_p = ctx_pin.clone();
                                                let id_p = id_pin.clone();
                                                let cb_p = cb_pin.clone();
                                                m = m.item(
                                                    PopupMenuItem::new("置顶贴图到桌面")
                                                        .icon(IconName::Pin)
                                                        .on_click(move |_, w, cx| {
                                                            match ctx_p
                                                                .clipboard
                                                                .read_image_bytes(&ctx_p.db, &id_p, false)
                                                                .and_then(|bytes| native_pin::pin_png_bytes(&bytes, None, None))
                                                            {
                                                                Ok(_) => cb_p(Some("已置顶贴图到桌面".into()), false, w, cx),
                                                                Err(e) => cb_p(Some(e), true, w, cx),
                                                            }
                                                        }),
                                                );
                                            }
                                            m.separator().item(
                                                PopupMenuItem::new("删除此记录")
                                                    .icon(IconName::Trash)
                                                    .on_click(move |_, w, cx| {
                                                        match ctx_d
                                                            .clipboard
                                                            .delete_item(&ctx_d.db, &ctx_d.events, &id_d)
                                                        {
                                                            Ok(_) => cb_d(Some("已删除剪贴板条目".into()), false, w, cx),
                                                            Err(e) => cb_d(Some(e), true, w, cx),
                                                        }
                                                    }),
                                            )
                                        }),
                                ),
                        ),
                )
                .when_some(thumb, |d, img_data| {
                    let ctx_i = ctx_body.clone();
                    let it_i = item_for_body.clone();
                    let cb_i = cb_body.clone();
                    d.child(
                        div()
                            .id(("clip-thumb-open", idx))
                            .h(px(if compact_list { 68.0 } else { 132.0 }))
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
                            .on_click(move |_, w, cx| {
                                open_clipboard_detail_sheet(
                                    ctx_i.clone(),
                                    it_i.clone(),
                                    pal_sheet,
                                    w,
                                    cx,
                                    cb_i.clone(),
                                );
                            })
                            .child(img(img_data).max_h(px(128.0)).max_w_full()),
                    )
                })
                .child(
                    div()
                        .id(("clip-body-open", idx))
                        .cursor_pointer()
                        .when(is_code, |d| {
                            d.p_2()
                                .rounded(px(6.0))
                                .bg(p.control_bg)
                                .border_1()
                                .border_color(p.border)
                                .font_family("Consolas")
                        })
                        .text_size(px(13.0))
                        .text_color(if is_image { p.text_secondary } else { p.text })
                        .on_click(move |_, w, cx| {
                            open_clipboard_detail_sheet(
                                ctx_body.clone(),
                                item_for_body.clone(),
                                pal_sheet,
                                w,
                                cx,
                                cb_body.clone(),
                            );
                        })
                        .child(display_text),
                )
                .when(long_text, |d| {
                    d.child(
                        div().flex().child(
                            Button::new(("clip-exp", idx))
                                .label(if is_expanded { "收起全文" } else { "展开全文" })
                                .on_click(move |_, _, cx| on_exp(id_exp.clone(), cx)),
                        ),
                    )
                });
            cards.push(card.into_any_element());
        }
        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(responsive_grid_rows(cards, clip_cols, if compact_list { 8.0 } else { 12.0 }));
        if has_more {
            let on_more = on_load_more.clone();
            col = col.child(
                div()
                    .flex()
                    .justify_center()
                    .pt_2()
                    .child(
                        Button::new("clip-load-more")
                            .label(format!("加载更多（当前已加载 {limit} 条）"))
                            .on_click(move |_, _, cx| on_more(cx)),
                    ),
            );
        }
        col
    };

    // Policy & Quick-Paste settings moved into a clean right-side Sheet drawer (matches v1 ClipboardHistory)
    let ctx_clear = ctx.clone();
    let cb_clear = on_notify.clone();
    let on_v1 = on_toggle_view.clone();
    let on_v2 = on_toggle_view.clone();

    let ctx_set = ctx.clone();
    let cb_set = on_notify.clone();
    let sc_ent = controls.shortcut.clone();
    let max_items_ent = controls.max_items.clone();
    let max_days_ent = controls.max_age_days.clone();
    let pal_set = *p;

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            // Primary Search + Filter + View Mode + Settings Drawer Toolbar
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded(px(10.0))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(lucide(IconName::Search, 16.0, p.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .child(Input::new(&controls.search_input).cleanable(true)),
                        )
                        .child(keycap(clip_cfg.shortcut.clone(), p))
                        .child(
                            ButtonGroup::new("clip-view-group")
                                .small()
                                .child({
                                    let mut b = Button::new("clip-view-grid")
                                        .icon(IconName::LayoutGrid)
                                        .tooltip("卡片网格视图");
                                    if !compact_list {
                                        b = b.primary();
                                    }
                                    b.on_click(move |_, _, cx| on_v1(false, cx))
                                })
                                .child({
                                    let mut b = Button::new("clip-view-list")
                                        .icon(IconName::List)
                                        .tooltip("紧凑列表视图");
                                    if compact_list {
                                        b = b.primary();
                                    }
                                    b.on_click(move |_, _, cx| on_v2(true, cx))
                                }),
                        )
                        .child(
                            Button::new("clip-open-settings")
                                .tooltip("打开剪贴板监听策略、快捷键与保留上限设置")
                                .label("设置")
                                .on_click(move |_, w, cx| {
                                    let ctx_sh = ctx_set.clone();
                                    let cb_sh = cb_set.clone();
                                    let sc_sh = sc_ent.clone();
                                    let mi_sh = max_items_ent.clone();
                                    let md_sh = max_days_ent.clone();
                                    w.open_sheet(cx, move |sheet, _, _| {
                                        let cur_cfg = ctx_sh.clipboard.get_config().unwrap_or_default();
                                        let ctx_en = ctx_sh.clone();
                                        let cb_en = cb_sh.clone();
                                        let cfg_en = cur_cfg.clone();
                                        let ctx_img = ctx_sh.clone();
                                        let cb_img = cb_sh.clone();
                                        let cfg_img = cur_cfg.clone();

                                        let retention = div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_3()
                                            .child(
                                                div().w(px(140.0)).child(
                                                    NumberInput::new(&mi_sh)
                                                        .small()
                                                        .suffix(div().text_xs().text_color(pal_set.text_secondary).child("条")),
                                                ),
                                            )
                                            .child(
                                                div().w(px(130.0)).child(
                                                    NumberInput::new(&md_sh)
                                                        .small()
                                                        .suffix(div().text_xs().text_color(pal_set.text_secondary).child("天")),
                                                ),
                                            );

                                        sheet
                                            .size(px(500.0))
                                            .title(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(lucide(IconName::SlidersHorizontal, 17.0, pal_set.primary))
                                                    .child(
                                                        div()
                                                            .text_base()
                                                            .font_weight(FontWeight::BOLD)
                                                            .child("剪贴板策略与快捷键"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_3()
                                                    .child(setting_row(
                                                        &pal_set,
                                                        IconName::Power,
                                                        "自动监听系统剪贴板",
                                                        "静默写入 SQLite + FTS5 全文索引并自动去重",
                                                        Switch::new("clip-sheet-en")
                                                            .checked(cur_cfg.enabled)
                                                            .on_click(move |v, w, cx| {
                                                                let mut next = cfg_en.clone();
                                                                next.enabled = *v;
                                                                match ctx_en.clipboard.update_config(
                                                                    &ctx_en.db,
                                                                    &ctx_en.events,
                                                                    next,
                                                                ) {
                                                                    Ok(_) => cb_en(None, false, w, cx),
                                                                    Err(e) => cb_en(Some(e), true, w, cx),
                                                                }
                                                            }),
                                                    ))
                                                    .child(setting_row(
                                                        &pal_set,
                                                        IconName::FileImage,
                                                        "记录剪贴板图像",
                                                        "自动生成缩略图并支持在列表直接置顶贴图",
                                                        Switch::new("clip-sheet-img")
                                                            .checked(cur_cfg.record_images)
                                                            .on_click(move |v, w, cx| {
                                                                let mut next = cfg_img.clone();
                                                                next.record_images = *v;
                                                                match ctx_img.clipboard.update_config(
                                                                    &ctx_img.db,
                                                                    &ctx_img.events,
                                                                    next,
                                                                ) {
                                                                    Ok(_) => cb_img(None, false, w, cx),
                                                                    Err(e) => cb_img(Some(e), true, w, cx),
                                                                }
                                                            }),
                                                    ))
                                                    .child(setting_row(
                                                        &pal_set,
                                                        IconName::Keyboard,
                                                        "快速粘贴弹窗快捷键",
                                                        "全局任意应用中唤起浮动粘贴面板",
                                                        sc_sh.clone(),
                                                    ))
                                                    .child(setting_row(
                                                        &pal_set,
                                                        IconName::Layers,
                                                        "最大保留条数 / 天数",
                                                        "超出自动淘汰最早的非收藏记录（50–5000 条 / 1–365 天）",
                                                        retention,
                                                    )),
                                            )
                                    });
                                }),
                        )
                        .child(
                            Button::new("clip-manage-menu")
                                .small()
                                .ghost()
                                .icon(IconName::Ellipsis)
                                .tooltip("批量管理")
                                .dropdown_menu(move |menu, _, _| {
                                    let ctx_c = ctx_clear.clone();
                                    let cb_c = cb_clear.clone();
                                    menu.item(
                                        PopupMenuItem::new("清空所有非收藏记录…")
                                            .icon(IconName::Trash)
                                            .on_click(move |_, w, cx| {
                                                let ctx_d = ctx_c.clone();
                                                let cb_d = cb_c.clone();
                                                confirm_danger(
                                                    "清空非收藏剪贴板记录？",
                                                    "所有未标记收藏的文本、代码与图片历史将被永久删除，已收藏条目会保留。",
                                                    "确认清空",
                                                    w,
                                                    cx,
                                                    move |w, cx| match ctx_d
                                                        .clipboard
                                                        .clear_unfavorited(&ctx_d.db, &ctx_d.events)
                                                    {
                                                        Ok(n) => cb_d(
                                                            Some(format!("已清理 {n} 条非收藏剪贴板记录")),
                                                            false,
                                                            w,
                                                            cx,
                                                        ),
                                                        Err(e) => cb_d(Some(e), true, w, cx),
                                                    },
                                                );
                                            }),
                                    )
                                }),
                        ),
                )
                .child(filter_bar),
        )
        .child(list_box)
}
