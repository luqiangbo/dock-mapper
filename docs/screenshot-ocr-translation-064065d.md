# 截图 OCR 与原位翻译实现详解（064065d）

## 1. 文档基准与阅读范围

- 分析提交：`064065d064522759c5f1c58587e71e3eabacde45`。
- 提交时间：2026-12-07 02:02:42 +0800。
- 提交标题：`refactor: 移除电池监控与贴图旧 IPC，标注引擎改为静态导入`。
- 本文描述该历史提交的实际实现，前端为 React / Canvas / Ant Design，后端为 Tauri / Rust。它不是当前 Pure-Rust 重构版的功能验收记录，也不要求恢复旧前端。
- 范围：截图浮层内的 OCR、划词、OCR 结果面板、基于 OCR 的翻译、原位覆盖、原译文对照、复制和图片导出，以及它们依赖的识别引擎与翻译服务。
- 方法：通过 `git show`、`git grep` 阅读指定提交的生产代码与相关测试。**未做交互验证，未运行该历史版本，未调用模型或在线翻译服务。** 下文的样式数值是代码值，实际字体渲染、识别质量和网络耗时仍需运行验证。

源码入口见文末索引，所有链接均固定到此提交，不随当前分支变化。

## 2. 用户能看到的整体流程

```mermaid
flowchart TD
    A[进入截图并确定选区] --> B[选区稳定后延迟 60ms 自动 OCR]
    B --> C{识别结果}
    C -->|成功| D[原图文字可划选复制]
    C -->|失败或无文字| E[显示失败或空状态]
    D --> F[Shift+C 打开结果面板并复制全文]
    D --> G[点击翻译 或开启自动翻译]
    G --> H[清洗 拆块 合段 过滤 术语表]
    H --> I[仅未命中术语表的块请求翻译服务]
    I --> J[完整性校验与原图样式分析]
    J --> K[原位置覆盖译文]
    K --> L[划词 单块对照 复制全文]
    K --> M[空格临时看原图 / 点击翻译切回原文]
    K --> N[复制图片 保存图片 贴图]
```

普通截图也会自动识别，不必先点 OCR；默认不会自动翻译。OCR 的第一呈现方式是原图上的透明可选文字层，完整文字面板是另一个入口。翻译的主要呈现方式是改写截图外观，并非把所有译文放进独立文本窗口。

## 3. 入口、自动识别与重新进入

| 入口或操作 | 实际行为 |
| --- | --- |
| 普通截图，选区进入编辑态 | 自动 OCR，完成后可直接在原图划词；不自动弹完整结果面板 |
| 快速 OCR：`start_quick_ocr` / `quick_ocr` 模式 | 启动时异步预热模型；选区识别完成后自动复制纯文本；保留截图编辑界面 |
| 识别并复制 Markdown：`ocr_markdown` 模式 | 选区完成后自动识别、自动打开 OCR 面板、自动复制 Markdown |
| 编辑态 `Shift+C`，已有 OCR 结果 | 打开面板并复制 OCR 全文，不重复识别 |
| 编辑态 `Shift+C`，尚无 OCR 结果 | 打开面板，发起或等待识别；标记完成后自动复制 |
| 点击翻译 | 若 OCR 未完成则等待；若此前失败则重新识别；随后翻译 |
| 开启“ OCR 识别后自动翻译” | 非空 OCR 完成后自动触发；默认 `false` |
| 重新框选、移动或调整选区后提交 | 清空旧 OCR、关闭旧面板；以新选区触发识别，旧翻译失效 |
| 关闭后重新截图 | 使用新的截图代际与选区标识，不沿用上一张结果 |

自动识别标识由 `截图 generation + selection.x/y/width/height` 组成。只有处于 `editing` 或 `committing`、截图就绪、存在选区且没有正在预览的选区拖动时才生成标识。计时器延迟 **60ms**，标识改变时取消旧计时器并清理旧 OCR；回调引用或“忙 → 闲”变化不会自行重复识别。

快速 OCR 和 Markdown 的全局快捷键默认均为空，需要用户配置。不能把编辑态的 `Shift+C` 当作默认全局 OCR 热键。

自动翻译还用 `autoTranslatedGenRef` 限制为**每个截图 generation 一次**。因此同一张截图重新框选会重跑 OCR，但不能据此认为每次新选区都会再次自动翻译；手动翻译仍是明确入口。

依据：`ScreenshotOverlay.tsx` 的 `automaticOcrKey`、自动复制 effect、自动翻译 effect；`useAutomaticOcr.ts`；`screenshot.rs`；`config.rs`。

## 4. OCR 识别的图像来源与坐标

### 4.1 优先识别后端缓存中的原始选区

`useOcr.recognize()` 优先获取 `getCaptureCrop()` 返回的截图代际、物理像素裁剪范围，调用 `recognize_capture_region`：

1. 前端按冻结截图自然尺寸与显示窗口尺寸计算比例，将显示选区换成原图裁剪坐标。
2. 后端在 `spawn_blocking` 中执行 `crop_capture_rgba`。
3. `crop_capture_rgba` 验证截图 generation，与缓存会话不一致时返回“当前截图会话已结束或已更新”。
4. 从缓存 BGRA BMP 取出选区并转为 RGBA，直接传给 `OcrService::recognize_image`。

这条路径无需先在前端编码 PNG、上传，再在 OCR 中解码 PNG。

### 4.2 PNG 回退路径

没有有效缓存裁剪参数或接口不可用时，走 `exportOcrPng → recognizeSelection`。正常情况下，`exportOcrPng` 从**冻结的完整原图重新裁剪**，关闭图像平滑，避免用户后来画的矩形、画笔或文字参与 OCR。缺少冻结原图时才回退读取截图 Canvas。

