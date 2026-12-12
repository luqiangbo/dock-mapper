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
