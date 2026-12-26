# AGENTS.md — DockMapper Pure-Rust 架构与开发守则

本项目是 `dock-mapper` 的纯 Rust 重构版（Windows 个人自用），彻底废弃原有的 Tauri 2 / React / WebView2 / TypeScript 前端栈。
核心定位：**单核双模式**——一套 `figcraft` 无头设计引擎 + 一套 `gpui` / `gpui-kit` 界面壳层，同时承载「极速截图与标注工具」和「轻量级 Figma 工作台（Studio）」，并集成多形态原生贴图、本地 PP-OCRv6 与多源/AI 块级翻译、剪贴板历史与 Quick Paste、按键映射、系统监控与多日历史图表、任务栏挂件、无 FFmpeg 区域录屏。

---

## 1. 模块现状与范围边界（严禁擅自恢复已废弃功能）

### 当前核心模块
1. **极速截图与截图中心**：DXGI 抓屏、UI 元素探测吸附、选区框选、FigCraft 矢量标注（含聚光灯、水印）与截图美化、自定义/延时截图、增强取色放大镜、OCR 划词覆盖层与一键原位翻译图层、二维码解码、贴图联动、一键转入画板；主界面整合为单入口 7-Tab 截图中心（历史 / 常规 / 截屏与标注 / 贴图与长截图 / 水印与取色 / 贴图分组 / 翻译）。
2. **轻量 Figma 工作台（Studio）**：多标签 `.figcraft` 存取、无限画布缩放平移、左侧图层树、右侧上下文属性检查器、SVG 可编辑导入、PNG/WebP/SVG/PDF 导出。
3. **无 FFmpeg 区域录屏（`crates/recorder`）**：静态编译 `webp-animation`（动态 WebP）+ 纯 Rust `image` GIF 编码 + Windows Media Foundation 原生 GPU 硬件编码（MP4 H.264）+ WASAPI 双轨音频 + 回放剪辑 + 4 条 2px 外扩 Win32 镂空边框窗。
4. **纯 Rust 增量长截图**：`platform-win32/src/capture/long_stitch.rs` + `app-ui/src/long_capture_window.rs`，采用局部 DXGI 采样、纵横向滚动拼接、实时预览、自动滚动、头尾裁剪与超长流式保存。
5. **桌面效率与系统模块**：
   - 多形态原生贴图（`platform-win32/src/pin/`：图片/划词/文本/文件/颜色/动图/窗口画中画 + 分组工作空间与归档 + 外部悬浮工具栏）；
   - PP-OCRv6（`vendor/paddleocr_rs_onnx` + `resources/ocr/`）与二维码识别（`rqrr`）、多源国内/海外翻译 API 与 AI 大模型块级翻译及术语表（`crates/ocr-translate`）；
   - 剪贴板监听、二维码分享与 Quick Paste；
   - 运行时按键映射与 Windows Scancode Map；
   - 硬件/网络实时监控与 7/14/30 天历史趋势图表（`storage/src/monitor.rs` + `app-ui/src/pages/dashboard/`）、SQLite 历史与运行日志、系统托盘；
   - 任务栏监控挂件（`platform-win32/src/taskbar_widget/` + `app-ui/src/pages/taskbar_widget.rs`）。

### 明确删除（禁止迁移或重写）
- ❌ 旧版长截图实现（旧 `screenshot/stitch.rs`）
- ❌ FFmpeg 外部调用与旧 GIF 实现（严禁调用系统 `PATH` 或捆绑 `ffmpeg.exe`）
- ❌ 按键可视化、鼠标全屏特效、录屏键鼠动画叠加与摄像头叠加（旧 `key_visualizer.rs` / `visualizer_effects.rs`）
- ❌ 旧版 Tauri 壳、React/TS 前端、`media_protocol.rs`、`ipc_contract.rs`、`legacy_key_mapping.rs`、自动更新与 WinGet 发布脚本

---

## 2. Workspace 依赖红线（违反即视为失败）

