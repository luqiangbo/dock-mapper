use crate::components::autosave::{AUTOSAVE_DEBOUNCE_MS, AutoSaveTracker};
use crate::components::hotkey_picker::{HotkeyPicker, HotkeyPickerEvent, canonicalize_hotkey};
use crate::components::antd::number_stepper::NumberStepper;
use crate::components::antd::setting_row::{SettingRow, SettingSection};
use crate::components::page_header::page_header;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, GeneralSettingsSnapshot, RecordOutputFormat};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, IndexPath, Sizable as _, Size,
    StyledExt as _,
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
use storage::capture_presets::{
    CaptureBehaviorConfig, CaptureBorderMode, CaptureMouseAction, GuidesMode, UiDetectMode,
};
use storage::color_format::{
    ColorFormatEntry, default_color_formats, format_color_template, normalize_color_formats,
};
use storage::config::{FileNamingPattern, PinToolbarPosition, WatermarkPosition};

const DEFAULT_SHOT_HOTKEY: &str = "Ctrl+1";
const DEFAULT_PIN_HOTKEY: &str = "Ctrl+2";
const DEFAULT_CUSTOM_HOTKEY: &str = "Ctrl+3";
const DEFAULT_RESTORE_PIN_HOTKEY: &str = "Ctrl+4";
const DEFAULT_SWITCH_GROUP_HOTKEY: &str = "Ctrl+5";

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
        FormatOption {
            format: RecordOutputFormat::AnimatedGif,
            label: "GIF 动图 (纯 Rust 无 FFmpeg)".into(),
        },
    ]
}

fn fps_options() -> Vec<FpsOption> {
    [5u32, 16, 24, 30, 60]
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

#[derive(Clone, Debug)]
struct MouseActionOption {
    action: CaptureMouseAction,
    label: SharedString,
}

impl SelectItem for MouseActionOption {
    type Value = CaptureMouseAction;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.action
    }
}

fn mouse_action_options() -> Vec<MouseActionOption> {
    CaptureMouseAction::ALL
        .iter()
        .copied()
        .map(|action| MouseActionOption {
            action,
            label: action.label().into(),
        })
        .collect()
}

#[derive(Clone, Debug)]
struct WatermarkPosOption {
    pos: WatermarkPosition,
    label: SharedString,
}

impl SelectItem for WatermarkPosOption {
    type Value = WatermarkPosition;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.pos
    }
}

fn watermark_pos_options() -> Vec<WatermarkPosOption> {
    WatermarkPosition::ALL
        .iter()
        .copied()
        .map(|pos| WatermarkPosOption {
            pos,
            label: pos.label().into(),
        })
        .collect()
}

fn parse_hex_color(hex: &str, fallback: &str) -> gpui_kit::gpui::Hsla {
    gpui_kit::gpui::Hsla::parse_hex(hex)
        .or_else(|_| gpui_kit::gpui::Hsla::parse_hex(fallback))
        .unwrap_or_default()
}

/// 截图与录屏设置页：Windows 快捷键多 Select 组合器、输出目录与无前缀命名 Select、区域录屏参数，全量 450ms 防抖自动保存。
pub struct CaptureSettingsPage {
    services: AppServices,
    active_tab: usize,
    embedded: bool,
    draft: GeneralSettingsSnapshot,
    saved_snapshot: GeneralSettingsSnapshot,
    shot_hotkey: Entity<HotkeyPicker>,
    pin_hotkey: Entity<HotkeyPicker>,
    custom_hotkey: Entity<HotkeyPicker>,
    restore_pin_hotkey: Entity<HotkeyPicker>,
    switch_group_hotkey: Entity<HotkeyPicker>,
    save_dir_input: Entity<InputState>,
    naming_select: Entity<SelectState<Vec<NamingPatternOption>>>,
    format_select: Entity<SelectState<Vec<FormatOption>>>,
    fps_select: Entity<SelectState<Vec<FpsOption>>>,
    dbl_click_select: Entity<SelectState<Vec<MouseActionOption>>>,
    mid_click_select: Entity<SelectState<Vec<MouseActionOption>>>,
    wm_pos_select: Entity<SelectState<Vec<WatermarkPosOption>>>,
    ann_color_picker: Entity<ColorPickerState>,
    bf_color_picker: Entity<ColorPickerState>,
    wm_color_picker: Entity<ColorPickerState>,
    custom_fmt_name: Entity<InputState>,
    custom_fmt_tpl: Entity<InputState>,
    wm_text_input: Entity<InputState>,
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
        let custom_hotkey = cx.new(|cx| {
            HotkeyPicker::new(
                &draft.custom_capture_shortcut,
                DEFAULT_CUSTOM_HOTKEY,
                window,
                cx,
            )
        });
        let restore_pin_hotkey = cx.new(|cx| {
            HotkeyPicker::new(
                &draft.pin_prefs.restore_pin_shortcut,
                DEFAULT_RESTORE_PIN_HOTKEY,
                window,
                cx,
            )
        });
        let switch_group_hotkey = cx.new(|cx| {
            HotkeyPicker::new(
                &draft.pin_prefs.switch_group_shortcut,
                DEFAULT_SWITCH_GROUP_HOTKEY,
                window,
                cx,
            )
        });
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

