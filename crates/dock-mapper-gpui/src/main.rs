#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_shell;
mod components;
mod pages;
mod state;
mod theme_tokens;
mod windows;

use app_shell::MainShell;
use dock_mapper_core::{
    admin,
    events::{DomainEvent, PageKey, ScreenshotTab, TrayAction, UiCommand},
    key_mapping,
    screenshot::{capture, CaptureMode, CaptureSessionState},
    AppContext as CoreContext,
};
use dock_mapper_native_win::{
    d2d_layered::system_uses_light_theme,
    native_pin,
    shell,
    NativeShell,
};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use state::DockMapperGlobal;
use std::sync::{Arc, Mutex};
use windows::{
    history_preview::HistoryPreviewView,
    quick_paste::QuickPasteView,
    region_capture::{PhysicalRegion, RegionCaptureBarView, RegionCaptureMode},
    screenshot_overlay::ScreenshotOverlayView,
    capture_editor::{CommunityCaptureView, backend::Backend as CaptureEditorBackend},
};

const TRAY_ICON_PNG: &[u8] = include_bytes!("../assets/icon-32.png");

fn open_or_focus_main(page: Option<PageKey>, tab: Option<ScreenshotTab>, cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    let main_slot = global.main_window.clone();
    let page_slot = global.current_page.clone();
    let dark_mode = global.dark_mode.lock().map(|g| *g).unwrap_or(true);

    let target_page = if let Some(p) = page.or(tab.map(|_| PageKey::Screenshot)) {
        if let Ok(mut g) = page_slot.lock() {
            *g = p;
        }
        p
    } else {
        page_slot.lock().map(|g| *g).unwrap_or(PageKey::Dashboard)
    };

    if let Some(handle) = main_slot.lock().ok().and_then(|g| *g) {
        let activated = cx
            .update_window(handle, |root, window, cx| {
                if page.is_some() || tab.is_some() {
                    let Ok(view) = root.downcast::<MainShell>() else { return false };
                    view.update(cx, |view, cx| view.navigate(target_page, tab, cx));
                }
                window.activate_window();
                window.refresh();
                true
            })
            .unwrap_or(false);
        if activated {
            return;
        }
        if let Ok(mut g) = main_slot.lock() {
            *g = None;
        }
    }

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1120.0), px(680.0)),
            cx,
        ))),
        window_min_size: Some(size(px(640.0), px(600.0))),
        titlebar: Some(TitlebarOptions {
            title: Some("DockMapper - 配置中心".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };

    let main_slot_done = main_slot.clone();
    let task = open_window(options, cx, move |window, cx| {
        let (preset, accent) = ctx
            .state
            .config
            .lock()
            .map(|c| (c.theme_preset.clone(), c.theme_accent.clone()))
            .unwrap_or_default();
        let pal = theme_tokens::resolve_palette(&preset, accent.as_deref(), dark_mode);
        theme_tokens::sync_gpui_theme(&pal, Some(window), cx);
        cx.new(|cx| MainShell::new(ctx, target_page, tab, pal.is_dark, window, cx))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok((handle, _)) = task.await {
            let _ = cx.update(|_| {
                if let Ok(mut g) = main_slot_done.lock() {
                    *g = Some(handle);
                }
            });
        }
    })
    .detach();
}

fn toggle_main_window(cx: &mut App) {
    let existing = cx
        .try_global::<DockMapperGlobal>()
        .and_then(|g| g.main_window.lock().ok().and_then(|h| *h));
    if let Some(handle) = existing {
        let closed = cx
            .update_window(handle, |_, window, _| {
                window.remove_window();
            })
            .is_ok();
        if closed {
            if let Some(g) = cx.try_global::<DockMapperGlobal>() {
                if let Ok(mut slot) = g.main_window.lock() {
                    *slot = None;
                }
            }
            return;
        }
    }
    open_or_focus_main(None, None, cx);
}

fn toggle_quick_paste(cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let qp_slot = global.quick_paste_window.clone();
    let ctx = global.ctx.clone();
    if let Some((handle, _)) = qp_slot.lock().ok().and_then(|mut g| g.take()) {
        let _ = cx.update_window(handle, |_, window, _| {
            window.remove_window();
        });
        return;
    }

    let target_hwnd = shell::current_foreground_hwnd();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(480.0), px(420.0)),
            cx,
        ))),
        titlebar: None,
        kind: WindowKind::PopUp,
        ..Default::default()
    };
    let task = open_window(options, cx, move |window, cx| {
        cx.new(|cx| QuickPasteView::new(ctx, target_hwnd, window, cx))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok((handle, _)) = task.await {
            let _ = cx.update(|cx| {
                if let Some(global) = cx.try_global::<DockMapperGlobal>() {
                    if let Ok(mut g) = global.quick_paste_window.lock() {
                        *g = Some((handle, target_hwnd));
                    }
                }
            });
        }
    })
    .detach();
}

