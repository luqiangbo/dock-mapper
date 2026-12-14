# Batch 9 交付报告

日期：2026-12-13  
范围：截图 HUD 精修（彻底移除美化、真数学椭圆贝塞尔预览、主/二级工具栏统一居中栈、右上角状态文案严格右靠齐）、工作台画布缩放闪黑底根治与 GPU 即时重投影节流/停手清晰重绘、工作台直线/箭头风格对齐截图（默认红 `#EF4444` / `4px` / 流线型燕尾箭头 / 实时可调粗细），以及工作台右侧属性检查器扁平常展开与克制效果交互重构。

---

## 一、截图 HUD 精修与移除美化功能

### 1. 彻底移除截图美化功能
- **`crates/app-ui/src/capture_shell.rs`**：删除主工具栏中的「美化」按钮、`BeautifyPreset` 枚举、`beautify_featured_colors()`、`beautify` / `beautify_bg_hex` / `beautify_bar_open` / `beautify_bg_picker` 状态字段与事件订阅、`apply_beautify()` 方法及美化二级属性条分支，主工具栏按钮数更新为 `CAPTURE_TOOLBAR_BUTTONS = 19`。
- **`crates/app-ui/src/icons.rs`**：移除仅用于截图美化的 `ActionIcon::Beautify` 枚举项、图标映射及对应资源内嵌测试条目。

### 2. 修复画圆/椭圆拖动预览为圆角矩形的 Bug
- **`crates/canvas-bridge/src/overlay.rs`**：
  - 删除 `DraftPreview::Ellipse` 原先通过 `paint_quad` + `Corners::all(r)` 近似绘制圆角矩形（stadium）的实现；
  - 新增 `build_ellipse_bezier_path(x, y, w, h)` 与 `paint_ellipse_preview(...)`，基于标准 4 段三次贝塞尔曲线系数 $\kappa = 0.55228475$ 构造严格闭合的数学椭圆路径，并严格遵循本机 GPUI `PathBuilder::cubic_bezier_to(to, control_a, control_b)` 参数顺序，同时支持空心描边（`PathBuilder::stroke`）与实心填充（`PathBuilder::fill`），拖动预览与落盘椭圆几何形态完全一致。

### 3. 下方主工具栏与二级属性条统一居中栈
- **`crates/app-ui/src/capture_shell.rs`**：
  - 将主工具栏与展开后的二级属性条放入同一个非遮挡纵向容器 `v_flex().items_center().gap(px(HUD_GAP))`（仅在可见胶囊本身调用 `isolate_hud_events`），由 Flexbox 自动保证主/二级两栏 100% 彼此居中，不再分别估算宽度计算两个独立的 `left`；
  - 引入 `HorizontalAnchor` 三态定位（`CenterSlot { left, width }` / `ClampLeft` / `ClampRight`）：在选区水平中线 `sel_x + sel_w / 2.0` 两侧空间充足时，以选区中线为对称轴构造精确居中槽位实现零估算漂移；贴近左右边缘时严格钳制在显示器工作区内；
  - 纵向结合主栏 + 二级条总高度 `stack_height`，按「选区下方（主上副下）→ 选区上方（副上主下）→ 选区内底部（副上主下）」自动翻转且不越界。

### 4. 选区右上角状态文案严格右靠齐
- **`crates/app-ui/src/capture_shell.rs`**：
  - 新增 `StatusPillLayout::{TopLeft, TopRightAnchored}` 与 `compute_status_pill_layout(...)`；
  - 选区确定后改为基于右边界锚定（`.right(px((viewport_w - anchor_right).max(HUD_MARGIN)))` + `justify_end()` + `.text_right()` + 合理 `max_w`），确保胶囊右边缘严丝合缝贴齐选区框右上角（贴边时向内钳制），无论提示文案长短都不会向左漂移或超出选区右边缘；选区极窄时自动下移避让左上角尺寸徽章并继续保持右缘对齐。

---

## 二、工作台画布缩放闪黑底与流畅度根治

