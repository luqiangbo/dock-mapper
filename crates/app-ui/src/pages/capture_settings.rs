use crate::components::autosave::{AUTOSAVE_DEBOUNCE_MS, AutoSaveTracker};
use crate::components::hotkey_picker::{HotkeyPicker, HotkeyPickerEvent, canonicalize_hotkey};
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, GeneralSettingsSnapshot, RecordOutputFormat};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, NumberInput};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, Size, StyledExt as _,
    WindowExt as _,
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    separator::Separator,
    v_flex,
};
use gpui_kit::gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use std::path::PathBuf;
use std::time::Duration;
use storage::config::FileNamingPattern;

const DEFAULT_SHOT_HOTKEY: &str = "Ctrl+1";
const DEFAULT_PIN_HOTKEY: &str = "Ctrl+2";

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

#[derive(Clone, Debug)]
struct NamingPatternOption {
    pattern: FileNamingPattern,
    label: SharedString,
}

impl SelectItem for NamingPatternOption {
    type Value = FileNamingPattern;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.pattern
    }
}

fn naming_pattern_options() -> Vec<NamingPatternOption> {
    FileNamingPattern::ALL
        .iter()
        .copied()
        .map(|pattern| NamingPatternOption {
            pattern,
            label: format!("{} · {}", pattern.label(), pattern.example("png")).into(),
        })
        .collect()
}

/// 截图与录屏设置页：Windows 快捷键多 Select 组合器、输出目录与无前缀命名 Select、区域录屏参数，全量 450ms 防抖自动保存。
pub struct CaptureSettingsPage {
    services: AppServices,
    draft: GeneralSettingsSnapshot,
    saved_snapshot: GeneralSettingsSnapshot,
    shot_hotkey: Entity<HotkeyPicker>,
    pin_hotkey: Entity<HotkeyPicker>,
    save_dir_input: Entity<InputState>,
    naming_select: Entity<SelectState<Vec<NamingPatternOption>>>,
    format_select: Entity<SelectState<Vec<FormatOption>>>,
    fps_select: Entity<SelectState<Vec<FpsOption>>>,
    quality_input: Entity<InputState>,
    syncing_quality: bool,
    syncing_from_store: bool,
    autosave: AutoSaveTracker,
    hotkey_warnings: Vec<String>,
    _subs: Vec<Subscription>,
}

