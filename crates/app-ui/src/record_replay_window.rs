//! 普通录制回放剪辑浮窗（模块 R04）。
//!
//! 职责：
//! - 加载 `RecordedSessionBundle` 并以 GPUI `RenderImage` 实时回放（严格 `cx.drop_image` 释放旧帧显存）；
//! - 支持播放/暂停（`Space`）、进度条快跳与单帧步进（`←`/`→`）、起止时间裁剪、画面四周像素裁边、
//!   `0.2x–2.0x` 倍速调节、系统声音与麦克风双轨独立音量调节及静音；
//! - 导出为 MP4 (H.264+AAC) / WebP / 纯 Rust GIF，完成后支持一键「复制文件到剪贴板（`CF_HDROP`）」与定位目录。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, UserNoticeLevel};
use canvas_bridge::pixel::bgra_to_render_image;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex};
use gpui_kit::gpui::{
    Bounds, Context, Corners, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Render, RenderImage, Styled, Task, Window,
    WindowControlArea, canvas, div, px, rgb, rgba, size,
};
use recorder::replay_editor::{RecordedSessionBundle, ReplayEditParams, ReplayExportFormat};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub const REPLAY_WINDOW_WIDTH: f32 = 760.0;
pub const REPLAY_WINDOW_HEIGHT: f32 = 620.0;

pub const REPLAY_SPEED_PRESETS: &[f32] = &[0.2, 0.5, 1.0, 1.5, 2.0];

/// 回放剪辑可编辑参数（纯数据，便于单测验证边界与裁剪约束）。
#[derive(Debug, Clone)]
pub struct ReplayEditState {
    pub duration_ms: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub playhead_ms: u32,
    pub trim_start_ms: u32,
    pub trim_end_ms: u32,
    pub crop_left: u32,
    pub crop_top: u32,
    pub crop_right: u32,
    pub crop_bottom: u32,
    pub speed: f32,
    pub system_volume: f32,
    pub system_muted: bool,
    pub mic_volume: f32,
    pub mic_muted: bool,
    pub format: ReplayExportFormat,
}

impl ReplayEditState {
    pub fn new(duration_ms: u32, width: u32, height: u32) -> Self {
        let dur = duration_ms.max(40);
        Self {
            duration_ms: dur,
            frame_width: width.max(16),
            frame_height: height.max(16),
            playhead_ms: 0,
            trim_start_ms: 0,
            trim_end_ms: dur,
            crop_left: 0,
            crop_top: 0,
            crop_right: 0,
            crop_bottom: 0,
            speed: 1.0,
            system_volume: 1.0,
            system_muted: false,
            mic_volume: 1.0,
            mic_muted: false,
            format: ReplayExportFormat::Mp4H264,
        }
    }

    pub fn set_trim_start_at_playhead(&mut self) {
        let max_start = self.trim_end_ms.saturating_sub(40);
        self.trim_start_ms = self.playhead_ms.min(max_start);
    }

    pub fn set_trim_end_at_playhead(&mut self) {
        let min_end = (self.trim_start_ms + 40).min(self.duration_ms);
        self.trim_end_ms = self.playhead_ms.clamp(min_end, self.duration_ms);
    }

    pub fn adjust_crop(&mut self, edge: u8, delta: i32) {
        // edge: 0=left, 1=top, 2=right, 3=bottom
        match edge {
            0 => {
                let max = self.frame_width.saturating_sub(self.crop_right + 32);
                self.crop_left = (self.crop_left as i32 + delta).clamp(0, max as i32) as u32;
            }
            1 => {
                let max = self.frame_height.saturating_sub(self.crop_bottom + 32);
                self.crop_top = (self.crop_top as i32 + delta).clamp(0, max as i32) as u32;
            }
            2 => {
                let max = self.frame_width.saturating_sub(self.crop_left + 32);
                self.crop_right = (self.crop_right as i32 + delta).clamp(0, max as i32) as u32;
            }
            _ => {
                let max = self.frame_height.saturating_sub(self.crop_top + 32);
                self.crop_bottom = (self.crop_bottom as i32 + delta).clamp(0, max as i32) as u32;
            }
        }
    }

