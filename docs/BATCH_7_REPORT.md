# Batch 7 交付报告

日期：2026-12-13  
范围：顶栏主题误触修复与精简、去除冗余红点与初始未保存误报、截图标注核心修复与手绘/马赛克 Z-Order/HUD 重构、工作台底部居中悬浮图标栏、翻译双富文本框升级、历史/剪贴板瀑布流重构、全仓 `ColorPicker`/`Select` 与 `gpui-kit 0.13.0` 组件深度接入、文案中文化精简。

---

## 一、顶栏点击误触放大缩小根因与默认浅/深主题精简

### 1. 根因分析
核对本机 `gpui-component-0.13.0/src/title_bar.rs`（L565–L594）与 `gpui-fast-windows-0.1.22/src/events.rs`（L993–L1010）：
- `TitleBar` 将所有子元素置于 `h_flex().id("bar").window_control_area(WindowControlArea::Drag)` 容器内部；
- Windows 侧 `WM_NCHITTEST` 在命中列表中一旦发现 `WindowControlArea::Drag` 的 hitbox 即返回 `HTCAPTION`；
- `Button::render` 在 `on_any_mouse_down` 仅调用 `window.prevent_default()` 而未调用 `cx.stop_propagation()`，导致 `handle_nc_mouse_down_msg` 放行至 `DefWindowProcW(WM_NCLBUTTONDOWN / WM_NCLBUTTONDBLCLK, HTCAPTION)`——单击被系统标题栏拖拽循环吞掉 `MouseUp`，连续点击直接触发窗口最大化/还原。

### 2. 修复与精简
- 在 `crates/app-ui/src/main_shell.rs` 将顶栏右侧交互区包裹在独立容器 `.id("titlebar-actions").h_full().occlude().on_mouse_down(MouseButton::Left, |_, window, cx| { window.prevent_default(); cx.stop_propagation(); })` 中：`.occlude()`（`HitboxBehavior::BlockMouse`）在 hit-test 阶段截断向 `"bar"` 的 `Drag` 区域穿透，使 Windows 返回 `HTCLIENT`，同时阻止鼠标按下冒泡。
- 删除 `crates/app-ui/src/theme_presets.rs`，移除顶栏调色板 `Popover` 及设置页多套配色卡片；在 `crates/app-ui/src/lib.rs` 新增 `apply_default_theme_and_font` 与 `toggled_theme_mode`，全仓固定使用 `gpui-kit` 默认 **Default Light / Default Dark**（`storage/src/config.rs` 仍保留历史 `theme_name` 反序列化兼容）。
- 顶栏右侧仅保留单一**浅色 / 深色一键切换图标按钮**（亮色显示月亮图标，深色显示太阳图标），点击立即持久化并广播同步全部窗口；设置页保留「浅色 / 深色 / 跟随系统」。

---

## 二、移除多余小红点与修复新建空白画板初始 dirty 误报

- 移除了 `crates/app-ui/src/main_shell.rs` 侧栏「工作台」入口、`crates/app-ui/src/studio_shell.rs` 标签前以及 `crates/app-ui/src/record_capsule.rs` 录制状态处的 `Badge::new().dot()`（录制指示灯改为纯圆点 `div`）。
- **空白画板初始 dirty 根因**：`CoreSession::new_named` 此前先调用 `Session::new()`（标题 `"Untitled"`），再调用 `execute("file.rename", ...)`，后者克隆 `ds.doc` 导致 `!Arc::ptr_eq(&ds.doc, &ds.saved_doc)` 立即为 `true` 并产生一条多余 Undo 记录。
- **修复**：在 `crates/core-session/src/session.rs` 改为 `Session::with_document(Document::new(trimmed))`，新建空白画板初始 `dirty == false` 且 `can_undo == false`（新增单测 `new_named_blank_board_starts_clean_not_dirty` 验证）。

---

