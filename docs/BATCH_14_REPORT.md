# Batch 14 交付报告

日期：2026-12-14  
范围：移除任务栏挂件截图按钮、CPU/内存/GPU 改用 `gpui-kit` 同源纯单色图标、根治点击截图时主界面/任务栏挂件半透明残留 Bug。

---

## 一、彻底移除任务栏挂件截图按钮（保留旧配置平滑兼容）

1. **配置与旧版兼容（`crates/storage/src/config.rs`）**：
   - 从 `TaskbarWidgetItemKind` 有效展示项中移除 `ScreenshotAction`，`TaskbarWidgetItemKind::ALL` 与 `TaskbarWidgetConfig::default()` 精简为 4 项纯监控项：`Network`、`Cpu`、`Memory`、`Gpu`。
   - 为 `TaskbarWidgetConfig::items` 增加自定义反序列化器 `deserialize_taskbar_widget_items`：遇到本地旧配置中的 `"screenshot_action"` / `"ScreenshotAction"` 或未知项时安全忽略并剔除，再经 `normalize()` 去重与补全，确保旧 `config.json` 加载不报错、不丢失其余配置。
2. **事件、布局与 UI 清理**：
   - 删除 `AppEvent::TaskbarWidgetScreenshot`（`crates/platform-win32/src/events.rs`）、`WidgetItemKind::ScreenshotAction`（`crates/platform-win32/src/taskbar_widget/layout.rs`）、挂件窗口内鼠标悬停/点击命中测试与截图图标绘制（`crates/platform-win32/src/taskbar_widget/mod.rs`），以及 `apps/dock-mapper/src/{services_impl,window_router}.rs` 中对应路由。
   - 更新 `crates/app-ui/src/pages/taskbar_widget.rs` 的顶部实时预览条与显隐排序列表，仅展示 4 项纯监控项；同步更新 4 项动态宽度（`Network` 88px、`Cpu`/`Memory`/`Gpu` 各 52px，4 项全显紧凑宽度 274px）。

---

## 二、CPU / 内存 / GPU 替换为 `gpui-kit` 同源纯单色图标（零新依赖）

1. **同源图标光栅化方案（`apps/dock-mapper/src/widget_icons.rs`）**：
   - `apps/dock-mapper` 直接从 `gpui_kit::assets::AllAssets` 读取与界面一致的 Lucide `24×24` SVG（`IconName::Cpu`、`IconName::MemoryStick`、`IconName::Gpu`）。
   - 内置轻量纯 Rust SVG 描边解析器与精确胶囊 SDF 亚像素抗锯齿光栅化器（支持 `<path>`、`<rect>`、`<circle>`、`<line>`、`<polyline>`、`<polygon>` 及圆角/圆弧/贝塞尔曲线），按显示器当前 DPI 缩放比动态生成 `MonochromeGlyphMask { width, height, alpha }`，通过 `TaskbarWidgetIconProvider` 回调注入 `TaskbarWidgetService`；DPI 变化时自动按新缩放重生成，同时保持 `platform-win32` 零 GPUI/FigCraft 依赖与 `Cargo.lock` 零改动。
2. **全量纯单色高对比**：
   - Win32 任务栏挂件（`crates/platform-win32/src/taskbar_widget/mod.rs`）与设置页预览条（`crates/app-ui/src/pages/taskbar_widget.rs`）彻底移除所有彩色网速与负载阈值变色逻辑，用 `[CpuIcon] 18%`、`[MemIcon] 54%`、`[GpuIcon] 12%` 替代原英文前缀，实现预览与真实任务栏 1:1 视觉一致：
     - 深色任务栏：统一柔和纯白/浅灰（`#F4F4F5` / `#D4D4D8`）；
     - 浅色任务栏：统一锐利深炭灰（`#18181B` / `#3F3F46`）。

---

## 三、点击截图时“先隐藏再变半透明”及异常残留的根因与根治方案

