# Batch 18 交付报告

日期：2026-12-15  
范围：翻译页保存/测试后收起输入框与根治截图翻译失败、全仓设置页 450ms 防抖自动保存、无前缀 8 种文件命名 `Select` 与默认 `D:\` 输出目录、OCR 无背景纯文字提示、取色浮窗精修、橡皮擦水彩渐隐拖尾、撤销/重做状态变色、截图历史大图预览现代化与贴图 `gpui-kit` 图标升级。

---

## 一、截图翻译失败真实根因与根治

### 真实根因（对比 `pages/translation.rs` 测试链与 `capture_shell.rs → services_impl.rs → ocr-translate` 调用链）
1. **`test_translation_service` 未将验证通过的配置落盘到 `state.config`**：此前连通性测试通过后仅在内存 `TESTED` 集合中记录指纹，未将 `draft` 与 `verified` 标志写回 `state.config` 和磁盘；用户在翻译页测试通过后直接去截图翻译，`translate_ocr_blocks` 读取到的仍是旧的未验证默认配置（`Baidu` + `baidu_verified = false`），立刻报错「请先在翻译设置中测试并保存此服务」。
2. **`save_settings` 静默回退 `provider` 且未同步 `raw_provider`**：此前保存未验证的翻译源时，`save_settings` 会执行 `next.translation_config.provider = previous_provider`，既悄悄把用户刚切换的引擎改回旧引擎，又导致 `raw_provider` 与 `provider` 不一致。
3. **空/空白 OCR 文字块触发整批校验失败**：`services_impl.rs::translate_blocks` 此前直接将原始 OCR 块交给 `translate_ocr_blocks`，若识别结果中夹杂空白文本块，会被 `blocks::validate` 以「翻译文字块为空」拒绝整批请求。

### 修复方案
- **`crates/ocr-translate/src/translation/settings.rs` & `mod.rs`**：
  - 新增 `has_credentials`、`is_ready` 与 `mark_verified`；
  - `test_translation_service` 试译成功后立即标记 `verified` 并持久化到 `state.config` 与磁盘；
  - `save_settings` 移除静默回退 `provider` 的逻辑；
  - `translate_ocr_blocks` 与 `translate_text` 统一使用 `settings::is_ready` 校验，只要凭据完整或已验证即可直接翻译。
- **`apps/dock-mapper/src/services_impl.rs`**：`translate_blocks` 在构造请求前过滤空白 OCR 块，避免整批失败。
- **`crates/app-ui/src/pages/translation.rs`**：保存自动落盘或连通性测试通过后，自动折叠隐藏 API Key / AppID / Base URL / Model 明细输入框，转为紧凑「已就绪 · 当前翻译引擎摘要」状态卡片，右侧提供「编辑配置」按钮随时展开。

---

## 二、全仓 450ms 防抖自动保存 + 无前缀 8 种命名 `Select` + 默认 `D:\`

1. **统一防抖自动保存状态机（`crates/app-ui/src/components/autosave.rs`）**：
   - 新增 `AUTOSAVE_DEBOUNCE_MS = 450` 与 `AutoSaveTracker`（`Saved` / `Saving` / `Conflict`）；
   - 覆盖 `pages/capture_settings.rs`、`pages/settings.rs`、`pages/translation.rs`、`pages/clipboard.rs`（剪贴板设置 Tab）与 `pages/taskbar_widget.rs`；
   - 移除「保存设置」「放弃更改」按钮，顶栏右侧仅展示轻量实时状态标签（`已自动保存` / `保存中…` / `存在冲突未保存`）及「恢复默认 / 一键重置」按钮。
2. **彻底移除固定文件名前缀，升级 8 种无前缀动态命名（`crates/storage/src/config.rs`）**：
   - 移除 `ScreenshotConfig::filename_prefix` 与界面「文件名前缀」输入框（旧 `config.json` 残留 `filename_prefix` / `file_prefix` 宽容忽略）；
   - 新增 `FileNamingPattern` 持久化至 `AppConfig::file_naming_pattern`（默认 `CompactDateTime`），支持 8 种无前缀格式：`标准时间（紧凑）`、`标准时间（横杠分隔）`、`时间 + 毫秒`、`毫秒时间戳`、`秒级时间戳`、`短随机值（8 位）`、`UUID 随机值`、`时间 + 短随机`；
   - 新增统一函数 `generate_filename`、`unique_output_path_for_name`、`ensure_unique_output_path`，覆盖截图保存、历史另存、贴图保存与区域录屏，目标目录已有同名文件时自动在扩展名前追加 `_1`、`_2` 序号。
3. **默认输出目录改为 `D:\`**：
   - 新增 `storage::config::default_save_dir()`：优先返回 `D:\`，若本机不存在 `D:\` 盘符则安全回退系统图片目录；同步纳入全局重置默认值。

---

## 三、截图交互与视觉升级（`capture_shell.rs` + `canvas-bridge`）

1. **OCR 与常规状态提示无背景纯文字**：去掉右上角状态提示的胶囊背景填充与边框，直接以高对比干净纯文字呈现。
2. **取色放大镜浮窗现代化**：升级为 `rounded_lg` + `shadow_lg` 卡片、清晰 `11×11` 像素网格与中心红框十字准星、圆角色块预览、等宽 `#CCCCCC` 与 `(X, Y)` 坐标以及紧凑 `↑↓←→ 1px 微调 · C 复制 · Shift 切换` 提示。
3. **橡皮擦水彩渐隐拖尾 + 图标蒙版**：
   - `core-session/src/protocol.rs` `OverlaySnapshot` 新增 `eraser_trail`；
   - `canvas-bridge/src/overlay.rs` 实现 `watercolor_trail_alpha`（`500ms` 二次平滑衰减）及 3 层半透明羽化水彩笔触渲染；
   - `capture_shell.rs` 在拖拽擦除时记录带时间戳的轨迹点并在松手后继续驱动 16ms 帧刷新直至残影完全淡出；
   - `apps/dock-mapper/src/widget_icons.rs` 新增 `rasterize_eraser_cursor_mask` 从 `AllAssets` 光栅化 `IconName::Eraser`。
