# AGENTS.md — DockMapper Pure-Rust 重构架构守则

本项目是 `dock-mapper` 的纯 Rust 全量重构版（Windows 个人自用），彻底废弃原有的 Tauri 2 / React / WebView2 / TypeScript 前端栈。
核心定位：**单核双模式**——一套 `figcraft` 无头设计引擎 + 一套 `gpui` / `gpui-kit` 界面壳层，同时承载“极速截图与标注工具”和“自用轻量级 Figma 工作台”，并保留原有核心桌面效率模块（原生贴图、本地 PP-OCRv6 与块级翻译、剪贴板历史与 Quick Paste、按键映射、系统监控、无 FFmpeg 区域录屏）。

---

## 1. 范围边界（严禁擅自恢复已废弃功能）

### 保留与新建模块
1. **极速截图模式**：DXGI 抓屏、UI 元素探测吸附、选区框选、FigCraft 矢量标注与截图美化、OCR 划词覆盖层与一键原位翻译图层、二维码解码、贴图联动、一键转入轻量 Figma 工作台。
2. **轻量 Figma 工作台（Studio）**：多标签 `.figcraft` 存取、无限画布缩放平移、左侧图层树、右侧上下文属性检查器、SVG 可编辑导入、PNG/WebP/SVG/PDF 导出。
3. **无 FFmpeg 区域录屏**：静态编译 `webp-animation`（动态 WebP）+ Windows Media Foundation 原生 GPU 硬件编码（MP4 H.264）+ 4 条 2px 外扩 Win32 镂空边框窗。
4. **复用原有纯 Rust 后端**：原生贴图（`native_pin` + 分组归档）、PP-OCRv6（`vendor/paddleocr_rs_onnx` + `resources/ocr/`）、多源/AI 块级翻译与术语表、剪贴板监听与 Quick Paste、运行时按键映射与 Scancode Map、硬件/网络遥测、SQLite 历史与日志、系统托盘。
5. **任务栏监控（已重写保留）**：`platform-win32/src/taskbar_widget/` + `app-ui/src/pages/taskbar_widget.rs`（仅保留重写后的纯 Rust 实现，不再沿用旧 `taskbar.rs` / `widget.rs` / `widget_layout.rs`）。

### 明确删除（禁止迁移或重写）
- ❌ 长截图拼接（旧 `screenshot/stitch.rs`）
- ❌ GIF 录屏与 FFmpeg 外部调用（旧 `screenshot/gif_recorder.rs`，禁止调用系统 `PATH` 或捆绑 `ffmpeg.exe`）
- ❌ 按键可视化与鼠标全屏特效（旧 `key_visualizer.rs` / `visualizer_effects.rs`）
- ❌ 旧版 Tauri 壳、React/TS 前端、`media_protocol.rs`、`ipc_contract.rs`、`legacy_key_mapping.rs`、自动更新与 WinGet 发布脚本

---

## 2. Workspace 依赖红线（违反即视为失败）

全仓库仅允许以下单向依赖流，严禁引入循环依赖或越层调用：

| Crate | 允许依赖的内部 Crate | 允许依赖的重型外部栈 | 禁止依赖 |
| :--- | :--- | :--- | :--- |
| `crates/platform-win32` | 无 | `windows`、`tokio` | `gpui`、`gpui-kit`、`figcraft-*` |
| `crates/storage` | 无 | `rusqlite`、`serde`、`image` | `gpui`、`figcraft-*`、`windows` |
| `crates/ocr-translate` | `paddleocr_rs_onnx`、`storage` | `reqwest`、`image` | `gpui`、`figcraft-*` |
| `crates/recorder` | `platform-win32` | `webp-animation`、`windows` | `gpui`、`figcraft-*`、任何 `ffmpeg` |
| `crates/core-session` | `storage`、`ocr-translate` | `figcraft-doc`、`figcraft-engine`、`figcraft-format`、`figcraft-render`（仅导出） | `gpui`、`gpui-kit` |
| `crates/canvas-bridge` | `core-session`、`platform-win32` | `gpui`（由 `gpui-kit` 再导出）、`figcraft-render`、`image`、`smallvec`、`async-channel` | `figcraft-ui-egui` |
| `crates/app-ui` | `storage`、`core-session`、`canvas-bridge`、`recorder`、`platform-win32` | `gpui-kit` | 直接依赖 `figcraft-*`、`figcraft-render` |
| `apps/dock-mapper` | 以上全部 | `gpui-kit` | 业务逻辑（只做装配与窗口路由） |

**强制约束**：
- **唯一胶水点**：全仓库只有 `crates/canvas-bridge` 允许同时出现 `gpui` 和 `figcraft-render`。
- **禁止引入 FigCraft L6 前端与网络模块**：禁止直接或传递依赖 `figcraft-ui-egui`、`figcraft-collab-net`，以及任何 `egui` / `eframe` / `winit`；只引入 L0–L5 无头内核并锁定根 `Cargo.toml` 中同一个 Git `rev`。明确允许 `figcraft-engine` 传递引入 L2 无头核心 `figcraft-collab`（无网络同步模型）和 `figcraft-plugin`。
- **统一 GPUI 版本**：所有 crate 必须通过 `gpui_kit::gpui` 导入 GPUI 类型，禁止在子 crate 中单独声明另一份 `gpui` 版本。

---

## 3. 核心架构铁律（防呆守则）

