use std::path::Path;

use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface};

use crate::RecordError;
use crate::wasapi_audio::{AUDIO_BITS_PER_SAMPLE, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp4InputFormat {
    Rgb32,
    Nv12,
}

pub struct Mp4HardwareSink {
    writer: IMFSinkWriter,
    stream_index: u32,
    audio_stream_index: Option<u32>,
    default_frame_duration_hns: i64,
    input_format: Mp4InputFormat,
    last_timestamp_hns: Option<i64>,
    last_audio_ts_hns: i64,
    written_samples: u64,
}

impl Mp4HardwareSink {
    pub fn new(
        d3d_device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
        output_path: &Path,
    ) -> Result<Self, RecordError> {
        Self::new_with_audio(d3d_device, width, height, fps, bitrate_bps, output_path, false)
    }

    pub fn new_with_audio(
        d3d_device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
        output_path: &Path,
        enable_audio: bool,
    ) -> Result<Self, RecordError> {
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        unsafe {
            let mt: ID3D10Multithread = d3d_device.cast()?;
            let _prev_mt_protected = mt.SetMultithreadProtected(true);

            let mut reset_token = 0u32;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr)?;
            let dxgi_mgr = dxgi_mgr
                .ok_or_else(|| RecordError::Capture("MFCreateDXGIDeviceManager 返回空".into()))?;
            dxgi_mgr.ResetDevice(d3d_device, reset_token)?;

            let url = HSTRING::from(output_path.as_os_str());
            let (writer, stream_index, audio_stream_index, input_format) = match build_sink_writer(
                &url,
                Some(&dxgi_mgr),
                width,
                height,
                fps.max(1),
                bitrate_bps.max(250_000),
                true,
                enable_audio,
            ) {
                Ok(ok) => ok,
                Err(hw_err) => {
                    tracing::warn!(
                        %hw_err,
                        width,
                        height,
                        fps,
                        "Media Foundation 硬件 H.264 编码器不可用，回退至系统内置 Media Foundation H.264 编码器"
                    );
                    if output_path.exists() {
                        let _ = std::fs::remove_file(output_path);
                    }
                    build_sink_writer(
                        &url,
                        Some(&dxgi_mgr),
                        width,
                        height,
                        fps.max(1),
                        bitrate_bps.max(250_000),
                        false,
                        enable_audio,
                    )
                    .map_err(|sw_err| {
                        RecordError::Capture(format!(
                            "硬件与软件 H.264 编码器均初始化失败（硬件：{hw_err}；软件：{sw_err}）"
                        ))
                    })?
                }
            };

            Ok(Self {
                writer,
                stream_index,
                audio_stream_index,
                default_frame_duration_hns: 10_000_000 / (fps.max(1) as i64),
                input_format,
                last_timestamp_hns: None,
                last_audio_ts_hns: 0,
                written_samples: 0,
            })
        }
    }

    pub fn input_format(&self) -> Mp4InputFormat {
        self.input_format
    }

    pub fn has_audio_stream(&self) -> bool {
        self.audio_stream_index.is_some()
    }

    pub fn written_samples(&self) -> u64 {
        self.written_samples
    }

    pub fn push_d3d_texture(
        &mut self,
        cropped_tex: &ID3D11Texture2D,
        timestamp_hns: i64,
        duration_hns: Option<i64>,
    ) -> Result<(), RecordError> {
        let ts = match self.last_timestamp_hns {
            Some(prev) => timestamp_hns.max(prev + 1),
            None => timestamp_hns.max(0),
        };
        let dur = duration_hns.unwrap_or(self.default_frame_duration_hns).max(1);

        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, cropped_tex, 0, false)?;
            let buf_2d: IMF2DBuffer = buffer.cast()?;
            let len = buf_2d.GetContiguousLength()?;
            buffer.SetCurrentLength(len)?;

            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(ts)?;
            sample.SetSampleDuration(dur)?;

            self.writer.WriteSample(self.stream_index, &sample)?;
        }

        self.last_timestamp_hns = Some(ts);
        self.written_samples += 1;
        Ok(())
    }

    /// 将 48kHz 立体声 16-bit PCM 样本写入 MP4 AAC 音轨（R03）。
    pub fn push_audio_pcm_i16(&mut self, pcm: &[i16]) -> Result<(), RecordError> {
        let Some(audio_idx) = self.audio_stream_index else {
            return Ok(());
        };
        if pcm.is_empty() {
            return Ok(());
        }
        let written_hns = write_audio_pcm_sample(&self.writer, audio_idx, pcm, self.last_audio_ts_hns)?;
        self.last_audio_ts_hns = self.last_audio_ts_hns.saturating_add(written_hns);
        Ok(())
    }

    pub fn finalize(self) -> Result<(), RecordError> {
        unsafe {
            self.writer.Finalize()?;
            Ok(())
        }
    }
}

/// 供 R04 回放剪辑窗使用的 Media Foundation CPU 帧导出器（支持任意偶数裁边、倍速时间戳与 AAC 混音音轨）。
pub struct Mp4ExportSink {
    writer: IMFSinkWriter,
    video_stream: u32,
    audio_stream: Option<u32>,
    width: u32,
    height: u32,
    last_video_ts_hns: Option<i64>,
    last_audio_ts_hns: i64,
    written_video: u64,
}

