下面直接给出两份可直接放进新仓库的完整文档：第一部分复制到根目录作为 **`AGENTS.md`**（硬性架构宪法与防呆护栏），第二部分复制到 **`docs/REFACTOR_PLAN.md`**（按 M0–M4 拆分、内置完整关键代码骨架和验收标准的执行手册）。

---

# 第一部分：`AGENTS.md`（放入新仓库根目录）

```markdown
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

### 明确删除（禁止迁移或重写）
- ❌ 任务栏监控条（旧 `taskbar.rs` / `widget.rs` / `widget_layout.rs`）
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
- **禁止引入 FigCraft L6 模块**：绝不依赖 `figcraft-ui-egui`、`figcraft-collab*`、`figcraft-plugin*`；只引入 L0–L5 无头内核并锁定根 `Cargo.toml` 中同一个 Git `rev`。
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
3. 依赖边界核验：运行 `cargo tree -p app-ui` 确认不包含 `figcraft-render`；运行 `cargo tree -p platform-win32` 确认不包含 `gpui` 与 `figcraft`。
4. 禁止在生产代码中遗留 `todo!()`、`unimplemented!()` 或静默吞错的 `let _ = ...`（显式注释原因的通道通知除外）。
5. 严格按阶段推进：未经确认，不要在一个回合里跨越多个里程碑大改。

```

---

# 第二部分：`docs/REFACTOR_PLAN.md`（Codex 分阶段执行手册与核心代码骨架）

下面将重构拆分为 **5 个严格递进的里程碑（M0 → M4）**。每个里程碑都可以单独作为一个 Codex 会话任务直接下发。

---

## 阶段 M0：初始化 Workspace 与依赖版本验证

### 目标

搭建干净的 Cargo Workspace，固定 `gpui-kit` 与 `figcraft`（仅 L0–L5）的精确提交，迁移静态模型资源，并验证所有外部依赖在当前 Windows MSVC 工具链下可正常拉取和编译。

### 目录结构（必须严格按此创建）

```text
dock-mapper/
├── AGENTS.md
├── Cargo.toml
├── docs/
│   └── REFACTOR_PLAN.md
├── resources/
│   └── ocr/                          # 从旧仓库 src-tauri/resources/ocr/ 原样拷贝
│       ├── NOTICE.md
│       ├── PP-OCRv6_small_det.onnx
│       ├── PP-OCRv6_small_rec.onnx
│       └── ppocr_keys_v6_small.txt
├── vendor/
│   └── paddleocr_rs_onnx/            # 从旧仓库 src-tauri/vendor/paddleocr_rs_onnx/ 原样拷贝
├── apps/
│   └── dock-mapper/
└── crates/
    ├── platform-win32/
    ├── storage/
    ├── ocr-translate/
    ├── recorder/
    ├── core-session/
    ├── canvas-bridge/
    └── app-ui/

```

### 根 `Cargo.toml` 模板

```toml
[workspace]
resolver = "2"
members = [
    "apps/dock-mapper",
    "crates/platform-win32",
    "crates/storage",
    "crates/ocr-translate",
    "crates/recorder",
    "crates/core-session",
    "crates/canvas-bridge",
    "crates/app-ui",
    "vendor/paddleocr_rs_onnx",
]

[workspace.package]
edition = "2024"
publish = false

[workspace.dependencies]
# 通过 gpui-kit 统一锁定配套 gpui 版本（初始化时检查 crates.io 最新稳定版并同步）
gpui-kit = "0.13.0"

# FigCraft 仅引入 L0-L5 无头内核，执行 M0 时先查询 HEAD commit 填死 rev
figcraft-doc    = { git = "https://github.com/storytold/figcraft", rev = "<FILL_EXACT_COMMIT_HASH>" }
figcraft-render = { git = "https://github.com/storytold/figcraft", rev = "<FILL_EXACT_COMMIT_HASH>" }
figcraft-engine = { git = "https://github.com/storytold/figcraft", rev = "<FILL_EXACT_COMMIT_HASH>" }
figcraft-format = { git = "https://github.com/storytold/figcraft", rev = "<FILL_EXACT_COMMIT_HASH>" }

# 通用依赖（从旧 src-tauri/Cargo.toml 对齐版本，防止 vendor/paddleocr_rs_onnx 冲突）
tokio = { version = "1", features = ["rt-multi-thread", "sync", "time", "macros"] }
async-channel = "2"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
rusqlite = { version = "0.32", features = ["bundled"] }
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }
image = { version = "0.25", default-features = false, features = ["png", "jpeg", "webp"] }
smallvec = "1"
thiserror = "2"
tracing = "0.1"
tracing-subscriber = "0.3"
webp-animation = "0.10"
windows = "0.58"

```

### M0 验收标准

1. 所有 8 个自研 crate 与 `vendor/paddleocr_rs_onnx` 拥有最小 `lib.rs` / `main.rs`。
2. `cargo check --workspace` 在 Windows MSVC 下一次通过（如有 `image` / `windows` 传递依赖版本冲突，在本阶段立即对齐）。
3. 核查并记录已拉取的 `figcraft` 与 `gpui-kit` 实际 API 签名到 `docs/API_NOTES.md`，供 M2/M4 直接参照。

---

## 阶段 M1：纯 Rust 底层剥离（零 UI、去 Tauri 化）

### 目标

将旧仓库 `src-tauri/src/` 中全部有价值的纯 Rust 后端迁入 `platform-win32`、`storage`、`ocr-translate`，彻底删除所有 `tauri::*` 引用，统一改用内存事件总线 `AppEvent` 与基于 `current_exe()` 的本地资源定位。

### 逐文件迁移对照表

旧仓库代码可按以下规则直接搬运、精简或丢弃：

| 旧仓库文件 | 新仓库目标路径 | 改造指令 |
| --- | --- | --- |
| `dxgi_capture.rs`<br>

<br>`screenshot/{capture,cursor_capture,element_detection,clipboard,shortcut,scheduled_capture}.rs` | `crates/platform-win32/src/capture/` | 保留核心抓屏/探测逻辑；补充暴露 `ID3D11Device` 与 `ID3D11Texture2D` 接口供 `recorder` 零拷贝使用 |
| `screenshot/native_pin.rs`<br>

<br>`screenshot/{pin_geometry,pin_lifecycle,pin_runtime}.rs` | `crates/platform-win32/src/pin/` | 完整保留原生贴图实现；将 `tauri::AppHandle::emit` 改为发 `AppEvent::PinAction`；右键菜单新增 `OpenInStudio(PinId)` |
| `key_mapping.rs`、`key_types.rs`、`scancode_mapper.rs`、`raw_input.rs`、`admin.rs`<br>

<br>`key_mapping_runtime/{engine,native}.rs` | `crates/platform-win32/src/input/` | 去除 `#[tauri::command]` 宏与 Tauri State 包装，暴露纯 Rust 服务结构 |
| `hardware_telemetry.rs`、`network_monitor.rs`、`sys_monitor.rs`、`sampling_metrics.rs` | `crates/platform-win32/src/telemetry/` | 后台采样线程定时发送 `AppEvent::TelemetrySample` |
| `modules/clipboard/{classifier,config,listener}.rs`、`tray.rs` | `crates/platform-win32/src/{clipboard,tray}.rs` | 剪贴板变化发 `AppEvent::ClipboardCaptured`；托盘点击发 `AppEvent::TrayAction` |
| `core/db.rs`、`history.rs`、`image_store.rs`、`runtime_logs.rs`<br>

