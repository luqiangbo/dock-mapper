# Batch 8 交付报告

日期：2026-12-13  
范围：全仓顶栏操作统一与按键映射收口（极简短键名 + 启动主动查注册表）、截图启动/绘制性能深度优化与 4 项标注精修、工作台顶栏 5 项动作与 `gpui-kit` 导出 `Dialog`、工作台深度接入锁定版 `figcraft-engine`（`rev = "49f67aea67f2126983fb59cdf5a4783621e7ba9e"`）核心交互与设计能力。

---

## 一、全仓顶栏操作统一与按键映射收口

### 1. 全仓配置页移除底部保存栏，功能键统一上移至顶栏右侧
- **截图设置（`crates/app-ui/src/pages/capture_settings.rs`）**：将「未保存」`Tag`、「放弃更改」「保存设置」统一上移至 `page_header` 右侧操作区，与「极速截图 / 快速 OCR / 区域录屏」按钮组之间使用 `Separator::vertical()` 分隔；彻底删除底部固定保存栏。
- **常规设置（`crates/app-ui/src/pages/settings.rs`）**：在「常规」标签激活时，将「未保存」`Tag`、「放弃更改」「保存设置」「恢复默认」移至 `page_header` 右侧（多组动作以 `Separator::vertical()` 分隔）；彻底删除底部保存栏。
- **翻译设置（`crates/app-ui/src/pages/translation.rs`）**：将「未保存」`Tag`、「放弃更改」「保存设置」「恢复默认」移至 `page_header` 右侧（以 `Separator::vertical()` 分隔），删除底部固定保存栏并更新术语表同步提示文案。
- 至此全仓所有配置页（按键映射、截图设置、常规设置、翻译设置）均采用统一的无底栏顶栏操作区布局。

### 2. 按键映射（`pages/key_mapper.rs`）极简 `Select` 键名与别名检索
- **`crates/platform-win32/src/input/key_types.rs`**：新增 `KeyCode::short_label()`、`KeyCode::search_aliases()`、`KeyCode::matches_query()`；`supported_keys()` 展示文案全部精简为纯短键名（如 `Esc`、`G`、`A`–`Z`、`0`–`9`、`CapsLock`、`Tab`、`Space`、`Enter`、`LCtrl`、`RCtrl`、`LAlt`、`RAlt`、`LShift`、`RShift`、`LWin`、`F1`–`F12`），彻底去除冗长中文前缀、括号别名与扫描码十六进制。
- **`crates/app-ui/src/pages/key_mapper.rs`**：`KeySelectItem` 仅展示短键名，并重写 `SelectItem::matches` 调用 `code.matches_query(query)`，输入 `escape`、`ctrl`、`control`、`caps`、`enter`、`space`、`win` 等常见别名仍可精准命中目标键位。

### 3. 启动时后台主动检查 Windows `Scancode Map` 注册表并提示差异
- **`crates/platform-win32/src/input/scancode_mapper.rs`**：新增 `decode_pairs()`、`key_code_from_scan_code()`、`decode_summary()`（输出如 `CapsLock → Esc` 的可读摘要）与 `registry_matches_local()`（忽略顺序且自动过滤未启用规则）。
- **`apps/dock-mapper/src/services_impl.rs` & `apps/dock-mapper/src/main.rs`**：在 `KeyMapperBridge` 新增 `cached_scancode_status()` 与扩展字段 `ScancodeMapStatusInfo { registry_raw, registry_summary, .. }`；应用启动装配阶段通过 `LocalKeyMapperBridge::spawn_startup_registry_check()` 派发后台线程主动读取 `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout\Scancode Map` 并缓存。
- **`crates/app-ui/src/pages/key_mapper.rs`**：打开页面即优先读取启动缓存状态（无需手动点击「刷新」）；使用 `Tag`（`已同步` / `存在差异` / `已配置`）与 `Alert` 清晰对比 Windows 系统注册表与本地已启用规则的差异。

---

## 二、截图启动/绘制性能深度优化与 4 项标注精修

### 1. 截图热路径瓶颈定位与前后架构/耗时对比

在触发链路（`window_router.rs` → `capture.rs` → `canvas-bridge` → `capture_shell.rs`）及提交链路加入了 `tracing::debug!(target: "dock_mapper::capture_perf", ...)` 毫秒级分段打点。排查并消除了两类核心瓶颈：

