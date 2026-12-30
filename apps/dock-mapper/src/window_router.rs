use crate::services_impl::record_log;
use app_ui::capture_shell::{CaptureIntent, CaptureShell};
use app_ui::custom_capture_popup::{
    COUNTDOWN_HUD_HEIGHT, COUNTDOWN_HUD_WIDTH, CUSTOM_CAPTURE_POPUP_HEIGHT,
    CUSTOM_CAPTURE_POPUP_WIDTH, CountdownHudPopup, CustomCapturePopup,
};
use app_ui::long_capture_window::{
    LONG_CAPTURE_PANEL_HEIGHT, LONG_CAPTURE_PANEL_WIDTH, LongCaptureView,
    compute_long_capture_window_rect,
};
use app_ui::main_shell::MainShell;
use app_ui::pin_group_popup::{
    PIN_GROUP_POPUP_HEIGHT, PIN_GROUP_POPUP_WIDTH, PinGroupSwitcherPopup,
};
use app_ui::quick_paste_popup::QuickPastePopup;
use app_ui::record_capsule::{
    RECORD_CAPSULE_LOGICAL_HEIGHT, RECORD_CAPSULE_LOGICAL_WIDTH, RecordCapsuleView,
    compute_record_capsule_rect,
};
use app_ui::services::{
    AppServices, HistoryPinCursor, HostRouter, LongCaptureLaunchRequest, RecordLaunchRequest,
    SmartQuickPinChoice, SmartQuickPinTracker, UserNoticeLevel, make_valid_pin_id,
};
use app_ui::tray_menu_popup::TrayMenuPopup;
use core_session::CoreSession;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::{
    TitleBar, WindowExt as _,
    notification::Notification,
};
use gpui_kit::gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, Window,
    WindowBounds, WindowKind, WindowOptions, point, px, size,
};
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
    monitor_work_area_at, position_tool_window, set_window_icon, trim_process_working_set,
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
    CountdownElapsed {
        params: storage::capture_presets::CustomCaptureParams,
        cancelled: Arc<AtomicBool>,
    },
    OpenCustomCapture,
    TriggerCustomCapture {
        params: storage::capture_presets::CustomCaptureParams,
        delay_ms: u32,
    },
    CaptureWindowClosed,
    TriggerQuickPin,
    RestoreClosedPin,
    OpenPinGroups {
        cycle_next: bool,
    },
    SwitchPinGroup(String),
    ToggleAllPinPassthrough,
    StartRegionRecording(RecordLaunchRequest),
    StartLongCapture(LongCaptureLaunchRequest),
    OpenQuickPaste {
        use_tray_origin: bool,
    },
    OpenTrayMenu {
        screen_x: i32,
        screen_y: i32,
    },
    ShowSaveToast {
        title: String,
        path: PathBuf,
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

    fn start_long_capture(&self, req: LongCaptureLaunchRequest) {
        self.send(RouterCommand::StartLongCapture(req));
    }

    fn trigger_screenshot(&self) {
        self.send(RouterCommand::TriggerCapture(CaptureIntent::Normal));
    }

    fn open_custom_capture(&self) {
        self.send(RouterCommand::OpenCustomCapture);
    }

    fn trigger_custom_capture(
        &self,
        params: storage::capture_presets::CustomCaptureParams,
        delay_ms: u32,
    ) {
        self.send(RouterCommand::TriggerCustomCapture { params, delay_ms });
    }

    fn trigger_quick_pin(&self) {
        self.send(RouterCommand::TriggerQuickPin);
    }

    fn restore_closed_pin(&self) {
        self.send(RouterCommand::RestoreClosedPin);
    }

    fn open_pin_groups(&self) {
        self.send(RouterCommand::OpenPinGroups { cycle_next: false });
    }

    fn switch_pin_group(&self, group_id: String) {
        self.send(RouterCommand::SwitchPinGroup(group_id));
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

    fn show_save_toast(&self, title: String, path: PathBuf) {
        self.send(RouterCommand::ShowSaveToast { title, path });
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
    appearance: &storage::config::AppearanceOverrides,
    cx: &mut App,
) {
    app_ui::themes::apply_appearance(
        theme_mode, light_theme_name, dark_theme_name, ui_font, appearance, cx,
    );
    let is_dark = cx.theme().mode.is_dark();
    let [r, g, b, _] = u32::from(cx.theme().primary.to_rgb()).to_be_bytes();
    platform_win32::pin::native_pin::set_pin_toolbar_style(
        f32::from(cx.theme().radius) as u8, [r, g, b],
    );
    platform_win32::pin::native_pin::set_pin_menu_dark_mode(is_dark);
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
    custom_capture_window: Option<AnyWindowHandle>,
    pin_group_window: Option<AnyWindowHandle>,
    countdown_cancel: Option<Arc<AtomicBool>>,
    capsule_window: Option<(AnyWindowHandle, Entity<RecordCapsuleView>)>,
    long_capture_window: Option<AnyWindowHandle>,
    quick_paste_window: Option<AnyWindowHandle>,
    tray_menu_window: Option<AnyWindowHandle>,
    tray_menu_hwnd: Option<isize>,
    save_toast_window: Option<AnyWindowHandle>,
    tray_origin_target: Option<Arc<QuickPaste>>,
    capture_generation: AtomicU64,
    history_pin_cursor: HistoryPinCursor,
    smart_pin_tracker: SmartQuickPinTracker,
    pinned_sequence: u32,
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
            custom_capture_window: None,
            pin_group_window: None,
            countdown_cancel: None,
            capsule_window: None,
            long_capture_window: None,
            quick_paste_window: None,
            tray_menu_window: None,
            tray_menu_hwnd: None,
            save_toast_window: None,
            tray_origin_target: None,
            capture_generation: AtomicU64::new(1),
            history_pin_cursor: HistoryPinCursor::default(),
            smart_pin_tracker: SmartQuickPinTracker::default(),
            pinned_sequence: 0,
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
                RouterCommand::CountdownElapsed { params, cancelled } => {
                    if take_active_countdown(&mut self.countdown_cancel, &cancelled) {
                        self.open_capture_overlay(CaptureIntent::Custom(params), cx).await;
                    }
                }
                RouterCommand::OpenCustomCapture => {
                    self.open_custom_capture_popup(cx).await;
                }
                RouterCommand::TriggerCustomCapture { params, delay_ms } => {
                    self.trigger_custom_capture_flow(params, delay_ms, cx).await;
                }
                RouterCommand::CaptureWindowClosed => {
                    self.capture_window = None;
                    self.set_taskbar_widget_capture_suspended(false);
                    if let Ok(mut mgr) = shared_capture_manager().lock() {
                        mgr.clear();
                    }
                    if self.main_hidden_for_capture {
                        self.main_hidden_for_capture = false;
                        self.restore_main_window_if_alive(cx);
                    }
                    trim_process_working_set();
                }
                RouterCommand::TriggerQuickPin => {
                    self.trigger_quick_pin_from_history(cx).await;
                }
                RouterCommand::RestoreClosedPin => {
                    self.restore_closed_pin_from_archive(cx).await;
                }
                RouterCommand::OpenPinGroups { cycle_next } => {
                    self.open_pin_groups_popup(cycle_next, cx).await;
                }
                RouterCommand::SwitchPinGroup(group_id) => {
                    self.switch_active_pin_group(group_id, cx).await;
                }
                RouterCommand::ToggleAllPinPassthrough => {
                    native_pin::toggle_all_passthrough();
                }
                RouterCommand::StartRegionRecording(req) => {
                    self.main_hidden_for_capture = false;
                    self.set_taskbar_widget_capture_suspended(false);
                    self.open_record_capsule(req, cx).await;
                }
                RouterCommand::StartLongCapture(req) => {
                    self.main_hidden_for_capture = false;
                    self.set_taskbar_widget_capture_suspended(false);
                    self.open_long_capture_window(req, cx).await;
                }
                RouterCommand::OpenQuickPaste { use_tray_origin } => {
                    self.open_quick_paste_popup(use_tray_origin, cx).await;
                }
                RouterCommand::OpenTrayMenu { screen_x, screen_y } => {
                    self.open_tray_menu_popup(screen_x, screen_y, cx).await;
                }
                RouterCommand::ShowSaveToast { title, path } => {
                    self.open_save_toast_window(title, path, cx).await;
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
                            &self.services.settings.load_settings().appearance,
                            cx,
                        );
                    });
                }
                RouterCommand::NotifyUser { level, message } => {
                    self.deliver_user_notice(level, message, cx);
                }
                RouterCommand::Quit | RouterCommand::QuitConfirmed => {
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
        if let Some(cancel) = self.countdown_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let handles = [
            self.capture_window.take(),
            self.custom_capture_window.take(),
            self.pin_group_window.take(),
            self.capsule_window.take().map(|(handle, _)| handle),

            self.long_capture_window.take(),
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
        if let Some((handle, entity)) = self.main_window.clone() {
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
                    cx.update(|cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            entity.update(cx, |shell, cx| {
                                shell.release_background_resources(window, cx);
                            });
                        });
                    });
                    if let Err(err) = hide_window(hwnd) {
                        tracing::warn!("托盘左键隐藏主窗口失败：{err}");
                    } else {
                        platform_win32::capture::clipboard::invalidate_recent(0);
                        self.services.storage.database.shrink_memory();
                        trim_process_working_set();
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
            let existing_hwnd =
                cx.update(|cx| handle.update(cx, |_, window, _| extract_hwnd(window)).ok());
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
                    .observe_window_appearance(move |_, cx| {
                        let saved = appearance_settings.load_settings();
                        if saved.theme_mode == "system" {
                            apply_theme_and_font_to_app(
                                &saved.theme_mode,
                                &saved.light_theme_name,
                                &saved.dark_theme_name,
                                &saved.ui_font,
                                &saved.appearance,
                                cx,
                            );
                        }
                    })
                    .detach();
                // 关闭主窗口时若开启“最小化到托盘”且未触发退出，仅隐藏 HWND，后台热键/剪贴板/托盘继续常驻。
                let min_flag = minimize_flag.clone();
                let quit_flag = quitting_flag.clone();
                let router_close = router_for_close.clone();
                let storage_for_close = services.storage.clone();
                let shell_entity_slot: Arc<Mutex<Option<Entity<MainShell>>>> =
                    Arc::new(Mutex::new(None));
                let shell_for_close = shell_entity_slot.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    if !quit_flag.load(Ordering::Acquire) && min_flag.load(Ordering::Acquire) {
                        if let Some(hwnd) = extract_hwnd(window) {
                            if let Ok(guard) = shell_for_close.lock() {
                                if let Some(shell) = guard.as_ref() {
                                    shell.update(cx, |s, cx| {
                                        s.release_background_resources(window, cx);
                                    });
                                }
                            }
                            let storage_trim = storage_for_close.clone();
                            // 延后到下一个 UI tick（App 借用已释放）执行 ShowWindow(SW_HIDE)，防止同步 WndProc 重入。
                            cx.foreground_executor()
                                .spawn(async move {
                                    if let Err(err) = hide_window(hwnd) {
                                        tracing::warn!("最小化主窗口到托盘失败：{err}");
                                    } else {
                                        platform_win32::capture::clipboard::invalidate_recent(0);
                                        storage_trim.database.shrink_memory();
                                        trim_process_working_set();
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

                let shell_entity = cx.new(|cx| {
                    let mut shell = MainShell::new(services, window, cx);
                    if let Some(f) = action {
                        f(&mut shell, window, cx);
                    }
                    shell
                });
                if let Ok(mut guard) = shell_entity_slot.lock() {
                    *guard = Some(shell_entity.clone());
                }
                shell_entity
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
        let hide_main_on_capture = self
            .services
            .settings
            .load_settings()
            .capture_behavior
            .hide_main_window_on_capture;
        let hide_pet_on_capture = self
            .services
            .desktop_pet
            .snapshot()
            .map(|s| s.config.hide_on_capture)
            .unwrap_or(false);
        let cat_pause = if hide_pet_on_capture {
            match self.services.desktop_pet.suspend("截图与取色") {
                Ok(token) => token,
                Err(err) => {
                    self.deliver_user_notice(
                        UserNoticeLevel::Error,
                        format!("无法暂停桌面宠物：{err}"),
                        cx,
                    );
                    return;
                }
            }
        } else {
            platform_win32::desktop_pet::Suspension::inactive()
        };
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
        if hide_main_on_capture {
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
        }
        // 截图前先记录业务前台窗口（供 S08 复制后自动粘贴到原焦点使用）。
        let mut prev_fg = QuickPaste::default();
        prev_fg.remember_target();
        let prev_foreground = prev_fg.has_target().then(|| Arc::new(prev_fg));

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
        let monitors = raw.monitors;
        let captured_cursor = raw.cursor;
        let backend = raw.backend;
        let t_session = std::time::Instant::now();
        let (session, raw_source) =
            match canvas_bridge::fast_capture_session_from_bgra(raw.frame, scale) {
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
        let multi_monitor = monitors.len() > 1;
        let open_task = cx.update(|cx| {
            // 单屏精准匹配目标显示器 DisplayId 继承真实 DPI；多屏使用虚拟桌面完整物理覆盖。
            let target_display = if multi_monitor {
                None
            } else {
                cx.displays().into_iter().min_by(|a, b| {
                    let ab = a.bounds();
                    let bb = b.bounds();
                    let da = (f32::from(ab.origin.x) - screen.bounds.x as f32).abs()
                        + (f32::from(ab.origin.y) - screen.bounds.y as f32).abs()
                        + (f32::from(ab.size.width) - screen.bounds.width as f32).abs();
                    let db = (f32::from(bb.origin.x) - screen.bounds.x as f32).abs()
                        + (f32::from(bb.origin.y) - screen.bounds.y as f32).abs()
                        + (f32::from(bb.size.width) - screen.bounds.width as f32).abs();
                    da.total_cmp(&db)
                })
            };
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
                let cap_hwnd = extract_hwnd(window);
                if let Some(hwnd) = cap_hwnd {
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(hwnd);
                    }
                }
                cx.new(|cx| {
                    let close_tx = close_tx.clone();
                    cx.on_release(move |_: &mut CaptureShell, _| {
                        drop(cat_pause);
                        let _ = close_tx.try_send(RouterCommand::CaptureWindowClosed);
                    })
                    .detach();
                    CaptureShell::new(
                        services,
                        session,
                        raw_source,
                        screen,
                        monitors,
                        captured_cursor,
                        prev_foreground,
                        cap_hwnd,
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
        let sequence = platform_win32::clipboard::listener::current_clipboard_sequence();
        let clip_probe = if sequence != 0 && sequence == self.pinned_sequence {
            None
        } else {
            let result = cx
                .background_executor()
                .spawn(async move {
                    platform_win32::capture::clipboard::read_clipboard_snapshot().map(
                        |(sequence, payload, cached)| {
                            payload.map(|payload| {
                                // 本进程刚复制的选区按写入序列去重，避免再次遍历整张图。
                                let hash = (!cached).then(|| {
                                    platform_win32::capture::clipboard::compute_clipboard_payload_hash(&payload)
                                });
                                (payload, hash, sequence)
                            })
                        },
                    )
                })
                .await;
            match result {
                Ok(probe) => probe,
                Err(err) => {
                    self.deliver_user_notice(UserNoticeLevel::Error, err, cx);
                    return;
                }
            }
        };

        if let Some((payload, hash, sequence)) = clip_probe {
            if hash.is_none()
                || matches!(
                    self.smart_pin_tracker.decide(hash),
                    SmartQuickPinChoice::PinClipboard(_)
                )
            {
                let seq = self.quick_pin_seq.fetch_add(1, Ordering::Relaxed);
                let pin_id = make_valid_pin_id("clip", seq);
                let services = self.services.clone();
                let kind_label = match &payload {
                    platform_win32::capture::clipboard::SystemClipboardPayload::Files(paths) => {
                        if paths.len() == 1 {
                            "剪贴板文件/动图"
                        } else {
                            "剪贴板文件列表"
                        }
                    }
                    platform_win32::capture::clipboard::SystemClipboardPayload::Image {
                        ..
                    } => "剪贴板图片",
                    platform_win32::capture::clipboard::SystemClipboardPayload::Text { .. } => {
                        "剪贴板文本/颜色"
                    }
                };
                let pin_res = cx
                    .background_executor()
                    .spawn(async move {
                        let scale = area.scale_factor.clamp(1.0, 2.5);
                        let max_w = (area.width().max(64) as u32).min(1280);
                        let max_h = (area.height().max(64) as u32).min(960);
                        let mut extra_notice: Option<String> = None;
                        let mut source_image = None;

                        let (png_bytes, w, h, kind_data, detail_label): (
                            Vec<u8>,
                            u32,
                            u32,
                            native_pin::PinKindData,
                            &'static str,
                        ) = match payload {
                            platform_win32::capture::clipboard::SystemClipboardPayload::Files(
                                paths,
                            ) => {
                                // 单文件优先检测动图（GIF / APNG / 动态 WebP，P14）与静态图片，其余走文件贴图（P13）
                                let single_animated = if paths.len() == 1 {
                                    platform_win32::pin::animated_pin::try_decode_animated_file(
                                        &paths[0],
                                    )
                                    .ok()
                                    .flatten()
                                } else {
                                    None
                                };
                                if let Some(seq_anim) = single_animated {
                                    let mut first_buf = std::io::Cursor::new(Vec::new());
                                    seq_anim.frames[0]
                                        .rgba
                                        .write_to(&mut first_buf, image::ImageFormat::Png)
                                        .map_err(|e| format!("编码动图首帧 PNG 失败：{e}"))?;
                                    let first_png = first_buf.into_inner();
                                    let w = seq_anim.width.clamp(32, max_w);
                                    let h = seq_anim.height.clamp(32, max_h);
                                    (
                                        first_png,
                                        w,
                                        h,
                                        native_pin::PinKindData::Animated(seq_anim),
                                        "动态图贴图",
                                    )
                                } else {
                                    let single_static_img = if paths.len() == 1 {
                                        let ext = paths[0]
                                            .extension()
                                            .and_then(|s| s.to_str())
                                            .map(|s| s.to_ascii_lowercase())
                                            .unwrap_or_default();
                                        if matches!(
                                            ext.as_str(),
                                            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "ico"
                                        ) {
                                            image::open(&paths[0]).ok()
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };
                                    if let Some(img) = single_static_img {
                                        let rgba = img.to_rgba8();
                                        let mut buf = std::io::Cursor::new(Vec::new());
                                        rgba.write_to(&mut buf, image::ImageFormat::Png)
                                            .map_err(|e| format!("编码文件图片失败：{e}"))?;
                                        let w = rgba.width().clamp(32, max_w);
                                        let h = rgba.height().clamp(32, max_h);
                                        (
                                            buf.into_inner(),
                                            w,
                                            h,
                                            native_pin::PinKindData::Image,
                                            "单图文件贴图",
                                        )
                                    } else {
                                        let screen_h_logical =
                                            ((area.height().max(480) as f32) / scale).round()
                                                as u32;
                                        let (png, lw, lh, meta) =
                                            platform_win32::pin::file_card::render_file_card_png(
                                                &paths,
                                                is_dark,
                                                scale,
                                                screen_h_logical,
                                            )?;
                                        let pw = ((lw as f32) * scale).round() as u32;
                                        let ph = ((lh as f32) * scale).round() as u32;
                                        (
                                            png,
                                            pw.clamp(64, max_w),
                                            ph.clamp(48, max_h),
                                            native_pin::PinKindData::Files(meta),
                                            "文件卡片贴图",
                                        )
                                    }
                                }
                            }
                            platform_win32::capture::clipboard::SystemClipboardPayload::Image {
                                width,
                                height,
                                rgba,
                            } => {
                                let img = image::RgbaImage::from_raw(width, height, rgba)
                                    .ok_or_else(|| "剪贴板图片像素长度无效".to_string())?;
                                source_image = Some(img);
                                let w = width.clamp(32, max_w);
                                let h = height.clamp(32, max_h);
                                (
                                    Vec::new(),
                                    w,
                                    h,
                                    native_pin::PinKindData::Image,
                                    "剪贴板图片",
                                )
                            }
                            platform_win32::capture::clipboard::SystemClipboardPayload::Text {
                                plain,
                                html,
                            } => {
                                // P11：单行有效颜色值优先渲染为颜色贴图卡片
                                let trimmed = plain.trim();
                                let parsed_color = if !trimmed.contains('\n')
                                    && !trimmed.contains('\r')
                                    && trimmed.len() <= 64
                                {
                                    storage::color_format::parse_color_text(trimmed)
                                } else {
                                    None
                                };
                                if let Some(rgba) = parsed_color {
                                    let meta = platform_win32::pin::color_card::ColorPinMeta {
                                        rgba,
                                        raw_text: trimmed.to_string(),
                                    };
                                    let (png, lw, lh) =
                                        platform_win32::pin::color_card::render_color_card_png(
                                            &meta, is_dark, scale,
                                        )?;
                                    let pw = ((lw as f32) * scale).round() as u32;
                                    let ph = ((lh as f32) * scale).round() as u32;
                                    (
                                        png,
                                        pw.clamp(64, max_w),
                                        ph.clamp(48, max_h),
                                        native_pin::PinKindData::Color(meta),
                                        "颜色贴图",
                                    )
                                } else {
                                    // P12：交互式文本/富文本贴图（支持 CF_HTML、F 切格式、划选与完整原文复制）
                                    if plain.chars().count()
                                        > platform_win32::pin::text_card::TEXT_CARD_WARN_CHARS
                                    {
                                        extra_notice = Some(
                                            "长文本已按预览尺寸贴出（Ctrl+Shift+C 可复制完整原文）"
                                                .into(),
                                        );
                                    }
                                    let meta = platform_win32::pin::text_card::TextPinMeta {
                                        plain,
                                        html: html.clone(),
                                        use_html: html.is_some(),
                                        dark: is_dark,
                                        scale_factor: scale,
                                    };
                                    let (png, lw, lh, initial_blocks) =
                                        platform_win32::pin::text_card::render_interactive_text_card(
                                            &meta,
                                        )?;
                                    let pw = ((lw as f32) * scale).round() as u32;
                                    let ph = ((lh as f32) * scale).round() as u32;
                                    let label = if meta.use_html {
                                        "富文本贴图"
                                    } else {
                                        "文本贴图"
                                    };
                                    (
                                        png,
                                        pw.clamp(64, max_w),
                                        ph.clamp(48, max_h),
                                        native_pin::PinKindData::RichText {
                                            meta,
                                            initial_blocks,
                                        },
                                        label,
                                    )
                                }
                            }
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
                        let default_opts = platform_win32::pin::pin_runtime::PinOptions::for_new_pin();
                        if let Some(image) = source_image {
                            services.pins.create_rgba(pin_id.clone(), image, geom, default_opts)?;
                        } else {
                            services.pins.create_with_kind(
                                pin_id.clone(), Arc::from(png_bytes), geom, default_opts, kind_data,
                            )?;
                        }
                        Ok::<(String, u32, u32, &'static str, Option<String>), String>((
                            pin_id,
                            w,
                            h,
                            detail_label,
                            extra_notice,
                        ))
                    })
                    .await;

                match pin_res {
                    Ok((pin_id, w, h, detail_label, extra_notice)) => {
                        if let Some(hash) = hash {
                            self.smart_pin_tracker.mark_clipboard_pinned(hash);
                        } else {
                            self.smart_pin_tracker = SmartQuickPinTracker::default();
                        }
                        self.pinned_sequence = sequence;
                        record_log(
                            &self.services.storage,
                            &self.services.live,
                            LogLevel::Info,
                            LogSource::Screenshot,
                            &format!(
                                "Ctrl+2 智能贴图成功（{detail_label}）：pin_id={pin_id}，剪贴板序列={sequence}，尺寸={w}×{h}"
                            ),
                        );
                        if let Some(msg) = extra_notice {
                            self.deliver_user_notice(UserNoticeLevel::Info, msg, cx);
                        }
                        return;
                    }
                    Err(err) => {
                        record_log(
                            &self.services.storage,
                            &self.services.live,
                            LogLevel::Warn,
                            LogSource::Screenshot,
                            &format!("Ctrl+2 贴出{kind_label}失败：{err}"),
                        );
                        self.deliver_user_notice(UserNoticeLevel::Error, err, cx);
                        return;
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
                        platform_win32::pin::pin_runtime::PinOptions::for_new_pin(),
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
        let hide_pet_on_capture = self
            .services
            .desktop_pet
            .snapshot()
            .map(|s| s.config.hide_on_capture)
            .unwrap_or(false);
        let cat_pause = if hide_pet_on_capture {
            match self.services.desktop_pet.suspend("区域录屏") {
                Ok(token) => token,
                Err(err) => {
                    self.deliver_user_notice(
                        UserNoticeLevel::Error,
                        format!("无法暂停桌面宠物：{err}"),
                        cx,
                    );
                    return;
                }
            }
        } else {
            platform_win32::desktop_pet::Suspension::inactive()
        };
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
                let hwnd = extract_hwnd(window);
                if let Some(h) = hwnd {
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(h);
                    }
                }
                let entity = cx.new(|cx| {
                    RecordCapsuleView::new(aligned_req, hwnd, preview_border, cat_pause, services, window, cx)
                });
                let weak = entity.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |view, cx| {
                        if view.can_close() {
                            view.cancel_preparation();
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

    async fn open_save_toast_window(&mut self, title: String, path: PathBuf, cx: &mut AsyncApp) {
        if let Some(prev) = self.save_toast_window.take() {
            cx.update(|cx| {
                let _ = prev.update(cx, |_, window, _| window.remove_window());
            });
        }
        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let phys_w = (app_ui::save_toast_window::SAVE_TOAST_WIDTH * area.scale_factor).round() as i32;
        let phys_h =
            (app_ui::save_toast_window::SAVE_TOAST_HEIGHT * area.scale_factor).round() as i32;
        let margin = (14.0 * area.scale_factor).round() as i32;
        let desired_x = area.right - phys_w - margin;
        let desired_y = area.bottom - phys_h - margin;
        let (pos_x, pos_y, phys_w, phys_h) =
            clamp_popup_rect(desired_x, desired_y, phys_w, phys_h, area);
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();

        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(
                None,
                size(
                    px(app_ui::save_toast_window::SAVE_TOAST_WIDTH),
                    px(app_ui::save_toast_window::SAVE_TOAST_HEIGHT),
                ),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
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
                cx.new(|cx| app_ui::save_toast_window::SaveToastView::new(title, path, window, cx))
            })
        });
        match open_task.await {
            Ok((handle, _)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    // activate=false + non-activating tool window：绝不抢占当前前台窗口焦点
                    let _ = position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, false, false);
                }
                self.save_toast_window = Some(handle);
            }
            Err(err) => {
                tracing::debug!("打开右下角保存提示条失败：{err}");
            }
        }
    }

    async fn open_long_capture_window(&mut self, req: LongCaptureLaunchRequest, cx: &mut AsyncApp) {
        let hide_pet_on_capture = self
            .services
            .desktop_pet
            .snapshot()
            .map(|s| s.config.hide_on_capture)
            .unwrap_or(false);
        let cat_pause = if hide_pet_on_capture {
            match self.services.desktop_pet.suspend("长截图") {
                Ok(token) => token,
                Err(err) => {
                    self.deliver_user_notice(
                        UserNoticeLevel::Error,
                        format!("无法暂停桌面宠物：{err}"),
                        cx,
                    );
                    return;
                }
            }
        } else {
            platform_win32::desktop_pet::Suspension::inactive()
        };
        if let Some(prev) = self.long_capture_window.take() {
            cx.update(|cx| {
                if let Err(err) = prev.update(cx, |_, window, _| window.remove_window()) {
                    tracing::debug!("关闭旧长截图窗口忽略：{err}");
                }
            });
        }

        let center_x = req.monitor.x.saturating_add((req.crop.x + req.crop.width / 2) as i32);
        let center_y = req.monitor.y.saturating_add((req.crop.y + req.crop.height / 2) as i32);
        let area = monitor_work_area_at(center_x, center_y);
        let (pos_x, pos_y, phys_w, phys_h) = compute_long_capture_window_rect(
            &req,
            LONG_CAPTURE_PANEL_WIDTH,
            LONG_CAPTURE_PANEL_HEIGHT,
            area,
        );
        // 在 cx.update 持有 App 可变借用前于主线程创建 4 条 2px 外扩镂空外框，避免重入 GPUI
        let border = LongCaptureView::create_preview_border(&req);
        let services = self.services.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();

        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(
                None,
                size(px(LONG_CAPTURE_PANEL_WIDTH), px(LONG_CAPTURE_PANEL_HEIGHT)),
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
                let hwnd = extract_hwnd(window);
                if let Some(h) = hwnd {
                    if let Ok(mut guard) = opened_hwnd_slot.lock() {
                        *guard = Some(h);
                    }
                }
                let entity = cx.new(|cx| {
                    cx.on_release(move |_: &mut LongCaptureView, _| drop(cat_pause)).detach();
                    LongCaptureView::new(req, hwnd, border, services, window, cx)
                });
                let weak = entity.downgrade();
                window.on_window_should_close(cx, move |_window, cx| {
                    let _ = weak.update(cx, |view, _cx| {
                        view.cleanup_resources();
                    });
                    true
                });
                entity
            })
        });

        match open_task.await {
            Ok((handle, _entity)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    if let Err(err) =
                        position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, true)
                    {
                        tracing::warn!("定位长截图侧边预览浮窗失败：{err}");
                    }
                }
                self.long_capture_window = Some(handle);
            }
            Err(err) => {
                tracing::error!("打开长截图侧边预览浮窗失败：{err}");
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

    async fn open_custom_capture_popup(&mut self, cx: &mut AsyncApp) {
        if let Some(prev) = self.custom_capture_window.take() {
            cx.update(|cx| {
                let _ = prev.update(cx, |_, window, _| window.remove_window());
            });
        }
        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let phys_w = (CUSTOM_CAPTURE_POPUP_WIDTH * area.scale_factor).round() as i32;
        let phys_h = (CUSTOM_CAPTURE_POPUP_HEIGHT * area.scale_factor).round() as i32;
        let desired_x = area.left + (area.width() - phys_w) / 2;
        let desired_y = area.top + (area.height() - phys_h) / 2;
        let (pos_x, pos_y, phys_w, phys_h) =
            clamp_popup_rect(desired_x, desired_y, phys_w, phys_h, area);

        let services = self.services.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(CUSTOM_CAPTURE_POPUP_WIDTH), px(CUSTOM_CAPTURE_POPUP_HEIGHT)),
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
                cx.new(|cx| CustomCapturePopup::new(services, window, cx))
            })
        });

        match open_task.await {
            Ok((handle, _)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    if let Err(err) =
                        position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, false)
                    {
                        tracing::warn!("定位自定义截图浮窗失败：{err}");
                    }
                }
                self.custom_capture_window = Some(handle);
            }
            Err(err) => tracing::error!("打开自定义截图浮窗失败：{err}"),
        }
    }

    async fn trigger_custom_capture_flow(
        &mut self,
        params: storage::capture_presets::CustomCaptureParams,
        delay_ms: u32,
        cx: &mut AsyncApp,
    ) {
        if let Some(prev_cancel) = self.countdown_cancel.take() {
            prev_cancel.store(true, Ordering::Release);
        }
        if delay_ms == 0 {
            self.open_capture_overlay(CaptureIntent::Custom(params), cx)
                .await;
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.countdown_cancel = Some(cancelled.clone());
        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let phys_w = (COUNTDOWN_HUD_WIDTH * area.scale_factor).round() as i32;
        let phys_h = (COUNTDOWN_HUD_HEIGHT * area.scale_factor).round() as i32;
        let desired_x = area.left + (area.width() - phys_w) / 2;
        let desired_y = area.top + (24.0 * area.scale_factor).round() as i32;
        let (pos_x, pos_y, phys_w, phys_h) =
            clamp_popup_rect(desired_x, desired_y, phys_w, phys_h, area);

        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let cancel_hud = cancelled.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(COUNTDOWN_HUD_WIDTH), px(COUNTDOWN_HUD_HEIGHT)),
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: false,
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
                cx.new(|cx| CountdownHudPopup::new(delay_ms, cancel_hud, window, cx))
            })
        });
        if let Ok(_) = open_task.await {
            if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                let _ = position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, false);
            }
        }

        let cmd_tx = self.cmd_tx.clone();
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(u64::from(delay_ms) + 80));
        cx.background_executor()
            .spawn(async move {
                delay.await;
                if !cancelled.load(Ordering::Acquire) {
                    send_router(&cmd_tx, RouterCommand::CountdownElapsed { params, cancelled });
                }
            })
            .detach();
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

    /// P03：`Ctrl+3` 从 SQLite 贴图归档栈恢复最近一次关闭的贴图。
    async fn restore_closed_pin_from_archive(&mut self, cx: &mut AsyncApp) {
        let services = self.services.clone();
        let res = cx
            .background_executor()
            .spawn(async move {
                let Some((rec, png)) = services.storage.pins.latest_closed()? else {
                    return Ok::<Option<String>, String>(None);
                };
                let geom = platform_win32::pin::pin_geometry::PinWindowGeometry {
                    x: rec.x,
                    y: rec.y,
                    width: rec.width.max(16),
                    height: rec.height.max(16),
                    scale: rec.scale,
                    sequence: rec.sequence,
                };
                let opts = platform_win32::pin::pin_runtime::PinOptions {
                    opacity: rec.opacity,
                    locked: rec.locked,
                    passthrough: rec.passthrough,
                    always_on_top: rec.always_on_top,
                };
                services.storage.pins.mark_open(&rec.id)?;
                if native_pin::exists(&rec.id) {
                    native_pin::set_visible(&rec.id, true)?;
                } else {
                    services.pins.create(rec.id.clone(), Arc::from(png), geom, opts)?;
                }
                Ok(Some(rec.id))
            })
            .await;
        match res {
            Ok(Some(id)) => {
                record_log(
                    &self.services.storage,
                    &self.services.live,
                    LogLevel::Info,
                    LogSource::Screenshot,
                    &format!("Ctrl+3 已恢复上次关闭的贴图：{id}"),
                );
            }
            Ok(None) => {
                self.deliver_user_notice(
                    UserNoticeLevel::Info,
                    "暂无已关闭的贴图可供恢复".into(),
                    cx,
                );
            }
            Err(err) => {
                self.deliver_user_notice(
                    UserNoticeLevel::Error,
                    format!("恢复贴图失败：{err}"),
                    cx,
                );
            }
        }
    }

    /// P04：`Ctrl+\`` 呼出贴图分组工作空间快速切换与管理浮窗。
    async fn open_pin_groups_popup(&mut self, cycle_next: bool, cx: &mut AsyncApp) {
        if let Some(prev) = self.pin_group_window.take() {
            cx.update(|cx| {
                let _ = prev.update(cx, |_, window, _| window.remove_window());
            });
        }
        let (cur_x, cur_y) = cursor_screen_pos();
        let area = monitor_work_area_at(cur_x, cur_y);
        let phys_w = (PIN_GROUP_POPUP_WIDTH * area.scale_factor).round() as i32;
        let phys_h = (PIN_GROUP_POPUP_HEIGHT * area.scale_factor).round() as i32;
        let (pos_x, pos_y, phys_w, phys_h) = clamp_popup_rect(
            cur_x - phys_w / 2,
            cur_y - phys_h / 3,
            phys_w,
            phys_h,
            area,
        );
        let services = self.services.clone();
        let opened_hwnd = Arc::new(Mutex::new(None::<isize>));
        let opened_hwnd_slot = opened_hwnd.clone();
        let open_task = cx.update(|cx| {
            let bounds = Bounds::centered(
                None,
                size(px(PIN_GROUP_POPUP_WIDTH), px(PIN_GROUP_POPUP_HEIGHT)),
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
                cx.new(|cx| PinGroupSwitcherPopup::new(services, cycle_next, window, cx))
            })
        });
        match open_task.await {
            Ok((handle, _)) => {
                if let Some(hwnd) = opened_hwnd.lock().ok().and_then(|g| *g) {
                    let _ = position_tool_window(hwnd, pos_x, pos_y, phys_w, phys_h, true, false);
                }
                self.pin_group_window = Some(handle);
            }
            Err(err) => {
                tracing::error!("打开贴图分组浮窗失败：{err}");
            }
        }
    }

    /// P04：切换活动贴图分组，收起旧组贴图并展示目标组未关闭贴图。
    async fn switch_active_pin_group(&mut self, group_id: String, cx: &mut AsyncApp) {
        let services = self.services.clone();
        let target_gid = group_id.clone();
        let res = cx
            .background_executor()
            .spawn(async move {
                let mut snap = services.settings.load_settings();
                snap.pin_prefs.active_group_id = target_gid.clone();
                let _ = services.settings.save_settings(snap);

                let active_ids = native_pin::active_pin_ids();
                let groups = storage::pin_groups::list_groups_in(&services.storage.database)?;
                let mut visible_ids = std::collections::HashSet::new();
                if target_gid == storage::pin_groups::DEFAULT_PIN_GROUP_ID {
                    let assigned: std::collections::HashSet<String> = groups
                        .iter()
                        .flat_map(|g| g.member_pin_ids.iter().cloned())
                        .collect();
                    for pid in active_ids {
                        if !assigned.contains(&pid) {
                            visible_ids.insert(pid);
                        }
                    }
                } else if let Some(g) = groups.iter().find(|g| g.id == target_gid) {
                    for pid in &g.member_pin_ids {
                        visible_ids.insert(pid.clone());
                    }
                }
                native_pin::apply_active_group(visible_ids);
                let label = if target_gid == storage::pin_groups::DEFAULT_PIN_GROUP_ID {
                    services.settings.load_settings().pin_prefs.default_group_name
                } else {
                    groups
                        .into_iter()
                        .find(|g| g.id == target_gid)
                        .map(|g| g.name)
                        .unwrap_or_else(|| target_gid.clone())
                };
                Ok::<String, String>(label)
            })
            .await;
        if let Ok(label) = res {
            record_log(
                &self.services.storage,
                &self.services.live,
                LogLevel::Info,
                LogSource::Screenshot,
                &format!("已切换贴图分组工作空间：「{label}」"),
            );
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
        if let Err(error) = services.storage.monitor.prune() {
            record_log(&services.storage, &services.live, LogLevel::Warn, LogSource::Monitor, &error);
        }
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
                Ok(AppEvent::HotkeyCustomCapture) => {
                    record_log(
                        &services.storage,
                        &services.live,
                        LogLevel::Info,
                        LogSource::Screenshot,
                        "收到自定义/延时截图热键事件（Ctrl+3）",
                    );
                    send_router(&cmd_tx, RouterCommand::OpenCustomCapture);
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
                Ok(AppEvent::HotkeyRestorePin) => {
                    send_router(&cmd_tx, RouterCommand::RestoreClosedPin);
                }
                Ok(AppEvent::HotkeySwitchPinGroup) => {
                    send_router(&cmd_tx, RouterCommand::OpenPinGroups { cycle_next: true });
                }
                Ok(AppEvent::HotkeyTogglePinPassthrough) => {
                    send_router(&cmd_tx, RouterCommand::ToggleAllPinPassthrough);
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
                    if let Err(error) = services.storage.monitor.save(&storage::monitor::Sample {
                        timestamp_ms: point.timestamp_ms,
                        cpu: point.cpu_percent,
                        memory: point.memory_percent,
                        gpu: point.gpu_percent,
                        vram: point.vram_percent,
                        download: point.net_rx_bytes_per_sec,
                        upload: point.net_tx_bytes_per_sec,
                        disk_read: point.disk_read_bytes_per_sec,
                        disk_write: point.disk_write_bytes_per_sec,
                    }) {
                        record_log(&services.storage, &services.live, LogLevel::Warn, LogSource::Monitor, &error);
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
                Ok(AppEvent::PinAction(PinEvent::AutoOcrRequested { pin_id, png })) => {
                    // P07：后台离线运行 PP-OCRv6 并将坐标回传原生贴图支持悬停划选与高亮
                    let ocr = services.ocr.clone();
                    std::thread::spawn(move || {
                        if let Ok(out) = ocr.recognize_png(png.to_vec()) {
                            let blocks = out
                                .blocks
                                .into_iter()
                                .map(|b| platform_win32::pin::pin_text_overlay::PinOcrBlock {
                                    x: b.x,
                                    y: b.y,
                                    width: b.width,
                                    height: b.height,
                                    text: b.text,
                                })
                                .collect();
                            native_pin::set_ocr_blocks(&pin_id, blocks);
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::OcrRequested { pin_id, png })) => {
                    let ocr = services.ocr.clone();
                    std::thread::spawn(move || match ocr.recognize_png(png.to_vec()) {
                        Ok(out) => {
                            let blocks = out
                                .blocks
                                .into_iter()
                                .map(|b| platform_win32::pin::pin_text_overlay::PinOcrBlock {
                                    x: b.x,
                                    y: b.y,
                                    width: b.width,
                                    height: b.height,
                                    text: b.text,
                                })
                                .collect();
                            native_pin::set_ocr_blocks(&pin_id, blocks);
                            if out.text.trim().is_empty() {
                                native_pin::show_toast(&pin_id, "未识别到文字");
                            } else if let Err(err) =
                                platform_win32::capture::clipboard::write_text(out.text)
                            {
                                native_pin::show_toast(&pin_id, format!("复制失败：{err}"));
                            } else {
                                native_pin::show_toast(&pin_id, "已复制识别文字（也可直接划选）");
                            }
                        }
                        Err(err) => {
                            native_pin::show_toast(&pin_id, format!("OCR 失败：{err}"));
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::QrRequested { pin_id, png })) => {
                    // P10：Shift+D 识别贴图二维码
                    let ocr = services.ocr.clone();
                    std::thread::spawn(move || match ocr.decode_qr_png(png.as_ref()) {
                        Ok(items) if items.is_empty() => {
                            native_pin::show_toast(&pin_id, "未检测到二维码");
                        }
                        Ok(items) => {
                            let joined = items
                                .iter()
                                .map(|i| i.content.as_str())
                                .collect::<Vec<_>>()
                                .join("\n");
                            match platform_win32::capture::clipboard::write_text(joined) {
                                Ok(()) => native_pin::show_toast(
                                    &pin_id,
                                    format!("已解码 {} 个二维码并复制内容", items.len()),
                                ),
                                Err(err) => {
                                    native_pin::show_toast(&pin_id, format!("复制二维码失败：{err}"))
                                }
                            }
                        }
                        Err(err) => {
                            native_pin::show_toast(&pin_id, format!("二维码识别失败：{err}"));
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::TranslateRequested { pin_id, png })) => {
                    // P10：右键翻译贴图文字并生成原位译文覆盖图回写贴图
                    let ocr = services.ocr.clone();
                    std::thread::spawn(move || {
                        let ocr_out = match ocr.recognize_png(png.to_vec()) {
                            Ok(o) => o,
                            Err(err) => {
                                native_pin::show_toast(&pin_id, format!("识别失败：{err}"));
                                return;
                            }
                        };
                        if ocr_out.blocks.is_empty() {
                            native_pin::show_toast(&pin_id, "贴图中未发现可翻译文字");
                            return;
                        }
                        let heights: Vec<f32> = ocr_out.blocks.iter().map(|b| b.height).collect();
                        let paragraphs =
                            app_ui::capture_translate_layout::cluster_ocr_blocks(&ocr_out.blocks);
                        let translated = match ocr.translate_blocks(
                            paragraphs,
                            app_ui::services::TranslationLangKind::Zh,
                        ) {
                            Ok(t) => t,
                            Err(err) => {
                                native_pin::show_toast(&pin_id, format!("翻译失败：{err}"));
                                return;
                            }
                        };
                        let Ok(rgba) = image::load_from_memory(png.as_ref()).map(|i| i.to_rgba8())
                        else {
                            native_pin::show_toast(&pin_id, "解码原图失败");
                            return;
                        };
                        let crop = core_session::protocol::RectF {
                            x: 0.0,
                            y: 0.0,
                            w: rgba.width() as f32,
                            h: rgba.height() as f32,
                        };
                        let overlays =
                            app_ui::capture_translate_layout::build_translation_overlay_blocks(
                                &translated,
                                &heights,
                                [0.0, 0.0],
                                crop,
                                1.0,
                                Some(&rgba),
                                &ocr_out.blocks,
                            );
                        let mut composed = rgba;
                        if let Err(err) = core_session::session::paint_translation_overlays_onto_rgba(
                            &mut composed,
                            crop,
                            1.0,
                            &overlays,
                        ) {
                            native_pin::show_toast(&pin_id, format!("合成译文失败：{err}"));
                            return;
                        }
                        let mut buf = std::io::Cursor::new(Vec::new());
                        if composed.write_to(&mut buf, image::ImageFormat::Png).is_ok() {
                            native_pin::set_translated_png(
                                &pin_id,
                                Arc::from(buf.into_inner().into_boxed_slice()),
                            );
                        }
                    });
                }
                Ok(AppEvent::PinAction(PinEvent::AnnotateRequested {
                    pin_id,
                    x,
                    y,
                    width,
                    height,
                    ..
                })) => {
                    // P08：Space 原地标注——复用极速截图 FigCraft 标注壳精准覆盖贴图原位，确认后写回
                    send_router(
                        &cmd_tx,
                        RouterCommand::TriggerCapture(CaptureIntent::AnnotatePin {
                            pin_id,
                            rect_phys: [x, y, width as i32, height as i32],
                        }),
                    );
                }
                Ok(AppEvent::PinAction(PinEvent::MoveToNewGroupRequested { pin_ids })) => {
                    // P04：G 键自动创建新分组并归入所选贴图
                    let existing = storage::pin_groups::list_groups_in(&services.storage.database)
                        .unwrap_or_default();
                    let next_num = existing.len() + 1;
                    let name = format!("分组 {next_num}");
                    match storage::pin_groups::create_group_in(
                        &services.storage.database,
                        &name,
                        Some("#10b981"),
                    ) {
                        Ok(g) => {
                            for pid in &pin_ids {
                                let _ = storage::pin_groups::assign_pin_in(
                                    &services.storage.database,
                                    pid,
                                    Some(&g.id),
                                );
                                native_pin::show_toast(pid, format!("已移入新分组「{}」", g.name));
                            }
                        }
                        Err(err) => {
                            if let Some(first) = pin_ids.first() {
                                native_pin::show_toast(first, format!("新建分组失败：{err}"));
                            }
                        }
                    }
                }
                Ok(AppEvent::PinAction(PinEvent::SaveRequested { pin_id, png })) => {
                    let cfg = services.settings.load_settings();
                    let dir = cfg.save_directory;
                    let pattern = cfg.file_naming_pattern;
                    std::thread::spawn(move || {
                        let path = match storage::config::ensure_unique_output_path(
                            &dir, pattern, "png",
                        ) {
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

// 到期消息排队后，用户仍可能取消或开始另一次倒计时。只消费当前请求一次。
fn take_active_countdown(active: &mut Option<Arc<AtomicBool>>, token: &Arc<AtomicBool>) -> bool {
    active
        .take_if(|current| Arc::ptr_eq(current, token))
        .is_some_and(|current| !current.load(Ordering::Acquire))
}

#[test]
fn countdown_rejects_cancelled_replaced_and_duplicate_events() {
    let old = Arc::new(AtomicBool::new(false));
    let current = Arc::new(AtomicBool::new(false));
    let mut active = Some(current.clone());
    assert!(!take_active_countdown(&mut active, &old));
    assert!(take_active_countdown(&mut active, &current));
    assert!(!take_active_countdown(&mut active, &current));
    active = Some(old.clone());
    old.store(true, Ordering::Release);
    assert!(!take_active_countdown(&mut active, &old));
    assert!(active.is_none());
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