<br>`screenshot/pin_archive.rs`、`modules/pin_groups/mod.rs`、`modules/clipboard/store.rs` | `crates/storage/src/` | 全部收口到统一 SQLite 连接与本地数据目录管理，移除 `*_commands.rs` |
| `config.rs`、`config/storage.rs`、`settings.rs` | `crates/storage/src/config.rs` | 精简重写：删除 `widget`、`key_visualizer`、`legacy_key_mapping`、`migration.rs`，新增 `studio` 与 `recorder` 配置项 |
| `ocr.rs`、`ocr_engine_state.rs`、`ocr_spacing.rs`<br>

<br>`translation/{mod,blocks,openai,providers,settings,tests}.rs` | `crates/ocr-translate/src/` | 模型路径改由 `resolve_resource_dir()` 解析（`exe_dir/resources/ocr` 或开发期 `CARGO_MANIFEST_DIR/../../resources/ocr`）；确保 `OcrBlock` 输出物理像素坐标与文本 |
| `taskbar.rs`、`widget*.rs`、`key_visualizer.rs`、`visualizer_effects.rs`、`stitch.rs`、`gif_recorder.rs`、`legacy_key_mapping.rs`、`media_protocol.rs`、`ipc_contract.rs`、`defaults_bootstrap.rs`、`src/`、`capabilities/`、`permissions/` | **直接丢弃** | 严禁复制进新仓库 |

### 统一事件总线定义（放入 `crates/platform-win32/src/events.rs`）

```rust
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub enum AppEvent {
    HotkeyScreenshot,
    HotkeyQuickOcr,
    HotkeyQuickPaste,
    HotkeyRecordRegion,
    ClipboardCaptured { item_id: i64 },
    PinAction(PinEvent),
    TelemetrySample(TelemetryPoint),
    TrayMenuRequested { screen_x: i32, screen_y: i32 },
    TrayOpenStudio,
    TrayQuit,
}

#[derive(Debug, Clone)]
pub enum PinEvent {
    OpenInStudio { pin_id: String, image_path: PathBuf },
    Closed { pin_id: String },
}

#[derive(Debug, Clone)]
pub struct TelemetryPoint {
    pub timestamp_ms: i64,
    pub cpu_percent: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub gpu_percent: Option<f32>,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
}

```

### M1 验收标准

1. `platform-win32`、`storage`、`ocr-translate` 全部零 `tauri` 依赖，通过 `cargo check` 和原有 `translation/tests.rs` 等单元测试。
2. 编写一个最小集成测试：用 `ocr-translate` 读取一张本地测试图，成功加载 `PP-OCRv6_small_*.onnx` 并返回带坐标的文本块。

---

## 阶段 M2：`core-session` 与 `canvas-bridge` 核心落地（最高风险先打穿）

### 目标

建立 FigCraft 无头引擎防腐层（`core-session`）和 GPUI 唯一渲染桥接层（`canvas-bridge`），跑通“DXGI 抓屏首帧 → FigCraft 增量 CPU 渲染 → BGRA8 `RenderImage` 上屏与显存释放 → GPU 平移缩放重投影 → 无状态叠加层（截图遮罩/吸附框/OCR 划词/节点选框）”。

### 2.1 `crates/canvas-bridge/src/protocol.rs`

```rust
use std::sync::Arc;
use gpui_kit::gpui::RenderImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasMode {
    /// 极速截图模式：允许先用 RawCapture 零延迟拉框，确认或开始标注后切入 EngineFrame
    QuickCapture,
    /// 轻量 Figma 工作台模式：无限画布、缩放平移、图层编辑
    Studio,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportState {
    /// 视口左上角对应的文档世界坐标（逻辑像素）
    pub origin_world: [f32; 2],
    /// 缩放倍率（1.0 = 100%）
    pub zoom: f32,
    /// 画布物理像素宽高
    pub viewport_px: [u32; 2],
    /// 显示器 DPI 缩放因子（如 1.0 / 1.25 / 1.5 / 2.0）
    pub scale_factor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderQuality {
    InteractiveLod,
    Full,
}

#[derive(Debug, Clone)]
pub struct RenderJob {
    pub generation: u64,
    pub doc_snapshot: Arc<figcraft_doc::Document>,
    pub page_id: figcraft_doc::NodeId,
    pub viewport: ViewportState,
    pub quality: RenderQuality,
}

#[derive(Clone)]
pub struct RenderedFrame {
    pub generation: u64,
    pub rendered_viewport: ViewportState,
    pub image: Arc<RenderImage>,
}

#[derive(Clone)]
pub enum FrameSource {
    /// 截图热键刚触发时的 DXGI 原始帧（已是 BGRA8，无需过 FigCraft）
    RawCapture {
        image: Arc<RenderImage>,
        size_px: [u32; 2],
    },
    /// FigCraft 增量 CPU 渲染产出的统一文档帧
    EngineFrame(RenderedFrame),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideLine {
    pub start: [f32; 2],
    pub end: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct OcrOverlayBlock {
    pub id: u64,
    /// 文档逻辑坐标系下的文本块包围盒（原始物理像素已除以采集 DPI）
    pub bounds_world: RectF,
    pub hovered: bool,
    pub selected: bool,
    pub inline_translation: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct OverlaySnapshot {
    /// 截图选区（画布局部逻辑坐标）
    pub capture_crop: Option<RectF>,
    /// 截图未落框前：element_detection 探测到的窗口/控件框（画布局部逻辑坐标）
    pub detected_window_rect: Option<RectF>,
    /// 选中节点包围盒（文档世界坐标）
    pub selection_bounds: Option<RectF>,
    /// 悬停节点包围盒（文档世界坐标）
    pub hover_bounds: Option<RectF>,
    /// 对齐吸附辅助线（文档世界坐标）
    pub snap_guides: Vec<GuideLine>,
    /// 是否绘制 8 向缩放手柄
    pub show_resize_handles: bool,
    /// 只读 OCR 文本高亮层（绝不污染 figcraft-doc）
    pub ocr_blocks: Vec<OcrOverlayBlock>,
}

#[derive(Debug, Clone)]
pub enum CanvasPointerEvent {
    Down { world_pos: [f32; 2], screen_pos: [f32; 2], button: u8, shift: bool },
    Move { world_pos: [f32; 2], screen_pos: [f32; 2], shift: bool },
    Up   { world_pos: [f32; 2], screen_pos: [f32; 2], button: u8 },
}

/// 引擎对外唯一窄接口（core-session 实现，canvas-bridge 与 app-ui 消费）
pub trait SessionPort: Send + Sync {
    fn run_command(&self, cmd_id: &str, params_json: &str) -> Result<(), String>;
    fn handle_pointer(&self, event: CanvasPointerEvent, viewport: ViewportState) -> bool;
    fn current_render_input(&self) -> (u64, Arc<figcraft_doc::Document>, figcraft_doc::NodeId);
    fn overlay_snapshot(&self) -> OverlaySnapshot;
}

```

### 2.2 `crates/canvas-bridge/src/pixel.rs`

