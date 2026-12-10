# DockMapper GPUI 重构版差异清单与补齐计划

基线日期：2026-12-09。本文只规划后续实现，不修改应用代码、配置、依赖或发布工作流。

结论：三层 Rust 架构和主要页面已经落地，但当前不能视为旧版的完整替代。差距主要集中在输出失败保护、窗口路由、持久化与恢复、截图编辑细节、异步任务隔离及发布闭环。优先补齐这些行为，再统一视觉与组件；无需重新造一套 Ant Design，也不应把所有缺口归因于 Kit 组件不足。

## 1. 对比范围与判断依据

### 1.1 固定基线

- 旧版：Git 提交 `064065d064522759c5f1c58587e71e3eabacde45`，即本次检查时的 `HEAD`，Tauri + React + Ant Design。
- 重构版：本次检查时工作区内的 `Cargo.toml`、`crates/`、`resources/`、`packaging/` 和 `.github/`。大量迁移文件已暂存，尚未形成新的重构提交，因此后续开始开发前应再次核对工作区差异。
- 源码快照指纹：上述目录加 `Cargo.lock` 的 122 条 Git index 记录，按 `git ls-files --stage -- Cargo.toml Cargo.lock crates resources packaging .github` 输出顺序以 LF 连接、末尾补一个 LF、UTF-8 编码，其 SHA-256 为 `9930c2a563e0b4f158b65b043afc679abc81ca29dedf5201d8aad533f7f2dd36`。核对时已跟踪文件的未暂存改动为 0。该指纹用于发现后续源码变化，不能替代阶段 0 的永久重构基线提交。
- 旧版源码读取方式：`git show 064065d06:src/…`、`git show 064065d06:src-tauri/…`；不要为了对照恢复或覆盖当前工作区文件。旧版已经包含部分原生窗口，例如 `src-tauri/src/screenshot/native_pin.rs`，不能把旧架构理解为每个窗口都是 WebView。
- `docs/` 下验收记录提供行为线索；出现历史冲突时，以固定旧版源码与较新的专项记录为准。例如：安装升级保留设置已经取代早期“新构建重置设置”；旧版 HEAD 的按键映射已经采用 ScancodeMap 草稿与显式写入，不能按更早的运行时钩子方案规划回迁。
- 另一个已核实的文档冲突：旧原生贴图源码的双击是折叠/恢复缩略模式，中键关闭；并非某份历史验收记录描述的“双击关闭、移除缩略模式”。旧截图工具栏还确实保留长截图与 GIF 入口。下面按源码列差异，不自动恢复过时记录的交互。
- 已查询 `graphify-out/graph.json`。返回节点仍主要指向旧 `src/` 和 `src-tauri/`，可辅助定位旧实现，不能证明当前三层 Rust 调用关系；下面的关键结论均回到源码确认。

### 1.2 状态与优先级

| 标记 | 含义 |
| --- | --- |
| 已迁移主要能力 | 找到实际入口和主要调用链；不表示真机交互已通过 |
| 部分实现 | 有入口或底层能力，但行为、反馈、持久化、恢复等仍有差异 |
| 缺少接入 | 旧版存在对应行为，当前调用链未找到，或只保留数据结构 |
| 待验 | 静态代码不足以判断窗口、输入法、DPI、渲染或性能结果 |
| P0 | 数据与输出正确性、错误成功提示、关键入口不可达、发布阻断 |
| P1 | 主要工作流和明确的旧版交互差异 |
| P2 | 视觉一致性、效率与长尾体验；部分项目可与 P1 同步完成 |

本次未运行应用，**未做交互验证**，未测启动时间、内存、GPU 占用或逐像素截图差异。不使用源码里的“1:1”“零拷贝”“已生效”等注释替代证据，也不给出没有验收支撑的完成百分比。

## 2. 已经具备的基础

| 层次 | 当前已有内容 | 后续处理原则 |
| --- | --- | --- |
| Core | 原子 JSON、配置备份、SQLite/FTS5 剪贴板、历史 PNG/缩略图/草稿存储、截图采集、OCR、翻译、ScancodeMap、网络与硬件采样、EventBus | 复用现有实现，补服务边界与事务；不重新实现已存在的存储和算法 |
| Native Win | 无焦点任务栏挂件、2×3 托盘卡片、贴图、按键 HUD、全局热键、自启与单实例基础 | 保持 Win32 + Direct2D；重点补状态恢复、反馈与跨窗口同步 |
| GPUI | 七个主导航页、截图三子页、快速粘贴、历史大图、截图标注、区域采集控制条 | 从“有控件”推进到工作流闭环 |
| 公共 UI | 主题令牌、11 个预设、卡片/设置行/提示/确认框、结构化快捷键选择器、OCR/二维码/剪贴板详情 Sheet、术语表编辑器 | 整理和扩展现有封装；避免各页面重复造控件 |

截图的基本框选、移动/缩放选区、形状/箭头/画笔/文字/序号/马赛克/高亮、撤销重做、OCR 和翻译已有实现。剪贴板详情也已有代码编辑器与多行文本控件。不能把这些整项列为“完全未迁移”。

## 3. 主窗口与跨窗口状态差异

| ID | 旧版行为 | 当前差异与证据 | 修改计划与可观察完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| W01 | 从托盘、快捷键或其他入口跳到指定页面与截图子页 | `main.rs::open_or_focus_main` 在窗口存在时只激活并返回；`UiCommand::ShowMain` 分发忽略 `tab`；`MainShell::new` 总从截图设置子页开始 | 使用类型化导航目标，包含页面与子页；对已存在窗口也应用导航。已打开设置时调用“截图历史”，应立即进入历史；关窗后再次调用结果相同 | P0 |
| W02 | 导航、侧栏宽度、折叠、历史浏览偏好按既定规则保存；切页保留独立滚动位置 | 当前侧栏每次 `new` 回到 212，折叠状态重建；页面仅有进程内 `current_page`；截图筛选等在 `ScreenshotPageInputs::new` 初始化；工作区只有一个滚动容器 | 建立 Rust UI 偏好存储与每页滚动状态。明确哪些跨切页、关窗、退出保留；主窗口释放 GPU 后重开仍恢复用户选择 | P1 |
| W03 | 关闭到托盘开关决定关闭语义 | 设置写入 `minimize_to_tray`，但自绘关闭按钮始终 `remove_window()`，未读取该开关 | 自绘关闭和系统关闭入口统一处理：开启则释放主窗口并常驻，关闭则按退出流程处理。两种设置分别验证后台热键是否仍存活 | P1 |
| W04 | 已有实例在后台时，第二次启动唤起原实例 | `SingleInstanceGuard::acquire` 只按窗口标题 `FindWindowW`；主窗口释放后没有可找到的配置中心 HWND | 通过常驻宿主接收唤起命令，再发布打开主窗口事件；复用原生消息宿主，不为此保留 GPUI 窗口。托盘常驻状态双击程序可打开配置中心 | P1 |
| W05 | 页面读取失败有错误与重试，后台刷新保留已有内容 | 多个页面在 render 中同步读取文件/数据库，并用 `.ok()` 或 `unwrap_or_default()` 转成空数据 | 将加载状态与数据快照放入页面 Entity；首次加载、空结果、后台刷新失败分别展示。数据库读失败不能显示“暂无历史” | P0 |
| W06 | 系统主题、字体与配置变动同步到所有窗口 | 主窗口局部调色已接入；未见完整系统主题变化订阅；主壳事件订阅主要执行 `notify`，没有统一重同步已有 Input/Select/Slider 状态 | 增加外观快照和变更事件；跟随系统时系统切色立即更新，手动模式保持选择；重置、外部变更后控件与运行态一致 | P1 |
| W07 | 窄窗口、滚动标尺、页面恢复/重试、首帧体验有专项实现 | 当前已有响应式列数与侧栏自动折叠；未见旧 WorkspaceScrollRuler 对应实现；主窗尺寸/位置恢复也未接入 | 先验收 640 最小宽度及 100%/150%/200% DPI；恢复窗口边界时校正可见范围。滚动标尺作为 P2 产品细节，不能以它阻塞主要功能补齐 | P2 |

