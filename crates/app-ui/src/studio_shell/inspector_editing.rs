use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InspectorTarget {
    pub tab: u64,
    pub page: u64,
    pub ids: Vec<u64>,
}
impl InspectorTarget {
    pub(super) fn from_tab(tab: &StudioTab) -> Self {
        Self {
            tab: tab.id,
            page: tab.overview.page_id,
            ids: tab.overview.selection.clone(),
        }
    }
}
#[derive(Clone)]
pub(super) struct InspectorDraft {
    pub target: InspectorTarget,
    pub field: String,
    pub effect: Option<usize>,
    pub dirty: bool,
}
impl StudioShell {
    pub(super) fn begin_inspector_draft(&mut self, field: &str) {
        let Some(target) = self.inputs.synced_target.clone() else {
            return;
        };
        if self.inspector_draft.as_ref().is_some_and(|d| {
            d.field == field && d.target == target && d.effect == self.selected_effect_idx
        }) {
            return;
        }
        self.inspector_draft = Some(InspectorDraft {
            target,
            field: field.into(),
            effect: self.selected_effect_idx,
            dirty: false,
        });
    }
    pub(super) fn inspector_draft_is_current(&self, field: &str) -> bool {
        self.inspector_draft.as_ref().is_some_and(|d| {
            d.field == field
                && d.dirty
                && self
                    .active_tab()
                    .is_some_and(|tab| d.target == InspectorTarget::from_tab(tab))
                && (field != "effect" || d.effect == self.selected_effect_idx)
        })
    }
    pub(super) fn change_line_height_mode(
        &mut self,
        mode: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_inspector_props(
            "lineHeight",
            json!({"lineHeightMode":mode}),
            false,
            window,
            cx,
        );
    }
}