```rust
use std::sync::Arc;
use gpui_kit::gpui::{App, RenderImage, Window};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;

use crate::protocol::FrameSource;

/// 将 FigCraft 渲染的 RGBA8 Pixmap 转为 GPUI RenderImage（BGRA8）
/// 若文档使用广色域 Display P3，需先转 sRGB 再进入此函数
pub fn pixmap_to_render_image(
    width: u32,
    height: u32,
    mut rgba_bytes: Vec<u8>,
    needs_unpremultiply: bool,
) -> Option<Arc<RenderImage>> {
    if needs_unpremultiply {
        unpremultiply_in_place(&mut rgba_bytes);
    }

    // 原地 R <-> B 通道交换（RGBA8 -> BGRA8）
    for px in rgba_bytes.chunks_exact_mut(4) {
        px.swap(0, 2);
    }

    let buffer = RgbaImage::from_raw(width, height, rgba_bytes)?;
    let frames = SmallVec::from_elem(Frame::new(buffer), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

/// 将 DXGI 已为 BGRA8 的原始截屏帧直接封装为 RenderImage（零通道交换）
pub fn bgra_to_render_image(
    width: u32,
    height: u32,
    bgra_bytes: Vec<u8>,
) -> Option<Arc<RenderImage>> {
    let buffer = RgbaImage::from_raw(width, height, bgra_bytes)?;
    let frames = SmallVec::from_elem(Frame::new(buffer), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

/// 显存槽位：替换或释放时强制通知 GPUI 从 Sprite Atlas 移除旧纹理
#[derive(Default)]
pub struct GpuImageSlot {
    current: Option<FrameSource>,
}

impl GpuImageSlot {
    pub fn current(&self) -> Option<&FrameSource> {
        self.current.as_ref()
    }

    pub fn replace(&mut self, next: FrameSource, window: &mut Window, cx: &mut App) {
        if let Some(old) = self.current.replace(next) {
            Self::release_source(old, Some(window), cx);
        }
    }

    pub fn clear(&mut self, window: Option<&mut Window>, cx: &mut App) {
        if let Some(old) = self.current.take() {
            Self::release_source(old, window, cx);
        }
    }

    fn release_source(source: FrameSource, window: Option<&mut Window>, cx: &mut App) {
        let img = match source {
            FrameSource::RawCapture { image, .. } => image,
            FrameSource::EngineFrame(frame) => frame.image,
        };
        cx.drop_image(img, window);
    }
}

fn unpremultiply_in_place(bytes: &mut [u8]) {
    for px in bytes.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255) / a).min(255) as u8;
        }
    }
}

```

### 2.3 `crates/canvas-bridge/src/viewport.rs`

```rust
use crate::protocol::{RectF, ViewportState};

/// 计算旧渲染帧在当前相机下的逻辑像素绘制区域，供 GPUI 实时 GPU 重投影
pub fn compute_reprojection_rect(rendered: ViewportState, current: ViewportState) -> RectF {
    let scale_ratio = current.zoom / rendered.zoom;
    let rendered_w_logical = rendered.viewport_px[0] as f32 / rendered.scale_factor;
    let rendered_h_logical = rendered.viewport_px[1] as f32 / rendered.scale_factor;

    let dx_world = rendered.origin_world[0] - current.origin_world[0];
    let dy_world = rendered.origin_world[1] - current.origin_world[1];

    RectF {
        x: dx_world * current.zoom,
        y: dy_world * current.zoom,
        w: rendered_w_logical * scale_ratio,
        h: rendered_h_logical * scale_ratio,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_viewport_matches_logical_size() {
        let vp = ViewportState {
            origin_world: [100.0, 50.0],
            zoom: 2.0,
            viewport_px: [2000, 1000],
            scale_factor: 2.0,
        };
        let r = compute_reprojection_rect(vp, vp);
        assert!((r.x - 0.0).abs() < 1e-4);
        assert!((r.y - 0.0).abs() < 1e-4);
        assert!((r.w - 1000.0).abs() < 1e-4);
        assert!((r.h - 500.0).abs() < 1e-4);
    }
}

```

### 2.4 `crates/canvas-bridge/src/worker.rs`

```rust
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use crate::pixel::pixmap_to_render_image;
use crate::protocol::{RenderJob, RenderedFrame};

struct LatestJobSlot {
    state: Mutex<SlotState>,
    cvar: Condvar,
}

struct SlotState {
    pending: Option<RenderJob>,
    shutdown: bool,
}

pub struct RenderWorkerHandle {
    slot: Arc<LatestJobSlot>,
    latest_ready: Arc<Mutex<Option<RenderedFrame>>>,
    _join: Option<JoinHandle<()>>,
}

impl RenderWorkerHandle {
    pub fn spawn(on_frame_ready: impl Fn() + Send + 'static) -> Self {
        let slot = Arc::new(LatestJobSlot {
            state: Mutex::new(SlotState { pending: None, shutdown: false }),
            cvar: Condvar::new(),
        });
        let latest_ready = Arc::new(Mutex::new(None));

        let slot_bg = Arc::clone(&slot);
        let ready_bg = Arc::clone(&latest_ready);

        let join = thread::Builder::new()
            .name("figcraft-render-worker".into())
            .spawn(move || {
                // Codex 实现时：先读取锁定 commit 的 figcraft-render 源码核对 Retained 与 render 方法签名
                let mut retained = figcraft_render::retained::Retained::new();

                loop {
                    let job = {
                        let mut guard = slot_bg.state.lock().unwrap();
                        while guard.pending.is_none() && !guard.shutdown {
                            guard = slot_bg.cvar.wait(guard).unwrap();
                        }
                        if guard.shutdown {
                            break;
                        }
                        guard.pending.take().unwrap()
                    };

                    // 此处封装对锁定 figcraft-render 版本的唯一调用点：
                    // 1) 构造 View (origin_world / zoom / viewport_px / scale_factor)
                    // 2) 按 job.quality 选择 LOD 或 Full 选项
                    // 3) 若输出为 Display P3，先调用 figcraft_render::to_srgb
                    let (w, h, rgba_bytes) = execute_retained_render(&mut retained, &job);

                    // needs_unpremultiply 须在 M2 POC 实测白底/黑底半透明阴影后确定 true 或 false
                    if let Some(image) = pixmap_to_render_image(w, h, rgba_bytes, false) {
                        let frame = RenderedFrame {
                            generation: job.generation,
                            rendered_viewport: job.viewport,
                            image,
                        };
                        *ready_bg.lock().unwrap() = Some(frame);
                        on_frame_ready();
                    }
                }
            })
            .expect("failed to spawn figcraft render worker");

        Self {
            slot,
            latest_ready,
            _join: Some(join),
        }
    }

    /// 非阻塞提交，新任务直接覆盖未开始的旧任务
    pub fn submit(&self, job: RenderJob) {
        let mut guard = self.slot.state.lock().unwrap();
        guard.pending = Some(job);
        self.slot.cvar.notify_one();
    }

    pub fn take_ready_frame(&self) -> Option<RenderedFrame> {
        self.latest_ready.lock().unwrap().take()
    }
}

impl Drop for RenderWorkerHandle {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.state.lock() {
            guard.shutdown = true;
            self.slot.cvar.notify_one();
        }
    }
}

```

### 2.5 `crates/canvas-bridge/src/overlay.rs`

