> 学习方向已于 2026-12-12 调整：本文仅作历史记录，不再作为后续外部项目学习与重构指令。请以根 readme.md 的“项目学习与重构约定”和 docs/storytold-craft-source-study.md 为准。现有实现是否保留须另行评估。

# DockMapper：Rust 生态可复用模块调研

查询日期：2026-12-12，元数据查询约 15:20–15:27（Asia/Singapore）。范围为截图基础设施、剪贴板、图像处理、OCR 和桌面宿主；截图应用和本轮实际修改见 [学习复用清单](rust-community-reuse-roadmap.md)。本调研部分只读本地与上游源码，未安装工具、未做运行或性能测量；程序修改与验证结果以学习复用清单为准。

## 结论

最值得做的是把已引入的库用完整，再用小范围适配替换自写热点。优先顺序建议为：**统一 arboard 剪贴板服务 → fast_image_resize 缩图实验 → tiny-skia 图形导出实验 → windows-capture 窗口捕获实验**。继续使用现有 PaddleOCR、tray-icon、global-hotkey 和 GPUI 架构。没有证据支持现在整体替换捕获、OCR 或 UI 框架，也没有测量证据证明引入下述候选就会加速。

Snow 共享文档引擎和 Otter 手势已经接入，当前默认仍是旧版截图；community 仅是可选原型。因此下文的图像导出建议应覆盖共享输出层，不能直接把上游整个编辑器搬进来，也不能据此切换默认入口。现状与边界见[本地原型记录](community-capture-editor-v0-v1.md)及[第三方声明](../THIRD_PARTY_NOTICES.md)。

## 本地已用什么

本地证据以本次读取的 [Cargo.toml](../Cargo.toml)、[Cargo.lock](../Cargo.lock) 为准。锁文件出现依赖不代表我们的业务入口正在调用它。

| 模块 | 已有实现和依赖 | 对复用决策的影响 |
| --- | --- | --- |
| 桌面截图 | [dxgi_capture.rs](../crates/dock-mapper-core/src/dxgi_capture.rs) 缓存 device、duplication、staging；[capture.rs](../crates/dock-mapper-core/src/screenshot/capture.rs) 有 GDI 回退、屏幕身份与 DPI 处理 | 已有专用 Windows 捕获层，不能把“采用通用库”直接等同于优化 |
| 剪贴板 | 直接依赖 arboard 3.7.0；[screenshot/clipboard.rs](../crates/dock-mapper-core/src/screenshot/clipboard.rs) 有 5 次、40ms 间隔重试；[listener.rs](../crates/dock-mapper-core/src/modules/clipboard/listener.rs) 有消息监听、序号与自写入隔离 | 优先复用已有入口；clipboard-win 已被 arboard 间接引入 |
| 缩图 | image 0.25.10；[history.rs](../crates/dock-mapper-core/src/history.rs) 用 thumbnail + WebP；[store.rs](../crates/dock-mapper-core/src/modules/clipboard/store.rs) 从原始 RGBA 生成缩图并并行编码 | 优先替换 resize 原语，保留缓存、去重、数据库和编码策略 |
| 标注导出 | [annotations.rs](../crates/dock-mapper-gpui/src/windows/annotations.rs) 自写部分线段、圆和箭头像素算法；文字已有 DirectWrite 路径；[export.rs](../crates/dock-mapper-gpui/src/windows/capture_editor/export.rs) 将 Snow 场景只读投影到现有输出层 | 几何光栅化可局部复用；不能另建第二套可编辑文档 |
| OCR | 精确锁定 paddleocr_rs_onnx 0.2.8；[ocr.rs](../crates/dock-mapper-core/src/ocr.rs) 已有队列、预处理、模型路径和置信度策略 | 不再推荐重复接入同一个 OCR 库；模型/推理后端更换成本高 |
| 宿主 | tray-icon 0.28.0、global-hotkey 0.11.0；[shell.rs](../crates/dock-mapper-native-win/src/shell.rs) 自写 HKCU Run 自启 | 托盘与热键已经复用；auto-launch 仅是局部候选 |
| UI 与间接依赖 | gpui-kit 0.13.0 → gpui-pre 0.3.16；锁文件已有 imageproc 0.27.0、tiny-skia 0.12.0、windows-capture 1.5.0；后者由 zed-scap 0.0.8-zed 引入 | 业务直接调用仍需显式依赖和版本评估，不能依赖传递依赖“顺便可用” |

