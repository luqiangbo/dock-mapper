//! 属性聚合、目标校验、批量原子编辑与连续编辑手势。权威状态始终留在 Session。
use super::*;
use serde_json::Map;

pub(super) struct Gesture {
    page: u64,
    ids: Vec<NodeId>,
    field: String,
    sizes: Vec<(f64, f64)>,
}

pub(super) fn finish(s: &mut Session, gesture: &mut Option<Gesture>) -> Result<(), String> {
    if gesture.is_some() {
        s.commit_interaction().map_err(|e| e.to_string())?;
        *gesture = None;
    }
    Ok(())
}

pub(super) fn properties(i: &InspectorSnapshot) -> Map<String, Value> {
    let mut values = json!({
        "x": i.x, "y": i.y, "width": i.width, "height": i.height,
        "rotation": i.rotation, "rotationDelta": 0, "opacity": i.opacity, "blend": i.blend_mode, "visible": i.visible, "locked": i.locked,
        "isMask": i.is_mask, "effects": null,
    }).as_object().cloned().unwrap_or_default();
    if i.supports_fill {
        values.insert(
            "fill".into(),
            json!(i.fill_hex.clone().unwrap_or_else(|| "none".into())),
        );
        values.insert("fillVisible".into(), json!(i.fill_visible));
    }
    if i.supports_stroke {
        values.insert(
            "stroke".into(),
            json!(i.stroke_hex.clone().unwrap_or_else(|| "none".into())),
        );
        values.insert("strokeVisible".into(), json!(i.stroke_visible));
        values.insert("strokeWeight".into(), json!(i.stroke_weight));
        values.insert("strokeAlign".into(), json!(i.stroke_align));
        values.insert("startCap".into(), json!(i.stroke_cap_start));
        values.insert("endCap".into(), json!(i.stroke_cap));
        values.insert("strokeJoin".into(), json!(i.stroke_join));
        values.insert(
            "dashes".into(),
            json!(if i.stroke_dashed {
                vec![i.stroke_dash, i.stroke_gap]
            } else {
                vec![]
            }),
        );
    }
    if let Some(arc) = &i.ellipse_arc {
        values.insert("arcStart".into(), json!(arc.start_deg));
        values.insert("arcSweep".into(), json!(arc.sweep_pct * 3.6));
        values.insert("arcInner".into(), json!(arc.inner_pct / 100.0));
    }
    if let Some(ps) = &i.polygon_star {
        values.insert("pointCount".into(), json!(ps.point_count));
        if let Some(r) = ps.inner_ratio_pct {
            values.insert("innerRadius".into(), json!(r / 100.0));
        }
    }
    if i.supports_corners {
        values.insert("cornerRadius".into(), json!(i.corner_radii));
        values.insert("cornerSmoothing".into(), json!(i.corner_smoothing));
    }
    if i.parent_has_auto_layout {
        values.insert("absolute".into(), json!(i.absolute_position));
    }
    if i.supports_constraints {
        values.insert(
            "constraints".into(),
            json!({"horizontal": i.constraint_h, "vertical": i.constraint_v}),
        );
    }
    if i.is_frame || i.parent_has_auto_layout || i.text.is_some() {
        values.insert("sizingH".into(), json!(i.sizing_h));
        values.insert("sizingV".into(), json!(i.sizing_v));
    }
    if i.is_frame {
        values.insert("clip".into(), json!(i.clip_content));
        values.insert(
            "layout".into(),
            i.auto_layout
                .as_ref()
                .map(|al| json!(al.direction))
                .unwrap_or(Value::Null),
        );
    }
    if let Some(al) = &i.auto_layout {
        values.insert("wrap".into(), json!(al.wrap));
        values.insert("gap".into(), json!(al.gap));
        values.insert("padding".into(), json!(al.padding));
        for (key, value) in ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"]
            .into_iter()
            .zip(al.padding)
        {
            values.insert(key.into(), json!(value));
        }
        values.insert("mainAlign".into(), json!(al.main_align));
        values.insert("crossAlign".into(), json!(al.cross_align));
    }
    if let Some(text) = &i.text {
        values.extend(json!({
            "characters": text.characters, "fontFamily": text.font_family, "fontStyle": text.font_style,
            "fontSize": text.font_size, "lineHeightMode":text.line_height_mode, "lineHeight": text.line_height_label,
            "letterSpacing": format!("{}%", text.letter_spacing_percent), "paragraphSpacing": text.paragraph_spacing,
            "textAlign": text.text_align, "textAlignVertical": text.text_align_v, "textAutoResize": text.auto_resize,
        }).as_object().cloned().unwrap_or_default());
    }
    values
}