W02 的“新版保存”与“升级迁移旧偏好”分开验收。旧导航、侧栏和历史偏好部分位于 WebView localStorage，同一 AppData 路径不会自动把这些值变成 Rust 设置。阶段 0 先核对旧存储位置及可用的导出路径：能通过旧版本导出或已有受控接口取得时做一次性白名单迁移；没有可靠提取路径时保留旧数据，新版 UI 偏好使用默认值并明确说明该限制，不直接解析/改写浏览器 LevelDB。R04 的配置、历史、收藏与凭据保留不能因此被缩减。

主要旧版依据：`src/App.tsx`、`src/utils/navigationPreferences.ts`、`sidebarPreferences.ts`、`src/components/PageBoundary.tsx`、`WorkspaceScrollRuler.tsx`、`docs/page-navigation-acceptance.md`。

## 4. 截图采集与输出差异

| ID | 旧版行为 | 当前差异与证据 | 修改计划与可观察完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| C01 | 复制失败保留编辑场景；历史失败独立提示 | `screenshot_overlay.rs::action_copy` 忽略剪贴板创建/写入结果，随后关闭；历史创建也忽略失败 | 输出操作必须返回结构化结果，复制成功后才关闭；失败保留选区与标注，可重试；复制成功但历史失败显示独立提示 | P0 |
| C02 | 取消保存可继续编辑；保存成功后才记录本次输出 | `action_save` 先创建历史、关闭浮层，再在线程内弹保存框，文件写入结果丢弃 | 原生对话框只选路径；取消不关闭、不新增历史。写盘成功后提交历史和关闭；写盘失败保留草稿、路径与重试入口 | P0 |
| C03 | 复制、保存、贴图和历史使用同一合成输出 | 当前统一裁剪后绘制标注/译文，但 `export_selection_rgba` 未消费圆角、边框、阴影设置；鼠标截图数据也未见在该输出链路消费 | 提供单一输出合成服务，装饰、alpha、鼠标是否包含、译文是否包含均有明确契约。四种出口的成品一致 | P1 |
| C04 | 保存并复制路径、OCR 转 Markdown 可配置并执行 | Core 仍有 `save_path_shortcut`、`markdown_shortcut`；原生热键绑定与 UI 命令未接这两条工作流 | 复用保存与 OCR 结果，增加类型化捕获动作；保存成功而复制路径失败时仅重试复制，避免重复文件；Markdown 失败保留原 OCR 文本 | P1 |
| C05 | 检测窗口/UI 元素/纯手动、最近区域与捕获体验设置实际生效 | 配置仍保留 `detection`、`regions`、`region_limit`、`presets`、`zoom`、`ruler` 等；当前浮层及入口未找到这些字段的完整消费链 | 对每个字段建立“设置入口→规范化→运行消费→重开”表。补检测模式、区域记忆、放大倍率与标尺；仅在旧 HEAD 有实际入口时恢复对应预设，不凭字段存在扩大需求 | P1 |
| C06 | 取消截图、选区变化和新任务使旧 OCR/翻译结果失效 | 当前异步任务通过 WeakEntity 避免已销毁视图写入，但同一浮层多次识别、改变选区后没有明确的请求代次核对；`action_ocr` 未见统一忙碌保护 | 引入 capture/selection/request 三层代次或等价取消令牌；只应用与当前图片、选区、设置版本匹配的结果。慢请求不能覆盖后一次识别 | P0 |
| C07 | 截图启动失败有用户反馈；隐藏配置中心后行为可恢复 | `open_screenshot_overlay` 同步采集并含 90ms sleep；部分失败只写 tracing；构造浮层使用 `expect`；主窗被释放后无完整返回上下文 | 采集与准备放后台，主线程只管窗口；展示失败原因与重试。保留进入前导航上下文，取消/失败后按既定策略恢复；普通失败不触发 panic | P1 |
| C08 | 多屏负坐标、混合 DPI 下选区/弹层/输出一致 | 已有 logical/physical 字段和缩放处理，但 `open_region_capture_bar` 将屏幕绝对坐标直接除 scale 并夹到正坐标，存在负坐标屏与工作区定位风险 | 统一坐标转换，使用所属屏幕工作区夹取；不能把所有屏幕都当从零开始。该项需真机验证，当前不宣称已复现所有 DPI 问题 | P1 |
| C09 | 长截图与 GIF 完成、编码、保存取消/失败可恢复；采集错误有反馈 | `RegionCaptureBarView` 的保存仍有先关窗后弹框/忽略写盘结果；GIF 编码前 take 掉全部帧，失败后没有把帧还回会话；捕获循环多处忽略采集失败 | 复用 C01/C02 输出状态机，编码失败保留帧，保存取消保留已编码结果；错误可重试而不是重新录制；长截图复制/保存/贴图也分别核对结果 | P0 |
| C10 | 旧区域录制可配置 5～15 FPS，300 帧暂停上限，采集帧宽度限制 720；独立边框与预览/完成流程 | 当前 FPS 固定 10、240 帧上限、采集原尺寸 RGBA 帧入内存；控制条实现与旧边框/预览流程不同 | 恢复可配置 FPS 与明确容量限制，按旧策略缩放采集帧以限制内存；保留开始/暂停/完成/取消/预览状态，补选区边框与控制条不入录制的真机验收。若主动调整上限需明确说明 | P1 |

### 4.1 输出应采用同一套完成语义

建议将输出结果拆成“主动作结果”和“历史附属结果”，而不是返回一个布尔值：

1. 编辑器提交当前文字与标注，冻结本次输出场景快照。
2. 如需保存，由用户选路径；取消回到编辑，场景保持。
3. 后台生成合成像素并执行主动作；同一动作忙碌期间禁止重复提交。
4. 主动作失败：保留场景、显示原因、允许重试。
5. 主动作成功：写入历史；历史失败显示“已完成输出，历史未保存”，不得让用户误以为主动作失败。
6. 按动作决定关闭浮层；需要离窗显示的结果交给常驻任务状态与下一次主窗口提示承接。

这部分应是服务和状态机，公共按钮只负责呈现状态，不能把保存顺序写死在某个按钮组件里。

## 5. 标注编辑器细节差异