```rust
use gpui_kit::gpui::{
    fill, point, px, quad, rgba, size, transparent_black, BorderStyle, Bounds, Corners, Edges,
    Hsla, Pixels, Window,
};

use crate::protocol::{OverlaySnapshot, RectF, ViewportState};

const MASK_DIM_COLOR: u32 = 0x0000_008C;    // 选区外暗色蒙版 (~55% alpha)
const ACCENT_BLUE: u32 = 0x1677_FFFF;       // 选中框 / 选区主色
const HOVER_BLUE: u32 = 0x1677_FFAA;        // 悬停探测高亮
const SNAP_GUIDE_RED: u32 = 0xFF4D_4FFF;    // 对齐吸附参考线
const OCR_FILL_IDLE: u32 = 0x1677_FF1A;     // OCR 静默浅蓝底
const OCR_FILL_HOVER: u32 = 0x1677_FF40;    // OCR 悬停底色
const OCR_FILL_SELECTED: u32 = 0x1677_FF66; // OCR 选中底色

pub fn paint_overlay(
    window: &mut Window,
    canvas_bounds: Bounds<Pixels>,
    viewport: ViewportState,
    snapshot: &OverlaySnapshot,
) {
    // 1. 截图模式：4 块矩形暗色蒙版 + 选区框 + 8 手柄（或未落框前的窗口探测框）
    if let Some(crop) = snapshot.capture_crop {
        let crop_screen = logical_rect_to_bounds(canvas_bounds, crop);
        paint_four_quad_dim_mask(window, canvas_bounds, crop_screen);
        paint_box_outline(window, crop_screen, rgba(ACCENT_BLUE).into(), 1.5);
        if snapshot.show_resize_handles {
            paint_eight_handles(window, crop_screen);
        }
    } else if let Some(win_rect) = snapshot.detected_window_rect {
        let win_bounds = logical_rect_to_bounds(canvas_bounds, win_rect);
        paint_box_outline(window, win_bounds, rgba(ACCENT_BLUE).into(), 2.0);
    }

    // 2. 只读 OCR 文本高亮覆盖层（与 figcraft-doc 完全隔离）
    for block in &snapshot.ocr_blocks {
        let b = world_rect_to_bounds(canvas_bounds, viewport, block.bounds_world);
        let bg = if block.selected {
            rgba(OCR_FILL_SELECTED)
        } else if block.hovered {
            rgba(OCR_FILL_HOVER)
        } else {
            rgba(OCR_FILL_IDLE)
        };
        window.paint_quad(fill(b, bg));
        if block.hovered || block.selected {
            paint_box_outline(window, b, rgba(ACCENT_BLUE).into(), 1.0);
        }
    }

    // 3. 节点悬停框
    if let Some(hover) = snapshot.hover_bounds {
        let b = world_rect_to_bounds(canvas_bounds, viewport, hover);
        paint_box_outline(window, b, rgba(HOVER_BLUE).into(), 1.0);
    }

    // 4. 当前选中节点包围盒 + 8 向手柄
    if let Some(sel) = snapshot.selection_bounds {
        let b = world_rect_to_bounds(canvas_bounds, viewport, sel);
        paint_box_outline(window, b, rgba(ACCENT_BLUE).into(), 1.5);
        if snapshot.show_resize_handles {
            paint_eight_handles(window, b);
        }
    }

    // 5. 对齐吸附参考线
    for guide in &snapshot.snap_guides {
        let x1 = world_x_to_screen(canvas_bounds, viewport, guide.start[0]);
        let y1 = world_y_to_screen(canvas_bounds, viewport, guide.start[1]);
        let x2 = world_x_to_screen(canvas_bounds, viewport, guide.end[0]);
        let y2 = world_y_to_screen(canvas_bounds, viewport, guide.end[1]);

        let min_x = x1.min(x2);
        let min_y = y1.min(y2);
        let w = (x2 - x1).abs().max(1.0);
        let h = (y2 - y1).abs().max(1.0);

        window.paint_quad(fill(
            Bounds::new(point(px(min_x), px(min_y)), size(px(w), px(h))),
            rgba(SNAP_GUIDE_RED),
        ));
    }
}

fn paint_four_quad_dim_mask(window: &mut Window, outer: Bounds<Pixels>, inner: Bounds<Pixels>) {
    let dim = rgba(MASK_DIM_COLOR);
    let ox = f32::from(outer.origin.x);
    let oy = f32::from(outer.origin.y);
    let ow = f32::from(outer.size.width);
    let oh = f32::from(outer.size.height);

    let ix = f32::from(inner.origin.x).clamp(ox, ox + ow);
    let iy = f32::from(inner.origin.y).clamp(oy, oy + oh);
    let ir = (f32::from(inner.origin.x) + f32::from(inner.size.width)).clamp(ox, ox + ow);
    let ib = (f32::from(inner.origin.y) + f32::from(inner.size.height)).clamp(oy, oy + oh);

    if iy > oy {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(oy)), size(px(ow), px(iy - oy))),
            dim,
        ));
    }
    if ib < oy + oh {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(ib)), size(px(ow), px(oy + oh - ib))),
            dim,
        ));
    }
    if ix > ox && ib > iy {
        window.paint_quad(fill(
            Bounds::new(point(px(ox), px(iy)), size(px(ix - ox), px(ib - iy))),
            dim,
        ));
    }
    if ir < ox + ow && ib > iy {
        window.paint_quad(fill(
            Bounds::new(point(px(ir), px(iy)), size(px(ox + ow - ir), px(ib - iy))),
            dim,
        ));
    }
}

fn paint_box_outline(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla, width: f32) {
    window.paint_quad(quad(
        bounds,
        Corners::default(),
        transparent_black(),
        Edges::all(px(width)),
        color,
        BorderStyle::Solid,
    ));
}

fn paint_eight_handles(window: &mut Window, b: Bounds<Pixels>) {
    let x = f32::from(b.origin.x);
    let y = f32::from(b.origin.y);
    let w = f32::from(b.size.width);
    let h = f32::from(b.size.height);
    let hs = 7.0_f32;
    let half = hs * 0.5;

    let points = [
        (x, y),
        (x + w * 0.5, y),
        (x + w, y),
        (x + w, y + h * 0.5),
        (x + w, y + h),
        (x + w * 0.5, y + h),
        (x, y + h),
        (x, y + h * 0.5),
    ];

    for (cx, cy) in points {
        let handle_bounds = Bounds::new(
            point(px(cx - half), px(cy - half)),
            size(px(hs), px(hs)),
        );
        window.paint_quad(quad(
            handle_bounds,
            Corners::all(px(1.5)),
            rgba(0xFFFF_FFFF),
            Edges::all(px(1.2)),
            rgba(ACCENT_BLUE),
            BorderStyle::Solid,
        ));
    }
}

fn logical_rect_to_bounds(canvas: Bounds<Pixels>, r: RectF) -> Bounds<Pixels> {
    Bounds::new(
        point(canvas.origin.x + px(r.x), canvas.origin.y + px(r.y)),
        size(px(r.w), px(r.h)),
    )
}

fn world_rect_to_bounds(canvas: Bounds<Pixels>, vp: ViewportState, r: RectF) -> Bounds<Pixels> {
    let sx = (r.x - vp.origin_world[0]) * vp.zoom;
    let sy = (r.y - vp.origin_world[1]) * vp.zoom;
    Bounds::new(
        point(canvas.origin.x + px(sx), canvas.origin.y + px(sy)),
        size(px(r.w * vp.zoom), px(r.h * vp.zoom)),
    )
}

#[inline]
fn world_x_to_screen(canvas: Bounds<Pixels>, vp: ViewportState, wx: f32) -> f32 {
    f32::from(canvas.origin.x) + (wx - vp.origin_world[0]) * vp.zoom
}

#[inline]
fn world_y_to_screen(canvas: Bounds<Pixels>, vp: ViewportState, wy: f32) -> f32 {
    f32::from(canvas.origin.y) + (wy - vp.origin_world[1]) * vp.zoom
}

```

### 2.6 `crates/canvas-bridge/src/view.rs`（`FigCanvasView` 完整 GPUI 桥接骨架）

