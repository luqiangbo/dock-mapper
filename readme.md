# DockMapper

Windows 个人桌面效率工具的纯 Rust 实现，基于 `gpui` / `gpui-kit` 原生界面壳层与 `figcraft` 无头矢量引擎（彻底去 Tauri / WebView / FFmpeg，常驻私有内存 `< 100 MB`）。

## 核心功能

- **极速截图与标注**：DXGI 抓屏、UI 元素探测吸附、矢量标注（含聚光灯/水印/马赛克/美化）、取色放大镜、自定义/延时截图，支持截屏时可选隐藏主窗口与桌面宠物。
- **纯 Rust 增量长截图与无 FFmpeg 区域录屏**：纵横向滚动拼接长截图；支持 Windows Media Foundation GPU 硬件编码 MP4（H.264）、动态 WebP、GIF、WASAPI 双轨音频与回放剪辑。
- **轻量 Figma 工作台（Studio）**：多标签 `.figcraft` 存取、无限画布、图层树与属性检查器、SVG 可编辑导入、PNG/WebP/SVG/PDF 导出。
- **多形态原生贴图**：图片 / 划词 / 文本 / 文件 / 颜色 / 动图 / 窗口画中画，支持分组归档与窗外悬浮工具栏。
- **本地 OCR 与翻译**：内置 PP-OCRv6 离线文字识别与划词、二维码解码，支持多源国内外翻译 API、AI 大模型块级翻译、自定义术语表与一键原位翻译图层。
- **剪贴板与 Quick Paste**：剪贴板历史监听、瀑布流预览、二维码分享与快捷键快速粘贴。
- **3D 桌面宠物**：D3D11 + DirectComposition 渲染的拟真小狐狸，支持 23 组骨骼动画、鼠标互动（抚摸、逗玩、抛球、光标避让/跟随）与天气氛围。
- **系统工具**：硬件/网络实时监控与 7/14/30 天历史图表、任务栏监控挂件、纯 Windows 注册表 Scancode Map 按键映射、系统托盘。

## Workspace 结构

| Crate | 职责 |
| :--- | :--- |
| `apps/dock-mapper` | 主程序入口、服务装配与窗口路由 |
| `crates/app-ui` | 基于 `gpui-kit` 与 `components/antd/` 的主工作台、截图/录屏/长截图界面与各业务页 |
| `crates/canvas-bridge` | 唯一胶水层：连接 `gpui` 与 `figcraft-render`（后台增量渲染线程、覆盖层与像素转换） |
| `crates/core-session` | 封装 `figcraft-engine` 文档会话、命令派发、Undo/Redo 与多格式导出 |
| `crates/recorder` | 无 FFmpeg 区域录屏（Media Foundation H.264、动态 WebP、GIF、WASAPI 音频） |
| `crates/ocr-translate` | PP-OCRv6 离线 OCR、二维码解码、多源/AI 翻译与术语表 |
| `crates/platform-win32` | Win32 原生能力：DXGI 抓屏、长截图拼接、原生贴图、3D 桌面宠物、任务栏挂件、剪贴板、热键、Scancode Map、系统遥测、托盘 |
| `crates/storage` | 共享 SQLite 存储（配置、截图历史与缩略图、剪贴板、贴图归档/分组、监控历史、运行日志） |
| `vendor/paddleocr_rs_onnx` | 轻量定制的本地 ONNX OCR 推理封装 |

## 运行与开发命令

环境要求：Windows 10/11（MSVC 工具链）+ Rust；所有命令需携带 `--locked` 以保留根目录 `Cargo.lock`（`ort` / `ort-sys` 锁定为 `2.0.0-rc.12`）。

```powershell
# 开发模式直接运行主程序
cargo run -p dock-mapper --locked

# Release 模式运行 / 构建（推荐日常使用，性能与内存表现更佳）
cargo run -p dock-mapper --release --locked
cargo build -p dock-mapper --release --locked

# 全工作区编译检查
cargo check --workspace --locked

# 运行全工作区单元测试
cargo test --workspace --locked

# 显式运行真实 PP-OCRv6 模型推理测试（默认 ignored）
cargo test -p ocr-translate --test model_inference --locked -- --ignored --nocapture

# 依赖边界核验
cargo tree -p app-ui --depth 1 --locked
cargo tree -p platform-win32 --depth 1 --locked
```

## 资源与数据目录

- **OCR 模型**：开发期自动读取仓库内 `resources/ocr/`；独立部署时放置于 `<exe_dir>/resources/ocr/`。
- **用户数据**：统一存放在 `<exe_dir>/data/`（SQLite 数据库、截图/剪贴板媒体与配置）。
- **默认全局快捷键**：采用 `Ctrl+1..5` 体系（可在设置页自定义）。

## 文档

- 架构约束、UI 规范与内存原则：[AGENTS.md](AGENTS.md)
- 重构方案与里程碑记录：[docs/REFACTOR_PLAN.md](docs/REFACTOR_PLAN.md)
- 上游 API 与运行时核对笔记：[docs/API_NOTES.md](docs/API_NOTES.md)
