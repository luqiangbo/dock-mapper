# Batch 15 交付报告

日期：2026-12-14  
范围：任务栏挂件自由分组（1~2 项单双行组合）、8 项纯 Win32 遥测（上传/下载拆分、磁盘读写、GPU 显存与内存显示模式）、高健壮性防消失保活、加粗图标/字体与紧凑间距、极细单色折线/底部进度条、零速弱化与极简单位、悬停微衬底及悬停详细信息浮窗。

---

## 一、纯 Win32 遥测扩展与按需详情快照

1. **常规实时快照扩展（`crates/platform-win32/src/events.rs`、`telemetry/hardware_telemetry.rs`、`telemetry/sys_monitor.rs`）**：
   - `TelemetryPoint` 新增 `disk_read_bytes_per_sec`、`disk_write_bytes_per_sec`（PDH `\PhysicalDisk(_Total)\Disk Read Bytes/sec` & `Disk Write Bytes/sec`，采集失败优雅回退 `0.0`）；
   - 新增 `vram_used_bytes`、`vram_total_bytes`、`vram_percent`：优先调用 DXGI `IDXGIAdapter3::QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL)` 获取本地显存，不可用时自动回退 PDH GPU Adapter Memory 计数器；
   - 新增 `session_upload_bytes`、`session_download_bytes` 累计会话流量，以及 `memory_used_bytes` / `memory_total_bytes` / `memory_percent`。
2. **按需悬停详情快照（`collect_taskbar_flyout_details`）**：
   - 仅在悬停浮窗打开期间每 1 秒调用一次，浮窗关闭即停止采集（平时零常驻开销）；
   - 采集 CPU Top 5 / 内存 Top 5 进程（进程名、PID、CPU %、内存 MB）、活动网卡名与首选局域网 IPv4 地址（`GetAdaptersAddresses`）、实时与累计流量、磁盘读写与显存已用/总量。

---

## 二、自由分组（1~2 项文件夹式组合）与外观配置模型

1. **`crates/storage/src/config.rs`**：
   - `TaskbarWidgetItemKind` 扩展为 8 项：`Upload`、`Download`、`Cpu`、`Memory`、`Gpu`、`Vram`、`DiskRead`、`DiskWrite`；
   - 新增 `TaskbarWidgetGroup`（严格 1~2 项、全局去重，1 项单行居中、2 项双行叠放），默认分组为 `[Upload, Download]`、`[Cpu, Memory]`、`[Gpu]`，`Vram` / `DiskRead` / `DiskWrite` 初始处于未启用池；
   - 新增 `memory_display_mode` / `vram_display_mode`（`Percent` / `UsedGb`）、`visual_indicator`（`None` / `BottomBar` / `Sparkline`）、`dim_zero_speed`、`compact_units`、`show_hover_pill`、`show_hover_flyout`、`font_family`、`single_row_font_size`、`double_row_font_size`、`font_weight`、`group_gap`、`horizontal_offset`；
   - **旧配置平滑迁移**：自定义 `Deserialize` 自动将旧版 `items: [Network, Cpu, Memory, Gpu]` 中的启用 `Network` 迁移为 `[Upload, Download]` 分组，安全丢弃 `ScreenshotAction` 与未知项；
   - 提供完整纯函数操作：组间左右移、组内上下交换、拆分单行、并入相邻未满分组、移除单项、添加未启用项及一键预设（`紧凑双行` / `全单行`）。

---

## 三、任务栏挂件高健壮性保活与视觉升级

1. **事件驱动即时保活（`crates/platform-win32/src/taskbar_widget/mod.rs`）**：
   - 在挂件线程挂载轻量 `SetWinEventHook`（`EVENT_SYSTEM_FOREGROUND`、`EVENT_SYSTEM_MINIMIZEEND`、`EVENT_OBJECT_LOCATIONCHANGE` 仅针对 `Shell_TrayWnd`），经 80ms 短防抖即时重申 `HWND_TOPMOST` 与安全区坐标，并保留 2.5s 低频兜底心跳；
   - 监听 `RegisterWindowMessageW("TaskbarCreated")`、`WM_DISPLAYCHANGE`、`WM_DPICHANGED`，Explorer 重启、分辨率切换或锁屏恢复后自动重定位并重绘；
   - **收紧全屏判定**：`is_true_fullscreen_window` 明确排除带 `WS_MAXIMIZE` / `WS_CAPTION` / `WS_THICKFRAME` 的常规最大化窗口（浏览器/IDE/终端）及桌面壳窗口，结合 `QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE` 彻底消除误隐藏；
   - **状态切换可观测**：通过 `AppEvent::TaskbarWidgetVisibilityChanged` 在隐藏/恢复状态切换瞬间记录一次明确原因（`disabled` / `capture_suspend` / `fullscreen` / `taskbar_hidden` / `insufficient_space` / `visible`）至 `runtime_logs`。
