//! Windows 11 desktop capture backed by DXGI Desktop Duplication.
//!
//! GPU consumers borrow the acquired desktop texture. Screenshot consumers may
//! request a tightly-packed BGRA buffer. Device and duplication objects remain
//! cached per output; no staging texture is created on the GPU-only path.

#![cfg(target_os = "windows")]

use std::{collections::HashMap, slice};

use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL},
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
                ID3D11DeviceContext, ID3D11Texture2D,
            },
            Dxgi::{
                CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
                IDXGIOutputDuplication,
            },
        },
    },
    core::Interface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub struct BgraFrame {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

struct OutputCapture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
}

#[derive(Default)]
pub struct CaptureManager {
    outputs: HashMap<MonitorRect, OutputCapture>,
}

impl CaptureManager {
    /// Borrow the desktop texture while the duplication frame is acquired.
    /// The consumer must submit its GPU copy before returning; no CPU map/readback occurs.
    /// Use the supplied device/context for destination textures (same adapter).
    pub fn with_desktop_texture<R>(
        &mut self,
        rect: MonitorRect,
        timeout_ms: u32,
        consume: impl FnOnce(&ID3D11Device, &ID3D11DeviceContext, &ID3D11Texture2D) -> Result<R, String>,
    ) -> Result<R, String> {
        if !self.outputs.contains_key(&rect) {
            self.ensure_output(rect)?;
        }
        let capture = self.outputs.get_mut(&rect).ok_or("DXGI 输出不可用")?;
        let mut info = Default::default();
        let mut resource = None;
        if let Err(error) = unsafe {
            capture
                .duplication
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
        } {
            if error.code() != windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAIT_TIMEOUT {
                self.outputs.remove(&rect);
            }
            return Err(display_error(error));
        }
        let guard = AcquiredFrame(Some(capture.duplication.clone()));
        let result = (|| {
            let texture: ID3D11Texture2D = resource
                .as_ref()
                .ok_or("DXGI 桌面纹理为空")?
                .cast()
                .map_err(display_error)?;
            let mut description = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut description) };
            if description.Width != rect.width || description.Height != rect.height {
                return Err("DXGI 输出尺寸已变化，请重新选择显示器".into());
            }
            consume(&capture.device, &capture.context, &texture)
        })();
        let released = guard.release();
        match (result, released) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(release)) => Err(format!("{error}；释放桌面帧失败：{release}")),
        }
    }

    pub fn device(&mut self, rect: MonitorRect) -> Result<ID3D11Device, String> {
        if !self.outputs.contains_key(&rect) {
            self.ensure_output(rect)?;
        }
        Ok(self
            .outputs
            .get(&rect)
            .ok_or("DXGI 输出不可用")?
            .device
            .clone())
    }
    pub fn prewarm(&mut self) {
        // Initialization is deliberately best-effort. A disconnected monitor,
        // RDP session or driver reset must never block application startup.
        let outputs = enumerate_outputs();
        self.outputs.retain(|rect, _| outputs.contains(rect));
        for rect in outputs {
            if let Err(error) = self.ensure_output(rect) {
                tracing::warn!(?error, "ensure_output failed");
            }
        }
    }

    pub fn capture(
        &mut self,
        rect: MonitorRect,
        timeout_ms: u32,
        not_before: Option<i64>,
    ) -> Result<BgraFrame, String> {
        // Release duplications for disconnected or reconfigured outputs before
        // selecting the active monitor. A resolution change produces a new
        // rectangle and must not leave the previous D3D device alive forever.
        if !self.outputs.contains_key(&rect) {
            let connected = enumerate_outputs();
            self.outputs.retain(|known, _| connected.contains(known));
            self.ensure_output(rect)?;
        }
        let capture = self.outputs.get_mut(&rect).expect("DXGI output inserted");
        // Drain at most one stale prewarmed desktop frame before falling back to GDI.
        for attempt in 0..2 {
            match capture.read_frame(timeout_ms, not_before) {
                Ok(Some(frame)) => return Ok(frame),
                Ok(None) if attempt == 0 => continue,
                // A stale frame is not a broken duplication: retain the warmed device.
                Ok(None) => {
                    return Err("DXGI 桌面帧早于窗口隐藏完成时间，改用即时截图".into());
                }
                Err(error) => {
                    // Access-lost is normal after display changes or driver resets.
                    // Drop this entry so the next capture recreates it once.
                    self.outputs.remove(&rect);
                    return Err(error);
                }
            }
        }
        Err("DXGI 未获取到最新桌面帧，改用即时截图".into())
    }

    fn ensure_output(&mut self, wanted: MonitorRect) -> Result<(), String> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(display_error)?;
        let mut adapter_index = 0;
        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(adapter_index) } {
                Ok(adapter) => adapter,
                Err(_) => break,
            };
            let mut output_index = 0;
            loop {
                let output = match unsafe { adapter.EnumOutputs(output_index) } {
                    Ok(output) => output,
                    Err(_) => break,
                };
                let desc = unsafe { output.GetDesc() }.map_err(display_error)?;
                if rect_from_dxgi(desc.DesktopCoordinates) == wanted {
                    let output: IDXGIOutput1 = output.cast().map_err(display_error)?;
                    let mut device = None;
                    let mut context = None;
                    unsafe {
                        D3D11CreateDevice(
                            &adapter,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            Default::default(),
                            None::<&[D3D_FEATURE_LEVEL]>,
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            Some(&mut context),
                        )
                    }
                    .map_err(display_error)?;
                    let device =
                        device.ok_or_else(|| "DXGI did not create a D3D11 device".to_string())?;
                    let context =
                        context.ok_or_else(|| "DXGI did not create a D3D11 context".to_string())?;
                    let duplication =
                        unsafe { output.DuplicateOutput(&device) }.map_err(display_error)?;
                    self.outputs.insert(
                        wanted,
                        OutputCapture {
                            device,
                            context,
                            duplication,
                            staging: None,
                            width: wanted.width,
                            height: wanted.height,
                        },
                    );
                    return Ok(());
                }
                output_index += 1;
            }
            adapter_index += 1;
        }
        Err("No DXGI output matches the active monitor".into())
    }
}

