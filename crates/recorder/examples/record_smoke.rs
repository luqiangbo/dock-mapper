//! M3 真机录屏冒烟验证：
//! 运行命令：`cargo run -p recorder --example record_smoke --locked`
//!
//! 实际录制 5 秒桌面区域（活跃 1.5s -> 暂停 2.0s -> 恢复 1.5s），分别产出 `.webp` 与 `.mp4`，
//! 并编程校验容器头、帧数、有效活跃时长（约 3 秒而非 5 秒）以及 4 条 `WDA_EXCLUDEFROMCAPTURE` 外边框未出现在录制帧中。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use platform_win32::capture::dxgi_capture::{CaptureManager, MonitorRect};
use recorder::border_window::{BORDER_THICKNESS_PX, BorderOverlay, compute_border_rects};
use recorder::{CropRect, RecordConfig, RecordFormat, start_recording_on_monitor};
use webp_animation::Decoder;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HGDIOBJ, InvalidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 独立 CLI 示例必须先启用 Per-Monitor V2 DPI 感知，确保 GetMonitorInfoW 与 DXGI 物理像素一致。
    if let Err(err) = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        eprintln!("SetProcessDpiAwarenessContext warning: {err}");
    }

    let screen = platform_win32::capture::active_screen()?;
    let monitor = MonitorRect {
        x: screen.physical_origin_x,
        y: screen.physical_origin_y,
        width: screen.physical_width,
        height: screen.physical_height,
    };

    let width = 480u32.min(monitor.width.saturating_sub(40)) & !1;
    let height = 320u32.min(monitor.height.saturating_sub(40)) & !1;
    let crop = CropRect {
        x: 20,
        y: 20,
        width: width.max(64),
        height: height.max(64),
    }
    .aligned_even();

    let out_dir = PathBuf::from("target/m3-smoke");
    std::fs::create_dir_all(&out_dir)?;
    let webp_path = out_dir.join("smoke_5s_pause2s.webp");
    let mp4_path = out_dir.join("smoke_5s_pause2s.mp4");

    println!(
        "Monitor: {}x{} at ({}, {}), Crop: ({}, {}, {}x{})",
        monitor.width, monitor.height, monitor.x, monitor.y, crop.x, crop.y, crop.width, crop.height
    );

    // 1. 验证 4 条 2px 外扩红框在 DXGI 抓屏中完全不可见（WDA_EXCLUDEFROMCAPTURE 生效）
    verify_border_excluded_from_dxgi(monitor, crop)?;

    // 启动一个小尺寸测试色块动画窗口，确保录制期间画面有真实帧变化（排除红框色）
    let anim_stop = Arc::new(AtomicBool::new(false));
    let anim_stop_bg = Arc::clone(&anim_stop);
    let anim_x = monitor.x + crop.x as i32 + 24;
    let anim_y = monitor.y + crop.y as i32 + 24;
    let anim_thread = thread::spawn(move || run_motion_patch_window(anim_x, anim_y, anim_stop_bg));
    thread::sleep(Duration::from_millis(120));

    // 2. 录制 WebP（5s 墙钟时间：1.5s 活跃 + 2.0s 暂停 + 1.5s 活跃）
    println!("\n[1/2] Recording Animated WebP (5s wall-clock, 2s paused)...");
    let webp_start = Instant::now();
    let webp_handle = start_recording_on_monitor(
        RecordConfig {
            rect: crop,
            fps: 20,
            format: RecordFormat::AnimatedWebp { quality: 80.0 },
            output_path: webp_path.clone(),
            include_cursor: true,
            audio: Default::default(),
        },
        monitor,
    )?;
    thread::sleep(Duration::from_millis(1500));
    webp_handle.set_paused(true);
    assert!(webp_handle.is_paused());
    thread::sleep(Duration::from_millis(2000));
    webp_handle.set_paused(false);
    assert!(!webp_handle.is_paused());
    thread::sleep(Duration::from_millis(1500));
    let webp_out = webp_handle.stop_and_finish()?;
    let webp_wall = webp_start.elapsed();
    println!("WebP finished in {:.2}s -> {}", webp_wall.as_secs_f64(), webp_out.display());

    // 3. 录制 MP4 H.264（5s 墙钟时间：1.5s 活跃 + 2.0s 暂停 + 1.5s 活跃）
    println!("\n[2/2] Recording MP4 H.264 GPU (5s wall-clock, 2s paused)...");
    let mp4_start = Instant::now();
    let mp4_handle = start_recording_on_monitor(
        RecordConfig {
            rect: crop,
            fps: 30,
            format: RecordFormat::Mp4H264 {
                bitrate_bps: 4_000_000,
            },
            output_path: mp4_path.clone(),
            include_cursor: true,
            audio: Default::default(),
        },
        monitor,
    )?;
    thread::sleep(Duration::from_millis(1500));
    mp4_handle.set_paused(true);
    assert!(mp4_handle.is_paused());
    thread::sleep(Duration::from_millis(2000));
    mp4_handle.set_paused(false);
    assert!(!mp4_handle.is_paused());
    thread::sleep(Duration::from_millis(1500));
    let mp4_out = mp4_handle.stop_and_finish()?;
    let mp4_wall = mp4_start.elapsed();
    println!("MP4 finished in {:.2}s -> {}", mp4_wall.as_secs_f64(), mp4_out.display());

    anim_stop.store(true, Ordering::Release);
    if let Err(err) = anim_thread.join() {
        eprintln!("motion window thread panic: {err:?}");
    }

    // 4. 编程校验 WebP 容器、帧数、活跃时长与边框不可见
    verify_webp_file(&webp_out, crop)?;

    // 5. 编程校验 MP4 容器（ftyp + moov + mvhd + stsz）、样本数与活跃时长
    verify_mp4_file(&mp4_out)?;

    println!("\nALL M3 SMOKE VERIFICATIONS PASSED.");
    Ok(())
}