## 三、截图核心修复（绘制无效果 + 二级工具 + 手绘红色 + 马赛克沉底 + 居中 HUD）

### 1. 「点击绘制没效果」根因与全链路修复
排查确认造成绘制无效/失灵的 5 处根因并已全部修复：
1. **未切入引擎渲染态**：首次绘制提交前必须调用 `enter_engine_if_needed()` 并切换渲染源，避免画布仍停留在静态 `RawCapture` 纹理。
2. **文字与图形命令未落地**：此前 `Text` 工具仅转发 `tool.text` 产生空字符串节点且未桥接键盘输入；矩形/箭头依赖间接指针回放导致默认灰底细黑边且忽略双击。现改为在 `crates/core-session/src/capture_doc.rs` 提供确定性命令 `capture.addRect`、`capture.addEllipse`、`capture.addArrow`、`capture.addFreehand`、`capture.addText`、`capture.addMosaic`，并在 `crates/app-ui/src/capture_shell.rs` 为文字工具提供原位浮动 `Input` 输入框（回车提交、`Esc` 取消）。
3. **拖拽划过 HUD 丢弃 `MouseUp`**：`isolate_hud_events` 原先在 HUD 区域吞掉 `MouseUp`，导致拖拽标注/选区松手后粘连。现改为仅在无进行中绘制/框选时拦截点击，并在窗口/HUD 抬起时均正确提交。
4. **选区确认后编辑体验**：补齐 8 向手柄缩放、选区内平移、光标形态反馈与分层 `Esc`（退出输入 → 返回选区态 → 取消选区 → 关闭截图窗）。
5. **坐标换算统一**：拖动预览（`DraftPreview`）在视口逻辑坐标实时 GPU 绘制，提交时按 `scale_factor` 与选区/画布原点准确换算为 `figcraft-doc` 世界坐标。

### 2. 默认红色、平滑手绘与二级属性工具栏
- 截图标注（画笔、矩形、椭圆、箭头、文字）默认颜色统一为高对比红色 `#EF4444`。
- 新增自由手绘（`CaptureTool::Brush`）工具：对指针轨迹执行点距抽稀（`smooth_freehand_points`）并转为中点二次贝塞尔 SVG 路径（`build_smooth_svg_path`，圆帽/圆角连接）；同步优化矢量箭头头部比例（`build_arrow_svg_path`）。
- 激活任意绘制工具或美化面板时，紧邻主工具栏自动展开**二级属性工具栏**，统一接入 `gpui-kit` `ColorPicker`（`featured_colors` 含红/黄/蓝/绿/黑/白等常用色）、线宽档位（细/中/粗）、描边/填充切换、文字字号、马赛克/模糊模式与块大小调节。

### 3. 马赛克/模糊永久沉底（Layer Z-Order）
- 在 `crates/core-session/src/capture_doc.rs` 新增 `mosaic_insert_index(doc, page)` 与 `is_capture_mosaic_node`：
  - 当页面存在底图 `Screenshot` Frame 时，所有马赛克/模糊层（真像素块采样的 `CaptureMosaic` PNG 贴图及 `CaptureMosaicBlur`）强制以 `index = insert_idx` 插入至 `[底层截屏原图] -> [全部马赛克/模糊层] -> [全部矢量标注]`；
  - 无论先画箭头再打马赛克，还是先打马赛克再画箭头，马赛克层均严格位于矢量标注之下，绝不模糊已画箭头/方框/文字（单测 `mosaic_always_stays_below_vector_annotations_in_both_orders` 覆盖两种顺序）；
  - 非截图的 Studio 画板无 `Screenshot` Frame 时，`capture.addBlur` 保持追加顶层并自动选中 `BlurMask`，兼容 Studio 既有测试与模糊遮罩交互。

