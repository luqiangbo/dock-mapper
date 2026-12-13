use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasViewEvent, DocumentOverview, ExportKind, RenderBackground, SessionPort,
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
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::separator::Separator;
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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StudioBusyOp {
    Open,
    Save,
    Import,
    Export(ExportKind),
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
        matches!(key, "z" | "y" | "a" | "c" | "v" | "x")
    } else {
        matches!(
            key,
            "delete" | "backspace" | "space" | "v" | "f" | "r" | "o" | "l" | "t"
        )
    }
}

struct StudioTab {
    id: u64,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    overview: DocumentOverview,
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
    fill: Entity<InputState>,
    stroke: Entity<InputState>,
    stroke_weight: Entity<InputState>,
    shadow_radius: Entity<InputState>,
    shadow_offset_y: Entity<InputState>,
    layer_blur: Entity<InputState>,
    bg_blur: Entity<InputState>,
    text_chars: Entity<InputState>,
    font_family: Entity<InputState>,
    font_select: Entity<SelectState<SearchableVec<StudioFontItem>>>,
    font_size: Entity<InputState>,
    page_bg: Entity<InputState>,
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
            &self.fill,
            &self.stroke,
            &self.stroke_weight,
            &self.shadow_radius,
            &self.shadow_offset_y,
            &self.layer_blur,
            &self.bg_blur,
            &self.text_chars,
            &self.font_family,
            &self.font_size,
            &self.page_bg,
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
    export_scale: f64,
    busy_op: Option<StudioBusyOp>,
    quit_after_save: bool,
    status_message: Option<String>,
    inspector_error: Option<String>,
    left_panel_override: Option<bool>,
    right_panel_override: Option<bool>,
    inspector_open_sections: [bool; 5],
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
            export_scale: 2.0,
            busy_op: None,
            quit_after_save: false,
            status_message: None,
            inspector_error: None,
            left_panel_override: None,
            right_panel_override: None,
            inspector_open_sections: [true, true, true, false, true],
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
        let fill = make("#RRGGBB", window, cx);
        let stroke = make("#RRGGBB", window, cx);
        let stroke_weight = make("1", window, cx);
        let shadow_radius = make("12", window, cx);
        let shadow_offset_y = make("6", window, cx);
        let layer_blur = make("8", window, cx);
        let bg_blur = make("16", window, cx);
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
        bind_commit(&mut subs, &fill, "fill", window, cx);
        bind_commit(&mut subs, &stroke, "stroke", window, cx);
        bind_commit(&mut subs, &stroke_weight, "strokeWeight", window, cx);
        bind_commit(&mut subs, &shadow_radius, "shadow", window, cx);
        bind_commit(&mut subs, &shadow_offset_y, "shadow", window, cx);
        bind_commit(&mut subs, &layer_blur, "layerBlur", window, cx);
        bind_commit(&mut subs, &bg_blur, "backgroundBlur", window, cx);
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
            fill,
            stroke,
            stroke_weight,
            shadow_radius,
            shadow_offset_y,
            layer_blur,
            bg_blur,
            text_chars,
            font_family,
            font_select,
            font_size,
            page_bg,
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
            if matches!(
                ev,
                CanvasViewEvent::DocumentChanged | CanvasViewEvent::ViewportChanged { .. }
            ) {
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
            &self.inputs.shadow_radius,
            format!("{:.1}", insp.shadow_radius),
            window,
            cx,
        );
        set_val(
            &self.inputs.shadow_offset_y,
            format!("{:.1}", insp.shadow_offset_y),
            window,
            cx,
        );
        set_val(
            &self.inputs.layer_blur,
            format!("{:.1}", insp.layer_blur_radius),
            window,
            cx,
        );
        set_val(
            &self.inputs.bg_blur,
            format!("{:.1}", insp.background_blur_radius),
            window,
            cx,
        );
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

