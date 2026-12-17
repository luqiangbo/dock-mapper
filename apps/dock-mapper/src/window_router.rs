use crate::services_impl::record_log;
use app_ui::capture_shell::{CaptureIntent, CaptureShell};
use app_ui::main_shell::MainShell;
use app_ui::quick_paste_popup::QuickPastePopup;
use app_ui::record_capsule::{
    RECORD_CAPSULE_LOGICAL_HEIGHT, RECORD_CAPSULE_LOGICAL_WIDTH, RecordCapsuleView,
    compute_record_capsule_rect,
};
use app_ui::services::{
    AppServices, HistoryPinCursor, HostRouter, RecordLaunchRequest, SmartQuickPinChoice,
    SmartQuickPinTracker, UserNoticeLevel, make_valid_pin_id,
};
use app_ui::tray_menu_popup::TrayMenuPopup;
use core_session::CoreSession;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{
    TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
};
use gpui_kit::gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, Window,
    WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use gpui_kit::gpui::{ParentElement as _, Styled as _};
use platform_win32::capture::capture::capture_active_screen_bgra_fast;
use platform_win32::capture::dxgi_capture::shared_capture_manager;
use platform_win32::capture::element_detection::ElementDetectMeta;
use platform_win32::clipboard::quick_paste::QuickPaste;
use platform_win32::events::{AppEvent, EventBus, PinEvent};
use platform_win32::pin::native_pin;
use platform_win32::taskbar_widget::TaskbarWidgetService;
use platform_win32::window_style::{
    apply_capture_overlay, bring_to_front, clamp_popup_rect, cursor_screen_pos, flush_dwm_frames,
    hide_window, hide_window_instant, is_window_active_on_desktop, is_window_visible_on_screen,
    monitor_work_area_at, position_tool_window, set_window_icon,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use storage::runtime_logs::{LogLevel, LogSource};

pub enum RouterCommand {
    OpenStudio,
    ToggleMainWindow,
    OpenNewStudioBoard,
    OpenSessionInStudio {
        title: String,
        session: Arc<CoreSession>,
    },
    OpenImageInStudio {
        title: String,
        path: PathBuf,
    },
    TriggerCapture(CaptureIntent),
    CaptureWindowClosed,
    TriggerQuickPin,
    StartRegionRecording(RecordLaunchRequest),
    OpenQuickPaste {
        use_tray_origin: bool,
    },
    OpenTrayMenu {
        screen_x: i32,
        screen_y: i32,
    },
    ApplyThemeAndFont {
        theme_mode: String,
        light_theme_name: String,
        dark_theme_name: String,
        ui_font: String,
    },
    NotifyUser {
        level: UserNoticeLevel,
        message: String,
    },
    Quit,
    QuitConfirmed,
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
    fn open_studio(&self) {
        self.send(RouterCommand::OpenStudio);
    }

    fn open_new_studio_board(&self) {
        self.send(RouterCommand::OpenNewStudioBoard);
    }

    fn open_session_in_studio(&self, title: String, session: Arc<CoreSession>) {
        self.send(RouterCommand::OpenSessionInStudio { title, session });
    }

    fn open_image_in_studio(&self, title: String, path: PathBuf) {
        self.send(RouterCommand::OpenImageInStudio { title, path });
    }

    fn start_region_recording(&self, req: RecordLaunchRequest) {
        self.send(RouterCommand::StartRegionRecording(req));
    }

    fn trigger_screenshot(&self) {
        self.send(RouterCommand::TriggerCapture(CaptureIntent::Normal));
    }

    fn trigger_quick_pin(&self) {
        self.send(RouterCommand::TriggerQuickPin);
    }

    fn trigger_quick_paste(&self) {
        self.send(RouterCommand::OpenQuickPaste {
            use_tray_origin: false,
        });
    }

    fn trigger_quick_paste_from_tray(&self) {
        self.send(RouterCommand::OpenQuickPaste {
            use_tray_origin: true,
        });
    }

    fn apply_theme_and_font(
        &self,
        theme_mode: String,
        light_theme_name: String,
        dark_theme_name: String,
        ui_font: String,
    ) {
        self.send(RouterCommand::ApplyThemeAndFont {
            theme_mode,
            light_theme_name,
            dark_theme_name,
            ui_font,
        });
    }

    fn notify_user(&self, level: UserNoticeLevel, message: String) {
        self.send(RouterCommand::NotifyUser { level, message });
    }

    fn request_quit(&self) {
        self.send(RouterCommand::Quit);
    }
    fn confirm_quit(&self) {
        self.send(RouterCommand::QuitConfirmed);
    }
}

/// 按配置字符串应用外观模式（light/dark/system）、亮/暗色主题与 UI 字体到全局 `gpui-kit` 主题系统。
pub fn apply_theme_and_font_to_app(
    theme_mode: &str,
    light_theme_name: &str,
    dark_theme_name: &str,
    ui_font: &str,
    cx: &mut App,
) {
    app_ui::apply_theme_and_font(theme_mode, light_theme_name, dark_theme_name, ui_font, cx);
}

/// 统一管理全应用 4 类窗口的创建、复用、前置唤醒、托盘隐藏与 Win32 样式补设。
pub struct WindowRouter {
    services: AppServices,
    cmd_tx: async_channel::Sender<RouterCommand>,
    minimize_to_tray: Arc<AtomicBool>,
    taskbar_widget: Arc<Mutex<Option<TaskbarWidgetService>>>,
    quitting: Arc<AtomicBool>,
    main_window: Option<(AnyWindowHandle, Entity<MainShell>)>,
    main_hidden_for_capture: bool,
    capture_window: Option<AnyWindowHandle>,
    capsule_window: Option<(AnyWindowHandle, Entity<RecordCapsuleView>)>,
    quick_paste_window: Option<AnyWindowHandle>,
    tray_menu_window: Option<AnyWindowHandle>,
    tray_menu_hwnd: Option<isize>,
    tray_origin_target: Option<Arc<QuickPaste>>,
    capture_generation: AtomicU64,
    history_pin_cursor: HistoryPinCursor,
    smart_pin_tracker: SmartQuickPinTracker,
    quick_pin_seq: AtomicU64,
}

impl WindowRouter {
    pub fn new(
        services: AppServices,
        cmd_tx: async_channel::Sender<RouterCommand>,
        minimize_to_tray: Arc<AtomicBool>,
        taskbar_widget: Arc<Mutex<Option<TaskbarWidgetService>>>,
    ) -> Self {
        Self {
            services,
            cmd_tx,
            minimize_to_tray,
            taskbar_widget,
            quitting: Arc::new(AtomicBool::new(false)),
            main_window: None,
            main_hidden_for_capture: false,
            capture_window: None,
            capsule_window: None,
            quick_paste_window: None,
            tray_menu_window: None,
            tray_menu_hwnd: None,
            tray_origin_target: None,
            capture_generation: AtomicU64::new(1),
            history_pin_cursor: HistoryPinCursor::default(),
            smart_pin_tracker: SmartQuickPinTracker::default(),
            quick_pin_seq: AtomicU64::new(1),
        }
    }

    pub async fn run_loop(mut self, rx: async_channel::Receiver<RouterCommand>, cx: &mut AsyncApp) {
        // 启动后异步预热 DXGI 桌面复制管线与 FigCraft 系统字体库，避免首次截图或首次输入文字时冷启动卡顿。
        cx.background_executor()
            .spawn(async move {
                let t0 = std::time::Instant::now();
                if let Ok(mut guard) = shared_capture_manager().lock() {
                    guard.prewarm();
                    tracing::debug!(
                        target: "dock_mapper::capture_perf",
                        elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
                        "DXGI CaptureManager 后台预热完成"
                    );
                }
                let t_fonts = std::time::Instant::now();
                core_session::ensure_system_fonts_scanned();
                tracing::debug!(
                    target: "dock_mapper::text_perf",
                    elapsed_ms = t_fonts.elapsed().as_secs_f64() * 1000.0,
                    "FigCraft 系统字体库后台预热完成"
                );
            })
            .detach();

        while let Ok(cmd) = rx.recv().await {
            match cmd {
                RouterCommand::OpenStudio => {
                    self.open_or_focus_studio(cx, None).await;
                }
                RouterCommand::ToggleMainWindow => {
                    self.toggle_main_window(cx).await;
                }
                RouterCommand::OpenNewStudioBoard => {
                    self.open_or_focus_studio(
                        cx,
                        Some(Box::new(|shell, window, cx| {
                            shell.open_new_studio_board(window, cx);
                        })),
                    )
                    .await;
                }
                RouterCommand::OpenSessionInStudio { title, session } => {
                    self.main_hidden_for_capture = false;
                    self.set_taskbar_widget_capture_suspended(false);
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
                RouterCommand::CaptureWindowClosed => {
                    self.capture_window = None;
                    self.set_taskbar_widget_capture_suspended(false);
                    if self.main_hidden_for_capture {
                        self.main_hidden_for_capture = false;
                        self.restore_main_window_if_alive(cx);
                    }
                }
                RouterCommand::TriggerQuickPin => {
                    self.trigger_quick_pin_from_history(cx).await;
                }
                RouterCommand::StartRegionRecording(req) => {
                    self.main_hidden_for_capture = false;
                    self.set_taskbar_widget_capture_suspended(false);
                    self.open_record_capsule(req, cx).await;
                }
                RouterCommand::OpenQuickPaste { use_tray_origin } => {
                    self.open_quick_paste_popup(use_tray_origin, cx).await;
                }
                RouterCommand::OpenTrayMenu { screen_x, screen_y } => {
                    self.open_tray_menu_popup(screen_x, screen_y, cx).await;
                }
                RouterCommand::ApplyThemeAndFont {
                    theme_mode,
                    light_theme_name,
                    dark_theme_name,
                    ui_font,
                } => {
                    cx.update(|cx| {
                        apply_theme_and_font_to_app(
                            &theme_mode,
                            &light_theme_name,
                            &dark_theme_name,
                            &ui_font,
                            cx,
                        );
                    });
                }
                RouterCommand::NotifyUser { level, message } => {
                    self.deliver_user_notice(level, message, cx);
                }
                RouterCommand::Quit => {
                    if self.focus_active_recording(cx) {
                        continue;
                    }
                    self.open_or_focus_studio(cx, None).await;
                    if let Some((handle, shell)) = self.main_window.clone() {
                        let tx_router = self.services.router.clone();
                        cx.update(|cx| {
                            if let Err(err) = handle.update(cx, |_, window, cx| {
                                if shell.read(cx).file_operation_busy(cx) {
                                    window.push_notification(Notification::warning("文件操作进行中，请完成后再退出"), cx); return;
                                }
                                if shell.read(cx).has_pending_work(cx) {
                                    let save_shell = shell.clone();
                                    window.open_alert_dialog(cx, move |alert, _, _| {
                                        let router = tx_router.clone();
                                        let save_shell = save_shell.clone();
                                        alert.title("退出 DockMapper").description("存在未保存文档。保存全部文档后退出，或放弃修改；取消将保留工作台。")
                                            .footer(h_flex().gap_2()
                                                .child(Button::new("exit-save").primary().label("保存全部并退出").on_click(move |_, window, cx| {
                                                    window.close_dialog(cx);
                                                    save_shell.update(cx, |shell, cx| shell.save_all_and_quit(window, cx));
                                                }))
                                                .child(Button::new("exit-discard").danger().label("放弃修改并退出").on_click(move |_, window, cx| {
                                                    window.close_dialog(cx); router.confirm_quit();
                                                }))
                                                .child(Button::new("exit-cancel").label("取消").on_click(|_, window, cx| window.close_dialog(cx))))
                                    });
                                } else { tx_router.confirm_quit(); }
                            }) { tracing::warn!("退出守卫无法访问主窗口：{err}"); }
                        });
                    }
                }
                RouterCommand::QuitConfirmed => {
                    // Recheck recording and pending I/O after confirmation.
                    if self.focus_active_recording(cx) {
                        continue;
                    }
                    if self.main_window.as_ref().is_some_and(|(_, shell)| {
                        cx.update(|cx| shell.read(cx).file_operation_busy(cx))
                    }) {
                        continue;
                    }
                    self.quitting.store(true, Ordering::Release);
                    self.close_all_aux_windows(cx);
                    if let Err(err) = self.services.pins.flush() {
                        tracing::warn!("退出前刷新贴图归档失败：{err}");
                    }
                    record_log(
                        &self.services.storage,
                        &self.services.live,
                        LogLevel::Info,
                        LogSource::Application,
                        "收到退出指令，正在优雅关闭应用",
                    );
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        }
    }

    fn close_all_aux_windows(&mut self, cx: &mut AsyncApp) {
        let handles = [
            self.capture_window.take(),
            self.capsule_window.take().map(|(handle, _)| handle),
            self.quick_paste_window.take(),
            self.tray_menu_window.take(),
        ];
        cx.update(|cx| {
            for handle in handles.into_iter().flatten() {
                if let Err(e) = handle.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("退出前关闭辅助窗口忽略：{e}");
                }
            }
        });
    }

    async fn toggle_main_window(&mut self, cx: &mut AsyncApp) {
        if let Some((handle, _)) = self.main_window.clone() {
            // 先在 cx.update 内只读提取 HWND，释放 App 可变借用后再调用 Win32 ShowWindow，
            // 避免同步触发 WM_ACTIVATE / WM_MOUSELEAVE 重入 GPUI 造成 RefCell already borrowed。
            let hwnd = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| extract_hwnd(window))
                    .ok()
                    .flatten()
            });
            if let Some(hwnd) = hwnd {
                if is_window_active_on_desktop(hwnd) {
                    if let Err(err) = hide_window(hwnd) {
                        tracing::warn!("托盘左键隐藏主窗口失败：{err}");
                    } else {
                        return;
                    }
                }
            }
        }
        self.open_or_focus_studio(cx, None).await;
    }

    async fn open_or_focus_studio(
        &mut self,
        cx: &mut AsyncApp,
        action: Option<
            Box<
                dyn FnOnce(&mut MainShell, &mut Window, &mut gpui_kit::gpui::Context<MainShell>)
                    + 'static,
            >,
        >,
    ) {
        let mut action = action;
        if let Some((handle, entity)) = self.main_window.clone() {
            let existing_hwnd = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| extract_hwnd(window))
                    .ok()
            });
            if let Some(hwnd_opt) = existing_hwnd {
                // 在 App 借用之外执行 Win32 ShowWindow / SetForegroundWindow，杜绝同步 WndProc 重入。
                if let Some(hwnd) = hwnd_opt {
                    if let Err(err) = bring_to_front(hwnd) {
                        tracing::debug!("前置唤醒主窗口忽略：{err}");
                    }
                }
                let alive = cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            window.activate_window();
                            if let Some(f) = action.take() {
                                entity.update(cx, |shell, cx| f(shell, window, cx));
                            }
                        })
                        .is_ok()
                });
                if alive {
                    cx.update(|cx| cx.activate(true));
                    return;
                }
            }
            self.main_window = None;
        }

        let services = self.services.clone();
        let minimize_flag = self.minimize_to_tray.clone();
        let quitting_flag = self.quitting.clone();
        let router_for_close = self.services.router.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();

        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.0), px(480.0))),
                focus: true,
                show: true,
                kind: WindowKind::Normal,
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                if let Some(hwnd) = extract_hwnd(window) {
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                let appearance_settings = services.settings.clone();
                window
                    .observe_window_appearance(move |window, cx| {
                        if appearance_settings.load_settings().theme_mode == "system" {
                            Theme::sync_system_appearance(Some(window), cx);
                        }
                    })
                    .detach();
                // 关闭主窗口时若开启“最小化到托盘”且未触发退出，仅隐藏 HWND，后台热键/剪贴板/托盘继续常驻。
                let min_flag = minimize_flag.clone();
                let quit_flag = quitting_flag.clone();
                let router_close = router_for_close.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    if !quit_flag.load(Ordering::Acquire) && min_flag.load(Ordering::Acquire) {
                        if let Some(hwnd) = extract_hwnd(window) {
                            // 延后到下一个 UI tick（App 借用已释放）执行 ShowWindow(SW_HIDE)，防止同步 WndProc 重入。
                            cx.foreground_executor()
                                .spawn(async move {
                                    if let Err(err) = hide_window(hwnd) {
                                        tracing::warn!("最小化主窗口到托盘失败：{err}");
                                    } else {
                                        tracing::info!("主窗口已隐藏到系统托盘，后台服务继续运行");
                                    }
                                })
                                .detach();
                            return false;
                        }
                    }
                    if !quit_flag.load(Ordering::Acquire) {
                        router_close.request_quit();
                        return false;
                    }
                    true
                });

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
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    if let Err(err) = set_window_icon(hwnd, None) {
                        tracing::warn!("设置主窗口 Win32 图标失败：{err}");
                    }
                }
                cx.update(|cx| cx.activate(true));
            }
            Err(err) => {
                tracing::error!("等待 Studio 主窗口打开失败：{err}");
            }
        }
    }

    fn set_taskbar_widget_capture_suspended(&self, suspended: bool) {
        if let Ok(guard) = self.taskbar_widget.lock() {
            if let Some(svc) = guard.as_ref() {
                svc.set_capture_suspended(suspended);
            }
        }
    }

    fn restore_main_window_if_alive(&mut self, cx: &mut AsyncApp) {
        if let Some((handle, _)) = self.main_window.clone() {
            let hwnd = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| extract_hwnd(window))
                    .ok()
                    .flatten()
            });
            if let Some(hwnd) = hwnd {
                if let Err(err) = bring_to_front(hwnd) {
                    tracing::debug!("截图结束后恢复主窗口忽略：{err}");
                }
            }
        }
    }

    async fn open_capture_overlay(&mut self, intent: CaptureIntent, cx: &mut AsyncApp) {
        let t_trigger = std::time::Instant::now();
        if let Some(prev) = self.capture_window.take() {
            cx.update(|cx| {
                if let Err(e) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧截图窗口忽略：{e}");
                }
            });
        }

        // 抓屏前保持任务栏挂件常驻不消失（截图遮罩窗以 HWND_TOPMOST 覆盖其上）；
        // 仅瞬时隐藏托盘右键菜单浮窗与可见的主窗口，并执行 DwmFlush 确保合成干净桌面帧。
        let mut hid_any_app_window = false;
        if let Some(tray_hwnd) = self.tray_menu_hwnd.take() {
            let _ = hide_window_instant(tray_hwnd);
        }
        if let Some(tray_win) = self.tray_menu_window.take() {
            hid_any_app_window = true;
            cx.update(|cx| {
                if let Err(e) = tray_win.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("截图前关闭托盘菜单忽略：{e}");
                }
            });
        }
        if let Some((handle, _)) = self.main_window.clone() {
            let main_hwnd = cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| extract_hwnd(window))
                    .ok()
                    .flatten()
            });
            if let Some(hwnd) = main_hwnd {
                if is_window_visible_on_screen(hwnd) {
                    if let Err(err) = hide_window_instant(hwnd) {
                        tracing::warn!("截图前瞬时隐藏主窗口失败：{err}");
                    } else {
                        self.main_hidden_for_capture = true;
                        hid_any_app_window = true;
                    }
                }
            }
        }
        if hid_any_app_window {
            // 同步等待 DWM 完成至少 3 帧桌面合成刷新，确保主窗、托盘弹窗与任务栏挂件零残影退出画面后再抓屏。
            cx.background_executor()
                .spawn(async move {
                    flush_dwm_frames(3);
                })
                .await;
        }

        let generation = self.capture_generation.fetch_add(1, Ordering::Relaxed);
        let captured = cx
            .background_executor()
            .spawn(async move {
                let mut guard = shared_capture_manager()
                    .lock()
                    .map_err(|_| "DXGI 截屏管理器锁损坏".to_string())?;
                capture_active_screen_bgra_fast(&mut guard, generation)
            })
            .await;
        let capture_ms = t_trigger.elapsed().as_secs_f64() * 1000.0;

        let raw = match captured {
            Ok(r) => r,
            Err(err) => {
                self.set_taskbar_widget_capture_suspended(false);
                if self.main_hidden_for_capture {
                    self.main_hidden_for_capture = false;
                    self.restore_main_window_if_alive(cx);
                }
                tracing::error!("极速截图抓屏失败：{err}");
                record_log(
                    &self.services.storage,
                    &self.services.live,
                    LogLevel::Error,
                    LogSource::Screenshot,
                    &format!("极速截图抓屏失败（耗时 {capture_ms:.1}ms）：{err}"),
                );
                self.deliver_user_notice(
                    UserNoticeLevel::Error,
                    format!("截图抓屏失败：{err}"),
                    cx,
                );
                return;
            }
        };

        let scale = (raw.scale_factor as f32).max(0.5);
        let detect_meta = ElementDetectMeta::from_raw(&raw);
        let screen = raw.screen;
        let backend = raw.backend;
        let t_session = std::time::Instant::now();
        let (session, raw_source) = match canvas_bridge::fast_capture_session_from_bgra(raw.frame, scale) {
            Ok(pair) => pair,
            Err(err) => {
                self.set_taskbar_widget_capture_suspended(false);
                if self.main_hidden_for_capture {
                    self.main_hidden_for_capture = false;
                    self.restore_main_window_if_alive(cx);
                }
                tracing::error!("初始化截图 Session 失败：{err}");
                return;
            }
        };
        let session_ms = t_session.elapsed().as_secs_f64() * 1000.0;

        let t_open = std::time::Instant::now();
        let services = self.services.clone();
        let close_tx = self.cmd_tx.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            // 混合 DPI 多屏关键修复：按物理/逻辑坐标匹配目标显示器的 GPUI DisplayId，
            // 让 GPUI 直接在目标显示器上创建窗口并继承该屏真实 scale_factor，避免外接屏按主屏 150% 缩放错位。
            let target_display = cx.displays().into_iter().min_by(|a, b| {
                let ab = a.bounds();
                let bb = b.bounds();
                let da = (f32::from(ab.origin.x) - screen.bounds.x as f32).abs()
                    + (f32::from(ab.origin.y) - screen.bounds.y as f32).abs()
                    + (f32::from(ab.size.width) - screen.bounds.width as f32).abs();
                let db = (f32::from(bb.origin.x) - screen.bounds.x as f32).abs()
                    + (f32::from(bb.origin.y) - screen.bounds.y as f32).abs()
                    + (f32::from(bb.size.width) - screen.bounds.width as f32).abs();
                da.total_cmp(&db)
            });
            let (display_id, bounds) = if let Some(disp) = target_display {
                (
                    Some(disp.id()),
                    Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(
                            px(screen.bounds.width as f32),
                            px(screen.bounds.height as f32),
                        ),
                    ),
                )
            } else {
                (
                    None,
                    Bounds::new(
                        point(px(screen.bounds.x as f32), px(screen.bounds.y as f32)),
                        size(
                            px(screen.bounds.width as f32),
                            px(screen.bounds.height as f32),
                        ),
                    ),
                )
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id,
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
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                cx.new(|cx| {
                    let close_tx = close_tx.clone();
                    cx.on_release(move |_: &mut CaptureShell, _| {
                        let _ = close_tx.try_send(RouterCommand::CaptureWindowClosed);
                    })
                    .detach();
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
                // 在 cx.update 借用释放之后调用 Win32 SetWindowPos / SetForegroundWindow，
                // 避免同步 WM_MOVE / WM_ACTIVATE 重入 GPUI 导致 RefCell already borrowed。
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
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
                self.capture_window = Some(handle);
                record_log(
                    &self.services.storage,
                    &self.services.live,
                    LogLevel::Info,
                    LogSource::Screenshot,
                    &format!(
                        "极速截图首帧已就绪：后端={backend}，分辨率={}×{}，DPI={scale:.2}，抓屏={capture_ms:.1}ms，总耗时={:.1}ms",
                        screen.physical_width,
                        screen.physical_height,
                        t_trigger.elapsed().as_secs_f64() * 1000.0
                    ),
                );
                tracing::debug!(
                    target: "dock_mapper::capture_perf",
                    backend,
                    capture_ms,
                    session_ms,
                    window_open_ms = t_open.elapsed().as_secs_f64() * 1000.0,
                    total_first_frame_ms = t_trigger.elapsed().as_secs_f64() * 1000.0,
                    "极速截图首帧已展示"
                );
            }
            Err(err) => {
                self.set_taskbar_widget_capture_suspended(false);
                if self.main_hidden_for_capture {
                    self.main_hidden_for_capture = false;
                    self.restore_main_window_if_alive(cx);
                }
                tracing::error!("等待截图遮罩窗打开失败：{err}");
            }
        }
    }

    async fn trigger_quick_pin_from_history(&mut self, cx: &mut AsyncApp) {
        // 1. 剪贴板优先策略：先检查当前系统剪贴板（图片或非空纯文本），若与上次 Ctrl+2 已贴哈希不同则优先贴出。
        let is_dark = cx.update(|cx| cx.theme().mode.is_dark());
        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let clip_probe = cx
            .background_executor()
            .spawn(async move {
                platform_win32::capture::clipboard::read_current_clipboard().map(|payload| {
                    let hash =
                        platform_win32::capture::clipboard::compute_clipboard_payload_hash(&payload);
                    (payload, hash)
                })
            })
            .await;

        if let Some((payload, hash)) = clip_probe {
            if let SmartQuickPinChoice::PinClipboard(_) = self.smart_pin_tracker.decide(Some(hash)) {
                let seq = self.quick_pin_seq.fetch_add(1, Ordering::Relaxed);
                let pin_id = make_valid_pin_id("clip", seq);
                let services = self.services.clone();
                let kind_label = match &payload {
                    platform_win32::capture::clipboard::SystemClipboardPayload::Image { .. } => {
                        "剪贴板图片"
                    }
                    platform_win32::capture::clipboard::SystemClipboardPayload::Text(_) => {
                        "剪贴板文本卡片"
                    }
                };
                let pin_res = cx
                    .background_executor()
                    .spawn(async move {
                        let (png_bytes, w, h) = match payload {
                            platform_win32::capture::clipboard::SystemClipboardPayload::Image {
                                width,
                                height,
                                rgba,
                            } => {
                                let img = image::RgbaImage::from_raw(width, height, rgba)
                                    .ok_or_else(|| "剪贴板图片像素长度无效".to_string())?;
                                let mut buf = std::io::Cursor::new(Vec::new());
                                img.write_to(&mut buf, image::ImageFormat::Png)
                                    .map_err(|e| format!("编码剪贴板图片失败：{e}"))?;
                                let w = width.clamp(32, (area.width().max(64) as u32).min(960));
                                let h = height.clamp(32, (area.height().max(64) as u32).min(720));
                                (buf.into_inner(), w, h)
                            }
                            platform_win32::capture::clipboard::SystemClipboardPayload::Text(
                                text,
                            ) => platform_win32::pin::text_card::render_text_card_png(
                                &text,
                                is_dark,
                                area.scale_factor,
                            )?,
                        };
                        let x = (cur_x - (w as i32) / 2)
                            .clamp(area.left, (area.right - w as i32).max(area.left));
                        let y = (cur_y - (h as i32) / 2)
                            .clamp(area.top, (area.bottom - h as i32).max(area.top));
                        let geom = platform_win32::pin::pin_geometry::PinWindowGeometry {
                            x,
                            y,
                            width: w,
                            height: h,
                            scale: 1.0,
                            sequence: seq,
                        };
                        services.pins.create(
                            pin_id.clone(),
                            Arc::from(png_bytes),
                            geom,
                            platform_win32::pin::pin_runtime::PinOptions::default(),
                        )?;
                        Ok::<(String, u32, u32), String>((pin_id, w, h))
                    })
                    .await;

                match pin_res {
                    Ok((pin_id, w, h)) => {
                        self.smart_pin_tracker.mark_clipboard_pinned(hash);
                        record_log(
                            &self.services.storage,
                            &self.services.live,
                            LogLevel::Info,
                            LogSource::Screenshot,
                            &format!(
                                "Ctrl+2 智能贴图成功（{kind_label}）：pin_id={pin_id}，hash={hash:#x}，尺寸={w}×{h}"
                            ),
                        );
                        return;
                    }
                    Err(err) => {
                        record_log(
                            &self.services.storage,
                            &self.services.live,
                            LogLevel::Warn,
                            LogSource::Screenshot,
                            &format!("Ctrl+2 贴出{kind_label}失败，将回退截图历史：{err}"),
                        );
                    }
                }
            }
        }

        // 2. 剪贴板为空或同一剪贴板内容刚贴出过：无缝回退至 HistoryPinCursor 按最新到最旧依次贴出。
        let storage = self.services.storage.clone();
        let list_res = cx
            .background_executor()
            .spawn(async move { storage.history.list() })
            .await;
        let entries = match list_res {
            Ok(list) => list,
            Err(err) => {
                record_log(
                    &self.services.storage,
                    &self.services.live,
                    LogLevel::Error,
                    LogSource::Screenshot,
                    &format!("Ctrl+2 快速贴图读取截图历史失败：{err}"),
                );
                self.deliver_user_notice(
                    UserNoticeLevel::Error,
                    format!("读取截图历史失败：{err}"),
                    cx,
                );
                return;
            }
        };
        if entries.is_empty() {
            self.history_pin_cursor.reset();
            record_log(
                &self.services.storage,
                &self.services.live,
                LogLevel::Info,
                LogSource::Screenshot,
                "Ctrl+2 快速贴图：当前没有截图历史可供贴图",
            );
            self.deliver_user_notice(
                UserNoticeLevel::Info,
                "暂无截图历史可贴图，请先使用 Ctrl+1 截图保存".into(),
                cx,
            );
            return;
        }

        let ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        let mut attempts = 0usize;
        while attempts < ids.len() {
            attempts += 1;
            let Some(pick) = self.history_pin_cursor.pick_next(&ids) else {
                break;
            };
            let hist_id = pick.id.clone();
            let seq = self.quick_pin_seq.fetch_add(1, Ordering::Relaxed);
            let pin_id = make_valid_pin_id("quick", seq);
            let services = self.services.clone();
            let (cur_x, cur_y) = cursor_screen_pos();
            let area = monitor_work_area_at(cur_x, cur_y);
            let pin_res = cx
                .background_executor()
                .spawn(async move {
                    let bytes = services.storage.history.image(&hist_id)?;
                    let image = image::load_from_memory(&bytes)
                        .map_err(|e| format!("解码历史截图失败：{e}"))?;
                    let w = image.width().clamp(32, (area.width().max(64) as u32).min(960));
                    let h = image
                        .height()
                        .clamp(32, (area.height().max(64) as u32).min(720));
                    let cascade = ((pick.index % 8) as i32) * 24;
                    let x = (area.left + 80 + cascade)
                        .clamp(area.left, (area.right - w as i32).max(area.left));
                    let y = (area.top + 80 + cascade)
                        .clamp(area.top, (area.bottom - h as i32).max(area.top));
                    let geom = platform_win32::pin::pin_geometry::PinWindowGeometry {
                        x,
                        y,
                        width: w,
                        height: h,
                        scale: 1.0,
                        sequence: seq,
                    };
                    services.pins.create(
                        pin_id.clone(),
                        Arc::from(bytes),
                        geom,
                        platform_win32::pin::pin_runtime::PinOptions::default(),
                    )?;
                    Ok::<(String, u32, u32), String>((pin_id, w, h))
                })
                .await;

            match pin_res {
                Ok((pin_id, w, h)) => {
                    record_log(
                        &self.services.storage,
                        &self.services.live,
                        LogLevel::Info,
                        LogSource::Screenshot,
                        &format!(
                            "Ctrl+2 快速贴图成功：history_id={}，pin_id={pin_id}，游标={}/{}（回绕={}），尺寸={w}×{h}",
                            pick.id,
                            pick.index + 1,
                            pick.total,
                            pick.wrapped
                        ),
                    );
                    if pick.wrapped {
                        self.deliver_user_notice(
                            UserNoticeLevel::Info,
                            format!("已循环回到最新截图（1/{}）", pick.total),
                            cx,
                        );
                    }
                    return;
                }
                Err(err) => {
                    record_log(
                        &self.services.storage,
                        &self.services.live,
                        LogLevel::Warn,
                        LogSource::Screenshot,
                        &format!(
                            "Ctrl+2 快速贴图跳过不可用历史项 {}（{}/{}）：{err}",
                            pick.id,
                            pick.index + 1,
                            pick.total
                        ),
                    );
                }
            }
        }

        self.deliver_user_notice(
            UserNoticeLevel::Error,
            "历史截图文件缺失或创建贴图失败，请查看运行日志".into(),
            cx,
        );
    }

    fn focus_active_recording(&self, cx: &mut AsyncApp) -> bool {
        let Some((handle, entity)) = &self.capsule_window else {
            return false;
        };
        let active_hwnd = cx.update(|cx| {
            handle
                .update(cx, |_, window, cx| {
                    if !entity.read(cx).active_session() {
                        return None;
                    }
                    Some(extract_hwnd(window))
                })
                .ok()
                .flatten()
        });
        let Some(hwnd_opt) = active_hwnd else {
            return false;
        };
        if let Some(hwnd) = hwnd_opt {
            if let Err(err) = bring_to_front(hwnd) {
                tracing::warn!("前置录屏胶囊失败：{err}");
            }
        }
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                window.push_notification(
                    Notification::info("已有录屏会话，请先完成或取消当前会话"),
                    cx,
                );
            });
        });
        true
    }

    fn deliver_user_notice(&self, level: UserNoticeLevel, message: String, cx: &mut AsyncApp) {
        let log_level = match level {
            UserNoticeLevel::Info => LogLevel::Info,
            UserNoticeLevel::Warning => LogLevel::Warn,
            UserNoticeLevel::Error => LogLevel::Error,
        };
        record_log(
            &self.services.storage,
            &self.services.live,
            log_level,
            LogSource::Application,
            &message,
        );
        let delivered_in_main = self
            .main_window
            .as_ref()
            .is_some_and(|(handle, _)| {
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            if !window.is_visible() {
                                return false;
                            }
                            let notice = match level {
                                UserNoticeLevel::Info => Notification::info(message.clone()),
                                UserNoticeLevel::Warning => Notification::warning(message.clone()),
                                UserNoticeLevel::Error => Notification::error(message.clone()),
                            };
                            window.push_notification(notice, cx);
                            true
                        })
                        .unwrap_or(false)
                })
            });
        if !delivered_in_main {
            let _shown = platform_win32::tray::show_balloon(
                "DockMapper",
                &message,
                matches!(level, UserNoticeLevel::Error),
            );
        }
    }

    async fn open_record_capsule(&mut self, req: RecordLaunchRequest, cx: &mut AsyncApp) {
        if self.focus_active_recording(cx) {
            return;
        }
        if let Some((prev, _)) = self.capsule_window.take() {
            cx.update(|cx| {
                if let Err(err) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("旧录屏结果窗口已关闭：{err}");
                }
            });
        }

        let aligned = req.crop.aligned_even();
        let center_x = req
            .monitor
            .x
            .saturating_add((aligned.x + aligned.width / 2) as i32);
        let center_y = req
            .monitor
            .y
            .saturating_add((aligned.y + aligned.height / 2) as i32);
        let area = monitor_work_area_at(center_x, center_y);
        let (pos_x, pos_y, phys_w, phys_h) = compute_record_capsule_rect(
            req.monitor,
            aligned,
            RECORD_CAPSULE_LOGICAL_WIDTH,
            RECORD_CAPSULE_LOGICAL_HEIGHT,
            area,
        );
        let services = self.services.clone();
        // 在 cx.update 持有 App 可变借用之前于主线程创建 Win32 预览红框，
        // 彻底避免 CreateWindowExW / ShowWindow / 消息泵重入 GPUI 窗口触发 RefCell already borrowed。
        let aligned_req = RecordLaunchRequest {
            crop: aligned,
            ..req
        };
        let preview_border = RecordCapsuleView::create_preview_border(&aligned_req);

        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(
                None,
                size(
                    px(RECORD_CAPSULE_LOGICAL_WIDTH),
                    px(RECORD_CAPSULE_LOGICAL_HEIGHT),
                ),
                cx,
            );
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
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                let entity = cx.new(|cx| {
                    RecordCapsuleView::new(aligned_req, preview_border, services, window, cx)
                });
                let weak = entity.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |view, cx| {
                        if view.can_close() {
                            true
                        } else {
                            window.push_notification(
                                Notification::warning("请先停止录屏并等待保存完成"),
                                cx,
                            );
                            false
                        }
                    })
                    .unwrap_or(true)
                });
                entity
            })
        });

        match open_task.await {
            Ok((handle, entity)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    if let Err(err) =
                        position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, true)
                    {
                        tracing::warn!("设置录屏胶囊位置/防捕获样式失败：{err}");
                    }
                }
                self.capsule_window = Some((handle, entity));
            }
            Err(err) => {
                tracing::error!("等待录屏控制胶囊打开失败：{err}");
            }
        }
    }

    async fn open_quick_paste_popup(&mut self, use_tray_origin: bool, cx: &mut AsyncApp) {
        // 先记录唤起前的前台窗口句柄；若从托盘菜单唤起或前台仍是托盘浮窗本身，则回退到打开托盘前的业务窗口。
        let mut current_fg = QuickPaste::default();
        current_fg.remember_target();
        let tray_hwnd = self.tray_menu_hwnd.take();
        let tray_origin = self.tray_origin_target.take();
        let target = if (use_tray_origin
            || (tray_hwnd.is_some() && current_fg.target_hwnd() == tray_hwnd))
            && tray_origin.as_ref().is_some_and(|t| t.has_target())
        {
            tray_origin.unwrap_or_else(|| Arc::new(current_fg))
        } else {
            Arc::new(current_fg)
        };

        if let Some(prev) = self.quick_paste_window.take() {
            cx.update(|cx| {
                if let Err(e) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧 Quick Paste 浮窗忽略：{e}");
                }
            });
        }

        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let logical_w = 460.0_f32;
        let logical_h = 440.0_f32;
        let phys_w = (logical_w * area.scale_factor).round() as i32;
        let phys_h = (logical_h * area.scale_factor).round() as i32;
        let (pos_x, pos_y, phys_w, phys_h) =
            clamp_popup_rect(cur_x - phys_w / 2, cur_y - 40, phys_w, phys_h, area);

        let services = self.services.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(None, size(px(logical_w), px(logical_h)), cx);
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
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                cx.new(|cx| QuickPastePopup::new(services, target, window, cx))
            })
        });

        match open_task.await {
            Ok((handle, _)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    if let Err(err) =
                        position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, false)
                    {
                        tracing::warn!("设置 Quick Paste 浮窗位置/样式失败：{err}");
                    }
                }
                self.quick_paste_window = Some(handle);
            }
            Err(err) => {
                tracing::error!("打开 Quick Paste 浮窗失败：{err}");
            }
        }
    }

    async fn open_tray_menu_popup(&mut self, screen_x: i32, screen_y: i32, cx: &mut AsyncApp) {
        // 在打开托盘菜单前先记录当前业务前台窗口，避免从托盘打开 Quick Paste 时误把托盘浮窗当成目标窗口。
        let mut origin = QuickPaste::default();
        origin.remember_target();
        if origin.has_target() && origin.target_hwnd() != self.tray_menu_hwnd {
            self.tray_origin_target = Some(Arc::new(origin));
        }

        if let Some(prev) = self.tray_menu_window.take() {
            cx.update(|cx| {
                if let Err(e) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧托盘菜单浮窗忽略：{e}");
                }
            });
        }

        let font_scale = cx.update(|cx| (f32::from(cx.theme().font_size) / 16.0).clamp(0.85, 1.75));
        let (logical_w, logical_h) = TrayMenuPopup::logical_size_for_scale(font_scale);
        let area = monitor_work_area_at(screen_x, screen_y);
        let phys_w = (logical_w * area.scale_factor).round() as i32;
        let phys_h = (logical_h * area.scale_factor).round() as i32;
        let (pos_x, pos_y, phys_w, phys_h) =
            clamp_popup_rect(screen_x, screen_y, phys_w, phys_h, area);

        let services = self.services.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(logical_w), px(logical_h)));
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
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                cx.new(|cx| TrayMenuPopup::new(services, window, cx))
            })
        });

        match open_task.await {
            Ok((handle, _)) => {
                let hwnd = opened_hwnd.lock().ok().and_then(|g| *g);
                if let Some(hwnd) = hwnd {
                    if let Err(err) =
                        position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, false)
                    {
                        tracing::warn!("设置托盘弹出菜单样式/位置失败：{err}");
                    }
                }
                self.tray_menu_window = Some(handle);
                self.tray_menu_hwnd = hwnd;
            }
            Err(err) => {
                tracing::error!("打开托盘弹出菜单浮窗失败：{err}");
            }
        }
    }
}