    pub fn cycle_speed(&mut self) {
        let idx = REPLAY_SPEED_PRESETS
            .iter()
            .position(|&s| (s - self.speed).abs() < 0.05)
            .map(|i| (i + 1) % REPLAY_SPEED_PRESETS.len())
            .unwrap_or(2);
        self.speed = REPLAY_SPEED_PRESETS[idx];
    }

    pub fn to_export_params(&self, quality: f32) -> ReplayEditParams {
        ReplayEditParams {
            trim_start_ms: self.trim_start_ms,
            trim_end_ms: self.trim_end_ms,
            crop_left: self.crop_left,
            crop_top: self.crop_top,
            crop_right: self.crop_right,
            crop_bottom: self.crop_bottom,
            speed: self.speed.clamp(0.2, 2.0),
            system_volume: self.system_volume.clamp(0.0, 2.0),
            system_muted: self.system_muted,
            mic_volume: self.mic_volume.clamp(0.0, 2.0),
            mic_muted: self.mic_muted,
            quality,
            format: self.format,
        }
    }
}

pub struct RecordReplayView {
    services: AppServices,
    bundle: Option<Arc<RecordedSessionBundle>>,
    edit: ReplayEditState,
    current_frame_idx: usize,
    playing: bool,
    exporting: bool,
    exported_path: Option<PathBuf>,
    status_text: String,
    status_is_error: bool,
    preview_image: Option<Arc<RenderImage>>,
    preview_dims: Option<(u32, u32)>,
    timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    focus_handle: FocusHandle,
    _player_task: Option<Task<()>>,
}

impl RecordReplayView {
    pub fn new(
        session_dir: PathBuf,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (bundle, edit, status_text, status_is_error) = match RecordedSessionBundle::open(&session_dir) {
            Ok(b) => {
                let dur = b.duration_ms();
                let w = b.manifest.width;
                let h = b.manifest.height;
                let recovered_note = if !b.manifest.finalized {
                    "（已从意外中断会话自动恢复）"
                } else {
                    ""
                };
                let msg = format!(
                    "已加载 {} 帧 · {:.1}s · {w}×{h}{recovered_note}",
                    b.frame_count(),
                    dur as f64 / 1000.0
                );
                (Some(Arc::new(b)), ReplayEditState::new(dur, w, h), msg, false)
            }
            Err(err) => (
                None,
                ReplayEditState::new(1000, 320, 240),
                format!("打开录制缓存失败：{err}"),
                true,
            ),
        };

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        cx.on_release(|view: &mut RecordReplayView, cx| {
            if let Some(old) = view.preview_image.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();

        let mut view = Self {
            services,
            bundle,
            edit,
            current_frame_idx: 0,
            playing: false,
            exporting: false,
            exported_path: None,
            status_text,
            status_is_error,
            preview_image: None,
            preview_dims: None,
            timeline_bounds: Rc::new(Cell::new(Bounds::default())),
            focus_handle,
            _player_task: None,
        };
        view.refresh_preview_frame(window, cx);
        view
    }

    fn refresh_preview_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bundle) = &self.bundle else {
            return;
        };
        if bundle.frame_count() == 0 {
            return;
        }
        let idx = self.current_frame_idx.min(bundle.frame_count() - 1);
        match bundle.decode_preview_bgra(
            idx,
            self.edit.crop_left,
            self.edit.crop_top,
            self.edit.crop_right,
            self.edit.crop_bottom,
        ) {
            Ok((w, h, bgra)) => {
                if let Ok(img) = bgra_to_render_image(w, h, bgra) {
                    if let Some(old) = self.preview_image.replace(img) {
                        cx.drop_image(old, Some(window));
                    }
                    self.preview_dims = Some((w, h));
                }
            }
            Err(err) => {
                self.status_is_error = true;
                self.status_text = format!("解码预览帧失败：{err}");
            }
        }
        cx.notify();
    }

