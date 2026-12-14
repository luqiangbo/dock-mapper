use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::pages::capture_settings::CaptureSettingsPage;
use crate::pages::clipboard::ClipboardPage;
use crate::pages::dashboard::DashboardPage;
use crate::pages::history::HistoryPage;
use crate::pages::key_mapper::KeyMapperPage;
use crate::pages::settings::{SettingsAndLogsPage, SettingsPageEvent};
use crate::pages::taskbar_widget::TaskbarWidgetPage;
use crate::pages::translation::TranslationSettingsPage;
use crate::services::AppServices;
use crate::studio_shell::StudioShell;
use core_session::CoreSession;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem,
    SidebarToggleButton,
};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, Size, StyledExt as _, TitleBar,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::prelude::FluentBuilder as _;
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, Render, Styled, Window, div, px,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainNav {
    Dashboard,
    CaptureSettings,
    History,
    Translation,
    Clipboard,
    KeyMapping,
    TaskbarWidget,
    Studio,
    Settings,
}

impl MainNav {
    pub const DEFAULT: Self = Self::Dashboard;

    /// 一级功能导航顺序（用于渲染基准与导航顺序回归单测）。
    pub const PRIMARY_SIDEBAR_ORDER: &'static [Self] = &[
        Self::Dashboard,
        Self::CaptureSettings,
        Self::Clipboard,
        Self::KeyMapping,
        Self::TaskbarWidget,
        Self::Studio,
    ];

    pub const CAPTURE_GROUP: &'static [(Self, &'static str, ActionIcon)] = &[
        (
            Self::CaptureSettings,
            "截图设置",
            ActionIcon::CaptureSettings,
        ),
        (Self::History, "截图历史", ActionIcon::History),
        (Self::Translation, "翻译设置", ActionIcon::Translation),
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Dashboard => "系统监控",
            Self::CaptureSettings => "截图设置",
            Self::History => "截图历史",
            Self::Translation => "翻译设置",
            Self::Clipboard => "剪贴板",
            Self::KeyMapping => "按键映射",
            Self::TaskbarWidget => "任务栏挂件",
            Self::Studio => "工作台",
            Self::Settings => "常规设置",
        }
    }

    pub fn window_title(self) -> String {
        format!("DockMapper — {}", self.title())
    }

    pub fn is_capture_group(self) -> bool {
        matches!(
            self,
            Self::CaptureSettings | Self::History | Self::Translation
        )
    }

    pub fn capture_group_index(self) -> Option<usize> {
        Self::CAPTURE_GROUP.iter().position(|(nav, _, _)| *nav == self)
    }
}

/// 主应用窗口外壳：自定义 `TitleBar` + 重构后的左侧分组导航 + 右侧真实业务页。
pub struct MainShell {
    services: AppServices,
    active_nav: MainNav,
    last_capture_nav: MainNav,
    sidebar_collapsed_override: Option<bool>,
    studio: Entity<StudioShell>,
    dashboard: Option<Entity<DashboardPage>>,
    capture_settings: Option<Entity<CaptureSettingsPage>>,
    history: Option<Entity<HistoryPage>>,
    clipboard: Option<Entity<ClipboardPage>>,
    key_mapper: Option<Entity<KeyMapperPage>>,
    taskbar_widget: Option<Entity<TaskbarWidgetPage>>,
    translation: Option<Entity<TranslationSettingsPage>>,
    settings: Option<Entity<SettingsAndLogsPage>>,
    _settings_sub: Option<gpui_kit::gpui::Subscription>,
}

