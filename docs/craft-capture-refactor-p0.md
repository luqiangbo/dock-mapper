> 最新状态：用户已取消 ≥80% 来源审计要求，默认后端已改为 Craft。本文是阶段历史记录，当前行为以 readme.md 和 docs/craft-backend-default.md 为准。

# Craft 截图重构 P0 执行记录

日期：2026-12-12。对应已批准的 P0→P6 计划。本轮执行 P0，不把文档、下载源码或未接入代码算为运行能力。

**最新进展：** 拖动事务已完成 FigCraft 模式适配，并接入当前默认截图的 AnnotationStack 和对象移动/缩放预览。静态检查通过，workspace 286 项测试通过；见 [拖动事务记录](craft-drag-transactions.md)。下文原阶段记录中“事务尚未抽取”已被此进展取代；尚未通过的是完整 Craft 文档/渲染迁移、有效来源比例和真机验收，因此不整体切换默认后端。

## 继续执行：独立内核与 CPU 输出验证

新增 workspace 成员 `crates/dock-mapper-capture-engine`，抽取 FigCraft geom/color/doc/text/pathops 五个 crate（163 个原样文件含许可证与测试），保留逐文件 SHA-256 收据；使用原文档类型，不新建第二套可编辑模型。另从 render 按函数抽取 ts_path 与 to_rgba8，薄适配层用现有 image 编码 PNG，不引入完整 renderer 的 format/媒体/UI 闭包。

已完成五模块和适配的 `cargo check --workspace`。新增常规测试用于文档序列化、克隆快照不受修改影响、矩形/线条路径以及 Windows 中文系统字体字形与单尖箭头的实际 PNG 输出。PNG 产物为 `target/craft-p0-outlines.png`；测试结果在本节后续记录，不以存在测试代码代替通过。

本次最终验证：`cargo check --workspace` 通过，无警告（2.29 秒）；`cargo test --workspace -- --skip model` 通过，独立内核 3 + core 196 + GPUI 59 + native-win 24，共 **282 项，0 失败**，模型相关 3 项过滤。最后一次测试编译 43.29 秒。163 个移入文件重新核对 SHA-256 全部一致。上游原样的两个转换函数有单独来源收据。

PNG 用例实际读取本机中文系统字体，要求四个中文字形均 gid 非零且轮廓非空；矩形内部/透明外部、单尖箭头轮廓扩展和文字区域像素均通过检查。最初 RGB 精确比较出现 45→46 的 8 位预乘舍入，调整为 RGB 最大 1 级容差，alpha 仍精确匹配。生成的 PNG 已查看，可见矩形和箭头；透明底上的黑色中文在当前黑底预览中不便目视确认，因此中文可读性仍需在浅底图片查看器中确认。没有启动桌面截图或做真实 IME 交互。

固定共享依赖 craft-font-catalog 使用上游 craft-libs revision，关闭默认系统集成功能；字体直接读取本机现有中文字体，不下载或打包字体。新内核还没有接入默认截图运行时，上游 crate 的内置测试保留但不自动计入 workspace 通过数量。

仍未完成交互事务抽取、真实 GPUI/IME 接入及有效生产源码比例证明。下面较早的审计门槛继续有效；移入源码的总文件数不能当作 ≥80% 的证明。

## 门槛结果：NOT_PASSED

已完成可复跑的固定源码审计、静态功能基线，以及上述矩形、箭头、中文字形和 PNG 的最小运行验证；**拖动事务尚未抽取，也未证明有效生产代码复用率 ≥80%**。因此整体仍不进入 P1，不新增可选择但不能工作的 craft 后端，不改变默认入口。

这不是认定目标不可能实现，而是当前证据不足以通过计划的前置门槛。完整重构尚未完成。

## 已执行的源码审计

运行 `python scripts/audit-craft-sources.py --output docs/craft-p0-source-audit.json`，成功核对四个固定提交的 16 个源码/manifest 文件。报告保存路径、URL、SHA-256、字节数、直接依赖、features 及 workspace Git 依赖，任一请求或 TOML 解析失败会中止而非生成完整成功记录。报告中的 gate 是开发阶段状态，不是脚本自身运行失败。

[机器可读审计记录](craft-p0-source-audit.json)明确将 `production_reuse_ratio` 记录为 null；当前没有新截图编辑内核生产代码，不能以 0%、100% 或下载行数代替。