```rust
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::gpui::{
    canvas, div, point, px, size, App, Bounds, ContentMask, Context, Corners, FocusHandle,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta,
    ScrollWheelEvent, Styled, Subscription, Task, Window,
};

use crate::overlay::paint_overlay;
use crate::pixel::GpuImageSlot;
use crate::protocol::{
    CanvasMode, CanvasPointerEvent, FrameSource, RenderJob, RenderQuality, SessionPort,
    ViewportState,
};
use crate::viewport::compute_reprojection_rect;
use crate::worker::RenderWorkerHandle;

const SETTLE_FULL_RENDER_MS: u64 = 120;
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 32.0;

#[derive(Debug, Clone, Copy)]
struct PanDragState {
    start_screen: [f32; 2],
    start_origin_world: [f32; 2],
}

pub struct FigCanvasView {
    mode: CanvasMode,
    session: Arc<dyn SessionPort>,
    worker: RenderWorkerHandle,
    image_slot: GpuImageSlot,

    viewport: ViewportState,
    last_bounds: Bounds<Pixels>,
    next_generation: u64,
    last_applied_generation: u64,

    space_pressed: bool,
    pan_drag: Option<PanDragState>,

    focus_handle: FocusHandle,
    settle_task: Option<Task<()>>,
    _frame_rx_task: Task<()>,
    _release_sub: Subscription,
}

impl FigCanvasView {
    pub fn new(
        mode: CanvasMode,
        session: Arc<dyn SessionPort>,
        initial_raw_capture: Option<FrameSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (notify_tx, notify_rx) = async_channel::bounded::<()>(1);
        let worker = RenderWorkerHandle::spawn(move || {
            let _ = notify_tx.try_send(());
        });

        let frame_rx_task = cx.spawn_in(window, async move |this, cx| {
            while notify_rx.recv().await.is_ok() {
                let updated = this.update_in(cx, |view, window, cx| {
                    if let Some(frame) = view.worker.take_ready_frame() {
                        if frame.generation >= view.last_applied_generation {
                            view.last_applied_generation = frame.generation;
                            view.image_slot.replace(
                                FrameSource::EngineFrame(frame),
                                window,
                                cx,
                            );
                            cx.notify();
                        }
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let release_sub = cx.on_release(|view: &mut Self, cx: &mut App| {
            view.image_slot.clear(None, cx);
        });

        let mut image_slot = GpuImageSlot::default();
        if let Some(raw) = initial_raw_capture {
            image_slot.replace(raw, window, cx);
        }

        let viewport = ViewportState {
            origin_world: [0.0, 0.0],
            zoom: 1.0,
            viewport_px: [0, 0],
            scale_factor: window.scale_factor(),
        };

        Self {
            mode,
            session,
            worker,
            image_slot,
            viewport,
            last_bounds: Bounds::default(),
            next_generation: 0,
            last_applied_generation: 0,
            space_pressed: false,
            pan_drag: None,
            focus_handle: cx.focus_handle(),
            settle_task: None,
            _frame_rx_task: frame_rx_task,
            _release_sub: release_sub,
        }
    }

    pub fn enter_engine_rendering(&mut self, cx: &mut Context<Self>) {
        self.request_render(RenderQuality::Full, cx);
    }

    pub fn notify_document_changed(&mut self, cx: &mut Context<Self>) {
        self.request_render(RenderQuality::Full, cx);
    }

    pub fn request_render(&mut self, quality: RenderQuality, cx: &mut Context<Self>) {
        if self.viewport.viewport_px[0] == 0 || self.viewport.viewport_px[1] == 0 {
            return;
        }
        let (_doc_rev, doc_snapshot, page_id) = self.session.current_render_input();
        self.next_generation = self.next_generation.wrapping_add(1);

        self.worker.submit(RenderJob {
            generation: self.next_generation,
            doc_snapshot,
            page_id,
            viewport: self.viewport,
            quality,
        });

        if quality == RenderQuality::InteractiveLod {
            self.schedule_settle_full_render(cx);
        } else {
            self.settle_task = None;
        }
    }

    fn schedule_settle_full_render(&mut self, cx: &mut Context<Self>) {
        self.settle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SETTLE_FULL_RENDER_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                view.request_render(RenderQuality::Full, cx);
            });
        }));
    }

    fn sync_viewport_metrics(
        &mut self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) {
        let width_px = (f32::from(bounds.size.width) * scale_factor).round().max(1.0) as u32;
        let height_px = (f32::from(bounds.size.height) * scale_factor).round().max(1.0) as u32;

        let changed = self.last_bounds != bounds
            || self.viewport.viewport_px != [width_px, height_px]
            || (self.viewport.scale_factor - scale_factor).abs() > f32::EPSILON;

        if !changed {
            return;
        }

        self.last_bounds = bounds;
        self.viewport.viewport_px = [width_px, height_px];
        self.viewport.scale_factor = scale_factor;

        let is_raw = matches!(self.image_slot.current(), Some(FrameSource::RawCapture { .. }));
        if !is_raw {
            self.request_render(RenderQuality::Full, cx);
        }
    }

    fn to_local_and_world(&self, pos: Point<Pixels>) -> ([f32; 2], [f32; 2]) {
        let sx = f32::from(pos.x - self.last_bounds.origin.x);
        let sy = f32::from(pos.y - self.last_bounds.origin.y);
        let wx = self.viewport.origin_world[0] + sx / self.viewport.zoom;
        let wy = self.viewport.origin_world[1] + sy / self.viewport.zoom;
        ([sx, sy], [wx, wy])
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle);
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);

        let wants_pan = self.mode == CanvasMode::Studio
            && (event.button == MouseButton::Middle
                || (event.button == MouseButton::Left && self.space_pressed));

        if wants_pan {
            self.pan_drag = Some(PanDragState {
                start_screen: screen_pos,
                start_origin_world: self.viewport.origin_world,
            });
            return;
        }

        let button = map_mouse_button(event.button);
        let dirty = self.session.handle_pointer(
            CanvasPointerEvent::Down {
                world_pos,
                screen_pos,
                button,
                shift: event.modifiers.shift,
            },
            self.viewport,
        );
        if dirty {
            self.request_render(RenderQuality::InteractiveLod, cx);
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (screen_pos, world_pos) = self.to_local_and_world(event.position);

        if let Some(drag) = self.pan_drag {
            let dx = (screen_pos[0] - drag.start_screen[0]) / self.viewport.zoom;
            let dy = (screen_pos[1] - drag.start_screen[1]) / self.viewport.zoom;
            self.viewport.origin_world = [
                drag.start_origin_world[0] - dx,
                drag.start_origin_world[1] - dy,
            ];
            self.request_render(RenderQuality::InteractiveLod, cx);
            cx.notify();
            return;
        }

        let dirty = self.session.handle_pointer(
            CanvasPointerEvent::Move {
                world_pos,
                screen_pos,
                shift: event.modifiers.shift,
            },
            self.viewport,
        );
        if dirty {
            self.request_render(RenderQuality::InteractiveLod, cx);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.pan_drag.take().is_some() {
            self.request_render(RenderQuality::Full, cx);
            cx.notify();
            return;
        }

        let (screen_pos, world_pos) = self.to_local_and_world(event.position);
        let dirty = self.session.handle_pointer(
            CanvasPointerEvent::Up {
                world_pos,
                screen_pos,
                button: map_mouse_button(event.button),
            },
            self.viewport,
        );
        if dirty {
            self.request_render(RenderQuality::Full, cx);
        }
        cx.notify();
    }

    fn on_scroll_wheel(&mut self, event: &ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != CanvasMode::Studio {
            return;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
        };

        if event.modifiers.control {
            let (screen_pos, world_before) = self.to_local_and_world(event.position);
            let factor = (1.0 + dy * 0.0025).clamp(0.5, 2.0);
            let next_zoom = (self.viewport.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            self.viewport.zoom = next_zoom;
            self.viewport.origin_world = [
                world_before[0] - screen_pos[0] / next_zoom,
                world_before[1] - screen_pos[1] / next_zoom,
            ];
        } else {
            self.viewport.origin_world[0] -= dx / self.viewport.zoom;
            self.viewport.origin_world[1] -= dy / self.viewport.zoom;
        }

        self.request_render(RenderQuality::InteractiveLod, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.space_pressed = true;
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.space_pressed = false;
        }
    }
}

fn map_mouse_button(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
        _ => 3,
    }
}

impl Render for FigCanvasView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().clone();
        let frame_source = self.image_slot.current().cloned();
        let viewport = self.viewport;
        let overlay_snapshot = self.session.overlay_snapshot();

        div()
            .id("fig-canvas-root")
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            // 防止鼠标拖出画布外松开导致粘手（接入时核对当前 gpui 的 on_mouse_up_out 签名）
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        entity.update(cx, |view, cx| {
                            view.sync_viewport_metrics(bounds, scale, cx);
                        });
                    },
                    move |bounds, _state, window, _cx| {
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            if let Some(source) = &frame_source {
                                match source {
                                    FrameSource::RawCapture { image, .. } => {
                                        let _ = window.paint_image(
                                            bounds,
                                            Corners::default(),
                                            Arc::clone(image),
                                            0,
                                            false,
                                        );
                                    }
                                    FrameSource::EngineFrame(frame) => {
                                        let reproj = compute_reprojection_rect(
                                            frame.rendered_viewport,
                                            viewport,
                                        );
                                        let draw_bounds = Bounds::new(
                                            point(
                                                bounds.origin.x + px(reproj.x),
                                                bounds.origin.y + px(reproj.y),
                                            ),
                                            size(px(reproj.w), px(reproj.h)),
                                        );
                                        let _ = window.paint_image(
                                            draw_bounds,
                                            Corners::default(),
                                            Arc::clone(&frame.image),
                                            0,
                                            false,
                                        );
                                    }
                                }
                            }
                            paint_overlay(window, bounds, viewport, &overlay_snapshot);
                        });
                    },
                )
                .size_full(),
            )
    }
}

```