impl StudioShell {
    pub(super) fn send_inspector(
        &mut self,
        command: &str,
        field: &str,
        props: Option<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy_op.is_some() {
            self.inspector_error = Some("文件处理中，请稍后重试属性修改".into());
            cx.notify();
            return false;
        }
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let payload = json!({"ids":tab.overview.selection, "page":tab.overview.page_id, "field":field, "props":props, "aspectLocked": self.aspect_locked});
        let result = tab.session.run_command(command, &payload.to_string());
        match result {
            Ok(()) => {
                self.field_errors.remove(field);
                self.inspector_error = None;
                if let Some(tab) = self.active_tab() {
                    tab.canvas
                        .clone()
                        .update(cx, |canvas, cx| canvas.notify_document_changed(cx));
                }
                self.refresh_active_overview(window, cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.field_errors.insert(field.into(), error.clone());
                self.inspector_error = Some(error);
                cx.notify();
                false
            }
        }
    }
    pub(super) fn tool_defaults_mode(&self) -> Option<String> {
        let tab = self.active_tab()?;
        let tool = tab.overview.active_tool.as_str();
        if !matches!(
            tool,
            "text" | "rectangle" | "ellipse" | "polygon" | "star" | "line" | "arrow"
        ) {
            return None;
        }
        let matches_sel = tab
            .overview
            .inspector
            .as_ref()
            .is_some_and(|insp| inspector::inspector_matches_active_tool(tool, insp));
        if matches_sel {
            None
        } else {
            Some(tool.to_string())
        }
    }

    pub(super) fn submit_inspector_props(
        &mut self,
        field: &str,
        props: serde_json::Value,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(tool) = self.tool_defaults_mode() {
            let Some(tab) = self.active_tab() else {
                return false;
            };
            let payload = json!({"tool": tool, "props": props});
            return match tab
                .session
                .run_command("tool.setDefaults", &payload.to_string())
            {
                Ok(()) => {
                    self.field_errors.remove(field);
                    self.inspector_error = None;
                    self.refresh_active_overview(window, cx);
                    cx.notify();
                    true
                }
                Err(error) => {
                    self.field_errors.insert(field.into(), error.clone());
                    self.inspector_error = Some(error);
                    cx.notify();
                    false
                }
            };
        }
        self.send_inspector(
            if preview {
                "inspector.preview"
            } else {
                "inspector.set"
            },
            field,
            Some(props),
            window,
            cx,
        )
    }
    pub(super) fn run_inspector_command(
        &mut self,
        command: &str,
        params: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == "node.set" {
            match serde_json::from_str::<serde_json::Value>(params) {
                Ok(value) => {
                    if self.tool_defaults_mode().is_some() {
                        self.submit_inspector_props(
                            "properties",
                            value["props"].clone(),
                            false,
                            window,
                            cx,
                        );
                        return;
                    }
                    let current = self
                        .active_tab()
                        .and_then(|t| t.overview.inspector.as_ref().map(|i| i.node_id));
                    if value["id"].as_u64().is_some_and(|id| Some(id) != current) {
                        self.inspector_error = Some("选区已改变，请重新操作".into());
                        cx.notify();
                        return;
                    }
                    self.inspector_draft = None;
                    self.submit_inspector_props(
                        "properties",
                        value["props"].clone(),
                        false,
                        window,
                        cx,
                    );
                }
                Err(error) => {
                    self.inspector_error = Some(format!("属性参数无效：{error}"));
                    cx.notify();
                }
            }
        } else {
            if self.busy_op.is_some() {
                self.inspector_error = Some("文件处理中，请稍后重试".into());
                cx.notify();
                return;
            }
            let mut value = match serde_json::from_str::<serde_json::Value>(params) {
                Ok(value) => value,
                Err(error) => {
                    self.inspector_error = Some(error.to_string());
                    cx.notify();
                    return;
                }
            };
            if matches!(command, "layout.add" | "layout.remove") {
                if let Some(tab) = self.active_tab() {
                    value["ids"] = json!(tab.overview.selection);
                }
            }
            self.run_active_command(command, &value.to_string(), window, cx);
            if let Some(error) = &self.status_message {
                self.inspector_error = Some(error.clone());
            }
        }
    }
    pub(super) fn cancel_inspector_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = self.inspector_draft.clone() {
            if !draft.target.ids.is_empty()
                && self
                    .active_tab()
                    .is_some_and(|tab| draft.target == InspectorTarget::from_tab(tab))
            {
                self.send_inspector("inspector.cancel", &draft.field, None, window, cx);
            }
        }
        self.inspector_draft = None;
        self.field_errors.clear();
        self.inspector_error = None;
        // 强制从 Session 读回，包括当前仍聚焦的输入。
        let aspect_locked = self.aspect_locked;
        self.inputs.synced_target = None;
        self.sync_inspector_inputs(window, cx);
        self.aspect_locked = aspect_locked;
        cx.notify();
    }
    pub(super) fn settle_inspector_before_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.inspector_draft.clone() {
            if self.inspector_draft_is_current(&draft.field) {
                self.commit_inspector_field(&draft.field, false, window, cx);
            }
            self.finish_inspector_draft(window, cx);
        }
    }
    pub(super) fn apply_proportional_scale(
        &mut self,
        factor: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() < 1e-6 {
            return;
        }
        let k = factor.clamp(0.01, 100.0);
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.overview.selection.is_empty() {
            return;
        }
        let params = json!({"ids": tab.overview.selection, "factor": k}).to_string();
        self.run_active_command("transform.scale", &params, window, cx);
        self.inputs.scale_factor.update(cx, |state, cx| {
            state.set_value("1", window, cx);
        });
    }

    pub(super) fn finish_inspector_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = self.inspector_draft.clone() {
            if !draft.target.ids.is_empty()
                && self
                    .active_tab()
                    .is_some_and(|tab| draft.target == InspectorTarget::from_tab(tab))
            {
                self.send_inspector("inspector.commit", &draft.field, None, window, cx);
            }
        }
        self.inspector_draft = None;
    }
}

