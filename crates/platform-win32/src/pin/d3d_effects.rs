//! D3D11 Compute Shader (`cs_5_0`) 融合像素管线。
//!
//! 将贴图的 4 个全帧 4K 遍历合并为单次 GPU Dispatch：
//! 1. 反色 / 亮度（`PinImageEffects`）；
//! 2. BT.601 整数灰度；
//! 3. 透明棋盘格合成（可选）；
//! 4. RGBA -> BGRA 通道交换（直出 Win32 DIB 字节序）。
//!
//! 零新增 Cargo 依赖：运行时通过 `d3dcompiler_47.dll` 动态编译 HLSL。

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_SRV_DIMENSION_BUFFEREX, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BUFFER_DESC, D3D11_BUFFER_UAV, D3D11_BUFFEREX_SRV, D3D11_BUFFEREX_SRV_FLAG_RAW,
    D3D11_BUFFER_UAV_FLAG_RAW, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_UAV_DIMENSION_BUFFER,
    D3D11_UNORDERED_ACCESS_VIEW_DESC, D3D11_UNORDERED_ACCESS_VIEW_DESC_0, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Buffer,
    ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::PCSTR;

use crate::pin::pin_effects::PinImageEffects;

const HLSL_FUSED_EFFECTS: &str = r#"
cbuffer EffectParams : register(b0) {
    uint width;
    uint height;
    uint pixel_count;
    uint flags; // bit0=grayscale, bit1=invert, bit2=checkerboard
    float brightness;
    uint pad0;
    uint pad1;
    uint pad2;
};

ByteAddressBuffer src_buf : register(t0);
RWByteAddressBuffer dst_buf : register(u0);

[numthreads(256, 1, 1)]
void main(uint3 dtid : SV_DispatchThreadID) {
    uint idx = dtid.x;
    if (idx >= pixel_count) return;

    uint packed = src_buf.Load(idx << 2);
    uint r = packed & 0xFF;
    uint g = (packed >> 8) & 0xFF;
    uint b = (packed >> 16) & 0xFF;
    uint a = (packed >> 24) & 0xFF;

    if ((flags & 1u) != 0u) {
        uint luma = (77u * r + 150u * g + 29u * b + 128u) >> 8;
        r = luma;
        g = luma;
        b = luma;
    }
    if ((flags & 2u) != 0u) {
        r = 255u - r;
        g = 255u - g;
        b = 255u - b;
    }
    if (brightness != 1.0f) {
        r = (uint)clamp(round((float)r * brightness), 0.0f, 255.0f);
        g = (uint)clamp(round((float)g * brightness), 0.0f, 255.0f);
        b = (uint)clamp(round((float)b * brightness), 0.0f, 255.0f);
    }

    if ((flags & 4u) != 0u && a < 255u) {
        uint y = idx / width;
        uint x = idx - y * width;
        uint cell = ((x >> 3) + (y >> 3)) & 1u;
        uint bg = (cell == 0u) ? 242u : 208u;
        uint inv_a = 255u - a;
        r = (r * a + bg * inv_a + 127u) / 255u;
        g = (g * a + bg * inv_a + 127u) / 255u;
        b = (b * a + bg * inv_a + 127u) / 255u;
        a = 255u;
    }

    // 直接输出 BGRA 字节序供 Win32 DIB / UpdateLayeredWindow 使用
    uint out_bgra = b | (g << 8) | (r << 16) | (a << 24);
    dst_buf.Store(idx << 2, out_bgra);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct EffectParams {
    width: u32,
    height: u32,
    pixel_count: u32,
    flags: u32,
    brightness: f32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

type D3DCompileFn = unsafe extern "system" fn(
    p_src_data: *const c_void,
    src_data_size: usize,
    p_source_name: *const u8,
    p_defines: *const c_void,
    p_include: *const c_void,
    p_entrypoint: *const u8,
    p_target: *const u8,
    flags1: u32,
    flags2: u32,
    pp_code: *mut Option<ID3DBlob>,
    pp_error_msgs: *mut Option<ID3DBlob>,
) -> windows::core::HRESULT;

fn compile_compute_shader_bytecode() -> Result<Vec<u8>, String> {
    let dll_name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
    let module = unsafe { LoadLibraryW(windows::core::PCWSTR(dll_name.as_ptr())) }
        .map_err(|e| format!("无法加载 d3dcompiler_47.dll：{e}"))?;
    let proc = unsafe { GetProcAddress(module, PCSTR(c"D3DCompile".as_ptr().cast())) }
        .ok_or_else(|| "d3dcompiler_47.dll 缺少 D3DCompile 导出".to_string())?;
    let d3d_compile: D3DCompileFn = unsafe { std::mem::transmute(proc) };

    let mut code_blob: Option<ID3DBlob> = None;
    let mut err_blob: Option<ID3DBlob> = None;
    // D3DCOMPILE_OPTIMIZATION_LEVEL3 = 1 << 15
    let hr = unsafe {
        d3d_compile(
            HLSL_FUSED_EFFECTS.as_ptr().cast(),
            HLSL_FUSED_EFFECTS.len(),
            null(),
            null(),
            null(),
            c"main".as_ptr().cast(),
            c"cs_5_0".as_ptr().cast(),
            1 << 15,
            0,
            &mut code_blob,
            &mut err_blob,
        )
    };
    if hr.is_err() {
        let detail = err_blob
            .as_ref()
            .map(|b| unsafe {
                let slice = std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                );
                String::from_utf8_lossy(slice).trim().to_string()
            })
            .unwrap_or_else(|| format!("HRESULT {hr:?}"));
        return Err(format!("HLSL cs_5_0 编译失败：{detail}"));
    }
    let blob = code_blob.ok_or_else(|| "D3DCompile 返回空字节码".to_string())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
            .to_vec()
    };
    Ok(bytes)
}