### 2.7 `crates/core-session` 关键契约（DPI 换算与 OCR 转图层）

Codex 实现 `core-session/src/capture_doc.rs` 时必须严格遵守以下坐标换算，防止 Windows 125% / 150% / 200% 缩放下译文块偏移：

```rust
/// 将 OCR 引擎返回的物理像素框转换为 FigCraft 文档逻辑坐标
pub fn ocr_physical_px_to_world_rect(
    px_x: f32,
    px_y: f32,
    px_w: f32,
    px_h: f32,
    capture_scale_factor: f32,
    screenshot_frame_origin: [f32; 2],
) -> [f32; 4] {
    let inv = 1.0 / capture_scale_factor.max(0.5);
    [
        screenshot_frame_origin[0] + px_x * inv,
        screenshot_frame_origin[1] + px_y * inv,
        px_w * inv,
        px_h * inv,
    ]
}

```

* **一键原位译图命令**：在 `figcraft-doc` 内以单次原子事务（保证一次 Ctrl+Z 可完整撤销）创建一个 `TranslationLayer` 组；每个块由“采样周边像素底色的遮罩 `Rect` + 固定宽度、自动换行、按字符长度比动态缩放字号的 `Text` 节点”组成。
* **剪贴板导出**：若当前文档处于广色域（如 Display P3），导出到 Windows 剪贴板前必须调用 `figcraft_render::to_srgb` 转换，避免粘贴到普通软件偏色。

### M2 验收标准（含 POC 硬指标）

1. 跑通最小示例窗：载入一张 4K 截图作为 Frame 底图，叠加圆角矩形、半透明投影与箭头，在 GPUI 中正常显示，白底和黑底均无阴影黑边（验证 `needs_unpremultiply` 取值）。
2. 连续拖拽画布与节点 30 秒，在 Windows 任务管理器中确认 GPU 专用内存水位平稳无持续爬升（验证 `GpuImageSlot::replace` 释放有效）。
3. 验证 `compute_reprojection_rect` 与 `ocr_physical_px_to_world_rect` 单测全部通过。

---

## 阶段 M3：无 FFmpeg 区域录屏（`crates/recorder`，方案 A）

### 目标

实现零外部进程、无 FFmpeg 的区域录屏模块：动态 WebP 走静态编译 `webp-animation`，视频 MP4 走 Windows Media Foundation 原生 GPU 硬件 H.264 零拷贝编码，配合 4 条 2px 外扩 Win32 边框。

### 3.1 `crates/recorder/Cargo.toml`

```toml
[package]
name = "recorder"
version = "0.1.0"
edition.workspace = true

[dependencies]
platform-win32 = { path = "../platform-win32" }
thiserror.workspace = true
tracing.workspace = true
webp-animation.workspace = true

[dependencies.windows]
workspace = true
features = [
    "Win32_Foundation",
    "Win32_Graphics_Direct3D10",
    "Win32_Graphics_Direct3D11",
    "Win32_Graphics_Dxgi",
    "Win32_Graphics_Dxgi_Common",
    "Win32_Graphics_Gdi",
    "Win32_Media_MediaFoundation",
    "Win32_System_Com",
    "Win32_System_LibraryLoader",
    "Win32_UI_WindowsAndMessaging",
]

```

### 3.2 `crates/recorder/src/lib.rs`

```rust
pub mod border_window;
pub mod d3d_crop;
pub mod mp4_sink;
pub mod session;
pub mod webp_sink;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

#[derive(Debug, Clone, Copy)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    /// H.264 / NV12 硬编要求宽高为偶数，统一向下对齐
    pub fn aligned_even(self) -> Self {
        Self {
            x: self.x,
            y: self.y,
            width: (self.width & !1).max(2),
            height: (self.height & !1).max(2),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum RecordFormat {
    AnimatedWebp { quality: f32 },
    Mp4H264 { bitrate_bps: u32 },
}

#[derive(Debug, Clone)]
pub struct RecordConfig {
    pub rect: CropRect,
    pub fps: u32,
    pub format: RecordFormat,
    pub output_path: PathBuf,
    pub include_cursor: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("Win32 / Media Foundation 错误: {0}")]
    Win32(#[from] windows::core::Error),
    #[error("WebP 编码错误: {0}")]
    Webp(String),
    #[error("文件写入失败: {0}")]
    Io(#[from] std::io::Error),
}

pub struct RecorderHandle {
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<Result<PathBuf, RecordError>>>,
}

impl RecorderHandle {
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn stop_and_finish(mut self) -> Result<PathBuf, RecordError> {
        self.stop.store(true, Ordering::Release);
        match self.join.take() {
            Some(h) => h.join().map_err(|_| RecordError::Webp("录屏线程 panic".into()))?,
            None => Err(RecordError::Webp("录制会话已结束".into())),
        }
    }
}

```

### 3.3 `crates/recorder/src/d3d_crop.rs`（3 纹理环形池 + 小 Staging 裁剪）

