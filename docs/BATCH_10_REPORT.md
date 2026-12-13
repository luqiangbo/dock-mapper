# Batch 10 交付报告

日期：2026-12-13  
范围：托盘右键菜单紧凑视觉优化、1:1 接入 FigCraft 文字模块与彻底修复工作台文字不可见问题、FigCraft 画布交互展示与右侧设计属性面板专业层级重构、截图/翻译/常规设置响应式铺满布局、Windows 快捷键多 `Select` 组合器与 WebP `NumberInput` 及剪贴板设置归位，以及全量 `gpui-kit` 亮/暗双组主题体系。

---

## 一、托盘右键菜单紧凑视觉优化

- **`crates/app-ui/src/tray_menu_popup.rs`**：
  - 移除顶部冗余标题栏，整体容器收紧至 `p(px(4.0))`、`rounded(px(8.0))`，菜单行高收紧至 `h(px(26.0))`、`px(8.0)`、图标与文案间距 `gap(px(7.0))`、图标统一使用 `Icon::xsmall()`，分割线收紧至 `my(px(3.0))`。
  - 悬停/键盘高亮改用 `rounded(px(5.0))` + `cx.theme().accent` 语义背景（退出项悬停保持轻红色高亮），彻底移除大块 `Kbd` 徽章，右侧快捷键改为轻量等宽 `Consolas` `10.5px` 弱化提示，并新增 `format_compact_shortcut(...)` 将 `Control+` / `PrintScreen` 等压缩为 `Ctrl+` / `PrtSc`。
  - 基准宽度收紧至 `TRAY_MENU_BASE_WIDTH = 216.0`，保留完整键盘上下/Home/End/Enter/Esc 导航、极小工作区滚动兜底及统一退出守卫。
- **`apps/dock-mapper/src/window_router.rs`**：
  - 修正托盘弹出窗口尺寸估算的字体缩放基准为 `/ 16.0`（对齐 `gpui-component` 默认 `Theme::font_size = 16.0`），避免 14% 额外上下留白；窗口尺寸紧贴内容并继续由 `clamp_popup_rect` 钳制至当前显示器工作区。

---

## 二、1:1 接入 FigCraft 文字模块与彻底修复工作台文字不可见

### 1. 工作台文字不可见的双重根因与彻底修复
1. **根因一（底层字体库未扫描）**：
   - 经核查锁定版 `figcraft`（`rev = "49f67aea67f2126983fb59cdf5a4783621e7ba9e"`）源码（`crates/text/src/fontdb.rs`）：在未通过 `CRAFT_FONTS_DIR` 内嵌字体的构建下 `CRAFT_FONTS` 为空，且 `ON_DEMAND` 默认为 `false`。进程启动后 `FontDb` 中**零字体可用**，导致 `figcraft_text::layout` 产出 0 字形、`figcraft_text::auto_size` 将文本尺寸退化为 `1×1`、画布光栅化完全空白。
   - **修复**：在 `crates/core-session/src/session.rs` 新增进程级幂等初始化 `ensure_system_fonts_scanned()`（`Once` + 无副作用只读命令 `text.standIns` 触发 `figcraft_text::scan_system_fonts()`，零新增 crate 依赖、零 `Cargo.lock` 改动、零撤销栈污染），并在 `text.create`、`capture.addText`、`capture.translate`、`open_file`、`import_svg` 前调用，同时在 `apps/dock-mapper/src/window_router.rs` 启动阶段于后台线程异步预热，首次点击文字工具零冷启动卡顿。
2. **根因二（工作台缺失原位文本编辑入口）**：
   - 此前点击工作台文字工具（`T`）直接向无头 `figcraft_engine::Session` 发送鼠标按下事件，引擎进入无 UI 承接的 `ds.text_edit`，随后外部点击即因内容为空被自动删除。
   - **修复**：在 `crates/canvas-bridge/src/view.rs` 中拦截工作台 `tool.text` 点击与已有文本节点双击，派发 `CanvasViewEvent::TextEditRequested`；`StudioShell` 以 `StudioInlineTextEdit` + 无边框 `Textarea`（`.soft_wrap(false).auto_grow(1, 20)`）在画布点击处直接原位输入，默认自动依据页面亮度选用高对比度字体色（亮底 `#111827` / 暗底 `#F8FAFC`）与 `Microsoft YaHei UI` `18px`，提交后自动切回移动工具并选中新建文本节点。

