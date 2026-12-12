use core_session::{CanvasPointerEvent, CoreSession, SessionPort, ViewportState};
use serde_json::json;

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
                shift: false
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
