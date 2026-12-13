# Batch 5：自定义 TitleBar、图标找回与全量 AllAssets、侧栏信息架构重构、截图绘制性能优化及 `gpui-kit 0.13.0` 组件深度替换

日期：2026-12-13。严格遵循 `AGENTS.md` 与 `--locked` 约束（`Cargo.lock` 零改动，`ort` / `ort-sys` 仍锁定 `2.0.0-rc.12`，未引入任何新第三方依赖）。

---

## 一、前置核对与图标找回结果

### 1. `gpui-component 0.13.0` 真实 API 核对
从本机 Cargo 源码目录（`gpui-component-0.13.0` / `gpui-kit-assets-0.13.0`）核实并落地以下能力：
- `TitleBar` 与 `TitleBar::window_options()`：可用，自动处理 Windows `WindowControlArea::Drag`、`Min`/`Max`/`Close` 三键与主题色渐变；`on_close_window` 仅 Linux 生效，因此 Windows 关闭到托盘与未保存退出守卫继续走窗口级 `window.on_window_should_close`。
- `SidebarMenuItem` 子菜单：支持 `.children(...)`、`.default_open(true)`、`.click_to_toggle(true)`、`.suffix(...)` 与 `.context_menu(...)`；折叠态会自动隐藏子项，因此折叠态叠加顶部子 `TabBar` + 右键菜单保障顺畅切换。
- `ContextMenuExt::context_menu` + `PopupMenuItem`：可用（`.danger()` 为无参方法）。
- `NumberInput`：可用（支持绑定既有 `Entity<InputState>`，`.stepper(false)` 保留紧凑双栏排版并支持方向键步进）。
- `Badge`：可用（`Badge::new().dot()` 与 `.color(...)`）。
- `ColorPicker` / `Sheet`：`0.13.0` 中均存在；本次评估 Studio 右侧色板需与 `node.set` 字符串十六进制契约直接同步且已有高对比预设色块，历史页窄屏下钻已具备完整状态与 `Esc` 返回闭环，故保留现有高可靠性交互，优先将 `ContextMenu`、`NumberInput`、`Badge` 与 `TitleBar` 稳定落地。

### 2. Git 历史图标找回与资源嵌入
- 从历史提交 `a29da0b59` 完整找回 6 个原版图标文件至 `resources/icons/`：
  `icon.ico`（374 KB）、`icon.png`（41 KB）、`32x32.png`、`64x64.png`、`128x128.png`、`128x128@2x.png`。
- **零新依赖 EXE 图标嵌入**：新增 `apps/dock-mapper/build.rs`，自动调用本机 Windows SDK `rc.exe`（回退 `llvm-rc.exe`）将 `resources/icons/icon.ico` 编译为资源 ID `1` 的 `.res` 并通过 `cargo:rustc-link-arg-bin=dock-mapper=...` 链接入可执行文件。
- **运行时 Win32 `WM_SETICON` 兜底**：在 `crates/platform-win32/src/window_style.rs` 新增 `set_window_icon()`，优先从 EXE 资源 ID `1` 加载图标、失败回退 `resources/icons/icon.ico`，向主窗口发送 `WM_SETICON(ICON_SMALL/ICON_BIG)`。
- **GPUI `TitleBar` 图标与 `AllAssets`**：在 `apps/dock-mapper/src/main.rs` 定义 `DockMapperAssets`，优先从编译期 `include_bytes!("../../../resources/icons/64x64.png")` 提供 `"app-icon.png"`，其余图标全量委托 `gpui_kit::assets::AllAssets`。

---

## 二、全量 `AllAssets` 图标升级与侧栏信息架构重构

1. **`crates/app-ui/src/icons.rs` 全量切换为 Lucide 语义图标**：
   - 彻底淘汰 `#`（`Frame`）等凑合映射：`Studio → Layers`、`Dashboard → Activity`、`Capture → Scissors`、`CaptureSettings → SlidersHorizontal`、`History → Images`、`Clipboard → Clipboard`、`KeyMapping → Keyboard`、`Translation → Languages`、`System → Monitor`、`Clear → Trash`、`Save → Save`、`Edit → Pencil`、`Record → Video`、`Ocr → ScanText`、`Pin → Pin`、`Qr → QrCode`、`Quit → LogOut`、`DragHandle → GripVertical`、`Grid → LayoutGrid`、`List → List`、`ZoomIn/Out/Fit → ZoomIn/ZoomOut/Maximize2`、`Lock/Unlock → Lock/LockOpen`、`ToolSelect → MousePointer2`、`ToolEllipse → Circle`、`ToolLine → Minus`、`ToolArrow → ArrowUpRight`、`ToolText → Type`、`ToolBlur → Droplet`、`Beautify → WandSparkles`、`NewFile → FilePlus`、`Import → Download`、`Export → Upload`。
   - 单测更新为 `icons::tests::business_icons_are_embedded_in_all_assets`，校验全部 67 个业务图标均可在 `AllAssets` 中加载。

