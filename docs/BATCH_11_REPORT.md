# Batch 11 交付报告

日期：2026-12-13  
范围：截图录屏与贴图故障根治、`Ctrl+2` 历史顺序贴图、截图选区自动离线 OCR、全局入口收敛（只留 `Ctrl+1` / `Ctrl+2`）、顶栏去图标与系统监控去实时采样、全仓 `TabBar` 样式升级、纯系统注册表按键映射（中文修饰键短名 + 默认 `左Alt → 左Ctrl` + 禁用 `Select` 展示注册表）、工作台主题色联动（彻底消除发黑）、默认 `GitHub Light` / `GitHub Dark` 双主题、一键全局重置与详细运行日志增强。

---

## 一、截图内贴图失败与录屏失败的真实代码根因及修复链路

### 1. 截图内「贴图失败」真实根因与修复
- **代码根因**：
  - `crates/app-ui/src/capture_shell.rs` 在执行贴图动作时，原构造贴图 ID 为 `format!("pin-{}-{seq}", timestamped_filename("capture", "png"))`，生成的字符串形如 `pin-capture_1797175200000.png-1`，包含非法字符 `.`。
  - `crates/platform-win32/src/pin/mod.rs` 的 `PinContext::create` 对 `id` 执行严格白名单校验（仅允许 ASCII 字母/数字/`-`/`_`），导致截图内每次点击贴图都必然触发 `"贴图 ID 无效"` 错误而失败。
- **修复链路**：
  - 在 `crates/app-ui/src/services.rs` 新增 `make_valid_pin_id(prefix, seq)` 统一生成严格符合白名单字符集的唯一 ID，同步替换 `capture_shell.rs`、`pages/history.rs` 与 `window_router.rs`（`Ctrl+2`）三处贴图创建入口。
  - 全链路接入 `runtime_logs` 记录贴图创建坐标、尺寸、ID 及任何底层失败原因。

### 2. 截图内「录屏失败」真实根因与修复
- **代码根因**：
  1. **静止画面首帧缺失导致封装失败**：`crates/recorder/src/session.rs` 中 DXGI `AcquireNextFrame` 在桌面画面无刷新时持续返回 `DXGI_ERROR_WAIT_TIMEOUT (0x887A0027)`；若用户开始录制后画面静止即停止，MP4 写入样本数为 0、WebP `has_first_frame` 为 `false`，停止时直接报错 `未采集到任何可编码 MP4 帧` / `未采集到任何可编码帧`。
  2. **同进程 DXGI 句柄占用隐患**：此前仅按精确 `MonitorRect` 移除单输出缓存，多屏或显示参数微调时仍可能残留 `IDXGIOutputDuplication` 占用。
  3. **MP4 硬件转软件回退残留空文件与错误遮蔽**：`crates/recorder/src/mp4_sink.rs` 硬件编码器初始化失败回退软件编码器前未清理残留输出文件，且丢失硬件侧原始错误上下文；`border_window.rs` 注册窗口类未显式放行 `ERROR_CLASS_ALREADY_EXISTS (1410)`。
- **修复链路**：
  - `crates/recorder/src/session.rs`：启动录屏前调用 `shared_capture_manager().clear()` 释放同进程全部 DXGI 预热句柄；首次遇到 `DXGI_ERROR_WAIT_TIMEOUT` 且尚未写入首帧时，通过仅选区大小的 `capture_crop_region_bgra`（绝不整屏回读）注入首帧（WebP 直推 `WebpSink`，MP4 通过 `D3dCropPipeline::upload_seed_bgra_for_mp4` 上传至 GPU 环形纹理并按需转换 NV12），确保静止桌面录屏 100% 正常出片。
  - `crates/recorder/src/mp4_sink.rs`：硬件初始化失败回退前自动删除残留输出文件，并在双重失败时同时保留硬件与软件原始错误信息。
  - `crates/recorder/src/border_window.rs`：显式容忍 `ERROR_CLASS_ALREADY_EXISTS (1410)` 并在失败时附带完整 Win32 错误码。
  - `crates/app-ui/src/record_capsule.rs` & `capture_shell.rs`：录屏启动参数（格式/FPS/选区/显示器/目录）、开始录制、停止落盘与异常全部写入 `runtime_logs`。

