# AGENTS.md — DockMapper Pure-Rust 架构与开发守则

本项目是 `dock-mapper` 的纯 Rust 重构版（Windows 个人自用），彻底废弃原有的 Tauri 2 / React / WebView2 / TypeScript 前端栈。
核心定位：**单核双模式**——一套 `figcraft` 无头设计引擎 + 一套 `gpui` / `gpui-kit` 界面壳层，同时承载「极速截图与标注」和「轻量级 Figma 工作台（Studio）」，并集成原生贴图、本地 PP-OCRv6 与多源/AI 翻译、剪贴板与 Quick Paste、3D 桌面宠物、Scancode Map 按键映射、系统监控与历史图表、任务栏挂件、无 FFmpeg 区域录屏。

---

## 1. 模块现状与范围边界（严禁恢复已废弃功能）

### 当前核心模块
1. **极速截图与截图中心**：DXGI 抓屏、UI 元素探测吸附、选区框选、FigCraft 矢量标注（含聚光灯、水印）与美化、自定义/延时截图、增强取色放大镜、OCR 划词与一键原位翻译图层、二维码解码、贴图联动、一键转入画板；支持截屏时可选隐藏主窗口/桌面宠物。
2. **轻量 Figma 工作台（Studio）**：多标签 `.figcraft` 存取、无限画布、图层树、属性检查器、SVG 可编辑导入、PNG/WebP/SVG/PDF 导出。
3. **无 FFmpeg 区域录屏（`crates/recorder`）**：动态 WebP（`webp-animation`）+ 纯 Rust GIF + Windows Media Foundation GPU 硬件编码 MP4（H.264）+ WASAPI 双轨音频 + 4 条 2px 外扩 Win32 镂空边框窗（亮黄）。
4. **纯 Rust 增量长截图**：局部 DXGI 采样、纵横向滚动拼接、实时预览、自动滚动、头尾裁剪与超长流式保存。
5. **桌面效率与系统模块**：
   - 多形态原生贴图（图片/划词/文本/文件/颜色/动图/窗口画中画 + 分组归档 + 外部悬浮工具栏）；
   - 本地 PP-OCRv6（`vendor/paddleocr_rs_onnx` + `resources/ocr/`）、二维码识别（`rqrr`）、国内/海外翻译 API 与 AI 块级翻译及术语表（`crates/ocr-translate`）；
   - 剪贴板监听、二维码分享与 Quick Paste；
   - 3D 桌面宠物（`platform-win32/src/desktop_pet/` + `app-ui/src/pages/desktop_pet.rs`：D3D11 + DirectComposition 拟真小狐狸、骨骼动画、鼠标交互与截屏可见性控制）；
   - 纯 Windows 注册表 Scancode Map 按键映射（不再启动运行时低级键盘钩子）；
   - 硬件/网络实时监控与 7/14/30 天历史趋势图表、SQLite 历史与运行日志、系统托盘、任务栏监控挂件。

### 明确删除（禁止迁移或重写）
- ❌ 旧版长截图实现（旧 `screenshot/stitch.rs`）
- ❌ FFmpeg 外部调用与旧 GIF 实现（严禁调用系统 `PATH` 或捆绑 `ffmpeg.exe`）
- ❌ 按键可视化、鼠标全屏特效、录屏键鼠动画叠加与摄像头叠加
- ❌ 旧版 Tauri 壳、React/TS 前端、`media_protocol.rs`、`ipc_contract.rs`、`legacy_key_mapping.rs`、自动更新与 WinGet 发布脚本

---

## 2. Workspace 依赖红线（违反即失败）

仅允许以下单向依赖流，严禁循环依赖或越层调用：

| Crate | 允许依赖的内部 Crate | 主要外部依赖 | 禁止依赖 |
| :--- | :--- | :--- | :--- |
| `crates/platform-win32` | 无 | `windows`、`tokio`、`sysinfo`、`arboard`、`image`、`glam`、`gltf` | `gpui`、`gpui-kit`、`figcraft-*` |
| `crates/storage` | 无 | `rusqlite`、`serde`、`image` | `gpui`、`figcraft-*`、`windows` |
| `crates/ocr-translate` | `paddleocr_rs_onnx`、`storage` | `reqwest`、`rustls`、`image`、`rqrr`、`md5` | `gpui`、`figcraft-*` |
| `crates/recorder` | `platform-win32` | `webp-animation`、`image`、`windows` | `gpui`、`figcraft-*`、任何 `ffmpeg` |
| `crates/core-session` | `storage`、`ocr-translate` | `figcraft-doc/engine/format`、`figcraft-render`（仅导出） | `gpui`、`gpui-kit` |
| `crates/canvas-bridge` | `core-session`、`platform-win32` | `gpui`（经 `gpui-kit`）、`figcraft-render`、`image`、`smallvec`、`async-channel` | `figcraft-ui-egui` |
| `crates/app-ui` | `storage`、`core-session`、`canvas-bridge`、`recorder`、`platform-win32` | `gpui-kit`、`image`、`qrcodegen` | 直接依赖 `figcraft-*`、`figcraft-render` |
| `apps/dock-mapper` | 以上全部 | `gpui-kit` | 业务逻辑（仅装配、桥接与窗口路由） |

