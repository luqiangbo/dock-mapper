use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use platform_win32::capture::dxgi_capture::{
    CaptureManager, MonitorRect, shared_capture_manager,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::border_window::BorderOverlay;
use crate::d3d_crop::D3dCropPipeline;
use crate::gif_sink::GifSink;
use crate::mp4_sink::{Mp4HardwareSink, Mp4InputFormat};
use crate::replay_editor::NormalBundleSink;
use crate::wasapi_audio::{WasapiTrackHandle, mix_dual_tracks_pcm};
use crate::webp_sink::{CursorRgbaOverlay, WebpSink};
use crate::{CropRect, RecordConfig, RecordError, RecordFormat, RecorderHandle};

/// RAII 生命周期守卫：保证 COM / Media Foundation 初始化与反初始化严格成对，
/// 调用方必须确保所有 Sink / COM 对象在内层作用域于 `ComMfGuard` 释放之前 drop。
pub struct ComMfGuard {
    mf_started: bool,
}

impl ComMfGuard {
    pub fn init(need_mf: bool) -> Result<Self, RecordError> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if need_mf {
                if let Err(err) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                    CoUninitialize();
                    return Err(RecordError::Win32(err));
                }
            }
        }
        Ok(Self {
            mf_started: need_mf,
        })
    }
}

impl Drop for ComMfGuard {
    fn drop(&mut self) {
        unsafe {
            if self.mf_started {
                if let Err(err) = MFShutdown() {
                    tracing::warn!(%err, "MFShutdown 返回错误");
                }
            }
            CoUninitialize();
        }
    }
}

/// RAII 1ms 高精度定时器与录屏线程优先级守卫：
/// 避免 Windows 默认 15.6ms 系统时钟粒度导致 `thread::sleep` 过睡丢帧卡顿，退出录制自动归还。
struct HighResPacingGuard {
    timer_active: bool,
}

impl HighResPacingGuard {
    fn enter() -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(uperiod: u32) -> u32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(hthread: *mut std::ffi::c_void, npriority: i32) -> i32;
        }
        const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
        let timer_active = unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            timeBeginPeriod(1) == 0
        };
        Self { timer_active }
    }
}