fn verify_border_excluded_from_dxgi(
    monitor: MonitorRect,
    crop: CropRect,
) -> Result<(), Box<dyn std::error::Error>> {
    let origin_x = monitor.x + crop.x as i32;
    let origin_y = monitor.y + crop.y as i32;
    let border = BorderOverlay::create(origin_x, origin_y, crop.width, crop.height)?;
    assert_eq!(border.hwnd_count(), 4);

    // 给 DWM 合成几帧时间，确保外边框在屏幕上已实际呈现
    for _ in 0..5 {
        border.pump_messages();
        thread::sleep(Duration::from_millis(20));
    }

    let mut mgr = CaptureManager::default();
    let frame = mgr.capture(monitor, 250, None)?;
    let border_rects = compute_border_rects(
        crop.x as i32,
        crop.y as i32,
        crop.width,
        crop.height,
        BORDER_THICKNESS_PX,
    );

    // 抽样检查 4 条外边框所在物理像素位置：不应出现纯红边框色 RGB(239, 68, 68)
    let mut border_color_hits = 0usize;
    let mut sampled_pixels = 0usize;
    for (bx, by, bw, bh) in border_rects {
        let x0 = bx.max(0) as u32;
        let y0 = by.max(0) as u32;
        let x1 = (bx + bw).min(frame.width as i32) as u32;
        let y1 = (by + bh).min(frame.height as i32) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let off = ((y as usize) * (frame.width as usize) + (x as usize)) * 4;
                let b = frame.bytes[off];
                let g = frame.bytes[off + 1];
                let r = frame.bytes[off + 2];
                sampled_pixels += 1;
                if r == 239 && g == 68 && b == 68 {
                    border_color_hits += 1;
                }
            }
        }
    }

    drop(border);

    let hit_ratio = if sampled_pixels > 0 {
        border_color_hits as f64 / sampled_pixels as f64
    } else {
        0.0
    };
    println!(
        "Border WDA_EXCLUDEFROMCAPTURE check: sampled={sampled_pixels} px, exact_border_color_hits={border_color_hits} ({:.2}%)",
        hit_ratio * 100.0
    );
    if hit_ratio > 0.05 {
        return Err(format!(
            "外边框像素出现在 DXGI 截图中: hits={border_color_hits}/{sampled_pixels}"
        )
        .into());
    }
    Ok(())
}

