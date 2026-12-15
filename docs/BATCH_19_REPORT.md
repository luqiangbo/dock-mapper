# Batch 19 交付报告

日期：2026-12-15  
范围：全仓中文汉化（含 Dialog Cancel/OK）、原位翻译架构重构（去控制框 / 统一字号 / 批量提速 / 点击来回切换）、`Esc` 直关与取色浮窗精修、绘制延迟修复（Pending Draft）、橡皮擦红圈与连续插值擦除、系统监控四卡等高与 2×2 多维可视化升级。

---

## 一、全仓中文化审计（修复弹窗 Cancel / OK 及组件默认英文）

1. **统一 `gpui-kit`（`gpui-component-0.13.0`）中文区域设置**：
   - 在 `apps/dock-mapper/src/main.rs` 的 `gpui_kit::init(cx)` 之后立即调用 `gpui_kit::component::set_locale("zh-CN")`，统一将 `gpui-component` 内置的 `Dialog`、`Select`、`ColorPicker`、`Input`、`Empty`、`ContextMenu` 默认英文（`Cancel` / `OK`、`Search...`、`No results` 等）切换为内置 `zh-CN` 本地化词条。
2. **显式汉化全仓全部 9 处 `open_alert_dialog` 按钮文案**：
   - `crates/app-ui/src/pages/clipboard.rs`：「删除条目」（`取消` / `删除`）、「清空未收藏记录」（`取消` / `清空`）
   - `crates/app-ui/src/pages/history.rs`：「删除截图」（`取消` / `删除`）、「清空未收藏截图」（`取消` / `清空`）
   - `crates/app-ui/src/pages/key_mapper.rs`：「写入 Windows 注册表 Scancode Map」（`取消` / `确认写入`）、「清除并还原 Windows Scancode Map」（`取消` / `确认还原`）
   - `crates/app-ui/src/pages/settings.rs`：「一键重置全应用默认设置」（`取消` / `确认重置`）、「清空运行日志」（`取消` / `确认清空`）
   - `crates/app-ui/src/pages/translation.rs`：「重置翻译与术语表配置」（`取消` / `确认重置`）
3. **全仓英文残留巡检**：
   - 扫描 `crates/app-ui/src/` 全部页面、弹窗与组件，除通用行业专有名词/缩写（`CPU`、`GPU`、`VRAM`、`OCR`、`HEX`、`RGB`、`API Key`、`URL`、`PNG`、`WebP`、`SVG`、`PDF`、`MP4`、`Ctrl`/`Shift`/`Alt`/`Esc`、主题与服务商名）外，无残留英文按钮、标题或提示文案。

---

## 二、截图原位翻译架构重构（去控制框 + 统一字号 + 批量提速 + 点击来回切换）

1. **彻底消除翻译后的控制框（独立只读译文覆盖层）**：
   - `crates/core-session/src/protocol.rs` 新增 `TranslationOverlayBlock`，完全独立于 `figcraft-doc`，不再向文档插入可选/可编辑节点，绝不产生包围盒或 8 向控制框。
   - `crates/app-ui/src/capture_shell.rs` 在选区上方直接以 GPUI 原生文本引擎渲染只读微圆角译文块；复制、保存、贴图导出时通过 `crates/core-session/src/session.rs` 新增的 `export_crop_rgba_with_translations` / `export_crop_png_bytes_with_translations` 使用临时离屏渲染管线平滑合成到最终输出图像，且绝不污染主文档树。
2. **字号统一 + 干净排版算法（`crates/app-ui/src/capture_translate_layout.rs`）**：
   - **段落聚类（`cluster_ocr_blocks`）**：按阅读顺序、行高相近度（`<= 1.35x`）、垂直间距与水平重叠/左对齐将 OCR 碎行聚合成合理段落；
   - **中位数基准字号归一化（`compute_median_line_height`）**：取当前选区所有 OCR 行高的中位数作为正文统一基准字号，仅当块高度显著高于中位数（`> 1.4x`）且文本较短时归入标题档；
   - **边缘背景采样 + 安全延展与字号下限（`sample_edge_background_and_contrast`、`build_translation_overlay_blocks`）**：采样原框 4 条边缘中位数 RGB 作为微圆角遮罩背景色，按相对亮度自动选择高对比深/浅字色；溢出时先向选区内空白安全延展，仍放不下时温和缩小并保留 `11px` 最小可读字号下限。