FigCraft `crates/engine/Cargo.toml` 的普通 dependencies 强制包含 figcraft-collab、figcraft-plugin、figcraft-pdf、figcraft-svg、figcraft-vectordrawable。当前 manifest 没有将这些依赖隔离为截图功能可关闭的 feature。直接依赖整 engine 不符合批准的轻量抽取路线。

FigCraft 文档可以单独分析，但 `undo.rs` 是 Session 的实现，引用 engine 内部状态和命令，不能仅复制该文件便获得独立事务内核。VectorCraft tools 同样依赖自身 doc/text/effects；PhotoCraft algo 有 raster、metadata、develop 等依赖。LightCraft lru/pool 较独立，但只抽出缓存不能证明整个截图编辑内核的复用率。

源码审计仅记录依赖，不安装工具、不拉取模型、不执行上游构建、不扩展学习项目。完整源码闭包、所有必要字体资源、适配代码规模和 Windows 编译成本尚未得到验证。

## 本地功能迁移基线

下表仅表明源码存在入口，不代表已做真机验收。所有项目在 craft 后端状态均为“未迁移”。

| 功能组 | 本地证据 | 新后端必须保持的行为 |
| --- | --- | --- |
| 普通、快速 OCR、Markdown、SavePath | main.rs 的 open_screenshot_overlay 与 CaptureMode 分发 | 四入口各自语义、取消、错误及重进有效 |
| 框选、移动、缩放、DPI/窗口候选 | screenshot_overlay.rs、screenshot/capture.rs | 源图坐标一致，边界安全，取消恢复 |
| 现有图形和对象操作 | annotations.rs、screenshot_overlay.rs | 以当前可达工具和配置为准，逐项核对撤销重做 |
| 中文文字 | commit_text_editor 与文字事件处理 | IME、提交、拖动及再次编辑不得退化 |
| 自动 OCR、文字模式、翻译 | tick_automatic_ocr、open_text_mode、ocr_experience.rs | 自动任务、选字、代次隔离与错误可见 |
| 复制、保存、贴图、实时贴图 | action_copy/save/pin/live_pin | 主操作失败保留编辑；仅历史失败只重试历史 |
| 长图、GIF、白板 | UiCommand 分发、region_capture.rs、whiteboard.rs | 原有入口保持，迁移后输出一致 |
| 历史和配置 | history_preview.rs、core/history.rs、config | 旧数据兼容，加载失败可恢复 |
| 现有 community 原型 | capture_editor/backend.rs | 保留当前调试开关，不能借其旧引擎冒充 craft 来源 |

在进入默认切换前，每组仍需展开为实际可达的工具、快捷键、设置和人工行为清单；不能直接使用 README 功能描述作为通过证据。

## 后续恢复 P0 的确定工作项

1. 从已固定 FigCraft 提交抽出 doc/geom/color 与事务实际调用闭包；逐项标出必要函数和必须移除的协作/插件连接，保留原始实现与补丁分别审计。
2. 同时抽取实际使用的图形/文字布局/渲染闭包，先完成矩形、箭头、系统中文字体和 PNG 输出，不使用空实现或旧 Snow 引擎兜底证明成功。
3. 记录四来源代码、本地适配、共享依赖各自规模。来源比例只统计实际编译并使用的内核；重写和未使用部分不得计入分子。必要适配不能通过移到 GPUI 目录避开分母。
4. 在允许的 workspace 检查和无模型测试中证明最小闭环。若仍无法给出 ≥80% 的证据，保持门槛不通过并报告具体缺口，不进入 P1。

P1 文档事务 → P2 全工具/文字 → P3 蒙版与统一渲染 → P4 缓存任务 → P5 业务闭环 → P6 全能力验收及切换。各阶段继续要求当前截图可运行与可回退。

## 验证边界

审计脚本成功抓取和解析 16 份固定源码证据；源码比例未验证。`cargo check --workspace` 通过（2.84 秒）；`cargo test --workspace -- --skip model` 通过（196 + 59 + 24 = 279 项，0 失败，3 项模型测试过滤；本次编译/链接 3 分 04 秒）。没有启动程序、没有迁移运行代码、未做交互验证。这些检查证明当前工作区没有出现相应回归，不能将它们当作新内核通过。