fn open_screenshot_overlay(mode: CaptureMode, cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    let community_editor = global.capture_editor_backend.community_for(mode);
    windows::legacy_text_raster::install(global.capture_editor_backend == CaptureEditorBackend::Legacy);
    let session = global.capture_session.clone();
    let overlay_slot = global.overlay_window.clone();
    let main_slot = global.main_window.clone();

    // Close any previous overlay first
    if let Some(prev) = overlay_slot.lock().ok().and_then(|mut g| g.take()) {
        let _ = cx.update_window(prev, |_, w, _| w.remove_window());
    }

    // Honor `hide_main_window` setting so main window doesn't obscure the screenshot
    let hide_main = ctx
        .state
        .config
        .lock()
        .map(|c| c.screenshot_config.experience.hide_main_window)
        .unwrap_or(false);
    let mut hid_main = false;
    if hide_main {
        if let Some(main_h) = main_slot.lock().ok().and_then(|mut g| g.take()) {
            let _ = cx.update_window(main_h, |_, w, _| w.remove_window());
            hid_main = true;
        }
    }

    // C07: Run optional hide settle delay + screen capture asynchronously off the UI thread
    let rt = ctx.tokio_rt.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        if hid_main {
            let _ = rt
                .spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(90)).await;
                })
                .await;
        }
        let session_bg = session.clone();
        // G3-03: Assign monotonic request generation before spawning capture so rapid retries supersede stale frames
        let req_gen = session
            .capture_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let cap_res = rt
            .spawn_blocking(move || {
                let screen = capture::active_screen()?;
                let mut cap = capture::capture_active_screen(&session_bg, req_gen, screen, false)?;
                cap.mode = mode;
                // G3-03: Prepare RenderImage & BGRA buffer off-thread so window creation is infallible
                let (bg_image, bgra_pixels) = ScreenshotOverlayView::prepare_capture_pixels(&cap)?;
                Ok::<_, String>((cap, bg_image, bgra_pixels))
            })
            .await;

        // Drop stale capture if a newer screenshot request was already issued
        if session
            .capture_generation
            .load(std::sync::atomic::Ordering::Acquire)
            != req_gen
        {
            return;
        }

        let (cap, bg_image, bgra_pixels) = match cap_res {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(error)) => {
                tracing::error!(%error, "截取或准备屏幕帧失败");
                let _ = cx.update(|cx| {
                    open_or_focus_main(Some(PageKey::Screenshot), None, cx);
                });
                return;
            }
            Err(error) => {
                tracing::error!(%error, "截屏后台任务异常");
                let _ = cx.update(|cx| {
                    open_or_focus_main(Some(PageKey::Screenshot), None, cx);
                });
                return;
            }
        };

        let bounds = Bounds {
            origin: point(px(cap.bounds.x as f32), px(cap.bounds.y as f32)),
            size: size(px(cap.bounds.width as f32), px(cap.bounds.height as f32)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::PopUp,
            ..Default::default()
        };
        let opened = if community_editor {
            let editor_session = match CommunityCaptureView::prepare_session(&cap) {
                Ok(editor) => editor,
                Err(error) => {
                    tracing::error!(%error,"社区截图原型初始化失败");
                    let _ = cx.update(|cx|open_or_focus_main(Some(PageKey::Screenshot),None,cx));
                    rfd::MessageDialog::new().set_title("截图原型启动失败").set_description(error).show();
                    return;
                }
            };
            let open_res = cx.update(|cx| {
                let ctx_win=ctx.clone();
                open_window(options,cx,move|window,cx|cx.new(|cx| {
                    CommunityCaptureView::from_prepared(ctx_win,cap,bg_image,bgra_pixels,editor_session,window,cx)
                }))
            });
            open_res.await.map(|(handle,_)|handle)
        } else {
            let open_res = cx.update(|cx| {
                let ctx_win = ctx.clone();
                open_window(options, cx, move |window, cx| {
                    cx.new(|cx| {
                        ScreenshotOverlayView::from_prepared(
                            ctx_win,
                            cap,
                            bg_image,
                            bgra_pixels,
                            window,
                            cx,
                        )
                    })
                })
            });
            open_res.await.map(|(handle,_)|handle)
        };
        let handle = match opened {
            Ok(handle) => handle,
            Err(error) => {
                tracing::error!(%error, "打开截图窗口失败");
                let _ = cx.update(|cx| open_or_focus_main(Some(PageKey::Screenshot), None, cx));
                rfd::MessageDialog::new()
                    .set_title("无法打开截图窗口")
                    .set_description(error.to_string())
                    .show();
                return;
            }
        };
        if session.capture_generation.load(std::sync::atomic::Ordering::Acquire) == req_gen {
            if let Ok(mut slot) = overlay_slot.lock() { *slot = Some(handle); }
        } else {
            let _ = cx.update_window(handle, |_, window, _| window.remove_window());
        }

    })
    .detach();
}