### 1. 彻底消除快速缩放/平移时的黑色背景闪烁
- **`crates/canvas-bridge/src/viewport.rs` & `crates/canvas-bridge/src/view.rs`**：
  - 新增 `resolve_canvas_backdrop_rgb(...)`：优先遵循文档当前 Page 背景色（含半透明合成），透明或未设置时回退到随浅/深主题一致的柔和画布底色（浅色 `#F3F4F6` / 深色 `#1E222B`），彻底移除原先写死的近似纯黑 `rgb(0x1E2026)`；
  - 在 `FigCanvasView::new` 初始化即同步页面底色，并在 `FigCanvasView::render` 的容器背景与 `canvas` 绘制首步均以该底色铺满视口（`window.paint_quad(fill(bounds, rgb(backdrop_rgb)))`），同时在 `studio_shell.rs` 的 `canvas_pane` 上同步设置主题底色；
  - 缩放与平移交互全程严禁清空或提前丢弃 `GpuImageSlot` 中的上一帧 `RenderImage`，仅在新帧光栅化完成后原子替换并由 `cx.drop_image` 释放旧纹理。

### 2. GPU 即时重投影 + 交互节流 + 80ms 停手清晰重绘
- **`crates/canvas-bridge/src/viewport.rs` & `crates/canvas-bridge/src/view.rs`**：
  - 新增 `should_submit_interactive_zoom(...)`（`64ms` 节流窗口 + `1.35x` 倍率漂移阈值）与 `should_submit_interactive_pan(...)`（`32ms` 局部增量条带节流），并将停手全分辨率防抖延时调整为 `SETTLE_FULL_RENDER_MS = 80`；
  - 每次 `Ctrl+滚轮` 缩放或滚轮/拖拽平移更新 `viewport` 后，立即触发 `cx.notify()`，由 GPUI 按 `compute_reprojection_rect(&frame.actual_view, viewport)` 对现有 GPU 纹理执行实时缩放与平移重投影，避免每格滚轮都触发全量 CPU 光栅化与 D3D11 纹理反复创建销毁；停手 `80ms` 后自动补一次 `RenderQuality::Full` 清晰重绘。

---

## 三、工作台线条与箭头风格对齐截图（默认红色、粗细可调）

### 1. 默认颜色、默认线宽与流线型燕尾箭头统一
- **`crates/core-session/src/capture_doc.rs` & `crates/core-session/src/session.rs`**：
  - 统一默认线宽常量 `DEFAULT_LINE_STROKE_WIDTH = 4.0` 与默认经典红色 `DEFAULT_ANNOTATION_COLOR = "#EF4444"`（同时同步初始化画笔 `pencil_ink` 默认值）；
  - 工作台「直线」工具（指针拖拽与 `shape.line` / `node.create {type:"line"}`）新建线段自动应用 `#EF4444`、`4.0px` 与圆角端帽/连接（`StrokeCap::Round` / `StrokeJoin::Round`），告别发虚的 `1px` 细黑线；
  - 工作台「箭头」工具（指针拖拽与 `shape.arrow` / `node.create {type:"arrow"}`）复用与截图一致的 7 顶点实心流线型燕尾箭头（`compute_arrow_polygon` + `create_streamlined_arrow_node`），支持拖拽期 GPU 实时预览与 `Shift` 45° 角度吸附。

### 2. 修复工作台线段与箭头无法调整粗细的问题
- **参数化箭头原地重生成（`crates/core-session/src/capture_doc.rs` & `session.rs`）**：
  - 在创建流线型箭头（含截图转入与工作台直接绘制）时，将局部端点、粗细与参考尺寸元数据写入 `node.plugin_data["dockmapper.arrow.v1"]`；
  - `build_inspector` 与 `collect_layers` 将其识别为 `"Arrow"` 类型，并将填充色与参数化线宽正确映射至 `InspectorSnapshot.{stroke_hex, stroke_weight}`；
  - `node.set` 拦截参数化箭头的 `strokeWeight` 与 `stroke` 写入：修改粗细时调用 `update_parametric_arrow_stroke_weight` 重新构建 `VectorNetwork` 并平移 `transform` 保持中轴起止点在世界坐标中不动，头部尺寸随线宽同步等比缩放；修改描边色时同步更新箭头实心颜色。
