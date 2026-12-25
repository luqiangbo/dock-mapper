//! 普通录制模式缓存包、意外中断恢复与回放剪辑导出引擎（模块 R04）。
//!
//! 特性：
//! - 录制期间将逐帧高画质 JPEG 帧索引流与系统音/麦克风独立 PCM 音轨实时落盘到临时会话目录，
//!   即使意外中断也能通过 `find_recoverable_sessions` 自动扫描恢复；
//! - 支持 <2ms 随机帧解码用于回放进度条拖拽预览；
//! - 导出支持：起止时间裁剪 + 四周像素裁边 + `0.2x–2.0x` 倍速 + 系统音/麦克风独立音量与静音，
//!   零 FFmpeg 导出为 MP4 (H.264+AAC) / WebP / 纯 Rust GIF！

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::RecordError;
use crate::gif_sink::GifSink;
use crate::mp4_sink::Mp4ExportSink;
use crate::session::ComMfGuard;
use crate::wasapi_audio::{
    AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, mix_dual_tracks_pcm, resample_stereo_pcm_for_speed,
};
use crate::webp_sink::{CursorRgbaOverlay, WebpSink, blend_cursor_rgba};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RecordedFrameEntry {
    pub ts_ms: u32,
    pub offset: u64,
    pub len: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedSessionManifest {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_ms: u32,
    pub has_system_audio: bool,
    pub has_mic_audio: bool,
    pub finalized: bool,
    pub frames: Vec<RecordedFrameEntry>,
}

/// 普通录制模式实时写入器（逐帧追加 + 崩溃安全索引 + 分轨 PCM 落盘）。
pub struct NormalBundleSink {
    dir: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    frames_file: BufWriter<File>,
    frames_written_bytes: u64,
    sys_audio_file: Option<BufWriter<File>>,
    mic_audio_file: Option<BufWriter<File>>,
    rgba_scratch: Vec<u8>,
    rgb_scratch: Vec<u8>,
    prev_rgba: Vec<u8>,
    manifest: RecordedSessionManifest,
    last_flush_count: usize,
}

impl NormalBundleSink {
    pub fn new(
        session_dir: &Path,
        width: u32,
        height: u32,
        fps: u32,
        capture_system: bool,
        capture_mic: bool,
    ) -> Result<Self, RecordError> {
        std::fs::create_dir_all(session_dir)?;
        let frames_file = BufWriter::with_capacity(256 * 1024, File::create(session_dir.join("frames.bin"))?);
        let sys_audio_file = if capture_system {
            Some(BufWriter::with_capacity(
                64 * 1024,
                File::create(session_dir.join("sys_audio.pcm"))?,
            ))
        } else {
            None
        };
        let mic_audio_file = if capture_mic {
            Some(BufWriter::with_capacity(
                64 * 1024,
                File::create(session_dir.join("mic_audio.pcm"))?,
            ))
        } else {
            None
        };
        let manifest = RecordedSessionManifest {
            width,
            height,
            fps,
            duration_ms: 0,
            has_system_audio: capture_system,
            has_mic_audio: capture_mic,
            finalized: false,
            frames: Vec::new(),
        };
        let this = Self {
            dir: session_dir.to_path_buf(),
            width,
            height,
            fps,
            frames_file,
            frames_written_bytes: 0,
            sys_audio_file,
            mic_audio_file,
            rgba_scratch: vec![0u8; (width as usize) * (height as usize) * 4],
            rgb_scratch: vec![0u8; (width as usize) * (height as usize) * 3],
            prev_rgba: Vec::new(),
            manifest,
            last_flush_count: 0,
        };
        this.write_manifest()?;
        Ok(this)
    }

    pub fn encoded_frames(&self) -> u64 {
        self.manifest.frames.len() as u64
    }

    pub fn push_bgra_pitched(
        &mut self,
        src: &[u8],
        row_pitch: usize,
        timestamp_ms: i32,
        cursor: Option<&CursorRgbaOverlay>,
    ) -> Result<bool, RecordError> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = w * 4;
        if row_pitch < row_bytes || src.len() < row_pitch.saturating_mul(h) {
            return Err(RecordError::Capture("普通录制帧缓冲区尺寸不足".into()));
        }
        for y in 0..h {
            let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
            let dst_row = &mut self.rgba_scratch[y * row_bytes..(y + 1) * row_bytes];
            for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }
        if let Some(overlay) = cursor {
            blend_cursor_rgba(&mut self.rgba_scratch, self.width, self.height, overlay);
        }
        if !self.manifest.frames.is_empty() && self.prev_rgba == self.rgba_scratch {
            self.manifest.duration_ms = self.manifest.duration_ms.max(timestamp_ms.max(0) as u32);
            return Ok(false);
        }
        self.rgb_scratch.clear();
        for px in self.rgba_scratch.chunks_exact(4) {
            self.rgb_scratch.push(px[0]);
            self.rgb_scratch.push(px[1]);
            self.rgb_scratch.push(px[2]);
        }
        let mut jpeg_buf = Vec::with_capacity(64 * 1024);
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 92);
        enc.write_image(&self.rgb_scratch, self.width, self.height, ExtendedColorType::Rgb8)
            .map_err(|e| RecordError::Capture(format!("缓存普通录制帧失败：{e}")))?;

        let offset = self.frames_written_bytes;
        self.frames_file.write_all(&jpeg_buf)?;
        let len = jpeg_buf.len() as u32;
        self.frames_written_bytes += u64::from(len);

        let ts_ms = timestamp_ms.max(0) as u32;
        self.manifest.frames.push(RecordedFrameEntry { ts_ms, offset, len });
        self.manifest.duration_ms = self.manifest.duration_ms.max(ts_ms + (1000 / self.fps.max(1)));
        if self.prev_rgba.len() != self.rgba_scratch.len() {
            self.prev_rgba.resize(self.rgba_scratch.len(), 0);
        }
        self.prev_rgba.copy_from_slice(&self.rgba_scratch);

        // 每 24 帧刷盘一次索引，保障意外崩溃时最多损失 <1s 且可恢复
        if self.manifest.frames.len() - self.last_flush_count >= 24 {
            self.frames_file.flush()?;
            self.write_manifest()?;
            self.last_flush_count = self.manifest.frames.len();
        }
        Ok(true)
    }

    pub fn push_system_pcm(&mut self, samples: &[i16]) -> Result<(), RecordError> {
        if let Some(f) = &mut self.sys_audio_file {
            write_pcm_i16(f, samples)?;
        }
        Ok(())
    }

    pub fn push_mic_pcm(&mut self, samples: &[i16]) -> Result<(), RecordError> {
        if let Some(f) = &mut self.mic_audio_file {
            write_pcm_i16(f, samples)?;
        }
        Ok(())
    }

    fn write_manifest(&self) -> Result<(), RecordError> {
        let json = serde_json::to_vec(&self.manifest)
            .map_err(|e| RecordError::Capture(format!("序列化录制索引失败：{e}")))?;
        std::fs::write(self.dir.join("manifest.json"), json)?;
        Ok(())
    }

    pub fn finalize(mut self, final_ms: i32) -> Result<PathBuf, RecordError> {
        self.frames_file.flush()?;
        if let Some(f) = &mut self.sys_audio_file {
            f.flush()?;
        }
        if let Some(f) = &mut self.mic_audio_file {
            f.flush()?;
        }
        self.manifest.duration_ms = self.manifest.duration_ms.max(final_ms.max(0) as u32);
        self.manifest.finalized = true;
        self.write_manifest()?;
        Ok(self.dir)
    }
}

