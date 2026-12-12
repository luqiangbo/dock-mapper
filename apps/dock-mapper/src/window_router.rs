use app_ui::capture_shell::{CaptureIntent, CaptureShell};
use app_ui::main_shell::MainShell;
use app_ui::record_capsule::RecordCapsuleView;
use app_ui::services::{AppServices, HostRouter, RecordLaunchRequest, timestamped_filename};
use core_session::CoreSession;
use gpui_kit::gpui::{
    AnyWindowHandle, AppContext as _, AsyncApp, Bounds, Entity, TitlebarOptions, Window,
    WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use platform_win32::capture::capture::capture_active_screen_bgra;
use platform_win32::capture::dxgi_capture::CaptureManager;
use platform_win32::capture::element_detection::ElementDetectMeta;
use platform_win32::events::{AppEvent, EventBus, PinEvent};
use platform_win32::pin::native_pin;
use platform_win32::window_style::{apply_capture_overlay, apply_tool_window, bring_to_front};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub enum RouterCommand {
    OpenStudio,
    OpenSessionInStudio {
        title: String,
        session: Arc<CoreSession>,
    },
    OpenImageInStudio {
        title: String,
        path: PathBuf,
    },
    TriggerCapture(CaptureIntent),
    StartRegionRecording(RecordLaunchRequest),
    Quit,
}

#[derive(Clone)]
pub struct ChannelHostRouter {
    tx: async_channel::Sender<RouterCommand>,
}

impl ChannelHostRouter {
    pub fn new(tx: async_channel::Sender<RouterCommand>) -> Self {
        Self { tx }
    }

    fn send(&self, cmd: RouterCommand) {
        if let Err(err) = self.tx.try_send(cmd) {
            tracing::warn!("发送窗口路由命令失败：{err}");
        }
    }
}

impl HostRouter for ChannelHostRouter {
    fn open_session_in_studio(&self, title: String, session: Arc<CoreSession>) {
        self.send(RouterCommand::OpenSessionInStudio { title, session });
    }

    fn start_region_recording(&self, req: RecordLaunchRequest) {
        self.send(RouterCommand::StartRegionRecording(req));
    }

    fn trigger_screenshot(&self) {
        self.send(RouterCommand::TriggerCapture(CaptureIntent::Normal));
    }

    fn trigger_quick_ocr(&self) {
        self.send(RouterCommand::TriggerCapture(CaptureIntent::QuickOcr));
    }

    fn trigger_record_region(&self) {
        self.send(RouterCommand::TriggerCapture(CaptureIntent::RecordRegion));
    }

    fn request_quit(&self) {
        self.send(RouterCommand::Quit);
    }
}

/// 统一管理全应用 4 类窗口的创建、复用、前置唤醒与 Win32 样式补设。
pub struct WindowRouter {
    services: AppServices,
    main_window: Option<(AnyWindowHandle, Entity<MainShell>)>,
    capture_window: Option<AnyWindowHandle>,
    capsule_window: Option<AnyWindowHandle>,
    capture_manager: Arc<Mutex<CaptureManager>>,
    capture_generation: AtomicU64,
}

impl WindowRouter {
    pub fn new(services: AppServices) -> Self {
        Self {
            services,
            main_window: None,
            capture_window: None,
            capsule_window: None,
            capture_manager: Arc::new(Mutex::new(CaptureManager::default())),
            capture_generation: AtomicU64::new(1),
        }
    }

    pub async fn run_loop(
        mut self,
        rx: async_channel::Receiver<RouterCommand>,
        cx: &mut AsyncApp,
    ) {
        while let Ok(cmd) = rx.recv().await {
            match cmd {
                RouterCommand::OpenStudio => {
                    self.open_or_focus_studio(cx, None).await;
                }
                RouterCommand::OpenSessionInStudio { title, session } => {
                    self.open_or_focus_studio(
                        cx,
                        Some(Box::new(move |shell, window, cx| {
                            shell.open_transferred_session(title, session, window, cx);
                        })),
                    )
                    .await;
                }
                RouterCommand::OpenImageInStudio { title, path } => {
                    self.open_or_focus_studio(
                        cx,
                        Some(Box::new(move |shell, window, cx| {
                            shell.open_image_in_studio(title, path, window, cx);
                        })),
                    )
                    .await;
                }
                RouterCommand::TriggerCapture(intent) => {
                    self.open_capture_overlay(intent, cx).await;
                }
                RouterCommand::StartRegionRecording(req) => {
                    self.open_record_capsule(req, cx).await;
                }
                RouterCommand::Quit => {
                    if let Err(err) = self.services.pins.flush() {
                        tracing::warn!("退出前刷新贴图归档失败：{err}");
                    }
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        }
    }

    async fn open_or_focus_studio(
        &mut self,
        cx: &mut AsyncApp,
        action: Option<Box<dyn FnOnce(&mut MainShell, &mut Window, &mut gpui_kit::gpui::Context<MainShell>) + 'static>>,
    ) {
        let mut action = action;
        if let Some((handle, entity)) = self.main_window.clone() {
            let alive = cx.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        window.activate_window();
                        if let Some(hwnd) = extract_hwnd(window) {
                            if let Err(err) = bring_to_front(hwnd) {
                                tracing::debug!("前置唤醒主窗口忽略：{err}");
                            }
                        }
                        if let Some(f) = action.take() {
                            entity.update(cx, |shell, cx| f(shell, window, cx));
                        }
                    })
                    .is_ok()
            });
            if alive {
                return;
            }
            self.main_window = None;
        }

        let services = self.services.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("DockMapper — Studio".into()),
                    ..Default::default()
                }),
                focus: true,
                show: true,
                kind: WindowKind::Normal,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    let mut shell = MainShell::new(services, window, cx);
                    if let Some(f) = action {
                        f(&mut shell, window, cx);
                    }
                    shell
                })
            })
        });

        match open_task.await {
            Ok((handle, entity)) => {
                self.main_window = Some((handle, entity));
                cx.update(|cx| cx.activate(true));
            }
            Err(err) => {
                tracing::error!("等待 Studio 主窗口打开失败：{err}");
            }
        }
    }

    async fn open_capture_overlay(&mut self, intent: CaptureIntent, cx: &mut AsyncApp) {
        if let Some(prev) = self.capture_window.take() {
            cx.update(|cx| {
                if let Err(e) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧截图窗口忽略：{e}");
                }
            });
        }

        let generation = self.capture_generation.fetch_add(1, Ordering::Relaxed);
        let mgr = self.capture_manager.clone();
        let captured = std::thread::spawn(move || {
            let mut guard = mgr
                .lock()
                .map_err(|_| "DXGI 截屏管理器锁损坏".to_string())?;
            capture_active_screen_bgra(&mut guard, generation)
        })
        .join()
        .map_err(|_| "抓屏线程 panic".to_string())
        .and_then(|res| res);

        let raw = match captured {
            Ok(r) => r,
            Err(err) => {
                tracing::error!("极速截图抓屏失败：{err}");
                return;
            }
        };

        let scale = (raw.scale_factor as f32).max(0.5);
        let detect_meta = ElementDetectMeta::from_raw(&raw);
        let screen = raw.screen;
        let (session, raw_source) = match canvas_bridge::session_from_bgra(raw.frame, scale) {
            Ok(pair) => pair,
            Err(err) => {
                tracing::error!("初始化截图 Session 失败：{err}");
                return;
            }
        };

        let services = self.services.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::new(
                point(px(screen.bounds.x as f32), px(screen.bounds.y as f32)),
                size(
                    px(screen.bounds.width as f32),
                    px(screen.bounds.height as f32),
                ),
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: true,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                if let Some(hwnd) = extract_hwnd(window) {
                    if let Err(err) = apply_capture_overlay(
                        hwnd,
                        screen.physical_origin_x,
                        screen.physical_origin_y,
                        screen.physical_width as i32,
                        screen.physical_height as i32,
                    ) {
                        tracing::warn!("设置全屏截图遮罩窗样式失败：{err}");
                    }
                }
                cx.new(|cx| {
                    CaptureShell::new(
                        services,
                        session,
                        raw_source,
                        screen,
                        scale,
                        detect_meta,
                        intent,
                        window,
                        cx,
                    )
                })
            })
        });

        match open_task.await {
            Ok((handle, _)) => {
                self.capture_window = Some(handle);
            }
            Err(err) => {
                tracing::error!("等待截图遮罩窗打开失败：{err}");
            }
        }
    }

    async fn open_record_capsule(&mut self, req: RecordLaunchRequest, cx: &mut AsyncApp) {
        if let Some(prev) = self.capsule_window.take() {
            cx.update(|cx| {
                if let Err(e) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧录屏胶囊忽略：{e}");
                }
            });
        }

        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(None, size(px(470.0), px(46.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: true,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: true,
                is_resizable: false,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                if let Some(hwnd) = extract_hwnd(window) {
                    if let Err(err) = apply_tool_window(hwnd, true, true) {
                        tracing::warn!("设置录屏胶囊 WS_EX_TOOLWINDOW/防捕获失败：{err}");
                    }
                }
                cx.new(|cx| RecordCapsuleView::new(req, window, cx))
            })
        });

        match open_task.await {
            Ok((handle, _)) => {
                self.capsule_window = Some(handle);
            }
            Err(err) => {
                tracing::error!("等待录屏控制胶囊打开失败：{err}");
            }
        }
    }
}

