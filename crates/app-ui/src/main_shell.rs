use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::pages::capture_settings::CaptureSettingsPage;
use crate::pages::desktop_pet::DesktopPetPage;
use crate::pages::clipboard::ClipboardPage;
use crate::pages::dashboard::DashboardPage;
use crate::pages::history::HistoryPage;
use crate::pages::key_mapper::KeyMapperPage;
use crate::pages::settings::{SettingsAndLogsPage, SettingsPageEvent};
use crate::pages::taskbar_widget::TaskbarWidgetPage;
use crate::pages::translation::TranslationSettingsPage;
use crate::pin_group_popup::PinGroupSwitcherPopup;
use crate::services::AppServices;
use crate::studio_shell::StudioShell;
use core_session::CoreSession;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem, SidebarToggleButton,
};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Size, StyledExt as _, TitleBar, h_flex, v_flex,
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
    PinGroups,
    Translation,
    Clipboard,
    KeyMapping,
    TaskbarWidget,
    DesktopPet,
    Studio,
    Settings,
}

impl MainNav {
    pub const DEFAULT: Self = Self::Dashboard;

    /// 一级功能导航顺序（效率组：截图/剪贴板/画板；系统组：系统监控/按键映射/任务栏挂件）。
    pub const PRIMARY_SIDEBAR_ORDER: &'static [Self] = &[
        Self::History,
        Self::Clipboard,
        Self::Studio,
        Self::DesktopPet,
        Self::Dashboard,
        Self::KeyMapping,
        Self::TaskbarWidget,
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
            Self::PinGroups => "贴图分组",
            Self::Translation => "翻译设置",
            Self::Clipboard => "剪贴板",
            Self::KeyMapping => "按键映射",
            Self::TaskbarWidget => "任务栏挂件",
            Self::DesktopPet => "桌面宠物",
            Self::Studio => "画板",
            Self::Settings => "常规设置",
        }
    }

    pub fn window_title(self) -> String {
        format!("DockMapper — {}", self.title())
    }

    pub fn is_capture_group(self) -> bool {
        matches!(
            self,
            Self::CaptureSettings | Self::History | Self::PinGroups | Self::Translation
        )
    }

    pub fn capture_group_index(self) -> Option<usize> {
        Self::CAPTURE_GROUP
            .iter()
            .position(|(nav, _, _)| *nav == self)
    }
}

/// 主应用窗口外壳：自定义 `TitleBar` + 重构后的左侧分组导航 + 右侧真实业务页。
pub struct MainShell {
    services: AppServices,
    active_nav: MainNav,
    last_capture_nav: MainNav,
    sidebar_collapsed_override: Option<bool>,
    studio: Option<Entity<StudioShell>>,
    dashboard: Option<Entity<DashboardPage>>,
    capture_settings: Option<Entity<CaptureSettingsPage>>,
    history: Option<Entity<HistoryPage>>,
    pin_groups: Option<Entity<PinGroupSwitcherPopup>>,
    clipboard: Option<Entity<ClipboardPage>>,
    key_mapper: Option<Entity<KeyMapperPage>>,
    taskbar_widget: Option<Entity<TaskbarWidgetPage>>,
    desktop_pet: Option<Entity<DesktopPetPage>>,
    translation: Option<Entity<TranslationSettingsPage>>,
    settings: Option<Entity<SettingsAndLogsPage>>,
    _settings_sub: Option<gpui_kit::gpui::Subscription>,
    _preview_sub: gpui_kit::gpui::Subscription,
}