impl MainShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let studio = cx.new(|cx| StudioShell::new(services.clone(), window, cx));
        let dashboard = Some(cx.new(|cx| DashboardPage::new(services.clone(), window, cx)));
        Self {
            services,
            active_nav: MainNav::DEFAULT,
            last_capture_nav: MainNav::CaptureSettings,
            sidebar_collapsed_override: None,
            studio,
            dashboard,
            capture_settings: None,
            history: None,
            clipboard: None,
            key_mapper: None,
            taskbar_widget: None,
            translation: None,
            settings: None,
            _settings_sub: None,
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
        let refresh_capture_settings =
            nav == MainNav::CaptureSettings && self.capture_settings.is_some();
        let refresh_history = nav == MainNav::History && self.history.is_some();
        let refresh_clipboard = nav == MainNav::Clipboard && self.clipboard.is_some();
        let refresh_taskbar_widget =
            nav == MainNav::TaskbarWidget && self.taskbar_widget.is_some();
        self.active_nav = nav;
        if nav.is_capture_group() {
            self.last_capture_nav = nav;
        }
        self.ensure_page(nav, window, cx);
        if let Some(page) = &self.dashboard {
            page.update(cx, |p, _| p.set_active(nav == MainNav::Dashboard));
        }
        if let Some(page) = &self.taskbar_widget {
            page.update(cx, |p, _| p.set_active(nav == MainNav::TaskbarWidget));
        }
        if let Some(page) = &self.settings {
            page.update(cx, |p, _| p.set_active(nav == MainNav::Settings));
        }
        if refresh_capture_settings {
            if let Some(page) = &self.capture_settings {
                page.update(cx, |p, cx| p.reload_from_store(window, cx));
            }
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
        if refresh_taskbar_widget {
            if let Some(page) = &self.taskbar_widget {
                page.update(cx, |p, cx| p.reload_from_store(window, cx));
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
            MainNav::CaptureSettings => {
                if self.capture_settings.is_none() {
                    self.capture_settings =
                        Some(cx.new(|cx| CaptureSettingsPage::new(services, window, cx)));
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
            MainNav::TaskbarWidget => {
                if self.taskbar_widget.is_none() {
                    self.taskbar_widget =
                        Some(cx.new(|cx| TaskbarWidgetPage::new(services, window, cx)));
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
                    let page = cx.new(|cx| SettingsAndLogsPage::new(services, window, cx));
                    let sub = cx.subscribe_in(
                        &page,
                        window,
                        |this, _, ev: &SettingsPageEvent, window, cx| {
                            if matches!(ev, SettingsPageEvent::GlobalReset) {
                                this.reload_open_pages_after_reset(window, cx);
                            }
                        },
                    );
                    self.settings = Some(page);
                    self._settings_sub = Some(sub);
                }
            }
        }
    }

    fn reload_open_pages_after_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = &self.capture_settings {
            page.update(cx, |p, cx| p.reload_from_store(window, cx));
        }
        if let Some(page) = &self.clipboard {
            page.update(cx, |p, cx| p.reload_settings_from_store(window, cx));
        }
        if let Some(page) = &self.translation {
            page.update(cx, |p, cx| p.reload_from_store(window, cx));
        }
        if let Some(page) = &self.key_mapper {
            page.update(cx, |p, cx| p.reload_from_store(window, cx));
        }
        if let Some(page) = &self.taskbar_widget {
            page.update(cx, |p, cx| p.reload_from_store(window, cx));
        }
        cx.notify();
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

    fn toggle_light_dark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = crate::toggled_theme_mode(cx.theme().is_dark());
        match self
            .services
            .settings
            .save_appearance(Some(next.into()), None, None, None)
        {
            Ok(saved) => {
                self.services.router.apply_theme_and_font(
                    saved.theme_mode.clone(),
                    saved.light_theme_name.clone(),
                    saved.dark_theme_name.clone(),
                    saved.ui_font.clone(),
                );
                if let Some(page) = &self.settings {
                    page.update(cx, |p, cx| p.sync_saved_appearance(saved, window, cx));
                }
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("保存主题失败：{err}")), cx);
            }
        }
        cx.notify();
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_page(self.active_nav, window, cx);

        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let collapsed = self
            .sidebar_collapsed_override
            .unwrap_or_else(|| Breakpoint::from_window(window).is_compact());
        let has_unsaved = self.has_pending_work(cx);
        let is_dark = cx.theme().is_dark();
        let theme_icon = if is_dark {
            ActionIcon::Sun
        } else {
            ActionIcon::Moon
        };
        let theme_tip = if is_dark {
            "切换为浅色主题"
        } else {
            "切换为深色主题"
        };

        let title_bar = TitleBar::new()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .truncate()
                            .child(self.active_nav.window_title()),
                    )
                    .when(has_unsaved, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("· 未保存"),
                        )
                    }),
            )
            .child(
                // 将顶栏右侧交互控件以 `.occlude()` 移出父级 `WindowControlArea::Drag`（HTCAPTION）命中区，
                // 并阻断鼠标按下冒泡，彻底杜绝单击主题按钮被 Windows 误判为标题栏拖拽或双击最大化。
                h_flex()
                    .id("titlebar-actions")
                    .h_full()
                    .items_center()
                    .gap_1()
                    .pr_1()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .child(
                        Button::new("titlebar-theme")
                            .ghost()
                            .with_size(Size::XSmall)
                            .icon(icon(theme_icon))
                            .accessibility_label(theme_tip)
                            .tooltip(theme_tip)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_light_dark(window, cx);
                            })),
                    ),
            );

        // 1. 系统监控 | 2. 截图（含 3 个子页面）| 3. 剪贴板 | 4. 按键映射 | 5. 任务栏挂件 | 6. 工作台
        let capture_children: Vec<SidebarMenuItem> = MainNav::CAPTURE_GROUP
            .iter()
            .enumerate()
            .map(|(idx, &(nav, label, action))| {
                SidebarMenuItem::new(label)
                    .id(("capture-sub-nav", idx))
                    .icon(icon(action))
                    .active(self.active_nav == nav)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select_nav(nav, window, cx)),
                    )
            })
            .collect();

        let shell_for_ctx = cx.entity().clone();
        let last_capture = self.last_capture_nav;
        let capture_item = SidebarMenuItem::new("截图")
            .id("nav-capture-group")
            .icon(icon(ActionIcon::Capture))
            .active(collapsed && self.active_nav.is_capture_group())
            .default_open(true)
            .click_to_toggle(true)
            .children(capture_children)
            .on_click(cx.listener(move |this, _, window, cx| {
                if collapsed || !this.active_nav.is_capture_group() {
                    this.select_nav(last_capture, window, cx);
                }
            }))
            .context_menu(move |mut menu, _window, _cx| {
                for &(nav, label, action) in MainNav::CAPTURE_GROUP {
                    let shell = shell_for_ctx.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(icon(action))
                            .on_click(move |_, window, cx| {
                                shell.update(cx, |this, cx| this.select_nav(nav, window, cx));
                            }),
                    );
                }
                menu
            });

        let studio_item = SidebarMenuItem::new("工作台")
            .id("nav-studio")
            .icon(icon(ActionIcon::Studio))
            .active(self.active_nav == MainNav::Studio)
            .on_click(cx.listener(|this, _, window, cx| {
                this.select_nav(MainNav::Studio, window, cx)
            }));

        let menu = SidebarMenu::new()
            .child(
                SidebarMenuItem::new("系统监控")
                    .id("nav-dashboard")
                    .icon(icon(ActionIcon::Dashboard))
                    .active(self.active_nav == MainNav::Dashboard)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Dashboard, window, cx)
                    })),
            )
            .child(capture_item)
            .child(
                SidebarMenuItem::new("剪贴板")
                    .id("nav-clipboard")
                    .icon(icon(ActionIcon::Clipboard))
                    .active(self.active_nav == MainNav::Clipboard)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Clipboard, window, cx)
                    })),
            )
            .child(
                SidebarMenuItem::new("按键映射")
                    .id("nav-key-mapping")
                    .icon(icon(ActionIcon::KeyMapping))
                    .active(self.active_nav == MainNav::KeyMapping)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::KeyMapping, window, cx)
                    })),
            )
            .child(
                SidebarMenuItem::new("任务栏挂件")
                    .id("nav-taskbar-widget")
                    .icon(icon(ActionIcon::TaskbarWidget))
                    .active(self.active_nav == MainNav::TaskbarWidget)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::TaskbarWidget, window, cx)
                    })),
            )
            .child(studio_item);

        // 左下角 Footer 唯一入口：设置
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
                            el.child(div().flex_1().text_sm().font_semibold().child("导航"))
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
                    .p_0()
                    .selected(self.active_nav == MainNav::Settings)
                    .child(
                        Button::new("nav-settings")
                            .ghost()
                            .with_size(Size::Small)
                            .w_full()
                            .icon(icon(ActionIcon::Settings))
                            .accessibility_label("设置")
                            .tooltip("常规设置与运行日志")
                            .when(!collapsed, |b| b.label("设置"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select_nav(MainNav::Settings, window, cx)
                            })),
                    ),
            );

        let page_view = match self.active_nav {
            MainNav::Dashboard => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.dashboard.clone()),
            MainNav::CaptureSettings => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.capture_settings.clone()),
            MainNav::History => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.history.clone()),
            MainNav::Translation => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.translation.clone()),
            MainNav::Clipboard => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.clipboard.clone()),
            MainNav::KeyMapping => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.key_mapper.clone()),
            MainNav::TaskbarWidget => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.taskbar_widget.clone()),
            MainNav::Studio => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .child(self.studio.clone()),
            MainNav::Settings => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.settings.clone()),
        };

        // 侧栏折叠/窄屏时，在「截图」分组顶部展示子 TabBar，确保 3 个子页面随时可切换且无溢出。
        let capture_subbar = (collapsed && self.active_nav.is_capture_group()).then(|| {
            h_flex()
                .flex_shrink_0()
                .px_3()
                .py_1p5()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(
                    TabBar::new("capture-collapsed-subtabs")
                        .underline()
                        .with_size(Size::Small)
                        .selected_index(self.active_nav.capture_group_index().unwrap_or(0))
                        .children(
                            MainNav::CAPTURE_GROUP
                                .iter()
                                .map(|&(_, label, action)| Tab::new().icon(icon(action)).label(label)),
                        )
                        .on_click(cx.listener(|this, idx: &usize, window, cx| {
                            if let Some(&(nav, _, _)) = MainNav::CAPTURE_GROUP.get(*idx) {
                                this.select_nav(nav, window, cx);
                            }
                        })),
                )
        });

        let content = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .children(capture_subbar)
            .child(page_view);

        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .overflow_hidden()
            .child(title_bar)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(sidebar)
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_nav_is_dashboard_and_capture_group_routes_are_complete() {
        assert_eq!(MainNav::DEFAULT, MainNav::Dashboard);
        assert_eq!(MainNav::Dashboard.window_title(), "DockMapper — 系统监控");
        assert_eq!(MainNav::CAPTURE_GROUP.len(), 3);
        assert_eq!(MainNav::CAPTURE_GROUP[0].0, MainNav::CaptureSettings);
        assert_eq!(MainNav::CAPTURE_GROUP[1].0, MainNav::History);
        assert_eq!(MainNav::CAPTURE_GROUP[2].0, MainNav::Translation);
        for &(nav, _, _) in MainNav::CAPTURE_GROUP {
            assert!(nav.is_capture_group());
            assert!(nav.capture_group_index().is_some());
        }
        assert!(!MainNav::Dashboard.is_capture_group());
        assert!(!MainNav::TaskbarWidget.is_capture_group());
        assert!(!MainNav::Studio.is_capture_group());
        assert!(!MainNav::Settings.is_capture_group());
    }

    #[test]
    fn taskbar_widget_nav_is_placed_between_key_mapping_and_studio() {
        let order = MainNav::PRIMARY_SIDEBAR_ORDER;
        let key_idx = order
            .iter()
            .position(|&nav| nav == MainNav::KeyMapping)
            .expect("KeyMapping must exist in primary sidebar");
        let widget_idx = order
            .iter()
            .position(|&nav| nav == MainNav::TaskbarWidget)
            .expect("TaskbarWidget must exist in primary sidebar");
        let studio_idx = order
            .iter()
            .position(|&nav| nav == MainNav::Studio)
            .expect("Studio must exist in primary sidebar");

        assert_eq!(widget_idx, key_idx + 1);
        assert_eq!(studio_idx, widget_idx + 1);
        assert_eq!(MainNav::TaskbarWidget.title(), "任务栏挂件");
        assert_eq!(
            MainNav::TaskbarWidget.window_title(),
            "DockMapper — 任务栏挂件"
        );
    }
}