2. **8 项加粗同源图标与纯单色微视觉（`apps/dock-mapper/src/widget_icons.rs` + `taskbar_widget/mod.rs`）**：
   - 从 `gpui_kit::assets::AllAssets` 为全部 8 项加载 Lucide `24×24` SVG，分别按单行（`15.5px × scale`）与双行（`12.5px × scale`）光栅化，增强描边线宽（`2.65`，物理最小描边 `>= 1.35px`）并加入 Alpha 对比度增益；
   - 紧凑动态测宽、零速弱化（`< 1 KB/s` 降至 45% 透明度）、极简单位（`0K` / `45K` / `1.2M` / `1.1G`）、底部 `2px` 极细圆角单色进度条（`BottomBar`）、16 点抗锯齿单色迷你折线（`Sparkline`）与悬停 Win11 风格圆角微衬底。

---

## 四、悬停详细信息浮窗与设置页重构

1. **悬停详细信息浮窗（`crates/app-ui/src/taskbar_flyout_popup.rs` + `apps/dock-mapper/src/window_router.rs`）**：
   - 鼠标在挂件停留 320ms 触发 `AppEvent::TaskbarWidgetHoverEnter { anchor_rect }`，浮窗居中定位于挂件正上方并经 `clamp_popup_rect` 钳制在当前显示器工作区内；
   - 移离挂件后经 240ms 宽限检测，若指针移入浮窗内部则保持打开；移离浮窗、按 `Esc`、触发截图或打开托盘菜单时立即关闭并停止按需采样；
   - 浮窗遵循全局亮/暗主题，展示 CPU/内存/GPU/显存进度条、活动网卡与 IPv4、实时/累计流量、磁盘读写、`TabBar::pill()` 切换的 CPU/内存 Top 5 进程以及「打开系统监控」快捷按钮。
2. **设置页重构（`crates/app-ui/src/pages/taskbar_widget.rs`）**：
   - 顶栏提供「紧凑双行 / 全单行」预设、启用总开关与恢复默认；
   - 顶部 1:1 实时模拟预览卡片实时反映分组、字体/字号/字重、极简单位、零速弱化与底部进度条；
   - 自由分组编排区支持组间移动、组内交换、拆分/合并、移除单项及下方未启用项池一键添加；
   - 排版、微视觉与交互区提供字体族、字重、单/双行字号、组间距、水平偏移、内存/显存显示模式、微视觉指示与 4 项交互开关。

---

## 五、验证结果与架构红线核查

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **全部通过（0 failed）**，新增与更新单测覆盖：
   - `storage::config::tests::taskbar_widget_config_groups_invariants_operations_and_legacy_migration`（8 项 1~2 项分组不变量、移动/交换/拆分/合并/预设与旧版 `Network` 迁移）；
   - `platform_win32::taskbar_widget::layout::tests`（极简单位、零速弱化、内存/显存百分比与 GB 格式化、全屏误判防护、动态分组测宽）；
   - `platform_win32::taskbar_widget::tests`（`bottom_progress_bar_and_sparkline_draw_monochrome_pixels`、`capture_suspended_blocks_telemetry_redraws`）；
   - `dock_mapper::widget_icons::tests::lucide_all_eight_bold_icons_rasterize_to_non_empty_monochrome_masks`（8 枚加粗图标在 1.0x / 1.5x / 2.0x DPI 单/双行非空蒙版校验）。
3. **依赖边界与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：无直接 `figcraft-*` 依赖；
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空；
   - `git diff --name-only Cargo.lock`：输出为空，`Cargo.lock` 零改动。

---

## 六、人工验收清单

1. **自由分组与 1:1 预览**：打开「任务栏挂件」设置页，验证默认 3 组（`[上传/下载]`、`[CPU/内存]`、`[GPU]`）及未启用池（`显存`/`磁盘读`/`磁盘写`），测试组间移动、组内交换、拆分单行、并入相邻组与一键预设，确认任务栏与顶部预览实时 1:1 同步。
2. **视觉与排版**：切换字体/字号/字重、内存与显存显示模式（百分比 / 已用 GB）、微视觉指示（无 / 底部细进度条 / 迷你折线）、极简单位与零速弱化，确认纯单色图标清晰加粗不发虚、深/浅色任务栏自动切换。
3. **防消失保活**：频繁点击任务栏、开始菜单、托盘区以及最大化浏览器/IDE，确认挂件不被误隐藏且迅速保持在任务栏最前；进入真正无边框全屏视频/游戏时确认自动隐藏，退出后恢复。
4. **悬停微衬底与详情浮窗**：鼠标悬停挂件确认显示圆角微衬底，停留 ~320ms 弹出详情浮窗；移入浮窗保持打开、切换 CPU/内存 Top 5 进程、点击「打开系统监控」或按 `Esc` 正常关闭；触发截图时浮窗与挂件均零残影瞬隐。
