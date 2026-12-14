# M3 无 FFmpeg 区域录屏实现与真机验收报告

日期：2026-12-13。环境：Windows x86_64-pc-windows-msvc（4K 3840×2160 显示器），锁定 `windows 0.62.2`、`webp-animation 0.10.0`、`ort` / `ort-sys 2.0.0-rc.12`。本次会话严格仅实施阶段 M3，未提前实现 M4 界面页面，零 FFmpeg 外部进程或库依赖。

## 交付内容

| 文件 | 职责与实现要点 |
| --- | --- |
| `crates/recorder/Cargo.toml` | 仅依赖 `platform-win32`、`thiserror`、`tracing`、`webp-animation` 与必要 Win32/D3D11/DXGI/MediaFoundation 特性，不含 `gpui`、`figcraft-*` 或任何 `ffmpeg` |
| `crates/recorder/src/lib.rs` | `CropRect::aligned_even` 与 `validate_within`、`RecordFormat`（`AnimatedWebp` / `Mp4H264`）、`RecordConfig`、`RecordError`、`RecorderHandle`（无锁 `AtomicBool` 暂停/恢复/停止并等待落盘，`Drop` 自动清理）以及 `start_recording` / `start_recording_on_monitor` |
| `crates/recorder/src/d3d_crop.rs` | 3 块 `D3D11_USAGE_DEFAULT` BGRA 纹理环形池（防异步硬编花屏）；可选按需启用 `ID3D11VideoProcessor` 显存内 BGRA→NV12 3 块环形纹理零拷贝转换；WebP 专用小尺寸 `D3D11_USAGE_STAGING` 局部 `CopySubresourceRegion` 回读（绝不整屏拷贝 4K 画面）+ RAII `Unmap` 守卫 |
| `crates/recorder/src/webp_sink.rs` | `webp-animation 0.10.0` 有损高质量模式（`method: 3`、`segments: 4`、`sns_strength: 50`、`filter_strength: 20`）；正确处理 `RowPitch` 行对齐与 BGRA→RGBA（alpha 强制 255）；可选叠加 RGBA 光标；自动跳过连续无变化帧并保证时间戳严格递增 |
| `crates/recorder/src/mp4_sink.rs` | 绑定 `ID3D10Multithread`、`IMFDXGIDeviceManager` 与 `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`；`SetInputMediaType` 优先尝试 `MFVideoFormat_RGB32`，不接受时自动切换 `MFVideoFormat_NV12` 走 `ID3D11VideoProcessor` GPU 零拷贝；通过 `MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, ...)` 提交 `IMFSample` 并调用 `Finalize()` 写入 `moov` 索引头 |
| `crates/recorder/src/session.rs` | RAII `ComMfGuard` 保证 `sink` / D3D 对象严格在 `MFShutdown()` 前释放；`ActiveClock` 扣除暂停期间时长；区分 `DXGI_ERROR_WAIT_TIMEOUT`（画面静止）与设备异常；WebP 直接采样 RGBA 光标（零 PNG 往返），MP4 通过 `IDXGISurface1::GetDC` + `DrawIconEx` 原地绘制光标（零桌面 CPU 回读） |
| `crates/recorder/src/border_window.rs` | 在选区外侧 2px 创建 4 条 `WS_POPUP` + `WS_EX_TOPMOST \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TRANSPARENT` 细长纯色窗口，对全部 4 个 HWND 调用 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`，`WM_NCHITTEST` 返回 `HTTRANSPARENT` 穿透鼠标，`Drop` 自动销毁 |
| `crates/recorder/examples/record_smoke.rs` | 真机录屏冒烟验证程序：实际录制 5 秒桌面区域（活跃 1.5s → 暂停 2.0s → 恢复 1.5s），分别产出 `.webp` 与 `.mp4` 并编程校验容器头、帧数、活跃时长与 `WDA_EXCLUDEFROMCAPTURE` 外框不可见 |
| `docs/API_NOTES.md` | 补充 M3 小节，记录 `windows 0.62.2`、`webp-animation 0.10.0` 与真机发现的 `MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, ...)` 签名修正 |

## 真机验证结果

运行命令：

```powershell
cargo run -p recorder --example record_smoke --locked
```

实际输出：

```text
Monitor: 3840x2160 at (0, 0), Crop: (20, 20, 480x320)
Border WDA_EXCLUDEFROMCAPTURE check: sampled=3216 px, exact_border_color_hits=0 (0.00%)