### 4. HUD 居中定位、右上角状态胶囊与中性复制按钮
- 主工具栏与展开的二级属性工具栏均以**当前选区水平中线居中**（`sel_x + sel_w / 2.0`），按「选区下方 → 选区上方 → 选区内底部」自动翻转并钳制在工作区内。
- 状态提示 `message` 改为紧凑胶囊，**动态跟随选区右上角**（与左上角尺寸徽章对称、自动避让防重叠、边缘向内钳制），失败态仍保留一键「重试」。
- 取消「复制到剪贴板」按钮的默认高亮色，回归中性 HUD 按钮样式；仅当前激活的标注工具及打开中的美化面板高亮显示。

---

## 四、工作台（`studio_shell.rs`）底部居中悬浮纯图标工具栏

- 移除原画布顶部的横向文字工具条与底部整条 `StatusBar`，最大化画布可用面积。
- 顶部仅保留极简标签栏、左侧图层面板开关、文件操作 `DropdownMenu`（新建/打开/保存/另存/导入 SVG/导出 PNG·WebP·SVG·PDF）与右侧检查器开关。
- 在画布下部居中放置**固定悬浮胶囊栏**（`popover` 语义表面 + 边框 + 阴影），通过 `ButtonGroup`、`ToolbarGroup` 与 `Separator::vertical()` 聚合：
  - 工具组：选择、画框、矩形、椭圆、直线、箭头、文字、模糊（纯图标 + 中文名称与快捷键 `Tooltip`）；
  - 历史组：撤销、重做；
  - 缩放组：缩小、等宽缩放百分比/100%、放大、适应视口。

---

## 五、全仓 `ColorPicker` 与 `Select` 统一接入

- **`ColorPicker` 全仓统一**：
  - `crates/app-ui/src/studio_shell.rs`：填充色、描边色、文字色、画布背景色全部使用 `gpui_kit::component::color_picker::ColorPicker` 并与 `SessionPort` 双向同步，移除手写色块按钮。
  - `crates/app-ui/src/capture_shell.rs`：截图标注颜色与美化背景色统一走 `ColorPicker`（支持 `featured_colors` 与完整色板，在 HUD 浮层内事件隔离不穿透）。
- **`Select` 全仓规范接入**：
  - `crates/app-ui/src/pages/translation.rs`：源语言（自动/中/英/日/韩）、目标语言（中/英/日/韩）与 5 套长文本样式预设；
  - `crates/app-ui/src/pages/settings.rs`：UI 界面字体常用下拉（保留自定义输入回退）；
  - `crates/app-ui/src/pages/capture_settings.rs`：录屏输出格式（`MP4 H.264` / `WebP 动图`）与常用帧率档位（`15/24/30/60 FPS`）；
  - `crates/app-ui/src/pages/key_mapper.rs`：可搜索源键/目标键 `Select`；
  - `crates/app-ui/src/studio_shell.rs`：检查器字体下拉 `Select`。

---

## 六、翻译连通性升级、历史/剪贴板瀑布流与按键映射对齐

1. **翻译页（`crates/app-ui/src/pages/translation.rs`）**：
   - 支持中 / 英 / 日 / 韩语言选择 + 一键互换图标按钮；
   - 提供 5 套长文本预设（技术文档长段落、软件界面多行文案、中英混排报错日志、日语功能说明、韩语日常对话）；
   - 双栏多行富文本框（`TextareaState` + `Textarea`，宽屏并列/窄屏堆叠），右侧只读译文区配 `Clipboard` 一键复制与下方耗时状态 `Alert`。
2. **截图历史与剪贴板历史瀑布流（`history.rs`、`clipboard.rs`）**：
   - `masonry_columns_for_width` 按容器宽度与断点动态切换列数（`Compact` 1–2 列、`Medium` 2–3 列、`Expanded` 3–4 列），`distribute_masonry_columns` 按预估高度（截图真实宽高比、剪贴板图片宽高比或文本行数）贪心分配至当前最短列；
   - 截图缩略图与原图路径均在后台线程加载时预解析缓存，绘制回调零查库零磁盘探测；
   - 截图卡片点击打开 `Dialog` 大图预览（窄屏为 `Sheet`），内置 `DescriptionList` 元数据、快捷操作及 `Clipboard` 一键复制 OCR/二维码文本；
   - 剪贴板瀑布流按类型（文本/代码/链接/图片/颜色，自动识别 Hex 色块与 URL）差异化排布，卡片右上角集成 `Clipboard` 一键复制与收藏按钮，双击或右键可打开 `Dialog` 只读 `Textarea` 查看全文。
