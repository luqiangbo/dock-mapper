# Batch 12 交付报告

日期：2026-12-14  
范围：恢复 `main` 分支多大模型翻译预设与官方控制台直达链接、根治 `Ctrl+1` 失效（含 `左Alt → 左Ctrl` 场景）、截图前自动隐藏主窗与托盘弹窗、`Ctrl+2` 剪贴板（图片/文本卡片）优先 + 历史顺序贴图、截图初始取色放大镜 / 四向移动光标 / 滑动橡皮擦 / 标注几何 3 大 Bug 修复 / `Esc` 与 `Backspace` 键位修复 / 主工具栏重排。

---

## 一、对齐 `main` 分支恢复多大模型翻译预设与官方控制台直达

1. **后端多预设独立档案（`crates/ocr-translate/src/translation/settings.rs`）**：
   - 对照 `git show main:src/components/translationGuides.ts` 与 `main:src/api/translation.ts`，补齐 8 个大模型预设：`DeepSeek`、`通义千问`、`智谱 BigModel`、`硅基流动`、`Google Gemini`、`OpenRouter`、`OpenAI` 与 `自定义兼容`，同时完整保留 `百度翻译` 与 `DeepL`。
   - 在 `TranslationConfig` 新增 `active_openai_preset` 与 `openai_profiles: BTreeMap<String, OpenAiProfile>`，各服务商各自保留独立的 `base_url`、`model`、`api_key` 与 `verified` 状态，并向下兼容既有顶级 `openai_*` 字段与旧配置文件。
   - 新增 `developer_console_url(provider, preset_id_or_base_url)` 映射官方控制台 URL（含百度翻译 `https://fanyi-api.baidu.com/manage/developer`、DeepL `https://www.deepl.com/pro-api` 及各大模型 API Key 页面）。
2. **前端配置与浏览器直达（`crates/app-ui/src/pages/translation.rs`、`crates/platform-win32/src/window_style.rs`）**：
   - 在 `platform-win32/src/window_style.rs` 新增 `open_external_url`（校验 `http://` / `https://` 后调用 Win32 `ShellExecuteW` 打开系统默认浏览器）。
   - 翻译设置页为百度翻译、DeepL 及各大模型预设提供清晰的「打开控制台 / 获取密钥」外链按钮；大模型页签支持一键切换预设并展示各预设标签、说明与已配置标记，切换时自动保留未保存草稿。

---

## 二、`Ctrl+1` 无法呼出截图窗口的真实根因排查与根治

### 真实代码根因
1. **旧配置格式与别名解析断层**：`crates/platform-win32/src/window_style.rs` 的 `parse_hotkey_spec` 此前仅识别 `ctrl` / `control` 与单字符主键，不识别旧 Tauri 配置或标准键名中的 `CommandOrControl+1` / `CmdOrCtrl+1` / `ControlLeft` / `LCtrl` / `Digit1` 等写法；若持久化配置包含此类格式，解析直接返回 `None` 导致热键根本未注册。
2. **热键被占用时无兜底机制**：`crates/platform-win32/src/capture/shortcut.rs` 的 `HotkeyService::start_lenient` 仅调用一次 `RegisterHotKey(None, id, mods | MOD_NOREPEAT, vk)`；当 `Ctrl+1` 被外部软件（如截图工具、聊天软件或残留实例）占用返回 `ERROR_HOTKEY_ALREADY_REGISTERED (1409)`，或环境拒绝 `MOD_NOREPEAT` 时，只记录一条模糊告警 `"热键 1 注册失败"` 即彻底放弃监听，导致 `Ctrl+1` 完全失效。
3. **排障日志缺失**：`WM_HOTKEY` 触发与 `AppEvent::HotkeyScreenshot` 转发到 `RouterCommand::TriggerCapture` 全链路此前未写入 `runtime_logs`，难以定位是未注册、被拦截还是抓屏失败。

