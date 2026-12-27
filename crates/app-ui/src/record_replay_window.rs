//! 录屏回放与极简剪映风格视频剪辑器（模块 R04）。
//!
//! 方案 A + 轨道两端直接掐头去尾：
//! - 刻度尺只放时间刻度与干净的「向下三角箭头」指针；平时无竖线，仅按住拖动时临时显示极细对齐辅助线；
//! - 视频轨最左/最右提供直接拖拽的「掐头 / 去尾」把手，裁掉区域自动半透明置暗；
//! - 剪刀按钮（`S`）职责单一：永远只在当前指针位置切一刀；切开后片段间形成可拖拽接缝（左右拖微调、双击/右键接缝直接合并）；
//! - 每个片段右上角自带就地启停按钮（置灰片段单击本体仅选中，必须点击就地开关或工具栏「启用」才恢复）；
//! - 支持时间轴缩放（`1x–8x`）与同步音频折线，导出仅将有效保留片段自动无缝拼接为高清 MP4。

use crate::hud_theme;
use crate::icons::{ActionIcon, icon};
use crate::services::{AppServices, UserNoticeLevel};
use canvas_bridge::pixel::bgra_to_render_image;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    Disableable as _, Icon, Selectable as _, Sizable as _, Size, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::gpui::{
    Bounds, Context, Corners, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels,
    Render, RenderImage, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled, Task, Window, WindowControlArea, canvas, div, point, prelude::FluentBuilder as _, px,
    rgb, rgba, size,
};
use recorder::replay_editor::{RecordedSessionBundle, ReplayEditParams, ReplayExportFormat};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const REPLAY_WINDOW_WIDTH: f32 = 780.0;
pub const REPLAY_WINDOW_HEIGHT: f32 = 605.0;

pub const REPLAY_SPEED_PRESETS: &[f32] = &[0.5, 1.0, 1.5, 2.0, 0.2];
const MIN_SEGMENT_MS: u32 = 120;
const MAX_UNDO_STEPS: usize = 32;
const MAX_TIMELINE_ZOOM: f32 = 8.0;

/// 有效时间轴 `[trim_start_ms, trim_end_ms]` 内的单个片段：`kept == true` 参与自动拼接，`false` 为置灰跳过。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipSegment {
    pub start_ms: u32,
    pub end_ms: u32,
    pub kept: bool,
}

impl ClipSegment {
    pub fn duration_ms(self) -> u32 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimelineDrag {
    None,
    Playhead,
    TrimStart,
    TrimEnd,
    /// 拖动两个相邻片段之间的接缝（索引为左侧片段 `idx`）。
    SplitSeam(usize),
}

/// 剪辑器纯状态。
#[derive(Debug, Clone)]
pub struct ReplayEditState {
    pub duration_ms: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub playhead_ms: u32,
    pub trim_start_ms: u32,
    pub trim_end_ms: u32,
    pub segments: Vec<ClipSegment>,
    pub selected_segment: usize,
    pub zoom: f32,
    pub view_start_ms: u32,
    undo_stack: Vec<(Vec<ClipSegment>, usize)>,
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
            segments: vec![ClipSegment {
                start_ms: 0,
                end_ms: dur,
                kept: true,
            }],
            selected_segment: 0,
            zoom: 1.0,
            view_start_ms: 0,
            undo_stack: Vec::new(),
            speed: 1.0,
            system_volume: 1.0,
            system_muted: false,
            mic_volume: 1.0,
            mic_muted: false,
            format: ReplayExportFormat::Mp4H264,
        }
    }

    pub fn visible_duration_ms(&self) -> u32 {
        let dur = self.duration_ms.max(40) as f32;
        ((dur / self.zoom.clamp(1.0, MAX_TIMELINE_ZOOM)).round() as u32)
            .clamp(400.min(self.duration_ms.max(40)), self.duration_ms.max(40))
    }

    pub fn view_end_ms(&self) -> u32 {
        (self.view_start_ms + self.visible_duration_ms()).min(self.duration_ms.max(40))
    }

    pub fn set_zoom(&mut self, next_zoom: f32) {
        self.zoom = next_zoom.clamp(1.0, MAX_TIMELINE_ZOOM);
        let vis = self.visible_duration_ms();
        let max_start = self.duration_ms.saturating_sub(vis);
        let centered = self.playhead_ms.saturating_sub(vis / 2);
        self.view_start_ms = centered.min(max_start);
    }

    pub fn pan_view_ms(&mut self, delta_ms: i32) {
        let vis = self.visible_duration_ms();
        let max_start = self.duration_ms.saturating_sub(vis) as i32;
        self.view_start_ms = (self.view_start_ms as i32 + delta_ms).clamp(0, max_start.max(0)) as u32;
    }

    pub fn ensure_playhead_visible(&mut self) {
        let vis = self.visible_duration_ms();
        let max_start = self.duration_ms.saturating_sub(vis);
        if self.playhead_ms < self.view_start_ms {
            self.view_start_ms = self.playhead_ms.min(max_start);
        } else if self.playhead_ms > self.view_start_ms.saturating_add(vis) {
            self.view_start_ms = self.playhead_ms.saturating_sub(vis).min(max_start);
        }
    }

    pub fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack
            .push((self.segments.clone(), self.selected_segment));
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_segs, prev_sel)) = self.undo_stack.pop() else {
            return false;
        };
        self.segments = prev_segs;
        self.selected_segment = prev_sel;
        self.sync_bounds_from_segments();
        true
    }

    pub fn sync_bounds_from_segments(&mut self) {
        if self.segments.is_empty() {
            self.segments.push(ClipSegment {
                start_ms: 0,
                end_ms: self.duration_ms,
                kept: true,
            });
        }
        self.selected_segment = self.selected_segment.min(self.segments.len() - 1);
        self.trim_start_ms = self.segments.first().map(|s| s.start_ms).unwrap_or(0);
        self.trim_end_ms = self
            .segments
            .last()
            .map(|s| s.end_ms)
            .unwrap_or(self.duration_ms);
    }

    pub fn kept_count(&self) -> usize {
        self.segments.iter().filter(|s| s.kept).count()
    }

    pub fn total_kept_ms(&self) -> u32 {
        self.segments
            .iter()
            .filter(|s| s.kept)
            .map(|s| s.duration_ms())
            .sum()
    }

    pub fn selected_is_kept(&self) -> bool {
        self.segments
            .get(self.selected_segment)
            .is_some_and(|s| s.kept)
    }

    pub fn segment_index_at_ms(&self, ms: u32) -> usize {
        if ms <= self.trim_start_ms {
            return 0;
        }
        self.segments
            .iter()
            .position(|s| ms >= s.start_ms && ms < s.end_ms)
            .unwrap_or_else(|| self.segments.len().saturating_sub(1))
    }

    /// 剪刀职责单一：检查当前指针是否位于某片段内部（可切一刀）。
    pub fn can_split_at_playhead(&self) -> bool {
        let ph = self.playhead_ms;
        let min_half = (MIN_SEGMENT_MS / 2).max(40);
        self.segments
            .iter()
            .any(|s| ph > s.start_ms + min_half && ph + min_half < s.end_ms)
    }

    /// 在当前指针位置切一刀（绝不兼职删除切点）。
    pub fn split_at_playhead(&mut self) -> Result<(), &'static str> {
        let ph = self.playhead_ms;
        let min_half = (MIN_SEGMENT_MS / 2).max(40);
        let target_idx = self
            .segments
            .iter()
            .position(|s| ph > s.start_ms + min_half && ph + min_half < s.end_ms);
        let Some(idx) = target_idx else {
            return Err("请将指针移至有效片段内部再切分");
        };
        self.push_undo();
        let orig = self.segments[idx];
        self.segments[idx] = ClipSegment {
            start_ms: orig.start_ms,
            end_ms: ph,
            kept: orig.kept,
        };
        self.segments.insert(
            idx + 1,
            ClipSegment {
                start_ms: ph,
                end_ms: orig.end_ms,
                kept: orig.kept,
            },
        );
        self.selected_segment = idx + 1;
        self.sync_bounds_from_segments();
        Ok(())
    }

    /// 合并相邻两个片段（双击/右键接缝触发；若两段原本均置灰则保持置灰，绝不误启用）。
    pub fn remove_split(&mut self, left_idx: usize) -> bool {
        if left_idx + 1 >= self.segments.len() {
            return false;
        }
        self.push_undo();
        let right = self.segments.remove(left_idx + 1);
        self.segments[left_idx].end_ms = right.end_ms;
        let both_kept = self.segments[left_idx].kept && right.kept;
        let any_kept = self.segments[left_idx].kept || right.kept;
        self.segments[left_idx].kept = both_kept || (any_kept && self.kept_count() == 0);
        self.selected_segment = left_idx;
        self.sync_bounds_from_segments();
        true
    }

    /// 显式切换指定片段的「保留 ↔ 置灰跳过」（由就地开关或工具栏按钮/Delete 触发）。
    pub fn toggle_segment_kept(&mut self, idx: usize) -> Result<bool, &'static str> {
        if idx >= self.segments.len() {
            return Err("片段索引无效");
        }
        let currently_kept = self.segments[idx].kept;
        if currently_kept && self.kept_count() <= 1 {
            return Err("至少保留 1 个有效片段，可先切开后再置灰");
        }
        self.push_undo();
        self.segments[idx].kept = !currently_kept;
        self.selected_segment = idx;
        self.sync_bounds_from_segments();
        Ok(self.segments[idx].kept)
    }

    pub fn toggle_selected_kept(&mut self) -> Result<bool, &'static str> {
        let idx = self.selected_segment.min(self.segments.len() - 1);
        self.toggle_segment_kept(idx)
    }

    /// 轨道最左端直接「掐头」。
    pub fn drag_trim_start(&mut self, ms: u32) {
        let max_ms = self.segments[0]
            .end_ms
            .saturating_sub(MIN_SEGMENT_MS);
        let clamped = ms.min(max_ms);
        self.segments[0].start_ms = clamped;
        self.playhead_ms = clamped;
        self.selected_segment = 0;
        self.sync_bounds_from_segments();
    }

    /// 轨道最右端直接「去尾」。
    pub fn drag_trim_end(&mut self, ms: u32) {
        let last = self.segments.len() - 1;
        let min_ms = self.segments[last].start_ms.saturating_add(MIN_SEGMENT_MS);
        let clamped = ms.clamp(min_ms.min(self.duration_ms), self.duration_ms);
        self.segments[last].end_ms = clamped;
        self.playhead_ms = clamped;
        self.selected_segment = last;
        self.sync_bounds_from_segments();
    }

    /// 拖动相邻两段之间的接缝微调切点。
    pub fn drag_split_seam(&mut self, left_idx: usize, ms: u32) {
        if left_idx + 1 >= self.segments.len() {
            return;
        }
        let min_ms = self.segments[left_idx].start_ms + MIN_SEGMENT_MS;
        let max_ms = self.segments[left_idx + 1]
            .end_ms
            .saturating_sub(MIN_SEGMENT_MS);
        if min_ms > max_ms {
            return;
        }
        let clamped = ms.clamp(min_ms, max_ms);
        self.segments[left_idx].end_ms = clamped;
        self.segments[left_idx + 1].start_ms = clamped;
        self.playhead_ms = clamped;
        self.sync_bounds_from_segments();
    }

    pub fn jump_boundary(&mut self, forward: bool) -> u32 {
        let mut points: Vec<u32> = Vec::with_capacity(self.segments.len() + 1);
        points.push(self.trim_start_ms);
        for seg in &self.segments {
            points.push(seg.end_ms);
        }
        let cur = self.playhead_ms;
        let target = if forward {
            points
                .into_iter()
                .find(|&p| p > cur + 10)
                .unwrap_or(self.trim_end_ms)
        } else {
            points
                .into_iter()
                .rev()
                .find(|&p| p + 10 < cur)
                .unwrap_or(self.trim_start_ms)
        };
        self.playhead_ms = target;
        self.selected_segment = self.segment_index_at_ms(target);
        self.ensure_playhead_visible();
        target
    }

    pub fn reset_all(&mut self) {
        self.push_undo();
        self.segments = vec![ClipSegment {
            start_ms: 0,
            end_ms: self.duration_ms,
            kept: true,
        }];
        self.selected_segment = 0;
        self.zoom = 1.0;
        self.view_start_ms = 0;
        self.speed = 1.0;
        self.sync_bounds_from_segments();
    }

    pub fn cycle_speed(&mut self) {
        let idx = REPLAY_SPEED_PRESETS
            .iter()
            .position(|&s| (s - self.speed).abs() < 0.05)
            .map(|i| (i + 1) % REPLAY_SPEED_PRESETS.len())
            .unwrap_or(1);
        self.speed = REPLAY_SPEED_PRESETS[idx];
    }

    pub fn to_export_params(&self, quality: f32) -> ReplayEditParams {
        let kept_segments: Vec<(u32, u32)> = self
            .segments
            .iter()
            .filter(|s| s.kept)
            .map(|s| (s.start_ms, s.end_ms))
            .collect();
        let kept_start = kept_segments
            .first()
            .map(|(s, _)| *s)
            .unwrap_or(self.trim_start_ms);
        let kept_end = kept_segments
            .last()
            .map(|(_, e)| *e)
            .unwrap_or(self.trim_end_ms);
        ReplayEditParams {
            trim_start_ms: kept_start,
            trim_end_ms: kept_end,
            segments: kept_segments,
            crop_left: 0,
            crop_top: 0,
            crop_right: 0,
            crop_bottom: 0,
            speed: self.speed.clamp(0.2, 2.0),
            system_volume: self.system_volume.clamp(0.0, 2.0),
            system_muted: self.system_muted,
            mic_volume: self.mic_volume.clamp(0.0, 2.0),
            mic_muted: self.mic_muted,
            quality,
            format: ReplayExportFormat::Mp4H264,
        }
    }
}

