//! Native right-side `Sheet` detail drawers for:
//! - Clipboard items (with real read-only syntax-highlighted `Editor` for code,
//!   selectable `Textarea` for text/OCR, and full-res image preview)
//! - Screenshot OCR result + in-drawer async translation
//! - Screenshot QR decode payloads with one-click copy & open URL
//! Also provides lightweight code language detection and local date-group labeling.

use crate::theme_tokens::{
    ResolvedPalette, lucide, pill_tag, toast_error, toast_info, toast_success,
};
use crate::windows::history_preview::decode_render_image;
use dock_mapper_core::{
    AppContext as CoreContext,
    modules::clipboard::store::ClipboardItem,
    translation::{self},
};
use dock_mapper_native_win::native_pin;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Editor, EditorState, InputEvent, Textarea, TextareaState},
    scroll::ScrollableElement,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Heuristic code language detection for syntax highlighting in Clipboard cards & drawers.
pub fn detect_code_language(code: &str) -> &'static str {
    let t = code.trim();
    if (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')) {
        if t.contains("\":") {
            return "json";
        }
    }
    if t.contains("fn ") && (t.contains("->") || t.contains("let mut ") || t.contains("impl ")) {
        return "rust";
    }
    if t.contains("def ") && t.contains(':') || t.contains("import ") && t.contains("from ") {
        return "python";
    }
    if t.contains("interface ") || t.contains(": string") || t.contains("export const ") {
        return "typescript";
    }
    if t.contains("function ") || t.contains("const ") && t.contains("=>") {
        return "javascript";
    }
    if t.to_ascii_uppercase().contains("SELECT ") && t.to_ascii_uppercase().contains(" FROM ") {
        return "sql";
    }
    if t.starts_with("<!DOCTYPE") || t.starts_with("<html") || t.contains("</div>") {
        return "html";
    }
    if t.contains("#!/bin/") || t.contains("cargo ") || t.contains("git ") {
        return "bash";
    }
    if t.contains("[dependencies]") || t.contains("[package]") {
        return "toml";
    }
    "text"
}

/// Convert Unix epoch milliseconds into local calendar `(year, month, day)`.
pub fn local_ymd_from_ms(timestamp_ms: i64) -> (i64, u32, u32) {
    let offset_secs = local_utc_offset_secs();
    let item_secs = if timestamp_ms > 10_000_000_000 {
        timestamp_ms / 1000
    } else {
        timestamp_ms
    };
    let item_day = (item_secs + offset_secs).div_euclid(86_400);
    civil_from_days(item_day)
}

/// Parse strict `YYYY-MM-DD` calendar date string into `(year, month, day)`.
pub fn parse_ymd(input: &str) -> Option<(i64, u32, u32)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(1970..=2100).contains(&y)
        || !(1..=12).contains(&m)
        || !(1..=31).contains(&d)
    {
        return None;
    }
    Some((y, m, d))
}

