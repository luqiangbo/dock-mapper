use std::path::Path;

use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{HSTRING, Interface};

use crate::RecordError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp4InputFormat {
    Rgb32,
    Nv12,
}

pub struct Mp4HardwareSink {
    writer: IMFSinkWriter,
    stream_index: u32,
    default_frame_duration_hns: i64,
    input_format: Mp4InputFormat,
    last_timestamp_hns: Option<i64>,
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
        if let Some(parent) = output_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        unsafe {
            let mt: ID3D10Multithread = d3d_device.cast()?;
            // 返回先前多线程保护状态，非错误码。
            let _prev_mt_protected = mt.SetMultithreadProtected(true);

            let mut reset_token = 0u32;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr)?;
            let dxgi_mgr =
                dxgi_mgr.ok_or_else(|| RecordError::Capture("MFCreateDXGIDeviceManager 返回空".into()))?;
            dxgi_mgr.ResetDevice(d3d_device, reset_token)?;

            let url = HSTRING::from(output_path.as_os_str());
            let (writer, stream_index, input_format) = match build_sink_writer(
                &url,
                &dxgi_mgr,
                width,
                height,
                fps.max(1),
                bitrate_bps.max(250_000),
                true,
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
                        &dxgi_mgr,
                        width,
                        height,
                        fps.max(1),
                        bitrate_bps.max(250_000),
                        false,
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
                default_frame_duration_hns: 10_000_000 / (fps.max(1) as i64),
                input_format,
                last_timestamp_hns: None,
                written_samples: 0,
            })
        }
    }

    pub fn input_format(&self) -> Mp4InputFormat {
        self.input_format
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
            // MFCreateDXGISurfaceBuffer 要求 riid 为 ID3D11Texture2D::IID（传 IDXGISurface::IID 会返回 E_INVALIDARG）。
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

    pub fn finalize(self) -> Result<(), RecordError> {
        unsafe {
            self.writer.Finalize()?;
            Ok(())
        }
    }
}

unsafe fn build_sink_writer(
    url: &HSTRING,
    dxgi_mgr: &IMFDXGIDeviceManager,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_bps: u32,
    enable_hardware_transforms: bool,
) -> Result<(IMFSinkWriter, u32, Mp4InputFormat), RecordError> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 4)?;
        let attrs =
            attrs.ok_or_else(|| RecordError::Capture("MFCreateAttributes 返回空".into()))?;
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, dxgi_mgr)?;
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
        out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)?;
        out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
        out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
        out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
        let stream_index = writer.AddStream(&out_type)?;

        let input_format = match try_set_input_media_type(
            &writer,
            stream_index,
            &MFVideoFormat_RGB32,
            width,
            height,
            fps,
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
                )?;
                Mp4InputFormat::Nv12
            }
        };

        writer.BeginWriting()?;
        Ok((writer, stream_index, input_format))
    }
}

unsafe fn try_set_input_media_type(
    writer: &IMFSinkWriter,
    stream_index: u32,
    subtype: &windows::core::GUID,
    width: u32,
    height: u32,
    fps: u32,
) -> windows::core::Result<()> {
    unsafe {
        let in_type = MFCreateMediaType()?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        in_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
        in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
        writer.SetInputMediaType(stream_index, &in_type, None)
    }
}

#[inline]
fn pack_u64(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}