### 3. `Ctrl+2` 历史按新旧顺序贴图与移除失败「重试」按钮
- **顺序贴图游标**：在 `crates/app-ui/src/services.rs` 实现 `HistoryPinCursor`，在 `apps/dock-mapper/src/window_router.rs` 实现 `RouterCommand::TriggerQuickPin`：
  - 按下 `Ctrl+2`（或托盘菜单点击「快速贴图」）时读取截图历史（按最新到最旧排序），依次取出下一张尚未贴出的历史图并创建置顶贴图窗；
  - 跳过磁盘缺失项；当有新截图入库导致顶部 ID 变化时自动重置游标到最新项；循环到底后自动回到第 1 项并给出提示；历史为空时弹出清晰提示并写入运行日志。
- **移除截图内所有「重试」按钮**：彻底删除 `capture_shell.rs` 的 `retryable_op`、`retry_last_failed` 与状态胶囊「重试」按钮，出错时仅展示简洁清晰的红色中文文本提示，完整原因写入运行日志。

---

## 二、全局入口收敛与截图选区自动离线 OCR

1. **全局快捷键与入口精简**：
   - `crates/platform-win32/src/events.rs`、`apps/dock-mapper/src/{services_impl.rs, window_router.rs}`、`crates/app-ui/src/pages/capture_settings.rs`、`crates/app-ui/src/tray_menu_popup.rs`：
   - 截图设置页仅保留两个全局快捷键：`快速截图`（默认 `Ctrl+1`）与 `快速贴图`（默认 `Ctrl+2`），同步保留剪贴板页的 `快捷粘贴`（默认 `Ctrl+Shift+V`）；
   - 彻底移除「快速 OCR」和「区域录屏」的全局热键注册、截图设置页顶栏按钮与系统托盘右键菜单项；托盘菜单收敛为「快速截图」「快速贴图」「快捷粘贴」「打开主窗口」「退出 DockMapper」5 项核心入口。
2. **截图选区自动离线 OCR**：
   - 从 `capture_shell.rs` 工具栏移除手动「OCR 识别」按钮（工具栏按钮数收敛至 18）；
   - 框选完成或拖拽调整选区停手 `140ms` 后，后台自动调用离线 PP-OCRv6 识别当前选区（严格绑定 `auto_ocr_generation` 选区代际 ID，拖动/调整/关闭/导出时自动丢弃旧结果，不阻塞画布）；
   - 识别完成后在选区模式直接支持悬停高亮与点击复制文字（同时优先放行 8 向调整手柄不干扰选区调节）；切换标注工具时保留已识别文本块，点击「原位译图」直接复用实现秒翻，并在运行日志记录耗时与文本块数量。

---

## 三、顶栏去图标、仪表盘去实时采样展示与全仓 `TabBar` 升级

1. **顶部 `TitleBar` 移除应用图标**：从 `crates/app-ui/src/main_shell.rs` 自定义 `TitleBar` 左侧移除 `app-icon.png` 图标，仅保留动态窗口标题与右侧主题切换按钮；Windows 任务栏与托盘继续保留纯内存 `HICON`。
2. **系统监控（`crates/app-ui/src/pages/dashboard.rs`）**：移除顶部采样周期 `TabBar`、刷新按钮、「实时采样」状态标签以及「采样周期 / 环形缓冲」文案，仅展示简洁的 CPU / 内存 / GPU / 网络指标卡片、精简「系统概览」与实时趋势图表。
3. **全仓 `TabBar` 样式升级**（核对本机 `gpui-component-0.13.0/src/tab/tab_bar.rs`，确认原生支持 `underline()` / `pill()` / `outline()` / `segmented()` / `folder()`）：
   - **一级页面页签**统一改为 `TabBar::underline()`：`main_shell.rs`（折叠侧栏截图子页签）、`pages/settings.rs`（常规设置 / 运行日志）、`pages/clipboard.rs`（剪贴板历史 / 剪贴板设置）、`studio_shell.rs`（文档标签栏）。
   - **页面内部轻量筛选/模式切换**统一改为 `TabBar::pill()`：`pages/settings.rs`（外观模式 / 日志级别）、`pages/clipboard.rs`（分类筛选）、`pages/history.rs`（收藏 / 时间筛选）、`pages/translation.rs`（翻译引擎切换）、`studio_shell.rs`（导出格式 / 倍率 / 范围）。

---

## 四、按键映射彻底切为纯系统注册表模式