fn equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= 1e-6),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b))
        }
        _ => a == b,
    }
}

pub(super) fn aggregate(doc: &Document, ids: &[NodeId]) -> Option<InspectorSnapshot> {
    let all: Vec<_> = ids
        .iter()
        .filter_map(|id| build_inspector(doc, *id))
        .collect();
    let mut first = all.first()?.clone();
    first.supports_corners = all.iter().all(|i| i.supports_corners);
    first.supports_independent_corners = all.iter().all(|i| i.supports_independent_corners);
    first.supports_fill = all.iter().all(|i| i.supports_fill);
    first.supports_stroke = all.iter().all(|i| i.supports_stroke);
    first.is_group = all.iter().all(|i| i.is_group);
    first.has_children = all.iter().any(|i| i.has_children);
    first.is_line = all.iter().all(|i| i.is_line);
    first.is_arrow = all.iter().all(|i| i.is_arrow);
    if !all.iter().all(|i| i.ellipse_arc.is_some()) {
        first.ellipse_arc = None;
    }
    if all.iter().all(|i| i.polygon_star.is_some()) {
        let all_stars = all
            .iter()
            .all(|i| i.polygon_star.as_ref().is_some_and(|p| p.is_star));
        if let Some(ps) = &mut first.polygon_star {
            ps.is_star = all_stars;
        }
    } else {
        first.polygon_star = None;
    }
    let maps: Vec<_> = all.iter().map(properties).collect();
    let keys: std::collections::BTreeSet<_> =
        maps.iter().flat_map(|map| map.keys().cloned()).collect();
    for key in keys {
        if maps.iter().any(|map| !map.contains_key(&key)) {
            first.unsupported_fields.push(key);
        } else if maps
            .iter()
            .skip(1)
            .any(|map| map.get(&key) != maps[0].get(&key))
        {
            first.mixed_fields.push(key);
        }
    }
    if all.iter().all(|i| i.supports_corners) {
        for (index, key) in ["cornerTL", "cornerTR", "cornerBR", "cornerBL"]
            .into_iter()
            .enumerate()
        {
            if all
                .iter()
                .skip(1)
                .any(|i| (i.corner_radii[index] - first.corner_radii[index]).abs() > 1e-6)
            {
                first.mixed_fields.push(key.into());
            }
        }
    }
    first.supports_corners = all.iter().all(|i| i.supports_corners);
    first.is_frame = all.iter().all(|i| i.is_frame);
    first.is_line = all.iter().all(|i| i.is_line);
    first.is_arrow = all.iter().all(|i| i.is_arrow);
    first.parent_has_auto_layout = all.iter().all(|i| i.parent_has_auto_layout);
    first.supports_constraints = all.iter().all(|i| i.supports_constraints);
    if all.iter().any(|i| i.text.is_none()) {
        first.text = None;
    }
    if all.iter().any(|i| i.auto_layout.is_none()) {
        first.auto_layout = None;
    }
    if all.len() > 1 {
        first.effects.clear();
    }
    Some(first)
}

fn targets(s: &Session, p: &Value) -> Result<Vec<NodeId>, String> {
    let ids: Vec<NodeId> =
        serde_json::from_value(p["ids"].clone()).map_err(|_| "属性编辑目标无效")?;
    let ds = s.ds().map_err(|e| e.to_string())?;
    if ids.is_empty() || p["page"].as_u64() != Some(ds.page.0) || ids != ds.selection {
        return Err("选区或页面已改变，请重新编辑属性".into());
    }
    if ids.iter().any(|id| ds.doc.node(*id).is_none()) {
        return Err("编辑对象已不存在".into());
    }
    Ok(ids)
}