### 根因定位
1. **DWM 系统淡出动画（~150ms）与短等待竞态**：此前 `open_capture_overlay` 仅调用 `ShowWindow(hwnd, SW_HIDE)` 后等待约 45ms + `DwmFlush()`，此时 Windows 10/11 DWM 仍处于窗口隐藏淡出过渡中段（约 50%–70% 不透明度），导致 DXGI 抓屏直接拍到半透明残影。
2. **任务栏挂件未在截图期间挂起**：`WindowRouter` 此前未持有 `TaskbarWidgetService` 句柄，截图前既未隐藏挂件，挂件的 1200ms 布局定时器与遥测重绘仍可能调用 `SetWindowPos(HWND_TOPMOST)` 将挂件顶回截图遮罩层上方。

### 瞬隐与安全恢复链路
1. **DWM 瞬时隐藏与安全解除工具（`crates/platform-win32/src/window_style.rs`）**：
   - 新增 `hide_window_instant(hwnd)`：隐藏前先设置 `DWMWA_TRANSITIONS_FORCEDISABLED = 1` 与 `DWMWA_CLOAK = 1` 在 DWM 合成层瞬间抹除窗口画面、彻底跳过系统淡出动画，再执行 `ShowWindow(hwnd, SW_HIDE)`；
   - 新增 `uncloak_window(hwnd)` 与 `flush_dwm_frames(count)`；并在 `bring_to_front(hwnd)` 中强制先调用 `uncloak_window`，确保无论通过截图结束恢复、托盘左键唤出还是打开工作台，窗口绝不会永久隐身。
2. **任务栏挂件截图挂起态（`crates/platform-win32/src/taskbar_widget/mod.rs`）**：
   - 新增 `TaskbarWidgetService::set_capture_suspended(bool)`：`true` 时立即同步调用 `hide_window_instant` 并置位原子挂起标记，短路遥测重绘并停止布局定时器；`false` 时解除 Cloak 并投递刷新消息恢复显示。
3. **严格同步抓屏时序（`apps/dock-mapper/src/window_router.rs`）**：
   - 触发截图后按顺序同步完成：`set_capture_suspended(true)` → 瞬时隐藏并关闭托盘菜单浮窗 → `hide_window_instant(main_hwnd)` → 连续 `flush_dwm_frames(3)` → 再启动 `capture_active_screen_bgra_fast()`；
   - 截图窗关闭（`CaptureWindowClosed`）、转入工作台（`OpenSessionInStudio`）、进入录屏（`StartRegionRecording`）及任意抓屏/开窗异常路径均统一调用 `set_capture_suspended(false)` 并按需恢复主窗口。

---

## 四、验证结果与架构红线核查

全部编译、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **239 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `dock-mapper`：**1 passed**（新增 `widget_icons::tests::lucide_cpu_memory_gpu_icons_rasterize_to_non_empty_monochrome_masks`，覆盖 1.0x / 1.5x / 2.0x DPI）
   - `platform-win32`：**63 passed**（新增 `taskbar_widget::tests::capture_suspended_blocks_telemetry_redraws`、`blend_glyph_mask_writes_monochrome_alpha_pixels`；更新 `taskbar_widget::layout::tests::dynamic_width_updates_with_visible_item_count`）
   - `storage`：**41 passed**（更新 `taskbar_widget_config_defaults_normalize_toggle_reorder_and_roundtrip`，覆盖 4 项默认值及旧配置含 `screenshot_action` / `ScreenshotAction` 的平滑反序列化过滤）
   - `app-ui`：**55 passed**
   - `core-session`：**20 passed**（11 单元 + 9 集成）
   - `canvas-bridge`：**9 passed**
   - `ocr-translate`：**33 passed**（+3 ignored）
   - `paddleocr_rs_onnx`：**9 passed**（+24 doc-tests ignored）
   - `recorder`：**8 passed**
3. **依赖边界与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 无任何直接 `figcraft-*` 依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` 零 `gpui` / `figcraft` 依赖。
   - `git diff --name-only Cargo.lock`：输出为空，确认 `Cargo.lock` 零改动。
