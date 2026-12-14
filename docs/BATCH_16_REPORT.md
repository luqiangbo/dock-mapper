# Batch 16 交付报告

日期：2026-12-14  
范围：修复任务栏 GPU 不显示与 Windows 网速统计偏差、固定微软雅黑与字重 `Select`、新增固定宽度（默认）/紧凑布局切换、移除迷你折线与悬停微衬底并升级带底色底部进度条、原生拖拽自由分组与全宽卡片响应式重构、悬浮窗紧贴任务栏上方定位与 `gpui-kit 0.13.0` 样式重构。

---

## 一、任务栏「GPU 不显示」与「Windows 网速不准确」的真实根因与修复

### 1. 任务栏 GPU 不显示的根因与修复
- **根因 1（PDH 引擎范围过窄）**：此前 `crates/platform-win32/src/telemetry/hardware_telemetry.rs` 仅订阅 `\GPU Engine(*_engtype_3D)\Utilization Percentage`，当系统处于视频解码、计算负载或集显/独显多适配器场景且 3D 引擎无活动实例时，返回 `None`。
  - **修复**：改用语言无关的 `PdhAddEnglishCounterW` 订阅全引擎 `\GPU Engine(*)\Utilization Percentage`，按引擎类型（`engtype_3d` / `engtype_compute` / `engtype_videodecode` 等）分组求和后取峰值（与 Windows 任务管理器 GPU 总占用口径一致）并钳制至 `0.0–100.0`。
- **根因 2（安全区阈值与空值展示）**：Windows 11 居中任务栏避让起点 `0.56` 在较宽托盘下可能挤压最右侧 `[GPU]` 分组；
  - **修复**：在 `crates/platform-win32/src/taskbar_widget/layout.rs` 将居中任务栏避让起点微调至 `0.52`（左对齐 `0.30`），并在 `mod.rs` 布局变化时向 `runtime_logs` 输出 `safe_width`、`requested_width`、`shown_groups`、`clipped_groups` 便于诊断；当 `gpu_percent` / `vram_percent` 为 `None` 时强制保留槽位并绘制 `[Icon] --`，绝不折叠宽度。

### 2. Windows 实时网速统计不准确的根因与修复
- **根因**：此前 `crates/platform-win32/src/telemetry/network_monitor.rs` 虽已使用 64 位 `GetIfTable2`（`InOctets`/`OutOctets`），但未解析 `MIB_IF_ROW2` 的 `Description` 与 `Alias`，导致部分上报 `HardwareInterface == true && ConnectorPresent == true` 的虚拟桥接/过滤/捕获/蓝牙/Hyper-V/代理适配器（如 `vEthernet (Hyper-V)`、`Wi-Fi Direct`、`Bluetooth PAN`、`Npcap`、`WFP`、`QoS`、`Wintun`/`Clash` 等）与真实物理网卡同时被累加，造成网速翻倍或虚高。
- **修复**：解析 `MIB_IF_ROW2.Description` 与 `Alias`，在 `is_excluded_virtual_adapter()` 中过滤上述虚拟/过滤/捕获适配器，严格仅累加 `OperStatus == IfOperStatusUp`、`HardwareInterface && !FilterInterface && ConnectorPresent && media_connected` 且排除 Loopback (24) / Tunnel (131) 的物理网卡（纯虚拟环境才回退默认路由单接口）；保持单调时钟真实 `dt` 换算、首次采样基线输出 `0.0` 及计数器回退保护，全仓统一 `1024` 换算口径。

---

## 二、配置模型精简与向后兼容（`crates/storage/src/config.rs`）

1. **固定字体为微软雅黑**：移除 `font_family` 配置项，运行时固定规范化为 `FIXED_TASKBAR_FONT_FAMILY = "Microsoft YaHei UI"`（宽容反序列化旧 `config.json` 中的 `font_family`）。
2. **新增宽度布局模式**：`TaskbarWidgetWidthMode::{Fixed, Compact}`，默认 `Fixed`（固定宽度防晃动）。
3. **移除迷你折线与悬停微衬底**：简化为 `show_bottom_bar: bool`（默认 `true`）；向后兼容反序列化旧字段 `show_hover_pill`（静默忽略）与 `visual_indicator`（`"none"` → `false`，`"bottom_bar"` / `"sparkline"` → `true`）。
4. **字重 5 档规范化**：支持 `300` / `400` / `500`（默认）/ `600` / `700`。
5. **拖拽编排纯函数**：新增 `insert_item_as_new_group`、`drop_item_into_group`（含满 2 项拒绝第 3 项校验与组内上下交换）、`move_group_to`。

---

## 三、Win32 任务栏渲染升级（`crates/platform-win32/src/taskbar_widget/{layout,mod}.rs`）

1. **固定宽度（默认）vs 紧凑布局**：
   - `Fixed` 模式按模板字符预算（网速 `999.9M` / `999.9 MB/s`、百分比 `100%`、GB `99.9G`、磁盘 `999M`）锁定每组宽度，槽位内数值右对齐，彻底消除数值跳动导致的整条挂件晃动；
   - `Compact` 模式按实时文本宽度动态紧贴排布，收紧图标与文字间距至 `2px`。
2. **带底色轨道的圆角底部进度条**：
   - 删除迷你折线绘制代码与历史折线缓冲；
   - `show_bottom_bar == true` 时绘制 `2.75px × scale` 圆角进度条：先铺柔和半透明单色底轨（深色任务栏 `0x42` ~26% 白色、浅色任务栏 `0x38` ~22% 深炭），再叠加高对比度实心单色圆角填充条，并为单/双行留出垂直呼吸间距不压字。