### 2. FigCraft 文字模块 1:1 桥接协议与默认不自动换行（`AutoWidth`）
- **`crates/core-session/src/{protocol.rs, session.rs, capture_doc.rs}`**：
  - 完整桥接 FigCraft 文本属性：`TextAutoResize`（`widthAndHeight` 自动宽度 / `height` 自动高度 / `none` 固定尺寸）、`fontFamily`、`fontStyle`、`fontSize`、`lineHeight`（`Auto` / 百分比 `%` / 像素）、`letterSpacing`（`%` / 像素）、`paragraphSpacing`、`textAlignHorizontal`（Left / Center / Right / Justified）、`textAlignVertical`（Top / Center / Bottom）。
  - 无论工作台（`text.create`）还是截图模式（`capture.addText`，保持经典红 `#EF4444`），新建文字均默认采用 **`textAutoResize: "widthAndHeight"`（`AutoWidth`）**，仅在用户主动按 `Enter` 插入 `\n` 时换行，绝不因窄容器自动折行。
  - 新增 `SessionPort::{text_node_at_world, text_node_info, set_editing_text_node, skip_render_nodes}`，并通过 `RenderJob.skip_nodes` 接入 `figcraft_render::Options.skip`：双击重编辑已有文本节点时，后台渲染临时跳过该节点，确保原位编辑无重影、零位置跳变。
- **`crates/app-ui/src/{capture_shell.rs, studio_shell.rs}`**：
  - 统一采用 `.soft_wrap(false)` + `compute_inline_text_width(...)` 动态横向延展原位编辑框；
  - 完整闭环：点击画布直接无框输入、中文 IME 组合态安全放行（`decide_inline_text_key_action`）、`Enter` 换行、`Ctrl+Enter` 或点击外部提交、`Esc` 取消、已提交文字支持选中后直接拖拽移动及双击原位重编辑（保留原文字、颜色、字号与位置）。

---

## 三、对齐 FigCraft 画布交互展示与右侧设计属性面板重构

### 1. 画布交互视觉反馈（`core-session` + `canvas-bridge`）
- **实时尺寸徽章（`SizeBadge`）**：在选中对象、拖拽缩放或新建图形（矩形/椭圆/画框/文字/箭头）时，于对象包围盒正下方居中显示紧凑圆角主色尺寸徽章（如 `292 × 75`，白色等宽数字）。
- **悬停轮廓（Hover Outline）**：将 `figcraft_engine` 的 `ds.hover` 同步至 `OverlaySnapshot.hover_bounds`（排除当前已选节点），鼠标悬停对象时显示细主色轮廓高亮。
- **实时旋转角度浮标（`RotationBadge`）**：旋转拖拽手柄期间实时追踪角度并在指针旁展示紧凑角度浮标（如 `45°`）。
- **智能对齐辅助线与 `Alt` 测距红线**：保持并协同渲染引擎 `Smart Guides`、`Alt` 测距红线与距离胶囊。

