use canvas_bridge::{protocol::*, view::FigCanvasView};
use core_session::{CoreSession, SessionPort};
use gpui_kit::gpui::TaskExt;
use gpui_kit::gpui::{
    AppContext, Bounds, Context, IntoElement, ParentElement, Render, Styled, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use std::sync::Arc;

struct Poc {
    canvas: gpui_kit::gpui::Entity<FigCanvasView>,
}
impl Render for Poc {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.canvas.clone())
    }
}

fn scene() -> Result<Arc<CoreSession>, String> {
    let s = Arc::new(CoreSession::new());
    let image = image::RgbaImage::from_fn(3840, 2160, |x, y| {
        let grid = if x % 240 < 3 || y % 240 < 3 { 25 } else { 0 };
        image::Rgba([
            35 + (x * 90 / 3840) as u8 + grid,
            55 + (y * 100 / 2160) as u8 + grid,
            120 + grid,
            255,
        ])
    });
    let frame = s.inject_screenshot(&image, 1.0, [160.0, 160.0])?;
    s.run_command(
        "capture.beautify",
        &format!(r#"{{"frame":{},"preset":"soft"}}"#, frame.0),
    )?;
    for cmd in [
        r##"{"type":"rectangle","name":"Drag me","x":480,"y":480,"width":1050,"height":620,"props":{"cornerRadius":72,"fill":"#EEF4FF","effects":[{"type":"dropShadow","color":{"r":0.1,"g":0.2,"b":0.8,"a":0.45},"offset":[0,40],"radius":90}]}}"##,
        r##"{"type":"arrow","x":1800,"y":850,"width":850,"props":{"stroke":"#FFB454","strokeWeight":24,"rotation":-20}}"##,
        r##"{"type":"vector","name":"Vector triangle","x":2800,"y":500,"points":[[0,400],[350,0],[700,400]],"closed":true,"props":{"fill":"#61DFB5"}}"##,
        r##"{"type":"rectangle","name":"Transparent edge test","x":3150,"y":1920,"width":680,"height":420,"props":{"cornerRadius":48,"fill":"#FFFFFFAA","effects":[{"type":"dropShadow","color":{"r":0.2,"g":0.3,"b":1.0,"a":0.5},"offset":[30,40],"radius":75}]}}"##,
    ] {
        s.run_command("node.create", cmd)?;
    }
    s.set_overlay(OverlaySnapshot {
        show_resize_handles: true,
        detected_window_rect: Some(RectF {
            x: 50.0,
            y: 50.0,
            w: 210.0,
            h: 100.0,
        }),
        snap_guides: vec![GuideLine {
            start: [480.0, 160.0],
            end: [480.0, 2200.0],
            label: None,
            dashed: false,
        }],
        ocr_blocks: vec![OcrOverlayBlock {
            id: 1,
            bounds_world: RectF {
                x: 650.0,
                y: 650.0,
                w: 620.0,
                h: 100.0,
            },
            hovered: true,
            selected: false,
            inline_translation: None,
        }],
        ..Default::default()
    })?;
    Ok(s)
}
fn main() -> Result<(), String> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let session = scene()?;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(1280.0), px(850.0)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let canvas = cx.new(|cx| {
                        FigCanvasView::new(CanvasMode::Studio, session, None, window, cx)
                            .with_background(RenderBackground::Transparent)
                            .with_debug_bar(true)
                    });
                    cx.new(|_| Poc { canvas })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