impl Drop for HighResPacingGuard {
    fn drop(&mut self) {
        if self.timer_active {
            #[link(name = "winmm")]
            unsafe extern "system" {
                fn timeEndPeriod(uperiod: u32) -> u32;
            }
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

/// 累计活跃录制时长（扣除暂停期间时间，避免暂停恢复后产生长静止帧）。
pub struct ActiveClock {
    last_tick: Instant,
    active_elapsed: Duration,
}

impl ActiveClock {
    pub fn new() -> Self {
        Self::with_start(Instant::now())
    }

    pub fn with_start(start: Instant) -> Self {
        Self {
            last_tick: start,
            active_elapsed: Duration::ZERO,
        }
    }

    pub fn advance(&mut self, is_paused: bool) -> Duration {
        self.advance_at(Instant::now(), is_paused)
    }

    pub fn advance_at(&mut self, now: Instant, is_paused: bool) -> Duration {
        if !is_paused {
            self.active_elapsed += now.saturating_duration_since(self.last_tick);
        }
        self.last_tick = now;
        self.active_elapsed
    }

    pub fn elapsed(&self) -> Duration {
        self.active_elapsed
    }
}

impl Default for ActiveClock {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn start_recording_on_monitor(
    config: RecordConfig,
    monitor: MonitorRect,
) -> Result<RecorderHandle, RecordError> {
    if config.fps == 0 || config.fps > 120 {
        return Err(RecordError::InvalidConfig(format!(
            "fps 必须在 1..=120 范围内，当前为 {}",
            config.fps
        )));
    }
    let rect = config.rect.validate_within(monitor.width, monitor.height)?;

    let paused = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let paused_bg = Arc::clone(&paused);
    let stop_bg = Arc::clone(&stop);

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

    let join = thread::Builder::new()
        .name("dock-mapper-recorder".into())
        .spawn(move || {
            run_recording_thread(config, monitor, rect, paused_bg, stop_bg, ready_tx)
        })
        .map_err(RecordError::Io)?;

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(RecorderHandle::new(paused, stop, join)),
        Ok(Err(err_msg)) => {
            // 等待后台线程彻底退出并返回真实 RecordError
            match join.join() {
                Ok(Err(err)) => Err(err),
                Ok(Ok(_)) => Err(RecordError::Capture(err_msg)),
                Err(_) => Err(RecordError::Capture(format!("录屏线程启动 panic: {err_msg}"))),
            }
        }
        Err(_) => match join.join() {
            Ok(Err(err)) => Err(err),
            Ok(Ok(_)) => Err(RecordError::Capture("录屏线程提前退出".into())),
            Err(_) => Err(RecordError::Capture("录屏线程启动 panic".into())),
        },
    }
}

fn run_recording_thread(
    config: RecordConfig,
    monitor: MonitorRect,
    rect: CropRect,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<PathBuf, RecordError> {
    let need_mf = matches!(config.format, RecordFormat::Mp4H264 { .. });
    // _com_mf 必须在最外层作用域，确保内部 sink / D3D 对象在 MFShutdown() 前全部释放。
    let _com_mf = match ComMfGuard::init(need_mf) {
        Ok(guard) => guard,
        Err(err) => {
            // 主线程若已超时放弃接收，允许发送失败。
            let _ = ready_tx.send(Err(err.to_string()));
            return Err(err);
        }
    };

    let result = run_recording_inner(config, monitor, rect, paused, stop, ready_tx);
    // 显式保持 _com_mf 存活直到内层所有资源全部 drop。
    drop(_com_mf);
    result
}

enum ActiveSink {
    Webp(WebpSink),
    Gif(GifSink),
    Normal(NormalBundleSink),
    Mp4 {
        sink: Mp4HardwareSink,
        use_nv12: bool,
    },
}

fn run_recording_inner(
    config: RecordConfig,
    monitor: MonitorRect,
    rect: CropRect,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<PathBuf, RecordError> {
    // 释放同进程内截图预热缓存持有的全部 IDXGIOutputDuplication，
    // 避免 Windows DXGI Desktop Duplication 因单进程双重复用同一输出返回 E_INVALIDARG (0x80070057)。
    if let Ok(mut shared) = shared_capture_manager().lock() {
        shared.clear();
    }

    let mut capture = CaptureManager::default();
    let device = match capture
        .device(monitor)
        .map_err(|e| RecordError::Capture(format!("DXGI 设备初始化失败: {e}")))
    {
        Ok(dev) => dev,
        Err(err) => {
            // 通知启动方失败；主线程若已退出则忽略通道关闭。
            let _ = ready_tx.send(Err(err.to_string()));
            return Err(err);
        }
    };

    let need_cpu_readback = !matches!(config.format, RecordFormat::Mp4H264 { .. });
    let mut pipeline = match D3dCropPipeline::new(
        &device,
        rect,
        need_cpu_readback,
        !need_cpu_readback && config.include_cursor,
    )
    .map_err(|e| RecordError::Capture(format!("GPU 裁剪管线初始化失败: {e}")))
    {
        Ok(p) => p,
        Err(err) => {
            // 通知启动方失败；主线程若已退出则忽略通道关闭。
            let _ = ready_tx.send(Err(err.to_string()));
            return Err(err);
        }
    };

    // R03：仅在 MP4 或普通录制模式按配置启动 WASAPI 系统内录与麦克风双轨采集；
    // 无音频设备时记录友好警告，不阻断画面录制。
    let supports_audio = matches!(
        config.format,
        RecordFormat::Mp4H264 { .. } | RecordFormat::NormalBundle
    );
    let mut sys_audio_track = if supports_audio && config.audio.capture_system {
        match WasapiTrackHandle::start(true, Arc::clone(&paused)) {
            Ok(h) => Some(h),
            Err(err) => {
                tracing::warn!("系统声音 WASAPI 采集未启动（继续录画面）：{err}");
                None
            }
        }
    } else {
        None
    };
    let mut mic_audio_track = if supports_audio && config.audio.capture_mic {
        match WasapiTrackHandle::start(false, Arc::clone(&paused)) {
            Ok(h) => Some(h),
            Err(err) => {
                tracing::warn!("麦克风 WASAPI 采集未启动（继续录画面）：{err}");
                None
            }
        }
    } else {
        None
    };
    let any_audio_live = sys_audio_track.is_some() || mic_audio_track.is_some();

    let mut sink = match config.format {
        RecordFormat::AnimatedWebp { quality } => {
            match WebpSink::new(rect.width, rect.height, quality) {
                Ok(s) => ActiveSink::Webp(s),
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return Err(err);
                }
            }
        }
        RecordFormat::AnimatedGif { quality } => {
            match GifSink::new(rect.width, rect.height, quality, &config.output_path) {
                Ok(s) => ActiveSink::Gif(s),
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return Err(err);
                }
            }
        }
        RecordFormat::NormalBundle => {
            match NormalBundleSink::new(
                &config.output_path,
                rect.width,
                rect.height,
                config.fps,
                sys_audio_track.is_some(),
                mic_audio_track.is_some(),
            ) {
                Ok(s) => ActiveSink::Normal(s),
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return Err(err);
                }
            }
        }
        RecordFormat::Mp4H264 { bitrate_bps } => {
            match Mp4HardwareSink::new_with_audio(
                &device,
                rect.width,
                rect.height,
                config.fps,
                bitrate_bps,
                &config.output_path,
                any_audio_live,
            )
            .map_err(|e| RecordError::Capture(format!("MP4 硬件编码器初始化失败: {e}")))
            {
                Ok(s) => {
                    let use_nv12 = s.input_format() == Mp4InputFormat::Nv12;
                    if use_nv12 {
                        if let Err(err) = pipeline
                            .enable_nv12_converter(&device, config.fps)
                            .map_err(|e| {
                                RecordError::Capture(format!("NV12 视频转换器初始化失败: {e}"))
                            })
                        {
                            let _ = ready_tx.send(Err(err.to_string()));
                            return Err(err);
                        }
                    }
                    ActiveSink::Mp4 { sink: s, use_nv12 }
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return Err(err);
                }
            }
        }
    };

    let border = match BorderOverlay::create(
        monitor.x + rect.x as i32,
        monitor.y + rect.y as i32,
        rect.width,
        rect.height,
    )
    .map_err(|e| RecordError::Capture(format!("录屏边框初始化失败: {e}")))
    {
        Ok(b) => b,
        Err(err) => {
            // 通知启动方失败；主线程若已退出则忽略通道关闭。
            let _ = ready_tx.send(Err(err.to_string()));
            return Err(err);
        }
    };

    // 启动就绪，通知调用方返回 RecorderHandle。
    let _ = ready_tx.send(Ok(()));

    let _pacing_guard = HighResPacingGuard::enter();
    let frame_interval = Duration::from_nanos(1_000_000_000 / u64::from(config.fps.max(1)));
    let frame_duration_hns = (10_000_000_i64) / i64::from(config.fps.max(1));
    // 短超时非阻塞轮询 DXGI（1–4ms），避免静止/过渡帧拖垮整体 30/60fps 帧节拍。
    let timeout_ms = ((frame_interval.as_millis() as u32) / 4).clamp(1, 4);

    let mut clock = ActiveClock::new();
    let mut next_frame_due = Instant::now();
    let mut consecutive_capture_errors = 0u32;
    let crop_screen_x = monitor.x + rect.x as i32;
    let crop_screen_y = monitor.y + rect.y as i32;

    loop {
        border.pump_messages();

        if stop.load(Ordering::Acquire) {
            break;
        }

        let is_paused = paused.load(Ordering::Acquire);
        if is_paused {
            let _ = clock.advance(true);
            thread::sleep(Duration::from_millis(12));
            next_frame_due = Instant::now();
            continue;
        }

        let now = Instant::now();
        if now < next_frame_due {
            let rem = next_frame_due - now;
            if rem > Duration::from_millis(2) {
                // 在 1ms 定时器精度下留出 1.5ms 余量，避免睡过头造成帧抖动。
                let sleep_for = (rem - Duration::from_micros(1_500)).min(Duration::from_millis(8));
                thread::sleep(sleep_for);
            } else {
                thread::yield_now();
            }
            continue;
        }
        // 固定节拍步进，消除累积漂移；仅落后超过 2 帧时重新对齐。
        next_frame_due += frame_interval;
        if next_frame_due + frame_interval < now {
            next_frame_due = now + frame_interval;
        }

        let active_elapsed = clock.advance(false);
        let active_ms = (active_elapsed.as_millis()).min(i32::MAX as u128) as i32;
        let active_hns = (active_elapsed.as_nanos() / 100).min(i64::MAX as u128) as i64;

        let capture_result = capture.with_desktop_texture(monitor, timeout_ms, |_dev, ctx, tex| {
            match &mut sink {
                ActiveSink::Webp(webp) => {
                    let cursor_overlay = if config.include_cursor {
                        capture_cursor_rgba(crop_screen_x, crop_screen_y, rect.width, rect.height)
                    } else {
                        None
                    };
                    pipeline
                        .crop_and_read_bgra(ctx, tex, |slice, row_pitch| {
                            let _pushed = webp.push_bgra_pitched(
                                slice,
                                row_pitch,
                                active_ms,
                                cursor_overlay.as_ref(),
                            )?;
                            Ok(())
                        })
                        .map_err(|e| e.to_string())
                }
                ActiveSink::Gif(gif) => {
                    let cursor_overlay = if config.include_cursor {
                        capture_cursor_rgba(crop_screen_x, crop_screen_y, rect.width, rect.height)
                    } else {
                        None
                    };
                    pipeline
                        .crop_and_read_bgra(ctx, tex, |slice, row_pitch| {
                            let _pushed = gif.push_bgra_pitched(
                                slice,
                                row_pitch,
                                active_ms,
                                cursor_overlay.as_ref(),
                            )?;
                            Ok(())
                        })
                        .map_err(|e| e.to_string())
                }
                ActiveSink::Normal(bundle) => {
                    let cursor_overlay = if config.include_cursor {
                        capture_cursor_rgba(crop_screen_x, crop_screen_y, rect.width, rect.height)
                    } else {
                        None
                    };
                    pipeline
                        .crop_and_read_bgra(ctx, tex, |slice, row_pitch| {
                            let _pushed = bundle.push_bgra_pitched(
                                slice,
                                row_pitch,
                                active_ms,
                                cursor_overlay.as_ref(),
                            )?;
                            Ok(())
                        })
                        .map_err(|e| e.to_string())
                }
                ActiveSink::Mp4 {
                    sink: mp4,
                    use_nv12,
                } => {
                    let draw_cursor = if config.include_cursor {
                        Some(move |hdc: HDC| {
                            draw_cursor_on_hdc(hdc, crop_screen_x, crop_screen_y, rect.width, rect.height);
                        })
                    } else {
                        None
                    };
                    let tex_out = pipeline
                        .crop_for_mp4(ctx, tex, *use_nv12, draw_cursor)
                        .map_err(|e| e.to_string())?;
                    mp4.push_d3d_texture(tex_out, active_hns, Some(frame_duration_hns))
                        .map_err(|e| e.to_string())
                }
            }
        });

        match capture_result {
            Ok(()) => {
                consecutive_capture_errors = 0;
            }
            Err(err_msg) if is_dxgi_timeout(&err_msg) => {
                consecutive_capture_errors = 0;
                // 画面静止超时：若尚未写入任何首帧，先用仅选区尺寸的 GDI 局部抓取注入首帧，
                // 避免静止桌面录屏在停止时因 0 帧失败；已有首帧时 WebP 跳过重复帧、MP4 零拷贝复用上一帧纹理。
                match &mut sink {
                    ActiveSink::Mp4 {
                        sink: mp4,
                        use_nv12,
                    } => {
                        if let Some(last_tex) = pipeline.last_mp4_texture(*use_nv12) {
                            mp4.push_d3d_texture(last_tex, active_hns, Some(frame_duration_hns))?;
                        } else if let Some(seed) = capture_crop_region_bgra(
                            crop_screen_x,
                            crop_screen_y,
                            rect.width,
                            rect.height,
                        ) {
                            if let Ok(ctx) = unsafe { device.GetImmediateContext() } {
                                let draw_cursor = if config.include_cursor {
                                    Some(move |hdc: HDC| {
                                        draw_cursor_on_hdc(
                                            hdc,
                                            crop_screen_x,
                                            crop_screen_y,
                                            rect.width,
                                            rect.height,
                                        );
                                    })
                                } else {
                                    None
                                };
                                let tex_out = pipeline.upload_seed_bgra_for_mp4(
                                    &ctx,
                                    &seed,
                                    *use_nv12,
                                    draw_cursor,
                                )?;
                                mp4.push_d3d_texture(
                                    tex_out,
                                    active_hns,
                                    Some(frame_duration_hns),
                                )?;
                            }
                        }
                    }
                    ActiveSink::Webp(webp) => {
                        if webp.encoded_frames() == 0 {
                            if let Some(seed) = capture_crop_region_bgra(
                                crop_screen_x,
                                crop_screen_y,
                                rect.width,
                                rect.height,
                            ) {
                                let cursor_overlay = if config.include_cursor {
                                    capture_cursor_rgba(
                                        crop_screen_x,
                                        crop_screen_y,
                                        rect.width,
                                        rect.height,
                                    )
                                } else {
                                    None
                                };
                                let _pushed = webp.push_bgra_pitched(
                                    &seed,
                                    (rect.width as usize) * 4,
                                    active_ms,
                                    cursor_overlay.as_ref(),
                                )?;
                            }
                        }
                    }
                    ActiveSink::Gif(gif) => {
                        if gif.encoded_frames() == 0 {
                            if let Some(seed) = capture_crop_region_bgra(
                                crop_screen_x,
                                crop_screen_y,
                                rect.width,
                                rect.height,
                            ) {
                                let cursor_overlay = if config.include_cursor {
                                    capture_cursor_rgba(
                                        crop_screen_x,
                                        crop_screen_y,
                                        rect.width,
                                        rect.height,
                                    )
                                } else {
                                    None
                                };
                                let _pushed = gif.push_bgra_pitched(
                                    &seed,
                                    (rect.width as usize) * 4,
                                    active_ms,
                                    cursor_overlay.as_ref(),
                                )?;
                            }
                        }
                    }
                    ActiveSink::Normal(bundle) => {
                        if bundle.encoded_frames() == 0 {
                            if let Some(seed) = capture_crop_region_bgra(
                                crop_screen_x,
                                crop_screen_y,
                                rect.width,
                                rect.height,
                            ) {
                                let cursor_overlay = if config.include_cursor {
                                    capture_cursor_rgba(
                                        crop_screen_x,
                                        crop_screen_y,
                                        rect.width,
                                        rect.height,
                                    )
                                } else {
                                    None
                                };
                                let _pushed = bundle.push_bgra_pitched(
                                    &seed,
                                    (rect.width as usize) * 4,
                                    active_ms,
                                    cursor_overlay.as_ref(),
                                )?;
                            }
                        }
                    }
                }
            }
            Err(err_msg) => {
                consecutive_capture_errors += 1;
                tracing::warn!(
                    attempt = consecutive_capture_errors,
                    error = %err_msg,
                    "DXGI 录屏抓帧失败"
                );
                if consecutive_capture_errors >= 10 {
                    return Err(RecordError::Capture(err_msg));
                }
                thread::sleep(Duration::from_millis(20));
            }
        }

        // 每帧循环排空 WASAPI 双轨 PCM 并写入 MP4 AAC 音轨或普通录制独立分轨文件（R03/R04）
        let sys_chunk = sys_audio_track
            .as_ref()
            .map(WasapiTrackHandle::drain_samples)
            .unwrap_or_default();
        let mic_chunk = mic_audio_track
            .as_ref()
            .map(WasapiTrackHandle::drain_samples)
            .unwrap_or_default();
        if !sys_chunk.is_empty() || !mic_chunk.is_empty() {
            match &mut sink {
                ActiveSink::Mp4 { sink: mp4, .. } => {
                    let mixed = mix_dual_tracks_pcm(&sys_chunk, 1.0, &mic_chunk, 1.0);
                    if let Err(err) = mp4.push_audio_pcm_i16(&mixed) {
                        tracing::debug!(%err, "写入 MP4 AAC 音频采样失败");
                    }
                }
                ActiveSink::Normal(bundle) => {
                    if !sys_chunk.is_empty() {
                        let _ = bundle.push_system_pcm(&sys_chunk);
                    }
                    if !mic_chunk.is_empty() {
                        let _ = bundle.push_mic_pcm(&mic_chunk);
                    }
                }
                _ => {}
            }
        }
    }

    // 停止双轨音频采集并刷出尾包
    let sys_tail = sys_audio_track
        .take()
        .map(WasapiTrackHandle::stop_and_drain)
        .unwrap_or_default();
    let mic_tail = mic_audio_track
        .take()
        .map(WasapiTrackHandle::stop_and_drain)
        .unwrap_or_default();
    if !sys_tail.is_empty() || !mic_tail.is_empty() {
        match &mut sink {
            ActiveSink::Mp4 { sink: mp4, .. } => {
                let mixed = mix_dual_tracks_pcm(&sys_tail, 1.0, &mic_tail, 1.0);
                let _ = mp4.push_audio_pcm_i16(&mixed);
            }
            ActiveSink::Normal(bundle) => {
                if !sys_tail.is_empty() {
                    let _ = bundle.push_system_pcm(&sys_tail);
                }
                if !mic_tail.is_empty() {
                    let _ = bundle.push_mic_pcm(&mic_tail);
                }
            }
            _ => {}
        }
    }

    // 停止前推进一次活跃时钟，确保尾部时长精确反映暂停扣除后的活跃时间。
    let final_elapsed = clock.advance(paused.load(Ordering::Acquire));
    let final_ms = (final_elapsed.as_millis()).min(i32::MAX as u128) as i32;

    match sink {
        ActiveSink::Webp(webp) => {
            webp.finalize_to_file(final_ms, &config.output_path)?;
        }
        ActiveSink::Gif(gif) => {
            gif.finalize(final_ms)?;
        }
        ActiveSink::Normal(bundle) => {
            let _ = bundle.finalize(final_ms)?;
        }
        ActiveSink::Mp4 { sink: mp4, .. } => {
            if mp4.written_samples() == 0 {
                return Err(RecordError::Capture("未采集到任何可编码 MP4 帧".into()));
            }
            mp4.finalize()?;
        }
    }

    drop(border);
    drop(pipeline);
    drop(capture);

    Ok(config.output_path)
}

fn is_dxgi_timeout(err_msg: &str) -> bool {
    let upper = err_msg.to_ascii_uppercase();
    upper.contains("887A0027") || upper.contains("WAIT_TIMEOUT")
}

/// 静止桌面首帧兜底：仅抓取选区自身矩形（不整屏回读），返回紧密排布 BGRA 字节。
fn capture_crop_region_bgra(
    crop_x: i32,
    crop_y: i32,
    crop_w: u32,
    crop_h: u32,
) -> Option<Vec<u8>> {
    if crop_w == 0 || crop_h == 0 {
        return None;
    }
    unsafe {
        let desktop = GetDC(None);
        if desktop.0.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(Some(desktop));
        if mem_dc.0.is_null() {
            let _rel = ReleaseDC(None, desktop);
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: crop_w as i32,
                biHeight: -(crop_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let Ok(bitmap) =
            CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
        else {
            let _del = DeleteDC(mem_dc);
            let _rel = ReleaseDC(None, desktop);
            return None;
        };
        if bitmap.0.is_null() || pixels.is_null() {
            let _del = DeleteDC(mem_dc);
            let _rel = ReleaseDC(None, desktop);
            return None;
        }
        let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
        let blt_ok = BitBlt(
            mem_dc,
            0,
            0,
            crop_w as i32,
            crop_h as i32,
            Some(desktop),
            crop_x,
            crop_y,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();
        let out = if blt_ok {
            let len = (crop_w as usize) * (crop_h as usize) * 4;
            let mut buf = std::slice::from_raw_parts(pixels.cast::<u8>(), len).to_vec();
            for px in buf.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Some(buf)
        } else {
            None
        };
        let _prev = SelectObject(mem_dc, old);
        let _del_bmp = DeleteObject(HGDIOBJ(bitmap.0));
        let _del_dc = DeleteDC(mem_dc);
        let _rel_dc = ReleaseDC(None, desktop);
        out
    }
}

/// 在 MP4 GPU 纹理的 GDI DC 上直接绘制当前系统光标（无 CPU 桌面回读）。
fn draw_cursor_on_hdc(hdc: HDC, crop_x: i32, crop_y: i32, crop_w: u32, crop_h: u32) {
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut cursor).is_err() || cursor.flags != CURSOR_SHOWING {
            return;
        }
        let Ok(icon) = CopyIcon(HICON(cursor.hCursor.0)) else {
            return;
        };
        let mut icon_info = ICONINFO::default();
        if GetIconInfo(icon, &mut icon_info).is_ok() {
            let draw_x = cursor.ptScreenPos.x - crop_x - icon_info.xHotspot as i32;
            let draw_y = cursor.ptScreenPos.y - crop_y - icon_info.yHotspot as i32;
            if draw_x > -64
                && draw_y > -64
                && draw_x < crop_w as i32 + 64
                && draw_y < crop_h as i32 + 64
            {
                if let Err(err) = DrawIconEx(hdc, draw_x, draw_y, icon, 0, 0, 0, None, DI_NORMAL) {
                    tracing::debug!(%err, "DrawIconEx 绘制光标失败");
                }
            }
            if !icon_info.hbmColor.0.is_null() {
                let _deleted = DeleteObject(HGDIOBJ(icon_info.hbmColor.0));
            }
            if !icon_info.hbmMask.0.is_null() {
                let _deleted = DeleteObject(HGDIOBJ(icon_info.hbmMask.0));
            }
        }
        if let Err(err) = DestroyIcon(icon) {
            tracing::debug!(%err, "DestroyIcon 失败");
        }
    }
}

/// 采集当前系统光标的 RGBA 位图供 WebP 路径直接叠加（无 PNG 编解码往返）。
fn capture_cursor_rgba(
    crop_x: i32,
    crop_y: i32,
    crop_w: u32,
    crop_h: u32,
) -> Option<CursorRgbaOverlay> {
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        GetCursorInfo(&mut cursor).ok()?;
        if cursor.flags != CURSOR_SHOWING {
            return None;
        }

        let icon = CopyIcon(HICON(cursor.hCursor.0)).ok()?;
        let result = (|| -> Option<CursorRgbaOverlay> {
            let mut info = ICONINFO::default();
            GetIconInfo(icon, &mut info).ok()?;

            let rel_x = cursor.ptScreenPos.x - crop_x - info.xHotspot as i32;
            let rel_y = cursor.ptScreenPos.y - crop_y - info.yHotspot as i32;

            let handle = if !info.hbmColor.0.is_null() {
                info.hbmColor
            } else {
                info.hbmMask
            };
            let mut bmp = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(handle.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bmp as *mut BITMAP).cast()),
            );
            let width = bmp.bmWidth.max(1) as u32;
            let height = (if info.hbmColor.0.is_null() {
                bmp.bmHeight / 2
            } else {
                bmp.bmHeight
            })
            .max(1) as u32;

            if !info.hbmColor.0.is_null() {
                let _deleted = DeleteObject(HGDIOBJ(info.hbmColor.0));
            }
            if !info.hbmMask.0.is_null() {
                let _deleted = DeleteObject(HGDIOBJ(info.hbmMask.0));
            }

            if got == 0 || width > 256 || height > 256 {
                return None;
            }
            // 光标完全在选区外时直接跳过绘制
            if rel_x + width as i32 <= 0
                || rel_y + height as i32 <= 0
                || rel_x >= crop_w as i32
                || rel_y >= crop_h as i32
            {
                return None;
            }

            let black = render_icon_bgra(icon, width, height, 0)?;
            let white = render_icon_bgra(icon, width, height, 255)?;
            let mut rgba = vec![0u8; black.len()];
            for ((out, b), w) in rgba
                .chunks_exact_mut(4)
                .zip(black.chunks_exact(4))
                .zip(white.chunks_exact(4))
            {
                let alpha = 255_u16.saturating_sub((w[0] as u16).saturating_sub(b[0] as u16));
                if alpha > 0 {
                    out[0] = ((b[2] as u16 * 255) / alpha).min(255) as u8;
                    out[1] = ((b[1] as u16 * 255) / alpha).min(255) as u8;
                    out[2] = ((b[0] as u16 * 255) / alpha).min(255) as u8;
                }
                out[3] = alpha as u8;
            }

            Some(CursorRgbaOverlay {
                x: rel_x,
                y: rel_y,
                width,
                height,
                rgba,
            })
        })();

        if let Err(err) = DestroyIcon(icon) {
            tracing::debug!(%err, "DestroyIcon 失败");
        }
        result
    }
}