3. **批量提速与连接复用**：
   - `crates/ocr-translate/src/translation/providers.rs`：将 `reqwest::Client` 升级为进程级 `OnceLock<Client>` 单例复用（`pool_idle_timeout = 90s`、`tcp_keepalive = 60s`），消除每次翻译重建客户端与重复 TLS 握手开销；
   - 截图翻译优先直接复用选区自动离线 OCR 产出的文本块，并在 `runtime_logs` 记录 `ocr_ms`、`request_ms`、`total_ms` 与批量块数，便于量化观测。
4. **点击按钮在「译文 ↔ 原图」之间零延迟来回切换**：
   - `TranslationOverlayState` 绑定 `selection_generation` 缓存译文；再次点击工具栏「原位译图」按钮即刻隐藏/显示已缓存译文（Tooltip 在「当前已显示译文，再次点击恢复原图」与「点击重新显示译文」之间动态切换）；仅当用户调整/移动选区导致 `selection_generation` 递增时自动清空旧缓存。

---

## 三、截图 `Esc` 直关 & 取色浮窗精修

1. **`Esc` 等同于点击 `×` 立即关闭截图**：
   - 调整 `capture_shell.rs` 的 `decide_capture_key_action` 与 `on_key_down`：仅当原位文字编辑处于中文 IME 拼写组合期（`is_composing == true`）时放行给输入法取消候选；其余任何状态按下 `Esc` 直接关闭截图窗口，彻底不再退回预选取色界面。
2. **取色放大镜精修**：
   - 紧凑纵向暗色卡片（`152px` 宽、`#181A1F` 背景、`1px` 柔和描边 `rgba(255,255,255,0.14)`、`rounded_lg`、`shadow_lg`）；
   - `11×11` 整数倍清晰像素网格叠加极淡网格线与中心双色高对比十字准星框；
   - 下半区紧凑圆角色块 + 等宽 HEX 值 + `(X,Y)` 坐标与精简 `C 复制 · ↑↓←→ 微调` 提示，靠近右/下边缘自动翻转象限。

---

## 四、根治绘制延迟 & 橡皮擦红圈 + 连续插值擦除

1. **绘制线段/矩形延迟真实根因与根治**：
   - **根因**：此前 `capture_shell.rs::finish_annotation_drag` 在松手瞬间立即执行 `o.draft_preview = None` 清除 Overlay 草稿，而此时后台 `figcraft-render` 线程尚未完成新图形的光栅化与 GPU 上传，导致视觉上出现“松手先消失空白一下再突然弹出”的明显延迟卡顿。
   - **修复（Pending Draft）**：在 `canvas-bridge` 的 `CanvasViewEvent` 新增 `FrameCommitted` 事件并在 `FigCanvasView` 上传新 `RenderImage` 后发出；`capture_shell.rs` 松手提交时保留 `draft_preview`（设置 `pending_draft_awaiting_frame = true`），直到收到 `FrameCommitted` 再原子清除草稿，实现松手零闪烁无缝衔接。
2. **橡皮擦红圈 + 高频连续插值擦除**：
   - `crates/canvas-bridge/src/overlay.rs`：橡皮擦范围光标升级为清晰 `#EF4444` 红色圆环（`1.8px`）+ 极淡半透明红底填充（`rgba(239,68,68,0.14)`）；
   - `crates/app-ui/src/capture_shell.rs`：新增 `interpolate_eraser_segment` 按 `max(3.0px, radius * 0.3)` 密集插值生成连续轨迹点，同步灌入擦除路径与水彩拖尾（上限提升至 `256` 点），高速扫过细直线/箭头也能连贯命中且拖尾丝滑连贯。

---

## 五、系统监控页改造（`crates/app-ui/src/pages/dashboard.rs`）