PNG 路径使用临时图片 ID，调用 `recognize_selection`；后端从图片仓库取出字节交给 OCR 服务。前端辅助流程负责临时资源释放及请求代际检查。

### 4.3 输出数据

```ts
type OcrResult = {
  text: string;        // 排序、空格恢复与行拼接后的全文
  engine: string;      // 本实现为 "onnx"
  blocks: Array<{
    text: string;
    confidence: number;
    x: number;
    y: number;
    width: number;
    height: number;
  }>;
};
```

块坐标相对于**裁剪后的原始选区图像**，不是全屏绝对坐标，也不是直接可用的 CSS 像素。模型前处理发生的缩放和补边会在返回前逆变换。前端用 `block.x / 图像宽度` 等百分比将文字贴合显示选区。

## 5. 本地 OCR 引擎如何识别

### 5.1 模型与执行方式

- 模型：`PP-OCRv6_small_det.onnx`、`PP-OCRv6_small_rec.onnx`。
- 字典：`ppocr_keys_v6_small.txt`。
- 包装库：仓库内 `src-tauri/vendor/paddleocr_rs_onnx`；推理为 ONNX Runtime。
- 应用调用 `OcrEngine::new`，其默认加速设备为 **CPU**。库具有 DirectML 等能力，不代表截图流程已经启用 GPU OCR。
- 应用运行一个名为 `dockmapper-ocr` 的后台服务线程；库内部检测完成后通过 Rayon 并行识别各文本区，识别 Session 池在桌面平台为 `max(核心数 / 2, 1)`。
- 本流程不调用文档方向分类模型。不能将库中存在方向分类接口等同于截图已做自动旋转纠正。

### 5.2 应用层前处理

| 步骤 | 条件与处理 |
| --- | --- |
| 大图缩小 | 最长边超过 2048 时尝试等比缩小；若缩完最短边不足 96，则保持原尺寸，保护细长选区 |
| 深色界面归一化 | 采样亮度；中位数低于 108 且 P90−P10 不低于 24 时反相 RGB，帮助识别浅字深底；不修改用户看到的原图 |
| 小选区放大 | 最长边小于 480，或最短边小于 140 且最长边不超过 1024；按短边目标 180 计算，倍率约束 1.25–2，放大后长边受 1600 限制 |
| 中等选区放大 | 上一条件不成立、最长边不超过 900 且最短边不超过 520；尝试 1.35 倍，放大后长边受 1280 限制 |
| 边缘补齐 | 四周各补 12px，复制边缘像素，不是一律补白 |

上表是 `ocr.rs` 的应用级规则；检测器内部还会再做自己的尺寸归一化，不能把 2048 当作检测模型最终输入长边。

### 5.3 检测、裁切与识别

1. 检测器将图像最长边至多缩到 **960**，尺寸补到 32 的倍数，按 ImageNet 均值/标准差归一化。
2. 检测模型输出概率图；二值阈值 **0.3**，框置信度阈值 **0.6**，最多处理 **1000** 个轮廓候选。
3. 生成最小旋转矩形并按 unclip ratio **2.0** 扩张，过滤过小框。
4. 识别器对四边形做透视校正、按模型输入规格缩放并归一化，再运行识别模型。
5. CTC 贪心解码：每个时间步取最大概率类别、折叠相邻重复类别、移除 blank，保留字符概率的平均值作为识别置信度。
6. 检测没有得到任何文本区时，尝试把整张输入作为一个文本区识别。

库会跳过退化区域，其他单区域识别错误也可能直接丢弃该块。因此“接口成功返回”不保证截图中的每段文字都已识别。

### 5.4 后处理与全文拼接

- 合并块内多余空白，并调用 `ocr_spacing::restore_english_spaces` 恢复粘连英文；使用词频与动态规划，跳过 URL、路径、邮箱、下划线标识符及部分品牌/驼峰词。
- 丢弃空块和置信度低于 **0.45** 的块。
- 单字符且不是字母/数字时，置信度必须至少 **0.72**。
- 从框坐标中减去补边，再乘逆缩放比例，限制在原选区边界内；宽高不大于 0.5 的块不保留。
- 先按垂直中心排序，以 `max(两块高度) × 0.55` 为同行容差，同一行按 x 从左到右排列。
- 生成全文时，行间换行；同行块之间，间距超过前块平均字符宽度的 **0.35** 时插入空格。

这些是启发式恢复规则，不提供用户逐字纠错界面，也不保证还原原始文档排版。

### 5.5 服务状态、资源与取消

- OCR 队列为容量 **4** 的有界同步通道；满时提示“OCR 队列繁忙，请稍后重试”，线程断开时提示“OCR 工作线程已停止”。
- 每次识别递增服务级 generation，排队旧任务或已过时代际结果会被丢弃；正在执行的模型推理并非因此立即抢占中止。
- 前端也使用 `RequestGeneration`：同一 hook 不并发重复识别；关闭、换区等清理动作使旧响应不能写回界面。这与后端服务代际是两层机制。
- 模型按需初始化并复用；快速 OCR 启动可以异步 `prepare`，不阻塞选区界面。
- 初始化失败保留错误，普通识别等待 **2 秒** 冷却后可重新尝试；预热本身不重试 Failed 状态。普通推理失败不会直接丢弃已就绪引擎。
- 工作线程每 **30 秒** 检查一次空闲状态，连续 **600 秒** 未使用后释放已就绪模型。

## 6. OCR 的原图划词交互

### 6.1 为什么原图看着没变，却能选中文字