全仓库仅允许以下单向依赖流，严禁引入循环依赖或越层调用：

| Crate | 允许依赖的内部 Crate | 主要外部依赖 | 禁止依赖 |
| :--- | :--- | :--- | :--- |
| `crates/platform-win32` | 无 | `windows`、`tokio`、`sysinfo`、`arboard`、`image`、`base64` | `gpui`、`gpui-kit`、`figcraft-*` |
| `crates/storage` | 无 | `rusqlite`、`serde`、`image` | `gpui`、`figcraft-*`、`windows` |
| `crates/ocr-translate` | `paddleocr_rs_onnx`、`storage` | `reqwest`、`rustls`、`image`、`rqrr`、`md5` | `gpui`、`figcraft-*` |
| `crates/recorder` | `platform-win32` | `webp-animation`、`image`、`windows` | `gpui`、`figcraft-*`、任何 `ffmpeg` |
| `crates/core-session` | `storage`、`ocr-translate` | `figcraft-doc`、`figcraft-engine`、`figcraft-format`、`figcraft-render`（仅导出） | `gpui`、`gpui-kit` |
| `crates/canvas-bridge` | `core-session`、`platform-win32` | `gpui`（由 `gpui-kit` 再导出）、`figcraft-render`、`image`、`smallvec`、`async-channel` | `figcraft-ui-egui` |
| `crates/app-ui` | `storage`、`core-session`、`canvas-bridge`、`recorder`、`platform-win32` | `gpui-kit`、`image`、`qrcodegen` | 直接依赖 `figcraft-*`、`figcraft-render` |
| `apps/dock-mapper` | 以上全部 | `gpui-kit` | 业务逻辑（只做装配、桥接实现与窗口路由） |

**强制约束**：
- **唯一胶水点**：全仓库只有 `crates/canvas-bridge` 允许同时出现 `gpui` 和 `figcraft-render`。
- **禁止引入 FigCraft L6 前端与网络模块**：禁止直接或传递依赖 `figcraft-ui-egui`、`figcraft-collab-net`，以及任何 `egui` / `eframe` / `winit`；只引入 L0–L5 无头内核并锁定根 `Cargo.toml` 中同一个 Git `rev`。明确允许 `figcraft-engine` 传递引入 L2 无头核心 `figcraft-collab`（无网络同步模型）和 `figcraft-plugin`。
- **统一 GPUI 版本**：所有 crate 必须通过 `gpui_kit::gpui` 导入 GPUI 类型（根 `Cargo.toml` 锁定 `gpui-kit = "=1.1.0"` 与 `vendor/gpui-fast-0.1.24`），禁止子 crate 单独声明其他 `gpui` 版本。

---

## 3. 核心架构铁律（防呆守则）

1. **禁止在 GPUI 侧维护第二套文档/节点状态**
   - 所有图层坐标、选中状态、Undo/Redo 全部归 `core-session`（封装 `figcraft_engine::Session`）管理。
   - `app-ui` 的按钮和属性检查器只能通过 `SessionPort::run_command(cmd_id, params_json)` 派发命令并读取只读快照，不得缓存可写节点坐标。
2. **禁止在 GPUI 主线程同步调用 `figcraft-render`**
   - 文档渲染必须在 `canvas-bridge/src/worker.rs` 的独立后台线程运行，长期持有 `figcraft_render::Retained` 实例做增量重绘。
   - 任务投递必须使用单槽覆盖（Latest-Wins），禁止用无界 FIFO 队列堆积过期帧。
3. **像素转换与显存释放不可省略**
   - `figcraft-render` 输出预乘 RGBA8，`gpui::RenderImage` 要求 BGRA8；统一在 `canvas-bridge/src/pixel.rs` 完成转换。
   - 每次替换画布帧、图片预览变换帧或关闭视图时，**必须**调用 `cx.drop_image(old_img, window)` 释放 GPUI Sprite Atlas 显存；严禁只丢弃 `Arc<RenderImage>` 导致显存泄漏。