3. **按键映射页顶栏对齐（`crates/app-ui/src/pages/key_mapper.rs`）**：
   - 将运行时映射开关、「保存规则/保存修改」、「刷新」、「应用到系统」、「还原」统一移至 `page_header` 右侧操作区，与全仓页面风格一致。

---

## 七、文案精简与全仓彻底中文化汇总

- 精简 `history.rs`、`clipboard.rs`、`key_mapper.rs`、`capture_settings.rs`、`settings.rs`、`translation.rs`、`dashboard.rs` 的多余副标题、说明段落与啰嗦开关描述（提示收敛至 `Tooltip`）。
- 消除残留英文文案：`Quick Paste` → `快捷粘贴`、`N/A` → `不可用`、Studio 检查器节点类型/属性标签（`填充`/`描边`/`宽`/`高` 等）与设置页日志级别筛选（`全部`/`信息`/`警告`/`错误`）全部中文化；仅保留通用缩写与键名（`OCR`、`MP4`、`WebP`、`FPS`、`CPU`、`GPU`、`SVG`、`PNG`、`PDF`、`Hex`、`Ctrl+C`、`Esc` 等）。

---

## 八、`gpui-kit 0.13.0` 组件深度盘点表

| 组件 / 模块 | 状态 | 接入位置 / 跳过理由 |
| :--- | :--- | :--- |
| `Clipboard` | ✅ 已接入 | 翻译译文区、剪贴板瀑布流卡片与详情弹窗、截图历史 OCR/二维码结果、截图二维码浮层、设置页日志详情 |
| `ColorPicker` | ✅ 已接入 | 工作台填充/描边/文字/画布背景色、截图标注色与美化背景色 |
| `Select` | ✅ 已接入 | 翻译源/目标语言与长文本预设、设置页字体、截图设置录屏格式/帧率、按键映射键位、工作台字体 |
| `Textarea` / `Input` | ✅ 已接入 | 翻译双栏多行富文本框、剪贴板长内容只读查看弹窗、截图原位文字输入与全仓搜索框 |
| `Dialog` / `AlertDialog` | ✅ 已接入 | 截图历史大图预览弹窗、剪贴板长内容/图片详情弹窗、全仓删除/清空/提权二次确认 |
| `Sheet` | ✅ 已接入 | 截图历史窄屏（`Compact`）详情抽屉 |
| `ButtonGroup` / `Toolbar` / `ToolbarGroup` | ✅ 已接入 | 工作台底部居中悬浮纯图标工具栏与缩放胶囊 |
| `DropdownMenu` / `ContextMenu` | ✅ 已接入 | 工作台文件菜单、历史与剪贴板卡片右键菜单 |
| `DescriptionList` | ✅ 已接入 | 截图历史详情元数据、仪表盘硬件概览 |
| `Accordion` / `GroupBox` / `Resizable` | ✅ 已接入 | 工作台检查器、设置与功能分区、工作台三栏可拖拽布局 |
| `AreaChart` / `LineChart` / `Progress` / `ProgressCircle` | ✅ 已接入 | 仪表盘系统监控实时曲线与负载环 |
| `Alert` / `Notification` / `Empty` / `Skeleton` / `Tag` / `TabBar` / `Switch` / `Slider` / `Table` / `Kbd` / `Spinner` / `Separator` / `Sidebar` / `TitleBar` | ✅ 已接入 | 全仓各页面与浮窗 |
| `DatePicker` / `Calendar` | ⏭ 跳过 | 当前时间筛选为快捷时间窗（24h/7d/30d），无日期表单需求 |
| `Dock` | ⏭ 跳过 | 架构守则限定仅 4 类窗口，工作台采用固定三栏 + 悬浮栏更轻量可控 |
| `WebView` | ⏭ 跳过 | 仓库红线明确废弃 WebView 栈，纯 Rust 渲染 |
| `Toggle` | ⏭ 跳过 | 截图/工作台工具按钮采用 `Button` + `Selectable::selected` / HUD `ButtonVariant` 视觉更统一且支持 `ButtonGroup` 组合 |