### 2. 右侧设计属性面板专业层级重构（`crates/app-ui/src/studio_shell.rs`）
采用 `Separator::horizontal()` 清晰分区、高频区常驻展开、紧凑前缀 `NumberInput` 与分段图标组，按节点类型（文本 / 矩形 / 椭圆 / 直线 / 箭头 / 画框）完整呈现：
- **顶部标题区**：中文化节点类型名（`文本` / `矩形` / `椭圆` / `直线` / `箭头` / `画框` / `分组` / `蒙版`）+ 右侧快捷操作图标（组合、解组、布尔联合/减去、切换蒙版、锁定）。
- **位置**：两组紧凑 3 键对齐图标栏（左/水平中/右、顶/垂直中/底）+ 水平/垂直分布入口；`X` / `Y` 双列前缀 `NumberInput`；旋转角度 `NumberInput` + 右侧 3 键（顺时针 90°、水平翻转、垂直翻转）。
- **布局**：`W` / `H` 双列前缀 `NumberInput` + 等比锁定按钮；尺寸行为双 `Select`（宽度模式 / 高度模式：`固定` / `适应` / `填充`，按节点与父级自动布局能力智能启用）；选中 `Frame` 时「自动布局」常驻展开（横向/纵向、间距、四向内边距、对齐方式）。
- **外观**：标题行右侧带显隐眼睛图标；不透明度 `NumberInput`（`0–100%`）；支持圆角的矩形/画框并排展示圆角输入 + 独立四角圆角 `Popover` 图标。
- **排版（选中文本节点时常驻展开）**：全宽字体家族 `Select`；字重 `Select`（`Thin` ~ `Black`）+ 字号 `NumberInput`；行高（支持 `Auto` / `%` / 数值）+ 字距（`%`）；段落间距 + 文本尺寸模式 3 键分段图标（自动宽度 / 自动高度 / 固定尺寸）；水平对齐 4 键（左/中/右/两端）+ 垂直对齐 3 键（顶/中/底）。
- **填充**：常驻展开，单行紧凑 `ColorPicker` 色块 + Hex 值 + 显隐眼睛（基于 `fillVisible` 无损切换不丢颜色）+ 移除按钮；无填充时标题行右侧 `+` 一键添加。
- **描边 / 箭头样式**：无描边时极简标题行 + 右侧 `+`；存在描边或选中线段/箭头时展示单行颜色 `ColorPicker` + 显隐/移除 + 粗细 `NumberInput` 与 `2 / 4 / 6 / 8` 快捷档位 + 对齐（内/中/外）/ 端点样式（平头/圆头/方头/箭头）/ 实线虚线切换。
- **效果 & 导出**：保持极简标题行 + 右侧 `+` 图标（效果沿用单行列表 + `Popover` 精调；导出 `+` 直接打开 `StudioExportDialog`）。

---

## 四、设置页响应式铺满布局（截图设置 / 翻译设置 / 常规设置）

- **`crates/app-ui/src/pages/capture_settings.rs`**：移除僵硬 `max_w(px(960.0)).mx_auto()` 窄容器，改为 `w_full()` + `px_6 py_4` 铺满工作区；`Expanded (>= 1280px)` 下左侧「全局快捷键 + 截图输出」、右侧「区域录屏」平衡双列卡片网格；`Medium (840–1279px)` 下单列卡片配内部双列字段；`Compact (< 840px)` 下纯单列堆叠；单个短输入框/下拉框/开关行受控宽度上限，不横向无限拉扯。
- **`crates/app-ui/src/pages/translation.rs`**：移除 `max_w(px(960.0)).mx_auto()`，改为 `w_full()` + `px_6 py_4`；`Expanded` 宽屏下顶行按 `460px(grow 1.0) : 560px(grow 1.2)` 比例双列并排展示「翻译引擎配置」与「翻译测试与校验」，下方「自定义术语表」全宽优雅填满；中/窄屏自动堆叠。
- **`crates/app-ui/src/pages/settings.rs`**：移除 `max_w(px(960.0)).mx_auto()`，改为 `w_full()` + `px_6 py_4`；`Expanded` 下左侧「外观与主题」、右侧「应用行为」双列卡片并排，内部亮/暗双主题 `Select` 成对排布，控件受控 `max_w(px(360.0))`。

---

## 五、Windows 快捷键多 `Select` 组合器、WebP `NumberInput` 与剪贴板设置归位