画面仍显示截图像素；上面叠一个绝对定位的 DOM 文字层。文字为 `color: transparent`，光标是 `text`，允许 `user-select: text`。用户选中文字时只看到半透明蓝色选区：`rgba(22,119,255,0.35)`，字本身继续透明，避免与截图文字重影。

层本身 `pointer-events: none`，具体文字 span 才 `pointer-events: auto`。点击/双击文字区域拦截向画布传播的事件，避免划词操作变成截图确认或绘图。

可划选的条件包括：截图就绪、非忙碌、编辑器不在 loading、未正在调整选区、当前工具为 `select` 或空、没有选中的标注对象。切换画笔等工具时就不会继续让文字层截获画图输入。

### 6.2 文字位置和尺寸贴合

原文 `PinOcrText` 使用 `Microsoft YaHei → Segoe UI → Arial → sans-serif` 字体栈；按块高度与行数估计行高，字号取行高的 **0.86**，测量文字宽度后用 `scaleX` 贴合框宽，缩放范围 **0.35–2.2**。`ResizeObserver` 在显示尺寸变化时重新适配。

若有底图像素，会先按实际墨迹收紧 OCR 外扩框，并保留约 1px 内部余量；异常小墨迹框被拒绝，像素读取失败则直接使用原 OCR 框。这里是在近似字形范围上提供划选，不是模型返回了每个字符的精确框。

相邻块若判断为同行且方向合理，DOM 文本尾部补空格，否则补换行，便于跨块复制。

### 6.3 选中与复制

`selectedOcrText()` 仅接受起点和终点都在同一个 `[data-ocr-selection]` 容器内的非折叠选区。`Ctrl+C` 优先复制这段文字，不会误执行图片复制。切换原译文或卸载文字层时，会移除残留 OCR 文字选区。

划词复制成功提示“已复制”，约 **1400ms** 后恢复；失败显示“复制文字失败：…”等错误。

## 7. OCR 完整结果面板与 Markdown

### 7.1 面板内容与状态

`Shift+C` 可打开面板；已有结果时同时复制 OCR 全文。原位翻译中若鼠标正悬停译文块，`Shift+C` 优先复制该块原文，见快捷键表。

面板包含：标题、完成耗时、关闭按钮、结果正文、底部操作。正文使用可聚焦的只读 `<pre>`，保留换行并允许用户选择，**不是可编辑 textarea**。

| 状态 | 展示和后续操作 |
| --- | --- |
| 识别中 | Spin；面板内等待状态，外部也有“识别中…”提示 |
| 成功且有文字 | 全文、耗时、“复制 Markdown”和主“复制”按钮 |
| 无文字 | “未识别到文字”，不显示有内容时的复制操作 |
| 识别失败 | 错误正文及“重试”按钮；重试重新识别 |
| 复制成功 | 主按钮显示“已复制”并暂时禁用；手动全文复制约 1400ms 后恢复 |
| 复制失败 | 页脚显示复制失败提示；可再次尝试 |
| 点击 × | 仅关闭面板并重置复制提示，不清除已有识别结果、不取消仍在进行的识别 |

耗时由前端 `performance.now()` 计量，覆盖裁剪/导出、调用和识别等待过程，不是纯模型推理耗时。后端另外记录解码、缩放、推理、后处理耗时日志。

### 7.2 视觉规格

实际文本面板应用 `.ocr-result-panel--text`，覆盖基础面板宽高：

| 项目 | 代码值 |
| --- | --- |
| 位置 | 固定右上角，right/top 各 18px；z-index 32 |
| 宽度 | `min(480px, 100vw - 36px)` |
| 最大高度 | `min(58vh, 460px)`；正文滚动 |
| 背景与边框 | `rgba(28,30,42,0.94)`；白色 0.22 透明度 1px 边框 |
| 圆角与阴影 | 10px；`0 12px 38px rgba(0,0,0,0.32)` |
| 文字 | `#f7f8ff`，13px / 1.45 Segoe UI |
| 标题栏 | 最小 38px 高；底部分隔线；耗时 11px 灰色 |
| 正文 | 内边距 12px；pre 内部 10px/11px；7px 圆角；半透明黑底，行高 1.55 |
| 页脚 | 最小 40px 高，按钮右对齐，上分隔线 |

### 7.3 Markdown 如何生成

使用前端 `ocrResultToMarkdown` 从文字块与几何关系推断，不是大模型重新识图：

- 先聚合同行块，再按坐标排序。
- 连续至少两行且每行有相同数量的多个块时，生成 GFM 表格，第一行作为表头并转义 `|`。实现主要检查块数连续一致，并没有严格验证所有列的 x 坐标对齐。
- 连续匹配代码关键字、结束符或代码结构特征的行，放进无语言标签的代码围栏。
- 单块行高度达到中位高度 1.45 倍、文本不超过 80 字符时作为标题；达到 1.8 倍用一级标题，否则二级标题。
- `• · ▪ ◦` 等列表前缀替换成 `-`；普通内容保留为文本行。
- 没有块时回退使用 `result.text.trim()`。

面板中点击“复制 Markdown”成功后还调用 `record_ocr_clipboard_entry`，来源名为 `DockMapper Markdown`；历史写入失败会明确提示“Markdown 已复制，剪贴板历史记录失败：…”。自动 Markdown 复制的 effect 只直接调用复制辅助函数，不能将面板按钮额外写历史的路径套用到所有自动复制入口。

## 8. 翻译如何使用 OCR 结果

### 8.1 不是拿 OCR 全文一口气翻译再按行切回去

`TranslationTask.start()` 使用 `source.blocks` 做几何和语义预处理，产生段落列表，再将段落映射为 `{id, text}`。坐标、原成员框和行高留在前端；在线服务收到的是文本块及语言/服务参数，**此路径不上传截图给多模态模型**。

