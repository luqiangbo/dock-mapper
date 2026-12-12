//! DockMapper 内置的 ONNX 离线 OCR 服务。

use crate::ocr_tasks::{OcrSource, TaskOwner, TaskRegistry, TaskToken, session_id};
use paddleocr_rs_onnx::{OcrEngine, OrderBy};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrCodeResult {
    pub content: String,
    pub center_x: f64,
    pub center_y: f64,
}

fn qr_center(corners: &[quircs::Point; 4]) -> (f64, f64) {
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

fn resource_dir() -> Result<PathBuf, String> {
    crate::paths::ocr_resource_dir()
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
    let src = image.to_rgb8();
    let (w, h) = src.dimensions();
    let mut dst = image::RgbImage::new(w + pad * 2, h + pad * 2);
    for dy in 0..dst.height() {
        let sy = dy.saturating_sub(pad).min(h - 1);
        for dx in 0..dst.width() {
            let sx = dx.saturating_sub(pad).min(w - 1);
            dst.put_pixel(dx, dy, *src.get_pixel(sx, sy));
        }
    }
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
        token: TaskToken,
        input: OcrInput,
        reply: oneshot::Sender<Result<OcrTextResult, String>>,
    },
    Prepare,
}

pub struct OcrService {
    sender: SyncSender<OcrJob>,
    tasks: TaskRegistry,
    queued: Arc<AtomicUsize>,
}

impl OcrService {
    pub fn new() -> Result<Self, String> {
        let root = resource_dir()?;
        Self::with_engine(move || load_engine(&root), recognize_with_engine)
    }