- **常规节点与检查器实时数值生效（`crates/core-session/src/session.rs` & `studio_shell.rs`）**：
  - 对无描边节点直接调大 `strokeWeight` 时自动补齐默认可见描边色；
  - 修复 `studio_shell.rs` 此前仅监听 `PressEnter | Blur` 而忽略 `NumberInput` 步进触发 `InputEvent::Change` 的问题：为数值 `InputState` 配置 `.step(...) / .min(...) / .max(...)`，引入 `syncing_inputs` 防回环守卫并在 `InputEvent::Change` 合法数值时实时提交，同时在「描边 / 箭头样式」区提供带步进器的 `NumberInput` 与 `2 / 4 / 6 / 8` 快捷粗细档位按钮组。

---

## 四、工作台右侧属性检查器重构

基于本机 `gpui-component-0.13.0` 真实组件全面重构 `crates/app-ui/src/studio_shell.rs` 右侧检查器：
1. **移除全部 `Accordion` 折叠包裹**：
   - 「位置与尺寸」「自动布局（选中 Frame 时）」「填充」「描边 / 箭头样式」「效果」「排版（选中 Text 时）」改为常驻展开的扁平紧凑分区 + `Separator::horizontal()` 纵向排布，删除 `inspector_open_sections` 与 `independent_corners_open` 冗余状态。
2. **克制重做「效果（投影 / 图层模糊 / 背景模糊）」交互**：
   - 彻底移除原先并排突兀的「投影 / 图层模糊 / 背景模糊」大按钮；
   - 标题行左侧为「效果」，右侧仅放轻量 `+` 图标按钮（`Button::ghost().compact()` + `DropdownMenu::dropdown_menu_with_anchor`），点击下拉选择「添加投影 / 添加图层模糊 / 添加背景模糊」；
   - 无效果时不展示任何多余空框或占位文案；
   - 已有效果以紧凑单行列表展示（左：显隐眼睛图标按钮；中：带摘要与滑块图标的轻量按钮，点击展开 `Popover` 精细调节偏移 X/Y、模糊半径与阴影 `ColorPicker`；右：轻量移除图标按钮）。
3. **检查器组件精细化**：
   - 顶部对齐与分布条保持紧凑 `ButtonGroup` + `Tooltip`；
   - 所有高频数值参数（X/Y/W/H、旋转、透明度、圆角、描边粗细、自动布局间距/边距、字号）统一改为带简洁前置标签的 `NumberInput::prefix(...)` 并全部包裹 `.flex_1().min_w_0()` 防止窄栏挤压；
   - 独立四角圆角收纳进触发图标 + `Popover` 中，保持主面板整洁轻盈。

---

## 五、验证结果与架构红线核查

> 按要求跳过自动启动强杀烟测，全部构建、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **199 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：36 passed（更新 `toolbar_centers_on_crop_and_flips_near_edges`、`status_pill_right_anchors_to_crop_top_right_and_avoids_size_badge`、`toolbar_wraps_and_clamps_on_narrow_viewport`、`business_icons_are_embedded_in_all_assets`）
   - `canvas-bridge`：9 passed（新增：`ellipse_bezier_matches_true_ellipse_not_rounded_rect`、`gpu_slot_retains_frame_across_viewport_reprojections`、`interactive_zoom_and_pan_throttle_avoids_per_tick_cpu_rasterization`、`canvas_backdrop_follows_page_color_or_theme_fallback_never_black`）
   - `core-session`：13 passed（4 单元 + 9 集成，新增：`batch9_studio_line_and_arrow_default_red_and_adjustable_stroke_weight`）
   - `platform-win32`：54 passed
   - `storage`：39 passed
   - `ocr-translate`：33 passed（+3 ignored）
   - `paddleocr_rs_onnx`：9 passed（+24 doc-tests ignored）
   - `recorder`：6 passed