    fn seek_to_ms(&mut self, ms: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.playhead_ms = ms.min(self.edit.duration_ms);
        if let Some(bundle) = &self.bundle {
            self.current_frame_idx = bundle.frame_index_at_ms(self.edit.playhead_ms);
        }
        self.refresh_preview_frame(window, cx);
    }

    /// 点击时间轴轨道任意位置直接跳转对应帧（R04）。
    fn on_timeline_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.timeline_bounds.get();
        let track_w = f32::from(bounds.size.width);
        if track_w <= 1.0 {
            return;
        }
        let local_x = (f32::from(ev.position.x) - f32::from(bounds.origin.x)).clamp(0.0, track_w);
        let ratio = (local_x / track_w).clamp(0.0, 1.0);
        let target_ms = ((self.edit.duration_ms as f32) * ratio).round() as u32;
        self.seek_to_ms(target_ms, window, cx);
    }

    fn step_frame(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = false;
        self._player_task = None;
        let Some(bundle) = &self.bundle else {
            return;
        };
        let count = bundle.frame_count();
        if count == 0 {
            return;
        }
        let next = ((self.current_frame_idx as isize) + delta).clamp(0, (count - 1) as isize) as usize;
        self.current_frame_idx = next;
        self.edit.playhead_ms = bundle.manifest.frames[next].ts_ms;
        self.refresh_preview_frame(window, cx);
    }

    fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = !self.playing;
        if !self.playing {
            self._player_task = None;
            cx.notify();
            return;
        }
        if self.edit.playhead_ms < self.edit.trim_start_ms
            || self.edit.playhead_ms >= self.edit.trim_end_ms
        {
            self.seek_to_ms(self.edit.trim_start_ms, window, cx);
        }
        self._player_task = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let keep = this
                .update_in(cx, |view, window, cx| {
                    if !view.playing {
                        return false;
                    }
                    let step_ms = (40.0 * view.edit.speed).round().max(8.0) as u32;
                    let mut next_ms = view.edit.playhead_ms.saturating_add(step_ms);
                    if next_ms >= view.edit.trim_end_ms {
                        next_ms = view.edit.trim_start_ms;
                    }
                    view.seek_to_ms(next_ms, window, cx);
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        }));
        cx.notify();
    }

    fn export_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        if self.exporting {
            return;
        }
        self.playing = false;
        self._player_task = None;
        self.exporting = true;
        self.status_is_error = false;
        self.status_text = format!("正在导出 {}…", self.edit.format.label());
        cx.notify();

        let cfg = self.services.settings.load_settings();
        let params = self.edit.to_export_params(cfg.record_quality);
        let save_dir = cfg.save_directory;
        let naming = cfg.file_naming_pattern;
        let services = self.services.clone();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out_path = storage::config::ensure_unique_output_path(
                        &save_dir,
                        naming,
                        params.format.extension(),
                    )?;
                    bundle
                        .export_edited(params, &out_path)
                        .map_err(|e| e.to_string())
                })
                .await;

            let _ = this.update_in(cx, |view, _window, cx| {
                view.exporting = false;
                match res {
                    Ok(path) => {
                        let msg = format!("剪辑导出成功：{}", path.display());
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            &msg,
                        );
                        services.router.notify_user(UserNoticeLevel::Info, msg.clone());
                        view.exported_path = Some(path);
                        view.status_is_error = false;
                        view.status_text = msg;
                    }
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_text = format!("导出失败：{err}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_exported_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.exported_path.clone() else {
            return;
        };
        match platform_win32::capture::clipboard::write_files(&[path]) {
            Ok(()) => {
                self.status_is_error = false;
                self.status_text = "已复制导出文件到剪贴板（可直接粘贴发送）".into();
                self.services.router.notify_user(
                    UserNoticeLevel::Info,
                    "已复制录屏文件到剪贴板".into(),
                );
            }
            Err(err) => {
                self.status_is_error = true;
                self.status_text = format!("复制文件失败：{err}");
            }
        }
        cx.notify();
    }

    fn open_exported_folder(&self) {
        let Some(path) = self.exported_path.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let _ = platform_win32::pin::file_card::reveal_in_explorer(&path);
        });
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                window.remove_window();
            }
            "space" => {
                cx.stop_propagation();
                self.toggle_play(window, cx);
            }
            "left" | "arrowleft" => {
                cx.stop_propagation();
                self.step_frame(-1, window, cx);
            }
            "right" | "arrowright" => {
                cx.stop_propagation();
                self.step_frame(1, window, cx);
            }
            _ => {}
        }
    }
}

