mod fields;
use super::*;
pub(super) use fields::{field_error_message, prefix_number_input};
use gpui_kit::component::collapsible::Collapsible;
use gpui_kit::component::scroll::ScrollableElement as _;

impl StudioShell {
    pub(super) fn render_right_inspector(
        &self,
        overview: &DocumentOverview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;

        let mut header = div()
            .px_3()
            .py_2()
            .text_sm()
            .font_semibold()
            .child("页面属性")
            .into_any_element();
        let mut panel = v_flex()
            .id((
                "studio-inspector-scroll",
                self.active_tab().map(|tab| tab.id).unwrap_or(0),
            ))
            .flex_1()
            .min_h_0()
            .min_w_0()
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
            if overview.selection.len() > 1 {
                panel = panel.child(div().text_xs().text_color(muted).child(format!(
                    "已选择 {} 个对象。共同属性将应用到全部选区；不同值以“不同”显示。",
                    overview.selection.len()
                )));
            }
            let node_id = insp.node_id;
            let is_frame = insp.is_frame;
            let is_arrow = insp.is_arrow || insp.kind == "Arrow";
            let is_line = insp.is_line || insp.kind == "Line";
            let is_line_or_arrow = is_arrow || is_line;
            let sel_count = overview.selection.len();
            let can_align = sel_count >= 2 || (sel_count == 1 && insp.has_parent_frame);
            let can_distribute = sel_count >= 3;
            let featured_node_colors = featured_node_palette();
            let shell_entity = cx.entity().clone();

            // 1. 顶部标题区：中文节点类型名 + 右侧快捷操作图标（组合/解组、布尔运算、锁定）
            let locked = insp.locked;
            let header_title = if sel_count > 1 {
                format!("多选 ({sel_count})")
            } else {
                format!("{} · {}", localize_node_kind(&insp.kind), insp.name)
            };
            let mut header_actions = ToolbarGroup::new("inspector-header-actions")
                .label("对象操作")
                .xsmall()
                .flex_shrink_0();
            if sel_count >= 2 {
                header_actions = header_actions.child(
                    Button::new("insp-hdr-group")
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
                    Button::new("insp-hdr-ungroup")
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
                    Button::new("insp-hdr-bool")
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
                        }),
                );
            }
            header_actions = header_actions.child(
                Button::new("insp-node-lock")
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

            // 2. 位置：对齐（两组紧凑 3 键分段图标栏 + 分布入口）+ X/Y + 旋转/旋转90°/水平翻转/垂直翻转
            let align_h_grp = ButtonGroup::new("studio-align-h")
                .secondary()
                .compact()
                .with_size(Size::XSmall)
                .child(
                    Button::new("studio-align-l")
                        .secondary()
                        .compact()
                        .disabled(!can_align)
                        .icon(icon(ActionIcon::AlignLeft))
                        .accessibility_label("左对齐")
                        .accessibility_label("左对齐：需多选对象或位于画框内")
                        .tooltip("左对齐：需多选对象或位于画框内")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.run_inspector_command("align.left", "{}", window, cx);
                        })),
                )
                .child(
                    Button::new("studio-align-hc")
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
                    Button::new("studio-align-r")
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
                    Button::new("studio-align-t")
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
                    Button::new("studio-align-vc")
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
                    Button::new("studio-align-b")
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

                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_1()
                        .child(align_h_grp)
                        .child(align_v_grp)
                        .child(
                            Button::new("studio-dist-menu")
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .disabled(!can_distribute)
                                .icon(icon(ActionIcon::DistributeH))
                                .accessibility_label("等距分布（需选中 ≥3 个图层）").tooltip("等距分布（需选中 ≥3 个图层）")
                                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                    let sh = shell_for_dist.clone();
                                    let sv = shell_for_dist.clone();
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
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .min_w_0()
                        .child(fields::number_input("X", &self.inputs.x, false, muted, self.field_errors.get("x").cloned()))
                        .child(fields::number_input("Y", &self.inputs.y, false, muted, self.field_errors.get("y").cloned())),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .min_w_0()
                        .items_center()
                        .child(fields::number_input("°", &self.inputs.rotation, false, muted, self.field_errors.get("rotation").cloned()))
                        .child(
                            ButtonGroup::new("insp-rot-actions")
                                .secondary()
                                .compact()
                                .with_size(Size::XSmall)
                                .child(
                                    Button::new("insp-rot-90")
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::Retry))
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
                                    Button::new("insp-flip-h")
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::FlipH))
                                        .accessibility_label("水平翻转").tooltip("水平翻转")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_inspector_command("object.flipH", "{}", window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("insp-flip-v")
                                        .secondary()
                                        .compact()
                                        .icon(icon(ActionIcon::FlipV))
                                        .accessibility_label("垂直翻转").tooltip("垂直翻转")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.run_inspector_command("object.flipV", "{}", window, cx);
                                        })),
                                ),
                        ),
                );
            panel =
                panel.child(self.inspector_section("position", "位置与旋转", position_section, cx));

            // 3. 布局：尺寸 W/H + 等比锁定按钮 + 宽度/高度尺寸行为双 Select + Frame 自动布局
            let aspect_locked = self.aspect_locked;
            let sizing_enabled = is_frame || insp.parent_has_auto_layout || insp.text.is_some();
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
                            self.field_errors.get("width").cloned(),
                        ))
                        .child(fields::number_input(
                            "H",
                            &self.inputs.h,
                            false,
                            muted,
                            self.field_errors.get("height").cloned(),
                        ))
                        .child(
                            Button::new("insp-aspect-lock")
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .toggled(aspect_locked)
                                .icon(icon(if aspect_locked {
                                    ActionIcon::Lock
                                } else {
                                    ActionIcon::Unlock
                                }))
                                .tooltip(if aspect_locked {
                                    "已锁定等比缩放"
                                } else {
                                    "锁定等比缩放"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.aspect_locked = !this.aspect_locked;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .min_w_0()
                        .child(
                            div().flex_1().min_w_0().child(fields::choice_input(
                                "宽度行为",
                                Select::new(&self.inputs.sizing_h_select)
                                    .placeholder("不同")
                                    .disabled(insp.unsupported_fields.contains(&"sizingH".into()))
                                    .with_size(Size::Small)
                                    .disabled(!sizing_enabled)
                                    .placeholder("宽度：不同"),
                            )),
                        )
                        .child(
                            div().flex_1().min_w_0().child(fields::choice_input(
                                "高度行为",
                                Select::new(&self.inputs.sizing_v_select)
                                    .placeholder("不同")
                                    .disabled(insp.unsupported_fields.contains(&"sizingV".into()))
                                    .with_size(Size::Small)
                                    .disabled(!sizing_enabled)
                                    .placeholder("高度：不同"),
                            )),
                        ),
                );

            if is_frame {
                let enabled = insp.auto_layout.is_some();
                layout_section = layout_section.child(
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
                            Switch::new("insp-autolayout-switch")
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
                    let is_v = al.direction == "vertical";
                    let cur_main = al.main_align.clone();
                    let cur_cross = al.cross_align.clone();
                    layout_section = layout_section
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
                                                    this.run_inspector_command(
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
                                                    this.run_inspector_command(
                                                        "node.set",
                                                        &json!({"id": node_id, "props": {"layout": "vertical"}}).to_string(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(fields::number_input("间距", &self.inputs.al_gap, false, muted, self.field_errors.get("alGap").cloned()))
                        .child(h_flex().justify_between().items_center()
                            .child(div().text_xs().text_color(muted).child("内边距"))
                            .child(Button::new("padding-link").xsmall().ghost().compact().toggled(self.padding_linked)
                                .icon(icon(ActionIcon::CornerIndependent)).accessibility_label("切换统一内边距与独立四边；切换本身不修改数值").tooltip("切换统一内边距与独立四边；切换本身不修改数值")
                                .accessibility_label("统一或独立内边距")
                                .on_click(cx.listener(|this, _, _, cx| { this.padding_linked = !this.padding_linked; cx.notify(); }))))
                        .child(if self.padding_linked {
                            fields::number_input("统一内边距", &self.inputs.al_pad, false, muted, self.field_errors.get("alPad").cloned()).into_any_element()
                        } else {
                            v_flex().gap_2()
                                .child(h_flex().gap_2()
                                    .child(fields::number_input("上", &self.inputs.padding_sides[0], false, muted, self.field_errors.get("paddingTop").cloned()))
                                    .child(fields::number_input("右", &self.inputs.padding_sides[1], false, muted, self.field_errors.get("paddingRight").cloned())))
                                .child(h_flex().gap_2()
                                    .child(fields::number_input("下", &self.inputs.padding_sides[2], false, muted, self.field_errors.get("paddingBottom").cloned()))
                                    .child(fields::number_input("左", &self.inputs.padding_sides[3], false, muted, self.field_errors.get("paddingLeft").cloned())))
                                .into_any_element()
                        })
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
                                                    this.run_inspector_command(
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
                                                    this.run_inspector_command(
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
            }
            panel =
                panel.child(self.inspector_section("layout", "尺寸与自动布局", layout_section, cx));

            // 4. 外观：标题右侧显隐眼睛 + 不透明度 + 矩形/画框圆角与独立四角 Popover
            let vis = insp.visible;
            let mut appearance_row = h_flex().gap_1p5().min_w_0().items_center();
            if insp.supports_corners {
                let corners_shell = shell_entity.clone();
                let r_tl = self.inputs.radius_tl.clone();
                let r_tr = self.inputs.radius_tr.clone();
                let r_br = self.inputs.radius_br.clone();
                let r_bl = self.inputs.radius_bl.clone();
                let has_distinct_corners = insp
                    .corner_radii
                    .iter()
                    .any(|&r| (r - insp.corner_radii[0]).abs() > 1e-4);
                appearance_row = appearance_row
                    .child(fields::number_input(
                        "╭",
                        &self.inputs.radius,
                        false,
                        muted,
                        self.field_errors.get("cornerRadius").cloned(),
                    ))
                    .child(
                        Popover::new("insp-ind-corners-popover")
                            .anchor(Anchor::TopRight)
                            .trigger(
                                Button::new("insp-toggle-ind-corners")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .toggled(has_distinct_corners)
                                    .icon(icon(ActionIcon::CornerIndependent))
                                    .accessibility_label("独立四角圆角")
                                    .tooltip("独立四角圆角"),
                            )
                            .content(move |_, _, cx| {
                                let errors = corners_shell.read(cx).field_errors.clone();
                                v_flex()
                                    .w(px(216.0))
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(fg)
                                            .child("独立四角圆角"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(fields::number_input(
                                                "左上",
                                                &r_tl,
                                                false,
                                                muted,
                                                errors.get("cornerTL").cloned(),
                                            ))
                                            .child(fields::number_input(
                                                "右上",
                                                &r_tr,
                                                false,
                                                muted,
                                                errors.get("cornerTR").cloned(),
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(fields::number_input(
                                                "右下",
                                                &r_br,
                                                false,
                                                muted,
                                                errors.get("cornerBR").cloned(),
                                            ))
                                            .child(fields::number_input(
                                                "左下",
                                                &r_bl,
                                                false,
                                                muted,
                                                errors.get("cornerBL").cloned(),
                                            )),
                                    )
                            }),
                    );
            }
            let appearance_section = v_flex()
                .gap_2()
                .min_w_0()
                .child(
                    h_flex().justify_between().items_center().child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().text_xs().text_color(muted).child("显示"))
                            .child(
                                Switch::new("insp-node-vis")
                                    .checked(vis && !insp.mixed_fields.contains(&"visible".into()))
                                    .on_click(cx.listener(move |this, v: &bool, window, cx| {
                                        let next_vis = *v;
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"visible": next_vis}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
                )
                .child(appearance_row)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .capture_any_mouse_down(cx.listener(
                                    |this, event: &gpui_kit::gpui::MouseDownEvent, _, _| {
                                        if event.button == MouseButton::Left {
                                            this.begin_inspector_draft("opacity");
                                        }
                                    },
                                ))
                                .capture_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, _, _| {
                                        if matches!(
                                            event.keystroke.key.as_str(),
                                            "left" | "right" | "up" | "down" | "home" | "end"
                                        ) {
                                            this.begin_inspector_draft("opacity");
                                        }
                                    },
                                ))
                                .child(
                                    Slider::new(&self.inputs.opacity_slider)
                                        .disabled(insp.mixed_fields.contains(&"opacity".into())),
                                ),
                        )
                        .child(fields::number_input(
                            "◐",
                            &self.inputs.opacity,
                            false,
                            muted,
                            self.field_errors.get("opacity").cloned(),
                        )),
                );

            // 5. 排版（选中文本节点时常驻展开：全宽字体 Select + 字重/字号 + 行高/字距 + 段距/文本尺寸模式 + 水平4键/垂直3键）
            if let Some(text) = &insp.text {
                let cur_resize = text.auto_resize.clone();
                let cur_align_h = text.text_align.clone();
                let cur_align_v = text.text_align_v.clone();
                let resize_grp = ButtonGroup::new("insp-text-resize")
                    .secondary()
                    .compact()
                    .with_size(Size::XSmall)
                    .child(
                        Button::new("insp-tr-aw")
                            .secondary()
                            .compact()
                            .toggled(cur_resize == "widthAndHeight")
                            .label("宽")
                            .accessibility_label("自动宽度（默认不自动换行，仅 Enter 换行）").tooltip("自动宽度（默认不自动换行，仅 Enter 换行）")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAutoResize": "widthAndHeight"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("insp-tr-ah")
                            .secondary()
                            .compact()
                            .toggled(cur_resize == "height")
                            .label("高")
                            .accessibility_label("自动高度（固定宽度自动折行）").tooltip("自动高度（固定宽度自动折行）")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAutoResize": "height"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("insp-tr-fix")
                            .secondary()
                            .compact()
                            .toggled(cur_resize == "none" || cur_resize == "truncate")
                            .label("定")
                            .accessibility_label("固定尺寸").tooltip("固定尺寸")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAutoResize": "none"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    );
                let align_h_grp = ButtonGroup::new("insp-text-align-h")
                    .secondary()
                    .compact()
                    .with_size(Size::XSmall)
                    .child(self.align_btn("左", "left", &cur_align_h, node_id, cx))
                    .child(self.align_btn("中", "center", &cur_align_h, node_id, cx))
                    .child(self.align_btn("右", "right", &cur_align_h, node_id, cx))
                    .child(self.align_btn("满", "justified", &cur_align_h, node_id, cx));
                let align_v_grp = ButtonGroup::new("insp-text-align-v")
                    .secondary()
                    .compact()
                    .with_size(Size::XSmall)
                    .child(
                        Button::new("insp-tav-top")
                            .secondary()
                            .compact()
                            .toggled(cur_align_v == "top")
                            .label("顶")
                            .accessibility_label("顶部对齐").tooltip("顶部对齐")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAlignVertical": "top"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("insp-tav-mid")
                            .secondary()
                            .compact()
                            .toggled(cur_align_v == "middle")
                            .label("中")
                            .accessibility_label("垂直居中").tooltip("垂直居中")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAlignVertical": "middle"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("insp-tav-bot")
                            .secondary()
                            .compact()
                            .toggled(cur_align_v == "bottom")
                            .label("底")
                            .accessibility_label("底部对齐").tooltip("底部对齐")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"textAlignVertical": "bottom"}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    );
                let text_section = v_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        div().w_full().min_w_0().child(fields::choice_input(
                            "字体",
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
                                    "字重",
                                    Select::new(&self.inputs.font_weight_select)
                                        .placeholder("不同")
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
                                true,
                                muted,
                                self.field_errors.get("fontSize").cloned(),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(
                                div().flex_1().min_w_0().child(
                                    v_flex()
                                        .gap_1()
                                        .child(div().text_xs().text_color(muted).child("行高"))
                                        .child(Select::new(&self.inputs.line_height_mode).small())
                                        .when(
                                            self.inputs
                                                .line_height_mode
                                                .read(cx)
                                                .selected_value()
                                                .is_some_and(|mode| mode != "auto"),
                                            |el| {
                                                el.child(
                                                    NumberInput::new(&self.inputs.line_height)
                                                        .small()
                                                        .stepper(false)
                                                        .accessibility_label("行高数值"),
                                                )
                                            },
                                        )
                                        .child(fields::error_text(
                                            self.field_errors.get("lineHeight").cloned(),
                                            cx.theme().danger,
                                        )),
                                ),
                            )
                            .child(fields::number_input(
                                "距%",
                                &self.inputs.letter_spacing,
                                false,
                                muted,
                                self.field_errors.get("letterSpacing").cloned(),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(fields::number_input(
                                "段",
                                &self.inputs.paragraph_spacing,
                                false,
                                muted,
                                self.field_errors.get("paragraphSpacing").cloned(),
                            ))
                            .child(resize_grp),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(align_h_grp)
                            .child(align_v_grp),
                    );
                panel = panel.child(self.inspector_section("text", "排版", text_section, cx));
            }

            panel =
                panel.child(self.inspector_section("appearance", "外观", appearance_section, cx));

            // 6. 填充（常驻展开：单行 ColorPicker + Hex + 显隐/移除；无填充时标题行右侧 `+`）
            if !is_line_or_arrow {
                let has_fill =
                    insp.fill_hex.is_some() || insp.mixed_fields.contains(&"fill".into());
                let fill_vis = insp.fill_visible;
                let mut fill_section = v_flex().gap_1p5().min_w_0().child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .when(!has_fill, |row| {
                            row.child(
                                Button::new("insp-fill-add")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Add))
                                    .label("添加填充")
                                    .accessibility_label("添加填充")
                                    .tooltip("添加填充")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"fill": "#3B82F6"}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        }),
                );
                if has_fill {
                    fill_section = fill_section.child(
                        h_flex()
                            .gap_1()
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
                                    .child(fields::color_input("fill-hex", "填充颜色", &self.inputs.fill, self.field_errors.get("fill").cloned())),
                            )
                            .child(
                                Button::new("insp-fill-vis")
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
                                Button::new("insp-fill-clear")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Close))
                                    .accessibility_label("移除填充").tooltip("移除填充")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.run_inspector_command(
                                            "node.set",
                                            &json!({"id": node_id, "props": {"fill": "none"}})
                                                .to_string(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    );
                }
                panel = panel.child(self.inspector_section("fill", "填充", fill_section, cx));
            }

            // 7. 描边（无描边时极简标题行 + 右侧 `+`；有描边或线段/箭头时展示颜色、显隐/移除、粗细与端点/对齐/虚线）
            let has_stroke =
                insp.stroke_hex.is_some() || insp.mixed_fields.contains(&"stroke".into());
            let show_stroke_controls = has_stroke || is_line_or_arrow;
            let stroke_vis = insp.stroke_visible;
            let stroke_dashed = insp.stroke_dashed;
            let cur_sw = insp.stroke_weight;

            let mut stroke_section =
                v_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(h_flex().justify_between().items_center().when(
                        !show_stroke_controls,
                        |row| {
                            row.child(
                                Button::new("insp-stroke-add")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .compact()
                                    .icon(icon(ActionIcon::Add))
                                    .label("添加描边")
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
                                    })),
                            )
                        },
                    ));
            if show_stroke_controls {
                let mut sw_presets = ButtonGroup::new("insp-stroke-presets")
                    .ghost()
                    .compact()
                    .with_size(Size::XSmall);
                for &preset_w in &[2.0_f64, 4.0, 6.0, 8.0] {
                    let active = (cur_sw - preset_w).abs() < 0.25;
                    sw_presets = sw_presets.child(
                        Button::new(("insp-sw-preset", preset_w as u32))
                            .ghost()
                            .compact()
                            .toggled(active)
                            .label(format!("{preset_w:.0}"))
                            .tooltip(format!("设置描边粗细为 {preset_w:.0}px"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run_inspector_command(
                                    "node.set",
                                    &json!({"id": node_id, "props": {"strokeWeight": preset_w}})
                                        .to_string(),
                                    window,
                                    cx,
                                );
                            })),
                    );
                }
                stroke_section = stroke_section
                    .child(
                        h_flex()
                            .gap_1()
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
                                div().flex_1().min_w_0().child(
                                    fields::color_input("stroke-hex", "描边颜色", &self.inputs.stroke, self.field_errors.get("stroke").cloned()),
                                ),
                            )
                            .child(
                                Button::new("insp-stroke-vis")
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
                                row.child(
                                    Button::new("insp-stroke-clear")
                                        .with_size(Size::XSmall)
                                        .ghost()
                                        .compact()
                                        .icon(icon(ActionIcon::Close))
                                        .accessibility_label("移除描边").tooltip("移除描边")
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
                            .child(fields::number_input("粗", &self.inputs.stroke_weight, true, muted, self.field_errors.get("strokeWeight").cloned()))
                            .child(sw_presets),
                    );
                if !is_arrow {
                    stroke_section = stroke_section.child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .items_center()
                            .child(div().flex_1().min_w_0().child(if is_line {
                                fields::choice_input("线条端点", Select::new(&self.inputs.stroke_cap_select)
                                    .disabled(insp.unsupported_fields.contains(&"endCap".into()))
                                    .small().placeholder("不同")).into_any_element()
                            } else {
                                fields::choice_input("描边位置", Select::new(&self.inputs.stroke_align_select)
                                    .disabled(insp.unsupported_fields.contains(&"strokeAlign".into()))
                                    .small().placeholder("不同")).into_any_element()
                            }))
                            .child(
                                ButtonGroup::new("insp-stroke-style")
                                    .secondary()
                                    .compact()
                                    .with_size(Size::XSmall)
                                    .child(
                                        Button::new("insp-stroke-solid")
                                            .secondary()
                                            .compact()
                                            .toggled(!stroke_dashed)
                                            .label("实线")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.run_inspector_command(
                                                    "node.set",
                                                    &json!({"id": node_id, "props": {"dashes": []}})
                                                        .to_string(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("insp-stroke-dash")
                                            .secondary()
                                            .compact()
                                            .toggled(stroke_dashed)
                                            .label("虚线")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let dash = (cur_sw * 2.5).clamp(4.0, 24.0);
                                                this.run_inspector_command(
                                                    "node.set",
                                                    &json!({"id": node_id, "props": {"dashes": [dash, dash * 0.75]}})
                                                        .to_string(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    );
                }
            }
            panel = panel.child(self.inspector_section("stroke", "描边与端点", stroke_section, cx));

            // 8. 效果（克制主流风格：标题行右侧轻量 `+` 下拉菜单；已有效果单行紧凑列表 + Popover 调参）
            let shell_for_eff_menu = shell_entity.clone();
            let mut effects_section = v_flex().gap_1p5().min_w_0().child(
                h_flex().justify_between().items_center().child(
                    Button::new("insp-effect-add")
                        .with_size(Size::XSmall)
                        .ghost()
                        .compact()
                        .icon(icon(ActionIcon::Add))
                        .accessibility_label("添加效果")
                        .accessibility_label("添加投影或模糊效果")
                        .tooltip("添加投影或模糊效果")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            let s_shadow = shell_for_eff_menu.clone();
                            let s_lblur = shell_for_eff_menu.clone();
                            let s_bblur = shell_for_eff_menu.clone();
                            menu.item(PopupMenuItem::new("添加投影").on_click(
                                move |_, window, cx| {
                                    s_shadow.update(cx, |this, cx| {
                                        this.add_effect_kind("dropShadow", window, cx);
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
                        }),
                ),
            );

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
                            Button::new(("insp-eff-vis", eff_idx))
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
                                        Button::new(("insp-eff-tune", eff_idx))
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
                                                            "X", &eff_ox, false, muted,
                                                        ))
                                                        .child(prefix_number_input(
                                                            "Y", &eff_oy, false, muted,
                                                        )),
                                                )
                                                .child(prefix_number_input(
                                                    "模糊", &eff_rad, true, muted,
                                                ))
                                                .child(
                                                    h_flex()
                                                        .gap_1p5()
                                                        .min_w_0()
                                                        .items_center()
                                                        .child(
                                                            ColorPicker::new(&eff_picker)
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
                                                "半径", &eff_rad, true, muted,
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
                            Button::new(("insp-eff-del", eff_idx))
                                .with_size(Size::XSmall)
                                .ghost()
                                .compact()
                                .icon(icon(ActionIcon::Close))
                                .accessibility_label("移除效果")
                                .tooltip("移除效果")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_effect_at(node_id, eff_idx, window, cx);
                                })),
                        ),
                );
            }
            if sel_count == 1 {
                panel = panel.child(self.inspector_section("effects", "效果", effects_section, cx));
            } else {
                panel = panel.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("多选时编辑共同属性；效果请单独选择对象后编辑。"),
                );
            }
        } else {
            panel = panel
                .child(
                    GroupBox::new().outline().title("画布背景").child(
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
                            .child(div().flex_1().min_w_0().child(fields::color_input(
                                "page_bg-hex",
                                "画布背景颜色",
                                &self.inputs.page_bg,
                                self.field_errors.get("pageBg").cloned(),
                            ))),
                    ),
                )
                .child(Empty::new().child(EmptyHeader::new().description(
                    EmptyDescription::new().child(
                        "点击画布上的对象，或从图层树选择图层以编辑属性。当前可修改页面背景。",
                    ),
                )));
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
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(
                        Button::new("insp-export-open")
                            .small()
                            .w_full()
                            .icon(icon(ActionIcon::Export))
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
        key: &'static str,
        title: &'static str,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let open = self
            .active_tab()
            .is_none_or(|tab| !tab.inspector_collapsed.contains(key));
        Collapsible::new()
            .open(open)
            .child(
                Button::new(SharedString::from(format!("inspector-section-{key}")))
                    .small()
                    .ghost()
                    .w_full()
                    // Button 的内部内容默认居中；让自定义标题行占满宽度以固定左对齐。
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .child(icon(if open {
                                ActionIcon::ChevronDown
                            } else {
                                ActionIcon::ChevronRight
                            }))
                            .child(title),
                    )
                    .accessibility_label(format!("{}{}", if open { "收起" } else { "展开" }, title))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(tab) = this.tabs.get_mut(this.active_tab) {
                            if !tab.inspector_collapsed.remove(key) {
                                tab.inspector_collapsed.insert(key);
                            }
                        }
                        cx.notify();
                    })),
            )
            .content(div().pt_2().pb_3().min_w_0().child(content))
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
    }
}