/// 订阅底层 `EventBus`，把热键、托盘、遥测、剪贴板与原生贴图事件桥接到 `WindowRouter` 与 `LiveStateHub`。
pub fn spawn_event_bridge(
    events: EventBus,
    cmd_tx: async_channel::Sender<RouterCommand>,
    services: AppServices,
    taskbar_widget: Arc<Mutex<Option<TaskbarWidgetService>>>,
    runtime: Arc<tokio::runtime::Runtime>,
) {
    let mut rx = events.subscribe();
    runtime.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(AppEvent::HotkeyScreenshot) => {
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Info,
                        LogSource::Screenshot,
                        "收到全局截图热键事件，准备呼出极速截图窗口",
                    );
                    send_router(
                        &cmd_tx,
                        RouterCommand::TriggerCapture(CaptureIntent::Normal),
                    );
                }
                Ok(AppEvent::HotkeyQuickPin) => {
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Info,
                        LogSource::Screenshot,
                        "收到全局快速贴图热键事件（Ctrl+2）",
                    );
                    send_router(&cmd_tx, RouterCommand::TriggerQuickPin);
                }
                Ok(AppEvent::HotkeyQuickPaste) => {
                    send_router(
                        &cmd_tx,
                        RouterCommand::OpenQuickPaste {
                            use_tray_origin: false,
                        },
                    );
                }
                Ok(AppEvent::TrayToggleMainWindow) => {
                    send_router(&cmd_tx, RouterCommand::ToggleMainWindow);
                }
                Ok(AppEvent::TrayOpenStudio) => {
                    send_router(&cmd_tx, RouterCommand::OpenStudio);
                }
                Ok(AppEvent::TrayMenuRequested { screen_x, screen_y }) => {
                    send_router(&cmd_tx, RouterCommand::OpenTrayMenu { screen_x, screen_y });
                }
                Ok(AppEvent::TaskbarWidgetVisibilityChanged { visible, reason }) => {
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Info,
                        LogSource::Monitor,
                        &format!(
                            "任务栏挂件状态变更：visible={visible}，reason={reason}"
                        ),
                    );
                }
                Ok(AppEvent::TrayQuit) => {
                    send_router(&cmd_tx, RouterCommand::Quit);
                }
                Ok(AppEvent::TelemetrySample(point)) => {
                    if let Ok(guard) = taskbar_widget.lock() {
                        if let Some(svc) = guard.as_ref() {
                            svc.update_telemetry(point.clone());
                        }
                    }
                    services.live.push_telemetry(point);
                }
                Ok(AppEvent::ClipboardCaptured { .. }) => {
                    services.live.bump_clipboard();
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
                    let cfg = services.settings.load_settings();
                    let dir = cfg.save_directory;
                    let pattern = cfg.file_naming_pattern;
                    std::thread::spawn(move || {
                        let path = match storage::config::ensure_unique_output_path(&dir, pattern, "png") {
                            Ok(p) => p,
                            Err(err) => {
                                native_pin::show_toast(&pin_id, format!("保存失败：{err}"));
                                return;
                            }
                        };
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
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Error,
                        LogSource::Application,
                        &format!("[{service}] {message}"),
                    );
                }
                Ok(AppEvent::DiagnosticLog { service, message }) => {
                    tracing::info!(service, %message, "后台服务诊断日志");
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Info,
                        LogSource::Application,
                        &format!("[{service}] {message}"),
                    );
                }
                Ok(AppEvent::ClipboardChanged { .. } | AppEvent::KeyMappingChanged) => {}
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
