use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasViewEvent, DocumentOverview, EffectItemSnapshot, ExportConfig, ExportKind,
    ExportScope, LayerItem, RectF, RenderBackground, SessionPort,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::accordion::Accordion;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::empty::{Empty, EmptyDescription, EmptyHeader};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInput};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::toolbar::{Toolbar, ToolbarGroup};
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, IndexPath, Selectable as _, Sizable as _, Size,
    StyledExt as _, VirtualListScrollHandle, WindowExt as _, h_flex, notification::Notification,
    v_flex, v_virtual_list,
};
use gpui_kit::gpui::{
    Anchor, App, AppContext as _, Context, Entity, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px, rgb, size,
};
use serde_json::json;
use std::collections::HashSet;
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
        let config = ExportConfig::default();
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
                        window.push_notification(Notification::error(format!("导出失败：{err}")), cx);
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
                    .child(div().text_xs().font_medium().text_color(fg).child("导出格式"))
                    .child(
                        TabBar::new("studio-export-format")
                            .segmented()
                            .with_size(Size::Small)
                            .selected_index(fmt_idx)
                            .children(
                                formats
                                    .iter()
                                    .map(|(_, label)| Tab::new().label(*label).disabled(self.exporting)),
                            )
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
                            .child(div().text_xs().font_medium().text_color(fg).child("分辨率倍率"))
                            .child(
                                Tag::secondary().small().child(if supports_scale {
                                    format!("{out_w} × {out_h} px")
                                } else {
                                    "矢量输出（无损缩放）".into()
                                }),
                            ),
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
                            .child(div().text_xs().font_medium().text_color(fg).child("WebP 图片质量"))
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
                    .child(div().text_xs().font_medium().text_color(fg).child("导出范围"))
                    .child(
                        TabBar::new("studio-export-scope")
                            .segmented()
                            .with_size(Size::Small)
                            .selected_index(usize::from(self.config.scope == ExportScope::Selection))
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
                    .child(
                        div().text_xs().font_medium().text_color(fg).child(
                            if self.config.transparent_background {
                                "背景：透明背景"
                            } else {
                                "背景：包含画布背景色"
                            },
                        ),
                    )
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
                    .child(div().text_xs().font_medium().text_color(fg).child("输出目录"))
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
                            .label(if self.exporting { "正在导出…" } else { "开始导出" })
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
    collapsed_layers: HashSet<u64>,
    _canvas_sub: Subscription,
}

#[derive(Clone, Debug)]
struct StudioFontItem {
    family: String,
    label: SharedString,
}

impl SelectItem for StudioFontItem {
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

/// 右侧属性检查器输入框状态（纯输入缓冲，权威文档状态始终归 `CoreSession`）。
struct InspectorInputs {
    synced_node: Option<u64>,
    x: Entity<InputState>,
    y: Entity<InputState>,
    w: Entity<InputState>,
    h: Entity<InputState>,
    rotation: Entity<InputState>,
    opacity: Entity<InputState>,
    radius: Entity<InputState>,
    radius_tl: Entity<InputState>,
    radius_tr: Entity<InputState>,
    radius_br: Entity<InputState>,
    radius_bl: Entity<InputState>,
    al_gap: Entity<InputState>,
    al_pad: Entity<InputState>,
    fill: Entity<InputState>,
    stroke: Entity<InputState>,
    stroke_weight: Entity<InputState>,
    eff_offset_x: Entity<InputState>,
    eff_offset_y: Entity<InputState>,
    eff_radius: Entity<InputState>,
    eff_color_hex: Entity<InputState>,
    eff_color_picker: Entity<ColorPickerState>,
    text_chars: Entity<InputState>,
    font_family: Entity<InputState>,
    font_select: Entity<SelectState<SearchableVec<StudioFontItem>>>,
    font_size: Entity<InputState>,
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
            &self.al_gap,
            &self.al_pad,
            &self.fill,
            &self.stroke,
            &self.stroke_weight,
            &self.eff_offset_x,
            &self.eff_offset_y,
            &self.eff_radius,
            &self.eff_color_hex,
            &self.text_chars,
            &self.font_family,
            &self.font_size,
            &self.page_bg,
            &self.page_rename,
        ]
        .iter()
        .any(|input| input.focus_handle(cx).is_focused(window))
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
    left_panel_override: Option<bool>,
    right_panel_override: Option<bool>,
    /// Accordion 折叠状态：[0]=位置与尺寸, [1]=自动布局, [2]=填充, [3]=描边, [4]=效果, [5]=字体排版
    inspector_open_sections: [bool; 6],
    independent_corners_open: bool,
    selected_effect_idx: Option<usize>,
    renaming_page_id: Option<u64>,
    last_context_world_pos: Option<[f32; 2]>,
    layers_scroll: VirtualListScrollHandle,
    inputs: InspectorInputs,
}

impl StudioShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = Self::build_inspector_inputs(window, cx);
        let mut shell = Self {
            services,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            busy_op: None,
            quit_after_save: false,
            status_message: None,
            inspector_error: None,
            left_panel_override: None,
            right_panel_override: None,
            inspector_open_sections: [true, true, true, true, true, true],
            independent_corners_open: false,
            selected_effect_idx: None,
            renaming_page_id: None,
            last_context_world_pos: None,
            layers_scroll: VirtualListScrollHandle::new(),
            inputs,
        };
        shell.open_new_blank_tab(window, cx);
        shell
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
        let x = make("X", window, cx);
        let y = make("Y", window, cx);
        let w = make("W", window, cx);
        let h = make("H", window, cx);
        let rotation = make("0°", window, cx);
        let opacity = make("100", window, cx);
        let radius = make("0", window, cx);
        let radius_tl = make("0", window, cx);
        let radius_tr = make("0", window, cx);
        let radius_br = make("0", window, cx);
        let radius_bl = make("0", window, cx);
        let al_gap = make("8", window, cx);
        let al_pad = make("16", window, cx);
        let fill = make("#RRGGBB", window, cx);
        let stroke = make("#RRGGBB", window, cx);
        let stroke_weight = make("1", window, cx);
        let eff_offset_x = make("0", window, cx);
        let eff_offset_y = make("4", window, cx);
        let eff_radius = make("8", window, cx);
        let eff_color_hex = make("#000000", window, cx);
        let eff_color_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let text_chars = make("文本内容", window, cx);
        let font_family = make("字体", window, cx);
        let font_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(studio_font_items()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let font_size = make("16", window, cx);
        let page_bg = make("#FFFFFF", window, cx);
        let page_rename = make("输入页面名称", window, cx);
        let fill_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let stroke_picker = cx.new(|cx| ColorPickerState::new(window, cx));
        let page_bg_picker = cx.new(|cx| ColorPickerState::new(window, cx));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &font_select,
            window,
            |this, _, ev: &SelectEvent<SearchableVec<StudioFontItem>>, window, cx| {
                if let SelectEvent::Confirm(Some(family)) = ev {
                    let family = family.clone();
                    if let Some(node_id) = this
                        .active_tab()
                        .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                    {
                        this.run_active_command(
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
            &fill_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    if let Some(node_id) = this
                        .active_tab()
                        .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                    {
                        this.run_active_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"fill": hex}}).to_string(),
                            window,
                            cx,
                        );
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &stroke_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    if let Some(node_id) = this
                        .active_tab()
                        .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id))
                    {
                        this.run_active_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"stroke": hex}}).to_string(),
                            window,
                            cx,
                        );
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &eff_color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    this.inputs.eff_color_hex.update(cx, |s, cx| {
                        s.set_value(hex.clone(), window, cx);
                    });
                    this.commit_selected_effect(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &page_bg_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    let hex = color.to_hex();
                    this.run_active_command(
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
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            subs.push(
                cx.subscribe_in(input, window, move |this, _, ev, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_inspector_field(field, window, cx);
                    }
                }),
            );
        };

        bind_commit(&mut subs, &x, "x", window, cx);
        bind_commit(&mut subs, &y, "y", window, cx);
        bind_commit(&mut subs, &w, "width", window, cx);
        bind_commit(&mut subs, &h, "height", window, cx);
        bind_commit(&mut subs, &rotation, "rotation", window, cx);
        bind_commit(&mut subs, &opacity, "opacity", window, cx);
        bind_commit(&mut subs, &radius, "cornerRadius", window, cx);
        bind_commit(&mut subs, &radius_tl, "cornerRadii", window, cx);
        bind_commit(&mut subs, &radius_tr, "cornerRadii", window, cx);
        bind_commit(&mut subs, &radius_br, "cornerRadii", window, cx);
        bind_commit(&mut subs, &radius_bl, "cornerRadii", window, cx);
        bind_commit(&mut subs, &al_gap, "alGap", window, cx);
        bind_commit(&mut subs, &al_pad, "alPad", window, cx);
        bind_commit(&mut subs, &fill, "fill", window, cx);
        bind_commit(&mut subs, &stroke, "stroke", window, cx);
        bind_commit(&mut subs, &stroke_weight, "strokeWeight", window, cx);
        bind_commit(&mut subs, &eff_offset_x, "effect", window, cx);
        bind_commit(&mut subs, &eff_offset_y, "effect", window, cx);
        bind_commit(&mut subs, &eff_radius, "effect", window, cx);
        bind_commit(&mut subs, &eff_color_hex, "effect", window, cx);
        bind_commit(&mut subs, &text_chars, "characters", window, cx);
        bind_commit(&mut subs, &font_family, "fontFamily", window, cx);
        bind_commit(&mut subs, &font_size, "fontSize", window, cx);
        bind_commit(&mut subs, &page_bg, "pageBg", window, cx);

        InspectorInputs {
            synced_node: None,
            x,
            y,
            w,
            h,
            rotation,
            opacity,
            radius,
            radius_tl,
            radius_tr,
            radius_br,
            radius_bl,
            al_gap,
            al_pad,
            fill,
            stroke,
            stroke_weight,
            eff_offset_x,
            eff_offset_y,
            eff_radius,
            eff_color_hex,
            eff_color_picker,
            text_chars,
            font_family,
            font_select,
            font_size,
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
        self.status_message = Some("已从极速截图无缝转入工作台".into());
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
            window.push_notification(Notification::info("工作台正在处理文件，请稍候"), cx);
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
                        shell.push_session_tab(session, window, cx);
                        shell.status_message = Some("文件已打开".into());
                    }
                    Err(err) => {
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
        let session_port: Arc<dyn SessionPort> = session.clone();
        let canvas = cx.new(|cx| {
            FigCanvasView::new(CanvasMode::Studio, session_port, None, window, cx)
                .with_background(RenderBackground::PageDefault)
        });
        let canvas_sub = cx.subscribe_in(&canvas, window, move |this, _, ev, window, cx| {
            match ev {
                CanvasViewEvent::ContextMenuRequested { world_pos, .. } => {
                    this.last_context_world_pos = Some(*world_pos);
                }
                CanvasViewEvent::DocumentChanged | CanvasViewEvent::ViewportChanged { .. } => {
                    if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == tab_id) {
                        match tab.session.document_overview() {
                            Ok(overview) => tab.overview = overview,
                            Err(err) => this.status_message = Some(err),
                        }
                    }
                    if this.active_tab().is_some_and(|tab| tab.id == tab_id) {
                        this.sync_inspector_inputs(window, cx);
                    }
                    cx.notify();
                }
                CanvasViewEvent::Pointer { .. } => {}
            }
        });
        let overview = session.document_overview().unwrap_or_else(|e| {
            self.status_message = Some(e);
            empty_overview()
        });
        self.tabs.push(StudioTab {
            id: tab_id,
            session,
            canvas,
            overview,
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
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        match tab.session.run_command(cmd_id, params_json) {
            Ok(()) => {
                self.status_message = None;
                let canvas = tab.canvas.clone();
                canvas.update(cx, |c, cx| c.notify_document_changed(cx));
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
        let page_bg = tab.overview.page_background_hex.clone();
        set_input_if_unfocused(&self.inputs.page_bg, &page_bg, window, cx);
        sync_color_picker_from_hex(&self.inputs.page_bg_picker, Some(&page_bg), window, cx);

        let Some(insp) = tab.overview.inspector.clone() else {
            self.inputs.synced_node = None;
            return;
        };
        let node_changed = self.inputs.synced_node != Some(insp.node_id);
        if node_changed {
            self.inspector_error = None;
            let has_distinct_corners = insp
                .corner_radii
                .iter()
                .any(|&r| (r - insp.corner_radii[0]).abs() > 1e-4);
            self.independent_corners_open = has_distinct_corners;
            self.selected_effect_idx = if insp.effects.is_empty() { None } else { Some(0) };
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

        let set_val = |entity: &Entity<InputState>,
                       text: String,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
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
        if let Some(al) = &insp.auto_layout {
            set_val(&self.inputs.al_gap, format!("{:.1}", al.gap), window, cx);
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
        if let Some(eff) = self
            .selected_effect_idx
            .and_then(|idx| insp.effects.get(idx))
        {
            self.sync_selected_effect_inputs(eff, node_changed, window, cx);
        }
        if let Some(text) = insp.text {
            set_val(&self.inputs.text_chars, text.characters, window, cx);
            set_val(&self.inputs.font_family, text.font_family.clone(), window, cx);
            self.inputs.font_select.update(cx, |sel, cx| {
                sel.set_selected_value(&text.font_family, window, cx);
            });
            set_val(
                &self.inputs.font_size,
                format!("{:.1}", text.font_size),
                window,
                cx,
            );
        }
    }

    fn sync_selected_effect_inputs(
        &self,
        eff: &EffectItemSnapshot,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let hex = eff.color_hex.clone().unwrap_or_else(|| "#000000".into());
        set_val(&self.inputs.eff_color_hex, hex.clone(), window, cx);
        sync_color_picker_from_hex(&self.inputs.eff_color_picker, Some(hex.as_str()), window, cx);
    }

    fn begin_page_rename(&mut self, page_id: u64, name: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    fn commit_selected_effect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let Some(radius) = read_f64(&self.inputs.eff_radius, cx) else {
            self.inspector_error = Some("模糊半径必须是有效数值".into());
            cx.notify();
            return;
        };
        let (ox, oy, hex) = if matches!(eff.kind.as_str(), "dropShadow" | "innerShadow") {
            let Some(ox) = read_f64(&self.inputs.eff_offset_x, cx) else {
                self.inspector_error = Some("阴影偏移 X 必须是有效数值".into());
                cx.notify();
                return;
            };
            let Some(oy) = read_f64(&self.inputs.eff_offset_y, cx) else {
                self.inspector_error = Some("阴影偏移 Y 必须是有效数值".into());
                cx.notify();
                return;
            };
            let raw_hex = self.inputs.eff_color_hex.read(cx).value().trim().to_string();
            (ox, oy, Some(raw_hex))
        } else {
            (0.0, 0.0, None)
        };
        let payload = build_effect_json(
            &eff.kind,
            eff.visible,
            ox,
            oy,
            radius.max(0.0),
            eff.spread,
            hex.as_deref().or(eff.color_hex.as_deref()),
            eff.color_alpha,
        );
        self.inspector_error = None;
        self.run_active_command(
            "effect.set",
            &json!({"ids": [insp.node_id], "index": idx, "effect": payload}).to_string(),
            window,
            cx,
        );
    }

    fn commit_inspector_field(&mut self, field: &str, window: &mut Window, cx: &mut Context<Self>) {
        if field == "pageBg" {
            let val = self.inputs.page_bg.read(cx).value().to_string();
            if !val.trim().is_empty() {
                self.run_active_command(
                    "page.setBackground",
                    &json!({"color": val.trim()}).to_string(),
                    window,
                    cx,
                );
            }
            return;
        }
        if field == "effect" {
            self.commit_selected_effect(window, cx);
            return;
        }
        let Some(insp) = self.active_tab().and_then(|t| t.overview.inspector.clone()) else {
            return;
        };
        let node_id = insp.node_id;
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
                .map(|v| json!({"width": v})),
            "height" => read_f64(&self.inputs.h, cx)
                .filter(|v| *v > 0.0)
                .map(|v| json!({"height": v})),
            "rotation" => read_f64(&self.inputs.rotation, cx).map(|v| json!({"rotation": v})),
            "opacity" => read_f64(&self.inputs.opacity, cx)
                .map(|v| json!({"opacity": (v / 100.0).clamp(0.0, 1.0)})),
            "cornerRadius" => {
                read_f64(&self.inputs.radius, cx).map(|v| json!({"cornerRadius": v.max(0.0)}))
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
            "alGap" => read_f64(&self.inputs.al_gap, cx).map(|v| json!({"gap": v.max(0.0)})),
            "alPad" => read_f64(&self.inputs.al_pad, cx).map(|v| json!({"padding": v.max(0.0)})),
            "fill" => {
                let s = self.inputs.fill.read(cx).value().trim().to_string();
                if s.is_empty() {
                    Some(json!({"fill": "none"}))
                } else {
                    Some(json!({"fill": s}))
                }
            }
            "stroke" => {
                let s = self.inputs.stroke.read(cx).value().trim().to_string();
                if s.is_empty() {
                    Some(json!({"stroke": "none"}))
                } else {
                    Some(json!({"stroke": s}))
                }
            }
            "strokeWeight" => read_f64(&self.inputs.stroke_weight, cx)
                .map(|v| json!({"strokeWeight": v.max(0.0)})),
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
            _ => None,
        };

        if let Some(props) = props {
            self.inspector_error = None;
            self.run_active_command(
                "node.set",
                &json!({"id": node_id, "props": props}).to_string(),
                window,
                cx,
            );
        } else {
            let msg = format!("属性 {field} 的输入无效，请输入有效数值");
            self.inspector_error = Some(msg.clone());
            window.push_notification(Notification::error(msg), cx);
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
                pages_list = pages_list.child(
                    Input::new(&self.inputs.page_rename)
                        .with_size(Size::XSmall),
                );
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
                            div().flex_1().min_w_0().child(
                                Button::new(("studio-page", pid))
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .toggled(active)
                                    .w_full()
                                    .label(pname)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_active_command(
                                            "page.select",
                                            &json!({"id": pid}).to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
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
                .child(
                    Empty::new().p_3().header(
                        EmptyHeader::new()
                            .description(
                                EmptyDescription::new()
                                    .child("画板暂无图层，请使用顶部工具创建或导入 SVG"),
                            ),
                    ),
                )
                .into_any_element()
        } else {
            let item_sizes = Rc::new(vec![size(px(220.0), px(28.0)); visible_count]);
            let vis_indices_for_list = visible_indices.clone();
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
                                        .child(layer.name.clone()),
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

        v_flex()
            .size_full()
            .min_w_0()
            .overflow_hidden()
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
            )
    }

    fn render_right_inspector(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;

        let mut panel = v_flex()
            .id("studio-inspector-scroll")
            .size_full()
            .min_w_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .on_key_down(cx.listener(Self::on_inspector_key_down));

        if let Some(err) = &self.inspector_error {
            panel = panel.child(
                Alert::error("studio-insp-err", err.clone())
                    .with_size(Size::Small)
                    .title("属性输入无效"),
            );
        }

        if let Some(insp) = &overview.inspector {
            let node_id = insp.node_id;
            let is_frame = insp.is_frame;
            let has_text = insp.text.is_some();
            let sel_count = overview.selection.len();
            let can_align = sel_count >= 2 || (sel_count == 1 && insp.has_parent_frame);
            let can_distribute = sel_count >= 3;
            let featured_node_colors = featured_node_palette();

            // 1. 顶部对齐与等距分布工具条
            let align_bar = can_align.then(|| {
                let align_cmds: &[(&str, ActionIcon, &str)] = &[
                    ("左对齐", ActionIcon::AlignLeft, "align.left"),
                    ("水平居中", ActionIcon::AlignHCenter, "align.hcenter"),
                    ("右对齐", ActionIcon::AlignRight, "align.right"),
                    ("顶对齐", ActionIcon::AlignTop, "align.top"),
                    ("垂直居中", ActionIcon::AlignVCenter, "align.vcenter"),
                    ("底对齐", ActionIcon::AlignBottom, "align.bottom"),
                ];
                let mut grp = ButtonGroup::new("studio-align-group")
                    .ghost()
                    .compact()
                    .with_size(Size::XSmall);
                for (i, &(tip, ic, cmd)) in align_cmds.iter().enumerate() {
                    grp = grp.child(
                        Button::new(("studio-align", i))
                            .ghost()
                            .compact()
                            .icon(icon(ic))
                            .accessibility_label(tip)
                            .tooltip(tip)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_active_command(cmd, "{}", window, cx);
                            })),
                    );
                }
                let dist_grp = ButtonGroup::new("studio-dist-group")
                    .ghost()
                    .compact()
                    .with_size(Size::XSmall)
                    .child(
                        Button::new("studio-dist-h")
                            .ghost()
                            .compact()
                            .disabled(!can_distribute)
                            .icon(icon(ActionIcon::DistributeH))
                            .accessibility_label("水平等距分布")
                            .tooltip("水平等距分布（需选中 ≥3 个图层）")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_active_command("distribute.horizontal", "{}", window, cx);
                            })),
                    )
                    .child(
                        Button::new("studio-dist-v")
                            .ghost()
                            .compact()
                            .disabled(!can_distribute)
                            .icon(icon(ActionIcon::DistributeV))
                            .accessibility_label("垂直等距分布")
                            .tooltip("垂直等距分布（需选中 ≥3 个图层）")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_active_command("distribute.vertical", "{}", window, cx);
                            })),
                    );
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(grp)
                    .child(Separator::vertical().h(px(14.0)))
                    .child(dist_grp)
            });

            // 2. 多选矢量图形布尔运算条
            let bool_bar = overview.can_boolean_ops.then(|| {
                let bool_cmds: &[(&str, ActionIcon, &str)] = &[
                    ("联合 (Union)", ActionIcon::BoolUnion, "bool.union"),
                    ("减去 (Subtract)", ActionIcon::BoolSubtract, "bool.subtract"),
                    ("相交 (Intersect)", ActionIcon::BoolIntersect, "bool.intersect"),
                    ("差集 (Exclude)", ActionIcon::BoolExclude, "bool.exclude"),
                ];
                let mut grp = ButtonGroup::new("studio-bool-group")
                    .secondary()
                    .compact()
                    .with_size(Size::XSmall);
                for (i, &(tip, ic, cmd)) in bool_cmds.iter().enumerate() {
                    grp = grp.child(
                        Button::new(("studio-bool", i))
                            .secondary()
                            .compact()
                            .icon(icon(ic))
                            .accessibility_label(tip)
                            .tooltip(tip)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_active_command(cmd, "{}", window, cx);
                            })),
                    );
                }
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(muted).child("布尔运算"))
                    .child(grp)
            });

            // 3. 位置与尺寸 + 统一/独立四角圆角
            let mut geometry_section = v_flex()
                .gap_2()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(labeled_number_input("X", &self.inputs.x))
                        .child(labeled_number_input("Y", &self.inputs.y)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(labeled_number_input("宽", &self.inputs.w))
                        .child(labeled_number_input("高", &self.inputs.h)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(labeled_number_input("旋转°", &self.inputs.rotation))
                        .child(labeled_number_input("透明%", &self.inputs.opacity)),
                );

            if insp.supports_corners {
                let ind_open = self.independent_corners_open;
                geometry_section = geometry_section.child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(labeled_number_input("圆角", &self.inputs.radius))
                        .child(
                            Button::new("insp-toggle-ind-corners")
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .toggled(ind_open)
                                .icon(icon(ActionIcon::CornerIndependent))
                                .tooltip(if ind_open {
                                    "收起独立四角圆角"
                                } else {
                                    "展开独立四角圆角"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.independent_corners_open = !this.independent_corners_open;
                                    cx.notify();
                                })),
                        ),
                );
                if ind_open {
                    geometry_section = geometry_section
                        .child(
                            h_flex()
                                .gap_2()
                                .min_w_0()
                                .child(labeled_number_input("左上", &self.inputs.radius_tl))
                                .child(labeled_number_input("右上", &self.inputs.radius_tr)),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .min_w_0()
                                .child(labeled_number_input("右下", &self.inputs.radius_br))
                                .child(labeled_number_input("左下", &self.inputs.radius_bl)),
                        );
                }
            }

            // 4. 自动布局（仅 Frame / Component）
            let auto_layout_section = is_frame.then(|| {
                let enabled = insp.auto_layout.is_some();
                let mut sec = v_flex().gap_2().min_w_0().child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(div().text_xs().child("启用自动布局"))
                        .child(
                            Switch::new("insp-autolayout-switch")
                                .with_size(Size::Small)
                                .checked(enabled)
                                .on_change(cx.listener(move |this, on, window, cx| {
                                    if *on {
                                        this.run_active_command(
                                            "layout.add",
                                            &json!({"ids": [node_id], "direction": "vertical"})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    } else {
                                        this.run_active_command(
                                            "layout.remove",
                                            &json!({"ids": [node_id]}).to_string(),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        ),
                );
                if let Some(al) = &insp.auto_layout {
                    let is_h = al.direction == "horizontal";
                    let is_v = al.direction == "vertical";
                    let cur_main = al.main_align.clone();
                    let cur_cross = al.cross_align.clone();
                    sec = sec
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(div().text_xs().text_color(muted).child("方向"))
                                .child(
                                    ButtonGroup::new("insp-al-dir")
                                        .secondary()
                                        .compact()
                                        .with_size(Size::XSmall)
                                        .child(
                                            Button::new("insp-al-dir-h")
                                                .secondary()
                                                .compact()
                                                .selected(is_h)
                                                .label("横向")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"layout": "horizontal"}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("insp-al-dir-v")
                                                .secondary()
                                                .compact()
                                                .selected(is_v)
                                                .label("纵向")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"layout": "vertical"}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .min_w_0()
                                .child(labeled_number_input("间距", &self.inputs.al_gap))
                                .child(labeled_number_input("边距", &self.inputs.al_pad)),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(div().text_xs().text_color(muted).child("主轴"))
                                .child({
                                    let mut g = ButtonGroup::new("insp-al-main")
                                        .ghost()
                                        .compact()
                                        .with_size(Size::XSmall);
                                    for (idx, (label, val)) in [
                                        ("起", "min"),
                                        ("中", "center"),
                                        ("终", "max"),
                                        ("两端", "spaceBetween"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    {
                                        g = g.child(
                                            Button::new(("insp-al-main", idx))
                                                .ghost()
                                                .compact()
                                                .toggled(cur_main == val)
                                                .label(label)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"mainAlign": val}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        );
                                    }
                                    g
                                }),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(div().text_xs().text_color(muted).child("交叉"))
                                .child({
                                    let mut g = ButtonGroup::new("insp-al-cross")
                                        .ghost()
                                        .compact()
                                        .with_size(Size::XSmall);
                                    for (idx, (label, val)) in
                                        [("起点", "min"), ("居中", "center"), ("终点", "max")]
                                            .into_iter()
                                            .enumerate()
                                    {
                                        g = g.child(
                                            Button::new(("insp-al-cross", idx))
                                                .ghost()
                                                .compact()
                                                .toggled(cur_cross == val)
                                                .label(label)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.run_active_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"crossAlign": val}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        );
                                    }
                                    g
                                }),
                        );
                }
                sec
            });

            let fill_section = v_flex().gap_2().min_w_0().child(
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .items_center()
                    .child(
                        ColorPicker::new(&self.inputs.fill_picker)
                            .with_size(Size::Small)
                            .anchor(Anchor::TopRight)
                            .accessibility_label("选择填充色")
                            .featured_colors(featured_node_colors.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.inputs.fill).with_size(Size::Small)),
                    )
                    .child(
                        Button::new("insp-fill-clear")
                            .with_size(Size::XSmall)
                            .ghost()
                            .compact()
                            .icon(icon(ActionIcon::Close))
                            .tooltip("清除填充")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_active_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"fill": "none"}}).to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            );

            let stroke_section = v_flex().gap_2().min_w_0().child(
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .items_center()
                    .child(
                        ColorPicker::new(&self.inputs.stroke_picker)
                            .with_size(Size::Small)
                            .anchor(Anchor::TopRight)
                            .accessibility_label("选择描边色")
                            .featured_colors(featured_node_colors.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.inputs.stroke).with_size(Size::Small)),
                    )
                    .child(
                        div().w(px(58.0)).flex_shrink_0().child(
                            NumberInput::new(&self.inputs.stroke_weight)
                                .with_size(Size::Small)
                                .stepper(false)
                                .accessibility_label("描边粗细"),
                        ),
                    ),
            );

            // 5. 效果栈（添加 / 开关 / 参数调节 / 删除）
            let mut effects_section = v_flex().gap_2().min_w_0().child(
                ButtonGroup::new("insp-effect-add-group")
                    .secondary()
                    .compact()
                    .with_size(Size::XSmall)
                    .child(
                        Button::new("insp-add-drop-shadow")
                            .secondary()
                            .compact()
                            .icon(icon(ActionIcon::Add))
                            .label("投影")
                            .tooltip("添加投影效果")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_effect_kind("dropShadow", window, cx);
                            })),
                    )
                    .child(
                        Button::new("insp-add-layer-blur")
                            .secondary()
                            .compact()
                            .icon(icon(ActionIcon::Add))
                            .label("图层模糊")
                            .tooltip("添加图层模糊")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_effect_kind("layerBlur", window, cx);
                            })),
                    )
                    .child(
                        Button::new("insp-add-bg-blur")
                            .secondary()
                            .compact()
                            .icon(icon(ActionIcon::Add))
                            .label("背景模糊")
                            .tooltip("添加背景模糊")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_effect_kind("backgroundBlur", window, cx);
                            })),
                    ),
            );

            if insp.effects.is_empty() {
                effects_section = effects_section.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("暂无效果，点击上方按钮添加投影或模糊"),
                );
            } else {
                let border_c = cx.theme().border;
                let active_bg = cx.theme().list_active;
                for eff in &insp.effects {
                    let eff_idx = eff.index;
                    let selected = self.selected_effect_idx == Some(eff_idx);
                    let eff_for_sel = eff.clone();
                    let eff_for_vis = eff.clone();
                    let summary = if matches!(eff.kind.as_str(), "dropShadow" | "innerShadow") {
                        format!(
                            "{} ({:.0},{:.0} · {:.0})",
                            localize_effect_kind(&eff.kind),
                            eff.offset_x,
                            eff.offset_y,
                            eff.radius
                        )
                    } else {
                        format!("{} (r:{:.0})", localize_effect_kind(&eff.kind), eff.radius)
                    };
                    let mut card = v_flex()
                        .gap_1p5()
                        .p_1p5()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(border_c)
                        .when(selected, |c| c.bg(active_bg))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id(("insp-eff-row", eff_idx))
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .cursor_pointer()
                                        .when(!eff.visible, |d| d.opacity(0.5))
                                        .child(summary)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.selected_effect_idx = Some(eff_idx);
                                            this.sync_selected_effect_inputs(
                                                &eff_for_sel,
                                                true,
                                                window,
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(("insp-eff-vis", eff_idx))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(if eff.visible {
                                            ActionIcon::Eye
                                        } else {
                                            ActionIcon::EyeOff
                                        }))
                                        .tooltip(if eff.visible { "关闭效果" } else { "启用效果" })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.toggle_effect_visibility(
                                                node_id,
                                                &eff_for_vis,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("insp-eff-del", eff_idx))
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(ActionIcon::Clear))
                                        .tooltip("删除效果")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.remove_effect_at(node_id, eff_idx, window, cx);
                                        })),
                                ),
                        );

                    if selected {
                        if matches!(eff.kind.as_str(), "dropShadow" | "innerShadow") {
                            card = card
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(labeled_number_input("X", &self.inputs.eff_offset_x))
                                        .child(labeled_number_input("Y", &self.inputs.eff_offset_y)),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .min_w_0()
                                        .items_center()
                                        .child(labeled_number_input("模糊", &self.inputs.eff_radius))
                                        .child(
                                            ColorPicker::new(&self.inputs.eff_color_picker)
                                                .with_size(Size::Small)
                                                .anchor(Anchor::TopRight)
                                                .accessibility_label("选择阴影颜色")
                                                .featured_colors(featured_node_colors.clone()),
                                        ),
                                );
                        } else {
                            card = card.child(labeled_number_input("半径", &self.inputs.eff_radius));
                        }
                    }

                    effects_section = effects_section.child(card);
                }
            }

            let mut section_slots: Vec<usize> = Vec::with_capacity(6);
            let mut acc = Accordion::new("studio-inspector-accordion")
                .multiple(true)
                .with_size(Size::Small)
                .item(|item| {
                    section_slots.push(0);
                    item.title("位置与尺寸")
                        .open(self.inspector_open_sections[0])
                        .child(geometry_section)
                });

            if let Some(al_sec) = auto_layout_section {
                acc = acc.item(|item| {
                    section_slots.push(1);
                    item.title("自动布局")
                        .open(self.inspector_open_sections[1])
                        .child(al_sec)
                });
            }

            acc = acc
                .item(|item| {
                    section_slots.push(2);
                    item.title("填充")
                        .open(self.inspector_open_sections[2])
                        .child(fill_section)
                })
                .item(|item| {
                    section_slots.push(3);
                    item.title("描边")
                        .open(self.inspector_open_sections[3])
                        .child(stroke_section)
                })
                .item(|item| {
                    section_slots.push(4);
                    item.title("效果")
                        .open(self.inspector_open_sections[4])
                        .child(effects_section)
                });

            if let Some(text) = &insp.text {
                let text_section = v_flex()
                    .gap_2()
                    .min_w_0()
                    .child(labeled_input("内容", &self.inputs.text_chars))
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .items_center()
                            .child(div().w(px(34.0)).flex_shrink_0().text_xs().child("字体"))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Select::new(&self.inputs.font_select)
                                        .with_size(Size::Small)
                                        .placeholder("选择字体"),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(div().w(px(34.0)).flex_shrink_0().text_xs().child("字色"))
                            .child(
                                ColorPicker::new(&self.inputs.fill_picker)
                                    .with_size(Size::Small)
                                    .anchor(Anchor::TopRight)
                                    .accessibility_label("选择文字颜色")
                                    .featured_colors(featured_node_palette()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.inputs.fill).with_size(Size::Small)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .items_center()
                            .child(labeled_number_input("字号", &self.inputs.font_size))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(self.align_btn(
                                        "左",
                                        "left",
                                        &text.text_align,
                                        node_id,
                                        cx,
                                    ))
                                    .child(self.align_btn(
                                        "中",
                                        "center",
                                        &text.text_align,
                                        node_id,
                                        cx,
                                    ))
                                    .child(self.align_btn(
                                        "右",
                                        "right",
                                        &text.text_align,
                                        node_id,
                                        cx,
                                    )),
                            ),
                    );
                acc = acc.item(|item| {
                    section_slots.push(5);
                    item.title("字体排版")
                        .open(self.inspector_open_sections[5])
                        .child(text_section)
                });
            }

            let _ = has_text;
            acc = acc.on_toggle_click(cx.listener(move |this, open_indices: &[usize], _, cx| {
                for (item_idx, &slot) in section_slots.iter().enumerate() {
                    this.inspector_open_sections[slot] = open_indices.contains(&item_idx);
                }
                cx.notify();
            }));

            panel = panel
                .when_some(align_bar, |p, bar| p.child(bar))
                .when_some(bool_bar, |p, bar| p.child(bar))
                .child(
                    h_flex()
                        .min_w_0()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(if sel_count > 1 {
                                    format!("已选中 {} 个图层", sel_count)
                                } else {
                                    insp.name.clone()
                                }),
                        )
                        .child(Tag::secondary().small().child(localize_node_kind(&insp.kind))),
                )
                .child(acc);
        } else {
            panel = panel
                .child(
                    GroupBox::new()
                        .outline()
                        .title("画布背景")
                        .child(
                            h_flex()
                                .gap_1p5()
                                .min_w_0()
                                .items_center()
                                .child(
                                    ColorPicker::new(&self.inputs.page_bg_picker)
                                        .with_size(Size::Small)
                                        .anchor(Anchor::TopRight)
                                        .accessibility_label("选择画布背景色")
                                        .featured_colors(featured_page_bg_palette()),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.inputs.page_bg).with_size(Size::Small),
                                    ),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("选择画布或图层节点以编辑属性"),
                );
        }

        panel
    }

    fn insert_blur_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = self
            .active_tab()
            .map(|t| {
                let vp = t.canvas.read(cx).viewport();
                (vp.origin_world[0] + 120.0, vp.origin_world[1] + 120.0)
            })
            .unwrap_or((120.0, 120.0));
        self.run_active_command(
            "capture.addMosaic",
            &json!({
                "x": x,
                "y": y,
                "width": 180.0,
                "height": 110.0,
                "mode": "blur",
                "radius": 18.0
            })
            .to_string(),
            window,
            cx,
        );
    }

    fn align_btn(
        &self,
        label: &'static str,
        value: &'static str,
        current: &str,
        node_id: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new(SharedString::from(format!("text-align-{value}")))
            .with_size(Size::XSmall)
            .ghost()
            .compact()
            .toggled(current == value)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_active_command(
                    "node.set",
                    &json!({"id": node_id, "props": {"textAlign": value}}).to_string(),
                    window,
                    cx,
                );
            }))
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
            .underline()
            .selected_index(self.active_tab)
            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                if *idx < this.tabs.len() {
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
            .border_b_1()
            .border_color(border)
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
            ("矩形 (R)", ActionIcon::ToolRect, "rectangle", "tool.rectangle"),
            ("椭圆 (O)", ActionIcon::ToolEllipse, "ellipse", "tool.ellipse"),
            ("直线 (L)", ActionIcon::ToolLine, "line", "tool.line"),
            ("箭头 (Shift+L)", ActionIcon::ToolArrow, "arrow", "tool.arrow"),
            ("文字 (T)", ActionIcon::ToolText, "text", "tool.text"),
        ];

        let mut tools_btn_group = ButtonGroup::new("studio-floating-tools")
            .ghost()
            .compact()
            .with_size(Size::XSmall);
        for (idx, &(tip, ic, tool_id, cmd)) in tools.iter().enumerate() {
            let active = active_overview.active_tool == tool_id;
            tools_btn_group = tools_btn_group.child(
                Button::new(("studio-tool", idx))
                    .ghost()
                    .compact()
                    .selected(active)
                    .icon(icon(ic))
                    .accessibility_label(tip)
                    .tooltip(tip)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_active_command(cmd, "{}", window, cx);
                    })),
            );
        }
        tools_btn_group = tools_btn_group.child(
            Button::new("studio-tool-blur")
                .ghost()
                .compact()
                .icon(icon(ActionIcon::ToolBlur))
                .accessibility_label("插入模糊块")
                .tooltip("插入模糊遮罩块")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.insert_blur_block(window, cx);
                })),
        );

        let history_group = ToolbarGroup::new("studio-floating-history")
            .label("撤销重做")
            .child(
                Button::new("studio-undo")
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::Undo))
                    .accessibility_label("撤销")
                    .tooltip("撤销 (Ctrl+Z)")
                    .disabled(!active_overview.can_undo || is_busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_active_command("edit.undo", "{}", window, cx);
                    })),
            )
            .child(
                Button::new("studio-redo")
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::Redo))
                    .accessibility_label("重做")
                    .tooltip("重做 (Ctrl+Y)")
                    .disabled(!active_overview.can_redo || is_busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_active_command("edit.redo", "{}", window, cx);
                    })),
            );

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
                    .child(history_group)
                    .content(Separator::vertical().h(px(16.0)))
                    .child(zoom_group),
            );

        let shell_for_ctx = cx.entity().clone();
        let canvas_pane = div()
            .id("studio-canvas-pane")
            .relative()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .children(active_canvas)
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
                split = split.child(
                    resizable_panel()
                        .size(px(236.0))
                        .size_range(px(180.0)..px(360.0))
                        .fixed()
                        .child(self.render_left_panel(&active_overview, cx)),
                );
            }
            split = split.child(
                resizable_panel()
                    .size_range(px(240.0)..Pixels::MAX)
                    .child(canvas_pane),
            );
            if vis.right {
                split = split.child(
                    resizable_panel()
                        .size(px(284.0))
                        .size_range(px(240.0)..px(420.0))
                        .fixed()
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

static EMPTY_COLLAPSED: std::sync::LazyLock<HashSet<u64>> =
    std::sync::LazyLock::new(HashSet::new);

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
        "Text" => "文字",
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

fn labeled_input(label: &'static str, state: &Entity<InputState>) -> impl IntoElement {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .items_center()
        .child(div().w(px(34.0)).flex_shrink_0().text_xs().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(state).with_size(Size::Small)),
        )
}

fn labeled_number_input(label: &'static str, state: &Entity<InputState>) -> impl IntoElement {
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .items_center()
        .child(div().w(px(34.0)).flex_shrink_0().text_xs().child(label))
        .child(
            div().flex_1().min_w_0().child(
                NumberInput::new(state)
                    .with_size(Size::Small)
                    .stepper(false)
                    .accessibility_label(label),
            ),
        )
}

fn short_kind_badge(kind: &str) -> &'static str {
    match kind {
        "Frame" => "[F]",
        "Group" => "[G]",
        "Rectangle" => "[R]",
        "Ellipse" => "[O]",
        "Text" => "[T]",
        "Line" => "[/]",
        "Vector" => "[V]",
        _ => "[#]",
    }
}

fn empty_overview() -> DocumentOverview {
    DocumentOverview {
        title: "未命名画板".into(),
        file_path: None,
        dirty: false,
        active_tool: "move".into(),
        page_id: 0,
        page_background_hex: "#FFFFFF".into(),
        pages: Vec::new(),
        layers: Vec::new(),
        selection: Vec::new(),
        inspector: None,
        can_undo: false,
        can_redo: false,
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
        assert_eq!(visible_layer_indices(&layers, &collapsed), vec![0, 1, 2, 3, 4]);

        // Collapse inner group (id=2): hides id=3 only
        collapsed.insert(2);
        assert_eq!(visible_layer_indices(&layers, &collapsed), vec![0, 1, 3, 4]);

        // Collapse outer frame (id=1): hides id=2, 3, 4
        collapsed.insert(1);
        assert_eq!(visible_layer_indices(&layers, &collapsed), vec![0, 4]);
    }

    #[test]
    fn build_effect_json_matches_figcraft_schema() {
        let shadow = build_effect_json("dropShadow", true, 3.0, 6.0, 12.0, 0.0, Some("#EF4444"), 0.5);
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
            .run_command("effect.add", &json!({"ids": [id], "type": "dropShadow"}).to_string())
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
}
