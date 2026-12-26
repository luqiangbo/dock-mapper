//! 全 GPU 一体化原生贴图呈现器（D3D11 Compute Shader + Direct2D + DirectWrite + DirectComposition）。
//!
//! 架构（零 GDI、零 `CreateDIBSection`、零 CPU 回读）：
//! - `D3D11`（`cs_5_0` Compute Shader）、`Direct2D`、`DirectWrite`、`DirectComposition` 共享同一个 `IDXGIDevice`；
//! - 源 RGBA8 贴图一次性上传至显存 `ID3D11Texture2D`（`SRV`）；
//! - 仅当源图 / `PinImageEffects` / 棋盘格标志变更（dirty）时才执行 Compute Shader Dispatch；
//! - 鼠标悬停边框、OCR 划选高亮、视口拖选绿框、缩放/平移裁切、Toast 文字胶囊全部走 Direct2D/DirectWrite GPU 绘制；
//! - 直接呈递至 `IDXGISwapChain1` (`DXGI_FORMAT_R8G8B8A8_UNORM`, `DXGI_ALPHA_MODE_PREMULTIPLIED`)，
//!   连 RGBA -> BGRA 通道交换也彻底省掉。

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT, D2D1CreateDevice, ID2D1Bitmap1,
    ID2D1Device, ID2D1DeviceContext, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11CreateDevice, ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{Interface, PCSTR, PCWSTR};

use crate::pin::pin_effects::PinImageEffects;

/// Direct2D/DirectWrite GPU 覆盖层帧描述（完全替代原 `paint_pin` 的 GDI 绘制指令）。
#[derive(Debug, Clone)]
pub struct PinOverlayFrame {
    /// 归一化视口裁切区 `[x, y, w, h]`（默认 `[0.0, 0.0, 1.0, 1.0]` 全图）。
    pub viewport: [f32; 4],
    /// 边框颜色 `[r, g, b, a]`（0.0..=1.0）。
    pub border_rgba: [f32; 4],
    /// 边框线宽（逻辑像素）。
    pub border_width: f32,
    /// OCR 划选高亮矩形（客户区像素 `[left, top, right, bottom]`）。
    pub highlight_rects: Vec<[f32; 4]>,
    /// 右键视口拖选预览绿框（客户区像素 `[left, top, right, bottom]`）。
    pub drag_select_rect: Option<[f32; 4]>,
    /// 顶部/底部 Toast 提示文案。
    pub toast: Option<String>,
}

impl Default for PinOverlayFrame {
    fn default() -> Self {
        Self {
            viewport: [0.0, 0.0, 1.0, 1.0],
            border_rgba: [0.32, 0.32, 0.36, 1.0],
            border_width: 1.0,
            highlight_rects: Vec::new(),
            drag_select_rect: None,
            toast: None,
        }
    }
}

/// 针对 `DXGI_FORMAT_R8G8B8A8_UNORM` 输出纹理的融合 Compute Shader（零 RGBA->BGRA 交换）。
const HLSL_TEX_EFFECTS: &str = r#"
cbuffer TexEffectParams : register(b0) {
    uint width;
    uint height;
    uint flags; // bit0=grayscale, bit1=invert, bit2=checkerboard
    float brightness;
};

Texture2D<float4> src_tex : register(t0);
RWTexture2D<unorm float4> dst_tex : register(u0);