### 根治修复
- **全格式兼容解析**：同步扩展 `platform-win32/src/window_style.rs` 的 `parse_hotkey_spec` 与 `app-ui/src/components/hotkey_picker.rs`，统一兼容 `Ctrl` / `Control` / `LCtrl` / `RCtrl` / `ControlLeft` / `ControlRight` / `CmdOrCtrl` / `CommandOrControl` 及 `Digit0–9` / `KeyA–Z`。
- **三级注册与 `WH_KEYBOARD_LL` 兜底（`crates/platform-win32/src/capture/shortcut.rs`）**：
  1. 优先 `RegisterHotKey(..., mods | MOD_NOREPEAT, vk)`；
  2. 失败时自动去掉 `MOD_NOREPEAT` 重试一次；
  3. 若仍因外部占用冲突，仅针对冲突热键在同线程安装 `WH_KEYBOARD_LL` 低级键盘钩子兜底，修饰键判定综合 `VK_CONTROL | VK_LCONTROL | VK_RCONTROL`（完美兼容系统注册表 `左Alt → 左Ctrl` 映射到 `VK_LCONTROL` 的场景），且精确匹配修饰键掩码并抑制连发。
- **全链路运行日志**：热键注册结果（含冲突兜底提示）、`WM_HOTKEY`/钩子触发事件与 `RouterCommand::TriggerCapture` 全部写入 `runtime_logs`。

---

## 三、截图触发前自动隐藏主窗口与托盘右键弹窗

- **`apps/dock-mapper/src/window_router.rs` + `crates/platform-win32/src/window_style.rs`**：
  - 无论通过 `Ctrl+1`、托盘菜单还是主窗口内入口触发截图，在执行 DXGI 抓屏前：
    1. 立即关闭已打开的 `tray_menu_popup`；
    2. 通过 `is_window_visible_on_screen` 检查主窗口是否当前可见，若是则调用 `hide_window` 隐藏并标记 `main_hidden_for_capture = true`；
    3. 调用 `flush_dwm_frame()`（`DwmFlush`）+ 45ms 等待桌面合成刷新完成，确保主界面与托盘弹窗绝不会出现在截屏底图中。
  - 通过 `CaptureShell` 释放回调投递 `RouterCommand::CaptureWindowClosed`：若截图取消、复制、保存或贴图结束（且未转入工作台或进入区域录屏），自动恢复显示主窗口；若抓屏异常同样立即恢复主窗口，避免主窗丢失。

---

## 四、`Ctrl+2` 智能贴图升级（剪贴板图片/纯文本优先 + 历史顺序回退）

- **系统剪贴板读取与哈希去重（`crates/platform-win32/src/capture/clipboard.rs`）**：新增 `SystemClipboardPayload`、`read_current_clipboard()`（图片优先于非空纯文本）与 64 位 FNV-1a `compute_clipboard_payload_hash()`。
- **高 DPI 圆角文本卡片渲染（`crates/platform-win32/src/pin/text_card.rs`）**：基于 Win32 GDI 32 位 DIB + `Microsoft YaHei UI` + `DrawTextW(DT_WORDBREAK | DT_END_ELLIPSIS)`，自动适配当前浅/深主题配色、最大逻辑尺寸 `560×720` 与显示器 DPI 缩放，超长文本自动截断并附省略提示。
- **优先策略与回退（`crates/app-ui/src/services.rs` + `apps/dock-mapper/src/window_router.rs`）**：
  - `SmartQuickPinTracker` 优先贴出与上次 `Ctrl+2` 哈希不同的剪贴板图片或纯文本卡片并记录哈希；
  - 若剪贴板为空、非支持类型或内容刚被贴出过，无缝回退至 `HistoryPinCursor` 按截图历史从最新到最旧依次贴出。
- **剪贴板历史页联动（`crates/app-ui/src/pages/clipboard.rs`）**：在每张卡片右上角操作栏与右键菜单同步补齐「置顶贴图」（图片直贴、文本自动生成圆角卡片贴图）。

---

## 五、截图交互与标注核心升级

