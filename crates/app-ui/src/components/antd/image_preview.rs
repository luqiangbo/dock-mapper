//! 统一 Ant Design 风格全窗沉浸式图片预览 Lightbox（供截图历史、剪贴板图片共用）。
//!
//! 视觉与交互完全对标 Ant Design `Image.PreviewGroup`：
//! - 全窗暗色半透明遮罩（点击空白遮罩或按 Esc 即刻关闭），彻底去除多余白色弹窗卡片与嵌套边框；
//! - 图片悬浮居中占据最大视口面积，支持滚轮平滑缩放（25%–500%）、左键拖拽平移、双击 Fit ↔ 1:1；
//! - 顶部悬浮尺寸微标 / 进度计数（3 / 12）/ 右上角圆形关闭按钮；
//! - 左右边缘悬浮圆形切图按钮；
//! - 底部居中一体化深色毛玻璃操作胶囊（翻转 / 旋转 / 缩放 / 底纹 + 复制 / 另存 / 贴图 / OCR / 二维码 / 画板 / 收藏 / 信息 / 删除）；
//! - 信息与 OCR / 二维码结果以按需浮出的右侧深色磨砂浮层展示，平时完全不遮挡画面。

use crate::components::antd::descriptions::Descriptions;
use crate::components::antd::popconfirm::InlinePopconfirm;
use crate::icons::{ActionIcon, icon};
use canvas_bridge::pixel::bgra_to_render_image;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Render, RenderImage, ScrollDelta,
    ScrollEvent, SharedString, Styled, StyledImage as _, Window, canvas, div, fill, img, point,
    prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use std::path::PathBuf;
use std::sync::Arc;

pub const PREVIEW_ZOOM_MIN: f32 = 0.25;
pub const PREVIEW_ZOOM_MAX: f32 = 5.0;
pub const PREVIEW_ZOOM_STEP: f32 = 0.25;
pub const PREVIEW_WHEEL_FACTOR: f32 = 1.15;

/// 全局当前打开的图片预览 Lightbox 实体（挂载在 `MainShell` 顶层全窗覆盖层）。
#[derive(Default)]
pub struct ActiveImagePreview(pub Option<Entity<ImagePreviewModal>>);

impl Global for ActiveImagePreview {}

pub fn active_image_preview(cx: &App) -> Option<Entity<ImagePreviewModal>> {
    cx.try_global::<ActiveImagePreview>()
        .and_then(|g| g.0.clone())
}

pub fn close_image_preview(window: &mut Window, cx: &mut App) {
    if let Some(modal) = active_image_preview(cx) {
        modal.update(cx, |m, cx| m.clear_transformed_image(Some(window), cx));
    }
    cx.set_global(ActiveImagePreview(None));
    window.refresh();
}

pub fn clamp_preview_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return 1.0;
    }
    zoom.clamp(PREVIEW_ZOOM_MIN, PREVIEW_ZOOM_MAX)
}

pub fn zoom_in(zoom: f32) -> f32 {
    clamp_preview_zoom(zoom + PREVIEW_ZOOM_STEP)
}

pub fn zoom_out(zoom: f32) -> f32 {
    clamp_preview_zoom(zoom - PREVIEW_ZOOM_STEP)
}

pub fn wheel_zoom(zoom: f32, delta_y: f32) -> f32 {
    if delta_y > 0.0 {
        clamp_preview_zoom(zoom * PREVIEW_WHEEL_FACTOR)
    } else if delta_y < 0.0 {
        clamp_preview_zoom(zoom / PREVIEW_WHEEL_FACTOR)
    } else {
        clamp_preview_zoom(zoom)
    }
}