| ID | 旧版细节 | 当前差异与证据 | 优雅的补齐方式 | 优先级 |
| --- | --- | --- | --- | --- |
| A01 | 草稿包含可编辑对象与原始底图，历史可再次编辑 | Core 有 `create_with_draft_and_base`、`draft`、`draft_base`；GPUI 输出仅 `history.create`，历史页无草稿编辑器接入；当前 Annotation 未序列化 | 将纯场景模型与版本迁移放 Core，GPUI Editor 渲染它。兼容旧 `ScreenshotDraftData` v2/v3，显式支持或说明不支持的对象，原 PNG 始终可打开 | P1 |
| A02 | 对象具有旋转、稳定 ID，支持框选多选、Shift 增减选择、复制对象、层级与方向键移动 | 当前 Annotation 只有形状/颜色/线宽/透明度等，单个 `selected_ann_id`；未见旋转字段、多选集合和对应层级/复制命令 | 以旧 `ScreenshotAnnotationEditor.tsx` 的 marquee、selectedIds、performDuplicate、performReorder 为清单补多选/变换/复制/层级。共享命令历史，批量操作一次撤销；不顺带扩成白板产品 | P1 |
| A03 | 手绘粗糙度、填充纹理、箭头端点、文字样式按配置渲染 | 当前模型缺少 roughness/seed/pressure 等旧字段；多个非 None 填充被统一实色处理；画笔只存坐标点 | 确定可复用的几何与样式模型；按样式逐项补实现。对暂不支持的旧值明确回退并保留原草稿，避免静默覆盖 | P1 |
| A04 | 实时预览与最终导出一致 | GPUI `paint_annotation_live` 与 CPU `rasterize_annotations_onto_crop` 两套实现；实时箭头主要消费 end_head，导出另有 start_head；圆角、文字、序号、模糊也有不同绘制路径 | 共享路径、布局、字体度量和样式解析，渲染后端保留适配层；对起止端点、圆角填充、中文换行、序号做小尺寸图像回归与真机对照 | P0 |
| A05 | 文字原位编辑、多行、输入法与画布快捷键互不干扰 | 当前原位弹层是固定宽度 Input，Enter 直接提交；键盘保护主要判断 `text_editor_pos`，没有统一覆盖其他输入框/弹层/组字状态 | 基于 Kit 的 Textarea/输入能力实现业务 InlineTextEditor；共享文字排版与导出度量。组字 Enter/Esc、选中文字 Ctrl+C、Shift+Enter 换行按旧版行为验收 | P1 |
| A06 | 取色包含原图与可见标注；点击锁点后保持，方向键每次移动 1 个原图像素 | 当前采样只读原始 BGRA；点击即复制 RGB，鼠标移动又清掉 `locked_picker_rgb`；没有锁点坐标与微调状态 | 自研 PixelInspector 业务组件：Following/Locked 状态、物理像素坐标、组合场景采样、边界禁用、继续取色。Kit 负责按钮/弹层/颜色输入，像素放大镜由画布绘制 | P1 |
| A07 | 颜色选择含任意色、透明/无填充、最近与收藏，沿配置事务保存 | Core palette API 仍在；浮层主要采用色块，未见完整 PaletteBrowser 和收藏/最近列表消费；不能因为设置页使用了 ColorPicker 就视为浮层已补齐 | 在 Kit ColorPicker 外封装 AnnotationColorControl；将“无填充”作为独立语义，最近/收藏由共享 PaletteStore 提供。实时拖色与最终保存分离 | P1 |
| A08 | 序号默认行为与浮动风格/配色/大小分工，撤销删除保持连续性 | 当前有平面/立体/像素、格式与递补；配色主要是 macaron 布尔语义，旧固定马卡龙颜色等细项需映射；序号预览、导出分别绘制 | 提取 NumberBadge 布局与样式解析；逐项核对轮换/固定色、1/9/10/99/100、非零选区原点、双击/拖动阈值，避免整项重写 | P1 |
| A09 | Esc、右键、拖动取消、工具切换遵循旧版既定优先级 | 当前 `handle_layered_cancel` 逐层取消文字/尺寸框/更多/对象/工具/选区；旧专项验收要求的部分 Esc 路径不同；未见完整失焦/指针取消回滚 | 以旧 HEAD 的 `useOverlayKeyboard`、`useSelectionDrag` 和对应测试逐项冻结行为，明确区分正在组字、正在拖动与普通编辑状态，建立输入优先级表后实施 | P1 |
| A10 | 工具设置滚轮即时变化、停止后合并保存；关闭前刷新最新值 | 当前有滚轮修改，主要在切工具/退出时持久化，写入错误多处忽略；与旧 250ms 合并反馈不同 | 建立编辑会话级 style draft 与尾部提交，失败保留未保存状态；撤销记录与配置保存分离，拖动一笔只产生一次有效历史操作 | P1 |
| A11 | 工具菜单顺序、更多入口、选区尺寸数值输入、标尺与辅助线可操作 | 已有顺序/可见性配置与尺寸比例弹层，但部分选项改成轮换按钮或固定档位；完整数值编辑与标尺仍需对照 | 用工具描述表驱动主栏、更多与设置；优先复用 Select/NumberInput/Popover。工具图标、提示和焦点统一，具体缺口在阶段一逐项截图验收 | P2 |

### 5.1 编辑器是业务组件，不是通用控件库的职责

Kit 不需要提供“截图标注编辑器”。合理边界是：Core 持有版本化场景、几何、历史命令和输出规则；GPUI 持有焦点、指针、工具面板、预览纹理；Native 负责截图和系统窗口能力。只把模型与几何下沉，不把 GPUI 的 Entity、Window 或 Direct2D 对象传进领域状态。

建议逐步从现有 `screenshot_overlay.rs` 拆出 SelectionController、AnnotationEditor、ToolOptions、PixelInspector、OcrTranslationLayer；保留现有可工作的路径，每次先迁一个职责并做行为对照。无需一次重写近四千行浮层。

### 5.2 草稿迁移的难点

旧草稿 v2 使用内嵌底图，v3 将底图另存 `base.png`；对象含 rotation、seed 等当前模型没有的字段。只把新 Annotation 加上 Serialize 无法兼容旧草稿。建议先写旧格式适配器并保留原始字节，再转换成新场景；不支持的样式给予说明与预览回退。对外输出仍只导出合成像素，避免把原始底图和遮挡前内容带到分享文件中。

## 6. OCR 与翻译差异

| ID | 已有能力 | 当前缺口或风险 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| O01 | 离线识别、OCR 文本、块坐标、结果 Sheet、部分块点击复制 | 当前块交互主要按块复制；旧版文字选择、悬停行为、Markdown 整理和贴图选字未完整接回 | 先补文本/块选择与复制结果反馈，再按旧版文本布局恢复选字。普通选择与画布拖动有确定优先级 | P1 |
| O02 | 多服务商、凭据配置、服务测试、术语表已有迁移 | 测试成功后 `update_translation_settings` 的结果被忽略，仍提示“已自动保存”；测试期间草稿变化可能使迟到结果保存旧内容 | 测试草稿快照与版本绑定；分别显示“测试通过”和“保存成功”。写盘失败保留输入并允许只重试保存 | P0 |
| O03 | 按块翻译与原位译文已有基本实现 | 当前块背景采样、字号与覆盖布局较简化；旧版段落合并、文本过滤、字体校准、语言布局等前端算法未完整迁回 | 从旧 translationParagraphs/TextLayout/FontCalibration 等纯函数提取规则，先做固定样例再接 UI；长译文不裁切，空格/换行/原文透视一致 | P1 |
| O04 | 模型不可用时有局部状态提示 | 初始化失败主要日志化；快捷 OCR 与结果复制还存在忽略写入错误；某些请求重复启动缺少状态隔离 | 提供可诊断服务状态，重试初始化与识别分开；模型缺失不影响截图基础输出；复制失败不能标为已复制 | P1 |
| O05 | 翻译已经按既有配置调用外部服务 | 新任务状态应与配置变更、取消、关闭视图一致；不可因补 UI 增加默认云处理 | 网络仅用于用户既有翻译/更新入口。截图、OCR、草稿仍本地处理；取消后的网络结果不覆盖新任务 | P1 |
| Q01 | 旧截图二维码结果提供多结果展示、逐项复制与链接操作 | 当前浮层 `action_qr` 主要把所有内容拼接复制并在 status 显示，只保留首个链接，剪贴板失败仍可能提示成功；历史二维码 Sheet 已有可复用基础 | 整理共享 QrResultPanel，浮层与历史用同一结果模型；多结果可逐项查看/复制，复制真实成功后提示，失败保留结果可重试。并入 C01 的输出结果契约 | P1 |

O03 的“长译文不裁切”指用户可完整获得译文，不承诺任意长文本都能完整塞进原块。原位输出建议依次采用原宽换行、选区内有限扩高、约定最小字号内缩字；仍超出时明确提示并在详情保留全文，禁止静默截断。原位块不得超出选区导出边界；遮盖邻近原文的允许范围与最小字号在阶段 0 以旧版固定样例确认。