1. **截图预选态取色放大镜（`crates/app-ui/src/capture_shell.rs` + `core-session`）**：
   - 未确认选区前鼠标移动时，零拷贝从底图 BGRA 采样 `11×11` 局部像素网格，指针旁悬浮紧凑高对比放大镜（中心红框十字准星、实时物理坐标、色块预览与 HEX/RGB 色值）；
   - 按 `Shift` 循环切换大写 HEX / 小写 HEX / `RGB(r, g, b)`；
   - 方向键 `↑`/`↓`/`←`/`→` 通过 Win32 `SetCursorPos` 每次精确移动 `1` 物理像素并钳制在当前显示器边界内；
   - 按 `C` 直接复制当前像素色值到剪贴板并在右上角胶囊提示与写入运行日志。
2. **选区拖动四向移动光标**：
   - 核对本机 `gpui-pre-0.3.16/src/platform.rs` 确认 `CursorStyle` 不含四向移动箭头枚举；在 `platform-win32/src/window_style.rs` 新增 `set_cursor_size_all()`（`IDC_SIZEALL`），在已确认选区内部悬停与拖动平移时切换为标准四向移动箭头，8 向手柄保持对应双向拉伸箭头。
3. **滑动橡皮擦工具（`CaptureTool::Eraser`）**：
   - 工具栏新增「橡皮擦」并在二级栏提供小（8px）/ 中（16px）/ 大（28px）半径档位，`canvas-bridge/src/overlay.rs` 实时绘制圆形擦除预览光标；
   - 按住左键滑动时沿轨迹精确检测标注图层（直线/箭头/画笔按线段距离命中，图形/文字/马赛克按包围盒命中），**严格跳过底层截屏原图 Frame**；拖动期实时隐藏命中项，松手后通过 `edit.delete` 合并为单步 Undo 记录，`Ctrl+Z` 一键恢复。
4. **修复标注选中后拉伸的 3 个几何 Bug（`crates/core-session/src/{capture_doc,session}.rs` + `canvas-bridge/src/overlay.rs`）**：
   - **箭头/线段双端点编辑**：为 `LineAnnotation` 补充 `ParametricLineMeta`（与 `ParametricArrowMeta` 对齐）；单选箭头或直线时隐藏 8 向拉伸框，仅绘制 2 个圆形端点控制柄；拖动任一端点（支持 `Shift` 45° 吸附）按原 `stroke_width` 原地重建几何体，拖动线身整体平移两端点，彻底杜绝拉宽拉扁。
   - **矩形/椭圆拉伸保持描边与圆角恒定**：`preserve_shape_stroke_and_radius` 在拉伸后吸收矩阵缩放分量到 `width`/`height`，严格还原原始 `stroke.weight` 与 `corners.radii`。
   - **文字拖动/缩放严禁镜像翻转**：`sanitize_text_node_transform` 检测并消除任何负行列式/负缩放镜像矩阵，归一化为正向无镜像包围盒并夹紧最小正尺寸（`>= 16px`）。
5. **彻底修复 `Esc` 退出与 `Backspace`/`Delete` 删除失效**：
   - `FigCanvasView` 在 `QuickCapture` 模式下不再抢夺 `CaptureShell` 根焦点；`CaptureShell` 根视图使用 `.capture_key_down` 捕获按键，且所有工具栏切换/按钮点击后自动将焦点归还根 `FocusHandle`；
   - 通过纯函数状态机 `decide_capture_key_action` 实现 `Esc` 严格分层（原位文字输入 → 标注/橡皮擦工具或选中标注 → OCR/二维码浮层 → 已确认选区 → 关闭截图窗），非文字编辑态按 `Backspace` / `Delete` 立即删除选中标注。
6. **主工具栏重排（19 按钮 / 3 分隔线）**：
   - `选择` → `矩形` → `椭圆` → `直线` → `箭头` → `画笔` → `文字` → `马赛克` → `橡皮擦` `|` `撤销` → `重做` `|` `原位译图` → `二维码` → `区域录屏` → `转入工作台` `|` `取消` → `贴图` → `保存` → `复制`（中性 HUD 按钮样式）。

---

## 六、验证结果与架构红线核查