### 8.2 清洗、拆分和保留图标

`translationTextFilter.ts` 先清除 emoji 和装饰 UI 符号。对文字框中的视觉墨迹做列投影，结合间隔和颜色，尝试从两端裁去图标；修正后的文本框用于翻译和后续遮罩，让旁边图标尽量保留。

一条 OCR 结果若混有多个标签，进一步拆开，例如 `Docs | Blog`、`Trending repositories · See more`：

- 显式分隔符可拆成 2–3 段，优先寻找真实分隔符或空隙，没有像素依据时按字符比例近似分配位置。
- 没有显式符号时，大间距叠加明显字色差也可触发拆分。
- 这些是启发式框修正，不是精确语义分割。

### 8.3 连续正文合段

正文跨行时会保守合并，使翻译服务能看到完整句子；保留成员框用于逐行遮罩。主要条件：

- 两行高度比不超过 **1.38**；垂直间隙约在平均行高的 **−0.35 到 0.85 倍**。
- 水平重叠至少 **25%**，并满足左对齐、中心对齐或首行缩进等条件。
- 存在同行其他文本块、列表标记、左侧图标时阻止合并。
- 菜单省略号、短单词、短标题式菜单、结构化前缀、独立清单等会阻止误合段。
- 前一行通常应接近同列完整宽度；逗号、连字符等续行信号可放宽；句末标点且行明显较短时作为段落结束。
- 英文行尾 `-` 与下一行小写开头可合并为完整单词；连续 CJK 字符跨行不补空格，其他情况补空格。

每个段落保留 `rect`、`memberRects`、`memberIds`、中位行高 `lineHeight` 和 `isMultiLine`。过滤后重新分配翻译段落 ID，因此翻译 ID 不能直接当作原 OCR 块数组索引。

### 8.4 哪些文本不翻译

`shouldSkipTranslation()` 跳过没有自然语言字母的内容，以及常见路径/仓库名、URL、用户名、issue 号、版本/数字指标、快捷键、带数字的部分技术标识符。较短元数据串若完全由编程语言名和计数组成，也跳过，例如 `Go 26.5k`。

这些内容仍留在原始截图，不绘制替代文字。译文返回后也会再清理 emoji/UI 图标；如果清理后完全为空，会回退非空原返回值。

### 8.5 术语表先于在线服务

- 内置英→简中软件术语表，例如 `View → 视图`、`Run → 运行`、`Commit → 提交`，用于避免孤立菜单词被直译。
- 自定义术语优先于内置表；支持 `=`、`＝`、`->`、`→`，忽略空行及 `#` 注释，最多解析 100 个不同键。
- 源词匹配压缩空白并忽略大小写；匹配**整个孤立块**，不是对段落任意子串做全局替换；块文本超过 48 个 UTF-16 码元时不查这个本地快捷表。
- 保留结尾省略号或冒号，统一为 `…` / `：`。
- 内置表仅对中文目标生效；自定义映射先查询，不按当前目标语言分表。
- 命中块本地生成译文；只将未命中块交给远端，再按 ID 合并。如果全部命中，根本不调用远端翻译命令。
- OpenAI 路径还会把自定义术语作为提示词规则提供给模型，使术语也能在长句中生效；百度/DeepL 路径没有相同的提示词机制。

## 9. 翻译语言、服务与请求规则

### 9.1 截图流程实际采用的配置

| 配置 | 截图翻译的取值方式 |
| --- | --- |
| 服务 | 读取已保存 `config.provider` |
| 源语言 | 请求明确传 `auto` |
| 默认目标语言 | 本截图任务没有临时覆盖时，明确取 `zh` |
| 临时目标语言 | 浮条支持中、英、日、韩；只写任务级 override，不保存全局配置 |
| 术语表 | 读取已保存 `customGlossary` |
| 凭据、模型和套餐 | 后端读取已保存服务配置 |

所以 API 类型存在 `source`、`target` 设置字段，不代表本截图流程会原样使用它们。设置页的“试译目标语言”也是试译控制，不能等同于截图永久默认目标。

### 9.2 服务启用与输入限制

远端 `translate_ocr_blocks` 在后端校验服务是否已经测试并保存；未验证时返回“请先在翻译设置中测试并保存此服务”。设置页试译成功后会触发保存凭据；未验证配置不能直接切成启用服务。若全块本地命中术语表则不经过远端命令的验证门槛。

前端过滤后的全部翻译块总字符数超过 **5000** 会在请求前失败；后端也检查总字符数、空文本、重复 ID 与语言对。无可翻译块时进入 `empty`，提示“未发现可翻译的文字”。

### 9.3 三类服务的差异

| 服务 | 分批和协议 | 对齐与失败处理 |
| --- | --- | --- |
| 百度 | 文本按换行及最多 450 字符拆片；每批最多 25 项，合计长度控制约 900 字符；换行连接请求；App ID / MD5 签名 | 全局串行节流间隔 1 秒；校验返回原文和段数；对齐错误二分重试；单项被服务拆成多段时合并；纯符号/数字可直接保留 |
| DeepL | 每片最多 500 字符；每批最多 50 项，JSON `text[]`；按 Free / Pro 选择地址 | 校验返回数目及非空文本，按拆片 owner 元数据还原原块；自动源语言时省略 `source_lang` |
| OpenAI 兼容 | 每批最多 24 块、约 2400 字符，单个超长块仍可独立成批；Chat Completions，temperature 0.1 | 要求带 ID 的 JSON；对齐错误二分重试；保留每个原块身份；可额外返回纠偏原文 |

