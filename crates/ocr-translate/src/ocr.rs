//! DockMapper 内置的 ONNX 离线 OCR 服务。

use paddleocr_rs_onnx::{OcrEngine, OrderBy};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

const MAX_IMAGE_EDGE: u32 = 2_048;
const MIN_RESIZED_EDGE: u32 = 96;
const SMALL_OCR_LONG_EDGE: u32 = 900;
const SMALL_OCR_SHORT_EDGE: u32 = 520;
const SMALL_OCR_TARGET_SHORT: f64 = 180.0;
const MEDIUM_OCR_UPSCALE: f64 = 1.35;
const MEDIUM_OCR_MAX_LONG_EDGE: f64 = 1_280.0;
const SMALL_OCR_MAX_UPSAMPLED_EDGE: f64 = 1_600.0;
const OCR_BORDER_PAD: u32 = 12;
const DARK_THEME_MEDIAN_LUMA_MAX: u8 = 108;
const DARK_THEME_CONTRAST_SPAN_MIN: u8 = 24;
const MIN_OCR_CONFIDENCE: f32 = 0.45;
const MIN_SINGLE_SYMBOL_CONFIDENCE: f32 = 0.72;
const ENGINE_ID: &str = "onnx";
const OCR_QUEUE_CAPACITY: usize = 4;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTextResult {
    pub text: String,
    pub engine: String,
    pub blocks: Vec<OcrTextBlock>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTextBlock {
    pub text: String,
    pub confidence: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[cfg(test)]
fn scaled_text_block(
    text: String,
    confidence: f32,
    bounds: (f32, f32, f32, f32),
    scale: (f32, f32),
) -> OcrTextBlock {
    OcrTextBlock {
        text,
        confidence,
        x: bounds.0 * scale.0,
        y: bounds.1 * scale.1,
        width: bounds.2 * scale.0,
        height: bounds.3 * scale.1,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct QrDecodeResult {
    pub contents: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub codes: Vec<QrCodeResult>,
    pub failed_candidates: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrCodeResult {
    pub content: String,
    pub center_x: f64,
    pub center_y: f64,
    /// 输入图片中的物理像素包围盒 [x, y, width, height]。
    pub bounds: [f64; 4],
}

fn qr_center(corners: &[rqrr::Point; 4]) -> (f64, f64) {
    (
        corners.iter().map(|point| f64::from(point.x)).sum::<f64>() / 4.0,
        corners.iter().map(|point| f64::from(point.y)).sum::<f64>() / 4.0,
    )
}

#[derive(Debug, Clone)]
struct OnnxModelPaths {
    detection: PathBuf,
    recognition: PathBuf,
    charset: PathBuf,
}

pub fn resolve_resource_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("定位程序目录失败：{e}"))?;
    let mut candidates = vec![exe.parent().ok_or("程序目录不可用")?.join("resources/ocr")];
    if cfg!(debug_assertions) {
        candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/ocr"));
    }
    candidates
        .into_iter()
        .find(|p| onnx_model_paths(p).is_ok())
        .ok_or_else(|| "内置 PP-OCRv6_small 模型或字典缺失".into())
}

fn onnx_model_paths(root: &Path) -> Result<OnnxModelPaths, String> {
    let paths = OnnxModelPaths {
        detection: root.join("PP-OCRv6_small_det.onnx"),
        recognition: root.join("PP-OCRv6_small_rec.onnx"),
        charset: root.join("ppocr_keys_v6_small.txt"),
    };
    if paths.detection.is_file() && paths.recognition.is_file() && paths.charset.is_file() {
        Ok(paths)
    } else {
        Err("ONNX OCR 模型缺失，请重新安装 DockMapper。".into())
    }
}

fn validate_png(png: Vec<u8>) -> Result<Vec<u8>, String> {
    if png.is_empty() {
        return Err("OCR 图片为空".into());
    }
    Ok(png)
}

fn resize_for_onnx(image: image::DynamicImage) -> image::DynamicImage {
    let longest = image.width().max(image.height());
    if longest <= MAX_IMAGE_EDGE {
        return image;
    }
    let scale = MAX_IMAGE_EDGE as f64 / longest as f64;
    if (image.width().min(image.height()) as f64 * scale).round() < MIN_RESIZED_EDGE as f64 {
        return image;
    }
    image.resize(
        (image.width() as f64 * scale).round().max(1.0) as u32,
        (image.height() as f64 * scale).round().max(1.0) as u32,
        image::imageops::FilterType::Lanczos3,
    )
}

#[cfg(test)]
fn normalize_lines(lines: impl IntoIterator<Item = String>) -> String {
    lines
        .into_iter()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn normalized_block_text(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::ocr_spacing::restore_english_spaces(&compact)
}

#[derive(Clone)]
struct TextBlock {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn normalize_positioned_blocks(blocks: Vec<TextBlock>) -> String {
    let mut blocks = blocks;
    blocks.sort_by(|left, right| {
        let left_center = left.y + left.height / 2.0;
        let right_center = right.y + right.height / 2.0;
        left_center
            .total_cmp(&right_center)
            .then_with(|| left.x.total_cmp(&right.x))
    });
    let mut lines: Vec<Vec<TextBlock>> = Vec::new();
    for block in blocks
        .into_iter()
        .filter(|block| !block.text.trim().is_empty())
    {
        let center_y = block.y + block.height / 2.0;
        if let Some(line) = lines.last_mut() {
            let reference = &line[0];
            let reference_center = reference.y + reference.height / 2.0;
            let tolerance = reference.height.max(block.height) * 0.55;
            if (center_y - reference_center).abs() <= tolerance {
                line.push(block);
                continue;
            }
        }
        lines.push(vec![block]);
    }

    lines
        .into_iter()
        .map(|mut line| {
            line.sort_by(|left, right| left.x.total_cmp(&right.x));
            let mut text = String::new();
            for (index, block) in line.iter().enumerate() {
                let value = normalized_block_text(&block.text);
                if value.is_empty() {
                    continue;
                }
                if index > 0 {
                    let previous = &line[index - 1];
                    let character_width =
                        previous.width / previous.text.chars().count().max(1) as f32;
                    let gap = block.x - (previous.x + previous.width);
                    if gap > character_width * 0.35 {
                        text.push(' ');
                    }
                }
                text.push_str(&value);
            }
            text.trim().to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn load_engine(root: &Path) -> Result<OcrEngine, String> {
    let paths = onnx_model_paths(root)?;
    let detection = std::fs::read(paths.detection)
        .map_err(|error| format!("读取 ONNX OCR 检测模型失败：{error}"))?;
    let recognition = std::fs::read(paths.recognition)
        .map_err(|error| format!("读取 ONNX OCR 识别模型失败：{error}"))?;
    let charset =
        std::fs::read(paths.charset).map_err(|error| format!("读取 ONNX OCR 字典失败：{error}"))?;
    OcrEngine::new(&detection, &recognition, &charset)
        .map_err(|error| format!("初始化 ONNX OCR 失败：{error}"))
}

fn pad_edges_for_onnx(image: &image::DynamicImage, pad: u32) -> image::DynamicImage {
    if pad == 0 || image.width() == 0 || image.height() == 0 {
        return image.clone();
    }
    let src: std::borrow::Cow<'_, image::RgbImage> = match image.as_rgb8() {
        Some(rgb) => std::borrow::Cow::Borrowed(rgb),
        None => std::borrow::Cow::Owned(image.to_rgb8()),
    };
    let (w, h) = src.dimensions();
    let p = pad as usize;
    let sw = w as usize;
    let sh = h as usize;
    let dw = sw + p * 2;
    let dh = sh + p * 2;
    let src_raw = src.as_raw();
    let src_stride = sw * 3;
    let dst_stride = dw * 3;
    let mut dst_raw = vec![0u8; dh * dst_stride];

    for y in 0..sh {
        let src_row = &src_raw[y * src_stride..(y + 1) * src_stride];
        let dst_row = &mut dst_raw[(y + p) * dst_stride..(y + p + 1) * dst_stride];
        // 中间原图整行拷贝（零逐像素边界检查）
        dst_row[p * 3..(p + sw) * 3].copy_from_slice(src_row);
        // 左右边缘像素复制填充
        let left = [src_row[0], src_row[1], src_row[2]];
        let right = [
            src_row[src_stride - 3],
            src_row[src_stride - 2],
            src_row[src_stride - 1],
        ];
        for slot in dst_row[..p * 3].chunks_exact_mut(3) {
            slot.copy_from_slice(&left);
        }
        for slot in dst_row[(p + sw) * 3..].chunks_exact_mut(3) {
            slot.copy_from_slice(&right);
        }
    }
    // 顶部与底部边缘行整行复制填充
    let (top_part, rest) = dst_raw.split_at_mut(p * dst_stride);
    let first_row = &rest[..dst_stride];
    for row in top_part.chunks_exact_mut(dst_stride) {
        row.copy_from_slice(first_row);
    }
    let (mid_part, bot_part) = rest.split_at_mut(sh * dst_stride);
    let last_row = &mid_part[(sh - 1) * dst_stride..sh * dst_stride];
    for row in bot_part.chunks_exact_mut(dst_stride) {
        row.copy_from_slice(last_row);
    }

    let dst = image::RgbImage::from_raw(dw as u32, dh as u32, dst_raw)
        .expect("padded RGB buffer matches dimensions");
    image::DynamicImage::ImageRgb8(dst)
}

fn normalize_dark_theme_for_ocr(image: image::DynamicImage) -> image::DynamicImage {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return image;
    }
    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    let mut lumas = Vec::with_capacity(4096);
    for y in (0..h).step_by(step_y as usize) {
        for x in (0..w).step_by(step_x as usize) {
            let p = rgb.get_pixel(x, y);
            let luma =
                ((u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8) as u8;
            lumas.push(luma);
        }
    }
    if lumas.is_empty() {
        return image;
    }
    lumas.sort_unstable();
    let median = lumas[lumas.len() / 2];
    let p10 = lumas[lumas.len() / 10];
    let p90 = lumas[(lumas.len() * 9) / 10];
    if median >= DARK_THEME_MEDIAN_LUMA_MAX
        || p90.saturating_sub(p10) < DARK_THEME_CONTRAST_SPAN_MIN
    {
        return image;
    }
    let mut inverted = rgb;
    for pixel in inverted.pixels_mut() {
        pixel[0] = 255 - pixel[0];
        pixel[1] = 255 - pixel[1];
        pixel[2] = 255 - pixel[2];
    }
    image::DynamicImage::ImageRgb8(inverted)
}

fn prepare_for_onnx(image: image::DynamicImage) -> (image::DynamicImage, (f32, f32), (f32, f32)) {
    let original_w = image.width().max(1);
    let original_h = image.height().max(1);
    let mut working = normalize_dark_theme_for_ocr(resize_for_onnx(image));
    let w = working.width().max(1);
    let h = working.height().max(1);
    let shortest = w.min(h);
    let longest = w.max(h);
    if longest < 480 || (shortest < 140 && longest <= 1_024) {
        let desired = (SMALL_OCR_TARGET_SHORT / shortest as f64).clamp(1.25, 2.0);
        let max_scale = (SMALL_OCR_MAX_UPSAMPLED_EDGE / longest as f64).max(1.0);
        let scale = desired.min(max_scale);
        if scale > 1.05 {
            working = working.resize(
                (w as f64 * scale).round().max(1.0) as u32,
                (h as f64 * scale).round().max(1.0) as u32,
                image::imageops::FilterType::Triangle,
            );
        }
    } else if longest <= SMALL_OCR_LONG_EDGE && shortest <= SMALL_OCR_SHORT_EDGE {
        let max_scale = (MEDIUM_OCR_MAX_LONG_EDGE / longest as f64).max(1.0);
        let scale = MEDIUM_OCR_UPSCALE.min(max_scale);
        if scale > 1.05 {
            working = working.resize(
                (w as f64 * scale).round().max(1.0) as u32,
                (h as f64 * scale).round().max(1.0) as u32,
                image::imageops::FilterType::Triangle,
            );
        }
    }
    let scale_x = original_w as f32 / working.width().max(1) as f32;
    let scale_y = original_h as f32 / working.height().max(1) as f32;
    let pad = OCR_BORDER_PAD;
    let padded = pad_edges_for_onnx(&working, pad);
    (padded, (scale_x, scale_y), (pad as f32, pad as f32))
}

fn unmap_text_block(
    text: String,
    confidence: f32,
    bounds: (f32, f32, f32, f32),
    pad: (f32, f32),
    scale: (f32, f32),
    original_size: (f32, f32),
) -> Option<OcrTextBlock> {
    let left = ((bounds.0 - pad.0) * scale.0).clamp(0.0, original_size.0);
    let top = ((bounds.1 - pad.1) * scale.1).clamp(0.0, original_size.1);
    let right = ((bounds.0 + bounds.2 - pad.0) * scale.0).clamp(left, original_size.0);
    let bottom = ((bounds.1 + bounds.3 - pad.1) * scale.1).clamp(top, original_size.1);
    let width = right - left;
    let height = bottom - top;
    (width > 0.5 && height > 0.5).then_some(OcrTextBlock {
        text,
        confidence,
        x: left,
        y: top,
        width,
        height,
    })
}

fn keep_ocr_block(text: &str, confidence: f32) -> bool {
    if text.is_empty() || confidence < MIN_OCR_CONFIDENCE {
        return false;
    }
    let mut chars = text.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        if !only.is_alphanumeric() && confidence < MIN_SINGLE_SYMBOL_CONFIDENCE {
            return false;
        }
    }
    true
}

fn order_ocr_blocks(mut blocks: Vec<OcrTextBlock>) -> Vec<OcrTextBlock> {
    blocks.sort_by(|left, right| {
        let left_center = left.y + left.height / 2.0;
        let right_center = right.y + right.height / 2.0;
        left_center
            .total_cmp(&right_center)
            .then_with(|| left.x.total_cmp(&right.x))
    });
    let mut lines: Vec<Vec<OcrTextBlock>> = Vec::new();
    for block in blocks {
        let center_y = block.y + block.height / 2.0;
        if let Some(line) = lines.last_mut() {
            let reference = &line[0];
            let reference_center = reference.y + reference.height / 2.0;
            let tolerance = reference.height.max(block.height) * 0.55;
            if (center_y - reference_center).abs() <= tolerance {
                line.push(block);
                continue;
            }
        }
        lines.push(vec![block]);
    }
    let mut ordered = Vec::new();
    for mut line in lines {
        line.sort_by(|left, right| left.x.total_cmp(&right.x));
        ordered.extend(line);
    }
    ordered
}

fn recognize_with_engine(engine: &mut OcrEngine, input: OcrInput) -> Result<OcrTextResult, String> {
    let started = Instant::now();
    let (image, decode_ms) = match input {
        OcrInput::Png(png) => {
            let png = validate_png(png)?;
            let decode_started = Instant::now();
            let image = image::load_from_memory(&png)
                .map_err(|error| format!("读取 ONNX OCR 图片失败：{error}"))?;
            (image, decode_started.elapsed().as_millis())
        }
        OcrInput::Image(image) => (image, 0),
    };
    let original_width = image.width();
    let original_height = image.height();
    let resize_started = Instant::now();
    let (image, scale, pad) = prepare_for_onnx(image);
    let resize_ms = resize_started.elapsed().as_millis();
    let inference_started = Instant::now();
    let results = engine
        .recognize_all(&image, OrderBy::Horizontal)
        .map_err(|error| format!("ONNX OCR 识别失败：{error}"))?;
    let inference_ms = inference_started.elapsed().as_millis();
    let postprocess_started = Instant::now();
    let blocks = order_ocr_blocks(
        results
            .into_iter()
            .filter_map(|block| {
                let text = normalized_block_text(&block.text);
                if !keep_ocr_block(&text, block.confidence) {
                    return None;
                }
                unmap_text_block(
                    text,
                    block.confidence,
                    (block.x, block.y, block.width, block.height),
                    pad,
                    scale,
                    (original_width as f32, original_height as f32),
                )
            })
            .collect::<Vec<_>>(),
    );
    let text = normalize_positioned_blocks(
        blocks
            .iter()
            .map(|block| TextBlock {
                text: block.text.clone(),
                x: block.x,
                y: block.y,
                width: block.width,
                height: block.height,
            })
            .collect(),
    );
    let postprocess_ms = postprocess_started.elapsed().as_millis();
    tracing::info!(
        target: "dock_mapper::ocr",
        decode_ms,
        resize_ms,
        inference_ms,
        postprocess_ms,
        total_ms = started.elapsed().as_millis(),
        width = image.width(),
        height = image.height(),
        "OCR recognition completed"
    );
    Ok(OcrTextResult {
        text,
        engine: ENGINE_ID.into(),
        blocks,
    })
}

enum OcrInput {
    Png(Vec<u8>),
    Image(image::DynamicImage),
}

enum OcrJob {
    Recognize {
        generation: u64,
        input: OcrInput,
        reply: oneshot::Sender<Result<OcrTextResult, String>>,
    },
    Prepare,
}

pub struct OcrService {
    sender: SyncSender<OcrJob>,
    generation: Arc<AtomicU64>,
    queued: Arc<AtomicUsize>,
}

impl OcrService {
    pub fn new() -> Result<Self, String> {
        let root = resolve_resource_dir()?;
        let (sender, receiver) = mpsc::sync_channel::<OcrJob>(OCR_QUEUE_CAPACITY);
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = generation.clone();
        let queued = Arc::new(AtomicUsize::new(0));
        let worker_queued = queued.clone();
        thread::Builder::new()
            .name("dockmapper-ocr".into())
            .spawn(move || {
                let mut engine = crate::ocr_engine_state::EngineState::<OcrEngine>::Empty;
                let mut last_used = Instant::now();
                loop {
                    let job = match receiver.recv_timeout(Duration::from_secs(10)) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) => {
                            if matches!(engine, crate::ocr_engine_state::EngineState::Ready(_)) && last_used.elapsed() >= Duration::from_secs(30) {
                                engine = crate::ocr_engine_state::EngineState::Empty;
                                tracing::info!(target: "dock_mapper::ocr", "OCR engine released after 30s inactivity");
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    if matches!(&job, OcrJob::Recognize { .. }) {
                        worker_queued.fetch_sub(1, Ordering::AcqRel);
                    }
                    if matches!(&job, OcrJob::Prepare) {
                        if let Err(error) = engine.ensure(Instant::now(), true, || load_engine(&root)) { tracing::warn!(%error, "OCR 预热失败，可稍后重试"); }
                        last_used = Instant::now();
                        continue;
                    }
                    let OcrJob::Recognize { generation, input, reply } = job else { unreachable!() };
                    let span = tracing::info_span!(
                        target: "dock_mapper::ocr",
                        "ocr_job",
                        generation
                    );
                    let _entered = span.enter();
                    if worker_generation.load(Ordering::Acquire) != generation {
                        // 请求方取消时允许丢弃回复。
                        // 接收方已取消或退出时，允许丢弃通道通知。
let _ = reply.send(Err("OCR 请求已取消".into()));
                        continue;
                    }
                    let result = engine.recognize(
                        Instant::now(),
                        || worker_generation.load(Ordering::Acquire) == generation,
                        || {
                            let initialized = Instant::now();
                            let loaded = load_engine(&root);
                            tracing::info!(target: "dock_mapper::ocr", elapsed_ms = initialized.elapsed().as_millis(), success = loaded.is_ok(), "OCR engine initialization attempted");
                            loaded
                        },
                        |engine| recognize_with_engine(engine, input),
                    );
                    last_used = Instant::now();
                    match &result {
                        Ok(_) => tracing::info!(target: "dock_mapper::ocr", "OCR recognition completed"),
                        Err(error) => tracing::warn!(target: "dock_mapper::ocr", error = %storage::diagnostics::redact_sensitive_text(error), "OCR recognition failed or cancelled"),
                    }
                    if worker_generation.load(Ordering::Acquire) == generation {
                        // 请求方取消时允许丢弃回复。
                        // 接收方已取消或退出时，允许丢弃通道通知。
let _ = reply.send(result);
                    } else {
                        // 请求方取消时允许丢弃回复。
                        // 接收方已取消或退出时，允许丢弃通道通知。
let _ = reply.send(Err("OCR 请求已取消".into()));
                    }
                }
            })
            .map_err(|error| format!("创建 OCR 工作线程失败：{error}"))?;
        Ok(Self {
            sender,
            generation,
            queued,
        })
    }

    pub async fn recognize(&self, png: Vec<u8>) -> Result<OcrTextResult, String> {
        self.recognize_input(OcrInput::Png(png)).await
    }

    pub async fn recognize_image(
        &self,
        image: image::DynamicImage,
    ) -> Result<OcrTextResult, String> {
        self.recognize_input(OcrInput::Image(image)).await
    }

    async fn recognize_input(&self, input: OcrInput) -> Result<OcrTextResult, String> {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let (reply, response) = oneshot::channel();
        self.queued.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = self.sender.try_send(OcrJob::Recognize {
            generation,
            input,
            reply,
        }) {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            return Err(match error {
                mpsc::TrySendError::Full(_) => "OCR 队列繁忙，请稍后重试".to_string(),
                mpsc::TrySendError::Disconnected(_) => "OCR 工作线程已停止".to_string(),
            });
        }
        tracing::debug!(
            target: "dock_mapper::ocr",
            generation,
            queue_length = self.queued.load(Ordering::Acquire),
            "OCR request queued"
        );
        response
            .await
            .map_err(|_| "OCR 工作线程已停止".to_string())?
    }

    pub fn prepare(&self) {
        // Best effort: an active recognition has priority and a full queue
        // must never make the shortcut fail before the user chooses a region.
        if let Err(error) = self.sender.try_send(OcrJob::Prepare) {
            tracing::debug!(%error, "OCR 预热未入队");
        }
    }

    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

pub fn decode_qr(png: Vec<u8>) -> Result<QrDecodeResult, String> {
    let png = validate_png(png)?;
    let image =
        image::load_from_memory(&png).map_err(|error| format!("读取二维码图片失败：{error}"))?;
    decode_qr_image(image)
}

#[derive(Clone)]
struct QrCandidate {
    bounds: [f64; 4],
    decoded: Result<QrCodeResult, String>,
}

fn qr_decode_hint(error: rqrr::DeQRError) -> String {
    match error {
        rqrr::DeQRError::FormatEcc => "格式信息校验未通过，图案可能过小或被遮挡",
        rqrr::DeQRError::DataEcc => "数据纠错未通过，图案可能损坏或被覆盖",
        rqrr::DeQRError::EncodingError => "二维码文字编码不受支持",
        _ => "图案不完整或内容格式不受支持",
    }
    .into()
}

fn same_qr_bounds(a: [f64; 4], b: [f64; 4]) -> bool {
    let intersection = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0])).max(0.0)
        * ((a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1])).max(0.0);
    let union = a[2] * a[3] + b[2] * b[3] - intersection;
    union > 0.0 && intersection / union > 0.5
}

fn add_qr_candidate<G: rqrr::BitGrid>(
    candidates: &mut Vec<QrCandidate>,
    code: &rqrr::Grid<G>,
    scale: [f64; 2],
) {
    let x0 = code.bounds.iter().map(|p| p.x).min().unwrap_or(0) as f64 * scale[0];
    let y0 = code.bounds.iter().map(|p| p.y).min().unwrap_or(0) as f64 * scale[1];
    let x1 = code.bounds.iter().map(|p| p.x).max().unwrap_or(0) as f64 * scale[0];
    let y1 = code.bounds.iter().map(|p| p.y).max().unwrap_or(0) as f64 * scale[1];
    let bounds = [x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)];
    let decoded = code
        .decode()
        .map_err(qr_decode_hint)
        .and_then(|(_, content)| {
            if content.is_empty() {
                return Err("二维码中没有可复制的文字内容".into());
            }
            let (cx, cy) = qr_center(&code.bounds);
            Ok(QrCodeResult {
                content,
                center_x: cx * scale[0],
                center_y: cy * scale[1],
                bounds,
            })
        });
    // 每个位置独立处理；重试只合并同一个位置，不合并不同位置的相同内容。
    if let Some(existing) = candidates
        .iter_mut()
        .find(|candidate| same_qr_bounds(candidate.bounds, bounds))
    {
        if existing.decoded.is_err() && decoded.is_ok() {
            *existing = QrCandidate { bounds, decoded };
        }
    } else {
        candidates.push(QrCandidate { bounds, decoded });
    }
}

fn scan_qr_pass(image: &image::GrayImage, original: [u32; 2], candidates: &mut Vec<QrCandidate>) {
    let mut decoder = rqrr::PreparedImage::prepare(image.clone());
    let scale = [
        original[0] as f64 / image.width() as f64,
        original[1] as f64 / image.height() as f64,
    ];
    for code in decoder.detect_grids() {
        add_qr_candidate(candidates, &code, scale);
    }
}

fn finish_qr_scan(candidates: Vec<QrCandidate>, size: [u32; 2]) -> Result<QrDecodeResult, String> {
    let failed_candidates = candidates.iter().filter(|c| c.decoded.is_err()).count();
    let first_error = candidates
        .iter()
        .find_map(|c| c.decoded.as_ref().err())
        .cloned();
    let mut codes: Vec<_> = candidates
        .into_iter()
        .filter_map(|c| c.decoded.ok())
        .collect();
    if codes.is_empty() && failed_candidates > 0 {
        return Err(format!(
            "检测到疑似二维码，但未能解码：{}。请单独框选清晰原图重试",
            first_error.unwrap_or_else(|| "二维码边界不完整".into())
        ));
    }
    codes.sort_by(|a, b| {
        a.center_y
            .total_cmp(&b.center_y)
            .then(a.center_x.total_cmp(&b.center_x))
    });
    let mut contents = Vec::new();
    for code in &codes {
        if !contents.contains(&code.content) {
            contents.push(code.content.clone());
        }
    }
    if failed_candidates > 0 {
        tracing::warn!(
            failed_candidates,
            decoded = codes.len(),
            "部分疑似二维码未能解码"
        );
    }
    Ok(QrDecodeResult {
        contents,
        width: size[0],
        height: size[1],
        codes,
        failed_candidates,
    })
}

fn upscale_luma_2x_nearest(src: &image::GrayImage) -> image::GrayImage {
    let (w, h) = src.dimensions();
    let sw = w as usize;
    let sh = h as usize;
    let dw = sw * 2;
    let mut out = vec![0u8; dw * sh * 2];
    let raw = src.as_raw();
    for y in 0..sh {
        let src_row = &raw[y * sw..(y + 1) * sw];
        let dst_row0 = &mut out[(y * 2) * dw..(y * 2 + 1) * dw];
        for (x, &px) in src_row.iter().enumerate() {
            dst_row0[x * 2] = px;
            dst_row0[x * 2 + 1] = px;
        }
        // 复制整行替代重复写第二行
        let (first, second) = out[(y * 2) * dw..(y * 2 + 2) * dw].split_at_mut(dw);
        second.copy_from_slice(first);
    }
    image::GrayImage::from_raw(w * 2, h * 2, out).expect("2x luma buffer matches dimensions")
}

pub fn decode_qr_image(image: image::DynamicImage) -> Result<QrDecodeResult, String> {
    let image = image.to_luma8();
    let size = [image.width(), image.height()];
    if size.contains(&0) {
        return Err("二维码图片尺寸无效".into());
    }
    let mut candidates = Vec::new();
    scan_qr_pass(&image, size, &mut candidates);
    // 快路径：原图已成功解出全部候选二维码时，跳过整图克隆与反色扫描
    let needs_retry = candidates.is_empty() || candidates.iter().any(|c| c.decoded.is_err());
    if needs_retry {
        let mut inverted = image.clone();
        image::imageops::invert(&mut inverted);
        scan_qr_pass(&inverted, size, &mut candidates);
    }
    // 为小图与低像素候选做有上限的重试，不改变返回坐标的原图单位。
    if size[0].max(size[1]) <= 1200
        && (candidates.is_empty() || candidates.iter().any(|c| c.decoded.is_err()))
    {
        let enlarged = upscale_luma_2x_nearest(&image);
        scan_qr_pass(&enlarged, size, &mut candidates);
        if candidates.is_empty() || candidates.iter().any(|c| c.decoded.is_err()) {
            let mut inverted = enlarged;
            image::imageops::invert(&mut inverted);
            scan_qr_pass(&inverted, size, &mut candidates);
        }
    }
    finish_qr_scan(candidates, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qr_fixture() -> image::GrayImage {
        image::load_from_memory(include_bytes!("../tests/fixtures/qr-hello-world.png"))
            .unwrap()
            .to_luma8()
    }

    fn extracted_fixture_codes() -> Vec<rqrr::Grid<rqrr::SimpleGrid>> {
        use rqrr::BitGrid as _;
        let mut decoder = rqrr::PreparedImage::prepare(qr_fixture());
        decoder
            .detect_grids()
            .into_iter()
            .map(|code| rqrr::Grid {
                grid: rqrr::SimpleGrid::from_func(code.grid.size(), |x, y| code.grid.bit(y, x)),
                bounds: code.bounds,
            })
            .collect()
    }

    #[test]
    fn qr_real_multi_code_fixture_and_inverted_image_preserve_positions() {
        for inverted in [false, true] {
            let mut image = qr_fixture();
            if inverted {
                image::imageops::invert(&mut image);
            }
            let result = decode_qr_image(image::DynamicImage::ImageLuma8(image)).unwrap();
            assert_eq!(result.codes.len(), 2);
            assert!(result.contents.iter().any(|text| text == "Hello"));
            assert!(result.contents.iter().any(|text| text == "World"));
            for code in result.codes {
                assert!(code.bounds[2] > 0.0 && code.bounds[3] > 0.0);
                assert!(
                    code.center_x >= code.bounds[0]
                        && code.center_x <= code.bounds[0] + code.bounds[2]
                );
                assert!(
                    code.center_y >= code.bounds[1]
                        && code.center_y <= code.bounds[1] + code.bounds[3]
                );
                assert!(code.bounds[0] + code.bounds[2] <= f64::from(result.width) + 1.0);
            }
        }
    }

    #[test]
    fn qr_bad_candidate_never_discards_a_valid_neighbor_in_either_order() {
        let valid = extracted_fixture_codes().remove(0);
        let bad = rqrr::Grid {
            grid: rqrr::SimpleGrid::from_func(21, |_, _| false),
            bounds: [
                rqrr::Point { x: 400, y: 0 },
                rqrr::Point { x: 422, y: 0 },
                rqrr::Point { x: 422, y: 22 },
                rqrr::Point { x: 400, y: 22 },
            ],
        };
        assert!(bad.decode().is_err());
        for codes in [[&valid, &bad], [&bad, &valid]] {
            let mut candidates = Vec::new();
            for code in codes {
                add_qr_candidate(&mut candidates, code, [1.0, 1.0]);
            }
            let result = finish_qr_scan(candidates, [500, 100]).unwrap();
            assert_eq!(result.codes.len(), 1);
            assert_eq!(result.failed_candidates, 1);
            assert!(!result.codes[0].content.is_empty());
        }
    }

    #[test]
    fn qr_retries_deduplicate_locations_but_keep_identical_codes_at_different_positions() {
        let first = extracted_fixture_codes().remove(0);
        let mut enlarged = first.clone();
        for point in &mut enlarged.bounds {
            point.x *= 2;
            point.y *= 2;
        }
        let mut second = first.clone();
        for point in &mut second.bounds {
            point.x += 250;
        }
        let mut candidates = Vec::new();
        add_qr_candidate(&mut candidates, &first, [1.0, 1.0]);
        add_qr_candidate(&mut candidates, &enlarged, [0.5, 0.5]);
        add_qr_candidate(&mut candidates, &second, [1.0, 1.0]);
        let result = finish_qr_scan(candidates, [500, 100]).unwrap();
        assert_eq!(result.codes.len(), 2);
        assert_eq!(result.contents.len(), 1);
        assert!((result.codes[1].center_x - result.codes[0].center_x - 250.0).abs() < 0.01);
    }

    #[test]
    fn qr_failure_has_one_user_facing_prefix_and_no_raw_ecc_message() {
        let candidates = vec![QrCandidate {
            bounds: [0.0, 0.0, 20.0, 20.0],
            decoded: Err(qr_decode_hint(rqrr::DeQRError::FormatEcc)),
        }];
        let message = finish_qr_scan(candidates, [30, 30]).unwrap_err();
        let displayed = format!("二维码解码失败：{message}");
        assert_eq!(displayed.matches("二维码解码失败：").count(), 1);
        assert!(displayed.contains("格式信息"));
        assert!(displayed.contains("单独框选"));
        assert!(!displayed.contains("Format data ECC failure"));
        assert!(decode_qr_image(image::DynamicImage::new_luma8(0, 0)).is_err());
    }

    #[test]
    fn qr_center_uses_all_four_corners_in_physical_pixels() {
        let corners = [
            rqrr::Point { x: 100, y: 0 },
            rqrr::Point { x: 200, y: 100 },
            rqrr::Point { x: 100, y: 200 },
            rqrr::Point { x: 0, y: 100 },
        ];
        assert_eq!(qr_center(&corners), (100.0, 100.0));
        let result = QrDecodeResult {
            contents: vec!["same".into()],
            width: 400,
            height: 200,
            failed_candidates: 0,
            codes: vec![
                QrCodeResult {
                    content: "same".into(),
                    center_x: 100.0,
                    center_y: 100.0,
                    bounds: [50.0, 50.0, 100.0, 100.0],
                },
                QrCodeResult {
                    content: "same".into(),
                    center_x: 300.0,
                    center_y: 100.0,
                    bounds: [250.0, 50.0, 100.0, 100.0],
                },
            ],
        };
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(json["codes"].as_array().unwrap().len(), 2);
        assert_eq!(json["codes"][1]["centerX"], 300.0);
    }

    #[test]
    fn normalizes_text_without_losing_line_breaks() {
        assert_eq!(
            normalize_lines([" first ".into(), "".into(), "second ".into()]),
            "first\nsecond"
        );
    }

    #[test]
    fn preserves_chinese_but_normalizes_whitespace() {
        assert_eq!(
            normalized_block_text(" DockMapper\t截图 "),
            "DockMapper 截图"
        );
    }

    #[test]
    fn reports_missing_models_per_engine() {
        let root = Path::new("this-directory-does-not-exist");
        assert!(onnx_model_paths(root).is_err());
    }

    #[test]
    #[ignore = "model initialization is intentionally excluded from daily tests"]
    fn model_bundled_onnx_models_initialize() {
        let engine = load_engine(&resolve_resource_dir().unwrap());
        assert!(engine.is_ok(), "bundled ONNX model must load");
    }

    #[test]
    #[ignore = "model benchmark is intentionally excluded from daily tests"]
    fn model_benchmark_reports_warm_inference_time() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/ocr");
        let mut engine = load_engine(&root).expect("bundled ONNX model");
        let image = image::DynamicImage::new_rgb8(640, 240);
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode fixture");
        let started = Instant::now();
        let _recognized = recognize_with_engine(&mut engine, OcrInput::Png(png.into_inner()))
            .expect("benchmark OCR");
        eprintln!("warm OCR benchmark: {} ms", started.elapsed().as_millis());
    }

    #[test]
    fn sorts_positioned_blocks_before_line_clustering() {
        let text = normalize_positioned_blocks(vec![
            TextBlock {
                text: "second".into(),
                x: 0.0,
                y: 30.0,
                width: 30.0,
                height: 10.0,
            },
            TextBlock {
                text: "world".into(),
                x: 35.0,
                y: 0.0,
                width: 30.0,
                height: 10.0,
            },
            TextBlock {
                text: "hello".into(),
                x: 0.0,
                y: 0.0,
                width: 30.0,
                height: 10.0,
            },
        ]);
        assert_eq!(text, "hello world\nsecond");
    }

    #[test]
    fn keeps_thin_high_dpi_selections_at_their_original_scale() {
        let image = image::DynamicImage::new_rgb8(4_096, 120);
        let resized = resize_for_onnx(image);
        assert_eq!((resized.width(), resized.height()), (4_096, 120));
    }

    #[test]
    fn maps_ocr_block_coordinates_back_to_the_original_selection() {
        let block = scaled_text_block(
            "DockMapper".into(),
            0.98,
            (10.0, 20.0, 30.0, 8.0),
            (2.0, 1.5),
        );
        assert_eq!(
            (block.x, block.y, block.width, block.height),
            (20.0, 30.0, 60.0, 12.0)
        );
        assert_eq!(block.text, "DockMapper");
    }

    #[test]
    fn upsamples_small_selections_with_edge_padding_and_unmaps_coordinates() {
        let mut raw = image::RgbImage::new(200, 40);
        for pixel in raw.pixels_mut() {
            *pixel = image::Rgb([32, 35, 40]);
        }
        let (prepared, scale, pad) = prepare_for_onnx(image::DynamicImage::ImageRgb8(raw));
        assert!(prepared.width() > 200 + OCR_BORDER_PAD * 2);
        assert!(prepared.height() > 40 + OCR_BORDER_PAD * 2);
        assert_eq!(
            prepared.to_rgb8().get_pixel(0, 0),
            &image::Rgb([32, 35, 40])
        );
        let mapped = unmap_text_block(
            "菜单".into(),
            0.95,
            (
                pad.0 + 10.0 / scale.0,
                pad.1 + 5.0 / scale.1,
                40.0 / scale.0,
                16.0 / scale.1,
            ),
            pad,
            scale,
            (200.0, 40.0),
        )
        .unwrap();
        assert!((mapped.x - 10.0).abs() < 0.01);
        assert!((mapped.y - 5.0).abs() < 0.01);
        assert!((mapped.width - 40.0).abs() < 0.01);
        assert!((mapped.height - 16.0).abs() < 0.01);
    }

    #[test]
    fn filters_low_confidence_noise_and_orders_blocks_in_reading_order() {
        assert!(!keep_ocr_block("噪", 0.30));
        assert!(!keep_ocr_block("•", 0.60));
        assert!(keep_ocr_block("•", 0.85));
        assert!(keep_ocr_block("设置", 0.70));

        let ordered = order_ocr_blocks(vec![
            OcrTextBlock {
                text: "第二行".into(),
                confidence: 0.9,
                x: 0.0,
                y: 40.0,
                width: 40.0,
                height: 14.0,
            },
            OcrTextBlock {
                text: "右上".into(),
                confidence: 0.9,
                x: 80.0,
                y: 2.0,
                width: 30.0,
                height: 14.0,
            },
            OcrTextBlock {
                text: "左上".into(),
                confidence: 0.9,
                x: 10.0,
                y: 0.0,
                width: 30.0,
                height: 14.0,
            },
        ]);
        assert_eq!(
            ordered
                .into_iter()
                .map(|block| block.text)
                .collect::<Vec<_>>(),
            vec!["左上", "右上", "第二行"]
        );
    }

    #[test]
    fn dark_theme_screenshots_invert_for_ocr_while_light_theme_stays_unchanged() {
        let mut dark = image::RgbImage::from_pixel(64, 32, image::Rgb([24, 28, 36]));
        for x in 8..56 {
            for y in 10..22 {
                dark.put_pixel(x, y, image::Rgb([220, 224, 232]));
            }
        }
        let normalized_dark =
            normalize_dark_theme_for_ocr(image::DynamicImage::ImageRgb8(dark)).to_rgb8();
        assert_eq!(
            normalized_dark.get_pixel(0, 0),
            &image::Rgb([231, 227, 219])
        );
        assert_eq!(normalized_dark.get_pixel(12, 14), &image::Rgb([35, 31, 23]));

        let mut light = image::RgbImage::from_pixel(64, 32, image::Rgb([248, 248, 248]));
        for x in 8..56 {
            for y in 10..22 {
                light.put_pixel(x, y, image::Rgb([25, 25, 25]));
            }
        }
        let normalized_light =
            normalize_dark_theme_for_ocr(image::DynamicImage::ImageRgb8(light)).to_rgb8();
        assert_eq!(
            normalized_light.get_pixel(0, 0),
            &image::Rgb([248, 248, 248])
        );
    }

    #[test]
    fn pad_edges_and_upscale_2x_match_reference() {
        let mut rgb = image::RgbImage::new(13, 9);
        for y in 0..9 {
            for x in 0..13 {
                rgb.put_pixel(x, y, image::Rgb([(x * 19) as u8, (y * 23) as u8, (x + y) as u8]));
            }
        }
        let dyn_img = image::DynamicImage::ImageRgb8(rgb.clone());
        let got = pad_edges_for_onnx(&dyn_img, 4).to_rgb8();
        assert_eq!(got.dimensions(), (21, 17));
        for dy in 0..17u32 {
            let sy = dy.saturating_sub(4).min(8);
            for dx in 0..21u32 {
                let sx = dx.saturating_sub(4).min(12);
                assert_eq!(got.get_pixel(dx, dy), rgb.get_pixel(sx, sy), "at ({dx},{dy})");
            }
        }

        let mut luma = image::GrayImage::new(17, 11);
        for y in 0..11 {
            for x in 0..17 {
                luma.put_pixel(x, y, image::Luma([((x * 13 + y * 7) & 0xFF) as u8]));
            }
        }
        let fast_up = upscale_luma_2x_nearest(&luma);
        let ref_up = image::imageops::resize(&luma, 34, 22, image::imageops::FilterType::Nearest);
        assert_eq!(fast_up.as_raw(), ref_up.as_raw());
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn bench_delusional_ocr_pad_and_qr() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            1280,
            720,
            image::Rgb([120, 130, 140]),
        ));
        let src = img.to_rgb8();
        let (w, h) = src.dimensions();
        let pad = 16u32;
        let t0 = std::time::Instant::now();
        for _ in 0..5 {
            let mut dst = image::RgbImage::new(w + pad * 2, h + pad * 2);
            for dy in 0..dst.height() {
                let sy = dy.saturating_sub(pad).min(h - 1);
                for dx in 0..dst.width() {
                    let sx = dx.saturating_sub(pad).min(w - 1);
                    dst.put_pixel(dx, dy, *src.get_pixel(sx, sy));
                }
            }
            std::hint::black_box(dst.get_pixel(0, 0));
        }
        let old_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;

        let t1 = std::time::Instant::now();
        for _ in 0..5 {
            let padded = pad_edges_for_onnx(&img, pad);
            std::hint::black_box(padded.width());
        }
        let new_ms = t1.elapsed().as_secs_f64() * 1000.0 / 5.0;
        println!(
            "[BENCH] OCR pad_edges 720p: pixel_loop={old_ms:.3} ms, row_copy={new_ms:.3} ms, speedup={:.2}x",
            old_ms / new_ms.max(1e-6)
        );
    }
}
