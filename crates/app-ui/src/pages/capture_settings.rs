use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::layout::Breakpoint;
use crate::services::{AppServices, GeneralSettingsSnapshot, RecordOutputFormat};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, Size, StyledExt as _,
    WindowExt as _,
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    separator::Separator,
    tag::Tag,
    v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use std::path::PathBuf;

#[derive(Clone, Debug)]
struct FormatOption {
    format: RecordOutputFormat,
    label: SharedString,
}

impl SelectItem for FormatOption {
    type Value = RecordOutputFormat;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.format
    }
}

#[derive(Clone, Debug)]
struct FpsOption {
    fps: u32,
    label: SharedString,
}

impl SelectItem for FpsOption {
    type Value = u32;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.fps
    }
}

fn format_options() -> Vec<FormatOption> {
    vec![
        FormatOption {
            format: RecordOutputFormat::Mp4H264,
            label: "MP4 (H.264 硬件编码)".into(),
        },
        FormatOption {
            format: RecordOutputFormat::AnimatedWebp,
            label: "WebP 动图".into(),
        },
    ]
}

fn fps_options() -> Vec<FpsOption> {
    [15u32, 24, 30, 60]
        .into_iter()
        .map(|fps| FpsOption {
            fps,
            label: format!("{fps} FPS").into(),
        })
        .collect()
}

/// 截图与录屏设置页。
pub struct CaptureSettingsPage {
    services: AppServices,
    draft: GeneralSettingsSnapshot,
    saved_snapshot: GeneralSettingsSnapshot,
    shot_hotkey: Entity<InputState>,
    ocr_hotkey: Entity<InputState>,
    rec_hotkey: Entity<InputState>,
    save_dir_input: Entity<InputState>,
    prefix_input: Entity<InputState>,
    format_select: Entity<SelectState<Vec<FormatOption>>>,
    fps_select: Entity<SelectState<Vec<FpsOption>>>,
    quality_slider: Entity<SliderState>,
    hotkey_warnings: Vec<String>,
    _subs: Vec<Subscription>,
}