百度/DeepL 拆片后用显式 owners 和分隔符合回所属块，不通过“把译文按换行切开”猜测块归属。字符上限主要是字符数规则，不应理解为 UTF-8 字节上限。

整体翻译超时：百度/DeepL **30 秒**，OpenAI **45 秒**。HTTP 客户端连接超时 10 秒，请求超时 45 秒，不跟随重定向，响应体限制 1MiB。错误区分网络不可达、超时、密钥无效、无权限、余额/额度不足、限频、模型或接口不存在等，前端显示带服务来源的错误。

### 9.4 大模型如何纠正 OCR

提示词要求：恢复粘连英文空格、明显大小写和 `l/I`、`0/O` 混淆；把整批作为上下文，但不能合并、拆开、丢弃或重排 ID；保留代码、仓库名、语言名、URL、路径和快捷键；不加入 emoji。

标准返回形式：

```json
{"items":[{"id":0,"source":"Corrected source text","translation":"翻译结果"}]}
```

后端转换为 `{ id, text, fixedSource? }`。解析时会去除 `<think>` 和 Markdown 围栏，兼容数组、若干字段别名及字符串 ID；单块非 JSON 文本也可回退接受，结构对齐错误可拆批重试。这里的提示词是要求，不能代替实际译文准确性验证。

| 返回字段 | 展示或交互用途 |
| --- | --- |
| `id` | 将译文重新对应到前端段落和几何信息，不直接作为可见文字 |
| `text` | 译文内容；用于画布排版、透明译文划词、悬浮卡下半部、单块译文复制与全部译文复制 |
| `fixedSource` | 可选纠偏原文；有值时用于悬浮卡上半部和该块“复制原文”，不作为新的 OCR 全文 |
| 原段落 `rect/memberRects` | 不由在线服务重新返回；前端用来决定排版空间、遮罩和对照范围 |

前端优先用 `fixedSource` 作为悬浮对照卡的“原文”；**不回写 `ocr.result`**，也不替换原始 OCR 面板、原文划词层和原文全文复制内容。因此同一张图的“对照原文”与“OCR 面板全文”可能不同。

## 10. 翻译状态与完整性

| 阶段 | 含义与可见反馈 |
| --- | --- |
| `idle` | 尚未启动 |
| `waiting-ocr` | 等待识别，提示“识别中…” |
| `pending` | 读取配置、处理术语表及请求翻译，提示“翻译中…” |
| `ready` | 返回完整译文，生成外观后显示；可重复切换原译文 |
| `empty` | 没有可翻译文字，不请求服务 |
| `error` | OCR、配置、网络、对齐或画布构建失败，显示错误，可重新触发 |

翻译等待期间重复点击不重复请求，按钮处于 loading / disabled。返回后校验远端数量、合并映射数量与每个预期 ID 的非空文本；任何缺块会提示“译文文字块不完整，请重试”。**整体成功后一次显示，不逐块流式铺上去。** 画布构建失败也进入错误态，原图仍作为底图。

切换截图作用域、OCR 来源对象变化、收到 `translation-settings-changed` 时重置任务；generation 校验避免迟到返回覆盖新任务。取消主要使响应失效，没有向远端传递 AbortSignal，不能声称所有已发出的 HTTP 请求都被立即终止。

就绪后点击翻译只是切换 `visible`，复用已缓存的结果和外观，不重新请求。切换新目标语言会重新翻译；只保留当前任务的一份目标结果，不是多语言缓存。再次选择已就绪的相同目标，只保证显示已有译文。

## 11. 译文如何在原位置显示

### 11.1 数据与绘制层次

`buildTranslationAppearance()` 新建与底图等大的 Canvas，复制底图，再生成：

- `canvas`：已经合成译文的完整截图外观。
- `layouts[]`：文字位置、字号、字重、行高、基线、换行、字色、可选胶囊底板。
- `pairs[]`：段落 ID、原文、译文及对照交互范围。
- `result`：供透明划词层使用的译文块，位置和内容与绘制布局对应。

先画完全部原文遮罩，再画全部胶囊，最后画全部文字，避免相邻原文框的遮罩擦掉刚画好的译文。文字绘制受对应布局矩形裁剪。原始底图不被改写。

### 11.2 背景、颜色与字重还原

- 从框四周边带采样，按通道中位数估计背景；比较上、下边带，适当色差时生成垂直渐变。
- 框内按与背景的色距寻找真实墨迹，剥离链接下划线，抽取核心笔画颜色，抑制抗锯齿灰边与 ClearType 彩边。
- 普通背景尝试沿用原文字色，并调整到至少 **4.5:1** 的可读对比度；回退为浅底深字 `#171717` 或深底白字。
- 按墨迹填充率估计普通/半粗：填充率至少 0.42 且墨迹高至少 10px 时用 600，否则 400。
- 复杂花纹背景由上下边带离散度共同判定，避免把普通按钮边界误当照片；回退到圆角半透明底板：浅色约 `rgba(255,255,255,0.86)`，深色约 `rgba(18,22,28,0.82)`，配高对比文字。
- 普通遮罩可用原背景或渐变填充，并加约 1–2.5px 柔化光晕。复杂背景底板有少量外扩和细描边。
- 合并段落按每个成员原行分别擦除，尽量保留短末行旁的图标；部分按钮会只遮罩内部文字区域，保留按钮外观。

这是局部像素采样和遮罩覆盖，不是图像修复模型。复杂背景可能仍透出原字，也不能保证纹理无痕恢复。

### 11.3 字体、字号与同级统一

译文统一使用 `Microsoft YaHei → Yu Gothic → Malgun Gothic → sans-serif` 字体栈，不逐块复用原软件字体文件。