1. **通用 Windows 快捷键组合选择器（`crates/app-ui/src/components/hotkey_picker.rs`）**：
   - 由 3 个 `gpui-kit` `Select` 构成：**修饰键 1**（`Ctrl` / `Shift` / `Alt`）+ **修饰键 2**（`无` 表示两键组合，或自动排除修饰键 1 后的剩余修饰键，表示三键组合）+ **可搜索主键**（`A–Z`、`0–9`、`F1–F12`、`Space`、`Tab`、`Insert`、`Delete`、`Home`、`End`、`PageUp`、`PageDown`、`PrintScreen`）。
   - 同步在 `crates/platform-win32/src/window_style.rs` 补齐 `Tab` / `Home` / `End` / `PageUp` / `PageDown` 虚拟键解析，实现与 Win32 `RegisterHotKey` 100% 兼容，彻底避免手拼非法热键或重复修饰键。
   - 已全面替换 `pages/capture_settings.rs`（截屏 / 快速 OCR / 区域录屏）与 `pages/clipboard.rs`（快捷粘贴）中的所有纯文本快捷键输入框。
2. **WebP 编码质量改用 `gpui-kit` `NumberInput`**：
   - 在 `crates/app-ui/src/pages/capture_settings.rs` 中移除 WebP 编码质量 `Slider`，替换为 `NumberInput`（范围 `40–100`、步进 `5`、带 `%` 后缀，MP4 模式下自动禁用并保留提示文案）。
3. **剪贴板设置与快捷粘贴热键归位**：
   - 从 `crates/app-ui/src/pages/settings.rs` 彻底迁出「快捷粘贴快捷键」「启用剪贴板历史监听」「剪贴板记录图片」开关；
   - 归位至 `crates/app-ui/src/pages/clipboard.rs`：在 `page_header` 新增「剪贴板历史 / 剪贴板设置」`TabBar` 切换，顶栏右侧配套未保存 `Tag` / 放弃更改 / 保存设置按钮（含热键冲突 `Alert` 反馈），布局采用同款 `w_full()` + `px_6 py_4` 响应式双列卡片。

---

## 六、全量 `gpui-kit` 亮/暗双组主题体系

### 1. 核查与全量内置注册（`crates/app-ui/src/themes.rs`）
- 经核查本机 Cargo 缓存中 `gpui-component-0.13.0` 仅内嵌 `default-theme.json`（`Default Light` / `Default Dark`），并通过 `ThemeRegistry::load_themes_from_str` 开放标准 `ThemeSet` JSON 主题注册能力。
- 在 `crates/app-ui/src/themes.rs` 完整构建并幂等注册全套成对亮/暗主题集合（总计 **37 套主题：16 套亮色 + 21 套暗色**），亮色组首位固定 `Default Light`，暗色组首位固定 `Default Dark`：

| 分组 | 数量 | 完整主题清单（第 1 项为默认回退项） |
| :--- | :---: | :--- |
| **亮色主题（Light）** | 16 | `Default Light`（默认亮色）、`Adventure Light`、`Ayu Light`、`Catppuccin Latte`、`Everforest Light`、`GitHub Light`、`Gruvbox Light`、`Harper Light`、`macOS Classic Light`、`Mellifluous Light`、`Monochrome Light`、`Nord Light`、`One Light`、`Rose Pine Dawn`、`Solarized Light`、`Tokyo Night Light` |
| **暗色主题（Dark）** | 21 | `Default Dark`（默认暗色）、`Adventure Dark`、`Ayu Dark`、`Catppuccin Frappe`、`Catppuccin Macchiato`、`Catppuccin Mocha`、`Dracula`、`Everforest Dark`、`GitHub Dark`、`Gruvbox Dark`、`Harper Dark`、`macOS Classic Dark`、`Mellifluous Dark`、`Molokai`、`Monochrome Dark`、`Nord Dark`、`One Dark`、`Rose Pine`、`Solarized Dark`、`Tokyo Night`、`Twilight` |

