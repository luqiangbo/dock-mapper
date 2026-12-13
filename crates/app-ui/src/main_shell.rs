use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::pages::clipboard::ClipboardPage;
use crate::pages::dashboard::DashboardPage;
use crate::pages::history::HistoryPage;
use crate::pages::key_mapper::KeyMapperPage;
use crate::pages::settings::SettingsAndLogsPage;
use crate::pages::translation::TranslationSettingsPage;
use crate::services::AppServices;
use crate::studio_shell::StudioShell;
use core_session::CoreSession;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
    SidebarToggleButton,
};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::prelude::FluentBuilder as _;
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
    sidebar_collapsed_override: Option<bool>,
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
            sidebar_collapsed_override: None,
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
        let collapsed = self
            .sidebar_collapsed_override
            .unwrap_or_else(|| Breakpoint::from_window(window).is_compact());
        let current = self.services.settings.load_settings();
        let mut menu = SidebarMenu::new();
        for (idx, &(nav, label)) in MainNav::ALL.iter().enumerate() {
            let action = match nav {
                MainNav::Studio => ActionIcon::Studio,
                MainNav::Dashboard => ActionIcon::Dashboard,
                MainNav::History => ActionIcon::History,
                MainNav::Clipboard => ActionIcon::Clipboard,
                MainNav::KeyMapping => ActionIcon::KeyMapping,
                MainNav::Translation => ActionIcon::Translation,
                MainNav::Settings => ActionIcon::Settings,
            };
            menu = menu.child(
                SidebarMenuItem::new(label)
                    .id(("main-nav", idx))
                    .icon(icon(action))
                    .active(self.active_nav == nav)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select_nav(nav, window, cx)),
                    ),
            );
        }
        let mut actions = v_flex().w_full().gap_1();
        for (idx, (label, action, binding)) in [
            (
                "极速截图",
                ActionIcon::Capture,
                current.screenshot_shortcut.as_str(),
            ),
            (
                "快速 OCR",
                ActionIcon::Ocr,
                current.quick_ocr_shortcut.as_str(),
            ),
            (
                "区域录屏",
                ActionIcon::Record,
                current.record_region_shortcut.as_str(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let hint = if binding.trim().is_empty() {
                label.to_string()
            } else {
                format!("{label} · {binding}")
            };
            actions = actions.child(
                Button::new(("main-quick", idx))
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .icon(icon(action))
                    .accessibility_label(label)
                    .tooltip(hint)
                    .when(!collapsed, |b| b.label(label))
                    .on_click(cx.listener(move |this, _, _, _| match idx {
                        0 => this.services.router.trigger_screenshot(),
                        1 => this.services.router.trigger_quick_ocr(),
                        _ => this.services.router.trigger_record_region(),
                    })),
            );
        }
        let theme_icon = match current.theme_mode.as_str() {
            "light" => ActionIcon::Sun,
            "dark" => ActionIcon::Moon,
            _ => ActionIcon::System,
        };
        let theme_label = match current.theme_mode.as_str() {
            "light" => "浅色",
            "dark" => "深色",
            _ => "跟随系统",
        };
        let sidebar = Sidebar::new("main-sidebar")
            .w(px(208.0))
            .h_full()
            .flex_shrink_0()
            .collapsible(true)
            .collapsed(collapsed)
            .header(
                SidebarHeader::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .when(!collapsed, |el| {
                            el.child(div().flex_1().text_sm().font_semibold().child("DockMapper"))
                        })
                        .child(
                            SidebarToggleButton::new()
                                .collapsed(collapsed)
                                .accessibility_label("切换导航栏折叠状态")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sidebar_collapsed_override = Some(!collapsed);
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .child(SidebarGroup::new("功能导航").child(menu))
            .footer(
                SidebarFooter::new()
                    .child(Separator::horizontal())
                    .child(actions)
                    .child(Separator::horizontal())
                    .child(
                        Button::new("main-theme")
                            .ghost()
                            .with_size(Size::Small)
                            .w_full()
                            .icon(icon(theme_icon))
                            .accessibility_label("切换外观主题")
                            .tooltip(format!(
                                "当前{theme_label} · 点击循环切换浅色 / 深色 / 跟随系统"
                            ))
                            .when(!collapsed, |b| b.label(theme_label))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let current = this.services.settings.load_settings();
                                let next = match current.theme_mode.as_str() {
                                    "light" => "dark",
                                    "dark" => "system",
                                    _ => "light",
                                };
                                match this
                                    .services
                                    .settings
                                    .save_appearance(Some(next.into()), None)
                                {
                                    Ok(saved) => {
                                        this.services.router.apply_theme_and_font(
                                            saved.theme_mode.clone(),
                                            saved.ui_font.clone(),
                                        );
                                        if let Some(page) = &this.settings {
                                            page.update(cx, |p, cx| {
                                                p.sync_saved_appearance(saved, window, cx)
                                            });
                                        }
                                    }
                                    Err(err) => window.push_notification(
                                        Notification::error(format!("保存主题失败：{err}")),
                                        cx,
                                    ),
                                }
                                cx.notify();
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
