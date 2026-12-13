# Batch 6：启动栈溢出紧急修复、纯内存 HICON 与托盘左键显隐、`ThemeRegistry` 深度集成、高价值组件替换及全量图标审校

日期：2026-12-13。严格遵循 `AGENTS.md` 与 `--locked` 约束（`Cargo.lock` 零改动，`ort` / `ort-sys` 仍锁定 `2.0.0-rc.12`，未引入任何新第三方依赖）。

---

## 一、P0 启动栈溢出闪退（`exit code: 0xc000041d`）根因与修复验证

### 1. 根因定位
1. **核心根因**：比对 `git diff HEAD -- apps/dock-mapper/build.rs` 确认，Batch 5 为新增 `.res` 图标编译脚本覆写 `apps/dock-mapper/build.rs` 时，意外删除了原文件第 2–3 行的 MSVC 栈大小链接参数：
   ```rust
   #[cfg(target_env = "msvc")]
   println!("cargo:rustc-link-arg=/STACK:8388608");
   ```
   导致 Windows MSVC 退回默认 1 MB 栈空间；在 GPUI 深度组件树（`MainShell` + `TitleBar` + `Sidebar` + 业务页）首帧布局与绘制期间触发 Win32 WndProc 栈溢出（`0xc000041d`）。
2. **渲染/初始化递归排查**：逐项核查 `DockMapperAssets::load/list`、`MainShell::render`、`TitleBar`、`SidebarMenuItem` 与 `Theme` 初始化链，确认不存在无限递归的 `render` / `notify` / `load` 调用。
3. **`gpui-kit-font-that-is-not-installed` 警告来源核实**：
   - 精确定位于上游 `gpui-component-0.13.0/src/theme/mono_font.rs:89-98`（`const MISSING_FONT_FAMILY: &str = "gpui-kit-font-that-is-not-installed"`）。
   - 该警告并非业务代码错误配置，而是 `gpui-component 0.13.0` 在 `gpui_kit::init(cx)` 中调用 `mono_font::family_is_installed` 时，为避免全系统字体枚举耗时，刻意解析一个不存在的哨兵字体名并与 `Consolas` 解析结果比对所产生的单次无害探测日志（经 `OnceLock` 每进程仅执行一次）。

### 2. 修复与实测烟测结果
- 在 `apps/dock-mapper/build.rs` 顶部（任何图标资源早退分支之前）按 `CARGO_CFG_TARGET_ENV == "msvc"` 无条件输出 `cargo:rustc-link-arg=/STACK:16777216`（16 MB），确保 Debug 与 Release 二进制及后续 `.res` 链接参数均不互相覆盖。
- **PE 栈保留大小校验与真实进程烟测**：
  - `target/debug/dock-mapper.exe`：PE64 `SizeOfStackReserve = 16777216`（`0x1000000`）；真实启动运行 3 秒存活（`DEBUG_ALIVE_AFTER_3S=True`），无 `overflowed its stack`、无 `0xc000041d`，stderr 为空，随后正常结束。
  - `target/release/dock-mapper.exe`：PE64 `SizeOfStackReserve = 16777216`（`0x1000000`）；真实启动运行 3 秒存活（`RELEASE_ALIVE_AFTER_3S=True`），无 `overflowed its stack`、无 `0xc000041d`，stderr 为空，随后正常结束。

---

## 二、任务栏图标、托盘图标与左键单击显隐主窗口

### 1. 纯内存 Win32 `HICON` 构造（零依赖 `rc.exe` 与工作目录）
- 在 `crates/platform-win32/src/window_style.rs` 通过 `include_bytes!("../../../resources/icons/icon.ico")` 将应用多分辨率图标编译内嵌进二进制。
- 封装 `create_hicon_from_ico_bytes()`、`create_embedded_small_icon()`、`create_embedded_big_icon()`：
  - 将 `.ico` 目录头转换为 Win32 资源格式 `GRPICONDIR`（14 字节项 + 1-based 资源 ID），调用 `LookupIconIdFromDirectoryEx` 精准匹配 `SM_CXSMICON`×`SM_CYSMICON` 与 `SM_CXICON`×`SM_CYICON`；
  - 经 `CreateIconFromResourceEx(..., 0x0003_0000, ...)` 在内存中直接构造清晰的小/大图标 `HICON`；
  - 统一服务于：
    1. 主窗口 `set_window_icon()`：`WM_SETICON(ICON_SMALL)` 与 `WM_SETICON(ICON_BIG)`（`OnceLock` 进程级缓存句柄，零泄漏且彻底摆脱 CWD 依赖）；
    2. 系统托盘 `crates/platform-win32/src/tray.rs`：`NOTIFYICONDATAW.hIcon` 改用 `create_embedded_small_icon()`，退出时 `DestroyIcon` 释放句柄，彻底消除空白/默认通用图标。
