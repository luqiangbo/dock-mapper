//! GPUI 与 FigCraft renderer 的唯一桥接点。
pub mod overlay;
pub mod pixel;
pub mod protocol;
pub mod view;
pub mod viewport;
pub mod worker;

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