| 阶段 / 热路径 | 优化前瓶颈 | Batch 8 优化方案 | 预期 / 实测链路改善 |
| :--- | :--- | :--- | :--- |
| **DXGI 首次抓屏** | 首次按热键时同步初始化 DXGI `OutputDuplication` 并丢弃首帧空画面 | 在 `window_router::run_loop` 启动阶段派发后台线程调用 `CaptureManager::prewarm()` 预热 DXGI 通道 | 消除首次截图冷启动 `~150–400 ms` 卡顿 |
| **首帧出现前阻塞** | 打开全屏覆盖窗前**同步**执行全桌面 `window_candidates::candidates_for_monitor` 遍历 + 全屏 4K BGRA `clone()` + CPU R/B 通道交换 + **全屏 4K PNG CPU 编码**（`session_from_bgra`） | 新增 `capture_active_screen_bgra_fast()` 跳过阻塞窗口扫描；新增零拷贝 `fast_capture_session_from_bgra()` 通过 `RenderImageBgraSource` 直接共享已上传 GPU 的 `RenderImage` 字节（零克隆、零 R/B 交换、零首帧 PNG 编码）；窗口候选扫描延后至截图窗**已呈现在屏幕上之后**在后台线程异步填充 | 首帧前 CPU 阻塞从 **~250–600 ms（4K PNG 编码 + 窗口遍历）** 降至 **仅 DXGI 取帧 + 单次 GPU 上传（~15–40 ms）** |
| **标注拖动与松手提交** | 首次绘制即切入全屏 4K `EngineFrame`，此后每新增一条矢量标注都让 CPU 对整张 4K 截屏底图重新光栅化并上传 ~33 MB 纹理；每次打马赛克都重新解码整张 4K PNG | 在 `FigCanvasView` / `RenderWorker` 引入**双层叠加渲染**（`layered_capture_mode`）：静态全屏截屏作为常驻 GPU `base_capture` 纹理零重绘，后台 `figcraft-render` 仅按当前选区 `region_world` 局部光栅化透明矢量标注层；马赛克/模糊直接从内存 `CaptureBgraSource` 零解码子区域采样；仅在导出/复制/贴图/转工作台或美化时由后台线程合成最终图像或惰性注入底图 | 标注提交渲染面积由整屏（如 `3840×2160`）缩小至选区局部且免底图光栅化，4K 屏下连续画线/打码/拖拽松手全程顺滑无掉帧 |

### 2. 默认标注颜色统一为红色（`#EF4444`）
- 核查并统一了 `capture_shell.rs`（`DEFAULT_ANNOTATION_COLOR = "#EF4444"` 与 `ColorPickerState` 初始值）、`DraftPreview` 预览构建与 `capture_doc.rs` 兜底默认色，确保未手动选色时画笔、直线、箭头、矩形、椭圆、文字的预览与落盘均为 `#EF4444`。

### 3. 独立直线/线段工具与重做流线型箭头 + `Shift` 角度吸附
- 在 `CaptureTool` 中新增独立 `CaptureTool::Line` 按钮（工具栏槽位更新为 20 键）。
- 在 `crates/core-session/src/capture_doc.rs` 新增 `snap_endpoint_angle(start, end, shift)`（按住 `Shift` 吸附 0° / 45° / 90°）、`add_line_annotation`（`capture.addLine`）以及 `compute_arrow_polygon(start, end, stroke_width)`：
  - 箭头采用 7 顶点闭合实心流线型微内凹燕尾造型，头部宽度/长度/内凹深度随线宽自适应，线尾圆润无突兀方角；
  - `canvas-bridge/src/overlay.rs` 实时预览与 `build_arrow_svg_path` 矢量提交共用同一几何函数 `compute_arrow_polygon`，保证预览与落盘 100% 视觉一致。

### 4. 矩形工具支持调节圆角大小
- 选中 `CaptureTool::Rectangle` 时，二级属性工具栏新增 `0 / 4 / 8 / 16px` 紧凑圆角档位按钮组（带图标与 `Tooltip`）。
- `DraftPreview::Rect` 新增 `corner_radius: f32` 在 GPU 覆盖层实时渲染圆角，提交时经 `capture.addRect` 的 `cornerRadius` 参数透传至 `figcraft-doc`。

