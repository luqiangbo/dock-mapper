mod inspector;
mod inspector_editing;

use crate::capture_shell::{
    InlineTextKeyAction, compute_inline_text_width, decide_inline_text_key_action,
};
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasViewEvent, DocumentOverview, EffectItemSnapshot, ExportConfig, ExportKind,
    ExportScope, LayerItem, RectF, RenderBackground, SessionPort, TextNodeEditInfo,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::combobox::{Combobox, ComboboxEvent, ComboboxState};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader};
use gpui_kit::component::input::{
    Input, InputEvent, InputState, NumberInput, Textarea, TextareaState,
};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::toolbar::{Toolbar, ToolbarGroup};
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, IndexPath, Sizable as _, Size,
    StyledExt as _, VirtualListScrollHandle, WindowExt as _, h_flex, notification::Notification,
    v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    Anchor, App, AppContext as _, Context, Entity, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb, rgba, size, transparent_black,
};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

struct StudioExportDialog {
    session: Arc<CoreSession>,
    config: ExportConfig,
    page_bounds: RectF,
    selection_bounds: Option<RectF>,
    filename_input: Entity<InputState>,
    dir_input: Entity<InputState>,
    quality_slider: Entity<SliderState>,
    exporting: bool,
    error_message: Option<String>,
    _subs: Vec<Subscription>,
}