旧版对照：`src/screenshots/screenshot/hooks/useOcr.ts`、`useScreenshotTranslation.ts`、`usePinOcr.tsx`，以及 `translationParagraphs.ts`、`translationTextLayout.ts`、`translationFontCalibration.ts`、`ocrToMarkdown.ts`。

## 7. 历史页与大图预览差异

| ID | 旧版行为 | 当前差异与证据 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| H01 | 自定义起止日期、单边日期、日期清除，组合收藏筛选；当日收藏优先与列数设置 | 当前只有全部/今天/近 7 天/近 30 天、最新/最早；未见完整浏览偏好持久化 | 复用 Kit DatePicker 并补单边日期语义，恢复排序与列数偏好。反向范围提示且不保存；重开保持；按本地自然日包含边界 | P1 |
| H02 | 历史可访问全部保留记录，缩略图失败有明确反馈 | 当前只预解码前 36 张、渲染前 48 张，无继续加载路径；缓存超过 96 直接清空 | 使用分页或虚拟网格，缩略图按可见范围后台读取，LRU 控制内存；第 49 张及后续可访问，图片失败可重试 | P1 |
| H03 | 预览遵循打开时的筛选/排序会话，首尾不循环 | 当前 `HistoryPreviewView::new` 重新读取全部历史；`step_index` 用 rem_euclid 循环；打开参数只有 id | 打开命令携带不可变 ID 序列与当前位置；首尾禁用；切页筛选不改变已打开会话。收藏筛选中下一张仍是该筛选结果 | P1 |
| H04 | 大图适应、原始比例、鼠标锚点缩放、拖动平移、全屏和分层 Escape | 当前有缩放和滚动容器，但未见完整拖动/锚点缩放/F11；快捷键没有完整修饰键、重复按键和输入焦点保护 | 实现可复用 ImageViewport，GPUI 负责交互，纯几何可测试。图片不跳动，输入框方向键不切图；Esc 先退全屏再关闭 | P1 |
| H05 | 加载错误可重试，切换失败保留当前图，快速切图隔离旧请求 | 当前 `load_current` 同步读取/解码并先清空图像，失败只有 status；主线程可能被大图阻塞 | 后台解码并带请求代次，成功后替换纹理，保留旧图与错误/重试；关闭视图及时释放。损坏一张不阻止切其他图 | P1 |
| H06 | 编辑草稿、单条删除确认、操作 busy 与独立失败反馈 | 草稿见 A01；当前历史单条删除直接执行，部分复制/保存路径缺少结果确认 | 为破坏性动作复用统一确认框，为每条记录保存独立动作状态。删除失败保留记录；重复点击不重复执行 | P1 |

时间范围处理应使用本地日期边界，不把“今天”与“最近 24 小时”混同；历史显示格式与数据查询条件分开。当前日期辅助函数使用当前时区偏移处理旧时间，也需覆盖系统时区变化及夏令时地区的边界。

## 8. 剪贴板与快速粘贴差异

| ID | 旧版行为 | 当前差异与证据 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| B01 | 快速粘贴键盘选中项始终滚动到可见区域 | 当前查询 30 条但只 `take(12)` 渲染；上下键按 30 条循环，Enter 可能粘贴用户看不到的条目 | 列表数据、选择与虚拟滚动共用同一模型。连续按 ↓ 超过 12 次仍看得见选中行，Enter 与高亮内容一致 | P0 |
| B02 | 初始加载、错误重试、busy、自动粘贴失败后的手动指引 | 当前查询失败变空列表；`paste_item` 忽略复制失败，立即关闭，再忽略发送 Ctrl+V 失败 | 分两步提交：复制失败保留弹窗并提示；复制成功但前台恢复/注入失败提示手动 Ctrl+V，保留正确内容；禁止重复提交 | P0 |
| B03 | 输入自动聚焦、失焦关闭、再次唤起刷新、输入法保护 | 当前没有完整焦点初始化与失焦订阅，热键对已有弹窗直接关闭；键盘处理未显式保护组字 | 采用 Kit List/Input 和动作绑定；确定再次触发语义并对照旧版。中文选词 Enter 不误粘贴，Esc/点击外部按既定规则关闭 | P1 |
| B04 | 剪贴板页筛选、卡片/紧凑列表、内容预览、收藏与清理 | 主要能力已迁移，详情 Sheet 还提供代码高亮；差异主要是读取错误被隐藏、布局偏好重建、图片只预取前 40 条，查询固定 120 | 保留现有详情实现，补后台查询状态、明确记录上限与继续加载方式、持久化布局偏好和按需缩略图 | P1 |
| B05 | 设置保存与快捷键注册有真实状态反馈 | 部分数值订阅直接每次 Change 写盘且丢弃错误；快捷键保存成功不等于注册成功 | 数值允许临时空值，Blur/Enter 或合并提交；校验不通过显示字段错误；注册失败回滚/保留旧绑定并展示冲突 | P1 |

快速粘贴最难的部分是目标窗口与剪贴板提交顺序。不能只修列表外观：弹窗释放焦点、目标 HWND 失效、权限不匹配、SendInput 失败都必须返回可读结果。当前 `shell::paste_into_window` 还忽略系统调用结果并始终返回 Ok，因此只在 UI 外层增加 match 无法解决。系统调用留 Native，结果状态留进程级业务控制器，列表组件只负责展示和选择。

## 9. 原生贴图、分组、任务栏挂件与按键展示差异

### 9.1 贴图与分组

| ID | 旧版行为 | 当前差异与证据 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| P01 | 位置、尺寸、透明度、锁定、打开状态持久化；退出重进恢复 | 当前 PinManager 保存于线程内 HashMap，关闭归档为 VecDeque；未见 PNG/manifest 恢复链路消费 `restore_pins` 等设置 | 恢复稳定 PinId 与磁盘持久化，状态更新合并写盘，关闭/退出刷最新值；坏图逐项跳过并汇总，可重试；重启仍恢复有效贴图 | P0 |
| P02 | HEAD 原生贴图双击折叠/恢复，中键关闭；锁定阻止缩放/折叠，拖动与 OCR 选字有优先级 | 当前双击折叠本身与 HEAD 一致，不能算回归；当前缺少旧中键关闭路径，滚轮和折叠没有完整 locked 保护；旧操作提示/键盘入口也需逐项迁回 | 保持 HEAD 双击/中键语义，补锁定保护、输入优先级和旧快捷操作。轻点拖动阈值作为可选体验改进单独确认，不宣称旧 HEAD 已有 3px 阈值 | P1 |
| P03 | 贴图支持 OCR 选字，Alt 拖动强制移动，复制/保存错误不遮整图 | 当前 OCR 是识别后整段复制；复制成功提示早于真正写剪贴板，返回值又忽略 | 分离 OCR 结果层与移动手势；复制成功提示只在系统写入完成后显示；加载/无文字/失败/重试均可见 | P1 |
| P04 | 分组显示成员数、归组、分组显隐与关闭、删除确认 | 当前主页面只有创建/删除色签；Core 已有成员存储，但 Native Pin 缺少完整稳定 ID 和分组操作接入 | 优先 P01 的 PinId，再接 assign/show/hide/close group 与成员数；删除组确认且不误删 PNG；已关闭成员有明确处理策略 | P1 |
| P05 | 恢复最近关闭贴图保留完整状态，屏幕布局变化后仍可见 | 当前 ArchivedPin 主要保留 rgba/尺寸/x/y，恢复会遗漏缩放/透明度/锁定等；屏幕变化恢复需确认 | 用同一 PinSnapshot 贯通运行、归档与持久化；恢复时按工作区夹取。改透明度后立即关闭再恢复应保持最后值 | P1 |

### 9.2 挂件与按键展示