pub fn clamp_pan_offset(
    pan: [f32; 2],
    img_w: f32,
    img_h: f32,
    stage_w: f32,
    stage_h: f32,
) -> [f32; 2] {
    let max_x = ((img_w - stage_w) * 0.5).max(0.0) + 160.0;
    let max_y = ((img_h - stage_h) * 0.5).max(0.0) + 160.0;
    [pan[0].clamp(-max_x, max_x), pan[1].clamp(-max_y, max_y)]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PreviewBackdrop {
    #[default]
    Dark,
    Checkerboard,
    Light,
}

impl PreviewBackdrop {
    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Checkerboard,
            Self::Checkerboard => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "深色遮罩",
            Self::Checkerboard => "透明棋盘格",
            Self::Light => "浅色背景",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PreviewZoomMode {
    Fit,
    Manual(f32),
}

impl PreviewZoomMode {
    pub fn factor(self) -> f32 {
        match self {
            Self::Fit => 1.0,
            Self::Manual(z) => clamp_preview_zoom(z),
        }
    }
}

/// 供截图历史、剪贴板等任意来源构造的统一图片条目。
#[derive(Clone, Debug)]
pub struct PreviewImageItem {
    pub id: String,
    pub path: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub byte_size: u64,
    pub subtitle: Option<String>,
    pub favorite: bool,
    pub metadata: Vec<(String, String)>,
    pub ocr_text: Option<String>,
    pub qr_results: Vec<String>,
}

pub type PreviewItemCallback = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;
pub type PreviewFavoriteCallback = Arc<dyn Fn(&str, bool, &mut Window, &mut App) + Send + Sync>;

/// 统一弹窗支持的业务回调集合（按调用方能力可选提供）。
#[derive(Clone, Default)]
pub struct PreviewActionCallbacks {
    pub on_copy: Option<PreviewItemCallback>,
    pub on_save: Option<PreviewItemCallback>,
    pub on_pin: Option<PreviewItemCallback>,
    pub on_ocr: Option<PreviewItemCallback>,
    pub on_qr: Option<PreviewItemCallback>,
    pub on_studio: Option<PreviewItemCallback>,
    pub on_toggle_favorite: Option<PreviewFavoriteCallback>,
    pub on_delete: Option<PreviewItemCallback>,
    pub on_index_change: Option<PreviewItemCallback>,
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// 独立、有状态的全窗沉浸式图片预览 Lightbox 实体。
pub struct ImagePreviewModal {
    items: Vec<PreviewImageItem>,
    current_idx: usize,
    callbacks: PreviewActionCallbacks,
    zoom_mode: PreviewZoomMode,
    pan: [f32; 2],
    dragging: Option<([f32; 2], [f32; 2])>,
    quarter_turns: u8,
    flip_h: bool,
    flip_v: bool,
    backdrop: PreviewBackdrop,
    show_drawer: bool,
    confirming_delete: bool,
    ocr_busy: bool,
    transformed_image: Option<Arc<RenderImage>>,
    transformed_dims: Option<(u32, u32)>,
    transform_gen: u64,
    focus_handle: FocusHandle,
}

impl ImagePreviewModal {
    pub fn new(
        items: Vec<PreviewImageItem>,
        initial_index: usize,
        callbacks: PreviewActionCallbacks,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let clamped_idx = if items.is_empty() {
            0
        } else {
            initial_index.min(items.len() - 1)
        };
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        cx.on_release(|view: &mut ImagePreviewModal, cx| {
            if let Some(old) = view.transformed_image.take() {
                cx.drop_image(old, None);
            }
        })
        .detach();

        Self {
            items,
            current_idx: clamped_idx,
            callbacks,
            zoom_mode: PreviewZoomMode::Fit,
            pan: [0.0, 0.0],
            dragging: None,
            quarter_turns: 0,
            flip_h: false,
            flip_v: false,
            backdrop: PreviewBackdrop::Dark,
            show_drawer: false,
            confirming_delete: false,
            ocr_busy: false,
            transformed_image: None,
            transformed_dims: None,
            transform_gen: 0,
            focus_handle,
        }
    }

    pub fn current_item(&self) -> Option<&PreviewImageItem> {
        self.items.get(self.current_idx)
    }

    pub fn set_ocr_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.ocr_busy = busy;
        cx.notify();
    }

    pub fn update_ocr_text(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        self.ocr_busy = false;
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.ocr_text = Some(text);
        }
        self.show_drawer = true;
        cx.notify();
    }

    pub fn update_qr_results(&mut self, id: &str, results: Vec<String>, cx: &mut Context<Self>) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.qr_results = results;
        }
        self.show_drawer = true;
        cx.notify();
    }

    pub fn set_item_favorite(&mut self, id: &str, fav: bool, cx: &mut Context<Self>) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.favorite = fav;
        }
        cx.notify();
    }

    /// 删除指定条目后自动切换至相邻项；若已无剩余图片则自动关闭 Lightbox。
    pub fn remove_item_by_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else {
            return;
        };
        self.items.remove(pos);
        if self.items.is_empty() {
            self.close_self(window, cx);
            return;
        }
        self.current_idx = self.current_idx.min(self.items.len() - 1);
        self.reset_view_transform(Some(window), cx);
        if let (Some(cb), Some(item)) = (self.callbacks.on_index_change.clone(), self.current_item()) {
            let next_id = item.id.clone();
            cb(&next_id, window, cx);
        }
        cx.notify();
    }

    fn has_transform(&self) -> bool {
        (self.quarter_turns % 4) != 0 || self.flip_h || self.flip_v
    }

    fn close_self(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_transformed_image(Some(window), cx);
        cx.set_global(ActiveImagePreview(None));
        window.refresh();
    }

    pub(crate) fn clear_transformed_image(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.transform_gen = self.transform_gen.wrapping_add(1);
        self.transformed_dims = None;
        if let Some(old) = self.transformed_image.take() {
            cx.drop_image(old, window);
        }
    }

    fn reset_view_transform(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.zoom_mode = PreviewZoomMode::Fit;
        self.pan = [0.0, 0.0];
        self.dragging = None;
        self.quarter_turns = 0;
        self.flip_h = false;
        self.flip_v = false;
        self.confirming_delete = false;
        self.clear_transformed_image(window, cx);
        cx.notify();
    }

    fn step_item(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len();
        let next = if delta < 0 {
            self.current_idx.saturating_sub(delta.unsigned_abs())
        } else {
            (self.current_idx + delta as usize).min(len - 1)
        };
        if next == self.current_idx {
            return;
        }
        self.current_idx = next;
        self.reset_view_transform(Some(window), cx);
        if let (Some(cb), Some(item)) = (self.callbacks.on_index_change.clone(), self.current_item()) {
            let next_id = item.id.clone();
            cb(&next_id, window, cx);
        }
    }

    fn apply_zoom(&mut self, next_zoom: f32, window: &Window, cx: &mut Context<Self>) {
        let clamped = clamp_preview_zoom(next_zoom);
        if (clamped - 1.0).abs() < 0.01 && self.pan == [0.0, 0.0] {
            self.zoom_mode = PreviewZoomMode::Fit;
        } else {
            self.zoom_mode = PreviewZoomMode::Manual(clamped);
        }
        let vp = window.viewport_size();
        let (iw, ih) = self.effective_image_dims();
        self.pan = clamp_pan_offset(
            self.pan,
            iw as f32 * clamped,
            ih as f32 * clamped,
            f32::from(vp.width),
            f32::from(vp.height),
        );
        cx.notify();
    }

    fn toggle_fit_or_actual(&mut self, cx: &mut Context<Self>) {
        match self.zoom_mode {
            PreviewZoomMode::Fit => {
                self.zoom_mode = PreviewZoomMode::Manual(1.0);
                self.pan = [0.0, 0.0];
            }
            PreviewZoomMode::Manual(_) => {
                self.zoom_mode = PreviewZoomMode::Fit;
                self.pan = [0.0, 0.0];
            }
        }
        cx.notify();
    }

    fn effective_image_dims(&self) -> (u32, u32) {
        if let Some(dims) = self.transformed_dims {
            return dims;
        }
        let Some(item) = self.current_item() else {
            return (640, 400);
        };
        let w = item.width.max(1);
        let h = item.height.max(1);
        if self.quarter_turns % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        }
    }

    fn rotate_by(&mut self, delta_turns: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.quarter_turns = (self.quarter_turns + delta_turns) % 4;
        self.rebuild_transformed_image(window, cx);
    }

    fn toggle_flip_h(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flip_h = !self.flip_h;
        self.rebuild_transformed_image(window, cx);
    }

    fn toggle_flip_v(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flip_v = !self.flip_v;
        self.rebuild_transformed_image(window, cx);
    }

    fn rebuild_transformed_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_transform() {
            self.clear_transformed_image(Some(window), cx);
            cx.notify();
            return;
        }
        let Some(path) = self.current_item().and_then(|i| i.path.clone()) else {
            return;
        };
        self.transform_gen = self.transform_gen.wrapping_add(1);
        let req_gen = self.transform_gen;
        let turns = self.quarter_turns % 4;
        let flip_h = self.flip_h;
        let flip_v = self.flip_v;

        cx.spawn_in(window, async move |this, cx| {
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    let img = image::open(&path).ok()?.to_rgba8();
                    let mut out = match turns {
                        1 => image::imageops::rotate90(&img),
                        2 => image::imageops::rotate180(&img),
                        3 => image::imageops::rotate270(&img),
                        _ => img,
                    };
                    if flip_h {
                        out = image::imageops::flip_horizontal(&out);
                    }
                    if flip_v {
                        out = image::imageops::flip_vertical(&out);
                    }
                    let w = out.width();
                    let h = out.height();
                    let mut bgra = out.into_raw();
                    for px_chunk in bgra.chunks_exact_mut(4) {
                        px_chunk.swap(0, 2);
                    }
                    Some((w, h, bgra))
                })
                .await;

            let Some((w, h, bgra)) = decoded else {
                return;
            };
            let Ok(render_img) = bgra_to_render_image(w, h, bgra) else {
                return;
            };
            let _ = this.update_in(cx, |view, window, cx| {
                if view.transform_gen != req_gen {
                    cx.drop_image(render_img, Some(window));
                    return;
                }
                if let Some(old) = view.transformed_image.replace(render_img) {
                    cx.drop_image(old, Some(window));
                }
                view.transformed_dims = Some((w, h));
                cx.notify();
            });
        })
        .detach();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if ev.keystroke.modifiers.control && key == "c" {
            if let (Some(cb), Some(item)) = (self.callbacks.on_copy.clone(), self.current_item()) {
                cx.stop_propagation();
                let id = item.id.clone();
                cb(&id, window, cx);
            }
            return;
        }
        match key {
            "escape" => {
                cx.stop_propagation();
                self.close_self(window, cx);
            }
            "left" => {
                cx.stop_propagation();
                self.step_item(-1, window, cx);
            }
            "right" => {
                cx.stop_propagation();
                self.step_item(1, window, cx);
            }
            "+" | "=" => {
                cx.stop_propagation();
                self.apply_zoom(zoom_in(self.zoom_mode.factor()), window, cx);
            }
            "-" | "_" => {
                cx.stop_propagation();
                self.apply_zoom(zoom_out(self.zoom_mode.factor()), window, cx);
            }
            "0" => {
                cx.stop_propagation();
                self.zoom_mode = PreviewZoomMode::Fit;
                self.pan = [0.0, 0.0];
                cx.notify();
            }
            "1" => {
                cx.stop_propagation();
                self.zoom_mode = PreviewZoomMode::Manual(1.0);
                self.pan = [0.0, 0.0];
                cx.notify();
            }
            "r" => {
                cx.stop_propagation();
                self.rotate_by(1, window, cx);
            }
            "h" => {
                cx.stop_propagation();
                self.toggle_flip_h(window, cx);
            }
            "v" => {
                cx.stop_propagation();
                self.toggle_flip_v(window, cx);
            }
            "i" => {
                cx.stop_propagation();
                self.show_drawer = !self.show_drawer;
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Focusable for ImagePreviewModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ImagePreviewModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(item) = self.current_item().cloned() else {
            return div().into_any_element();
        };

        let mono_font = cx.theme().mono_font_family.clone();
        let vp = window.viewport_size();
        let max_img_w = (f32::from(vp.width) - 140.0).max(240.0);
        let max_img_h = (f32::from(vp.height) - 168.0).max(200.0);

        let total = self.items.len();
        let has_prev = self.current_idx > 0;
        let has_next = self.current_idx + 1 < total;
        let (eff_w, eff_h) = self.effective_image_dims();
        let zoom = self.zoom_mode.factor();
        let is_fit = matches!(self.zoom_mode, PreviewZoomMode::Fit);
        let zoom_label: SharedString = if is_fit {
            "适配".into()
        } else {
            format!("{}%", (zoom * 100.0).round() as u32).into()
        };

        // Antd Image Preview 背景蒙层 + 跟随当前应用主题的悬浮控制胶囊
        let overlay_bg = match self.backdrop {
            PreviewBackdrop::Dark => rgba(0x0000_00CC),
            PreviewBackdrop::Checkerboard => cx.theme().background.opacity(0.92).into(),
            PreviewBackdrop::Light => rgba(0xF3F4_F6EE),
        };
        let is_checker = self.backdrop == PreviewBackdrop::Checkerboard;
        let (pill_bg, pill_border, pill_fg, pill_muted, is_dark_theme) = {
            let t = cx.theme();
            (
                t.popover.opacity(0.95),
                t.border,
                t.foreground,
                t.muted_foreground,
                t.mode.is_dark(),
            )
        };

        let pan_x = self.pan[0];
        let pan_y = self.pan[1];
        let transformed_img = self.transformed_image.clone();

        // 计算 Fit 模式下的目标展示尺寸，避免小图被无意义放大糊掉、大图自适应充满视口
        let fit_scale = (max_img_w / eff_w as f32)
            .min(max_img_h / eff_h as f32)
            .min(1.0);
        let display_w = if is_fit {
            (eff_w as f32 * fit_scale).max(48.0)
        } else {
            (eff_w as f32 * zoom).clamp(48.0, 4800.0)
        };
        let display_h = if is_fit {
            (eff_h as f32 * fit_scale).max(48.0)
        } else {
            (eff_h as f32 * zoom).clamp(48.0, 3600.0)
        };

        let media_node = if let Some(render_img) = transformed_img {
            img(render_img)
                .w(px(display_w))
                .h(px(display_h))
                .rounded(crate::themes::tokens::small_radius(cx))
                .shadow_2xl()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else if let Some(path) = item.path.clone() {
            img(path)
                .w(px(display_w))
                .h(px(display_h))
                .rounded(crate::themes::tokens::small_radius(cx))
                .shadow_2xl()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else {
            div()
                .px_4()
                .py_2()
                .rounded(cx.theme().radius)
                .bg(pill_bg)
                .text_sm()
                .text_color(pill_fg)
                .child("图片文件不可用")
                .into_any_element()
        };

        let item_id = item.id.clone();
        let fav = item.favorite;
        let ocr_text = item.ocr_text.filter(|t| !t.trim().is_empty());
        let has_drawer_content = !item.metadata.is_empty() || ocr_text.is_some() || !item.qr_results.is_empty();

        // 顶部悬浮栏（左上：尺寸与大小微标；中间：进度计数 3 / 12；右上：圆形关闭按钮 ×）
        let mut info_parts = vec![format!("{eff_w} × {eff_h}")];
        if item.byte_size > 0 {
            info_parts.push(format_bytes(item.byte_size));
        }
        if let Some(sub) = item.subtitle.as_ref().filter(|s| !s.trim().is_empty()) {
            info_parts.push(sub.clone());
        }
        let top_overlay = h_flex()
            .absolute()
            .top_4()
            .left_5()
            .right_5()
            .items_center()
            .justify_between()
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(pill_bg)
                    .border_1()
                    .border_color(pill_border)
                    .font_family(mono_font.clone())
                    .text_xs()
                    .text_color(pill_fg)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(info_parts.join("  ·  ")),
            )
            .when(total > 1, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(pill_fg)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(format!("{} / {}", self.current_idx + 1, total)),
                )
            })
            .child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("uimg-close").cursor_pointer()
                            .with_size(Size::Small)
                            .rounded_full()
                            .w(px(36.0))
                            .h(px(36.0))
                            .p_0()
                            .bg(pill_bg)
                            .border_1()
                            .border_color(pill_border)
                            .shadow_md()
                            .ghost()
                            .icon(icon(ActionIcon::Close))
                            .tooltip("关闭 (Esc)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_self(window, cx);
                            })),
                    ),
            );

        // 底部一体化 Antd 毛玻璃操作胶囊（视图变换 + 业务操作统一收纳，零白框割裂）
        let bottom_capsule = div()
            .absolute()
            .bottom_5()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                h_flex()
                    .px_3()
                    .py_1p5()
                    .gap_1()
                    .items_center()
                    .rounded_full()
                    .bg(pill_bg)
                    .border_1()
                    .border_color(pill_border)
                    .shadow_2xl()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 1. Antd 经典视图操作组
                    .child(
                        Button::new("uimg-flip-h").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::FlipH))
                            .tooltip("水平翻转 (H)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_flip_h(window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-flip-v").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::FlipV))
                            .tooltip("垂直翻转 (V)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_flip_v(window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-rot-ccw").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::RotateCcw))
                            .tooltip("逆时针旋转 90°")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.rotate_by(3, window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-rot-cw").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::RotateCw))
                            .tooltip("顺时针旋转 90° (R)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.rotate_by(1, window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-zoom-out").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::ZoomOut))
                            .tooltip("缩小 (-)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_zoom(zoom_out(this.zoom_mode.factor()), window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-zoom-reset").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .h(px(28.0))
                            .px_2()
                            .rounded_full()
                            .ghost()
                            .label(zoom_label)
                            .tooltip("切换 适配 / 100%（按 0 重置）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_fit_or_actual(cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-zoom-in").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::ZoomIn))
                            .tooltip("放大 (+)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_zoom(zoom_in(this.zoom_mode.factor()), window, cx);
                            })),
                    )
                    .child(
                        Button::new("uimg-backdrop").cursor_pointer()
                            .with_size(Size::XSmall)
                            .compact()
                            .w(px(30.0))
                            .h(px(28.0))
                            .p_0()
                            .rounded_full()
                            .ghost()
                            .icon(icon(ActionIcon::Backdrop))
                            .tooltip(format!("切换背景（当前：{}）", self.backdrop.label()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.backdrop = this.backdrop.next();
                                cx.notify();
                            })),
                    )
                    .child(Separator::vertical().h(px(16.0)))
                    // 2. 紧凑业务动作图标组
                    .when_some(self.callbacks.on_copy.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-copy").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .h(px(28.0))
                                .px_2p5()
                                .rounded_full()
                                .primary()
                                .label("复制")
                                .tooltip("复制图片 (Ctrl+C)")
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_save.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-save").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Save))
                                .tooltip("另存图片")
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_pin.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-pin").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Pin))
                                .tooltip("置顶贴图")
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_ocr.clone(), |bar, cb| {
                        let id = item_id.clone();
                        let busy = self.ocr_busy;
                        bar.child(
                            Button::new("uimg-act-ocr").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Ocr))
                                .disabled(busy)
                                .tooltip(if busy { "OCR 识别中…" } else { "文字识别 (OCR)" })
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_qr.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-qr").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Qr))
                                .tooltip("识别二维码")
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_studio.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-studio").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Studio))
                                .tooltip("在画板中编辑")
                                .on_click(move |_, window, cx| cb(&id, window, cx)),
                        )
                    })
                    .when_some(self.callbacks.on_toggle_favorite.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            Button::new("uimg-act-fav").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(if fav {
                                    ActionIcon::StarFill
                                } else {
                                    ActionIcon::Star
                                }))
                                .tooltip(if fav { "取消收藏" } else { "收藏" })
                                .on_click(move |_, window, cx| cb(&id, fav, window, cx)),
                        )
                    })
                    .when(has_drawer_content, |bar| {
                        bar.child(
                            Button::new("uimg-act-info").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(30.0))
                                .h(px(28.0))
                                .p_0()
                                .rounded_full()
                                .when(self.show_drawer, |b| b.primary())
                                .when(!self.show_drawer, |b| b.ghost())
                                .icon(icon(ActionIcon::Info))
                                .tooltip("图片信息与识别结果 (I)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_drawer = !this.show_drawer;
                                    cx.notify();
                                })),
                        )
                    })
                    .when_some(self.callbacks.on_delete.clone(), |bar, cb| {
                        let id = item_id.clone();
                        bar.child(
                            InlinePopconfirm::new("uimg-act-del", self.confirming_delete)
                                .prompt("确认删除？")
                                .trigger_tooltip("删除")
                                .on_request(cx.listener(|this, _, _, cx| {
                                    this.confirming_delete = true;
                                    cx.notify();
                                }))
                                .on_cancel(cx.listener(|this, _, _, cx| {
                                    this.confirming_delete = false;
                                    cx.notify();
                                }))
                                .on_confirm(cx.listener(move |this, _, window, cx| {
                                    this.confirming_delete = false;
                                    cb(&id, window, cx);
                                })),
                        )
                    }),
            );

        // 右侧按需浮出的深色磨砂信息抽屉（元信息 / OCR / 二维码）
        let right_drawer = (self.show_drawer && has_drawer_content).then(|| {
            v_flex()
                .absolute()
                .top(px(64.0))
                .right_5()
                .w(px(290.0))
                .max_h(px((f32::from(vp.height) - 148.0).max(180.0)))
                .rounded(cx.theme().radius_lg)
                .bg(pill_bg)
                .border_1()
                .border_color(pill_border)
                .shadow_2xl()
                .p_3()
                .gap_2p5()
                .text_color(pill_fg)
                .overflow_y_scrollbar()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(pill_muted).child("图片详情"))
                        .child(
                            Button::new("uimg-drawer-close").cursor_pointer()
                                .with_size(Size::XSmall)
                                .compact()
                                .w(px(22.0))
                                .h(px(22.0))
                                .p_0()
                                .rounded_full()
                                .ghost()
                                .icon(icon(ActionIcon::Close))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_drawer = false;
                                    cx.notify();
                                })),
                        ),
                )
                .when(!item.metadata.is_empty(), |el| {
                    el.child(Descriptions::new().items(item.metadata.clone()))
                })
                .when_some(ocr_text, |el, text| {
                    let copy_text = text.clone();
                    el.child(Separator::horizontal())
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().text_color(pill_muted).child("OCR 文本"))
                                .child(
                                    Clipboard::new("uimg-ocr-clip")
                                        .with_size(Size::XSmall)
                                        .label("复制")
                                        .value(copy_text),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pill_fg)
                                .max_h(px(180.0))
                                .overflow_y_scrollbar()
                                .child(text),
                        )
                })
                .when(!item.qr_results.is_empty(), |el| {
                    el.child(Separator::horizontal())
                        .child(div().text_xs().text_color(pill_muted).child("二维码结果"))
                        .child(v_flex().gap_1p5().children(item.qr_results.iter().enumerate().map(
                            |(i, qr)| {
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(pill_fg)
                                            .truncate()
                                            .child(qr.clone()),
                                    )
                                    .child(
                                        Clipboard::new(("uimg-qr-clip", i))
                                            .with_size(Size::XSmall)
                                            .label("复制")
                                            .value(qr.clone()),
                                    )
                            },
                        )))
                })
        });

        // 全窗沉浸式 Lightbox 根层（点击空白蒙层关闭）
        div()
            .id("uimg-lightbox-backdrop")
            .absolute()
            .inset_0()
            .size_full()
            .occlude()
            .bg(overlay_bg)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                let dy: f32 = match ev.delta {
                    ScrollDelta::Lines(pt) => pt.y,
                    ScrollDelta::Pixels(pt) => f32::from(pt.y) / 40.0,
                };
                if dy.abs() > f32::EPSILON {
                    cx.stop_propagation();
                    let next = wheel_zoom(this.zoom_mode.factor(), dy);
                    this.apply_zoom(next, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_self(window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let Some((start, base_pan)) = this.dragging else {
                    return;
                };
                if !ev.dragging() {
                    this.dragging = None;
                    return;
                }
                let dx = f32::from(ev.position.x) - start[0];
                let dy = f32::from(ev.position.y) - start[1];
                let vp = window.viewport_size();
                let (iw, ih) = this.effective_image_dims();
                let z = this.zoom_mode.factor();
                this.pan = clamp_pan_offset(
                    [base_pan[0] + dx, base_pan[1] + dy],
                    iw as f32 * z,
                    ih as f32 * z,
                    f32::from(vp.width),
                    f32::from(vp.height),
                );
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.dragging = None;
                }),
            )
            // 可选透明棋盘格底纹（单底色 quad + 24px 仅绘制偶格，GPU quad 数量减少 ~4.5x）
            .when(is_checker, |el| {
                el.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let cell = 24.0_f32;
                            let ox = f32::from(bounds.origin.x);
                            let oy = f32::from(bounds.origin.y);
                            let bw = f32::from(bounds.size.width);
                            let bh = f32::from(bounds.size.height);
                            let cols = (bw / cell).ceil() as usize;
                            let rows = (bh / cell).ceil() as usize;
                            let (c1, c2) = if is_dark_theme {
                                (rgb(0x282C_34), rgb(0x1E22_2A))
                            } else {
                                (rgb(0xE5E7_EB), rgb(0xF3F4_F6))
                            };
                            if bw > 0.0 && bh > 0.0 {
                                window.paint_quad(fill(
                                    Bounds::new(point(px(ox), px(oy)), size(px(bw), px(bh))),
                                    c2,
                                ));
                            }
                            for r in 0..rows {
                                let y = oy + r as f32 * cell;
                                let h = cell.min(oy + bh - y);
                                if h <= 0.0 {
                                    continue;
                                }
                                let c_start = r & 1;
                                let mut c = c_start;
                                while c < cols {
                                    let x = ox + c as f32 * cell;
                                    let w = cell.min(ox + bw - x);
                                    if w > 0.0 {
                                        window.paint_quad(fill(
                                            Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                                            c1,
                                        ));
                                    }
                                    c += 2;
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            // 居中图片本体（阻止冒泡以免误关；支持双击 1:1 与左键拖动平移）
            .child(
                div()
                    .id("uimg-lightbox-media")
                    .ml(px(pan_x * 2.0))
                    .mt(px(pan_y * 2.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus_handle, cx);
                            if ev.click_count >= 2 {
                                this.toggle_fit_or_actual(cx);
                                return;
                            }
                            if !matches!(this.zoom_mode, PreviewZoomMode::Fit) {
                                let start = [f32::from(ev.position.x), f32::from(ev.position.y)];
                                this.dragging = Some((start, this.pan));
                            }
                        }),
                    )
                    .child(media_node),
            )
            // 左侧切图按钮
            .when(has_prev, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_5()
                        .top_1_2()
                        .mt(px(-22.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("uimg-prev").cursor_pointer()
                                .with_size(Size::Medium)
                                .rounded_full()
                                .w(px(44.0))
                                .h(px(44.0))
                                .p_0()
                                .bg(pill_bg)
                                .border_1()
                                .border_color(pill_border)
                                .shadow_lg()
                                .ghost()
                                .tooltip("上一张 (←)")
                                .icon(icon(ActionIcon::Back))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_item(-1, window, cx);
                                })),
                        ),
                )
            })
            // 右侧切图按钮
            .when(has_next, |el| {
                el.child(
                    div()
                        .absolute()
                        .right_5()
                        .top_1_2()
                        .mt(px(-22.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("uimg-next").cursor_pointer()
                                .with_size(Size::Medium)
                                .rounded_full()
                                .w(px(44.0))
                                .h(px(44.0))
                                .p_0()
                                .bg(pill_bg)
                                .border_1()
                                .border_color(pill_border)
                                .shadow_lg()
                                .ghost()
                                .tooltip("下一张 (→)")
                                .icon(icon(ActionIcon::ArrowRight))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_item(1, window, cx);
                                })),
                        ),
                )
            })
            .child(top_overlay)
            .children(right_drawer)
            .child(bottom_capsule)
            .into_any_element()
    }
}

