# Batch 4：`studio_shell.rs` 与 `capture_shell.rs` 双画布重交互精修与全仓样式收尾

日期：2026-12-13。范围：`crates/app-ui/src/studio_shell.rs`、`crates/app-ui/src/capture_shell.rs`、`crates/app-ui/src/icons.rs`、`crates/app-ui/src/hud_theme.rs`，以及全仓 `crates/app-ui/src/` 样式收尾巡检。
严格保持系统标题栏、默认 106 项 `Assets` 与 `Cargo.lock`（`ort` / `ort-sys` 仍锁定 `2.0.0-rc.12`）；未引入新第三方依赖、`TitleBar`、`AllAssets`、FFmpeg 或全屏透明录屏窗；Batch 1–3 所有正确性与契约修复均完整保留。

---

## 一、修改文件与组件清单

| 模块 | 文件 | 修改内容与使用组件 |
|---|---|---|
| 图标映射 | `crates/app-ui/src/icons.rs` | 新增 `PanelLeftOpen`/`PanelLeftClose`/`PanelRightOpen`/`PanelRightClose`/`Undo`/`Redo`/`ZoomIn`/`ZoomOut`/`ZoomFit`/`Lock`/`Unlock`/`ToolSelect`/`ToolFrame`/`ToolRect`/`ToolEllipse`/`ToolLine`/`ToolArrow`/`ToolText`/`ToolBlur`/`Beautify`/`NewFile`/`Import`/`More` 共 23 项映射，全部来自 `gpui-kit-assets-0.13.0/default-icons.txt`，并纳入 `business_icons_are_embedded_in_default_assets` 回归测试。 |
| 深色 HUD 主题 | `crates/app-ui/src/hud_theme.rs` | 复核 `gpui-component-0.13.0` `ButtonCustomVariant` 的 `mix_oklab(cx.theme().transparent, 0.2)` 行为（`cx.theme().transparent` 为 `Hsla::transparent_black()`）：提亮 `button()` 基准色以增强常态辨识度，调整 `active_button_variant` 与 `danger_button_variant` 的 `active` 色为实色 `accent()`/`danger_solid()`（配合 `.selected(true)` 渲染 100% 不透明强调态），并补充 `separator()` 与 `accent_border()` token，保证录屏胶囊与截图 HUD 在浅/深全局主题下表现一致。 |
| Studio 工作台 | `crates/app-ui/src/studio_shell.rs` | ① 三栏改为 `h_resizable` + `resizable_panel`（可拖拽、`.min_w_0()` 保护画布主区），联动 `Breakpoint::from_window` 三档默认展开策略（`Expanded` 双栏展开 / `Medium` 仅右栏展开 / `Compact` 双栏收起）与用户手动覆盖，顶栏提供左/右面板图标开关与 `Tooltip`；② 顶栏与绘图工具栏接入 `Toolbar`/`ToolbarGroup` + `Separator` + `DropdownMenu`（窄屏将导入与多格式导出收纳至「更多」菜单防止右边缘裁切）；细化 `StudioBusyOp` 使打开/保存/导入/导出对应按钮精准呈现 `loading` 与 `disabled`；③ 标签关闭、页面新增、图层显隐/锁定全部替换为 `icons.rs` 图标按钮 + `Tooltip`，图层列表切换为 `v_virtual_list` + `VirtualListScrollHandle` 虚拟化与主题语义选中态；④ 属性检查器全面改用 `GroupBox::outline()` + `Separator` + `.min_w_0()` 弹性表单与内联 `Tag::danger` 数值校验提示，保留内容填充/描边/画布背景原色板；⑤ 底部引入 `StatusBar` 展示选中/文档尺寸、状态消息与等宽数字缩放（含「100%」重置与「适应视口」按钮），撤销/重做/删除按钮与文档历史栈与选区状态同步；⑥ 检查器容器补齐 `on_key_down` 焦点隔离守卫（`InspectorInputs::any_focused` + `should_block_canvas_shortcut`），输入框聚焦时不误触画布删除/撤销/工具快捷键。 |
| 极速截图壳层 | `crates/app-ui/src/capture_shell.rs` | ① 全部 HUD 表面（顶部状态条、选区尺寸徽章、二维码结果浮层、主工具栏、次级美化属性条）统一迁移到 `hud_theme.rs` 高对比深色配色与 `ButtonCustomVariant`（选中态配 `.selected(true)`，忙碌禁用态显式 `hud_theme::muted_text()` 杜绝浅色主题发灰）；② 主工具栏 15 个标注与输出按钮全面图标化 + `Tooltip`（附真实绑定快捷键 `Ctrl+C`/`Ctrl+S`/`Esc`）并用 `Separator::vertical().color(hud_theme::separator())` 分组，美化预设收纳为可展开次级属性条，单行自然宽度由 `880px` 降至 `510px`；③ 淘汰 `880px` 写死定位宽，改用 `compute_capture_toolbar_layout` 按真实按钮/分隔线数量计算受控宽度，窄屏/高 DPI 自动双行折行，按「选区下方 → 选区上方 → 选区内底部」顺序定位并严格钳制在视口工作区内；次级美化条与二维码卡片通过 `compute_secondary_hud_pos` 与主工具栏互不遮挡并钳制；④ 细化 `CaptureAsyncOp` 与 `retryable_op`，复制/保存/贴图/OCR/原位译图/二维码执行中呈现 `Spinner`/`loading`，失败时顶部状态条提供一键「重试」按钮；选区尺寸徽章改用 `Consolas` 等宽字体；⑤ 通过统一 `isolate_hud_events` 对所有 HUD 表面拦截左/中/右键按下与抬起、鼠标移动及滚轮事件，杜绝穿透到底层画布。 |