impl CaptureSettingsPage {
    pub fn new(services: AppServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = services.settings.load_settings();

        let shot_hotkey = cx.new(|cx| {
            HotkeyPicker::new(&draft.screenshot_shortcut, DEFAULT_SHOT_HOTKEY, window, cx)
        });
        let pin_hotkey = cx
            .new(|cx| HotkeyPicker::new(&draft.quick_pin_shortcut, DEFAULT_PIN_HOTKEY, window, cx));
        let save_dir_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("保存目录")
                .default_value(draft.save_directory.to_string_lossy().to_string())
        });
        let naming_opts = naming_pattern_options();
        let naming_idx = naming_opts
            .iter()
            .position(|o| o.pattern == draft.file_naming_pattern)
            .unwrap_or(0);
        let naming_select = cx
            .new(|cx| SelectState::new(naming_opts, Some(IndexPath::new(naming_idx)), window, cx));

        let fmt_opts = format_options();
        let fmt_idx = fmt_opts
            .iter()
            .position(|o| o.format == draft.record_format)
            .unwrap_or(0);
        let format_select =
            cx.new(|cx| SelectState::new(fmt_opts, Some(IndexPath::new(fmt_idx)), window, cx));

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
        let fps_select =
            cx.new(|cx| SelectState::new(fps_opts, Some(IndexPath::new(fps_idx)), window, cx));

        let init_quality = draft.record_quality.clamp(40.0, 100.0).round();
        let quality_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("80")
                .min(40.0)
                .max(100.0)
                .step(5.0)
                .default_value(format!("{init_quality:.0}"))
        });

        let mut subs = Vec::new();
        for picker in [&shot_hotkey, &pin_hotkey] {
            subs.push(cx.subscribe_in(
                picker,
                window,
                |this, _, _: &HotkeyPickerEvent, window, cx| {
                    this.schedule_autosave(window, cx);
                },
            ));
        }
        subs.push(cx.subscribe_in(
            &naming_select,
            window,
            |this, _, ev: &SelectEvent<Vec<NamingPatternOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(pattern)) = ev {
                    this.draft.file_naming_pattern = *pattern;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &format_select,
            window,
            |this, _, ev: &SelectEvent<Vec<FormatOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(fmt)) = ev {
                    this.draft.record_format = *fmt;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &fps_select,
            window,
            |this, _, ev: &SelectEvent<Vec<FpsOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(fps)) = ev {
                    this.draft.record_fps = (*fps).clamp(15, 60);
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &quality_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if this.syncing_quality {
                    return;
                }
                match ev {
                    InputEvent::Change => {
                        if let Ok(val) = state.read(cx).value().trim().parse::<f32>() {
                            if val.is_finite() {
                                this.draft.record_quality = val.clamp(40.0, 100.0);
                            }
                        }
                        this.schedule_autosave(window, cx);
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        let clamped = state
                            .read(cx)
                            .value()
                            .trim()
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .unwrap_or(this.draft.record_quality)
                            .clamp(40.0, 100.0)
                            .round();
                        this.draft.record_quality = clamped;
                        this.syncing_quality = true;
                        let formatted = format!("{clamped:.0}");
                        state.update(cx, |i, cx| {
                            if i.value().as_ref() != formatted.as_str() {
                                i.set_value(formatted, window, cx);
                            }
                        });
                        this.syncing_quality = false;
                        this.schedule_autosave(window, cx);
                    }
                    _ => {}
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&save_dir_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.schedule_autosave(window, cx);
                }
            }),
        );

        Self {
            services,
            saved_snapshot: draft.clone(),
            draft,
            shot_hotkey,
            pin_hotkey,
            save_dir_input,
            naming_select,
            format_select,
            fps_select,
            quality_input,
            syncing_quality: false,
            syncing_from_store: false,
            autosave: AutoSaveTracker::default(),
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
        next.screenshot_shortcut = self.shot_hotkey.read(cx).value();
        next.quick_pin_shortcut = self.pin_hotkey.read(cx).value();
        let dir_text = self.save_dir_input.read(cx).value().trim().to_string();
        if !dir_text.is_empty() {
            next.save_directory = PathBuf::from(dir_text);
        }
        next.file_naming_pattern = self.draft.file_naming_pattern;
        next.record_format = self.draft.record_format;
        next.record_fps = self.draft.record_fps;
        next.record_quality = self
            .quality_input
            .read(cx)
            .value()
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(self.draft.record_quality)
            .clamp(40.0, 100.0)
            .round();
        next.record_include_cursor = self.draft.record_include_cursor;
        next.auto_translate_after_ocr = self.draft.auto_translate_after_ocr;
        next
    }

    fn sync_inputs_from_draft(
        &mut self,
        snap: GeneralSettingsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syncing_from_store = true;
        self.shot_hotkey.update(cx, |p, cx| {
            p.set_value(&snap.screenshot_shortcut, window, cx)
        });
        self.pin_hotkey.update(cx, |p, cx| {
            p.set_value(&snap.quick_pin_shortcut, window, cx)
        });
        self.save_dir_input.update(cx, |i, cx| {
            i.set_value(
                snap.save_directory.to_string_lossy().to_string(),
                window,
                cx,
            )
        });
        self.naming_select.update(cx, |s, cx| {
            s.set_selected_value(&snap.file_naming_pattern, window, cx)
        });
        self.format_select.update(cx, |s, cx| {
            s.set_selected_value(&snap.record_format, window, cx)
        });
        let nearest_fps = [15u32, 24, 30, 60]
            .into_iter()
            .min_by_key(|f| f.abs_diff(snap.record_fps))
            .unwrap_or(30);
        self.fps_select
            .update(cx, |s, cx| s.set_selected_value(&nearest_fps, window, cx));
        let quality_clamped = snap.record_quality.clamp(40.0, 100.0).round();
        self.syncing_quality = true;
        self.quality_input.update(cx, |i, cx| {
            i.set_value(format!("{quality_clamped:.0}"), window, cx);
        });
        self.syncing_quality = false;
        self.syncing_from_store = false;
        self.saved_snapshot = snap.clone();
        self.draft = snap;
        cx.notify();
    }

    fn schedule_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing_from_store {
            return;
        }
        let generation = self.autosave.mark_pending();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(AUTOSAVE_DEBOUNCE_MS))
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                if !view.autosave.accepts(generation) {
                    return;
                }
                view.commit_autosave(generation, window, cx);
            });
        })
        .detach();
    }

    fn commit_autosave(&mut self, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self.services.settings.load_settings();
        let next = self.collect_capture_fields(&latest, cx);
        let shot = canonicalize_hotkey(&next.screenshot_shortcut, DEFAULT_SHOT_HOTKEY);
        let pin = canonicalize_hotkey(&next.quick_pin_shortcut, DEFAULT_PIN_HOTKEY);
        if !shot.is_empty() && shot.eq_ignore_ascii_case(&pin) {
            self.hotkey_warnings = vec!["快速截图与快速贴图快捷键不能相同".into()];
            self.autosave.mark_conflict(generation, "热键冲突");
            cx.notify();
            return;
        }
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.hotkey_warnings = warnings.clone();
                self.saved_snapshot = saved.clone();
                self.draft = saved;
                if warnings.is_empty() {
                    self.autosave.mark_saved(generation);
                } else {
                    self.autosave.mark_conflict(generation, warnings.join("；"));
                }
                cx.notify();
            }
            Err(err) => {
                self.autosave.mark_conflict(generation, err.clone());
                window.push_notification(Notification::error(format!("自动保存失败：{err}")), cx);
                cx.notify();
            }
        }
    }

    fn reset_capture_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.services.settings.load_settings();
        next.screenshot_shortcut = "Control+1".into();
        next.quick_pin_shortcut = "Control+2".into();
        next.save_directory = storage::config::default_save_dir();
        next.file_naming_pattern = FileNamingPattern::default();
        next.record_format = RecordOutputFormat::Mp4H264;
        next.record_fps = 30;
        next.record_quality = 80.0;
        next.record_include_cursor = true;
        next.auto_translate_after_ocr = false;
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                self.hotkey_warnings = warnings;
                self.autosave.reset_saved();
                self.sync_inputs_from_draft(saved, window, cx);
                window.push_notification(Notification::success("已恢复截图与录屏默认设置"), cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(format!("恢复默认失败：{err}")), cx);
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
        let win_w: f32 = window.viewport_size().width.into();
        let compact = win_w < 840.0;
        let expanded = win_w >= 1280.0;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let webp = self.draft.record_format == RecordOutputFormat::AnimatedWebp;

        let field = |label: &'static str, input: &Entity<InputState>| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(div().text_sm().font_medium().text_color(fg).child(label))
                .child(Input::new(input).with_size(Size::Small))
        };

        let hotkey_row = |label: &'static str, picker: Entity<HotkeyPicker>| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .child(div().text_sm().font_medium().text_color(fg).child(label))
                .child(div().w_full().max_w(px(380.0)).child(picker))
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
                            .label("快速截图")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_screenshot();
                            })),
                    )
                    .child(
                        Button::new("cap-start-pin")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Pin))
                            .label("快速贴图")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.trigger_quick_pin();
                            })),
                    )
                    .child(Separator::vertical().h(px(18.0)))
                    .child(self.autosave.status_tag().small())
                    .child(
                        Button::new("cap-set-reset")
                            .with_size(Size::Small)
                            .ghost()
                            .icon(icon(ActionIcon::Reset))
                            .label("恢复默认")
                            .tooltip("恢复截图与录屏默认设置")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_capture_defaults(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            cx,
        );

        let hotkeys = GroupBox::new()
            .id("cap-settings-hotkeys")
            .fill()
            .min_w_0()
            .title("全局快捷键")
            .child(
                Switch::new("cap-auto-translate")
                    .with_size(Size::Small)
                    .checked(self.draft.auto_translate_after_ocr)
                    .label("OCR 识别后自动翻译")
                    .on_change(cx.listener(|this, value, window, cx| {
                        this.draft.auto_translate_after_ocr = *value;
                        this.schedule_autosave(window, cx);
                    })),
            )
            .when(!self.hotkey_warnings.is_empty(), |box_el| {
                box_el.child(
                    Alert::warning("cap-hotkey-warn", self.hotkey_warnings.join("；"))
                        .title("热键冲突"),
                )
            })
            .child(hotkey_row("快速截图", self.shot_hotkey.clone()))
            .child(Separator::horizontal())
            .child(hotkey_row(
                "快速贴图（按历史新旧依次贴出）",
                self.pin_hotkey.clone(),
            ));

        let storage = GroupBox::new()
            .id("cap-settings-storage")
            .fill()
            .min_w_0()
            .title("输出目录与命名")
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
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(420.0))
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(fg)
                            .child("文件命名格式（无固定前缀）"),
                    )
                    .child(Select::new(&self.naming_select).with_size(Size::Small))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "示例：{}（同名自动追加 _1、_2 序号）",
                        self.draft.file_naming_pattern.example("png")
                    ))),
            );

        let recorder = GroupBox::new()
            .id("cap-settings-recorder")
            .fill()
            .min_w_0()
            .title("区域录屏")
            .child(
                h_flex()
                    .gap_3()
                    .min_w_0()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .items_end()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(180.0))
                            .max_w(px(280.0))
                            .gap_1p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("输出格式"),
                            )
                            .child(Select::new(&self.format_select).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .w(px(140.0))
                            .gap_1p5()
                            .child(div().text_sm().font_medium().text_color(fg).child("帧率"))
                            .child(Select::new(&self.fps_select).with_size(Size::Small)),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .min_w_0()
                    .when(compact, |e| e.flex_col().items_stretch())
                    .items_end()
                    .child(
                        v_flex()
                            .w(px(200.0))
                            .gap_1p5()
                            .when(!webp, |e| e.opacity(0.55))
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("WebP 编码质量"),
                            )
                            .child(
                                NumberInput::new(&self.quality_input)
                                    .with_size(Size::Small)
                                    .disabled(!webp)
                                    .suffix(div().text_xs().text_color(muted).child("%")),
                            )
                            .child(div().text_xs().text_color(muted).child(if webp {
                                "范围 40%–100%，步进 5%"
                            } else {
                                "仅 WebP 动图模式生效"
                            })),
                    )
                    .child(
                        div().pb_5().child(
                            Switch::new("cap-rec-cursor")
                                .with_size(Size::Small)
                                .checked(self.draft.record_include_cursor)
                                .label("录制鼠标指针")
                                .on_change(cx.listener(|this, value, window, cx| {
                                    this.draft.record_include_cursor = *value;
                                    this.schedule_autosave(window, cx);
                                })),
                        ),
                    ),
            );

        let grid = if expanded {
            h_flex()
                .w_full()
                .min_w_0()
                .gap_4()
                .items_start()
                .child(div().flex_1().min_w_0().child(hotkeys))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_4()
                        .child(storage)
                        .child(recorder),
                )
                .into_any_element()
        } else if !compact {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_4()
                .child(hotkeys)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_4()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(storage))
                        .child(div().flex_1().min_w_0().child(recorder)),
                )
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_4()
                .child(hotkeys)
                .child(storage)
                .child(recorder)
                .into_any_element()
        };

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
                    .w_full()
                    .overflow_y_scrollbar()
                    .px_6()
                    .py_4()
                    .child(grid),
            )
    }
}