1. **左右修饰键中文短名与默认规则**：
   - `crates/platform-win32/src/input/key_types.rs`：`short_label()` 统一改为 `左Shift / 右Shift / 左Ctrl / 右Ctrl / 左Alt / 右Alt / 左Win / 右Win`，并保留中英文双向搜索别名（搜 `lalt` / `alt` / `ctrl` / `左` 均可命中）。
   - `crates/app-ui/src/pages/key_mapper.rs`：新增规则默认源键改为 **`左Alt`（`KeyCode::Alt`）**、默认目标键改为 **`左Ctrl`（`KeyCode::ControlLeft`）**。
2. **禁用态 `Select` 展示系统注册表条目**：
   - 将启动时读取到的 Windows `Scancode Map` 注册表条目通过 `decode_registry_mapping_rows` 解析，逐行使用禁用态 `Select::new(...).disabled(true)` 展示 `源键 → 目标键` 对应关系；未配置时展示简洁空态提示。
3. **彻底移除运行时 Hook 映射**：
   - 从 `pages/key_mapper.rs`、`apps/dock-mapper/src/{main.rs, services_impl.rs}` 移除「运行时映射」开关与低级键盘 Hook 启停调用；所有规则修改通过 UAC 管理员助手写入 `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layout\Scancode Map`，写入或还原完成后以清晰 `Alert` 与 `Notification` 提示**「已写入系统键位映射表，重启电脑后生效」**。

---

## 五、工作台主题色全面联动（彻底消除发黑）

- **根因**：① `render_left_panel`、`render_right_inspector` 与 `top_tab_header` 此前未显式绑定 `cx.theme().sidebar` / `sidebar_border`；② 新建空白文档在 `figcraft-doc` 中的 `Color::DEFAULT_PAGE` 为深炭色，经 `RenderBackground::PageDefault` 渲染后在亮色主题下也呈大片深色，在暗色主题下则与侧栏融为一片死黑。
- **修复（`crates/app-ui/src/studio_shell.rs`）**：
  - 新增 `derive_studio_canvas_backdrop_rgb(is_dark, sidebar_rgb, muted_rgb, bg_rgb)`，依据当前激活主题动态派生画布外围工作区底色：浅色主题派生柔和浅灰且与侧栏拉出明度差，暗色主题确保明显高于纯黑（亮度 `>= 0.14`）且比侧栏抬高一层明度；
  - 空白/未自定义背景的标签页以 `RenderBackground::SolidRgba8(...)` 与主题实时联动，切换亮/暗主题瞬间同步刷新且不污染撤销栈；用户手动设置页面背景色或打开已有 `.figcraft` 文件后自动尊重文档背景色；
  - 左右侧栏与顶栏统一绑定 `cx.theme().sidebar` 与 `cx.theme().sidebar_border`，底部悬浮工具栏绑定 `cx.theme().popover` 与 `cx.theme().border`，新建文字默认前景色随当前背景亮度自适应高对比度。

---

## 六、GitHub 默认双主题、一键全局重置与运行日志增强

1. **默认双主题调整为 GitHub Light / GitHub Dark**：
   - `crates/app-ui/src/themes.rs`：`LIGHT_THEME_CATALOG[0]` 调整为 `GitHub Light`（`DEFAULT_LIGHT_THEME`），`DARK_THEME_CATALOG[0]` 调整为 `GitHub Dark`（`DEFAULT_DARK_THEME`），`Default Light` / `Default Dark` 仍保留在可选列表中；
   - `crates/storage/src/config.rs`：`AppConfig::default()` 同步更新为 `theme = "system"`、`light_theme_name = "GitHub Light"`、`dark_theme_name = "GitHub Dark"`。
2. **全应用「一键重置」**：
   - `crates/app-ui/src/pages/settings.rs`、`crates/app-ui/src/main_shell.rs`、`apps/dock-mapper/src/services_impl.rs`：
   - 确认弹窗后一次性重置全部模块配置（热键 `Ctrl+1` / `Ctrl+2` / `Ctrl+Shift+V`、截图目录与命名、录屏参数、剪贴板开关与图片记录、翻译引擎与语言预设、按键映射本地规则、开机自启与托盘行为、外观模式 `system` + `GitHub Light` / `GitHub Dark` + 默认字体），保留截图与剪贴板历史；
   - 重置后通过 `SettingsPageEvent::GlobalReset` 立即刷新所有已打开页面的草稿并重新应用主题、字体与热键。