pub struct RecordReplayView {
    services: AppServices,
    bundle: Option<Arc<RecordedSessionBundle>>,
    waveform: Arc<Vec<f32>>,
    edit: ReplayEditState,
    current_frame_idx: usize,
    decoded_frame_idx: Option<usize>,
    decode_in_flight: bool,
    pending_decode_idx: Option<usize>,
    playing: bool,
    exporting: bool,
    exported_path: Option<PathBuf>,
    drag_mode: TimelineDrag,
    drag_snapshot_saved: bool,
    hover_hint: Option<SharedString>,
    status_text: String,
    status_is_error: bool,
    preview_image: Option<Arc<RenderImage>>,
    preview_dims: Option<(u32, u32)>,
    timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    focus_handle: FocusHandle,
    _player_task: Option<Task<()>>,
    _decode_task: Option<Task<()>>,
}

impl RecordReplayView {
    pub fn new(
        session_dir: PathBuf,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (bundle, waveform, edit, status_text, status_is_error) =
            match RecordedSessionBundle::open(&session_dir) {
                Ok(b) => {
                    let dur = b.duration_ms();
                    let w = b.manifest.width;
                    let h = b.manifest.height;
                    let wf = Arc::new(b.compute_audio_waveform(320));
                    let recovered = if !b.manifest.finalized {
                        " · 已自动恢复"
                    } else {
                        ""
                    };
                    let msg = format!(
                        "{w}×{h} · {} 帧 · {:.1}s{recovered}",
                        b.frame_count(),
                        dur as f64 / 1000.0
                    );
                    (
                        Some(Arc::new(b)),
                        wf,
                        ReplayEditState::new(dur, w, h),
                        msg,
                        false,
                    )
                }
                Err(err) => (
                    None,
                    Arc::new(Vec::new()),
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
            waveform,
            edit,
            current_frame_idx: 0,
            decoded_frame_idx: None,
            decode_in_flight: false,
            pending_decode_idx: None,
            playing: false,
            exporting: false,
            exported_path: None,
            drag_mode: TimelineDrag::None,
            drag_snapshot_saved: false,
            hover_hint: None,
            status_text,
            status_is_error,
            preview_image: None,
            preview_dims: None,
            timeline_bounds: Rc::new(Cell::new(Bounds::default())),
            focus_handle,
            _player_task: None,
            _decode_task: None,
        };
        view.request_preview_decode(true, window, cx);
        view
    }

    fn set_hint(&mut self, hint: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hover_hint != hint {
            self.hover_hint = hint;
            cx.notify();
        }
    }

    /// 单槽非抢占式异步解码（Latest-Wins）：
    /// 绝不取消正在进行的后台解码，仅记录最新目标帧并在当前帧解码完毕后立即衔接，
    /// 彻底解决播放/快速拖动时帧解码被 33ms 定时器反复打断导致画面静止的问题。
    fn request_preview_decode(&mut self, _force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        if bundle.frame_count() == 0 {
            return;
        }
        let idx = self.current_frame_idx.min(bundle.frame_count() - 1);
        if self.decode_in_flight {
            self.pending_decode_idx = Some(idx);
            return;
        }
        if self.decoded_frame_idx == Some(idx) {
            return;
        }
        self.decode_in_flight = true;
        self.pending_decode_idx = None;

        self._decode_task = Some(cx.spawn_in(window, async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move { bundle.decode_preview_bgra(idx, 0, 0, 0, 0) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.decode_in_flight = false;
                match decoded {
                    Ok((w, h, bgra)) => {
                        if let Ok(img) = bgra_to_render_image(w, h, bgra) {
                            if let Some(old) = view.preview_image.replace(img) {
                                cx.drop_image(old, Some(window));
                            }
                            view.preview_dims = Some((w, h));
                            view.decoded_frame_idx = Some(idx);
                        }
                    }
                    Err(err) => {
                        view.status_is_error = true;
                        view.status_text = format!("解码预览帧失败：{err}");
                    }
                }
                cx.notify();
                if let Some(next_idx) = view.pending_decode_idx.take() {
                    if view.decoded_frame_idx != Some(next_idx) {
                        view.current_frame_idx = next_idx;
                        view.request_preview_decode(true, window, cx);
                    }
                }
            });
        }));
    }

    fn seek_to_ms(
        &mut self,
        ms: u32,
        force_decode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit.playhead_ms = ms.min(self.edit.duration_ms);
        self.edit.selected_segment = self.edit.segment_index_at_ms(self.edit.playhead_ms);
        self.edit.ensure_playhead_visible();
        if let Some(bundle) = &self.bundle {
            self.current_frame_idx = bundle.frame_index_at_ms(self.edit.playhead_ms);
        }
        cx.notify();
        self.request_preview_decode(force_decode, window, cx);
    }

    fn x_to_ms(&self, page_x: Pixels) -> Option<(f32, f32, u32)> {
        let bounds = self.timeline_bounds.get();
        let tw = f32::from(bounds.size.width);
        if tw <= 1.0 {
            return None;
        }
        let lx = (f32::from(page_x) - f32::from(bounds.origin.x)).clamp(0.0, tw);
        let vis = self.edit.visible_duration_ms().max(1) as f32;
        let ms = (self.edit.view_start_ms as f32 + (lx / tw) * vis)
            .round()
            .clamp(0.0, self.edit.duration_ms as f32) as u32;
        Some((lx, tw, ms))
    }

    fn hit_seam_index(&self, lx: f32, tw: f32, radius_px: f32) -> Option<usize> {
        let v_start = self.edit.view_start_ms as f32;
        let vis = self.edit.visible_duration_ms().max(1) as f32;
        (0..self.edit.segments.len().saturating_sub(1)).find(|&idx| {
            let bx = ((self.edit.segments[idx].end_ms as f32 - v_start) / vis) * tw;
            (lx - bx).abs() <= radius_px
        })
    }

    /// 刻度尺按下：纯净定位指针并开始拖拽（拖动期间显示临时对齐辅助线）。
    fn on_ruler_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playing = false;
        self._player_task = None;
        self.drag_snapshot_saved = false;
        let Some((_, _, ms)) = self.x_to_ms(ev.position.x) else {
            return;
        };
        self.drag_mode = TimelineDrag::Playhead;
        self.seek_to_ms(ms, true, window, cx);
    }

    /// 视频轨道左键按下：
    /// 1. 优先命中左右「掐头 / 去尾」把手（±10px）；
    /// 2. 其次命中片段接缝（±7px）：双击直接合并，按住拖动微调切点；
    /// 3. 单击任意片段（含置灰段）：仅选中并预览该帧，绝不自动启用置灰片段。
    fn on_track_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playing = false;
        self._player_task = None;
        self.drag_snapshot_saved = false;
        let Some((lx, tw, ms)) = self.x_to_ms(ev.position.x) else {
            return;
        };
        let v_start = self.edit.view_start_ms as f32;
        let vis = self.edit.visible_duration_ms().max(1) as f32;

        // 1. 掐头 / 去尾把手命中检测（以 8px 把手视觉中心为准）
        let start_center = (((self.edit.trim_start_ms as f32 - v_start) / vis) * tw)
            .clamp(0.0, (tw - 8.0).max(0.0))
            + 4.0;
        let end_center = (((self.edit.trim_end_ms as f32 - v_start) / vis) * tw - 8.0)
            .clamp(0.0, (tw - 8.0).max(0.0))
            + 4.0;
        let d_start = (lx - start_center).abs();
        let d_end = (lx - end_center).abs();
        if d_start <= 9.0 && d_start <= d_end {
            self.drag_mode = TimelineDrag::TrimStart;
            self.seek_to_ms(self.edit.trim_start_ms, true, window, cx);
            return;
        }
        if d_end <= 9.0 {
            self.drag_mode = TimelineDrag::TrimEnd;
            self.seek_to_ms(self.edit.trim_end_ms, true, window, cx);
            return;
        }

        // 2. 片段接缝命中检测（双击直接合并，单击拖动微调）
        if let Some(seam_idx) = self.hit_seam_index(lx, tw, 7.0) {
            if ev.click_count >= 2 {
                if self.edit.remove_split(seam_idx) {
                    self.status_is_error = false;
                    self.status_text = format!(
                        "已合并接缝两侧片段（当前 {} 段）",
                        self.edit.segments.len()
                    );
                    cx.notify();
                }
                return;
            }
            self.drag_mode = TimelineDrag::SplitSeam(seam_idx);
            self.seek_to_ms(self.edit.segments[seam_idx].end_ms, true, window, cx);
            return;
        }

        // 3. 单击片段仅选中并定位指针（不自动启用置灰片段）
        self.drag_mode = TimelineDrag::Playhead;
        self.seek_to_ms(ms, true, window, cx);
    }

    /// 视频轨道右键点击接缝：快捷合并取消该切点。
    fn on_track_right_click(
        &mut self,
        ev: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((lx, tw, _)) = self.x_to_ms(ev.position.x) else {
            return;
        };
        if let Some(seam_idx) = self.hit_seam_index(lx, tw, 9.0) {
            if self.edit.remove_split(seam_idx) {
                self.status_is_error = false;
                self.status_text = format!(
                    "已合并接缝两侧片段（当前 {} 段）",
                    self.edit.segments.len()
                );
                cx.notify();
            }
        }
    }

    fn on_timeline_scroll(
        &mut self,
        ev: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(d) => (d.x, d.y),
            ScrollDelta::Pixels(d) => (f32::from(d.x) / 32.0, f32::from(d.y) / 32.0),
        };
        if dx.abs() > dy.abs() && dx.abs() > 0.05 {
            let step = (self.edit.visible_duration_ms() as f32 * 0.12 * (-dx)).round() as i32;
            self.edit.pan_view_ms(step);
        } else if dy.abs() > 0.05 {
            let factor = if dy > 0.0 { 1.35 } else { 1.0 / 1.35 };
            self.edit.set_zoom(self.edit.zoom * factor);
        }
        cx.notify();
    }

    fn on_timeline_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag_mode == TimelineDrag::None {
            return;
        }
        if !ev.dragging() {
            self.drag_mode = TimelineDrag::None;
            self.drag_snapshot_saved = false;
            self.request_preview_decode(true, window, cx);
            cx.notify();
            return;
        }
        let Some((_, _, ms)) = self.x_to_ms(ev.position.x) else {
            return;
        };
        match self.drag_mode {
            TimelineDrag::None => {}
            TimelineDrag::Playhead => {
                self.seek_to_ms(ms, false, window, cx);
            }
            TimelineDrag::TrimStart => {
                if !self.drag_snapshot_saved {
                    self.edit.push_undo();
                    self.drag_snapshot_saved = true;
                }
                self.edit.drag_trim_start(ms);
                self.seek_to_ms(self.edit.playhead_ms, false, window, cx);
            }
            TimelineDrag::TrimEnd => {
                if !self.drag_snapshot_saved {
                    self.edit.push_undo();
                    self.drag_snapshot_saved = true;
                }
                self.edit.drag_trim_end(ms);
                self.seek_to_ms(self.edit.playhead_ms, false, window, cx);
            }
            TimelineDrag::SplitSeam(left_idx) => {
                if !self.drag_snapshot_saved {
                    self.edit.push_undo();
                    self.drag_snapshot_saved = true;
                }
                self.edit.drag_split_seam(left_idx, ms);
                self.seek_to_ms(self.edit.playhead_ms, false, window, cx);
            }
        }
    }

    fn on_timeline_mouse_up(
        &mut self,
        _ev: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag_mode != TimelineDrag::None {
            self.drag_mode = TimelineDrag::None;
            self.drag_snapshot_saved = false;
            self.request_preview_decode(true, window, cx);
            cx.notify();
        }
    }

    fn split_now(&mut self, cx: &mut Context<Self>) {
        match self.edit.split_at_playhead() {
            Ok(()) => {
                self.status_is_error = false;
                self.status_text = format!(
                    "已在 {} 切分（共 {} 段，拖接缝可微调、双击接缝合并）",
                    fmt_ms(self.edit.playhead_ms),
                    self.edit.segments.len()
                );
            }
            Err(msg) => {
                self.status_is_error = true;
                self.status_text = msg.into();
            }
        }
        cx.notify();
    }

    fn toggle_segment_kept(&mut self, idx: usize, cx: &mut Context<Self>) {
        match self.edit.toggle_segment_kept(idx) {
            Ok(kept) => {
                self.status_is_error = false;
                self.status_text = if kept {
                    format!("已启用第 {} 段（共 {} 段参与拼接）", idx + 1, self.edit.kept_count())
                } else {
                    format!(
                        "已置灰跳过第 {} 段（剩余 {} 段自动拼接）",
                        idx + 1,
                        self.edit.kept_count()
                    )
                };
            }
            Err(msg) => {
                self.status_is_error = true;
                self.status_text = msg.into();
            }
        }
        cx.notify();
    }

    fn toggle_selected_kept(&mut self, cx: &mut Context<Self>) {
        let idx = self.edit.selected_segment;
        self.toggle_segment_kept(idx, cx);
    }

    fn undo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.undo() {
            self.status_is_error = false;
            self.status_text = format!(
                "已撤销（当前保留 {} / {} 段）",
                self.edit.kept_count(),
                self.edit.segments.len()
            );
            self.seek_to_ms(self.edit.playhead_ms, true, window, cx);
        }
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
        let next =
            ((self.current_frame_idx as isize) + delta).clamp(0, (count - 1) as isize) as usize;
        self.current_frame_idx = next;
        self.edit.playhead_ms = bundle.manifest.frames[next].ts_ms;
        self.edit.selected_segment = self.edit.segment_index_at_ms(self.edit.playhead_ms);
        self.edit.ensure_playhead_visible();
        cx.notify();
        self.request_preview_decode(true, window, cx);
    }

    fn step_ms(&mut self, delta_ms: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = false;
        self._player_task = None;
        let next = (self.edit.playhead_ms as i32 + delta_ms)
            .clamp(0, self.edit.duration_ms as i32) as u32;
        self.seek_to_ms(next, true, window, cx);
    }

    fn jump_boundary(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = false;
        self._player_task = None;
        let target = self.edit.jump_boundary(forward);
        self.seek_to_ms(target, true, window, cx);
    }

    fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playing = !self.playing;
        if !self.playing {
            self._player_task = None;
            cx.notify();
            return;
        }
        let cur_in_kept = self
            .edit
            .segments
            .iter()
            .any(|s| s.kept && self.edit.playhead_ms >= s.start_ms && self.edit.playhead_ms < s.end_ms);
        if !cur_in_kept {
            if let Some(first_kept) = self.edit.segments.iter().find(|s| s.kept).copied() {
                self.seek_to_ms(first_kept.start_ms, true, window, cx);
            }
        }
        self._player_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last_tick = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let elapsed_ms = last_tick.elapsed().as_secs_f32() * 1000.0;
                last_tick = Instant::now();
                let keep = this
                    .update_in(cx, |view, window, cx| {
                        if !view.playing {
                            return false;
                        }
                        let step_ms = (elapsed_ms.clamp(8.0, 200.0) * view.edit.speed)
                            .round()
                            .max(8.0) as u32;
                        let cur = view.edit.playhead_ms;
                        let cand = cur.saturating_add(step_ms);
                        let next_ms = if view
                            .edit
                            .segments
                            .iter()
                            .any(|s| s.kept && cand >= s.start_ms && cand < s.end_ms)
                        {
                            cand
                        } else if let Some(next_kept) = view
                            .edit
                            .segments
                            .iter()
                            .find(|s| s.kept && s.start_ms >= cand)
                        {
                            next_kept.start_ms
                        } else {
                            view.edit
                                .segments
                                .iter()
                                .find(|s| s.kept)
                                .map(|s| s.start_ms)
                                .unwrap_or(view.edit.trim_start_ms)
                        };
                        view.seek_to_ms(next_ms, false, window, cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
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
        self.status_text = format!(
            "正在自动拼接 {} 个保留片段并导出高清 MP4…",
            self.edit.kept_count()
        );
        cx.notify();

        let cfg = self.services.settings.load_settings();
        let params = self.edit.to_export_params(cfg.record_quality);
        let save_dir = cfg.save_directory;
        let naming = cfg.file_naming_pattern;
        let services = self.services.clone();
        let services_bg = services.clone();
        let vid_w = self.edit.frame_width;
        let vid_h = self.edit.frame_height;

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let out_path = storage::config::ensure_unique_output_path(
                        &save_dir,
                        naming,
                        params.format.extension(),
                    )?;
                    let saved = bundle
                        .export_edited(params, &out_path)
                        .map_err(|e| e.to_string())?;
                    if let Err(err) = services_bg.storage.history.create_external_file(
                        &saved, vid_w, vid_h, None, "录屏剪辑",
                    ) {
                        tracing::warn!("录屏导出写入历史记录失败：{err}");
                    } else {
                        services_bg.live.bump_history();
                    }
                    Ok::<PathBuf, String>(saved)
                })
                .await;

            let _ = this.update_in(cx, |view, _window, cx| {
                view.exporting = false;
                match res {
                    Ok(path) => {
                        let msg = format!("已拼接保存：{}", path.display());
                        services.record_log(
                            storage::runtime_logs::LogLevel::Info,
                            storage::runtime_logs::LogSource::Screenshot,
                            &msg,
                        );
                        services.router.show_save_toast("录屏已导出".into(), path.clone());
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

    fn open_exported_folder(&self) {
        let Some(path) = self.exported_path.clone() else {
            return;
        };
        let router = self.services.router.clone();
        std::thread::spawn(move || {
            if let Err(err) = platform_win32::pin::file_card::reveal_in_explorer(&path) {
                router.notify_user(UserNoticeLevel::Error, format!("打开文件位置失败：{err}"));
            }
        });
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;
        let alt = ev.keystroke.modifiers.alt;

        if ctrl && key == "z" {
            cx.stop_propagation();
            self.undo_edit(window, cx);
            return;
        }
        match key {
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
                if alt {
                    self.jump_boundary(false, window, cx);
                } else if shift {
                    self.step_ms(-500, window, cx);
                } else {
                    self.step_frame(-1, window, cx);
                }
            }
            "right" | "arrowright" => {
                cx.stop_propagation();
                if alt {
                    self.jump_boundary(true, window, cx);
                } else if shift {
                    self.step_ms(500, window, cx);
                } else {
                    self.step_frame(1, window, cx);
                }
            }
            "s" => {
                cx.stop_propagation();
                self.split_now(cx);
            }
            "delete" | "backspace" => {
                cx.stop_propagation();
                self.toggle_selected_kept(cx);
            }
            "=" | "+" => {
                cx.stop_propagation();
                self.edit.set_zoom(self.edit.zoom * 1.5);
                cx.notify();
            }
            "-" => {
                cx.stop_propagation();
                self.edit.set_zoom(self.edit.zoom / 1.5);
                cx.notify();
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

fn fmt_ruler_label(ms: u32, step_ms: u32) -> String {
    if step_ms < 1000 {
        fmt_ms(ms)
    } else {
        let secs = ms / 1000;
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn ruler_major_step_ms(visible_ms: u32) -> u32 {
    if visible_ms <= 2_500 {
        500
    } else if visible_ms <= 8_000 {
        1_000
    } else if visible_ms <= 22_000 {
        2_000
    } else if visible_ms <= 60_000 {
        5_000
    } else {
        10_000
    }
}

impl Render for RecordReplayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface_bg = rgb(0x141518);
        let panel_bg = rgb(0x1B1D22);
        let track_bg = rgb(0x111216);
        let hud_border = rgb(0x2B2F3A);
        let hud_text = hud_theme::text();
        let hud_muted = hud_theme::muted_text();
        let btn_ghost = hud_theme::ghost_button_variant(cx);
        let btn_neutral = hud_theme::button_variant(cx);
        let btn_active = hud_theme::active_button_variant(cx);
        let btn_danger = hud_theme::danger_button_variant(cx);
        let btn_capcut_export = ButtonCustomVariant::new(cx)
            .color(rgb(0x00C4CC).into())
            .foreground(rgb(0x0A1014).into())
            .hover(rgb(0x22D3EE).into())
            .hover_foreground(rgb(0x0A1014).into())
            .active(rgb(0x0891B2).into());

        let has_sys_audio = self
            .bundle
            .as_ref()
            .is_some_and(|b| b.manifest.has_system_audio);
        let has_mic_audio = self
            .bundle
            .as_ref()
            .is_some_and(|b| b.manifest.has_mic_audio);
        let has_waveform = !self.waveform.is_empty();
        let audio_all_muted =
            (!has_sys_audio || self.edit.system_muted) && (!has_mic_audio || self.edit.mic_muted);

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
                    let draw_bounds = Bounds::new(point(px(dx), px(dy)), size(px(dw), px(dh)));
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
        .size_full();

        let dur_ms = self.edit.duration_ms.max(1);
        let v_start = self.edit.view_start_ms;
        let v_dur = self.edit.visible_duration_ms().max(1);
        let v_end = self.edit.view_end_ms();
        let v_start_f = v_start as f32;
        let v_dur_f = v_dur as f32;
        let dur_f = dur_ms as f32;

        let playhead_in_view =
            self.edit.playhead_ms >= v_start && self.edit.playhead_ms <= v_end;
        let play_pct = ((self.edit.playhead_ms as f32 - v_start_f) / v_dur_f).clamp(0.0, 1.0);
        let is_dragging = self.drag_mode != TimelineDrag::None;
        let drag_mode = self.drag_mode;
        let can_split = self.edit.can_split_at_playhead();
        let is_dirty = self.edit.segments.len() > 1
            || self.edit.trim_start_ms > 0
            || self.edit.trim_end_ms < dur_ms
            || (self.edit.speed - 1.0).abs() > 0.05
            || self.edit.zoom > 1.01;

        let trim_start_ms = self.edit.trim_start_ms;
        let trim_end_ms = self.edit.trim_end_ms;
        let segs_paint = self.edit.segments.clone();
        let segs_overlays = self.edit.segments.clone();
        let segs_wave = self.edit.segments.clone();
        let waveform = Arc::clone(&self.waveform);
        let sel_seg = self.edit.selected_segment;
        let sel_is_kept = self.edit.selected_is_kept();
        let tl_bounds_cell = Rc::clone(&self.timeline_bounds);
        let major_step = ruler_major_step_ms(v_dur);
        let first_major = (v_start / major_step) * major_step;
        let mut ruler_marks: Vec<(f32, String)> = Vec::new();
        let mut t_mark = first_major;
        while t_mark <= v_end {
            if t_mark >= v_start {
                let pct = (t_mark as f32 - v_start_f) / v_dur_f;
                ruler_marks.push((pct, fmt_ruler_label(t_mark, major_step)));
            }
            t_mark = t_mark.saturating_add(major_step);
        }

        let total_segs = self.edit.segments.len();
        let kept_segs = self.edit.kept_count();
        let kept_ms = self.edit.total_kept_ms();
        let can_undo = self.edit.can_undo();
        let zoom = self.edit.zoom;
        let can_disable_selected = sel_is_kept && kept_segs > 1;
        let can_enable_selected = !sel_is_kept;

        let make_sep = || {
            Separator::vertical()
                .h(px(14.0))
                .mx(px(1.5))
                .color(hud_theme::separator())
        };
        fn bind_hint(
            hint: &'static str,
            cx: &mut Context<RecordReplayView>,
        ) -> impl Fn(&bool, &mut Window, &mut gpui_kit::gpui::App) + 'static {
            cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hint(hovered.then(|| SharedString::from(hint)), cx);
            })
        }

        // 每个可见片段的文案与右上角就地开关元数据
        let mut kept_rank = 0usize;
        struct SegOverlay {
            idx: usize,
            left_pct: f32,
            right_pct: f32,
            width_pct: f32,
            kept: bool,
            label: String,
            can_toggle: bool,
        }
        let seg_overlays: Vec<SegOverlay> = segs_overlays
            .iter()
            .enumerate()
            .filter_map(|(idx, seg)| {
                if seg.kept {
                    kept_rank += 1;
                }
                if seg.end_ms <= v_start || seg.start_ms >= v_end {
                    return None;
                }
                let vis_s = seg.start_ms.max(v_start);
                let vis_e = seg.end_ms.min(v_end);
                let left_pct = ((vis_s as f32 - v_start_f) / v_dur_f).clamp(0.0, 1.0);
                let right_pct = ((vis_e as f32 - v_start_f) / v_dur_f).clamp(0.0, 1.0);
                let width_pct = (right_pct - left_pct).max(0.0);
                let label = if seg.kept {
                    format!("#{kept_rank} {:.1}s", seg.duration_ms() as f32 / 1000.0)
                } else {
                    "已置灰".into()
                };
                let can_toggle = !seg.kept || kept_segs > 1;
                Some(SegOverlay {
                    idx,
                    left_pct,
                    right_pct,
                    width_pct,
                    kept: seg.kept,
                    label,
                    can_toggle,
                })
            })
            .collect();

        let mut timeline_box = v_flex()
            .flex_shrink_0()
            .w_full()
            .rounded(px(8.0))
            .bg(track_bg)
            .border_1()
            .border_color(hud_border)
            .overflow_hidden()
            .on_scroll(cx.listener(Self::on_timeline_scroll))
            // 1. 纯净刻度尺：只有刻度与向下三角指针（无小剪刀干扰、无常驻竖线）
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(26.0))
                    .bg(panel_bg)
                    .border_b_1()
                    .border_color(hud_border)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_ruler_mouse_down))
                    .child(
                        canvas(
                            move |_, _, _| (),
                            move |bounds, _, window, _| {
                                let tw = f32::from(bounds.size.width).max(1.0);
                                let th = f32::from(bounds.size.height).max(1.0);
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let minor = (major_step / 4).max(100);
                                let mut t = (v_start / minor) * minor;
                                while t <= v_end {
                                    if t >= v_start {
                                        let x = ox + ((t as f32 - v_start_f) / v_dur_f) * tw;
                                        let is_major = t % major_step == 0;
                                        let tick_h = if is_major { 7.0 } else { 3.5 };
                                        window.paint_quad(gpui_kit::gpui::fill(
                                            Bounds::new(
                                                point(px(x), px(oy + th - tick_h)),
                                                size(px(1.0), px(tick_h)),
                                            ),
                                            if is_major {
                                                rgba(0x9CA3AFCC)
                                            } else {
                                                rgba(0x4B556388)
                                            },
                                        ));
                                    }
                                    t = t.saturating_add(minor);
                                }
                                // 干净的向下实心三角指针（仅在当前可视窗口内绘制，缩放平移时不卡边）
                                if playhead_in_view {
                                    let ph_x = ox + (play_pct * tw).clamp(6.0, (tw - 6.0).max(6.0));
                                    let mut arrow = PathBuilder::fill();
                                    arrow.move_to(point(px(ph_x - 6.0), px(oy + 12.0)));
                                    arrow.line_to(point(px(ph_x + 6.0), px(oy + 12.0)));
                                    arrow.line_to(point(px(ph_x), px(oy + 23.0)));
                                    arrow.close();
                                    if let Ok(path) = arrow.build() {
                                        window.paint_path(
                                            path,
                                            if is_dragging {
                                                rgb(0x38BDF8)
                                            } else {
                                                rgb(0x22D3EE)
                                            },
                                        );
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(ruler_marks.into_iter().map(|(pct, label)| {
                        div()
                            .absolute()
                            .top(px(1.0))
                            .left(gpui_kit::gpui::relative(pct.clamp(0.0, 0.93)))
                            .pl(px(3.0))
                            .font_family("Consolas")
                            .text_size(px(9.5))
                            .text_color(hud_muted)
                            .child(label)
                    })),
            )
            // 2. 视频片段轨：两端掐头去尾把手 + 片段接缝（可拖微调 / 双击或右键合并）+ 右上角就地启停开关
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(42.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_track_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_track_right_click))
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

                                // 掐头 / 去尾被裁掉的外侧暗区
                                if trim_start_ms > v_start {
                                    let cut_w = (((trim_start_ms.min(v_end) as f32 - v_start_f)
                                        / v_dur_f)
                                        * tw)
                                        .clamp(0.0, tw);
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(ox), px(oy + 4.0)),
                                            size(px(cut_w), px(th - 8.0)),
                                        ),
                                        rgba(0x090A0DCC),
                                    ));
                                }
                                if trim_end_ms < v_end {
                                    let cut_x = ox
                                        + (((trim_end_ms.max(v_start) as f32 - v_start_f) / v_dur_f)
                                            * tw)
                                            .clamp(0.0, tw);
                                    let cut_w = (ox + tw - cut_x).max(0.0);
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(cut_x), px(oy + 4.0)),
                                            size(px(cut_w), px(th - 8.0)),
                                        ),
                                        rgba(0x090A0DCC),
                                    ));
                                }

                                // 绘制各个片段（相邻片段间留出 3px 清晰接缝）
                                for (idx, seg) in segs_paint.iter().enumerate() {
                                    if seg.end_ms <= v_start || seg.start_ms >= v_end {
                                        continue;
                                    }
                                    let vs = seg.start_ms.max(v_start) as f32;
                                    let ve = seg.end_ms.min(v_end) as f32;
                                    let sx = ox + ((vs - v_start_f) / v_dur_f) * tw;
                                    let sw = (((ve - vs) / v_dur_f) * tw).max(4.0);
                                    let is_sel = idx == sel_seg;

                                    if is_sel {
                                        window.paint_quad(gpui_kit::gpui::fill(
                                            Bounds::new(
                                                point(px(sx + 1.5), px(oy + 3.0)),
                                                size(px((sw - 3.0).max(2.0)), px(th - 6.0)),
                                            ),
                                            if seg.kept {
                                                rgb(0x22D3EE)
                                            } else {
                                                rgb(0x94A3B8)
                                            },
                                        ));
                                    }
                                    let body_color = match (seg.kept, is_sel) {
                                        (true, true) => rgb(0x0E7490),
                                        (true, false) => rgb(0x155E75),
                                        (false, true) => rgb(0x272A33),
                                        (false, false) => rgb(0x1A1C22),
                                    };
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(sx + 3.0), px(oy + 5.0)),
                                            size(px((sw - 6.0).max(2.0)), px(th - 10.0)),
                                        ),
                                        body_color,
                                    ));
                                }

                                // 片段接缝微调线（拖动时高亮）
                                for idx in 0..segs_paint.len().saturating_sub(1) {
                                    let b_ms = segs_paint[idx].end_ms;
                                    if b_ms < v_start || b_ms > v_end {
                                        continue;
                                    }
                                    let bx = ox + ((b_ms as f32 - v_start_f) / v_dur_f) * tw;
                                    let active_seam = drag_mode == TimelineDrag::SplitSeam(idx);
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(bx - 1.0), px(oy + 5.0)),
                                            size(px(2.0), px(th - 10.0)),
                                        ),
                                        if active_seam {
                                            rgb(0x22D3EE)
                                        } else {
                                            rgba(0xCBD5E1AA)
                                        },
                                    ));
                                }

                                // 左端「掐头」把手
                                if trim_start_ms >= v_start && trim_start_ms <= v_end {
                                    let hx = ox
                                        + (((trim_start_ms as f32 - v_start_f) / v_dur_f) * tw)
                                            .clamp(0.0, (tw - 8.0).max(0.0));
                                    let active_h = drag_mode == TimelineDrag::TrimStart;
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(hx), px(oy + 3.0)),
                                            size(px(8.0), px(th - 6.0)),
                                        ),
                                        if active_h {
                                            rgb(0x38BDF8)
                                        } else {
                                            rgb(0x22D3EE)
                                        },
                                    ));
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(hx + 3.0), px(oy + 12.0)),
                                            size(px(2.0), px(th - 24.0)),
                                        ),
                                        rgb(0x0A1014),
                                    ));
                                }

                                // 右端「去尾」把手
                                if trim_end_ms >= v_start && trim_end_ms <= v_end {
                                    let hx = ox
                                        + (((trim_end_ms as f32 - v_start_f) / v_dur_f) * tw - 8.0)
                                            .clamp(0.0, (tw - 8.0).max(0.0));
                                    let active_h = drag_mode == TimelineDrag::TrimEnd;
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(hx), px(oy + 3.0)),
                                            size(px(8.0), px(th - 6.0)),
                                        ),
                                        if active_h {
                                            rgb(0x38BDF8)
                                        } else {
                                            rgb(0x22D3EE)
                                        },
                                    ));
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(hx + 3.0), px(oy + 12.0)),
                                            size(px(2.0), px(th - 24.0)),
                                        ),
                                        rgb(0x0A1014),
                                    ));
                                }

                                // 仅拖动指针/接缝/把手且指针在视窗内时临时显示 1px 极细对齐辅助线
                                if is_dragging && playhead_in_view {
                                    let ph_x = ox + (play_pct * tw).clamp(0.0, tw);
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(ph_x), px(oy)),
                                            size(px(1.0), px(th)),
                                        ),
                                        rgba(0x22D3EE99),
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    )
                    // 片段序号时长标签 + 右上角就地启停开关（多段时展示）
                    .children(seg_overlays.into_iter().flat_map(|ov| {
                        let mut nodes: Vec<gpui_kit::gpui::AnyElement> = Vec::new();
                        if ov.width_pct >= 0.08 {
                            nodes.push(
                                div()
                                    .absolute()
                                    .top(px(13.0))
                                    .left(gpui_kit::gpui::relative(ov.left_pct.clamp(0.0, 0.90)))
                                    .pl(px(11.0))
                                    .font_family("Consolas")
                                    .text_size(px(10.0))
                                    .text_color(if ov.kept {
                                        rgb(0xF8FAFC)
                                    } else {
                                        rgb(0x64748B)
                                    })
                                    .child(ov.label)
                                    .into_any_element(),
                            );
                        }
                        if total_segs > 1 && ov.width_pct >= 0.055 && ov.can_toggle {
                            let seg_idx = ov.idx;
                            let kept_now = ov.kept;
                            // 末段避让右侧 8px 去尾把手，防止点击穿透或遮挡
                            let right_offset = if seg_idx + 1 == total_segs {
                                -27.0
                            } else {
                                -21.0
                            };
                            nodes.push(
                                div()
                                    .id(("seg-inline-toggle", seg_idx))
                                    .absolute()
                                    .top(px(6.0))
                                    .left(gpui_kit::gpui::relative(ov.right_pct.clamp(0.04, 1.0)))
                                    .ml(px(right_offset))
                                    .size(px(16.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if kept_now {
                                        rgba(0x0A101499)
                                    } else {
                                        rgb(0x0E7490)
                                    })
                                    .hover(|s| {
                                        s.bg(if kept_now {
                                            rgb(0xB91C1C)
                                        } else {
                                            rgb(0x22D3EE)
                                        })
                                    })
                                    .on_hover(bind_hint(
                                        if kept_now {
                                            "点击就地置灰跳过该片段"
                                        } else {
                                            "点击就地重新启用该片段"
                                        },
                                        cx,
                                    ))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_segment_kept(seg_idx, cx);
                                    }))
                                    .child(
                                        Icon::new(icon(if kept_now {
                                            ActionIcon::Clear
                                        } else {
                                            ActionIcon::Check
                                        }))
                                        .size(px(10.0))
                                        .text_color(rgb(0xF8FAFC)),
                                    )
                                    .into_any_element(),
                            );
                        }
                        nodes
                    })),
            );

        // 3. 音频连续折线轨（与掐头去尾/片段保留同步亮灰；拖动时同步临时辅助线）
        if has_waveform {
            timeline_box = timeline_box.child(
                div()
                    .relative()
                    .w_full()
                    .h(px(28.0))
                    .bg(rgb(0x0D151B))
                    .border_t_1()
                    .border_color(hud_border)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_ruler_mouse_down))
                    .child(
                        canvas(
                            move |_, _, _| (),
                            move |bounds, _, window, _| {
                                let tw = f32::from(bounds.size.width).max(1.0);
                                let th = f32::from(bounds.size.height).max(1.0);
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let base_y = oy + th - 4.0;
                                let usable_h = (th - 8.0).max(4.0);
                                let n = waveform.len();
                                if n >= 2 {
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(ox), px(base_y)),
                                            size(px(tw), px(1.0)),
                                        ),
                                        rgba(0x33415566),
                                    ));
                                    // 先绘制全长暗灰背景波形（覆盖掐头去尾区），再叠加有效片段亮色波形
                                    let mut full_pb = PathBuilder::stroke(px(1.2));
                                    let mut started = false;
                                    for i in 0..n {
                                        let sample_ms = (i as f32 / (n - 1) as f32) * dur_f;
                                        if sample_ms < v_start_f || sample_ms > v_end as f32 {
                                            continue;
                                        }
                                        let x = ox
                                            + (((sample_ms - v_start_f) / v_dur_f).clamp(0.0, 1.0))
                                                * tw;
                                        let y = base_y - waveform[i] * usable_h;
                                        if !started {
                                            full_pb.move_to(point(px(x), px(y)));
                                            started = true;
                                        } else {
                                            full_pb.line_to(point(px(x), px(y)));
                                        }
                                    }
                                    if started {
                                        if let Ok(path) = full_pb.build() {
                                            window.paint_path(path, rgba(0x47556988));
                                        }
                                    }

                                    for seg in &segs_wave {
                                        if !seg.kept || audio_all_muted {
                                            continue;
                                        }
                                        if seg.end_ms <= v_start || seg.start_ms >= v_end {
                                            continue;
                                        }
                                        let vs = seg.start_ms.max(v_start);
                                        let ve = seg.end_ms.min(v_end);
                                        let i_start =
                                            ((vs as f32 / dur_f) * (n - 1) as f32).floor() as usize;
                                        let i_end = ((ve as f32 / dur_f) * (n - 1) as f32)
                                            .ceil()
                                            .min((n - 1) as f32)
                                            as usize;
                                        if i_end <= i_start {
                                            continue;
                                        }
                                        let mut pb = PathBuilder::stroke(px(1.5));
                                        for i in i_start..=i_end {
                                            let sample_ms = (i as f32 / (n - 1) as f32) * dur_f;
                                            let x = ox
                                                + (((sample_ms - v_start_f) / v_dur_f)
                                                    .clamp(0.0, 1.0))
                                                    * tw;
                                            let y = base_y - waveform[i] * usable_h;
                                            let pt = point(px(x), px(y));
                                            if i == i_start {
                                                pb.move_to(pt);
                                            } else {
                                                pb.line_to(pt);
                                            }
                                        }
                                        if let Ok(path) = pb.build() {
                                            window.paint_path(path, rgb(0x2DD4BF));
                                        }
                                    }
                                }
                                if is_dragging && playhead_in_view {
                                    let ph_x = ox + (play_pct * tw).clamp(0.0, tw);
                                    window.paint_quad(gpui_kit::gpui::fill(
                                        Bounds::new(
                                            point(px(ph_x), px(oy)),
                                            size(px(1.0), px(th)),
                                        ),
                                        rgba(0x22D3EE99),
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    ),
            );
        }

        let top_hint = self.hover_hint.clone().unwrap_or_else(|| {
            SharedString::from(format!(
                "保留 {kept_segs}/{total_segs} 段（共 {}） · 两端把手直接掐头去尾 · 拖接缝微调 / 双击接缝合并 · 滚轮缩放 {:.1}x",
                fmt_ms(kept_ms),
                zoom
            ))
        });

        v_flex()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(Self::on_timeline_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_timeline_mouse_up))
            .size_full()
            .p_2p5()
            .gap_1p5()
            .rounded(px(12.0))
            .shadow_lg()
            .bg(surface_bg)
            .border_1()
            .border_color(hud_border)
            .text_xs()
            .text_color(hud_text)
            // 顶部栏
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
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
                            .child(div().font_semibold().child("简易剪辑"))
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_color(if self.status_is_error {
                                        hud_theme::danger()
                                    } else {
                                        hud_muted
                                    })
                                    .truncate()
                                    .child(self.status_text.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .when(self.exported_path.is_some(), |r| {
                                r.child(
                                    Button::new("exp-reveal")
                                        .with_size(Size::XSmall)
                                        .compact()
                                        .selected(true)
                                        .custom(btn_active)
                                        .icon(Icon::new(icon(ActionIcon::FolderOpen)).size(px(13.0)))
                                        .label("打开位置")
                                        .on_hover(bind_hint(
                                            "在资源管理器中精准定位并选中导出视频",
                                            cx,
                                        ))
                                        .on_click(cx.listener(|this, _, _, _| {
                                            this.open_exported_folder()
                                        })),
                                )
                            })
                            .child(
                                Button::new("exp-run")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .disabled(self.exporting || self.bundle.is_none())
                                    .selected(true)
                                    .custom(btn_capcut_export)
                                    .icon(Icon::new(icon(ActionIcon::Save)).size(px(13.0)))
                                    .label(if self.exporting { "拼接导出中…" } else { "导出" })
                                    .on_hover(bind_hint("仅保留亮色片段并自动无缝拼接导出高清 MP4", cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.export_now(window, cx)
                                    })),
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
                                    .on_hover(bind_hint("关闭 (Esc)", cx))
                                    .on_click(|_, window, _| window.remove_window()),
                            ),
                    ),
            )
            // 中部纯净画面预览区（单击画面直接播放 / 暂停）
            .child(
                div()
                    .flex_1()
                    .min_h(px(210.0))
                    .w_full()
                    .p_0p5()
                    .rounded(px(8.0))
                    .bg(rgb(0x090A0D))
                    .border_1()
                    .border_color(hud_border)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.toggle_play(window, cx);
                        }),
                    )
                    .child(preview_canvas),
            )
            // 居中播放与箭头定位条
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px_1()
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_color(rgb(0x22D3EE))
                            .child(format!(
                                "{} / {}",
                                fmt_ms(self.edit.playhead_ms),
                                fmt_ms(dur_ms)
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("replay-jump-prev")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .p_0()
                                    .rounded(px(6.0))
                                    .custom(btn_ghost)
                                    .icon(Icon::new(icon(ActionIcon::AlignLeft)).size(px(13.0)))
                                    .on_hover(bind_hint("跳到上一个切点/起止点 (Alt+←)", cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.jump_boundary(false, window, cx)
                                    })),
                            )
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
                                    .on_hover(bind_hint("上一帧 (←，Shift+← 退 0.5s)", cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.step_frame(-1, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("replay-play")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(px(30.0))
                                    .h(px(24.0))
                                    .p_0()
                                    .rounded(px(6.0))
                                    .selected(self.playing)
                                    .custom(if self.playing { btn_active } else { btn_neutral })
                                    .icon(
                                        Icon::new(icon(if self.playing {
                                            ActionIcon::Pause
                                        } else {
                                            ActionIcon::Resume
                                        }))
                                        .size(px(14.0)),
                                    )
                                    .on_hover(bind_hint(
                                        if self.playing {
                                            "暂停 (Space)"
                                        } else {
                                            "预览播放（自动跳过置灰与裁掉区域，Space）"
                                        },
                                        cx,
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_play(window, cx)
                                    })),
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
                                    .on_hover(bind_hint("下一帧 (→，Shift+→ 进 0.5s)", cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.step_frame(1, window, cx)
                                    })),
                            )
                            .child(
                                Button::new("replay-jump-next")
                                    .with_size(Size::XSmall)
                                    .compact()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .p_0()
                                    .rounded(px(6.0))
                                    .custom(btn_ghost)
                                    .icon(Icon::new(icon(ActionIcon::AlignRight)).size(px(13.0)))
                                    .on_hover(bind_hint("跳到下一个切点/起止点 (Alt+→)", cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.jump_boundary(true, window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_color(hud_muted)
                            .child(format!("{}×{}", self.edit.frame_width, self.edit.frame_height)),
                    ),
            )
            // 按钮顶部专属提示条
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(16.0))
                    .px_1()
                    .text_size(px(11.0))
                    .text_color(if self.hover_hint.is_some() {
                        hud_text
                    } else {
                        hud_muted
                    })
                    .truncate()
                    .child(top_hint),
            )
            // 轨道上方工具栏（剪刀职责单一，所有状态精准反馈）
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .px_1p5()
                    .py_1()
                    .rounded(px(7.0))
                    .bg(panel_bg)
                    .child(
                        Button::new("replay-undo")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!can_undo)
                            .custom(if can_undo { btn_neutral } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::Undo)).size(px(13.0)))
                            .on_hover(bind_hint("撤销上一步 (Ctrl+Z)", cx))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.undo_edit(window, cx)
                            })),
                    )
                    .child(
                        Button::new("replay-split")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!can_split)
                            .custom(if can_split { btn_neutral } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::Scissors)).size(px(14.0)))
                            .on_hover(bind_hint(
                                if can_split {
                                    "在当前指针位置切一刀 (S，切开后可拖接缝微调或双击合并)"
                                } else {
                                    "将指针移至有效片段内部即可切分 (S)"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.split_now(cx);
                            })),
                    )
                    .child(
                        Button::new("replay-toggle-keep")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(26.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!can_disable_selected && !can_enable_selected)
                            .selected(can_enable_selected)
                            .custom(if can_enable_selected {
                                btn_active
                            } else if can_disable_selected {
                                btn_danger
                            } else {
                                btn_ghost
                            })
                            .icon(
                                Icon::new(icon(if can_enable_selected {
                                    ActionIcon::Check
                                } else {
                                    ActionIcon::Clear
                                }))
                                .size(px(13.0)),
                            )
                            .on_hover(bind_hint(
                                if can_enable_selected {
                                    "启用当前选中置灰片段（或直接点片段右上角 ✓）"
                                } else if can_disable_selected {
                                    "置灰跳过当前选中片段 (Delete，或点片段右上角 ×)"
                                } else {
                                    "请先切分出多个片段后再置灰跳过"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.toggle_selected_kept(cx);
                            })),
                    )
                    .child(
                        Button::new("replay-reset")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!is_dirty)
                            .custom(if is_dirty { btn_neutral } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::Reset)).size(px(13.0)))
                            .on_hover(bind_hint("重置全部片段、掐头去尾、缩放与倍速", cx))
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.playing = false;
                                this._player_task = None;
                                this.edit.reset_all();
                                this.status_is_error = false;
                                this.status_text = "已重置全部剪辑、缩放与倍速".into();
                                this.seek_to_ms(0, true, window, cx);
                            })),
                    )
                    .child(make_sep())
                    .child(
                        Button::new("replay-speed")
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .selected((self.edit.speed - 1.0).abs() > 0.05)
                            .custom(if (self.edit.speed - 1.0).abs() > 0.05 {
                                btn_active
                            } else {
                                btn_neutral
                            })
                            .icon(Icon::new(icon(ActionIcon::Gauge)).size(px(12.0)))
                            .label(format!("{:.1}x", self.edit.speed))
                            .on_hover(bind_hint("切换倍速 (0.2x / 0.5x / 1.0x / 1.5x / 2.0x)", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.cycle_speed();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("audio-sys-mute")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(24.0))
                            .p_0()
                            .rounded(px(6.0))
                            .disabled(!has_sys_audio)
                            .selected(has_sys_audio && !self.edit.system_muted)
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
                            .on_hover(bind_hint(
                                if !has_sys_audio {
                                    "无系统音轨"
                                } else if self.edit.system_muted {
                                    "系统音已静音"
                                } else {
                                    "系统音已开启"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.system_muted = !this.edit.system_muted;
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
                            .selected(has_mic_audio && !self.edit.mic_muted)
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
                            .on_hover(bind_hint(
                                if !has_mic_audio {
                                    "无麦克风音轨"
                                } else if self.edit.mic_muted {
                                    "麦克风已静音"
                                } else {
                                    "麦克风已开启"
                                },
                                cx,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.mic_muted = !this.edit.mic_muted;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    // 右侧时间轴缩放控制
                    .child(
                        Button::new("tl-zoom-out")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(22.0))
                            .p_0()
                            .rounded(px(5.0))
                            .disabled(zoom <= 1.01)
                            .custom(if zoom > 1.01 { btn_neutral } else { btn_ghost })
                            .icon(Icon::new(icon(ActionIcon::ZoomOut)).size(px(13.0)))
                            .on_hover(bind_hint("缩小时间轴刻度 (-)", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.set_zoom(this.edit.zoom / 1.5);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tl-zoom-reset")
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(22.0))
                            .rounded(px(5.0))
                            .selected(zoom > 1.01)
                            .custom(if zoom > 1.01 { btn_active } else { btn_ghost })
                            .label(format!("{zoom:.1}x"))
                            .on_hover(bind_hint("重置时间轴缩放为 1.0x", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.set_zoom(1.0);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tl-zoom-in")
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(24.0))
                            .h(px(22.0))
                            .p_0()
                            .rounded(px(5.0))
                            .disabled(zoom >= MAX_TIMELINE_ZOOM - 0.05)
                            .custom(if zoom < MAX_TIMELINE_ZOOM - 0.05 {
                                btn_neutral
                            } else {
                                btn_ghost
                            })
                            .icon(Icon::new(icon(ActionIcon::ZoomIn)).size(px(13.0)))
                            .on_hover(bind_hint("放大时间轴刻度 (+ / 滚轮)", cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit.set_zoom(this.edit.zoom * 1.5);
                                cx.notify();
                            })),
                    ),
            )
            // 底部时间轴（纯净刻度尺 + 掐头去尾与接缝片段轨 + 同步音频折线轨）
            .child(timeline_box)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_edit_state_clamps_trim_crop_and_cycles_speeds() {
        let mut st = ReplayEditState::new(5000, 640, 480);

        // 轨道两端直接掐头去尾：[400, 4600]
        st.drag_trim_start(400);
        st.drag_trim_end(4600);
        assert_eq!(st.trim_start_ms, 400);
        assert_eq!(st.trim_end_ms, 4600);
        assert_eq!(st.segments[0].start_ms, 400);
        assert_eq!(st.segments[0].end_ms, 4600);

        // 剪刀职责单一：切两刀变 3 段，拖动接缝微调，双击合并
        st.playhead_ms = 1800;
        assert_eq!(st.split_at_playhead(), Ok(()));
        st.playhead_ms = 3200;
        assert_eq!(st.split_at_playhead(), Ok(()));
        assert_eq!(st.segments.len(), 3);

        st.drag_split_seam(0, 2000);
        assert_eq!(st.segments[0].end_ms, 2000);
        assert_eq!(st.segments[1].start_ms, 2000);

        // 置灰中间段，仅导出两端保留片段
        assert_eq!(st.toggle_segment_kept(1), Ok(false));
        let exported = st.to_export_params(85.0);
        assert_eq!(exported.segments, vec![(400, 2000), (3200, 4600)]);

        // 合并接缝
        assert!(st.remove_split(0));
        assert_eq!(st.segments.len(), 2);

        // 时间轴缩放聚焦播放头
        st.playhead_ms = 2500;
        st.set_zoom(4.0);
        assert_eq!(st.visible_duration_ms(), 1250);
        assert!(st.playhead_ms >= st.view_start_ms && st.playhead_ms <= st.view_end_ms());

        // 倍速循环 1.0 -> 1.5 -> 2.0 -> 0.2
        st.cycle_speed();
        assert!((st.speed - 1.5).abs() < 1e-3);
        st.cycle_speed();
        assert!((st.speed - 2.0).abs() < 1e-3);
        st.cycle_speed();
        assert!((st.speed - 0.2).abs() < 1e-3);
    }
}
