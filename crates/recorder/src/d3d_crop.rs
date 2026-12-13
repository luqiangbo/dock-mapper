use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGISurface1;
use windows::Win32::Graphics::Gdi::HDC;
use windows::core::Interface;

use crate::{CropRect, RecordError};

const RING_LEN: usize = 3;

struct Nv12Converter {
    video_ctx: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    input_views: [ID3D11VideoProcessorInputView; RING_LEN],
    nv12_ring: [ID3D11Texture2D; RING_LEN],
    output_views: [ID3D11VideoProcessorOutputView; RING_LEN],
    frame_index: u32,
}

impl Nv12Converter {
    fn new(
        device: &ID3D11Device,
        bgra_ring: &[ID3D11Texture2D; RING_LEN],
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, RecordError> {
        unsafe {
            let video_device: ID3D11VideoDevice = device.cast()?;
            let ctx = device.GetImmediateContext()?;
            let video_ctx: ID3D11VideoContext = ctx.cast()?;

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: fps.max(1),
                    Denominator: 1,
                },
                InputWidth: width,
                InputHeight: height,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: fps.max(1),
                    Denominator: 1,
                },
                OutputWidth: width,
                OutputHeight: height,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };

            let enumerator = video_device.CreateVideoProcessorEnumerator(&content_desc)?;
            let processor = video_device.CreateVideoProcessor(&enumerator, 0)?;

            let make_nv12_tex = || -> Result<ID3D11Texture2D, RecordError> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut tex = None;
                device.CreateTexture2D(&desc, None, Some(&mut tex))?;
                tex.ok_or_else(|| RecordError::Capture("创建 NV12 环形纹理返回空".into()))
            };

            let nv12_ring = [make_nv12_tex()?, make_nv12_tex()?, make_nv12_tex()?];

            let make_input_view =
                |src: &ID3D11Texture2D| -> Result<ID3D11VideoProcessorInputView, RecordError> {
                    let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                        FourCC: 0,
                        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_VPIV {
                                MipSlice: 0,
                                ArraySlice: 0,
                            },
                        },
                    };
                    let resource: ID3D11Resource = src.cast()?;
                    let mut view = None;
                    video_device.CreateVideoProcessorInputView(
                        &resource,
                        &enumerator,
                        &desc,
                        Some(&mut view),
                    )?;
                    view.ok_or_else(|| RecordError::Capture("创建 VideoProcessorInputView 返回空".into()))
                };

            let make_output_view =
                |dst: &ID3D11Texture2D| -> Result<ID3D11VideoProcessorOutputView, RecordError> {
                    let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                        },
                    };
                    let resource: ID3D11Resource = dst.cast()?;
                    let mut view = None;
                    video_device.CreateVideoProcessorOutputView(
                        &resource,
                        &enumerator,
                        &desc,
                        Some(&mut view),
                    )?;
                    view.ok_or_else(|| {
                        RecordError::Capture("创建 VideoProcessorOutputView 返回空".into())
                    })
                };

            let input_views = [
                make_input_view(&bgra_ring[0])?,
                make_input_view(&bgra_ring[1])?,
                make_input_view(&bgra_ring[2])?,
            ];
            let output_views = [
                make_output_view(&nv12_ring[0])?,
                make_output_view(&nv12_ring[1])?,
                make_output_view(&nv12_ring[2])?,
            ];

            Ok(Self {
                video_ctx,
                processor,
                input_views,
                nv12_ring,
                output_views,
                frame_index: 0,
            })
        }
    }

    fn convert_slot(&mut self, slot: usize) -> Result<&ID3D11Texture2D, RecordError> {
        unsafe {
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: ManuallyDrop::new(Some(self.input_views[slot].clone())),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };

            let blt_result = self.video_ctx.VideoProcessorBlt(
                &self.processor,
                &self.output_views[slot],
                self.frame_index,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            blt_result?;
            self.frame_index = self.frame_index.wrapping_add(1);
        }
        Ok(&self.nv12_ring[slot])
    }

    fn texture_at(&self, slot: usize) -> &ID3D11Texture2D {
        &self.nv12_ring[slot]
    }
}

struct MappedGuard<'a> {
    ctx: &'a ID3D11DeviceContext,
    staging: &'a ID3D11Texture2D,
}

impl Drop for MappedGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.ctx.Unmap(self.staging, 0);
        }
    }
}