impl StudioExportDialog {
    fn new(
        session: Arc<CoreSession>,
        title: &str,
        page_bounds: Option<RectF>,
        selection_bounds: Option<RectF>,
        default_dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut config = ExportConfig::default();
        if selection_bounds.is_some() {
            config.scope = ExportScope::Selection;
        }
        let default_stem = if title.trim().is_empty() {
            "未命名画板"
        } else {
            title.trim()
        };
        let suggested = timestamped_filename(default_stem, config.format.extension())
            .trim_end_matches(&format!(".{}", config.format.extension()))
            .to_string();
        let filename_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入文件名（不含扩展名）")
                .default_value(suggested)
        });
        let dir_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("选择输出目录")
                .default_value(default_dir.to_string_lossy().to_string())
        });
        let quality_slider = cx.new(|_| {
            SliderState::new()
                .min(50.0)
                .max(100.0)
                .step(5.0)
                .default_value(f32::from(config.webp_quality))
        });
        let mut subs = Vec::new();
        subs.push(
            cx.subscribe(&quality_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
                };
                this.config.webp_quality = val.round().clamp(50.0, 100.0) as u8;
                cx.notify();
            }),
        );
        Self {
            session,
            config,
            page_bounds: page_bounds.unwrap_or(RectF {
                x: 0.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
            }),
            selection_bounds,
            filename_input,
            dir_input,
            quality_slider,
            exporting: false,
            error_message: None,
            _subs: subs,
        }
    }

    fn effective_base_size(&self) -> (f32, f32) {
        match self.config.scope {
            ExportScope::Selection => self
                .selection_bounds
                .map(|r| (r.w.max(1.0), r.h.max(1.0)))
                .unwrap_or((self.page_bounds.w.max(1.0), self.page_bounds.h.max(1.0))),
            ExportScope::Page => (self.page_bounds.w.max(1.0), self.page_bounds.h.max(1.0)),
        }
    }

    fn pick_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择导出目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(dir) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |dlg, window, cx| {
                        dlg.dir_input.update(cx, |i, cx| {
                            i.set_value(dir.to_string_lossy().to_string(), window, cx);
                        });
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn start_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let dir_str = self.dir_input.read(cx).value().trim().to_string();
        if dir_str.is_empty() {
            self.error_message = Some("请选择有效的输出目录".into());
            cx.notify();
            return;
        }
        let raw_name = self.filename_input.read(cx).value().trim().to_string();
        let stem = if raw_name.is_empty() {
            "export".to_string()
        } else {
            raw_name
        };
        let ext = self.config.format.extension();
        let filename = if stem.to_lowercase().ends_with(&format!(".{ext}")) {
            stem
        } else {
            format!("{stem}.{ext}")
        };
        let target_path = PathBuf::from(dir_str).join(filename);
        let config = self.config.clone();
        let session = self.session.clone();

        self.exporting = true;
        self.error_message = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let out_path = target_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { session.export_with_config(&config, &out_path) })
                .await;
            let _ = this.update_in(cx, |dlg, window, cx| {
                dlg.exporting = false;
                match res {
                    Ok(()) => {
                        window.close_dialog(cx);
                        window.push_notification(
                            Notification::success(format!("已导出至 {}", target_path.display())),
                            cx,
                        );
                    }
                    Err(err) => {
                        dlg.error_message = Some(err.clone());
                        window
                            .push_notification(Notification::error(format!("导出失败：{err}")), cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl Render for StudioExportDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let formats = [
            (ExportKind::Png, "PNG"),
            (ExportKind::Webp, "WebP"),
            (ExportKind::Svg, "SVG"),
            (ExportKind::Pdf, "PDF"),
        ];
        let fmt_idx = formats
            .iter()
            .position(|(k, _)| *k == self.config.format)
            .unwrap_or(0);
        let supports_scale = self.config.supports_scale();
        let supports_quality = self.config.supports_quality();
        let supports_transparent = self.config.supports_transparent_bg();
        let has_selection = self.selection_bounds.is_some();
        let (base_w, base_h) = self.effective_base_size();
        let (out_w, out_h) = self.config.output_pixel_size(base_w, base_h);

        let scales = [1.0_f64, 2.0, 3.0, 4.0];
        let scale_idx = scales
            .iter()
            .position(|&s| (self.config.scale - s).abs() < 0.01)
            .unwrap_or(1);

        v_flex()
            .w_full()
            .gap_3()
            .pt_1()
            .when_some(self.error_message.clone(), |el, msg| {
                el.child(Alert::error("studio-export-err", msg).with_size(Size::Small))
            })
            // 1. 导出格式
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child("导出格式"),
                    )
                    .child(
                        TabBar::new("studio-export-format")
                            .segmented()
                            .with_size(Size::Small)
                            .selected_index(fmt_idx)
                            .children(formats.iter().map(|(_, label)| {
                                Tab::new().label(*label).disabled(self.exporting)
                            }))
                            .on_click(cx.listener(move |this, idx: &usize, _, cx| {
                                if !this.exporting {
                                    this.config.format = formats[*idx].0;
                                    if !this.config.supports_transparent_bg() {
                                        this.config.transparent_background = false;
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            )
            // 2. 分辨率倍率与输出像素尺寸
            .child(
                v_flex()
                    .gap_1p5()
                    .when(!supports_scale, |e| e.opacity(0.5))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("分辨率倍率"),
                            )
                            .child(Tag::secondary().small().child(if supports_scale {
                                format!("{out_w} × {out_h} px")
                            } else {
                                "矢量输出（无损缩放）".into()
                            })),
                    )
                    .child(
                        TabBar::new("studio-export-scale")
                            .segmented()
                            .with_size(Size::Small)
                            .selected_index(scale_idx)
                            .children(scales.iter().map(|s| {
                                Tab::new()
                                    .label(format!("{}x", *s as u32))
                                    .disabled(self.exporting || !supports_scale)
                            }))
                            .on_click(cx.listener(move |this, idx: &usize, _, cx| {
                                if !this.exporting && this.config.supports_scale() {
                                    this.config.scale = scales[*idx];
                                    cx.notify();
                                }
                            })),
                    ),
            )
            // 3. 图片质量（仅 WebP 启用）
            .child(
                v_flex()
                    .gap_1p5()
                    .when(!supports_quality, |e| e.opacity(0.45))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("WebP 图片质量"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("Consolas")
                                    .text_color(muted)
                                    .child(format!("{}", self.config.webp_quality)),
                            ),
                    )
                    .child(
                        Slider::new(&self.quality_slider)
                            .accessibility_label("WebP 图片质量")
                            .disabled(self.exporting || !supports_quality),
                    ),
            )
            // 4. 导出范围 & 背景选项
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child("导出范围"),
                    )
                    .child(
                        TabBar::new("studio-export-scope")
                            .segmented()
                            .with_size(Size::Small)
                            .selected_index(usize::from(
                                self.config.scope == ExportScope::Selection,
                            ))
                            .child(Tab::new().label("当前画布整页").disabled(self.exporting))
                            .child(
                                Tab::new()
                                    .label("仅选中对象")
                                    .disabled(self.exporting || !has_selection),
                            )
                            .on_click(cx.listener(move |this, idx: &usize, _, cx| {
                                if !this.exporting {
                                    if *idx == 1 && this.selection_bounds.is_some() {
                                        this.config.scope = ExportScope::Selection;
                                    } else {
                                        this.config.scope = ExportScope::Page;
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .when(!supports_transparent, |e| e.opacity(0.5))
                    .child(div().text_xs().font_medium().text_color(fg).child(
                        if self.config.transparent_background {
                            "背景：透明背景"
                        } else {
                            "背景：包含画布背景色"
                        },
                    ))
                    .child(
                        Switch::new("studio-export-transparent")
                            .with_size(Size::Small)
                            .checked(self.config.transparent_background)
                            .disabled(self.exporting || !supports_transparent)
                            .label("透明背景")
                            .on_change(cx.listener(|this, val, _, cx| {
                                if !this.exporting && this.config.supports_transparent_bg() {
                                    this.config.transparent_background = *val;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(Separator::horizontal())
            // 5. 文件名与输出目录
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child(format!("文件名（.{}）", self.config.format.extension())),
                    )
                    .child(
                        Input::new(&self.filename_input)
                            .with_size(Size::Small)
                            .disabled(self.exporting),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child("输出目录"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.dir_input)
                                        .with_size(Size::Small)
                                        .disabled(self.exporting),
                                ),
                            )
                            .child(
                                Button::new("studio-export-pick-dir")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .disabled(self.exporting)
                                    .icon(icon(ActionIcon::Folder))
                                    .tooltip("选择输出目录")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_directory(window, cx);
                                    })),
                            ),
                    ),
            )
            // 6. 底部动作栏
            .child(
                h_flex()
                    .pt_2()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("studio-export-cancel")
                            .with_size(Size::Small)
                            .ghost()
                            .disabled(self.exporting)
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("studio-export-confirm")
                            .with_size(Size::Small)
                            .primary()
                            .loading(self.exporting)
                            .disabled(self.exporting)
                            .icon(icon(ActionIcon::Export))
                            .label(if self.exporting {
                                "正在导出…"
                            } else {
                                "开始导出"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_export(window, cx);
                            })),
                    ),
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StudioBusyOp {
    Open,
    Save,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PanelVisibility {
    left: bool,
    right: bool,
}

fn resolve_panel_visibility(
    bp: Breakpoint,
    left_override: Option<bool>,
    right_override: Option<bool>,
) -> PanelVisibility {
    let (default_left, default_right) = match bp {
        Breakpoint::Expanded => (true, true),
        Breakpoint::Medium => (false, true),
        Breakpoint::Compact => (false, false),
    };
    PanelVisibility {
        left: left_override.unwrap_or(default_left),
        right: right_override.unwrap_or(default_right),
    }
}

/// 纯逻辑焦点隔离判断：检查器或标签输入控件聚焦时，屏蔽可能误触画布的快捷键。
fn should_block_canvas_shortcut(input_focused: bool, key: &str, ctrl: bool) -> bool {
    if !input_focused {
        return false;
    }
    if ctrl {
        matches!(key, "z" | "y" | "a" | "c" | "v" | "x" | "d" | "g" | "s")
    } else {
        matches!(
            key,
            "delete"
                | "backspace"
                | "space"
                | "up"
                | "down"
                | "left"
                | "right"
                | "arrowup"
                | "arrowdown"
                | "arrowleft"
                | "arrowright"
                | "v"
                | "f"
                | "r"
                | "o"
                | "l"
                | "t"
        )
    }
}

/// 按折叠状态过滤图层树可见行索引（折叠父节点时隐藏其所有后代）。
fn visible_layer_indices(layers: &[LayerItem], collapsed: &HashSet<u64>) -> Vec<usize> {
    let mut visible = Vec::with_capacity(layers.len());
    let mut hidden_depth: Option<usize> = None;
    for (idx, layer) in layers.iter().enumerate() {
        if let Some(d) = hidden_depth {
            if layer.depth > d {
                continue;
            }
            hidden_depth = None;
        }
        visible.push(idx);
        if layer.has_children && collapsed.contains(&layer.id) {
            hidden_depth = Some(layer.depth);
        }
    }
    visible
}

struct StudioTab {
    id: u64,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    overview: DocumentOverview,
    page_bg_user_customized: bool,
    collapsed_layers: HashSet<u64>,
    _canvas_sub: Subscription,
}

#[derive(Clone, Debug)]
struct StudioFontItem {
    family: String,
    label: SharedString,
}

impl SearchableListItem for StudioFontItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.family
    }
}

fn studio_font_items() -> Vec<StudioFontItem> {
    [
        ("Microsoft YaHei UI", "微软雅黑 (Microsoft YaHei UI)"),
        ("Segoe UI", "Segoe UI"),
        ("PingFang SC", "苹方简体 (PingFang SC)"),
        ("Noto Sans SC", "思源黑体 (Noto Sans SC)"),
        ("Sarasa UI SC", "更纱黑体 (Sarasa UI SC)"),
        ("Inter", "Inter"),
        ("Consolas", "Consolas 等宽"),
    ]
    .into_iter()
    .map(|(family, label)| StudioFontItem {
        family: family.to_string(),
        label: label.into(),
    })
    .collect()
}

#[derive(Clone, Debug)]
struct StudioChoiceItem {
    value: String,
    label: SharedString,
}

impl SelectItem for StudioChoiceItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

fn choice_items(pairs: &[(&str, &str)]) -> Vec<StudioChoiceItem> {
    pairs
        .iter()
        .map(|&(value, label)| StudioChoiceItem {
            value: value.to_string(),
            label: label.into(),
        })
        .collect()
}

fn studio_font_weight_items() -> Vec<StudioChoiceItem> {
    choice_items(&[
        ("Light", "Light (300)"),
        ("Regular", "Regular (400)"),
        ("Medium", "Medium (500)"),
        ("SemiBold", "SemiBold (600)"),
        ("Bold", "Bold (700)"),
        ("ExtraBold", "ExtraBold (800)"),
        ("Italic", "Italic"),
        ("Bold Italic", "Bold Italic"),
    ])
}

fn studio_sizing_items() -> Vec<StudioChoiceItem> {
    choice_items(&[("fixed", "固定"), ("hug", "适应"), ("fill", "填充")])
}

fn studio_stroke_align_items() -> Vec<StudioChoiceItem> {
    choice_items(&[("center", "居中"), ("inside", "内部"), ("outside", "外部")])
}

fn studio_stroke_cap_items() -> Vec<StudioChoiceItem> {
    choice_items(&[
        ("none", "平头"),
        ("round", "圆头"),
        ("square", "方头"),
        ("lineArrow", "线条箭头"),
        ("triangleArrow", "实心箭头"),
        ("diamondFilled", "菱形"),
        ("circleFilled", "圆点"),
    ])
}

fn studio_blend_mode_items() -> Vec<StudioChoiceItem> {
    choice_items(&[
        ("Pass through", "穿透 (Pass through)"),
        ("Normal", "正常 (Normal)"),
        ("Darken", "变暗 (Darken)"),
        ("Multiply", "正片叠底 (Multiply)"),
        ("Linear burn", "线性加深 (Linear burn)"),
        ("Color burn", "颜色加深 (Color burn)"),
        ("Lighten", "变亮 (Lighten)"),
        ("Screen", "滤色 (Screen)"),
        ("Linear dodge", "线性减淡 (Linear dodge)"),
        ("Color dodge", "颜色减淡 (Color dodge)"),
        ("Overlay", "叠加 (Overlay)"),
        ("Soft light", "柔光 (Soft light)"),
        ("Hard light", "强光 (Hard light)"),
        ("Difference", "差值 (Difference)"),
        ("Exclusion", "排除 (Exclusion)"),
        ("Hue", "色相 (Hue)"),
        ("Saturation", "饱和度 (Saturation)"),
        ("Color", "颜色 (Color)"),
        ("Luminosity", "明度 (Luminosity)"),
        ("Plus darker", "更暗叠加 (Plus darker)"),
        ("Plus lighter", "更亮叠加 (Plus lighter)"),
    ])
}

fn studio_constraint_h_items() -> Vec<StudioChoiceItem> {
    choice_items(&[
        ("left", "左"),
        ("right", "右"),
        ("leftRight", "左右"),
        ("center", "居中"),
        ("scale", "缩放"),
    ])
}

fn studio_constraint_v_items() -> Vec<StudioChoiceItem> {
    choice_items(&[
        ("top", "顶"),
        ("bottom", "底"),
        ("topBottom", "上下"),
        ("center", "居中"),
        ("scale", "缩放"),
    ])
}

#[derive(Clone, Debug)]
struct StudioInlineTextEdit {
    tab_id: u64,
    world_pos: [f32; 2],
    editing_node_id: Option<u64>,
    font_family: String,
    font_style: String,
    font_size: f32,
    color_hex: String,
    auto_resize: String,
}

fn default_studio_text_hex_for_bg(bg_hex: &str) -> String {
    let (r, g, b, a) = parse_hex_rgba(Some(bg_hex), 1.0);
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.42 && a > 0.2 {
        "#F8FAFC".to_string()
    } else {
        "#111827".to_string()
    }
}

/// 解析右侧检查器行高输入（支持 `Auto`、`150%` 或纯像素数值）。
pub(crate) fn parse_line_height_prop(raw: &str) -> Option<serde_json::Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Some(json!("auto"));
    }
    if let Some(pct_str) = trimmed.strip_suffix('%') {
        let pct = pct_str.trim().parse::<f64>().ok()?;
        if pct.is_finite() && pct > 0.0 {
            return Some(json!(format!("{pct}%")));
        }
        return None;
    }
    let px_val = trimmed.parse::<f64>().ok()?;
    if px_val.is_finite() && px_val > 0.0 {
        Some(json!(px_val))
    } else {
        None
    }
}

/// 右侧属性检查器输入框状态（纯输入缓冲，权威文档状态始终归 `CoreSession`）。
struct InspectorInputs {
    synced_node: Option<u64>,
    synced_target: Option<inspector_editing::InspectorTarget>,
    x: Entity<InputState>,
    y: Entity<InputState>,
    w: Entity<InputState>,
    h: Entity<InputState>,
    sizing_h_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    sizing_v_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    constraint_h_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    constraint_v_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    rotation: Entity<InputState>,
    opacity: Entity<InputState>,
    opacity_slider: Entity<SliderState>,
    blend_mode_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    radius: Entity<InputState>,
    radius_tl: Entity<InputState>,
    radius_tr: Entity<InputState>,
    radius_br: Entity<InputState>,
    radius_bl: Entity<InputState>,
    corner_smoothing: Entity<InputState>,
    al_gap: Entity<InputState>,
    al_pad: Entity<InputState>,
    padding_sides: [Entity<InputState>; 4],
    fill: Entity<InputState>,
    stroke: Entity<InputState>,
    stroke_weight: Entity<InputState>,
    stroke_align_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    stroke_cap_start_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    stroke_cap_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    stroke_dash: Entity<InputState>,
    stroke_gap: Entity<InputState>,
    eff_offset_x: Entity<InputState>,
    eff_offset_y: Entity<InputState>,
    eff_radius: Entity<InputState>,
    eff_spread: Entity<InputState>,
    eff_alpha: Entity<InputState>,
    eff_color_hex: Entity<InputState>,
    eff_color_picker: Entity<ColorPickerState>,
    text_chars: Entity<InputState>,
    font_family: Entity<InputState>,
    font_select: Entity<ComboboxState<SearchableVec<StudioFontItem>>>,
    font_weight_select: Entity<SelectState<Vec<StudioChoiceItem>>>,
    font_size: Entity<InputState>,
    line_height: Entity<InputState>,
    line_height_mode: Entity<SelectState<Vec<StudioChoiceItem>>>,
    letter_spacing: Entity<InputState>,
    paragraph_spacing: Entity<InputState>,
    arc_start: Entity<InputState>,
    arc_sweep: Entity<InputState>,
    arc_inner: Entity<InputState>,
    point_count: Entity<InputState>,
    inner_radius: Entity<InputState>,
    scale_factor: Entity<InputState>,
    page_bg: Entity<InputState>,
    page_rename: Entity<InputState>,
    fill_picker: Entity<ColorPickerState>,
    stroke_picker: Entity<ColorPickerState>,
    page_bg_picker: Entity<ColorPickerState>,
    _subs: Vec<Subscription>,
}

impl InspectorInputs {
    fn any_focused(&self, window: &Window, cx: &App) -> bool {
        [
            &self.x,
            &self.y,
            &self.w,
            &self.h,
            &self.rotation,
            &self.opacity,
            &self.radius,
            &self.radius_tl,
            &self.radius_tr,
            &self.radius_br,
            &self.radius_bl,
            &self.corner_smoothing,
            &self.al_gap,
            &self.al_pad,
            &self.fill,
            &self.stroke,
            &self.stroke_weight,
            &self.stroke_dash,
            &self.stroke_gap,
            &self.eff_offset_x,
            &self.eff_offset_y,
            &self.eff_radius,
            &self.eff_spread,
            &self.eff_alpha,
            &self.eff_color_hex,
            &self.text_chars,
            &self.font_family,
            &self.font_size,
            &self.line_height,
            &self.letter_spacing,
            &self.paragraph_spacing,
            &self.arc_start,
            &self.arc_sweep,
            &self.arc_inner,
            &self.point_count,
            &self.inner_radius,
            &self.scale_factor,
            &self.page_bg,
            &self.page_rename,
        ]
        .iter()
        .any(|input| input.focus_handle(cx).is_focused(window))
            || self
                .padding_sides
                .iter()
                .any(|input| input.focus_handle(cx).contains_focused(window, cx))
            || [
                &self.fill_picker,
                &self.stroke_picker,
                &self.page_bg_picker,
                &self.eff_color_picker,
            ]
            .iter()
            .any(|picker| picker.focus_handle(cx).contains_focused(window, cx))
            || self
                .font_select
                .focus_handle(cx)
                .contains_focused(window, cx)
            || [
                &self.font_weight_select,
                &self.blend_mode_select,
                &self.constraint_h_select,
                &self.constraint_v_select,
                &self.sizing_h_select,
                &self.sizing_v_select,
                &self.stroke_align_select,
                &self.stroke_cap_start_select,
                &self.stroke_cap_select,
                &self.line_height_mode,
            ]
            .iter()
            .any(|input| input.focus_handle(cx).contains_focused(window, cx))
    }
}

/// 轻量 Figma 工作台：多标签 `.figcraft` 存取、三栏布局（页面/图层树 + `FigCanvasView` + 上下文属性检查器）。
pub struct StudioShell {
    services: AppServices,
    tabs: Vec<StudioTab>,
    active_tab: usize,
    next_tab_id: u64,
    busy_op: Option<StudioBusyOp>,
    quit_after_save: bool,
    status_message: Option<String>,
    inspector_error: Option<String>,
    field_errors: BTreeMap<String, String>,
    inspector_draft: Option<inspector_editing::InspectorDraft>,
    left_panel_override: Option<bool>,
    right_panel_override: Option<bool>,
    syncing_inputs: bool,
    aspect_locked: bool,
    padding_linked: bool,
    blend_open: bool,
    selected_effect_idx: Option<usize>,
    renaming_page_id: Option<u64>,
    last_context_world_pos: Option<[f32; 2]>,
    inline_text_input: Entity<TextareaState>,
    inline_text: Option<StudioInlineTextEdit>,
    _inline_text_sub: Subscription,
    layers_scroll: VirtualListScrollHandle,
    inputs: InspectorInputs,
    last_fill_hex: Option<String>,
    last_stroke_hex: Option<String>,
    corners_expanded: bool,
    open_preset_category: &'static str,
}

impl StudioShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = Self::build_inspector_inputs(window, cx);
        let inline_text_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 20)
                .submit_on_enter(false)
                .soft_wrap(false)
        });
        let inline_text_sub = cx.subscribe_in(
            &inline_text_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => {
                    if !state.read(cx).is_composing() {
                        this.commit_inline_text(window, cx);
                    }
                }
                InputEvent::Change => {
                    if this.inline_text.is_some() {
                        cx.notify();
                    }
                }
                _ => {}
            },
        );
        let mut shell = Self {
            services,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            busy_op: None,
            quit_after_save: false,
            status_message: None,
            inspector_error: None,
            field_errors: BTreeMap::new(),
            inspector_draft: None,
            left_panel_override: None,
            right_panel_override: None,
            syncing_inputs: false,
            aspect_locked: false,
            padding_linked: true,
            blend_open: false,
            selected_effect_idx: None,
            renaming_page_id: None,
            last_context_world_pos: None,
            inline_text_input,
            inline_text: None,
            _inline_text_sub: inline_text_sub,
            layers_scroll: VirtualListScrollHandle::new(),
            inputs,
            last_fill_hex: None,
            last_stroke_hex: None,
            corners_expanded: false,
            open_preset_category: "桌面",
        };
        shell.open_new_blank_tab(window, cx);
        shell
    }

    fn begin_inline_text(
        &mut self,
        tab_id: u64,
        world_pos: [f32; 2],
        existing: Option<TextNodeEditInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_text.is_some() {
            if self.inline_text_input.read(cx).is_composing() {
                return;
            }
            self.commit_inline_text(window, cx);
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        let (edit, initial_chars) = if let Some(info) = existing {
            if let Err(err) = tab.session.set_editing_text_node(Some(info.node_id)) {
                tracing::warn!("工作台隐藏正在编辑的文本节点失败：{err}");
            }
            tab.canvas.update(cx, |c, cx| c.notify_document_changed(cx));
            let chars = info.characters.clone();
            (
                StudioInlineTextEdit {
                    tab_id,
                    world_pos: info.world_pos,
                    editing_node_id: Some(info.node_id),
                    font_family: if info.font_family.trim().is_empty() {
                        "Microsoft YaHei UI".to_string()
                    } else {
                        info.font_family
                    },
                    font_style: if info.font_style.trim().is_empty() {
                        "Regular".to_string()
                    } else {
                        info.font_style
                    },
                    font_size: (info.font_size as f32).clamp(8.0, 192.0),
                    color_hex: info.color_hex,
                    auto_resize: info.auto_resize,
                },
                chars,
            )
        } else {
            let defs = &tab.overview.tool_defaults;
            let color_hex = if !defs.text_color_hex.trim().is_empty() {
                defs.text_color_hex.clone()
            } else if tab.page_bg_user_customized {
                default_studio_text_hex_for_bg(&tab.overview.page_background_hex)
            } else if cx.theme().is_dark() {
                "#F8FAFC".to_string()
            } else {
                "#111827".to_string()
            };
            (
                StudioInlineTextEdit {
                    tab_id,
                    world_pos,
                    editing_node_id: None,
                    font_family: defs.text_font_family.clone(),
                    font_style: defs.text_font_style.clone(),
                    font_size: (defs.text_font_size as f32).clamp(8.0, 192.0),
                    color_hex,
                    auto_resize: "widthAndHeight".to_string(),
                },
                String::new(),
            )
        };
        self.inline_text = Some(edit);
        self.inline_text_input.update(cx, |i, cx| {
            i.set_value(initial_chars, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_inline_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.inline_text.take() {
            if edit.editing_node_id.is_some() {
                if let Some(tab) = self.tabs.iter().find(|t| t.id == edit.tab_id) {
                    if let Err(err) = tab.session.set_editing_text_node(None) {
                        tracing::warn!("工作台取消文本编辑后恢复节点可见性失败：{err}");
                    }
                    tab.canvas.update(cx, |c, cx| c.notify_document_changed(cx));
                }
            }
            self.inline_text_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            if let Some(tab) = self.active_tab() {
                let focus = tab.canvas.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
            }
            cx.notify();
        }
    }

    fn commit_inline_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.inline_text.take() else {
            return;
        };
        let raw_text = self.inline_text_input.read(cx).value().to_string();
        let trimmed_empty = raw_text.trim().is_empty();
        self.inline_text_input
            .update(cx, |i, cx| i.set_value("", window, cx));

        let Some(tab_idx) = self.tabs.iter().position(|t| t.id == edit.tab_id) else {
            cx.notify();
            return;
        };
        let session = self.tabs[tab_idx].session.clone();
        let canvas = self.tabs[tab_idx].canvas.clone();
        if let Err(err) = session.set_editing_text_node(None) {
            tracing::warn!("工作台提交文本后恢复节点可见性失败：{err}");
        }

        let cmd_res = if let Some(node_id) = edit.editing_node_id {
            if trimmed_empty {
                session.run_command("node.delete", &json!({"ids": [node_id]}).to_string())
            } else {
                session.run_command(
                    "node.set",
                    &json!({
                        "id": node_id,
                        "props": {
                            "characters": raw_text
                        }
                    })
                    .to_string(),
                )
            }
        } else if !trimmed_empty {
            let created = session.run_command(
                "text.create",
                &json!({
                    "text": raw_text,
                    "x": edit.world_pos[0],
                    "y": edit.world_pos[1],
                    "props": {
                        "fill": edit.color_hex,
                        "fontSize": edit.font_size,
                        "fontFamily": edit.font_family,
                        "fontStyle": edit.font_style,
                        "textAutoResize": edit.auto_resize
                    },
                    "select": true
                })
                .to_string(),
            );
            if created.is_ok() {
                if let Err(err) = session.run_command("tool.move", "{}") {
                    tracing::warn!("创建文本后切回移动工具失败：{err}");
                }
            }
            created
        } else {
            Ok(())
        };

        if let Err(err) = cmd_res {
            self.status_message = Some(format!("文本提交失败：{err}"));
            window.push_notification(Notification::error(err), cx);
        }
        canvas.update(cx, |c, cx| {
            let focus = c.focus_handle().clone();
            window.focus(&focus, cx);
            c.notify_document_changed(cx);
        });
        if let Ok(ov) = session.document_overview() {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                tab.overview = ov;
            }
        }
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn toggle_left_panel(&mut self, bp: Breakpoint, cx: &mut Context<Self>) {
        let vis = resolve_panel_visibility(bp, self.left_panel_override, self.right_panel_override);
        let next_left = !vis.left;
        self.left_panel_override = Some(next_left);
        if bp == Breakpoint::Compact && next_left {
            self.right_panel_override = Some(false);
        }
        cx.notify();
    }

    fn toggle_right_panel(&mut self, bp: Breakpoint, cx: &mut Context<Self>) {
        let vis = resolve_panel_visibility(bp, self.left_panel_override, self.right_panel_override);
        let next_right = !vis.right;
        self.right_panel_override = Some(next_right);
        if bp == Breakpoint::Compact && next_right {
            self.left_panel_override = Some(false);
        }
        cx.notify();
    }

    fn on_inspector_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input_focused = self.inputs.any_focused(window, cx);
        let picker_open = [
            &self.inputs.fill_picker,
            &self.inputs.stroke_picker,
            &self.inputs.page_bg_picker,
            &self.inputs.eff_color_picker,
        ]
        .iter()
        .any(|picker| picker.read(cx).is_open());
        if event.keystroke.key == "escape" && !picker_open && self.inspector_draft.is_some() {
            self.cancel_inspector_draft(window, cx);
            cx.stop_propagation();
            return;
        }
        if should_block_canvas_shortcut(
            input_focused,
            event.keystroke.key.as_str(),
            event.keystroke.modifiers.control,
        ) {
            cx.stop_propagation();
        }
    }

    fn on_studio_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        let shift = event.keystroke.modifiers.shift;
        if self.inline_text.is_some() && self.inline_text_input.focus_handle(cx).is_focused(window)
        {
            let composing = self.inline_text_input.read(cx).is_composing();
            match decide_inline_text_key_action(key, ctrl, composing) {
                InlineTextKeyAction::PassToIme | InlineTextKeyAction::NewlineOrEdit => return,
                InlineTextKeyAction::Commit => {
                    cx.stop_propagation();
                    self.commit_inline_text(window, cx);
                    return;
                }
                InlineTextKeyAction::Cancel => {
                    cx.stop_propagation();
                    self.cancel_inline_text(window, cx);
                    return;
                }
            }
        }
        if self.renaming_page_id.is_some() && key == "escape" {
            self.renaming_page_id = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.inputs.any_focused(window, cx) {
            if should_block_canvas_shortcut(true, key, ctrl) {
                cx.stop_propagation();
            }
            return;
        }
        if ctrl {
            match key {
                "s" => {
                    self.prompt_save_figcraft(window, cx);
                    cx.stop_propagation();
                }
                "d" => {
                    self.run_active_command("edit.duplicate", "{}", window, cx);
                    cx.stop_propagation();
                }
                "c" => {
                    self.run_active_command("edit.copy", "{}", window, cx);
                    cx.stop_propagation();
                }
                "v" => {
                    self.run_active_command("edit.paste", "{}", window, cx);
                    cx.stop_propagation();
                }
                "g" if shift => {
                    self.run_active_command("object.ungroup", "{}", window, cx);
                    cx.stop_propagation();
                }
                "g" => {
                    self.run_active_command("object.group", "{}", window, cx);
                    cx.stop_propagation();
                }
                "z" if shift => {
                    self.run_active_command("edit.redo", "{}", window, cx);
                    cx.stop_propagation();
                }
                "z" => {
                    self.run_active_command("edit.undo", "{}", window, cx);
                    cx.stop_propagation();
                }
                "y" => {
                    self.run_active_command("edit.redo", "{}", window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        let step = if shift { 10.0_f64 } else { 1.0_f64 };
        let nudge = match key {
            "up" | "arrowup" => Some((0.0, -step)),
            "down" | "arrowdown" => Some((0.0, step)),
            "left" | "arrowleft" => Some((-step, 0.0)),
            "right" | "arrowright" => Some((step, 0.0)),
            _ => None,
        };
        if let Some((dx, dy)) = nudge {
            self.run_active_command(
                "transform.move",
                &json!({"dx": dx, "dy": dy}).to_string(),
                window,
                cx,
            );
            cx.stop_propagation();
            return;
        }
        match key {
            "delete" | "backspace" => {
                self.run_active_command("edit.delete", "{}", window, cx);
                cx.stop_propagation();
            }
            "v" => {
                self.run_active_command("tool.move", "{}", window, cx);
                cx.stop_propagation();
            }
            "k" => {
                self.run_active_command("tool.scale", "{}", window, cx);
                cx.stop_propagation();
            }
            "f" => {
                self.run_active_command("tool.frame", "{}", window, cx);
                cx.stop_propagation();
            }
            "r" => {
                self.run_active_command("tool.rectangle", "{}", window, cx);
                cx.stop_propagation();
            }
            "o" => {
                self.run_active_command("tool.ellipse", "{}", window, cx);
                cx.stop_propagation();
            }
            "l" if shift => {
                self.run_active_command("tool.arrow", "{}", window, cx);
                cx.stop_propagation();
            }
            "l" => {
                self.run_active_command("tool.line", "{}", window, cx);
                cx.stop_propagation();
            }
            "t" => {
                self.run_active_command("tool.text", "{}", window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn build_inspector_inputs(window: &mut Window, cx: &mut Context<Self>) -> InspectorInputs {
        let make = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let make_num = |placeholder: &'static str,
                        step: f64,
                        min: Option<f64>,
                        max: Option<f64>,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut st = InputState::new(window, cx)
                    .placeholder(placeholder)
                    .step(step);
                if let Some(lo) = min {
                    st = st.min(lo);
                }
                if let Some(hi) = max {
                    st = st.max(hi);
                }
                st
            })
        };
        let x = make_num("X", 1.0, None, None, window, cx);
        let y = make_num("Y", 1.0, None, None, window, cx);
        let w = make_num("W", 1.0, Some(1.0), None, window, cx);
        let h = make_num("H", 1.0, Some(1.0), None, window, cx);
        let sizing_h_select = cx
            .new(|cx| SelectState::new(studio_sizing_items(), Some(IndexPath::new(0)), window, cx));
        let sizing_v_select = cx
            .new(|cx| SelectState::new(studio_sizing_items(), Some(IndexPath::new(0)), window, cx));
        let constraint_h_select = cx.new(|cx| {
            SelectState::new(
                studio_constraint_h_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let constraint_v_select = cx.new(|cx| {
            SelectState::new(
                studio_constraint_v_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let rotation = make_num("0", 1.0, Some(-360.0), Some(360.0), window, cx);
        let opacity = make_num("100", 5.0, Some(0.0), Some(100.0), window, cx);
        let opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(100.0)
        });
        let blend_mode_select = cx.new(|cx| {
            SelectState::new(
                studio_blend_mode_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let radius = make_num("0", 1.0, Some(0.0), Some(512.0), window, cx);
        let radius_tl = make_num("0", 1.0, Some(0.0), Some(512.0), window, cx);
        let radius_tr = make_num("0", 1.0, Some(0.0), Some(512.0), window, cx);
        let radius_br = make_num("0", 1.0, Some(0.0), Some(512.0), window, cx);
        let radius_bl = make_num("0", 1.0, Some(0.0), Some(512.0), window, cx);
        let corner_smoothing = make_num("0", 5.0, Some(0.0), Some(100.0), window, cx);
        let al_gap = make_num("8", 2.0, Some(0.0), Some(256.0), window, cx);
        let al_pad = make_num("16", 2.0, Some(0.0), Some(256.0), window, cx);
        let padding_sides =
            std::array::from_fn(|_| make_num("0", 1.0, Some(0.0), None, window, cx));
        let fill = make("#RRGGBB", window, cx);
        let stroke = make("#RRGGBB", window, cx);
        let stroke_weight = make_num("4", 1.0, Some(0.5), Some(64.0), window, cx);
        let stroke_align_select = cx.new(|cx| {
            SelectState::new(
                studio_stroke_align_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let stroke_cap_start_select = cx.new(|cx| {
            SelectState::new(
                studio_stroke_cap_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let stroke_cap_select = cx.new(|cx| {
            SelectState::new(
                studio_stroke_cap_items(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let stroke_dash = make_num("0", 1.0, Some(0.0), Some(256.0), window, cx);
        let stroke_gap = make_num("0", 1.0, Some(0.0), Some(256.0), window, cx);
        let eff_offset_x = make_num("0", 1.0, Some(-128.0), Some(128.0), window, cx);
        let eff_offset_y = make_num("4", 1.0, Some(-128.0), Some(128.0), window, cx);
        let eff_radius = make_num("8", 1.0, Some(0.0), Some(128.0), window, cx);
        let eff_spread = make_num("0", 1.0, Some(-64.0), Some(64.0), window, cx);
        let eff_alpha = make_num("25", 5.0, Some(0.0), Some(100.0), window, cx);
        let eff_color_hex = make("#000000", window, cx);
        let eff_color_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let text_chars = make("文本内容", window, cx);
        let font_family = make("字体", window, cx);
        let font_select = cx.new(|cx| {
            ComboboxState::new(SearchableVec::new(studio_font_items()), vec![], window, cx)
                .searchable(true)
        });
        let font_weight_select = cx.new(|cx| {
            SelectState::new(
                studio_font_weight_items(),
                Some(IndexPath::new(1)),
                window,
                cx,
            )
        });
        let font_size = make_num("18", 1.0, Some(6.0), Some(256.0), window, cx);
        let line_height = make_num("自动", 1.0, Some(0.1), None, window, cx);
        let line_height_mode = cx.new(|cx| {
            SelectState::new(
                choice_items(&[("auto", "自动"), ("pixels", "px"), ("percent", "%")]),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let letter_spacing = make_num("0", 1.0, Some(-50.0), Some(200.0), window, cx);
        let paragraph_spacing = make_num("0", 2.0, Some(0.0), Some(256.0), window, cx);
        let arc_start = make_num("0", 5.0, Some(0.0), Some(360.0), window, cx);
        let arc_sweep = make_num("100", 5.0, Some(-100.0), Some(100.0), window, cx);
        let arc_inner = make_num("0", 5.0, Some(0.0), Some(99.0), window, cx);
        let point_count = make_num("5", 1.0, Some(3.0), Some(60.0), window, cx);
        let inner_radius = make_num("38.2", 2.0, Some(1.0), Some(100.0), window, cx);
        let scale_factor = make_num("1", 0.1, Some(0.01), Some(100.0), window, cx);
        let page_bg = make("#FFFFFF", window, cx);
        let page_rename = make("输入页面名称", window, cx);
        let fill_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let stroke_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let page_bg_picker = cx.new(|cx| ColorPickerState::new(window, cx));

        let mut subs = Vec::new();
        let bind_choice_prop = |subs: &mut Vec<Subscription>,
                                select: &Entity<SelectState<Vec<StudioChoiceItem>>>,
                                prop_key: &'static str,
                                window: &mut Window,
                                cx: &mut Context<Self>| {
            subs.push(cx.subscribe_in(
                select,
                window,
                move |this, _, ev: &SelectEvent<Vec<StudioChoiceItem>>, window, cx| {
                    if this.syncing_inputs {
                        return;
                    }
                    if let SelectEvent::Confirm(Some(val)) = ev {
                        let val = val.clone();
                        if let Some(node_id) = this
                            .active_tab()
                            .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                        {
                            this.run_inspector_command(
                                "node.set",
                                &json!({"id": node_id, "props": {prop_key: val}}).to_string(),
                                window,
                                cx,
                            );
                        }
                    }
                },
            ));
        };
        bind_choice_prop(&mut subs, &font_weight_select, "fontStyle", window, cx);
        bind_choice_prop(&mut subs, &blend_mode_select, "blend", window, cx);
        bind_choice_prop(&mut subs, &sizing_h_select, "sizingH", window, cx);
        bind_choice_prop(&mut subs, &sizing_v_select, "sizingV", window, cx);
        bind_choice_prop(&mut subs, &stroke_align_select, "strokeAlign", window, cx);
        bind_choice_prop(&mut subs, &stroke_cap_start_select, "startCap", window, cx);
        bind_choice_prop(&mut subs, &stroke_cap_select, "endCap", window, cx);
        for (select, axis) in [(&constraint_h_select, "horizontal"), (&constraint_v_select, "vertical")] {
            subs.push(cx.subscribe_in(
                select,
                window,
                move |this, _, ev: &SelectEvent<Vec<StudioChoiceItem>>, window, cx| {
                    if this.syncing_inputs {
                        return;
                    }
                    if let SelectEvent::Confirm(Some(val)) = ev {
                        let val = val.clone();
                        if let Some(node_id) = this
                            .active_tab()
                            .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                        {
                            this.run_inspector_command(
                                "node.set",
                                &json!({"id": node_id, "props": {"constraints": {axis: val}}}).to_string(),
                                window,
                                cx,
                            );
                        }
                    }
                },
            ));
        }
        subs.push(cx.subscribe_in(
            &font_select,
            window,
            |this, _, ev: &ComboboxEvent<SearchableVec<StudioFontItem>>, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                if let ComboboxEvent::Change(values) = ev {
                    let Some(family) = values.first().cloned() else {
                        return;
                    };
                    if this.tool_defaults_mode().is_some() {
                        this.submit_inspector_props(
                            "fontFamily",
                            json!({"fontFamily": family}),
                            false,
                            window,
                            cx,
                        );
                    } else if let Some(node_id) = this
                        .active_tab()
                        .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                    {
                        this.run_inspector_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"fontFamily": family}}).to_string(),
                            window,
                            cx,
                        );
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &line_height_mode,
            window,
            |this, _, ev: &SelectEvent<Vec<StudioChoiceItem>>, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                if let SelectEvent::Confirm(Some(mode)) = ev {
                    this.change_line_height_mode(mode, window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &opacity_slider,
            window,
            |this, _, ev: &SliderEvent, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                let val = match ev {
                    SliderEvent::Change(val) | SliderEvent::Release(val) => val,
                };
                if !this.inspector_draft.as_ref().is_some_and(|draft| {
                    draft.field == "opacity"
                        && this.active_tab().is_some_and(|tab| {
                            draft.target == inspector_editing::InspectorTarget::from_tab(tab)
                        })
                }) {
                    return;
                }
                if let Some(draft) = &mut this.inspector_draft {
                    draft.dirty = true;
                }
                let pct = val.end().clamp(0.0, 100.0);
                if this.submit_inspector_props(
                    "opacity",
                    json!({"opacity":pct / 100.0}),
                    true,
                    window,
                    cx,
                ) && matches!(ev, SliderEvent::Release(_))
                {
                    this.finish_inspector_draft(window, cx);
                }
            },
        ));
        for (picker, field, prop) in [
            (&fill_picker, "fill", "fill"),
            (&stroke_picker, "stroke", "stroke"),
            (&eff_color_picker, "effect", "effects"),
        ] {
            subs.push(cx.subscribe_in(
                picker,
                window,
                move |this, _, event: &ColorPickerEvent, window, cx| {
                    if this.syncing_inputs {
                        return;
                    }
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        this.begin_inspector_draft(field);
                        if let Some(draft) = &mut this.inspector_draft {
                            draft.dirty = true;
                        }
                        let hex = color.to_hex();
                        if field == "effect" {
                            this.inputs
                                .eff_color_hex
                                .update(cx, |state, cx| state.set_value(hex, window, cx));
                            this.commit_selected_effect(true, window, cx);
                        } else {
                            if field == "fill" {
                                this.last_fill_hex = Some(hex.clone());
                            } else {
                                this.last_stroke_hex = Some(hex.clone());
                            }
                            this.submit_inspector_props(field, json!({prop:hex}), true, window, cx);
                        }
                    }
                },
            ));
            subs.push(
                cx.observe_in(picker, window, move |this, picker, window, cx| {
                    if !this.syncing_inputs
                        && !picker.read(cx).is_open()
                        && this
                            .inspector_draft
                            .as_ref()
                            .is_some_and(|draft| draft.field == field && draft.dirty)
                    {
                        this.finish_inspector_draft(window, cx);
                    }
                }),
            );
        }
        subs.push(cx.subscribe_in(
            &page_bg_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    this.run_inspector_command(
                        "page.setBackground",
                        &json!({"color": hex}).to_string(),
                        window,
                        cx,
                    );
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &page_rename,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_page_rename(window, cx);
                }
            },
        ));
        let bind_commit = |subs: &mut Vec<Subscription>,
                           input: &Entity<InputState>,
                           field: &'static str,
                           live_numeric: bool,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            let edit_input = input.clone();
            subs.push(
                cx.subscribe_in(input, window, move |this, _, ev, window, cx| {
                    if this.syncing_inputs {
                        return;
                    }
                    match ev {
                        InputEvent::Focus => {
                            this.begin_inspector_draft(field);
                        }
                        InputEvent::PressEnter { .. } | InputEvent::Blur => {
                            if edit_input.read(cx).is_composing() {
                                return;
                            }
                            this.commit_inspector_field(field, false, window, cx);
                        }
                        InputEvent::Change => {
                            if edit_input.read(cx).is_composing() {
                                return;
                            }
                            this.begin_inspector_draft(field);
                            if let Some(draft) = &mut this.inspector_draft {
                                draft.dirty = true;
                            }
                            this.field_errors.remove(field);
                            if live_numeric {
                                this.commit_inspector_field(field, true, window, cx);
                            }
                            cx.notify();
                        }
                    }
                }),
            );
        };

        bind_commit(&mut subs, &x, "x", true, window, cx);
        bind_commit(&mut subs, &y, "y", true, window, cx);
        bind_commit(&mut subs, &w, "width", true, window, cx);
        bind_commit(&mut subs, &h, "height", true, window, cx);
        bind_commit(&mut subs, &rotation, "rotation", true, window, cx);
        bind_commit(&mut subs, &opacity, "opacity", true, window, cx);
        bind_commit(&mut subs, &radius, "cornerRadius", true, window, cx);
        bind_commit(&mut subs, &radius_tl, "cornerTL", true, window, cx);
        bind_commit(&mut subs, &radius_tr, "cornerTR", true, window, cx);
        bind_commit(&mut subs, &radius_br, "cornerBR", true, window, cx);
        bind_commit(&mut subs, &radius_bl, "cornerBL", true, window, cx);
        bind_commit(&mut subs, &corner_smoothing, "cornerSmoothing", true, window, cx);
        bind_commit(&mut subs, &al_gap, "alGap", true, window, cx);
        bind_commit(&mut subs, &al_pad, "alPad", true, window, cx);
        for (input, key) in
            padding_sides
                .iter()
                .zip(["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"])
        {
            bind_commit(&mut subs, input, key, true, window, cx);
        }
        bind_commit(&mut subs, &fill, "fill", false, window, cx);
        bind_commit(&mut subs, &stroke, "stroke", false, window, cx);
        bind_commit(&mut subs, &stroke_weight, "strokeWeight", true, window, cx);
        bind_commit(&mut subs, &stroke_dash, "dashes", true, window, cx);
        bind_commit(&mut subs, &stroke_gap, "dashes", true, window, cx);
        bind_commit(&mut subs, &eff_offset_x, "effect", true, window, cx);
        bind_commit(&mut subs, &eff_offset_y, "effect", true, window, cx);
        bind_commit(&mut subs, &eff_radius, "effect", true, window, cx);
        bind_commit(&mut subs, &eff_spread, "effect", true, window, cx);
        bind_commit(&mut subs, &eff_alpha, "effect", true, window, cx);
        bind_commit(&mut subs, &eff_color_hex, "effect", false, window, cx);
        bind_commit(&mut subs, &text_chars, "characters", false, window, cx);
        bind_commit(&mut subs, &font_family, "fontFamily", false, window, cx);
        bind_commit(&mut subs, &font_size, "fontSize", true, window, cx);
        bind_commit(&mut subs, &line_height, "lineHeight", false, window, cx);
        bind_commit(
            &mut subs,
            &letter_spacing,
            "letterSpacing",
            true,
            window,
            cx,
        );
        bind_commit(
            &mut subs,
            &paragraph_spacing,
            "paragraphSpacing",
            true,
            window,
            cx,
        );
        bind_commit(&mut subs, &arc_start, "arcStart", true, window, cx);
        bind_commit(&mut subs, &arc_sweep, "arcSweep", true, window, cx);
        bind_commit(&mut subs, &arc_inner, "arcInner", true, window, cx);
        bind_commit(&mut subs, &point_count, "pointCount", true, window, cx);
        bind_commit(&mut subs, &inner_radius, "innerRadius", true, window, cx);
        subs.push(cx.subscribe_in(
            &scale_factor,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    if let Ok(factor) = state.read(cx).value().trim().parse::<f64>() {
                        this.apply_proportional_scale(factor, window, cx);
                    }
                }
            },
        ));
        bind_commit(&mut subs, &page_bg, "pageBg", false, window, cx);

        InspectorInputs {
            synced_node: None,
            synced_target: None,
            x,
            y,
            w,
            h,
            sizing_h_select,
            sizing_v_select,
            constraint_h_select,
            constraint_v_select,
            rotation,
            opacity,
            opacity_slider,
            blend_mode_select,
            radius,
            radius_tl,
            radius_tr,
            radius_br,
            radius_bl,
            corner_smoothing,
            al_gap,
            al_pad,
            padding_sides,
            fill,
            stroke,
            stroke_weight,
            stroke_align_select,
            stroke_cap_start_select,
            stroke_cap_select,
            stroke_dash,
            stroke_gap,
            eff_offset_x,
            eff_offset_y,
            eff_radius,
            eff_spread,
            eff_alpha,
            eff_color_hex,
            eff_color_picker,
            text_chars,
            font_family,
            font_select,
            font_weight_select,
            font_size,
            line_height,
            line_height_mode,
            letter_spacing,
            paragraph_spacing,
            arc_start,
            arc_sweep,
            arc_inner,
            point_count,
            inner_radius,
            scale_factor,
            page_bg,
            page_rename,
            fill_picker,
            stroke_picker,
            page_bg_picker,
            _subs: subs,
        }
    }

    pub fn open_new_blank_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.next_tab_id;
        let session = match CoreSession::new_named(&format!("画板 {idx}")) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                self.status_message = Some(err);
                Arc::new(CoreSession::new())
            }
        };
        self.push_session_tab(session, window, cx);
    }

    /// 接收极速截图转移过来的活体 `CoreSession`（零重建、保留全部矢量标注与撤销历史）。
    pub fn open_transferred_session(
        &mut self,
        title: String,
        session: Arc<CoreSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !title.trim().is_empty() {
            if let Err(err) =
                session.run_command("file.rename", &json!({"name": title}).to_string())
            {
                tracing::debug!("重命名转入截图标签忽略：{err}");
            }
        }
        self.push_session_tab(session, window, cx);
        self.status_message = Some("已从极速截图无缝转入画板".into());
        cx.notify();
    }

    /// 从原生贴图右键或外部 PNG 路径打开新工作台标签。
    pub fn open_image_path(
        &mut self,
        title: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path_background(path, Some(title), window, cx);
    }

    pub fn open_figcraft_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path_background(path, None, window, cx);
    }

    fn open_path_background(
        &mut self,
        path: PathBuf,
        image_title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::info("画板正在处理文件，请稍候"), cx);
            return;
        }
        self.busy_op = Some(StudioBusyOp::Open);
        self.status_message = Some("正在打开文件…".into());
        let scale = window.scale_factor();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let session = if let Some(title) = image_title {
                        let (session, _) = CoreSession::open_image_file(&path, scale)?;
                        if !title.trim().is_empty() {
                            session
                                .run_command("file.rename", &json!({"name": title}).to_string())?;
                        }
                        session
                    } else {
                        CoreSession::open_file(&path)?
                    };
                    Ok::<_, String>(Arc::new(session))
                })
                .await;
            if let Err(err) = this.update_in(cx, |shell, window, cx| {
                shell.busy_op = None;
                match result {
                    Ok(session) => {
                        shell.services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Application,
                            "画板已打开文件",
                        );
                        shell.push_session_tab(session, window, cx);
                        shell.status_message = Some("文件已打开".into());
                    }
                    Err(err) => {
                        shell.services.record_log(
                            storage::runtime_logs::LogLevel::Error,
                            storage::runtime_logs::LogSource::Application,
                            format!("画板打开文件失败：{err}"),
                        );
                        shell.status_message = Some(format!("打开失败：{err}"));
                        window.push_notification(Notification::error(err), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("打开文件时工作台已关闭：{err}");
            }
        })
        .detach();
    }

    fn push_session_tab(
        &mut self,
        session: Arc<CoreSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let overview = session.document_overview().unwrap_or_else(|e| {
            self.status_message = Some(e);
            empty_overview()
        });
        let page_bg_user_customized = overview.file_path.is_some();
        let session_port: Arc<dyn SessionPort> = session.clone();
        let fallback_backdrop = derive_studio_canvas_backdrop_rgb(
            cx.theme().is_dark(),
            hsla_to_rgb_u32(cx.theme().sidebar),
            hsla_to_rgb_u32(cx.theme().muted),
            hsla_to_rgb_u32(cx.theme().background),
        );
        let initial_bg = if page_bg_user_customized {
            RenderBackground::PageDefault
        } else {
            RenderBackground::SolidRgba8(rgb_u32_to_rgba8(fallback_backdrop))
        };
        let canvas = cx.new(|cx| {
            FigCanvasView::new(CanvasMode::Studio, session_port, None, window, cx)
                .with_background(initial_bg)
                .with_fallback_backdrop_rgb(fallback_backdrop)
        });
        let canvas_sub =
            cx.subscribe_in(&canvas, window, move |this, _, ev, window, cx| match ev {
                CanvasViewEvent::ContextMenuRequested { world_pos, .. } => {
                    this.last_context_world_pos = Some(*world_pos);
                }
                CanvasViewEvent::CanvasLeftDown { .. } => {
                    if this.inline_text.is_some() && !this.inline_text_input.read(cx).is_composing()
                    {
                        this.commit_inline_text(window, cx);
                    }
                }
                CanvasViewEvent::TextEditRequested {
                    world_pos,
                    existing,
                    ..
                } => {
                    this.begin_inline_text(tab_id, *world_pos, existing.clone(), window, cx);
                }
                CanvasViewEvent::DocumentChanged | CanvasViewEvent::ViewportChanged { .. } => {
                    let mut newly_created_id = None;
                    if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == tab_id) {
                        let prev_ids: HashSet<u64> =
                            tab.overview.layers.iter().map(|l| l.id).collect();
                        match tab.session.document_overview() {
                            Ok(overview) => {
                                if let Some(insp) = &overview.inspector {
                                    if !prev_ids.contains(&insp.node_id) {
                                        newly_created_id = Some(insp.node_id);
                                    }
                                }
                                tab.overview = overview;
                            }
                            Err(err) => this.status_message = Some(err),
                        }
                    }
                    if let Some(node_id) = newly_created_id {
                        let mut props = serde_json::Map::new();
                        if let Some(fill) = this.last_fill_hex.clone() {
                            props.insert("fill".into(), serde_json::Value::String(fill));
                        }
                        if let Some(stroke) = this.last_stroke_hex.clone() {
                            props.insert("stroke".into(), serde_json::Value::String(stroke));
                        }
                        if !props.is_empty() {
                            this.run_active_command(
                                "node.set",
                                &json!({"id": node_id, "props": props}).to_string(),
                                window,
                                cx,
                            );
                        }
                    }
                    if this.active_tab().is_some_and(|tab| tab.id == tab_id) {
                        this.sync_inspector_inputs(window, cx);
                    }
                    cx.notify();
                }
                CanvasViewEvent::Pointer { .. } | CanvasViewEvent::FrameCommitted => {}
            });
        self.tabs.push(StudioTab {
            id: tab_id,
            session,
            canvas,
            overview,
            page_bg_user_customized,
            collapsed_layers: HashSet::new(),
            _canvas_sub: canvas_sub,
        });
        self.active_tab = self.tabs.len() - 1;
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    pub fn save_all_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::warning("请等待文件操作完成"), cx);
            return;
        }
        for tab in &self.tabs {
            match tab.session.document_overview() {
                Ok(overview) if overview.dirty => {
                    let id = tab.id;
                    self.quit_after_save = true;
                    self.save_tab(id, false, window, cx);
                    return;
                }
                Ok(_) => {}
                Err(err) => {
                    window.push_notification(Notification::error(err), cx);
                    return;
                }
            }
        }
        self.services.router.confirm_quit();
    }

    pub fn file_operation_busy(&self) -> bool {
        self.busy_op.is_some()
    }

    pub fn has_pending_work(&self) -> bool {
        self.busy_op.is_some()
            || self
                .tabs
                .iter()
                .any(|tab| tab.session.document_overview().map_or(true, |ov| ov.dirty))
    }

    fn close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::info("文件操作进行中，请稍候再关闭"), cx);
            return;
        }
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let id = tab.id;
        let dirty = match tab.session.document_overview() {
            Ok(ov) => ov.dirty,
            Err(err) => {
                window.push_notification(Notification::error(err), cx);
                return;
            }
        };
        if !dirty {
            self.remove_tab(id, window, cx);
            return;
        }
        let entity = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let save_entity = entity.clone();
            let discard_entity = entity.clone();
            alert
                .title("文档尚未保存")
                .description("保存修改后关闭，或放弃修改；取消将保留此文档。")
                .footer(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("close-save")
                                .primary()
                                .label("保存并关闭")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    save_entity.update(cx, |shell, cx| {
                                        shell.save_tab(id, true, window, cx)
                                    });
                                }),
                        )
                        .child(
                            Button::new("close-discard")
                                .danger()
                                .label("放弃修改")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    discard_entity
                                        .update(cx, |shell, cx| shell.remove_tab(id, window, cx));
                                }),
                        )
                        .child(
                            Button::new("close-cancel")
                                .label("取消")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

    fn remove_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let active_id = self.active_tab().map(|t| t.id);
        let Some(idx) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.open_new_blank_tab(window, cx);
            return;
        }
        self.active_tab = remaining_active_index(
            &self.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
            active_id,
            idx,
        );
        self.refresh_active_overview(window, cx);
    }

    fn active_tab(&self) -> Option<&StudioTab> {
        self.tabs.get(self.active_tab)
    }

    fn run_active_command(
        &mut self,
        cmd_id: &str,
        params_json: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_op.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        match tab.session.run_command(cmd_id, params_json) {
            Ok(()) => {
                if cmd_id == "page.setBackground" {
                    tab.page_bg_user_customized = true;
                }
                self.status_message = None;
                let canvas = tab.canvas.clone();
                let customized = tab.page_bg_user_customized;
                canvas.update(cx, |c, cx| {
                    if customized {
                        c.set_background(RenderBackground::PageDefault, cx);
                    }
                    c.notify_document_changed(cx);
                });
                self.refresh_active_overview(window, cx);
            }
            Err(err) => {
                self.status_message = Some(format!("命令 {cmd_id} 失败：{err}"));
                cx.notify();
            }
        }
    }

    fn refresh_active_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            match tab.session.document_overview() {
                Ok(ov) => tab.overview = ov,
                Err(err) => self.status_message = Some(err),
            }
        }
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn sync_inspector_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let target = inspector_editing::InspectorTarget::from_tab(tab);
        let target_changed = self.inputs.synced_target.as_ref() != Some(&target);
        self.inputs.synced_target = Some(target);
        if target_changed {
            for picker in [
                &self.inputs.fill_picker,
                &self.inputs.stroke_picker,
                &self.inputs.eff_color_picker,
                &self.inputs.page_bg_picker,
            ] {
                picker.update(cx, |state, cx| state.set_open(false, cx));
            }
            self.inspector_draft = None;
            self.field_errors.clear();
            self.aspect_locked = false;
        }
        self.syncing_inputs = true;
        let page_bg = tab.overview.page_background_hex.clone();
        if target_changed {
            self.inputs
                .page_bg
                .update(cx, |state, cx| state.set_value(page_bg.clone(), window, cx));
        } else if !self.field_errors.contains_key("pageBg") {
            set_input_if_unfocused(&self.inputs.page_bg, &page_bg, window, cx);
        }
        sync_color_picker_from_hex(&self.inputs.page_bg_picker, Some(&page_bg), window, cx);

        let Some(insp) = tab.overview.inspector.clone() else {
            self.inputs.synced_node = None;
            self.syncing_inputs = false;
            return;
        };
        let node_changed = target_changed || self.inputs.synced_node != Some(insp.node_id);
        if node_changed {
            self.inspector_error = None;
            self.field_errors.clear();
            self.selected_effect_idx = if insp.effects.is_empty() {
                None
            } else {
                Some(0)
            };
        } else if insp.effects.is_empty() {
            self.selected_effect_idx = None;
        } else if let Some(idx) = self.selected_effect_idx {
            if idx >= insp.effects.len() {
                self.selected_effect_idx = Some(insp.effects.len() - 1);
            }
        } else {
            self.selected_effect_idx = Some(0);
        }
        self.inputs.synced_node = Some(insp.node_id);

        let snapshot_for_mixed = insp.clone();
        let protected: Vec<_> = self
            .inputs
            .property_inputs()
            .into_iter()
            .filter(|(key, _)| {
                self.field_errors.contains_key(match *key {
                    "gap" => "alGap",
                    "padding" => "alPad",
                    key => key,
                })
            })
            .map(|(_, input)| input)
            .collect();
        let set_val = |entity: &Entity<InputState>,
                       text: String,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
            if !node_changed && protected.contains(entity) {
                return;
            }
            if node_changed || !entity.focus_handle(cx).is_focused(window) {
                entity.update(cx, |state, cx| {
                    if state.value().as_ref() != text.as_str() {
                        state.set_value(text, window, cx);
                    }
                });
            }
        };

        set_val(&self.inputs.x, format!("{:.1}", insp.x), window, cx);
        set_val(&self.inputs.y, format!("{:.1}", insp.y), window, cx);
        set_val(&self.inputs.w, format!("{:.1}", insp.width), window, cx);
        set_val(&self.inputs.h, format!("{:.1}", insp.height), window, cx);
        set_val(
            &self.inputs.rotation,
            format!("{:.1}", insp.rotation),
            window,
            cx,
        );
        set_val(
            &self.inputs.opacity,
            format!("{:.0}", (insp.opacity * 100.0).round()),
            window,
            cx,
        );
        let opacity_pct = (insp.opacity * 100.0).clamp(0.0, 100.0) as f32;
        self.inputs.opacity_slider.update(cx, |s, cx| {
            s.set_value(opacity_pct, window, cx);
        });
        set_val(
            &self.inputs.radius,
            format!("{:.1}", insp.corner_radius),
            window,
            cx,
        );
        set_val(
            &self.inputs.radius_tl,
            format!("{:.1}", insp.corner_radii[0]),
            window,
            cx,
        );
        set_val(
            &self.inputs.radius_tr,
            format!("{:.1}", insp.corner_radii[1]),
            window,
            cx,
        );
        set_val(
            &self.inputs.radius_br,
            format!("{:.1}", insp.corner_radii[2]),
            window,
            cx,
        );
        set_val(
            &self.inputs.radius_bl,
            format!("{:.1}", insp.corner_radii[3]),
            window,
            cx,
        );
        set_val(
            &self.inputs.corner_smoothing,
            format!("{:.0}", (insp.corner_smoothing * 100.0).round()),
            window,
            cx,
        );
        if node_changed {
            self.blend_open = !matches!(insp.blend_mode.as_str(), "Pass through" | "Normal");
        }
        self.inputs.blend_mode_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.blend_mode, window, cx);
        });
        if let Some(al) = &insp.auto_layout {
            set_val(&self.inputs.al_gap, format!("{:.1}", al.gap), window, cx);
            if node_changed {
                self.padding_linked = al.padding.iter().all(|v| (*v - al.padding[0]).abs() < 1e-6);
            }
            for (input, value) in self.inputs.padding_sides.iter().zip(al.padding) {
                set_val(input, format!("{value:.1}"), window, cx);
            }
            set_val(
                &self.inputs.al_pad,
                format!("{:.1}", al.padding[0]),
                window,
                cx,
            );
        }
        let fill_hex = insp.fill_hex.unwrap_or_default();
        let stroke_hex = insp.stroke_hex.unwrap_or_default();
        set_val(&self.inputs.fill, fill_hex.clone(), window, cx);
        sync_color_picker_from_hex(
            &self.inputs.fill_picker,
            (!fill_hex.trim().is_empty()).then_some(fill_hex.as_str()),
            window,
            cx,
        );
        set_val(&self.inputs.stroke, stroke_hex.clone(), window, cx);
        sync_color_picker_from_hex(
            &self.inputs.stroke_picker,
            (!stroke_hex.trim().is_empty()).then_some(stroke_hex.as_str()),
            window,
            cx,
        );
        set_val(
            &self.inputs.stroke_weight,
            format!("{:.1}", insp.stroke_weight),
            window,
            cx,
        );
        set_val(
            &self.inputs.stroke_dash,
            format!("{:.1}", insp.stroke_dash),
            window,
            cx,
        );
        set_val(
            &self.inputs.stroke_gap,
            format!("{:.1}", insp.stroke_gap),
            window,
            cx,
        );
        self.inputs.sizing_h_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.sizing_h, window, cx);
        });
        self.inputs.sizing_v_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.sizing_v, window, cx);
        });
        self.inputs.constraint_h_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.constraint_h, window, cx);
        });
        self.inputs.constraint_v_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.constraint_v, window, cx);
        });
        self.inputs.stroke_align_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.stroke_align, window, cx);
        });
        self.inputs.stroke_cap_start_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.stroke_cap_start, window, cx);
        });
        self.inputs.stroke_cap_select.update(cx, |sel, cx| {
            sel.set_selected_value(&insp.stroke_cap, window, cx);
        });
        if let Some(eff) = self
            .selected_effect_idx
            .and_then(|idx| insp.effects.get(idx))
        {
            self.sync_selected_effect_inputs(eff, node_changed, window, cx);
        }
        if let Some(text) = insp.text {
            set_val(&self.inputs.text_chars, text.characters, window, cx);
            set_val(
                &self.inputs.font_family,
                text.font_family.clone(),
                window,
                cx,
            );
            if node_changed
                || self.inputs.font_select.read(cx).selected_value().as_deref()
                    != Some(text.font_family.as_str())
            {
                self.inputs.font_select.update(cx, |sel, cx| {
                    let mut items = studio_font_items();
                    if !items.iter().any(|item| item.family == text.font_family) {
                        items.push(StudioFontItem {
                            family: text.font_family.clone(),
                            label: format!("{}（文档字体）", text.font_family).into(),
                        });
                    }
                    sel.set_items(SearchableVec::new(items), window, cx);
                    sel.set_selected_values(&[text.font_family.clone()], window, cx);
                });
            }
            self.inputs.font_weight_select.update(cx, |sel, cx| {
                let mut items = studio_font_weight_items();
                if !items.iter().any(|item| item.value == text.font_style) {
                    items.push(StudioChoiceItem {
                        value: text.font_style.clone(),
                        label: format!("{}（文档字重）", text.font_style).into(),
                    });
                }
                sel.set_items(items, window, cx);
                sel.set_selected_value(&text.font_style, window, cx);
            });
            set_val(
                &self.inputs.font_size,
                format!("{:.0}", text.font_size.round()),
                window,
                cx,
            );
            self.inputs.line_height_mode.update(cx, |sel, cx| {
                sel.set_selected_value(&text.line_height_mode, window, cx)
            });
            set_val(
                &self.inputs.line_height,
                text.line_height_value
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_default(),
                window,
                cx,
            );
            set_val(
                &self.inputs.letter_spacing,
                format!("{:.0}", text.letter_spacing_percent.round()),
                window,
                cx,
            );
            set_val(
                &self.inputs.paragraph_spacing,
                format!("{:.0}", text.paragraph_spacing.round()),
                window,
                cx,
            );
        }
        if let Some(arc) = &insp.ellipse_arc {
            set_val(&self.inputs.arc_start, format!("{:.1}", arc.start_deg), window, cx);
            set_val(&self.inputs.arc_sweep, format!("{:.1}", arc.sweep_pct), window, cx);
            set_val(&self.inputs.arc_inner, format!("{:.1}", arc.inner_pct), window, cx);
        }
        if let Some(ps) = &insp.polygon_star {
            set_val(&self.inputs.point_count, format!("{}", ps.point_count), window, cx);
            if let Some(ratio) = ps.inner_ratio_pct {
                set_val(&self.inputs.inner_radius, format!("{ratio:.1}"), window, cx);
            }
        }
        self.sync_inspector_mixed(&snapshot_for_mixed, node_changed, window, cx);
        self.syncing_inputs = false;
    }

    fn sync_selected_effect_inputs(
        &mut self,
        eff: &EffectItemSnapshot,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev = self.syncing_inputs;
        self.syncing_inputs = true;
        if !force && self.field_errors.contains_key("effect") {
            return;
        }
        let set_val = |entity: &Entity<InputState>,
                       text: String,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
            if force || !entity.focus_handle(cx).is_focused(window) {
                entity.update(cx, |state, cx| {
                    if state.value().as_ref() != text.as_str() {
                        state.set_value(text, window, cx);
                    }
                });
            }
        };
        set_val(
            &self.inputs.eff_offset_x,
            format!("{:.1}", eff.offset_x),
            window,
            cx,
        );
        set_val(
            &self.inputs.eff_offset_y,
            format!("{:.1}", eff.offset_y),
            window,
            cx,
        );
        set_val(
            &self.inputs.eff_radius,
            format!("{:.1}", eff.radius),
            window,
            cx,
        );
        set_val(
            &self.inputs.eff_spread,
            format!("{:.1}", eff.spread),
            window,
            cx,
        );
        set_val(
            &self.inputs.eff_alpha,
            format!("{:.0}", (eff.color_alpha * 100.0).round()),
            window,
            cx,
        );
        let hex = eff.color_hex.clone().unwrap_or_else(|| "#000000".into());
        set_val(&self.inputs.eff_color_hex, hex.clone(), window, cx);
        sync_color_picker_from_hex(
            &self.inputs.eff_color_picker,
            Some(hex.as_str()),
            window,
            cx,
        );
        self.syncing_inputs = prev;
    }

    fn begin_page_rename(
        &mut self,
        page_id: u64,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming_page_id = Some(page_id);
        self.inputs.page_rename.update(cx, |input, cx| {
            input.set_value(name.to_string(), window, cx);
        });
        let focus = self.inputs.page_rename.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn commit_page_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page_id) = self.renaming_page_id.take() else {
            return;
        };
        let name = self.inputs.page_rename.read(cx).value().trim().to_string();
        if !name.is_empty() {
            self.run_active_command(
                "page.rename",
                &json!({"id": page_id, "name": name}).to_string(),
                window,
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn toggle_layer_collapse(&mut self, layer_id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if !tab.collapsed_layers.remove(&layer_id) {
                tab.collapsed_layers.insert(layer_id);
            }
            cx.notify();
        }
    }

    fn add_effect_kind(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(insp) = self.active_tab().and_then(|t| t.overview.inspector.clone()) else {
            return;
        };
        let next_idx = insp.effects.len();
        self.selected_effect_idx = Some(next_idx);
        self.run_active_command(
            "effect.add",
            &json!({"ids": [insp.node_id], "type": kind}).to_string(),
            window,
            cx,
        );
    }

    fn toggle_effect_visibility(
        &mut self,
        node_id: u64,
        eff: &EffectItemSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let payload = build_effect_json(
            &eff.kind,
            !eff.visible,
            eff.offset_x,
            eff.offset_y,
            eff.radius,
            eff.spread,
            eff.color_hex.as_deref(),
            eff.color_alpha,
        );
        self.run_active_command(
            "effect.set",
            &json!({"ids": [node_id], "index": eff.index, "effect": payload}).to_string(),
            window,
            cx,
        );
    }

    fn remove_effect_at(
        &mut self,
        node_id: u64,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inspector_draft = None;
        if self.selected_effect_idx == Some(index) {
            self.selected_effect_idx = index.checked_sub(1);
        }
        self.run_active_command(
            "effect.remove",
            &json!({"ids": [node_id], "index": index}).to_string(),
            window,
            cx,
        );
    }

    fn commit_selected_effect(
        &mut self,
        silent_invalid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(insp) = self.active_tab().and_then(|t| t.overview.inspector.clone()) else {
            return;
        };
        let Some(idx) = self.selected_effect_idx else {
            return;
        };
        let Some(eff) = insp.effects.get(idx).cloned() else {
            return;
        };
        let read_f64 = |ent: &Entity<InputState>, cx: &Context<Self>| {
            ent.read(cx)
                .value()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        };
        let Some(radius) = read_f64(&self.inputs.eff_radius, cx).filter(|v| *v >= 0.0) else {
            if !silent_invalid {
                self.field_errors
                    .insert("effect".into(), "模糊半径必须是非负数".into());
                cx.notify();
            }
            return;
        };
        let (ox, oy, spread, alpha, hex) = if matches!(eff.kind.as_str(), "dropShadow" | "innerShadow") {
            let Some(ox) = read_f64(&self.inputs.eff_offset_x, cx) else {
                if !silent_invalid {
                    self.field_errors
                        .insert("effect".into(), "阴影偏移 X 必须是有效数值".into());
                    cx.notify();
                }
                return;
            };
            let Some(oy) = read_f64(&self.inputs.eff_offset_y, cx) else {
                if !silent_invalid {
                    self.field_errors
                        .insert("effect".into(), "阴影偏移 Y 必须是有效数值".into());
                    cx.notify();
                }
                return;
            };
            let Some(spread) = read_f64(&self.inputs.eff_spread, cx) else {
                if !silent_invalid {
                    self.field_errors
                        .insert("effect".into(), "阴影扩展必须是有效数值".into());
                    cx.notify();
                }
                return;
            };
            let Some(alpha_pct) = read_f64(&self.inputs.eff_alpha, cx).filter(|v| (0.0..=100.0).contains(v)) else {
                if !silent_invalid {
                    self.field_errors
                        .insert("effect".into(), "阴影不透明度必须在 0–100 之间".into());
                    cx.notify();
                }
                return;
            };
            let raw_hex = self
                .inputs
                .eff_color_hex
                .read(cx)
                .value()
                .trim()
                .to_string();
            if Hsla::parse_hex(&raw_hex).is_err() {
                self.field_errors
                    .insert("effect".into(), "请输入有效的阴影 HEX 颜色".into());
                cx.notify();
                return;
            }
            (ox, oy, spread, (alpha_pct / 100.0) as f32, Some(raw_hex))
        } else {
            (0.0, 0.0, eff.spread, eff.color_alpha, None)
        };
        let payload = build_effect_json(
            &eff.kind,
            eff.visible,
            ox,
            oy,
            radius.max(0.0),
            spread,
            hex.as_deref().or(eff.color_hex.as_deref()),
            alpha,
        );
        let mut effects: Vec<_> = insp
            .effects
            .iter()
            .map(|effect| {
                build_effect_json(
                    &effect.kind,
                    effect.visible,
                    effect.offset_x,
                    effect.offset_y,
                    effect.radius,
                    effect.spread,
                    effect.color_hex.as_deref(),
                    effect.color_alpha,
                )
            })
            .collect();
        effects[idx] = payload;
        if self.submit_inspector_props("effect", json!({"effects":effects}), true, window, cx)
            && !silent_invalid
        {
            self.finish_inspector_draft(window, cx);
        }
    }

    fn commit_inspector_field(
        &mut self,
        field: &str,
        silent_invalid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.inspector_draft_is_current(field) {
            return;
        }
        if field == "pageBg" {
            let val = self.inputs.page_bg.read(cx).value().to_string();
            if Hsla::parse_hex(val.trim()).is_ok() {
                self.inspector_draft = None;
                self.field_errors.remove(field);
                self.run_active_command(
                    "page.setBackground",
                    &json!({"color": val.trim()}).to_string(),
                    window,
                    cx,
                );
            } else {
                self.field_errors
                    .insert(field.into(), inspector::field_error_message(field).into());
                cx.notify();
            }
            return;
        }
        if field == "effect" {
            self.commit_selected_effect(silent_invalid, window, cx);
            return;
        }
        if self
            .active_tab()
            .and_then(|t| t.overview.inspector.as_ref())
            .is_none()
        {
            return;
        }
        let read_f64 = |ent: &Entity<InputState>, cx: &Context<Self>| {
            ent.read(cx)
                .value()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        };

        let props = match field {
            "x" => read_f64(&self.inputs.x, cx).map(|v| json!({"x": v})),
            "y" => read_f64(&self.inputs.y, cx).map(|v| json!({"y": v})),
            "width" => read_f64(&self.inputs.w, cx)
                .filter(|v| *v > 0.0)
                .map(|v| json!({"width":v})),
            "height" => read_f64(&self.inputs.h, cx)
                .filter(|v| *v > 0.0)
                .map(|v| json!({"height":v})),
            "rotation" => read_f64(&self.inputs.rotation, cx).map(|v| json!({"rotation": v})),
            "opacity" => read_f64(&self.inputs.opacity, cx)
                .filter(|v| (0.0..=100.0).contains(v))
                .map(|v| json!({"opacity": v / 100.0})),
            "cornerRadius" => read_f64(&self.inputs.radius, cx)
                .filter(|v| *v >= 0.0)
                .map(|v| json!({"cornerRadius": v})),
            "cornerTL" | "cornerTR" | "cornerBR" | "cornerBL" => {
                let index = ["cornerTL", "cornerTR", "cornerBR", "cornerBL"]
                    .iter()
                    .position(|key| *key == field)
                    .unwrap_or(0);
                let input = [
                    &self.inputs.radius_tl,
                    &self.inputs.radius_tr,
                    &self.inputs.radius_br,
                    &self.inputs.radius_bl,
                ][index];
                read_f64(input, cx)
                    .filter(|v| *v >= 0.0)
                    .map(|v| json!({"cornerRadius":v}))
            }
            "cornerRadii" => {
                let tl = read_f64(&self.inputs.radius_tl, cx).map(|v| v.max(0.0));
                let tr = read_f64(&self.inputs.radius_tr, cx).map(|v| v.max(0.0));
                let br = read_f64(&self.inputs.radius_br, cx).map(|v| v.max(0.0));
                let bl = read_f64(&self.inputs.radius_bl, cx).map(|v| v.max(0.0));
                match (tl, tr, br, bl) {
                    (Some(a), Some(b), Some(c), Some(d)) => {
                        Some(json!({"cornerRadius": [a, b, c, d]}))
                    }
                    _ => None,
                }
            }
            "cornerSmoothing" => read_f64(&self.inputs.corner_smoothing, cx)
                .filter(|v| (0.0..=100.0).contains(v))
                .map(|v| json!({"cornerSmoothing": v / 100.0})),
            "alGap" => read_f64(&self.inputs.al_gap, cx)
                .filter(|v| *v >= 0.0)
                .map(|v| json!({"gap": v})),
            "alPad" => read_f64(&self.inputs.al_pad, cx)
                .filter(|v| *v >= 0.0)
                .map(|v| json!({"padding": v})),
            "paddingTop" | "paddingRight" | "paddingBottom" | "paddingLeft" => {
                let idx = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"]
                    .iter()
                    .position(|k| *k == field)
                    .unwrap_or(0);
                read_f64(&self.inputs.padding_sides[idx], cx)
                    .filter(|v| *v >= 0.0)
                    .map(|v| json!({field: v}))
            }
            "fill" => {
                let s = self.inputs.fill.read(cx).value().trim().to_string();
                if s.is_empty() {
                    Some(json!({"fill":"none"}))
                } else if Hsla::parse_hex(&s).is_ok() {
                    Some(json!({"fill":s}))
                } else {
                    None
                }
            }
            "stroke" => {
                let s = self.inputs.stroke.read(cx).value().trim().to_string();
                if s.is_empty() {
                    Some(json!({"stroke":"none"}))
                } else if Hsla::parse_hex(&s).is_ok() {
                    Some(json!({"stroke":s}))
                } else {
                    None
                }
            }
            "strokeWeight" => read_f64(&self.inputs.stroke_weight, cx)
                .filter(|v| *v > 0.0)
                .map(|v| json!({"strokeWeight": v.clamp(0.5, 64.0)})),
            "dashes" => {
                let dash = read_f64(&self.inputs.stroke_dash, cx).filter(|v| *v >= 0.0);
                let gap = read_f64(&self.inputs.stroke_gap, cx).filter(|v| *v >= 0.0);
                match (dash, gap) {
                    (Some(d), Some(g)) if d <= 0.0 && g <= 0.0 => Some(json!({"dashes": []})),
                    (Some(d), Some(g)) => Some(json!({"dashes": [d.max(0.5), g.max(0.5)]})),
                    _ => None,
                }
            }
            "characters" => {
                let s = self.inputs.text_chars.read(cx).value().to_string();
                Some(json!({"characters": s}))
            }
            "fontFamily" => {
                let s = self.inputs.font_family.read(cx).value().trim().to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(json!({"fontFamily": s}))
                }
            }
            "fontSize" => read_f64(&self.inputs.font_size, cx)
                .filter(|v| *v >= 1.0)
                .map(|v| json!({"fontSize": v})),
            "lineHeight" => {
                let mode = self
                    .inputs
                    .line_height_mode
                    .read(cx)
                    .selected_value()
                    .map(String::as_str)
                    .unwrap_or("auto");
                let raw = self.inputs.line_height.read(cx).value().to_string();
                let value = if mode == "auto" {
                    Some(json!("auto"))
                } else if mode == "percent" {
                    parse_line_height_prop(&format!("{raw}%"))
                } else {
                    parse_line_height_prop(&raw)
                };
                value.map(|v| json!({"lineHeight": v}))
            }
            "letterSpacing" => read_f64(&self.inputs.letter_spacing, cx)
                .map(|v| json!({"letterSpacing": format!("{v}%")})),
            "paragraphSpacing" => read_f64(&self.inputs.paragraph_spacing, cx)
                .map(|v| json!({"paragraphSpacing": v.max(0.0)})),
            "arcStart" => read_f64(&self.inputs.arc_start, cx)
                .map(|v| json!({"arcStart": v.clamp(0.0, 360.0)})),
            "arcSweep" => read_f64(&self.inputs.arc_sweep, cx)
                .map(|v| json!({"arcSweep": v.clamp(-100.0, 100.0) * 3.6})),
            "arcInner" => read_f64(&self.inputs.arc_inner, cx)
                .map(|v| json!({"arcInner": (v / 100.0).clamp(0.0, 0.99)})),
            "pointCount" => read_f64(&self.inputs.point_count, cx)
                .map(|v| json!({"pointCount": v.round().clamp(3.0, 60.0) as u32})),
            "innerRadius" => read_f64(&self.inputs.inner_radius, cx)
                .map(|v| json!({"innerRadius": (v / 100.0).clamp(0.01, 1.0)})),
            _ => None,
        };

        if let Some(props) = props {
            let continuous = !matches!(
                field,
                "fill" | "stroke" | "characters" | "fontFamily" | "lineHeight"
            );
            if self.submit_inspector_props(field, props, continuous, window, cx) && !silent_invalid
            {
                if continuous {
                    self.finish_inspector_draft(window, cx);
                } else {
                    self.inspector_draft = None;
                }
            }
        } else if !silent_invalid {
            self.field_errors
                .insert(field.into(), inspector::field_error_message(field).into());
            cx.notify();
        }
    }

    fn prompt_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            return;
        }
        self.busy_op = Some(StudioBusyOp::Open);
        self.status_message = Some("请选择要打开的文件…".into());
        cx.notify();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开 .figcraft / .svg / 图片".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match rx.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(err)) => Err(err.to_string()),
                Err(err) => Err(err.to_string()),
            };
            if let Err(err) = this.update_in(cx, |shell, window, cx| {
                shell.busy_op = None;
                match result {
                    Ok(Some(path)) => shell.open_figcraft_path(path, window, cx),
                    Ok(None) => shell.status_message = Some("已取消打开".into()),
                    Err(err) => {
                        shell.status_message = Some(format!("选择文件失败：{err}"));
                        window.push_notification(Notification::error(err), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("打开文件回调时工作台已关闭：{err}");
            }
        })
        .detach();
    }

    fn prompt_save_figcraft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_tab().map(|t| t.id) {
            self.save_tab(id, false, window, cx);
        }
    }

    fn save_tab(
        &mut self,
        id: u64,
        close_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::info("文件操作进行中，请稍候"), cx);
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
            return;
        };
        let session = tab.session.clone();
        let existing = tab.overview.file_path.clone();
        let suggested = format!("{}.figcraft", tab.overview.title);
        let dir = self.services.current_save_dir();
        let prompt = if existing.is_none() {
            Some(cx.prompt_for_new_path(&dir, Some(&suggested)))
        } else {
            None
        };
        self.busy_op = Some(StudioBusyOp::Save);
        self.status_message = Some("正在保存文档…".into());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let target = if let Some(rx) = prompt {
                match rx.await {
                    Ok(Ok(path)) => Ok(path),
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            } else {
                Ok(existing)
            };
            let result = match target {
                Ok(Some(path)) => Some(
                    cx.background_executor()
                        .spawn(async move { session.save_figcraft(Some(&path)) })
                        .await,
                ),
                Ok(None) => None,
                Err(err) => Some(Err(err)),
            };
            if let Err(err) = this.update_in(cx, |shell, window, cx| {
                shell.busy_op = None;
                let continue_exit = shell.quit_after_save;
                shell.quit_after_save = false;
                let saved_successfully = matches!(&result, Some(Ok(_)));
                match result {
                    Some(Ok(path)) => {
                        if let Some(tab) = shell.tabs.iter_mut().find(|t| t.id == id) {
                            match tab.session.document_overview() {
                                Ok(ov) => tab.overview = ov,
                                Err(err) => {
                                    window.push_notification(Notification::error(err), cx);
                                    return;
                                }
                            }
                        }
                        shell.status_message = Some(format!("已保存：{}", path.display()));
                        if close_after {
                            if shell
                                .tabs
                                .iter()
                                .find(|t| t.id == id)
                                .is_some_and(|t| !t.overview.dirty)
                            {
                                shell.remove_tab(id, window, cx);
                            } else {
                                window.push_notification(
                                    Notification::warning("保存期间文档又有修改，已保留标签"),
                                    cx,
                                );
                            }
                        }
                    }
                    Some(Err(err)) => {
                        shell.status_message = Some(format!("保存失败：{err}；可重试"));
                        window.push_notification(Notification::error(err), cx);
                    }
                    None => shell.status_message = Some("已取消保存，文档仍保留".into()),
                }
                shell.sync_inspector_inputs(window, cx);
                cx.notify();
                if continue_exit && saved_successfully {
                    if shell
                        .tabs
                        .iter()
                        .find(|tab| tab.id == id)
                        .is_some_and(|tab| !tab.overview.dirty)
                    {
                        shell.save_all_and_quit(window, cx);
                    } else {
                        window.push_notification(
                            Notification::warning("保存期间文档有新修改，已取消退出"),
                            cx,
                        );
                    }
                }
            }) {
                tracing::debug!("保存回调时工作台已关闭：{err}");
            }
        })
        .detach();
    }

    fn prompt_import_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let session = tab.session.clone();
        let canvas = tab.canvas.clone();
        let id = tab.id;
        self.busy_op = Some(StudioBusyOp::Import);
        self.status_message = Some("正在导入…".into());
        cx.notify();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("导入可编辑 .svg 或图片".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let import_path = path.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move { session.import_svg(&import_path) })
                        .await;
                    if let Err(err) = this.update_in(cx, |shell, window, cx| match res {
                        Ok(()) => {
                            canvas.update(cx, |c, cx| c.notify_document_changed(cx));
                            shell.status_message = Some(format!(
                                "已导入：{}",
                                path.file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("asset.svg")
                            ));
                            if let Some(tab) = shell.tabs.iter_mut().find(|t| t.id == id) {
                                match tab.session.document_overview() {
                                    Ok(ov) => tab.overview = ov,
                                    Err(err) => shell.status_message = Some(err),
                                }
                            }
                            shell.sync_inspector_inputs(window, cx);
                            cx.notify();
                        }
                        Err(e) => {
                            shell.status_message = Some(e);
                            cx.notify();
                        }
                    }) {
                        tracing::debug!("导入 SVG 回调时工作台已关闭：{err}");
                    }
                }
            }
            if let Err(err) = this.update(cx, |shell, cx| {
                shell.busy_op = None;
                cx.notify();
            }) {
                tracing::debug!("导入结束时窗口已关闭：{err}");
            }
        })
        .detach();
    }

    fn open_export_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::info("文件操作进行中，请稍候"), cx);
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let session = tab.session.clone();
        let title = tab.overview.title.clone();
        let page_bounds = tab.overview.content_bounds;
        let selection_bounds = tab.overview.selection_bounds;
        let default_dir = self.services.current_save_dir();
        let dlg = cx.new(|cx| {
            StudioExportDialog::new(
                session,
                &title,
                page_bounds,
                selection_bounds,
                default_dir,
                window,
                cx,
            )
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("导出画板")
                .width(px(460.0))
                .centered()
                .overlay_closable(true)
                .keyboard(true)
                .child(dlg.clone())
        });
    }

    fn render_left_panel(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let can_delete_page = overview.pages.len() > 1;

        let mut pages_list = v_flex().gap_1().min_w_0();
        for p in &overview.pages {
            let pid = p.id;
            let active = p.active;
            let pname = p.name.clone();
            if self.renaming_page_id == Some(pid) {
                pages_list =
                    pages_list.child(Input::new(&self.inputs.page_rename).with_size(Size::XSmall));
            } else {
                let pname_for_edit = pname.clone();
                let pname_for_ctx = pname.clone();
                let shell_ctx = cx.entity().clone();
                pages_list = pages_list.child(
                    h_flex()
                        .id(("studio-page-row", pid))
                        .w_full()
                        .min_w_0()
                        .gap_0p5()
                        .items_center()
                        .child(
                            h_flex()
                                .id(("studio-page", pid))
                                .flex_1()
                                .min_w_0()
                                .h(px(26.0))
                                .px_2()
                                .items_center()
                                .justify_start()
                                .rounded_sm()
                                .cursor(gpui_kit::gpui::CursorStyle::PointingHand)
                                .text_xs()
                                .when(active, |el| {
                                    el.bg(cx.theme().tokens.sidebar_accent)
                                        .text_color(cx.theme().foreground)
                                })
                                .when(!active, |el| {
                                    el.text_color(muted)
                                        .hover(|el| el.bg(cx.theme().tokens.sidebar_accent))
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_active_command(
                                        "page.select",
                                        &json!({"id": pid}).to_string(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(div().truncate().child(localize_page_name(&pname))),
                        )
                        .when(active, |row| {
                            row.child(
                                Button::new(("studio-page-rename-btn", pid))
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Edit))
                                    .tooltip("重命名页面")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.begin_page_rename(pid, &pname_for_edit, window, cx);
                                    })),
                            )
                            .when(can_delete_page, |row| {
                                row.child(
                                    Button::new(("studio-page-del-btn", pid))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(ActionIcon::Clear))
                                        .tooltip("删除页面")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_active_command(
                                                "page.delete",
                                                &json!({"id": pid}).to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            })
                        })
                        .context_menu(move |menu, _, _| {
                            let s_ren = shell_ctx.clone();
                            let s_dup = shell_ctx.clone();
                            let s_del = shell_ctx.clone();
                            let name_copy = pname_for_ctx.clone();
                            menu.item(
                                PopupMenuItem::new("重命名页面")
                                    .icon(icon(ActionIcon::Edit))
                                    .on_click(move |_, window, cx| {
                                        s_ren.update(cx, |this, cx| {
                                            this.begin_page_rename(pid, &name_copy, window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("复制页面")
                                    .icon(icon(ActionIcon::Copy))
                                    .on_click(move |_, window, cx| {
                                        s_dup.update(cx, |this, cx| {
                                            this.run_active_command(
                                                "page.duplicate",
                                                &json!({"id": pid}).to_string(),
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new("删除页面")
                                    .icon(icon(ActionIcon::Clear))
                                    .danger()
                                    .disabled(!can_delete_page)
                                    .on_click(move |_, window, cx| {
                                        s_del.update(cx, |this, cx| {
                                            this.run_active_command(
                                                "page.delete",
                                                &json!({"id": pid}).to_string(),
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                        }),
                );
            }
        }

        let total_layers = overview.layers.len();
        let visible_indices: Rc<Vec<usize>> = Rc::new(
            self.active_tab()
                .map(|t| visible_layer_indices(&t.overview.layers, &t.collapsed_layers))
                .unwrap_or_default(),
        );
        let visible_count = visible_indices.len();
        let layers_content = if visible_count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(Empty::new().p_3().header(EmptyHeader::new().description(
                    EmptyDescription::new().child("画板暂无图层，请使用顶部工具创建或导入 SVG"),
                )))
                .into_any_element()
        } else {
            let item_sizes = Rc::new(vec![size(px(220.0), px(28.0)); visible_count]);
            let vis_indices_for_list = visible_indices.clone();
            let hovered_node_id = overview.hovered_node_id;
            v_virtual_list(
                cx.entity(),
                "studio-layers-vlist",
                item_sizes,
                move |shell, range, _window, cx| {
                    let muted = cx.theme().muted_foreground;
                    let selected_bg = cx.theme().list_active;
                    let hover_bg = cx.theme().list_hover;
                    let (layers, collapsed) = shell
                        .active_tab()
                        .map(|t| (t.overview.layers.as_slice(), &t.collapsed_layers))
                        .unwrap_or((&[], &EMPTY_COLLAPSED));

                    range
                        .filter_map(|v_idx| {
                            vis_indices_for_list
                                .get(v_idx)
                                .and_then(|&real_idx| layers.get(real_idx))
                        })
                        .map(|layer| {
                            let lid = layer.id;
                            let visible = layer.visible;
                            let locked = layer.locked;
                            let has_children = layer.has_children;
                            let is_collapsed = collapsed.contains(&lid);
                            let indent = (layer.depth.min(6) as f32) * 12.0;
                            h_flex()
                                .id(("layer-row", lid))
                                .w_full()
                                .min_w_0()
                                .h(px(28.0))
                                .pl(px(4.0 + indent))
                                .pr_1()
                                .gap_0p5()
                                .items_center()
                                .rounded(px(4.0))
                                .when(layer.selected, |this| this.bg(selected_bg))
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_active_command(
                                        "select.set",
                                        &json!({"ids": [lid]}).to_string(),
                                        window,
                                        cx,
                                    );
                                }))
                                .when(hovered_node_id == Some(lid) && !layer.selected, |row| {
                                    row.bg(cx.theme().tokens.sidebar_accent)
                                })
                                .child(if has_children {
                                    Button::new(("layer-fold", lid))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(if is_collapsed {
                                            ActionIcon::ChevronRight
                                        } else {
                                            ActionIcon::ChevronDown
                                        }))
                                        .tooltip(if is_collapsed { "展开子图层" } else { "折叠子图层" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_layer_collapse(lid, cx);
                                        }))
                                        .into_any_element()
                                } else {
                                    div().w(px(14.0)).flex_shrink_0().into_any_element()
                                })
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(short_kind_badge(&layer.kind)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .child(localize_layer_name(&layer.name)),
                                )
                                .when(layer.selected, |row| {
                                    row.child(
                                        Button::new(("layer-up", lid))
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .compact()
                                            .icon(icon(ActionIcon::ArrowUp))
                                            .tooltip("上移一层")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.run_active_command(
                                                    "arrange.forward",
                                                    &json!({"ids": [lid]}).to_string(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(("layer-down", lid))
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .compact()
                                            .icon(icon(ActionIcon::ArrowDown))
                                            .tooltip("下移一层")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.run_active_command(
                                                    "arrange.backward",
                                                    &json!({"ids": [lid]}).to_string(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(
                                    Button::new(("layer-vis", lid))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(if visible {
                                            ActionIcon::Eye
                                        } else {
                                            ActionIcon::EyeOff
                                        }))
                                        .tooltip(if visible { "隐藏图层" } else { "显示图层" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_active_command(
                                                "node.set",
                                                &json!({"id": lid, "props": {"visible": !visible}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("layer-lock", lid))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(if locked {
                                            ActionIcon::Lock
                                        } else {
                                            ActionIcon::Unlock
                                        }))
                                        .tooltip(if locked { "解锁图层" } else { "锁定图层" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_active_command(
                                                "node.set",
                                                &json!({"id": lid, "props": {"locked": !locked}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .context_menu({
                                    let shell_ctx = cx.entity().clone();
                                    move |menu, _, _| {
                                        let s_front = shell_ctx.clone();
                                        let s_fwd = shell_ctx.clone();
                                        let s_bwd = shell_ctx.clone();
                                        let s_back = shell_ctx.clone();
                                        let s_vis = shell_ctx.clone();
                                        let s_lock = shell_ctx.clone();
                                        let s_del = shell_ctx.clone();
                                        menu.item(
                                            PopupMenuItem::new("置顶")
                                                .icon(icon(ActionIcon::ArrowUp))
                                                .on_click(move |_, window, cx| {
                                                    s_front.update(cx, |this, cx| {
                                                        this.run_active_command(
                                                            "arrange.front",
                                                            &json!({"ids": [lid]}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("上移一层")
                                                .on_click(move |_, window, cx| {
                                                    s_fwd.update(cx, |this, cx| {
                                                        this.run_active_command(
                                                            "arrange.forward",
                                                            &json!({"ids": [lid]}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("下移一层")
                                                .on_click(move |_, window, cx| {
                                                    s_bwd.update(cx, |this, cx| {
                                                        this.run_active_command(
                                                            "arrange.backward",
                                                            &json!({"ids": [lid]}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("置底")
                                                .icon(icon(ActionIcon::ArrowDown))
                                                .on_click(move |_, window, cx| {
                                                    s_back.update(cx, |this, cx| {
                                                        this.run_active_command(
                                                            "arrange.back",
                                                            &json!({"ids": [lid]}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(if visible {
                                                "隐藏图层"
                                            } else {
                                                "显示图层"
                                            })
                                            .icon(icon(if visible {
                                                ActionIcon::EyeOff
                                            } else {
                                                ActionIcon::Eye
                                            }))
                                            .on_click(move |_, window, cx| {
                                                s_vis.update(cx, |this, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": lid, "props": {"visible": !visible}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if locked {
                                                "解锁图层"
                                            } else {
                                                "锁定图层"
                                            })
                                            .icon(icon(if locked {
                                                ActionIcon::Unlock
                                            } else {
                                                ActionIcon::Lock
                                            }))
                                            .on_click(move |_, window, cx| {
                                                s_lock.update(cx, |this, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": lid, "props": {"locked": !locked}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new("删除图层")
                                                .icon(icon(ActionIcon::Clear))
                                                .danger()
                                                .on_click(move |_, window, cx| {
                                                    s_del.update(cx, |this, cx| {
                                                        this.run_active_command(
                                                            "select.set",
                                                            &json!({"ids": [lid]}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                        this.run_active_command(
                                                            "edit.delete",
                                                            "{}",
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    }
                                })
                        })
                        .collect()
                },
            )
            .track_scroll(&self.layers_scroll)
            .flex_1()
            .into_any_element()
        };

        let layers_panel = v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .gap_1p5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_sm().font_semibold().child("图层"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{total_layers}")),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(layers_content),
            );

        let history_panel = v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .pt_1p5()
            .gap_1p5()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().text_sm().font_semibold().child("历史记录"))
                            .when(overview.version_count > 0, |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("v{}", overview.version_count)),
                                )
                            })
                            .when(overview.is_version_preview, |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().danger)
                                        .child("只读预览"),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                Button::new("studio-history-undo")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Undo))
                                    .accessibility_label("撤销")
                                    .tooltip("撤销 (Ctrl+Z)")
                                    .disabled(!overview.can_undo)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_active_command("edit.undo", "{}", window, cx);
                                    })),
                            )
                            .child(
                                Button::new("studio-history-redo")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Redo))
                                    .accessibility_label("重做")
                                    .tooltip("重做 (Ctrl+Y)")
                                    .disabled(!overview.can_redo)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_active_command("edit.redo", "{}", window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("studio-history-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .gap_0p5()
                    .text_xs()
                    .when(
                        overview.undo_labels.is_empty() && overview.redo_labels.is_empty(),
                        |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .w_full()
                                    .py_1()
                                    .text_color(muted)
                                    .child("暂无历史记录"),
                            )
                        },
                    )
                    .children(overview.redo_labels.iter().rev().map(|label| {
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .text_color(muted)
                            .truncate()
                            .child(format!("↷ {}", localize_history_label(label)))
                    }))
                    .children(overview.undo_labels.iter().enumerate().map(|(i, label)| {
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .when(i == 0, |el| {
                                el.bg(cx.theme().accent).text_color(cx.theme().accent_foreground)
                            })
                            .when(i > 0, |el| el.text_color(cx.theme().foreground))
                            .truncate()
                            .child(localize_history_label(label))
                    }))
                    .overflow_y_scrollbar(),
            );

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .p_2()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_sm().font_semibold().child("页面"))
                    .child(
                        Button::new("studio-add-page")
                            .with_size(Size::XSmall)
                            .ghost()
                            .compact()
                            .icon(icon(ActionIcon::Add))
                            .tooltip("新建页面")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_active_command("page.add", "{}", window, cx);
                            })),
                    ),
            )
            .child(pages_list)
            .child(Separator::horizontal())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_resizable("studio-left-vsplit")
                            .child(
                                resizable_panel()
                                    .size(px(360.0))
                                    .size_range(px(80.0)..Pixels::MAX)
                                    .child(layers_panel),
                            )
                            .child(
                                resizable_panel()
                                    .size(px(180.0))
                                    .size_range(px(64.0)..Pixels::MAX)
                                    .child(history_panel),
                            ),
                    ),
            )
    }
}

impl Render for StudioShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let popover_bg = cx.theme().popover;
        let bp = Breakpoint::from_window(window);
        let vis = resolve_panel_visibility(bp, self.left_panel_override, self.right_panel_override);
        let is_busy = self.busy_op.is_some();

        let tab_bar = TabBar::new("studio-doc-tabs")
            .segmented()
            .selected_index(self.active_tab)
            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                if *idx < this.tabs.len() {
                    this.settle_inspector_before_navigation(window, cx);
                    this.active_tab = *idx;
                    this.refresh_active_overview(window, cx);
                }
            }))
            .children(self.tabs.iter().enumerate().map(|(idx, tab)| {
                let title = if tab.overview.dirty {
                    format!("{} *", tab.overview.title)
                } else {
                    tab.overview.title.clone()
                };
                Tab::new().label(title).suffix(
                    Button::new(("close-tab", tab.id))
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::Close))
                        .tooltip("关闭标签")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_tab(idx, window, cx);
                        })),
                )
            }));

        let active_overview = self
            .active_tab()
            .map(|t| t.overview.clone())
            .unwrap_or_else(empty_overview);
        let active_canvas = self.active_tab().map(|t| t.canvas.clone());
        let active_customized_bg = self.active_tab().is_some_and(|t| t.page_bg_user_customized);
        let fallback_backdrop = derive_studio_canvas_backdrop_rgb(
            cx.theme().is_dark(),
            hsla_to_rgb_u32(cx.theme().sidebar),
            hsla_to_rgb_u32(cx.theme().muted),
            hsla_to_rgb_u32(cx.theme().background),
        );
        if let Some(canvas) = &active_canvas {
            canvas.update(cx, |c, cx| {
                c.set_fallback_backdrop_rgb(fallback_backdrop, cx);
                if !active_customized_bg {
                    c.set_background(
                        RenderBackground::SolidRgba8(rgb_u32_to_rgba8(fallback_backdrop)),
                        cx,
                    );
                }
            });
        }
        let zoom_pct = active_canvas
            .as_ref()
            .map(|c| c.read(cx).zoom_percent())
            .unwrap_or(100.0);

        // 顶部栏右上角精简为 5 个清晰动作：新建 / 打开 / 保存 / 导入 / 导出
        let top_file_actions = ButtonGroup::new("studio-top-file-actions")
            .ghost()
            .compact()
            .with_size(Size::XSmall)
            .child(
                Button::new("studio-act-new")
                    .ghost()
                    .compact()
                    .disabled(is_busy)
                    .icon(icon(ActionIcon::NewFile))
                    .accessibility_label("新建")
                    .tooltip("新建空白画板")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_blank_tab(window, cx);
                    })),
            )
            .child(
                Button::new("studio-act-open")
                    .ghost()
                    .compact()
                    .disabled(is_busy)
                    .loading(self.busy_op == Some(StudioBusyOp::Open))
                    .icon(icon(ActionIcon::FolderOpen))
                    .accessibility_label("打开")
                    .tooltip("打开文件 (.figcraft / SVG / 图片)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_open_file(window, cx);
                    })),
            )
            .child(
                Button::new("studio-act-save")
                    .ghost()
                    .compact()
                    .disabled(is_busy)
                    .loading(self.busy_op == Some(StudioBusyOp::Save))
                    .icon(icon(ActionIcon::Save))
                    .accessibility_label("保存")
                    .tooltip("保存画板 (Ctrl+S)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_save_figcraft(window, cx);
                    })),
            )
            .child(
                Button::new("studio-act-import")
                    .ghost()
                    .compact()
                    .disabled(is_busy)
                    .loading(self.busy_op == Some(StudioBusyOp::Import))
                    .icon(icon(ActionIcon::Import))
                    .accessibility_label("导入")
                    .tooltip("导入可编辑 SVG / 图片")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_import_svg(window, cx);
                    })),
            )
            .child(
                Button::new("studio-act-export")
                    .ghost()
                    .compact()
                    .disabled(is_busy)
                    .icon(icon(ActionIcon::Export))
                    .accessibility_label("导出")
                    .tooltip("导出画板或选中对象 (PNG / WebP / SVG / PDF)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_export_dialog(window, cx);
                    })),
            );

        // 极简顶栏：左侧面板开关 + 文档标签栏 + 5 项核心文件操作 | 右侧检查器开关
        let top_tab_header = h_flex()
            .w_full()
            .min_w_0()
            .h(px(36.0))
            .px_2()
            .gap_1p5()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                Button::new("studio-toggle-left")
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .toggled(vis.left)
                    .icon(icon(if vis.left {
                        ActionIcon::PanelLeftClose
                    } else {
                        ActionIcon::PanelLeftOpen
                    }))
                    .accessibility_label("切换左侧图层栏")
                    .tooltip(if vis.left {
                        "收起左侧图层栏"
                    } else {
                        "展开左侧图层栏"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_left_panel(bp, cx);
                    })),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(tab_bar))
            .child(top_file_actions)
            .child(Separator::vertical().h(px(16.0)))
            .child(
                Button::new("studio-toggle-right")
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .toggled(vis.right)
                    .icon(icon(if vis.right {
                        ActionIcon::PanelRightClose
                    } else {
                        ActionIcon::PanelRightOpen
                    }))
                    .accessibility_label("切换右侧属性检查器")
                    .tooltip(if vis.right {
                        "收起右侧属性检查器"
                    } else {
                        "展开右侧属性检查器"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_right_panel(bp, cx);
                    })),
            );

        // 画布下部居中悬浮纯图标胶囊栏：绘图工具 + 模糊 + 撤销重做 + 缩放控制
        let tools: &[(&str, ActionIcon, &str, &str)] = &[
            ("选择 (V)", ActionIcon::ToolSelect, "move", "tool.move"),
            ("画框 (F)", ActionIcon::ToolFrame, "frame", "tool.frame"),
            (
                "矩形 (R)",
                ActionIcon::ToolRect,
                "rectangle",
                "tool.rectangle",
            ),
            (
                "椭圆 (O)",
                ActionIcon::ToolEllipse,
                "ellipse",
                "tool.ellipse",
            ),
            ("多边形", ActionIcon::ToolPolygon, "polygon", "tool.polygon"),
            ("星形", ActionIcon::ToolStar, "star", "tool.star"),
            ("直线 (L)", ActionIcon::ToolLine, "line", "tool.line"),
            (
                "箭头 (Shift+L)",
                ActionIcon::ToolArrow,
                "arrow",
                "tool.arrow",
            ),
            ("文字 (T)", ActionIcon::ToolText, "text", "tool.text"),
            (
                "形状生成器 (Shift+M)",
                ActionIcon::BoolUnion,
                "shapeBuilder",
                "tool.shapeBuilder",
            ),
        ];

        let mut tools_btn_group = ButtonGroup::new("studio-floating-tools")
            .ghost()
            .compact()
            .with_size(Size::XSmall);
        for (idx, &(tip, ic, tool_id, cmd)) in tools.iter().enumerate() {
            let active = active_overview.active_tool == tool_id;
            let is_sb = cmd == "tool.shapeBuilder";
            let sb_disabled = is_sb && active_overview.selection.len() < 2;
            tools_btn_group = tools_btn_group.child(
                Button::new(("studio-tool", idx))
                    .when(active, |b| {
                        b.bg(rgb(0x059669))
                            .text_color(rgb(0xFFFFFF))
                            .rounded_md()
                    })
                    .when(!active, |b| b.ghost())
                    .disabled(sb_disabled)
                    .compact()
                    .icon(icon(ic))
                    .accessibility_label(tip)
                    .tooltip(if sb_disabled {
                        "形状生成器：请先框选至少 2 个重叠形状"
                    } else {
                        tip
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if cmd == "tool.shapeBuilder"
                            && this
                                .active_tab()
                                .is_some_and(|t| t.overview.selection.len() < 2)
                        {
                            this.status_message =
                                Some("请先框选至少 2 个重叠形状再使用形状生成器".into());
                            cx.notify();
                            return;
                        }
                        this.run_active_command(cmd, "{}", window, cx);
                    })),
            );
        }

        let zoom_group = ToolbarGroup::new("studio-floating-zoom")
            .label("视口缩放")
            .child(
                Button::new("studio-zoom-out")
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::ZoomOut))
                    .accessibility_label("缩小")
                    .tooltip("缩小 (Ctrl+滚轮)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            tab.canvas.update(cx, |c, cx| c.zoom_by(0.8, cx));
                        }
                    })),
            )
            .child(
                Button::new("studio-zoom-100")
                    .ghost()
                    .compact()
                    .font_family("Consolas")
                    .label(format!("{zoom_pct:>3.0}%"))
                    .accessibility_label("重置缩放到 100%")
                    .tooltip("重置缩放到 100%")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            tab.canvas.update(cx, |c, cx| {
                                let vp = c.viewport();
                                c.set_viewport(vp.origin_world, 1.0, cx);
                            });
                        }
                    })),
            )
            .child(
                Button::new("studio-zoom-in")
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::ZoomIn))
                    .accessibility_label("放大")
                    .tooltip("放大 (Ctrl+滚轮)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            tab.canvas.update(cx, |c, cx| c.zoom_by(1.25, cx));
                        }
                    })),
            )
            .child(
                Button::new("studio-zoom-fit")
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::ZoomFit))
                    .accessibility_label("适应视口")
                    .tooltip("适应视口")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            if let Some(bounds) = tab.overview.content_bounds {
                                tab.canvas.update(cx, |c, cx| c.fit_rect(bounds, 48.0, cx));
                            } else {
                                tab.canvas
                                    .update(cx, |c, cx| c.set_viewport([-60.0, -60.0], 1.0, cx));
                            }
                        }
                    })),
            );

        let floating_dock = h_flex()
            .id("studio-bottom-dock")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .px_1p5()
            .py_0p5()
            .items_center()
            .rounded(px(12.0))
            .bg(popover_bg)
            .border_1()
            .border_color(border)
            .shadow_md()
            .child(
                Toolbar::new("studio-floating-toolbar")
                    .with_size(Size::XSmall)
                    .content(tools_btn_group)
                    .content(Separator::vertical().h(px(16.0)))
                    .child(zoom_group)
                    .when(active_overview.in_vector_edit, |tb| {
                        tb.content(
                            div()
                                .px_1p5()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("矢量编辑"),
                        )
                    })
                    .when(active_overview.is_text_preview, |tb| {
                        tb.content(
                            div()
                                .px_1p5()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("字体预览中"),
                        )
                    }),
            );

        let active_inline_editor = self.inline_text.as_ref().and_then(|edit| {
            let tab = self.active_tab()?;
            if tab.id != edit.tab_id {
                return None;
            }
            let canvas_ref = tab.canvas.read(cx);
            let vp = canvas_ref.viewport();
            let [cw, ch] = canvas_ref.last_logical_size();
            let cw = cw.max(320.0);
            let ch = ch.max(200.0);
            let screen = canvas_ref.world_to_local(edit.world_pos);
            let zoomed_fs = (edit.font_size * vp.zoom).clamp(10.0, 192.0);
            let live_text = self.inline_text_input.read(cx).value();
            let max_w = (cw - screen[0] - 12.0).max(120.0);
            let dyn_w = compute_inline_text_width(live_text.as_ref(), zoomed_fs, max_w);
            let left = (screen[0] - 5.0).clamp(4.0, (cw - dyn_w.min(cw - 8.0) - 4.0).max(4.0));
            let top = (screen[1] - 2.0).clamp(4.0, (ch - zoomed_fs - 16.0).max(4.0));
            let text_color = Hsla::parse_hex(&edit.color_hex).unwrap_or(cx.theme().foreground);
            let font_family = edit.font_family.clone();
            Some(
                div()
                    .id("studio-inline-text-box")
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(dyn_w))
                    .bg(transparent_black())
                    .border_1()
                    .border_dashed()
                    .border_color(rgba(0x1677_FF99))
                    .rounded(px(2.0))
                    .child(
                        Textarea::new(&self.inline_text_input)
                            .appearance(false)
                            .bordered(false)
                            .with_size(Size::XSmall)
                            .bg(transparent_black())
                            .text_color(text_color)
                            .text_size(px(zoomed_fs))
                            .font_family(font_family),
                    ),
            )
        });

        let shell_for_ctx = cx.entity().clone();
        let canvas_pane = div()
            .id("studio-canvas-pane")
            .relative()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(fallback_backdrop))
            .flex()
            .children(active_canvas)
            .children(active_inline_editor)
            .child(
                div()
                    .absolute()
                    .bottom(px(14.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(floating_dock),
            )
            .context_menu(move |menu, _, cx| {
                let (has_sel, can_ungroup, insp_id, insp_visible, insp_locked) = {
                    let shell = shell_for_ctx.read(cx);
                    if let Some(tab) = shell.active_tab() {
                        let ov = &tab.overview;
                        let insp = ov.inspector.as_ref();
                        (
                            !ov.selection.is_empty(),
                            ov.can_ungroup,
                            insp.map(|i| i.node_id),
                            insp.map(|i| i.visible).unwrap_or(true),
                            insp.map(|i| i.locked).unwrap_or(false),
                        )
                    } else {
                        (false, false, None, true, false)
                    }
                };
                if has_sel {
                    let s = shell_for_ctx.clone();
                    let cmd_item = |label: &'static str,
                                    ic: Option<ActionIcon>,
                                    cmd: &'static str,
                                    params: String,
                                    disabled: bool,
                                    danger: bool| {
                        let ent = s.clone();
                        let mut item = PopupMenuItem::new(label).disabled(disabled);
                        if let Some(ic) = ic {
                            item = item.icon(icon(ic));
                        }
                        if danger {
                            item = item.danger();
                        }
                        item.on_click(move |_, window, cx| {
                            ent.update(cx, |this, cx| {
                                this.run_active_command(cmd, &params, window, cx);
                            });
                        })
                    };
                    let vis_params = insp_id
                        .map(|id| json!({"id": id, "props": {"visible": !insp_visible}}).to_string())
                        .unwrap_or_else(|| "{}".into());
                    let lock_params = insp_id
                        .map(|id| json!({"id": id, "props": {"locked": !insp_locked}}).to_string())
                        .unwrap_or_else(|| "{}".into());
                    menu.item(cmd_item("复制 (Ctrl+C)", Some(ActionIcon::Copy), "edit.copy", "{}".into(), false, false))
                        .item(cmd_item("粘贴 (Ctrl+V)", Some(ActionIcon::Paste), "edit.paste", "{}".into(), false, false))
                        .item(cmd_item("原地复制 (Ctrl+D)", Some(ActionIcon::Copy), "edit.duplicate", "{}".into(), false, false))
                        .separator()
                        .item(cmd_item("组合 (Ctrl+G)", Some(ActionIcon::Group), "object.group", "{}".into(), false, false))
                        .item(cmd_item("解组 (Ctrl+Shift+G)", Some(ActionIcon::Ungroup), "object.ungroup", "{}".into(), !can_ungroup, false))
                        .item(cmd_item("打包为画框", Some(ActionIcon::ToolFrame), "object.frameSelection", "{}".into(), false, false))
                        .separator()
                        .item(cmd_item("置顶", Some(ActionIcon::ArrowUp), "arrange.front", "{}".into(), false, false))
                        .item(cmd_item("上移一层", None, "arrange.forward", "{}".into(), false, false))
                        .item(cmd_item("下移一层", None, "arrange.backward", "{}".into(), false, false))
                        .item(cmd_item("置底", Some(ActionIcon::ArrowDown), "arrange.back", "{}".into(), false, false))
                        .separator()
                        .item(cmd_item("水平翻转", Some(ActionIcon::FlipH), "object.flipH", "{}".into(), false, false))
                        .item(cmd_item("垂直翻转", Some(ActionIcon::FlipV), "object.flipV", "{}".into(), false, false))
                        .separator()
                        .item(cmd_item(
                            if insp_visible { "隐藏图层" } else { "显示图层" },
                            Some(if insp_visible { ActionIcon::EyeOff } else { ActionIcon::Eye }),
                            "node.set",
                            vis_params,
                            insp_id.is_none(),
                            false,
                        ))
                        .item(cmd_item(
                            if insp_locked { "解锁图层" } else { "锁定图层" },
                            Some(if insp_locked { ActionIcon::Unlock } else { ActionIcon::Lock }),
                            "node.set",
                            lock_params,
                            insp_id.is_none(),
                            false,
                        ))
                        .separator()
                        .item(cmd_item("删除 (Delete)", Some(ActionIcon::Clear), "edit.delete", "{}".into(), false, true))
                } else {
                    let s_paste = shell_for_ctx.clone();
                    let s_fit = shell_for_ctx.clone();
                    let s_z100 = shell_for_ctx.clone();
                    let s_frame = shell_for_ctx.clone();
                    menu.item(
                        PopupMenuItem::new("粘贴 (Ctrl+V)")
                            .icon(icon(ActionIcon::Paste))
                            .on_click(move |_, window, cx| {
                                s_paste.update(cx, |this, cx| {
                                    this.run_active_command("edit.paste", "{}", window, cx);
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("适应视口")
                            .icon(icon(ActionIcon::ZoomFit))
                            .on_click(move |_, _, cx| {
                                s_fit.update(cx, |this, cx| {
                                    if let Some(tab) = this.active_tab() {
                                        if let Some(bounds) = tab.overview.content_bounds {
                                            tab.canvas.update(cx, |c, cx| c.fit_rect(bounds, 48.0, cx));
                                        } else {
                                            tab.canvas.update(cx, |c, cx| c.set_viewport([-60.0, -60.0], 1.0, cx));
                                        }
                                    }
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("缩放到 100%")
                            .on_click(move |_, _, cx| {
                                s_z100.update(cx, |this, cx| {
                                    if let Some(tab) = this.active_tab() {
                                        tab.canvas.update(cx, |c, cx| {
                                            let vp = c.viewport();
                                            c.set_viewport(vp.origin_world, 1.0, cx);
                                        });
                                    }
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("新建画框")
                            .icon(icon(ActionIcon::ToolFrame))
                            .on_click(move |_, window, cx| {
                                s_frame.update(cx, |this, cx| {
                                    let (x, y) = this
                                        .last_context_world_pos
                                        .map(|p| (p[0] as f64, p[1] as f64))
                                        .unwrap_or((80.0, 80.0));
                                    this.run_active_command(
                                        "frame.create",
                                        &json!({"x": x, "y": y, "width": 400.0, "height": 300.0, "name": "画框"}).to_string(),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
                }
            });

        let body = if vis.left || vis.right {
            let split_key: u64 = (vis.left as u64) * 2 + (vis.right as u64);
            let mut split = h_resizable(("studio-split", split_key));
            if vis.left {
                let left_w = match bp {
                    Breakpoint::Expanded => 220.0,
                    Breakpoint::Medium => 204.0,
                    Breakpoint::Compact => 196.0,
                };
                split = split.child(
                    resizable_panel()
                        .size(px(left_w))
                        .size_range(px(168.0)..px(320.0))
                        .child(self.render_left_panel(&active_overview, cx)),
                );
            }
            split = split.child(
                resizable_panel()
                    .size_range(px(240.0)..Pixels::MAX)
                    .child(canvas_pane),
            );
            if vis.right {
                let right_w = match bp {
                    Breakpoint::Expanded => 284.0,
                    Breakpoint::Medium => 276.0,
                    Breakpoint::Compact => 272.0,
                };
                split = split.child(
                    resizable_panel()
                        .size(px(right_w))
                        .size_range(px(268.0)..px(420.0))
                        .child(self.render_right_inspector(&active_overview, cx)),
                );
            }
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .child(split)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .child(canvas_pane)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::on_studio_key_down))
            .child(top_tab_header)
            .child(body)
    }
}

static EMPTY_COLLAPSED: std::sync::LazyLock<HashSet<u64>> = std::sync::LazyLock::new(HashSet::new);

fn localize_effect_kind(kind: &str) -> &'static str {
    match kind {
        "dropShadow" => "投影",
        "innerShadow" => "内阴影",
        "layerBlur" => "图层模糊",
        "backgroundBlur" => "背景模糊",
        _ => "效果",
    }
}

fn parse_hex_rgba(hex: Option<&str>, fallback_alpha: f32) -> (f32, f32, f32, f32) {
    let raw = hex.unwrap_or("#000000").trim().trim_start_matches('#');
    if raw.len() == 6 || raw.len() == 8 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&raw[0..2], 16),
            u8::from_str_radix(&raw[2..4], 16),
            u8::from_str_radix(&raw[4..6], 16),
        ) {
            let a = if raw.len() == 8 {
                u8::from_str_radix(&raw[6..8], 16)
                    .map(|v| f32::from(v) / 255.0)
                    .unwrap_or(fallback_alpha)
            } else {
                fallback_alpha
            };
            return (
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                a.clamp(0.0, 1.0),
            );
        }
    }
    (0.0, 0.0, 0.0, fallback_alpha.clamp(0.0, 1.0))
}

#[allow(clippy::too_many_arguments)]
fn build_effect_json(
    kind: &str,
    visible: bool,
    offset_x: f64,
    offset_y: f64,
    radius: f64,
    spread: f64,
    color_hex: Option<&str>,
    color_alpha: f32,
) -> serde_json::Value {
    match kind {
        "dropShadow" | "innerShadow" => {
            let (r, g, b, a) = parse_hex_rgba(color_hex, color_alpha);
            json!({
                "type": kind,
                "visible": visible,
                "color": {"r": r, "g": g, "b": b, "a": a},
                "offset": [offset_x, offset_y],
                "radius": radius.max(0.0),
                "spread": spread
            })
        }
        "layerBlur" | "backgroundBlur" => {
            json!({
                "type": kind,
                "visible": visible,
                "radius": radius.max(0.0)
            })
        }
        _ => json!({
            "type": "layerBlur",
            "visible": visible,
            "radius": radius.max(0.0)
        }),
    }
}

fn localize_node_kind(kind: &str) -> &'static str {
    match kind {
        "Frame" => "画框",
        "Group" => "编组",
        "Rectangle" => "矩形",
        "Ellipse" => "椭圆",
        "Text" => "文本",
        "Line" => "线条",
        "Arrow" => "箭头",
        "Vector" => "矢量",
        "Polygon" => "多边形",
        "Star" => "星形",
        "Section" => "分区",
        _ => "图层",
    }
}

fn featured_node_palette() -> Vec<Hsla> {
    [
        0x3B82F6, 0xEF4444, 0x10B981, 0xF59E0B, 0x8B5CF6, 0x06B6D4, 0x111827, 0xFFFFFF,
    ]
    .into_iter()
    .map(|hex| rgb(hex).into())
    .collect()
}

fn featured_page_bg_palette() -> Vec<Hsla> {
    [0xFFFFFF, 0xF3F4F6, 0xE8EDF5, 0xFAF8F5, 0x1E293B, 0x171B24]
        .into_iter()
        .map(|hex| rgb(hex).into())
        .collect()
}

fn sync_color_picker_from_hex(
    picker: &Entity<ColorPickerState>,
    hex: Option<&str>,
    window: &mut Window,
    cx: &mut Context<StudioShell>,
) {
    let parsed = hex
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .and_then(|s| Hsla::parse_hex(s).ok());
    picker.update(cx, |state, cx| {
        if state.value() != parsed {
            match parsed {
                Some(color) => state.set_value(color, window, cx),
                None => state.clear_value(window, cx),
            }
        }
    });
}

fn set_input_if_unfocused(
    entity: &Entity<InputState>,
    value: &str,
    window: &mut Window,
    cx: &mut Context<StudioShell>,
) {
    if !entity.focus_handle(cx).is_focused(window) {
        entity.update(cx, |state, cx| {
            if state.value().as_ref() != value {
                state.set_value(value.to_string(), window, cx);
            }
        });
    }
}

fn hsla_to_rgb_u32(color: Hsla) -> u32 {
    let rgba = color.to_rgb();
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

fn rgb_u32_to_rgba8(rgb: u32) -> [u8; 4] {
    [
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
        255,
    ]
}

pub(crate) fn rgb_luma(rgb: u32) -> f32 {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn shift_rgb_brightness(rgb: u32, delta: i32) -> u32 {
    let r = ((((rgb >> 16) & 0xFF) as i32) + delta).clamp(0, 255) as u32;
    let g = ((((rgb >> 8) & 0xFF) as i32) + delta).clamp(0, 255) as u32;
    let b = (((rgb & 0xFF) as i32) + delta).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}

/// 根据当前激活主题派生工作台画布工作区底色：
/// - 浅色主题基于 `muted` / `background` 派生柔和浅灰工作区底，与左右侧栏保持明确层次；
/// - 暗色主题确保明显高于纯黑（亮度 >= 0.14）并与侧栏拉开明度差，杜绝黑成一片。
pub(crate) fn derive_studio_canvas_backdrop_rgb(
    is_dark: bool,
    sidebar_rgb: u32,
    muted_rgb: u32,
    bg_rgb: u32,
) -> u32 {
    let sidebar_luma = rgb_luma(sidebar_rgb);
    if is_dark {
        let mut candidate = if rgb_luma(muted_rgb) > rgb_luma(bg_rgb) {
            muted_rgb
        } else {
            bg_rgb
        };
        // 确保绝非死黑，且比侧栏抬高一层明度以清晰区分画布工作区与左右侧栏
        let min_target_luma = (sidebar_luma + 0.055).max(0.145);
        if rgb_luma(candidate) < min_target_luma {
            let boost = (((min_target_luma - rgb_luma(candidate)) * 255.0).ceil() as i32).max(12);
            candidate = shift_rgb_brightness(candidate, boost);
        }
        candidate
    } else {
        let mut candidate = muted_rgb;
        if (rgb_luma(candidate) - sidebar_luma).abs() < 0.03 {
            candidate = shift_rgb_brightness(sidebar_rgb, -14);
        }
        if rgb_luma(candidate) < 0.78 {
            candidate = 0xEFF2F6;
        }
        candidate
    }
}

fn short_kind_badge(kind: &str) -> &'static str {
    match kind {
        "Frame" => "[F]",
        "Group" => "[G]",
        "Rectangle" => "[R]",
        "Ellipse" => "[O]",
        "Text" => "[T]",
        "Line" => "[/]",
        "Arrow" => "[↗]",
        "Vector" => "[V]",
        _ => "[#]",
    }
}

fn localize_page_name(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("Page ") {
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return format!("页面 {rest}");
        }
    }
    if name == "Page" {
        return "页面".to_string();
    }
    name.to_string()
}

fn localize_layer_name(name: &str) -> String {
    for (en, zh) in [
        ("Rectangle", "矩形"),
        ("Ellipse", "椭圆"),
        ("Frame", "画框"),
        ("Text", "文字"),
        ("Line", "直线"),
        ("Arrow", "箭头"),
        ("Group", "组"),
        ("Vector", "矢量"),
        ("Polygon", "多边形"),
        ("Star", "星形"),
        ("Image", "图片"),
        ("Blur", "模糊"),
    ] {
        if name == en {
            return zh.to_string();
        }
        if let Some(rest) = name.strip_prefix(en) {
            if rest.starts_with(' ') && rest.trim().chars().all(|c| c.is_ascii_digit()) {
                return format!("{zh}{rest}");
            }
        }
    }
    name.to_string()
}

fn localize_history_term(term: &str) -> String {
    let lower = term.trim().to_ascii_lowercase();
    match lower.as_str() {
        "rectangle" => "矩形".into(),
        "ellipse" => "椭圆".into(),
        "frame" => "画框".into(),
        "text" => "文本".into(),
        "line" => "直线".into(),
        "arrow" => "箭头".into(),
        "polygon" => "多边形".into(),
        "star" => "星形".into(),
        "group" => "编组".into(),
        "page" => "页面".into(),
        "fill" => "填充".into(),
        "stroke" => "描边".into(),
        "effect" => "效果".into(),
        "opacity" => "不透明度".into(),
        "corner radius" => "圆角".into(),
        "background" => "背景".into(),
        "properties" | "property" => "属性".into(),
        "selection" => "选区".into(),
        "layer" | "layers" => "图层".into(),
        "guide" => "参考线".into(),
        "layout grid" => "布局网格".into(),
        "style" => "样式".into(),
        "points" => "锚点".into(),
        "segment" => "线段".into(),
        _ => localize_layer_name(term),
    }
}

fn localize_history_label(label: &str) -> String {
    let exact = [
        ("Edit", "编辑属性"),
        ("Scale", "等比缩放"),
        ("Cut", "剪切"),
        ("Nudge", "微调位置"),
        ("Move", "移动"),
        ("Resize", "调整尺寸"),
        ("Rotate", "旋转"),
        ("Rotate 90° left", "逆时针旋转 90°"),
        ("Rotate 90° right", "顺时针旋转 90°"),
        ("Rotate 180°", "旋转 180°"),
        ("Flip horizontal", "水平翻转"),
        ("Flip vertical", "垂直翻转"),
        ("Delete", "删除"),
        ("Duplicate", "复制副本"),
        ("Paste", "粘贴"),
        ("Paste fill", "粘贴填充"),
        ("Paste effect", "粘贴效果"),
        ("Paste properties", "粘贴样式"),
        ("Paste over selection", "覆盖粘贴"),
        ("Frame", "创建画框"),
        ("Rectangle", "创建矩形"),
        ("Ellipse", "创建椭圆"),
        ("Polygon", "创建多边形"),
        ("Star", "创建星形"),
        ("Line", "创建直线"),
        ("Arrow", "创建箭头"),
        ("Text", "创建文本"),
        ("Arc", "调整弧形"),
        ("Pen", "钢笔绘制"),
        ("Connector", "创建连接线"),
        ("Eraser", "橡皮擦"),
        ("Erase", "橡皮擦"),
        ("Frame selection", "框选为画框"),
        ("Group", "编组"),
        ("Group selection", "编组"),
        ("Ungroup", "取消编组"),
        ("Ungroup selection", "取消编组"),
        ("Flatten", "展平"),
        ("Flatten boolean", "展平布尔图形"),
        ("Add page", "新建页面"),
        ("Delete page", "删除页面"),
        ("Rename page", "重命名页面"),
        ("Duplicate page", "复制页面"),
        ("Move to page", "移动到页面"),
        ("Move page", "移动页面"),
        ("Set fill", "修改填充"),
        ("Set stroke", "修改描边"),
        ("Add stroke", "添加描边"),
        ("Remove stroke", "移除描边"),
        ("Remove fill", "移除填充"),
        ("Swap fill and stroke", "交换填充与描边"),
        ("Set opacity", "修改不透明度"),
        ("Set corner radius", "修改圆角"),
        ("Set effect", "修改效果"),
        ("Remove effect", "移除效果"),
        ("Move effect", "调整效果顺序"),
        ("Move fill", "调整填充顺序"),
        ("Move stroke", "调整描边顺序"),
        ("Set property", "修改属性"),
        ("Set properties", "修改属性"),
        ("Set node", "修改属性"),
        ("node.set", "修改属性"),
        ("Set background", "修改画布背景"),
        ("Set page background", "修改画布背景"),
        ("Page background", "修改画布背景"),
        ("Create frame", "创建画框"),
        ("Create node", "创建图层"),
        ("Change selection color", "替换选区颜色"),
        ("Align", "对齐"),
        ("Align left", "左对齐"),
        ("Align right", "右对齐"),
        ("Align top", "顶对齐"),
        ("Align bottom", "底对齐"),
        ("Align center", "居中对齐"),
        ("Align horizontal centers", "水平居中"),
        ("Align vertical centers", "垂直居中"),
        ("Distribute", "分布"),
        ("Distribute horizontal", "水平等距分布"),
        ("Distribute horizontal spacing", "水平等距分布"),
        ("Distribute vertical", "垂直等距分布"),
        ("Distribute vertical spacing", "垂直等距分布"),
        ("Shape builder", "形状生成"),
        ("Union", "联合"),
        ("Union selection", "联合"),
        ("Subtract", "减去"),
        ("Subtract selection", "减去"),
        ("Intersect", "相交"),
        ("Intersect selection", "相交"),
        ("Exclude", "差集"),
        ("Exclude selection", "差集"),
        ("Lock", "锁定"),
        ("Unlock", "解锁"),
        ("Lock/Unlock selection", "锁定/解锁图层"),
        ("Hide", "隐藏"),
        ("Show", "显示"),
        ("Show/Hide selection", "显示/隐藏图层"),
        ("Use as mask", "设为蒙版"),
        ("Release mask", "释放蒙版"),
        ("Bring forward", "上移一层"),
        ("Send backward", "下移一层"),
        ("Bring to front", "置顶"),
        ("Send to back", "置底"),
        ("Reorder layer", "调整图层顺序"),
        ("Tidy up", "自动整理"),
        ("Auto layout", "自动布局"),
        ("Add auto layout", "添加自动布局"),
        ("Remove auto layout", "移除自动布局"),
        ("Edit text", "编辑文本"),
        ("Type text", "编辑文本"),
        ("Set text", "编辑文本"),
        ("Outline stroke", "描边轮廓化"),
        ("Round to pixels", "对齐像素网格"),
        ("Rasterize selection", "栅格化"),
        ("Reset all changes", "重置所有修改"),
        ("Repeat last command", "重复上次操作"),
        ("Rename", "重命名"),
        ("Resize to fit", "适应内容尺寸"),
        ("Swap orientation", "交换宽高方向"),
    ];
    for (en, zh) in exact {
        if label.eq_ignore_ascii_case(en) {
            return zh.to_string();
        }
    }
    if let Some(rest) = label.strip_prefix("Create ") {
        return format!("创建 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Add ") {
        return format!("添加 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Delete ") {
        return format!("删除 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Remove ") {
        return format!("移除 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Edit ") {
        return format!("编辑 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Set ") {
        return format!("设置 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Change ") {
        return format!("修改 {}", localize_history_term(rest));
    }
    if let Some(rest) = label.strip_prefix("Move ") {
        return format!("移动 {}", localize_history_term(rest));
    }
    label.to_string()
}

fn empty_overview() -> DocumentOverview {
    DocumentOverview {
        title: "未命名画板".into(),
        file_path: None,
        dirty: false,
        active_tool: "move".into(),
        tool_defaults: Default::default(),
        page_id: 0,
        page_background_hex: "#FFFFFF".into(),
        pages: Vec::new(),
        layers: Vec::new(),
        selection: Vec::new(),
        inspector: None,
        can_undo: false,
        can_redo: false,
        undo_labels: Vec::new(),
        redo_labels: Vec::new(),
        hovered_node_id: None,
        in_vector_edit: false,
        version_count: 0,
        is_version_preview: false,
        is_text_preview: false,
        can_boolean_ops: false,
        can_ungroup: false,
        primary_frame_id: None,
        content_bounds: None,
        selection_bounds: None,
    }
}

fn remaining_active_index(ids: &[u64], active: Option<u64>, removed: usize) -> usize {
    active
        .and_then(|id| ids.iter().position(|candidate| *candidate == id))
        .unwrap_or(removed.min(ids.len().saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_earlier_tab_preserves_active_document() {
        assert_eq!(remaining_active_index(&[2, 3], Some(2), 0), 0);
        assert_eq!(remaining_active_index(&[1, 3], Some(1), 1), 0);
        assert_eq!(remaining_active_index(&[1, 2], Some(3), 2), 1);
        assert_eq!(remaining_active_index(&[1, 3], Some(2), 1), 1);
        assert_eq!(remaining_active_index(&[], Some(1), 0), 0);
    }

    #[test]
    fn panel_visibility_follows_breakpoints_and_manual_overrides() {
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Expanded, None, None),
            PanelVisibility {
                left: true,
                right: true,
            }
        );
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Medium, None, None),
            PanelVisibility {
                left: false,
                right: true,
            }
        );
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Compact, None, None),
            PanelVisibility {
                left: false,
                right: false,
            }
        );
        // Manual override takes precedence over breakpoint defaults.
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Expanded, Some(false), None),
            PanelVisibility {
                left: false,
                right: true,
            }
        );
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Medium, Some(true), Some(false)),
            PanelVisibility {
                left: true,
                right: false,
            }
        );
        assert_eq!(
            resolve_panel_visibility(Breakpoint::Compact, Some(true), None),
            PanelVisibility {
                left: true,
                right: false,
            }
        );
    }

    #[test]
    fn inspector_input_focus_blocks_canvas_shortcuts() {
        assert!(should_block_canvas_shortcut(true, "delete", false));
        assert!(should_block_canvas_shortcut(true, "backspace", false));
        assert!(should_block_canvas_shortcut(true, "z", true));
        assert!(should_block_canvas_shortcut(true, "y", true));
        assert!(should_block_canvas_shortcut(true, "d", true));
        assert!(should_block_canvas_shortcut(true, "g", true));
        assert!(should_block_canvas_shortcut(true, "s", true));
        assert!(should_block_canvas_shortcut(true, "up", false));
        assert!(should_block_canvas_shortcut(true, "arrowleft", false));
        assert!(should_block_canvas_shortcut(true, "r", false));
        assert!(!should_block_canvas_shortcut(false, "delete", false));
        assert!(!should_block_canvas_shortcut(false, "z", true));
        assert!(!should_block_canvas_shortcut(false, "d", true));
        assert!(!should_block_canvas_shortcut(true, "escape", false));
    }

    #[test]
    fn layer_tree_collapse_hides_nested_descendants() {
        let mk = |id, parent_id, depth, has_children| LayerItem {
            id,
            parent_id,
            name: format!("L{id}"),
            kind: if has_children { "Frame" } else { "Rectangle" }.into(),
            depth,
            visible: true,
            locked: false,
            selected: false,
            has_children,
        };
        let layers = vec![
            mk(1, None, 0, true),
            mk(2, Some(1), 1, true),
            mk(3, Some(2), 2, false),
            mk(4, Some(1), 1, false),
            mk(5, None, 0, false),
        ];

        let mut collapsed = HashSet::new();
        assert_eq!(
            visible_layer_indices(&layers, &collapsed),
            vec![0, 1, 2, 3, 4]
        );

        // Collapse inner group (id=2): hides id=3 only
        collapsed.insert(2);
        assert_eq!(visible_layer_indices(&layers, &collapsed), vec![0, 1, 3, 4]);

        // Collapse outer frame (id=1): hides id=2, 3, 4
        collapsed.insert(1);
        assert_eq!(visible_layer_indices(&layers, &collapsed), vec![0, 4]);
    }

    #[test]
    fn build_effect_json_matches_figcraft_schema() {
        let shadow = build_effect_json(
            "dropShadow",
            true,
            3.0,
            6.0,
            12.0,
            0.0,
            Some("#EF4444"),
            0.5,
        );
        assert_eq!(shadow["type"], "dropShadow");
        assert_eq!(shadow["visible"], true);
        assert_eq!(shadow["offset"], json!([3.0, 6.0]));
        assert_eq!(shadow["radius"], 12.0);

        let blur = build_effect_json("layerBlur", false, 0.0, 0.0, 10.0, 0.0, None, 1.0);
        assert_eq!(blur["type"], "layerBlur");
        assert_eq!(blur["visible"], false);
        assert_eq!(blur["radius"], 10.0);

        // Verify engine accepts both payloads directly via effect.set
        let session = CoreSession::new();
        session
            .run_command(
                "node.create",
                &json!({"type": "rectangle", "x": 0.0, "y": 0.0, "width": 50.0, "height": 50.0})
                    .to_string(),
            )
            .unwrap();
        let id = session.document_overview().unwrap().selection[0];
        session
            .run_command(
                "effect.add",
                &json!({"ids": [id], "type": "dropShadow"}).to_string(),
            )
            .unwrap();
        session
            .run_command(
                "effect.set",
                &json!({"ids": [id], "index": 0, "effect": shadow}).to_string(),
            )
            .unwrap();
        session
            .run_command(
                "effect.set",
                &json!({"ids": [id], "index": 0, "effect": blur}).to_string(),
            )
            .unwrap();
    }

    #[test]
    fn studio_text_defaults_and_typography_parsers_work() {
        assert_eq!(default_studio_text_hex_for_bg("#FFFFFF"), "#111827");
        assert_eq!(default_studio_text_hex_for_bg("#111827"), "#F8FAFC");
        assert_eq!(localize_node_kind("Text"), "文本");
        assert_eq!(localize_node_kind("Rectangle"), "矩形");
        assert_eq!(localize_node_kind("Frame"), "画框");

        assert_eq!(parse_line_height_prop("Auto"), Some(json!("auto")));
        assert_eq!(parse_line_height_prop("150%"), Some(json!("150%")));
        assert_eq!(parse_line_height_prop("28"), Some(json!(28.0)));
        assert_eq!(parse_line_height_prop("bad"), None);
    }

    #[test]
    fn studio_canvas_backdrop_links_theme_and_avoids_pitch_black() {
        // GitHub Light: sidebar #F6F8FA, muted #F0F3F6, bg #FFFFFF -> canvas stays light & distinct from sidebar
        let light_canvas = derive_studio_canvas_backdrop_rgb(false, 0xF6F8FA, 0xF0F3F6, 0xFFFFFF);
        assert!(rgb_luma(light_canvas) >= 0.78);
        assert!((rgb_luma(light_canvas) - rgb_luma(0xF6F8FA)).abs() >= 0.02);

        // GitHub Dark: sidebar #161B22, muted #21262D, bg #0D1117 -> canvas is lifted above pitch-black & distinct from sidebar
        let dark_canvas = derive_studio_canvas_backdrop_rgb(true, 0x161B22, 0x21262D, 0x0D1117);
        assert!(rgb_luma(dark_canvas) >= 0.14);
        assert!(rgb_luma(dark_canvas) > rgb_luma(0x161B22) + 0.04);

        // Extreme near-black dark theme still lifts canvas above dead black
        let extreme_dark = derive_studio_canvas_backdrop_rgb(true, 0x050505, 0x0A0A0A, 0x000000);
        assert!(rgb_luma(extreme_dark) >= 0.14);
    }

    #[test]
    fn history_labels_are_localized_to_chinese() {
        assert_eq!(localize_history_label("Frame selection"), "框选为画框");
        assert_eq!(localize_history_label("Group selection"), "编组");
        assert_eq!(localize_history_label("Change selection color"), "替换选区颜色");
        assert_eq!(localize_history_label("Add auto layout"), "添加自动布局");
        assert_eq!(localize_history_label("Set properties"), "修改属性");
        assert_eq!(localize_history_label("Flip horizontal"), "水平翻转");
        assert_eq!(localize_history_label("Scale"), "等比缩放");
        assert_eq!(localize_history_label("Rectangle"), "创建矩形");
        assert_eq!(localize_history_label("Remove stroke"), "移除描边");
    }
}