impl MainShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dashboard = Some(cx.new(|cx| DashboardPage::new(services.clone(), window, cx)));
        let _preview_sub = cx
            .observe_global::<crate::components::antd::image_preview::ActiveImagePreview>(
                |_, cx| {
                    cx.notify();
                },
            );
        Self {
            services,
            active_nav: MainNav::DEFAULT,
            last_capture_nav: MainNav::History,
            sidebar_collapsed_override: None,
            studio: None,
            dashboard,
            capture_settings: None,
            history: None,
            pin_groups: None,
            clipboard: None,
            key_mapper: None,
            taskbar_widget: None,
            desktop_pet: None,
            translation: None,
            settings: None,
            _settings_sub: None,
            _preview_sub,
        }
    }

    pub fn has_pending_work(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.studio
            .as_ref()
            .is_some_and(|s| s.read(cx).has_pending_work())
    }

    pub fn save_all_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio.is_none() {
            return;
        }
        self.select_nav(MainNav::Studio, window, cx);
        if let Some(studio) = &self.studio {
            studio.update(cx, |studio, cx| studio.save_all_and_quit(window, cx));
        }
    }

    pub fn file_operation_busy(&self, cx: &gpui_kit::gpui::App) -> bool {
        self.studio
            .as_ref()
            .is_some_and(|s| s.read(cx).file_operation_busy())
    }

    /// 主窗口隐藏到系统托盘时调用：释放桌宠预览的第二套 D3D11 设备以及无未保存状态的只读重型页，降低常驻内存。
    pub fn release_background_resources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = &self.desktop_pet {
            page.update(cx, |p, cx| p.set_active(false, window, cx));
        }
        if self.active_nav != MainNav::History {
            self.history = None;
        }
        if self.active_nav != MainNav::Clipboard {
            self.clipboard = None;
        }
        if self.active_nav != MainNav::PinGroups {
            self.pin_groups = None;
        }
        if self.active_nav != MainNav::DesktopPet {
            self.desktop_pet = None;
        }
        if self.active_nav != MainNav::Studio && !self.has_pending_work(cx) {
            self.studio = None;
        }
    }

    pub fn select_nav(&mut self, nav: MainNav, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_nav == nav {
            return;
        }
        let refresh_capture_settings =
            nav == MainNav::CaptureSettings && self.capture_settings.is_some();
        let refresh_history = nav == MainNav::History && self.history.is_some();
        let refresh_pin_groups = nav == MainNav::PinGroups && self.pin_groups.is_some();
        let refresh_clipboard = nav == MainNav::Clipboard && self.clipboard.is_some();
        let refresh_taskbar_widget = nav == MainNav::TaskbarWidget && self.taskbar_widget.is_some();
        self.active_nav = nav;
        if nav.is_capture_group() {
            self.last_capture_nav = nav;
        }
        self.ensure_page(nav, window, cx);
        if let Some(page) = &self.history {
            page.update(cx, |p, cx| p.set_active(nav == MainNav::History, window, cx));
        }
        if let Some(page) = &self.clipboard {
            page.update(cx, |p, cx| p.set_active(nav == MainNav::Clipboard, window, cx));
        }
        if let Some(page) = &self.desktop_pet {
            page.update(cx, |p, cx| {
                p.set_active(nav == MainNav::DesktopPet, window, cx)
            });
        }
        if let Some(page) = &self.dashboard {
            page.update(cx, |p, cx| p.set_active(nav == MainNav::Dashboard, window, cx));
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
        if refresh_pin_groups {
            if let Some(page) = &self.pin_groups {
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
            MainNav::Studio => {
                if self.studio.is_none() {
                    self.studio = Some(cx.new(|cx| StudioShell::new(services, window, cx)));
                }
            }
            MainNav::Dashboard => {
                if self.dashboard.is_none() {
                    self.dashboard = Some(cx.new(|cx| DashboardPage::new(services, window, cx)));
                }
            }
            MainNav::CaptureSettings => {
                if self.capture_settings.is_none() {
                    let page = cx.new(|cx| {
                        let mut p = CaptureSettingsPage::new(services, window, cx);
                        p.set_embedded(true);
                        p
                    });
                    self.capture_settings = Some(page);
                }
            }
            MainNav::History => {
                if self.history.is_none() {
                    self.history = Some(cx.new(|cx| HistoryPage::new(services, window, cx)));
                }
            }
            MainNav::PinGroups => {
                if self.pin_groups.is_none() {
                    self.pin_groups = Some(
                        cx.new(|cx| PinGroupSwitcherPopup::new_embedded(services, window, cx)),
                    );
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
            MainNav::DesktopPet => {
                if self.desktop_pet.is_none() {
                    self.desktop_pet = Some(cx.new(|cx| DesktopPetPage::new(services, window, cx)));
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
        if let Some(page) = &self.desktop_pet {
            page.update(cx, |p, cx| p.reload_from_store(cx));
        }
        cx.notify();
    }

    pub fn open_new_studio_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_nav(MainNav::Studio, window, cx);
        if let Some(studio) = &self.studio {
            studio.update(cx, |studio, cx| {
                studio.open_new_blank_tab(window, cx);
            });
        }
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
        if let Some(studio) = &self.studio {
            studio.update(cx, |studio, cx| {
                studio.open_transferred_session(title, session, window, cx);
            });
        }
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
        if let Some(studio) = &self.studio {
            studio.update(cx, |studio, cx| {
                studio.open_image_path(title, path, window, cx);
            });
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

        let title_bar = TitleBar::new().child(
            h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    h_flex()
                        .id("titlebar-sidebar-toggle")
                        .items_center()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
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
                )
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .truncate()
                        .child(self.active_nav.window_title()),
                )
                .when(has_unsaved, |el| {
                    el.child(div().text_xs().text_color(muted).child("· 未保存"))
                }),
        );

        // 统一扁平一级导航：效率组（截图 / 剪贴板 / 画板） + 系统组（系统监控 / 按键映射 / 任务栏挂件）
        let shell_for_ctx = cx.entity().clone();
        let last_capture = self.last_capture_nav;
        let capture_item = SidebarMenuItem::new("截图").cursor_pointer()
            .id("nav-capture-group")
            .icon(icon(ActionIcon::Capture))
            .active(self.active_nav.is_capture_group())
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.active_nav.is_capture_group() {
                    this.select_nav(last_capture, window, cx);
                }
            }))
            .context_menu(move |mut menu, _window, _cx| {
                for &(nav, label, action) in MainNav::CAPTURE_GROUP {
                    let shell = shell_for_ctx.clone();
                    menu = menu.item(PopupMenuItem::new(label).icon(icon(action)).on_click(
                        move |_, window, cx| {
                            shell.update(cx, |this, cx| this.select_nav(nav, window, cx));
                        },
                    ));
                }
                menu
            });

        let productivity_menu = SidebarMenu::new()
            .child(capture_item)
            .child(
                SidebarMenuItem::new("剪贴板").cursor_pointer()
                    .id("nav-clipboard")
                    .icon(icon(ActionIcon::Clipboard))
                    .active(self.active_nav == MainNav::Clipboard)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Clipboard, window, cx)
                    })),
            )
            .child(
                SidebarMenuItem::new("画板").cursor_pointer()
                    .id("nav-studio")
                    .icon(icon(ActionIcon::Studio))
                    .active(self.active_nav == MainNav::Studio)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Studio, window, cx)
                    })),
            );

        let productivity_menu = productivity_menu.child(
            SidebarMenuItem::new("桌面宠物").cursor_pointer()
                .id("nav-desktop-pet")
                .icon(icon(ActionIcon::DesktopPet))
                .active(self.active_nav == MainNav::DesktopPet)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_nav(MainNav::DesktopPet, window, cx)
                })),
        );
        let system_menu = SidebarMenu::new()
            .child(
                SidebarMenuItem::new("系统监控").cursor_pointer()
                    .id("nav-dashboard")
                    .icon(icon(ActionIcon::Dashboard))
                    .active(self.active_nav == MainNav::Dashboard)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Dashboard, window, cx)
                    })),
            )
            .child(
                SidebarMenuItem::new("按键映射").cursor_pointer()
                    .id("nav-key-mapping")
                    .icon(icon(ActionIcon::KeyMapping))
                    .active(self.active_nav == MainNav::KeyMapping)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::KeyMapping, window, cx)
                    })),
            )
            .child(
                SidebarMenuItem::new("任务栏挂件").cursor_pointer()
                    .id("nav-taskbar-widget")
                    .icon(icon(ActionIcon::TaskbarWidget))
                    .active(self.active_nav == MainNav::TaskbarWidget)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::TaskbarWidget, window, cx)
                    })),
            );

        let settings_active = self.active_nav == MainNav::Settings;
        let active_bg = cx.theme().tokens.sidebar_accent;
        let active_fg = cx.theme().sidebar_accent_foreground;
        let footer_settings_btn =
            if collapsed {
                Button::new("nav-settings").cursor_pointer()
                    .with_size(Size::Small)
                    .w(px(32.0))
                    .h(px(32.0))
                    .p_0()
                    .rounded(cx.theme().radius)
                    .ghost()
                    .when(settings_active, |b| b.bg(active_bg).text_color(active_fg))
                    .icon(icon(ActionIcon::Settings))
                    .tooltip("常规设置与运行日志")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Settings, window, cx)
                    }))
            } else {
                Button::new("nav-settings").cursor_pointer()
                    .with_size(Size::Small)
                    .w_full()
                    .h(px(32.0))
                    .px_2()
                    .justify_start()
                    .rounded(cx.theme().radius)
                    .ghost()
                    .when(settings_active, |b| b.bg(active_bg).text_color(active_fg))
                    .icon(icon(ActionIcon::Settings))
                    .label("常规设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_nav(MainNav::Settings, window, cx)
                    }))
            };

        let quick_capture_btn = if collapsed {
            Button::new("sidebar-quick-capture").cursor_pointer()
                .primary()
                .with_size(Size::Small)
                .w(px(32.0))
                .h(px(32.0))
                .p_0()
                .rounded(cx.theme().radius)
                .icon(icon(ActionIcon::Capture))
                .tooltip("快速截图")
                .on_click(cx.listener(|this, _, _, _| {
                    this.services.router.trigger_screenshot();
                }))
        } else {
            Button::new("sidebar-quick-capture").cursor_pointer()
                .primary()
                .with_size(Size::Small)
                .w_full()
                .h(px(32.0))
                .rounded(cx.theme().radius)
                .label("快速截图")
                .on_click(cx.listener(|this, _, _, _| {
                    this.services.router.trigger_screenshot();
                }))
        };

        let sidebar = Sidebar::new("main-sidebar")
            .w(px(196.0))
            .h_full()
            .flex_shrink_0()
            .collapsible(true)
            .collapsed(collapsed)
            .header(h_flex().w_full().justify_center().child(quick_capture_btn))
            .child(SidebarGroup::new("效率").child(productivity_menu))
            .child(SidebarGroup::new("系统").child(system_menu))
            .footer(
                h_flex()
                    .w_full()
                    .justify_center()
                    .child(footer_settings_btn),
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
            MainNav::PinGroups => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.pin_groups.clone()),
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
                .children(self.studio.clone()),
            MainNav::DesktopPet => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.desktop_pet.clone()),
            MainNav::Settings => div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .children(self.settings.clone()),
        };

        // 统一「截图中心」单层 7-Tab 顶栏（历史 | 常规 | 截屏与标注 | 贴图与长截图 | 水印与取色 | 贴图分组 | 翻译）
        let capture_hub_bar = self.active_nav.is_capture_group().then(|| {
            let selected_tab = match self.active_nav {
                MainNav::History => 0,
                MainNav::CaptureSettings => {
                    let sub = self
                        .capture_settings
                        .as_ref()
                        .map(|p| p.read(cx).active_tab())
                        .unwrap_or(0);
                    1 + sub.min(3)
                }
                MainNav::PinGroups => 5,
                MainNav::Translation => 6,
                _ => 0,
            };
            h_flex()
                .flex_shrink_0()
                .w_full()
                .px_5()
                .py_2()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(
                    TabBar::new("capture-hub-tabs")
                        .pill()
                        .with_size(Size::Small)
                        .selected_index(selected_tab)
                        .child(Tab::new().cursor_pointer().label("历史"))
                        .child(Tab::new().cursor_pointer().label("常规"))
                        .child(Tab::new().cursor_pointer().label("截屏与标注"))
                        .child(Tab::new().cursor_pointer().label("贴图与长截图"))
                        .child(Tab::new().cursor_pointer().label("水印与取色"))
                        .child(Tab::new().cursor_pointer().label("贴图分组"))
                        .child(Tab::new().cursor_pointer().label("翻译"))
                        .on_click(cx.listener(|this, idx: &usize, window, cx| match *idx {
                            0 => this.select_nav(MainNav::History, window, cx),
                            1..=4 => {
                                this.select_nav(MainNav::CaptureSettings, window, cx);
                                if let Some(page) = &this.capture_settings {
                                    page.update(cx, |p, cx| p.set_active_tab(*idx - 1, cx));
                                }
                            }
                            5 => this.select_nav(MainNav::PinGroups, window, cx),
                            6 => this.select_nav(MainNav::Translation, window, cx),
                            _ => {}
                        })),
                )
        });

        let content = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .children(capture_hub_bar)
            .child(crate::components::antd::motion::fade_slide_in(
                page_view,
                ("main-page-enter", self.active_nav as usize),
            ));

        let active_lightbox = crate::components::antd::image_preview::active_image_preview(cx);

        v_flex()
            .relative()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .overflow_hidden()
            .child(title_bar)
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(sidebar)
                    .child(content)
                    .when_some(active_lightbox, |el, modal| {
                        el.child(crate::components::antd::motion::fade_in_fast(
                            div().absolute().inset_0().size_full().child(modal),
                            "uimg-lightbox-enter",
                        ))
                    }),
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
    fn taskbar_widget_nav_is_placed_after_key_mapping_in_system_group() {
        let order = MainNav::PRIMARY_SIDEBAR_ORDER;
        let key_idx = order
            .iter()
            .position(|&nav| nav == MainNav::KeyMapping)
            .expect("KeyMapping must exist in primary sidebar");
        let widget_idx = order
            .iter()
            .position(|&nav| nav == MainNav::TaskbarWidget)
            .expect("TaskbarWidget must exist in primary sidebar");

        assert_eq!(widget_idx, key_idx + 1);
        assert_eq!(MainNav::TaskbarWidget.title(), "任务栏挂件");
        assert_eq!(
            MainNav::TaskbarWidget.window_title(),
            "DockMapper — 任务栏挂件"
        );
    }
}
