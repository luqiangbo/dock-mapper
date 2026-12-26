//! Shared native presenter for both the desktop companion and settings preview.
use super::{
    engine::Pose,
    mesh_gpu::{MeshGpu, Target},
    model,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HMODULE, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};
type Result<T> = std::result::Result<T, String>;
fn err(e: windows::core::Error) -> String {
    format!("桌宠 GPU 呈现失败：{e}")
}
pub struct Gpu {
    device: ID3D11Device,
    factory: IDXGIFactory2,
    context: ID2D1DeviceContext,
    composition: IDCompositionDevice,
    mesh: MeshGpu,
}
pub struct Surface {
    chain: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    width: u32,
    height: u32,
    mesh_target: Option<Target>,
    latency: Option<FrameLatency>,
    #[cfg(test)]
    snapshot: std::cell::RefCell<Option<ID3D11Texture2D>>,
}
struct FrameLatency(HANDLE);
impl Drop for FrameLatency {
    fn drop(&mut self) {
        if let Err(e) = unsafe { CloseHandle(self.0) } {
            tracing::warn!("关闭桌宠帧同步句柄失败：{e}");
        }
    }
}
impl Surface {
    pub fn frame_event(&self) -> Option<HANDLE> {
        self.latency.as_ref().map(|h| h.0)
    }
}
impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .map_err(err)?;
            let device = device.ok_or("桌宠 D3D11 设备为空")?;
            let dxgi: IDXGIDevice = device.cast().map_err(err)?;
            let factory: IDXGIFactory2 =
                dxgi.GetAdapter().map_err(err)?.GetParent().map_err(err)?;
            let d2d = D2D1CreateDevice(&dxgi, None).map_err(err)?;
            let context = d2d
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(err)?;
            let composition = DCompositionCreateDevice(&dxgi).map_err(err)?;
            let mesh = MeshGpu::new(&device, model::Model::bundled()?)?;
            Ok(Self {
                device,
                factory,
                context,
                composition,
                mesh,
            })
        }
    }
    pub fn surface(&self, hwnd: HWND) -> Result<Surface> {
        self.surface_paced(hwnd, false)
    }
    pub fn surface_paced(&self, hwnd: HWND, paced: bool) -> Result<Surface> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 32,
                Height: 32,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: if paced {
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32
                } else {
                    0
                },
                ..Default::default()
            };
            let chain = self
                .factory
                .CreateSwapChainForComposition(&self.device, &desc, None)
                .map_err(err)?;
            let target = self
                .composition
                .CreateTargetForHwnd(hwnd, true)
                .map_err(err)?;
            let visual = self.composition.CreateVisual().map_err(err)?;
            visual.SetContent(&chain).map_err(err)?;
            target.SetRoot(&visual).map_err(err)?;
            self.composition.Commit().map_err(err)?;
            let latency = if paced {
                let chain2: IDXGISwapChain2 = chain.cast().map_err(err)?;
                chain2.SetMaximumFrameLatency(1).map_err(err)?;
                let event = chain2.GetFrameLatencyWaitableObject();
                if event.is_invalid() {
                    return Err("桌宠帧同步对象为空".into());
                }
                Some(FrameLatency(event))
            } else {
                None
            };
            Ok(Surface {
                chain,
                _target: target,
                _visual: visual,
                width: 32,
                height: 32,
                mesh_target: None,
                latency,
                #[cfg(test)]
                snapshot: std::cell::RefCell::new(None),
            })
        }
    }
    fn resize(&self, s: &mut Surface, w: u32, h: u32) -> Result<()> {
        if w != s.width || h != s.height {
            #[cfg(test)]
            {
                *s.snapshot.borrow_mut() = None;
            }
            unsafe {
                s.chain
                    .ResizeBuffers(
                        2,
                        w,
                        h,
                        DXGI_FORMAT_R8G8B8A8_UNORM,
                        if s.latency.is_some() {
                            DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT
                        } else {
                            Default::default()
                        },
                    )
                    .map_err(err)?;
            }
            s.width = w;
            s.height = h;
            s.mesh_target = None;
        }
        Ok(())
    }
    #[cfg(test)]
    pub fn draw(
        &mut self,
        s: &mut Surface,
        pose: &Pose,
        scale: f32,
        bones: bool,
    ) -> Result<(u32, u32)> {
        self.draw_scene(
            s,
            pose,
            scale,
            bones,
            [model::WIDTH, model::HEIGHT],
            model::ANCHOR,
            false,
        )
    }
    pub fn draw_scene(
        &mut self,
        s: &mut Surface,
        pose: &Pose,
        scale: f32,
        bones: bool,
        size: [f32; 2],
        anchor: [f32; 2],
        ball: bool,
    ) -> Result<(u32, u32)> {
        let w = (size[0] * scale).ceil().max(1.0) as u32;
        let h = (size[1] * scale).ceil().max(1.0) as u32;
        self.resize(s, w, h)?;
        self.mesh.draw(
            &self.device,
            &s.chain,
            &mut s.mesh_target,
            pose,
            w,
            h,
            size,
            anchor,
            ball,
        )?;
        let _ = bones;
        if let Some(offset) = pose.ball.filter(|_| ball && pose.ball_3d.is_none()) {
            self.begin_2d(s, false)?;
            let result = self.paint_ball(
                scale,
                [
                    (anchor[0] + offset[0]) * scale,
                    (anchor[1] + offset[1]) * scale,
                ],
                pose.ball_rotation,
            );
            self.end_2d(s, result)?;
        } else {
            self.present(s)?;
        }
        Ok((w, h))
    }
    pub fn ball(&self, s: &mut Surface, scale: f32, rotation: f32) -> Result<(u32, u32)> {
        let n = (28.0 * scale).ceil().max(1.0) as u32;
        self.resize(s, n, n)?;
        self.begin_2d(s, true)?;
        let draw = self.paint_ball(scale, [14.0 * scale, 20.0 * scale], rotation);
        self.end_2d(s, draw)?;
        Ok((n, n))
    }
    fn paint_ball(&self, scale: f32, center: [f32; 2], rotation: f32) -> Result<()> {
        let ground = center;
        let center = [center[0], center[1] - 8.0 * scale];
        let point = |x, y| {
            let mut p = D2D1_ELLIPSE::default().point;
            p.X = x;
            p.Y = y;
            p
        };

        unsafe {
            let shadow = self
                .context
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 0.16,
                        g: 0.13,
                        b: 0.12,
                        a: 0.16,
                    },
                    None,
                )
                .map_err(err)?;
            self.context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(ground[0] + 1.5 * scale, ground[1]),
                    radiusX: 8.0 * scale,
                    radiusY: 2.3 * scale,
                },
                &shadow,
            );
            let brush = self
                .context
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 0.95,
                        g: 0.52,
                        b: 0.28,
                        a: 1.0,
                    },
                    None,
                )
                .map_err(err)?;
            let ellipse = D2D1_ELLIPSE {
                point: point(center[0], center[1]),
                radiusX: 8.0 * scale,
                radiusY: 8.0 * scale,
            };
            self.context.FillEllipse(&ellipse, &brush);
            let highlight = self
                .context
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 0.78,
                        b: 0.43,
                        a: 0.75,
                    },
                    None,
                )
                .map_err(err)?;
            self.context.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(center[0] - 2.0 * scale, center[1] - 2.5 * scale),
                    radiusX: 3.2 * scale,
                    radiusY: 2.6 * scale,
                },
                &highlight,
            );
            let light = self
                .context
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 0.87,
                        b: 0.65,
                        a: 1.0,
                    },
                    None,
                )
                .map_err(err)?;
            let (s, c) = rotation.sin_cos();
            let stripe_point = |x: f32, y: f32| {
                point(
                    center[0] + (x * c - y * s) * scale,
                    center[1] + (x * s + y * c) * scale,
                )
            };
            for y in [11.0, 15.0, 18.0] {
                self.context.DrawLine(
                    stripe_point(-6.0, y - 14.0),
                    stripe_point(6.0, y - 17.0),
                    &light,
                    scale,
                    None,
                );
            }
            Ok(())
        }
    }
    pub fn dot(&self, s: &mut Surface, scale: f32) -> Result<(u32, u32)> {
        let n = (20.0 * scale).ceil().max(1.0) as u32;
        self.resize(s, n, n)?;
        self.begin_2d(s, true)?;
        let point = |x, y| {
            let mut p = D2D1_ELLIPSE::default().point;
            p.X = x;
            p.Y = y;
            p
        };
        let draw = (|| -> Result<()> {
            unsafe {
                let brush = self
                    .context
                    .CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.0,
                            g: 0.05,
                            b: 0.08,
                            a: 1.0,
                        },
                        None,
                    )
                    .map_err(err)?;
                self.context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: point(n as f32 / 2.0, n as f32 / 2.0),
                        radiusX: 4.0 * scale,
                        radiusY: 4.0 * scale,
                    },
                    &brush,
                );
                Ok(())
            }
        })();
        self.end_2d(s, draw)?;
        Ok((n, n))
    }
    fn begin_2d(&self, s: &Surface, clear: bool) -> Result<()> {
        unsafe {
            let back: IDXGISurface = s.chain.GetBuffer(0).map_err(err)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target = self
                .context
                .CreateBitmapFromDxgiSurface(&back, Some(&props))
                .map_err(err)?;
            self.context.SetTarget(&target);
            self.context.BeginDraw();
            if clear {
                self.context.Clear(Some(&D2D1_COLOR_F::default()));
            }
            Ok(())
        }
    }
    fn end_2d(&self, s: &Surface, result: Result<()>) -> Result<()> {
        let end = unsafe { self.context.EndDraw(None, None) };
        unsafe {
            self.context.SetTarget(None);
        }
        result?;
        end.map_err(err)?;
        self.present(s)
    }
    fn present(&self, s: &Surface) -> Result<()> {
        unsafe {
            #[cfg(test)]
            {
                // Flip-model buffer identities rotate at Present. Copy before the
                // flip; holding GetBuffer(0) alone exports the following back buffer.
                if s.snapshot.borrow().is_none() {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: s.width,
                        Height: s.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        ..Default::default()
                    };
                    let mut texture = None;
                    self.device
                        .CreateTexture2D(&desc, None, Some(&mut texture))
                        .map_err(err)?;
                    *s.snapshot.borrow_mut() = Some(texture.ok_or("视觉导出纹理为空")?);
                }
                let back: ID3D11Texture2D = s.chain.GetBuffer(0).map_err(err)?;
                self.device
                    .GetImmediateContext()
                    .map_err(err)?
                    .CopyResource(
                        s.snapshot.borrow().as_ref().ok_or("视觉导出纹理未初始化")?,
                        &back,
                    );
            }
            s.chain
                .Present(u32::from(s.latency.is_some()), Default::default())
                .ok()
                .map_err(err)?;
            self.composition.Commit().map_err(err)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_pet::engine::Action;
    use windows::{
        Win32::{System::Com::*, UI::WindowsAndMessaging::*},
        core::w,
    };
    #[test]
    #[ignore = "本机 GPU 视觉小样，日常测试不运行"]
    fn shiba_gpu_visual_samples() -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(err)?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
            let _com = Com;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP,
                w!("STATIC"),
                w!("Shiba GPU diagnostic"),
                WS_POPUP,
                -30000,
                -30000,
                160,
                144,
                None,
                None,
                None,
                None,
            )
            .map_err(err)?;
            struct Window(HWND);
            impl Drop for Window {
                fn drop(&mut self) {
                    if let Err(e) = unsafe { DestroyWindow(self.0) } {
                        tracing::warn!("关闭视觉诊断窗口失败：{e}");
                    }
                }
            }
            let _window = Window(hwnd);
            let mut gpu = Gpu::new()?;
            let mut surface = gpu.surface(hwnd)?;
            let mut centroids = Vec::new();
            for x in [30.0, 130.0] {
                gpu.draw_scene(
                    &mut surface,
                    &Pose::default(),
                    1.0,
                    false,
                    [160.0, 144.0],
                    [x, 106.0],
                    false,
                )?;
                let image = surface
                    .mesh_target
                    .as_ref()
                    .ok_or("图像诊断目标为空")?
                    .export(&gpu.device, surface.snapshot.borrow().as_ref())?;
                let pixels = image
                    .enumerate_pixels()
                    .filter(|(_, _, p)| p[3] > 240)
                    .map(|(x, _, _)| x as f32)
                    .collect::<Vec<_>>();
                centroids.push(pixels.iter().sum::<f32>() / pixels.len().max(1) as f32);
            }
            assert!(
                centroids[0] < 65.0 && centroids[1] > 95.0,
                "export must use the current composed frame, not the previous swap buffer: {centroids:?}"
            );
            let mut sheet =
                image::RgbaImage::from_pixel(4 * 160, 5 * 144, image::Rgba([245, 241, 234, 255]));
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/dog-preview/shiba");
            std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            let poses = [
                Action::Idle,
                Action::Walk,
                Action::Run,
                Action::Sit,
                Action::LieDown,
                Action::Sleep,
                Action::Wake,
                Action::Stretch,
                Action::PawLeft,
                Action::PawRight,
                Action::Tilt,
                Action::Spin,
                Action::Roll,
                Action::Brake,
                Action::Play,
            ];
            for i in 0..4 + poses.len() {
                let action = if i < 4 { Action::Idle } else { poses[i - 4] };
                let heading = if i < 4 {
                    i as f32 * std::f32::consts::FRAC_PI_2
                } else {
                    -0.85
                };
                for frame in 0..20 {
                    let pose = Pose {
                        kind: action,
                        action: action.name(),
                        heading,
                        phase: 0.18,
                        clock: (i * 20 + frame) as f32 * 0.016,
                        action_time: 0.4,
                        ..Default::default()
                    };
                    gpu.draw(&mut surface, &pose, 1.0, false)?;
                }
                let mut image = surface
                    .mesh_target
                    .as_ref()
                    .ok_or("视觉诊断目标为空")?
                    .export(&gpu.device, surface.snapshot.borrow().as_ref())?;
                let opaque = image.pixels().filter(|p| p[3] > 240).count();
                assert!(
                    opaque > 180,
                    "GPU 输出应包含真实网格：{action:?}, pixels={opaque}"
                );
                for p in image.pixels_mut() {
                    let a = p[3] as u16;
                    for (c, bg) in [245u16, 241, 234].iter().enumerate() {
                        p[c] = (p[c] as u16 + bg * (255 - a) / 255).min(255) as u8;
                    }
                    p[3] = 255;
                }
                image
                    .save(root.join(format!("{i:02}-{}.png", action.name())))
                    .map_err(|e| e.to_string())?;
                image::imageops::replace(
                    &mut sheet,
                    &image,
                    (i % 4 * 160) as i64,
                    (i / 4 * 144) as i64,
                );
            }
            sheet
                .save(root.join("contact-sheet.png"))
                .map_err(|e| e.to_string())?;
            for (a, scale) in [(Action::Walk, 0.6), (Action::Run, 0.8)] {
                let file = std::fs::File::create(root.join(format!(
                    "{}-{}px.gif",
                    a.name(),
                    (160.0 * scale) as u32
                )))
                .map_err(|e| e.to_string())?;
                let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(file, 10);
                encoder
                    .set_repeat(image::codecs::gif::Repeat::Infinite)
                    .map_err(|e| e.to_string())?;
                for i in 0..48 {
                    let pose = Pose {
                        kind: a,
                        action: a.name(),
                        heading: -0.85,
                        phase: (i as f32 / 24.0).fract(),
                        clock: 10.0 + i as f32 / 30.0,
                        action_time: i as f32 / 30.0,
                        ..Default::default()
                    };
                    gpu.draw(&mut surface, &pose, scale, false)?;
                    let mut image = surface
                        .mesh_target
                        .as_ref()
                        .ok_or("动图诊断目标为空")?
                        .export(&gpu.device, surface.snapshot.borrow().as_ref())?;
                    for p in image.pixels_mut() {
                        let alpha = p[3] as u16;
                        for (c, bg) in [245u16, 241, 234].iter().enumerate() {
                            p[c] = (p[c] as u16 + bg * (255 - alpha) / 255).min(255) as u8;
                        }
                        p[3] = 255;
                    }
                    encoder
                        .encode_frame(image::Frame::from_parts(
                            image,
                            0,
                            0,
                            image::Delay::from_numer_denom_ms(33, 1),
                        ))
                        .map_err(|e| e.to_string())?;
                }
            }
            // Same presenter inside a child HWND, including clipping, ball and GPU bone lines.
            let mut preview = crate::desktop_pet::preview::Preview::new(hwnd.0 as isize)?;
            preview.present(
                &Pose {
                    ball: Some([40.0, 12.0]),
                    ..Default::default()
                },
                1.0,
                0,
                0,
                true,
                [480.0, 280.0],
                [240.0, 150.0],
            )?;
            preview.hide();
            // Check the production pacing path, including the resize flag and owned event.
            let paced_hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP,
                w!("STATIC"),
                w!("Shiba frame pacing diagnostic"),
                WS_POPUP,
                -30000,
                -30000,
                160,
                144,
                None,
                None,
                None,
                None,
            )
            .map_err(err)?;
            let _paced_window = Window(paced_hwnd);
            let mut paced = gpu.surface_paced(paced_hwnd, true)?;
            assert!(paced.frame_event().is_some());
            gpu.draw(&mut paced, &Pose::default(), 0.8, false)?;
            // Render a 4-weather showcase row for the 3D Shiba Inu.
            let mut weather_sheet =
                image::RgbaImage::from_pixel(4 * 160, 144, image::Rgba([245, 241, 234, 255]));
            let cols = [
                (Action::Idle, 0u8),
                (Action::Walk, 1u8),
                (Action::Sleep, 2u8),
                (Action::Play, 3u8),
            ];
            for (c_idx, (action, weather)) in cols.iter().enumerate() {
                let mut pose = Pose {
                    kind: *action,
                    action: action.name(),
                    heading: -0.65,
                    clock: 2.4 + c_idx as f32 * 0.5,
                    action_time: 0.5,
                    weather: *weather,
                    ..Default::default()
                };
                if *action == Action::Play {
                    let (b, _, _, _) =
                        crate::desktop_pet::ball::BallSim::preview_sample(2.2, -0.65);
                    pose.ball_3d = b;
                }
                gpu.draw_scene(
                    &mut surface,
                    &pose,
                    1.0,
                    false,
                    [160.0, 144.0],
                    model::ANCHOR,
                    true,
                )?;
                let mut img = surface
                    .mesh_target
                    .as_ref()
                    .ok_or("3D 诊断目标为空")?
                    .export(&gpu.device, surface.snapshot.borrow().as_ref())?;
                for px in img.pixels_mut() {
                    let a = px[3] as u16;
                    for (ch, bg) in [245u16, 241, 234].iter().enumerate() {
                        px[ch] = (px[ch] as u16 + bg * (255 - a) / 255).min(255) as u8;
                    }
                    px[3] = 255;
                }
                image::imageops::replace(&mut weather_sheet, &img, (c_idx * 160) as i64, 0);
            }
            weather_sheet
                .save(root.join("shiba-3d-weather.png"))
                .map_err(|e| e.to_string())?;
            Ok(())
        }
    }
}