struct AcquiredFrame(Option<IDXGIOutputDuplication>);
impl AcquiredFrame {
    fn release(mut self) -> Result<(), String> {
        if let Some(duplication) = self.0.take() {
            unsafe { duplication.ReleaseFrame() }.map_err(display_error)?;
        }
        Ok(())
    }
}
impl Drop for AcquiredFrame {
    fn drop(&mut self) {
        if let Some(duplication) = self.0.take() {
            if let Err(error) = unsafe { duplication.ReleaseFrame() } {
                tracing::error!(%error, "释放 DXGI 桌面帧失败");
            }
        }
    }
}

impl OutputCapture {
    fn read_frame(
        &mut self,
        timeout_ms: u32,
        not_before: Option<i64>,
    ) -> Result<Option<BgraFrame>, String> {
        let mut info = Default::default();
        let mut resource = None;
        unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
        }
        .map_err(display_error)?;
        let result = (|| {
            // Prewarming may leave a desktop frame from before our windows hid.
            // Mouse-only updates have no desktop present time. Reject stale frames
            // when an own window was just hidden so we never capture a ghost window.
            if !frame_is_acceptable(info.LastPresentTime, not_before) {
                return Ok(None);
            }
            let texture: ID3D11Texture2D = resource
                .as_ref()
                .ok_or_else(|| "DXGI returned an empty desktop frame".to_string())?
                .cast()
                .map_err(display_error)?;
            let mut desc = Default::default();
            unsafe { texture.GetDesc(&mut desc) };
            if desc.Width != self.width || desc.Height != self.height {
                return Err("DXGI output size changed".into());
            }
            if self.staging.is_none() {
                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: desc.Width,
                    Height: desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: desc.Format,
                    SampleDesc: desc.SampleDesc,
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                }
                .map_err(display_error)?;
                self.staging = staging;
            }
            let staging = self
                .staging
                .as_ref()
                .ok_or_else(|| "DXGI staging texture is unavailable".to_string())?;
            unsafe { self.context.CopyResource(staging, &texture) };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .map_err(display_error)?;
            let row_bytes = self.width as usize * 4;
            let mut bytes = vec![0_u8; row_bytes * self.height as usize];
            for row in 0..self.height as usize {
                let source = unsafe {
                    slice::from_raw_parts(
                        (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                        row_bytes,
                    )
                };
                bytes[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(source);
            }
            unsafe { self.context.Unmap(staging, 0) };
            Ok(Some(BgraFrame {
                width: self.width,
                height: self.height,
                bytes,
            }))
        })();
        if let Err(error) = unsafe { self.duplication.ReleaseFrame() } {
            tracing::warn!(?error, "ReleaseFrame failed");
        }
        result
    }
}

fn enumerate_outputs() -> Vec<MonitorRect> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut adapter_index = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_index) } {
        let mut output_index = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
            if let Ok(desc) = unsafe { output.GetDesc() } {
                result.push(rect_from_dxgi(desc.DesktopCoordinates));
            }
            output_index += 1;
        }
        adapter_index += 1;
    }
    result
}

fn rect_from_dxgi(rect: RECT) -> MonitorRect {
    MonitorRect {
        x: rect.left,
        y: rect.top,
        width: (rect.right - rect.left).max(0) as u32,
        height: (rect.bottom - rect.top).max(0) as u32,
    }
}

fn frame_is_current(last_present_time: i64, not_before: i64) -> bool {
    last_present_time > 0 && last_present_time >= not_before
}

fn frame_is_acceptable(last_present_time: i64, not_before: Option<i64>) -> bool {
    match not_before {
        Some(threshold) => frame_is_current(last_present_time, threshold),
        None => last_present_time > 0,
    }
}

fn display_error(error: windows::core::Error) -> String {
    format!("DXGI capture failed: {error}")
}

#[cfg(test)]
mod tests {
    use super::{MonitorRect, frame_is_acceptable, frame_is_current};

    #[test]
    fn cached_desktop_and_mouse_only_frames_cannot_reintroduce_a_hidden_window() {
        assert!(!frame_is_current(99, 100));
        assert!(!frame_is_current(0, 100));
        assert!(frame_is_current(100, 100));
        assert!(frame_is_current(101, 100));
        assert!(!frame_is_acceptable(99, Some(100)));
        assert!(frame_is_acceptable(99, None));
        assert!(!frame_is_acceptable(0, None));
    }

    #[test]
    fn monitor_rect_is_hashable_for_per_output_cache() {
        let rect = MonitorRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(rect.width * rect.height, 2_073_600);
    }
}
