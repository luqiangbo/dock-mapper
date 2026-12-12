> 学习方向已于 2026-12-12 调整：本文仅作历史记录，不再作为后续外部项目学习与重构指令。请以根 readme.md 的“项目学习与重构约定”和 docs/storytold-craft-source-study.md 为准。现有实现是否保留须另行评估。

# Rust 社区项目学习与复用清单

调研日期：2026-12-12，Windows 11 / 纯 Rust / gpui-kit 0.13。

## 1. 本轮结论

优先扩展已有 Snow 编辑内核；新增重点研究 **mark-shot 的纯图像与长图内核、文字输入测试**。Satty 适合研究工具交互，Clipo 和 Shotcraft 适合研究模块拆分、坐标与统一渲染。底层优先用成熟库，避免继续自行实现像素混合、路径栅格化、缩放、剪贴板和系统捕获的通用细节。

本轮完成 GitHub 元数据和选定源码核对、项目依赖盘点，并实际用已依赖的 `image::Pixel::blend` 替换错误的手写混合。其他条目是有接入位置和验收条件的后续任务，不能读成已经集成。

## 2. “热门”与“适合”分别判断

下表 Star 为 GitHub API 当次返回值，不是全站排名、质量背书或 Windows 实测。查询快照保存在 [GitHub 元数据记录](rust-reuse-github-snapshot-2026-12-12.json)，包含固定源码提交与 API 地址。

