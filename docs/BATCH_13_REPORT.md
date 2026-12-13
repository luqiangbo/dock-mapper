# Batch 13 交付报告

日期：2026-12-14  
范围：新增「任务栏挂件」模块（位于侧栏「按键映射」之后、「工作台」之前），支持在 Windows 任务栏展示上传/下载网速、CPU/内存/GPU 使用率与截图快捷图标，并提供独立显隐开关、排序管理与实时深/浅色预览。

---

## 一、参考 `main` 分支提炼的任务栏贴合与避让策略

对照 `git show main:src-tauri/src/taskbar.rs`、`widget_layout.rs`、`widget.rs` 与 `WidgetSettings.tsx`，并针对纯 Rust Win32（零 WebView2 / 零 GPUI 依赖）架构完成演进：

1. **窗口探测与安全区计算（`crates/platform-win32/src/taskbar_widget/layout.rs`）**：
   - 通过 `FindWindowW("Shell_TrayWnd")` 与 `EnumChildWindows` 定位 `TrayNotifyWnd`（托盘通知区）及 `MSTaskListWClass`（任务按钮区）；
   - 右边界严格锚定 `TrayNotifyWnd` 左侧并预留 `8px × scale` 安全间距，左边界避开 `MSTaskListWClass` 右缘并预留 `8px × scale` 间距；
   - **Windows 11 居中任务栏 / XAML 容器兜底**：当 `MSTaskListWClass` 缺失或横向撑满至 `TrayNotifyWnd` 附近时，结合注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl` 区分居中/左对齐任务栏（居中任务栏保守避让至 `58%` 宽度右侧，左对齐避让至 `35%` 宽度右侧），防止遮挡居中应用图标；
   - **多 DPI 与动态宽度**：通过 `MonitorFromWindow` + `GetDpiForMonitor(MDT_EFFECTIVE_DPI)` 读取显示器精确缩放比，高度自动贴合系统任务栏高度并垂直居中；宽度根据当前可见挂件项的定宽槽位实时重算，空间不足时自动隐藏，绝不裁切半截字符。
2. **原生无边框透明层与防抢焦点策略（`crates/platform-win32/src/taskbar_widget/mod.rs`）**：
   - 采用独立 Win32 消息循环线程（`dockmapper-taskbar-widget`）与 `WS_POPUP` + `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED` 样式，响应 `WM_MOUSEACTIVATE => MA_NOACTIVATE`，确保不在任务栏/Alt-Tab 出现且点击不打断当前前台应用输入；
   - 使用 32 位预乘 BGRA DIB + 灰度抗锯齿字形覆盖率混合 + `UpdateLayeredWindow(ULW_ALPHA)` 渲染，底色全透（仅保留 `alpha=1` 命中测试），在 Windows 10/11 深浅色 Mica/Acrylic 任务栏上清晰无白边黑块；
   - **全屏自动隐藏**：综合 `IsWindowVisible(Shell_TrayWnd)`、`SHQueryUserNotificationState`（`QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE`）及前台非桌面窗口覆盖显示器边界检测，全屏游戏/视频/演示期间自动隐藏；
   - **系统任务栏深/浅色自适应**：读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\SystemUsesLightTheme` 并响应 `WM_SETTINGCHANGE` 实时切换高对比文字与图标配色。

---

## 二、配置持久化、遥测联动与事件路由

1. **持久化配置（`crates/storage/src/config.rs`）**：
   - 新增 `TaskbarWidgetItemKind`（`Network`、`Cpu`、`Memory`、`Gpu`、`ScreenshotAction`）、`TaskbarWidgetItemConfig`（`kind`、`visible`）与 `TaskbarWidgetConfig`（`enabled`、`items`），默认启用且按「上传下载网速 → CPU → 内存 → GPU → 截图快捷图标」全部显示；
   - 提供 `normalize()` 去重并补全旧配置或残缺配置中缺失的项，`load()` 自动调用规范化；纳入 `AppConfig::default()` 与「常规设置 → 一键全局重置」；
   - 提供边界安全的 `set_item_visible`、`move_item_up` 与 `move_item_down`。
2. **共享遥测流（零重复采样线程）**：
   - `apps/dock-mapper/src/window_router.rs` 的 `spawn_event_bridge` 在收到既有 `sys_monitor` 发出的 `AppEvent::TelemetrySample(point)` 时，直接转发给 `TaskbarWidgetService::update_telemetry`；
   - 当挂件总开关关闭时，`TaskbarWidgetService` 立即隐藏窗口、注销布局定时器，且 `update_telemetry` 通过原子标记直接短路返回，做到关闭态零重绘。
