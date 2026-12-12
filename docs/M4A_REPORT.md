# M4a 窗口路由、极速截图与轻量 Figma 工作台交付报告

日期：2026-12-13。环境：Windows x86_64-pc-windows-msvc，锁定 `gpui-kit =0.13.0`、FigCraft `49f67ae`、`windows 0.62.2`、`webp-animation 0.10.0`、`ort` / `ort-sys 2.0.0-rc.12`。本次会话严格仅实施阶段 M4a；外围效率页面（仪表盘图表、截图历史列表、剪贴板列表、按键映射页、翻译设置页、Quick Paste 与自定义托盘浮窗）留给 M4b，仅在主窗口左侧导航栏保留清晰占位入口。

## 交付内容

| 模块 / 文件 | 职责与实现要点 |
| --- | --- |
| `docs/API_NOTES.md` | 补充 M4a 小节，记录锁定 `gpui-kit 0.13.0`（`Button`/`Input`/`InputState`/`ColorPicker`/`TabBar`/`Popover`/`DropdownMenu`/`WindowKind::PopUp`/`HasWindowHandle`/`prompt_for_paths`）、`figcraft-engine` 文件与属性命令及 `canvas-bridge` 背景修正 |
| `crates/core-session/src/protocol.rs`<br>`crates/core-session/src/session.rs` | 扩展纯只读快照契约（`DocumentOverview`、`PageSummary`、`LayerItem`、`InspectorSnapshot`、`TextInspectorSnapshot`、`RenderBackground`、`ExportKind`），零 `figcraft-*` 类型泄漏给 UI；新增 `CoreSession::{open_file, open_image_file, save_figcraft, import_svg, export_file, export_crop_rgba, export_crop_png_bytes, update_overlay, primary_frame_id}` 及 `capture.addBlur` 命令 |
| `crates/canvas-bridge/src/{protocol,worker,view}.rs`<br>`crates/canvas-bridge/examples/poc_canvas.rs` | 修正 M2 强制透明背景细节：新增 `RenderBackground::{PageDefault, Transparent, SolidRgba8}`，正式模式默认 `PageDefault`（向 `figcraft_render::Options.background` 传 `None`，使截图美化 `soft`/`dark` 与 Studio 页面背景正确渲染）；M2 POC 示例显式启用 `Transparent` 与调试栏；`FigCanvasView` 实现 `EventEmitter<CanvasViewEvent>` 并暴露视口缩放/适配与指针转发控制 |
| `crates/platform-win32/src/window_style.rs`<br>`crates/platform-win32/src/capture/{capture,element_detection}.rs` | 新增纯 Win32 窗口样式补设（`apply_tool_window` 补设 `WS_EX_TOOLWINDOW`/`WS_EX_TOPMOST`/`WDA_EXCLUDEFROMCAPTURE`、`apply_capture_overlay` 覆盖物理桌面无边框置顶、`bring_to_front`、`parse_hotkey_spec`）；新增零 BMP 往返的 `capture_active_screen_bgra` 与 `ElementDetectMeta`/`query_elements_meta_blocking` |
| `crates/app-ui/src/services.rs` | 定义 `CaptureBridge`、`HostRouter`、`AppServices`、`RecordLaunchRequest` 与按面积/帧率自适应默认 MP4 码率函数 `adaptive_mp4_bitrate_bps`（2–18 Mbps）；保持 `app-ui` 零直接依赖 `figcraft-*` 与 `ocr-translate` |
| `crates/app-ui/src/capture_shell.rs` | 全屏极速截图遮罩窗：`div().relative().size_full()` 下层 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，上层 `absolute()` 叠放 `gpui-kit` 浮动标注栏（全鼠标事件 `stop_propagation` 阻止穿透）；`RawCapture` 零延迟首屏、未落框前实时窗口/UIA 元素吸附、落框或选工具时调用 `enter_engine_rendering` 切入 FigCraft 渲染；打通选区尺寸、矩形/箭头/文字/模糊、美化（柔和/暗色/平铺）、OCR 划词复制、一键原位译图（单步撤销）、二维码解码、复制/保存/贴图、无缝转入 Studio 工作台与切换区域录屏 |
| `crates/app-ui/src/record_capsule.rs` | 极简区域录屏控制胶囊：就绪态预览 4 条 `BorderOverlay` 外边框并支持 MP4 H.264（自适应码率）/ WebP 动图切换；录制态实时扣除暂停时长计时、暂停/继续、后台停止落盘并反馈保存路径 |
| `crates/app-ui/src/studio_shell.rs` | 轻量 Figma 工作台：多标签 `TabBar`（新建空白画板、打开/保存 `.figcraft`、导入可编辑 `.svg`、接收截图活体 `CoreSession` 与贴图 PNG 转入）；三栏布局（左：页面+图层树；中：工具栏+`FigCanvasView::new(CanvasMode::Studio, ...)`；右：无状态上下文属性检查器，涵盖 X/Y/W/H/旋转/透明度/圆角/Fill/Stroke/投影/图层模糊/背景模糊/文本排版/页面背景与 PNG/WebP/SVG/PDF 导出），所有变更统一走 `SessionPort::run_command` + `canvas.notify_document_changed` |
| `crates/app-ui/src/main_shell.rs` | 主窗口侧边栏外壳：承载 Studio 工作台、极速截图/快速 OCR/区域录屏快捷入口及 M4b 外围效率页占位 |
| `apps/dock-mapper/src/{main,services_impl,window_router}.rs`<br>`apps/dock-mapper/build.rs` | 应用装配与 4 类窗口路由：`gpui_kit::init(cx)` + `Assets`、初始化 `LocalStorage`/`AppConfig`/`OcrService`/`TranslationService`/`PinContext`（注入 `StoragePinRepository`，支持 `PinArchive::export_image`）/`ClipboardListener`（注入 `ClipboardSink`）/`HotkeyService`/`TrayService`；订阅 `AppEvent` 路由全局热键、托盘事件与 `PinEvent::OpenInStudio`；实机排查后新增 `build.rs` 为 Windows MSVC 设置 `/STACK:8388608` |