        let custom_fmt_name = cx.new(|cx| InputState::new(window, cx).placeholder("名称，如 CSS"));
        let custom_fmt_tpl = cx.new(|cx| {
            InputState::new(window, cx).placeholder("模板，如 --brand: #%ReX%GrX%BlX;")
        });
        let init_wm_text = draft.watermark.text.clone();
        let wm_text_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("水印文字，如 $yyyy-MM-dd HH:mm$")
                .default_value(init_wm_text)
        });

        let dbl_opts = mouse_action_options();
        let dbl_idx = dbl_opts
            .iter()
            .position(|o| o.action == draft.capture_behavior.double_click_action)
            .unwrap_or(0);
        let dbl_click_select =
            cx.new(|cx| SelectState::new(dbl_opts, Some(IndexPath::new(dbl_idx)), window, cx));

        let mid_opts = mouse_action_options();
        let mid_idx = mid_opts
            .iter()
            .position(|o| o.action == draft.capture_behavior.middle_click_action)
            .unwrap_or(0);
        let mid_click_select =
            cx.new(|cx| SelectState::new(mid_opts, Some(IndexPath::new(mid_idx)), window, cx));

        let wm_pos_opts = watermark_pos_options();
        let wm_pos_idx = wm_pos_opts
            .iter()
            .position(|o| o.pos == draft.watermark.position)
            .unwrap_or(0);
        let wm_pos_select =
            cx.new(|cx| SelectState::new(wm_pos_opts, Some(IndexPath::new(wm_pos_idx)), window, cx));

        let ann_color = parse_hex_color(&draft.capture_behavior.annotation_defaults.color, "#EF4444");
        let ann_color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(ann_color));
        let bf_color = parse_hex_color(&draft.capture_beautify.color, "#000000");
        let bf_color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(bf_color));
        let wm_color = parse_hex_color(&draft.watermark.color, "#64748B");
        let wm_color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(wm_color));

        let mut subs = Vec::new();
        for picker in [
            &shot_hotkey,
            &pin_hotkey,
            &custom_hotkey,
            &restore_pin_hotkey,
            &switch_group_hotkey,
        ] {
            subs.push(cx.subscribe_in(
                picker,
                window,
                |this, _, _: &HotkeyPickerEvent, window, cx| {
                    this.schedule_autosave(window, cx);
                },
            ));
        }
        subs.push(cx.subscribe_in(
            &wm_text_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if !this.syncing_from_store
                    && matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. })
                {
                    this.draft.watermark.text = state.read(cx).value().to_string();
                    this.schedule_autosave(window, cx);
                }
            },
        ));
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
        subs.push(
            cx.subscribe_in(&save_dir_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.schedule_autosave(window, cx);
                }
            }),
        );

        subs.push(cx.subscribe_in(
            &dbl_click_select,
            window,
            |this, _, ev: &SelectEvent<Vec<MouseActionOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(act)) = ev {
                    this.draft.capture_behavior.double_click_action = *act;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &mid_click_select,
            window,
            |this, _, ev: &SelectEvent<Vec<MouseActionOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(act)) = ev {
                    this.draft.capture_behavior.middle_click_action = *act;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &wm_pos_select,
            window,
            |this, _, ev: &SelectEvent<Vec<WatermarkPosOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(pos)) = ev {
                    this.draft.watermark.position = *pos;
                    this.schedule_autosave(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &ann_color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if !this.syncing_from_store {
                    if let ColorPickerEvent::Change(Some(color)) = ev {
                        this.draft.capture_behavior.annotation_defaults.color = color.to_hex();
                        this.schedule_autosave(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &bf_color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if !this.syncing_from_store {
                    if let ColorPickerEvent::Change(Some(color)) = ev {
                        this.draft.capture_beautify.color = color.to_hex();
                        this.schedule_autosave(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &wm_color_picker,
            window,
            |this, _, ev: &ColorPickerEvent, window, cx| {
                if !this.syncing_from_store {
                    if let ColorPickerEvent::Change(Some(color)) = ev {
                        this.draft.watermark.color = color.to_hex();
                        this.schedule_autosave(window, cx);
                    }
                }
            },
        ));

        Self {
            services,
            active_tab: 0,
            embedded: false,
            saved_snapshot: draft.clone(),
            draft,
            shot_hotkey,
            pin_hotkey,
            custom_hotkey,
            restore_pin_hotkey,
            switch_group_hotkey,
            save_dir_input,
            naming_select,
            format_select,
            fps_select,
            dbl_click_select,
            mid_click_select,
            wm_pos_select,
            ann_color_picker,
            bf_color_picker,
            wm_color_picker,
            custom_fmt_name,
            custom_fmt_tpl,
            wm_text_input,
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

    pub fn set_embedded(&mut self, embedded: bool) {
        self.embedded = embedded;
    }

    pub fn set_active_tab(&mut self, tab: usize, cx: &mut Context<Self>) {
        let next = tab.min(3);
        if self.active_tab != next {
            self.active_tab = next;
            cx.notify();
        }
    }

    pub fn active_tab(&self) -> usize {
        self.active_tab
    }

    fn collect_capture_fields(
        &self,
        base: &GeneralSettingsSnapshot,
        cx: &Context<Self>,
    ) -> GeneralSettingsSnapshot {
        let mut next = base.clone();
        next.screenshot_shortcut = self.shot_hotkey.read(cx).value();
        next.quick_pin_shortcut = self.pin_hotkey.read(cx).value();
        next.custom_capture_shortcut = self.custom_hotkey.read(cx).value();
        let dir_text = self.save_dir_input.read(cx).value().trim().to_string();
        if !dir_text.is_empty() {
            next.save_directory = PathBuf::from(dir_text);
        }
        next.file_naming_pattern = self.draft.file_naming_pattern;
        next.record_format = self.draft.record_format;
        next.record_fps = self.draft.record_fps;
        next.record_quality = self.draft.record_quality.clamp(40.0, 100.0).round();
        next.record_include_cursor = self.draft.record_include_cursor;
        next.auto_translate_after_ocr = self.draft.auto_translate_after_ocr;
        next.color_formats = self.draft.color_formats.clone();
        normalize_color_formats(&mut next.color_formats);
        next.watermark = self.draft.watermark.clone();
        next.watermark.text = self.wm_text_input.read(cx).value().to_string();
        next.watermark.normalize();
        next.capture_behavior = self.draft.capture_behavior.clone();
        next.capture_behavior.normalize();
        next.capture_beautify = self.draft.capture_beautify.clone();
        next.capture_beautify.normalize();
        next.pin_prefs = self.draft.pin_prefs.clone();
        next.pin_prefs.restore_pin_shortcut = self.restore_pin_hotkey.read(cx).value();
        next.pin_prefs.switch_group_shortcut = self.switch_group_hotkey.read(cx).value();
        next.pin_prefs.normalize();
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
        self.custom_hotkey.update(cx, |p, cx| {
            p.set_value(&snap.custom_capture_shortcut, window, cx)
        });
        self.restore_pin_hotkey.update(cx, |p, cx| {
            p.set_value(&snap.pin_prefs.restore_pin_shortcut, window, cx)
        });
        self.switch_group_hotkey.update(cx, |p, cx| {
            p.set_value(&snap.pin_prefs.switch_group_shortcut, window, cx)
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
        self.dbl_click_select.update(cx, |s, cx| {
            s.set_selected_value(&snap.capture_behavior.double_click_action, window, cx)
        });
        self.mid_click_select.update(cx, |s, cx| {
            s.set_selected_value(&snap.capture_behavior.middle_click_action, window, cx)
        });
        self.wm_pos_select.update(cx, |s, cx| {
            s.set_selected_value(&snap.watermark.position, window, cx)
        });
        let ann_c = parse_hex_color(&snap.capture_behavior.annotation_defaults.color, "#EF4444");
        self.ann_color_picker
            .update(cx, |p, cx| p.set_value(ann_c, window, cx));
        let bf_c = parse_hex_color(&snap.capture_beautify.color, "#000000");
        self.bf_color_picker
            .update(cx, |p, cx| p.set_value(bf_c, window, cx));
        let wm_c = parse_hex_color(&snap.watermark.color, "#64748B");
        self.wm_color_picker
            .update(cx, |p, cx| p.set_value(wm_c, window, cx));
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
        let custom = canonicalize_hotkey(&next.custom_capture_shortcut, DEFAULT_CUSTOM_HOTKEY);
        if (!shot.is_empty() && shot.eq_ignore_ascii_case(&pin))
            || (!shot.is_empty() && shot.eq_ignore_ascii_case(&custom))
            || (!pin.is_empty() && pin.eq_ignore_ascii_case(&custom))
        {
            self.hotkey_warnings = vec!["快速截图、快速贴图与自定义截图快捷键不能相同".into()];
            self.autosave.mark_conflict(generation, "热键冲突");
            cx.notify();
            return;
        }
        match self.services.settings.save_settings(next) {
            Ok((saved, warnings)) => {
                platform_win32::pin::native_pin::set_pin_toolbar_position(
                    saved.pin_prefs.toolbar_position.as_u8(),
                );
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
        next.custom_capture_shortcut = "Control+3".into();
        next.save_directory = storage::config::default_save_dir();
        next.file_naming_pattern = FileNamingPattern::default();
        next.record_format = RecordOutputFormat::Mp4H264;
        next.record_fps = 30;
        next.record_quality = 80.0;
        next.record_include_cursor = true;
        next.auto_translate_after_ocr = false;
        next.capture_behavior = CaptureBehaviorConfig::default();
        next.pin_prefs = storage::config::PinPreferences::default();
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
                        Button::new("cap-start-custom")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::CaptureSettings))
                            .label("自定义/延时")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.open_custom_capture();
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
                    .child(
                        Button::new("cap-open-pin-groups")
                            .with_size(Size::Small)
                            .secondary()
                            .icon(icon(ActionIcon::Group))
                            .label("贴图分组")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.services.router.open_pin_groups();
                            })),
                    )
                    .child(Separator::vertical().h(px(18.0)))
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
            ))
            .child(Separator::horizontal())
            .child(hotkey_row(
                "自定义/延时截图",
                self.custom_hotkey.clone(),
            ))
            .child(Separator::horizontal())
            .child(hotkey_row(
                "恢复上次关闭的贴图",
                self.restore_pin_hotkey.clone(),
            ))
            .child(Separator::horizontal())
            .child(hotkey_row(
                "切换贴图分组工作空间",
                self.switch_group_hotkey.clone(),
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
                                NumberStepper::new(
                                    "cap-rec-quality",
                                    self.draft.record_quality.clamp(40.0, 100.0).round() as i32,
                                )
                                .range(40, 100)
                                .step(5)
                                .unit("%")
                                .disabled(!webp)
                                .width(px(124.0))
                                .on_change(cx.listener(|this, val, window, cx| {
                                    this.draft.record_quality = (*val as f32).clamp(40.0, 100.0);
                                    this.schedule_autosave(window, cx);
                                })),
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

        let mut color_fmt_rows = v_flex().w_full().gap_2();
        let sample_rgba = [4u8, 133, 247, 255];
        for idx in 0..self.draft.color_formats.len() {
            let entry = self.draft.color_formats[idx].clone();
            let preview = format_color_template(&entry.template, sample_rgba);
            let is_builtin = entry.builtin;
            let row = h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .items_center()
                        .gap_2()
                        .child(
                            Switch::new(("cap-cfmt-en", idx))
                                .with_size(Size::Small)
                                .checked(entry.enabled)
                                .label(entry.name.clone())
                                .on_change(cx.listener(move |this, value, window, cx| {
                                    if let Some(item) = this.draft.color_formats.get_mut(idx) {
                                        item.enabled = *value;
                                        normalize_color_formats(&mut this.draft.color_formats);
                                        this.schedule_autosave(window, cx);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family("Consolas")
                                .text_xs()
                                .text_color(muted)
                                .child(preview),
                        ),
                )
                .when(!is_builtin, |r| {
                    r.child(
                        Button::new(("cap-cfmt-del", idx))
                            .with_size(Size::XSmall)
                            .ghost()
                            .icon(icon(ActionIcon::Clear))
                            .tooltip("删除自定义格式")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if idx < this.draft.color_formats.len() {
                                    this.draft.color_formats.remove(idx);
                                    normalize_color_formats(&mut this.draft.color_formats);
                                    this.schedule_autosave(window, cx);
                                }
                            })),
                    )
                });
            color_fmt_rows = color_fmt_rows.child(row);
        }

        let live_tpl = self.custom_fmt_tpl.read(cx).value().to_string();
        let live_preview = if live_tpl.trim().is_empty() {
            "可用占位符：%Re %Gr %Bl %Al（后缀 b/x/X/h/H/f/F）、%Hu %Sb %Va %Sl %Li %Cy %Ma %Ye %Ke %Na".to_string()
        } else {
            format!(
                "实时预览（#0485F7）：{}",
                format_color_template(&live_tpl, sample_rgba)
            )
        };

        let wm_summary = if self.draft.watermark.text.trim().is_empty() {
            "当前未保存水印文案，可在截图工具栏选择「水印 (Shift+-)」进行配置".to_string()
        } else {
            format!(
                "已保存水印：「{}」· {} · 不透明度 {}% · 字号 {}",
                self.draft
                    .watermark
                    .text
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim(),
                self.draft.watermark.position.label(),
                self.draft.watermark.opacity,
                self.draft.watermark.font_size
            )
        };

        let color_and_watermark = GroupBox::new()
            .id("cap-settings-color-wm")
            .fill()
            .min_w_0()
            .title("取色格式与水印")
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("放大镜颜色格式（Shift 循环切换）"),
                            )
                            .child(
                                Button::new("cap-cfmt-reset")
                                    .with_size(Size::XSmall)
                                    .ghost()
                                    .label("恢复内置")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.draft.color_formats = default_color_formats();
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(color_fmt_rows)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_end()
                            .child(div().w(px(120.0)).child(Input::new(&self.custom_fmt_name).with_size(Size::Small)))
                            .child(div().flex_1().min_w_0().child(Input::new(&self.custom_fmt_tpl).with_size(Size::Small)))
                            .child(
                                Button::new("cap-cfmt-add")
                                    .with_size(Size::Small)
                                    .secondary()
                                    .icon(icon(ActionIcon::Add))
                                    .label("添加")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let name = this.custom_fmt_name.read(cx).value().trim().to_string();
                                        let tpl = this.custom_fmt_tpl.read(cx).value().trim().to_string();
                                        if name.is_empty() || tpl.is_empty() {
                                            return;
                                        }
                                        let id = format!(
                                            "custom-{}",
                                            std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0)
                                        );
                                        this.draft.color_formats.push(ColorFormatEntry {
                                            id,
                                            name,
                                            template: tpl,
                                            enabled: true,
                                            builtin: false,
                                        });
                                        this.custom_fmt_name.update(cx, |i, cx| i.set_value("", window, cx));
                                        this.custom_fmt_tpl.update(cx, |i, cx| i.set_value("", window, cx));
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(live_preview)),
            )
            .child(Separator::horizontal())
            .child({
                let _ = &wm_summary;
                let sub_border = cx.theme().border.opacity(0.65);
                let sub_bg = cx.theme().background.opacity(0.55);
                let sub_radius = cx.theme().radius;
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(div().text_sm().font_medium().text_color(fg).child("默认水印"))
                            .child(
                                h_flex()
                                    .gap_3()
                                    .items_center()
                                    .child(
                                        Switch::new("cap-wm-auto-apply")
                                            .with_size(Size::Small)
                                            .checked(self.draft.watermark.auto_apply)
                                            .label("自动添加")
                                            .on_change(cx.listener(|this, value, window, cx| {
                                                this.draft.watermark.auto_apply = *value;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    )
                                    .child(
                                        Switch::new("cap-wm-stroke-enabled")
                                            .with_size(Size::Small)
                                            .checked(self.draft.watermark.stroke_enabled)
                                            .label("自动描边")
                                            .on_change(cx.listener(|this, value, window, cx| {
                                                this.draft.watermark.stroke_enabled = *value;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.wm_text_input).with_size(Size::Small)),
                            )
                            .child(
                                Button::new("cap-wm-ins-date")
                                    .with_size(Size::XSmall)
                                    .secondary()
                                    .label("日期")
                                    .tooltip("插入 $yyyy-MM-dd$")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let cur = this.wm_text_input.read(cx).value().to_string();
                                        let next = if cur.is_empty() {
                                            "$yyyy-MM-dd$".to_string()
                                        } else {
                                            format!("{cur} $yyyy-MM-dd$")
                                        };
                                        this.draft.watermark.text = next.clone();
                                        this.wm_text_input
                                            .update(cx, |i, cx| i.set_value(next, window, cx));
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("cap-wm-ins-time")
                                    .with_size(Size::XSmall)
                                    .secondary()
                                    .label("时间")
                                    .tooltip("插入 $HH:mm$")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let cur = this.wm_text_input.read(cx).value().to_string();
                                        let next = if cur.is_empty() {
                                            "$HH:mm$".to_string()
                                        } else {
                                            format!("{cur} $HH:mm$")
                                        };
                                        this.draft.watermark.text = next.clone();
                                        this.wm_text_input
                                            .update(cx, |i, cx| i.set_value(next, window, cx));
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2p5()
                            .px_3()
                            .py_2p5()
                            .rounded(sub_radius)
                            .border_1()
                            .border_color(sub_border)
                            .bg(sub_bg)
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .flex_wrap()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_xs().text_color(muted).child("水印位置"))
                                            .child(
                                                div().w(px(140.0)).child(
                                                    Select::new(&self.wm_pos_select)
                                                        .with_size(Size::Small),
                                                ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_xs().text_color(muted).child("文字颜色"))
                                            .child(
                                                ColorPicker::new(&self.wm_color_picker)
                                                    .with_size(Size::Small),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_4()
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_xs().text_color(muted).child("不透明度"))
                                            .child(
                                                NumberStepper::new(
                                                    "cap-wm-set-op",
                                                    self.draft.watermark.opacity as i32,
                                                )
                                                .range(10, 100)
                                                .step(5)
                                                .unit("%")
                                                .on_change(cx.listener(|this, val, window, cx| {
                                                    this.draft.watermark.opacity = *val as u8;
                                                    this.schedule_autosave(window, cx);
                                                })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().text_xs().text_color(muted).child("字号"))
                                            .child(
                                                NumberStepper::new(
                                                    "cap-wm-set-fs",
                                                    self.draft.watermark.font_size as i32,
                                                )
                                                .range(8, 80)
                                                .step(2)
                                                .unit("px")
                                                .on_change(cx.listener(|this, val, window, cx| {
                                                    this.draft.watermark.font_size = *val as u8;
                                                    this.schedule_autosave(window, cx);
                                                })),
                                            ),
                                    )
                                    .when(
                                        self.draft.watermark.position
                                            == storage::config::WatermarkPosition::Tile,
                                        |el| {
                                            el.child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(div().text_xs().text_color(muted).child("平铺间距"))
                                                    .child(
                                                        NumberStepper::new(
                                                            "cap-wm-set-sp",
                                                            self.draft.watermark.spacing as i32,
                                                        )
                                                        .range(0, 100)
                                                        .step(10)
                                                        .on_change(cx.listener(
                                                            |this, val, window, cx| {
                                                                this.draft.watermark.spacing =
                                                                    *val as u8;
                                                                this.schedule_autosave(window, cx);
                                                            },
                                                        )),
                                                    ),
                                            )
                                        },
                                    ),
                            ),
                    )
            });

        let sub_border = cx.theme().border.opacity(0.65);
        let sub_bg = cx.theme().background.opacity(0.55);
        let sub_radius = cx.theme().radius;

        let behavior = &self.draft.capture_behavior;
        let behavior_box = GroupBox::new()
            .id("cap-settings-behavior")
            .fill()
            .min_w_0()
            .title("截屏交互与联动")
            .child(
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(div().text_sm().font_medium().text_color(fg).child("默认自动定位模式（Tab 切换）"))
                            .child(
                                TabBar::new("cap-beh-detect-tab")
                                    .pill()
                                    .with_size(Size::XSmall)
                                    .selected_index(
                                        UiDetectMode::ALL
                                            .iter()
                                            .position(|&m| m == behavior.ui_detect_mode)
                                            .unwrap_or(0),
                                    )
                                    .children(
                                        UiDetectMode::ALL.iter().map(|m| Tab::new().label(m.label())),
                                    )
                                    .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                        if let Some(&mode) = UiDetectMode::ALL.get(*idx) {
                                            this.draft.capture_behavior.ui_detect_mode = mode;
                                            this.schedule_autosave(window, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("元素检测边距"))
                            .child(
                                NumberStepper::new(
                                    "cap-beh-margin",
                                    behavior.element_detect_margin,
                                )
                                .range(-32, 32)
                                .step(2)
                                .unit("px")
                                .on_change(cx.listener(|this, val, window, cx| {
                                    this.draft.capture_behavior.element_detect_margin = *val;
                                    this.schedule_autosave(window, cx);
                                })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(div().text_xs().text_color(muted).child("辅助指示线"))
                            .child(
                                TabBar::new("cap-beh-guides-tab")
                                    .pill()
                                    .with_size(Size::XSmall)
                                    .selected_index(
                                        GuidesMode::ALL
                                            .iter()
                                            .position(|&m| m == behavior.show_guides_mode)
                                            .unwrap_or(0),
                                    )
                                    .children(GuidesMode::ALL.iter().map(|m| Tab::new().label(m.label())))
                                    .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                        if let Some(&mode) = GuidesMode::ALL.get(*idx) {
                                            this.draft.capture_behavior.show_guides_mode = mode;
                                            this.schedule_autosave(window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .child(
                                Switch::new("cap-beh-thirds")
                                    .with_size(Size::Small)
                                    .checked(behavior.show_rule_of_thirds)
                                    .label("三分法九宫格")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.show_rule_of_thirds = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(
                                Switch::new("cap-beh-cursor")
                                    .with_size(Size::Small)
                                    .checked(behavior.show_cursor_default)
                                    .label("包含鼠标指针")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.show_cursor_default = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(
                                Switch::new("cap-beh-unit-dp")
                                    .with_size(Size::Small)
                                    .checked(behavior.default_unit_dp)
                                    .label("尺寸使用 dp 单位")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.default_unit_dp = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .child(
                                Switch::new("cap-beh-pin-copy")
                                    .with_size(Size::Small)
                                    .checked(behavior.pin_also_copies)
                                    .label("贴图同时复制")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.pin_also_copies = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(
                                Switch::new("cap-beh-copy-paste")
                                    .with_size(Size::Small)
                                    .checked(behavior.copy_auto_pastes)
                                    .label("复制后自动粘贴")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.copy_auto_pastes = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(
                                Switch::new("cap-beh-copy-save")
                                    .with_size(Size::Small)
                                    .checked(behavior.auto_save_on_copy)
                                    .label("复制时自动保存")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.auto_save_on_copy = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .flex_wrap()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(200.0))
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("左键双击"))
                            .child(
                                div()
                                    .w(px(150.0))
                                    .child(Select::new(&self.dbl_click_select).with_size(Size::Small)),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(200.0))
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("中键单击"))
                            .child(
                                div()
                                    .w(px(150.0))
                                    .child(Select::new(&self.mid_click_select).with_size(Size::Small)),
                            ),
                    ),
            );

        let pin_prefs = &self.draft.pin_prefs;
        let pin_prefs_box = GroupBox::new()
            .id("cap-settings-pin-prefs")
            .fill()
            .min_w_0()
            .title("贴图行为")
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        Switch::new("cap-pin-copy-orig")
                            .with_size(Size::Small)
                            .checked(pin_prefs.default_copy_original)
                            .label("默认复制原图")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.default_copy_original = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-pin-save-orig")
                            .with_size(Size::Small)
                            .checked(pin_prefs.default_save_original)
                            .label("默认保存原图")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.default_save_original = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-pin-vp-zoom")
                            .with_size(Size::Small)
                            .checked(pin_prefs.wheel_viewport_zoom_content_only)
                            .label("视口仅缩放内容")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.wheel_viewport_zoom_content_only = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-pin-lock-drag")
                            .with_size(Size::Small)
                            .checked(pin_prefs.lock_blocks_drag)
                            .label("锁定时禁拖放")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.lock_blocks_drag = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-pin-lock-close")
                            .with_size(Size::Small)
                            .checked(pin_prefs.lock_blocks_close)
                            .label("锁定时防误关")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.lock_blocks_close = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    ),
            )
            .child(Separator::horizontal())
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Switch::new("cap-pin-shadow")
                            .with_size(Size::Small)
                            .checked(pin_prefs.window_shadow)
                            .label("默认窗口阴影")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.window_shadow = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-pin-topmost")
                            .with_size(Size::Small)
                            .checked(pin_prefs.default_always_on_top)
                            .label("默认置顶显示")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.pin_prefs.default_always_on_top = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("默认透明"))
                            .child(
                                NumberStepper::new(
                                    "cap-pin-op",
                                    pin_prefs.default_opacity as i32,
                                )
                                .range(30, 100)
                                .step(10)
                                .unit("%")
                                .on_change(cx.listener(|this, val, window, cx| {
                                    this.draft.pin_prefs.default_opacity = *val as u8;
                                    this.schedule_autosave(window, cx);
                                })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(div().text_xs().text_color(muted).child("外部工具条方位（空间不足自动翻转）"))
                    .child(
                        TabBar::new("cap-pin-tb-pos-tab")
                            .pill()
                            .with_size(Size::XSmall)
                            .selected_index(
                                PinToolbarPosition::ALL
                                    .iter()
                                    .position(|&p| p == pin_prefs.toolbar_position)
                                    .unwrap_or(0),
                            )
                            .children(
                                PinToolbarPosition::ALL
                                    .iter()
                                    .map(|p| Tab::new().label(p.label())),
                            )
                            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                if let Some(&pos) = PinToolbarPosition::ALL.get(*idx) {
                                    this.draft.pin_prefs.toolbar_position = pos;
                                    this.schedule_autosave(window, cx);
                                }
                            })),
                    ),
            );

        let lc = self.draft.capture_behavior.long_capture;
        let long_capture_box = GroupBox::new()
            .id("cap-settings-long-capture")
            .fill()
            .min_w_0()
            .title("长截图默认参数")
            .child(
                SettingSection::new()
                    .child(
                        SettingRow::new("默认拼接方向").compact().control(
                            TabBar::new("cap-lc-dir-tab")
                                .pill()
                                .with_size(Size::XSmall)
                                .selected_index(usize::from(lc.horizontal))
                                .child(Tab::new().label("纵向"))
                                .child(Tab::new().label("横向"))
                                .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                    this.draft.capture_behavior.long_capture.horizontal = *idx == 1;
                                    this.schedule_autosave(window, cx);
                                })),
                        ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("自动滚动间隔"))
                                    .child(
                                        NumberStepper::new(
                                            "cap-lc-int",
                                            lc.scroll_interval_ms as i32,
                                        )
                                        .range(60, 300)
                                        .step(20)
                                        .unit("ms")
                                        .width(px(116.0))
                                        .on_change(cx.listener(|this, val, window, cx| {
                                            this.draft
                                                .capture_behavior
                                                .long_capture
                                                .scroll_interval_ms = *val as u32;
                                            this.schedule_autosave(window, cx);
                                        })),
                                    ),
                            )
                            .child(
                                Switch::new("cap-lc-auto-trim")
                                    .with_size(Size::Small)
                                    .checked(lc.auto_trim)
                                    .label("自动裁剪重复头尾")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_behavior.long_capture.auto_trim = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    ),
            );

        let bf = &self.draft.capture_beautify;
        let beautify_box = GroupBox::new()
            .id("cap-settings-beautify")
            .fill()
            .min_w_0()
            .title("默认截图美化")
            .child(
                v_flex()
                    .w_full()
                    .gap_2p5()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Switch::new("cap-bf-set-rounded")
                                    .with_size(Size::Small)
                                    .checked(bf.rounded_enabled)
                                    .label("启用圆角")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft.capture_beautify.rounded_enabled = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            )
                            .child(div().text_xs().text_color(muted).child("默认不美化，开启后影响后续所有截图")),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .flex_wrap()
                            .child(div().text_xs().text_color(muted).child("边缘效果"))
                            .child(
                                TabBar::new("cap-bf-set-mode")
                                    .pill()
                                    .with_size(Size::XSmall)
                                    .selected_index(
                                        CaptureBorderMode::ALL
                                            .iter()
                                            .position(|&m| m == bf.effect_mode)
                                            .unwrap_or(0),
                                    )
                                    .children(
                                        CaptureBorderMode::ALL
                                            .iter()
                                            .map(|m| Tab::new().label(m.label())),
                                    )
                                    .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                        if let Some(&mode) = CaptureBorderMode::ALL.get(*idx) {
                                            this.draft.capture_beautify.effect_mode = mode;
                                            this.schedule_autosave(window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .flex_wrap()
                    .items_center()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("圆角"))
                            .child(
                                NumberStepper::new("cap-bf-set-rad", bf.corner_radius as i32)
                                    .range(0, 48)
                                    .step(2)
                                    .unit("px")
                                    .on_change(cx.listener(|this, val, window, cx| {
                                        this.draft.capture_beautify.corner_radius = *val as u32;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("强度"))
                            .child(
                                NumberStepper::new("cap-bf-set-str", bf.strength as i32)
                                    .range(0, 100)
                                    .step(5)
                                    .unit("%")
                                    .on_change(cx.listener(|this, val, window, cx| {
                                        this.draft.capture_beautify.strength = *val as u8;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("颜色"))
                            .child(ColorPicker::new(&self.bf_color_picker).with_size(Size::Small)),
                    ),
            );

        let ann = &self.draft.capture_behavior.annotation_defaults;
        let annotation_box = GroupBox::new()
            .id("cap-settings-annotation")
            .fill()
            .min_w_0()
            .title("默认标注样式")
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(div().text_xs().font_medium().text_color(muted).child("画笔与文字"))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .items_center()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("默认颜色"))
                                    .child(
                                        ColorPicker::new(&self.ann_color_picker)
                                            .with_size(Size::Small),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("线宽"))
                                    .child(
                                        NumberStepper::new("cap-ann-sw", ann.stroke_width as i32)
                                            .range(1, 24)
                                            .step(1)
                                            .unit("px")
                                            .on_change(cx.listener(|this, val, window, cx| {
                                                this.draft
                                                    .capture_behavior
                                                    .annotation_defaults
                                                    .stroke_width = *val as u8;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("字号"))
                                    .child(
                                        NumberStepper::new("cap-ann-fs", ann.text_font_size as i32)
                                            .range(8, 96)
                                            .step(2)
                                            .unit("px")
                                            .on_change(cx.listener(|this, val, window, cx| {
                                                this.draft
                                                    .capture_behavior
                                                    .annotation_defaults
                                                    .text_font_size = *val as u8;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(div().text_xs().font_medium().text_color(muted).child("马赛克与橡皮擦"))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("马赛克"))
                                    .child(
                                        TabBar::new("cap-ann-mosaic-tab")
                                            .pill()
                                            .with_size(Size::XSmall)
                                            .selected_index(usize::from(ann.mosaic_blur))
                                            .child(Tab::new().label("像素"))
                                            .child(Tab::new().label("模糊"))
                                            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                                this.draft.capture_behavior.annotation_defaults.mosaic_blur =
                                                    *idx == 1;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("粒度"))
                                    .child(
                                        NumberStepper::new(
                                            "cap-ann-mb",
                                            ann.mosaic_block_size as i32,
                                        )
                                        .range(4, 48)
                                        .step(2)
                                        .unit("px")
                                        .on_change(cx.listener(|this, val, window, cx| {
                                            this.draft
                                                .capture_behavior
                                                .annotation_defaults
                                                .mosaic_block_size = *val as u8;
                                            this.schedule_autosave(window, cx);
                                        })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .items_center()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("橡皮擦半径"))
                                    .child(
                                        NumberStepper::new(
                                            "cap-ann-er",
                                            ann.eraser_radius as i32,
                                        )
                                        .range(6, 48)
                                        .step(2)
                                        .unit("px")
                                        .on_change(cx.listener(|this, val, window, cx| {
                                            this.draft
                                                .capture_behavior
                                                .annotation_defaults
                                                .eraser_radius = *val as u8;
                                            this.schedule_autosave(window, cx);
                                        })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("步骤起始号"))
                                    .child(
                                        NumberStepper::new("cap-ann-st", ann.step_start as i32)
                                            .range(1, 99)
                                            .step(1)
                                            .on_change(cx.listener(|this, val, window, cx| {
                                                this.draft
                                                    .capture_behavior
                                                    .annotation_defaults
                                                    .step_start = *val as u32;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded(sub_radius)
                    .border_1()
                    .border_color(sub_border)
                    .bg(sub_bg)
                    .child(div().text_xs().font_medium().text_color(muted).child("聚光灯默认样式"))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_4()
                            .flex_wrap()
                            .items_center()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().text_xs().text_color(muted).child("形状"))
                                    .child(
                                        TabBar::new("cap-ann-spot-shape")
                                            .pill()
                                            .with_size(Size::XSmall)
                                            .selected_index(usize::from(ann.spotlight_ellipse))
                                            .child(Tab::new().label("矩形"))
                                            .child(Tab::new().label("椭圆"))
                                            .on_click(cx.listener(|this, idx: &usize, window, cx| {
                                                this.draft
                                                    .capture_behavior
                                                    .annotation_defaults
                                                    .spotlight_ellipse = *idx == 1;
                                                this.schedule_autosave(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("暗化"))
                                    .child(
                                        NumberStepper::new(
                                            "cap-ann-sp-op",
                                            ann.spotlight_opacity as i32,
                                        )
                                        .range(10, 100)
                                        .step(5)
                                        .unit("%")
                                        .on_change(cx.listener(|this, val, window, cx| {
                                            this.draft
                                                .capture_behavior
                                                .annotation_defaults
                                                .spotlight_opacity = *val as u8;
                                            this.schedule_autosave(window, cx);
                                        })),
                                    ),
                            )
                            .child(
                                Switch::new("cap-ann-spot-stroke")
                                    .with_size(Size::Small)
                                    .checked(ann.spotlight_stroke_enabled)
                                    .label("启用描边")
                                    .on_change(cx.listener(|this, value, window, cx| {
                                        this.draft
                                            .capture_behavior
                                            .annotation_defaults
                                            .spotlight_stroke_enabled = *value;
                                        this.schedule_autosave(window, cx);
                                    })),
                            ),
                    ),
            );

        let vis = self.draft.capture_behavior.toolbar_visibility;
        let toolbar_vis_box = GroupBox::new()
            .id("cap-settings-toolbar-vis")
            .fill()
            .min_w_0()
            .title("工具栏按钮显示")
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        Switch::new("cap-vis-spotlight")
                            .with_size(Size::Small)
                            .checked(vis.spotlight)
                            .label("聚光灯")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.capture_behavior.toolbar_visibility.spotlight = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-vis-qr")
                            .with_size(Size::Small)
                            .checked(vis.qr)
                            .label("二维码")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.capture_behavior.toolbar_visibility.qr = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-vis-long")
                            .with_size(Size::Small)
                            .checked(vis.long_capture)
                            .label("长截图")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.capture_behavior.toolbar_visibility.long_capture =
                                    *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-vis-record")
                            .with_size(Size::Small)
                            .checked(vis.record)
                            .label("区域录屏")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.capture_behavior.toolbar_visibility.record = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("cap-vis-studio")
                            .with_size(Size::Small)
                            .checked(vis.studio)
                            .label("转入画板")
                            .on_change(cx.listener(|this, value, window, cx| {
                                this.draft.capture_behavior.toolbar_visibility.studio = *value;
                                this.schedule_autosave(window, cx);
                            })),
                    ),
            );

        let two_col = !compact || expanded;
        let tab_bar = h_flex()
            .w_full()
            .px_6()
            .pt_3()
            .pb_1()
            .child(
                TabBar::new("cap-settings-tabs")
                    .pill()
                    .with_size(Size::Small)
                    .selected_index(self.active_tab)
                    .child(Tab::new().label("常规与快捷键"))
                    .child(Tab::new().label("截屏与标注"))
                    .child(Tab::new().label("贴图与长截图"))
                    .child(Tab::new().label("水印与取色"))
                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                        this.active_tab = *idx;
                        cx.notify();
                    })),
            );

        let grid = match self.active_tab {
            0 => {
                if two_col {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .items_start()
                        .child(v_flex().flex_1().min_w_0().gap_3().child(hotkeys))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_3()
                                .child(storage)
                                .child(recorder),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(hotkeys)
                        .child(storage)
                        .child(recorder)
                        .into_any_element()
                }
            }
            1 => {
                if two_col {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .items_start()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_3()
                                .child(behavior_box)
                                .child(toolbar_vis_box),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_3()
                                .child(annotation_box)
                                .child(beautify_box),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(behavior_box)
                        .child(annotation_box)
                        .child(beautify_box)
                        .child(toolbar_vis_box)
                        .into_any_element()
                }
            }
            2 => {
                if two_col {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .items_start()
                        .child(v_flex().flex_1().min_w_0().gap_3().child(pin_prefs_box))
                        .child(v_flex().flex_1().min_w_0().gap_3().child(long_capture_box))
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .child(pin_prefs_box)
                        .child(long_capture_box)
                        .into_any_element()
                }
            }
            _ => v_flex()
                .w_full()
                .min_w_0()
                .gap_3()
                .child(color_and_watermark)
                .into_any_element(),
        };

        v_flex()
            .size_full()
            .min_w_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when(!self.embedded, |el| el.child(header).child(tab_bar))
            .child(
                div()
                    .id("cap-settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .px_6()
                    .py_3()
                    .child(grid),
            )
    }
}