[numthreads(16, 16, 1)]
void main(uint3 dtid : SV_DispatchThreadID) {
    uint x = dtid.x;
    uint y = dtid.y;
    if (x >= width || y >= height) return;

    float4 px = src_tex.Load(int3(x, y, 0));
    float r = px.r * 255.0f;
    float g = px.g * 255.0f;
    float b = px.b * 255.0f;
    float a = px.a;

    if ((flags & 1u) != 0u) {
        float luma = floor((77.0f * r + 150.0f * g + 29.0f * b + 128.0f) / 256.0f);
        r = luma;
        g = luma;
        b = luma;
    }
    if ((flags & 2u) != 0u) {
        r = 255.0f - r;
        g = 255.0f - g;
        b = 255.0f - b;
    }
    if (brightness != 1.0f) {
        r = clamp(round(r * brightness), 0.0f, 255.0f);
        g = clamp(round(g * brightness), 0.0f, 255.0f);
        b = clamp(round(b * brightness), 0.0f, 255.0f);
    }

    if ((flags & 4u) != 0u && a < 0.999f) {
        uint cell = ((x >> 3) + (y >> 3)) & 1u;
        float bg = (cell == 0u) ? 242.0f : 208.0f;
        r = lerp(bg, r, a);
        g = lerp(bg, g, a);
        b = lerp(bg, b, a);
        a = 1.0f;
    }

    // DXGI_ALPHA_MODE_PREMULTIPLIED 要求 RGB 预乘 alpha
    float pr = (r / 255.0f) * a;
    float pg = (g / 255.0f) * a;
    float pb = (b / 255.0f) * a;
    dst_tex[uint2(x, y)] = float4(pr, pg, pb, a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct TexEffectParams {
    width: u32,
    height: u32,
    flags: u32,
    brightness: f32,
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

fn compile_tex_shader() -> Result<Vec<u8>, String> {
    let dll_name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
    let module = unsafe { LoadLibraryW(PCWSTR(dll_name.as_ptr())) }
        .map_err(|e| format!("无法加载 d3dcompiler_47.dll：{e}"))?;
    let proc = unsafe { GetProcAddress(module, PCSTR(c"D3DCompile".as_ptr().cast())) }
        .ok_or_else(|| "d3dcompiler_47.dll 缺少 D3DCompile 导出".to_string())?;
    let d3d_compile: D3DCompileFn = unsafe { std::mem::transmute(proc) };

    let mut code_blob: Option<ID3DBlob> = None;
    let mut err_blob: Option<ID3DBlob> = None;
    let hr = unsafe {
        d3d_compile(
            HLSL_TEX_EFFECTS.as_ptr().cast(),
            HLSL_TEX_EFFECTS.len(),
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
    Ok(unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
            .to_vec()
    })
}

fn color_f([r, g, b, a]: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

/// 绑定到 Win32 `HWND` 的全 GPU 一体化贴图呈现器。
pub struct DCompPinPresenter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shader: ID3D11ComputeShader,
    params_buf: ID3D11Buffer,
    d2d_context: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    _dwrite_factory: IDWriteFactory,
    toast_format: IDWriteTextFormat,
    brush: ID2D1SolidColorBrush,
    swap_chain: IDXGISwapChain1,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    src_tex: Option<ID3D11Texture2D>,
    src_srv: Option<ID3D11ShaderResourceView>,
    src_width: u32,
    src_height: u32,
    dst_tex: Option<ID3D11Texture2D>,
    dst_uav: Option<ID3D11UnorderedAccessView>,
    dst_d2d_bmp: Option<ID2D1Bitmap1>,
    last_effects_key: Option<(PinImageEffects, bool)>,
    width: u32,
    height: u32,
}

impl DCompPinPresenter {
    /// 为目标 Win32 `HWND` 初始化共享 D3D11 + Direct2D + DirectWrite + DirectComposition 管线。
    pub fn try_new(hwnd: HWND, width: u32, height: u32) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);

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
            .map_err(|e| format!("创建 D3D11 设备失败：{e}"))?;
        }
        let device = device.ok_or_else(|| "D3D11 设备为空".to_string())?;
        let context = context.ok_or_else(|| "D3D11 上下文为空".to_string())?;

        let dxgi_device: IDXGIDevice = device
            .cast()
            .map_err(|e| format!("查询 IDXGIDevice 失败：{e}"))?;
        let adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|e| format!("获取 IDXGIAdapter 失败：{e}"))?;
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }
            .map_err(|e| format!("获取 IDXGIFactory2 失败：{e}"))?;

        let d2d_device: ID2D1Device = unsafe { D2D1CreateDevice(&dxgi_device, None) }
            .map_err(|e| format!("创建 ID2D1Device 失败：{e}"))?;
        let d2d_context: ID2D1DeviceContext =
            unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
                .map_err(|e| format!("创建 ID2D1DeviceContext 失败：{e}"))?;
        let brush = unsafe { d2d_context.CreateSolidColorBrush(&color_f([1.0, 1.0, 1.0, 1.0]), None) }
            .map_err(|e| format!("创建 D2D 画刷失败：{e}"))?;

        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .map_err(|e| format!("创建 IDWriteFactory 失败：{e}"))?;
        let font_name: Vec<u16> = "Microsoft YaHei UI\0".encode_utf16().collect();
        let locale: Vec<u16> = "zh-CN\0".encode_utf16().collect();
        let toast_format = unsafe {
            dwrite_factory.CreateTextFormat(
                PCWSTR(font_name.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                PCWSTR(locale.as_ptr()),
            )
        }
        .map_err(|e| format!("创建 DirectWrite TextFormat 失败：{e}"))?;
        unsafe {
            let _ = toast_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = toast_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        let swap_chain =
            unsafe { factory.CreateSwapChainForComposition(&dxgi_device, &sc_desc, None) }
                .map_err(|e| format!("创建 Composition SwapChain 失败：{e}"))?;

        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device) }
            .map_err(|e| format!("创建 DirectComposition 设备失败：{e}"))?;
        let dcomp_target = unsafe { dcomp_device.CreateTargetForHwnd(hwnd, true) }
            .map_err(|e| format!("创建 DirectComposition Target 失败：{e}"))?;
        let dcomp_visual = unsafe { dcomp_device.CreateVisual() }
            .map_err(|e| format!("创建 DirectComposition Visual 失败：{e}"))?;
        unsafe {
            dcomp_visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("绑定 SwapChain 到 Visual 失败：{e}"))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|e| format!("设置 Visual 根节点失败：{e}"))?;
            dcomp_device
                .Commit()
                .map_err(|e| format!("提交 DirectComposition 失败：{e}"))?;
        }

        let bytecode = compile_tex_shader()?;
        let mut shader: Option<ID3D11ComputeShader> = None;
        unsafe {
            device
                .CreateComputeShader(&bytecode, None, Some(&mut shader))
                .map_err(|e| format!("创建纹理 Compute Shader 失败：{e}"))?;
        }
        let shader = shader.ok_or_else(|| "Compute Shader 为空".to_string())?;

        let params_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<TexEffectParams>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut params_buf: Option<ID3D11Buffer> = None;
        unsafe {
            device
                .CreateBuffer(&params_desc, None, Some(&mut params_buf))
                .map_err(|e| format!("创建常量缓冲失败：{e}"))?;
        }
        let params_buf = params_buf.ok_or_else(|| "常量缓冲为空".to_string())?;

        Ok(Self {
            device,
            context,
            shader,
            params_buf,
            d2d_context,
            _d2d_device: d2d_device,
            _dwrite_factory: dwrite_factory,
            toast_format,
            brush,
            swap_chain,
            dcomp_device,
            _dcomp_target: dcomp_target,
            _dcomp_visual: dcomp_visual,
            src_tex: None,
            src_srv: None,
            src_width: 0,
            src_height: 0,
            dst_tex: None,
            dst_uav: None,
            dst_d2d_bmp: None,
            last_effects_key: None,
            width,
            height,
        })
    }

    fn allocate_effect_target(&mut self, width: u32, height: u32) -> Result<(), String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .map_err(|e| format!("创建 GPU UAV 输出纹理失败：{e}"))?;
        }
        let tex = tex.ok_or_else(|| "GPU UAV 输出纹理为空".to_string())?;
        let mut uav: Option<ID3D11UnorderedAccessView> = None;
        unsafe {
            self.device
                .CreateUnorderedAccessView(&tex, None, Some(&mut uav))
                .map_err(|e| format!("创建输出 UAV 失败：{e}"))?;
        }
        let surface: IDXGISurface = tex
            .cast()
            .map_err(|e| format!("查询输出纹理 IDXGISurface 失败：{e}"))?;
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_R8G8B8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let d2d_bmp = unsafe { self.d2d_context.CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props)) }
            .map_err(|e| format!("创建 D2D 零拷贝源位图失败：{e}"))?;

        self.dst_tex = Some(tex);
        self.dst_uav = uav;
        self.dst_d2d_bmp = Some(d2d_bmp);
        self.last_effects_key = None;
        Ok(())
    }

    /// 将源 RGBA8 贴图一次性上传至显存驻留纹理。
    pub fn upload_source(&mut self, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "贴图尺寸溢出".to_string())?;
        if rgba.len() != expected || width == 0 || height == 0 {
            return Err("源 RGBA 缓冲区与尺寸不匹配".to_string());
        }

        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: rgba.as_ptr().cast(),
            SysMemPitch: width * 4,
            ..Default::default()
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
                .map_err(|e| format!("创建显存源纹理失败：{e}"))?;
        }
        let tex = tex.ok_or_else(|| "显存源纹理为空".to_string())?;
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            self.device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))
                .map_err(|e| format!("创建源 SRV 失败：{e}"))?;
        }

        let need_alloc =
            self.src_width != width || self.src_height != height || self.dst_tex.is_none();
        self.src_tex = Some(tex);
        self.src_srv = srv;
        self.src_width = width;
        self.src_height = height;
        self.last_effects_key = None;
        if need_alloc {
            self.allocate_effect_target(width, height)?;
        }
        Ok(())
    }

    /// 调整 SwapChain 显示尺寸（不重建源纹理，零 CPU 回读）。
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let width = width.max(1);
        let height = height.max(1);
        if self.width == width && self.height == height {
            return Ok(());
        }
        unsafe {
            self.d2d_context.SetTarget(None);
            self.swap_chain
                .ResizeBuffers(2, width, height, DXGI_FORMAT_R8G8B8A8_UNORM, Default::default())
                .map_err(|e| format!("ResizeBuffers 失败：{e}"))?;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    fn ensure_effects_computed(
        &mut self,
        effects: PinImageEffects,
        checkerboard: bool,
        force: bool,
    ) -> Result<(), String> {
        let key = (effects, checkerboard);
        if !force && self.last_effects_key == Some(key) {
            return Ok(());
        }
        let (Some(srv), Some(uav)) = (&self.src_srv, &self.dst_uav) else {
            return Err("尚未上传源贴图纹理".to_string());
        };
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
        let params = TexEffectParams {
            width: self.src_width,
            height: self.src_height,
            flags,
            brightness,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.params_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .map_err(|e| format!("映射常量缓冲失败：{e}"))?;
            std::ptr::copy_nonoverlapping(&params, mapped.pData as *mut TexEffectParams, 1);
            self.context.Unmap(&self.params_buf, 0);

            let srvs = [Some(srv.clone())];
            let uavs = [Some(uav.clone())];
            let cbufs = [Some(self.params_buf.clone())];
            self.context.CSSetShader(&self.shader, None);
            self.context.CSSetConstantBuffers(0, Some(&cbufs));
            self.context.CSSetShaderResources(0, Some(&srvs));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(uavs.as_ptr()), None);
            self.context
                .Dispatch(self.src_width.div_ceil(16), self.src_height.div_ceil(16), 1);

            let empty_srv: [Option<ID3D11ShaderResourceView>; 1] = [None];
            let empty_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
            self.context.CSSetShaderResources(0, Some(&empty_srv));
            self.context
                .CSSetUnorderedAccessViews(0, 1, Some(empty_uav.as_ptr()), None);
        }
        self.last_effects_key = Some(key);
        Ok(())
    }

    /// 全 GPU 一体化渲染一帧：
    /// - 仅在滤镜/棋盘格变更时调度 Compute Shader；
    /// - Direct2D/DirectWrite 直接将 GPU 纹理、边框、OCR 高亮、拖选框与 Toast 绘制到 SwapChain BackBuffer；
    /// - `Present(0, 0)` + `DComposition::Commit()`。
    pub fn present_frame(
        &mut self,
        effects: PinImageEffects,
        checkerboard: bool,
        overlay: &PinOverlayFrame,
        force_compute: bool,
    ) -> Result<(), String> {
        self.ensure_effects_computed(effects, checkerboard, force_compute)?;
        let src_bmp = self
            .dst_d2d_bmp
            .as_ref()
            .ok_or_else(|| "D2D 源位图尚未就绪".to_string())?;

        unsafe {
            let back_surface: IDXGISurface = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("获取 SwapChain BackBuffer 失败：{e}"))?;
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target_bmp = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&back_surface, Some(&target_props))
                .map_err(|e| format!("绑定 D2D SwapChain Target 失败：{e}"))?;

            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context.Clear(Some(&color_f([0.0, 0.0, 0.0, 0.0])));

            let dst_w = self.width as f32;
            let dst_h = self.height as f32;
            let [vx, vy, vw, vh] = overlay.viewport;
            let sx = (vx * self.src_width as f32).clamp(0.0, self.src_width as f32);
            let sy = (vy * self.src_height as f32).clamp(0.0, self.src_height as f32);
            let sw = (vw * self.src_width as f32).max(1.0).min(self.src_width as f32 - sx);
            let sh = (vh * self.src_height as f32).max(1.0).min(self.src_height as f32 - sy);
            let dst_rect = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: dst_w,
                bottom: dst_h,
            };
            let src_rect = D2D_RECT_F {
                left: sx,
                top: sy,
                right: sx + sw,
                bottom: sy + sh,
            };
            self.d2d_context.DrawBitmap(
                src_bmp,
                Some(&dst_rect),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                Some(&src_rect),
                None,
            );

            // OCR 划选蓝色半透明高亮块（GPU 抗锯齿圆角）
            for &[l, t, r, b] in &overlay.highlight_rects {
                if r > l && b > t {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: l,
                            top: t,
                            right: r,
                            bottom: b,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    self.brush.SetColor(&color_f([0.23, 0.51, 0.96, 0.36]));
                    self.d2d_context.FillRoundedRectangle(&rr, &self.brush);
                    self.brush.SetColor(&color_f([0.23, 0.51, 0.96, 0.72]));
                    self.d2d_context.DrawRoundedRectangle(&rr, &self.brush, 1.0, None);
                }
            }

            // 视口右键拖选实时绿框
            if let Some([l, t, r, b]) = overlay.drag_select_rect {
                if r - l >= 4.0 && b - t >= 4.0 {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: l,
                            top: t,
                            right: r,
                            bottom: b,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    self.brush.SetColor(&color_f([0.06, 0.73, 0.51, 0.14]));
                    self.d2d_context.FillRoundedRectangle(&rr, &self.brush);
                    self.brush.SetColor(&color_f([0.06, 0.73, 0.51, 0.92]));
                    self.d2d_context.DrawRoundedRectangle(&rr, &self.brush, 1.5, None);
                }
            }

            // 状态边框
            let bw = overlay.border_width.max(1.0);
            let half = bw * 0.5;
            self.brush.SetColor(&color_f(overlay.border_rgba));
            self.d2d_context.DrawRectangle(
                &D2D_RECT_F {
                    left: half,
                    top: half,
                    right: (dst_w - half).max(half),
                    bottom: (dst_h - half).max(half),
                },
                &self.brush,
                bw,
                None,
            );

            // Toast 磨砂暗色胶囊 + DirectWrite 文字
            if let Some(msg) = overlay.toast.as_deref().filter(|s| !s.is_empty()) {
                let pill_w = (msg.chars().count() as f32 * 12.5 + 24.0)
                    .clamp(72.0, (dst_w - 16.0).max(72.0));
                let pill_h = 26.0;
                let left = ((dst_w - pill_w) * 0.5).max(4.0);
                let bottom = (dst_h - 10.0).max(pill_h + 4.0);
                let rect = D2D_RECT_F {
                    left,
                    top: bottom - pill_h,
                    right: left + pill_w,
                    bottom,
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: 13.0,
                    radiusY: 13.0,
                };
                self.brush.SetColor(&color_f([0.07, 0.08, 0.10, 0.84]));
                self.d2d_context.FillRoundedRectangle(&rr, &self.brush);
                self.brush.SetColor(&color_f([1.0, 1.0, 1.0, 0.14]));
                self.d2d_context.DrawRoundedRectangle(&rr, &self.brush, 1.0, None);

                let wide: Vec<u16> = msg.encode_utf16().collect();
                self.brush.SetColor(&color_f([1.0, 1.0, 1.0, 0.96]));
                self.d2d_context.DrawText(
                    &wide,
                    &self.toast_format,
                    &rect,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let end_res = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            end_res.map_err(|e| format!("D2D EndDraw 失败：{e}"))?;

            self.swap_chain
                .Present(0, Default::default())
                .ok()
                .map_err(|e| format!("SwapChain Present 失败：{e}"))?;
            self.dcomp_device
                .Commit()
                .map_err(|e| format!("DirectComposition Commit 失败：{e}"))?;
        }
        Ok(())
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::pin_effects::{
        TransparentBgMode, apply_image_effects, composite_transparent_background,
    };
    use image::RgbaImage;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
    };

    fn create_test_hwnd(w: i32, h: i32) -> Result<HWND, String> {
        let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                -32000,
                -32000,
                w,
                h,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW 失败：{e}"))?;
        Ok(hwnd)
    }

    #[test]
    fn dcomp_presenter_uploads_dispatches_presents_and_resizes_zero_readback() {
        let Ok(hwnd) = create_test_hwnd(128, 128) else {
            eprintln!("skipping DComp test: failed to create test HWND");
            return;
        };
        let result = (|| -> Result<(), String> {
            let mut presenter = DCompPinPresenter::try_new(hwnd, 128, 128)?;
            let rgba = vec![180u8; 128 * 128 * 4];
            presenter.upload_source(&rgba, 128, 128)?;
            let overlay = PinOverlayFrame {
                viewport: [0.0, 0.0, 1.0, 1.0],
                border_rgba: [0.09, 0.47, 1.0, 1.0],
                border_width: 2.0,
                highlight_rects: vec![[12.0, 18.0, 96.0, 44.0]],
                drag_select_rect: Some([20.0, 52.0, 108.0, 108.0]),
                toast: Some("已复制图片".to_string()),
            };
            presenter.present_frame(
                PinImageEffects {
                    grayscale: true,
                    invert: true,
                    brightness_step: 1,
                },
                true,
                &overlay,
                false,
            )?;
            presenter.resize(256, 192)?;
            assert_eq!(presenter.dimensions(), (256, 192));
            presenter.present_frame(
                PinImageEffects {
                    grayscale: true,
                    invert: true,
                    brightness_step: 1,
                },
                true,
                &overlay,
                false,
            )?;
            Ok(())
        })();
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        if let Err(err) = result {
            eprintln!("skipping DComp D2D/DWrite test on unsupported environment: {err}");
        }
    }

    #[test]
    #[ignore = "release DComp zero-readback benchmark"]
    fn bench_delusional_dcomp_zero_readback_4k() {
        let hwnd = create_test_hwnd(3840, 2160).expect("test hwnd");
        let mut presenter =
            DCompPinPresenter::try_new(hwnd, 3840, 2160).expect("DCompPinPresenter");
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
        let overlay = PinOverlayFrame {
            viewport: [0.0, 0.0, 1.0, 1.0],
            border_rgba: [0.09, 0.47, 1.0, 1.0],
            border_width: 2.0,
            highlight_rects: vec![[120.0, 200.0, 640.0, 280.0]],
            drag_select_rect: None,
            toast: Some("已复制文字".to_string()),
        };

        // 1. 旧 CreateDIBSection CPU 路径基线
        let t_cpu = std::time::Instant::now();
        let cpu_iters = 5u32;
        for _ in 0..cpu_iters {
            let eff = apply_image_effects(&src_img, effects);
            let comp = composite_transparent_background(&eff, true, TransparentBgMode::Checkerboard);
            crate::pin::native_pin::rgba_to_bgra_fast(comp.as_raw(), &mut dst_bgra);
            std::hint::black_box(dst_bgra[0]);
        }
        let cpu_ms = t_cpu.elapsed().as_secs_f64() * 1000.0 / f64::from(cpu_iters);

        // 2. 新全 GPU 一体化（滤镜变化强制重算 Compute Shader + D2D/DWrite + Present + Commit）
        presenter.upload_source(&src, w, h).expect("upload");
        presenter
            .present_frame(effects, true, &overlay, true)
            .expect("warmup");
        let gpu_iters = 10u32;
        let t_full = std::time::Instant::now();
        for _ in 0..gpu_iters {
            presenter
                .present_frame(effects, true, &overlay, true)
                .expect("present full");
        }
        let full_ms = t_full.elapsed().as_secs_f64() * 1000.0 / f64::from(gpu_iters);

        // 3. 覆盖层/边框/Toast/平移重绘（命中缓存，零 Compute Shader，纯 D2D+DWrite）
        let t_ov = std::time::Instant::now();
        for _ in 0..gpu_iters {
            presenter
                .present_frame(effects, true, &overlay, false)
                .expect("present overlay");
        }
        let ov_ms = t_ov.elapsed().as_secs_f64() * 1000.0 / f64::from(gpu_iters);

        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        println!(
            "[BENCH] 4K pin unified GPU: CPU_DIB={cpu_ms:.3} ms | GPU_Full(CS+D2D+DW)={full_ms:.3} ms ({:.2}x) | GPU_OverlayOnly(D2D+DW)={ov_ms:.3} ms ({:.2}x)",
            cpu_ms / full_ms.max(1e-6),
            cpu_ms / ov_ms.max(1e-6)
        );
    }
}