字号结合 OCR 行高、原文字墨迹高度和字种估计；英文大小写、升降部和 CJK 有不同高度系数。中文目标还启用额外校准：

- 按原文脚本选择 Segoe UI / Arial、微软雅黑、Yu Gothic / Meiryo、Malgun Gothic / Gulim 等候选。
- 对少量高置信度样本重新渲染候选字号和 400/600 字重，与原始二值墨迹比较；可靠时修正字号，不可靠时使用启发式回退。
- 校准有总渲染预算 400、缓存上限 256，避免无界尝试；不是 OCR 引擎额外识字。
- 对英文到中文考虑视觉高度比例（相关回退系数 0.88），短菜单/按钮对中文墨迹高度再设上限。
- 同行菜单、同列正文、相近字号档位尽量统一字号与颜色，并对齐单行基线；标题与小标注保留层次；特别拥挤的框单独缩小，避免拖累周边文本。

### 11.4 长译文、换行与胶囊回退

1. 正文在合并段落矩形内重新排版，字号以原行高为参考，行高约为字号的 **1.25 倍**。
2. 英文尽量整词换行，超长词才按 Unicode 字素拆开；CJK 可逐字换行，开闭标点绑定处理，避免随意拆断组合字符。
3. 单行标签放不下时，先探测右侧干净空白；最多探测原宽的 0.85 倍或 140px，遇到邻块、异色像素或画布边缘就停止。
4. 只有扩展后可维持单行且字号有改善时才利用右侧空间；按钮和多行正文不走同样扩展。
5. 一般拟合通过 20 次二分寻找能完整容纳文字的字号，必要时缩小/换行；不是省略号截断。
6. 最小可读参考为 **10.5 × max(1, devicePixelRatio)** 物理像素。短标签满足相关高度等条件但拟合后仍过小时，尝试扩展为圆角胶囊底板，限制在画布内；条件不满足时仍可能小于该字号，它不是绝对下限。
7. 单行根据墨迹中心做视觉垂直对齐，必要时保持原居中位置；DOM 划词层通过 `selectionOffsetY` 对齐 Canvas 基线。

若译文在清理符号、空白和大小写后与原文相同，跳过遮罩和重绘，保留原生像素清晰度。该块也不进入这份译文外观的 layouts/pairs，因此不能认为每个已返回译文块都一定有悬浮卡；“复制全部译文”仍使用任务返回块。

## 12. 翻译后的交互细节

### 12.1 翻译按钮与工具互斥

- 未显示时按钮文案语义为“翻译 · 显示译文”；进行中为“正在翻译…”；显示后为“翻译 · 切回原文”。
- 翻译可位于主工具栏或“更多”菜单，受用户工具配置影响。
- 初次激活翻译会关闭工具弹出层、回到 `select`，并关闭二维码结果。
- 切换其他绘图工具会隐藏就绪译文但保留缓存；若尚在等待/翻译，则重置该任务。
- 激活二维码模式也隐藏翻译。回到选择工具并不等于自动重新显示译文。

### 12.2 临时语言浮条

仅在没有其他工具属性栏、翻译可见或运行中、主工具栏测量完成时出现。使用小尺寸分段按钮显示“中 / 英 / 日 / 韩”，右侧分隔线后是带 14px 复制图标的“复制全文”。

位置按主工具栏中心对齐，距离屏幕左右边缘至少 8px；通常在主栏下方 48px，空间不足则放在上方约 42px。z-index 42，内边距 4px/8px。翻译中禁止切换目标和复制；复制按钮还要求有可见且非空的译文块。

### 12.3 悬浮原译文对照

- 在译文文字块上悬停，立即更新“当前块”引用，**180ms** 后显示卡片；移动离开立即清理；拖拽或已有 OCR 文字选区时抑制部分悬浮展示。
- 卡片原文在上、译文在下，中间分隔线；底部提示 `C 复制译文 · Shift+C 复制原文`。
- 原文优先显示大模型 `fixedSource`，否则显示段落原文；译文为未按画布视觉换行的块文本。
- 位于选区上部约 28% 内的块，卡片放下方；其他放上方，留 8px 间隔；left 百分比限制在 2%–64%。这不是完整的屏幕碰撞布局，不能保证任意边缘都不溢出。
- 卡片 `pointer-events: none`，不可直接点按钮或在卡片内部划选；复制通过键盘完成。

| 元素 | 视觉 |
| --- | --- |
| 当前块 | 蓝色背景 `rgba(59,130,246,0.1)`，1px 蓝色半透明轮廓，3px 圆角 |
| 卡片 | z-index 68，最大宽 `min(360px,92%)`，内边距 9px/12px，10px 圆角 |
| 卡片底色 | `rgba(20,23,28,0.94)`，白色 0.16 边框，12px 背景模糊，深阴影 |
| 原文 | 12px，灰白低透明度，允许断词 |
| 译文 | 13px、500 字重、白色，允许断词 |
| 提示 | 11px，小键帽边框与半透明底；样式文件重复定义了 hoverHint，以后面的层叠规则为准 |

### 12.4 原文透视与文本复制快捷键