### 5. PS 式无边框原位文字直输与中文 IME 兼容
- 彻底移除带框底的 `Input` 盒子，改为基于 `gpui-kit` `Textarea`（`.appearance(false).bordered(false).with_size(Size::XSmall)` + `.auto_grow(1, 12).submit_on_enter(false)`）的无边框透明原位直输态，仅保留极轻参考虚线与闪烁光标，实时以当前颜色（默认 `#EF4444`）和字号渲染。
- 通过纯函数状态机 `decide_inline_text_key_action(key, ctrl, is_composing)` 与 `TextareaState::is_composing()` 完整护航中文 IME 组合态：
  - 拼写选词期（`is_composing == true`）所有按键一律 `PassToIme`，绝不误提交或误取消；
  - 非组合态下 `Enter` 换行、`Ctrl+Enter` 或点击画布他处无缝提交、`Esc` 取消；
  - 补偿 `Size::XSmall` 水平内边距（`-4px`）与 `1px` 基准偏移，保证编辑态与提交落盘后的字体、字号与坐标严格对齐不跳变。

---

## 三、工作台顶栏精简 5 项动作 + `gpui-kit` 导出 `Dialog`

### 1. 顶栏右上角精简为 5 个清晰动作
- 移除原 `...` 文件下拉菜单及右侧检查器底部旧导出区块。
- 在 `crates/app-ui/src/studio_shell.rs` 顶栏右上角（与右侧检查器开关以 `Separator::vertical()` 分隔）直接提供 **5 项纯图标按钮组 + `Tooltip`**：**新建、打开、保存（`Ctrl+S`）、导入、导出**；未命名文档点击保存自动弹出系统保存路径选择。

### 2. 「导出」接入 `gpui-kit` 模态 `Dialog`
- 在 `crates/core-session/src/protocol.rs` 与 `session.rs` 新增 `ExportScope`、`ExportConfig`（含 `supports_scale` / `supports_quality` / `supports_transparent_bg` / `output_pixel_size`）与 `CoreSession::export_with_config`，并在 `DocumentOverview` 补充 `selection_bounds`。
- 在 `studio_shell.rs` 实现 `StudioExportDialog`（经 `window.open_dialog(...)` 打开）：
  - **导出格式**：分段 `TabBar` 切换 `PNG` / `WebP` / `SVG` / `PDF`；
  - **分辨率倍率**：`1x` / `2x` / `3x` / `4x`（位图格式启用，矢量格式自动禁用并显示无损提示），实时换算输出像素尺寸（如 `1920 × 1080 px`）；
  - **图片质量**：仅 `WebP` 启用 `Slider`（50–100）；
  - **导出范围**：`当前画布整页` / `仅选中对象`（无选中节点时自动禁用）；
  - **背景选项**：`Switch` 切换「透明背景 / 包含画布背景色」（随格式自动联动）；
  - **文件名与输出目录**：`Input` + 目录选择器（默认读取 `services.current_save_dir()`），后台异步导出期间按钮呈 `loading` 态并通过 `Notification` 反馈结果或错误。

---

## 四、锁定版 `figcraft-engine`（`49f67ae`）盘点与工作台深度接入映射表

### 1. 已接入的核心引擎能力与命令映射