1. **顶行 4 卡严格等高**：外层网格启用 `items_stretch()`，每张卡片设 `h_full()` 并统一三段垂直排布与固定槽位高度（网络卡补齐等高进度条槽位），4 卡在各断点下严格齐平。
2. **移除冗余文本项**：删除「系统概览」卡片及其中的「运行平台」「物理内存」「GPU 计数器」「网络吞吐」4 项纯文字信息。
3. **2×2 实时多维硬件可视化区**：
   - **CPU 与内存实时趋势图**：双曲线面积图 + 底部内存已用/可用/总量细分进度条；
   - **网络上传与下载双轨吞吐图**：自适应 `KB/s` / `MB/s` 双曲线面积图 + 本次会话累计与峰值统计；
   - **GPU 核心与显存（VRAM）趋势图**：GPU 与 VRAM 双曲线面积图 + 显存占用进度条（无计数器时优雅展示占位提示）；
   - **磁盘实时读写速率趋势图**：复用 `disk_read_bytes_per_sec` 与 `disk_write_bytes_per_sec` 渲染读取/写入双曲线面积图与峰值速率。

---

## 六、验证结果与架构红线核查

1. **编译检查**：`cargo check --workspace --locked` —— **通过（0 error，0 新增 warning）**。
2. **全仓单测**：`cargo test --workspace --locked --lib` —— **全部通过（0 failed）**，含本次新增/更新单测：
   - `app_ui::capture_translate_layout::tests::cluster_ocr_blocks_merges_adjacent_body_lines_but_keeps_heading_separate`
   - `app_ui::capture_translate_layout::tests::median_base_font_normalizes_body_and_promotes_heading`
   - `app_ui::capture_translate_layout::tests::translation_overlay_state_toggles_cached_and_invalidates_on_generation_change`
   - `app_ui::capture_shell::tests::capture_key_routing_esc_layers_and_backspace_delete`
   - `app_ui::capture_shell::tests::eraser_segment_interpolation_and_capsule_hit_on_fast_sweep`
   - `app_ui::capture_shell::tests::pending_draft_stays_visible_until_frame_committed`
   - `app_ui::pages::dashboard::tests::derived_chart_samples_handle_missing_counters_and_convert_rates`
3. **依赖红线与 `Cargo.lock`**：
   - `cargo tree -p app-ui --depth 1`：不含任何 `figcraft-*` 直接依赖；
   - `cargo tree -p platform-win32 --depth 1`：不含 `gpui` / `figcraft`；
   - `git diff --stat Cargo.lock`：**零改动**（`ort` / `ort-sys` 保持 `2.0.0-rc.12`）。

---

## 七、人工验收清单

1. **全仓中文弹窗**：在剪贴板、截图历史、按键映射、常规设置、翻译设置触发任意确认弹窗，确认按钮显示中文「取消」「删除」「清空」「确认重置」等，无 `Cancel` / `OK` 残留。
2. **截图原位翻译**：框选包含多行英文的区域点击「原位译图」，确认无任何包围盒或 8 向控制框、正文字号统一且背景自然；再次点击按钮秒切恢复原图，再点击零延迟恢复译文；复制/保存/贴图时译文同步合成输出。
3. **`Esc` 直关与取色器**：预选阶段观察紧凑深色 `152px` 取色放大镜；框选或绘图后按 `Esc` 确认立刻关闭截图窗口（不再退回取色）；中文输入法拼写组合期按 `Esc` 仅取消输入法候选。
4. **绘制零延迟与橡皮擦红圈**：使用直线/矩形工具快速绘制并松手，确认无松手闪烁或空白延迟；切换橡皮擦确认光标跟随清晰红色圆圈，高速扫过细直线可连贯擦除并伴随丝滑水彩渐隐拖尾。
5. **系统监控页**：打开系统监控页，确认顶行 4 张指标卡严格等高、「系统概览」冗余项已移除，下方 2×2 实时可视化图表（CPU/内存、网络、GPU/VRAM、磁盘读写）在亮/暗主题下清晰流畅。