/// 可复用的 D3D11 Compute Shader 贴图处理器（缓存设备、着色器与常驻显存缓冲）。
pub struct D3dEffectsProcessor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shader: ID3D11ComputeShader,
    params_buf: ID3D11Buffer,
    src_buf: Option<ID3D11Buffer>,
    src_srv: Option<ID3D11ShaderResourceView>,
    dst_buf: Option<ID3D11Buffer>,
    dst_uav: Option<ID3D11UnorderedAccessView>,
    staging_buf: Option<ID3D11Buffer>,
    capacity_bytes: usize,
}

impl D3dEffectsProcessor {
    pub fn try_new() -> Result<Self, String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let feature_levels = [D3D_FEATURE_LEVEL_11_0];
        let mut achieved = D3D_FEATURE_LEVEL_11_0;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE(null_mut()),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut achieved),
                Some(&mut context),
            )
            .map_err(|e| format!("创建 D3D11 硬件设备失败：{e}"))?;
        }
        let device = device.ok_or_else(|| "D3D11CreateDevice 未返回设备".to_string())?;
        let context = context.ok_or_else(|| "D3D11CreateDevice 未返回上下文".to_string())?;

        let bytecode = compile_compute_shader_bytecode()?;
        let mut shader: Option<ID3D11ComputeShader> = None;
        unsafe {
            device
                .CreateComputeShader(&bytecode, None, Some(&mut shader))
                .map_err(|e| format!("创建 Compute Shader 失败：{e}"))?;
        }
        let shader = shader.ok_or_else(|| "CreateComputeShader 返回空对象".to_string())?;

        let params_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<EffectParams>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut params_buf: Option<ID3D11Buffer> = None;
        unsafe {
            device
                .CreateBuffer(&params_desc, None, Some(&mut params_buf))
                .map_err(|e| format!("创建常量缓冲区失败：{e}"))?;
        }
        let params_buf = params_buf.ok_or_else(|| "常量缓冲区为空".to_string())?;

        Ok(Self {
            device,
            context,
            shader,
            params_buf,
            src_buf: None,
            src_srv: None,
            dst_buf: None,
            dst_uav: None,
            staging_buf: None,
            capacity_bytes: 0,
        })
    }

    fn ensure_capacity(&mut self, byte_len: usize) -> Result<(), String> {
        if self.capacity_bytes >= byte_len && self.src_srv.is_some() && self.dst_uav.is_some() {
            return Ok(());
        }
        let alloc_bytes = byte_len.max(4096).next_multiple_of(4096);
        let elem_count = (alloc_bytes / 4) as u32;

        let src_desc = D3D11_BUFFER_DESC {
            ByteWidth: alloc_bytes as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: windows::Win32::Graphics::Direct3D11::D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
            ..Default::default()
        };
        let mut src_buf: Option<ID3D11Buffer> = None;
        unsafe {
            self.device
                .CreateBuffer(&src_desc, None, Some(&mut src_buf))
                .map_err(|e| format!("创建 GPU 输入缓冲失败：{e}"))?;
        }
        let src_buf = src_buf.ok_or_else(|| "GPU 输入缓冲为空".to_string())?;

        let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D_SRV_DIMENSION_BUFFEREX,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                BufferEx: D3D11_BUFFEREX_SRV {
                    FirstElement: 0,
                    NumElements: elem_count,
                    Flags: D3D11_BUFFEREX_SRV_FLAG_RAW.0 as u32,
                },
            },
        };
        let mut src_srv: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            self.device
                .CreateShaderResourceView(&src_buf, Some(&srv_desc), Some(&mut src_srv))
                .map_err(|e| format!("创建 SRV 失败：{e}"))?;
        }
        let src_srv = src_srv.ok_or_else(|| "SRV 为空".to_string())?;

        let dst_desc = D3D11_BUFFER_DESC {
            ByteWidth: alloc_bytes as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            MiscFlags: windows::Win32::Graphics::Direct3D11::D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
            ..Default::default()
        };
        let mut dst_buf: Option<ID3D11Buffer> = None;
        unsafe {
            self.device
                .CreateBuffer(&dst_desc, None, Some(&mut dst_buf))
                .map_err(|e| format!("创建 GPU 输出缓冲失败：{e}"))?;
        }
        let dst_buf = dst_buf.ok_or_else(|| "GPU 输出缓冲为空".to_string())?;

        let uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
            Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D11_BUFFER_UAV {
                    FirstElement: 0,
                    NumElements: elem_count,
                    Flags: D3D11_BUFFER_UAV_FLAG_RAW.0 as u32,
                },
            },
        };
        let mut dst_uav: Option<ID3D11UnorderedAccessView> = None;
        unsafe {
            self.device
                .CreateUnorderedAccessView(&dst_buf, Some(&uav_desc), Some(&mut dst_uav))
                .map_err(|e| format!("创建 UAV 失败：{e}"))?;
        }
        let dst_uav = dst_uav.ok_or_else(|| "UAV 为空".to_string())?;

        let staging_desc = D3D11_BUFFER_DESC {
            ByteWidth: alloc_bytes as u32,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging_buf: Option<ID3D11Buffer> = None;
        unsafe {
            self.device
                .CreateBuffer(&staging_desc, None, Some(&mut staging_buf))
                .map_err(|e| format!("创建 Staging 回读缓冲失败：{e}"))?;
        }
        let staging_buf = staging_buf.ok_or_else(|| "Staging 缓冲为空".to_string())?;

        self.src_buf = Some(src_buf);
        self.src_srv = Some(src_srv);
        self.dst_buf = Some(dst_buf);
        self.dst_uav = Some(dst_uav);
        self.staging_buf = Some(staging_buf);
        self.capacity_bytes = alloc_bytes;
        Ok(())
    }

    fn update_params(
        &self,
        width: u32,
        height: u32,
        effects: PinImageEffects,
        checkerboard: bool,
    ) -> Result<u32, String> {
        let pixel_count = width.saturating_mul(height);
        let mut flags = 0u32;
        if effects.grayscale {
            flags |= 1;
        }
        if effects.invert {
            flags |= 2;
        }
        if checkerboard {
            flags |= 4;
        }
        let brightness = if effects.brightness_step != 0 {
            (1.0 + f32::from(effects.brightness_step) * 0.1).clamp(0.4, 1.8)
        } else {
            1.0
        };
        let params = EffectParams {
            width,
            height,
            pixel_count,
            flags,
            brightness,
            pad0: 0,
            pad1: 0,
            pad2: 0,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.params_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .map_err(|e| format!("映射常量缓冲失败：{e}"))?;
            std::ptr::copy_nonoverlapping(&params, mapped.pData as *mut EffectParams, 1);
            self.context.Unmap(&self.params_buf, 0);
        }
        Ok(pixel_count)
    }

    fn dispatch(&self, pixel_count: u32) {
        let srvs = [self.src_srv.clone()];
        let uavs = [self.dst_uav.clone()];
        let cbufs = [Some(self.params_buf.clone())];
        let groups = pixel_count.div_ceil(256);
        unsafe {
            self.context.CSSetShader(&self.shader, None);
            self.context.CSSetConstantBuffers(0, Some(&cbufs));
            self.context.CSSetShaderResources(0, Some(&srvs));
            self.context.CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            self.context.Dispatch(groups, 1, 1);
            // 解绑避免读写冲突警告
            let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let empty_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            self.context.CSSetShaderResources(0, Some(&empty_srv));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(empty_uav.as_ptr()), None);
        }
    }

    /// 端到端执行：上传 RGBA8 -> GPU 融合滤镜/棋盘格/BGRA -> 回读 BGRA8。
    pub fn process_rgba_to_bgra(
        &mut self,
        src_rgba: &[u8],
        width: u32,
        height: u32,
        effects: PinImageEffects,
        checkerboard: bool,
        dst_bgra: &mut [u8],
    ) -> Result<(), String> {
        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "图像尺寸溢出".to_string())?;
        if src_rgba.len() != byte_len || dst_bgra.len() != byte_len {
            return Err("输入/输出缓冲区字节长度与尺寸不匹配".to_string());
        }
        if byte_len == 0 {
            return Ok(());
        }

        self.ensure_capacity(byte_len)?;
        let pixel_count = self.update_params(width, height, effects, checkerboard)?;

        let src_buf = self.src_buf.as_ref().expect("ensured");
        let dst_buf = self.dst_buf.as_ref().expect("ensured");
        let staging_buf = self.staging_buf.as_ref().expect("ensured");

        // 1. CPU -> GPU 上传
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(src_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .map_err(|e| format!("映射 GPU 输入缓冲失败：{e}"))?;
            std::ptr::copy_nonoverlapping(src_rgba.as_ptr(), mapped.pData as *mut u8, byte_len);
            self.context.Unmap(src_buf, 0);
        }

        // 2. 单次融合 Compute Shader Dispatch
        self.dispatch(pixel_count);

        // 3. GPU -> Staging -> CPU 回读
        unsafe {
            self.context.CopyResource(staging_buf, dst_buf);
            let mut out_mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging_buf, 0, D3D11_MAP_READ, 0, Some(&mut out_mapped))
                .map_err(|e| format!("映射 Staging 缓冲失败：{e}"))?;
            std::ptr::copy_nonoverlapping(
                out_mapped.pData as *const u8,
                dst_bgra.as_mut_ptr(),
                byte_len,
            );
            self.context.Unmap(staging_buf, 0);
        }
        Ok(())
    }

    /// 创建常驻显存输入缓冲并上传一次（供 GPU-resident 基准与未来 DirectComposition 复用）。
    #[cfg(test)]
    fn upload_static_source(&mut self, src_rgba: &[u8]) -> Result<(), String> {
        let byte_len = src_rgba.len();
        self.ensure_capacity(byte_len)?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: byte_len as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            MiscFlags: windows::Win32::Graphics::Direct3D11::D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
            ..Default::default()
        };
        let init = windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA {
            pSysMem: src_rgba.as_ptr().cast(),
            ..Default::default()
        };
        let mut buf: Option<ID3D11Buffer> = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&init), Some(&mut buf))
                .map_err(|e| format!("创建常驻 SRV 缓冲失败：{e}"))?;
        }
        let buf = buf.ok_or_else(|| "常驻 SRV 缓冲为空".to_string())?;
        let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D_SRV_DIMENSION_BUFFEREX,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                BufferEx: D3D11_BUFFEREX_SRV {
                    FirstElement: 0,
                    NumElements: (byte_len / 4) as u32,
                    Flags: D3D11_BUFFEREX_SRV_FLAG_RAW.0 as u32,
                },
            },
        };
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            self.device
                .CreateShaderResourceView(&buf, Some(&srv_desc), Some(&mut srv))
                .map_err(|e| format!("创建常驻 SRV 失败：{e}"))?;
        }
        self.src_buf = Some(buf);
        self.src_srv = srv;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::pin_effects::{TransparentBgMode, apply_image_effects, composite_transparent_background};
    use image::RgbaImage;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP,
        D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Query,
    };

    #[test]
    fn d3d11_compute_shader_matches_cpu_effects_and_bgra_swap() {
        let Ok(mut gpu) = D3dEffectsProcessor::try_new() else {
            eprintln!("skipping D3D11 compute test: hardware device or d3dcompiler unavailable");
            return;
        };
        let (w, h) = (37u32, 19u32);
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let a = if (x + y) % 3 == 0 { 128 } else { 255 };
                img.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        ((x * 17 + y * 5) & 0xFF) as u8,
                        ((y * 23 + x * 3) & 0xFF) as u8,
                        ((x * 11 ^ y * 19) & 0xFF) as u8,
                        a,
                    ]),
                );
            }
        }
        let effects = PinImageEffects {
            grayscale: true,
            invert: true,
            brightness_step: 2,
        };
        let cpu_eff = apply_image_effects(&img, effects);
        let cpu_comp = composite_transparent_background(&cpu_eff, true, TransparentBgMode::Checkerboard);
        let mut got_bgra = vec![0u8; (w * h * 4) as usize];
        gpu.process_rgba_to_bgra(img.as_raw(), w, h, effects, true, &mut got_bgra)
            .expect("d3d11 dispatch");

        // 允许 ±1 量化误差（GPU float round vs CPU LUT）
        for (i, (c, g)) in cpu_comp
            .as_raw()
            .chunks_exact(4)
            .zip(got_bgra.chunks_exact(4))
            .enumerate()
        {
            assert!(
                (c[2] as i32 - g[0] as i32).abs() <= 1
                    && (c[1] as i32 - g[1] as i32).abs() <= 1
                    && (c[0] as i32 - g[2] as i32).abs() <= 1
                    && c[3] == g[3],
                "pixel {i} mismatch: cpu_rgba={c:?} gpu_bgra={g:?}"
            );
        }
    }

    #[test]
    #[ignore = "release GPU benchmark"]
    fn bench_delusional_d3d11_compute_4k() {
        let mut gpu = D3dEffectsProcessor::try_new().expect("D3D11 hardware device required");
        let (w, h) = (3840u32, 2160u32);
        let len = (w * h * 4) as usize;
        let src: Vec<u8> = (0..len).map(|i| ((i * 29 + 7) & 0xFF) as u8).collect();
        let src_img = RgbaImage::from_raw(w, h, src.clone()).unwrap();
        let mut dst_bgra = vec![0u8; len];
        let effects = PinImageEffects {
            grayscale: true,
            invert: true,
            brightness_step: 2,
        };

        // 1. CPU AVX2/LUT/MT 融合基线（effects + composite + rgba->bgra）
        let t_cpu = std::time::Instant::now();
        let cpu_iters = 5u32;
        for _ in 0..cpu_iters {
            let eff = apply_image_effects(&src_img, effects);
            let comp = composite_transparent_background(&eff, true, TransparentBgMode::Checkerboard);
            crate::pin::native_pin::rgba_to_bgra_fast(comp.as_raw(), &mut dst_bgra);
            std::hint::black_box(dst_bgra[0]);
        }
        let cpu_ms = t_cpu.elapsed().as_secs_f64() * 1000.0 / f64::from(cpu_iters);

        // 2. D3D11 端到端（PCIe 上传 + CS Dispatch + Staging 回读）
        gpu.process_rgba_to_bgra(&src, w, h, effects, true, &mut dst_bgra)
            .expect("warmup");
        let e2e_iters = 5u32;
        let t_e2e = std::time::Instant::now();
        for _ in 0..e2e_iters {
            gpu.process_rgba_to_bgra(&src, w, h, effects, true, &mut dst_bgra)
                .expect("e2e");
            std::hint::black_box(dst_bgra[0]);
        }
        let e2e_ms = t_e2e.elapsed().as_secs_f64() * 1000.0 / f64::from(e2e_iters);

        // 3. D3D11 纯显存驻留（GPU Timestamp Query 实测纯 CS Kernel 耗时）
        gpu.upload_static_source(&src).expect("static upload");
        let pixel_count = gpu.update_params(w, h, effects, true).expect("params");
        let mut q_disjoint: Option<ID3D11Query> = None;
        let mut q_start: Option<ID3D11Query> = None;
        let mut q_end: Option<ID3D11Query> = None;
        unsafe {
            gpu.device
                .CreateQuery(
                    &D3D11_QUERY_DESC {
                        Query: D3D11_QUERY_TIMESTAMP_DISJOINT,
                        MiscFlags: 0,
                    },
                    Some(&mut q_disjoint),
                )
                .unwrap();
            gpu.device
                .CreateQuery(
                    &D3D11_QUERY_DESC {
                        Query: D3D11_QUERY_TIMESTAMP,
                        MiscFlags: 0,
                    },
                    Some(&mut q_start),
                )
                .unwrap();
            gpu.device
                .CreateQuery(
                    &D3D11_QUERY_DESC {
                        Query: D3D11_QUERY_TIMESTAMP,
                        MiscFlags: 0,
                    },
                    Some(&mut q_end),
                )
                .unwrap();
        }
        let qd = q_disjoint.unwrap();
        let qs = q_start.unwrap();
        let qe = q_end.unwrap();
        let gpu_iters = 20u32;
        unsafe {
            gpu.context.Begin(&qd);
            gpu.context.End(&qs);
            for _ in 0..gpu_iters {
                gpu.dispatch(pixel_count);
            }
            gpu.context.End(&qe);
            gpu.context.End(&qd);
            gpu.context.Flush();
        }
        let mut disjoint = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let mut ts0 = u64::MAX;
        let mut ts1 = u64::MAX;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        unsafe {
            while std::time::Instant::now() < deadline {
                if disjoint.Frequency == 0 {
                    let _ = gpu.context.GetData(
                        &qd,
                        Some((&mut disjoint as *mut D3D11_QUERY_DATA_TIMESTAMP_DISJOINT).cast()),
                        std::mem::size_of_val(&disjoint) as u32,
                        0,
                    );
                }
                if ts0 == u64::MAX {
                    let _ = gpu.context.GetData(
                        &qs,
                        Some((&mut ts0 as *mut u64).cast()),
                        std::mem::size_of_val(&ts0) as u32,
                        0,
                    );
                }
                if ts1 == u64::MAX {
                    let _ = gpu.context.GetData(
                        &qe,
                        Some((&mut ts1 as *mut u64).cast()),
                        std::mem::size_of_val(&ts1) as u32,
                        0,
                    );
                }
                if disjoint.Frequency != 0 && ts0 != u64::MAX && ts1 != u64::MAX {
                    break;
                }
                std::thread::yield_now();
            }
        }
        let gpu_ms = if disjoint.Frequency > 0 && !disjoint.Disjoint.as_bool() {
            (ts1.saturating_sub(ts0) as f64) * 1000.0 / (disjoint.Frequency as f64)
                / f64::from(gpu_iters)
        } else {
            f64::NAN
        };
        let bw_gb_s = if gpu_ms.is_finite() && gpu_ms > 0.0 {
            ((len as f64 * 2.0) / 1e9) / (gpu_ms / 1000.0)
        } else {
            f64::NAN
        };
        println!(
            "[BENCH] 4K fused (effects+checker+BGRA): CPU_AVX2_MT={cpu_ms:.3} ms | D3D11_PCIe_E2E={e2e_ms:.3} ms ({:.2}x vs CPU) | D3D11_GPU_ONLY={gpu_ms:.3} ms ({:.2}x vs CPU, ~{bw_gb_s:.1} GB/s)",
            cpu_ms / e2e_ms.max(1e-6),
            cpu_ms / gpu_ms.max(1e-6)
        );
    }
}