3. **微软雅黑 5 档字重视觉区分**：`300` 选用 `Microsoft YaHei UI Light`（`FW_LIGHT`），`400` 常规，`500` 常规 + Alpha 伽马 `0.82` 微增厚，`600` 粗体，`700` 粗体 + Alpha 伽马 `0.76`，确保切换档位肉眼可辨。
4. **移除悬停微衬底**：删除悬停药丸底色绘制，保留 `WM_MOUSEMOVE` + `TrackMouseEvent(TME_LEAVE)` 仅用于触发悬停详情浮窗。

---

## 四、悬浮窗紧贴定位与 `gpui-kit 0.13.0` 样式重构

1. **精准紧贴任务栏上方（`window_style.rs` + `window_router.rs`）**：
   - `AppEvent::TaskbarWidgetHoverEnter` 携带真实 `taskbar_top`；新增 `compute_taskbar_flyout_rect()` 按显示器真实 DPI 将浮窗底边精准定位在 `taskbar_top - 6px`（逻辑像素），水平居中挂件并钳制在工作区内；窗口高度收紧至 `384px` 消除底部空白，移出宽限微调至 `300ms`。
2. **浮窗界面重构（`crates/app-ui/src/taskbar_flyout_popup.rs`）**：
   - 2×2 硬件卡片网格（CPU / 内存 / GPU / 显存，含同源 `Icon`、等宽数值、副字与 `Progress`）；
   - 网络与磁盘概览卡片（活动网卡名 + 局域网 IPv4 + `gpui-kit` `Clipboard` 一键复制 IP、实时/累计流量与磁盘读写）；
   - Top 5 进程区（`TabBar::pill()` 切换 CPU/内存、`list_hover` 悬停高亮、序号徽章）；
   - 极简底栏（`Separator::horizontal()` + 状态 `Tag` + `Button::ghost()`「打开系统监控」）。

---

## 五、设置页原生拖拽自由分组与全宽 5 卡响应式布局（`crates/app-ui/src/pages/taskbar_widget.rs`）

- 使用 GPUI 原生 `on_drag` / `drag_over` / `on_drop` / `can_drop` 实现：拖指标并入未满分组、组内上下互换、拖入组间插入槽拆分新单行分组、拖动手柄重排整组、拖回底部「未启用指标池」禁用，附带半透明幽灵预览卡片与极简点按兜底按钮；
- 全宽 `px_6().py_4()` 3 档响应式布局（`< 840px` 单列、`840–1279px` 双列、`>= 1280px` 三列）+ 5 张 `GroupBox` 卡片（实时效果预览、自由分组编排、排版与布局、指标与进度条、悬浮交互），字重/内存/显存模式均采用 `gpui-kit` `Select`。

---

## 六、验证结果与架构红线核查

1. **编译检查**：`cargo check --workspace --locked` —— **0 error，0 warning**。
2. **全仓单测**：`cargo test --workspace --locked` —— **全部通过（0 failed）**，覆盖：
   - `network_monitor::tests::physical_links_are_summed_once_without_adding_the_vpn_tunnel`（虚拟/过滤/Loopback/Tunnel 排除）；
   - `taskbar_widget::layout::tests::fixed_width_stays_constant_while_compact_width_shrinks_and_expands` & `default_three_groups_fit_cleanly_in_win11_centered_taskbar`（固定宽度恒定、GPU 空值 `--` 兜底、默认 3 组安全区校验）；
   - `taskbar_widget::tests::bottom_progress_bar_draws_distinct_track_and_solid_fill`（带底色轨道与实心填充像素区分）；
   - `window_style::tests::taskbar_flyout_rect_hugs_taskbar_top_across_dpi_scales`（1.0x / 1.25x / 1.5x / 2.0x DPI 紧贴任务栏顶边 `6px` 校验）；
   - `storage::config::tests::taskbar_widget_config_groups_invariants_operations_and_legacy_migration`（旧字段兼容、微软雅黑 5 档字重规范化与拖拽纯函数全路径校验）。
3. **依赖红线与 `Cargo.lock`**：
   - `app-ui` 无直接 `figcraft-*` 依赖；`platform-win32` 无 `gpui` / `figcraft` 依赖；`Cargo.lock` 零改动。

---

## 七、人工验收清单

1. **GPU 与网速准确性**：启动应用查看任务栏，确认右侧 `[GPU]` 正常显示百分比（无数据时显示 `--` 不消失）；对比 Windows 任务管理器验证上传/下载网速无翻倍偏差。
2. **固定宽度、微软雅黑字重与带底色进度条**：默认固定宽度下观察网速与百分比跳动时挂件不晃动；在「排版与布局」切换 `300/400/500/600/700` 字重与「固定宽度 / 紧凑布局」，确认任务栏实时变化且底部进度条底轨与填充清晰柔和、悬停无药丸底色。
3. **原生拖拽编排**：在设置页拖拽指标并入单行组、拖到组间插入槽拆分单行、拖动手柄重排整组、拖回底部池禁用，并缩放主窗测试 `< 840px` / `840–1279px` / `>= 1280px` 响应式卡片排版。
4. **悬浮窗紧贴定位与样式**：鼠标悬停挂件 ~320ms，确认浮窗紧贴任务栏上沿约 6px 不悬空，移入浮窗顺滑不断触，点击 IP 旁复制按钮、切换 CPU/内存 Top 5 进程与点击「打开系统监控」均正常。
