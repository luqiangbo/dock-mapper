use super::*;
use app_ui::{
    custom_capture_popup::{CountdownHudPopup, CustomCapturePopup},
    main_shell::{MainNav, MainShell},
    services::{AppServices, DesktopPetBridge, DesktopPetSnapshot, SettingsBridge},
};
use gpui_kit::gpui::{AppContext, Keystroke, WindowOptions};
use std::time::Duration;

struct InactivePet;
impl DesktopPetBridge for InactivePet {
    fn snapshot(&self) -> Result<DesktopPetSnapshot, String> {
        Err("未启动桌宠".into())
    }
    fn apply(&self, _: storage::desktop_pet::DesktopPetConfig) -> Result<(), String> {
        Err("测试禁止启动桌宠".into())
    }
    fn suspend(&self, _: &str) -> Result<platform_win32::desktop_pet::Suspension, String> {
        Ok(platform_win32::desktop_pet::Suspension::inactive())
    }
}

#[test]
#[ignore = "需要 Windows 图形桌面，单独运行"]
fn shell_appearance_smoke() {
    // 与 build.rs 的主程序栈大小一致，Studio 的调试构建超过默认测试线程栈。
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run_shell_probe)
        .unwrap()
        .join()
        .unwrap();
}

fn run_shell_probe() {
    let bridge = Arc::new(super::settings_tests::settings());
    let storage = bridge.storage.clone();
    let translation = bridge.translation.clone();
    let live = bridge.live.clone();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap(),
    );
    // 只接收命令，不启动路由或实际采集。
    let (tx, rx) = async_channel::bounded(64);
    let services = AppServices {
        storage: storage.clone(),
        pins: platform_win32::pin::PinContext::new(
            bridge.events.clone(),
            Arc::new(StoragePinRepository::new(storage.clone())),
        ),
        ocr: Arc::new(LocalCaptureBridge::new(
            Err("未启动 OCR".into()),
            translation.clone(),
            runtime.clone(),
        )),
        translation: Arc::new(LocalTranslationBridge::new(
            translation.clone(),
            runtime,
            storage.clone(),
            live.clone(),
        )),
        key_mapper: Arc::new(LocalKeyMapperBridge::new(
            translation,
            storage,
            live.clone(),
        )),
        settings: bridge.clone(),
        desktop_pet: Arc::new(InactivePet),
        live,
        router: Arc::new(crate::window_router::ChannelHostRouter::new(tx)),
        save_dir: PathBuf::new(),
        file_naming_pattern: Default::default(),
        record_fps: 30,
        record_format: app_ui::services::RecordOutputFormat::Mp4H264,
        record_include_cursor: true,
    };
    let completed = Arc::new(AtomicBool::new(false));
    let done = completed.clone();
    gpui_kit::application()
        .with_assets(crate::DockMapperAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let shell_services = services.clone();
            let task = gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| MainShell::new(shell_services, window, cx))
            });
            cx.spawn(async move |cx| {
                let (handle, shell) = task.await.unwrap();
                for mode in ["light", "dark"] {
                    bridge
                        .save_appearance(
                            Some(mode.into()),
                            None,
                            None,
                            None,
                            Some(storage::config::AppearanceOverrides {
                                radius: Some(4),
                                accent: Some("#8040FF".into()),
                                ..Default::default()
                            }),
                        )
                        .unwrap();
                    let s = bridge.load_settings();
                    assert_eq!(s.appearance.radius, Some(4));
                    assert_eq!(s.appearance.accent.as_deref(), Some("#8040FF"));
                    assert_eq!(s.theme_mode, mode);
                    cx.update(|cx| {
                        app_ui::themes::apply_appearance(
                            &s.theme_mode,
                            &s.light_theme_name,
                            &s.dark_theme_name,
                            &s.ui_font,
                            &s.appearance,
                            cx,
                        )
                    });
                    for nav in [
                        MainNav::Dashboard,
                        MainNav::Settings,
                        MainNav::CaptureSettings,
                        MainNav::Translation,
                        MainNav::History,
                        MainNav::Clipboard,
                        MainNav::TaskbarWidget,
                        MainNav::Studio,
                        MainNav::Dashboard,
                    ] {
                        println!("{mode} {nav:?}");
                        handle
                            .update(cx, |_, window, cx| {
                                shell.update(cx, |page, cx| page.select_nav(nav, window, cx))
                            })
                            .unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                    }
                }
                let (popup, _) = cx
                    .update(|cx| {
                        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                            cx.new(|cx| CustomCapturePopup::new(services, window, cx))
                        })
                    })
                    .await
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                popup
                    .update(cx, |_, window, cx| {
                        window.dispatch_keystroke(Keystroke::parse("ctrl-enter").unwrap(), cx)
                    })
                    .unwrap();
                assert_eq!(
                    std::iter::from_fn(|| rx.try_recv().ok())
                        .filter(|cmd| matches!(
                            cmd,
                            crate::window_router::RouterCommand::TriggerCustomCapture { .. }
                        ))
                        .count(),
                    1
                );
                let cancelled = Arc::new(AtomicBool::new(false));
                let flag = cancelled.clone();
                let (hud, _) = cx
                    .update(|cx| {
                        gpui_kit::open_window(
                            WindowOptions {
                                focus: false,
                                kind: gpui_kit::gpui::WindowKind::PopUp,
                                ..Default::default()
                            },
                            cx,
                            move |window, cx| {
                                cx.new(|cx| CountdownHudPopup::new(3000, flag, window, cx))
                            },
                        )
                    })
                    .await
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                hud.update(cx, |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
                })
                .unwrap();
                assert!(cancelled.load(Ordering::Acquire));
                done.store(true, Ordering::Release);
                cx.update(|cx| cx.quit());
            })
            .detach();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    assert!(completed.load(Ordering::Acquire));
}