impl CaptureSettingsPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = services.settings.load_settings();

        let shot_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Control+1")
                .default_value(draft.screenshot_shortcut.clone())
        });
        let ocr_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Ctrl+Alt+O")
                .default_value(draft.quick_ocr_shortcut.clone())
        });
        let rec_hotkey = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("例如 Ctrl+Alt+R")
                .default_value(draft.record_region_shortcut.clone())
        });
        let save_dir_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("保存目录")
                .default_value(draft.save_directory.to_string_lossy().to_string())
        });
        let prefix_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("DockMapper")
                .default_value(draft.filename_prefix.clone())
        });

        let fmt_opts = format_options();
        let fmt_idx = fmt_opts
            .iter()
            .position(|o| o.format == draft.record_format)
            .unwrap_or(0);
        let format_select = cx.new(|cx| {
            SelectState::new(fmt_opts, Some(IndexPath::new(fmt_idx)), window, cx)
        });

        let fps_opts = fps_options();
        let fps_idx = fps_opts
            .iter()
            .position(|o| o.fps == draft.record_fps)
            .or_else(|| {
                fps_opts
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, o)| o.fps.abs_diff(draft.record_fps))
                    .map(|(i, _)| i)
            })
            .unwrap_or(2);
        let fps_select = cx.new(|cx| {
            SelectState::new(fps_opts, Some(IndexPath::new(fps_idx)), window, cx)
        });

        let quality_slider = cx.new(|_| {
            SliderState::new()
                .min(40.0)
                .max(100.0)
                .step(5.0)
                .default_value(draft.record_quality.clamp(40.0, 100.0))
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &format_select,
            |this, _, ev: &SelectEvent<Vec<FormatOption>>, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = ev {
                    this.draft.record_format = *fmt;
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &fps_select,
            |this, _, ev: &SelectEvent<Vec<FpsOption>>, cx| {
                if let SelectEvent::Confirm(Some(fps)) = ev {
                    this.draft.record_fps = (*fps).clamp(15, 60);
                    cx.notify();
                }
            },
        ));
        subs.push(
            cx.subscribe(&quality_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
                };
                this.draft.record_quality = val.clamp(40.0, 100.0);
                cx.notify();
            }),
        );
        for input in [
            &shot_hotkey,
            &ocr_hotkey,
            &rec_hotkey,
            &save_dir_input,
            &prefix_input,
        ] {
            subs.push(cx.subscribe(input, |_, _, ev, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }

        Self {
            services,
            saved_snapshot: draft.clone(),
            draft,
            shot_hotkey,
            ocr_hotkey,
            rec_hotkey,
            save_dir_input,
            prefix_input,
            format_select,
            fps_select,
            quality_slider,
            hotkey_warnings: Vec::new(),
            _subs: subs,
        }
    }

    pub fn reload_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.services.settings.load_settings();
        self.sync_inputs_from_draft(saved, window, cx);
    }

    fn collect_capture_fields(
        &self,
        base: &GeneralSettingsSnapshot,
        cx: &Context<Self>,
    ) -> GeneralSettingsSnapshot {
        let mut next = base.clone();
        next.screenshot_shortcut = self.shot_hotkey.read(cx).value().trim().to_string();
        next.quick_ocr_shortcut = self.ocr_hotkey.read(cx).value().trim().to_string();
        next.record_region_shortcut = self.rec_hotkey.read(cx).value().trim().to_string();
        let dir_text = self.save_dir_input.read(cx).value().trim().to_string();
        if !dir_text.is_empty() {
            next.save_directory = PathBuf::from(dir_text);
        }
        next.filename_prefix = self.prefix_input.read(cx).value().trim().to_string();
        next.record_format = self.draft.record_format;
        next.record_fps = self.draft.record_fps;
        next.record_quality = self.draft.record_quality;
        next.record_include_cursor = self.draft.record_include_cursor;
        next
    }

    fn is_dirty(&self, cx: &Context<Self>) -> bool {
        let current = self.collect_capture_fields(&self.saved_snapshot, cx);
        current != self.saved_snapshot
    }

    fn sync_inputs_from_draft(
        &mut self,
        snap: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shot_hotkey.update(cx, |i, cx| {
            i.set_value(snap.screenshot_shortcut.clone(), window, cx)
        });
        self.ocr_hotkey.update(cx, |i, cx| {
            i.set_value(snap.quick_ocr_shortcut.clone(), window, cx)
        });
        self.rec_hotkey.update(cx, |i, cx| {
            i.set_value(snap.record_region_shortcut.clone(), window, cx)
        });
        self.save_dir_input.update(cx, |i, cx| {
            i.set_value(
                snap.save_directory.to_string_lossy().to_string(),
                window,
                cx,
            )
        });
        self.prefix_input.update(cx, |i, cx| {
            i.set_value(snap.filename_prefix.clone(), window, cx)
        });
        self.format_select
            .update(cx, |s, cx| s.set_selected_value(&snap.record_format, window, cx));
        let nearest_fps = [15u32, 24, 30, 60]
            .into_iter()
            .min_by_key(|f| f.abs_diff(snap.record_fps))
            .unwrap_or(30);
        self.fps_select
            .update(cx, |s, cx| s.set_selected_value(&nearest_fps, window, cx));
        self.quality_slider
            .update(cx, |s, cx| s.set_value(snap.record_quality, window, cx));
        self.saved_snapshot = snap.clone();
        self.draft = snap;
        cx.notify();
    }

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.services.settings.load_settings();
        let next = self.collect_capture_fields(&latest, cx);
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.hotkey_warnings = warnings.clone();
                self.sync_inputs_from_draft(saved, window, cx);
                if warnings.is_empty() {
                    window.push_notification(Notification::success("设置已保存"), cx);
                } else {
                    window.push_notification(
                        Notification::warning(format!("已保存，热键冲突：{}", warnings.join("；"))),
                        cx,
                    );
                }
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("保存失败：{err}")), cx);
            }
        }
    }

    fn pick_save_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择保存目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(dir) = paths.into_iter().next() {
                    if let Err(err) = this.update_in(cx, |view, window, cx| {
                        view.draft.save_directory = dir.clone();
                        view.save_dir_input.update(cx, |i, cx| {
                            i.set_value(dir.to_string_lossy().to_string(), window, cx);
                        });
                        cx.notify();
                    }) {
                        tracing::debug!("目录选择回写时视图已释放：{err}");
                    }
                }
            }
        })
        .detach();
    }
}