---

## 九、验证结果

1. **静态编译**：`cargo check --workspace --locked` —— **0 错误，0 警告**。
2. **全工作区单测与集成测试**：`cargo test --workspace --locked` —— **186 passed, 0 failed**（含新增单测：默认浅/深快速切换、空白画板初始非 dirty、手绘抽稀平滑与二次贝塞尔路径、马赛克双顺序 Z-Order 沉底、截图选区居中/右上角状态胶囊定位、8 手柄拖拽与草稿预览、翻译中英日韩互换与长文本预设、历史与剪贴板瀑布流列数与最短列分配、`AllAssets` 图标完整性）。
3. **依赖红线核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：无任何 `figcraft-*` 直接依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none`：无 `gpui` 与 `figcraft`。
   - `git diff --name-only Cargo.lock`：无改动（`ort` / `ort-sys` 保持 `2.0.0-rc.12`，零新增依赖）。
4. **真机启动烟测**：
   - `target/debug/dock-mapper.exe`：启动运行 3 秒存活（`pid=19780`, 工作集 `130.8 MB`），零栈溢出、零崩溃，干净退出。
   - `target/release/dock-mapper.exe`：启动运行 3 秒存活（`pid=20732`, 工作集 `101.1 MB`），零栈溢出、零崩溃，干净退出。

---

## 十、人工验收清单

- [ ] **顶栏主题切换**：连续单击/快速双击顶栏右上角浅色/深色图标，确认稳定切换全仓默认浅/深色，绝不触发窗口拖动或最大化/还原。
- [ ] **红点与未保存态**：打开主窗口与工作台新建空白画板，确认侧栏与标签均无小红点，且新画板关闭不误报未保存。
- [ ] **截图标注与马赛克 Z-Order**：
  - 框选区域后分别使用自由画笔（默认红）、矩形、椭圆、箭头、文字（原位输入回车提交），确认拖动实时预览且松手立即呈现；
  - 依次测试「先画红色箭头再打马赛克」与「先打马赛克再画红色箭头」，确认马赛克始终在箭头下方、绝不糊掉箭头；
  - 拖动选区边缘/靠近屏幕顶部底部时，确认主/二级工具栏始终随选区水平居中自动翻转、提示胶囊跟随选区右上角不遮挡左上角尺寸；
  - 确认「复制到剪贴板」为中性按钮样式，仅激活的标注工具高亮。
- [ ] **工作台底部悬浮纯图标栏**：确认画布顶部无旧工具条、底部无整条状态栏，底部居中悬浮纯图标栏悬停提示中文名与快捷键，填充/描边/文字/画布背景 `ColorPicker` 与字体 `Select` 均实时生效。
- [ ] **翻译连通性测试**：切换 5 套长文本预设与中/英/日/韩互换，核对双栏多行富文本框滚动、译文一键 `Clipboard` 复制与耗时 `Alert`。
- [ ] **历史与剪贴板瀑布流**：拉伸窗口宽度观察列数自适配，点击截图卡片弹出 `Dialog` 大图预览，双击剪贴板卡片弹出全文只读查看，卡片右上角一键复制与收藏正常。
- [ ] **按键映射与截图设置**：确认按键映射主要操作位于顶栏右侧；截图设置录屏格式与帧率下拉 `Select` 保存生效。