        let effect_inputs: &[&Entity<InputState>] = match field {
            "shadow" => &[&self.inputs.shadow_radius, &self.inputs.shadow_offset_y],
            "layerBlur" => &[&self.inputs.layer_blur],
            "backgroundBlur" => &[&self.inputs.bg_blur],
            _ => &[],
        };
        if effect_inputs
            .iter()
            .any(|input| read_f64(input, cx).is_none())
        {
            let msg = "效果参数必须是有效数值".to_string();
            self.inspector_error = Some(msg.clone());
            window.push_notification(Notification::error(msg), cx);
            cx.notify();
            return;
        }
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
            "shadow" | "layerBlur" | "backgroundBlur" => {
                let effs = self.compose_effects_json(
                    insp.has_shadow || field == "shadow",
                    read_f64(&self.inputs.shadow_radius, cx).unwrap_or(insp.shadow_radius),
                    read_f64(&self.inputs.shadow_offset_y, cx).unwrap_or(insp.shadow_offset_y),
                    insp.has_layer_blur || field == "layerBlur",
                    read_f64(&self.inputs.layer_blur, cx).unwrap_or(insp.layer_blur_radius),
                    insp.has_background_blur || field == "backgroundBlur",
                    read_f64(&self.inputs.bg_blur, cx).unwrap_or(insp.background_blur_radius),
                );
                Some(json!({"effects": effs}))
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

    #[allow(clippy::too_many_arguments)]
    fn compose_effects_json(
        &self,
        has_shadow: bool,
        shadow_r: f64,
        shadow_y: f64,
        has_layer_blur: bool,
        layer_r: f64,
        has_bg_blur: bool,
        bg_r: f64,
    ) -> serde_json::Value {
        let mut list = Vec::new();
        if has_shadow {
            list.push(json!({
                "type": "dropShadow",
                "color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 0.28},
                "offset": [0.0, shadow_y],
                "radius": shadow_r.max(0.0)
            }));
        }
        if has_layer_blur {
            list.push(json!({
                "type": "layerBlur",
                "radius": layer_r.max(0.0)
            }));
        }
        if has_bg_blur {
            list.push(json!({
                "type": "backgroundBlur",
                "radius": bg_r.max(0.0)
            }));
        }
        json!(list)
    }

    fn toggle_effect(&mut self, which: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(insp) = self.active_tab().and_then(|t| t.overview.inspector.clone()) else {
            return;
        };
        let has_shadow = if which == "shadow" {
            !insp.has_shadow
        } else {
            insp.has_shadow
        };
        let has_layer_blur = if which == "layerBlur" {
            !insp.has_layer_blur
        } else {
            insp.has_layer_blur
        };
        let has_bg_blur = if which == "backgroundBlur" {
            !insp.has_background_blur
        } else {
            insp.has_background_blur
        };
        let effs = self.compose_effects_json(
            has_shadow,
            insp.shadow_radius.max(12.0),
            insp.shadow_offset_y,
            has_layer_blur,
            insp.layer_blur_radius.max(8.0),
            has_bg_blur,
            insp.background_blur_radius.max(16.0),
        );
        self.run_active_command(
            "node.set",
            &json!({"id": insp.node_id, "props": {"effects": effs}}).to_string(),
            window,
            cx,
        );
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

    fn prompt_export(&mut self, kind: ExportKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_op.is_some() {
            window.push_notification(Notification::info("文件操作进行中，请稍候"), cx);
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let dir = self.services.current_save_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.status_message = Some(format!("创建导出目录失败：{err}"));
            cx.notify();
            return;
        }
        let suggested = timestamped_filename(&tab.overview.title, kind.extension());
        let session = tab.session.clone();
        let scale = self.export_scale;
        self.busy_op = Some(StudioBusyOp::Export(kind));
        self.status_message = Some(format!("正在导出 {}…", kind.extension().to_uppercase()));
        cx.notify();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match rx.await {
                Ok(Ok(Some(path))) => {
                    let out_path = path.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move { session.export_file(kind, &out_path, scale) })
                        .await;
                    Some(res.map(|()| path))
                }
                Ok(Ok(None)) => None,
                Ok(Err(err)) => Some(Err(err.to_string())),
                Err(err) => Some(Err(err.to_string())),
            };
            if let Err(err) = this.update_in(cx, |shell, window, cx| {
                shell.busy_op = None;
                match outcome {
                    Some(Ok(path)) => {
                        shell.status_message = Some(format!("已导出：{}", path.display()));
                    }
                    Some(Err(e)) => {
                        shell.status_message = Some(format!("导出失败：{e}"));
                        window.push_notification(Notification::error(e), cx);
                    }
                    None => {
                        shell.status_message = Some("已取消导出".into());
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("导出回调时工作台已关闭：{err}");
            }
        })
        .detach();
    }

    fn render_left_panel(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;

        let mut pages_list = v_flex().gap_1().min_w_0();
        for p in &overview.pages {
            let pid = p.id;
            let active = p.active;
            pages_list = pages_list.child(
                Button::new(("studio-page", pid))
                    .with_size(Size::XSmall)
                    .ghost()
                    .toggled(active)
                    .w_full()
                    .label(p.name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_active_command(
                            "page.select",
                            &json!({"id": pid}).to_string(),
                            window,
                            cx,
                        );
                    })),
            );
        }

        let layer_count = overview.layers.len();
        let layers_content = if layer_count == 0 {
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
            let item_sizes = Rc::new(vec![size(px(220.0), px(28.0)); layer_count]);
            v_virtual_list(
                cx.entity(),
                "studio-layers-vlist",
                item_sizes,
                |shell, range, _window, cx| {
                    let muted = cx.theme().muted_foreground;
                    let selected_bg = cx.theme().list_active;
                    let hover_bg = cx.theme().list_hover;
                    let layers = shell
                        .active_tab()
                        .map(|t| t.overview.layers.as_slice())
                        .unwrap_or(&[]);

                    range
                        .filter_map(|idx| layers.get(idx))
                        .map(|layer| {
                            let lid = layer.id;
                            let visible = layer.visible;
                            let locked = layer.locked;
                            let indent = (layer.depth.min(6) as f32) * 12.0;
                            h_flex()
                                .id(("layer-row", lid))
                                .w_full()
                                .min_w_0()
                                .h(px(28.0))
                                .pl(px(6.0 + indent))
                                .pr_1()
                                .gap_1()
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
                                        let s_vis = shell_ctx.clone();
                                        let s_lock = shell_ctx.clone();
                                        let s_del = shell_ctx.clone();
                                        menu.item(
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
                            .child(format!("{layer_count}")),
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
        let is_busy = self.busy_op.is_some();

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
            let has_text = insp.text.is_some();
            let featured_node_colors = featured_node_palette();

            let geometry_section = v_flex()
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
                )
                .child(labeled_number_input("圆角", &self.inputs.radius));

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
                            .featured_colors(featured_node_colors),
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

            let effects_section = v_flex()
                .gap_2()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(
                            Button::new("insp-toggle-shadow")
                                .with_size(Size::XSmall)
                                .secondary()
                                .toggled(insp.has_shadow)
                                .label("投影")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_effect("shadow", window, cx);
                                })),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.inputs.shadow_radius).with_size(Size::Small),
                            ),
                        )
                        .child(
                            div().w(px(54.0)).flex_shrink_0().child(
                                Input::new(&self.inputs.shadow_offset_y).with_size(Size::Small),
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(
                            Button::new("insp-toggle-lblur")
                                .with_size(Size::XSmall)
                                .secondary()
                                .toggled(insp.has_layer_blur)
                                .label("图层模糊")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_effect("layerBlur", window, cx);
                                })),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.inputs.layer_blur).with_size(Size::Small),
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(
                            Button::new("insp-toggle-bblur")
                                .with_size(Size::XSmall)
                                .secondary()
                                .toggled(insp.has_background_blur)
                                .label("背景模糊")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_effect("backgroundBlur", window, cx);
                                })),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.inputs.bg_blur).with_size(Size::Small),
                            ),
                        ),
                );

            let mut acc = Accordion::new("studio-inspector-accordion")
                .multiple(true)
                .with_size(Size::Small)
                .item(|item| {
                    item.title("位置与尺寸")
                        .open(self.inspector_open_sections[0])
                        .child(geometry_section)
                })
                .item(|item| {
                    item.title("填充")
                        .open(self.inspector_open_sections[1])
                        .child(fill_section)
                })
                .item(|item| {
                    item.title("描边")
                        .open(self.inspector_open_sections[2])
                        .child(stroke_section)
                })
                .item(|item| {
                    item.title("效果")
                        .open(self.inspector_open_sections[3])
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
                    item.title("字体排版")
                        .open(self.inspector_open_sections[4])
                        .child(text_section)
                });
            }

            acc = acc.on_toggle_click(cx.listener(move |this, open_indices: &[usize], _, cx| {
                let count = if has_text { 5 } else { 4 };
                for idx in 0..count {
                    this.inspector_open_sections[idx] = open_indices.contains(&idx);
                }
                cx.notify();
            }));

            panel = panel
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
                                .child(insp.name.clone()),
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

        // 导出区（PNG / WebP / SVG / PDF）
        panel = panel.child(Separator::horizontal()).child(
            GroupBox::new()
                .outline()
                .title(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child("导出")
                        .child(
                            h_flex()
                                .gap_1()
                                .child(self.scale_btn(1.0, cx))
                                .child(self.scale_btn(2.0, cx))
                                .child(self.scale_btn(3.0, cx)),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(
                            Button::new("exp-png")
                                .with_size(Size::XSmall)
                                .secondary()
                                .flex_1()
                                .loading(self.busy_op == Some(StudioBusyOp::Export(ExportKind::Png)))
                                .disabled(is_busy)
                                .label("PNG")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_export(ExportKind::Png, window, cx);
                                })),
                        )
                        .child(
                            Button::new("exp-webp")
                                .with_size(Size::XSmall)
                                .secondary()
                                .flex_1()
                                .loading(
                                    self.busy_op == Some(StudioBusyOp::Export(ExportKind::Webp)),
                                )
                                .disabled(is_busy)
                                .label("WebP")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_export(ExportKind::Webp, window, cx);
                                })),
                        )
                        .child(
                            Button::new("exp-svg")
                                .with_size(Size::XSmall)
                                .secondary()
                                .flex_1()
                                .loading(self.busy_op == Some(StudioBusyOp::Export(ExportKind::Svg)))
                                .disabled(is_busy)
                                .label("SVG")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_export(ExportKind::Svg, window, cx);
                                })),
                        )
                        .child(
                            Button::new("exp-pdf")
                                .with_size(Size::XSmall)
                                .secondary()
                                .flex_1()
                                .loading(self.busy_op == Some(StudioBusyOp::Export(ExportKind::Pdf)))
                                .disabled(is_busy)
                                .label("PDF")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_export(ExportKind::Pdf, window, cx);
                                })),
                        ),
                ),
        );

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

    fn scale_btn(&self, scale: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let active = (self.export_scale - scale).abs() < 0.01;
        Button::new(("exp-scale", scale as usize))
            .with_size(Size::XSmall)
            .ghost()
            .compact()
            .toggled(active)
            .label(format!("{}x", scale as u32))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.export_scale = scale;
                cx.notify();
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

        let entity_for_menu = cx.entity();
        let file_menu_btn = Button::new("studio-file-menu")
            .with_size(Size::XSmall)
            .ghost()
            .compact()
            .disabled(is_busy)
            .icon(icon(ActionIcon::More))
            .accessibility_label("文件与导出菜单")
            .tooltip("文件操作（新建 / 打开 / 保存 / 导入 / 导出）")
            .dropdown_menu(move |menu, _, _| {
                let e_new = entity_for_menu.clone();
                let e_open = entity_for_menu.clone();
                let e_save = entity_for_menu.clone();
                let e_imp = entity_for_menu.clone();
                let e_png = entity_for_menu.clone();
                let e_webp = entity_for_menu.clone();
                let e_svg = entity_for_menu.clone();
                let e_pdf = entity_for_menu.clone();
                menu.item(
                    PopupMenuItem::new("新建空白画板")
                        .icon(icon(ActionIcon::NewFile))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_new.update(cx, |shell, cx| shell.open_new_blank_tab(window, cx));
                        }),
                )
                .item(
                    PopupMenuItem::new("打开文件 (.figcraft / SVG / 图片)")
                        .icon(icon(ActionIcon::FolderOpen))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_open.update(cx, |shell, cx| shell.prompt_open_file(window, cx));
                        }),
                )
                .item(
                    PopupMenuItem::new("保存画板")
                        .icon(icon(ActionIcon::Save))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_save.update(cx, |shell, cx| shell.prompt_save_figcraft(window, cx));
                        }),
                )
                .item(
                    PopupMenuItem::new("导入 SVG / 图片")
                        .icon(icon(ActionIcon::Import))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_imp.update(cx, |shell, cx| shell.prompt_import_svg(window, cx));
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new("导出 PNG")
                        .icon(icon(ActionIcon::Export))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_png.update(cx, |shell, cx| {
                                shell.prompt_export(ExportKind::Png, window, cx)
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("导出 WebP")
                        .icon(icon(ActionIcon::Export))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_webp.update(cx, |shell, cx| {
                                shell.prompt_export(ExportKind::Webp, window, cx)
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("导出 SVG")
                        .icon(icon(ActionIcon::Export))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_svg.update(cx, |shell, cx| {
                                shell.prompt_export(ExportKind::Svg, window, cx)
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("导出 PDF")
                        .icon(icon(ActionIcon::Export))
                        .disabled(is_busy)
                        .on_click(move |_, window, cx| {
                            e_pdf.update(cx, |shell, cx| {
                                shell.prompt_export(ExportKind::Pdf, window, cx)
                            });
                        }),
                )
            });

        // 极简顶栏：左侧面板开关 + 文档标签栏 + 新建/文件菜单/右侧面板开关，最大化画布空间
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
            .child(
                Button::new("studio-new-tab")
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::Add))
                    .accessibility_label("新建空白画板")
                    .tooltip("新建空白画板")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_blank_tab(window, cx);
                    })),
            )
            .child(file_menu_btn)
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

        let canvas_pane = div()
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
            );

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
            .child(top_tab_header)
            .child(body)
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
        primary_frame_id: None,
        content_bounds: None,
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
        assert!(should_block_canvas_shortcut(true, "r", false));
        assert!(!should_block_canvas_shortcut(false, "delete", false));
        assert!(!should_block_canvas_shortcut(false, "z", true));
        assert!(!should_block_canvas_shortcut(true, "escape", false));
    }
}