### 2. 双主题独立持久化与实时映射链路
- **`crates/storage/src/config.rs`**：`AppConfig` 新增 `light_theme_name`（默认 `"Default Light"`）与 `dark_theme_name`（默认 `"Default Dark"`），兼容旧配置（空值/未知值/跨组值经 `resolve_light_theme_name` / `resolve_dark_theme_name` 自动回退至各组第 1 项）。
- **`crates/app-ui/src/{lib.rs, services.rs, main_shell.rs, pages/settings.rs}` & `apps/dock-mapper/src/{services_impl.rs, window_router.rs, main.rs}`**：
  - 全链路打通 `light_theme_name` / `dark_theme_name` 读写、启动应用与热切换；
  - `pages/settings.rs` 保留外观模式分段栏（`浅色` / `深色` / `跟随系统`），并将主题选择拆分为可搜索的 **亮色主题 `Select`** 与 **暗色主题 `Select`**，切换即刻持久化并在对应模式激活时立即生效；
  - 顶栏右上角一键浅/深切换按钮自动在已选亮色主题与已选暗色主题间切换；跟随系统时按 Windows 外观自动映射对应组主题。

---

## 七、验证结果与架构红线核查

> 按要求跳过触碰真实数据目录的强杀烟测，全部编译、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **212 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：**46 passed**（新增/更新：`inline_text_width_expands_horizontally_and_tracks_longest_explicit_line`、`studio_text_defaults_and_typography_parsers_work`、`parses_two_key_and_three_key_windows_hotkeys`、`deduplicates_modifiers_and_excludes_mod1_from_mod2_options`、`falls_back_safely_on_empty_or_invalid_spec`、`all_primary_keys_are_accepted_by_win32_parser`、`builtin_theme_set_json_parses_cleanly_and_covers_all_catalog_entries`、`light_and_dark_groups_are_disjoint_and_fallback_to_first_default`、`mode_and_system_mapping_selects_matching_group_theme`、`tray_menu_compact_shortcut_normalizes_modifiers`、`tray_menu_dynamic_height_scales_with_items_and_font_scale`、`business_icons_are_embedded_in_all_assets`）
   - `core-session`：**16 passed**（7 单元 + 9 集成；新增：`text_create_defaults_to_auto_width_visible_and_explicit_newline_expands_height`、`text_hit_test_hide_while_editing_and_reedit_roundtrip`、`fill_visibility_toggle_preserves_paint_color`）
   - `canvas-bridge`：**9 passed**
   - `platform-win32`：**54 passed**
   - `storage`：**39 passed**（更新 `settings_roundtrip_persists_all_fields_and_keeps_defaults` 与 `loads_config_with_utf8_bom` 校验双主题字段）
   - `ocr-translate`：**33 passed**（+3 ignored）
   - `paddleocr_rs_onnx`：**9 passed**（+24 doc-tests ignored）
   - `recorder`：**6 passed**
3. **依赖红线与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 仅直接依赖 `canvas-bridge`、`core-session`、`gpui-kit`、`image`、`platform-win32`、`recorder`、`serde_json`、`storage`、`tracing`，**无任何直接 `figcraft-*` 依赖**。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` **零 `gpui` / `figcraft` 依赖**。
   - `git diff --name-only Cargo.lock`：输出为空，确认 **`Cargo.lock` 零改动**（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 八、本机人工验收清单

### 模块一：托盘右键菜单紧凑美学
- [ ] 右键系统托盘图标弹出菜单：确认整体紧凑精致、无冗余头部与上下多余留白，行高/图标间距匀称，悬停圆角高亮柔和，右侧快捷键为轻巧等宽弱化提示（如 `Ctrl+1`、`Ctrl+Shift+V`）。
- [ ] 使用键盘上下方向键、Home/End、Enter、Esc 操作菜单；高 DPI/屏幕边缘唤起时确认不越界，并验证点击「退出」仍触发工作台未保存退出守卫。

### 模块二：1:1 FigCraft 文字模块（工作台 + 截图）
- [ ] 打开工作台，按 `T` 或点击文字工具后点击画布任意位置：确认立即出现无边框原位输入框，输入英文与中文（含拼音输入法组合态选词）均正常显示；连续输入长句时文本框随字符自然横向伸展（不自动折行），仅按 `Enter` 才换行。
- [ ] 按 `Ctrl+Enter` 或点击画布外部提交文字：确认画布清晰渲染出提交后的文字（亮底为深色、暗底为浅色，绝不空白消失），且自动选中该文字节点、可直接拖动移动位置。
- [ ] 双击画布上已提交的文字节点：确认原位无重影进入重编辑（保留原内容、颜色、字号与位置，无明显跳变），修改后提交或按 `Esc` 取消均正常恢复。
- [ ] 启动极速截图，选择文字工具（默认经典红 `#EF4444`）在选区内点击输入长句与 `Enter` 换行：确认默认不自动折行，提交后支持拖拽移动位置与双击原位重编辑。