1. **禁止在 GPUI 侧维护第二套文档/节点状态**
   - 所有图层坐标、选中状态、Undo/Redo 全部归 `core-session`（封装 `figcraft_engine::Session`）管理。
   - `app-ui` 的按钮和属性检查器只能通过 `SessionPort::run_command(cmd_id, params_json)` 派发命令并读取只读快照，不得缓存可写节点坐标。
2. **禁止在 GPUI 主线程同步调用 `figcraft-render`**
   - 文档渲染必须在 `canvas-bridge` 的独立后台线程运行，且该线程必须长期持有 `figcraft_render::Retained` 实例做增量重绘。
   - 任务投递必须使用单槽覆盖（Latest-Wins），禁止用无界 FIFO 队列堆积过期帧。
3. **像素转换与显存释放不可省略**
   - `figcraft-render` 输出预乘 RGBA8，`gpui::RenderImage` 要求 BGRA8；必须在 `canvas-bridge/src/pixel.rs` 做 R/B 交换，并在 POC 中实测验证半透明阴影是否需要 un-premultiply。
   - 每次替换画布帧或关闭视图时，**必须**调用 `cx.drop_image(old_img, window)` 释放 GPUI Sprite Atlas 显存；严禁只丢弃 `Arc<RenderImage>` 导致 4K 拖拽显存泄漏。
4. **截图选区蒙版、窗口吸附框与 OCR 划词走 GPUI 覆盖层，禁止污染 `figcraft-doc`**
   - 截图暗色遮罩、8 向手柄、对齐线、窗口探测框、只读 OCR 文本高亮框全部放进 `OverlaySnapshot`，由 `canvas-bridge/src/overlay.rs` 用 GPU `paint_quad` 绘制。
   - 仅当用户主动点击“一键原位翻译为可编辑图层”时，才通过 `core-session` 原子命令将翻译块写入 `figcraft-doc`（物理像素坐标必须先除以显示器 `scale_factor` 再叠加底图 Frame 原点）。
5. **录屏全程零 FFmpeg、零整屏 CPU 回读**
   - MP4 必须通过 `ID3D11Device` + `IMFDXGIDeviceManager` + `IMFSinkWriter` 走 GPU 零拷贝硬件编码，并维护 3 块裁剪纹理环形池防止异步编码花屏。
   - WebP 必须先用 `CopySubresourceRegion` 裁剪到小尺寸 `D3D11_USAGE_STAGING` 纹理再回读 CPU。
   - 录屏外框必须用 4 条 2px 外扩置顶 Win32 细窗 + `WDA_EXCLUDEFROMCAPTURE`，禁止用全屏透明覆盖窗。
6. **4 类窗口上限**
   - 全应用仅允许 4 类窗口：① 主工作台窗（`gpui-kit` 多标签）、② 全屏截图遮罩窗（GPUI + `canvas-bridge`）、③ 轻量工具浮窗（Quick Paste / 托盘菜单 / 录屏胶囊与 4 边框）、④ 原生贴图窗（复用 `native_pin`）。

---

## 4. 上游 Pre-1.0 API 先查后写协议（防幻觉指令）

`gpui-kit`、`gpui` 和 `figcraft` 均处于活跃迭代期。在编写或修改任何调用上游 API 的代码前，Agent **必须先执行以下检查，严禁凭记忆瞎猜字段名或方法签名**：

1. 使用 `cargo metadata` 或直接读取 `$CARGO_HOME/git/checkouts/figcraft-*` 与 `gpui-kit-*` 的源码，确认以下真实签名后再写代码：
   - `figcraft_render::retained::Retained` 的构造函数与渲染方法参数（`View` / `Options` / `Pixmap` 字节提取方法）。
   - `figcraft_engine::Session` 的命令派发、指针事件处理、选区查询和文档快照获取 API。
   - `gpui::Window::paint_image`、`gpui::quad`、`gpui::App::drop_image` 与 `Context::spawn_in` 的精确签名。
   - `gpui-kit` 的初始化入口（如 `gpui_kit::init(cx)`）与图表/表格/弹窗/输入控件的导出路径。
2. 如上游 API 与参考骨架有差异，以**实际锁定版本的 crate 源码为准**，仅调整对应隔离层（`core-session/src/session.rs` 或 `canvas-bridge/src/{worker,view,pixel}.rs`），不得破坏对外 trait 契约。

---

## 5. 每个里程碑交付前的强制自检门禁

每次声明一个阶段（M0–M4）完成前，必须按顺序通过以下检查：
1. `cargo check --workspace` 零错误、无新增关键 warning。
2. `cargo test --workspace` 全部通过（含坐标变换、重投影矩形、DPI 换算、帧代际丢弃单测）。
3. 依赖边界核验：运行 `cargo tree -p app-ui --depth 1` 确认 app-ui 直接依赖不含 `figcraft-*`（包括 `figcraft-render`）；运行 `cargo tree -p platform-win32` 确认不包含 `gpui` 与 `figcraft`。
4. 禁止在生产代码中遗留 `todo!()`、`unimplemented!()` 或静默吞错的 `let _ = ...`（显式注释原因的通道通知除外）。
5. 严格按阶段推进：未经确认，不要在一个回合里跨越多个里程碑大改。
6. 必须保留并提交根目录 `Cargo.lock`，锁定 `ort` / `ort-sys` 为 `2.0.0-rc.12`；验证使用 `--locked`，禁止通过 `cargo update` 升级这两个包。