fn open_whiteboard(cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    let (available_w, available_h) = capture::active_screen()
        .map(|screen| (screen.bounds.width as f32, screen.bounds.height as f32))
        .unwrap_or((900., 700.));
    let width = (available_w - 64.).clamp(320., 960.) as u32;
    let height = (available_h - 220.).clamp(180., 540.) as u32;
    let budget = dock_mapper_core::screenshot::capture_limits::reserve_canvas();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width as f32 + 24.), px(height as f32 + 180.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("DockMapper - 静态演示白板".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            windows::whiteboard::WhiteboardView::new(ctx, width, height, budget, window, cx)
        })
    })
    .detach();
}

fn open_history_preview(id: String, session_ids: Vec<String>, cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(960.0), px(680.0)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("DockMapper - 历史截图预览".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    open_window(options, cx, move |window, cx| {
        cx.new(|cx| HistoryPreviewView::new(ctx, id, session_ids, window, cx))
    })
    .detach();
}

/// G3-02: Compute logical `(x, y)` for the floating region capture bar inside the work area
/// of the monitor that owns `region` (supports negative-coordinate and mixed-DPI monitors).
pub(crate) fn compute_region_bar_pos(
    region: &PhysicalRegion,
    work_phys: (i32, i32, u32, u32),
    scale: f32,
    bar_w: f32,
    bar_h: f32,
) -> (f32, f32) {
    let s = scale.max(1.0);
    let (wx, wy, ww, wh) = work_phys;
    let mon_x = wx as f32 / s;
    let mon_y = wy as f32 / s;
    let mon_w = ww as f32 / s;
    let mon_h = wh as f32 / s;

    let reg_x = mon_x + (region.x - wx) as f32 / s;
    let reg_y = mon_y + (region.y - wy) as f32 / s;
    let reg_bottom = mon_y + (region.y + region.height as i32 - wy) as f32 / s;

    let logical_x = reg_x.clamp(mon_x + 12.0, (mon_x + mon_w - bar_w - 12.0).max(mon_x + 12.0));
    let below_y = reg_bottom + 12.0;
    let above_y = (reg_y - bar_h - 12.0)
        .clamp(mon_y + 12.0, (mon_y + mon_h - bar_h - 12.0).max(mon_y + 12.0));
    let logical_y = if below_y + bar_h <= mon_y + mon_h - 8.0 {
        below_y
    } else {
        above_y
    };
    (logical_x, logical_y)
}

/// Round outward to conservatively reject even one physical pixel of overlap.
pub(crate) fn region_bar_is_outside(
    region: &PhysicalRegion,
    x: f32,
    y: f32,
    scale: f32,
    width: f32,
    height: f32,
) -> bool {
    let left = (x * scale).floor() as i64;
    let top = (y * scale).floor() as i64;
    let right = ((x + width) * scale).ceil() as i64;
    let bottom = ((y + height) * scale).ceil() as i64;
    right <= i64::from(region.x)
        || bottom <= i64::from(region.y)
        || left >= i64::from(region.x) + i64::from(region.width)
        || top >= i64::from(region.y) + i64::from(region.height)
}

fn open_region_capture_bar(mode: RegionCaptureMode, region: PhysicalRegion, cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    // G3-02: Query the monitor owning the region center (NOT the current mouse cursor!)
    // and use its rcWork (excluding taskbar) so the bar stays on the selection's monitor.
    let cx_phys = region.x.saturating_add((region.width / 2) as i32);
    let cy_phys = region.y.saturating_add((region.height / 2) as i32);
    let scale = dock_mapper_native_win::d2d_layered::monitor_scale_at(cx_phys, cy_phys);
    let work_phys = dock_mapper_native_win::d2d_layered::monitor_work_area_at(cx_phys, cy_phys);
    let bar_w = (work_phys.2 as f32 / scale - 24.0).clamp(280.0, 720.0);
    let bar_h = if bar_w < 600.0 { 260.0 } else { 200.0 };
    let (logical_x, bar_y) = compute_region_bar_pos(&region, work_phys, scale, bar_w, bar_h);
    let blocked = (!region_bar_is_outside(&region,logical_x,bar_y,scale,bar_w,bar_h)).then(||"控制条无法完整放在选区外：为避免自捕获，尚未开始采集。请关闭并缩小选区，留出控制条空间。".to_string());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(logical_x), px(bar_y)),
            size: size(px(bar_w), px(bar_h)),
        })),
        titlebar: None,
        kind: WindowKind::PopUp,
        ..Default::default()
    };
    open_window(options, cx, move |_, cx| {
        cx.new(|cx| RegionCaptureBarView::new(ctx, mode, region, blocked, cx))
    })
    .detach();
}

