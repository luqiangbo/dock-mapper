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
    const ALL: &'static [(MainNav, &'static str, &'static str)] = &[
        (MainNav::Studio, "工作台", "FigCraft 多标签画板"),
        (MainNav::Dashboard, "系统监控", "M4b 交付：CPU / 内存 / GPU / 网络实时图表"),
        (MainNav::History, "截图历史", "M4b 交付：虚拟列表、收藏筛选与转入工作台"),
        (MainNav::Clipboard, "剪贴板", "M4b 交付：文本/图片分类检索与 Quick Paste"),
        (MainNav::KeyMapping, "按键映射", "M4b 交付：运行时规则表与 Scancode Map 管理"),
        (MainNav::Translation, "翻译设置", "M4b 交付：多源/AI 翻译配置与术语表编辑器"),
        (MainNav::Settings, "设置与日志", "M4b 交付：快捷键、存储目录与实时运行日志"),
    ];
}

/// 主应用窗口外壳：左侧模块导航（Studio 工作台 + M4b 效率页入口占位）与右侧内容区。
pub struct MainShell {
    services: AppServices,
    active_nav: MainNav,
    studio: Entity<StudioShell>,
}

impl MainShell {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let studio = cx.new(|cx| StudioShell::new(services.clone(), window, cx));
        Self {
            services,
            active_nav: MainNav::Studio,
            studio,
        }
    }

    pub fn open_transferred_session(
        &mut self,
        title: String,
        session: Arc<CoreSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_nav = MainNav::Studio;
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
        self.active_nav = MainNav::Studio;
        self.studio.update(cx, |studio, cx| {
            studio.open_image_path(title, path, window, cx);
        });
        cx.notify();
    }

    fn render_m4b_placeholder(&self, nav: MainNav, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, title, desc) = MainNav::ALL
            .iter()
            .find(|(n, _, _)| *n == nav)
            .copied()
            .unwrap_or((MainNav::Dashboard, "模块", "M4b 阶段交付"));
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .w(px(460.0))
                    .p_5()
                    .gap_3()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(border)
                    .child(div().text_base().font_semibold().child(title))
                    .child(div().text_sm().text_color(muted).child(desc))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("底层数据存储与 Win32 后台服务已在当前会话完成初始化与挂载，前端效率页将在阶段 M4b 补齐。"),
                    )
                    .child(
                        h_flex().gap_2().child(
                            Button::new("back-to-studio")
                                .with_size(Size::Small)
                                .primary()
                                .label("返回 Studio 工作台")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_nav = MainNav::Studio;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
    }
}

impl Render for MainShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        let mut nav_col = v_flex().gap_1();
        for (idx, &(nav, label, _)) in MainNav::ALL.iter().enumerate() {
            nav_col = nav_col.child(
                Button::new(("main-nav", idx))
                    .with_size(Size::Small)
                    .ghost()
                    .w_full()
                    .toggled(self.active_nav == nav)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_nav = nav;
                        cx.notify();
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
                    .child(div().text_xs().text_color(muted).child("Pure-Rust M4a")),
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
            MainNav::Studio => div().flex_1().h_full().overflow_hidden().child(self.studio.clone()),
            other => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.render_m4b_placeholder(other, cx)),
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