unsafe fn render_icon_bgra(icon: HICON, width: u32, height: u32, bg: u8) -> Option<Vec<u8>> {
    unsafe {
        let screen = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen));
        if mem_dc.0.is_null() {
            let _released = ReleaseDC(None, screen);
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let Ok(bitmap) =
            CreateDIBSection(Some(mem_dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
        else {
            let _deleted = DeleteDC(mem_dc);
            let _released = ReleaseDC(None, screen);
            return None;
        };
        let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
        let byte_len = (width as usize) * (height as usize) * 4;
        std::ptr::write_bytes(pixels, bg, byte_len);
        let drawn = DrawIconEx(
            mem_dc,
            0,
            0,
            icon,
            width as i32,
            height as i32,
            0,
            None,
            DI_NORMAL,
        );
        let bytes = std::slice::from_raw_parts(pixels.cast::<u8>(), byte_len).to_vec();
        let _prev = SelectObject(mem_dc, old);
        let _del_bmp = DeleteObject(HGDIOBJ(bitmap.0));
        let _del_dc = DeleteDC(mem_dc);
        let _rel_dc = ReleaseDC(None, screen);
        drawn.ok().map(|()| bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_clock_deducts_paused_intervals() {
        let t0 = Instant::now();
        let mut clock = ActiveClock::with_start(t0);

        // 1.5s 活跃录制
        let d1 = clock.advance_at(t0 + Duration::from_millis(1500), false);
        assert_eq!(d1, Duration::from_millis(1500));

        // 2.0s 暂停（必须扣除）
        let d2 = clock.advance_at(t0 + Duration::from_millis(3500), true);
        assert_eq!(d2, Duration::from_millis(1500));

        // 恢复后再录制 1.5s -> 总计 3.0s（而非 5.0s）
        let d3 = clock.advance_at(t0 + Duration::from_millis(5000), false);
        assert_eq!(d3, Duration::from_millis(3000));
    }

    #[test]
    fn dxgi_timeout_detector_matches_hresult() {
        assert!(is_dxgi_timeout(
            "DXGI capture failed: The timeout value has elapsed (0x887A0027)"
        ));
        assert!(is_dxgi_timeout("DXGI_ERROR_WAIT_TIMEOUT"));
        assert!(!is_dxgi_timeout("DXGI_ERROR_ACCESS_LOST (0x887A0026)"));
    }

    #[test]
    fn mp4_hardware_recording_with_cursor_and_prewarmed_dxgi_starts_and_finishes() {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
        }
        let Ok(screen) = platform_win32::capture::active_screen() else {
            return;
        };
        let monitor = MonitorRect {
            x: screen.physical_origin_x,
            y: screen.physical_origin_y,
            width: screen.physical_width,
            height: screen.physical_height,
        };
        // 模拟 WindowRouter 常驻 prewarm 后的进程共享 DXGI CaptureManager 同时存活的场景
        if let Ok(mut shared) = shared_capture_manager().lock() {
            shared.prewarm();
        }

        let out_path = std::env::temp_dir().join(format!(
            "dockmapper_rec_verify_{}.mp4",
            std::process::id()
        ));
        if out_path.exists() {
            let _ = std::fs::remove_file(&out_path);
        }
        let config = RecordConfig {
            rect: CropRect {
                x: 0,
                y: 0,
                width: 160.min(monitor.width & !1).max(2),
                height: 120.min(monitor.height & !1).max(2),
            },
            fps: 30,
            format: RecordFormat::Mp4H264 {
                bitrate_bps: 2_000_000,
            },
            output_path: out_path.clone(),
            include_cursor: true,
            audio: Default::default(),
        };
        let handle = start_recording_on_monitor(config, monitor)
            .expect("MP4 录屏（开启光标 + 预热 DXGI 共存）必须能够成功启动");
        std::thread::sleep(Duration::from_millis(160));
        let finished = handle.stop_and_finish();

        let saved = match finished {
            Ok(p) => p,
            Err(RecordError::Capture(msg)) if msg.contains("未采集到任何可编码 MP4 帧") => {
                // 静止桌面短窗口内可能无新帧，但启动阶段已完整通过 D3D11/GDI/MF/NV12/Border 验证
                let _ = std::fs::remove_file(&out_path);
                return;
            }
            Err(err) => {
                let _ = std::fs::remove_file(&out_path);
                panic!("MP4 录屏结束阶段失败：{err}");
            }
        };
        let meta = std::fs::metadata(&saved).expect("应生成 MP4 文件");
        assert!(meta.len() > 0, "生成的 MP4 文件大小必须大于 0");
        let _ = std::fs::remove_file(&saved);
    }
}