## 热度与维护快照

下表直接读取 GitHub REST API 的 `stargazers_count`、`pushed_at`、`archived` 字段，链接即对应一手 API。所有下列仓库查询时均未归档。Stars 仅代表关注度；`pushed_at` 包括仓库推送，不能证明最近发布、关键修复、稳定性或 Windows 实测表现。后续复用必须固定具体版本或提交。

| 项目 | Stars | 最近推送 UTC | 阅读深度 |
| --- | ---: | --- | --- |
| [xcap](https://api.github.com/repos/nashaofu/xcap) | 1,049 | 2026-12-12 | Cargo、Windows 捕获分发、Monitor API |
| [windows-capture](https://api.github.com/repos/NiiightmareXD/windows-capture) | 536 | 2026-12-06 | capture.rs、frame.rs |
| [arboard](https://api.github.com/repos/1Password/arboard) | 991 | 2026-12-09 | Windows 后端、Cargo |
| [clipboard-win](https://api.github.com/repos/DoumanAsh/clipboard-win) | 75 | 2026-12-05 | lib.rs 的公开 API |
| [fast_image_resize](https://api.github.com/repos/Cykooz/fast_image_resize) | 472 | 2026-11-20 | Resizer 与 README 的颜色空间约束 |
| [tiny-skia](https://api.github.com/repos/linebender/tiny-skia) | 1,703 | 2026-08-20 | 导出 API、README |
| [imageproc](https://api.github.com/repos/image-rs/imageproc) | 993 | 2026-11-30 | drawing 模块 API |
| [ocrs](https://api.github.com/repos/robertknight/ocrs) | 1,932 | 2026-12-01 | README；**未核推理内核源码** |
| [tray-icon](https://api.github.com/repos/tauri-apps/tray-icon) | 427 | 2026-12-03 | Windows 后端 |
| [global-hotkey](https://api.github.com/repos/tauri-apps/global-hotkey) | 267 | 2026-12-09 | Windows 后端 |
| [Floem](https://api.github.com/repos/lapce/floem) | 4,378 | 2026-12-12 | Cargo、README；**未深入控件源码** |
| [Zed](https://api.github.com/repos/zed-industries/zed) | 96,649 | 2026-12-12 | 主 Cargo 的 GPUI 来源；GPUI 独立仓库局部源码 |

PaddleOCR-rs 与 auto-launch 已核对下文源文件，未另取 Stars/维护元数据；不把它们描述为“热门”或“维护活跃”。

## 七组值得复用的具体单位

### 1. arboard：继续使用，把重复调用收拢到现有服务

**决策：优先做；新增第三方依赖数为零。** 上游 Windows 实现已处理 `CF_DIBV5` 和 PNG 格式写入；公开图像抽象继续使用 RGBA。Cargo 声明 `MIT OR Apache-2.0`，并依赖 clipboard-win。无需为了这些格式再手写一份 Win32 图像剪贴板实现。证据：[Windows 后端](https://github.com/1Password/arboard/blob/master/src/platform/windows.rs)、[Cargo](https://github.com/1Password/arboard/blob/master/Cargo.toml)。

本地截图服务已有统一的 `write_rgba`、`write_png`、`write_text` 和业务重试，但 dashboard、screenshot 页面、剪贴板模块还存在直接构造 `arboard::Clipboard` 的入口。建议复用的是**同一个本地写入适配层**：统一锁占用反馈、是否标记自写入、失败处理和后台执行约定，逐个迁移直接调用；保留剪贴板历史模块的 `self_seq` 语义，避免重复记录或误跳过外部复制。入口证据：[截图写入服务](../crates/dock-mapper-core/src/screenshot/clipboard.rs)、[dashboard](../crates/dock-mapper-gpui/src/pages/dashboard.rs)、[screenshot 页面](../crates/dock-mapper-gpui/src/pages/screenshot.rs)、[clipboard 模块](../crates/dock-mapper-core/src/modules/clipboard/mod.rs)。

不要在 UI 线程上叠加多层 sleep 重试。上游当前 Windows `open` 中已有重试相关处理，并明确注释没有直接采用 clipboard-win 的 `new_attempts`，原因涉及 0ms sleep；应对照**本地锁定版本**核查实际策略，之后再定外层重试预算。本次读取的是上游 master，未证明与本地 3.7.0 完全相同。[源码依据](https://github.com/1Password/arboard/blob/master/src/platform/windows.rs)

clipboard-win 暂不直接接入。它提供 `Clipboard::new_attempts`、`with_clipboard_attempts`、`seq_num`、格式操作和可选 Monitor API；本地已经用 Win32 消息窗口监听，不应再建立第二个监听线程。只有将来明确需要 arboard 未覆盖的自定义格式或文件列表时，再在统一服务内部使用它。[公开接口](https://github.com/DoumanAsh/clipboard-win/blob/master/src/lib.rs)

**完成条件：** 文本/透明 PNG 在历史页与截图页复制行为一致；短时占用可重试；持续占用有明确错误；本程序复制不会重复入库；再次复制可恢复。当前均未进行交互验证。

### 2. fast_image_resize：替换缩图原语，先量收益

**决策：最值得新增的小型性能 PoC。** 可复用单位是 `Resizer`、`ResizeOptions` 和可复用内部缓冲，不是全套图片存储。源码有 `resize`、`resize_typed`、`size_of_internal_buffers`、`reset_internal_buffers` 和 CPU 扩展相关 API；README 列出 SIMD 支持，但同时明确 resize 不自动转线性颜色空间。[Resizer 源码](https://github.com/Cykooz/fast_image_resize/blob/main/src/resizer.rs)、[SIMD 与颜色约束](https://github.com/Cykooz/fast_image_resize/blob/main/README.md)

首选接入 [history.rs 的 create_thumbnail](../crates/dock-mapper-core/src/history.rs)，其次为 [clipboard/store.rs](../crates/dock-mapper-core/src/modules/clipboard/store.rs)；若确有持续缩放开销，再评估 [live_capture.rs](../crates/dock-mapper-core/src/screenshot/live_capture.rs)。保留 PNG 解码、WebP/PNG 编码、缓存键、去重以及现有尺寸上限。每个工作线程复用自己的 Resizer，避免引入全局锁；这是接入方案，并非已实现事实。

量测须拆开解码、resize、编码，记录全流程耗时和峰值内存；用普通截图、4K 长截图、透明边缘样本比较。上游 SIMD 宣传不能替代本项目收益证据，若实际耗时在编码，先不迁移。不同滤波器与 alpha/颜色处理会改变像素结果，不要求逐字节一致，但要检查边缘、尺寸、透明度及 OCR 可读性。暂不改 OCR 预处理，避免同时改变识别变量。

### 3. tiny-skia / imageproc：复用几何光栅化，保留文字和文档模型

**决策：中优先级，仅处理共享导出层。** `tiny-skia` 提供 `Pixmap`、`PathBuilder`、`Stroke`、`LineCap`、`LineJoin`、`Transform`、`BlendMode`，可以替代部分自写粗线段、路径描边和混合逻辑；README 明确缺少文字渲染。故它适合几何，不适合替代本项目中文 DirectWrite 排版。[公开 API](https://github.com/linebender/tiny-skia/blob/main/src/lib.rs)、[能力边界](https://github.com/linebender/tiny-skia/blob/main/README.md)

本地 `draw_thick_segment` 以采样点反复画圆、`draw_filled_circle` 等属于候选；入口保留 `rasterize_annotations_onto_crop`，让旧版和 community 的 Snow 投影共享输出结果。不要让 tiny-skia 接管选择状态、撤销或文字编辑；这些已有 Snow 与 GPUI 适配负责。[本地渲染器](../crates/dock-mapper-gpui/src/windows/annotations.rs)、[Snow 导出适配](../crates/dock-mapper-gpui/src/windows/capture_editor/export.rs)

`imageproc::drawing` 已提供线、矩形、曲线、多边形、Canvas/Blend 等模块，适合更简单的局部替代；不必为了画基础形状另写像素循环。它已由 OCR 库间接引入，但业务使用仍应显式声明依赖。若只需简单形状，先评估 imageproc；若要一致的描边端点、接合和路径变换，再评估 tiny-skia。避免同一导出路径同时混用两套覆盖相同职责的几何渲染。[drawing 源码](https://github.com/image-rs/imageproc/blob/main/src/drawing/mod.rs)

**完成条件：** 高 DPI 下选区边缘裁剪正确；半透明高亮没有接缝加深；箭头粗细、圆角、端点一致；中文输出不退化；复制、历史预览与文件保存看到同样标注。需要专门处理预乘 alpha 与本地 RGBA 边界，不能直接把不同语义缓冲互换。本轮没有渲染性能或视觉对比证据。

### 4. windows-capture / xcap：新增窗口能力候选，暂不替换成熟截图路径

**决策：windows-capture 优先用于窗口/实时实验，xcap 保留为备选。** windows-capture 的 `GraphicsCaptureApiHandler` 提供 `start`、`start_free_threaded`、`on_frame_arrived`、`on_closed`，控制器有 `stop`；`Frame` 提供缓冲读取和裁剪 API。适合减少 WGC 回调与会话生命周期的自写工作。[capture.rs](https://github.com/NiiightmareXD/windows-capture/blob/main/src/capture.rs)、[frame.rs](https://github.com/NiiightmareXD/windows-capture/blob/main/src/frame.rs)

本地锁文件已有 windows-capture **1.5.0**，由 zed-scap 传递引入，但 `core` 当前截图直接调用自己的 DXGI/GDI。建议先在 [live_capture.rs](../crates/dock-mapper-core/src/screenshot/live_capture.rs) 附近加一个可选捕获适配实验，沿用现有帧替换、停止、内存预算和代次规则；保留 [capture.rs](../crates/dock-mapper-core/src/screenshot/capture.rs) 的现有回退。不要把 `Frame::buffer()` 误称为“GPU 零拷贝”：本轮只核到了其缓冲 API，没有验证整条链路是否发生 GPU→CPU 读回。后端切换必须核清缓冲寿命、row pitch、像素格式和线程归属。

xcap 当前 Cargo 是 0.10.0，Windows 使用 windows 0.62 系列，并有 `wgc` feature；`Monitor` 有整屏与区域捕获 API。关键区别是：源码中**静态截图**分支在启用 `wgc` 时使用 WGC，未启用时走 GDI；不能因仓库有 DXGI 模块就声称默认静态截图走 DXGI。[Cargo](https://github.com/nashaofu/xcap/blob/master/Cargo.toml)、[Windows 捕获分发](https://github.com/nashaofu/xcap/blob/master/src/windows/capture.rs)、[Monitor API](https://github.com/nashaofu/xcap/blob/master/src/windows/impl_monitor.rs)

xcap 的跨平台封装对当前 Windows 11 专用产品收益有限；若未来要完整窗口捕获且更看重统一 Monitor/Window API，可再比较。其当前 API 不自动解决本项目既有屏幕身份、DPI、会话新鲜度和 GDI 兼容回退契约。

**验收边界：** 多屏负坐标、混合 DPI、窗口关闭/缩放、锁屏恢复、显示器断连、RDP、受保护内容、捕获边框及取消再次进入。没有完成这些真机验收前，不替换默认路径。

### 5. PaddleOCR-rs：保留现有 ONNX 引擎，ocrs 不适合作为中文替代

**决策：复用现有引擎，优先维护模型与预处理边界。** 实际仓库为 `Craun718/PaddleOCR-rs`，包名是 `paddleocr_rs_onnx`。上游 Cargo 当前版本 0.2.8；`OcrEngine` 有 `new`、`new_with_device`、`detect_text_regions`、`recognize_text`、`recognize_all`，默认 CPU，其他加速为可选 feature。[Cargo](https://github.com/Craun718/PaddleOCR-rs/blob/main/Cargo.toml)、[引擎源码](https://github.com/Craun718/PaddleOCR-rs/blob/main/src/lib.rs)

本地已经 `use paddleocr_rs_onnx::{OcrEngine, OrderBy}`，并精确锁定 0.2.8，不应再推荐“接入 PaddleOCR-rs”。可以优先利用现有检测/识别接口分层能力审查重复工作，但不能在没有调用链和量测证据时假定存在重复推理。DirectML 有 API 不代表当前 INT8 模型必然兼容或比 CPU 更快；本轮未验证执行提供程序、模型算子支持和分发体积。[本地 OCR](../crates/dock-mapper-core/src/ocr.rs)、[本地模型说明](../resources/ocr/NOTICE.md)

ocrs 的价值是独立 Rust OCR 路线研究：README 说明使用 RTen，且**当前仅识别 Latin 字母**，首次 CLI 运行会下载模型。这与本项目中文、已内置本地模型的目标不匹配，所以不替换、不引入第二套默认引擎。本次未深入 ocrs 推理源码，不能评价它在本项目上的速度、中文准确率或内存优势。[官方语言与模型说明](https://github.com/robertknight/ocrs/blob/main/README.md)

RapidOCR 上游完整生态本轮未核源码，故不提供 Rust 包选型结论；不能把 Python/其他语言仓库热度当作某个 Rust binding 的成熟度。后续若确有识别问题，先准备固定中文、英文、暗色主题和小字号样本，再对照现有 INT8 模型做专项实验。所有触发真实模型初始化的新测试必须 `#[ignore]`，不进入常规验证。

### 6. tray-icon / global-hotkey / auto-launch：已有库继续用，保留专用 Win32 卡片菜单

**决策：不新增托盘或热键框架。** tray-icon Windows 后端封装了 `Shell_NotifyIconW` 及托盘消息处理；global-hotkey Windows 后端封装 `RegisterHotKey`、`UnregisterHotKey` 和 `WM_HOTKEY`。这两项已经是本地依赖，可以把普通托盘图标和全局快捷键生命周期继续交给它们。[tray-icon 源码](https://github.com/tauri-apps/tray-icon/blob/dev/src/platform_impl/windows/mod.rs)、[global-hotkey 源码](https://github.com/tauri-apps/global-hotkey/blob/dev/src/platform_impl/windows/mod.rs)、[本地 shell](../crates/dock-mapper-native-win/src/shell.rs)

但 2×3 无焦点卡片菜单、打开保护窗、临时低级钩子关闭，以及任务栏挂件的避让和自愈，是本地明确需求。上述库的基础图标/快捷键封装不能证明覆盖这些语义，保留 [tray_card_menu.rs](../crates/dock-mapper-native-win/src/tray_card_menu.rs) 与 [taskbar_widget.rs](../crates/dock-mapper-native-win/src/taskbar_widget.rs)，不要为“少代码”换成上游标准右键菜单。

auto-launch 的实际仓库是 **zzzgydi/auto-launch**，不是 tauri-apps/auto-launch。当前源码 0.6.1，Windows 实现除了 Run 键还考虑 `StartupApproved`，独立命令行模块处理参数边界、引号和尾部反斜杠并附有测试。[Cargo](https://github.com/zzzgydi/auto-launch/blob/main/Cargo.toml)、[Windows 自启](https://github.com/zzzgydi/auto-launch/blob/main/src/windows.rs)、[命令行构造](https://github.com/zzzgydi/auto-launch/blob/main/src/windows_command_line.rs)

本地已将 executable 加引号并追加 `--autostart`，不能说目前存在未转义路径漏洞。其自启状态主要查询现有 Run 值；可优先审查“任务管理器禁用启动项后，设置页显示什么”，再决定是采用库的状态查询，还是仅复用其测试思路。若接入库，明确限制 HKCU，避免默认模式带来 HKLM 写入尝试；这是接入边界建议，不是本次发现的产品故障。[本地自启实现](../crates/dock-mapper-native-win/src/shell.rs)

### 7. Zed GPUI / Floem：只参考对应问题，不切 UI 架构

**决策：GPUI 上游定位问题；Floem 不接入。** 本地 gpui-kit 0.13.0 锁定 gpui-pre 0.3.16。最新 Zed 主仓 Cargo 已把 GPUI 指向独立的 `zed-industries/gpui`，固定提交 `66c3bc717f3930b216031296cecaadd5b5f78767`；旧 `zed/crates/gpui/...` 源码路径本轮返回 404。调研或 issue 链接必须更新，不能继续引用不存在的目录。[Zed Cargo](https://github.com/zed-industries/zed/blob/main/Cargo.toml)

已核独立仓库对应提交的 WindowsWindowState 和输入处理器设置/取出接口，可用来追踪窗口/输入生命周期设计；这不是完成 IME 或窗口关闭问题诊断的证据。GPUI crate 自身声明 Apache-2.0，不能把整个 Zed 仓库的许可概括为该 crate 的许可，反之亦然。[固定提交的 Windows 窗口](https://github.com/zed-industries/gpui/blob/66c3bc717f3930b216031296cecaadd5b5f78767/crates/gpui_platform_windows/src/window.rs)、[crate Cargo](https://github.com/zed-industries/gpui/blob/66c3bc717f3930b216031296cecaadd5b5f78767/crates/gpui/Cargo.toml)

可参考的复用单位是：针对已重现问题的状态机、输入接口约定或上游修复思路；先核对 gpui-pre 是否已有对应实现，再决定小范围回移。不能直接加入最新 GPUI 作为第二套 UI 依赖，或假定类型/trait 与 gpui-pre 可互换。输入相关接入点为 [capture_editor/text.rs](../crates/dock-mapper-gpui/src/windows/capture_editor/text.rs) 和 [text_buffer.rs](../crates/dock-mapper-gpui/src/windows/capture_editor/text_buffer.rs)。

Floem 是另一套原生 Rust 响应式 UI。README 描述多种 GPU 渲染及 tiny-skia CPU 回退；Cargo 有独立 renderer crates。这提供架构研究价值，却不能直接变成本项目 GPUI 控件。当前没有用户需求或测量证据支持付出窗口、输入、组件和样式重写成本，因此不采用。[README](https://github.com/lapce/floem/blob/main/README.md)、[Cargo](https://github.com/lapce/floem/blob/main/Cargo.toml)

## 建议实施顺序与停止条件

| 顺序 | 可审查的小改动 | 进入实施的前提 | 不满足时停止 |
| --- | --- | --- | --- |
| 1 | 收拢 arboard 调用到现有业务服务 | 明确每个入口的自写入、历史记录和错误反馈语义 | 不能保留历史防重复行为 |
| 2 | 一处缩图路径尝试 fast_image_resize | 按解码/resize/编码拆分测量，确定 resize 值得优化 | 收益不明显或输出质量退化 |
| 3 | 一种几何图元尝试 tiny-skia 或 imageproc | 旧版与 community 使用同一输出边界 | 预览/导出不一致、透明度退化 |
| 4 | windows-capture 增加可选窗口/实时实验 | 有明确窗口捕获需求，保留现有捕获回退 | 生命周期、内存预算和真机恢复场景不过关 |
| 暂缓 | OCR 提供程序、auto-launch、自定义 GPUI 修复 | 先有可复现问题或明确能力缺口 | 只有库热度或“代码更少”的理由 |

以上七组接入建议尚未实施；主清单另外记录了 image 像素混合的实际复用。实际开始 UI 修改前须读取 ui-ux-pro-max skill。实施后按仓库规则仅做 `cargo check --workspace` 与 `cargo test --workspace -- --skip model`，不触发全量构建或模型初始化。本调研部分没有执行代码验证，整体本轮验证结果见主清单。

**Windows 11 真机：未做交互验证。** 后续最短人工路径是：启动现有默认版本 → 截图并画半透明线条/中文文字 → 复制到能显示透明图片的目标应用 → 打开历史确认结果 → 取消并再次截图；涉及捕获后端的实验另补多屏/DPI/断连/锁屏恢复，涉及自启则补任务管理器禁用再进入设置页的状态核对。

## 证据与许可边界

所有远端链接为项目所有者维护的 GitHub/API 一手来源；除固定 GPUI 提交外，大多链接默认分支，之后可能变化。这里阅读的是 API 与职责相关源文件，不是全仓审计。上游默认分支不等于本地锁定版本；没有执行运行时行为或 benchmark 验证。列入候选不代表批准下载模型、启用云服务、复制源码或升级依赖。

采用 crate 之前检查其具体版本许可证与 feature；复制源码之前固定 commit、保留原声明并更新 THIRD_PARTY_NOTICES。尤其不要把主仓许可证、模型许可证、字体许可证和某个子 crate 的许可证混为一谈。本次没有新增任何第三方代码或模型。