[1/2] Recording Animated WebP (5s wall-clock, 2s paused)...
WebP finished in 5.07s -> target/m3-smoke\smoke_5s_pause2s.webp

[2/2] Recording MP4 H.264 GPU (5s wall-clock, 2s paused)...
MP4 finished in 5.45s -> target/m3-smoke\smoke_5s_pause2s.mp4
WebP verified: size=38316 bytes, frames=26, dims=480x320, active_duration=2999ms
MP4 verified: size=1518378 bytes, ftyp=true, moov=true, h264_avc=true, samples=91, timescale=30000, duration=3.033s

ALL M3 SMOKE VERIFICATIONS PASSED.
```

关键验证结论与产物路径：
- **WebP 产物**：`target/m3-smoke/smoke_5s_pause2s.webp`（38,316 bytes，`RIFF`/`WEBP` 容器头有效，`webp_animation::Decoder` 解码 26 帧，480×320，有效活跃时长 **2999 ms**，成功扣除 2 秒暂停时长）。
- **MP4 产物**：`target/m3-smoke/smoke_5s_pause2s.mp4`（1,518,378 bytes，`ftyp` + `moov` 索引头完整，含 `avc1`/`avcC` H.264 轨道，91 个视频样本，`timescale=30000`，有效活跃时长 **3.033 s**，成功扣除 2 秒暂停时长）。
- **4 条 2px 外扩边框排除**：在 4 条边框窗口实际创建显示期间，通过 DXGI 抓取整屏并采样 4 条边框所占全部 3,216 个物理像素，精确边框色 `RGB(239, 68, 68)` 命中数为 **0（0.00%）**，确认 `WDA_EXCLUDEFROMCAPTURE` 在真机生效。
- **真机实测修正**：计划骨架中 `MFCreateDXGISurfaceBuffer(&IDXGISurface::IID, ...)` 在本机 Media Foundation 返回 `E_INVALIDARG (0x80070057)`，已修正为 `&ID3D11Texture2D::IID` 并记录至 `docs/API_NOTES.md`。

## 工作区门禁与依赖边界核验

1. `cargo check --workspace --locked`：退出码 `0`，零错误、无新增 warning。
2. `cargo test --workspace --locked`：退出码 `0`，全工作区单测全部通过（其中 `recorder` 6 个新增单测全部通过：`crop_rect_aligned_even_rounds_down_and_clamps_min`、`crop_rect_validate_within_checks_monitor_bounds`、`border_rects_surround_crop_region_outside_by_2px`、`active_clock_deducts_paused_intervals`、`dxgi_timeout_detector_matches_hresult`、`webp_sink_handles_row_pitch_skips_duplicates_and_enforces_monotonic_timestamps`）。
3. 依赖边界检查：
   - `cargo tree -p app-ui --depth 1 --locked`：仅依赖 `gpui-kit v0.13.0`，不含 `figcraft-*`。
   - `cargo tree -p platform-win32 --locked --prefix none`：不含 `gpui` 与 `figcraft`。
   - `cargo tree -p recorder --locked --prefix none`：不含 `gpui`、`figcraft` 或 `ffmpeg`；直接依赖仅 `platform-win32`、`thiserror`、`tracing`、`webp-animation`、`windows`。
4. `Cargo.lock` 核验：`ort` 与 `ort-sys` 保持锁定 `2.0.0-rc.12` 未改动。
5. 静态检查：`crates/recorder/src/*.rs` 无 `todo!()`、`unimplemented!()` 或无注释静默吞错。