**强制约束**：
- **唯一胶水点**：全仓仅 `crates/canvas-bridge` 允许同时出现 `gpui` 与 `figcraft-render`。
- **禁止 FigCraft L6 与网络模块**：禁直接或传递依赖 `figcraft-ui-egui`、`figcraft-collab-net`、`egui`/`eframe`/`winit`；L0–L5 锁定根 `Cargo.toml` 同一 Git `rev`（允许 `figcraft-engine` 传递引入无头 `figcraft-collab` 与 `figcraft-plugin`）。
- **统一 GPUI 版本**：全部通过 `gpui_kit::gpui` 导入（根 `Cargo.toml` 锁定 `gpui-kit = "=1.1.0"` 与 `vendor/gpui-fast-0.1.24`）。

---

## 3. 核心架构铁律

1. **单一文档状态源**：图层坐标、选中态、Undo/Redo 全归 `core-session`（`figcraft_engine::Session`），`app-ui` 仅经 `SessionPort::run_command` 派发命令并读取只读快照，禁止维护第二套可写节点状态。
2. **后台异步增量渲染**：`figcraft-render` 必须在 `canvas-bridge/src/worker.rs` 后台线程持有 `Retained` 执行，任务投递采用单槽覆盖（Latest-Wins），禁止主线程同步渲染或无界排队。
3. **像素转换与显存释放**：预乘 RGBA8 → BGRA8 统一在 `canvas-bridge/src/pixel.rs` 完成；每次替换画布/预览帧或关闭视图**必须**调用 `cx.drop_image(old_img, window)` 释放 GPUI Sprite Atlas 显存。
4. **覆盖层与文档分离**：选区遮罩、手柄、吸附框、只读 OCR 框走 GPUI `OverlaySnapshot`（GPU `paint_quad`）；仅用户主动「一键原位翻译为可编辑图层」时才写入 `figcraft-doc`。
5. **录屏零 FFmpeg、零整屏 CPU 回读**：MP4 走 `ID3D11Device` + `IMFDXGIDeviceManager` + `IMFSinkWriter` 零拷贝硬件编码（3 块裁剪纹理环形池）；WebP/GIF 先 GPU 裁剪至小 `STAGING` 纹理再回读；外框用 4 条 2px 置顶细窗 + `WDA_EXCLUDEFROMCAPTURE`。
6. **4 类窗口上限**：① 主工作台窗（`MainShell`）、② 采集覆盖窗（`CaptureShell` / `LongCaptureWindow`）、③ 轻量工具浮窗（QuickPaste / TrayMenu / RecordCapsule / RecordReplay / CustomCapture / PinGroupSwitcher）、④ 原生透明置顶窗（`native_pin` 及其外部工具栏、`desktop_pet`）。
7. **全 GPU 一体化**：渲染、滤镜、合成、叠加层与动效强制走 GPU 管线（D3D11 / Direct2D / DirectWrite / DirectComposition / GPUI），禁止回退 CPU/GDI 绘制或全帧 CPU 回读（低频导出与老驱动兜底除外）。

---

## 4. 上游 API 先查后写协议