```rust
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::{CropRect, RecordError};

const RING_LEN: usize = 3;

/// 管理选区 GPU 裁剪：
/// - MP4 模式使用 3 块 DEFAULT 纹理轮转，避免覆盖异步硬编中的纹理
/// - WebP 模式仅把选区拷进小尺寸 STAGING 纹理回读 CPU，绝不整屏拷贝
pub struct D3dCropPipeline {
    rect: CropRect,
    gpu_ring: [ID3D11Texture2D; RING_LEN],
    ring_idx: usize,
    staging: Option<ID3D11Texture2D>,
}

impl D3dCropPipeline {
    pub fn new(
        device: &ID3D11Device,
        rect: CropRect,
        need_cpu_readback: bool,
    ) -> Result<Self, RecordError> {
        let rect = rect.aligned_even();
        let make_default = || -> Result<ID3D11Texture2D, RecordError> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: rect.width,
                Height: rect.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            Ok(tex.unwrap())
        };

        let gpu_ring = [make_default()?, make_default()?, make_default()?];

        let staging = if need_cpu_readback {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: rect.width,
                Height: rect.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            Some(tex.unwrap())
        } else {
            None
        };

        Ok(Self {
            rect,
            gpu_ring,
            ring_idx: 0,
            staging,
        })
    }

    /// 显存内裁剪到下一块环形纹理，供 MP4 零拷贝提交
    pub fn crop_to_gpu_texture(
        &mut self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
    ) -> &ID3D11Texture2D {
        let dst = &self.gpu_ring[self.ring_idx];
        self.ring_idx = (self.ring_idx + 1) % RING_LEN;

        let src_box = D3D11_BOX {
            left: self.rect.x,
            top: self.rect.y,
            front: 0,
            right: self.rect.x + self.rect.width,
            bottom: self.rect.y + self.rect.height,
            back: 1,
        };
        unsafe {
            ctx.CopySubresourceRegion(dst, 0, 0, 0, 0, desktop_tex, 0, Some(&src_box));
        }
        dst
    }

    /// 仅把选区裁剪进小 Staging 纹理并 Map 给回调函数消费（WebP 专用）
    pub fn crop_and_read_bgra<F>(
        &self,
        ctx: &ID3D11DeviceContext,
        desktop_tex: &ID3D11Texture2D,
        mut on_mapped: F,
    ) -> Result<(), RecordError>
    where
        F: FnMut(&[u8], usize) -> Result<(), RecordError>,
    {
        let staging = self
            .staging
            .as_ref()
            .expect("staging texture not initialized");

        let src_box = D3D11_BOX {
            left: self.rect.x,
            top: self.rect.y,
            front: 0,
            right: self.rect.x + self.rect.width,
            bottom: self.rect.y + self.rect.height,
            back: 1,
        };

        unsafe {
            ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, desktop_tex, 0, Some(&src_box));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            let row_pitch = mapped.RowPitch as usize;
            let total = row_pitch * (self.rect.height as usize);
            let slice = std::slice::from_raw_parts(mapped.pData as *const u8, total);
            let res = on_mapped(slice, row_pitch);

            ctx.Unmap(staging, 0);
            res
        }
    }
}

```

### 3.4 `crates/recorder/src/webp_sink.rs`

```rust
use std::path::Path;
use webp_animation::prelude::*;
use crate::RecordError;

pub struct WebpSink {
    encoder: Encoder,
    width: u32,
    height: u32,
    rgba_scratch: Vec<u8>,
    last_ts_ms: i32,
}

impl WebpSink {
    pub fn new(width: u32, height: u32, quality: f32) -> Result<Self, RecordError> {
        let options = EncoderOptions {
            kmin: 3,
            kmax: 5,
            minimize_size: false,
            encoding_config: Some(EncodingConfig {
                quality: quality.clamp(1.0, 100.0),
                encoding_type: EncodingType::Lossy(LossyEncodingConfig {
                    segments: 4,
                    sns_strength: 50,
                    filter_strength: 20,
                    ..Default::default()
                }),
                method: 3,
                ..Default::default()
            }),
            ..Default::default()
        };

        let encoder = Encoder::new_with_options((width, height), options)
            .map_err(|e| RecordError::Webp(e.to_string()))?;

        Ok(Self {
            encoder,
            width,
            height,
            rgba_scratch: vec![0u8; (width as usize) * (height as usize) * 4],
            last_ts_ms: 0,
        })
    }

    pub fn push_bgra_pitched(
        &mut self,
        src: &[u8],
        row_pitch: usize,
        timestamp_ms: i32,
    ) -> Result<(), RecordError> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = w * 4;

        for y in 0..h {
            let src_row = &src[y * row_pitch..y * row_pitch + row_bytes];
            let dst_row = &mut self.rgba_scratch[y * row_bytes..(y + 1) * row_bytes];
            for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }

        let ts = timestamp_ms.max(if self.last_ts_ms == 0 { 0 } else { self.last_ts_ms + 1 });
        self.encoder
            .add_frame(&self.rgba_scratch, ts)
            .map_err(|e| RecordError::Webp(e.to_string()))?;
        self.last_ts_ms = ts;
        Ok(())
    }

    pub fn finalize_to_file(self, final_ts_ms: i32, path: &Path) -> Result<(), RecordError> {
        let end_ts = final_ts_ms.max(self.last_ts_ms + 1);
        let data = self
            .encoder
            .finalize(end_ts)
            .map_err(|e| RecordError::Webp(e.to_string()))?;
        std::fs::write(path, &*data)?;
        Ok(())
    }
}

```

### 3.5 `crates/recorder/src/mp4_sink.rs`

```rust
use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Media::MediaFoundation::*;
use crate::RecordError;

pub struct Mp4HardwareSink {
    writer: IMFSinkWriter,
    stream_index: u32,
    frame_duration_hns: i64,
}

impl Mp4HardwareSink {
    pub fn new(
        d3d_device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u32,
        output_path: &Path,
    ) -> Result<Self, RecordError> {
        unsafe {
            let mt: ID3D10Multithread = d3d_device.cast()?;
            mt.SetMultithreadProtected(true);

            let mut reset_token = 0u32;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr)?;
            let dxgi_mgr = dxgi_mgr.unwrap();
            dxgi_mgr.ResetDevice(d3d_device, reset_token)?;

            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.unwrap();
            attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &dxgi_mgr)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;

            let url = HSTRING::from(output_path.as_os_str());
            let writer = MFCreateSinkWriterFromURL(&url, None, Some(&attrs))?;

            let out_type = MFCreateMediaType()?;
            out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)?;
            out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
            out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
            out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
            let stream_index = writer.AddStream(&out_type)?;

            let in_type = MFCreateMediaType()?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))?;
            in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))?;
            in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))?;
            // 注：若特定显卡驱动在此返回 MF_E_INVALIDMEDIATYPE，在 d3d_crop 中用
            // ID3D11VideoProcessor 显存内转 DXGI_FORMAT_NV12 并将此子类型改为 MFVideoFormat_NV12
            writer.SetInputMediaType(stream_index, &in_type, None)?;

            writer.BeginWriting()?;

            Ok(Self {
                writer,
                stream_index,
                frame_duration_hns: 10_000_000 / (fps.max(1) as i64),
            })
        }
    }

    pub fn push_d3d_texture(
        &self,
        cropped_tex: &ID3D11Texture2D,
        timestamp_hns: i64,
    ) -> Result<(), RecordError> {
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&IDXGISurface::IID, cropped_tex, 0, false)?;
            let buf_2d: IMF2DBuffer = buffer.cast()?;
            let len = buf_2d.GetContiguousLength()?;
            buffer.SetCurrentLength(len)?;

            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(timestamp_hns)?;
            sample.SetSampleDuration(self.frame_duration_hns)?;

            self.writer.WriteSample(self.stream_index, &sample)?;
            Ok(())
        }
    }

    pub fn finalize(self) -> Result<(), RecordError> {
        unsafe {
            self.writer.Finalize()?;
            Ok(())
        }
    }
}

#[inline]
fn pack_u64(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

```