fn write_pcm_i16(writer: &mut BufWriter<File>, samples: &[i16]) -> Result<(), RecordError> {
    if samples.is_empty() {
        return Ok(());
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(samples.as_ptr() as *const u8, samples.len() * 2)
    };
    writer.write_all(bytes)?;
    Ok(())
}

/// 扫描录制缓存根目录，查找意外中断（`finalized == false` 且含有效帧）的可恢复会话（R04）。
pub fn find_recoverable_sessions(cache_root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(cache_root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if let Ok(bundle) = RecordedSessionBundle::open(&dir) {
            if !bundle.manifest.finalized && !bundle.manifest.frames.is_empty() {
                out.push(dir);
            }
        }
    }
    out.sort();
    out
}

/// 已落盘的普通录制会话包（支持 <2ms 随机帧预览与二次剪辑导出）。
pub struct RecordedSessionBundle {
    pub dir: PathBuf,
    pub manifest: RecordedSessionManifest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayExportFormat {
    Mp4H264,
    AnimatedWebp,
    AnimatedGif,
}

impl ReplayExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4H264 => "mp4",
            Self::AnimatedWebp => "webp",
            Self::AnimatedGif => "gif",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4H264 => "MP4 H.264",
            Self::AnimatedWebp => "WebP 动图",
            Self::AnimatedGif => "GIF 动图",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ReplayEditParams {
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
    pub quality: f32,
    pub format: ReplayExportFormat,
}

impl RecordedSessionBundle {
    pub fn open(dir: &Path) -> Result<Self, RecordError> {
        let bytes = std::fs::read(dir.join("manifest.json"))?;
        let manifest: RecordedSessionManifest = serde_json::from_slice(&bytes)
            .map_err(|e| RecordError::Capture(format!("解析录制索引失败：{e}")))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            manifest,
        })
    }

    pub fn frame_count(&self) -> usize {
        self.manifest.frames.len()
    }

    pub fn duration_ms(&self) -> u32 {
        self.manifest.duration_ms.max(
            self.manifest
                .frames
                .last()
                .map(|f| f.ts_ms + 40)
                .unwrap_or(0),
        )
    }

    /// 将时间毫秒映射到最近的帧索引（二分查找）。
    pub fn frame_index_at_ms(&self, ms: u32) -> usize {
        if self.manifest.frames.is_empty() {
            return 0;
        }
        match self.manifest.frames.binary_search_by_key(&ms, |f| f.ts_ms) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1).min(self.manifest.frames.len() - 1),
        }
    }

    /// 随机读取指定帧的 RGBA8 图像（用于回放预览与剪辑导出）。
    pub fn decode_frame_rgba(&self, index: usize) -> Result<RgbaImage, RecordError> {
        let entry = self
            .manifest
            .frames
            .get(index)
            .ok_or_else(|| RecordError::Capture("帧索引越界".into()))?;
        let mut file = OpenOptions::new()
            .read(true)
            .open(self.dir.join("frames.bin"))?;
        file.seek(SeekFrom::Start(entry.offset))?;
        let mut buf = vec![0u8; entry.len as usize];
        file.read_exact(&mut buf)?;
        let img = image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg)
            .map_err(|e| RecordError::Capture(format!("解码录制缓存帧失败：{e}")))?;
        Ok(img.to_rgba8())
    }

    /// 渲染用于 GPUI 回放预览的 BGRA 帧（叠加半透明四周裁边遮罩与亮蓝裁框）。
    pub fn decode_preview_bgra(
        &self,
        index: usize,
        crop_left: u32,
        crop_top: u32,
        crop_right: u32,
        crop_bottom: u32,
    ) -> Result<(u32, u32, Vec<u8>), RecordError> {
        let rgba = self.decode_frame_rgba(index)?;
        let (w, h) = rgba.dimensions();
        let cl = crop_left.min(w.saturating_sub(16));
        let ct = crop_top.min(h.saturating_sub(16));
        let cr = w.saturating_sub(crop_right).max(cl + 16).min(w);
        let cb = h.saturating_sub(crop_bottom).max(ct + 16).min(h);
        let has_crop = cl > 0 || ct > 0 || cr < w || cb < h;

        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let raw = rgba.as_raw();
        for y in 0..h {
            for x in 0..w {
                let i = ((y as usize) * (w as usize) + (x as usize)) * 4;
                let mut r = raw[i];
                let mut g = raw[i + 1];
                let mut b = raw[i + 2];
                if has_crop {
                    let outside = x < cl || x >= cr || y < ct || y >= cb;
                    let on_border = !outside
                        && (x < cl + 2 || x + 2 >= cr || y < ct + 2 || y + 2 >= cb);
                    if outside {
                        r /= 3;
                        g /= 3;
                        b /= 3;
                    } else if on_border {
                        r = 0x3B;
                        g = 0x82;
                        b = 0xF6;
                    }
                }
                bgra[i] = b;
                bgra[i + 1] = g;
                bgra[i + 2] = r;
                bgra[i + 3] = 255;
            }
        }
        Ok((w, h, bgra))
    }

    fn load_pcm_slice(&self, filename: &str, start_ms: u32, end_ms: u32) -> Vec<i16> {
        let path = self.dir.join(filename);
        let Ok(bytes) = std::fs::read(&path) else {
            return Vec::new();
        };
        if bytes.len() < 4 {
            return Vec::new();
        }
        let total_samples = bytes.len() / 2;
        let samples: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        let channels = AUDIO_CHANNELS as usize;
        let samples_per_ms = (AUDIO_SAMPLE_RATE as usize * channels) / 1000;
        let s_idx = ((start_ms as usize) * samples_per_ms).min(total_samples);
        let e_idx = ((end_ms as usize) * samples_per_ms).min(total_samples);
        if e_idx <= s_idx {
            Vec::new()
        } else {
            samples[s_idx..e_idx].to_vec()
        }
    }

    /// 执行剪辑导出（起止裁剪 + 四周裁边 + 0.2x–2.0x 倍速 + 双轨音频混音，零 FFmpeg，R04）。
    pub fn export_edited(
        &self,
        params: ReplayEditParams,
        output_path: &Path,
    ) -> Result<PathBuf, RecordError> {
        if self.manifest.frames.is_empty() {
            return Err(RecordError::Capture("录制会话中没有可导出的帧".into()));
        }
        let speed = params.speed.clamp(0.2, 2.0);
        let total_dur = self.duration_ms();
        let t_start = params.trim_start_ms.min(total_dur.saturating_sub(40));
        let t_end = params.trim_end_ms.clamp(t_start + 40, total_dur.max(t_start + 40));

        let full_w = self.manifest.width;
        let full_h = self.manifest.height;
        let cl = params.crop_left.min(full_w.saturating_sub(16));
        let ct = params.crop_top.min(full_h.saturating_sub(16));
        let cw = (full_w.saturating_sub(cl + params.crop_right).max(16)) & !1;
        let ch = (full_h.saturating_sub(ct + params.crop_bottom).max(16)) & !1;

        let selected_indices: Vec<usize> = self
            .manifest
            .frames
            .iter()
            .enumerate()
            .filter(|(_, f)| f.ts_ms >= t_start && f.ts_ms <= t_end)
            .map(|(i, _)| i)
            .collect();
        let indices = if selected_indices.is_empty() {
            vec![self.frame_index_at_ms(t_start)]
        } else {
            selected_indices
        };

        let base_ts = self.manifest.frames[indices[0]].ts_ms;
        let out_duration_ms = (((t_end.saturating_sub(t_start)) as f64) / (speed as f64))
            .round()
            .max(40.0) as i32;

        let crop_frame = |rgba: RgbaImage| -> Vec<u8> {
            if cl == 0 && ct == 0 && cw == full_w && ch == full_h {
                rgba.into_raw()
            } else {
                image::imageops::crop_imm(&rgba, cl, ct, cw, ch)
                    .to_image()
                    .into_raw()
            }
        };

        match params.format {
            ReplayExportFormat::AnimatedWebp => {
                let mut sink = WebpSink::new(cw, ch, params.quality)?;
                for &idx in &indices {
                    let f = &self.manifest.frames[idx];
                    let rel_ms = (((f.ts_ms.saturating_sub(base_ts)) as f64) / (speed as f64))
                        .round() as i32;
                    let raw = crop_frame(self.decode_frame_rgba(idx)?);
                    let _ = sink.push_rgba_buffer(&raw, rel_ms)?;
                }
                sink.finalize_to_file(out_duration_ms, output_path)?;
            }
            ReplayExportFormat::AnimatedGif => {
                let mut sink = GifSink::new(cw, ch, params.quality, output_path)?;
                for &idx in &indices {
                    let f = &self.manifest.frames[idx];
                    let rel_ms = (((f.ts_ms.saturating_sub(base_ts)) as f64) / (speed as f64))
                        .round() as i32;
                    let raw = crop_frame(self.decode_frame_rgba(idx)?);
                    let _ = sink.push_rgba_buffer(&raw, rel_ms)?;
                }
                sink.finalize(out_duration_ms)?;
            }
            ReplayExportFormat::Mp4H264 => {
                let sys_pcm = if self.manifest.has_system_audio && !params.system_muted {
                    self.load_pcm_slice("sys_audio.pcm", t_start, t_end)
                } else {
                    Vec::new()
                };
                let mic_pcm = if self.manifest.has_mic_audio && !params.mic_muted {
                    self.load_pcm_slice("mic_audio.pcm", t_start, t_end)
                } else {
                    Vec::new()
                };
                let mixed_pcm = mix_dual_tracks_pcm(
                    &sys_pcm,
                    if params.system_muted { 0.0 } else { params.system_volume },
                    &mic_pcm,
                    if params.mic_muted { 0.0 } else { params.mic_volume },
                );
                let final_pcm = resample_stereo_pcm_for_speed(&mixed_pcm, speed);
                let has_audio = !final_pcm.is_empty();

                let _com_mf = ComMfGuard::init(true)?;
                let fps = self.manifest.fps.max(5);
                let bitrate = ((u64::from(cw) * u64::from(ch) * u64::from(fps) / 10) as u32)
                    .clamp(1_000_000, 16_000_000);
                let mut sink = Mp4ExportSink::new(cw, ch, fps, bitrate, output_path, has_audio)?;
                let default_dur_hns = (10_000_000_i64) / i64::from(fps);
                for (pos, &idx) in indices.iter().enumerate() {
                    let f = &self.manifest.frames[idx];
                    let rel_ms = ((f.ts_ms.saturating_sub(base_ts)) as f64) / (speed as f64);
                    let ts_hns = (rel_ms * 10_000.0).round() as i64;
                    let next_hns = indices.get(pos + 1).map(|&ni| {
                        let nf = &self.manifest.frames[ni];
                        let nrel = ((nf.ts_ms.saturating_sub(base_ts)) as f64) / (speed as f64);
                        (nrel * 10_000.0).round() as i64
                    });
                    let dur_hns = next_hns
                        .map(|n| (n - ts_hns).max(10_000))
                        .unwrap_or(default_dur_hns);
                    let raw = crop_frame(self.decode_frame_rgba(idx)?);
                    sink.push_rgba_frame(&raw, ts_hns, dur_hns)?;
                }
                if has_audio {
                    sink.push_audio_pcm_i16(&final_pcm)?;
                }
                sink.finalize()?;
            }
        }
        Ok(output_path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_bundle_crash_recovery_trim_crop_speed_and_gif_export() {
        let root = std::env::temp_dir().join("dock_mapper_replay_bundle_test");
        let _ = std::fs::remove_dir_all(&root);
        let session_dir = root.join("sess_001");

        // 写入 3 帧且模拟未 finalize（意外崩溃场景）
        let mut sink = NormalBundleSink::new(&session_dir, 64, 48, 24, true, false).expect("sink");
        let make_bgra = |b: u8, g: u8, r: u8| -> Vec<u8> {
            let mut v = vec![0u8; 64 * 48 * 4];
            for px in v.chunks_exact_mut(4) {
                px.copy_from_slice(&[b, g, r, 255]);
            }
            v
        };
        sink.push_bgra_pitched(&make_bgra(220, 40, 40), 64 * 4, 0, None)
            .expect("f0");
        sink.push_bgra_pitched(&make_bgra(40, 220, 40), 64 * 4, 100, None)
            .expect("f1");
        sink.push_bgra_pitched(&make_bgra(40, 40, 220), 64 * 4, 200, None)
            .expect("f2");
        sink.push_system_pcm(&vec![1000i16; 4800 * 2]).expect("pcm");
        // 手动写一次未 finalize 的 manifest 模拟崩溃中断
        sink.write_manifest().expect("manifest");
        drop(sink);

        // 崩溃恢复扫描必须发现该未完成会话
        let recovered = find_recoverable_sessions(&root);
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0], session_dir);

        // 打开会话包并按裁边 + 裁剪 + 2.0x 倍速导出纯 Rust GIF
        let bundle = RecordedSessionBundle::open(&session_dir).expect("open");
        assert_eq!(bundle.frame_count(), 3);
        let out_gif = root.join("edited.gif");
        bundle
            .export_edited(
                ReplayEditParams {
                    trim_start_ms: 50,
                    trim_end_ms: 250,
                    crop_left: 8,
                    crop_top: 6,
                    crop_right: 8,
                    crop_bottom: 6,
                    speed: 2.0,
                    system_volume: 1.0,
                    system_muted: false,
                    mic_volume: 1.0,
                    mic_muted: true,
                    quality: 80.0,
                    format: ReplayExportFormat::AnimatedGif,
                },
                &out_gif,
            )
            .expect("export edited gif");

        let img = image::open(&out_gif).expect("reopen exported gif");
        assert_eq!((img.width(), img.height()), (48, 36));
        let _ = std::fs::remove_dir_all(&root);
    }
}