impl Mp4ExportSink {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
        output_path: &Path,
        enable_audio: bool,
    ) -> Result<Self, RecordError> {
        let w = (width & !1).max(2);
        let h = (height & !1).max(2);
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let url = HSTRING::from(output_path.as_os_str());
        let (writer, video_stream, audio_stream, _fmt) = unsafe {
            build_sink_writer(
                &url,
                None,
                w,
                h,
                fps.max(1),
                bitrate_bps.max(400_000),
                false,
                enable_audio,
            )?
        };
        Ok(Self {
            writer,
            video_stream,
            audio_stream,
            width: w,
            height: h,
            last_video_ts_hns: None,
            last_audio_ts_hns: 0,
            written_video: 0,
        })
    }

    /// 将行优先 RGBA8 帧（已裁边）编码写入 MP4 视频轨（自动转为 MF RGB32 底部向上布局）。
    pub fn push_rgba_frame(
        &mut self,
        rgba: &[u8],
        timestamp_hns: i64,
        duration_hns: i64,
    ) -> Result<(), RecordError> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = w * 4;
        let total_bytes = row_bytes * h;
        if rgba.len() != total_bytes {
            return Err(RecordError::Capture("MP4 导出帧字节长度不匹配".into()));
        }
        let ts = match self.last_video_ts_hns {
            Some(prev) => timestamp_hns.max(prev + 1),
            None => timestamp_hns.max(0),
        };
        let dur = duration_hns.max(1);
        unsafe {
            let buffer = MFCreateMemoryBuffer(total_bytes as u32)?;
            let mut dst_ptr = std::ptr::null_mut();
            buffer.Lock(&mut dst_ptr, None, None)?;
            let dst = std::slice::from_raw_parts_mut(dst_ptr, total_bytes);
            // Media Foundation RGB32 默认 bottom-up BGRA32
            for y in 0..h {
                let src_row = &rgba[y * row_bytes..(y + 1) * row_bytes];
                let dst_y = h - 1 - y;
                let dst_row = &mut dst[dst_y * row_bytes..(dst_y + 1) * row_bytes];
                for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(total_bytes as u32)?;

            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(ts)?;
            sample.SetSampleDuration(dur)?;
            self.writer.WriteSample(self.video_stream, &sample)?;
        }
        self.last_video_ts_hns = Some(ts);
        self.written_video += 1;
        Ok(())
    }

    pub fn push_audio_pcm_i16(&mut self, pcm: &[i16]) -> Result<(), RecordError> {
        let Some(audio_idx) = self.audio_stream else {
            return Ok(());
        };
        if pcm.is_empty() {
            return Ok(());
        }
        // 分块（每次 100ms = 4800 帧立体声 = 9600 samples）写入避免超大单包
        let chunk_samples = (AUDIO_SAMPLE_RATE as usize / 10) * (AUDIO_CHANNELS as usize);
        for chunk in pcm.chunks(chunk_samples) {
            let dur = write_audio_pcm_sample(&self.writer, audio_idx, chunk, self.last_audio_ts_hns)?;
            self.last_audio_ts_hns = self.last_audio_ts_hns.saturating_add(dur);
        }
        Ok(())
    }

    pub fn finalize(self) -> Result<(), RecordError> {
        if self.written_video == 0 {
            return Err(RecordError::Capture("回放导出不包含任何有效视频帧".into()));
        }
        unsafe {
            self.writer.Finalize()?;
            Ok(())
        }
    }
}

unsafe fn add_aac_audio_stream(writer: &IMFSinkWriter) -> Result<u32, RecordError> {
    unsafe {
        let out_type = MFCreateMediaType()?;
        out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        out_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        out_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, u32::from(AUDIO_BITS_PER_SAMPLE))?;
        out_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)?;
        out_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, u32::from(AUDIO_CHANNELS))?;
        // 128 kbps AAC -> 16,000 bytes/sec
        out_type.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)?;
        let audio_idx = writer.AddStream(&out_type)?;

        let in_type = MFCreateMediaType()?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        in_type.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        in_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, u32::from(AUDIO_BITS_PER_SAMPLE))?;
        in_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)?;
        in_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, u32::from(AUDIO_CHANNELS))?;
        let block_align = u32::from(AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8));
        in_type.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)?;
        in_type.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            AUDIO_SAMPLE_RATE * block_align,
        )?;
        writer.SetInputMediaType(audio_idx, &in_type, None)?;
        Ok(audio_idx)
    }
}