3. **快捷交互联动（`crates/platform-win32/src/events.rs` + `apps/dock-mapper/src/window_router.rs`）**：
   - 左键点击挂件中的「截图快捷图标」发出 `AppEvent::TaskbarWidgetScreenshot` → 路由至 `RouterCommand::TriggerCapture(CaptureIntent::Normal)`（沿用 Batch 12 截图前隐藏主窗与托盘弹窗 + `DwmFlush` 逻辑）；
   - 右键点击挂件弹出系统托盘快捷菜单（`AppEvent::TrayMenuRequested`），双击非按钮区域切换主窗口（`AppEvent::TrayToggleMainWindow`）。

---

## 三、侧栏导航与「任务栏挂件」设置页

1. **侧栏导航与图标（`crates/app-ui/src/main_shell.rs` + `crates/app-ui/src/icons.rs`）**：
   - 新增 `MainNav::TaskbarWidget` 与 `ActionIcon::TaskbarWidget`（映射 `IconName::PanelBottom`），严格位于侧栏 **「按键映射」之后、「工作台」之前**，并同步更新 `business_icons_are_embedded_in_all_assets` 与 `reload_open_pages_after_reset`。
2. **设置页（`crates/app-ui/src/pages/taskbar_widget.rs`）**：
   - `page_header` 右侧提供「启用挂件」总开关（即时生效并落盘）与「恢复默认」按钮，标题旁展示实时状态标签；
   - **顶部实时模拟预览卡片（`GroupBox`）**：按当前显隐与排序实时模拟展示任务栏挂件条（接入 `LiveStateHub` 实时遥测数值），支持一键切换「深色任务栏 / 浅色任务栏」预览；
   - **挂件项目显隐与排序卡片（`GroupBox`）**：逐行列出「上传下载网速」「CPU 使用率」「内存使用率」「GPU 使用率」「截图快捷图标」，每行提供图标、中文名称、等宽实时示例值、独立显隐 `Switch` 以及紧凑的「上移」「下移」按钮（首项禁用上移、末项禁用下移），所有修改实时生效无需重启。

---

## 四、验证结果与架构红线核查

全部编译、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **236 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：**55 passed**（新增：`main_shell::tests::taskbar_widget_nav_is_placed_between_key_mapping_and_studio`；更新：`icons::tests::business_icons_are_embedded_in_all_assets`）
   - `platform-win32`：**61 passed**（新增 `taskbar_widget::layout::tests` 5 项：`dynamic_width_updates_with_visible_item_count`、`safe_slot_avoids_tray_and_task_list_at_standard_and_high_dpi`、`centered_win11_taskbar_avoids_center_icons_when_task_list_spans_full_width`、`insufficient_space_hides_widget_cleanly`、`compact_speed_formats_kb_and_mb`）
   - `storage`：**41 passed**（新增：`config::tests::taskbar_widget_config_defaults_normalize_toggle_reorder_and_roundtrip`；更新：`default_config_resets_all_modules_to_batch11_defaults`）
   - `core-session`：**20 passed**（11 单元 + 9 集成）
   - `canvas-bridge`：**9 passed**
   - `ocr-translate`：**33 passed**（+3 ignored）
   - `paddleocr_rs_onnx`：**9 passed**（+24 doc-tests ignored）
   - `recorder`：**8 passed**
3. **依赖边界与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 无任何直接 `figcraft-*` 依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` 零 `gpui` / `figcraft` 依赖。
   - `git diff --name-only Cargo.lock`：输出为空，确认 `Cargo.lock` 零改动。

---

## 五、人工验收清单

1. **侧栏顺序与页面样式**：启动应用，确认左侧一级导航顺序为「系统监控 → 截图 → 剪贴板 → 按键映射 → 任务栏挂件 → 工作台」，点击「任务栏挂件」检查顶部实时预览卡片（可切换深/浅任务栏模拟）与下方 5 项显隐/排序列表。
2. **任务栏实时贴合与等宽防抖**：观察 Windows 任务栏托盘区左侧挂件，确认高度贴合系统任务栏、双行 `↑/↓` 网速与 `CPU`/`MEM`/`GPU` 百分比等宽不跳动、高负载时自动警示变色，且在 Windows 11 居中/左对齐任务栏下不遮挡应用图标与托盘区。
3. **显隐开关与排序即时生效**：在设置页逐项切换显隐 `Switch` 与点击「上移 / 下移」（验证首项禁用上移、末项禁用下移），确认系统任务栏挂件宽度与项目顺序立即更新，重启应用后配置完整保留。
4. **总开关与一键重置**：关闭右上角「启用挂件」确认任务栏挂件立即消失；在「常规设置」执行「一键重置」确认「任务栏挂件」恢复默认启用状态与 5 项默认顺序。
5. **交互与全屏自动隐藏**：点击任务栏挂件中的截图快捷图标，确认主窗口与托盘弹窗自动隐藏并呼出极速截图遮罩；右键挂件确认弹出快捷菜单且不打断当前前台输入；全屏播放视频或进入全屏应用时确认挂件自动隐藏，退出全屏后自动恢复。
6. **深/浅色任务栏切换**：在 Windows 个性化设置中切换深色/浅色系统主题，确认挂件文字与截图图标自动切换配色、无白边黑块。