/// 订阅底层 `EventBus`，把热键、托盘与原生贴图事件桥接到 `WindowRouter`。
pub fn spawn_event_bridge(
    events: EventBus,
    cmd_tx: async_channel::Sender<RouterCommand>,
    services: AppServices,
    runtime: Arc<tokio::runtime::Runtime>,
) {
    let mut rx = events.subscribe();
    runtime.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(AppEvent::HotkeyScreenshot) => {
                    send_router(&cmd_tx, RouterCommand::TriggerCapture(CaptureIntent::Normal));
                }
                Ok(AppEvent::HotkeyQuickOcr) => {
                    send_router(
                        &cmd_tx,
                        RouterCommand::TriggerCapture(CaptureIntent::QuickOcr),
                    );
                }
                Ok(AppEvent::HotkeyRecordRegion) => {
                    send_router(
                        &cmd_tx,
                        RouterCommand::TriggerCapture(CaptureIntent::RecordRegion),
                    );
                }
                Ok(AppEvent::HotkeyQuickPaste) => {
                    tracing::info!("收到 Quick Paste 热键（独立浮窗将在 M4b 补齐）");
                }
                Ok(AppEvent::TrayOpenStudio) | Ok(AppEvent::TrayMenuRequested { .. }) => {
                    send_router(&cmd_tx, RouterCommand::OpenStudio);
                }
                Ok(AppEvent::TrayQuit) => {
                    send_router(&cmd_tx, RouterCommand::Quit);
                }
                Ok(AppEvent::PinAction(PinEvent::OpenInStudio { pin_id, image_path })) => {
                    send_router(
                        &cmd_tx,
                        RouterCommand::OpenImageInStudio {
                            title: format!("贴图 {pin_id}"),
                            path: image_path,
                        },
                    );
                }
                Ok(AppEvent::PinAction(PinEvent::OcrRequested { pin_id, png })) => {
                    let ocr = services.ocr.clone();
                    std::thread::spawn(move || match ocr.recognize_png(png.to_vec()) {
                        Ok(out) => {
                            if out.text.trim().is_empty() {
                                native_pin::show_toast(&pin_id, "未识别到文字");
                            } else if let Err(err) =
                                platform_win32::capture::clipboard::write_text(out.text)
                            {
                                native_pin::show_toast(&pin_id, format!("复制失败：{err}"));
                            } else {
                                native_pin::show_toast(&pin_id, "已复制识别文字");
                            }
                        }
                        Err(err) => {
                            native_pin::show_toast(&pin_id, format!("OCR 失败：{err}"));
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::SaveRequested { pin_id, png })) => {
                    let dir = services.save_dir.clone();
                    let prefix = services.filename_prefix.clone();
                    std::thread::spawn(move || {
                        let path = dir.join(timestamped_filename(&prefix, "png"));
                        match storage::paths::write_atomic(&path, &png) {
                            Ok(()) => native_pin::show_toast(&pin_id, "贴图已保存"),
                            Err(err) => native_pin::show_toast(&pin_id, format!("保存失败：{err}")),
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::Closed { pin_id })) => {
                    tracing::debug!(pin_id, "原生贴图已关闭");
                }
                Ok(AppEvent::ServiceError { service, message }) => {
                    tracing::error!(service, %message, "后台服务报告错误");
                }
                Ok(
                    AppEvent::ClipboardCaptured { .. }
                    | AppEvent::ClipboardChanged { .. }
                    | AppEvent::TelemetrySample(_)
                    | AppEvent::KeyMappingChanged,
                ) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "AppEvent 订阅端滞后，已跳过旧事件");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn send_router(tx: &async_channel::Sender<RouterCommand>, cmd: RouterCommand) {
    if let Err(err) = tx.try_send(cmd) {
        tracing::warn!("投递路由命令失败：{err}");
    }
}

fn extract_hwnd(window: &Window) -> Option<isize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}
