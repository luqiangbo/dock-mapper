use core_session::{
    CanvasPointerEvent, CoreSession, ExportConfig, ExportKind, ExportScope, RectF, SessionPort,
    ViewportState,
};
use serde_json::json;

#[test]
fn capture_translation_can_clear_selection_without_changing_document_or_undo() {
    let s = CoreSession::new();
    // 翻译入口无标注时也必须能进入；错误命令在空选区同样会失败。
    s.clear_selection().unwrap();
    s.run_command(
        "shape.rectangle",
        r#"{"x":10,"y":20,"width":60,"height":30}"#,
    )
    .unwrap();
    assert!(s.has_selection());
    let (_, before, _) = s.current_render_input().unwrap();
    s.clear_selection().unwrap();
    assert!(!s.has_selection());
    assert_eq!(*s.current_render_input().unwrap().1, *before);
    // 清空选择不得写入撤销栈；撤销仍然撤销上一次创建标注。
    s.run_command("edit.undo", "{}").unwrap();
    assert_ne!(*s.current_render_input().unwrap().1, *before);
    s.clear_selection().unwrap();
}

#[test]
fn capture_beautify_translate_undo_and_rollback() {
    let s = CoreSession::new();
    let image = image::RgbaImage::from_pixel(120, 80, image::Rgba([240, 240, 240, 255]));
    let frame = s.inject_screenshot(&image, 1.5, [100.0, 200.0]).unwrap();
    let (_, before, _) = s.current_render_input().unwrap();
    assert_eq!(before.node(frame).unwrap().width, 80.0);
    s.run_command(
        "capture.beautify",
        &json!({"frame":frame,"preset":"soft"}).to_string(),
    )
    .unwrap();
    let (_, pretty, page) = s.current_render_input().unwrap();
    assert_eq!(pretty.node(frame).unwrap().corners.radii, [24.0; 4]);
    assert!(!pretty.node(frame).unwrap().effects.is_empty());
    let blocks = json!({"frame":frame,"scale_factor":1.5,"blocks":[
        {"rect_px":[15,15,60,24],"original":"hello","translated":"你好"},
        {"rect_px":[15,45,60,24],"original":"test","translated":"测试"}
    ]});
    s.run_command("capture.translate", &blocks.to_string())
        .unwrap();
    let (_, translated, _) = s.current_render_input().unwrap();
    let group = *translated.node(page).unwrap().children.last().unwrap();
    assert!(matches!(
        translated.node(group).unwrap().kind,
        figcraft_doc::NodeKind::Group
    ));
    assert_eq!(translated.node(group).unwrap().children.len(), 4);
    let mask = translated.node(group).unwrap().children[0];
    let b = translated.world_bounds(mask).unwrap();
    assert_eq!(
        [b.x0, b.y0, b.width(), b.height()],
        [110.0, 210.0, 40.0, 16.0]
    );
    s.run_command("edit.undo", "{}").unwrap();
    assert_eq!(*s.current_render_input().unwrap().1, *pretty);
    s.run_command("edit.redo", "{}").unwrap();
    let (_, before_bad, _) = s.current_render_input().unwrap();
    let invalid = json!({"commands":[{"command":"shape.rectangle","params":{"x":0,"y":0,"width":30,"height":30}},{"command":"missing.command","params":{}}]});
    assert!(
        s.run_command("command.batch", &invalid.to_string())
            .is_err()
    );
    assert_eq!(*s.current_render_input().unwrap().1, *before_bad);
    let mut bad = blocks;
    bad["blocks"][1]["rect_px"][2] = json!(-1);
    assert!(
        s.run_command("capture.translate", &bad.to_string())
            .is_err()
    );
    assert_eq!(*s.current_render_input().unwrap().1, *before_bad);
}