| 项目 | Star | 栈与适配结论 | 复用定位 |
| --- | ---: | --- | --- |
| [Snow Shot](https://github.com/mg-chao/snow-shot) | 8609 | 完整应用为混合技术栈，GitHub 主语言 C++；共享 Rust 内核可独立使用 | 继续用已经移入的八个 crate，保留唯一文档模型 |
| [Satty](https://github.com/Satty-org/Satty) | 2546 | Rust、GTK；偏 Linux 生态 | 工具切换、文字/模糊编辑行为参考，不移植 GTK 窗口 |
| [mark-shot](https://github.com/jswysnemc/mark-shot) | 541 | 原生 Rust，含 Windows 后端；图像与拼接拆成独立 crate | 新增首选学习源，先验证纯内核与输入法测试场景 |
| [wayshot](https://github.com/waycrate/wayshot) | 199 | Rust、Wayland 捕获 | 捕获库与应用分离的参考，Windows 不接其后端 |
| [Clipo](https://github.com/0hgawa/Clipo) | 18 | Rust + Slint，模块化 Windows 捕获/编辑 | 只看独立核心和 Win32/DXGI 边界，不引入第二套 UI |
| [Otter](https://github.com/aiaimimi0920/Otter) | 15 | Rust 核心 | 已用拖动/放大镜算法；调研 HEAD 与已移入提交不同，先比较差异再升级 |
| [Shotcraft](https://github.com/mmartinez/shotcraft) | 7 | Rust + egui，文档层使用 tiny-skia | 坐标契约和预览/导出共用渲染路径值得学习 |
| [rust-screenshot](https://github.com/dhiorns15/rust-screenshot) | 2 | Rust 截图应用 | 补充阅读，不作为主要依赖选择依据 |
| [CaptureCraft](https://github.com/TSA3000/capturecraft) | 1 | Rust 截图应用 | 仅初筛元数据，未审阅具体实现，不列为直接移植源 |
| [Screenorust](https://github.com/AlekMel/Screenorust) | 0 | Rust 截图应用 | 同上，低优先级 |

另查到的 grim 在 GitHub 为 C 项目且该镜像已归档，不归入 Rust 可复用组件。没有下载运行这些应用，不能根据 README 的功能清单断言交互稳定。

## 3. 已核实到文件的学习入口

### mark-shot：优先纯内核，避免复制完整应用

固定提交 `786d7043ea218393ae0818b3a7bb6a2f8cee990f`。

- [shot-image](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/crates/shot-image/src/lib.rs)：独立整数 ARGB 像素与图像操作，无 GUI 依赖；[blur.rs](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/crates/shot-image/src/blur.rs) 使用滑动盒式近似高斯，不能把预乘 ARGB 当本项目直通 RGBA 直接传入。
- [shot-stitch](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/crates/shot-stitch/src/lib.rs)：`Stitcher`、双轴、固定区域等模块已经拆开；[状态定义](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/crates/shot-stitch/src/types.rs) 有 FirstFrame/Appended/NoProgress/NoMatch。必须对接本项目更细的取消、预算和拒绝反馈，不能直接抹平为成功/失败。
- [IME 几何](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/src/features/text/input_method/geometry.rs)及[原生文字测试目录](https://github.com/jswysnemc/mark-shot/tree/786d7043ea218393ae0818b3a7bb6a2f8cee990f/src/app/input/tests)：优先复用验收场景，再适配本项目 EntityInputHandler，不移入另一套窗口事件循环。
- [OCR 字符边界](https://github.com/jswysnemc/mark-shot/blob/786d7043ea218393ae0818b3a7bb6a2f8cee990f/src/ocr/paddle_backend/char_alignment.rs)：使用识别器位置与字符宽度共同约束。属于估计，仍需处理组合字符及中文；不能宣称直接获得逐字精确框。

### Shotcraft：统一渲染和 DPI 契约

固定提交 `4f4ddeb62708b5d622f5e5106177528e9f0c7640`。

[render.rs](https://github.com/mmartinez/shotcraft/blob/4f4ddeb62708b5d622f5e5106177528e9f0c7640/crates/doc/src/render.rs) 让预览和导出共享文档渲染路径，并有隐藏正在编辑对象的参数。可学习这种边界，避免本项目 GPUI 绘制与 CPU 导出长期维护两套几何算法。

[capture.rs](https://github.com/mmartinez/shotcraft/blob/4f4ddeb62708b5d622f5e5106177528e9f0c7640/crates/engine/src/capture.rs) 明确区分截图物理像素和显示单位；适合作为多屏负坐标与 DPI 用例来源。本项目已有 CaptureData 和 scale，不照搬其 emath/winit 数据类型。

### Clipo：核心与 UI 分离

固定提交 `d7e2c9e0db9a9dda60a486f7ff809accdeae92c4`。

[clipo-image](https://github.com/0hgawa/Clipo/blob/d7e2c9e0db9a9dda60a486f7ff809accdeae92c4/crates/clipo-image/Cargo.toml) 明确把图像合成从 Slint 外壳抽离，但仍依赖 clipo-core、tiny-skia、ab_glyph 等，不能按“单文件零依赖算法”直接搬入。

[engine.rs](https://github.com/0hgawa/Clipo/blob/d7e2c9e0db9a9dda60a486f7ff809accdeae92c4/crates/clipo-capture/src/engine.rs) 和 [clipo-selection](https://github.com/0hgawa/Clipo/blob/d7e2c9e0db9a9dda60a486f7ff809accdeae92c4/crates/clipo-selection/src/lib.rs) 可参考捕获、选区、UI 的职责分离。保持本项目无焦点 Win32 浮层的约束。

### Satty / wayshot：明确平台边界

[Satty Cargo](https://github.com/Satty-org/Satty/blob/6a110fda4ba2bbf3a54e7a1d78dd20c8023e2fac/Cargo.toml)、[文字工具](https://github.com/Satty-org/Satty/blob/6a110fda4ba2bbf3a54e7a1d78dd20c8023e2fac/src/tools/text.rs)和[模糊工具](https://github.com/Satty-org/Satty/blob/6a110fda4ba2bbf3a54e7a1d78dd20c8023e2fac/src/tools/blur.rs)已阅读；工具与 GTK 上下文耦合，优先学习交互与撤销边界。

[libwayshot](https://github.com/waycrate/wayshot/blob/b11061d106a1a1244b25a9b35afcc5890956026e/libwayshot/src/lib.rs)围绕 Wayland 协议实现，不能解决 Windows DXGI 或 GPUI 输入问题。

## 4. 本项目已经复用的生态

根 Cargo.toml/Cargo.lock 已有 image、arboard、tray-icon、global-hotkey、sysinfo、rusqlite、PaddleOCR、minisign-verify 等；本轮没有重复引入这些库。Snow 编辑引擎与 Otter 手势接入见 [V0/V1 记录](community-capture-editor-v0-v1.md)。

关于 xcap、windows-capture、tiny-skia、fast_image_resize、OCR、Zed/GPUI 及更多桌面库的具体源码核对和适配取舍，见 [Rust 生态复用调研](rust-ecosystem-reuse-research.md)。

## 5. 本轮实际落地：RUST-01 像素混合

完成条件：透明底图上的半透明标注应保留透明度；透明前景不修改底图；两个半透明像素正确做 source-over；不透明截图上的混合保持对应颜色；越界绘制仍安全忽略。

`windows/annotations.rs::blend_safe` 原来手算 RGB 并把输出 alpha 固定为 255，透明红色标注落到透明底图会变成暗红色不透明像素。现在保留边界判断，调用现有 image 依赖的 `Pixel::blend`，去掉自行维护的混合公式。复用的是库 API，没有复制其他截图应用的整段渲染器，也没有新增依赖或升级版本。

API 先查 Context7，再核对锁定的 [image 0.25.10 实现](https://github.com/image-rs/image/blob/v0.25.10/src/color.rs)。Context7 的精确版本文档未收录该方法，返回的是当前文档，故以本地锁定版本源码和实际测试为准。

新增回归测试实际先失败：透明底图 + `[255,0,0,128]` 得到 `[128,0,0,255]`。替换后验证五种透明度组合及四个越界方向。不据此声称解决了预览/导出所有差异或提升了渲染速度；浮点舍入可能带来个别通道 1 级差异。

本轮最终验证：`cargo check --workspace` 通过（约 2.12 秒）；`cargo test --workspace -- --skip model` 通过，core 196 + GPUI 59 + native-win 24，共 **279 项，0 失败**，模型相关 3 项过滤。测试编译约 34.44 秒。未运行模型、未启动桌面程序、未做交互验证。人工最短核对：截图标注半透明颜色 → 复制到图片应用 → 对照历史；另用透明图片输出场景检查透明边缘没有变成不透明暗色。

## 6. 后续执行顺序与验收边界

每项独立实施、独立记录证据，不一口气切换所有子系统。

| 任务 | 复用对象与本地落点 | 完成条件 |
| --- | --- | --- |
| RUST-02：文字与 OCR 交互先验收 | Snow TextBuffer + mark-shot 的组合输入/重编辑场景；`capture_editor/text.rs`、`ocr_experience.rs` | 真 IME 候选窗跟随；Enter 确认候选不误结束；拖动、双击重编辑；OCR 选字不误移动选区；取消重进无旧任务回写 |
| RUST-03：统一离屏栅格化 PoC | tiny-skia + Shotcraft 统一渲染边界；`annotations.rs`、`capture_editor/export.rs` | 先矩形/箭头后文字；100/150/200% 下同一场景预览与 PNG 对照；直通/预乘转换明确；不用两个可编辑文档模型 |
| RUST-04：滚动拼接双实现对照 | 固定提交的 shot-stitch + shot-image；core `screenshot/stitch.rs` 外围适配 | 先独立样本对照再开实验入口；正确追加、重复帧、固定栏、动画干扰、反向、低信息及预算有结果；NoProgress 不等于到底 |
| RUST-05：捕获后端局部实验 | xcap / windows-capture，保留现有 DXGI/GDI | 窗口捕获/实时帧才优先评估新库；多屏负坐标、重插显示器、黑帧和超时有反馈；旧截图可回退 |
| RUST-06：统一剪贴板服务 | 已有 arboard + core `screenshot/clipboard.rs` | 截图、文字、OCR 等写入走统一重试入口；耗时重试放后台；被占用有错误；仅重试历史不二次复制 |
| RUST-07：图像缩放性能实验 | fast_image_resize；core `history.rs::create_thumbnail` | 保留现有缓存/尺寸/编码语义；比较固定图样的耗时、内存和透明边缘；有收益再替换，不承诺未经测量的倍数 |

### RUST-03 的关键限制

不要每次鼠标移动都栅格化整张 4K 图片。先按文档 revision、受影响区域和 scale 缓存标注图层；研究局部脏区，验证后再决定是否使用 CPU 预览。文字先保持当前中文字体链，不能直接换成只带拉丁字形的默认字体。

### RUST-04 的关键限制

现有 LongCapture 有取消检查、内存上限、固定栏确认和明确拒绝状态。新库接入时这些必须留在宿主层；需要核算引擎内部暂存及导出峰值，不能只限制最终图尺寸。上游是预乘 ARGB，本项目为 RGBA/BGRA，先用四角彩色块、半透明像素和固定栏样本验证转换，避免红蓝互换与透明度错误。上游内置测试存在不代表本机运行通过。

### RUST-02 的最短真机路径

启动 community → 框选 → T 输入中文候选与 emoji → Shift+Enter 换行 → Enter 完成 → V 拖动 → 双击改字 → 复制到外部应用 → 打开历史 → 取消后再次截图。OCR 层后续单独接入后，再验自动执行、直接拖选复制和截图框右上角状态。本轮没有初始化模型，也没有完成这条真机路径。

## 7. 后续 AI 实施约束

每次只取一个 RUST 编号：先读当前实现及本表对应的固定提交源码，列可观察完成条件，复用成熟 API 或独立模块；保留当前业务状态和失败反馈。若候选要引入另一套 UI、GPU 设备或多份相同基础库，先解释成本并缩小接入面。

实际移入源码时记录来源、提交、修改范围并保留原声明。避免把“学习了某项目”写成“其全部能力已经集成”。按仓库规则执行 `cargo check --workspace` 和 `cargo test --workspace -- --skip model`，不运行模型初始化或重型构建；交互未实测就明确写未做交互验证。