调用上游 API 前必须先核对锁定版本源码（`%CARGO_HOME%\registry\src\...\gpui-component-1.1.0\`、`%CARGO_HOME%\git\checkouts\figcraft-*\`、`gpui`、`ort-2.0.0-rc.12`），严禁凭记忆猜签名；若存在差异，以锁定源码为准并在隔离层适配，不破坏内部 trait 契约。

---

## 5. 交付前强制门禁

1. `cargo check --workspace --locked` 零错误、零新增 warning。
2. `cargo test --workspace --locked`（或受影响 crate 全量单测）全部通过。
3. 依赖边界核验：`cargo tree -p app-ui --depth 1 --locked` 不含 `figcraft-*`；`cargo tree -p platform-win32 --depth 1 --locked` 不含 `gpui` 与 `figcraft-*`。
4. 生产代码禁留 `todo!()`、`unimplemented!()` 或无注释理由的 `let _ = ...`。
5. 保留并提交 `Cargo.lock`，锁定 `ort` / `ort-sys` 为 `2.0.0-rc.12`，所有命令带 `--locked`。

---

## 6. UI / 交互与组件统一规范

1. **主壳层导航**：侧边栏折叠按钮在 `TitleBar` 左侧；顶部「快速截图」，中部扁平分组（`效率`：截图 / 剪贴板 / 画板 / 桌面宠物；`系统`：系统监控 / 按键映射 / 任务栏挂件），底部「常规设置」（不用多余 Header/Footer 包装造成双重高亮）。
2. **组件收口（`components/antd/`）与三层布局铁律（`Grid` + `Card` + `Flex`）**：
   - 统一复用 `gpui-kit` 与 `crates/app-ui/src/components/antd/` 组件（`Row`/`Col`、`Flex`、`Card`、`Segmented`、`SpaceCompact`、`Divider`、`CollapsePanel`、`ResultView`、`Skeleton`、`FloatButton`、`SettingPairCard`/`SettingFlexCard`/`SettingRow`/`SettingSection`、`ImagePreviewModal`、`NumberStepper`、`InlinePopconfirm`、`Statistic`、`EmptyState`、`StatusBadge`/`CountBadge`、`Kbd`、`Descriptions`），禁止在业务页重复手写同类控件或卡片边框。
   - **页面分栏**统一用 24 栅格 `antd::grid::{Row, Col}`，禁手写 `if compact / expanded` 双分支。
   - **短参数控件**（`Select`、`NumberStepper`、`Segmented`、`ColorPicker`、热键器）收入 `SettingPairCard`（小号弱化 label 与控件紧邻 `8px` + `Flex::row().wrap()`，禁 `justify_between()` 拉远或溢出）；输入框+按钮组合用 `SpaceCompact`。
   - **开关组**统一用 `SettingFlexCard`（方案 A：左小号 `Switch` + 右紧挨文案 `.label(...)` 流式换行，禁单开关独占一行或混用朝向）。
   - **文案精简**：自解释项不加冗余小字，补充说明放 `tooltip`。
3. **视觉层级与语义**：
   - 导航页签用 `TabBar::pill()`（多文档画板用 `TabBar::folder()`）；卡片内 2~5 项参数互斥切换用 `Segmented`。
   - `Tag` 统一用 `Tag::color(ColorName::...)` 柔和色，禁旧实心变体；`StatusBadge` 语义色固定（绿/蓝/红/灰），不随主题 `primary` 漂移。
4. **交互约定**：
   - 截图工具栏、录屏浮窗与剪辑工具栏保持纯图标紧凑交互；贴图工具栏独立置于窗体外部；历史与剪贴板共用全窗 `ImagePreviewModal`（`absolute().inset_0().size_full()`，禁在 `cx.listener` 内重入 `entity.update`）；默认全局快捷键采用 `Ctrl+1..5` 体系。
   - **浮窗固定尺寸、禁止动态撑开**：轻量工具浮窗（录屏胶囊、长截图等）禁止在点击按钮时通过 `SetWindowPos` / `window.resize` 动态增高撑开抽屉（会触发 Win32 重绘白闪与布局跳动），亦禁止在矮浮窗内放会溢出裁切的 `Select` 下拉框；低频参数统一收口至主窗口设置页（优先用 `TabBar::pill()` 图标页签切换，不堆叠多余下拉框），浮窗内仅保留固定高度的紧凑图标按钮或同行原位确认态。
   - 翻译引擎「翻译 API」与「AI 大模型」一级分栏不混排，国内签名纯 Rust 零新增依赖；密钥采用只读圆点态 + 点击解锁 + 非空保存；术语表独立即时落盘。

---

## 7. 常驻内存预算与资源回收原则（目标 `< 100 MB`）

常驻运行态（含主窗口/托盘及全部后台常驻服务）私有工作集内存预算严格控制在 **100 MB 以下**，所有现有与新增模块均须遵守：

1. **重型推理与计算引擎**：按需加载、默认单实例（禁按核数铺多会话池）、限制线程数并关闭自旋与常驻 Arena/峰值缓冲囤积，短空闲（如 `30s`）自动彻底卸载。
2. **功能页与独立 GPU / 捕获资源**：重型页与后台管线一律懒加载；独立 GPU 设备（D3D11/Direct2D/DirectComposition）、离屏/暂存纹理、DXGI 捕获会话与大帧缓冲在切离页面或关窗时**彻底销毁释放**，禁仅隐藏而保留常驻。
3. **隐藏到托盘与会话结束主动收缩**：释放无未保存状态的非活跃重型视图、收缩数据库缓存并回收进程空闲工作集。
4. **数据库与缓存严格有界**：禁用大额 `mmap` 与超大页缓存，杜绝无界增长。
5. **媒体画廊与长列表**：强制缩略图 + 分页/虚拟化，严禁一次性全量解码或直接渲染原图。
