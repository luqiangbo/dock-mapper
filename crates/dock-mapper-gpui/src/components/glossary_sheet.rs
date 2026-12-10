//! Dual-mode Custom Glossary Editor inside a native right-side `Sheet` drawer
//! (1:1 v1 `CustomGlossaryEditor.tsx` parity: List CRUD + Search / Bulk multi-line Textarea,
//! 4,000-char limit & validation, domain presets, and unsaved-change protection).

use crate::theme_tokens::{
    confirm_danger, lucide, pill_tag, tab_pill, toast_error, toast_success, ResolvedPalette,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    scroll::ScrollableElement,
    Sizable, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use std::rc::Rc;

const MAX_GLOSSARY_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlossaryMode {
    List,
    Bulk,
}

#[derive(Clone, Debug)]
struct GlossaryEntry {
    source: String,
    target: String,
}

const DOMAIN_PRESETS: &[(&str, &[(&str, &str)])] = &[
    (
        "编程与架构",
        &[
            ("middleware", "中间件"),
            ("worktree", "工作树"),
            ("debounce", "防抖"),
            ("throttle", "节流"),
            ("idempotent", "幂等"),
            ("refactor", "重构"),
        ],
    ),
    (
        "AI / 模型",
        &[
            ("quantization", "量化"),
            ("inference", "推理"),
            ("embedding", "向量嵌入"),
            ("fine-tuning", "微调"),
            ("prompt", "提示词"),
            ("token", "词元"),
        ],
    ),
    (
        "Windows / UI",
        &[
            ("taskbar", "任务栏"),
            ("system tray", "系统托盘"),
            ("hotkey", "全局热键"),
            ("clipboard", "剪贴板"),
            ("layered window", "分层窗口"),
            ("passthrough", "鼠标穿透"),
        ],
    ),
];

fn parse_entries(raw: &str) -> (Vec<GlossaryEntry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();

    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            errors.push(format!("第 {} 行缺少 '=' 分隔符：{trimmed}", idx + 1));
            continue;
        };
        let src = lhs.trim().to_string();
        let dst = rhs.trim().to_string();
        if src.is_empty() || dst.is_empty() {
            errors.push(format!("第 {} 行原文或译文为空", idx + 1));
            continue;
        }
        let key = src.to_lowercase();
        if !seen.insert(key) {
            errors.push(format!("第 {} 行存在重复术语：{src}", idx + 1));
        }
        entries.push(GlossaryEntry {
            source: src,
            target: dst,
        });
    }
    (entries, errors)
}

