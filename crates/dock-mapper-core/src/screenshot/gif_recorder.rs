use super::capture_limits::{self, BoundedOutput, MAX_FRAME_BYTES, MAX_OUTPUT_BYTES};
use gif::{Encoder, Frame, Repeat};
use image::RgbaImage;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
#[derive(Clone)]
pub struct TimedFrame {
    pub image: Arc<RgbaImage>,
    pub delay_cs: u16,
}
/// Sequential quantization bounds workspace to one RGBA copy and one indexed frame.
pub fn encode_timed_frames(
    frames: &[TimedFrame],
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let sources = frames
        .iter()
        .map(|frame| (frame.image.as_ref(), frame.delay_cs))
        .collect::<Vec<_>>();
    encode_borrowed(&sources, cancelled)
}
fn encode_borrowed(
    frames: &[(&RgbaImage, u16)],
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let first = frames.first().ok_or("没有可编码的 GIF 帧")?;
    let (w, h) = first.0.dimensions();
    if capture_limits::rgba_bytes(w, h)? > MAX_FRAME_BYTES {
        return Err("GIF 单帧超过 8 MiB 上限".into());
    }
    if frames.iter().any(|(image, _)| image.dimensions() != (w, h)) {
        return Err("GIF 帧尺寸不一致".into());
    }
    let width = u16::try_from(w).map_err(|_| "GIF 宽度超限")?;
    let height = u16::try_from(h).map_err(|_| "GIF 高度超限")?;
    let mut output = BoundedOutput {
        bytes: Vec::new(),
        limit: MAX_OUTPUT_BYTES,
        cancelled,
    };
    {
        let mut encoder = Encoder::new(&mut output, width, height, &[])
            .map_err(|e| format!("初始化 GIF 失败：{e}"))?;
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        let mut index = 0;
        while index < frames.len() {
            if cancelled.load(Ordering::Acquire) {
                return Err("GIF 编码已取消；录制帧保留，可重试".into());
            }
            let source = &frames[index];
            if source.0.dimensions() != (w, h) {
                return Err("GIF 帧尺寸不一致".into());
            }
            let mut delay = u32::from(source.1.max(2));
            index += 1;
            while index < frames.len()
                && frames[index].0.as_raw() == source.0.as_raw()
                && delay + u32::from(frames[index].1.max(2)) <= u16::MAX as u32
            {
                delay += u32::from(frames[index].1.max(2));
                index += 1;
            }
            let mut pixels = source.0.as_raw().clone();
            let mut frame = Frame::from_rgba_speed(width, height, &mut pixels, 15);
            frame.delay = delay as u16;
            if cancelled.load(Ordering::Acquire) {
                return Err("GIF 编码已取消；录制帧保留，可重试".into());
            }
            encoder
                .write_frame(&frame)
                .map_err(|e| format!("写入 GIF 失败：{e}"))?;
        }
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("GIF 编码已取消".into());
    }
    Ok(output.bytes)
}
/// Compatibility entry point; new sessions use measured active-time delays.
pub fn encode_gif_frames(frames: &[RgbaImage], delay_cs: u16) -> Result<Vec<u8>, String> {
    let sources = frames
        .iter()
        .map(|image| (image, delay_cs.max(2)))
        .collect::<Vec<_>>();
    encode_borrowed(&sources, &AtomicBool::new(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_frame_pixels_delays_and_dimensions_after_duplicate_collapse() {
        let red = Arc::new(RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])));
        let blue = Arc::new(RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 255, 255])));
        let bytes = encode_timed_frames(
            &[
                TimedFrame {
                    image: red.clone(),
                    delay_cs: 7,
                },
                TimedFrame {
                    image: red,
                    delay_cs: 13,
                },
                TimedFrame {
                    image: blue,
                    delay_cs: 11,
                },
            ],
            &AtomicBool::new(false),
        )
        .unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut reader = options.read_info(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!((reader.width(), reader.height()), (8, 8));
        let first = reader.read_next_frame().unwrap().unwrap();
        assert_eq!(first.delay, 20);
        assert_eq!(&first.buffer[..4], &[255, 0, 0, 255]);
        let second = reader.read_next_frame().unwrap().unwrap();
        assert_eq!(second.delay, 11);
        assert_eq!(&second.buffer[..4], &[0, 0, 255, 255]);
        assert!(reader.read_next_frame().unwrap().is_none());
    }
    #[test]
    fn cancel_and_dimension_mismatch_are_reported() {
        let image = Arc::new(RgbaImage::new(4, 4));
        let frame = TimedFrame {
            image,
            delay_cs: 10,
        };
        assert!(encode_timed_frames(&[frame.clone()], &AtomicBool::new(true)).is_err());
        let other = TimedFrame {
            image: Arc::new(RgbaImage::new(8, 2)),
            delay_cs: 10,
        };
        assert!(encode_timed_frames(&[frame, other], &AtomicBool::new(false)).is_err());
    }
}
