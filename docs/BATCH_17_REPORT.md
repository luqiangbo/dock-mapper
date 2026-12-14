# Batch 17 交付报告

日期：2026-12-14  
范围：P0 修复打开网址与 `history.rs:256` `RefCell` 重入崩溃、彻底移除任务栏悬停浮窗与紧凑布局、深度排查根治任务栏 GPU 不显示、调整默认三组为「上传/下载」「CPU/内存」「GPU/显存」、收紧双行上下间距并优化底部进度条不破坏上下居中。

---

## 一、P0 崩溃真实根因与修复（`history.rs:256:33` / `0xc0000409`）

### 真实调用链与根因
1. **同步 `ShellExecuteW` 触发 Win32 嵌套消息泵**：点击翻译设置页等外部链接时，GPUI `on_click` 回调在 `gpui-pre-0.3.16/src/window.rs:2520` 持有外层 `App` `RefCell` 可变借用期间同步调用 `platform_win32::window_style::open_external_url` → `ShellExecuteW`。`ShellExecuteW` 内部在 UI 线程运行 COM/DDE 嵌套 Win32 消息泵。
2. **后台定时任务在嵌套消息泵中重入 `App`**：`crates/app-ui/src/pages/history.rs:250` 的 `watch_task`（700ms 前台轮询）在嵌套消息泵期间被唤醒，无条件执行 `this.update(cx, ...)`（`history.rs:256:33`），尝试再次可变借用已被外层 `on_click` 持有的 `App` `RefCell`，触发 `RefCell already borrowed` 并在 `extern "system"` `WndProc` 边界 abort（`0xc0000409`）。

### 修复方案
1. **`crates/platform-win32/src/window_style.rs`**：`open_external_url` 仅在当前线程做纯 Rust 协议校验（`http://` / `https://`、禁止控制字符），随后在独立后台线程（`dockmapper-open-url`）中执行 `ShellExecuteW`，彻底杜绝在 GPUI UI 线程运行 Win32 嵌套消息泵。
2. **`crates/app-ui/src/pages/history.rs`**：`watch_task` 在 async 循环中维护本地 `last_seen_rev`，仅当 `live.history_rev() != last_seen_rev` 时才调用 `this.update(cx, ...)`，消除无变更时的无效 UI 线程 `App` 借用。

---

## 二、彻底移除悬停详细信息浮窗与紧凑布局

1. **移除悬停浮窗**：
   - 删除 `crates/app-ui/src/taskbar_flyout_popup.rs` 及其在 `crates/app-ui/src/lib.rs` 的导出；
   - 移除 `AppEvent::TaskbarWidgetHoverEnter` / `TaskbarWidgetHoverLeave`、`compute_taskbar_flyout_rect`、`collect_taskbar_flyout_details`、`window_router.rs` 中的浮窗创建/关闭/宽限计时，以及 `taskbar_widget/mod.rs` 中的 `WM_MOUSEMOVE` / `WM_MOUSELEAVE` / `TrackMouseEvent` 悬停计时；
   - `TaskbarWidgetConfig` 移除 `show_hover_flyout`（保留 serde 宽容忽略旧配置字段）。
2. **全量采用固定宽度防晃动**：
   - 移除 `TaskbarWidgetWidthMode` / `WidgetWidthMode`（`Compact` 分支）及设置页宽度布局切换控件，全量使用固定模板槽位测宽与右对齐数值（保留 serde 宽容忽略旧 `width_mode` 字段）。

---

## 三、深度排查根治「任务栏 GPU 不显示」并调整默认三组双行