---

## 二、全仓 UI 样式收尾巡检结果

对 `crates/app-ui/src/` 全部 `.rs` 文件执行扫描：
- `.bg(cx.theme().secondary)` 手写卡片：**0 处残留**。
- `div().h(px(1.0))` / `div().w(px(1.0))` 手写 1px 分割线：**0 处残留**（原仅存的 `studio_shell.rs` 3 处与 `capture_shell.rs` 3 处已全部替换为 `Separator::horizontal()` / `Separator::vertical()`）。
- `todo!()` / `unimplemented!()`：**0 处**。

---

## 三、新增单测与门禁验证结果

### 新增单测（+4 项，`app-ui` 合计 26 项全部通过）
- `studio_shell::tests::panel_visibility_follows_breakpoints_and_manual_overrides`：验证 `Expanded`/`Medium`/`Compact` 三档断点默认左右栏显隐及用户手动覆盖优先级。
- `studio_shell::tests::inspector_input_focus_blocks_canvas_shortcuts`：验证检查器输入框聚焦时屏蔽 `Delete`/`Backspace`/`Ctrl+Z`/`Ctrl+Y`/单键工具快捷键，失焦或 `Escape` 正常放行。
- `capture_shell::tests::toolbar_places_below_and_flips_above_or_inside_near_edges`：验证截图主工具栏正常居中下方、贴底翻转上方、全屏选区回退选区内底部定位。
- `capture_shell::tests::toolbar_wraps_and_clamps_on_narrow_or_high_dpi_viewport`：验证窄屏/高 DPI 逻辑视口下工具栏自动双行折行、左右边缘严格钳制，以及次级属性条与主工具栏垂直不重叠且不越界。
- 扩展 `icons::tests::business_icons_are_embedded_in_default_assets`：覆盖全部新增 23 项业务图标。

### 门禁验证
- `cargo check --workspace --locked`：通过，**0 错误、0 新增警告**。
- `cargo test --workspace --locked`：通过，**176 passed / 0 failed / 27 ignored**（忽略项为既有 3 项 OCR 模型测试与 24 项文档示例）。
- `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 直接依赖不含 `figcraft-*`。
- `cargo tree --locked --offline -p platform-win32 --prefix none`：确认 `platform-win32` 不含 `gpui` 与 `figcraft`。
- `git status --short` / `git diff --check`：确认 `Cargo.toml` 与 `Cargo.lock` 无改动，无空白格式错误。

---

## 四、最终桌面端全链路人工验收清单（Batch 1–4 综合）

建议在 **浅色主题 + 深色主题**、**100% + 125%/150% DPI** 以及 **双屏/窄窗（< 840px）** 环境下依次核对：

1. **Studio 响应式与重交互**：
   - 将主窗宽度从 `1440px` → `1000px` → `780px` 缩放，确认三档断点分别自动呈现「双栏展开 → 仅右栏展开 → 双栏收起」；手动点击顶栏左/右面板开关后，确认用户覆盖生效且窄屏展开单栏时另一栏自动让位。
   - 拖动 `h_resizable` 分割条调整左右栏宽度，确认画布流畅重排无溢出；验证顶栏「更多」菜单导出与导入 SVG、新建/打开/保存/导出期间对应按钮的 `loading`/`disabled` 忙碌态。
   - 在文档中添加数十个图层并滚动图层列表，验证 `v_virtual_list` 流畅及眼睛/锁定图标按钮与 `Tooltip` 生效；在属性检查器输入非法数字（如 `abc`），确认顶部出现 `Tag::danger` 内联错误与通知。
   - 聚焦检查器任意输入框并按 `Delete`、`Backspace`、`Ctrl+Z`，确认仅编辑输入文本而不误删或误撤销画布节点；验证底部 `StatusBar` 缩放「− / 100% / + / 适应视口」与等宽百分比显示。
   - 验证 dirty 标签关闭确认弹窗（保存并关闭 / 放弃 / 取消）、关闭前方标签保持活动文档身份、退出主窗/托盘统一未保存守卫。
2. **极速截图全屏深色 HUD 与边缘定位**：
   - 在 **全局浅色主题** 下按下截图热键，确认选区尺寸徽章、顶部提示条、浮动工具栏、美化子条、二维码结果卡全部为高对比深色 HUD，无浅底白字或发灰不可读按钮。
   - 分别在屏幕中央、贴底边缘、贴左/右边缘、全屏选区及高 DPI 屏框选，确认图标化工具栏按「下 → 上 → 选区内底部」定位且永不超出视口边界；展开美化子条与扫描二维码后，确认浮层与主工具栏互不遮挡。
   - 依次测试标注工具（选择/矩形/箭头/文字/模糊）、美化预设（柔和/暗色/平铺）、OCR 划词、原位译图、二维码解码、转区域录屏、转 Studio 工作台、贴图、保存（`Ctrl+S`）、复制（`Ctrl+C`），确认异步操作期间显示 `Spinner`/`loading`，失败时顶部出现「重试」按钮可一键重试。
   - 在所有 HUD 浮层上左键/右键点击、拖拽、滚动滚轮，确认事件不穿透到底层选区或画布；按 `Esc` 验证分层退出（结果浮层/美化条 → 当前工具 → 选区 → 关闭截图窗）。
3. **历史 / 剪贴板 / 浮窗 / 录屏回归**：
   - 复核 Batch 2–3 验收项：Dashboard/设置/翻译/按键映射、历史页可拖拽分割与窄屏下钻、剪贴板 300 条徽章与单条确认、Quick Paste 中文 IME 组合态与托盘唤起回贴、托盘菜单动态尺寸与键盘导航、录屏胶囊深色 HUD 与选区外定位。