| 操作 | 实际效果与优先级 |
| --- | --- |
| 拖动划选 + `Ctrl+C` | 原图模式复制 OCR 选中文字；译文模式复制译文选中文字；优先于全文译文和图片复制 |
| 悬停译文块 + `C` | 复制当前块译文；须可划选、非取色器、无文字选区 |
| 悬停译文块 + `Shift+C` | 复制当前块对照原文；优先于通用 OCR 快捷键 |
| `Ctrl+Shift+C` | 译文处于启用状态且有返回块时复制全部译文；已有 OCR 文字选区时仍优先复制所选文字 |
| `Shift+C`，没有可用悬浮块 | 打开 OCR 面板并复制/等待 OCR 全文 |
| 按住空格 | 译文启用时临时透视原图；松开或窗口失焦恢复译文 |
| 无选字且无标注对象选中时 `Ctrl+C`，或 `Enter` | 走截图图片确认/复制流程，不是默认复制 OCR 全文 |
| `Ctrl+S` / `Ctrl+T` | 保存图片 / 贴图；使用当前导出背景规则 |
| `Esc` | 实际窗口 keydown 处理直接调用取消截图；不能按辅助函数名称推断为“只关闭 OCR 或翻译面板” |

大多数快捷键会避开输入框、contenteditable、正在编辑标注文字、输入法组合中、弹层阻塞或忙碌状态；空格透视也避开取色器。翻译启用时，空格不再交给选区平移。

普通 OCR 划词层、译文透明划词层及截图像素层是不同层。空格透视会临时移除译文 appearance、回到原图/OCR 划词呈现，但不会把翻译任务标记成未启用。

### 12.5 复制反馈

| 行为 | 提示与时长 |
| --- | --- |
| 当前块译文/原文复制成功 | “已复制当前译文 / 原文”，约 1500ms |
| 全部译文复制成功 | “已复制全部译文（N 段）”，约 1800ms |
| 复制失败 | “复制…失败：…”，约 2800ms |
| 无可复制译文 | “暂无可复制的译文”，约 2000ms |

“全部译文”取任务 `state.blocks`，每块 trim、过滤空值，再用换行连接；不是从 Canvas 取字，也不使用 OCR 全文，更不会把原文和译文交替输出。其 N 是返回的翻译块数，不一定等于原 OCR 框数，也不一定等于真正被重绘的块数。

提示由 `CaptureNotice` 展示，译文反馈存在时会压过普通 OCR 状态提示。基础通知使用玻璃暗底、7px 圆角、约 11.5px 字体、模糊和阴影，错误切成暗红底/红边；容器不拦截鼠标。实际位置还会受 CaptureNoticeScope 的选区和避让布局控制。

## 13. 翻译后的图片输出和持久化边界

- 复制图片、保存、贴图使用相同导出背景选择：译文启用时取合成译文 Canvas，否则取原始底图，再交标注编辑器合成、叠加需要的鼠标图像和截图美化。
- 导出开始先冻结背景引用，防止等待 PNG 编码时切回原文导致输出内容变化。
- **按住空格是临时透视，不改变 exportAppearance**：此时屏幕能看到原图，但输出仍按已启用译文生成。真正要输出原图，应点击翻译切回原文再导出。
- 译文不是标注编辑器中的可编辑文字对象，不能按普通文字标注逐块改内容、拖动或通过标注 Undo/Redo 修改翻译文本。
- 保存/贴图后译文成为图片像素。该流程没有单独序列化“翻译任务 + 原译文映射 + 当前语言”的持久化协议；不能承诺重新打开图片或草稿后恢复同样的对照卡与翻译缓存。
- 草稿保存路径会取得合成预览、标注草稿及基础图，但这本身不等于保存上述翻译会话状态。重新进入后的翻译交互需要重新识别/触发。

## 14. 边界行为与容易误读的地方

| 容易误读的说法 | 本提交代码体现的行为 |
| --- | --- |
| “只有快速 OCR 才识别” | 普通截图稳定选区也自动 OCR |
| “OCR 完成自动弹全文框” | 普通模式主要是划词层，面板需要特定入口 |
| “OCR 用 GPU” | 应用使用默认 CPU 构造；GPU 能力只存在于库接口 |
| “翻译整张图片” | 传 OCR 文本块，图像像素留前端做几何与样式分析 |
| “每个 OCR 框单独翻译” | 先拆混合块、合并正文、过滤和查术语表 |
| “截图语言完全跟全局设置走” | 源语言固定 auto；无临时覆盖时目标固定 zh |
| “大模型纠错会更新 OCR 全文” | fixedSource 主要用于对照原文，OCR 原结果不被改写 |
| “译文显示了就能编辑成文字图层” | Canvas 栅格合成加透明划词，并非可编辑标注对象 |
| “最小字号永远 10.5px” | 是 DPI 缩放后的参考值，胶囊回退有条件 |
| “翻译只做本地处理” | OCR 离线；未命中术语表的自然语言会发送给选中的在线服务 |
| “每次重新框选都自动翻译” | OCR 会重跑；自动翻译受每截图 generation 一次的额外限制 |
| “Esc 先关闭翻译” | 实际键盘监听直接取消截图，辅助 transient 函数不代表已接入该路径 |
| “关闭面板取消识别” | × 只关闭面板，清理 OCR 是换选区/取消等其他流程 |
| “取消后远端立即停止” | 主要是结果代际作废，不保证取消正在执行的推理或网络请求 |

## 15. 最短人工验收路径（尚未执行）

应在该提交可运行的隔离环境中验证，下列是待执行验收项，不是已通过记录。