impl InspectorInputs {
    pub(super) fn property_inputs(&self) -> Vec<(&'static str, Entity<InputState>)> {
        let mut inputs = vec![
            ("x", self.x.clone()),
            ("y", self.y.clone()),
            ("width", self.w.clone()),
            ("height", self.h.clone()),
            ("rotation", self.rotation.clone()),
            ("opacity", self.opacity.clone()),
            ("cornerRadius", self.radius.clone()),
            ("cornerTL", self.radius_tl.clone()),
            ("cornerTR", self.radius_tr.clone()),
            ("cornerBR", self.radius_br.clone()),
            ("cornerBL", self.radius_bl.clone()),
            ("cornerSmoothing", self.corner_smoothing.clone()),
            ("gap", self.al_gap.clone()),
            ("padding", self.al_pad.clone()),
            ("fill", self.fill.clone()),
            ("stroke", self.stroke.clone()),
            ("strokeWeight", self.stroke_weight.clone()),
            ("dashes", self.stroke_dash.clone()),
            ("dashes", self.stroke_gap.clone()),
            ("characters", self.text_chars.clone()),
            ("fontFamily", self.font_family.clone()),
            ("fontSize", self.font_size.clone()),
            ("lineHeight", self.line_height.clone()),
            ("letterSpacing", self.letter_spacing.clone()),
            ("paragraphSpacing", self.paragraph_spacing.clone()),
            ("arcStart", self.arc_start.clone()),
            ("arcSweep", self.arc_sweep.clone()),
            ("arcInner", self.arc_inner.clone()),
            ("pointCount", self.point_count.clone()),
            ("innerRadius", self.inner_radius.clone()),
        ];
        inputs.extend(
            ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"]
                .into_iter()
                .zip(self.padding_sides.iter().cloned()),
        );
        inputs
    }
}
impl StudioShell {
    pub(super) fn sync_inspector_mixed(
        &mut self,
        snapshot: &canvas_bridge::protocol::InspectorSnapshot,
        changed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (key, input) in self.inputs.property_inputs() {
            let different = snapshot.mixed_fields.iter().any(|field| field == key)
                || key == "cornerRadius"
                    && snapshot
                        .corner_radii
                        .iter()
                        .any(|v| (*v - snapshot.corner_radii[0]).abs() > 1e-6)
                || key == "padding"
                    && snapshot.auto_layout.as_ref().is_some_and(|al| {
                        al.padding.iter().any(|v| (*v - al.padding[0]).abs() > 1e-6)
                    });
            input.update(cx, |state, cx| {
                state.set_placeholder(if different { "不同" } else { "" }, window, cx);
                if different && (changed || !state.focus_handle(cx).is_focused(window)) {
                    state.set_value("", window, cx);
                }
            });
        }
        for (key, select) in [
            ("blend", &self.inputs.blend_mode_select),
            ("constraints", &self.inputs.constraint_h_select),
            ("constraints", &self.inputs.constraint_v_select),
            ("sizingH", &self.inputs.sizing_h_select),
            ("sizingV", &self.inputs.sizing_v_select),
            ("strokeAlign", &self.inputs.stroke_align_select),
            ("startCap", &self.inputs.stroke_cap_start_select),
            ("endCap", &self.inputs.stroke_cap_select),
            ("fontStyle", &self.inputs.font_weight_select),
            ("lineHeight", &self.inputs.line_height_mode),
        ] {
            if snapshot.mixed_fields.iter().any(|field| field == key) {
                select.update(cx, |state, cx| state.set_selected_index(None, window, cx));
            }
        }
        if snapshot
            .mixed_fields
            .iter()
            .any(|field| field == "fontFamily")
        {
            self.inputs
                .font_select
                .update(cx, |state, cx| state.set_selected_values(&[], window, cx));
        }
        if snapshot.mixed_fields.iter().any(|field| field == "fill") {
            sync_color_picker_from_hex(&self.inputs.fill_picker, None, window, cx);
        }
        if snapshot.mixed_fields.iter().any(|field| field == "stroke") {
            sync_color_picker_from_hex(&self.inputs.stroke_picker, None, window, cx);
        }
    }
}