> 按要求跳过触碰真实数据目录的强杀烟测，全部编译、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **229 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：**54 passed**（新增：`openai_presets_and_developer_console_urls_cover_all_providers`、`smart_quick_pin_prioritizes_new_clipboard_hash_and_falls_back_to_history`、`loupe_color_formatting_and_1px_cursor_step_clamping`、`capture_key_routing_esc_layers_and_backspace_delete`；更新：`toolbar_centers_on_crop_and_flips_near_edges`、`business_icons_are_embedded_in_all_assets`）
   - `core-session`：**20 passed**（11 单元 + 9 集成；新增：`sliding_eraser_deletes_hit_annotations_in_single_undo_and_never_deletes_screenshot_frame`、`parametric_arrow_and_line_endpoint_edit_preserves_stroke_width`、`text_sanitize_prevents_negative_size_and_mirror_flip`、`shape_resize_preserves_stroke_weight_and_corner_radius`）
   - `platform-win32`：**56 passed**（新增：`modifier_mask_matches_ctrl_regardless_of_left_or_right_key`、`renders_light_and_dark_text_card_within_bounds`；更新：`parses_common_hotkey_specs`）
   - `canvas-bridge`：**9 passed**
   - `ocr-translate`：**33 passed**（+3 ignored）
   - `paddleocr_rs_onnx`：**9 passed**（+24 doc-tests ignored）
   - `recorder`：**8 passed**
   - `storage`：**40 passed**
3. **依赖边界与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 无任何直接 `figcraft-*` 依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` 零 `gpui` / `figcraft` 依赖。
   - `git diff --name-only Cargo.lock`：输出为空，确认 `Cargo.lock` 零改动（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 七、人工验收清单

1. **多大模型翻译与官网直达**：打开「翻译设置」页，切换百度翻译、DeepL 与大模型预设（DeepSeek / 通义千问 / 智谱 / 硅基流动 / Gemini / OpenRouter / OpenAI / 自定义），验证各预设保留独立 Base URL / Model / Key 配置，点击「打开控制台 / 获取密钥」验证系统默认浏览器直达对应官网。
2. **`Ctrl+1` 全局热键与截图前隐藏**：在主窗口打开且可见状态（含开启 `左Alt → 左Ctrl` 映射场景）下按 `Ctrl+1` 或点击托盘菜单「快速截图」，验证主窗口与托盘弹窗在抓屏前自动隐藏、截屏底图干净无残留；按 `Esc` 退出截图后主窗口自动恢复显示；查看「运行日志」确认热键注册与触发记录完整。
3. **`Ctrl+2` 智能贴图**：复制一张图片按 `Ctrl+2` 验证直接贴出该图片，再按一次 `Ctrl+2` 验证无缝回退至最新截图历史；复制一段多行纯文本按 `Ctrl+2` 验证生成适配当前深/浅主题的圆角文字卡片贴图；在「剪贴板历史」页右键与卡片按钮点击「置顶贴图」验证同样生效。
4. **截图取色放大镜与四向移动光标**：进入截图预选态，移动鼠标确认 `11×11` 取色放大镜随动，按方向键验证 1px 精确移动，按 `Shift` 切换 HEX 大小写/RGB，按 `C` 复制色值；拉框确认选区后悬停选区内部验证光标切换为四向移动箭头，8 向手柄保持双向拉伸箭头。
5. **滑动橡皮擦与几何修复**：在截图内绘制矩形、椭圆、直线、箭头、画笔、文字与马赛克；切换「橡皮擦」滑动擦除若干标注，验证不破坏底图且 `Ctrl+Z` 单步恢复；切换「选择」选中箭头/直线验证仅显示 2 个圆形端点柄且拖动不拉宽拉扁；拉伸矩形/椭圆验证描边粗细与圆角不变；反向越界拖动文字验证绝不镜像倒置。
6. **`Esc` / `Backspace` 与工具栏排序**：核对截图主工具栏顺序为 `选择 → 矩形 → 椭圆 → 直线 → 箭头 → 画笔 → 文字 → 马赛克 → 橡皮擦 | 撤销 → 重做 | 原位译图 → 二维码 → 区域录屏 → 转入工作台 | 取消 → 贴图 → 保存 → 复制`；选中标注后按 `Backspace` / `Delete` 验证立即删除；连续按 `Esc` 验证按「文字输入 → 标注工具/选中态 → 选区 → 关闭窗口」逐层退出。