- `apps/dock-mapper/build.rs` 扩展 `find_rc_tool()`：优先探测 `WindowsSdkDir` 与 `C:\Program Files (x86)\Windows Kits\10\bin\*\(x64|arm64|x86)\rc.exe`，再回退 `PATH` 的 `rc.exe` / `llvm-rc.exe`，缺失时输出 `cargo:warning=`，且绝不覆盖 `/STACK:16777216`。
- 新增单测 `platform_win32::window_style::tests::embedded_ico_constructs_valid_small_and_big_hicons` 验证大小 `HICON` 均可通过 `GetIconInfo` 校验且拒绝非法字节。

### 2. 托盘左键单击显隐主窗口（`WM_LBUTTONUP`）
- `crates/platform-win32/src/tray.rs`：将左键抬起（`WM_LBUTTONUP`）映射为 `AppEvent::TrayToggleMainWindow`，保持右键抬起（`WM_RBUTTONUP`）弹出 `TrayMenuPopup`。
- `crates/platform-win32/src/window_style.rs`：新增 `is_window_active_on_desktop(hwnd)`，兼容点击任务栏托盘图标时 Windows 短暂将焦点切至 `Shell_TrayWnd` / `NotifyIconOverflowWindow` 的特性——沿 Z 序核查是否存在其他普通非置顶可见窗口遮挡主窗。
- `apps/dock-mapper/src/window_router.rs`：新增 `RouterCommand::ToggleMainWindow` 与 `WindowRouter::toggle_main_window()`——主窗可见且位于业务前台时隐藏到托盘（保持后台服务运行），隐藏/最小化/被遮挡时恢复显示并置顶激活。

---

## 三、`gpui-kit 0.13.0` `ThemeRegistry` 深度集成与全局可读性升级

### 1. `ThemeRegistry` 多预设主题与独立持久化
- 核实 `gpui-component-0.13.0/src/theme/{mod,registry,schema}.rs`：`ThemeRegistry` 默认仅内嵌 `Default Light` / `Default Dark`，提供 `load_themes_from_str()` 与 `sorted_themes()`；`Theme` 持有 `light_theme` / `dark_theme` 并通过 `Theme::change` / `Theme::sync_system_appearance` / `Theme::update` 同步全局与 `gpui-base` 投影。
- 新增 `crates/app-ui/src/theme_presets.rs`：
  - 注册 5 套高对比浅/深成对主题至 `ThemeRegistry`（与内置 Default 合计 6 套主题家族 / 12 套配置）：`Default`、`Slate Ocean`、`Emerald Studio`、`Warm Paper`、`Nordic Frost`、`Violet Ink`；
  - `available_theme_presets(cx)` 直接从 `ThemeRegistry::global(cx).sorted_themes()` 枚举所有可用预设（自动兼容自定义主题），并用 `Theme::apply_config` 计算当前模式下的真实背景/主色预览点；
  - `storage::config::AppConfig`、`GeneralSettingsSnapshot`、`SettingsBridge::save_appearance`、`HostRouter::apply_theme_and_font` 全链路新增 `theme_name` 持久化字段，旧配置缺省自动回退 `"Default"`。
- **双入口主题切换**：
  - `SettingsAndLogsPage` 外观区完整呈现：外观模式（浅色 / 深色 / 跟随系统）+ 预设主题卡片选择器（带背景/主色双圆点预览、选中高亮边框、点击即预览并独立保存）+ 界面字体预设与自定义输入；
  - `MainShell` `TitleBar` 右侧保留一键浅/深/跟随系统切换按钮，并新增 `Popover` 配色预设快速切换浮层（`ActionIcon::Palette`）。

### 2. 全局可读性层级升级
- 统一建立字号与表面层级：页面标题 `text_lg().font_semibold()`、标题栏/分组标题 `text_sm().font_semibold()`、表单主标签/列表主标题/日志正文 `text_sm()` + `foreground`、辅助说明与次级时间戳 `text_xs()` + `muted_foreground`。
- 统一卡片与列表圆角为 `cx.theme().radius` / `cx.theme().radius_lg`，统一悬停与选中态为 `list_hover` / `list_active` / `list_active_border`。
- `capture_shell.rs` 与 `record_capsule.rs` 独立高对比深色 HUD 策略保持不变。

---

## 四、新增接入的 `gpui-kit 0.13.0` 高价值组件清单

核对本机 `gpui-component-0.13.0/src/lib.rs` 确认全部 8 项组件均有真实导出，已全部落地：