fn serialize_entries(entries: &[GlossaryEntry]) -> String {
    entries
        .iter()
        .map(|e| format!("{}={}", e.source.trim(), e.target.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

struct GlossarySheetView {
    p: ResolvedPalette,
    mode: GlossaryMode,
    initial_raw: String,
    entries: Vec<GlossaryEntry>,
    search_input: Entity<InputState>,
    new_src_input: Entity<InputState>,
    new_dst_input: Entity<InputState>,
    bulk_textarea: Entity<TextareaState>,
    on_apply: Rc<dyn Fn(String, &mut Window, &mut App)>,
    _subs: Vec<Subscription>,
}

impl GlossarySheetView {
    fn new(
        initial: String,
        p: ResolvedPalette,
        on_apply: Rc<dyn Fn(String, &mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (entries, _) = parse_entries(&initial);
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索术语原文或译文…"));
        let new_src_input = cx.new(|cx| InputState::new(window, cx).placeholder("原文（如 DockMapper）"));
        let new_dst_input = cx.new(|cx| InputState::new(window, cx).placeholder("译文（如 任务栏工具）"));
        let bulk_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("每行一条术语，格式：原文=译文\n例如：\nDockMapper=任务栏工具\nworktree=工作树")
                .default_value(initial.clone())
                .rows(14)
                .soft_wrap(true)
        });

        let sub_search = cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_bulk = cx.subscribe(&bulk_textarea, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        Self {
            p,
            mode: GlossaryMode::List,
            initial_raw: initial,
            entries,
            search_input,
            new_src_input,
            new_dst_input,
            bulk_textarea,
            on_apply,
            _subs: vec![sub_search, sub_bulk],
        }
    }

    fn current_serialized(&self, cx: &App) -> String {
        match self.mode {
            GlossaryMode::List => serialize_entries(&self.entries),
            GlossaryMode::Bulk => self.bulk_textarea.read(cx).value().to_string(),
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.current_serialized(cx).trim() != self.initial_raw.trim()
    }

    fn switch_mode(&mut self, next: GlossaryMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == next {
            return;
        }
        match next {
            GlossaryMode::Bulk => {
                let text = serialize_entries(&self.entries);
                self.bulk_textarea
                    .update(cx, |s, cx| s.set_value(text, window, cx));
            }
            GlossaryMode::List => {
                let raw = self.bulk_textarea.read(cx).value().to_string();
                let (parsed, _) = parse_entries(&raw);
                self.entries = parsed;
            }
        }
        self.mode = next;
        cx.notify();
    }

    fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let src = self.new_src_input.read(cx).value().trim().to_string();
        let dst = self.new_dst_input.read(cx).value().trim().to_string();
        if src.is_empty() || dst.is_empty() {
            toast_error("请同时填写原文与译文", window, cx);
            return;
        }
        if src.contains('=') {
            toast_error("原文中不能包含 '=' 字符", window, cx);
            return;
        }
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.source.eq_ignore_ascii_case(&src))
        {
            existing.target = dst;
        } else {
            self.entries.push(GlossaryEntry {
                source: src,
                target: dst,
            });
        }
        self.new_src_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.new_dst_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn apply_preset(
        &mut self,
        pairs: &[(&str, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == GlossaryMode::Bulk {
            let raw = self.bulk_textarea.read(cx).value().to_string();
            let (parsed, _) = parse_entries(&raw);
            self.entries = parsed;
        }
        let mut added = 0usize;
        for &(src, dst) in pairs {
            if !self
                .entries
                .iter()
                .any(|e| e.source.eq_ignore_ascii_case(src))
            {
                self.entries.push(GlossaryEntry {
                    source: src.to_string(),
                    target: dst.to_string(),
                });
                added += 1;
            }
        }
        if self.mode == GlossaryMode::Bulk {
            let text = serialize_entries(&self.entries);
            self.bulk_textarea
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        toast_success(format!("已追加 {added} 条领域术语（已自动去重）"), window, cx);
        cx.notify();
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.current_serialized(cx);
        let char_len = raw.chars().count();
        if char_len > MAX_GLOSSARY_CHARS {
            toast_error(
                format!("术语表超过 {MAX_GLOSSARY_CHARS} 字符上限（当前 {char_len} 字符）"),
                window,
                cx,
            );
            return;
        }
        let (_, errors) = parse_entries(&raw);
        if let Some(first_err) = errors.first() {
            toast_error(first_err.clone(), window, cx);
            return;
        }
        (self.on_apply)(raw, window, cx);
        window.close_sheet(cx);
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dirty(cx) {
            window.close_sheet(cx);
            return;
        }
        confirm_danger(
            "放弃未保存的术语修改？",
            "你在术语表编辑器中有尚未应用的改动，关闭后这些修改将被丢弃。",
            "放弃修改",
            window,
            cx,
            |w, cx| w.close_sheet(cx),
        );
    }
}

impl Render for GlossarySheetView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let current_raw = self.current_serialized(cx);
        let char_count = current_raw.chars().count();
        let (parsed_now, validation_errors) = parse_entries(&current_raw);
        let over_limit = char_count > MAX_GLOSSARY_CHARS;

        let mut count_bg = if over_limit { p.danger } else { p.primary };
        count_bg.a = 0.14;
        let count_fg = if over_limit { p.danger } else { p.primary };

        let mode_bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .rounded(px(8.0))
                    .bg(p.control_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        tab_pill(
                            ("gl-mode", 0usize),
                            IconName::List,
                            "列表编辑",
                            self.mode == GlossaryMode::List,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.switch_mode(GlossaryMode::List, w, cx);
                        })),
                    )
                    .child(
                        tab_pill(
                            ("gl-mode", 1usize),
                            IconName::FileText,
                            "批量文本",
                            self.mode == GlossaryMode::Bulk,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.switch_mode(GlossaryMode::Bulk, w, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(pill_tag(
                        format!("{} 条术语", parsed_now.len()),
                        None,
                        p.text_secondary,
                        p.control_bg,
                    ))
                    .child(pill_tag(
                        format!("{char_count} / {MAX_GLOSSARY_CHARS} 字符"),
                        None,
                        count_fg,
                        count_bg,
                    )),
            );

        // Domain presets strip
        let mut preset_bar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(div().text_xs().text_color(p.text_secondary).child("一键追加词包："));
        for (idx, &(label, pairs)) in DOMAIN_PRESETS.iter().enumerate() {
            preset_bar = preset_bar.child(
                Button::new(("gl-preset", idx))
                    .xsmall()
                    .icon(IconName::Sparkles)
                    .label(label)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.apply_preset(pairs, w, cx);
                    })),
            );
        }

        let body: AnyElement = match self.mode {
            GlossaryMode::List => {
                let query = self.search_input.read(cx).value().trim().to_lowercase();
                let mut rows = div().flex().flex_col().gap_2();
                let mut shown = 0usize;
                for (idx, entry) in self.entries.iter().enumerate() {
                    if !query.is_empty()
                        && !entry.source.to_lowercase().contains(&query)
                        && !entry.target.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    shown += 1;
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(px(8.0))
                            .bg(p.control_bg)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child(entry.source.clone()),
                                    )
                                    .child(lucide(IconName::ArrowUpRight, 13.0, p.primary))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(p.text_secondary)
                                            .child(entry.target.clone()),
                                    ),
                            )
                            .child(
                                Button::new(("gl-del", idx))
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .tooltip("删除此术语")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if idx < this.entries.len() {
                                            this.entries.remove(idx);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    );
                }
                if shown == 0 {
                    rows = rows.child(
                        div()
                            .p_6()
                            .rounded(px(8.0))
                            .bg(p.control_bg)
                            .border_1()
                            .border_color(p.border)
                            .text_xs()
                            .text_color(p.text_secondary)
                            .text_center()
                            .child(if self.entries.is_empty() {
                                "暂无自定义术语，请在上方添加或点击词包一键导入。"
                            } else {
                                "没有匹配搜索关键词的术语条目。"
                            }),
                    );
                }

                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.new_src_input).small().cleanable(true)),
                            )
                            .child(div().text_xs().text_color(p.text_secondary).child("="))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.new_dst_input).small().cleanable(true)),
                            )
                            .child(
                                Button::new("gl-add")
                                    .small()
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("添加")
                                    .on_click(cx.listener(|this, _, w, cx| this.add_entry(w, cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(lucide(IconName::Search, 14.0, p.text_secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.search_input).small().cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .id("gl-list-scroll")
                            .flex_1()
                            .min_h(px(260.0))
                            .max_h(px(440.0))
                            .overflow_y_scrollbar()
                            .pr_2()
                            .child(rows),
                    )
                    .into_any_element()
            }
            GlossaryMode::Bulk => div()
                .flex()
                .flex_col()
                .gap_2()
                .flex_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("每行一条术语映射，使用「原文=译文」格式，支持 `#` 注释行与自由粘贴批量编辑。"),
                )
                .child(Textarea::new(&self.bulk_textarea).h(px(360.0)))
                .into_any_element(),
        };

        let footer_bar = div()
            .pt_3()
            .border_t_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                Button::new("gl-clear-all")
                    .small()
                    .icon(IconName::Trash)
                    .tooltip("清空全部术语条目")
                    .label("清空全部")
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.entries.clear();
                        this.bulk_textarea
                            .update(cx, |s, cx| s.set_value("", w, cx));
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("gl-cancel")
                            .small()
                            .label("取消")
                            .on_click(cx.listener(|this, _, w, cx| this.request_close(w, cx))),
                    )
                    .child(
                        Button::new("gl-apply")
                            .small()
                            .primary()
                            .icon(IconName::Check)
                            .label("应用到术语表")
                            .on_click(cx.listener(|this, _, w, cx| this.commit(w, cx))),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .h_full()
            .child(mode_bar)
            .child(preset_bar)
            .when(!validation_errors.is_empty(), |d| {
                let mut err_bg = p.danger;
                err_bg.a = 0.12;
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(7.0))
                        .bg(err_bg)
                        .border_1()
                        .border_color(p.danger)
                        .text_xs()
                        .text_color(p.danger)
                        .child(validation_errors.join("；")),
                )
            })
            .child(body)
            .child(footer_bar)
    }
}

/// Open the dual-mode Custom Glossary Editor in a native resizable right-side `Sheet`.
pub fn open_glossary_sheet(
    initial: String,
    p: ResolvedPalette,
    window: &mut Window,
    cx: &mut App,
    on_apply: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| GlossarySheetView::new(initial, p, Rc::new(on_apply), window, cx));
    window.open_sheet(cx, move |sheet, _, _| {
        sheet
            .size(px(560.0))
            .title(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(lucide(IconName::Languages, 18.0, p.primary))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("自定义专业术语表编辑器"),
                    ),
            )
            .child(view.clone())
    });
}
