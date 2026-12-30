use crate::{
    icons::{ActionIcon, icon},
    components::{
        antd::{
            badge::{BadgeStatus, StatusBadge},
            number_stepper::NumberStepper,
            segmented::Segmented,
            setting_row::{SettingFlexCard, SettingPairCard},
        },
        page_header::page_header,
    },
    services::AppServices,
};
use gpui_kit::{
    component::{
        ActiveTheme as _, Sizable as _, Size, WindowExt as _,
        button::{Button, ButtonVariants as _},
        group_box::{GroupBox, GroupBoxVariants as _},
        h_flex,
        notification::Notification,
        scroll::ScrollableElement as _,
        switch::Switch,
        tab::{Tab, TabBar},
        v_flex,
    },
    gpui::{
        Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement, Render, Styled,
        Task, Window, canvas, div, prelude::FluentBuilder as _, px,
    },
};
use platform_win32::desktop_pet::{
    Status,
    engine::{Engine, Input, Pose},
    motion::PreviewPreset,
    preview::{self, Preview},
};
use raw_window_handle::RawWindowHandle;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use storage::desktop_pet::{DesktopPetConfig, DesktopPetWeather};

#[derive(Default)]
struct PreviewState {
    native: Option<Preview>,
    error: Option<String>,
}
impl PreviewState {
    fn hide(&self) {
        if let Some(p) = &self.native {
            p.hide();
        }
    }
}