4. **撤销 / 重做按钮状态颜色区分**：查询 `session.document_overview()` 的 `can_undo` / `can_redo`：不可用时呈低透明暗灰禁用态，可用时呈高对比纯白亮色态，点击执行时给出 `220ms` 主色高亮脉冲反馈。

---

## 四、截图历史大图预览现代化 + 贴图 `gpui-kit` 图标

1. **截图历史大图预览（`crates/app-ui/src/pages/history.rs`）**：
   - 顶部紧凑分辨率/体积 `Tag` 与序号进度条 + 方向键提示；
   - 沉浸式自适应缩放舞台（`rounded_lg`、`shadow_sm`、左右悬浮 `‹` / `›` 切换按钮）；
   - 底部悬浮玻璃质感操作栏（复制、另存、贴图、OCR、二维码、转工作台、收藏、删除）。
2. **贴图悬浮工具栏图标升级（`crates/platform-win32/src/pin/native_pin.rs` + `apps/dock-mapper/src/widget_icons.rs`）**：
   - 新增 `PinToolbarIconSet`、`register_pin_toolbar_icons` 与 `GdiAlphaBlend` 单色抗锯齿蒙版绘制管线；
   - 启动时从 `gpui_kit::assets::AllAssets` 光栅化全部 8 枚 Lucide 图标（`Minimize2`、`Sun`、`Lock`、`LockOpen`、`MousePointerClick`、`Copy`、`ScanText`、`X`）注入原生贴图窗口。

---

## 五、验证结果与架构红线核查

1. **编译检查**：`cargo check --workspace --locked` —— **通过（0 error）**。
2. **依赖红线与 `Cargo.lock`**：
   - `cargo tree -p app-ui --depth 1`：不含任何 `figcraft-*` 直接依赖；
   - `cargo tree -p platform-win32 --depth 1`：不含 `gpui` / `figcraft`；
   - `git diff --stat Cargo.lock`：**零改动**（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。
3. **新增与更新单测**：
   - `storage::config::tests::file_naming_patterns_have_no_fixed_prefix_and_dedupe_duplicates`
   - `app_ui::components::autosave::tests::autosave_tracker_debounces_stale_generations_and_tracks_conflicts`
   - `canvas_bridge::overlay::tests::watercolor_trail_alpha_fades_smoothly_over_500ms`
   - `dock_mapper::widget_icons::tests::pin_toolbar_and_eraser_icons_rasterize_from_gpui_kit_assets`

---

## 六、人工验收清单

1. **翻译页折叠与截图翻译**：在翻译页填写任意有效引擎凭据并点击「测试连通性」，确认测试通过后输入框自动折叠为「已就绪 · 当前翻译引擎摘要」卡片（点「编辑配置」可重新展开）；随后触发截图并点击「原位译图」，确认直接翻译成功不再报未验证错误。
2. **全仓防抖自动保存**：在「截图设置」「常规设置」「翻译设置」「剪贴板设置」中任意修改开关、下拉或输入，确认约 0.5 秒后顶栏状态由 `保存中…` 变为 `已自动保存`，重启应用后配置保持生效。
3. **无前缀命名与默认 `D:\`**：在「截图设置」切换 8 种文件命名格式并保存截图，确认输出到 `D:\`（若存在）、无任何 `DockMapper_` / `Capture_` 前缀，且同秒连拍自动追加 `_1`、`_2`。
4. **截图视觉与橡皮擦水彩拖尾**：框选截图确认右上角 OCR 完成提示为无背景纯文字；预选阶段查看现代取色放大镜；使用橡皮擦拖动擦除观察 500ms 渐隐水彩拖尾；观察撤销/重做按钮在不可用（暗灰）、可用（亮白）与点击脉冲间的状态切换。
5. **历史大图预览与贴图图标**：在截图历史页点击卡片打开大图预览，测试左右悬浮箭头与方向键切换；贴图后悬停底部工具栏确认全部图标均为清晰的 `gpui-kit` Lucide 图标。