    fn with_engine<E: Send + 'static>(
        load: impl Fn() -> Result<E, String> + Send + 'static,
        run: impl Fn(&mut E, OcrInput) -> Result<OcrTextResult, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel::<OcrJob>(OCR_QUEUE_CAPACITY);
        let queued = Arc::new(AtomicUsize::new(0));
        let worker_queued = queued.clone();
        thread::Builder::new()
            .name("dockmapper-ocr".into())
            .spawn(move || {
                let mut engine = crate::ocr_engine_state::EngineState::<E>::Empty;
                let mut last_used = Instant::now();
                loop {
                    let job = match receiver.recv_timeout(Duration::from_secs(30)) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) => {
                            if matches!(engine, crate::ocr_engine_state::EngineState::Ready(_)) && last_used.elapsed() >= Duration::from_secs(600) {
                                engine = crate::ocr_engine_state::EngineState::Empty;
                                tracing::info!(target: "dock_mapper::ocr", "OCR engine released after inactivity");
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    if matches!(&job, OcrJob::Recognize { .. }) {
                        worker_queued.fetch_sub(1, Ordering::AcqRel);
                    }
                    if matches!(&job, OcrJob::Prepare) {
                        let _ = engine.ensure(Instant::now(), true, || load());
                        last_used = Instant::now();
                        continue;
                    }
                    let OcrJob::Recognize { token, input, reply } = job else { unreachable!() };
                    let span = tracing::info_span!(
                        target: "dock_mapper::ocr",
                        "ocr_job",
                        request_id = token.id,
                        version = token.version
                    );
                    let _entered = span.enter();
                    if !token.is_current() {
                        let _ = reply.send(Err("OCR 请求已取消".into()));
                        continue;
                    }
                    let result = engine.recognize(
                        Instant::now(),
                        || token.is_current(),
                        || {
                            let initialized = Instant::now();
                            let loaded = load();
                            tracing::info!(target: "dock_mapper::ocr", elapsed_ms = initialized.elapsed().as_millis(), success = loaded.is_ok(), "OCR engine initialization attempted");
                            loaded
                        },
                        |engine| run(engine, input),
                    );
                    last_used = Instant::now();
                    match &result {
                        Ok(_) => tracing::info!(target: "dock_mapper::ocr", "OCR recognition completed"),
                        Err(error) => tracing::warn!(target: "dock_mapper::ocr", error = %crate::diagnostics::redact_sensitive_text(error), "OCR recognition failed or cancelled"),
                    }
                    if token.is_current() {
                        let _ = reply.send(result);
                    } else {
                        let _ = reply.send(Err("OCR 请求已取消".into()));
                    }
                }
            })
            .map_err(|error| format!("创建 OCR 工作线程失败：{error}"))?;
        Ok(Self {
            sender,
            tasks: TaskRegistry::default(),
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

    pub fn request(&self, source: OcrSource, version: u64) -> TaskOwner {
        self.tasks.request(source, version)
    }

    pub async fn recognize_for(
        &self,
        token: TaskToken,
        png: Vec<u8>,
    ) -> Result<OcrTextResult, String> {
        self.recognize_scoped(token, OcrInput::Png(png)).await
    }

    pub async fn recognize_image_for(&self, token: TaskToken, image: image::DynamicImage) -> Result<OcrTextResult, String> {
        self.recognize_scoped(token, OcrInput::Image(image)).await
    }

    async fn recognize_input(&self, input: OcrInput) -> Result<OcrTextResult, String> {
        let owner = self.request(OcrSource::Other(session_id()), 0);
        self.recognize_scoped(owner.token(), input).await
    }

    fn enqueue(
        &self,
        token: TaskToken,
        input: OcrInput,
    ) -> Result<oneshot::Receiver<Result<OcrTextResult, String>>, String> {
        if !token.is_current() {
            return Err("OCR 请求已取消".into());
        }
        let (reply, response) = oneshot::channel();
        self.queued.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = self.sender.try_send(OcrJob::Recognize {
            token,
            input,
            reply,
        }) {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            return Err(match error {
                mpsc::TrySendError::Full(_) => "OCR 队列繁忙，请稍后重试".into(),
                mpsc::TrySendError::Disconnected(_) => "OCR 工作线程已停止".into(),
            });
        }
        Ok(response)
    }

    async fn recognize_scoped(
        &self,
        token: TaskToken,
        input: OcrInput,
    ) -> Result<OcrTextResult, String> {
        let response = self.enqueue(token.clone(), input)?;
        token
            .run(async {
                response
                    .await
                    .map_err(|_| "OCR 工作线程已停止".to_string())?
            })
            .await
    }

    pub fn prepare(&self) {
        // Best effort: an active recognition has priority and a full queue
        // must never make the shortcut fail before the user chooses a region.
        let _ = self.sender.try_send(OcrJob::Prepare);
    }

    pub fn cancel(&self, token: &TaskToken) {
        token.cancel();
    }
}

pub fn decode_qr(png: Vec<u8>) -> Result<QrDecodeResult, String> {
    let png = validate_png(png)?;
    let image =
        image::load_from_memory(&png).map_err(|error| format!("读取二维码图片失败：{error}"))?;
    decode_qr_image(image)
}

pub fn decode_qr_image(image: image::DynamicImage) -> Result<QrDecodeResult, String> {
    let image = image.to_luma8();
    let mut decoder = quircs::Quirc::default();
    let codes = decoder.identify(
        image.width() as usize,
        image.height() as usize,
        image.as_raw(),
    );
    let mut contents = Vec::new();
    let mut positioned = Vec::new();
    for code in codes.flatten() {
        let decoded = code
            .decode()
            .map_err(|error| format!("二维码解码失败：{error}"))?;
        let value = String::from_utf8_lossy(&decoded.payload).trim().to_owned();
        if !value.is_empty() {
            let (center_x, center_y) = qr_center(&code.corners);
            positioned.push(QrCodeResult {
                content: value.clone(),
                center_x,
                center_y,
            });
            if !contents.contains(&value) {
                contents.push(value);
            }
        }
    }
    Ok(QrDecodeResult {
        contents,
        width: image.width(),
        height: image.height(),
        codes: positioned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_worker_keeps_independent_sources_fifo_and_skips_cancelled_results() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let loads = Arc::new(AtomicUsize::new(0));
        let count = loads.clone();
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = order.clone();
        let service = OcrService::with_engine(
            move || {
                count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            },
            move |_, input| {
                let OcrInput::Png(data) = input else {
                    panic!("unexpected image")
                };
                let id = data[0];
                seen.lock().unwrap().push(id);
                if id == 1 {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                Ok(OcrTextResult {
                    text: id.to_string(),
                    engine: "fake".into(),
                    blocks: vec![],
                })
            },
        )
        .unwrap();
        let first = service.request(OcrSource::Screenshot(1), 1);
        let a = service
            .enqueue(first.token(), OcrInput::Png(vec![1]))
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut owners = Vec::new();
        let mut replies = Vec::new();
        for (id, source) in [
            (2, OcrSource::History("h".into())),
            (
                3,
                OcrSource::Pin {
                    id: "p1".into(),
                    instance: 1,
                },
            ),
            (
                4,
                OcrSource::Pin {
                    id: "p2".into(),
                    instance: 2,
                },
            ),
            (5, OcrSource::Screenshot(2)),
        ] {
            let owner = service.request(source, 1);
            replies.push(
                service
                    .enqueue(owner.token(), OcrInput::Png(vec![id]))
                    .unwrap(),
            );
            owners.push(owner);
        }
        let overflow = service.request(OcrSource::Other(9), 1);
        assert!(
            service
                .enqueue(overflow.token(), OcrInput::Png(vec![6]))
                .err()
                .unwrap()
                .contains("繁忙")
        );
        service.cancel(&first.token());
        drop(owners.pop());
        assert!(owners.iter().all(|o| o.token().is_current()));
        release_tx.send(()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            assert!(a.await.unwrap().is_err());
            for (i, reply) in replies.into_iter().enumerate() {
                let result = reply.await.unwrap();
                if i == 3 {
                    assert!(result.is_err());
                } else {
                    assert_eq!(result.unwrap().text, (i + 2).to_string());
                }
            }
        });
        assert_eq!(*order.lock().unwrap(), vec![1, 2, 3, 4]);
        assert_eq!(loads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn qr_center_uses_all_four_corners_in_physical_pixels() {
        let corners = [
            quircs::Point { x: 100, y: 0 },
            quircs::Point { x: 200, y: 100 },
            quircs::Point { x: 100, y: 200 },
            quircs::Point { x: 0, y: 100 },
        ];
        assert_eq!(qr_center(&corners), (100.0, 100.0));
        let result = QrDecodeResult {
            contents: vec!["same".into()],
            width: 400,
            height: 200,
            codes: vec![
                QrCodeResult {
                    content: "same".into(),
                    center_x: 100.0,
                    center_y: 100.0,
                },
                QrCodeResult {
                    content: "same".into(),
                    center_x: 300.0,
                    center_y: 100.0,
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
        let engine = OcrEngine::new(
            include_bytes!("../../../resources/ocr/PP-OCRv6_small_det.onnx"),
            include_bytes!("../../../resources/ocr/PP-OCRv6_small_rec.onnx"),
            include_bytes!("../../../resources/ocr/ppocr_keys_v6_small.txt"),
        );
        assert!(engine.is_ok(), "bundled ONNX model must load");
    }

    #[test]
    #[ignore = "model benchmark is intentionally excluded from daily tests"]
    fn model_benchmark_reports_warm_inference_time() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ocr");
        let mut engine = load_engine(&root).expect("bundled ONNX model");
        let image = image::DynamicImage::new_rgb8(640, 240);
        let mut png = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode fixture");
        let started = Instant::now();
        let _ = recognize_with_engine(&mut engine, OcrInput::Png(png.into_inner()))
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
}
