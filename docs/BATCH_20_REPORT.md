# Batch 20 交付报告

## 一、改动总览与根因分析

### 1. 彻底消除 Release 安装版启动弹出命令行窗口
- **根因**：`apps/dock-mapper/src/main.rs` 未声明 `windows_subsystem = "windows"`，导致 Release 构建默认链接为 `IMAGE_SUBSYSTEM_WINDOWS_CUI (3)`，双击启动或开机自启时弹出控制台黑框。
- **修复**：
  - 在 `apps/dock-mapper/src/main.rs` 顶部添加 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，仅 Release 关闭控制台子系统，保留 Debug 调试输出。
  - 核查 `apps/dock-mapper/build.rs`，确认仅追加 `/STACK:16777216` 与图标 `.res` 链接参数，不会覆盖 `/SUBSYSTEM`。
  - 排查全仓 `std::process::Command::new`：仅运行时存在 `crates/app-ui/src/record_capsule.rs` 调用 `explorer.exe /select,...`，已补充 Windows `creation_flags(0x0800_0000)`（`CREATE_NO_WINDOW`）。
  - 确认日志系统通过 `storage::runtime_logs` 写入 SQLite，`tracing_subscriber` 在无控制台句柄下安全静默不 panic。
- **Release PE 头核验**：
  - 构建 `cargo build --release --bin dock-mapper --locked` 成功。
  - 读取 `target/release/dock-mapper.exe` PE Optional Header：`PE_Offset=0x130`，`Subsystem=2`（`IMAGE_SUBSYSTEM_WINDOWS_GUI`）。

### 2. 排查并根治 Windows 网速计算不准
- **真实偏差根因**：
  1. **虚拟/隧道/代理网卡类型与名称漏筛**：原 `is_physical_link` 仅排除 `IfType = 24 (Loopback)` 和 `131 (Tunnel)`，放行了 `IfType = 53 (IF_TYPE_PROP_VIRTUAL)`（Wintun、WireGuard、Tailscale、Clash/Mihomo/Sing-box TUN、VirtualBox/VMware 等常用类型），且 `EXCLUDED_TOKENS` 缺少 `wsl`、`tun`、`tap`、`vpn`、`docker`、`openvpn`、`virtual`、`miniport`、`lightweight`、`packet scheduler`、`mac bridge` 等关键词，且 `"wfp "`/`"qos "` 带有尾空格导致带连字符的过滤驱动名（如 `-QoS Packet Scheduler`、`-WFP Native MAC Layer`）漏筛。
  2. **多网卡无条件叠加**：原 `select()` 只要存在物理网卡就将所有通过筛选的接口速率相加，且不查询默认路由，导致同时连接多个网卡/副网卡/漏筛虚拟网卡时读数翻倍或偏离 Windows 任务管理器主活动网卡。
  3. **缺少网卡命中诊断日志**：真机难以直观核验究竟哪些网卡被计入、哪些被排除。
- **修复**：
  - 收紧 `is_physical_link` 仅允许 `IF_TYPE_ETHERNET_CSMACD (6)` 与 `IF_TYPE_IEEE80211 (71)`，并完善虚拟/代理/过滤适配器词表（短词 `tun`/`tap`/`wsl`/`vpn`/`wfp`/`qos`/`npf`/`proxy` 采用独立词边界匹配，防止误伤真实物理网卡名）。
  - 始终查询 `GetIpForwardTable2` 获取默认路由接口：若默认路由命中的是有效物理网卡，优先仅统计该默认路由物理网卡；若默认路由指向 TUN/VPN 代理网卡，则回退到严格去重后的真实物理网卡集合；纯虚拟环境再回退默认路由接口。
  - 统一 `Bytes/s` 与 `1024` 进制换算，保留单调时钟真实 `elapsed` 除法、`< 250ms` 防抖、首次基线置零与计数器回退保护。
  - 新增 `AppEvent::DiagnosticLog` 通道，在 `NetworkMonitor` 初始化及选中网卡集合变更时，向 `runtime_logs` 写入一次简洁诊断日志（含 `default_route`、计入网卡与排除的活动网卡的 `Alias / Description / IfType / HardwareInterface / FilterInterface`）。

### 3. 统一截图文字与翻译二级工具栏图标大小与样式
- **根因**：`crates/app-ui/src/capture_shell.rs` 中 `render_secondary_bar` 使用 `hud_theme::button_variant`（带填充底色）、`rounded(9px)`、`gap_1p5`、`Separator(14px)`，且部分按钮未显式指定图标尺寸，与主工具栏的 `ghost_button_variant`、`rounded(10px)`、`gap_1`、`Separator(16px)` 存在视觉割裂与图标大小不均。
- **修复**：
  - 主工具栏（`make_tool_btn`、撤销/重做）与二级属性栏（填充切换、马赛克/模糊切换、线宽/字号/圆角/粒度/橡皮擦大小按钮）全部统一为 `h(24px)`、`rounded(6px)`、`hud_ghost`/`hud_active` 配色语义与 `Icon::new(...).size(px(14.0))`。
  - 统一二级工具栏容器为 `rounded(10px)`、`gap_1()`、分隔线 `h(16px) mx(2px)`。