3. **运行日志详细度增强**：
   - 覆盖应用启动（配置摘要、主题/字体、全局热键注册结果及冲突、注册表扫描）、极速截图（抓屏后端/分辨率/DPI/耗时/失败原因）、自动离线 OCR（耗时/文本块数/失败原因）、原位译图、截图复制/保存/贴图、`Ctrl+2` 快速贴图（命中历史 ID/游标位置/回绕/缺失跳过）、区域录屏（启动参数/停止结果/完整错误链）、键位映射本地保存与注册表读写、工作台打开文件及一键全局重置。

---

## 七、验证结果与架构红线核查

> 按要求跳过触碰真实数据目录的强杀烟测，全部编译、单测与依赖红线核验均使用 `--locked` 通过：

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **219 passed, 0 failed**（3 个需外部模型/网络的 `ocr-translate` 测试与 24 个上游 `paddleocr_rs_onnx` doc-test 为既有 `ignored`）：
   - `app-ui`：**50 passed**（新增：`history_pin_cursor_advances_wraps_resets_on_new_top_and_handles_empty`、`auto_ocr_generation_rejects_stale_or_dragging_results`、`registry_readonly_rows_decode_scancode_map_with_chinese_modifier_labels`、`studio_canvas_backdrop_links_theme_and_avoids_pitch_black`；更新：`toolbar_centers_on_crop_and_flips_near_edges`、`key_select_items_use_short_labels_and_match_aliases`、`builtin_theme_set_json_parses_cleanly_and_covers_all_catalog_entries`）
   - `storage`：**40 passed**（新增：`default_config_resets_all_modules_to_batch11_defaults`；更新：`loads_config_with_utf8_bom`）
   - `platform-win32`：**54 passed**（更新：`mapping_names_use_compact_short_labels_and_support_alias_search`、`decode_pairs_summary_and_local_matching`）
   - `recorder`：**8 passed**（含 `mp4_hardware_recording_with_cursor_and_prewarmed_dxgi_starts_and_finishes`）
   - `core-session`：**16 passed**（7 单元 + 9 集成）
   - `canvas-bridge`：**9 passed**
   - `ocr-translate`：**33 passed**（+3 ignored）
   - `paddleocr_rs_onnx`：**9 passed**（+24 doc-tests ignored）
3. **依赖边界与 `Cargo.lock` 核验**：
   - `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 无任何直接 `figcraft-*` 依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none | Select-String "gpui|figcraft"`：输出为空，确认 `platform-win32` 零 `gpui` / `figcraft` 依赖。
   - `git diff --name-only Cargo.lock`：输出为空，确认 `Cargo.lock` 零改动（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 八、人工验收清单

1. **截图内贴图与录屏**：按 `Ctrl+1` 框选区域，点击「置顶贴图」验证原生贴图窗正常弹出；再次截图点击「区域录屏」→「开始录屏」→ 静止 2 秒后停止，验证 MP4 与 WebP 均可正常生成且无报错；查看「运行日志」确认记录完整。
2. **`Ctrl+2` 历史顺序贴图**：连续按 `Ctrl+2`，验证按截图历史从最新到最旧依次贴出不同图片；新截一张并保存后再按 `Ctrl+2`，验证游标自动回到最新项。
3. **自动离线 OCR**：按 `Ctrl+1` 框选包含文字的区域，确认工具栏无手动 OCR 按钮、停手约 140ms 后自动识别并可点击复制文字；点击「原位译图」验证直接复用结果生成译文图层。
4. **入口收敛与 UI 精修**：核对截图设置页仅剩 `快速截图 (Ctrl+1)` 与 `快速贴图 (Ctrl+2)`；右键系统托盘确认仅 5 项核心菜单；确认主窗口顶栏左侧无应用图标（任务栏与托盘仍有图标）；系统监控页无实时采样/周期切换控件；各页 `TabBar` 呈现下划线（一级页签）与柔和胶囊（次级筛选）样式。
5. **纯注册表按键映射**：打开「按键映射」页，确认无「运行时映射」开关，新增规则默认 `左Alt → 左Ctrl`，下拉项显示中文左右修饰键，系统注册表已有条目以禁用态 `Select` 逐行展示，写入系统后提示「重启电脑后生效」。
6. **工作台视觉层次与主题/重置**：在「工作台」切换 `GitHub Light` / `GitHub Dark` 及其他主题，确认左右侧栏、画布工作区与悬浮工具栏层次分明且不发黑；在「常规设置」点击「一键重置」，确认确认弹窗后全应用配置恢复默认且不误删截图/剪贴板历史。
