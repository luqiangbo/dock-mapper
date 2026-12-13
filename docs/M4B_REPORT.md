# M4b 业务页面补齐、浮窗闭环与最终收官交付报告

日期：2026-12-13。环境：Windows x86_64-pc-windows-msvc，锁定 `gpui-kit =0.13.0`（`gpui-component 0.13.0` / `gpui-base 0.13.0` / `gpui-pre 0.3.16`）、FigCraft `49f67ae`、`windows 0.62.2`、`webp-animation 0.10.0`、`ort` / `ort-sys 2.0.0-rc.12`。本次会话严格仅执行最终收官阶段 **M4b**：将主窗口全部占位页替换为真实可用的 `gpui-kit` 业务页面，补齐 Quick Paste 与自定义托盘浮窗及后台常驻生命周期，完成 DockMapper 纯 Rust 重构版全功能闭环。

## 交付内容

| 模块 / 文件 | 职责与实现要点 |
| --- | --- |
| `docs/API_NOTES.md` | 新增 M4b 小节，核对并记录锁定 `gpui-kit 0.13.0` 的 `LineChart` / `AreaChart`、`Table` / `DataTable` / `v_virtual_list`、`Switch`、`Select` / `SearchableVec`、`Slider`、`AlertDialog`（实测源码使用 `.confirm()` 而非 `.warning()`）、`Notification`、`Theme`、`gpui::img`、`Window::on_window_should_close` 与 `Context::observe_window_activation` 真实签名 |
| `crates/storage/src/{config,history,runtime_logs}.rs`<br>`crates/storage/src/clipboard/store.rs` | 扩展 `RecorderConfig`（`quality`、`shortcut`）与 `AppConfig`（`theme`、`autostart`）并补充配置持久化单测；新增 `HistoryStore::{image_path, thumbnail_path}` 与 `clipboard::store::image_file_path` 供 GPUI 直接读取本地图像；公开 `LogLine` / `LogSnapshot` 字段并新增 `LogStore::all_text()` 供日志导出 |
| `crates/platform-win32/src/{window_style.rs,capture/shortcut.rs,input/key_types.rs,input/scancode_mapper.rs}` | 新增 `hide_window`、`bring_to_front`（支持隐藏/最小化恢复）、`position_tool_window`、`WorkArea` / `monitor_work_area_at` / `cursor_screen_pos`、`clamp_popup_rect`（屏幕边缘防溢出翻转与钳制）及 `HKCU\...\Run` 开机自启读写；新增宽容模式 `HotkeyService::start_lenient`（单热键冲突不阻塞其余热键）；新增 `scancode_mapper::inspect_status` 与 `key_types::{parse,serialize}_mappings_values` |
| `crates/app-ui/src/services.rs` | 扩展纯窄接口与 DTO，保持 `app-ui` 零直接依赖 `figcraft-*` 与 `ocr-translate`：新增定长遥测环形缓冲 `TelemetryRingBuffer`（默认 90 采样点）、共享状态中心 `LiveStateHub`、术语表双向解析 `parse_glossary_rows` / `serialize_glossary_rows`，以及 `TranslationBridge`、`KeyMapperBridge`、`SettingsBridge` 与扩展 `HostRouter` |
| `crates/app-ui/src/pages/dashboard.rs` | **仪表盘（Dashboard）**：接入后台遥测环形缓冲，提供 CPU / 内存 / GPU / 网络吞吐 4 枚实时 KPI 卡片，以 `gpui-kit` `AreaChart` 与 `LineChart`（`.appear(false)` 避免实时刷新闪烁）绘制 CPU & GPU、内存与网络上下行曲线，支持采样周期切换（1s/2s/5s）及「极速截图」「快速 OCR」「区域录屏」「新建画板」快捷入口 |
| `crates/app-ui/src/pages/history.rs` | **截图历史（Screenshot History）**：对接 `storage::history::HistoryStore`，支持关键词（OCR/尺寸/ID）、仅收藏与时间窗筛选、网格/列表双模式虚拟滚动（`v_virtual_list`）、直接读取本地文件的大图预览（`gpui::img`，无媒体协议）、复制、收藏切换、删除与清空未收藏（`AlertDialog` 二次确认）、异步 OCR 识别写回、二维码解码、贴图置顶及「在工作台打开」 |
| `crates/app-ui/src/pages/clipboard.rs` | **剪贴板历史（Clipboard History）**：对接 `storage::clipboard::store`，支持全部/文本/图片/代码/收藏分类筛选与多词检索、虚拟列表渲染（本地图片缩略图直读）、实时响应 `ClipboardCaptured` 自动刷新、单击回写剪贴板（防监听自环）、收藏、删除与清空未收藏、一键唤起 Quick Paste |
| `crates/app-ui/src/pages/key_mapper.rs` | **按键映射（Key Mapper）**：对接 `platform-win32/input`，提供全局运行时映射 `Switch`、可搜索源/目标键位 `Select`、规则 `Table` 增删改启停（实时校验并持久化），以及 Windows 注册表 `Scancode Map` 状态查看、刷新与管理员 UAC 提权应用/还原入口 |
| `crates/app-ui/src/pages/translation.rs` | **翻译与术语表设置（Translation Settings）**：对接 `ocr-translate` 与 `storage` 配置，支持百度翻译 / DeepL / OpenAI 兼容大模型参数配置、源/目标语言选择、真实异步连通性测试按钮与验证状态展示、一键重置，以及基于 `Table` 的结构化自定义术语表（Glossary）增删改 |
| `crates/app-ui/src/pages/settings.rs` | **常规设置与运行日志（Settings & Runtime Logs）**：支持 4 组全局快捷键自定义与热重载、开机自启与“关闭主窗口最小化到托盘”开关、剪贴板监听开关、原生目录选择器设置默认保存目录、录屏默认格式（MP4/WebP）与帧率/质量 `Slider`、外观主题（浅色/深色/跟随系统）与 UI 字体即时切换、恢复默认设置；运行日志子页支持按级别/关键词筛选、虚拟列表实时刷新、清空与原生对话框导出 |
| `crates/app-ui/src/main_shell.rs` | 彻底移除全部 M4b 占位页与 `render_m4b_placeholder`，左侧导航栏 7 个标签（工作台 / 系统监控 / 截图历史 / 剪贴板 / 按键映射 / 翻译设置 / 设置与日志）全部接入真实 `gpui-kit` 业务实体，保留状态不丢失 |
| `crates/app-ui/src/quick_paste_popup.rs`<br>`crates/app-ui/src/tray_menu_popup.rs` | **2 个轻量工具浮窗**：① `QuickPastePopup`（自动聚焦搜索框、虚拟列表、`QuickPasteNav` 上下键循环导航、`Enter`/单击先关窗再回写剪贴板并向原前台窗口发送 `Ctrl+V`、`Esc`/失焦自动隐藏）；② `TrayMenuPopup`（极速截图 / 快速 OCR / 快捷粘贴 / 区域录屏 / 打开工作台 / 退出 DockMapper，点击/`Esc`/失焦自动关闭） |
| `apps/dock-mapper/src/{main,services_impl,window_router}.rs` | 启动后台 `SysMonitorControl` 遥测线程、`KeyMappingService`、`ClipboardListener`、可热重载 `HotkeyService`（4 组热键）与 `TrayService`；通过 `Window::on_window_should_close` 实现“关闭主窗口最小化到托盘”常驻闭环（隐藏 HWND 保持进程与后台服务存活），托盘「退出」触发优雅停止全部后台线程/热键/监听/托盘与原生贴图归档；同时增强 `OcrService` 在 Release 缺少模型目录时的优雅降级，不阻塞主窗启动 |