### 4. 加回截图「OCR」按钮，点击后锁定选框并进入 IBeam 自由划选复制模式
- **修复**：
  - **工具栏恢复「OCR」按钮**：在主工具栏「扩展功能组」最前方（位于「原位译图」之前）加回 `cap-ocr` 按钮，复用 `ActionIcon::Ocr`（`IconName::ScanText`），同步更新 `CAPTURE_TOOLBAR_BUTTONS = 20` 及单测；未激活提示「识别并选择文字」，已激活高亮并提示「再次点击退出选字模式」。
  - **默认选区态零冲突**：停用 `capture_text.rs` 中非译文态在选区上覆盖透明 `TextView` 的逻辑，恢复选区内部直接拖动平移（四向移动光标）与 8 向手柄缩放；后台仍静默预跑离线 OCR 缓存当前 `selection_generation` 文本块。
  - **OCR 选字模式交互**：
    - 点击「OCR」后锁定选区（禁用选区拖动平移与 8 向缩放并隐藏缩放手柄），若后台 OCR 尚未完成则显示无背景提示「正在识别文字…」，完成后自动进入选字。
    - 选区内光标切换为 `CursorStyle::IBeam`。
    - 支持左键自由划选（单行按中英文视觉宽度比例近似字级切片、多行按阅读顺序跨行连续选中），选中区域在 `canvas-bridge/src/overlay.rs` 中以半透明主题色高亮绘制（未选中识别行以极淡底框辅助对准），点击空白处清除选区。
    - 支持 `Ctrl+A` 全选当前选区 OCR 文字。
    - 支持 `Ctrl+C` 复制所选文字（无划选时复制全部识别文字），右上角无背景提示「已复制选中文字」并**保持截图窗口开启不自动关闭**。
    - 再次点击「OCR」或切换到「选择」/任意绘图工具退出选字模式并恢复选区拖动/缩放；按 `Esc` 仍直接关闭截图窗口。

---

## 二、改动文件清单
- `apps/dock-mapper/src/main.rs`
- `apps/dock-mapper/src/window_router.rs`
- `crates/platform-win32/src/events.rs`
- `crates/platform-win32/src/telemetry/network_monitor.rs`
- `crates/platform-win32/src/telemetry/sys_monitor.rs`
- `crates/canvas-bridge/src/overlay.rs`
- `crates/app-ui/src/record_capsule.rs`
- `crates/app-ui/src/capture_text.rs`
- `crates/app-ui/src/capture_shell.rs`

---

## 三、验证与红线校验结果

| 检查项 | 结果 |
| :--- | :--- |
| `cargo check --workspace --locked` | 通过（0 error） |
| `cargo test --workspace --locked` | 全部通过（0 failed） |
| `cargo tree -p app-ui --depth 1` | 通过（无任何 `figcraft-*` 直接依赖） |
| `cargo tree -p platform-win32` | 通过（无 `gpui` / `figcraft`） |
| `git diff --name-only Cargo.lock` | 通过（输出为空，零改动） |
| Release PE 子系统头检查 | 通过（`Subsystem=2 / IMAGE_SUBSYSTEM_WINDOWS_GUI`） |

---

## 四、分项人工验收清单
1. **无控制台黑框**：双击运行 `target/release/dock-mapper.exe`，确认不弹出命令行窗口；录屏完成后点击「打开文件位置」无黑框闪烁；设置页运行日志正常显示。
2. **网速准确度**：对比 Windows 任务管理器「性能 → 以太网/WLAN」发送/接收速率（换算为 KB/s / MB/s，1024 进制），在开启/关闭代理 TUN（Clash/Mihomo/Sing-box/WireGuard）时确认无翻倍；在运行日志中核对 `[network-monitor] 网卡统计口径更新` 记录。
3. **截图二级工具栏样式**：依次切换矩形、椭圆、画笔、文字、马赛克、橡皮擦，确认主/二级工具栏图标尺寸一致（14px）、按钮高度与悬停/激活态风格统一。
4. **截图 OCR 选字模式**：
   - 框选区域后直接拖动选区内部与 8 向手柄，确认默认态可自由移动与缩放，不误触选字。
   - 点击扩展功能组最前方「OCR」按钮，确认选框锁定、缩放手柄隐藏、选区内光标变为 `IBeam`。
   - 拖动划选单行部分字符与跨行多行文字，确认半透明高亮准确；按 `Ctrl+A` 全选；按 `Ctrl+C` 复制并确认提示「已复制选中文字」且截图窗口保持开启。
   - 再次点击「OCR」或切换绘图工具确认退出选字模式并恢复选区可拖动；按 `Esc` 确认直接关闭截图窗口。