fn write_audio_pcm_sample(
    writer: &IMFSinkWriter,
    audio_stream_index: u32,
    pcm: &[i16],
    timestamp_hns: i64,
) -> Result<i64, RecordError> {
    let channels = AUDIO_CHANNELS as usize;
    let frames = pcm.len() / channels;
    if frames == 0 {
        return Ok(0);
    }
    let byte_len = frames * channels * 2;
    let dur_hns = ((frames as i64) * 10_000_000) / (AUDIO_SAMPLE_RATE as i64);
    unsafe {
        let buffer = MFCreateMemoryBuffer(byte_len as u32)?;
        let mut dst_ptr = std::ptr::null_mut();
        buffer.Lock(&mut dst_ptr, None, None)?;
        let src_bytes = std::slice::from_raw_parts(pcm.as_ptr() as *const u8, byte_len);
        std::ptr::copy_nonoverlapping(src_bytes.as_ptr(), dst_ptr, byte_len);
        buffer.Unlock()?;
        buffer.SetCurrentLength(byte_len as u32)?;

        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(timestamp_hns)?;
        sample.SetSampleDuration(dur_hns.max(1))?;
        writer.WriteSample(audio_stream_index, &sample)?;
    }
    Ok(dur_hns.max(1))
}

unsafe fn build_sink_writer(
    url: &HSTRING,
    dxgi_mgr: Option<&IMFDXGIDeviceManager>,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_bps: u32,
    enable_hardware_transforms: bool,
    enable_audio: bool,
) -> Result<(IMFSinkWriter, u32, Option<u32>, Mp4InputFormat), RecordError> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 4)?;
        let attrs =
            attrs.ok_or_else(|| RecordError::Capture("MFCreateAttributes 返回空".into()))?;
        if let Some(mgr) = dxgi_mgr {
            attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, mgr)?;
        }
        attrs.SetUINT32(
            &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
            u32::from(enable_hardware_transforms),
        )?;
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;

        let writer = MFCreateSinkWriterFromURL(url, None, &attrs)?;

        let out_type = MFCreateMediaType()?;
        out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)?;
        out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        out_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        out_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        out_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        out_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_0_255.0 as u32)?;
        out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
        out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
        out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
        let stream_index = writer.AddStream(&out_type)?;

        let enc_params = build_h264_encoder_params(fps, bitrate_bps).ok();

        let input_format = match try_set_input_media_type(
            &writer,
            stream_index,
            &MFVideoFormat_RGB32,
            width,
            height,
            fps,
            enc_params.as_ref(),
        ) {
            Ok(()) => Mp4InputFormat::Rgb32,
            Err(rgb_err) => {
                tracing::info!(
                    %rgb_err,
                    enable_hardware_transforms,
                    "IMFSinkWriter 不接受 MFVideoFormat_RGB32，切换至 GPU ID3D11VideoProcessor -> MFVideoFormat_NV12 零拷贝路径"
                );
                try_set_input_media_type(
                    &writer,
                    stream_index,
                    &MFVideoFormat_NV12,
                    width,
                    height,
                    fps,
                    enc_params.as_ref(),
                )?;
                Mp4InputFormat::Nv12
            }
        };

        let audio_stream_index = if enable_audio {
            match add_aac_audio_stream(&writer) {
                Ok(idx) => Some(idx),
                Err(err) => {
                    tracing::warn!(%err, "初始化 MP4 AAC 音轨失败，回退为无声视频录制");
                    None
                }
            }
        } else {
            None
        };

        writer.BeginWriting()?;
        Ok((writer, stream_index, audio_stream_index, input_format))
    }
}

unsafe fn build_h264_encoder_params(
    fps: u32,
    bitrate_bps: u32,
) -> windows::core::Result<IMFAttributes> {
    unsafe {
        let mut enc: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut enc, 6)?;
        let enc = enc.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        // 质量优先 VBR（参考 OBS / Windows Screen Recorder 高清桌面录屏方案）：
        // 桌面文字锐利不发糊，复杂滚动自动给足码率，静止画面自动省体积。
        enc.SetUINT32(
            &CODECAPI_AVEncCommonRateControlMode,
            eAVEncCommonRateControlMode_Quality.0 as u32,
        )?;
        enc.SetUINT32(&CODECAPI_AVEncCommonQuality, 88)?;
        enc.SetUINT32(&CODECAPI_AVEncCommonQualityVsSpeed, 75)?;
        let max_bitrate = (u64::from(bitrate_bps) * 2).min(60_000_000) as u32;
        enc.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, max_bitrate)?;
        enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, (fps.max(1) * 2).clamp(10, 120))?;
        enc.SetUINT32(&CODECAPI_AVLowLatencyMode, 0)?;
        Ok(enc)
    }
}

unsafe fn try_set_input_media_type(
    writer: &IMFSinkWriter,
    stream_index: u32,
    subtype: &windows::core::GUID,
    width: u32,
    height: u32,
    fps: u32,
    enc_params: Option<&IMFAttributes>,
) -> windows::core::Result<()> {
    unsafe {
        let in_type = MFCreateMediaType()?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        in_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        in_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        in_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        in_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        in_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_0_255.0 as u32)?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
        in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
        match writer.SetInputMediaType(stream_index, &in_type, enc_params) {
            Ok(()) => Ok(()),
            Err(_) if enc_params.is_some() => {
                // 部分旧显卡驱动不支持部分 ICodecAPI 扩展参数，自动回退为标准 High Profile 码率模式。
                writer.SetInputMediaType(stream_index, &in_type, None)
            }
            Err(err) => Err(err),
        }
    }
}

#[inline]
fn pack_u64(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}