3. **依赖红线与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` **无任何直接 `figcraft-*` 依赖**。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` **零 `gpui` / `figcraft` 依赖**。
   - `git diff --name-only Cargo.lock`：输出为空，确认 **`Cargo.lock` 零改动**（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 六、本机人工验收清单

### 模块一：截图 HUD 精修与去美化
- [ ] 启动极速截图框选区域，确认下方主工具栏已彻底移除「美化」按钮，且点击工具栏无美化二级栏或入口残留。
- [ ] 选中「椭圆」工具，在选区内分别拖动绘制扁长椭圆与高瘦椭圆（空心描边 & 实心填充两种模式），确认拖动过程中的实时预览为平滑的真正数学椭圆（而非圆角矩形），松手落盘后与预览完全一致。
- [ ] 依次切换画笔、矩形、椭圆、直线、箭头、文字、马赛克展开二级属性条，并在屏幕中间、贴左、贴右、贴底及全屏选区下测试：确认主工具栏与二级属性条始终彼此居中且整体相对选区水平居中，边缘自动翻转且不越出屏幕。
- [ ] 观察选区右上角状态提示胶囊在短文案（如「选区已就绪」「已撤销」）与长文案（如「点击画面直接输入文字（Ctrl+Enter 提交）」）切换时的位置：确认胶囊右边缘始终严丝合缝贴齐选区框右上角，不向左漂移也不超出选区右缘；极窄选区时不遮挡左上角尺寸徽章。

### 模块二：工作台画布缩放黑底根治与流畅度
- [ ] 在浅色与深色主题下打开工作台，使用 `Ctrl+滚轮` 快速连续放大与缩小、中键或空格拖拽快速平移：确认画布外缘与缩放空白处始终与当前页面背景色/主题底色一致，彻底无黑色背景闪烁或黑边。
- [ ] 快速连续滚动滚轮缩放，观察画面是否每帧即时跟手缩放（无卡顿掉帧），停手约 80ms 后文字与矢量边缘是否自动刷新为锐利全分辨率画面。

### 模块三：工作台直线与箭头风格统一及粗细调节
- [ ] 在工作台按 `L`（直线）和 `Shift+L`（箭头）直接拖拽绘制（以及按住 `Shift` 测试 45° 吸附）：确认默认颜色为经典红 `#EF4444`、默认粗细清晰（`4px`），箭头采用与截图一致的流线型燕尾造型。
- [ ] 分别选中工作台绘制的直线、箭头、矩形、椭圆，以及从截图「转入工作台」带入的直线/箭头标注：在右侧检查器点击 `2 / 4 / 6 / 8` 档位按钮或使用粗细 `NumberInput` 步进/输入数值与换色，确认画布上的线条粗细即时变化，且箭头线身与头部同步等比缩放、端点位置不漂移。

### 模块四：工作台右侧属性检查器
- [ ] 选中矩形、画框（Frame）、文本（Text）、直线/箭头节点，确认右侧检查器核心分区默认全部展开（无 `Accordion` 折叠手风琴），各双列数值框（X/Y/W/H、旋转、透明、圆角、间距/边距）前缀清晰且拉窄面板至 `240px` 时无挤压错位。
- [ ] 点击圆角右侧独立四角图标，确认在 `Popover` 中可单独微调左上/右上/右下/左下圆角。
- [ ] 检查「效果」分区：无效果时仅显示「效果」标题与右侧轻量 `+` 图标按钮（无突兀大按钮与冗余空框）；点击 `+` 下拉添加投影/图层模糊/背景模糊，确认以单行紧凑列表呈现，点击眼睛可切换显隐、点击行中按钮打开 `Popover` 精细调节偏移 X/Y、模糊半径与阴影颜色、点击右侧 `×` 可移除效果。
