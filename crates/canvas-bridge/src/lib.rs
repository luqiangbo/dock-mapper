//! GPUI 与 FigCraft renderer 的唯一桥接点。
pub mod overlay;
pub mod pixel;
pub mod protocol;
pub mod view;
pub mod viewport;
pub mod worker;

struct RenderImageBgraSource {
    image: std::sync::Arc<gpui_kit::gpui::RenderImage>,
    width: u32,
    height: u32,
    scale: f32,
}

impl core_session::CaptureBgraSource for RenderImageBgraSource {
    fn width(&self) -> u32 {
        self.width
    }
    fn height(&self) -> u32 {
        self.height
    }
    fn scale_factor(&self) -> f32 {
        self.scale
    }
    fn bgra_bytes(&self) -> Option<&[u8]> {
        self.image.as_bytes(0)
    }
}

/// 极速零拷贝构建截图会话：
/// 直接将 DXGI/GDI BGRA 字节封装为常驻 GPU `RenderImage`（零克隆、零 BGRA↔RGBA 转换、零首帧 PNG 编码），
/// 并以只读共享源挂接到 `CoreSession`，延迟到美化/译图/转工作台时再按需写入底图 Frame。
pub fn fast_capture_session_from_bgra(
    frame: platform_win32::capture::dxgi_capture::BgraFrame,
    scale: f32,
) -> Result<
    (
        std::sync::Arc<core_session::CoreSession>,
        protocol::FrameSource,
    ),
    String,
> {
    let t0 = std::time::Instant::now();
    let width = frame.width;
    let height = frame.height;
    let image = pixel::bgra_to_render_image(width, height, frame.bytes)?;
    let session = std::sync::Arc::new(core_session::CoreSession::new());
    session.set_capture_source(std::sync::Arc::new(RenderImageBgraSource {
        image: std::sync::Arc::clone(&image),
        width,
        height,
        scale: scale.max(0.5),
    }))?;
    tracing::debug!(
        target: "dock_mapper::capture_perf",
        width,
        height,
        elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0,
        "fast_capture_session_from_bgra 完成（零拷贝/零PNG编码）"
    );
    Ok((
        session,
        protocol::FrameSource::RawCapture {
            image,
            size_px: [width, height],
        },
    ))
}

/// 将新 BGRA 帧构造成 `(RenderImage, CaptureBgraSource)`，供截图态 `F5` 刷新、开关光标或切换历史底图复用。
pub fn build_raw_capture_from_bgra(
    frame: platform_win32::capture::dxgi_capture::BgraFrame,
    scale: f32,
) -> Result<
    (
        std::sync::Arc<gpui_kit::gpui::RenderImage>,
        std::sync::Arc<dyn core_session::CaptureBgraSource>,
    ),
    String,
> {
    let width = frame.width;
    let height = frame.height;
    let image = pixel::bgra_to_render_image(width, height, frame.bytes)?;
    let source: std::sync::Arc<dyn core_session::CaptureBgraSource> =
        std::sync::Arc::new(RenderImageBgraSource {
            image: std::sync::Arc::clone(&image),
            width,
            height,
            scale: scale.max(0.5),
        });
    Ok((image, source))
}

/// 接收 DXGI 已完成回读的截图首帧；RawCapture 可先上屏，文档只存于 CoreSession。
pub fn session_from_bgra(
    frame: platform_win32::capture::dxgi_capture::BgraFrame,
    scale: f32,
) -> Result<
    (
        std::sync::Arc<core_session::CoreSession>,
        protocol::FrameSource,
    ),
    String,
> {
    let mut rgba = frame.bytes.clone();
    pixel::rgba_to_bgra(&mut rgba); // R/B 交换对称：此处 BGRA → RGBA。
    let image =
        image::RgbaImage::from_raw(frame.width, frame.height, rgba).ok_or("截图帧长度错误")?;
    let session = std::sync::Arc::new(core_session::CoreSession::new());
    session.inject_screenshot(&image, scale, [0.0, 0.0])?;
    let image = pixel::bgra_to_render_image(frame.width, frame.height, frame.bytes)?;
    Ok((
        session,
        protocol::FrameSource::RawCapture {
            image,
            size_px: [frame.width, frame.height],
        },
    ))
}

/// 平台写入只接收 core-session 已转换为 sRGB 的 straight RGBA。
pub fn copy_node_to_clipboard(
    session: &core_session::CoreSession,
    node: core_session::session::LayerId,
    scale: f64,
) -> Result<(), String> {
    session.copy_to_clipboard(node, scale, platform_win32::capture::clipboard::write_rgba)
}