4. **截图选区蒙版、窗口吸附框与 OCR 划词走 GPUI 覆盖层，禁止污染 `figcraft-doc`**
   - 截图暗色遮罩、8 向手柄、对齐线、窗口探测框、只读 OCR 文本高亮框全部放进 `OverlaySnapshot`，由 `canvas-bridge/src/overlay.rs` 用 GPU `paint_quad` 绘制。
   - 仅当用户主动点击「一键原位翻译为可编辑图层」时，才通过 `core-session` 原子命令将翻译块写入 `figcraft-doc`（物理像素坐标先除以显示器 `scale_factor` 再叠加底图 Frame 原点）。
5. **录屏全程零 FFmpeg、零整屏 CPU 回读**
   - MP4 必须通过 `ID3D11Device` + `IMFDXGIDeviceManager` + `IMFSinkWriter` 走 GPU 零拷贝硬件编码，并维护 3 块裁剪纹理环形池防止异步编码花屏。
   - WebP / GIF 必须先用 `CopySubresourceRegion` 裁剪到小尺寸 `D3D11_USAGE_STAGING` 纹理再回读 CPU。
   - 录屏外框必须用 4 条 2px 外扩置顶 Win32 细窗 + `WDA_EXCLUDEFROMCAPTURE`，禁止用全屏透明覆盖窗。
6. **4 类窗口上限**
   - ① 主工作台窗（`MainShell`）、② 全屏/覆盖采集窗（`CaptureShell` / `LongCaptureWindow`）、③ 轻量工具浮窗（`QuickPastePopup` / `TrayMenuPopup` / `RecordCapsule` / `RecordReplayWindow` / `CustomCapturePopup` / `PinGroupSwitcherPopup`）、④ 原生贴图窗（`native_pin` 及其外部工具栏 `DockMapperPinToolbar`）。
7. **全 GPU 一体化（强制性规则）**
   - 渲染、滤镜、合成、叠加层与动效**一律强制走 GPU 管线**（`D3D11` / `Direct2D` / `DirectWrite` / `DirectComposition` / GPUI 原生动画），**禁止因图省事回退到 CPU 绘制、`CreateDIBSection` / GDI 或全帧 CPU 回读**（仅低频导出/保存及老驱动异常兜底除外）。

---

## 4. 上游 API 先查后写协议（防幻觉指令）

在编写或修改任何调用上游 API 的代码前，Agent **必须先核对锁定版本的真实源码，严禁凭记忆猜测字段名或方法签名**：