pub(super) fn execute(
    s: &mut Session,
    gesture: &mut Option<Gesture>,
    command: &str,
    p: &Value,
) -> Result<(), String> {
    let ids = targets(s, p)?;
    let page = p["page"].as_u64().ok_or("页面无效")?;
    let field = p["field"].as_str().unwrap_or("properties");
    if let Some(edit) = gesture.as_ref() {
        if edit.page != page || edit.ids != ids {
            return Err("编辑上下文已过期".into());
        }
        if edit.field != field {
            finish(s, gesture)?;
        }
    }
    match command {
        "inspector.commit" => return finish(s, gesture),
        "inspector.cancel" => {
            if gesture.is_some() {
                s.cancel_interaction().map_err(|e| e.to_string())?;
                *gesture = None;
            }
            return Ok(());
        }
        "inspector.set" | "inspector.preview" => {}
        _ => return Err("未知属性命令".into()),
    }
    let props = p["props"].as_object().ok_or("属性必须是对象")?;
    if props.is_empty() {
        return Ok(());
    }
    let snapshots: Vec<_> = ids
        .iter()
        .map(|id| {
            build_inspector(s.doc().map_err(|e| e.to_string())?, *id)
                .ok_or_else(|| "无法读取属性目标".to_string())
        })
        .collect::<Result<_, _>>()?;
    for snapshot in &snapshots {
        let supported = properties(snapshot);
        for key in props.keys() {
            if key == "effects" && ids.len() > 1 {
                return Err("效果仅支持单个对象编辑".into());
            }
            if !supported.contains_key(key) {
                return Err(format!("当前选区不支持属性 {key}"));
            }
        }
    }
    if command == "inspector.set" {
        finish(s, gesture)?;
    }
    let new_gesture = command == "inspector.preview" && gesture.is_none();
    let sizes = gesture
        .as_ref()
        .map(|g| g.sizes.clone())
        .unwrap_or_else(|| snapshots.iter().map(|i| (i.width, i.height)).collect());
    if new_gesture {
        s.begin_interaction("修改属性").map_err(|e| e.to_string())?;
        *gesture = Some(Gesture {
            page,
            ids: ids.clone(),
            field: field.into(),
            sizes: sizes.clone(),
        });
    }
    let aspect_locked = p["aspectLocked"].as_bool().unwrap_or(false);
    let changes: Vec<_> = ids
        .iter()
        .zip(snapshots.iter())
        .zip(sizes)
        .map(|((id, snapshot), (w, h))| {
            let mut props = props.clone();
            if aspect_locked && w > 0.0 && h > 0.0 {
                if let Some(width) = props.get("width").and_then(Value::as_f64) {
                    props.insert("height".into(), json!((width * h / w).max(1.0)));
                } else if let Some(height) = props.get("height").and_then(Value::as_f64) {
                    props.insert("width".into(), json!((height * w / h).max(1.0)));
                }
            }
            if let Some(index) = ["cornerTL", "cornerTR", "cornerBR", "cornerBL"]
                .iter()
                .position(|key| *key == field)
            {
                if let Some(radius) = props.get("cornerRadius").and_then(Value::as_f64) {
                    let mut radii = snapshot.corner_radii;
                    radii[index] = radius;
                    props.insert("cornerRadius".into(), json!(radii));
                }
            } else if let Some(radius) = props.get("cornerRadius").and_then(Value::as_f64) {
                props.insert("cornerRadius".into(), json!(vec![radius; 4]));
            }
            if let Some(delta) = props.remove("rotationDelta").and_then(|v| v.as_f64()) {
                props.insert(
                    "rotation".into(),
                    json!((snapshot.rotation + delta + 180.0).rem_euclid(360.0) - 180.0),
                );
            }
            if let Some(mode) = props
                .remove("lineHeightMode")
                .and_then(|v| v.as_str().map(str::to_owned))
            {
                if let Some(text) = &snapshot.text {
                    let pixels = match text.line_height_mode.as_str() {
                        "percent" => {
                            text.line_height_value.unwrap_or(120.0) * text.font_size / 100.0
                        }
                        "pixels" => text.line_height_value.unwrap_or(text.font_size),
                        _ => text.font_size * 1.2,
                    };
                    let value = match mode.as_str() {
                        "pixels" => json!(pixels),
                        "percent" => {
                            json!(format!("{}%", pixels / text.font_size.max(0.1) * 100.0))
                        }
                        _ => json!("auto"),
                    };
                    props.insert("lineHeight".into(), value);
                }
            }
            let old = properties(snapshot);
            let changed = props
                .iter()
                .any(|(key, value)| !old.get(key).is_some_and(|old| equivalent(old, value)));
            (*id, props, changed)
        })
        .collect();
    s.grouped("修改所选对象属性", |s| {
        for (id, props, changed) in changes {
            if changed {
                execute_node_set_with_stroke_support(s, &json!({"id": id, "props": props}))
                    .map_err(figcraft_engine::EngineError::Other)?;
            }
        }
        Ok(())
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scene() -> (CoreSession, Vec<u64>, u64) {
        let core = CoreSession::new();
        let mut s = core.lock().unwrap();
        let page = s.ds().unwrap().page;
        let mut ids = Vec::new();
        for width in [100.0, 200.0] {
            s.execute(
                "node.create",
                &json!({"type":"rectangle", "width":width,"height":50,"parent":page,"select":true}),
            )
            .unwrap();
            ids.push(s.selection()[0].0);
        }
        s.execute("select.set", &json!({"ids":ids})).unwrap();
        drop(s);
        (core, ids, page.0)
    }
    #[test]
    fn aggregates_mixed_values_and_batch_edit_is_one_undo() {
        let (core, ids, page) = scene();
        assert!(
            core.document_overview()
                .unwrap()
                .inspector
                .unwrap()
                .mixed_fields
                .contains(&"width".into())
        );
        let before = core.lock().unwrap().undo_depth();
        core.run_command(
            "inspector.set",
            &json!({"ids":ids,"page":page,"props":{"opacity":0.5}}).to_string(),
        )
        .unwrap();
        assert_eq!(core.lock().unwrap().undo_depth().0, before.0 + 1);
        core.run_command("edit.undo", "{}").unwrap();
        for id in ids {
            assert_eq!(
                build_inspector(core.lock().unwrap().doc().unwrap(), NodeId(id))
                    .unwrap()
                    .opacity,
                1.0
            );
        }
    }
    #[test]
    fn invalid_batch_rolls_back_and_stale_target_is_rejected() {
        let (core, ids, page) = scene();
        let before = core.lock().unwrap().undo_depth();
        assert!(
            core.run_command(
                "inspector.set",
                &json!({"ids":ids,"page":page,"props":{"opacity":0.3,"fill":"invalid-color"}})
                    .to_string()
            )
            .is_err()
        );
        assert_eq!(core.lock().unwrap().undo_depth(), before);
        assert_eq!(
            core.document_overview().unwrap().inspector.unwrap().opacity,
            1.0
        );
        assert!(
            core.run_command(
                "inspector.set",
                &json!({"ids":[ids[0]],"page":page,"props":{"opacity":0.3}}).to_string()
            )
            .is_err()
        );
    }
    #[test]
    fn continuous_edit_commits_once_and_cancel_restores_values() {
        let (core, ids, page) = scene();
        let before = core.lock().unwrap().undo_depth();
        for opacity in [0.9, 0.8, 0.7] {
            core.run_command(
                "inspector.preview",
                &json!({"ids":ids,"page":page,"field":"opacity","props":{"opacity":opacity}})
                    .to_string(),
            )
            .unwrap();
        }
        assert_eq!(core.lock().unwrap().undo_depth(), before);
        core.run_command(
            "inspector.commit",
            &json!({"ids":ids,"page":page,"field":"opacity"}).to_string(),
        )
        .unwrap();
        assert_eq!(core.lock().unwrap().undo_depth().0, before.0 + 1);
        core.run_command(
            "inspector.preview",
            &json!({"ids":ids,"page":page,"field":"opacity","props":{"opacity":0.2}}).to_string(),
        )
        .unwrap();
        core.run_command(
            "inspector.cancel",
            &json!({"ids":ids,"page":page,"field":"opacity"}).to_string(),
        )
        .unwrap();
        assert!((core.document_overview().unwrap().inspector.unwrap().opacity - 0.7).abs() < 1e-6);
        assert_eq!(core.lock().unwrap().undo_depth().0, before.0 + 1);
    }
    #[test]
    fn aspect_ratio_uses_each_nodes_gesture_baseline() {
        let (core, ids, page) = scene();
        for width in [150.0, 300.0] {
            core.run_command("inspector.preview", &json!({"ids":ids,"page":page,"field":"width","aspectLocked":true,"props":{"width":width}}).to_string()).unwrap();
        }
        let s = core.lock().unwrap();
        assert_eq!(
            build_inspector(s.doc().unwrap(), NodeId(ids[0]))
                .unwrap()
                .height,
            150.0
        );
        assert_eq!(
            build_inspector(s.doc().unwrap(), NodeId(ids[1]))
                .unwrap()
                .height,
            75.0
        );
    }
    #[test]
    fn selection_command_finishes_previous_gesture() {
        let (core, ids, page) = scene();
        core.run_command(
            "inspector.preview",
            &json!({"ids":ids,"page":page,"field":"opacity","props":{"opacity":0.6}}).to_string(),
        )
        .unwrap();
        core.run_command("select.set", &json!({"ids":[ids[1]]}).to_string())
            .unwrap();
        assert!(
            core.run_command(
                "inspector.preview",
                &json!({"ids":ids,"page":page,"field":"opacity","props":{"opacity":0.1}})
                    .to_string()
            )
            .is_err()
        );
        assert!((core.document_overview().unwrap().inspector.unwrap().opacity - 0.6).abs() < 1e-6);
    }
    #[test]
    fn repeated_value_does_not_create_an_undo_step() {
        let (core, ids, page) = scene();
        let p = json!({"ids":ids,"page":page,"props":{"opacity":0.9}}).to_string();
        core.run_command("inspector.set", &p).unwrap();
        let before = core.lock().unwrap().undo_depth();
        core.run_command("inspector.set", &p).unwrap();
        assert_eq!(core.lock().unwrap().undo_depth(), before);
        core.run_command(
            "inspector.set",
            &json!({"ids":ids,"page":page,"props":{"width":1000000000.0}}).to_string(),
        )
        .unwrap();
        core.run_command(
            "inspector.set",
            &json!({"ids":ids,"page":page,"props":{"width":1000000001.0}}).to_string(),
        )
        .unwrap();
        assert_eq!(
            core.document_overview().unwrap().inspector.unwrap().width,
            1000000001.0,
            "大尺寸下的一像素修改不能被去重吞掉"
        );
    }
    #[test]
    fn individual_corner_keeps_each_nodes_other_corners() {
        let (core, ids, page) = scene();
        core.run_command(
            "node.set",
            &json!({"id":ids[1],"props":{"cornerRadius":[2,3,4,5]}}).to_string(),
        )
        .unwrap();
        core.run_command(
            "inspector.set",
            &json!({"ids":ids,"page":page,"field":"cornerTL","props":{"cornerRadius":8}})
                .to_string(),
        )
        .unwrap();
        let s = core.lock().unwrap();
        assert_eq!(
            build_inspector(s.doc().unwrap(), NodeId(ids[0]))
                .unwrap()
                .corner_radii,
            [8.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            build_inspector(s.doc().unwrap(), NodeId(ids[1]))
                .unwrap()
                .corner_radii,
            [8.0, 3.0, 4.0, 5.0]
        );
    }
    #[test]
    fn heterogeneous_selection_rejects_unsupported_edit_without_partial_changes() {
        let (core, mut ids, page) = scene();
        core.run_command(
            "node.create",
            &json!({"type":"frame","width":100,"height":100,"select":true} ).to_string(),
        )
        .unwrap();
        ids.push(core.document_overview().unwrap().selection[0]);
        core.run_command("select.set", &json!({"ids":ids}).to_string())
            .unwrap();
        let before = core.lock().unwrap().undo_depth();
        assert!(
            core.document_overview()
                .unwrap()
                .inspector
                .unwrap()
                .unsupported_fields
                .contains(&"layout".into())
        );
        assert!(
            core.run_command(
                "inspector.set",
                &json!({"ids":ids,"page":page,"props":{"layout":"vertical"}}).to_string()
            )
            .is_err()
        );
        assert_eq!(core.lock().unwrap().undo_depth(), before);
    }

    #[test]
    fn extended_inspector_fields_roundtrip() {
        let (core, ids, page) = scene();
        let rect_id = ids[0];
        core.run_command("select.set", &json!({"ids": [rect_id]}).to_string())
            .unwrap();
        // Blend, cornerSmoothing, startCap/endCap, strokeJoin, dashes
        core.run_command(
            "inspector.set",
            &json!({
                "ids": [rect_id],
                "page": page,
                "props": {
                    "blend": "Multiply",
                    "cornerSmoothing": 0.6,
                    "startCap": "round",
                    "endCap": "triangleArrow",
                    "strokeJoin": "round",
                    "dashes": [12.0, 6.0]
                }
            })
            .to_string(),
        )
        .unwrap();
        let s = core.lock().unwrap();
        let insp = build_inspector(s.doc().unwrap(), NodeId(rect_id)).unwrap();
        assert_eq!(insp.blend_mode, "Multiply");
        assert!((insp.corner_smoothing - 0.6).abs() < 1e-4);
        assert_eq!(insp.stroke_cap_start, "round");
        assert_eq!(insp.stroke_cap, "triangleArrow");
        assert_eq!(insp.stroke_join, "round");
        assert!((insp.stroke_dash - 12.0).abs() < 1e-4);
        assert!((insp.stroke_gap - 6.0).abs() < 1e-4);
        drop(s);

        // Frame clip and wrap
        core.run_command(
            "node.create",
            &json!({"type":"frame","width":200,"height":120,"select":true}).to_string(),
        )
        .unwrap();
        let frame_id = core.document_overview().unwrap().selection[0];
        core.run_command(
            "inspector.set",
            &json!({
                "ids": [frame_id],
                "page": page,
                "props": {"clip": true, "layout": "horizontal"}
            })
            .to_string(),
        )
        .unwrap();
        core.run_command(
            "inspector.set",
            &json!({
                "ids": [frame_id],
                "page": page,
                "props": {"wrap": true}
            })
            .to_string(),
        )
        .unwrap();
        let s = core.lock().unwrap();
        let frame_insp = build_inspector(s.doc().unwrap(), NodeId(frame_id)).unwrap();
        assert!(frame_insp.clip_content);
        assert!(frame_insp.auto_layout.unwrap().wrap);
        drop(s);

        // Child constraints inside a plain frame
        core.run_command(
            "node.create",
            &json!({"type":"frame","width":200,"height":120,"select":true}).to_string(),
        )
        .unwrap();
        let plain_frame_id = core.document_overview().unwrap().selection[0];
        core.run_command(
            "node.create",
            &json!({"type":"rectangle","width":60,"height":40,"parent":plain_frame_id,"select":true}).to_string(),
        )
        .unwrap();
        let child_id = core.document_overview().unwrap().selection[0];
        core.run_command(
            "inspector.set",
            &json!({
                "ids": [child_id],
                "page": page,
                "props": {"constraints": {"horizontal": "center", "vertical": "bottom"}}
            })
            .to_string(),
        )
        .unwrap();
        let s = core.lock().unwrap();
        let c_insp = build_inspector(s.doc().unwrap(), NodeId(child_id)).unwrap();
        assert_eq!(c_insp.constraint_h, "center");
        assert_eq!(c_insp.constraint_v, "bottom");
    }
}