impl Render for CaptureSettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = Breakpoint::from_window(window).is_compact();
        let fg = cx.theme().foreground;
        let dirty = self.is_dirty(cx);
        let webp = self.draft.record_format == RecordOutputFormat::AnimatedWebp;

        let field = |label: &'static str, input: &Entity<InputState>| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(div().text_sm().font_medium().text_color(fg).child(label))
                .child(Input::new(input).with_size(Size::Small))
        };

        let header = page_header(
            "截图设置",
            None,
            None,
            None,
            Some(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Button::new("cap-start-shot")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Capture))
                            .label("极速截图")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_screenshot();
                            })),
                    )
                    .child(
                        Button::new("cap-start-ocr")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Ocr))
                            .label("快速 OCR")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_quick_ocr();
                            })),
                    )
                    .child(
                        Button::new("cap-start-rec")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Record))
                            .label("区域录屏")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_record_region();
                            })),
                    )
                    .child(Separator::vertical().h(px(18.0)))
                    .when(dirty, |e| e.child(Tag::warning().small().child("未保存")))
                    .child(
                        Button::new("cap-set-discard")
                            .with_size(Size::Small)
                            .ghost()
                            .disabled(!dirty)
                            .icon(icon(ActionIcon::Reset))
                            .label("放弃更改")
                            .tooltip("放弃未保存修改")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reload_from_store(window, cx);
                            })),
                    )
                    .child(
                        Button::new("cap-set-save")
                            .with_size(Size::Small)
                            .primary()
                            .disabled(!dirty)
                            .icon(icon(ActionIcon::Save))
                            .label("保存设置")
                            .tooltip("保存截图与录屏设置")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_settings(window, cx)),
                            ),
                    )
                    .into_any_element(),
            ),
            cx,
        );

        let hotkeys = GroupBox::new()
            .id("cap-settings-hotkeys")
            .fill()
            .title("快捷键")
            .when(!self.hotkey_warnings.is_empty(), |box_el| {
                box_el.child(
                    Alert::warning("cap-hotkey-warn", self.hotkey_warnings.join("；"))
                        .title("热键冲突"),
                )
            })
            .child(
                h_flex()
                    .gap_3()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .child(field("极速截图", &self.shot_hotkey))
                    .child(field("快速 OCR", &self.ocr_hotkey))
                    .child(field("区域录屏", &self.rec_hotkey)),
            );

        let storage = GroupBox::new()
            .id("cap-settings-storage")
            .fill()
            .title("输出目录")
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .items_end()
                    .child(field("保存路径", &self.save_dir_input))
                    .child(
                        Button::new("cap-pick-dir")
                            .with_size(Size::Small)
                            .icon(icon(ActionIcon::Folder))
                            .tooltip("选择目录")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pick_save_directory(window, cx)
                            })),
                    ),
            )
            .child(field("文件名前缀", &self.prefix_input));

        let recorder = GroupBox::new()
            .id("cap-settings-recorder")
            .fill()
            .title("区域录屏")
            .child(
                h_flex()
                    .gap_3()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .items_end()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("输出格式"))
                            .child(Select::new(&self.format_select).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .w(px(148.0))
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("帧率"))
                            .child(Select::new(&self.fps_select).with_size(Size::Small)),
                    )
                    .child(
                        div().pb_1().child(
                            Switch::new("cap-rec-cursor")
                                .with_size(Size::Small)
                                .checked(self.draft.record_include_cursor)
                                .label("录制鼠标指针")
                                .on_change(cx.listener(|this, value, _, cx| {
                                    this.draft.record_include_cursor = *value;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .when(!webp, |e| e.opacity(0.5))
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(fg)
                            .child(format!("WebP 编码质量：{:.0}", self.draft.record_quality)),
                    )
                    .child(
                        Slider::new(&self.quality_slider)
                            .accessibility_label("WebP 编码质量")
                            .disabled(!webp),
                    ),
            );

        v_flex()
            .size_full()
            .min_w_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .child(
                div()
                    .id("cap-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_4()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(960.0))
                            .gap_4()
                            .child(hotkeys)
                            .child(storage)
                            .child(recorder),
                    ),
            )
    }
}