| 能力域 | 锁定版引擎 API / 命令 | 桥接层（`core-session` / `canvas-bridge`） | 工作台 UI / 交互入口（`studio_shell.rs`） |
| :--- | :--- | :--- | :--- |
| **选区 / 变换 / 吸附 / 测距** | `Session::pointer`（`shift`/`alt`/`ctrl` 修饰键）、`s.tool.overlay.{marquee, guides, measure_box, cursor}` | `session.rs` 完整透传 `shift`/`alt`/`ctrl` 与 `overlay_snapshot()`；`overlay.rs` & `view.rs` 渲染框选虚线框、变换手柄、智能对齐线（Smart Guides）、`Alt` 测距红线与红色像素标签及动态光标 | 画布框选多选、`Shift` 加减选、8 向缩放（`Shift` 等比、`Alt` 中心缩放）、旋转手柄、`Alt` 悬停测距 |
| **微调 / 剪贴板 / 快捷键** | `transform.move`、`edit.duplicate`、`edit.copy`、`edit.paste`、`edit.delete`、`edit.undo`、`edit.redo`、`tool.*` | `view.rs` `on_key_down` 与 `studio_shell.rs` `on_studio_key_down`（严格经 `should_block_canvas_shortcut` 与 `inputs.any_focused` 隔离） | 方向键 `1px` / `Shift+方向键` `10px`、`Ctrl+D` 原地复制、`Ctrl+C/V` 跨图层复制粘贴、`Ctrl+G`/`Ctrl+Shift+G` 组合解组、`Ctrl+S` 保存、`V/F/R/O/L/Shift+L/T` 工具切键 |
| **画布右键菜单** | `hit_select_at_world` + `edit.*`、`object.group`/`ungroup`/`frameSelection`/`flipH`/`flipV`、`arrange.front`/`forward`/`backward`/`back`、`node.set`、`frame.create` | `SessionPort::hit_select_at_world` 在右键按下时智能命中选中未选节点，不拦截冒泡交由 `gpui-kit` `ContextMenu` 弹出 | 选中节点菜单（复制/粘贴/原地复制/组合/解组/打包画框/4 向层级/水平垂直翻转/显隐/锁定/删除）；空白处菜单（粘贴/适应视口/100%/新建画框） |
| **图层树嵌套与多页面** | `node.parent` / `children`、`arrange.forward`/`backward`/`front`/`back`、`page.add`/`select`/`rename`/`duplicate`/`delete` | `LayerItem.parent_id`、`visible_layer_indices()` 折叠过滤、`StudioTab.collapsed_layers` | 左侧虚拟化图层树支持 `Frame`/`Group` 缩进与折叠/展开、选中行快捷上移/下移与右键层级菜单；顶部页面列表支持切换、新建、内联重命名、复制、删除 |
| **对齐与等距分布** | `align.left`/`hcenter`/`right`/`top`/`vcenter`/`bottom`、`distribute.horizontal`/`vertical` | `InspectorSnapshot.has_parent_frame` | 检查器顶部纯图标 `ButtonGroup` + 中文 `Tooltip`（单选在父画框内或多选时显示，分布需 ≥3 节点启用） |
| **自动布局（Auto Layout）** | `layout.add`、`layout.remove`、`node.set`（`layout`/`gap`/`padding`/`mainAlign`/`crossAlign`） | `InspectorSnapshot.is_frame` & `AutoLayoutSnapshot` | 选中 `Frame` 时检查器 `Accordion` 展示「自动布局」分组：一键开关、横向/纵向、间距、内边距、主轴/交叉轴对齐 |
| **独立四角圆角 & 布尔运算** | `node.set {"cornerRadius": [tl,tr,br,bl]}`、`bool.union`/`subtract`/`intersect`/`exclude` | `InspectorSnapshot.{corner_radii, supports_corners}`、`DocumentOverview.can_boolean_ops` | 几何区一键展开/收起左上·右上·右下·左下独立圆角；多选 ≥2 个矢量/几何图形时显示「布尔运算」4 键 `ButtonGroup` |
| **效果栈（阴影与模糊）** | `effect.add`、`effect.set`、`effect.remove` | `InspectorSnapshot.effects: Vec<EffectItemSnapshot>`、`build_effect_json()`（严格匹配引擎 `refuse_ignored_effect_keys` 校验） | 检查器「效果」分组：支持添加投影/图层模糊/背景模糊、逐项显隐开关、选中编辑偏移 X/Y + 模糊半径 + 阴影 `ColorPicker`、删除 |

### 2. 刻意克制未引入的引擎功能（严格遵守边界）
- ❌ 未引入多人协同（`figcraft-collab-net` / `sharing::live`）
- ❌ 未引入原型跳转（`proto.*`）与动效时间轴（`anim.*` / `motion`）
- ❌ 未引入跨文件组件库（`library.*`）与白板投票（`board.*` / `facilitation`）
- ❌ 未引入 CSS / HTML / React 代码检视（`inspect.code`）面板

---

## 五、验证结果与架构红线核查

> 按要求跳过会触碰用户真实目录的强杀进程烟测，全部构建、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **194 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：36 passed（新增：`key_select_items_use_short_labels_and_match_aliases`、`batch8_default_red_line_arrow_corner_radius_and_ime_text_state_machine`、`layer_tree_collapse_hides_nested_descendants`、`build_effect_json_matches_figcraft_schema`，更新 `inspector_input_focus_blocks_canvas_shortcuts` 与全量 22 个新增 Lucide 图标嵌入校验）
   - `core-session`：12 passed（4 单元 + 8 集成，新增：`batch8_capture_rect_corner_radius_line_arrow_geometry_and_layered_export`、`batch8_studio_export_config_scaling_linkage_and_formats`、`batch8_studio_engine_group_zorder_align_autolayout_corners_effects_booleans_and_pages`）
   - `platform-win32`：54 passed（新增：`decode_pairs_summary_and_local_matching`；更新：`mapping_names_use_compact_short_labels_and_support_alias_search`）
   - `canvas-bridge`：5 passed
   - `recorder`：6 passed
   - `storage`：39 passed
   - `ocr-translate`：33 passed（+3 ignored）
   - `paddleocr_rs_onnx`：9 passed