/// 统一打开全窗沉浸式 Antd 图片预览 Lightbox（挂载于 `MainShell` 顶层，零白框嵌套）。
pub fn open_image_preview_dialog(
    _title: impl Into<SharedString>,
    items: Vec<PreviewImageItem>,
    initial_index: usize,
    callbacks: PreviewActionCallbacks,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ImagePreviewModal> {
    if let Some(prev) = active_image_preview(cx) {
        prev.update(cx, |m, cx| m.clear_transformed_image(Some(window), cx));
    }
    let modal = cx.new(|cx| ImagePreviewModal::new(items, initial_index, callbacks, window, cx));
    cx.set_global(ActiveImagePreview(Some(modal.clone())));
    window.refresh();
    modal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_and_wheel_clamping_stays_within_bounds() {
        assert_eq!(clamp_preview_zoom(0.05), PREVIEW_ZOOM_MIN);
        assert_eq!(clamp_preview_zoom(9.0), PREVIEW_ZOOM_MAX);
        assert_eq!(clamp_preview_zoom(f32::NAN), 1.0);
        assert!(wheel_zoom(1.0, 1.0) > 1.0);
        assert!(wheel_zoom(1.0, -1.0) < 1.0);
        assert_eq!(wheel_zoom(PREVIEW_ZOOM_MAX, 1.0), PREVIEW_ZOOM_MAX);
        assert_eq!(wheel_zoom(PREVIEW_ZOOM_MIN, -1.0), PREVIEW_ZOOM_MIN);
    }

    #[test]
    fn pan_offset_clamps_smoothly_and_backdrop_cycles() {
        let clamped = clamp_pan_offset([9999.0, -9999.0], 1000.0, 800.0, 850.0, 480.0);
        assert!(clamped[0] > 0.0 && clamped[0] < 350.0);
        assert!(clamped[1] < 0.0 && clamped[1] > -400.0);

        assert_eq!(PreviewBackdrop::Dark.next(), PreviewBackdrop::Checkerboard);
        assert_eq!(PreviewBackdrop::Checkerboard.next(), PreviewBackdrop::Light);
        assert_eq!(PreviewBackdrop::Light.next(), PreviewBackdrop::Dark);
    }
}