| 场景 | 操作 | 重点观察 |
| --- | --- | --- |
| 普通截图划词 | 截英文界面，等 OCR，拖选后 Ctrl+C | 不弹面板仍可选字；复制内容正确；不误确认图片 |
| OCR 面板 | 无译文悬浮块时 Shift+C，关闭后再打开 | 全文、耗时、复制反馈；关闭不丢结果；不重复推理 |
| 空图和失败 | 截空白；另测模型缺失/初始化失败 | 空状态；失败文案；重试及 2 秒冷却 |
| 缩放和深色 | 100%/150%/200% DPI，深色小字与细长选区 | 框与字贴合；反相不改变显示原图；横向伸缩不过度错位 |
| 术语表 | 只截 File/View/Run，再混入正文 | 已知词本地译文；混合场景只发未命中部分；图标保持 |
| 原位样式 | 截标题、正文、菜单、按钮、链接和复杂背景 | 字号层次、字色、基线、换行、胶囊及遮罩边缘 |
| 对照复制 | 悬停 180ms，C、Shift+C、Ctrl+Shift+C | 单块译文/纠偏原文、全部译文及快捷键优先级 |
| 语言切换 | 中切英/日/韩，再选同一目标 | loading 禁用；重新请求；同目标显示缓存；不改全局配置 |
| 原图透视与导出 | 按空格、松开、失焦；透视时导出；再切回原文导出 | 透视恢复可靠；临时看原图时仍输出译文；真正切回后输出原图 |
| 过期结果 | 慢网下翻译，马上换区、换工具、保存设置或重截图 | 旧结果不覆盖新图；原图可用；重新触发可恢复 |
| 不完整/失败返回 | 模拟缺 ID、无效密钥、超时、限频 | 整体不铺部分译文；错误可见；允许重试 |
| 再次进入 | 保存/贴图/草稿后关闭再打开 | 区分已经栅格化的译文与重新生成的 OCR/翻译会话 |

## 16. 固定提交源码索引

以下链接用于核对原始实现；如需本地查看，运行 `git show 064065d064522759c5f1c58587e71e3eabacde45:<路径>`。历史文件可能已不在当前工作树中。

| 主题 | 固定提交源码 |
| --- | --- |
| 截图总装配、识别/面板/导出/自动翻译 | [ScreenshotOverlay.tsx](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/ScreenshotOverlay.tsx#L177) |
| 自动识别的稳定选区键 | [ScreenshotOverlay.tsx:1077](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/ScreenshotOverlay.tsx#L1077) |
| OCR hook 与延迟调度 | [useOcr.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/useOcr.ts)、[useAutomaticOcr.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/useAutomaticOcr.ts) |
| OCR IPC 与缓存选区裁剪 | [app_commands.rs:286](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/app_commands.rs#L286)、[screenshot.rs:414](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/screenshot.rs#L414) |
| 模型前后处理、后台服务 | [ocr.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/ocr.rs)、[ocr_engine_state.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/ocr_engine_state.rs)、[ocr_spacing.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/ocr_spacing.rs) |
| 底层检测与识别解码 | [vendor/lib.rs:781](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/vendor/paddleocr_rs_onnx/src/lib.rs#L781)、[det.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/vendor/paddleocr_rs_onnx/src/det.rs)、[rec.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/vendor/paddleocr_rs_onnx/src/rec.rs)、[decode.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/vendor/paddleocr_rs_onnx/src/decode.rs) |
| 原文与译文划词、对照卡 | [OcrSelectionLayer.tsx](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/OcrSelectionLayer.tsx)、[usePinOcr.tsx:29](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/usePinOcr.tsx#L29) |
| 翻译任务、反馈、过期控制 | [translationTask.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/translationTask.ts)、[useScreenshotTranslation.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/useScreenshotTranslation.ts) |
| 清洗、合段、本地术语 | [translationTextFilter.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationTextFilter.ts)、[translationParagraphs.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationParagraphs.ts)、[translationGlossary.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationGlossary.ts) |
| 样式采样、遮罩、排版、字体校准 | [translationAppearance.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationAppearance.ts)、[translationTextLayout.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationTextLayout.ts)、[translationFontCalibration.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/translationFontCalibration.ts) |
| 键盘优先级与工具互斥 | [useOverlayKeyboard.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/hooks/useOverlayKeyboard.ts)、[toolbarToolState.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/toolbarToolState.ts) |
| 翻译主按钮和临时浮条 | [AnnotationToolbar.tsx](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/AnnotationToolbar.tsx)、[TranslationQuickBar.tsx](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/TranslationQuickBar.tsx) |
| 面板、划词层、悬浮卡视觉 | [main.css:1812](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/assets/main.css#L1812)、[OcrHoverCard.module.scss](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/OcrHoverCard.module.scss)、[captureNotice.css](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/captureNotice.css) |
| Markdown 与复制辅助 | [ocrToMarkdown.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/ocrToMarkdown.ts)、[copyRecognizedOutput.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/screenshots/screenshot/components/copyRecognizedOutput.ts) |
| 前端翻译契约 | [api/translation.ts](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/api/translation.ts) |
| 后端翻译入口、分批、服务、大模型 | [translation/mod.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/translation/mod.rs)、[blocks.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/translation/blocks.rs)、[providers.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/translation/providers.rs)、[openai.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/translation/openai.rs) |
| 翻译设置与服务验证 | [TranslationSettings.tsx](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src/components/TranslationSettings.tsx)、[translation/settings.rs](https://github.com/luqiangbo/dock-mapper/blob/064065d064522759c5f1c58587e71e3eabacde45/src-tauri/src/translation/settings.rs) |

相关历史测试可作为行为意图的补充证据：`useOcr.test.ts`、`useAutomaticOcr.test.ts`、`translationTask.test.ts`、`useOverlayKeyboard.test.ts`、`ocrBlockPosition.test.ts`、`translationParagraphs.test.ts`、`translationTextFilter.test.ts`、`translationAppearance.test.ts`、`translationFontCalibration.test.ts`、`translationTextLayout.test.ts`、`translationGlossary.test.ts`、`ocrToMarkdown.test.ts` 与 Rust `translation/tests.rs`。本文阅读了相关实现及部分测试，未执行这些测试；测试标题与注释不能覆盖生产调用链中的实际差异。