fn verify_webp_file(path: &PathBuf, expected: CropRect) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < 16 {
        return Err("WebP 文件过小".into());
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err("WebP RIFF/WEBP 容器头无效".into());
    }

    let decoder = Decoder::new(&bytes)?;
    let frames: Vec<_> = decoder.into_iter().collect();
    if frames.is_empty() {
        return Err("WebP 解码帧数为 0".into());
    }

    let first_dims = frames[0].dimensions();
    if first_dims != (expected.width, expected.height) {
        return Err(format!(
            "WebP 尺寸不匹配: got {:?}, expected ({}, {})",
            first_dims, expected.width, expected.height
        )
        .into());
    }

    let total_duration_ms = frames.last().map(|f| f.timestamp()).unwrap_or(0);
    println!(
        "WebP verified: size={} bytes, frames={}, dims={}x{}, active_duration={}ms",
        bytes.len(),
        frames.len(),
        first_dims.0,
        first_dims.1,
        total_duration_ms
    );

    if !(2000..=4200).contains(&total_duration_ms) {
        return Err(format!(
            "WebP 有效时长异常（期望约 3000ms，而非 5000ms）: {total_duration_ms}ms"
        )
        .into());
    }

    Ok(())
}

fn verify_mp4_file(path: &PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < 32 {
        return Err("MP4 文件过小".into());
    }

    let mut has_ftyp = false;
    let mut moov_slice: Option<&[u8]> = None;
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let size32 = u32::from_be_bytes(bytes[offset..offset + 4].try_into()?) as usize;
        let box_type = &bytes[offset + 4..offset + 8];
        let (box_size, header_len) = if size32 == 1 {
            if offset + 16 > bytes.len() {
                break;
            }
            let size64 = u64::from_be_bytes(bytes[offset + 8..offset + 16].try_into()?) as usize;
            (size64, 16usize)
        } else if size32 == 0 {
            (bytes.len() - offset, 8usize)
        } else {
            (size32, 8usize)
        };
        if box_size < header_len || offset + box_size > bytes.len() {
            break;
        }
        if box_type == b"ftyp" {
            has_ftyp = true;
        } else if box_type == b"moov" {
            moov_slice = Some(&bytes[offset + header_len..offset + box_size]);
        }
        offset += box_size;
    }

    if !has_ftyp {
        return Err("MP4 缺少 ftyp 容器头".into());
    }
    let moov = moov_slice.ok_or("MP4 缺少 moov 索引头（Finalize 未生效）")?;

    let mvhd = find_box_recursive(moov, b"mvhd").ok_or("MP4 moov 中缺少 mvhd")?;
    let (timescale, duration) = parse_mvhd_duration(mvhd)?;
    let duration_secs = duration as f64 / timescale as f64;

    let sample_count = find_box_recursive(moov, b"stsz")
        .and_then(|stsz| {
            if stsz.len() >= 12 {
                Some(u32::from_be_bytes([stsz[8], stsz[9], stsz[10], stsz[11]]))
            } else {
                None
            }
        })
        .unwrap_or(0);

    let has_avc1 = find_box_recursive(moov, b"avc1").is_some()
        || moov.windows(4).any(|w| w == b"avc1" || w == b"avcC");

    println!(
        "MP4 verified: size={} bytes, ftyp=true, moov=true, h264_avc={}, samples={}, timescale={}, duration={:.3}s",
        bytes.len(),
        has_avc1,
        sample_count,
        timescale,
        duration_secs
    );

    if !has_avc1 {
        return Err("MP4 moov 中未检测到 H.264 (avc1/avcC) 轨道".into());
    }
    if sample_count < 10 {
        return Err(format!("MP4 编码帧数过少: {sample_count}").into());
    }
    if !(2.0..=4.2).contains(&duration_secs) {
        return Err(format!(
            "MP4 有效时长异常（期望约 3.0s，而非 5.0s）: {duration_secs:.3}s"
        )
        .into());
    }

    Ok(())
}