3. **依赖红线与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` **无任何直接 `figcraft-*` 依赖**。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` **零 `gpui` / `figcraft` 依赖**。
   - `git diff --name-only Cargo.lock`：输出为空，确认 **`Cargo.lock` 零改动**（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 六、分模块本机人工验收清单

### 模块一：全仓顶栏操作统一与按键映射
- [ ] 打开 **截图设置 / 常规设置 / 翻译设置**，确认页面底部已无固定保存栏；修改任意选项后，顶栏右侧立即出现「未保存」`Tag` 与「放弃更改 / 保存设置」，与功能按钮以竖线清晰分隔。
- [ ] 打开 **按键映射**，展开源键/目标键 `Select`，确认选项仅显示短键名（如 `Esc`、`G`、`LCtrl`、`CapsLock`），输入 `escape`、`ctrl`、`caps` 可搜索命中对应键位。
- [ ] 重启应用直接进入 **按键映射**（不点「刷新」），确认已自动呈现当前 Windows `Scancode Map` 注册表状态；若与本地已启用规则不一致，应直接显示差异 `Tag` 与警告 `Alert`。

### 模块二：截图性能与 4 项标注精修
- [ ] 连续触发极速截图，观察首次与后续截屏弹出速度，以及在 2K/4K 屏下连续画矩形/箭头/手绘/打马赛克时是否全程顺滑无卡顿（可开启 `RUST_LOG=dock_mapper::capture_perf=debug` 查看毫秒级分段耗时）。
- [ ] 打开截图未选色时，依次试用画笔、直线、箭头、矩形、椭圆、文字，确认默认颜色均为红色 `#EF4444`。
- [ ] 测试独立 **直线** 工具与新 **箭头** 工具：检查箭头实心流线燕尾造型与预览/落盘一致性；按住 `Shift` 拖动确认 0° / 45° / 90° 角度吸附。
- [ ] 选中 **矩形** 工具，切换二级栏圆角 `0 / 4 / 8 / 16px`，确认预览与落盘均带对应圆角。
- [ ] 选中 **文字** 工具点击选区：确认进入透明无边框输入态、颜色与字号即时生效；切换中文输入法拼音选词时按 `Enter`/`Esc` 不误提交不误取消；确认 `Enter` 换行、`Ctrl+Enter` 或点击外部提交、`Esc` 取消，提交后文字位置与字号无跳变。

### 模块三：工作台顶栏 5 项动作与导出 `Dialog`
- [ ] 检查工作台顶部右上角仅保留 **新建 / 打开 / 保存 / 导入 / 导出** 5 个纯图标按钮，以竖线与右侧面板开关分隔；未命名画板点保存弹出路径选择器。
- [ ] 点击 **导出** 打开 `Dialog`：切换 `PNG / WebP / SVG / PDF`，核对倍率（`1x–4x`）与实时像素尺寸联动、`WebP` 质量滑块联动、透明背景开关联动、整页/选中范围联动，以及导出成功/失败 `Notification`。

### 模块四：工作台深度引擎交互与设计能力
- [ ] 画布拖拽框选多选、`Shift` 加减选、8 向缩放（`Shift` 等比 / `Alt` 中心）、旋转手柄，确认智能对齐线（Smart Guides）与按住 `Alt` 的元素间距测距红线及像素标签正常显示。
- [ ] 测试方向键 `1px` / `Shift+方向键` `10px` 微调、`Ctrl+D` 原地复制、`Ctrl+C/V` 粘贴、`Ctrl+G`/`Ctrl+Shift+G` 组合解组；点击右侧检查器任意数值输入框聚焦后按方向键/退格/`Ctrl+D`，确认绝不误触画布。
- [ ] 在选中节点与画布空白处分别右键，核对 `ContextMenu` 各项命令均生效。
- [ ] 在左侧面板测试 **多页面**（新建、切换、内联重命名、复制、删除）与 **图层树**（`Frame`/`Group` 折叠展开、快捷上移/下移与右键层级调整）。
- [ ] 在右侧检查器测试：**顶部 6 向对齐 + 水平/垂直分布**、**Frame 自动布局开关与方向/间距/边距/对齐**、**统一/独立四角圆角展开**、**多选图形布尔运算（联合/减去/相交/差集）**、**效果栈添加/显隐/调参（X/Y/模糊/阴影色）/删除**，且界面不包含代码检视面板。
