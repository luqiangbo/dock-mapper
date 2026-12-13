use crate::pages::clipboard::ClipboardPage;
use crate::pages::dashboard::DashboardPage;
use crate::pages::history::HistoryPage;
use crate::pages::key_mapper::KeyMapperPage;
use crate::pages::settings::SettingsAndLogsPage;
use crate::pages::translation::TranslationSettingsPage;
use crate::services::AppServices;
use crate::studio_shell::StudioShell;
use core_session::CoreSession;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainNav {
    Studio,
    Dashboard,
    History,
    Clipboard,
    KeyMapping,
    Translation,
    Settings,
}

impl MainNav {
    const ALL: &'static [(MainNav, &'static str)] = &[
        (MainNav::Studio, "工作台"),
        (MainNav::Dashboard, "系统监控"),
        (MainNav::History, "截图历史"),
        (MainNav::Clipboard, "剪贴板"),
        (MainNav::KeyMapping, "按键映射"),
        (MainNav::Translation, "翻译设置"),
        (MainNav::Settings, "设置与日志"),
    ];
}

/// 主应用窗口外壳：左侧模块导航 + 右侧 7 个真实可用的 GPUI Kit 业务页面（无任何占位页）。
pub struct MainShell {
    services: AppServices,
    active_nav: MainNav,
    studio: Entity<StudioShell>,
    dashboard: Option<Entity<DashboardPage>>,
    history: Option<Entity<HistoryPage>>,
    clipboard: Option<Entity<ClipboardPage>>,
    key_mapper: Option<Entity<KeyMapperPage>>,
    translation: Option<Entity<TranslationSettingsPage>>,
    settings: Option<Entity<SettingsAndLogsPage>>,
}

impl MainShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let studio = cx.new(|cx| StudioShell::new(services.clone(), window, cx));
        Self {
            services,
            active_nav: MainNav::Studio,
            studio,
            dashboard: None,
            history: None,
            clipboard: None,
            key_mapper: None,
            translation: None,
            settings: None,
        }
    }

    pub fn has_pending_work(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.studio.read(cx).has_pending_work()
    }
    pub fn save_all_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_nav(MainNav::Studio, window, cx);
        self.studio
            .update(cx, |studio, cx| studio.save_all_and_quit(window, cx));
    }

    pub fn file_operation_busy(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.studio.read(cx).file_operation_busy()
    }

    pub fn select_nav(&mut self, nav: MainNav, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_nav == nav {
            return;
        }
        let refresh_history = nav == MainNav::History && self.history.is_some();
        let refresh_clipboard = nav == MainNav::Clipboard && self.clipboard.is_some();
        self.active_nav = nav;
        self.ensure_page(nav, window, cx);
        if let Some(page) = &self.dashboard {
            page.update(cx, |p, _| p.set_active(nav == MainNav::Dashboard));
        }
        if let Some(page) = &self.settings {
            page.update(cx, |p, _| p.set_active(nav == MainNav::Settings));
        }
        if refresh_history {
            if let Some(page) = &self.history {
                page.update(cx, |p, cx| p.reload(cx));
            }
        }
        if refresh_clipboard {
            if let Some(page) = &self.clipboard {
                page.update(cx, |p, cx| p.reload(cx));
            }
        }
        cx.notify();
    }

    fn ensure_page(&mut self, nav: MainNav, window: &mut Window, cx: &mut Context<Self>) {
        let services = self.services.clone();
        match nav {
            MainNav::Studio => {}
            MainNav::Dashboard => {
                if self.dashboard.is_none() {
                    self.dashboard = Some(cx.new(|cx| DashboardPage::new(services, window, cx)));
                }
            }
            MainNav::History => {
                if self.history.is_none() {
                    self.history = Some(cx.new(|cx| HistoryPage::new(services, window, cx)));
                }
            }
            MainNav::Clipboard => {
                if self.clipboard.is_none() {
                    self.clipboard = Some(cx.new(|cx| ClipboardPage::new(services, window, cx)));
                }
            }
            MainNav::KeyMapping => {
                if self.key_mapper.is_none() {
                    self.key_mapper = Some(cx.new(|cx| KeyMapperPage::new(services, window, cx)));
                }
            }
            MainNav::Translation => {
                if self.translation.is_none() {
                    self.translation =
                        Some(cx.new(|cx| TranslationSettingsPage::new(services, window, cx)));
                }
            }
            MainNav::Settings => {
                if self.settings.is_none() {
                    self.settings =
                        Some(cx.new(|cx| SettingsAndLogsPage::new(services, window, cx)));
                }
            }
        }
    }

    pub fn open_new_studio_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_nav(MainNav::Studio, window, cx);
        self.studio.update(cx, |studio, cx| {
            studio.open_new_blank_tab(window, cx);
        });
        cx.notify();
    }

    pub fn open_transferred_session(
        &mut self,
        title: String,
        session: Arc<CoreSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_nav(MainNav::Studio, window, cx);
        self.studio.update(cx, |studio, cx| {
            studio.open_transferred_session(title, session, window, cx);
        });
        cx.notify();
    }

    pub fn open_image_in_studio(
        &mut self,
        title: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_nav(MainNav::Studio, window, cx);
        self.studio.update(cx, |studio, cx| {
            studio.open_image_path(title, path, window, cx);
        });
        cx.notify();
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_page(self.active_nav, window, cx);

        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        let mut nav_col = v_flex().gap_1();
        for (idx, &(nav, label)) in MainNav::ALL.iter().enumerate() {
            nav_col = nav_col.child(
                Button::new(("main-nav", idx))
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .toggled(self.active_nav == nav)
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_nav(nav, window, cx);
                    })),
            );
        }

        let sidebar = v_flex()
            .w(px(156.0))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(border)
            .p_2()
            .gap_2()
            .child(
                v_flex()
                    .px_2()
                    .py_1()
                    .child(div().text_sm().font_semibold().child("DockMapper"))
                    .child(div().text_xs().text_color(muted).child("Pure-Rust")),
            )
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(nav_col)
            .child(div().flex_1())
            .child(div().h(px(1.0)).w_full().bg(border))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Button::new("quick-capture-btn")
                            .with_size(Size::Small)
                            .primary()
                            .w_full()
                            .label("极速截图")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_screenshot();
                            })),
                    )
                    .child(
                        Button::new("quick-ocr-btn")
                            .with_size(Size::Small)
                            .secondary()
                            .w_full()
                            .label("快速 OCR")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_quick_ocr();
                            })),
                    )
                    .child(
                        Button::new("quick-record-btn")
                            .with_size(Size::Small)
                            .secondary()
                            .w_full()
                            .label("区域录屏")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_record_region();
                            })),
                    ),
            );

        let content = match self.active_nav {
            MainNav::Studio => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(self.studio.clone()),
            MainNav::Dashboard => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.dashboard.clone()),
            MainNav::History => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.history.clone()),
            MainNav::Clipboard => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.clipboard.clone()),
            MainNav::KeyMapping => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.key_mapper.clone()),
            MainNav::Translation => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.translation.clone()),
            MainNav::Settings => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .children(self.settings.clone()),
        };

        h_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .overflow_hidden()
            .child(sidebar)
            .child(content)
    }
}