| 组件 | 落地位置 | 具体用途 |
|---|---|---|
| `Alert` | `pages/key_mapper.rs`、`pages/translation.rs`、`pages/settings.rs`、`pages/capture_settings.rs`、`pages/history.rs`、`pages/clipboard.rs`、`quick_paste_popup.rs`、`studio_shell.rs` | 替换手写红/黄提示条：规则冲突、UAC 提权/待重启说明、翻译格式告警与连通性测试结果、热键冲突、日志/历史/剪贴板读取错误、检查器输入错误 |
| `Progress` / `ProgressCircle` | `pages/dashboard.rs` | CPU / 内存 / GPU KPI 卡片接入环形进度 + 线性进度条，按 `<65%` / `65–85%` / `≥85%` 自动切换语义阈值色 |
| `DescriptionList` | `pages/history.rs`、`pages/dashboard.rs` | 历史详情元数据（尺寸、体积、时间、收藏、ID、本地路径）与仪表盘“系统与采样概览”硬件信息区 |
| `ColorPicker` | `studio_shell.rs` | 检查器填充色、描边色与画布背景色接入 `ColorPicker` + `featured_colors` 常用色板，与 `SessionPort` 十六进制字符串双向同步并支持完整色盘/HSLA 选色 |
| `Accordion` | `studio_shell.rs` | 右侧检查器位置与尺寸 / 填充 / 描边 / 效果 / 字体排版分组接入多开可折叠 `Accordion`，降低长表单视觉负担 |
| `Skeleton` | `pages/dashboard.rs`、`pages/history.rs`、`pages/clipboard.rs` | 遥测初始采样及历史/剪贴板异步加载态展示骨架屏，消除空白闪烁 |
| `Sheet` | `pages/history.rs` | `Compact` 窄屏下点击截图项以右侧 `Sheet` 抽屉展示完整预览、元数据与操作，保留列表上下文并支持 `Esc`/遮罩关闭 |
| `Input` (`prefix` + `cleanable`) | `pages/history.rs`、`pages/clipboard.rs`、`quick_paste_popup.rs`、`pages/settings.rs` | 全仓搜索框统一前置 `Search` 图标并开启一键清空（`cleanable(true)`） |

---

## 五、全量图标（`AllAssets`）合理性审校对照表

| 业务图标 (`ActionIcon`) | 调整前 (`IconName`) | 调整后 (`IconName`) | 审校理由 |
|---|---|---|---|
| `Capture` | `Scissors` | `Crop` | 避免与“剪切”语义混淆，16px 下明确表达框选截屏 |
| `ToolBlur` | `Droplet` | `Grid3x3` | 清晰传达马赛克/像素模糊工具，避免与吸色/水滴混淆 |
| `Import` | `Download` | `FileInput` | 区分“本地导入文件”与网络下载 |
| `Export` | `Upload` | `FileOutput` | 区分“本地导出文件”与网络上传 |
| `Stop` | `Square` | `CircleStop` | 与矩形绘制工具（`ToolRect → Square`）形成清晰区分 |
| `ClearAll`（新增） | 复用 `Clear (Trash)` | `BrushCleaning` | 明确区分「清空全部 / 清空未收藏」与单条「删除（`Trash`）」 |
| `Gpu`（新增） | 复用 `Cpu` | `Gpu` | 仪表盘 GPU 卡片使用专属 GPU 图标，不再与 CPU 重复 |
| `Palette` / `Check`（新增） | 无 | `Palette` / `Check` | 标题栏主题预设 `Popover` 入口与激活项勾选指示 |

- 全仓扫描确认零残余裸字符按钮（`×`/`−`/`+`/`…`），补齐仪表盘图表卡片标题 `items_center()` 与历史页网格/列表切换按钮的 `Grid`/`List` 图标对齐。
- `icons::tests::business_icons_are_embedded_in_all_assets` 已更新覆盖全部 71 项业务图标。

---

## 六、门禁与验证汇总

1. `cargo check --workspace --locked`：通过，**0 错误、0 警告**。
2. `cargo test --workspace --locked`：通过，**180 passed / 0 failed / 27 ignored**（含 `embedded_ico_constructs_valid_small_and_big_hicons`、`builtin_theme_set_parses_all_curated_light_and_dark_pairs`、`business_icons_are_embedded_in_all_assets` 及 `settings_roundtrip_persists_all_fields_and_keeps_defaults`）。
3. 依赖边界与锁文件：
   - `cargo tree --locked --offline -p app-ui --depth 1`：无任何 `figcraft-*` 直接依赖。
   - `cargo tree --locked --offline -p platform-win32 --prefix none`：命中 `gpui|figcraft` 为 **0**。
   - `git diff --name-only Cargo.lock`：空（零改动）。
4. 生产代码无新增 `todo!()` / `unimplemented!()`。

---

## 七、精简人工验收步骤

1. **启动与图标**：双击或运行 `dock-mapper.exe`，确认秒开无闪退；查看任务栏图标、Alt-Tab 图标与右下角托盘图标均清晰显示 DockMapper 彩色图标（非空白）。
2. **托盘显隐与菜单**：左键单击托盘图标，确认前台显示的主窗立即隐藏到托盘；再次左键单击恢复显示并置顶；右键单击仍正常弹出托盘菜单。
3. **多主题与可读性**：点击标题栏右侧调色板图标切换 6 套预设主题，配合浅/深/跟随系统切换；进入「设置 → 外观」核对主题预览点与重启持久化，并检查各页面文字层级与对比度。
4. **高价值组件体验**：
   - 仪表盘查看 CPU/内存/GPU 环形与线性进度条及「系统与采样概览」；
   - 截图历史缩窄窗口至 Compact 宽度点击条目，核对右侧 `Sheet` 详情抽屉、`DescriptionList` 元数据及搜索框一键清空；
   - 工作台选中图层测试 `Accordion` 分组折叠与 `ColorPicker` 色盘/常用色板双向同步；
   - 按键映射与翻译设置页核对 `Alert` 提示条展示。