### 模块三：FigCraft 画布交互与右侧属性面板
- [ ] 在工作台悬停未选中图形：确认显示细轮廓悬停高亮；选中或拖拽缩放图形时，包围盒正下方实时显示圆角主色尺寸徽章（如 `292 × 75`）；拖动旋转角手柄时实时显示角度浮标（如 `45°`）；拖动对齐触发智能辅助线、按住 `Alt` 悬停显示测距红线。
- [ ] 分别选中 **文本 / 矩形 / 椭圆 / 直线 / 箭头 / 画框**，核查右侧属性面板分区：顶部中文类型名与组合/布尔/蒙版/锁定图标、位置（对齐/分布/X/Y/旋转/90°/翻转）、布局（W/H/等比锁/宽高模式/画框自动布局）、外观（显隐眼睛/不透明度/圆角与独立四角 `Popover`）、排版（文本专属：字体/字重/字号/行高/字距/段距/3 种文本尺寸模式/水平 4 键+垂直 3 键对齐）、填充（色块/Hex/眼睛/移除/`+`）、描边（无描边时极简 `+`，有描边或线段/箭头时颜色/粗细/档位/对齐/端点/虚实线）、效果（`+` 下拉 + 单行 `Popover`）与导出（`+` 唤起导出弹窗）。

### 模块四：设置页响应式铺满布局
- [ ] 将主窗口分别缩放到 `< 840px`（窄屏）、`1000px`（中屏）与 `>= 1280px`（宽屏 / 最大化），依次查看「截图设置」「翻译设置」「常规设置」「剪贴板 → 剪贴板设置」：确认页面自然铺满可用区域无大块两侧白边，宽屏卡片网格均衡且单个开关/下拉/短输入框不被无限拉宽，窄屏自动单列无裁切。

### 模块五：Windows 快捷键多 `Select` 组合器、WebP `NumberInput` 与剪贴板归位
- [ ] 在「截图设置」中调整截屏、快速 OCR、区域录屏快捷键：验证修饰键 1（`Ctrl`/`Shift`/`Alt`）、修饰键 2（`无` 表示两键，或自动排除修饰键 1 的剩余修饰键表示三键）、可搜索主键 `Select` 联动无重复，保存后全局热键生效。
- [ ] 在「截图设置」的「区域录屏」卡片切换 `MP4 H.264` 与 `WebP 动图`：确认 WebP 质量已改为带 `%` 后缀的 `NumberInput`（40–100，步进 5），MP4 模式下禁用并显示说明。
- [ ] 确认「常规设置」已移除剪贴板相关项；切换到「剪贴板 → 剪贴板设置」Tab，验证快捷粘贴快捷键 `Select` 组合器、监听开关与记录图片开关可正常修改、放弃或保存生效。

### 模块六：全量 `gpui-kit` 亮/暗双组主题
- [ ] 打开「常规设置 → 外观与主题」：确认「亮色主题」下拉包含 16 套亮色主题（首位 `Default Light`），「暗色主题」下拉包含 21 套暗色主题（首位 `Default Dark`），且支持关键词搜索。
- [ ] 在浅色模式下切换亮色主题（如 `Catppuccin Latte` / `Nord Light`）确认立即生效并持久化；在深色模式下切换暗色主题（如 `Tokyo Night` / `Dracula`）确认立即生效并持久化；点击顶栏右上角太阳/月亮按钮一键切换，确认准确在已选亮色主题与已选暗色主题之间来回切换；重启应用确认主题记忆完整恢复。