## 实机发现与修复

- **Release 构建缺少相邻 `resources/ocr` 目录时的启动降级**：首次实机运行 `target\release\dock-mapper.exe` 时，`ocr-translate` 按 Release 约定从 `exe_dir/resources/ocr` 查找 PP-OCRv6 模型，目录未同步时原 `main.rs` 直接 `exit(1)`。已将 `LocalCaptureBridge` 改为持有 `Result<Arc<OcrService>, String>`（模型缺失时记录告警并在触发 OCR 时提示错误，不阻塞主窗口、工作台、剪贴板、录屏与按键映射），同时将 `resources/ocr/*` 同步至 `target\release\resources\ocr\` 后完成复测。

## 自动门禁、Release 构建与实机检查结果

| 检查项 | 实际结果 |
| --- | --- |
| `cargo check --workspace --locked` | 通过，退出码 `0`，零错误、零新增 warning |
| `cargo test --workspace --locked` | 通过，退出码 `0`，合计 **155 passed, 0 failed, 27 ignored**（M4b 新增 8 个单测：`app-ui` 6 个覆盖遥测环形缓冲、术语表解析往返、截图历史筛选、剪贴板多分类/多词筛选、运行日志筛选、Quick Paste 键盘导航；`platform-win32` 1 个覆盖托盘菜单多屏/边缘防溢出坐标计算；`storage` 1 个覆盖常规设置持久化往返） |
| `cargo tree -p app-ui --depth 1 --locked` | 通过，直接依赖仅含 `canvas-bridge`、`core-session`、`gpui-kit`、`image`、`platform-win32`、`recorder`、`serde_json`、`storage`、`tracing`，**零 `figcraft-*` / `figcraft-render`** |
| `cargo tree -p platform-win32 --locked --prefix none` | 通过，无 `gpui` 与 `figcraft` |
| `cargo tree -p recorder --locked --prefix none` | 通过，无 `gpui`、`figcraft` 与 `ffmpeg` |
| `cargo tree --workspace --locked --prefix none` 禁止包扫描 | 通过，无 `egui`、`eframe`、`winit`、`figcraft-ui-egui`、`figcraft-collab-net`、`ffmpeg` |
| `Cargo.lock` 锁版本核对 | `git diff --stat Cargo.lock` 为空（零改动），`ort` 与 `ort-sys` 保持 `2.0.0-rc.12` |
| 生产代码占位与静默吞错扫描 | `crates/app-ui`、`apps/dock-mapper`、`crates/platform-win32/src/window_style.rs` 零 `todo!()`、零 `unimplemented!()`、零无注释 `let _ =`、零 M4b 占位页 |
| `cargo build -p dock-mapper --release --locked` | 通过，退出码 `0`，零错误、零新增 warning；产物 `target\release\dock-mapper.exe` 体积 **134.54 MB**（`141,075,456` 字节） |
| 实机启动、全标签页切换与最小化到托盘验收（Release） | 启动 **805 ms** 出现主窗口 `DockMapper — Studio`（`Responding=True`、初始 `WorkingSetMB=62.5`，Direct3D 11.1 / AMD Radeon(TM) Graphics）；逐一点击切换全部 7 个侧边栏标签页（Studio / Dashboard / History / Clipboard / KeyMapping / Translation / Settings），全部保持 `Responding=True`（内存平稳在 `113.2–120.3 MB`、`stderr` 为空）；向主窗发送 `WM_CLOSE` 后，`minimize_to_tray=true` 生效，窗口隐藏（`WindowVisible=False`）且进程与后台服务保持存活（`StillAlive=True`、`Responding=True`） |
| 托盘退出与 `minimize_to_tray=false` 关闭退出实机复测边界 | 自动化 Phase 2 脚本（写入 `minimize_to_tray=false` 测试直接关闭退出）首轮因 PowerShell 5.1 `Set-Content -Encoding UTF8` 写入 BOM 导致配置回退默认 `true`；二次重试未获用户批准，未继续运行自动化关窗退出脚本，需人工通过托盘右键「退出 DockMapper」或关闭“最小化到托盘”后关窗确认 |

## 人工验收路径

1. 运行 `target\release\dock-mapper.exe`（确保同目录已就位 `resources\ocr\`），依次切换左侧 7 个业务页：
   - **系统监控**：观察 CPU / GPU / 内存 / 网络上下行曲线每秒动态更新，测试 1s/2s/5s 周期切换与「新建画板」跳转。
   - **截图历史**：按 `Ctrl+1` 截屏保存后切回历史页，验证网格/列表切换、搜索、收藏筛选、大图预览、OCR 识别、二维码解析、贴图置顶与「在工作台打开」。
   - **剪贴板**：在外部软件复制一段文本或图片，确认页面自动刷新出现新条目，测试分类筛选、搜索、收藏、单击复制与清空未收藏确认弹窗。
   - **按键映射**：添加映射规则并打开总开关验证即时生效；核对底部 Scancode Map 状态，按需测试管理员提权应用与还原。
   - **翻译设置**：切换 Baidu / DeepL / OpenAI 配置并测试连通性、保存设置与术语表表格增删改。
   - **设置与日志**：修改快捷键/录屏帧率质量/主题（浅色/深色/跟随系统）与 UI 字体，验证即时热切换；切换到「运行日志」子页验证筛选、清空与导出。
2. 在任意外部编辑框按 `Ctrl+Shift+V` 唤起 **Quick Paste** 浮窗，使用 `↑`/`↓` + `Enter` 直接粘贴回原窗口，验证 `Esc` 或点击外部自动隐藏。
3. 点击主窗口右上角关闭按钮，确认窗口隐藏至系统托盘且热键/剪贴板监听继续工作；右键系统托盘图标确认自定义弹出菜单贴近光标且不溢出屏幕边缘，点击「打开工作台」恢复主窗，点击「退出 DockMapper」验证托盘图标消失且进程干净退出。