| ID | 已迁移主要能力 | 差异与计划 | 优先级 |
| --- | --- | --- | --- |
| N01 | 挂件指标、顺序、配对、布局数值、网卡、预设与实时预览 | 旧预设同名覆盖需确认，满 8 个应阻止新增；当前精确同名静默覆盖，满 8 个删除最早项，删除也无确认。恢复明确限制和确认，不静默丢预设 | P1 |
| N02 | 挂件布局与预览已经有实现 | 预览是 GPUI 绘制，实际挂件是 D2D；字体与度量不同。共享布局测量输入/结果与格式化规则，避免以预览截图证明任务栏实际效果 | P1 |
| N03 | 原生托盘 noactivate、120ms 保护、临时钩子关闭；挂件顶层定位与 TaskbarCreated 自愈 | 保留现有约束。真机补验 Explorer 重启、全屏避让、任务栏自动隐藏、多屏切换、菜单键盘导航和关闭；不能改成 GPUI 常驻窗或 SetParent | P1 |
| N04 | 按键类别、鼠标点击/高亮、锁定键、字号/缩放/透明度设置 | 页面字号允许 16～48，Native HUD 绘制 clamp 到 14～32，33～48 实际不继续增大；修成唯一范围定义。持久化失败需显示，滑动预览与落盘分开 | P1 |
| N05 | 主窗字体选择和部分字体事件已存在 | Native 挂件/HUD/托盘仍硬编码字体，无法满足旧“全窗口统一 UI 字体”。接同一 UiAppearanceSnapshot，字体改变重测尺寸；标注字体单独保持 | P1 |

## 10. 按键映射、全局设置、仪表盘与发布差异

### 10.1 按键映射

| ID | 旧版行为 | 当前差异与计划 | 优先级 |
| --- | --- | --- | --- |
| K01 | 源/目标键分组与搜索；排除新建字符/数字，源不可选 Disabled，旧字符规则只回显 | 当前两个 Select 使用相同的全量支持键。恢复旧 `mappingKeyOptions` 的业务过滤与分组，不删除底层字符键兼容；错误应在字段旁提示 | P1 |
| K02 | 保存草稿、待写入、外部映射、等待重启、读取失败各有明确状态 | 当前主要依据 enabled/pending_write/restart 文案，未完整呈现 `MappingStatus.error/state/legacy.parse_error`，读取失败还可回落为默认状态。完整显示状态；不能把草稿总开关解释成已改变 Windows 当前按键行为 | P0 |
| K03 | 写入前确认替换范围，管理员操作异步进行；失败保持草稿并能重试 | 当前 GPUI 按钮直接调用 blocking 管理员函数，未呈现完整 busy 状态，显式写入确认也不齐。移后台执行，展示待写入快照；UAC 取消不改变草稿/注册表状态 | P1 |
| K04 | 清空草稿需确认，遗留区折叠/重试，编辑失败保留输入；旧单条规则删除直接保存草稿 | 当前缺少部分更多/清空入口；对话框用列表快照和下标编辑。恢复清空确认与入口，使用稳定规则 ID 防止旧快照覆盖新列表；保留现有 on_ok 失败不关闭行为。单条删除是否增加确认是可选产品改进，不计入旧版缺口 | P1 |

本计划继续采用旧 HEAD 的“编辑草稿→显式管理员写入→重启 Windows 生效”。Core 中保留的 `key_mapping_runtime/engine.rs` 不表示当前需要重新启用低级映射钩子。

### 10.2 设置、重置与诊断

| ID | 旧版行为 | 当前差异 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| S01 | 设置持久化失败不覆盖最近成功状态，所有入口服从事务/重置保护 | 当前主题、截图偏好、HUD 等多处先改内存后 persist，忽略错误；直接写配置还绕过 `lock_mutation` | 统一命令入口：校验→写盘→发布或预览/提交分离。失败保留草稿，旧成功值可重读 | P0 |
| S02 | 显式恢复默认清凭据、关闭自启、协调后台功能并重启；保留历史、收藏与系统映射恢复资料 | 当前直接 `AppConfig::default()` 替换整体状态再写盘，只发部分事件；可能清掉 scancode 备份字段，不处理独立剪贴板策略/自启/控件重同步，也没有重启阶段 | 先定义重置保留清单与跨存储事务；复用 reset_pending/admin guard，保留 scancode_map_backup 等恢复资料。重置失败不改变成功配置，重启失败仅重试重启 | P0 |
| S03 | 系统字体枚举、中文名搜索、刷新、未安装字体提示与跨窗同步 | 当前使用固定 FONT_PRESETS，非本机完整枚举，搜索也未开启 | 恢复 DirectWrite 本机枚举服务，使用 Kit 可搜索 Select，异步加载/刷新/回退；失败可重试，不下载安装字体 | P1 |
| S04 | 诊断导出对配置与日志均脱敏 | 当前 JSON 配置使用白名单，但 `recent_logs` 原样附带；“不含截图/OCR/API 密钥”的说明尚缺完整日志脱敏证据 | 明确日志字段策略与脱敏路径，脱敏后导出，附脱敏统计；不要只依赖配置未含密钥就宣称整个文件安全 | P1 |

### 10.3 仪表盘与遥测

| ID | 旧版行为 | 当前差异 | 修改计划与完成条件 | 优先级 |
| --- | --- | --- | --- | --- |
| D01 | 本地分钟归档跨重启保留，按时间轴显示停机断点，缺失值与零不同 | 当前 minute_archive 只在内存；SysStatusPayload 没有样本时间戳，展示切片丢掉 bucket，图形按索引取点；分钟聚合改为峰值，与旧末样本语义不同 | 建立带时间戳/可空指标的记录与归档服务，明确聚合策略；时间断点不连线，网卡离线/CPU 无值不画成零；小时/天范围重开可读 | P1 |
| D02 | 新鲜度、离线、读取失败与日志错误有可读反馈 | 当前日志读取失败转空字符串；部分值用默认值展示；页面 render 同步读日志且随采样事件重绘 | 复用数据状态组件；日志后台读取并按页面活动控制频率。错误与空日志分开，采样事件不触发所有页面磁盘读取 | P1 |

仪表盘旧版以 HEAD 的精简指标与本机日志为准；不将较早文档的最近三张截图、温度、进程榜单或电池卡片误列为必须恢复。按应用映射、进程榜单、测距等 `feature-opportunities.md` 候选也不属于本次等价补齐。

### 10.4 更新与交付链路

| ID | 旧版行为 | 当前差异与计划 | 优先级 |
| --- | --- | --- | --- |
| R01 | 检查→用户确认→下载进度→校验→安装→重启，分阶段错误/重试，离页继续 | 当前 UI 只提示发现版本；Native 有检查与签名函数，未见下载/校验/启动安装器闭环调用。建立进程级 UpdateController，窗口仅订阅状态；安装动作仍由用户明确确认 | P0 |
| R02 | 检查更新正确判断版本、平台和签名格式 | 当前只判断字符串是否相等，旧版本也可被标成新版本；签名函数存在不代表验证兼容旧清单。用受控样本核对版本排序、x64 资产、旧 latest.json 签名封装与公钥格式；失败不得进入安装 | P0 |
| R03 | 发行版本由既有流水线生成，安装包包含模型/运行库/图标并可覆盖升级 | 当前 checks 已改 Rust，但 release.yml 仍有 pnpm install、src-tauri 缓存、tauri-action；同步版本等脚本仍需审计。设计纯 Rust 构建/资源装配/安装包/签名/清单验证替代路径 | P0 |
| R04 | 升级保留 AppData、历史/收藏/凭据与自启，安装器退出/卸载语义明确 | 路径兼容基础已保留，不能因此认为升级整体通过。对照安装 hooks、卸载选项、自启路径、OCR DLL/模型路径、旧进程退出和旧版更新到新版入口 | P1 |