2. **自定义 `TitleBar` 与主窗入口**：
   - `apps/dock-mapper/src/window_router.rs` 使用 `TitleBar::window_options()` 创建主窗口并补设最小尺寸与 `set_window_icon`；保留 `window.on_window_should_close` 的托盘隐藏与退出守卫。
   - `crates/app-ui/src/main_shell.rs` 顶栏左侧渲染 `app-icon.png` + 动态标题（`DockMapper — 系统监控` / `截图设置` / `工作台` 等）+ 未保存提示；右侧放置一键主题循环切换按钮（浅色/深色/跟随系统）。

3. **严格按层级重构 `MainShell` 侧栏与设置拆分**：
   - **默认首屏**改为 **系统监控**（`MainNav::DEFAULT = MainNav::Dashboard`）。
   - **一级导航顺序**：① 系统监控 → ② 截图（可展开子菜单：截图设置 / 截图历史 / 翻译设置）→ ③ 剪贴板 → ④ 按键映射 → ⑤ 工作台（未保存时右侧带 `Badge::new().dot()`）。
   - **左下角 Footer 唯一入口**：仅保留「设置」一项；彻底移除侧栏左下角的「极速截图 / 快速 OCR / 区域录屏」按钮与溢出的主题切换按钮。
   - **栏目独立与设置拆分**：
     - 新增 `crates/app-ui/src/pages/capture_settings.rs`（`CaptureSettingsPage`），承接截图/OCR/录屏快捷键、保存目录、文件前缀、录屏格式/帧率/质量/光标及本栏目动作入口；保存时读取最新基线仅覆写截图/录屏字段。
     - 精简 `crates/app-ui/src/pages/settings.rs`（`SettingsAndLogsPage`），仅保留快捷粘贴热键、开机自启、关闭到托盘、剪贴板监听/图片记录、外观主题与字体、重置默认及运行日志。
     - 移除 `crates/app-ui/src/pages/dashboard.rs` 顶部的全部跨栏目快捷按钮，专注实时遥测监控。
   - **窄屏 / 折叠态适配**：侧栏折叠时点击「截图」直接进入上次访问的截图子页，并在内容区顶部呈现分段 `TabBar`（截图设置 / 截图历史 / 翻译设置），同时保留「截图」图标右键菜单快速直达。

---

## 三、截图绘制高延迟专项排查与优化

### 1. 根因定位（优化前热路径）
审查 `capture_shell.rs` 与 `canvas-bridge/src/{view,worker,overlay,pixel}.rs` 定位到 4 个核心瓶颈：
1. **拖动标注每帧全量 CPU 光栅化**：选择矩形/箭头工具后，`select_tool()` 将 `forward_pointer_to_session` 设为 `true`。高回报率鼠标每次 `mouse_move` 均触发 `FigCanvasView::on_mouse_move → session.handle_pointer → request_render(InteractiveLod) → worker.submit` → 后台 `figcraft_render::Retained::render()` 对整张全屏底图 + 标注做 CPU 重绘与整图 GPU `RenderImage` 重新上传。
2. **确认选区即过早激活引擎渲染**：`confirm_crop()` 立即调用 `enter_engine_if_needed()`，即使用户只是框选后复制/保存/OCR/录屏，也强制触发一次整屏 CPU 光栅化并丢弃零拷贝 `RawCapture` GPU 纹理。
3. **sRGB 帧无意义的 33MB 深拷贝**：`worker.rs::render()` 每次均执行 `let mut pix = pix.clone(); figcraft_render::to_srgb(&mut pix, ...)`；而核实 `figcraft-render` 源码可知 sRGB 文档下 `to_srgb` 是无操作，4K 下每帧白白多出一次 ~33MB 内存分配与拷贝。
4. **开发期光栅化依赖未优化**：`tiny-skia`、`image`、`figcraft-render` 在 `cargo run` 下以 `opt-level = 0` 运行，CPU 光栅化与像素交换耗时放大一个数量级。

### 2. 落地优化与热路径对比