### 3.6 `crates/recorder/src/session.rs`（RAII 生命周期守卫与暂停扣时节拍）

Codex 实现录制线程时必须保证 **COM / MF 初始化与反初始化严格成对**，并且 **sink 必须在 `MFShutdown()` 之前 drop**：

```rust
use std::time::{Duration, Instant};
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_NOSOCKET, MF_VERSION};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use crate::RecordError;

pub struct ComMfGuard {
    mf_started: bool,
}

impl ComMfGuard {
    pub fn init(need_mf: bool) -> Result<Self, RecordError> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if need_mf {
                MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)?;
            }
        }
        Ok(Self { mf_started: need_mf })
    }
}

impl Drop for ComMfGuard {
    fn drop(&mut self) {
        unsafe {
            if self.mf_started {
                let _ = MFShutdown();
            }
            CoUninitialize();
        }
    }
}

/// 累计活跃录制时长（扣除暂停期间时间，避免暂停恢复后产生长静止帧）
pub struct ActiveClock {
    last_tick: Instant,
    active_elapsed: Duration,
}

impl ActiveClock {
    pub fn new() -> Self {
        Self {
            last_tick: Instant::now(),
            active_elapsed: Duration::ZERO,
        }
    }

    pub fn advance(&mut self, is_paused: bool) -> Duration {
        let now = Instant::now();
        if !is_paused {
            self.active_elapsed += now.saturating_duration_since(self.last_tick);
        }
        self.last_tick = now;
        self.active_elapsed
    }
}

```

### 3.7 `crates/recorder/src/border_window.rs` 实现要求

* 根据 `CropRect` 在外侧 2px 创建 4 个 `WS_POPUP` + `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT` 细长纯色 Win32 窗口（上、下、左、右）。
* 对 4 个 `HWND` 均调用 `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`，确保边框既穿透鼠标也绝不被录进视频。
* 用 RAII 结构体托管 4 个句柄，`Drop` 时统一 `DestroyWindow`。

### M3 验收标准

1. 独立录屏测试：录制 10 秒 1080p 桌面区域（中途暂停 3 秒后恢复），分别产出 `.webp` 和 `.mp4`，验证：
* 无 `ffmpeg.exe` 依赖；
* 两个文件可在浏览器与系统播放器流畅播放，且暂停的 3 秒未形成冻结卡顿；
* 4 条外边框完全不出现在录制画面中，且鼠标可正常穿透操作录屏区域内部窗口。



---

## 阶段 M4：`crates/app-ui` 与 `apps/dock-mapper` 完整装配

### 目标

使用 `gpui-kit` 构建全部 4 类窗口，按高价值优先顺序把极速截图、轻量 Figma 工作台与外围效率页面串成完整桌面应用。

### 实施子步骤（建议拆成 M4a / M4b 两个 Codex 会话执行）

#### M4a：窗口路由 + 极速截图闭环 + 轻量 Figma 工作台

1. **`apps/dock-mapper/src/window_router.rs`**：
* 初始化 `gpui_kit::init(cx)`、启动 `platform-win32` 热键/剪贴板/托盘/遥测服务，订阅 `AppEvent`。
* 管理 4 类窗口的创建、复用与前置唤醒（含 `WS_EX_TOOLWINDOW` 补设工具）。


2. **`app-ui/src/capture_shell.rs`（全屏截图遮罩窗）**：
* 布局结构：`div().relative().size_full()` 下层放 `FigCanvasView::new(CanvasMode::QuickCapture, ...)`，上层以 `absolute()` 兄弟节点叠放 `gpui-kit` 浮动标注栏（选框尺寸标签、工具切换：选区/矩形/箭头/文字/高斯模糊/美化预设、OCR 开关、一键原位译图、复制/保存/贴图/**转入工作台**、切到区域录屏）。
* 鼠标移动未落框时实时调 `element_detection` 更新 `OverlaySnapshot::detected_window_rect`；落框或选工具时调用 `canvas.enter_engine_rendering(cx)` 切入 FigCraft 渲染。


3. **`app-ui/src/studio_shell.rs`（轻量 Figma 工作台）**：
* 作为主窗口的多标签页之一（支持新建空白画板、打开 `.figcraft`、导入可编辑 `.svg`、接收截图“转入工作台”和 `native_pin` 右键“在工作台编辑”）。
* 三栏布局：左侧图层/页面树 + 中间 `FigCanvasView::new(CanvasMode::Studio, ...)` + 右侧上下文属性检查器（坐标宽高、Fill/Stroke、圆角、阴影、模糊、排版、导出 PNG/WebP/SVG/PDF）。
* 右侧所有控件均为无状态薄封装：读取 `core-session` 快照，值变化时调用 `session.run_command(...)` + `canvas.notify_document_changed(cx)`。



#### M4b：外围效率页面与浮窗补齐

1. **主窗口其余标签页（全部用 `gpui-kit` 控件实现）**：
* **Dashboard 系统监控**：复用 `gpui-kit` 的 `Chart`（折线/面积图）承接 `TelemetryPoint` 定长环形缓冲。
* **截图历史与大图预览**：虚拟列表 + 收藏筛选 + OCR/二维码快捷入口 + “在工作台打开”。
* **剪贴板历史**：文本/图片分类筛选、收藏、搜索。
* **按键映射配置**：运行时映射规则表、Scancode Map 管理员状态展示与启停。
* **翻译与术语表设置**：多源/OpenAI 配置、连通性测试、`CustomGlossaryEditor` 表格。
* **常规设置与运行日志**：快捷键、字体、存储目录、实时日志查看。


2. **轻量浮窗**：
* **Quick Paste 浮窗**：失焦自动隐藏 + 键盘上下键直选粘贴。
* **录屏悬浮控制胶囊**：显示计时、暂停/继续、停止保存、WebP/MP4 切换。
* **托盘弹出菜单**：快速触发截图、录屏、打开工作台、退出。



### M4 验收标准

1. 完整跑通端到端链路：**热键截屏 → 窗口吸附框选 → 矢量箭头标注 + 圆角阴影美化 → OCR 划词复制 / 一键原位译图 → 贴图置顶 → 从贴图右键转入 Studio 工作台继续编辑并保存 `.figcraft` 与导出 PNG**。
2. 完整跑通录屏链路：**截图选区一键转录屏 → 4 条外边框显示且鼠标穿透 → 暂停/恢复 → 输出 WebP 动图与硬件编码 MP4**。
3. 执行 `AGENTS.md` 第 5 节全部门禁检查（`cargo check`、`cargo test`、`cargo tree` 依赖边界零越界）。

---

## 给 Codex 下达任务的实用操作建议

为了避免 Codex 在大仓库重构中上下文漂移或偷懒写占位代码，每次只给它一个里程碑，并在 prompt 开头固定加一句约束：

> “先完整阅读根目录 `AGENTS.md` 和 `docs/REFACTOR_PLAN.md`。本次任务**仅执行阶段 M2**。动笔前先按 `AGENTS.md` 第 4 节检查实际拉取的 `figcraft` 与 `gpui-kit` crate 源码签名；禁止留 `todo!()`，完成后跑通 `AGENTS.md` 第 5 节全部门禁命令并汇报实测结果。”

按 **M0 → M1 → M2（先看 4K 显存和阴影边缘）→ M3 → M4a → M4b** 六个独立会话推进，每一步都有明确的编译和单测兜底，基本不会出现跑偏或写崩整个工程的情况。