R03 的打包和安装验证交由用户明确安排的发布验收或 CI；本计划不在本机运行全量构建、安装、发布或系统配置更改。

## 11. Kit 组件复用与自研决策

### 11.1 先确认组件已有，再决定自研

项目使用 `gpui-kit = 0.13.0`，本机已缓存对应 `gpui-component-0.13.0` 源码。其模块导出包含 Input/NumberInput、Textarea/Editor、Select、ColorPicker、DatePicker、List/VirtualList、Table、Form/Field、Dialog、Sheet、Popover、Tooltip、Alert、Notification、Empty、Skeleton、Progress、Resizable 等。日期源码还存在 `DatePickerState::range`。

这些证据说明基础能力已经存在；不表示它们天然满足所有业务语义。例如日期范围控件还需验证单边日期，颜色控件还需业务层“无填充”，虚拟列表还需选中项滚动，表单布局也不自动提供项目配置事务。

Context7 未提供精确 0.13.0 文档，返回的是当前文档；本计划以本机 0.13.0 源码确认组件存在，实施时仍须核对具体 API。在线 [NumberInput 文档](https://github.com/longbridge/gpui-kit/blob/main/website/component/number-input.md) 与 [ColorPicker 文档](https://github.com/longbridge/gpui-kit/blob/main/website/component/color-picker.md) 可辅助理解用途，不作为锁定版本全部行为已验证的依据。

| 原 Ant Design 用途 | 建议替代 | 是否自研 |
| --- | --- | --- |
| Button/Switch/Input/InputNumber/Slider | Kit 原组件 + 项目 token/尺寸规范 | 不重写基础控件 |
| Select 与搜索/分组选项 | Kit Select/SearchableList + 项目选项模型 | 封装业务选项、禁用旧值回显与搜索，不自画整个下拉列表 |
| Form.Item 的标题、说明、错误、保存状态 | Kit Form/Field + SettingField | 薄封装布局与验证结果；事务在服务层 |
| Modal/Drawer/Popconfirm | Kit Dialog/Sheet + 已有 confirm_danger | 统一业务确认内容、busy、焦点恢复；不另起弹层系统 |
| Alert/Empty/Spin/Skeleton/notification | Kit 对应组件 + AsyncContent/OperationFeedback | 统一状态表达，不重复造动画与提示容器 |
| Table/历史列表 | Kit Table、List 或虚拟行网格 | 小规模键位规则可以继续普通行布局；只有长列表才引入虚拟化 |
| DatePicker.RangePicker | Kit DatePicker range + 日期边界适配 | 先用现有组件；若不支持单边日期，组合两个 DatePicker 形成薄 DateRangeField |
| ColorPicker | Kit ColorPicker + AnnotationColorControl | 复用选色平面，补无填充/最近/收藏与提交语义 |
| 截图编辑器/像素放大镜/大图视口 | 项目画布与业务 Entity | 需要自研，组件库不承担截图领域逻辑 |
| 任务栏挂件/托盘卡片/贴图/HUD | 现有 Win32 + D2D | 继续原生；不套 GPUI 控件库 |

### 11.2 建议新增或整理的公共单元

第一批只做实际复用的薄层，先放在 `dock-mapper-gpui/src/components/`；不急于新增 workspace crate，不建立脱离产品的“万能组件库”。

| 公共单元 | 复用场景 | 对外职责与必要状态 | 建议时机 |
| --- | --- | --- | --- |
| SettingField / SettingsSection | 截图、挂件、全局、剪贴板 | 标签、说明、控件、字段错误、未保存/保存中/失败重试、窄宽布局；整理已有 setting_row/section_card | 阶段一 |
| AsyncContent / OperationFeedback | 历史、日志、字体、OCR、剪贴板 | 首次加载/空/错误重试；刷新失败保留上次数据；主动作与附属警告分离 | 阶段一 |
| ConfirmAction | 删除历史、分组、预设、清空、重置 | 扩展已有 confirm_danger；执行中禁重复、失败保留确认或草稿、完成后恢复焦点 | 阶段一 |
| SearchableChoice / KeyChoice | 映射、字体、翻译服务、快捷键 | 整理 SelectOption；支持分组、搜索提示、非法源键排除、旧值只读回显；服务结果与显示独立 | 阶段二 |
| HistoryCollection / SelectableList 适配 | 快速粘贴、历史、剪贴板 | 稳定 ID、选中与可见范围、加载更多/虚拟化、键盘导航；不强行把卡片和所有表格统一成一套布局 | 阶段二 |
| ImageViewport | 历史大图、剪贴板图片详情 | fit/原始比例、锚点缩放、平移、边界夹取、尺寸与加载状态；不包含 OCR 或磁盘读写 | 阶段二 |
| AnnotationColorControl / PaletteStore | 截图各工具、取色与颜色配置 | 任意色、透明语义、最近/收藏；预览与最终提交分离，持久化失败可重试 | 阶段三 |
| FloatingToolPanel / PixelInspector | 截图工具栏、尺寸面板、取色 | 屏内定位、翻转/夹取、焦点和输入边界；PixelInspector 独立像素业务状态，不让公共面板知道整个截图会话 | 阶段三 |

与之配套的 ConfigService、UiPreferencesStore、CaptureOutputService、PinRepository、UpdateController 属于业务服务，不称为 UI 组件。共享状态不应该通过组件回调的多层闭包在所有页面间传递。

### 11.3 何时才值得自研基础能力

依次采用：现成 Kit 组件→主题/参数→薄封装→Kit 扩展点→最小自研。只有明确无法满足旧版的关键交互，且有可复现样例，才进入最后一步。

自研前至少写清：两个以上复用场景或不可替代的核心场景；输入/输出与事件；焦点和 IME 行为；键盘/鼠标取消；空/忙/错状态；DPI 和主题；维护人及升级替代路径。Kit 的通用缺陷可向上游提交最小修复；若必须临时 patch，固定版本并记录删除条件，不在本地 registry 手改源码。

不建议自研：通用文本输入引擎、中文输入法支持、整套下拉/弹层框架、通用表格、GPU 渲染器。应自研：截图场景/命中/变换、取色锁点、跨屏定位规则、输出事务和贴图持久化等项目能力。

## 12. 实现难点与架构处理

### 12.1 配置一致性比原子 JSON 更大

目前 JSON 落盘已有原子性，但 UI 多处“先修改内存再保存”。这仍可能导致磁盘失败后挂件和面板已变、重开又恢复旧值，重置期间还可能被旧任务覆盖。

计划为所有配置写入提供同一服务入口，沿用 `AppState::lock_mutation` 与 reset/admin 保护，按字段更新最新配置，避免把页面渲染时克隆的整个配置写回。普通选项先成功提交再发布事件；拖动类允许预览，但要显式区分 Preview 和 Committed，失败可回退/重试。配置成功后更新控件绑定值，不能只发 notify。

### 12.2 多窗口与异步任务生命周期

关闭主窗口释放 GPU 是合理方向，所以不能把导航偏好、更新下载、贴图恢复结果都藏在 MainShell 中。长任务与持久化偏好放进程级服务，视图仅订阅快照；截图内临时场景、悬停和拖动留会话内。

EventBus 的遥测高频消息与用户命令共享 broadcast。`Lagged` 不能静默造成关键命令丢失或配置订阅任务退出；可对遥测采用最新快照覆盖，对关键窗口命令用可靠队列/确认，对配置消费者在滞后后重新读取全量状态。先修最关键消费者，无需一次引入复杂消息框架。

### 12.3 统一坐标与文字度量

明确区分虚拟桌面物理坐标、屏幕逻辑坐标、截图局部物理坐标、选区局部坐标和控件坐标。转换应集中并带明确类型或命名，不允许散落 `x / scale`。1 个原图像素的移动不能用固定逻辑下限替代；当前 `(1.0 / scale).max(0.5)` 在更高缩放下也需核对。

文字、序号与译文必须共享字体解析、行宽、换行、baseline 与 DPI 规则。GPUI 与 DirectWrite/像素导出可保留不同后端，但使用相同布局结果；靠分别调常量很难保持稳定。

### 12.4 渲染与性能

当前某些 render 读取数据库、日志、缩略图或创建内容控件；鼠标移动还会克隆场景与预览数据。计划将 I/O、解码、导出移后台，结果按代次回送；缩略图按可见范围加载并使用有上限的缓存；将遥测更新与其他页面分离。

保留原始 BGRA 与 RenderImage 的共享所有权，避免反复 PNG 编解码；是否进一步减少复制要通过采样决定。现有 BMP 转纹理仍有显式内存复制，不能将“零 PNG 中转”等同于端到端零拷贝。先保证正确和可取消，再做可测的优化。

### 12.5 安装与更新是一条跨版本协议

更新器 UI、清单版本/平台规则、签名验证、安装器参数、资源布局、版本注入与 CI 要一起设计。仅换掉 tauri-action 或调用签名函数都不构成可发布迁移。先用本地受控清单与已知签名样本验证，再由 CI 生成候选安装包；最后安排旧版到新版覆盖升级验收。

## 13. 分阶段执行计划

下面以依赖和可验收交付物划分，不把人日估算当作承诺。最不确定的是旧草稿兼容、混合 DPI、文字输出一致性和安装更新协议，应尽早做小样例验证。

| 阶段 | 工作包 | 前置依赖 | 交付物与退出条件 |
| --- | --- | --- | --- |
| 0 基线冻结 | 固定旧提交与重构提交/工作区快照；逐页记录普通/空/错/窄屏/重开行为；清理历史文档冲突清单 | 无 | 每个差异 ID 有状态、对应文件与最短验收；候选功能与旧版等价项分开 |
| 1 修正确性 | C01/C02/C06/C09、B01/B02、W01/W05、S01/S02、O02；O04/Q01 的真实复制结果处理、O05 的任务代次保护、K02；建立配置提交、输出结果和异步反馈薄层；A04/P01 先落实保护措施与最小验证 | 阶段 0 | 失败不丢场景、不报假成功；旧配置恢复资料不被重置清掉；关键入口正确到达；公共状态模式可复用。交付临时数据根目录与最小故障注入验收入口；P0 未完整解决时保持明确阻断状态，不宣称等价完成 |
| 2 补日常闭环 | W02/W03/W04、B03～B05、H01～H06、K01/K03/K04、S03/S04、D01/D02；ImageViewport 与长列表接入 | 配置与操作状态服务 | 关窗重开不丢偏好；历史与快速粘贴的可见、选择、实际内容一致；预览遵循会话与边界；诊断导出通过配置与日志的脱敏样例验证 |
| 3 截图专业细节 | C03～C10 尚未完成部分、A01～A11、O01/O03/O04/O05、Q01 完整结果面板；共享坐标/排版/渲染几何，接回草稿编辑 | 阶段 1；草稿模型早期小样例 | 旧草稿可安全打开；取色锁点、文字输入、箭头端点、输出装饰与预览一致；慢任务不覆盖新选区 |
| 4 原生常驻闭环 | P01～P05、N01～N05；PinId、持久化、分组、字体与挂件/HUD一致性 | P01 先于分组；公共配置服务 | 重启恢复贴图完整状态；分组操作影响正确窗口；锁定/拖动/双击按旧行为；字体和字号实际生效 |
| 5 视觉与交付 | R01～R04、W06/W07、A11/N02 视觉收敛；安装包资源与跨版本更新 | R 协议设计可在阶段 1 后提前进行 | Rust 检查通过、真机路径记录、受控候选安装/升级通过，发布脚本不再调用已删除前端链路 |

阶段编号表示依赖，不覆盖优先级。A04 的预览/输出一致性与 P01 的贴图持久化若需后续结构调整才能完整修复，阶段一先给出最小正确路径和明显限制，仍然作为替代旧版的 P0 阻断；不能因为阶段二有易做的 P1 就将它们视为已关闭。R01～R03 是发布门禁，应在阶段一后立即做协议样例与 CI 迁移设计，最终交付阶段才完成受控安装验收。

允许独立工作包在已有边界稳定后交错实施；不要等视觉细节全部完成才发现无法打包。每批修改应只覆盖一个可观察行为或一个共享机制，并写明“代码完成/单测通过/真机待验”，不再笼统写“1:1 完成”。

建议第一批具体范围：统一配置成功/失败语义、修复截图复制/保存生命周期、修复快速粘贴不可见选择、修复已有窗口的历史导航。自研组件从 SettingField、AsyncContent 和已有确认框整理开始，不先做通用表格或复杂设计系统。

## 14. 验收方案与本轮验证边界

### 14.1 后续代码修改的快速验证

遵循当前纯 Rust 项目规则，在仓库根目录执行：

```powershell
cargo check --workspace
cargo test --workspace -- --skip model
```

当前没有 Node 前端与 `package.json`，不恢复 `pnpm typecheck` 或前端构建只为满足过时流程。不执行 `pnpm build`、全量生产构建、模型初始化或格式检查命令。新写的模型测试必须 `#[ignore]`。

纯状态/坐标/版本迁移/输出顺序适合快速单元测试；PNG 回归只使用小尺寸固定图，OCR/翻译异步竞争使用可控替身，不实际加载模型或联网。复用现有 Rust 测试设施，不为了迁移补齐新增重型测试框架。

阶段一同时交付验收支撑：AppContext/存储服务可显式传入临时数据根目录，剪贴板、写文件、历史、翻译等边界提供最小测试替身；交互候选提供仅限开发/验收的故障选择入口和启动说明，默认关闭且不进入正式用户流程。现有程序尚无这些完整入口，不能把下表的“注入失败”当作今天已可直接执行的步骤。验收不得通过临时修改 APPDATA、系统环境变量或真实目录权限实现隔离。

### 14.2 Windows 11 最短人工路径

| 路径 | 操作与期望 |
| --- | --- |
| 窗口与导航 | 主窗停留全局设置→托盘进入截图历史→确认命中历史子页；关闭到托盘后再次触发；再从程序图标启动一次，能唤起已有实例 |
| 输出失败与取消 | 框选并写字→保存对话框取消，场景仍在且无本次历史；用测试注入模拟剪贴板/写盘失败，保留场景且可重试；输出成功、历史失败时只报附属警告 |
| 快速粘贴 | 准备至少 30 条记录→连续下移 15 次，高亮始终可见→Enter 粘贴对应内容；中文组字 Enter 不提交；目标关闭/权限失败显示手动粘贴指引 |
| 历史与预览 | 准备超过 48 条及跨日收藏记录→设置自定义日期/排序→打开中间一张，前后仅在该会话中移动且不循环；损坏一张仍可切换/重试；重开偏好保留 |
| 截图细节 | 非原点区域画双端箭头、中文多行文字、序号和马赛克→移动/缩放/撤销→取色锁点并微调→复制/保存/贴图对照；原图上无工具栏/遮罩，输出样式一致 |
| 识别结果 | 多二维码逐项复制、无二维码、复制失败后重试；长译文超过原块时遵守溢出策略，详情全文可读，导出不越选区；迟到识别不覆盖新选区 |
| GIF 与长截图 | 录制/拼接→暂停→完成→取消保存，结果仍可再次保存；注入编码/写盘失败后重试，原帧/合成结果仍在；达到容量上限明确暂停；边框/控制条不进入输出 |
| 贴图恢复 | 改位置/缩放/透明度/锁定→关闭恢复→退出重进→状态保持；一张损坏不阻止后续恢复；分组显隐/关闭只影响对应成员 |
| 配置与重置 | 修改主题/字体/热键/翻译与自启→普通重启保留；恢复默认先取消再确认，保留历史/收藏与系统映射备份；注入写盘失败可重试，后台控件不显示假成功 |
| 挂件与 HUD | 字号从 32 调到 48，实际显示与配置一致；预设覆盖/满额/删除有明确结果；跟随系统主题与换字体覆盖主窗、托盘、挂件和 HUD |
| 系统环境 | 100%/150%/200% 及混合 DPI、左侧负坐标副屏、全屏/任务栏自动隐藏、Explorer 重启；选区与浮层不偏移，挂件自愈且不抢焦点 |
| 更新安装 | 在受控候选版本检查更新→明确确认下载→验证进度/签名失败/重试→安装并重进；旧版覆盖升级数据保留。此路径单独安排，不自动安装当前机器 |

不通过修改用户真实注册表、启动项或真实数据权限来制造失败；使用测试替身、临时数据目录与受控候选环境。真实 ScancodeMap 写入/UAC/重启另按用户授权验收。

### 14.3 本轮实际完成的检查

- 只读核对旧版 Git 源码、当前 Rust 源码、项目规则、已有验收文档、发布工作流，以及本机锁定版本 Kit 源码；查询旧图谱作为定位线索。
- 创建本计划文档；没有修改应用代码、依赖、配置或工作流，没有恢复被删除的旧前端。
- 文档变更不运行 Cargo 检查、单测或生产构建；这些命令不能证明规划内容正确，且本轮没有代码修改。
- **未做交互验证**，未执行 OCR 模型初始化、发布、安装器、自启设置、注册表写入或应用数据迁移。上面的交互路径是待执行条件。

## 附录 A 关键证据索引

以下路径与函数对应本次快照。后续行号会变化，定位优先使用符号；旧版文件已从工作区移除，应使用第 1 节固定提交读取。

| 证据组 | 当前实现 | 旧版主要对照 |
| --- | --- | --- |
| 窗口导航/生命周期 | [main.rs](../crates/dock-mapper-gpui/src/main.rs)：open_or_focus_main、toggle_quick_paste、命令分发；[app_shell.rs](../crates/dock-mapper-gpui/src/app_shell.rs)：MainShell::new、render | `src/App.tsx`、`src/main-shell.tsx`、navigationPreferences/sidebarPreferences/workspaceScroll |
| 快速粘贴 | [quick_paste.rs](../crates/dock-mapper-gpui/src/windows/quick_paste.rs)：paste_item、render；[shell.rs](../crates/dock-mapper-native-win/src/shell.rs)：paste_into_window | `src/quick-paste-entry.tsx`、quickPasteNavigation.ts |
| 截图输出/取色/异步 | [screenshot_overlay.rs](../crates/dock-mapper-gpui/src/windows/screenshot_overlay.rs)：action_copy/action_save、sample_rgb_phys、action_ocr/action_translate_ocr、handle_layered_cancel | `ScreenshotOverlay.tsx`、useCommittedImageAction/useOverlayKeyboard/useSelectionDrag、pickerState/Geometry、outputDecoration、saveAndCopyPath |
| 标注模型与输出 | [annotations.rs](../crates/dock-mapper-gpui/src/windows/annotations.rs)：Annotation/AnnotationShape、AnnotationStack、rasterize_annotations_onto_crop | `engine/annotationModel.ts`、annotationRenderer.ts、annotationGeometry.ts、annotationHistory.ts、InlineTextEditor.tsx |
| 历史与草稿 | [screenshot.rs](../crates/dock-mapper-gpui/src/pages/screenshot.rs)：render_shot_history；[history_preview.rs](../crates/dock-mapper-gpui/src/windows/history_preview.rs)；[history.rs](../crates/dock-mapper-core/src/history.rs) | `src/components/ScreenshotHistory.tsx`、ScreenshotDraftEditor.tsx、screenshotHistoryView/historyDateRange；`src/history-preview/HistoryPreview.tsx` |
| 贴图与分组 | [native_pin.rs](../crates/dock-mapper-native-win/src/native_pin.rs)：PinWindow/ArchivedPin/PinManager、pin_wnd_proc；[pin_groups](../crates/dock-mapper-core/src/modules/pin_groups/mod.rs) | `src-tauri/src/screenshot/native_pin.rs`、pin_archive.rs、pin_lifecycle.rs、pin_runtime.rs、`PinGroupsCard.tsx` |
| 区域录制与拼接 | [region_capture.rs](../crates/dock-mapper-gpui/src/windows/region_capture.rs)：RegionCaptureBarView、finish_gif_save | `src-tauri/src/screenshot/region_capture.rs`、旧 AnnotationToolbar.tsx 与 ScreenshotOverlay.tsx 的长截图/GIF 入口 |
| 设置/重置 | [settings.rs](../crates/dock-mapper-gpui/src/pages/settings.rs)、[app_state.rs](../crates/dock-mapper-core/src/app_state.rs)：lock_mutation/persist_config；[config.rs](../crates/dock-mapper-core/src/config.rs) | `GeneralSettings.tsx`、ResetSettings.tsx、UiFontSettings.tsx、settingsResetFlow；`docs/settings-preservation-fonts-acceptance.md` |
| 映射 | [key_mapper.rs](../crates/dock-mapper-gpui/src/pages/key_mapper.rs)、[key_mapping.rs](../crates/dock-mapper-core/src/key_mapping.rs) | `KeyMapper.tsx`、keyMappingPresentation.ts、keyMapperLoading.ts；ScancodeMap 相关后端 |
| 挂件/HUD/外观 | [widget_settings.rs](../crates/dock-mapper-gpui/src/pages/widget_settings.rs)、[key_visualizer.rs](../crates/dock-mapper-gpui/src/pages/key_visualizer.rs)、[native-win/src](../crates/dock-mapper-native-win/src) | `WidgetSettings.tsx`、widgetPresets.ts、WidgetPreview.tsx、KeyVisualizerSettings.tsx、uiFont.ts |
| 归档/仪表盘 | [dashboard.rs](../crates/dock-mapper-gpui/src/pages/dashboard.rs)、[sys_monitor.rs](../crates/dock-mapper-core/src/sys_monitor.rs) | `Dashboard.tsx`、telemetryArchive.ts、MetricTrendChart.tsx、telemetryFreshness.ts |
| 更新/发布 | [shell.rs](../crates/dock-mapper-native-win/src/shell.rs)：check_for_updates/verify_update_signature；[release.yml](../.github/workflows/release.yml) | `SoftwareUpdate.tsx`、updateController.ts/updateRuntime.ts、原更新后端与发布脚本 |
| 现有 UI 封装 | [components](../crates/dock-mapper-gpui/src/components)、[theme_tokens.rs](../crates/dock-mapper-gpui/src/theme_tokens.rs) | `ShortcutSelect.tsx`、TranslationServicePicker、CustomGlossaryEditor、Ant Design 表单/反馈封装 |

## 附录 B 不纳入本次补齐的内容

- 不恢复 WebView2/Tauri/Node 前端，也不引入在线 OCR、默认遥测或云端草稿。
- 不把旧历史文档里已被删除的电池、温度、白板类工具或早期截图入口当作当前产品承诺。
- 不因为组件外观与 Ant Design 不同就要求完全照抄 DOM/CSS；应保留信息层级、可操作性、输入规则、失败恢复和用户习惯。
- 对原版没有实际入口的配置残留先标记为产品范围复核项；长截图、GIF、缩略贴图已经在旧 HEAD 找到实际入口，按既有功能核对，不能当作重构新增项而跳过。保留或移除任何现有入口都应单独明确，不能在迁移修复中顺手改变范围。