| 阶段 / 场景 | 优化前热路径 | 优化后热路径 |
|---|---|---|
| 框选确认（无标注） | `confirm_crop → enter_engine_if_needed → 全屏 figcraft_render + 整图上传` | 继续复用已上传的 GPU `RawCapture` 纹理，**0 次 CPU 光栅化** |
| 拖动绘制矩形 / 箭头 / 模糊 | 每次 `mouse_move → session.handle_pointer → 全屏 figcraft_render → pix.clone() → to_rgba8 → rgba_to_bgra → 新建 RenderImage` | 每次 `mouse_move → 更新 OverlaySnapshot::draft_preview → GPUI paint_quad / PathBuilder GPU 矢量直绘`（**0 次 CPU 光栅化**）；仅 `mouse_up` 提交一次到 `CoreSession` 并光栅化 |
| sRGB 文档最终光栅化 | `pix.clone()` (~33MB@4K) + `to_srgb()` + `to_rgba8()` + `rgba_to_bgra()` | 检测 `doc.color_profile == ColorProfile::Srgb`，跳过 `pix.clone()` 与 `to_srgb()`，直接 `to_rgba8(pix)` + `rgba_to_bgra` |
| 高频渲染队列 | 单槽覆盖（已有 latest-wins，未统计丢弃） | 保持单槽 latest-wins 覆盖并记录 `coalesced_drop_count()`，新增单测断言丢弃过期帧 |
| UIA 窗口探测 | 选区拖动或切换工具后依赖异步回调过滤 | 任何 `Down`、选区确认或切换标注工具时立即 `cancel_uia_probe()` 清空待探测坐标并递增 seq，且 `should_probe_uia` 严格限定仅 `Crop` 悬停期，标注/选区阶段 **0 UIA 开销** |
| `cargo run` 开发体验 | 光栅化依赖 `opt-level = 0` | 根 `Cargo.toml` 为 `tiny-skia` / `image` / `figcraft-render` 启用 `[profile.dev.package.*] opt-level = 2`（不动 `Cargo.lock`） |

---

## 四、`gpui-kit 0.13.0` 原生组件深度替换

- **右键菜单 `ContextMenu`**：
  - `crates/app-ui/src/pages/history.rs`：列表行与网格卡片均接入右键菜单（复制原图、置顶贴图、OCR 识别、在工作台打开、收藏/取消收藏、删除截图）。
  - `crates/app-ui/src/pages/clipboard.rs`：每条剪贴板记录接入右键菜单（复制到剪贴板、收藏/取消收藏、删除条目）。
  - `crates/app-ui/src/studio_shell.rs`：虚拟化图层树每一行接入右键菜单（显示/隐藏图层、锁定/解锁图层、删除图层）。
- **数值输入 `NumberInput`**：`crates/app-ui/src/studio_shell.rs` 检查器中 `X` / `Y` / `W` / `H` / `旋转°` / `透明%` / `圆角` / `字号` 全部替换为 `NumberInput::new(...).stepper(false)`。
- **状态角标 `Badge`**：应用于侧栏「工作台」未保存红点、Studio 未保存文档标签前缀，以及 `crates/app-ui/src/record_capsule.rs` 录屏状态指示点。

---

## 五、门禁验证结果

1. **新增 / 更新单测**：
   - `app_ui::main_shell::tests::default_nav_is_dashboard_and_capture_group_routes_are_complete`：验证默认首屏为 `Dashboard`、动态标题与「截图」3 子页路由。
   - `app_ui::icons::tests::business_icons_are_embedded_in_all_assets`：验证全部 67 项业务图标均存在于 `AllAssets`。
   - `app_ui::capture_shell::tests::draft_preview_and_uia_guards_bypass_heavy_render_during_drag`：验证矩形/箭头/模糊轻量预览路由、反向坐标归一化与 UIA 探测隔离守卫。
   - `canvas_bridge::worker::tests::latest_job_wins_and_worker_survives_invalid_submission`：补充断言单槽 latest-wins 准确丢弃 23 个过期渲染请求。
2. **全仓检查与测试**：
   - `cargo check --workspace --locked`：通过，**0 错误、0 警告**。
   - `cargo test --workspace --locked`：通过，**178 passed / 0 failed / 27 ignored**（`app-ui` 共 28 项全部通过）。
3. **依赖边界与锁文件核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：直接依赖不含任何 `figcraft-*`。
   - `cargo tree --locked --offline -p platform-win32 --prefix none`：命中 `gpui|figcraft` 为 **0**。
   - `git diff --name-only Cargo.lock`：空（`Cargo.lock` 零改动）。

---

## 六、人工验收建议

- 验收截图绘制跟手度与 4K 光栅化延迟时，建议运行 `cargo run --release -p dock-mapper`（或直接运行已启用 `opt-level = 2` 光栅化依赖优化的 `cargo run -p dock-mapper`）对比拖动选区、画矩形/箭头/模糊块与松手提交的流畅度。
- 依次核对：Windows 任务栏/标题栏应用图标、浅/深色主题下 `TitleBar` 与右上角主题切换按钮、关闭主窗到托盘与未保存退出弹窗、默认首屏「系统监控」、侧栏「截图」分组展开与 `< 840px` 折叠态子 Tab 切换，以及历史/剪贴板/图层右键菜单。