/// 管理选区 GPU 裁剪：
/// - MP4 模式使用 3 块 `D3D11_USAGE_DEFAULT` 纹理轮转，避免覆盖异步硬编中的纹理；
///   若驱动要求 `MFVideoFormat_NV12`，则在显存内用 `ID3D11VideoProcessor` 转为 3 块 NV12 环形纹理。
/// - WebP 模式仅把选区拷进小尺寸 `D3D11_USAGE_STAGING` 纹理回读 CPU，绝不整屏拷贝。
pub struct D3dCropPipeline {
    rect: CropRect,
    gpu_ring: [ID3D11Texture2D; RING_LEN],
    ring_idx: usize,
    last_slot: Option<usize>,
    staging: Option<ID3D11Texture2D>,
    nv12: Option<Nv12Converter>,
}

impl D3dCropPipeline {
    pub fn new(
        device: &ID3D11Device,
        rect: CropRect,
        need_cpu_readback: bool,
        gdi_compatible_gpu_ring: bool,
    ) -> Result<Self, RecordError> {
        let rect = rect.aligned_even();
        let make_ring_with_flags = |misc_flags: u32| -> Result<[ID3D11Texture2D; RING_LEN], RecordError> {
            let make_default = || -> Result<ID3D11Texture2D, RecordError> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: rect.width,
                    Height: rect.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: misc_flags,
                };
                let mut tex = None;
                unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
                tex.ok_or_else(|| RecordError::Capture("创建 GPU 环形裁剪纹理返回空".into()))
            };
            Ok([make_default()?, make_default()?, make_default()?])
        };

        let gpu_ring = if gdi_compatible_gpu_ring {
            match make_ring_with_flags(D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32) {
                Ok(ring) => ring,
                Err(err) => {
                    tracing::warn!(
                        %err,
                        "创建 GDI 兼容 GPU 纹理失败，回退为普通 DEFAULT 纹理（将跳过 MP4 光标叠加）"
                    );
                    make_ring_with_flags(0)?
                }
            }
        } else {
            make_ring_with_flags(0)?
        };

        let staging = if need_cpu_readback {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: rect.width,
                Height: rect.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            Some(tex.ok_or_else(|| RecordError::Capture("创建 Staging 纹理返回空".into()))?)
        } else {
            None
        };

        Ok(Self {
            rect,
            gpu_ring,
            ring_idx: 0,
            last_slot: None,
            staging,
            nv12: None,
        })
    }

    pub fn rect(&self) -> CropRect {
        self.rect
    }

    /// 启用显存内 `ID3D11VideoProcessor` BGRA -> NV12 零拷贝转换。
    pub fn enable_nv12_converter(
        &mut self,
        device: &ID3D11Device,
        fps: u32,
    ) -> Result<(), RecordError> {
        if self.nv12.is_none() {
            self.nv12 = Some(Nv12Converter::new(
                device,
                &self.gpu_ring,
                self.rect.width,
                self.rect.height,
                fps,
            )?);
        }
        Ok(())
    }

    /// 显存内裁剪到下一块环形纹理，供 MP4 零拷贝提交（BGRA / RGB32）。
    pub fn crop_to_gpu_texture(
        &mut self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
    ) -> &ID3D11Texture2D {
        let slot = self.crop_into_next_slot(ctx, desktop_tex);
        &self.gpu_ring[slot]
    }

    /// 显存内裁剪到下一块环形纹理，允许在 GPU 纹理上通过 GDI DC 叠加光标（不回读 CPU），
    /// 并按需走 `ID3D11VideoProcessor` 转为 NV12。
    pub fn crop_for_mp4<F>(
        &mut self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
        use_nv12: bool,
        draw_gdi_overlay: Option<F>,
    ) -> Result<&ID3D11Texture2D, RecordError>
    where
        F: FnOnce(HDC),
    {
        let slot = self.crop_into_next_slot(ctx, desktop_tex);

        if let Some(draw_fn) = draw_gdi_overlay {
            if let Ok(surface1) = self.gpu_ring[slot].cast::<IDXGISurface1>() {
                unsafe {
                    if let Ok(hdc) = surface1.GetDC(false) {
                        draw_fn(hdc);
                        if let Err(err) = surface1.ReleaseDC(None) {
                            tracing::warn!(%err, "ReleaseDC 失败");
                        }
                    }
                }
            }
        }

        if use_nv12 {
            let nv12 = self
                .nv12
                .as_mut()
                .ok_or_else(|| RecordError::Capture("NV12 转换器未初始化".into()))?;
            nv12.convert_slot(slot)
        } else {
            Ok(&self.gpu_ring[slot])
        }
    }

    /// 静止桌面首帧兜底：把仅选区尺寸的 BGRA 帧上传到下一块 GPU 环形纹理并按需转为 NV12。
    pub fn upload_seed_bgra_for_mp4<F>(
        &mut self,
        ctx: &ID3D11DeviceContext,
        bgra: &[u8],
        use_nv12: bool,
        draw_gdi_overlay: Option<F>,
    ) -> Result<&ID3D11Texture2D, RecordError>
    where
        F: FnOnce(HDC),
    {
        let row_pitch = self.rect.width.saturating_mul(4);
        let expected = (row_pitch as usize).saturating_mul(self.rect.height as usize);
        if bgra.len() < expected {
            return Err(RecordError::Capture(format!(
                "首帧 BGRA 尺寸不足: len={}, expected={expected}",
                bgra.len()
            )));
        }
        let slot = self.ring_idx;
        self.ring_idx = (self.ring_idx + 1) % RING_LEN;
        self.last_slot = Some(slot);
        unsafe {
            ctx.UpdateSubresource(
                &self.gpu_ring[slot],
                0,
                None,
                bgra.as_ptr().cast(),
                row_pitch,
                0,
            );
        }
        if let Some(draw_fn) = draw_gdi_overlay {
            if let Ok(surface1) = self.gpu_ring[slot].cast::<IDXGISurface1>() {
                unsafe {
                    if let Ok(hdc) = surface1.GetDC(false) {
                        draw_fn(hdc);
                        if let Err(err) = surface1.ReleaseDC(None) {
                            tracing::warn!(%err, "ReleaseDC 失败");
                        }
                    }
                }
            }
        }
        if use_nv12 {
            let nv12 = self
                .nv12
                .as_mut()
                .ok_or_else(|| RecordError::Capture("NV12 转换器未初始化".into()))?;
            nv12.convert_slot(slot)
        } else {
            Ok(&self.gpu_ring[slot])
        }
    }

    /// 画面静止超时时复用上一帧已裁剪的 GPU 纹理（零拷贝）。
    pub fn last_mp4_texture(&self, use_nv12: bool) -> Option<&ID3D11Texture2D> {
        let slot = self.last_slot?;
        if use_nv12 {
            self.nv12.as_ref().map(|c| c.texture_at(slot))
        } else {
            Some(&self.gpu_ring[slot])
        }
    }

    /// 仅把选区裁剪进小 Staging 纹理并 Map 给回调函数消费（WebP 专用）。
    pub fn crop_and_read_bgra<F>(
        &self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
        mut on_mapped: F,
    ) -> Result<(), RecordError>
    where
        F: FnMut(&[u8], usize) -> Result<(), RecordError>,
    {
        let staging = self
            .staging
            .as_ref()
            .ok_or_else(|| RecordError::Capture("staging 纹理未初始化".into()))?;

        let src_box = self.src_box();

        unsafe {
            ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, desktop_tex, 0, Some(&src_box));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let _unmap_guard = MappedGuard { ctx, staging };

            let row_pitch = mapped.RowPitch as usize;
            let total = row_pitch * (self.rect.height as usize);
            let slice = std::slice::from_raw_parts(mapped.pData as *const u8, total);
            on_mapped(slice, row_pitch)
        }
    }

    fn crop_into_next_slot(
        &mut self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
    ) -> usize {
        let slot = self.ring_idx;
        self.ring_idx = (self.ring_idx + 1) % RING_LEN;
        self.last_slot = Some(slot);

        let src_box = self.src_box();
        unsafe {
            ctx.CopySubresourceRegion(
                &self.gpu_ring[slot],
                0,
                0,
                0,
                0,
                desktop_tex,
                0,
                Some(&src_box),
            );
        }
        slot
    }

    fn src_box(&self) -> D3D11_BOX {
        D3D11_BOX {
            left: self.rect.x,
            top: self.rect.y,
            front: 0,
            right: self.rect.x + self.rect.width,
            bottom: self.rect.y + self.rect.height,
            back: 1,
        }
    }
}
