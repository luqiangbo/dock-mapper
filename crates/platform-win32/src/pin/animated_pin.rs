//! 动态贴图纯 Rust 解码与播放控制（GIF / APNG / 动态 WebP，P14）。

use image::{AnimationDecoder, RgbaImage};
use std::io::Cursor;
use std::path::{Path, PathBuf};

const MAX_ANIM_FRAMES: usize = 360;
const MAX_ANIM_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct AnimatedFrame {
    pub rgba: RgbaImage,
    pub delay_ms: u32,
}

#[derive(Clone, Debug)]
pub struct AnimatedPinSequence {
    pub frames: Vec<AnimatedFrame>,
    pub width: u32,
    pub height: u32,
    /// 已保存的本机副本路径（防止原文件被删除导致动图或 Ctrl+C 复制失效）。
    pub backup_path: PathBuf,
    pub format_ext: String,
}

/// 速度倍率步进（`↑` ×1.5，`↓` ×2/3，钳制在 `0.1x..=8.0x`，P14）。
pub fn step_playback_speed(current: f64, faster: bool) -> f64 {
    let next = if faster {
        current * 1.5
    } else {
        current * (2.0 / 3.0)
    };
    next.clamp(0.1, 8.0)
}

/// 按当前速度倍率计算下一帧定时器毫秒数（最低 16ms 防止过载）。
pub fn effective_frame_delay_ms(base_delay_ms: u32, speed: f64) -> u32 {
    let base = base_delay_ms.max(20) as f64;
    (base / speed.clamp(0.1, 8.0)).round().clamp(16.0, 5000.0) as u32
}

fn delay_to_ms(delay: image::Delay) -> u32 {
    let (num, den) = delay.numer_denom_ms();
    if den == 0 {
        return 100;
    }
    let ms = (num as f64 / den as f64).round() as u32;
    if ms < 16 { 100 } else { ms.min(5000) }
}

fn collect_frames<D: AnimationDecoder<'static>>(decoder: D) -> Result<Vec<AnimatedFrame>, String> {
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;
    for frame_res in decoder.into_frames() {
        let frame = frame_res.map_err(|e| format!("解码动图帧失败：{e}"))?;
        let delay_ms = delay_to_ms(frame.delay());
        let rgba = frame.into_buffer();
        let bytes = (rgba.width() as usize)
            .saturating_mul(rgba.height() as usize)
            .saturating_mul(4);
        total_bytes = total_bytes.saturating_add(bytes);
        frames.push(AnimatedFrame { rgba, delay_ms });
        if frames.len() >= MAX_ANIM_FRAMES || total_bytes >= MAX_ANIM_BYTES {
            break;
        }
    }
    Ok(frames)
}

fn persist_backup_copy(bytes: &[u8], ext: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("dock-mapper-anim-pins");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建动图缓存目录失败：{e}"))?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = dir.join(format!("anim_{ts}.{ext}"));
    std::fs::write(&path, bytes).map_err(|e| format!("保存动图副本失败：{e}"))?;
    Ok(path)
}

/// 检测并解码多帧动图（GIF / APNG / 动态 WebP）；若是单帧静图则返回 `Ok(None)`。
pub fn try_decode_animated_file(path: &Path) -> Result<Option<AnimatedPinSequence>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("读取动图文件失败：{e}"))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    try_decode_animated_bytes(&bytes, &ext)
}

/// 从内存字节检测并解码多帧 GIF / APNG / 动态 WebP。
pub fn try_decode_animated_bytes(
    bytes: &[u8],
    ext_hint: &str,
) -> Result<Option<AnimatedPinSequence>, String> {
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") || ext_hint == "gif";
    let is_png = bytes.starts_with(&[0x89, b'P', b'N', b'G']) || ext_hint == "png" || ext_hint == "apng";
    let is_webp = (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
        || ext_hint == "webp";

    let (frames, real_ext) = if is_gif {
        let dec = image::codecs::gif::GifDecoder::new(Cursor::new(bytes.to_vec()))
            .map_err(|e| format!("打开 GIF 解码器失败：{e}"))?;
        (collect_frames(dec)?, "gif")
    } else if is_png {
        let dec = image::codecs::png::PngDecoder::new(Cursor::new(bytes.to_vec()))
            .map_err(|e| format!("打开 PNG 解码器失败：{e}"))?;
        if !dec.is_apng().unwrap_or(false) {
            return Ok(None);
        }
        let apng = dec
            .apng()
            .map_err(|e| format!("打开 APNG 解码器失败：{e}"))?;
        (collect_frames(apng)?, "png")
    } else if is_webp {
        let dec = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes.to_vec()))
            .map_err(|e| format!("打开 WebP 解码器失败：{e}"))?;
        if !dec.has_animation() {
            return Ok(None);
        }
        (collect_frames(dec)?, "webp")
    } else {
        return Ok(None);
    };

    if frames.len() <= 1 {
        return Ok(None);
    }
    let (width, height) = frames[0].rgba.dimensions();
    let backup_path = persist_backup_copy(bytes, real_ext)?;
    Ok(Some(AnimatedPinSequence {
        frames,
        width: width.max(1),
        height: height.max(1),
        backup_path,
        format_ext: real_ext.into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_stepping_and_delay_clamping_work() {
        let s1 = step_playback_speed(1.0, true);
        assert!((s1 - 1.5).abs() < 1e-6);
        let s2 = step_playback_speed(s1, false);
        assert!((s2 - 1.0).abs() < 1e-6);
        assert_eq!(step_playback_speed(8.0, true), 8.0);
        assert_eq!(step_playback_speed(0.1, false), 0.1);
        assert_eq!(effective_frame_delay_ms(100, 2.0), 50);
        assert_eq!(effective_frame_delay_ms(20, 8.0), 16);
    }
}