#[test]
fn overlay_and_invalid_json_do_not_change_document() {
    let s = CoreSession::new();
    let (_, before, _) = s.current_render_input().unwrap();
    s.set_overlay(core_session::OverlaySnapshot {
        capture_crop: Some(core_session::RectF {
            x: 1.0,
            y: 2.0,
            w: 3.0,
            h: 4.0,
        }),
        ..Default::default()
    })
    .unwrap();
    assert!(s.run_command("shape.rectangle", "invalid").is_err());
    assert_eq!(*s.current_render_input().unwrap().1, *before);
    let vp = ViewportState {
        origin_world: [0.0, 0.0],
        zoom: 1.0,
        viewport_px: [800, 600],
        scale_factor: 1.25,
    };
    assert!(
        !s.handle_pointer(
            CanvasPointerEvent::Down {
                world_pos: [0.0, 0.0],
                screen_pos: [0.0, 0.0],
                button: 1,
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp
        )
        .unwrap()
    );
    let before = s.current_render_input().unwrap().0;
    let dirty = s
        .handle_pointer(
            CanvasPointerEvent::Hover {
                world_pos: [5.0, 5.0],
                screen_pos: [5.0, 5.0],
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    assert_eq!(dirty, before != s.current_render_input().unwrap().0);
}

#[test]
fn srgb_export_and_clipboard_error_propagation() {
    let s = CoreSession::new();
    let frame = s
        .inject_screenshot(
            &image::RgbaImage::from_pixel(20, 10, image::Rgba([180, 100, 50, 255])),
            1.0,
            [0.0, 0.0],
        )
        .unwrap();
    let img = s.export_rgba(frame, 1.0).unwrap();
    assert_eq!(img.dimensions(), (20, 10));
    assert_eq!(img.get_pixel(10, 5).0, [180, 100, 50, 255]);
    assert_eq!(
        s.copy_to_clipboard(frame, 1.0, |w, h, p| {
            assert_eq!((w, h, p.len()), (20, 10, 800));
            Err("clipboard busy".into())
        })
        .unwrap_err(),
        "clipboard busy"
    );
    assert!(s.export_rgba(frame, 0.0).is_err());
}

#[test]
fn p3_export_converts_to_srgb() {
    let s = CoreSession::new();
    s.run_command(
        "file.colorProfile",
        r#"{"profile":"displayP3","convert":false}"#,
    )
    .unwrap();
    s.run_command(
        "shape.rectangle",
        r##"{"x":0,"y":0,"width":10,"height":10,"props":{"fill":"#804080"}}"##,
    )
    .unwrap();
    let (_, doc, page) = s.current_render_input().unwrap();
    let id = doc.node(page).unwrap().children[0];
    let converted = s.export_rgba(id, 1.0).unwrap();
    let expected = figcraft_doc::color::ColorProfile::DisplayP3
        .conversion_to(figcraft_doc::color::ColorProfile::Srgb)
        .apply(figcraft_doc::color::Color::from_rgba8(128, 64, 128, 255))
        .to_rgba8();
    for (a, b) in converted.get_pixel(5, 5).0.into_iter().zip(expected) {
        assert!(a.abs_diff(b) <= 1);
    }
    assert_ne!(converted.get_pixel(5, 5).0, [128, 64, 128, 255]);
}

#[test]
fn overview_inspector_figcraft_svg_and_exports_work() {
    let dir = std::env::temp_dir().join(format!(
        "dockmapper-core-session-m4a-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let s = CoreSession::new_named("M4aTest").unwrap();
    s.run_command(
        "shape.rectangle",
        r##"{"name":"Card","x":20,"y":30,"width":160,"height":90,"props":{"fill":"#3B82F6","stroke":"#1E3A8A","strokeWeight":2,"cornerRadius":12}}"##,
    )
    .unwrap();
    s.run_command(
        "capture.addBlur",
        r#"{"x":40,"y":50,"width":60,"height":30,"radius":14}"#,
    )
    .unwrap();

    let overview = s.document_overview().unwrap();
    assert_eq!(overview.title, "M4aTest");
    assert_eq!(overview.pages.len(), 1);
    assert_eq!(overview.layers.len(), 2);
    let insp = overview.inspector.expect("last created node is selected");
    assert_eq!(insp.name, "BlurMask");
    assert!(insp.has_background_blur);
    assert!((insp.background_blur_radius - 14.0).abs() < 1e-3);

    // Select the first rectangle and check its inspector snapshot
    let card_id = overview
        .layers
        .iter()
        .find(|l| l.name == "Card")
        .unwrap()
        .id;
    s.run_command("select.set", &json!({"ids": [card_id]}).to_string())
        .unwrap();
    let card_insp = s.document_overview().unwrap().inspector.unwrap();
    assert_eq!(card_insp.fill_hex.as_deref(), Some("#3B82F6"));
    assert_eq!(card_insp.stroke_hex.as_deref(), Some("#1E3A8A"));
    assert!((card_insp.corner_radius - 12.0).abs() < 1e-3);

    // Save and reopen .figcraft
    let fig_path = dir.join("design.figcraft");
    let saved = s.save_figcraft(Some(&fig_path)).unwrap();
    assert!(saved.is_file());
    let reopened = CoreSession::open_file(&saved).unwrap();
    assert_eq!(reopened.document_overview().unwrap().layers.len(), 2);

    // Import an editable .svg
    let svg_path = dir.join("badge.svg");
    std::fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect x="4" y="4" width="56" height="56" rx="8" fill="#10B981"/></svg>"##,
    )
    .unwrap();
    reopened.import_svg(&svg_path).unwrap();
    assert!(reopened.document_overview().unwrap().layers.len() >= 3);

    // Export PNG, WebP, SVG, PDF
    for kind in [
        core_session::ExportKind::Png,
        core_session::ExportKind::Webp,
        core_session::ExportKind::Svg,
        core_session::ExportKind::Pdf,
    ] {
        let out = dir.join(format!("out.{}", kind.extension()));
        reopened.export_file(kind, &out, 1.0).unwrap();
        assert!(std::fs::metadata(&out).unwrap().len() > 0);
    }

    // Beautify + crop RGBA keeps page background (#E8EDF5)
    let cap = CoreSession::new();
    let frame = cap
        .inject_screenshot(
            &image::RgbaImage::from_pixel(40, 40, image::Rgba([10, 20, 30, 255])),
            1.0,
            [20.0, 20.0],
        )
        .unwrap();
    cap.run_command(
        "capture.beautify",
        &json!({"frame": frame, "preset": "soft"}).to_string(),
    )
    .unwrap();
    let cropped = cap
        .export_crop_rgba(
            core_session::RectF {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 80.0,
            },
            1.0,
        )
        .unwrap();
    // Top-left corner (2, 2) is outside the screenshot frame -> must show #E8EDF5 page background, NOT transparent!
    let px = cropped.get_pixel(2, 2).0;
    assert_eq!(px[3], 255);
    assert!(px[0] > 220 && px[1] > 230 && px[2] > 235);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn batch8_capture_rect_corner_radius_line_arrow_geometry_and_layered_export() {
    use core_session::CaptureBgraSource;
    use core_session::capture_doc::{compute_arrow_polygon, snap_endpoint_angle};
    use std::sync::Arc;

    // 1. Shift angle snap (0° / 45° / 90°)
    let unsnapped = snap_endpoint_angle([10.0, 10.0], [110.0, 22.0], false);
    assert_eq!(unsnapped, [110.0, 22.0]);
    let snapped_h = snap_endpoint_angle([10.0, 10.0], [110.0, 22.0], true);
    assert!((snapped_h[1] - 10.0).abs() < 1e-3);
    assert!(snapped_h[0] > 100.0);
    let snapped_45 = snap_endpoint_angle([0.0, 0.0], [100.0, 92.0], true);
    assert!((snapped_45[0] - snapped_45[1]).abs() < 1e-3);
    let snapped_v = snap_endpoint_angle([50.0, 50.0], [58.0, 150.0], true);
    assert!((snapped_v[0] - 50.0).abs() < 1e-3);

    // 2. Streamlined 7-vertex swallowtail arrow polygon
    let poly = compute_arrow_polygon([0.0, 0.0], [100.0, 0.0], 4.0).expect("valid arrow polygon");
    assert_eq!(poly.len(), 7);
    // Tip must be at endpoint [100.0, 0.0]
    assert!((poly[3][0] - 100.0).abs() < 1e-3);
    assert!(poly[3][1].abs() < 1e-3);
    // Concave notch sits strictly behind tip and ahead of shaft start
    assert!(poly[2][0] < poly[3][0] && poly[2][0] > 0.0);

    // 3. Zero-copy BGRA layered capture session + rect corner_radius + line + arrow
    struct VecBgra {
        w: u32,
        h: u32,
        data: Vec<u8>,
    }
    impl CaptureBgraSource for VecBgra {
        fn width(&self) -> u32 {
            self.w
        }
        fn height(&self) -> u32 {
            self.h
        }
        fn scale_factor(&self) -> f32 {
            1.0
        }
        fn bgra_bytes(&self) -> Option<&[u8]> {
            Some(&self.data)
        }
    }
    let mut bgra = vec![0u8; 64 * 64 * 4];
    for px in bgra.chunks_exact_mut(4) {
        px.copy_from_slice(&[240, 200, 180, 255]); // B, G, R, A
    }
    let src: Arc<dyn CaptureBgraSource> = Arc::new(VecBgra {
        w: 64,
        h: 64,
        data: bgra,
    });
    let session = CoreSession::new();
    session.set_capture_source(src).unwrap();
    let region = RectF { x: 5., y: 7., w: 12., h: 8. };
    let copied = session.try_copy_plain_capture(region, |w, h, stride, data| {
        assert_eq!((w, h, stride), (12, 8, 256));
        assert_eq!(data.len(), 7 * stride + 12 * 4);
        assert_eq!(&data[..4], &[240, 200, 180, 255]);
        Ok(())
    }).unwrap();
    assert_eq!(copied, Some((12, 8)));

    // Add rounded rect, line, and arrow
    session
        .run_command(
            "capture.addRect",
            &json!({
                "x": 4.0, "y": 4.0, "width": 24.0, "height": 18.0,
                "color": "#EF4444", "strokeWidth": 3.0, "filled": false, "cornerRadius": 8.0
            })
            .to_string(),
        )
        .unwrap();
    let ov_after_rect = session.document_overview().unwrap();
    assert!(session.try_copy_plain_capture(region, |_, _, _, _| panic!("标注不能被跳过")).unwrap().is_none());
    assert_eq!(ov_after_rect.layers.len(), 1);
    let rect_id = ov_after_rect.layers[0].id;
    session
        .run_command("select.set", &json!({"ids": [rect_id]}).to_string())
        .unwrap();
    let insp = session
        .document_overview()
        .unwrap()
        .inspector
        .expect("rect inspector should be available");
    assert!((insp.corner_radius - 8.0).abs() < 1e-3);

    session
        .run_command(
            "capture.addLine",
            &json!({
                "start": [4.0, 32.0], "end": [56.0, 32.0],
                "color": "#EF4444", "strokeWidth": 3.0
            })
            .to_string(),
        )
        .unwrap();
    session
        .run_command(
            "capture.addArrow",
            &json!({
                "start": [6.0, 48.0], "end": [56.0, 48.0],
                "color": "#EF4444", "strokeWidth": 3.0
            })
            .to_string(),
        )
        .unwrap();

    let exported = session
        .export_crop_rgba(
            RectF {
                x: 0.0,
                y: 0.0,
                w: 64.0,
                h: 64.0,
            },
            1.0,
        )
        .unwrap();
    assert_eq!(exported.dimensions(), (64, 64));
    // Unannotated corner (62, 2) retains BGRA->RGBA base pixel (R=180, G=200, B=240)
    assert_eq!(exported.get_pixel(62, 2).0, [180, 200, 240, 255]);
    // Annotated horizontal line at y=32, x=30 shows red #EF4444
    let line_px = exported.get_pixel(30, 32).0;
    assert!(line_px[0] > 210 && line_px[1] < 100 && line_px[2] < 100);

    // OCR 必须绕过标注渲染，读取同一位置的冻结底图。
    let crop = RectF {
        x: 0.0,
        y: 0.0,
        w: 64.0,
        h: 64.0,
    };
    let original = session.capture_original_rgba(crop).unwrap();
    assert_eq!(original.get_pixel(30, 32).0, [180, 200, 240, 255]);
    let layer_count = session.document_overview().unwrap().layers.len();
    let translated = session
        .export_crop_rgba_with_translations(
            crop,
            1.0,
            &[core_session::protocol::TranslationOverlayBlock {
                masks_world: vec![],
                bounds_world: RectF {
                    x: 8.0,
                    y: 8.0,
                    w: 40.0,
                    h: 20.0,
                },
                original: "Source".into(),
                translated: "译文".into(),
                font_size_px: 10.0,
                is_heading: false,
                bg_rgba: [20, 30, 40, 255],
                bg_gradient_end_rgba: None,
                bg_gradient_angle_deg: 180.0,
                text_rgba: [255, 255, 255, 255],
            }],
        )
        .unwrap();
    assert_eq!(
        translated.get_pixel(9, 9).0,
        [20, 30, 40, 255],
        "导出应包含真实遮罩，而非吞掉无效创建命令"
    );
    assert_eq!(translated.get_pixel(62, 2).0, [180, 200, 240, 255]);
    assert!(
        (10..26).any(|y| (11..46).any(|x| {
            let pixel = translated.get_pixel(x, y).0;
            pixel[0] > 100 && pixel[1] > 100 && pixel[2] > 100
        })),
        "导出必须包含实际译文字形"
    );
    assert_eq!(
        session.document_overview().unwrap().layers.len(),
        layer_count,
        "只读译图不能改变截图文档"
    );
}

#[test]
fn batch8_studio_export_config_scaling_linkage_and_formats() {
    let mut cfg = ExportConfig::default();
    assert!(cfg.supports_scale());
    assert!(!cfg.supports_quality());
    assert!(cfg.supports_transparent_bg());
    assert_eq!(cfg.output_pixel_size(960.0, 540.0), (1920, 1080));

    cfg.scale = 3.0;
    assert_eq!(cfg.output_pixel_size(960.0, 540.0), (2880, 1620));

    cfg.format = ExportKind::Webp;
    assert!(cfg.supports_scale());
    assert!(cfg.supports_quality());
    assert!(cfg.supports_transparent_bg());

    cfg.format = ExportKind::Svg;
    assert!(!cfg.supports_scale());
    assert!(!cfg.supports_quality());
    assert!(!cfg.supports_transparent_bg());
    assert_eq!(cfg.output_pixel_size(960.0, 540.0), (960, 540));

    cfg.format = ExportKind::Pdf;
    assert!(!cfg.supports_scale());
    assert!(!cfg.supports_quality());

    let session = CoreSession::new_named("ExportTest").unwrap();
    session
        .run_command(
            "node.create",
            &json!({"type": "rectangle", "x": 10.0, "y": 10.0, "width": 80.0, "height": 60.0, "props": {"fill": "#3B82F6"}})
                .to_string(),
        )
        .unwrap();

    let dir =
        std::env::temp_dir().join(format!("dock_mapper_batch8_export_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    for (fmt, ext, scope) in [
        (ExportKind::Png, "png", ExportScope::Page),
        (ExportKind::Png, "sel.png", ExportScope::Selection),
        (ExportKind::Webp, "webp", ExportScope::Page),
        (ExportKind::Svg, "svg", ExportScope::Page),
        (ExportKind::Pdf, "pdf", ExportScope::Page),
    ] {
        let out = dir.join(format!("out.{ext}"));
        let c = ExportConfig {
            format: fmt,
            scale: 2.0,
            webp_quality: 85,
            transparent_background: fmt == ExportKind::Png,
            scope,
        };
        session.export_with_config(&c, &out).unwrap();
        let meta = std::fs::metadata(&out).unwrap();
        assert!(meta.len() > 16, "exported {ext} should be non-empty");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn batch8_studio_engine_group_zorder_align_autolayout_corners_effects_booleans_and_pages() {
    let session = CoreSession::new_named("StudioBatch8").unwrap();

    // 1. Frame + Auto Layout + 4-corner radii
    session
        .run_command(
            "frame.create",
            &json!({"x": 0.0, "y": 0.0, "width": 300.0, "height": 200.0, "name": "Card"})
                .to_string(),
        )
        .unwrap();
    let frame_id = session.document_overview().unwrap().selection[0];
    session
        .run_command(
            "layout.add",
            &json!({"ids": [frame_id], "direction": "vertical"}).to_string(),
        )
        .unwrap();
    session
        .run_command(
            "node.set",
            &json!({
                "id": frame_id,
                "props": {
                    "layout": "horizontal",
                    "gap": 12.0,
                    "padding": 16.0,
                    "mainAlign": "spaceBetween",
                    "crossAlign": "center",
                    "cornerRadius": [4.0, 8.0, 12.0, 16.0]
                }
            })
            .to_string(),
        )
        .unwrap();
    let insp = session.document_overview().unwrap().inspector.unwrap();
    assert!(insp.is_frame);
    assert_eq!(insp.corner_radii, [4.0, 8.0, 12.0, 16.0]);
    let al = insp.auto_layout.expect("auto layout must be present");
    assert_eq!(al.direction, "horizontal");
    assert!((al.gap - 12.0).abs() < 1e-3);
    assert!((al.padding[0] - 16.0).abs() < 1e-3);
    assert_eq!(al.main_align, "spaceBetween");
    assert_eq!(al.cross_align, "center");

    session
        .run_command("layout.remove", &json!({"ids": [frame_id]}).to_string())
        .unwrap();
    assert!(
        session
            .document_overview()
            .unwrap()
            .inspector
            .unwrap()
            .auto_layout
            .is_none()
    );

    // 2. Effects stack: add, set, remove
    session
        .run_command(
            "effect.add",
            &json!({"ids": [frame_id], "type": "dropShadow"}).to_string(),
        )
        .unwrap();
    session
        .run_command(
            "effect.add",
            &json!({"ids": [frame_id], "type": "layerBlur"}).to_string(),
        )
        .unwrap();
    session
        .run_command(
            "effect.set",
            &json!({
                "ids": [frame_id],
                "index": 0,
                "effect": {
                    "type": "dropShadow",
                    "visible": true,
                    "color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 0.3},
                    "offset": [2.0, 6.0],
                    "radius": 14.0,
                    "spread": 0.0
                }
            })
            .to_string(),
        )
        .unwrap();
    let effs = session
        .document_overview()
        .unwrap()
        .inspector
        .unwrap()
        .effects;
    assert_eq!(effs.len(), 2);
    assert_eq!(effs[0].kind, "dropShadow");
    assert!((effs[0].offset_x - 2.0).abs() < 1e-3);
    assert!((effs[0].offset_y - 6.0).abs() < 1e-3);
    assert!((effs[0].radius - 14.0).abs() < 1e-3);
    session
        .run_command(
            "effect.remove",
            &json!({"ids": [frame_id], "index": 1}).to_string(),
        )
        .unwrap();
    assert_eq!(
        session
            .document_overview()
            .unwrap()
            .inspector
            .unwrap()
            .effects
            .len(),
        1
    );

    // 3. Create 3 rectangles: align, distribute, duplicate (Ctrl+D), arrow nudge, z-order, group/ungroup
    session
        .run_command(
            "node.create",
            &json!({"type": "rectangle", "x": 10.0, "y": 40.0, "width": 50.0, "height": 50.0})
                .to_string(),
        )
        .unwrap();
    let r1 = session.document_overview().unwrap().selection[0];
    session
        .run_command(
            "node.create",
            &json!({"type": "rectangle", "x": 90.0, "y": 70.0, "width": 50.0, "height": 50.0})
                .to_string(),
        )
        .unwrap();
    let r2 = session.document_overview().unwrap().selection[0];
    session
        .run_command(
            "node.create",
            &json!({"type": "rectangle", "x": 210.0, "y": 90.0, "width": 50.0, "height": 50.0})
                .to_string(),
        )
        .unwrap();
    let r3 = session.document_overview().unwrap().selection[0];

    // Arrow key nudge (1px & Shift 10px)
    let x_before = session.document_overview().unwrap().inspector.unwrap().x;
    session
        .run_command("transform.move", &json!({"dx": 1.0, "dy": 0.0}).to_string())
        .unwrap();
    session
        .run_command(
            "transform.move",
            &json!({"dx": 10.0, "dy": -10.0}).to_string(),
        )
        .unwrap();
    let insp_moved = session.document_overview().unwrap().inspector.unwrap();
    assert!((insp_moved.x - (x_before + 11.0)).abs() < 1e-3);

    // Ctrl+D duplicate
    let count_before_dup = session.document_overview().unwrap().layers.len();
    session.run_command("edit.duplicate", "{}").unwrap();
    assert_eq!(
        session.document_overview().unwrap().layers.len(),
        count_before_dup + 1
    );
    session.run_command("edit.delete", "{}").unwrap();

    // Align top & distribute horizontal
    session
        .run_command("select.set", &json!({"ids": [r1, r2, r3]}).to_string())
        .unwrap();
    assert!(session.document_overview().unwrap().can_boolean_ops);
    session.run_command("align.top", "{}").unwrap();
    session.run_command("distribute.horizontal", "{}").unwrap();

    // Z-order move
    session
        .run_command("arrange.back", &json!({"ids": [r3]}).to_string())
        .unwrap();
    session
        .run_command("arrange.front", &json!({"ids": [r3]}).to_string())
        .unwrap();

    // Group & Ungroup
    session
        .run_command("select.set", &json!({"ids": [r1, r2]}).to_string())
        .unwrap();
    session.run_command("object.group", "{}").unwrap();
    let ov_grp = session.document_overview().unwrap();
    assert!(ov_grp.can_ungroup);
    assert_eq!(ov_grp.selection.len(), 1);
    session.run_command("object.ungroup", "{}").unwrap();
    assert_eq!(session.document_overview().unwrap().selection.len(), 2);

    // Boolean union
    session
        .run_command("select.set", &json!({"ids": [r1, r2]}).to_string())
        .unwrap();
    session.run_command("bool.union", "{}").unwrap();
    let ov_bool = session.document_overview().unwrap();
    assert_eq!(ov_bool.selection.len(), 1);

    // Multi-page: add, rename, select, delete
    assert_eq!(ov_bool.pages.len(), 1);
    session
        .run_command("page.add", &json!({"name": "第二页"}).to_string())
        .unwrap();
    let ov_p2 = session.document_overview().unwrap();
    assert_eq!(ov_p2.pages.len(), 2);
    let p2_id = ov_p2.pages[1].id;
    session
        .run_command(
            "page.rename",
            &json!({"id": p2_id, "name": "组件草稿"}).to_string(),
        )
        .unwrap();
    assert_eq!(
        session.document_overview().unwrap().pages[1].name,
        "组件草稿"
    );
    session
        .run_command("page.delete", &json!({"id": p2_id}).to_string())
        .unwrap();
    assert_eq!(session.document_overview().unwrap().pages.len(), 1);
}

#[test]
fn batch9_studio_line_and_arrow_default_red_and_adjustable_stroke_weight() {
    let vp = ViewportState {
        origin_world: [0.0, 0.0],
        zoom: 1.0,
        viewport_px: [800, 600],
        scale_factor: 1.0,
    };
    let session = CoreSession::new();

    // 1. 工作台「直线」工具拖拽：默认 #EF4444、4.0px，且修改描边粗细同步生效
    session.run_command("tool.line", "{}").unwrap();
    session
        .handle_pointer(
            CanvasPointerEvent::Down {
                world_pos: [20.0, 40.0],
                screen_pos: [20.0, 40.0],
                button: 0,
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    session
        .handle_pointer(
            CanvasPointerEvent::Move {
                world_pos: [180.0, 40.0],
                screen_pos: [180.0, 40.0],
                shift: true,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    session
        .handle_pointer(
            CanvasPointerEvent::Up {
                world_pos: [180.0, 40.0],
                screen_pos: [180.0, 40.0],
                button: 0,
                shift: true,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();

    let line_insp = session
        .document_overview()
        .unwrap()
        .inspector
        .expect("drawn line should be selected");
    assert_eq!(line_insp.stroke_hex.as_deref(), Some("#EF4444"));
    assert!((line_insp.stroke_weight - 2.0).abs() < 1e-3);

    session
        .run_command(
            "node.set",
            &json!({"id": line_insp.node_id, "props": {"strokeWeight": 8.0}}).to_string(),
        )
        .unwrap();
    let updated_line = session.document_overview().unwrap().inspector.unwrap();
    assert!((updated_line.stroke_weight - 8.0).abs() < 1e-3);

    // 2. 工作台「箭头」工具拖拽：复用流线型燕尾箭头、默认 #EF4444 与 2.0px，修改粗细与颜色同步重生成几何体
    session.run_command("tool.arrow", "{}").unwrap();
    session
        .handle_pointer(
            CanvasPointerEvent::Down {
                world_pos: [20.0, 120.0],
                screen_pos: [20.0, 120.0],
                button: 0,
                shift: false,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    session
        .handle_pointer(
            CanvasPointerEvent::Move {
                world_pos: [220.0, 124.0],
                screen_pos: [220.0, 124.0],
                shift: true,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    // 拖拽中应存在流线型箭头 GPU 预览
    assert!(matches!(
        session.overlay_snapshot().unwrap().draft_preview,
        Some(core_session::DraftPreview::Arrow {
            color_rgba: 0xEF44_44FF,
            ..
        })
    ));
    session
        .handle_pointer(
            CanvasPointerEvent::Up {
                world_pos: [220.0, 124.0],
                screen_pos: [220.0, 124.0],
                button: 0,
                shift: true,
                alt: false,
                ctrl: false,
            },
            vp,
        )
        .unwrap();
    assert!(session.overlay_snapshot().unwrap().draft_preview.is_none());

    let arrow_insp = session
        .document_overview()
        .unwrap()
        .inspector
        .expect("drawn arrow should be selected");
    assert_eq!(arrow_insp.kind, "Arrow");
    assert_eq!(arrow_insp.stroke_hex.as_deref(), Some("#EF4444"));
    assert!((arrow_insp.stroke_weight - 2.0).abs() < 1e-3);
    let height_at_2 = arrow_insp.height;

    // 调大箭头粗细 2px -> 8px，并改色为 #3B82F6，验证几何高度（箭头头部）同步放大且渲染像素更新
    session
        .run_command(
            "node.set",
            &json!({"id": arrow_insp.node_id, "props": {"strokeWeight": 8.0, "stroke": "#3B82F6"}})
                .to_string(),
        )
        .unwrap();
    let arrow_thick = session.document_overview().unwrap().inspector.unwrap();
    assert!((arrow_thick.stroke_weight - 8.0).abs() < 1e-3);
    assert_eq!(arrow_thick.stroke_hex.as_deref(), Some("#3B82F6"));
    assert!(
        arrow_thick.height > height_at_2 * 1.4,
        "arrow head height must scale up when strokeWeight increases (before={height_at_2}, after={})",
        arrow_thick.height
    );

    let rendered = session
        .export_rgba(figcraft_doc::NodeId(arrow_insp.node_id), 1.0)
        .unwrap();
    let has_blue_pixel = rendered
        .pixels()
        .any(|p| p[3] > 200 && p[2] > 200 && p[0] < 100);
    assert!(
        has_blue_pixel,
        "rendered arrow must reflect updated #3B82F6 fill"
    );

    // 3. 命令创建 shape.line / shape.arrow 同样默认红色 #EF4444 与 2.0px
    session
        .run_command(
            "shape.line",
            &json!({"x": 10.0, "y": 200.0, "width": 120.0}).to_string(),
        )
        .unwrap();
    let cmd_line = session.document_overview().unwrap().inspector.unwrap();
    assert_eq!(cmd_line.stroke_hex.as_deref(), Some("#EF4444"));
    assert!((cmd_line.stroke_weight - 2.0).abs() < 1e-3);

    session
        .run_command(
            "shape.arrow",
            &json!({"x": 10.0, "y": 260.0, "width": 120.0}).to_string(),
        )
        .unwrap();
    let cmd_arrow = session.document_overview().unwrap().inspector.unwrap();
    assert_eq!(cmd_arrow.kind, "Arrow");
    assert_eq!(cmd_arrow.stroke_hex.as_deref(), Some("#EF4444"));
    assert!((cmd_arrow.stroke_weight - 2.0).abs() < 1e-3);
}
