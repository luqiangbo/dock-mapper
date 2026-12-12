use crate::services::{AppServices, timestamped_filename};
use canvas_bridge::protocol::{
    CanvasMode, CanvasViewEvent, DocumentOverview, ExportKind, RenderBackground, SessionPort,
};
use canvas_bridge::view::FigCanvasView;
use core_session::CoreSession;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window, div, px, rgb, rgba,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

struct StudioTab {
    id: u64,
    session: Arc<CoreSession>,
    canvas: Entity<FigCanvasView>,
    overview: DocumentOverview,
    _canvas_sub: Subscription,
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
    font_size: Entity<InputState>,
    page_bg: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// 轻量 Figma 工作台：多标签 `.figcraft` 存取、三栏布局（页面/图层树 + `FigCanvasView` + 上下文属性检查器）。
pub struct StudioShell {
    services: AppServices,
    tabs: Vec<StudioTab>,
    active_tab: usize,
    next_tab_id: u64,
    export_scale: f64,
    status_message: Option<String>,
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
            status_message: None,
            inputs,
        };
        shell.open_new_blank_tab(window, cx);
        shell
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
        let font_size = make("16", window, cx);
        let page_bg = make("#FFFFFF", window, cx);

        let mut subs = Vec::new();
        let bind_commit = |subs: &mut Vec<Subscription>,
                           input: &Entity<InputState>,
                           field: &'static str,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            subs.push(cx.subscribe_in(input, window, move |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_inspector_field(field, window, cx);
                }
            }));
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
            font_size,
            page_bg,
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
            if let Err(err) = session.run_command("file.rename", &json!({"name": title}).to_string())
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
        let scale = window.scale_factor();
        match CoreSession::open_image_file(&path, scale) {
            Ok((session, _frame_id)) => {
                let session = Arc::new(session);
                if !title.trim().is_empty() {
                    if let Err(err) =
                        session.run_command("file.rename", &json!({"name": title}).to_string())
                    {
                        tracing::debug!("重命名贴图标签忽略：{err}");
                    }
                }
                self.push_session_tab(session, window, cx);
                self.status_message = Some(format!(
                    "已打开图片：{}",
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("image.png")
                ));
            }
            Err(err) => {
                self.status_message = Some(format!("打开贴图失败：{err}"));
            }
        }
        cx.notify();
    }

    pub fn open_figcraft_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match CoreSession::open_file(&path) {
            Ok(session) => {
                self.push_session_tab(Arc::new(session), window, cx);
                self.status_message = Some(format!(
                    "已打开：{}",
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("document.figcraft")
                ));
            }
            Err(err) => {
                self.status_message = Some(err);
            }
        }
        cx.notify();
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
                this.refresh_active_overview(window, cx);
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

    fn close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.open_new_blank_tab(window, cx);
            return;
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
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

        let Some(insp) = tab.overview.inspector.clone() else {
            self.inputs.synced_node = None;
            return;
        };
        let node_changed = self.inputs.synced_node != Some(insp.node_id);
        self.inputs.synced_node = Some(insp.node_id);

        let set_val = |entity: &Entity<InputState>, text: String, window: &mut Window, cx: &mut Context<Self>| {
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
            &self.inputs.fill,
            insp.fill_hex.unwrap_or_default(),
            window,
            cx,
        );
        set_val(
            &self.inputs.stroke,
            insp.stroke_hex.unwrap_or_default(),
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
            set_val(&self.inputs.font_family, text.font_family, window, cx);
            set_val(
                &self.inputs.font_size,
                format!("{:.1}", text.font_size),
                window,
                cx,
            );
        }
    }

    fn commit_inspector_field(
        &mut self,
        field: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let Some(insp) = self
            .active_tab()
            .and_then(|t| t.overview.inspector.clone())
        else {
            return;
        };
        let node_id = insp.node_id;
        let read_f64 = |ent: &Entity<InputState>, cx: &Context<Self>| {
            ent.read(cx).value().trim().parse::<f64>().ok()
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
            self.run_active_command(
                "node.set",
                &json!({"id": node_id, "props": props}).to_string(),
                window,
                cx,
            );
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

    fn toggle_effect(
        &mut self,
        which: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(insp) = self
            .active_tab()
            .and_then(|t| t.overview.inspector.clone())
        else {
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
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开 .figcraft / .svg / 图片".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    if let Err(err) = this.update_in(cx, |shell, window, cx| {
                        shell.open_figcraft_path(path, window, cx);
                    }) {
                        tracing::debug!("打开文件回调时工作台已关闭：{err}");
                    }
                }
            }
        })
        .detach();
    }

    fn prompt_save_figcraft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if let Some(existing) = tab.overview.file_path.clone() {
            match tab.session.save_figcraft(Some(&existing)) {
                Ok(saved) => {
                    self.status_message = Some(format!("已保存：{}", saved.display()));
                    self.refresh_active_overview(window, cx);
                }
                Err(err) => {
                    self.status_message = Some(err);
                    cx.notify();
                }
            }
            return;
        }
        let suggested = format!("{}.figcraft", tab.overview.title);
        let dir = self.services.save_dir.clone();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.status_message = Some(format!("创建保存目录失败：{err}"));
            cx.notify();
            return;
        }
        let session = tab.session.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let res = cx
                    .background_executor()
                    .spawn(async move { session.save_figcraft(Some(&path)) })
                    .await;
                if let Err(err) = this.update_in(cx, |shell, window, cx| {
                    match res {
                        Ok(saved) => {
                            shell.status_message = Some(format!("已保存：{}", saved.display()));
                            shell.refresh_active_overview(window, cx);
                        }
                        Err(e) => {
                            shell.status_message = Some(e);
                            cx.notify();
                        }
                    }
                }) {
                    tracing::debug!("保存文件回调时工作台已关闭：{err}");
                }
            }
        })
        .detach();
    }

    fn prompt_import_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let session = tab.session.clone();
        let canvas = tab.canvas.clone();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("导入可编辑 .svg 或图片".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let res = session.import_svg(&path);
                    if let Err(err) = this.update_in(cx, |shell, window, cx| {
                        match res {
                            Ok(()) => {
                                canvas.update(cx, |c, cx| c.notify_document_changed(cx));
                                shell.status_message = Some(format!(
                                    "已导入：{}",
                                    path.file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("asset.svg")
                                ));
                                shell.refresh_active_overview(window, cx);
                            }
                            Err(e) => {
                                shell.status_message = Some(e);
                                cx.notify();
                            }
                        }
                    }) {
                        tracing::debug!("导入 SVG 回调时工作台已关闭：{err}");
                    }
                }
            }
        })
        .detach();
    }

    fn prompt_export(&mut self, kind: ExportKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let dir = self.services.save_dir.clone();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.status_message = Some(format!("创建导出目录失败：{err}"));
            cx.notify();
            return;
        }
        let suggested = timestamped_filename(&tab.overview.title, kind.extension());
        let session = tab.session.clone();
        let scale = self.export_scale;
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let out_path = path.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move { session.export_file(kind, &out_path, scale) })
                    .await;
                if let Err(err) = this.update_in(cx, |shell, _, cx| {
                    shell.status_message = Some(match res {
                        Ok(()) => format!("已导出：{}", path.display()),
                        Err(e) => e,
                    });
                    cx.notify();
                }) {
                    tracing::debug!("导出回调时工作台已关闭：{err}");
                }
            }
        })
        .detach();
    }

    fn render_left_panel(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        let mut pages_list = v_flex().gap_1();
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

        let mut layers_list = v_flex().gap(px(2.0));
        if overview.layers.is_empty() {
            layers_list = layers_list.child(
                div()
                    .px_2()
                    .py_3()
                    .text_xs()
                    .text_color(muted)
                    .child("画板暂无图层，请使用顶部工具创建或导入 SVG"),
            );
        } else {
            for layer in &overview.layers {
                let lid = layer.id;
                let visible = layer.visible;
                let locked = layer.locked;
                let indent = (layer.depth.min(6) as f32) * 12.0;
                layers_list = layers_list.child(
                    h_flex()
                        .id(("layer-row", lid))
                        .w_full()
                        .pl(px(6.0 + indent))
                        .pr_1()
                        .py(px(3.0))
                        .gap_1()
                        .items_center()
                        .rounded(px(4.0))
                        .bg(if layer.selected {
                            rgba(0x3B82F633)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(|s| s.bg(rgba(0x3B82F620)))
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
                                .text_xs()
                                .text_color(muted)
                                .child(short_kind_badge(&layer.kind)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_xs()
                                .child(layer.name.clone()),
                        )
                        .child(
                            Button::new(("layer-vis", lid))
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .label(if visible { "显" } else { "隐" })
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
                                .label(if locked { "锁" } else { "开" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_active_command(
                                        "node.set",
                                        &json!({"id": lid, "props": {"locked": !locked}})
                                            .to_string(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        v_flex()
            .w(px(228.0))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(border)
            .p_2()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_xs().font_semibold().child("页面"))
                    .child(
                        Button::new("studio-add-page")
                            .with_size(Size::XSmall)
                            .ghost()
                            .compact()
                            .label("+ 页面")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_active_command("page.add", "{}", window, cx);
                            })),
                    ),
            )
            .child(pages_list)
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_xs().font_semibold().child("图层"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{}", overview.layers.len())),
                    ),
            )
            .child(
                div()
                    .id("studio-layers-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(layers_list),
            )
    }

    fn render_right_inspector(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        let mut panel = v_flex()
            .id("studio-inspector-scroll")
            .w(px(276.0))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(border)
            .p_3()
            .gap_3();

        if let Some(insp) = &overview.inspector {
            let node_id = insp.node_id;
            panel = panel
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(div().text_sm().font_semibold().truncate().child(insp.name.clone()))
                        .child(div().text_xs().text_color(muted).child(insp.kind.clone())),
                )
                // 位置与尺寸
                .child(self.render_section_title("位置与尺寸"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(labeled_input("X", &self.inputs.x))
                        .child(labeled_input("Y", &self.inputs.y)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(labeled_input("W", &self.inputs.w))
                        .child(labeled_input("H", &self.inputs.h)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(labeled_input("旋转°", &self.inputs.rotation))
                        .child(labeled_input("透明%", &self.inputs.opacity)),
                )
                // 圆角
                .child(labeled_input("圆角", &self.inputs.radius))
                // Fill
                .child(self.render_section_title("填充 (Fill)"))
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().child(Input::new(&self.inputs.fill).with_size(Size::Small)))
                        .child(
                            Button::new("insp-fill-clear")
                                .with_size(Size::XSmall)
                                .ghost()
                                .label("清除")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_active_command(
                                        "node.set",
                                        &json!({"id": node_id, "props": {"fill": "none"}})
                                            .to_string(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
                .child(self.render_color_swatches("fill", node_id, cx))
                // Stroke
                .child(self.render_section_title("描边 (Stroke)"))
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().child(Input::new(&self.inputs.stroke).with_size(Size::Small)))
                        .child(div().w(px(64.0)).child(Input::new(&self.inputs.stroke_weight).with_size(Size::Small))),
                )
                .child(self.render_color_swatches("stroke", node_id, cx))
                // Effects: Shadow & Blur
                .child(self.render_section_title("效果 (阴影与模糊)"))
                .child(
                    h_flex()
                        .gap_1()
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
                        .child(div().flex_1().child(Input::new(&self.inputs.shadow_radius).with_size(Size::Small)))
                        .child(div().w(px(58.0)).child(Input::new(&self.inputs.shadow_offset_y).with_size(Size::Small))),
                )
                .child(
                    h_flex()
                        .gap_1()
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
                        .child(div().flex_1().child(Input::new(&self.inputs.layer_blur).with_size(Size::Small))),
                )
                .child(
                    h_flex()
                        .gap_1()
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
                        .child(div().flex_1().child(Input::new(&self.inputs.bg_blur).with_size(Size::Small))),
                );

            if let Some(text) = &insp.text {
                panel = panel
                    .child(self.render_section_title("字体排版"))
                    .child(labeled_input("内容", &self.inputs.text_chars))
                    .child(labeled_input("字体", &self.inputs.font_family))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(labeled_input("字号", &self.inputs.font_size))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(self.align_btn("左", "left", &text.text_align, node_id, cx))
                                    .child(self.align_btn("中", "center", &text.text_align, node_id, cx))
                                    .child(self.align_btn("右", "right", &text.text_align, node_id, cx)),
                            ),
                    );
            }
        } else {
            panel = panel
                .child(self.render_section_title("页面画布背景"))
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().child(Input::new(&self.inputs.page_bg).with_size(Size::Small))),
                )
                .child(self.render_page_bg_swatches(cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("未选中图层：在画布或左侧图层树选择节点可编辑属性"),
                );
        }

        // 导出区（PNG / WebP / SVG / PDF）
        panel = panel
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(self.render_section_title("导出"))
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
                    .child(
                        Button::new("exp-png")
                            .with_size(Size::XSmall)
                            .secondary()
                            .flex_1()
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
                            .label("PDF")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_export(ExportKind::Pdf, window, cx);
                            })),
                    ),
            );

        panel
    }

    fn render_section_title(&self, title: &str) -> impl IntoElement {
        div()
            .text_xs()
            .font_semibold()
            .child(title.to_string())
    }

    fn render_color_swatches(
        &self,
        prop_key: &'static str,
        node_id: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const SWATCHES: &[(&str, u32)] = &[
            ("#3B82F6", 0x3B82F6),
            ("#EF4444", 0xEF4444),
            ("#10B981", 0x10B981),
            ("#F59E0B", 0xF59E0B),
            ("#111827", 0x111827),
            ("#FFFFFF", 0xFFFFFF),
        ];
        let mut row = h_flex().gap_1().items_center();
        for (idx, &(hex, rgb_val)) in SWATCHES.iter().enumerate() {
            row = row.child(
                div()
                    .id((prop_key, idx))
                    .size(px(18.0))
                    .rounded(px(4.0))
                    .bg(rgb(rgb_val))
                    .border_1()
                    .border_color(rgba(0x9CA3AF88))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_active_command(
                            "node.set",
                            &json!({"id": node_id, "props": {prop_key: hex}}).to_string(),
                            window,
                            cx,
                        );
                    })),
            );
        }
        row
    }

    fn render_page_bg_swatches(&self, cx: &mut Context<Self>) -> impl IntoElement {
        const BG_SWATCHES: &[(&str, &str, u32)] = &[
            ("白", "#FFFFFF", 0xFFFFFF),
            ("柔灰", "#E8EDF5", 0xE8EDF5),
            ("暗夜", "#171B24", 0x171B24),
            ("浅画布", "#F3F4F6", 0xF3F4F6),
        ];
        let mut row = h_flex().gap_1().items_center();
        for &(label, hex, rgb_val) in BG_SWATCHES {
            row = row.child(
                Button::new(("page-bg-preset", rgb_val as usize))
                    .with_size(Size::XSmall)
                    .outline()
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_active_command(
                            "page.setBackground",
                            &json!({"color": hex}).to_string(),
                            window,
                            cx,
                        );
                    })),
            );
        }
        row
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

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
                        .label("×")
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

        let top_tab_header = h_flex()
            .w_full()
            .h(px(38.0))
            .px_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().flex_1().overflow_hidden().child(tab_bar))
            .child(
                Button::new("studio-new-tab")
                    .with_size(Size::XSmall)
                    .secondary()
                    .label("+ 新建")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_new_blank_tab(window, cx);
                    })),
            )
            .child(
                Button::new("studio-open")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("打开")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_open_file(window, cx);
                    })),
            )
            .child(
                Button::new("studio-save")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("保存")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_save_figcraft(window, cx);
                    })),
            )
            .child(
                Button::new("studio-import-svg")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("导入 SVG")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.prompt_import_svg(window, cx);
                    })),
            );

        let tools: &[(&str, &str, &str)] = &[
            ("选择", "move", "tool.move"),
            ("画板", "frame", "tool.frame"),
            ("矩形", "rectangle", "tool.rectangle"),
            ("椭圆", "ellipse", "tool.ellipse"),
            ("直线", "line", "tool.line"),
            ("箭头", "arrow", "tool.arrow"),
            ("文字", "text", "tool.text"),
        ];

        let mut toolbar = h_flex()
            .w_full()
            .h(px(38.0))
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border);

        for (idx, &(label, tool_id, cmd)) in tools.iter().enumerate() {
            let active = active_overview.active_tool == tool_id;
            toolbar = toolbar.child(
                Button::new(("studio-tool", idx))
                    .with_size(Size::XSmall)
                    .ghost()
                    .toggled(active)
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_active_command(cmd, "{}", window, cx);
                    })),
            );
        }

        toolbar = toolbar
            .child(div().w(px(1.0)).h(px(16.0)).bg(border))
            .child(
                Button::new("studio-undo")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("撤销")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_active_command("edit.undo", "{}", window, cx);
                    })),
            )
            .child(
                Button::new("studio-redo")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("重做")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_active_command("edit.redo", "{}", window, cx);
                    })),
            )
            .child(
                Button::new("studio-del")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("删除")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_active_command("edit.delete", "{}", window, cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("studio-zoom-out")
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .label("−")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            tab.canvas.update(cx, |c, cx| c.zoom_by(0.8, cx));
                        }
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .px_1()
                    .child(format!("{zoom_pct:.0}%")),
            )
            .child(
                Button::new("studio-zoom-in")
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .label("+")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(tab) = this.active_tab() {
                            tab.canvas.update(cx, |c, cx| c.zoom_by(1.25, cx));
                        }
                    })),
            )
            .child(
                Button::new("studio-zoom-fit")
                    .with_size(Size::XSmall)
                    .ghost()
                    .label("适配")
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

        let body = h_flex()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .child(self.render_left_panel(&active_overview, cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .children(active_canvas),
            )
            .child(self.render_right_inspector(&active_overview, cx));

        let mut root = v_flex()
            .size_full()
            .overflow_hidden()
            .child(top_tab_header)
            .child(toolbar)
            .child(body);

        if let Some(msg) = &self.status_message {
            root = root.child(
                h_flex()
                    .h(px(26.0))
                    .px_3()
                    .items_center()
                    .border_t_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(msg.clone()),
            );
        }

        root
    }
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
        .gap_1()
        .items_center()
        .child(div().w(px(34.0)).text_xs().child(label))
        .child(div().flex_1().child(Input::new(state).with_size(Size::Small)))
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