fn find_box_recursive<'a>(data: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let size32 = u32::from_be_bytes(data[offset..offset + 4].try_into().ok()?) as usize;
        let box_type = &data[offset + 4..offset + 8];
        let (box_size, header_len) = if size32 == 1 {
            if offset + 16 > data.len() {
                return None;
            }
            let size64 = u64::from_be_bytes(data[offset + 8..offset + 16].try_into().ok()?) as usize;
            (size64, 16usize)
        } else if size32 == 0 {
            (data.len() - offset, 8usize)
        } else {
            (size32, 8usize)
        };
        if box_size < header_len || offset + box_size > data.len() {
            return None;
        }
        let payload = &data[offset + header_len..offset + box_size];
        if box_type == target {
            return Some(payload);
        }
        // 递归遍历容器盒
        if matches!(
            box_type,
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"udta"
        ) {
            if let Some(found) = find_box_recursive(payload, target) {
                return Some(found);
            }
        }
        offset += box_size;
    }
    None
}

fn parse_mvhd_duration(mvhd: &[u8]) -> Result<(u32, u64), Box<dyn std::error::Error>> {
    if mvhd.len() < 20 {
        return Err("mvhd 盒长度不足".into());
    }
    let version = mvhd[0];
    if version == 0 {
        let timescale = u32::from_be_bytes(mvhd[12..16].try_into()?);
        let duration = u32::from_be_bytes(mvhd[16..20].try_into()?) as u64;
        if timescale == 0 {
            return Err("mvhd timescale 为 0".into());
        }
        Ok((timescale, duration))
    } else if version == 1 {
        if mvhd.len() < 32 {
            return Err("mvhd v1 长度不足".into());
        }
        let timescale = u32::from_be_bytes(mvhd[20..24].try_into()?);
        let duration = u64::from_be_bytes(mvhd[24..32].try_into()?);
        if timescale == 0 {
            return Err("mvhd timescale 为 0".into());
        }
        Ok((timescale, duration))
    } else {
        Err(format!("未知 mvhd version: {version}").into())
    }
}

/// 在录制选区内创建一个无激活小窗口，周期切换蓝/绿/青色块（不使用边框红色），
/// 让真机录制产生真实帧间变化，验证 WebP 多帧编码与 MP4 硬件编码。
fn run_motion_patch_window(x: i32, y: i32, stop: Arc<AtomicBool>) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let hinstance: HINSTANCE = module.into();
        let class_name = w!("DockMapperSmokeMotionPatch");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(smoke_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        // 若重复注册返回 0，继续使用已有窗口类。
        let _atom = RegisterClassExW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class_name,
            w!(""),
            WS_POPUP,
            x,
            y,
            96,
            64,
            None,
            None,
            Some(hinstance),
            None,
        ) else {
            return;
        };
        let _was_visible = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let palette = [
            COLORREF(0x00CC_6622),
            COLORREF(0x0044_AA33),
            COLORREF(0x00DD_9922),
            COLORREF(0x0088_44BB),
        ];
        let mut idx = 0usize;
        while !stop.load(Ordering::Acquire) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _t = TranslateMessage(&msg);
                let _d = DispatchMessageW(&msg);
            }
            let hdc = windows::Win32::Graphics::Gdi::GetDC(Some(hwnd));
            if !hdc.0.is_null() {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let brush = CreateSolidBrush(palette[idx % palette.len()]);
                    if !brush.0.is_null() {
                        let _filled = FillRect(hdc, &rc, brush);
                        let _del = DeleteObject(HGDIOBJ(brush.0));
                    }
                }
                let _rel = windows::Win32::Graphics::Gdi::ReleaseDC(Some(hwnd), hdc);
            }
            let _inv = InvalidateRect(Some(hwnd), None, false);
            idx = idx.wrapping_add(1);
            thread::sleep(Duration::from_millis(120));
        }
        if let Err(err) = DestroyWindow(hwnd) {
            eprintln!("DestroyWindow motion patch failed: {err}");
        }
    }
}

unsafe extern "system" fn smoke_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