1. 通过 `cargo metadata` 或直接查阅本地缓存源码：
   - `gpui-kit` / `gpui-component`：`%CARGO_HOME%\registry\src\...\gpui-component-1.1.0\src\`（含 `Tag::color(ColorName::...)`、`TabBar::pill()/folder()`、`Select`、`Input`、`AreaChart`、`Dialog` 等）。
   - `figcraft-*`：`%CARGO_HOME%\git\checkouts\figcraft-*\`（`Retained` 渲染签名、`Session` 命令派发与选区查询）。
   - `gpui`：`Window::paint_image`、`quad`、`App::drop_image`、`Context::spawn_in` 等精确签名。
2. 如上游 API 与既有设计假设存在差异，以**实际锁定版本源码为准**，仅调整隔离层（`core-session/src/session.rs` 或 `canvas-bridge/src/{worker,view,pixel}.rs`），不得破坏对外 trait 契约。

---

## 5. 交付与提交前的强制自检门禁

每次声明功能交付或缺陷修复完成前，必须按顺序通过以下检查：
1. `cargo check --workspace --locked` 零错误、零新增 warning。
2. `cargo test --workspace --locked`（或受影响 crate 全量单测）全部通过。
3. 依赖边界核验：`cargo tree -p app-ui --depth 1 --locked` 不含 `figcraft-*`（包括 `figcraft-render`）；`cargo tree -p platform-win32 --depth 1 --locked` 不含 `gpui` 与 `figcraft-*`。
4. 禁止在生产代码中遗留 `todo!()`、`unimplemented!()` 或无理由静默吞错的 `let _ = ...`（显式注释原因的通道通知除外）。
5. 必须保留并提交根目录 `Cargo.lock`，锁定 `ort` / `ort-sys` 为 `2.0.0-rc.12`；所有构建与测试使用 `--locked`，禁止通过 `cargo update` 升级这两个包。

---

## 6. UI / 交互与组件统一规范

1. **主壳层与导航结构**
   - 侧边栏折叠按钮位于 `TitleBar` 左侧；侧边栏顶部为「快速截图」主按钮，中部采用扁平分组（`效率`：截图 / 剪贴板 / 画板；`系统`：系统监控 / 按键映射 / 任务栏挂件），底部固定「常规设置」按钮；避免使用额外的 `SidebarHeader`/`SidebarFooter` 包装导致双重悬停高亮。
   - 截图相关子页统一收口至顶部 7-Tab 截图中心；系统监控内置「实时监控 | 历史记录」切换，历史保留预设为 `7 / 14 / 30` 天。
2. **组件复用与 `components/antd/` 统一收口**
   - 优先使用 `gpui-kit` 原生控件及 `crates/app-ui/src/components/antd/` 统一组件（`ImagePreviewModal`、`NumberStepper`、`SettingRow`、`InlinePopconfirm`、`Statistic`、`EmptyState`、`StatusBadge`/`CountBadge`、`Kbd`、`Descriptions`），禁止在业务页重复手写 `-/+` 步进器、旧 `Empty` 或独立图片弹窗。
   - **Tab 统一**：全应用功能页签统一使用 `TabBar::pill()`；仅多文档画板页签（`studio-doc-tabs`）使用 `TabBar::folder()`。
   - **Tag 统一**：全应用 `Tag` 统一使用 `Tag::color(ColorName::...)` 柔和色调（`Green` / `Blue` / `Indigo` / `Cyan` / `Amber` / `Red` / `Gray`），禁止使用旧实心变体 `Tag::primary()/secondary()/success()/warning()/danger()/info()`。
   - **状态圆点语义固定**：`StatusBadge` 固定使用 `ColorName` 标准色阶（绿=已验证/正常、蓝=已保存未验证、红=失败/异常、灰=未配置），不随主题 `primary` 色漂移；列表/网格卡片需将「选中查看」与「当前使用中」分离展示。
3. **截图、贴图、预览与快捷键规范**
   - 截图工具栏保持纯图标紧凑交互；水印、截图美化、圆角、取色格式、贴图与长截图默认行为统一沉淀到截图设置页并全局生效。
   - 贴图悬浮工具栏独立置于贴图窗体外部（默认下方并按屏幕边界自适应），右键菜单按功能分类。
   - 截图历史与剪贴板共用全窗沉浸式 `ImagePreviewModal` Lightbox：挂载层必须铺满视口（`absolute().inset_0().size_full()`），点击空白蒙层或按 `Esc` 通过 `close_self` 直接关闭，严禁在 `cx.listener` 内重入 `entity.update`。
   - 全局默认快捷键统一采用 `Ctrl+1..5` 体系，避免使用易与系统/软件冲突的 `Alt+*`。
4. **翻译引擎与密钥交互规范**
   - 「翻译 API」（必应免 Key `edge.microsoft.com/translate/translatetext`、小牛、火山、阿里云、百度、DeepL）与「AI 大模型」（OpenAI 兼容预设）一级分栏，严禁混排在同一列表；国内 API 签名与编码保持零新增第三方依赖（纯 Rust 实现于 `ocr-translate/src/translation/domestic.rs`）。
   - 密钥输入采用「已保存密码圆点只读态 + 点击编辑解锁 + 非空即可保存」交互，禁止「空框留空保持不变」；自定义术语表增删改独立即时落盘，与引擎配置草稿解耦。