## 实机发现与修复

- **`Color::to_hex()` 前缀统一**：`figcraft_doc::color::Color::to_hex()` 返回不含 `#` 的 6 位十六进制串；`core-session` 的 `format_color_hex` 统一补齐 `#`，确保右侧检查器读写一致。
- **Windows MSVC 1 MB 默认主线程栈在窗口关闭析构时溢出**：首次实机启动 `target\debug\dock-mapper.exe` 时，主窗口正常打开并保持响应（157.5 MB），但在发送 `WM_CLOSE` 关闭最后一个窗口、GPUI debug 帧析构实体树时出现 `thread 'main' has overflowed its stack`。新增 `apps/dock-mapper/build.rs` 设置 `cargo:rustc-link-arg=/STACK:8388608` 后复测，主窗口正常拉起并在 `CloseMainWindow()` 后以 `ExitCode=0`、空 `stderr` 干净退出。

## 自动门禁与实机检查结果

| 检查项 | 实际结果 |
| --- | --- |
| `cargo check --workspace --locked` | 通过，退出码 `0`，零错误、零新增 warning |
| `cargo test --workspace --locked` | 通过，退出码 `0`，合计 **147 passed, 0 failed, 27 ignored**（M4a 新增 4 个单测：`core-session::overview_inspector_figcraft_svg_and_exports_work`、`canvas-bridge::page_default_background_preserves_beautify_page_color`、`platform-win32::parses_common_hotkey_specs`、`app-ui::adaptive_bitrate_scales_with_area_and_clamps`） |
| `cargo tree -p app-ui --depth 1 --locked` | 通过，直接依赖仅含 `canvas-bridge`、`core-session`、`gpui-kit`、`image`、`platform-win32`、`recorder`、`serde_json`、`storage`、`tracing`，**不含任何 `figcraft-*` 或 `figcraft-render`** |
| `cargo tree -p platform-win32 --locked --prefix none` | 通过，无 `gpui` 与 `figcraft` |
| `cargo tree --workspace --locked --prefix none` 禁止包扫描 | 通过，无 `egui`、`eframe`、`winit`、`figcraft-ui-egui`、`figcraft-collab-net` |
| `Cargo.lock` 锁版本核对 | 仅新增 `app-ui` / `dock-mapper` 依赖边，零外部包版本升级；`ort` 与 `ort-sys` 保持 `2.0.0-rc.12` |
| 生产代码占位与静默吞错扫描 | `apps/dock-mapper`、`crates/app-ui`、`crates/core-session`、`crates/canvas-bridge`、`window_style.rs` 零 `todo!()`、零 `unimplemented!()`、零无注释生产 `let _ =` |
| 实机启动与关闭验收（`target\debug\dock-mapper.exe`） | 启动 1.6s 内出现主窗口 `DockMapper — Studio`（`Responding=True`、`WorkingSetMB=114.2`、Direct3D 11.1 / AMD Radeon(TM) Graphics），发送 `CloseMainWindow()` 后 `CleanExited=True`、`ExitCode=0`、`stderr` 为空 |

## 未做交互验证边界与人工验收路径

自动化测试已覆盖 `.figcraft` 存取、`.svg` 导入、PNG/WebP/SVG/PDF 导出、美化背景渲染保留、热键解析、自适应码率及实机窗口启动/关闭；真人键鼠交互（桌面热键拉起全屏遮罩、UIA 悬停吸附、手动画箭头/文字/模糊、贴图右键转入 Studio、区域录屏胶囊录制落盘）需按以下最短路径人工确认：

1. 运行 `cargo run -p dock-mapper --locked`，确认主窗口打开为 Studio 工作台，侧边栏可见 M4b 占位页与快捷入口。
2. 在 Studio 中用顶部工具创建矩形/箭头/文字，通过左侧图层树选中节点并在右侧检查器修改坐标、Fill/Stroke、圆角、投影/模糊、文本排版，按 `Ctrl+Z` / `Ctrl+Y` 验证共享撤销栈，执行保存 `.figcraft`、导入 `.svg` 与导出 PNG/WebP/SVG/PDF。
3. 点击侧边栏「极速截图」（或按 `Ctrl+1`），移动鼠标确认窗口/元素吸附高亮，拉框确认后测试矩形/箭头/文字/模糊标注与「柔和 / 暗色 / 平铺」美化预设（确认页面背景不被透明覆盖）。
4. 在截图浮动栏点击「OCR」确认划词高亮与单击复制，点击「原位译图」（需先配置有效翻译凭据）验证单步撤销；点击「贴图」置顶后再在原生贴图右键点击「在工作台编辑」，验证新标签页打开对应 PNG。
5. 再次截图点击「在工作台打开」，确认同一份含标注与历史的 `CoreSession` 无缝进入 Studio 新标签；再测试截图浮动栏点击「录屏」（或按 `Ctrl+Alt+R`），确认出现 4 条防捕获红色外边框与悬浮录屏胶囊，切换 MP4/WebP、开始/暂停/继续/停止保存并播放输出文件。