fn handle_tray_action(action: TrayAction, cx: &mut App) {
    let Some(global) = cx.try_global::<DockMapperGlobal>() else {
        return;
    };
    let ctx = global.ctx.clone();
    let shell = global.shell.clone();

    match action {
        TrayAction::ShowMain => open_or_focus_main(None, None, cx),
        TrayAction::OpenHistory => open_or_focus_main(Some(PageKey::Screenshot), Some(ScreenshotTab::History), cx),
        TrayAction::OpenClipboard => open_or_focus_main(Some(PageKey::Clipboard), None, cx),
        TrayAction::OpenWidget => open_or_focus_main(Some(PageKey::Widget), None, cx),
        TrayAction::PinRecent => {
            if let Ok(entries) = ctx.state.history.list() {
                if let Some(latest) = entries.first() {
                    if let Ok(bytes) = ctx.state.history.image(&latest.id) {
                        let _ = native_pin::pin_png_bytes(&bytes, None, None);
                    }
                }
            }
        }
        TrayAction::ToggleLatestPin | TrayAction::ToggleAllPins => native_pin::toggle_all_pins(),
        TrayAction::RestorePinInteraction => native_pin::disable_all_passthrough(),
        TrayAction::CloseAllPins => native_pin::close_all_pins(),
        TrayAction::ToggleMapping => {
            let _ = key_mapping::toggle_mapping(&ctx.state, &ctx.events);
        }
        TrayAction::Capture => {
            ctx.events.publish(DomainEvent::UiCommand(UiCommand::StartCapture));
        }
        TrayAction::QuickOcr => {
            ctx.events.publish(DomainEvent::UiCommand(UiCommand::StartQuickOcr));
        }
        TrayAction::DelayedCapture => {
            ctx.events
                .publish(DomainEvent::UiCommand(UiCommand::StartDelayedCapture {
                    delay_ms: 3_000,
                }));
        }
        TrayAction::Quit => {
            shell.shutdown();
            ctx.shutdown();
            cx.quit();
        }
    }
}

