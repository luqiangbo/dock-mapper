mod fields;
use super::*;
pub(super) use fields::{field_error_message, prefix_number_input};
use gpui_kit::component::scroll::ScrollableElement as _;

pub(super) fn inspector_matches_active_tool(
    active_tool: &str,
    insp: &canvas_bridge::protocol::InspectorSnapshot,
) -> bool {
    match active_tool {
        "move" | "scale" | "shapeBuilder" => true,
        "frame" => false,
        "text" => insp.text.is_some(),
        "rectangle" => insp.kind == "Rectangle",
        "ellipse" => insp.ellipse_arc.is_some(),
        "polygon" => insp.kind == "Polygon",
        "star" => insp.kind == "Star",
        "line" => insp.is_line,
        "arrow" => insp.is_arrow,
        _ => true,
    }
}

impl StudioShell {
    pub(super) fn render_right_inspector(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let border = cx.theme().sidebar_border;

        let mut header = div()
            .px_3()
            .py_2()
            .flex_shrink_0()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .font_semibold()
            .text_color(fg)
            .child("页面")
            .into_any_element();
        let mut panel = v_flex()
            .id((
                "studio-inspector-scroll",
                self.active_tab().map(|tab| tab.id).unwrap_or(0),
            ))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap_0()
            .on_key_down(cx.listener(Self::on_inspector_key_down));

        if let Some(err) = &self.inspector_error {
            panel = panel.child(
                div().px_3().pt_2().child(
                    Alert::error("studio-insp-err", err.clone())
                        .with_size(Size::Small)
                        .title("属性输入无效"),
                ),
            );
        }

        if overview.active_tool == "frame" {
            header = div()
                .px_3()
                .py_2()
                .flex_shrink_0()
                .border_b_1()
                .border_color(border)
                .text_xs()
                .font_semibold()
                .text_color(fg)
                .child("画框预设")
                .into_any_element();
            let can_frame_sel = !overview.selection.is_empty();
            let mut preset_panel = v_flex().w_full().min_w_0().gap_0();
            preset_panel = preset_panel.child(
                div()
                    .px_3()
                    .py_2p5()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Button::new("insp-frame-from-sel").cursor_pointer()
                            .small()
                            .warning()
                            .w_full()
                            .disabled(!can_frame_sel)
                            .label("从选区创建画框")
                            .tooltip("将当前选区包裹为新画框")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_inspector_command("object.frameSelection", "{}", window, cx);
                                this.run_inspector_command("tool.move", "{}", window, cx);
                            })),
                    ),
            );
            let presets = core_session::studio_frame_presets();
            let categories = ["桌面", "移动端", "平板", "演示", "纸张"];
            for (cat_idx, cat) in categories.into_iter().enumerate() {
                let items: Vec<_> = presets.iter().filter(|p| p.category == cat).collect();
                if items.is_empty() {
                    continue;
                }
                let open = self.open_preset_category == cat;
                let mut cat_sec = v_flex()
                    .w_full()
                    .min_w_0()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Button::new(("insp-preset-cat", cat_idx)).cursor_pointer()
                            .ghost()
                            .small()
                            .w_full()
                            .justify_between()
                            .icon(icon(if open {
                                ActionIcon::ChevronDown
                            } else {
                                ActionIcon::ChevronRight
                            }))
                            .label(cat)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_preset_category = if this.open_preset_category == cat {
                                    ""
                                } else {
                                    cat
                                };
                                cx.notify();
                            })),
                    );
                if open {
                    let mut list = v_flex().w_full().min_w_0().px_2().pb_2().gap_0p5();
                    for (item_idx, preset) in items.into_iter().enumerate() {
                        let pname = preset.name;
                        let dim = format!("{:.0}×{:.0}", preset.width, preset.height);
                        list = list.child(
                            Button::new(("insp-preset", cat_idx * 100 + item_idx)).cursor_pointer()
                                .ghost()
                                .small()
                                .w_full()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .child(div().text_xs().text_color(fg).truncate().child(pname))
                                        .child(div().text_xs().text_color(muted).child(dim)),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_inspector_command(
                                        "frame.create",
                                        &json!({"preset": pname}).to_string(),
                                        window,
                                        cx,
                                    );
                                    this.run_inspector_command("tool.move", "{}", window, cx);
                                    this.run_inspector_command("view.zoomSelection", "{}", window, cx);
                                })),
                        );
                    }
                    cat_sec = cat_sec.child(list);
                }
                preset_panel = preset_panel.child(cat_sec);
            }
            panel = panel.child(preset_panel);
        } else if let Some(insp) = overview
            .inspector
            .as_ref()
            .filter(|i| inspector_matches_active_tool(&overview.active_tool, i))
        {
            if overview.active_tool == "shapeBuilder" {
                let sb_section = v_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("点击或拖动重叠区域以合并 · Alt 点击删除区域"),
                    )
                    .child(
                        Button::new("insp-shapebuilder-done").cursor_pointer()
                            .with_size(Size::Small)
                            .primary()
                            .w_full()
                            .label("完成")
                            .tooltip("退出形状生成器并切回选择工具")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_inspector_command("tool.move", "{}", window, cx);
                            })),
                    );
                panel = panel.child(self.inspector_section("shapeBuilder", "形状生成", sb_section, cx));
            }
            if overview.active_tool == "scale" {
                let scale_sec = v_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(fields::number_input(
                        "倍率",
                        &self.inputs.scale_factor,
                        false,
                        muted,
                        danger,
                        None,
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("insp-scale-05").cursor_pointer()
                                    .warning()
                                    .xsmall()
                                    .flex_1()
                                    .label("0.5x")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_proportional_scale(0.5, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("insp-scale-15").cursor_pointer()
                                    .warning()
                                    .xsmall()
                                    .flex_1()
                                    .label("1.5x")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_proportional_scale(1.5, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("insp-scale-2").cursor_pointer()
                                    .warning()
                                    .xsmall()
                                    .flex_1()
                                    .label("2x")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_proportional_scale(2.0, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        Button::new("insp-scale-done").cursor_pointer()
                            .warning()
                            .xsmall()
                            .w_full()
                            .label("返回选择 (V)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_inspector_command("tool.move", "{}", window, cx);
                            })),
                    );
                panel = panel.child(self.inspector_section("scale", "等比缩放", scale_sec, cx));
            }
            if overview.selection.len() > 1 {
                panel = panel.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(format!(
                            "已选择 {} 个对象，共同属性将应用到全部选区。",
                            overview.selection.len()
                        )),
                );
            }
            let node_id = insp.node_id;
            let is_frame = insp.is_frame;
            let is_arrow = insp.is_arrow || insp.kind == "Arrow";
            let is_line = insp.is_line || insp.kind == "Line";
            let is_line_or_arrow = is_arrow || is_line;
            let sel_count = overview.selection.len();
            let can_align = sel_count >= 2;
            let can_distribute = sel_count >= 3;
            let featured_node_colors = featured_node_palette();
            let shell_entity = cx.entity().clone();

            // 1. 顶部标题区：中文节点类型名 + 右侧快捷操作图标（组合/解组、布尔运算、锁定）
            let locked = insp.locked;
            let header_title = if sel_count > 1 {
                format!("多选 ({sel_count})")
            } else {
                format!(
                    "{} · {}",
                    localize_node_kind(&insp.kind),
                    localize_layer_name(&insp.name)
                )
            };
            let mut header_actions = ToolbarGroup::new("inspector-header-actions")
                .label("对象操作")
                .xsmall()
                .flex_shrink_0();
            if sel_count >= 2 {
                header_actions = header_actions.child(
                    Button::new("insp-hdr-group").cursor_pointer()
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::Group))
                        .accessibility_label("组合 (Ctrl+G)")
                        .tooltip("组合 (Ctrl+G)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("object.group", "{}", window, cx);
                        })),
                );
            }
            if overview.can_ungroup {
                header_actions = header_actions.child(
                    Button::new("insp-hdr-ungroup").cursor_pointer()
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::Ungroup))
                        .accessibility_label("解组 (Ctrl+Shift+G)")
                        .tooltip("解组 (Ctrl+Shift+G)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("object.ungroup", "{}", window, cx);
                        })),
                );
            }
            if overview.can_boolean_ops {
                let shell_for_bool = shell_entity.clone();
                header_actions = header_actions.content(
                    Button::new("insp-hdr-bool").cursor_pointer()
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::BoolUnion))
                        .accessibility_label("布尔运算")
                        .tooltip("布尔运算")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            let s1 = shell_for_bool.clone();
                            let s2 = shell_for_bool.clone();
                            let s3 = shell_for_bool.clone();
                            let s4 = shell_for_bool.clone();
                            menu.item(
                                PopupMenuItem::new("联合 (Union)")
                                    .icon(icon(ActionIcon::BoolUnion))
                                    .on_click(move |_, window, cx| {
                                        s1.update(cx, |this, cx| {
                                            this.run_inspector_command(
                                                "bool.union",
                                                "{}",
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("减去 (Subtract)")
                                    .icon(icon(ActionIcon::BoolSubtract))
                                    .on_click(move |_, window, cx| {
                                        s2.update(cx, |this, cx| {
                                            this.run_inspector_command(
                                                "bool.subtract",
                                                "{}",
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("相交 (Intersect)")
                                    .icon(icon(ActionIcon::BoolIntersect))
                                    .on_click(move |_, window, cx| {
                                        s3.update(cx, |this, cx| {
                                            this.run_inspector_command(
                                                "bool.intersect",
                                                "{}",
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("差集 (Exclude)")
                                    .icon(icon(ActionIcon::BoolExclude))
                                    .on_click(move |_, window, cx| {
                                        s4.update(cx, |this, cx| {
                                            this.run_inspector_command(
                                                "bool.exclude",
                                                "{}",
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("展平为矢量 (Flatten)").on_click({
                                    let s5 = shell_for_bool.clone();
                                    move |_, window, cx| {
                                        s5.update(cx, |this, cx| {
                                            this.run_inspector_command(
                                                "vector.flatten",
                                                "{}",
                                                window,
                                                cx,
                                            );
                                        });
                                    }
                                }),
                            )
                        }),
                );
            }
            if is_frame && sel_count == 1 && !insp.has_children {
                header_actions = header_actions
                    .child(
                        Button::new("insp-hdr-swap-orient").cursor_pointer()
                            .with_size(Size::XSmall)
                            .ghost()
                            .compact()
                            .icon(icon(ActionIcon::Swap))
                            .accessibility_label("交换画框宽高方向")
                            .tooltip("交换画框宽高方向")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_inspector_command(
                                    "frame.swapOrientation",
                                    "{}",
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("insp-hdr-resize-fit").cursor_pointer()
                            .with_size(Size::XSmall)
                            .ghost()
                            .compact()
                            .icon(icon(ActionIcon::ResizeToFit))
                            .accessibility_label("适应内容尺寸")
                            .tooltip("适应内容尺寸")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_inspector_command("object.resizeToFit", "{}", window, cx);
                            })),
                    );
            }
            header_actions = header_actions.child(
                Button::new("insp-node-lock").cursor_pointer()
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .toggled(locked && !insp.mixed_fields.contains(&"locked".into()))
                    .icon(icon(if locked {
                        ActionIcon::Lock
                    } else {
                        ActionIcon::Unlock
                    }))
                    .tooltip(if locked {
                        "解锁图层"
                    } else {
                        "锁定图层"
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_inspector_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"locked": !locked}}).to_string(),
                            window,
                            cx,
                        );
                    })),
            );
            header = h_flex()
                .px_3()
                .py_2()
                .flex_shrink_0()
                .min_w_0()
                .border_b_1()
                .border_color(border)
                .justify_between()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .font_semibold()
                        .text_color(fg)
                        .truncate()
                        .child(header_title),
                )
                .child(header_actions)
                .into_any_element();

            if sel_count == 1 && is_frame && insp.has_children {
                panel = panel.child(self.inspector_section(
                    "frame-locked",
                    "画框已锁定",
                    div().text_xs().text_color(muted).child(
                        "画框内已有内容，已禁止移动、缩放与修改属性；清空内部图层后可恢复编辑。",
                    ),
                    cx,
                ));
            } else {

            // 2. 位置：对齐（两组紧凑 3 键分段图标栏 + 分布入口）+ X/Y + 旋转/旋转90°/水平翻转/垂直翻转
            let align_h_grp = ButtonGroup::new("studio-align-h")
                .secondary()
                .compact()
                .with_size(Size::XSmall)
                .child(
                    Button::new("studio-align-l").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignLeft))
                        .accessibility_label("左对齐")
                        .tooltip("左对齐")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.left", "{}", window, cx);
                        })),
                )
                .child(
                    Button::new("studio-align-hc").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignHCenter))
                        .accessibility_label("水平居中")
                        .tooltip("水平居中")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.hcenter", "{}", window, cx);
                        })),
                )
                .child(
                    Button::new("studio-align-r").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignRight))
                        .accessibility_label("右对齐")
                        .tooltip("右对齐")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.right", "{}", window, cx);
                        })),
                );
            let align_v_grp = ButtonGroup::new("studio-align-v")
                .secondary()
                .compact()
                .with_size(Size::XSmall)
                .child(
                    Button::new("studio-align-t").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignTop))
                        .accessibility_label("顶对齐")
                        .tooltip("顶对齐")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.top", "{}", window, cx);
                        })),
                )
                .child(
                    Button::new("studio-align-vc").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignVCenter))
                        .accessibility_label("垂直居中")
                        .tooltip("垂直居中")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.vcenter", "{}", window, cx);
                        })),
                )
                .child(
                    Button::new("studio-align-b").cursor_pointer()
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignBottom))
                        .accessibility_label("底对齐")
                        .tooltip("底对齐")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.bottom", "{}", window, cx);
                        })),
                );
            let shell_for_dist = shell_entity.clone();
            let position_section = v_flex()
                .gap_1p5()
                .min_w_0()
                .when(can_align, |sec| {
                    sec.child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(align_h_grp)
                            .child(align_v_grp)
                            .child(
                                Button::new("studio-dist-menu").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .disabled(!can_distribute)
                                    .icon(icon(ActionIcon::DistributeH))
                                    .accessibility_label("等距分布（需选中 ≥3 个图层）")
                                    .tooltip("等距分布（需选中 ≥3 个图层）")
                                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                        let sh = shell_for_dist.clone();
                                        let sv = shell_for_dist.clone();
                                        let st = shell_for_dist.clone();
                                        menu.item(
                                            PopupMenuItem::new("水平等距分布")
                                                .icon(icon(ActionIcon::DistributeH))
                                                .on_click(move |_, window, cx| {
                                                    sh.update(cx, |this, cx| {
                                                        this.run_inspector_command(
                                                            "distribute.horizontal",
                                                            "{}",
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("垂直等距分布")
                                                .icon(icon(ActionIcon::DistributeV))
                                                .on_click(move |_, window, cx| {
                                                    sv.update(cx, |this, cx| {
                                                        this.run_inspector_command(
                                                            "distribute.vertical",
                                                            "{}",
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new("自动整理 (Tidy up)")
                                                .icon(icon(ActionIcon::Grid))
                                                .on_click(move |_, window, cx| {
                                                    st.update(cx, |this, cx| {
                                                        this.run_inspector_command(
                                                            "arrange.tidy",
                                                            "{}",
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    }),
                            ),
                    )
                })
                .child({
                    let abs_pos = insp.absolute_position;
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(fields::number_input("X", &self.inputs.x, false, muted, danger, self.field_errors.get("x").cloned()))
                        .child(fields::number_input("Y", &self.inputs.y, false, muted, danger, self.field_errors.get("y").cloned()))
                        .when(insp.parent_has_auto_layout, |row| {
                            row.child(
                                Button::new("insp-abs-pos").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .toggled(abs_pos && !insp.mixed_fields.contains(&"absolute".into()))
                                    .icon(icon(ActionIcon::AbsolutePos))
                                    .accessibility_label("忽略自动布局（绝对定位）")
                                    .tooltip(if abs_pos {
                                        "取消绝对定位（恢复自动布局流）"
                                    } else {
                                        "忽略自动布局（绝对定位）"
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"absolute": !abs_pos}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        })
                })
                .child(
                    h_flex()
                        .gap_1p5()
                        .min_w_0()
                        .items_center()
                        .child(fields::number_input("°", &self.inputs.rotation, false, muted, danger, self.field_errors.get("rotation").cloned()))
                        .child(
                            ButtonGroup::new("insp-rot-actions")
                                .secondary()
                                .compact()
                                .with_size(Size::XSmall)
                                .child(
                                    Button::new("insp-rot-90").cursor_pointer()
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::RotateCw))
                                        .accessibility_label("顺时针旋转 90°").tooltip("顺时针旋转 90°")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_inspector_command(
                                                "node.set",
                                                &json!({"id": node_id, "props": {"rotationDelta": -90.0}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("insp-flip-h").cursor_pointer()
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::FlipH))
                                        .accessibility_label("水平翻转").tooltip("水平翻转")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_inspector_command("object.flipH", "{}", window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("insp-flip-v").cursor_pointer()
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::FlipV))
                                        .accessibility_label("垂直翻转").tooltip("垂直翻转")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_inspector_command("object.flipV", "{}", window, cx);
                                        })),
                                ),
                        ),
                )
                .when(insp.supports_constraints, |sec| {
                    sec.child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div().flex_1().min_w_0().child(fields::choice_input(
                                    "水平约束",
                                    muted,
                                    Select::new(&self.inputs.constraint_h_select).cursor_pointer()
                                        .with_size(Size::Small)
                                        .placeholder("不同"),
                                )),
                            )
                            .child(
                                div().flex_1().min_w_0().child(fields::choice_input(
                                    "垂直约束",
                                    muted,
                                    Select::new(&self.inputs.constraint_v_select).cursor_pointer()
                                        .with_size(Size::Small)
                                        .placeholder("不同"),
                                )),
                            ),
                    )
                });
            panel =
                panel.child(self.inspector_section("position", "位置与旋转", position_section, cx));

            // 3. 布局：尺寸 W/H + 等比锁定按钮 + 尺寸行为（仅自动布局/文本）+ Frame 自动布局
            let aspect_locked = self.aspect_locked;
            let show_sizing =
                insp.auto_layout.is_some() || insp.parent_has_auto_layout || insp.text.is_some();
            let mut layout_section = v_flex()
                .gap_1p5()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(fields::number_input(
                            "W",
                            &self.inputs.w,
                            false,
                            muted,
                            danger,
                            self.field_errors.get("width").cloned(),
                        ))
                        .when(!is_line, |row| {
                            row.child(fields::number_input(
                                "H",
                                &self.inputs.h,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("height").cloned(),
                            ))
                            .child(
                                Button::new("insp-aspect-lock").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .toggled(aspect_locked)
                                    .icon(icon(if aspect_locked {
                                        ActionIcon::Link
                                    } else {
                                        ActionIcon::Unlink
                                    }))
                                    .accessibility_label(if aspect_locked {
                                        "已锁定等比缩放"
                                    } else {
                                        "锁定等比缩放"
                                    })
                                    .tooltip(if aspect_locked {
                                        "已锁定等比缩放"
                                    } else {
                                        "锁定等比缩放"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.aspect_locked = !this.aspect_locked;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .when(show_sizing, |sec| {
                    sec.child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div().flex_1().min_w_0().child(fields::choice_input(
                                    "宽度行为",
                                    muted,
                                    Select::new(&self.inputs.sizing_h_select).cursor_pointer()
                                        .disabled(
                                            insp.unsupported_fields.contains(&"sizingH".into()),
                                        )
                                        .with_size(Size::Small)
                                        .placeholder("不同"),
                                )),
                            )
                            .child(
                                div().flex_1().min_w_0().child(fields::choice_input(
                                    "高度行为",
                                    muted,
                                    Select::new(&self.inputs.sizing_v_select).cursor_pointer()
                                        .disabled(
                                            insp.unsupported_fields.contains(&"sizingV".into()),
                                        )
                                        .with_size(Size::Small)
                                        .placeholder("不同"),
                                )),
                            ),
                    )
                });

            if is_frame && sel_count == 1 && !insp.has_children {
                let clip_on = insp.clip_content;
                let enabled = insp.auto_layout.is_some();
                layout_section = layout_section
                    .child(
                        h_flex()
                            .pt_1()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted)
                                    .child("裁剪超出内容"),
                            )
                            .child(
                                Switch::new("insp-clip-switch").cursor_pointer()
                                    .with_size(Size::Small)
                                    .checked(clip_on && !insp.mixed_fields.contains(&"clip".into()))
                                    .on_change(cx.listener(move |this, on, window, cx| {
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"clip": *on}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .pt_1()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted)
                                    .child("自动布局"),
                            )
                            .child(
                                Switch::new("insp-autolayout-switch").cursor_pointer()
                                    .with_size(Size::Small)
                                    .checked(enabled)
                                    .on_change(cx.listener(move |this, on, window, cx| {
                                        if *on {
                                            this.run_inspector_command(
                                                "layout.add",
                                                &json!({"ids": [node_id], "direction": "vertical"})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        } else {
                                            this.run_inspector_command(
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
                    let is_wrap = al.wrap;
                    let dir_idx = match al.direction.as_str() {
                        "vertical" => 1,
                        "grid" => 2,
                        _ => 0,
                    };
                    let main_idx = match al.main_align.as_str() {
                        "center" => 1,
                        "max" => 2,
                        "spaceBetween" => 3,
                        _ => 0,
                    };
                    let cross_idx = match al.cross_align.as_str() {
                        "center" => 1,
                        "max" => 2,
                        _ => 0,
                    };
                    layout_section = layout_section
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(
                                    TabBar::new("insp-al-dir")
                                        .segmented()
                                        .with_size(Size::XSmall)
                                        .selected_index(dir_idx)
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::ArrowRight)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::ArrowDown)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::Grid)))
                                        .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                                            let val = match *idx {
                                                1 => "vertical",
                                                2 => "grid",
                                                _ => "horizontal",
                                            };
                                            this.run_inspector_command(
                                                "node.set",
                                                &json!({"id": node_id, "props": {"layout": val}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .when(is_h, |row| {
                                    row.child(
                                        Button::new("insp-al-wrap").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .compact()
                                            .toggled(is_wrap)
                                            .icon(icon(ActionIcon::LayoutWrap))
                                            .accessibility_label("自动换行 (Wrap)")
                                            .tooltip(if is_wrap {
                                                "关闭自动换行"
                                            } else {
                                                "开启自动换行 (Wrap)"
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.run_inspector_command(
                                                    "node.set",
                                                    &json!({"id": node_id, "props": {"wrap": !is_wrap}})
                                                        .to_string(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                        .child(fields::number_input("间距", &self.inputs.al_gap, false, muted, danger, self.field_errors.get("alGap").cloned()))
                        .child(h_flex().justify_between().items_center()
                            .child(div().text_xs().text_color(muted).child("内边距"))
                            .child(Button::new("padding-link").cursor_pointer().xsmall().ghost().compact().toggled(self.padding_linked)
                                .icon(icon(ActionIcon::CornerIndependent))
                                .accessibility_label("统一或独立内边距")
                                .tooltip("切换统一内边距与独立四边")
                                .on_click(cx.listener(|this, _, _, cx| { this.padding_linked = !this.padding_linked; cx.notify(); }))))
                        .child(if self.padding_linked {
                            fields::number_input("统一内边距", &self.inputs.al_pad, false, muted, danger, self.field_errors.get("alPad").cloned()).into_any_element()
                        } else {
                            v_flex().gap_1p5()
                                .child(h_flex().gap_1p5()
                                    .child(fields::number_input("上", &self.inputs.padding_sides[0], false, muted, danger, self.field_errors.get("paddingTop").cloned()))
                                    .child(fields::number_input("右", &self.inputs.padding_sides[1], false, muted, danger, self.field_errors.get("paddingRight").cloned())))
                                .child(h_flex().gap_1p5()
                                    .child(fields::number_input("下", &self.inputs.padding_sides[2], false, muted, danger, self.field_errors.get("paddingBottom").cloned()))
                                    .child(fields::number_input("左", &self.inputs.padding_sides[3], false, muted, danger, self.field_errors.get("paddingLeft").cloned())))
                                .into_any_element()
                        })
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(
                                    TabBar::new("insp-al-main")
                                        .segmented()
                                        .with_size(Size::XSmall)
                                        .selected_index(main_idx)
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignLeft)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignHCenter)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignRight)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::DistributeH)))
                                        .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                                            let val = match *idx {
                                                1 => "center",
                                                2 => "max",
                                                3 => "spaceBetween",
                                                _ => "min",
                                            };
                                            this.run_inspector_command(
                                                "node.set",
                                                &json!({"id": node_id, "props": {"mainAlign": val}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    TabBar::new("insp-al-cross")
                                        .segmented()
                                        .with_size(Size::XSmall)
                                        .selected_index(cross_idx)
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignTop)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignVCenter)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignBottom)))
                                        .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                                            let val = match *idx {
                                                1 => "center",
                                                2 => "max",
                                                _ => "min",
                                            };
                                            this.run_inspector_command(
                                                "node.set",
                                                &json!({"id": node_id, "props": {"crossAlign": val}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        );
                }
            }
            panel = panel.child(self.inspector_section("layout", "布局", layout_section, cx));

            // 4. 外观与圆角（常驻展开卡片：显隐/混合模式/不透明度；圆角与 2×2 独立四角/平滑度直接展示）
            let vis = insp.visible;
            let blend_non_default =
                !matches!(insp.blend_mode.as_str(), "Pass through" | "Normal" | "");
            let blend_shown = self.blend_open || blend_non_default;
            let mut appearance_section = v_flex()
                .gap_1p5()
                .min_w_0()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(
                            Button::new("insp-node-vis").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .toggled(!vis)
                                .icon(icon(if vis {
                                    ActionIcon::Eye
                                } else {
                                    ActionIcon::EyeOff
                                }))
                                .accessibility_label(if vis { "隐藏图层" } else { "显示图层" })
                                .tooltip(if vis { "隐藏图层" } else { "显示图层" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_inspector_command(
                                        "node.set",
                                        &json!({"id": node_id, "props": {"visible": !vis}})
                                            .to_string(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("insp-blend-toggle").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .toggled(blend_shown)
                                .icon(icon(ActionIcon::Blend))
                                .accessibility_label("混合模式")
                                .tooltip("混合模式")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.blend_open = !this.blend_open;
                                    cx.notify();
                                })),
                        )
                        .child(fields::number_input(
                            "◐",
                            &self.inputs.opacity,
                            false,
                            muted,
                            danger,
                            self.field_errors.get("opacity").cloned(),
                        )),
                )
                .when(blend_shown, |el| {
                    el.child(fields::choice_input(
                        "混合模式",
                        muted,
                        Select::new(&self.inputs.blend_mode_select).cursor_pointer()
                            .disabled(insp.unsupported_fields.contains(&"blend".into()))
                            .small()
                            .placeholder("混合模式"),
                    ))
                });
            if insp.supports_corners {
                let indep_ok = insp.supports_independent_corners;
                let has_independent_corners = indep_ok
                    && insp
                        .corner_radii
                        .iter()
                        .any(|v| (*v - insp.corner_radii[0]).abs() > 1e-6);
                let corners_open = indep_ok && (self.corners_expanded || has_independent_corners);
                appearance_section = appearance_section
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .items_center()
                            .child(fields::number_input(
                                "╭",
                                &self.inputs.radius,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("cornerRadius").cloned(),
                            ))
                            .child(fields::number_input(
                                "平滑",
                                &self.inputs.corner_smoothing,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("cornerSmoothing").cloned(),
                            ))
                            .when(indep_ok, |row| {
                                row.child(
                                    Button::new("insp-corners-expand").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .toggled(corners_open)
                                        .icon(icon(ActionIcon::CornerIndependent))
                                        .accessibility_label("独立四角圆角")
                                        .tooltip("展开/收起独立四角圆角")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.corners_expanded = !this.corners_expanded;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .when(corners_open, |el| {
                        el.child(
                            h_flex()
                                .gap_1p5()
                                .min_w_0()
                                .child(fields::number_input(
                                    "左上",
                                    &self.inputs.radius_tl,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("cornerTL").cloned(),
                                ))
                                .child(fields::number_input(
                                    "右上",
                                    &self.inputs.radius_tr,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("cornerTR").cloned(),
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .min_w_0()
                                .child(fields::number_input(
                                    "右下",
                                    &self.inputs.radius_br,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("cornerBR").cloned(),
                                ))
                                .child(fields::number_input(
                                    "左下",
                                    &self.inputs.radius_bl,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("cornerBL").cloned(),
                                )),
                        )
                    });
            }

            // 5. 排版（选中文本节点时常驻展开：全宽字体 Select + 字重/字号 + 行高/字距 + 段距/文本尺寸模式 + 水平4键/垂直3键）
            if let Some(text) = &insp.text {
                let cur_resize = text.auto_resize.clone();
                let cur_align_h = text.text_align.clone();
                let cur_align_v = text.text_align_v.clone();
                let resize_idx = match cur_resize.as_str() {
                    "height" => 1,
                    "none" | "truncate" => 2,
                    _ => 0,
                };
                let resize_grp = TabBar::new("insp-text-resize")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(resize_idx)
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::TextAutoWidth)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::TextAutoHeight)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::TextFixed)))
                    .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                        let val = match *idx {
                            1 => "height",
                            2 => "none",
                            _ => "widthAndHeight",
                        };
                        this.run_inspector_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"textAutoResize": val}}).to_string(),
                            window,
                            cx,
                        );
                    }));
                let align_h_idx = match cur_align_h.as_str() {
                    "center" => 1,
                    "right" => 2,
                    "justified" => 3,
                    _ => 0,
                };
                let align_h_grp = TabBar::new("insp-text-align-h")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(align_h_idx)
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignLeft)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignHCenter)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignRight)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::DistributeH)))
                    .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                        let val = match *idx {
                            1 => "center",
                            2 => "right",
                            3 => "justified",
                            _ => "left",
                        };
                        this.run_inspector_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"textAlign": val}}).to_string(),
                            window,
                            cx,
                        );
                    }));
                let align_v_idx = match cur_align_v.as_str() {
                    "middle" => 1,
                    "bottom" => 2,
                    _ => 0,
                };
                let align_v_grp = TabBar::new("insp-text-align-v")
                    .segmented()
                    .with_size(Size::XSmall)
                    .selected_index(align_v_idx)
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignTop)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignVCenter)))
                    .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::AlignBottom)))
                    .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                        let val = match *idx {
                            1 => "middle",
                            2 => "bottom",
                            _ => "top",
                        };
                        this.run_inspector_command(
                            "node.set",
                            &json!({"id": node_id, "props": {"textAlignVertical": val}})
                                .to_string(),
                            window,
                            cx,
                        );
                    }));
                let text_section = v_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        div().w_full().min_w_0().child(fields::choice_input(
                            "",
                            muted,
                            Combobox::new(&self.inputs.font_select)
                                .small()
                                .placeholder("选择字体")
                                .search_placeholder("搜索中文名称或字体 family…")
                                .menu_width(px(300.0))
                                .menu_max_h(px(320.0))
                                .empty(|_, cx| {
                                    div()
                                        .p_3()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("没有匹配字体，请尝试其他名称")
                                })
                                .footer(|_, cx| {
                                    div()
                                        .p_2()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("常用字体列表；字体或字重缺失时可能使用替代字体")
                                }),
                        )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(
                                div().flex_1().min_w_0().child(fields::choice_input(
                                    "",
                                    muted,
                                    Select::new(&self.inputs.font_weight_select).cursor_pointer()
                                        .disabled(
                                            insp.unsupported_fields.contains(&"fontStyle".into()),
                                        )
                                        .with_size(Size::Small)
                                        .placeholder("字重：不同"),
                                )),
                            )
                            .child(fields::number_input(
                                "字",
                                &self.inputs.font_size,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("fontSize").cloned(),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_end()
                            .child(
                                div().w(px(76.0)).flex_shrink_0().child(fields::choice_input(
                                    "行高",
                                    muted,
                                    Select::new(&self.inputs.line_height_mode).cursor_pointer()
                                        .with_size(Size::Small)
                                        .placeholder("模式"),
                                )),
                            )
                            .child(fields::number_input(
                                "行高",
                                &self.inputs.line_height,
                                text.line_height_mode == "auto",
                                muted,
                                danger,
                                self.field_errors.get("lineHeight").cloned(),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(fields::number_input(
                                "距%",
                                &self.inputs.letter_spacing,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("letterSpacing").cloned(),
                            ))
                            .child(fields::number_input(
                                "段",
                                &self.inputs.paragraph_spacing,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("paragraphSpacing").cloned(),
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(align_h_grp)
                            .child(align_v_grp),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("文本框模式"))
                            .child(resize_grp),
                    );
                if sel_count <= 1 || !insp.unsupported_fields.contains(&"fontSize".into()) {
                    panel = panel.child(self.inspector_section("text", "排版", text_section, cx));
                }
            }

            panel = panel.child(self.inspector_section("appearance", "外观", appearance_section, cx));

            // 4B. 弧形（仅椭圆节点）
            if insp.ellipse_arc.is_some() {
                let arc_section = v_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(fields::number_input(
                                "起始",
                                &self.inputs.arc_start,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("arcStart").cloned(),
                            ))
                            .child(fields::number_input(
                                "扫掠",
                                &self.inputs.arc_sweep,
                                false,
                                muted,
                                danger,
                                self.field_errors.get("arcSweep").cloned(),
                            )),
                    )
                    .child(fields::number_input(
                        "内径",
                        &self.inputs.arc_inner,
                        false,
                        muted,
                        danger,
                        self.field_errors.get("arcInner").cloned(),
                    ));
                panel = panel.child(self.inspector_section("arc", "弧形", arc_section, cx));
            }

            // 4C. 多边形 / 星形（仅 Polygon / Star 节点）
            if let Some(ps) = &insp.polygon_star {
                let title = if ps.is_star { "星形" } else { "多边形" };
                let ps_section = h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(fields::number_input(
                        "边数",
                        &self.inputs.point_count,
                        false,
                        muted,
                        danger,
                        self.field_errors.get("pointCount").cloned(),
                    ))
                    .when(ps.is_star, |row| {
                        row.child(fields::number_input(
                            "内径",
                            &self.inputs.inner_radius,
                            false,
                            muted,
                            danger,
                            self.field_errors.get("innerRadius").cloned(),
                        ))
                    });
                panel = panel.child(self.inspector_section("polygon-star", title, ps_section, cx));
            }

            // 6. 填充 / 描边 / 效果（纵向平铺分区，标题行右侧放置 `+` 操作按钮）
            if insp.supports_fill {
                let has_fill =
                    insp.fill_hex.is_some() || insp.mixed_fields.contains(&"fill".into());
                let fill_vis = insp.fill_visible;
                let fill_action = (!has_fill).then(|| {
                    Button::new("insp-fill-add").cursor_pointer()
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::Add))
                        .accessibility_label("添加填充")
                        .tooltip("添加填充")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_inspector_command(
                                "node.set",
                                &json!({"id": node_id, "props": {"fill": "#3B82F6"}}).to_string(),
                                window,
                                cx,
                            );
                        }))
                        .into_any_element()
                });
                let fill_body = has_fill.then(|| {
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .items_center()
                        .child(
                            ColorPicker::new(&self.inputs.fill_picker).cursor_pointer()
                                .with_size(Size::Small)
                                .anchor(Anchor::TopRight)
                                .accessibility_label("选择填充色")
                                .featured_colors(featured_node_colors.clone()),
                        )
                        .child(div().flex_1().min_w_0().child(fields::color_input(
                            "fill-hex",
                            "填充颜色",
                            &self.inputs.fill,
                            danger,
                            self.field_errors.get("fill").cloned(),
                        )))
                        .child(
                            Button::new("insp-fill-vis").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(if fill_vis {
                                    ActionIcon::Eye
                                } else {
                                    ActionIcon::EyeOff
                                }))
                                .tooltip(if fill_vis { "隐藏填充" } else { "显示填充" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_inspector_command(
                                        "node.set",
                                        &json!({"id": node_id, "props": {"fillVisible": !fill_vis}})
                                            .to_string(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("insp-fill-clear").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(ActionIcon::Minus))
                                .accessibility_label("移除填充")
                                .tooltip("移除填充")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.run_inspector_command(
                                        "node.set",
                                        &json!({"id": node_id, "props": {"fill": "none"}})
                                            .to_string(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .into_any_element()
                });
                panel = panel.child(self.inspector_section_with_action(
                    "填充",
                    fill_action,
                    fill_body,
                    cx,
                ));
            }

            // 7. 描边（无描边时极简标题行 + 右侧 `+`；有描边或线段/箭头时展示颜色、显隐/移除、粗细与端点/对齐/虚线）
            let has_stroke =
                insp.stroke_hex.is_some() || insp.mixed_fields.contains(&"stroke".into());
            let show_stroke_controls = has_stroke || is_line_or_arrow;
            let stroke_vis = insp.stroke_visible;
            let stroke_dashed = insp.stroke_dashed;
            let cur_sw = insp.stroke_weight;

            let stroke_action = (!show_stroke_controls).then(|| {
                Button::new("insp-stroke-add").cursor_pointer()
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::Add))
                    .accessibility_label("添加描边")
                    .tooltip("添加描边")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_inspector_command(
                            "node.set",
                            &json!({
                                "id": node_id,
                                "props": {"stroke": "#EF4444", "strokeWeight": 4.0}
                            })
                            .to_string(),
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
            });
            let mut stroke_section = v_flex().gap_1p5().min_w_0();
            if show_stroke_controls {
                stroke_section = stroke_section
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .items_center()
                            .child(
                                ColorPicker::new(&self.inputs.stroke_picker).cursor_pointer()
                                    .with_size(Size::Small)
                                    .anchor(Anchor::TopRight)
                                    .accessibility_label("选择描边色")
                                    .featured_colors(featured_node_colors.clone()),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    fields::color_input("stroke-hex", "描边颜色", &self.inputs.stroke, danger, self.field_errors.get("stroke").cloned()),
                                ),
                            )
                            .child(
                                Button::new("insp-stroke-vis").cursor_pointer()
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(if stroke_vis {
                                        ActionIcon::Eye
                                    } else {
                                        ActionIcon::EyeOff
                                    }))
                                    .tooltip(if stroke_vis { "隐藏描边" } else { "显示描边" })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"strokeVisible": !stroke_vis}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .when(!is_arrow, |row| {
                                row.child({
                                    let adv_shell = shell_entity.clone();
                                let cap_start_sel = self.inputs.stroke_cap_start_select.clone();
                                let cap_end_sel = self.inputs.stroke_cap_select.clone();
                                let dash_in = self.inputs.stroke_dash.clone();
                                let gap_in = self.inputs.stroke_gap.clone();
                                let cur_join = insp.stroke_join.clone();
                                let start_cap_disabled = insp.unsupported_fields.contains(&"startCap".into());
                                let end_cap_disabled = insp.unsupported_fields.contains(&"endCap".into());
                                let join_disabled = insp.unsupported_fields.contains(&"strokeJoin".into());
                                Popover::new("insp-stroke-adv-popover")
                                    .anchor(Anchor::TopRight)
                                    .trigger(
                                        Button::new("insp-stroke-adv-btn").cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .compact()
                                            .icon(icon(ActionIcon::CaptureSettings))
                                            .accessibility_label("高级描边设置")
                                            .tooltip("高级描边设置（端点、连接、虚线）"),
                                    )
                                    .content(move |_, _, cx| {
                                        let errors = adv_shell.read(cx).field_errors.clone();
                                        let join_idx = match cur_join.as_str() {
                                            "bevel" => 1,
                                            "round" => 2,
                                            _ => 0,
                                        };
                                        let s_join = adv_shell.clone();
                                        let join_tabs = TabBar::new("insp-stroke-join")
                                            .segmented()
                                            .with_size(Size::XSmall)
                                            .selected_index(join_idx)
                                            .child(Tab::new().cursor_pointer().label("尖角").disabled(join_disabled))
                                            .child(Tab::new().cursor_pointer().label("斜角").disabled(join_disabled))
                                            .child(Tab::new().cursor_pointer().label("圆角").disabled(join_disabled))
                                            .on_click(move |idx: &usize, window, cx| {
                                                let val = match *idx {
                                                    1 => "bevel",
                                                    2 => "round",
                                                    _ => "miter",
                                                };
                                                s_join.update(cx, |this, cx| {
                                                    this.run_inspector_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"strokeJoin": val}})
                                                            .to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            });
                                        v_flex()
                                            .w(px(236.0))
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(fg)
                                                    .child("高级描边"),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .min_w_0()
                                                    .child(div().flex_1().min_w_0().child(
                                                        fields::choice_input(
                                                            "起点",
                                                            muted,
                                                            Select::new(&cap_start_sel).cursor_pointer()
                                                                .disabled(start_cap_disabled)
                                                                .small()
                                                                .placeholder("起点"),
                                                        ),
                                                    ))
                                                    .child(div().flex_1().min_w_0().child(
                                                        fields::choice_input(
                                                            "终点",
                                                            muted,
                                                            Select::new(&cap_end_sel).cursor_pointer()
                                                                .disabled(end_cap_disabled)
                                                                .small()
                                                                .placeholder("终点"),
                                                        ),
                                                    )),
                                            )
                                            .child(
                                                h_flex()
                                                    .justify_between()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(div().text_xs().text_color(muted).child("转角"))
                                                    .child(join_tabs),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .min_w_0()
                                                    .child(fields::number_input(
                                                        "实线",
                                                        &dash_in,
                                                        false,
                                                        muted,
                                                        danger,
                                                        errors.get("dashes").cloned(),
                                                    ))
                                                    .child(fields::number_input(
                                                        "间隔",
                                                        &gap_in,
                                                        false,
                                                        muted,
                                                        danger,
                                                        errors.get("dashes").cloned(),
                                                    )),
                                            )
                                    })
                                })
                            })
                            .when(!is_arrow, |row| {
                                row.child(
                                    Button::new("insp-stroke-clear").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(ActionIcon::Minus))
                                        .accessibility_label("移除描边")
                                        .tooltip("移除描边")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_inspector_command(
                                                "node.set",
                                                &json!({"id": node_id, "props": {"stroke": "none"}})
                                                    .to_string(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(fields::number_input("粗", &self.inputs.stroke_weight, false, muted, danger, self.field_errors.get("strokeWeight").cloned()))
                            .when(!is_arrow, |row| {
                                row.child(
                                    TabBar::new("insp-stroke-style")
                                        .segmented()
                                        .with_size(Size::XSmall)
                                        .selected_index(usize::from(stroke_dashed))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::ToolLine)))
                                        .child(Tab::new().cursor_pointer().icon(icon(ActionIcon::More)))
                                        .on_click(cx.listener(move |this, idx: &usize, window, cx| {
                                            if *idx == 0 {
                                                this.run_inspector_command(
                                                    "node.set",
                                                    &json!({"id": node_id, "props": {"dashes": []}})
                                                        .to_string(),
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                let dash = (cur_sw * 2.5).clamp(4.0, 24.0);
                                                this.run_inspector_command(
                                                    "node.set",
                                                    &json!({"id": node_id, "props": {"dashes": [dash, dash * 0.75]}})
                                                        .to_string(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                            }),
                    );
                if !is_arrow {
                    stroke_section = stroke_section.child(if is_line {
                        fields::choice_input(
                            "线条端点",
                            muted,
                            Select::new(&self.inputs.stroke_cap_select).cursor_pointer()
                                .disabled(insp.unsupported_fields.contains(&"endCap".into()))
                                .small()
                                .placeholder("端点"),
                        )
                    } else {
                        fields::choice_input(
                            "描边位置",
                            muted,
                            Select::new(&self.inputs.stroke_align_select).cursor_pointer()
                                .disabled(insp.unsupported_fields.contains(&"strokeAlign".into()))
                                .small()
                                .placeholder("位置"),
                        )
                    });
                }
            }
            let stroke_body = show_stroke_controls.then(|| stroke_section.into_any_element());
            if insp.supports_stroke {
                panel = panel.child(self.inspector_section_with_action(
                    "描边",
                    stroke_action,
                    stroke_body,
                    cx,
                ));
            }

            // 8. 效果（克制主流风格：标题行右侧轻量 `+` 下拉菜单；已有效果单行紧凑列表 + Popover 调参）
            let shell_for_eff_menu = shell_entity.clone();
            let effects_action = Some(
                Button::new("insp-effect-add").cursor_pointer()
                    .with_size(Size::XSmall)
                    .ghost()
                    .compact()
                    .icon(icon(ActionIcon::Add))
                    .accessibility_label("添加投影或模糊效果")
                    .tooltip("添加投影或模糊效果")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let s_shadow = shell_for_eff_menu.clone();
                        let s_inner = shell_for_eff_menu.clone();
                        let s_lblur = shell_for_eff_menu.clone();
                        let s_bblur = shell_for_eff_menu.clone();
                        menu.item(PopupMenuItem::new("添加投影").on_click(
                            move |_, window, cx| {
                                s_shadow.update(cx, |this, cx| {
                                    this.add_effect_kind("dropShadow", window, cx);
                                });
                            },
                        ))
                        .item(PopupMenuItem::new("添加内阴影").on_click(
                            move |_, window, cx| {
                                s_inner.update(cx, |this, cx| {
                                    this.add_effect_kind("innerShadow", window, cx);
                                });
                            },
                        ))
                        .item(PopupMenuItem::new("添加图层模糊").on_click(
                            move |_, window, cx| {
                                s_lblur.update(cx, |this, cx| {
                                    this.add_effect_kind("layerBlur", window, cx);
                                });
                            },
                        ))
                        .item(
                            PopupMenuItem::new("添加背景模糊").on_click(
                                move |_, window, cx| {
                                    s_bblur.update(cx, |this, cx| {
                                        this.add_effect_kind("backgroundBlur", window, cx);
                                    });
                                },
                            ),
                        )
                    })
                    .into_any_element(),
            );
            let mut effects_section = v_flex().gap_1p5().min_w_0();

            for eff in &insp.effects {
                let eff_idx = eff.index;
                let eff_for_vis = eff.clone();
                let eff_for_pop = eff.clone();
                let is_shadow = matches!(eff.kind.as_str(), "dropShadow" | "innerShadow");
                let summary = if is_shadow {
                    format!(
                        "{}  {:.0},{:.0} · {:.0}",
                        localize_effect_kind(&eff.kind),
                        eff.offset_x,
                        eff.offset_y,
                        eff.radius
                    )
                } else {
                    format!("{}  r:{:.0}", localize_effect_kind(&eff.kind), eff.radius)
                };
                let shell_for_open = shell_entity.clone();
                let shell_entity_for_error = shell_entity.clone();
                let eff_ox = self.inputs.eff_offset_x.clone();
                let eff_oy = self.inputs.eff_offset_y.clone();
                let eff_rad = self.inputs.eff_radius.clone();
                let eff_spread = self.inputs.eff_spread.clone();
                let eff_alpha = self.inputs.eff_alpha.clone();
                let eff_hex = self.inputs.eff_color_hex.clone();
                let eff_picker = self.inputs.eff_color_picker.clone();
                let palette_for_pop = featured_node_colors.clone();
                let eff_title = localize_effect_kind(&eff.kind);

                effects_section = effects_section.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new(("insp-eff-vis", eff_idx)).cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(if eff.visible {
                                    ActionIcon::Eye
                                } else {
                                    ActionIcon::EyeOff
                                }))
                                .tooltip(if eff.visible {
                                    "隐藏效果"
                                } else {
                                    "显示效果"
                                })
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
                            div().flex_1().min_w_0().child(
                                Popover::new(("insp-eff-pop", eff_idx))
                                    .anchor(Anchor::TopRight)
                                    .on_open_change(move |open, window, cx| {
                                        if *open {
                                            let eff_copy = eff_for_pop.clone();
                                            shell_for_open.update(cx, |this, cx| {
                                                this.settle_inspector_before_navigation(window, cx);
                                                this.selected_effect_idx = Some(eff_idx);
                                                this.sync_selected_effect_inputs(
                                                    &eff_copy, true, window, cx,
                                                );
                                            });
                                        }
                                    })
                                    .trigger(
                                        Button::new(("insp-eff-tune", eff_idx)).cursor_pointer()
                                            .with_size(Size::XSmall)
                                            .ghost()
                                            .compact()
                                            .w_full()
                                            .icon(icon(ActionIcon::CaptureSettings))
                                            .label(summary)
                                            .accessibility_label("点击调节效果参数")
                                            .tooltip("点击调节效果参数"),
                                    )
                                    .content(move |_, _, cx| {
                                        let error = shell_entity_for_error
                                            .read(cx)
                                            .field_errors
                                            .get("effect")
                                            .cloned();
                                        let mut body = v_flex().w(px(228.0)).gap_2().child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(fg)
                                                .child(format!("{eff_title}参数")),
                                        );
                                        if is_shadow {
                                            body = body
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .min_w_0()
                                                        .child(prefix_number_input(
                                                            "X", &eff_ox, muted, danger,
                                                        ))
                                                        .child(prefix_number_input(
                                                            "Y", &eff_oy, muted, danger,
                                                        )),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .min_w_0()
                                                        .child(prefix_number_input(
                                                            "模糊", &eff_rad, muted, danger,
                                                        ))
                                                        .child(prefix_number_input(
                                                            "扩展", &eff_spread, muted, danger,
                                                        )),
                                                )
                                                .child(prefix_number_input(
                                                    "透明", &eff_alpha, muted, danger,
                                                ))
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .min_w_0()
                                                        .items_center()
                                                        .child(
                                                            ColorPicker::new(&eff_picker).cursor_pointer()
                                                                .with_size(Size::Small)
                                                                .anchor(Anchor::TopRight)
                                                                .accessibility_label("选择阴影颜色")
                                                                .featured_colors(
                                                                    palette_for_pop.clone(),
                                                                ),
                                                        )
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&eff_hex)
                                                                    .with_size(Size::Small),
                                                            ),
                                                        ),
                                                );
                                        } else {
                                            body = body.child(prefix_number_input(
                                                "半径", &eff_rad, muted, danger,
                                            ));
                                        }
                                        if let Some(error) = error {
                                            body = body.child(
                                                Alert::error("effect-input-error", error).small(),
                                            );
                                        }
                                        body
                                    }),
                            ),
                        )
                        .child(
                            Button::new(("insp-eff-del", eff_idx)).cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(ActionIcon::Minus))
                                .accessibility_label("移除效果")
                                .tooltip("移除效果")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_effect_at(node_id, eff_idx, window, cx);
                                })),
                        ),
                );
            }
            if sel_count == 1 {
                let effects_body =
                    (!insp.effects.is_empty()).then(|| effects_section.into_any_element());
                panel = panel.child(self.inspector_section_with_action(
                    "效果",
                    effects_action,
                    effects_body,
                    cx,
                ));
            }
            if !insp.selection_colors.is_empty() {
                let mut sc_list = v_flex().gap_1().min_w_0();
                for (sc_idx, sc) in insp.selection_colors.iter().enumerate() {
                    let swatch_rgba = u32::from_str_radix(sc.hex.trim_start_matches('#'), 16)
                        .unwrap_or(0x3B82F6);
                    let hex_label = sc.hex.clone();
                    let count_label = format!("×{}", sc.count);
                    let targets_json = sc.targets_json.clone();
                    sc_list = sc_list.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .justify_between()
                            .items_center()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .size(px(14.0))
                                            .flex_shrink_0()
                                            .rounded(px(3.0))
                                            .border_1()
                                            .border_color(border)
                                            .bg(rgb(swatch_rgba)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family("Consolas")
                                            .text_color(fg)
                                            .child(hex_label),
                                    )
                                    .child(div().text_xs().text_color(muted).child(count_label)),
                            )
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .items_center()
                                    .children(
                                        [
                                            ("#3B82F6", 0x3B82F6u32),
                                            ("#EF4444", 0xEF4444u32),
                                            ("#10B981", 0x10B981u32),
                                            ("#111827", 0x111827u32),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(p_idx, (hex_str, hex_num))| {
                                            let t_json = targets_json.clone();
                                            div()
                                                .id(("sel-col-dot", sc_idx * 10 + p_idx))
                                                .size(px(10.0))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(border)
                                                .bg(rgb(hex_num))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if let Ok(targets) = serde_json::from_str::<serde_json::Value>(&t_json) {
                                                        this.run_inspector_command(
                                                            "selection.replaceColor",
                                                            &json!({"targets": targets, "color": hex_str}).to_string(),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                }))
                                        }),
                                    ),
                            ),
                    );
                }
                panel = panel.child(self.inspector_section("sel-colors", "选区颜色", sc_list, cx));
            }
            }
        } else {
            let defs = &overview.tool_defaults;
            let tool_name = match overview.active_tool.as_str() {
                "text" => Some("文字工具"),
                "rectangle" => Some("矩形工具"),
                "ellipse" => Some("椭圆工具"),
                "polygon" => Some("多边形工具"),
                "star" => Some("星形工具"),
                "line" => Some("直线工具"),
                "arrow" => Some("箭头工具"),
                "scale" => Some("等比缩放"),
                _ => None,
            };
            if let Some(tool_name) = tool_name {
                header = div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(border)
                    .text_xs()
                    .font_semibold()
                    .text_color(fg)
                    .child(tool_name)
                    .into_any_element();
                match overview.active_tool.as_str() {
                    "text" => {
                        panel = panel
                            .child(self.inspector_section(
                                "tool-text-typo",
                                "排版",
                                v_flex()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(fields::choice_input(
                                        "",
                                        muted,
                                        Combobox::new(&self.inputs.font_select)
                                            .small()
                                            .placeholder("选择字体")
                                            .search_placeholder("搜索中文名称或字体 family…")
                                            .menu_width(px(300.0))
                                            .menu_max_h(px(320.0)),
                                    ))
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .min_w_0()
                                            .items_center()
                                            .child(div().flex_1().min_w_0().child(
                                                fields::choice_input(
                                                    "",
                                                    muted,
                                                    Select::new(&self.inputs.font_weight_select).cursor_pointer()
                                                        .with_size(Size::Small)
                                                        .placeholder("字重"),
                                                ),
                                            ))
                                            .child(fields::number_input(
                                                "字",
                                                &self.inputs.font_size,
                                                false,
                                                muted,
                                                danger,
                                                self.field_errors.get("fontSize").cloned(),
                                            )),
                                    ),
                                cx,
                            ))
                            .child(self.inspector_section(
                                "tool-text-color",
                                "文字颜色",
                                v_flex()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .min_w_0()
                                            .items_center()
                                            .child(
                                                ColorPicker::new(&self.inputs.fill_picker).cursor_pointer()
                                                    .with_size(Size::Small)
                                                    .anchor(Anchor::TopRight)
                                                    .accessibility_label("选择文字颜色")
                                                    .featured_colors(featured_node_palette()),
                                            )
                                            .child(div().flex_1().min_w_0().child(
                                                fields::color_input(
                                                    "fill-hex",
                                                    "文字颜色",
                                                    &self.inputs.fill,
                                                    danger,
                                                    self.field_errors.get("fill").cloned(),
                                                ),
                                            )),
                                    )
                                    .child(
                                        h_flex().gap_1().items_center().children(
                                            [
                                                ("#111827", 0x111827u32),
                                                ("#FFFFFF", 0xFFFFFFu32),
                                                ("#EF4444", 0xEF4444u32),
                                                ("#3B82F6", 0x3B82F6u32),
                                                ("#10B981", 0x10B981u32),
                                                ("#F59E0B", 0xF59E0Bu32),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(idx, (hex_str, hex_num))| {
                                                div()
                                                    .id(("tool-text-dot", idx))
                                                    .size(px(16.0))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(rgb(hex_num))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.submit_inspector_props(
                                                            "fill",
                                                            json!({"fill": hex_str}),
                                                            false,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                            }),
                                        ),
                                    ),
                                cx,
                            ))
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("点击画布即可按以上样式新建文字。"),
                            );
                    }
                    "rectangle" | "ellipse" | "polygon" | "star" => {
                        let supports_r = overview.active_tool != "ellipse";
                        if supports_r {
                            panel = panel.child(self.inspector_section(
                                "tool-shape-radius",
                                "圆角",
                                fields::number_input(
                                    "╭",
                                    &self.inputs.radius,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("cornerRadius").cloned(),
                                ),
                                cx,
                            ));
                        }
                        let has_fill = defs.shape_fill_hex.is_some();
                        let fill_action = (!has_fill).then(|| {
                            Button::new("tool-fill-add").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(ActionIcon::Add))
                                .tooltip("添加默认填充")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_inspector_props(
                                        "fill",
                                        json!({"fill": "#D9D9D9"}),
                                        false,
                                        window,
                                        cx,
                                    );
                                }))
                                .into_any_element()
                        });
                        let fill_body = has_fill.then(|| {
                            h_flex()
                                .gap_1()
                                .min_w_0()
                                .items_center()
                                .child(
                                    ColorPicker::new(&self.inputs.fill_picker).cursor_pointer()
                                        .with_size(Size::Small)
                                        .anchor(Anchor::TopRight)
                                        .accessibility_label("选择默认填充色")
                                        .featured_colors(featured_node_palette()),
                                )
                                .child(div().flex_1().min_w_0().child(fields::color_input(
                                    "fill-hex",
                                    "默认填充颜色",
                                    &self.inputs.fill,
                                    danger,
                                    self.field_errors.get("fill").cloned(),
                                )))
                                .child(
                                    Button::new("tool-fill-clear").cursor_pointer()
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(ActionIcon::Minus))
                                        .tooltip("移除默认填充")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.submit_inspector_props(
                                                "fill",
                                                json!({"fill": "none"}),
                                                false,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .into_any_element()
                        });
                        panel = panel.child(self.inspector_section_with_action(
                            "填充",
                            fill_action,
                            fill_body,
                            cx,
                        ));

                        let has_stroke = defs.shape_stroke_hex.is_some();
                        let stroke_action = (!has_stroke).then(|| {
                            Button::new("tool-stroke-add").cursor_pointer()
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(ActionIcon::Add))
                                .tooltip("添加默认描边")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_inspector_props(
                                        "stroke",
                                        json!({"stroke": "#111827", "strokeWeight": 2.0}),
                                        false,
                                        window,
                                        cx,
                                    );
                                }))
                                .into_any_element()
                        });
                        let stroke_body = has_stroke.then(|| {
                            v_flex()
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .min_w_0()
                                        .items_center()
                                        .child(
                                            ColorPicker::new(&self.inputs.stroke_picker).cursor_pointer()
                                                .with_size(Size::Small)
                                                .anchor(Anchor::TopRight)
                                                .accessibility_label("选择默认描边色")
                                                .featured_colors(featured_node_palette()),
                                        )
                                        .child(div().flex_1().min_w_0().child(
                                            fields::color_input(
                                                "stroke-hex",
                                                "默认描边颜色",
                                                &self.inputs.stroke,
                                                danger,
                                                self.field_errors.get("stroke").cloned(),
                                            ),
                                        ))
                                        .child(
                                            Button::new("tool-stroke-clear").cursor_pointer()
                                                .with_size(Size::XSmall)
                                                .ghost()
                                                .compact()
                                                .icon(icon(ActionIcon::Minus))
                                                .tooltip("移除默认描边")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_inspector_props(
                                                        "stroke",
                                                        json!({"stroke": "none"}),
                                                        false,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                                .child(fields::number_input(
                                    "粗",
                                    &self.inputs.stroke_weight,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("strokeWeight").cloned(),
                                ))
                                .into_any_element()
                        });
                        panel = panel.child(self.inspector_section_with_action(
                            "描边",
                            stroke_action,
                            stroke_body,
                            cx,
                        ));
                    }
                    "line" | "arrow" => {
                        panel = panel.child(self.inspector_section(
                            "tool-line-style",
                            "线条样式",
                            v_flex()
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .min_w_0()
                                        .items_center()
                                        .child(
                                            ColorPicker::new(&self.inputs.stroke_picker).cursor_pointer()
                                                .with_size(Size::Small)
                                                .anchor(Anchor::TopRight)
                                                .accessibility_label("选择线条颜色")
                                                .featured_colors(featured_node_palette()),
                                        )
                                        .child(div().flex_1().min_w_0().child(
                                            fields::color_input(
                                                "stroke-hex",
                                                "线条颜色",
                                                &self.inputs.stroke,
                                                danger,
                                                self.field_errors.get("stroke").cloned(),
                                            ),
                                        )),
                                )
                                .child(fields::number_input(
                                    "粗",
                                    &self.inputs.stroke_weight,
                                    false,
                                    muted,
                                    danger,
                                    self.field_errors.get("strokeWeight").cloned(),
                                )),
                            cx,
                        ));
                    }
                    _ => {
                        panel = panel.child(self.inspector_section(
                            "active-tool-hint",
                            tool_name,
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("请先选中对象以进行等比缩放。"),
                            cx,
                        ));
                    }
                }
            } else {
                panel = panel
                    .child(self.inspector_section(
                        "page-bg",
                        "画布背景",
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(
                                ColorPicker::new(&self.inputs.page_bg_picker).cursor_pointer()
                                    .with_size(Size::Small)
                                    .anchor(Anchor::TopRight)
                                    .accessibility_label("选择画布背景色")
                                    .featured_colors(featured_page_bg_palette()),
                            )
                            .child(div().flex_1().min_w_0().child(fields::color_input(
                                "page_bg-hex",
                                "画布背景颜色",
                                &self.inputs.page_bg,
                                danger,
                                self.field_errors.get("pageBg").cloned(),
                            ))),
                        cx,
                    ))
                    .child(div().px_3().py_3().child(
                        EmptyState::new(ActionIcon::ToolSelect, "未选中图层")
                            .description("点击画布上的对象或从图层树选择以编辑属性，当前可修改页面背景。"),
                    ));
            }
        }

        v_flex()
            .id("studio-inspector")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_color(cx.theme().sidebar_border)
            .child(header)
            .child(panel.overflow_y_scrollbar().id((
                "inspector-scroll",
                self.active_tab().map(|tab| tab.id).unwrap_or(0),
            )))
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2p5()
                    .border_t_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(
                        Button::new("insp-export-open").cursor_pointer()
                            .small()
                            .primary()
                            .w_full()
                            .label(if overview.selection.is_empty() {
                                "导出当前页面…"
                            } else {
                                "导出所选对象…"
                            })
                            .disabled(self.busy_op.is_some())
                            .accessibility_label("选择导出格式、范围与保存位置")
                            .tooltip("选择导出格式、范围与保存位置")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_export_dialog(window, cx)
                            })),
                    ),
            )
    }
}

impl StudioShell {
    fn inspector_section(
        &self,
        _key: &'static str,
        title: &'static str,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.inspector_section_with_action(title, None, Some(content.into_any_element()), cx)
    }

    fn inspector_section_with_action(
        &self,
        title: &'static str,
        action: Option<gpui_kit::gpui::AnyElement>,
        content: Option<gpui_kit::gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2p5()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(title),
                    )
                    .when_some(action, |row, el| row.child(el)),
            )
            .when_some(content, |sec, body| sec.child(div().w_full().min_w_0().child(body)))
    }
}