/// Evaluate inclusive local calendar date range filter (supports open-ended start or end).
/// Returns `Err` when either date format is invalid or `start > end`.
pub fn matches_local_date_bounds(
    timestamp_ms: i64,
    start_str: &str,
    end_str: &str,
) -> Result<bool, String> {
    let start_trim = start_str.trim();
    let end_trim = end_str.trim();
    let start = if start_trim.is_empty() {
        None
    } else {
        Some(parse_ymd(start_trim).ok_or_else(|| "起始日期格式应为 YYYY-MM-DD".to_string())?)
    };
    let end = if end_trim.is_empty() {
        None
    } else {
        Some(parse_ymd(end_trim).ok_or_else(|| "结束日期格式应为 YYYY-MM-DD".to_string())?)
    };
    if let (Some(s), Some(e)) = (start, end) {
        if s > e {
            return Err("起始日期不能晚于结束日期".to_string());
        }
    }
    let cur = local_ymd_from_ms(timestamp_ms);
    if let Some(s) = start {
        if cur < s {
            return Ok(false);
        }
    }
    if let Some(e) = end {
        if cur > e {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Convert Unix epoch milliseconds into a Chinese date group header:
/// "今天", "昨天", or "YYYY年M月D日".
pub fn format_date_group(timestamp_ms: i64) -> String {
    // Use local timezone offset on Windows (fallback UTC+8 for CN users if query unavailable)
    let offset_secs: i64 = local_utc_offset_secs();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let now_day = (now_secs + offset_secs).div_euclid(86_400);
    let item_secs = if timestamp_ms > 10_000_000_000 {
        timestamp_ms / 1000
    } else {
        timestamp_ms
    };
    let item_day = (item_secs + offset_secs).div_euclid(86_400);

    if item_day == now_day {
        "今天".to_string()
    } else if item_day + 1 == now_day {
        "昨天".to_string()
    } else {
        let (y, m, d) = civil_from_days(item_day);
        format!("{y}年{m}月{d}日")
    }
}

/// Format Unix epoch (ms or secs) into compact local time for record cards ("HH:MM" today, "MM-DD HH:MM" earlier).
pub fn format_record_time(timestamp: i64) -> String {
    let offset_secs = local_utc_offset_secs();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let now_day = (now_secs + offset_secs).div_euclid(86_400);
    let item_secs = if timestamp > 10_000_000_000 {
        timestamp / 1000
    } else {
        timestamp
    };
    let local_secs = item_secs + offset_secs;
    let item_day = local_secs.div_euclid(86_400);
    let secs_in_day = local_secs.rem_euclid(86_400);
    let hh = secs_in_day / 3600;
    let mm = (secs_in_day % 3600) / 60;
    if item_day == now_day {
        format!("{hh:02}:{mm:02}")
    } else {
        let (_, m, d) = civil_from_days(item_day);
        format!("{m:02}-{d:02} {hh:02}:{mm:02}")
    }
}

/// Howard Hinnant's civil calendar algorithm (days since 1970-01-01 → (year, month, day)).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn local_utc_offset_secs() -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tzi = TIME_ZONE_INFORMATION::default();
        // SAFETY: `tzi` is valid stack memory; Win32 returns bias in minutes (UTC = local + Bias).
        let mode = unsafe { GetTimeZoneInformation(&mut tzi) };
        let bias_mins = match mode {
            2 => tzi.Bias + tzi.DaylightBias,
            1 => tzi.Bias + tzi.StandardBias,
            _ => tzi.Bias,
        };
        -i64::from(bias_mins) * 60
    }
    #[cfg(not(windows))]
    {
        8 * 3600
    }
}

/// Open a right-side `Sheet` showing full details of a Clipboard item:
/// - Code: read-only syntax-highlighted `Editor` with line numbers
/// - Text / OCR: full selectable multi-line `Textarea`
/// - Image: crisp full-resolution preview + Pin / Copy buttons
pub fn open_clipboard_detail_sheet(
    ctx: Arc<CoreContext>,
    item: ClipboardItem,
    p: ResolvedPalette,
    window: &mut Window,
    cx: &mut App,
    on_mutated: impl Fn(Option<String>, bool, &mut Window, &mut App) + Clone + 'static,
) {
    let is_image = item.kind == "image";
    let is_code = item.kind == "code";
    let full_text = if !item.content.is_empty() {
        item.content.clone()
    } else {
        item.preview.clone()
    };
    let lang = if is_code {
        item.language
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| detect_code_language(&full_text))
            .to_string()
    } else {
        "text".to_string()
    };

    let code_editor = is_code.then(|| {
        let txt = full_text.clone();
        let lang_c = lang.clone();
        cx.new(|cx| {
            EditorState::new(window, cx)
                .language(&lang_c)
                .default_value(txt)
                .soft_wrap(true)
        })
    });
    let text_area = (!is_image && !is_code).then(|| {
        let txt = full_text.clone();
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(txt)
                .rows(16)
                .soft_wrap(true)
        })
    });
    let full_image: Option<Arc<RenderImage>> = if is_image {
        ctx.clipboard
            .read_image_bytes(&ctx.db, &item.id, false)
            .ok()
            .and_then(|bytes| decode_render_image(&bytes).ok().map(|(img, _, _)| img))
    } else {
        None
    };

    let kind_label = match item.kind.as_str() {
        "image" => "图片剪贴板",
        "code" => "代码片段",
        "ocr" => "OCR 识别文本",
        _ => "纯文本",
    };
    let char_count = full_text.chars().count();
    let line_count = full_text.lines().count().max(1);
    let item_id = item.id.clone();
    let is_fav = item.favorite;
    let source_app = item.source_app.clone();
    let byte_size = item.byte_size;
    let dims = match (item.width, item.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some(format!("{w}×{h}")),
        _ => None,
    };

    window.open_sheet(cx, move |sheet, _, _| {
        let ctx_copy = ctx.clone();
        let id_copy = item_id.clone();
        let ctx_pin = ctx.clone();
        let id_pin = item_id.clone();
        let ctx_fav = ctx.clone();
        let id_fav = item_id.clone();
        let cb_fav = on_mutated.clone();
        let ctx_del = ctx.clone();
        let id_del = item_id.clone();
        let cb_del = on_mutated.clone();

        let meta_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(pill_tag(kind_label, None, p.primary, p.primary_soft))
            .when(is_code, |d| {
                d.child(pill_tag(
                    lang.to_uppercase(),
                    Some(IconName::Code),
                    p.text,
                    p.control_bg,
                ))
            })
            .when_some(dims.clone(), |d, dim| {
                d.child(pill_tag(dim, None, p.text_secondary, p.control_bg))
            })
            .when(!is_image, |d| {
                d.child(pill_tag(
                    format!("{char_count} 字符 · {line_count} 行"),
                    None,
                    p.text_secondary,
                    p.control_bg,
                ))
            })
            .child(pill_tag(
                format!("{:.1} KB", byte_size as f64 / 1024.0),
                None,
                p.text_secondary,
                p.control_bg,
            ))
            .when_some(source_app.clone(), |d, app| {
                d.child(pill_tag(app, None, p.text_secondary, p.control_bg))
            });

        let content_el: AnyElement = if let Some(ref editor) = code_editor {
            div()
                .flex_1()
                .min_h(px(340.0))
                .child(Editor::new(editor).readonly(true).h(px(420.0)))
                .into_any_element()
        } else if let Some(ref ta) = text_area {
            div()
                .flex_1()
                .min_h(px(340.0))
                .child(Textarea::new(ta).readonly(true).h(px(420.0)))
                .into_any_element()
        } else if let Some(ref img_data) = full_image {
            div()
                .w_full()
                .max_h(px(440.0))
                .p_3()
                .rounded(px(10.0))
                .bg(p.control_bg)
                .border_1()
                .border_color(p.border)
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    img(img_data.clone())
                        .max_w_full()
                        .max_h(px(410.0))
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        } else {
            div()
                .p_6()
                .rounded(px(8.0))
                .bg(p.control_bg)
                .text_xs()
                .text_color(p.text_secondary)
                .child("无法加载原图内容。")
                .into_any_element()
        };

        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .child(
                Button::new("clip-sheet-del")
                    .small()
                    .icon(IconName::Trash)
                    .label("删除")
                    .on_click(move |_, w, cx| {
                        match ctx_del
                            .clipboard
                            .delete_item(&ctx_del.db, &ctx_del.events, &id_del)
                        {
                            Ok(_) => {
                                w.close_sheet(cx);
                                cb_del(Some("已删除剪贴板记录".into()), false, w, cx);
                            }
                            Err(e) => toast_error(e, w, cx),
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("clip-sheet-fav")
                            .small()
                            .icon(IconName::Star)
                            .label(if is_fav { "取消收藏" } else { "收藏" })
                            .on_click(move |_, w, cx| {
                                match ctx_fav.clipboard.toggle_favorite(
                                    &ctx_fav.db,
                                    &ctx_fav.events,
                                    &id_fav,
                                ) {
                                    Ok(now) => {
                                        let msg = if now {
                                            "已加入收藏"
                                        } else {
                                            "已取消收藏"
                                        };
                                        cb_fav(Some(msg.into()), false, w, cx);
                                    }
                                    Err(e) => toast_error(e, w, cx),
                                }
                            }),
                    )
                    .when(is_image, |d| {
                        d.child(
                            Button::new("clip-sheet-pin")
                                .small()
                                .icon(IconName::Pin)
                                .label("置顶贴图")
                                .on_click(move |_, w, cx| {
                                    match ctx_pin
                                        .clipboard
                                        .read_image_bytes(&ctx_pin.db, &id_pin, false)
                                        .and_then(|bytes| {
                                            native_pin::pin_png_bytes(&bytes, None, None)
                                        }) {
                                        Ok(_) => toast_info("已置顶为桌面原生贴图", w, cx),
                                        Err(e) => toast_error(e, w, cx),
                                    }
                                }),
                        )
                    })
                    .child(
                        Button::new("clip-sheet-copy")
                            .small()
                            .primary()
                            .icon(IconName::Copy)
                            .label("复制")
                            .on_click(move |_, w, cx| {
                                match ctx_copy
                                    .clipboard
                                    .copy_item_blocking(&ctx_copy.db, &id_copy)
                                {
                                    Ok(_) => toast_success("已复制到系统剪贴板", w, cx),
                                    Err(e) => toast_error(e, w, cx),
                                }
                            }),
                    ),
            );

        sheet
            .size(px(540.0))
            .title(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(lucide(IconName::ClipboardList, 18.0, p.primary))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("剪贴板条目详情"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .h_full()
                    .child(meta_row)
                    .child(content_el),
            )
            .footer(footer)
    });
}

struct OcrResultSheetView {
    ctx: Arc<CoreContext>,
    p: ResolvedPalette,
    ocr_textarea: Entity<TextareaState>,
    original: String,
    translated: Option<String>,
    translating: bool,
    translation_owner: Option<dock_mapper_core::ocr_tasks::TaskOwner>,
    status: String,
    history_id: Option<String>,
    _text_subscription: Subscription,
}
impl OcrResultSheetView {
    fn new(
        ctx: Arc<CoreContext>,
        text: String,
        p: ResolvedPalette,
        status: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ocr_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(text.clone())
                .rows(12)
                .soft_wrap(true)
        });
        let subscription = cx.subscribe(&ocr_textarea, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if this.translating {
                    this.status = "文字已修改，已取消旧翻译；已发送文字无法撤回".into();
                }
                this.translation_owner = None;
                this.translating = false;
                this.translated = None;
                cx.notify();
            }
        });
        Self {
            ctx,
            p,
            ocr_textarea,
            original: text,
            translated: None,
            translating: false,
            translation_owner: None,
            status,
            history_id: None,
            _text_subscription: subscription,
        }
    }
    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        self.status = self
            .ctx
            .clipboard
            .deliver_ocr_text(&self.ctx.db, &self.ctx.events, &text)
            .message();
        cx.notify();
    }
    fn run_translate(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.translating {
            self.translation_owner = None;
            self.translating = false;
            self.status = "已取消翻译；已发送的文字无法撤回，原文保留".into();
            cx.notify();
            return;
        }
        let text = self.ocr_textarea.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.status = "没有可翻译的识别文本".into();
            cx.notify();
            return;
        }
        let snapshot = match translation::TranslationSnapshot::capture(&self.ctx.state) {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        self.status = snapshot.disclosure();
        self.translated = None;
        self.translating = true;
        let owner = dock_mapper_core::ocr_tasks::TaskRegistry::default().request(
            dock_mapper_core::ocr_tasks::OcrSource::Translation(
                dock_mapper_core::ocr_tasks::session_id(),
            ),
            0,
        );
        let token = owner.token();
        self.translation_owner = Some(owner);
        let rt = self.ctx.tokio_rt.clone();
        let sent = text.clone();
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let task_token = token.clone();
            let res = rt
                .spawn(async move { task_token.run(snapshot.text(text)).await })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if !token.is_current() {
                    return;
                }
                this.translating = false;
                if this.ocr_textarea.read(cx).value().as_ref() != sent.as_str() {
                    this.status = "文字已修改，请重新翻译".into();
                    this.translated = None;
                    cx.notify();
                    return;
                }
                match res {
                    Ok(Ok(out)) if !out.trim().is_empty() => {
                        this.translated = Some(out);
                        this.status = "翻译完成，OCR 原文保留".into();
                    }
                    Ok(Ok(_)) => this.status = "服务返回空译文，可重试".into(),
                    Ok(Err(e)) => this.status = format!("翻译失败：{e}；原文保留，可重试"),
                    Err(_) => this.status = "翻译任务异常，原文保留，可重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for OcrResultSheetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let disclosure = translation::TranslationSnapshot::capture(&self.ctx.state)
            .map(|s| s.disclosure())
            .unwrap_or_else(|e| e);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .h_full()
            .child(div().text_xs().text_color(p.text).child(disclosure))
            .child(
                div()
                    .text_sm()
                    .text_color(p.text)
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ocr-sheet-tr")
                            .small()
                            .label(if self.translating {
                                "取消翻译"
                            } else {
                                "在线翻译 / 重试"
                            })
                            .on_click(cx.listener(|this, _, w, cx| this.run_translate(w, cx))),
                    )
                    .child(
                        Button::new("ocr-sheet-copy")
                            .small()
                            .label("复制全文 / 重试")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let text = this.ocr_textarea.read(cx).value().to_string();
                                this.copy(text, cx);
                            })),
                    )
                    .child(
                        Button::new("ocr-sheet-original")
                            .small()
                            .label("恢复识别原文")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.translation_owner = None;
                                this.translating = false;
                                this.translated = None;
                                this.ocr_textarea
                                    .update(cx, |s, cx| s.set_value(this.original.clone(), w, cx));
                                cx.notify();
                            })),
                    ),
            )
            .when(self.history_id.is_some(), |d| {
                d.child(
                    Button::new("ocr-save-history")
                        .small()
                        .label("保存文字到此截图 / 重试保存")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(id) = &this.history_id {
                                let text = this.ocr_textarea.read(cx).value().to_string();
                                this.status = match this.ctx.state.history.save_ocr_text(id, &text)
                                {
                                    Ok(()) => {
                                        this.ctx
                                            .events
                                            .publish(dock_mapper_core::DomainEvent::HistoryUpdated);
                                        "已保存到此截图的 OCR 字段".into()
                                    }
                                    Err(e) => {
                                        format!("截图历史 OCR 保存失败：{e}；原文保留，可重试")
                                    }
                                };
                                cx.notify();
                            }
                        })),
                )
            })
            .child(Textarea::new(&self.ocr_textarea).h(px(280.0)))
            .when_some(self.translated.clone(), |d, text| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Button::new("ocr-sheet-copy-tr")
                                .small()
                                .label("复制译文 / 重试")
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.copy(text.clone(), cx)),
                                ),
                        )
                        .child(
                            div()
                                .id("ocr-tr-scroll")
                                .max_h(px(180.))
                                .overflow_y_scrollbar()
                                .text_sm()
                                .child(self.translated.clone().unwrap_or_default()),
                        ),
                )
            })
    }
}
/// OCR 原文与复制失败状态一起保留；关闭抽屉会丢弃翻译任务所有权。
pub fn open_ocr_result_sheet_with_status(
    ctx: Arc<CoreContext>,
    text: String,
    p: ResolvedPalette,
    status: String,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| OcrResultSheetView::new(ctx, text, p, status, window, cx));
    window.open_sheet(cx, move |sheet, _, _| {
        sheet
            .size(px(500.))
            .title("离线 OCR 识别结果")
            .child(view.clone())
    });
}
pub fn open_history_ocr_result_sheet(
    ctx: Arc<CoreContext>,
    text: String,
    p: ResolvedPalette,
    status: String,
    id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let mut view = OcrResultSheetView::new(ctx, text, p, status, window, cx);
        view.history_id = Some(id);
        view
    });
    window.open_sheet(cx, move |sheet, _, _| {
        sheet
            .size(px(500.))
            .title("离线 OCR 识别结果")
            .child(view.clone())
    });
}
pub fn open_ocr_result_sheet(
    ctx: Arc<CoreContext>,
    text: String,
    p: ResolvedPalette,
    window: &mut Window,
    cx: &mut App,
) {
    open_ocr_result_sheet_with_status(
        ctx,
        text,
        p,
        "识别原文可编辑；复制成功后记录到剪贴板历史".into(),
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::matches_local_date_bounds;

    #[test]
    fn custom_date_bounds_support_single_sided_and_reject_reversed_range() {
        // 2026-06-15T12:00:00Z (well inside 2026-06-15 in UTC-11..UTC+11)
        let mid_ms: i64 = 1_781_524_800_000;
        assert_eq!(
            matches_local_date_bounds(mid_ms, "2026-06-15", ""),
            Ok(true)
        );
        assert_eq!(
            matches_local_date_bounds(mid_ms, "2026-06-16", ""),
            Ok(false)
        );
        assert_eq!(
            matches_local_date_bounds(mid_ms, "", "2026-06-15"),
            Ok(true)
        );
        assert_eq!(
            matches_local_date_bounds(mid_ms, "", "2026-06-14"),
            Ok(false)
        );
        assert_eq!(
            matches_local_date_bounds(mid_ms, "2026-06-10", "2026-06-20"),
            Ok(true)
        );
        assert!(matches_local_date_bounds(mid_ms, "2026-06-20", "2026-06-10").is_err());
        assert!(matches_local_date_bounds(mid_ms, "2026/06/15", "").is_err());
    }
}