fn fmt_ms(ms: u32) -> String {
    let secs = ms / 1000;
    let tenths = (ms % 1000) / 100;
    format!("{:02}:{:02}.{tenths}", secs / 60, secs % 60)
}

impl Render for RecordReplayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hud_bg = hud_theme::surface();
        let hud_border = hud_theme::border();
        let hud_text = hud_theme::text();
        let hud_muted = hud_theme::muted_text();
        let btn_ghost = hud_theme::ghost_button_variant(cx);
        let btn_neutral = hud_theme::button_variant(cx);
        let btn_active = hud_theme::active_button_variant(cx);

        let has_sys_audio = self.bundle.as_ref().is_some_and(|b| b.manifest.has_system_audio);
        let has_mic_audio = self.bundle.as_ref().is_some_and(|b| b.manifest.has_mic_audio);

        let preview_img = self.preview_image.clone();
        let preview_dims = self.preview_dims.map(|(w, h)| (w as f32, h as f32));
        let preview_canvas = canvas(
            move |_, _, _| (),
            move |bounds, _, window, _| {
                if let (Some(img), Some((iw, ih))) = (&preview_img, preview_dims) {
                    let aw = f32::from(bounds.size.width).max(1.0);
                    let ah = f32::from(bounds.size.height).max(1.0);
                    let scale = (aw / iw.max(1.0)).min(ah / ih.max(1.0)).min(1.0);
                    let dw = (iw * scale).max(16.0);
                    let dh = (ih * scale).max(16.0);
                    let dx = f32::from(bounds.origin.x) + (aw - dw) * 0.5;
                    let dy = f32::from(bounds.origin.y) + (ah - dh) * 0.5;
                    let draw_bounds = Bounds::new(
                        gpui_kit::gpui::point(px(dx), px(dy)),
                        size(px(dw), px(dh)),
                    );
                    let _ = window.paint_image(
                        bounds,
                        draw_bounds,
                        Corners::default(),
                        Arc::clone(img),
                        0,
                        false,
                    );
                }
            },
        )
        .w_full()
        .h(px(330.0));

        let dur = self.edit.duration_ms.max(1) as f32;
        let trim_start_pct = (self.edit.trim_start_ms as f32 / dur).clamp(0.0, 1.0);
        let trim_end_pct = (self.edit.trim_end_ms as f32 / dur).clamp(trim_start_pct, 1.0);
        let play_pct = (self.edit.playhead_ms as f32 / dur).clamp(0.0, 1.0);
        let tl_bounds_cell = Rc::clone(&self.timeline_bounds);
        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(2.0))
                .color(hud_theme::separator())
        };

        let mut root = v_flex()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .p_3()
            .gap_2()
            .rounded(px(12.0))
            .shadow_lg()
            .bg(hud_bg)
            .border_1()
            .border_color(hud_border)
            .text_xs()
            .text_color(hud_text)
            // 标题拖拽栏
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .window_control_area(WindowControlArea::Drag)
                            .items_center()
                            .gap_1p5()
                            .flex_1()
                            .child(
                                Icon::new(icon(ActionIcon::DragHandle))
                                    .size(px(12.0))
                                    .text_color(hud_muted),
                            )
                            .child(div().font_semibold().child("录屏回放与剪辑编辑器")),
                    )
                    .child(
                        Button::new("replay-close")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::Close)).size(px(12.0)))
                            .tooltip("关闭 (Esc)")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            // 画面预览区（含四周裁边蓝色边界与外围遮罩）
            .child(
                div()
                    .w_full()
                    .h(px(334.0))
                    .p_0p5()
                    .rounded(px(8.0))
                    .bg(rgba(0x020617DD))
                    .border_1()
                    .border_color(hud_border)
                    .child(preview_canvas),
            )
            // 可点击跳转的时间轴轨道（蓝色裁剪区间 + 白色播放头）
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .font_family("Consolas")
                            .child(format!(
                                "{} / {}",
                                fmt_ms(self.edit.playhead_ms),
                                fmt_ms(self.edit.duration_ms)
                            ))
                            .child(
                                div().text_color(rgb(0x93C5FD)).child(format!(
                                    "裁剪 {} ~ {} · {:.1}x（点击轨道跳转）",
                                    fmt_ms(self.edit.trim_start_ms),
                                    fmt_ms(self.edit.trim_end_ms),
                                    self.edit.speed
                                )),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(16.0))
                            .rounded(px(8.0))
                            .bg(rgba(0x1E293BFF))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(Self::on_timeline_mouse_down),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        tl_bounds_cell.set(bounds);
                                    },
                                    move |bounds, _, window, _| {
                                        let tw = f32::from(bounds.size.width).max(1.0);
                                        let th = f32::from(bounds.size.height).max(1.0);
                                        let ox = f32::from(bounds.origin.x);
                                        let oy = f32::from(bounds.origin.y);
                                        let seg_x = ox + trim_start_pct * tw;
                                        let seg_w = ((trim_end_pct - trim_start_pct) * tw).max(4.0);
                                        window.paint_quad(gpui_kit::gpui::fill(
                                            Bounds::new(
                                                gpui_kit::gpui::point(px(seg_x), px(oy)),
                                                size(px(seg_w), px(th)),
                                            ),
                                            rgba(0x3B82F688),
                                        ));
                                        let ph_x = ox + (play_pct * (tw - 4.0)).clamp(0.0, tw - 4.0);
                                        window.paint_quad(gpui_kit::gpui::fill(
                                            Bounds::new(
                                                gpui_kit::gpui::point(px(ph_x), px(oy)),
                                                size(px(4.0), px(th)),
                                            ),
                                            rgb(0xF8FAFC),
                                        ));
                                    },
                                )
                                .size_full(),
                            ),
                    ),
            )
            // 图标化播放、步进、起止裁剪与倍速控制行
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("replay-prev")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::StepBack)).size(px(14.0)))
                            .tooltip("上一帧 (←)")
                            .on_click(cx.listener(|this, _, window, cx| this.step_frame(-1, window, cx))),
                    )
                    .child(
                        Button::new("replay-play")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(28.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(if self.playing { btn_active } else { btn_neutral })
                            .icon(
                                Icon::new(icon(if self.playing {
                                    ActionIcon::Pause
                                } else {
                                    ActionIcon::Resume
                                }))
                                .size(px(14.0)),
                            )
                            .tooltip(if self.playing {
                                "暂停 (Space)"
                            } else {
                                "播放 (Space)"
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_play(window, cx))),
                    )
                    .child(
                        Button::new("replay-next")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::StepForward)).size(px(14.0)))
                            .tooltip("下一帧 (→)")
                            .on_click(cx.listener(|this, _, window, cx| this.step_frame(1, window, cx))),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("replay-trim-start")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_neutral)
                            .icon(Icon::new(icon(ActionIcon::TrimBefore)).size(px(12.0)))
                            .label("设起点")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.set_trim_start_at_playhead();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("replay-trim-end")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_neutral)
                            .icon(Icon::new(icon(ActionIcon::TrimAfter)).size(px(12.0)))
                            .label("设终点")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.set_trim_end_at_playhead();
                                cx.notify();
                            })),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("replay-speed")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_active)
                            .icon(Icon::new(icon(ActionIcon::Gauge)).size(px(12.0)))
                            .label(format!("{:.1}x", self.edit.speed))
                            .tooltip("点击循环切换倍速（0.2x / 0.5x / 1.0x / 1.5x / 2.0x）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.cycle_speed();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("replay-reset-trim")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .custom(btn_ghost)
                            .icon(Icon::new(icon(ActionIcon::Reset)).size(px(13.0)))
                            .tooltip("重置时间裁剪、四周裁边与倍速")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.trim_start_ms = 0;
                                this.edit.trim_end_ms = this.edit.duration_ms;
                                this.edit.crop_left = 0;
                                this.edit.crop_top = 0;
                                this.edit.crop_right = 0;
                                this.edit.crop_bottom = 0;
                                this.edit.speed = 1.0;
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    // 双轨音频控制（系统音 + 麦克风）
                    .child(
                        Button::new("audio-sys-mute")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!has_sys_audio)
                            .custom(if !has_sys_audio || self.edit.system_muted {
                                btn_ghost
                            } else {
                                btn_active
                            })
                            .icon(
                                Icon::new(icon(if !has_sys_audio || self.edit.system_muted {
                                    ActionIcon::VolumeOff
                                } else {
                                    ActionIcon::VolumeOn
                                }))
                                .size(px(13.0)),
                            )
                            .tooltip(if !has_sys_audio {
                                "本次录制无系统音轨"
                            } else if self.edit.system_muted {
                                "系统音已静音（点击恢复）"
                            } else {
                                "系统音已开启（点击静音）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.system_muted = !this.edit.system_muted;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("audio-sys-vol")
                            .with_size(Size::XSmall)
                            .compact()
                            .disabled(!has_sys_audio || self.edit.system_muted)
                            .custom(btn_ghost)
                            .label(format!("{}%", (self.edit.system_volume * 100.0).round() as i32))
                            .tooltip("点击调节系统音音量 (25%–200%)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.system_volume = if this.edit.system_volume >= 1.95 {
                                    0.25
                                } else {
                                    (this.edit.system_volume + 0.25).min(2.0)
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("audio-mic-mute")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!has_mic_audio)
                            .custom(if !has_mic_audio || self.edit.mic_muted {
                                btn_ghost
                            } else {
                                btn_active
                            })
                            .icon(
                                Icon::new(icon(if !has_mic_audio || self.edit.mic_muted {
                                    ActionIcon::MicOff
                                } else {
                                    ActionIcon::MicOn
                                }))
                                .size(px(13.0)),
                            )
                            .tooltip(if !has_mic_audio {
                                "本次录制无麦克风音轨"
                            } else if self.edit.mic_muted {
                                "麦克风已静音（点击恢复）"
                            } else {
                                "麦克风已开启（点击静音）"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.mic_muted = !this.edit.mic_muted;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("audio-mic-vol")
                            .with_size(Size::XSmall)
                            .compact()
                            .disabled(!has_mic_audio || self.edit.mic_muted)
                            .custom(btn_ghost)
                            .label(format!("{}%", (self.edit.mic_volume * 100.0).round() as i32))
                            .tooltip("点击调节麦克风音量 (25%–200%)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.mic_volume = if this.edit.mic_volume >= 1.95 {
                                    0.25
                                } else {
                                    (this.edit.mic_volume + 0.25).min(2.0)
                                };
                                cx.notify();
                            })),
                    ),
            )
            // 画面四周双向裁边微调行（左/右/上/下 ±16px）
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Icon::new(icon(ActionIcon::Scissors))
                            .size(px(13.0))
                            .text_color(hud_muted),
                    )
                    .child(
                        div().font_family("Consolas").text_color(hud_muted).child(format!(
                            "L:{} R:{} T:{} B:{}",
                            self.edit.crop_left,
                            self.edit.crop_right,
                            self.edit.crop_top,
                            self.edit.crop_bottom
                        )),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("crop-l-dec")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("左-")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(0, -16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-l-inc")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("左+")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(0, 16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-r-dec")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("右-")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(2, -16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-r-inc")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("右+")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(2, 16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-t-dec")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("上-")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(1, -16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-t-inc")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("上+")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(1, 16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-b-dec")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("下-")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(3, -16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    )
                    .child(
                        Button::new("crop-b-inc")
                            .with_size(Size::XSmall)
                            .compact()
                            .custom(btn_ghost)
                            .label("下+")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit.adjust_crop(3, 16);
                                this.refresh_preview_frame(window, cx);
                            })),
                    ),
            );

        // 导出格式选择 + 导出 + 复制导出文件（CF_HDROP）+ 定位
        let mut export_row = h_flex()
            .gap_1p5()
            .items_center()
            .child(
                Button::new("exp-mp4")
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(if self.edit.format == ReplayExportFormat::Mp4H264 {
                        btn_active
                    } else {
                        btn_neutral
                    })
                    .label("MP4")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit.format = ReplayExportFormat::Mp4H264;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("exp-webp")
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(if self.edit.format == ReplayExportFormat::AnimatedWebp {
                        btn_active
                    } else {
                        btn_neutral
                    })
                    .label("WebP")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit.format = ReplayExportFormat::AnimatedWebp;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("exp-gif")
                    .with_size(Size::XSmall)
                    .compact()
                    .custom(if self.edit.format == ReplayExportFormat::AnimatedGif {
                        btn_active
                    } else {
                        btn_neutral
                    })
                    .label("GIF")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit.format = ReplayExportFormat::AnimatedGif;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("exp-run")
                    .with_size(Size::XSmall)
                    .compact()
                    .disabled(self.exporting || self.bundle.is_none())
                    .custom(btn_active)
                    .label(if self.exporting { "导出中…" } else { "导出保存" })
                    .on_click(cx.listener(|this, _, window, cx| this.export_now(window, cx))),
            );

        if self.exported_path.is_some() {
            export_row = export_row
                .child(
                    Button::new("exp-copy-file")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(btn_neutral)
                        .label("复制文件")
                        .on_click(cx.listener(|this, _, _, cx| this.copy_exported_file(cx))),
                )
                .child(
                    Button::new("exp-reveal")
                        .with_size(Size::XSmall)
                        .compact()
                        .custom(btn_ghost)
                        .label("打开位置")
                        .on_click(cx.listener(|this, _, _, _| this.open_exported_folder())),
                );
        }

        root = root.child(export_row).child(
            div()
                .text_color(if self.status_is_error {
                    hud_theme::danger()
                } else {
                    hud_muted
                })
                .child(self.status_text.clone()),
        );
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_edit_state_clamps_trim_crop_and_cycles_speeds() {
        let mut st = ReplayEditState::new(5000, 640, 480);
        st.playhead_ms = 1200;
        st.set_trim_start_at_playhead();
        assert_eq!(st.trim_start_ms, 1200);
        st.playhead_ms = 3600;
        st.set_trim_end_at_playhead();
        assert_eq!(st.trim_end_ms, 3600);

        // 裁边防越界（至少保留 32px）
        st.adjust_crop(0, 620);
        assert_eq!(st.crop_left, 608);
        st.adjust_crop(2, 100);
        assert_eq!(st.crop_right, 0);

        // 倍速循环 1.0 -> 1.5 -> 2.0 -> 0.2
        st.cycle_speed();
        assert!((st.speed - 1.5).abs() < 1e-3);
        st.cycle_speed();
        assert!((st.speed - 2.0).abs() < 1e-3);
        st.cycle_speed();
        assert!((st.speed - 0.2).abs() < 1e-3);
    }
}