pub struct DesktopPetPage {
    services: AppServices,
    config: DesktopPetConfig,
    status: Status,
    apply_gen: u64,
    pending_applies: u32,
    error: Option<String>,
    active: bool,
    engine: Engine,
    start: Instant,
    last: f64,
    pose: Pose,
    origin: Arc<Mutex<[f32; 2]>>,
    preview: Arc<Mutex<PreviewState>>,
    preview_paused: bool,
    slow: bool,
    bones: bool,
    preview_clock: f64,
    demo: Option<(PreviewPreset, f64)>,
    preview_pointer: Option<[f64; 2]>,
    manual_pause: Option<platform_win32::desktop_pet::Suspension>,
    _tick: Task<()>,
}
impl DesktopPetPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (config, status, error) = match services.desktop_pet.snapshot() {
            Ok(s) => (s.config, s.status, None),
            Err(e) => (DesktopPetConfig::default(), Status::default(), Some(e)),
        };
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this
                    .update_in(cx, |p, _, cx| {
                        if !p.active {
                            return;
                        }
                        if let Ok(snapshot) = p.services.desktop_pet.snapshot() {
                            let mut changed = p.status.running != snapshot.status.running
                                || p.status.paused != snapshot.status.paused
                                || p.status.error != snapshot.status.error;
                            p.status = snapshot.status;
                            if p.pending_applies == 0 && p.config != snapshot.config {
                                p.config = snapshot.config;
                                changed = true;
                            }
                            if changed {
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            services,
            config,
            status,
            apply_gen: 0,
            pending_applies: 0,
            error,
            active: true,
            engine: Engine::new(220.0, 170.0, 0.0),
            start: Instant::now(),
            last: 0.0,
            pose: Pose::default(),
            origin: Arc::new(Mutex::new([0.0; 2])),
            preview: Arc::new(Mutex::new(PreviewState::default())),
            preview_paused: false,
            slow: false,
            bones: false,
            preview_clock: 0.0,
            demo: None,
            preview_pointer: None,
            manual_pause: None,
            _tick: tick,
        }
    }
    pub fn set_active(&mut self, active: bool, _window: &mut Window, _cx: &mut Context<Self>) {
        self.active = active;
        if !active {
            if let Ok(mut state) = self.preview.lock() {
                // 切离桌面宠物页时彻底销毁第二套 D3D11/DirectComposition 预览设备，避免常驻 GPU/驱动内存。
                state.native = None;
            }
        }
        self.last = self.start.elapsed().as_secs_f64();
    }
    fn advance_preview(&mut self, now: f64) {
        let dt = (now - self.last).clamp(0.0, 0.12);
        self.last = now;
        if self.preview_paused || !self.active {
            return;
        }
        let dt = dt * if self.slow { 0.25 } else { 1.0 };
        self.preview_clock += dt;
        if let Some((preset, since)) = self.demo {
            let mut pose = preset.sample(
                (self.preview_clock - since) as f32,
                self.preview_clock as f32,
                -0.96,
            );
            // Attentively track the mouse in the preview without cancelling the active tab.
            if let Some([mx, my]) = self.preview_pointer {
                if !matches!(
                    pose.kind,
                    platform_win32::desktop_pet::engine::Action::Sleep
                        | platform_win32::desktop_pet::engine::Action::Roll
                        | platform_win32::desktop_pet::engine::Action::Spin
                        | platform_win32::desktop_pet::engine::Action::Play
                ) && pose.ball_3d.is_none()
                {
                    let dx = mx - self.engine.x;
                    let dy = my - self.engine.y;
                    if dx.hypot(dy) > 4.0 {
                        let ptr_h =
                            dx.atan2(dy / platform_win32::desktop_pet::engine::ELEVATION_SIN);
                        let rel = (ptr_h - pose.heading as f64)
                            .sin()
                            .atan2((ptr_h - pose.heading as f64).cos())
                            .clamp(-1.18, 1.18);
                        pose.look = rel as f32;
                        pose.look_pitch = (dy / 260.0).clamp(-0.34, 0.34) as f32;
                    }
                }
            }
            self.pose = pose;
        } else {
            self.engine.set_weather(self.config.weather.as_u8());
            self.pose = self
                .engine
                .step(self.preview_clock, dt, self.config.size as f64 / 100.0);
        }
        self.pose.weather = self.config.weather.as_u8();
    }
    fn event(&mut self, event: Input) {
        if self.demo.is_some() {
            return;
        }
        self.engine.input(event, self.preview_clock);
    }
    pub fn reload_from_store(&mut self, cx: &mut Context<Self>) {
        self.apply_gen = self.apply_gen.wrapping_add(1);
        self.manual_pause = None;
        self.error = None;
        match self.services.desktop_pet.snapshot() {
            Ok(snapshot) => {
                self.config = snapshot.config;
                self.status = snapshot.status;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
        cx.notify();
    }

    fn apply(&mut self, mut next: DesktopPetConfig, window: &mut Window, cx: &mut Context<Self>) {
        next.normalize();
        // 乐观即时更新本地状态：点击瞬间零延迟响应，绝不插入临时提示行或闪烁置灰导致页面抖动
        self.config = next.clone();
        self.error = None;
        self.apply_gen = self.apply_gen.wrapping_add(1);
        let seq = self.apply_gen;
        self.pending_applies = self.pending_applies.saturating_add(1);
        let bridge = self.services.desktop_pet.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { bridge.apply(next).and_then(|()| bridge.snapshot()) })
                .await;
            if let Err(e) = this.update_in(cx, |p, window, cx| {
                p.pending_applies = p.pending_applies.saturating_sub(1);
                if seq != p.apply_gen {
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        p.config = snapshot.config;
                        p.status = snapshot.status;
                    }
                    Err(e) => {
                        if let Ok(snapshot) = p.services.desktop_pet.snapshot() {
                            p.config = snapshot.config;
                            p.status = snapshot.status;
                        }
                        p.error = Some(e.clone());
                        window.push_notification(Notification::error(e), cx);
                    }
                }
                cx.notify();
            }) {
                tracing::debug!("陪伴设置页面已关闭：{e}");
            }
        })
        .detach();
        cx.notify();
    }
}
impl Render for DesktopPetPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance_preview(self.start.elapsed().as_secs_f64());
        if self.active && !self.preview_paused {
            window.request_animation_frame();
        }
        let (badge, label) = if self.status.error.is_some() {
            (BadgeStatus::Danger, "运行异常".to_string())
        } else if !self.status.paused.is_empty() {
            (
                BadgeStatus::Info,
                format!("已暂停：{}", self.status.paused.join("、")),
            )
        } else if self.status.running {
            (BadgeStatus::Success, "正在陪伴".into())
        } else {
            (BadgeStatus::Default, "已关闭".into())
        };
        let header = page_header(
            "桌面宠物",
            None,
            Some(StatusBadge::new(badge, label).into_any_element()),
            None,
            None,
            cx,
        );
        let origin = self.origin.clone();
        let scale = self.config.size as f32 / 100.0;
        let native = self.preview.clone();
        let prepaint_native = native.clone();
        let pose = self.pose;
        let bones = self.bones;
        let active = self.active;
        let parent = raw_window_handle::HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            });
        let position = [
            self.engine.x as f32 - preview::ANCHOR[0] * scale,
            self.engine.y as f32 - preview::ANCHOR[1] * scale,
        ];
        let preview = div()
            .id("companion-preview")
            .relative()
            .w_full()
            .h(px(300.0))
            .overflow_hidden()
            .rounded(gpui_kit::component::theme::Theme::global(cx).radius_lg)
            .bg(cx.theme().secondary)
            .child(
                canvas(
                    move |bounds, window, _| {
                        if let Ok(mut o) = origin.lock() {
                            *o = [bounds.origin.x.into(), bounds.origin.y.into()];
                        }
                        let mask = window.content_mask().bounds;
                        if bounds.origin.x + bounds.size.width <= mask.origin.x
                            || bounds.origin.y + bounds.size.height <= mask.origin.y
                            || bounds.origin.x >= mask.origin.x + mask.size.width
                            || bounds.origin.y >= mask.origin.y + mask.size.height
                        {
                            if let Ok(state) = prepaint_native.lock() {
                                state.hide();
                            }
                        }
                    },
                    move |bounds, _, window, _| {
                        if !active {
                            return;
                        }
                        let Ok(mut state) = native.lock() else { return };
                        if state.error.is_some() {
                            return;
                        }
                        let Some(parent) = parent else {
                            state.error = Some("无法取得预览窗口句柄".into());
                            return;
                        };
                        if state.native.as_ref().is_some_and(|p| p.parent() != parent) {
                            state.native = None;
                        }
                        if state.native.is_none() {
                            match Preview::new(parent) {
                                Ok(p) => state.native = Some(p),
                                Err(e) => {
                                    state.error = Some(e);
                                    return;
                                }
                            }
                        }
                        let dpi = window.scale_factor();
                        let mask = window.content_mask().bounds;
                        let left = f32::from(bounds.origin.x);
                        let top = f32::from(bounds.origin.y);
                        let width = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        let x = left
                            + position[0].clamp(0.0, (width - preview::WIDTH * scale).max(0.0));
                        let y = top
                            + position[1].clamp(0.0, (height - preview::HEIGHT * scale).max(0.0));
                        let clip_left = left.max(f32::from(mask.origin.x));
                        let clip_top = top.max(f32::from(mask.origin.y));
                        let clip_right =
                            (left + width).min(f32::from(mask.origin.x + mask.size.width));
                        let clip_bottom =
                            (top + height).min(f32::from(mask.origin.y + mask.size.height));
                        if clip_right <= clip_left || clip_bottom <= clip_top {
                            state.hide();
                            return;
                        }
                        if let Some(p) = state.native.as_mut() {
                            if let Err(e) = p.present(
                                &pose,
                                scale * dpi,
                                (clip_left * dpi).round() as i32,
                                (clip_top * dpi).round() as i32,
                                bones,
                                [
                                    (clip_right - clip_left) / scale,
                                    (clip_bottom - clip_top) / scale,
                                ],
                                [
                                    (x - clip_left) / scale + preview::ANCHOR[0],
                                    (y - clip_top) / scale + preview::ANCHOR[1],
                                ],
                            ) {
                                p.hide();
                                state.error = Some(e);
                            }
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_move(
                cx.listener(|p, event: &gpui_kit::gpui::MouseMoveEvent, _, _| {
                    let origin = p.origin.lock().map(|o| *o).unwrap_or([0.0; 2]);
                    let mx = (f32::from(event.position.x) - origin[0]) as f64;
                    let my = (f32::from(event.position.y) - origin[1]) as f64;
                    p.preview_pointer = Some([mx, my]);
                    p.event(Input::Move(mx, my));
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, event: &gpui_kit::gpui::MouseDownEvent, _, _| {
                    let origin = p.origin.lock().map(|o| *o).unwrap_or([0.0; 2]);
                    p.event(Input::Move(
                        (f32::from(event.position.x) - origin[0]) as f64,
                        (f32::from(event.position.y) - origin[1]) as f64,
                    ));
                    p.event(Input::Button(true));
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, _, _| {
                    p.event(Input::Button(false));
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|p, _, _, _| {
                    if p.demo.is_none() {
                        p.engine.input(Input::Button(false), p.preview_clock);
                    }
                }),
            )
            .on_scroll(cx.listener(|p, event: &gpui_kit::gpui::ScrollEvent, _, _| {
                p.event(Input::Wheel(
                    f32::from(event.delta.pixel_delta(px(24.0)).y) as f64 / 24.0,
                ));
            }));
        let preview_error = self.preview.lock().ok().and_then(|s| s.error.clone());
        let error = self
            .error
            .clone()
            .or(self.status.error.clone())
            .or(preview_error.clone());
        let controls = h_flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("puppy-preview-pause").cursor_pointer()
                    .ghost()
                    .with_size(Size::Small)
                    .icon(icon(if self.preview_paused { ActionIcon::Resume } else { ActionIcon::Pause }))
                    .tooltip(if self.preview_paused {
                        "播放预览"
                    } else {
                        "暂停预览"
                    })
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.preview_paused = !p.preview_paused;
                        cx.notify();
                    })),
            )
            .child(
                Segmented::new("puppy-preview-speed")
                    .small()
                    .options(["0.25×", "1×"])
                    .selected(usize::from(!self.slow))
                    .on_change(cx.listener(|p, index: &usize, _, cx| {
                        p.slow = *index == 0;
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("puppy-preview-bones")
                    .with_size(Size::Small)
                    .label("显示骨骼")
                    .checked(self.bones)
                    .on_change(cx.listener(|p, checked: &bool, _, cx| {
                        p.bones = *checked;
                        cx.notify();
                    })),
            )
            .when(preview_error.is_some(), |d| {
                d.child(
                    Button::new("puppy-preview-retry").cursor_pointer()
                        .label("重试预览")
                        .on_click(cx.listener(|p, _, _, cx| {
                            if let Ok(mut s) = p.preview.lock() {
                                s.native = None;
                                s.error = None;
                            }
                            cx.notify();
                        })),
                )
            });
        // Curated 3D Shiba combo tabs; transient sub-action shows in the status label.
        let selected_tab = self
            .demo
            .and_then(|(preset, _)| {
                PreviewPreset::ALL
                    .iter()
                    .position(|p| *p == preset)
                    .map(|index| index + 1)
            })
            .unwrap_or(0);
        let actions = TabBar::new("puppy-preview-action-tabs")
            .pill()
            .with_size(Size::Small)
            .w_full()
            .min_w_0()
            .selected_index(selected_tab)
            .child(Tab::new().cursor_pointer().label("互动跟随"))
            .children(
                PreviewPreset::ALL
                    .into_iter()
                    .map(|preset| Tab::new().cursor_pointer().label(preset.label())),
            )
            .on_click(cx.listener(|p, index: &usize, _, cx| {
                if *index == 0 {
                    p.demo = None;
                } else if let Some(&preset) = PreviewPreset::ALL.get(*index - 1) {
                    p.demo = Some((preset, p.preview_clock));
                }
                p.preview_paused = false;
                cx.notify();
            }));
        let current_action_label = self.pose.kind.label().to_string();
        v_flex().size_full().child(header).child(
            v_flex()
                .id("companion-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px(px(crate::themes::tokens::page_px(cx)))
                .py(px(crate::themes::tokens::page_py(cx)))
                .gap(px(crate::themes::tokens::section_gap(cx)))
                .when_some(error, |d, e| {
                    d.child(div().text_color(cx.theme().danger).child(e))
                })
                .child(
                    crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
                        .id("companion-settings")
                        .fill()
                        .min_w_0()
                        .title("桌面陪伴")
                        .child(
                            SettingFlexCard::new()
                                .child(
                                    Switch::new("companion-enabled").cursor_pointer()
                                        .with_size(Size::Small)
                                        .checked(self.config.enabled)
                                        .label("启用桌面宠物")
                                        .on_click(cx.listener(|p, value: &bool, window, cx| {
                                            let mut next = p.config.clone();
                                            next.enabled = *value;
                                            p.apply(next, window, cx);
                                        })),
                                )
                                .child(
                                    Switch::new("companion-hide-on-capture").cursor_pointer()
                                        .with_size(Size::Small)
                                        .checked(self.config.hide_on_capture)
                                        .label("截屏时隐藏桌面宠物")
                                        .on_click(cx.listener(|p, value: &bool, window, cx| {
                                            let mut next = p.config.clone();
                                            next.hide_on_capture = *value;
                                            p.apply(next, window, cx);
                                        })),
                                )
                                .child(
                                    Switch::new("companion-pointer").cursor_pointer()
                                        .with_size(Size::Small)
                                        .checked(self.config.replace_pointer)
                                        .label("红点替代系统光标")
                                        .on_click(cx.listener(|p, value: &bool, window, cx| {
                                            let mut next = p.config.clone();
                                            next.replace_pointer = *value;
                                            p.apply(next, window, cx);
                                        })),
                                ),
                        )
                        .child(
                            SettingPairCard::new()
                                .item(
                                    "桌宠大小",
                                    NumberStepper::new("companion-size", self.config.size as i32)
                                        .range(
                                            DesktopPetConfig::MIN_SIZE as i32,
                                            DesktopPetConfig::MAX_SIZE as i32,
                                        )
                                        .step(5)
                                        .on_change(cx.listener(|p, value: &i32, window, cx| {
                                            let mut next = p.config.clone();
                                            next.size = *value as u16;
                                            next.normalize();
                                            p.apply(next, window, cx);
                                        })),
                                )
                                .item(
                                    "停驻区 (%)",
                                    NumberStepper::new(
                                        "companion-pet-zone",
                                        self.config.pet_zone_percent as i32,
                                    )
                                    .range(
                                        DesktopPetConfig::MIN_PET_ZONE_PERCENT as i32,
                                        DesktopPetConfig::MAX_PET_ZONE_PERCENT as i32,
                                    )
                                    .step(10)
                                    .on_change(cx.listener(|p, value: &i32, window, cx| {
                                        let mut next = p.config.clone();
                                        next.pet_zone_percent = *value as u16;
                                        next.normalize();
                                        p.apply(next, window, cx);
                                    })),
                                )
                                .item(
                                    "天气氛围",
                                    Segmented::new("companion-weather")
                                        .small()
                                        .selected(self.config.weather.as_u8() as usize)
                                        .options(DesktopPetWeather::ALL.iter().map(|w| w.label()))
                                        .on_change(cx.listener(|p, index: &usize, window, cx| {
                                            if let Some(&weather) =
                                                DesktopPetWeather::ALL.get(*index)
                                            {
                                                let mut next = p.config.clone();
                                                next.weather = weather;
                                                p.apply(next, window, cx);
                                            }
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("companion-pause").cursor_pointer()
                                        .when(self.manual_pause.is_some(), |b| b.primary())
                                        .label(if self.manual_pause.is_some() {
                                            "继续陪伴"
                                        } else {
                                            "暂停陪伴"
                                        })
                                        .on_click(cx.listener(|p, _, _, cx| {
                                            if p.manual_pause.take().is_none() {
                                                match p.services.desktop_pet.suspend("用户暂停")
                                                {
                                                    Ok(token) => p.manual_pause = Some(token),
                                                    Err(e) => p.error = Some(e),
                                                }
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    crate::themes::tokens::dense_group_box(GroupBox::new(), cx)
                        .id("companion-preview-card")
                        .fill()
                        .min_w_0()
                        .title("互动预览")
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("当前动作：{current_action_label}")))
                        .child(controls)
                        .child(actions)
                        .child(preview),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("互动：轻抚头/背眯眼翻肚 · 逗尾追尾 · 双击扑击 · 拖拽抛球 · 静置角落团睡"),
                ),
        )
    }
}