fn install_crash_hook() {
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let msg = format!("DockMapper panic: {info}\nBacktrace:\n{bt}\n");
        tracing::error!("{msg}");
        if let Ok(log_dir) = dock_mapper_core::paths::app_log_dir() {
            let _ = std::fs::create_dir_all(&log_dir);
            let _ = std::fs::write(log_dir.join("crash.log"), msg);
        }
    }));
}

fn main() {
    install_crash_hook();
    if let Some(exit_code) = admin::helper_exit_code_from_args(std::env::args()) {
        std::process::exit(exit_code);
    }

    let capture_editor_backend = match CaptureEditorBackend::parse(std::env::args()) {
        Ok(backend) => backend,
        Err(error) => { eprintln!("{error}"); std::process::exit(2); }
    };
    let autostart_silent = std::env::args().any(|a| a == "--autostart");
    let ctx = CoreContext::initialize().expect("DockMapper core 初始化失败");
    let Some(native_shell) =
        NativeShell::start(ctx.clone(), TRAY_ICON_PNG).expect("DockMapper 原生外壳启动失败")
    else {
        // Another instance is already running and has been brought to foreground.
        return;
    };
    let native_shell = Arc::new(native_shell);
    let capture_session = Arc::new(CaptureSessionState::default());
    let initial_dark = ctx
        .state
        .config
        .lock()
        .ok()
        .map(|c| {
            theme_tokens::find_preset(&c.theme_preset, !system_uses_light_theme()).is_dark
        })
        .unwrap_or_else(|| !system_uses_light_theme());

    application()
        .with_assets(assets::AllAssets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            init(cx);
            Theme::change(
                if initial_dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                },
                None,
                cx,
            );

            let main_window = Arc::new(Mutex::new(None));
            cx.set_global(DockMapperGlobal {
                ctx: ctx.clone(),
                capture_editor_backend,
                shell: native_shell.clone(),
                capture_session: capture_session.clone(),
                main_window: main_window.clone(),
                quick_paste_window: Arc::new(Mutex::new(None)),
                overlay_window: Arc::new(Mutex::new(None)),
                current_page: Arc::new(Mutex::new(PageKey::Dashboard)),
                dark_mode: Arc::new(Mutex::new(initial_dark)),
            });

            // Keep track of main window handle when closed so closing truly frees GPU resources
            cx.on_window_closed(|cx, _window_id| {
                if let Some(global) = cx.try_global::<DockMapperGlobal>() {
                    let active_ids: Vec<_> = cx.windows();
                    if let Ok(mut slot) = global.main_window.lock() {
                        if let Some(h) = *slot {
                            if !active_ids.contains(&h) {
                                *slot = None;
                            }
                        }
                    }
                }
            })
            .detach();

            // EventBus -> GPUI command dispatcher
            let mut rx = ctx.events.subscribe();
            let tokio_rt = ctx.tokio_rt.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                loop {
                    let recv = tokio_rt.spawn({
                        let mut holder = Some(rx);
                        async move {
                            let mut r = holder.take().unwrap();
                            let res = r.recv().await;
                            (res, r)
                        }
                    });
                    let Ok((res, next_rx)) = recv.await else { break };
                    rx = next_rx;
                    match res {
                        Ok(DomainEvent::UiCommand(cmd)) => {
                            let _ = cx.update(|cx| match cmd {
                                UiCommand::ShowMain { page, tab } => open_or_focus_main(page, tab, cx),
                                UiCommand::ToggleMainWindow => toggle_main_window(cx),
                                UiCommand::ToggleQuickPaste => toggle_quick_paste(cx),
                                UiCommand::OpenHistoryPreview { id, session_ids } => {
                                    open_history_preview(id, session_ids, cx)
                                }
                                UiCommand::OpenTrayAction(action) => handle_tray_action(action, cx),
                                UiCommand::Quit => handle_tray_action(TrayAction::Quit, cx),
                                UiCommand::StartCapture => {
                                    open_screenshot_overlay(CaptureMode::Screenshot, cx)
                                }
                                UiCommand::StartQuickOcr => {
                                    open_screenshot_overlay(CaptureMode::QuickOcr, cx)
                                }
                                UiCommand::StartSavePathCapture => {
                                    open_screenshot_overlay(CaptureMode::SavePath, cx)
                                }
                                UiCommand::StartOcrMarkdown => {
                                    open_screenshot_overlay(CaptureMode::OcrMarkdown, cx)
                                }
                                UiCommand::StartDelayedCapture { delay_ms } => {
                                    if let Some(global) = cx.try_global::<DockMapperGlobal>() {
                                        let events = global.ctx.events.clone();
                                        global.ctx.tokio_rt.spawn(async move {
                                            tokio::time::sleep(std::time::Duration::from_millis(
                                                delay_ms,
                                            ))
                                            .await;
                                            events.publish(DomainEvent::UiCommand(
                                                UiCommand::StartCapture,
                                            ));
                                        });
                                    }
                                }
                                UiCommand::StartScrollStitch { x, y, width, height } => {
                                    open_region_capture_bar(
                                        RegionCaptureMode::ScrollStitch,
                                        PhysicalRegion { x, y, width, height },
                                        cx,
                                    );
                                }
                                UiCommand::OpenWhiteboard => open_whiteboard(cx),
                                UiCommand::StartGifRecord { x, y, width, height } => {
                                    open_region_capture_bar(
                                        RegionCaptureMode::GifRecord,
                                        PhysicalRegion { x, y, width, height },
                                        cx,
                                    );
                                }
                            });
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
            })
            .detach();

            if !autostart_silent {
                open_or_focus_main(Some(PageKey::Dashboard), None, cx);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{compute_region_bar_pos,region_bar_is_outside};
    use crate::windows::region_capture::PhysicalRegion;

    #[test]
    fn region_bar_stays_inside_negative_coordinate_150pct_monitor_work_area() {
        // Left secondary monitor at physical (-1920, 0), size 1920x1040 (40px taskbar excluded), 150% DPI
        let work_phys = (-1920, 0, 1920, 1040);
        let region = PhysicalRegion {
            x: -1770, // 150 physical px -> 100 logical px inside secondary monitor
            y: 150,
            width: 600,
            height: 450,
        };
        let (bx, by) = compute_region_bar_pos(&region, work_phys, 1.5, 480.0, 84.0);
        let mon_left = -1920.0 / 1.5; // -1280.0
        let mon_right = mon_left + 1920.0 / 1.5; // 0.0
        let mon_bottom = 1040.0 / 1.5; // ~693.33
        assert!(bx >= mon_left + 12.0 && bx + 480.0 <= mon_right - 12.0);
        assert!((bx - (mon_left + 100.0)).abs() < 0.5);
        assert!(by >= 12.0 && by + 84.0 <= mon_bottom - 8.0);
    }
    #[test]
    fn region_bar_rejects_fullscreen_overlap_and_keeps_fractional_negative_origin_separate(){
        for scale in [1.,1.5,2.] {
            let region=PhysicalRegion{x:-1800,y:100,width:800,height:400};
            let (x,y)=compute_region_bar_pos(&region,(-1920,0,1920,1040),scale,600.,120.);
            assert!(region_bar_is_outside(&region,x,y,scale,600.,120.));
            let full=PhysicalRegion{x:-1920,y:0,width:1920,height:1040};
            let (x,y)=compute_region_bar_pos(&full,(-1920,0,1920,1040),scale,600.,120.);
            assert!(!region_bar_is_outside(&full,x,y,scale,600.,120.));
        }
        let r=PhysicalRegion{x:0,y:100,width:100,height:100};
        assert!(!region_bar_is_outside(&r,0.,0.1,1.5,60.,66.7));
    }

}