### 排查结论与修复
1. **默认三组升级为双行**：`TaskbarWidgetConfig::default()` 与「紧凑双行」预设更新为 `[Upload, Download]`、`[Cpu, Memory]`、`[Gpu, Vram]`，`DiskRead` / `DiskWrite` 留在下方未启用池。
2. **空载 GPU 误判 `None` 修复（`hardware_telemetry.rs`）**：此前当系统存在物理 GPU 但瞬时无活动 PDH 引擎实例（空载或首次采样）时，`sample_gpu_usage()` 返回 `None`；现当 `self.primary_gpu.is_some()` 且无活动引擎时明确上报 `Some(0.0)`，彻底消除空载时 GPU 显示为空或 `--`；若确实无硬件数据仍保留槽位绘制 `--`。
3. **收紧固定槽位留白确保 1080p 完整展示 3 组（`layout.rs`）**：优化固定模板字符预算，使默认 3 组双行总宽收紧至 `< 220px`（1.0x DPI），在 1080p 常规与 Windows 11 居中任务栏安全区内充裕展示全部 3 组不被裁切。

---

## 四、双行垂直居中收紧与底部进度条精准定位

1. **双行垂直居中与紧凑行距（`layout.rs` + `mod.rs`）**：
   - 新增 `compute_double_row_vertical_layout(top, bottom, scale, double_font_logical)`：单行高 `ceil(double_font * 1.18 * scale)`，两行间行距收紧为 `1.5px × scale`（1–2px），两行整体垂直居中于任务栏高度。
2. **底部进度条紧贴文字且不破坏上下居中**：
   - 取消此前为进度条压缩文字区的做法，所有分组的文字与图标均共享完全一致的垂直基线与居中位置；
   - **单行分组**：`2.25px × scale` 带底色圆角进度条紧贴文字基线下方 `2px × scale` 处；
   - **双行分组**：每行对应的 `2px × scale` 带底色圆角进度条紧贴该行文字下方 `1px × scale` 处，`[CPU, 内存]`、`[GPU, 显存]` 与 `[上传, 下载]` 水平基线完全对齐；
   - `pages/taskbar_widget.rs` 顶部 1:1 实时预览同步对齐，并将下方参数区精简为 **2 张等宽平衡 `GroupBox` 卡片**（「排版与间距」与「指标与进度条」）。

---

## 五、验证结果与架构红线核查

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **全部通过（0 failed）**，新增与更新单测覆盖：
   - `storage::config::tests::taskbar_widget_config_groups_invariants_operations_and_legacy_migration`（新默认三组 `[Upload, Download]`、`[Cpu, Memory]`、`[Gpu, Vram]` 及旧 `width_mode` / `show_hover_flyout` 平滑兼容）；
   - `platform_win32::taskbar_widget::layout::tests::default_three_double_row_groups_fit_cleanly_in_1080p_win11_centered_taskbar`（默认 3 组在 1080p Win11 居中任务栏完整显示不裁切）；
   - `platform_win32::taskbar_widget::layout::tests::double_row_vertical_layout_is_tight_centered_and_bar_snugs_text`（双行紧凑居中与进度条紧贴文字验证）；
   - `platform_win32::window_style::tests::open_external_url_rejects_invalid_schemes_without_blocking`（外部 URL 校验与后台异步打开）。
3. **依赖红线与 `Cargo.lock`**：
   - `app-ui` 无直接 `figcraft-*` 依赖；`platform-win32` 无 `gpui` / `figcraft` 依赖；`Cargo.lock` 零改动。

---

## 六、人工验收清单

1. **P0 崩溃回归**：在翻译设置页点击任意开发者控制台外部链接，确认默认浏览器正常打开且应用零闪退；同时切换历史页与截图功能无 `RefCell` 异常。
2. **默认三组与 GPU 显示**：重置任务栏挂件为默认配置，确认任务栏与设置页预览完整展示 `[上传/下载]`、`[CPU/内存]`、`[GPU/显存]` 三组双行，空载时 GPU 正常显示 `0%` 不消失。
3. **双行间距与进度条居中**：观察三组双行垂直对齐效果，确认上下两行紧凑居中、含进度条的 `[CPU/内存]` / `[GPU/显存]` 与 `[上传/下载]` 文字基线对齐、进度条紧贴对应行文字下方。
4. **设置页与零悬停浮窗**：确认设置页下方为「排版与间距」与「指标与进度条」2 张等宽卡片，不再有宽度布局切换与悬浮交互卡片；鼠标悬停任务栏挂件不弹出浮窗且无药丸底色。
