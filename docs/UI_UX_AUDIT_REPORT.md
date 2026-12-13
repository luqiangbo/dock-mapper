# DockMapper 交互体验与界面样式重构盘点报告

盘点日期：2026-12-13。范围：`apps/dock-mapper`、`crates/app-ui/src` 全部 Rust 文件，以及相关 Win32 窗口、画布和录屏调用链。

本报告为静态代码盘点，**未做交互验证**。下文区分代码可确认的问题与需要实测的布局、焦点风险。行号、行数与依赖结论对应盘点时的仓库状态。

**重构优先级建议：先修复未保存文档关闭、UI 线程同步渲染、异步结果串位和重复查询，再统一组件与样式。**

## 1. 基础层现状与 `gpui-kit 0.13.0` 实际可用组件清单

### 1.1 版本及 API 核对依据

根清单使用 `gpui-kit = "=0.13.0"`，`Cargo.lock` 实际锁定：

| 依赖 | 锁定版本 |
|---|---|
| `gpui-kit`、`gpui-component`、`gpui-base`、`gpui-kit-assets` | `0.13.0` |
| 默认 GPUI 后端 `gpui-pre` | `0.3.16` |
| `ort`、`ort-sys` | `2.0.0-rc.12` |

已直接读取本地安装源码核对导出。Context7 没有 `0.13.0` 的版本化文档，因此**以下 API 结论以本地锁定版本源码为准**，未用最新版文档代替。

本机核验源码目录为 `C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`。主要依据：

- `gpui-kit-0.13.0/src/lib.rs`：入口、再导出、初始化和窗口工厂。
- `gpui-component-0.13.0/src/lib.rs`：公开组件模块与根级再导出。
- `gpui-component-0.13.0/src/theme/mod.rs`、`src/root.rs`：主题同步、窗口刷新与字体继承。
- `gpui-component-0.13.0/src/title_bar.rs`：自绘标题栏使用约束。
- `gpui-kit-assets-0.13.0/src/lib.rs`、`src/native_assets.rs`、`build.rs`、`default-icons.txt`：图标枚举和默认资产边界。

### 1.2 实际可用组件路径

下表中的 `C::` 均表示 `gpui_kit::component::`。

| 用途 | `0.13.0` 真实导入路径 | 版本与使用限制 |
|---|---|---|
| 初始化、窗口创建 | `gpui_kit::{init, open_window}` | `open_window` 返回异步 `Task<Result<(AnyWindowHandle, Entity<V>)>>` |
| 根节点 | `gpui_kit::base::Root`；`C::Root` | 两者对应同一个 Base Root；Kit 窗口工厂自动挂载 |
| 默认图标资产 | `gpui_kit::assets::Assets` | 默认嵌入 **106** 个组件图标 |
| 完整图标资产 | `gpui_kit::assets::AllAssets` | 本地完整目录含 **1830** 个 SVG；当前应用未注册它 |
| 图标组件 | `C::{Icon, IconName, IconNamed, IconNameExt}` | `C::IconName` 是默认图标兼容枚举 |
| 完整图标枚举 | `gpui_kit::assets::IconName` | 枚举存在不等于当前 `Assets` 已包含对应 SVG |
| 侧栏 | `C::sidebar::{Sidebar, SidebarHeader, SidebarFooter, SidebarGroup, SidebarMenu, SidebarMenuItem, SidebarToggleButton}` | 可替换主导航手写结构 |
| 标签、分段选择 | `C::tab::{Tab, TabBar}` | `TabBar::segmented()`、`pill()`、`underline()` 等实际存在 |
| 分组容器 | `C::group_box::{GroupBox, GroupBoxVariant}` | 适合统一手写卡片、检查器分组 |
| 设置页 | `C::setting::{Settings, SettingsState, SettingPage, SettingGroup, SettingItem, SettingField}` | 有自身状态组织；应接现有设置服务，避免再建配置权威源 |
| 按钮 | `C::button::{Button, ButtonVariants}` | 已广泛使用，但未充分使用图标和状态能力 |
| 分割线 | `C::separator::{Separator, SeparatorStyle}` | **没有公开 `divider` 模块** |
| 标签、徽章 | `C::tag::{Tag, TagVariant}`；`C::badge` | 可替换类型、收藏、验证状态的手写标签 |
| 搜索下拉框 | `C::select::{Select, SelectState, SelectEvent, SelectItem, SearchableVec}` | 按键映射、语言选择已使用 |
| 浮层 | `C::popover::{Popover, PopoverState}` | 适合窗口内浮层；不能替代 Win32 跨应用浮窗定位 |
| 可拖拽分栏 | `C::resizable::{ResizablePanel, ResizablePanelGroup, ResizableState, h_resizable, v_resizable, resizable_panel}` | 适合 Studio、历史预览分栏 |
| 快捷键提示 | `C::kbd::Kbd` | 当前页面未使用 |
| 提示气泡 | `C::tooltip::Tooltip` | 当前业务 UI 未发现使用 |
| 标题栏 | `C::TitleBar` | **`title_bar` 模块私有**，不能写成 `C::title_bar::TitleBar` |
| 表单、输入 | `C::form`；`C::input::{Input, InputState, InputEvent}` | 可统一字段布局、错误提示 |
| 空状态 | `C::empty::{Empty, EmptyHeader, EmptyTitle, EmptyDescription, EmptyContent}` | 当前多为手写提示文字 |
| 菜单 | `C::menu::{PopupMenu, PopupMenuItem, DropdownMenu, ContextMenu}` | 可复用菜单交互；系统托盘触发及窗口生命周期仍由路由管理 |
| 图层树 | `C::tree::{Tree, TreeState, TreeItem, TreeEntry}` | 仅承载展示、展开等 UI 状态，节点修改仍走 Session |
| 工具栏 | `C::toolbar::{Toolbar, ToolbarGroup}` | 可统一 Studio、截图工具分组 |
| 列表、表格 | `C::{v_virtual_list, VirtualListScrollHandle}`；`C::table::{Table, TableBody, TableRow, TableCell, DataTable}` | `Table` 与虚拟化数据表不能混为一谈 |
| 图表 | `C::chart::{AreaChart, LineChart}` | Dashboard 已使用 |
| 对话框、通知 | `C::dialog`、`C::notification::Notification`、`C::WindowExt` | 已有 `open_alert_dialog`、`push_notification` 使用实例 |

当前默认资产即可使用的图标示例包括：`Search`、`Copy`、`Settings`、`LayoutDashboard`、`Cpu`、`MemoryStick`、`Network`、`Frame`、`Eye`、`EyeOff`、`Moon`、`Sun`、`Play`、`Pause`、`Plus`、`Minus`、`Undo`、`Redo`、`Close`。完整默认集合见本地依赖源码的 `gpui-kit-assets-0.13.0/default-icons.txt`。

### 1.3 启动、Root 与主题同步现状

- **资产注册正确**：[main.rs](../apps/dock-mapper/src/main.rs) 约 L260 已调用 `.with_assets(gpui_kit::assets::Assets)`，并先执行 `gpui_kit::init(cx)`。
- **五个 GPUI 窗口均有 Root**：主窗口、截图遮罩、Quick Paste、托盘菜单、录屏胶囊均经 `gpui_kit::open_window` 创建。该函数内部包裹 `base::Root`，无需再给页面套 Root。原生贴图和录屏四边框属于 Win32 窗口，不适用此要求。
- **主动切换可刷新全部窗口**：[window_router.rs](../apps/dock-mapper/src/window_router.rs) L122 使用 `Theme::change/update`；本地源码确认两者会同步 Base 主题并刷新所有窗口。Root 插件读取全局字体。
- **“跟随系统”缺持续订阅**：当前只调用 `Theme::sync_system_appearance(None, cx)` 获取一次外观；应用及相关 Root/主题代码未发现系统外观变化订阅。
- **预览与保存语义混杂**：设置页点击主题、预设字体即改变运行时外观，但持久化需要另按“保存设置”；缺未保存提示、取消预览和失败回滚。
- **字体校验不足**：预设字体未检查是否安装，自定义字体未提供实际解析结果反馈。字体替换后的裁切与回退效果尚未实测。

### 1.4 标题栏与 Win32 样式协作

主窗口当前使用普通 `TitlebarOptions` 和系统标题栏，**尚未使用 `gpui-kit::component::TitleBar`**。拖拽、缩放、系统圆角主要交给 GPUI/Windows，`window_style.rs` 不参与主窗口自绘标题栏。

辅助窗口使用 `titlebar: None`：

- 截图窗通过 `apply_capture_overlay` 强制 `WS_POPUP`、置顶，并按物理像素覆盖显示器。
- Quick Paste、托盘菜单按目标显示器 DPI 计算尺寸，再以 Win32 定位。
- 录屏胶囊置顶并设置防捕获，但仅居中创建，没有按录屏目标显示器工作区定位。
- `is_movable: true` 本身不能证明内容区存在可拖动区域；Quick Paste、胶囊未发现显式拖拽区域实现。
- 内容 `.rounded(...)` 不等同于 HWND 透明、窗口区域裁剪或 DWM 圆角。当前未显式配置透明窗口，不能按“已实现透明浮窗”评价。

若改自绘标题栏，应使用本版 `TitleBar::window_options()` 配套，并保留现有关闭到托盘逻辑；本版 `TitleBar::on_close_window` 仅对 Linux 生效，不能拿它承接 Windows 关闭策略。

## 2. 全仓逐文件问题矩阵

行数为盘点时文件总行数，包含测试。组件名对应上一节真实路径。风险等级表示**改造风险**；“已确认”表示可从代码路径确定，“待测”表示实际表现需要交互验证。

| 文件 | 行数 | 当前痛点与 Bug | 建议替换的 `gpui-kit` 组件 | 改造风险等级 |
|---|---:|---|---|---|
| [main.rs](../apps/dock-mapper/src/main.rs) | 299 | 资产及初始化正确；OCR 在 UI 启动前同步初始化，启动延迟待测；初始失败主要写日志；`AppServices` 保存启动时配置副本，为运行时配置陈旧埋点 | 保持启动装配职责；错误反馈经统一通知服务传递 | 中 |
| [window_router.rs](../apps/dock-mapper/src/window_router.rs) | 731 | L122 系统主题仅单次同步；截图路径 `thread::spawn(...).join()` 仍阻塞调用线程；创建失败仅日志；主窗固定初始 1360×860；L432 起直接销毁旧录屏胶囊；浮窗尺寸钳制不含缩小尺寸 | 保留统一 `open_window`；主窗可评估 `TitleBar`，配合通知反馈 | **高** |
| [services_impl.rs](../apps/dock-mapper/src/services_impl.rs) | 843 | L507 先应用运行时映射再持久化，失败可能造成运行态与磁盘不一致；L710 设置保存跨注册表、文件、后台服务，缺整体失败恢复；`reset_defaults` 丢弃热键告警；部分读取失败回退默认状态 | 组件无法解决事务问题；完善服务结果与 UI 状态契约 | **高** |
| [main_shell.rs](../crates/app-ui/src/main_shell.rs) | 280 | **已确认** L160 `render→ensure_page` 对已有历史/剪贴板页执行 `reload()`；手写 156px 固定侧栏和分割线；内容容器缺 `min_w_0()`；导航无图标、快捷键提示；页面缓存后后台任务继续存活 | `Sidebar` 系列、`Separator`、`Icon`、`Tooltip`、`Kbd` | **高** |
| [studio_shell.rs](../crates/app-ui/src/studio_shell.rs) | 1574 | **已确认** L283 关闭 dirty 标签无保存确认；关闭活动标签之前的标签时，仅检查索引是否越界，可能切换到别的文档；L639 已有路径保存同步执行，打开/导入也在 UI 路径同步执行；228/276px 固定分栏、工具栏不换行；手写图层树无虚拟化；L463 数值解析失败静默不提交；保存/导出缺 busy 状态；标签已使用原生 `TabBar` | 保留 `TabBar`；`Tree`、`h_resizable`、`GroupBox`、`Toolbar`、`Separator`、`Tooltip`、确认对话框 | **高** |
| [capture_shell.rs](../crates/app-ui/src/capture_shell.rs) | 1213 | **已确认** L715/739/767 在 UI 线程导出渲染并复制/写文件；L275 每次悬停启动 UIA 工作，序号只丢结果、不取消旧任务；OCR/QR 结果未绑定选区代际；L875 Esc 直接关闭整个窗口；L906 按假定宽度定位工具栏却未限制实际宽度；固定深色与主题按钮混用；L694 复制 QR 失败仍提示“已复制” | `Toolbar`、`Popover`、`Separator`、`Tooltip`、`Kbd`、忙碌状态；选区/OCR 覆盖层仍保留画布专用实现 | **高** |
| [pages/dashboard.rs](../crates/app-ui/src/pages/dashboard.rs) | 448 | 手写卡片使用 `secondary` 背景；450ms 轮询虽有 rev 判断，但隐藏后仍运行；图表每次渲染克隆样本；卡片最小宽 180/360px，小内容区裁切待测；采样周期仅运行时设置；图表已使用原生组件 | `GroupBox`、分段 `TabBar`、`Icon`、`Tooltip`；保留 `AreaChart/LineChart` | 中 |
| [pages/history.rs](../crates/app-ui/src/pages/history.rs) | 1016 | **已确认** L361 对 A 做 OCR 后切到 B，回调仍写共享 `ocr_preview_text`，可能在 B 详情显示 A 结果；读取、复制、贴图解码、二维码处理同步执行；单条永久删除无确认/撤销，批量清理已有确认；380px 固定详情栏、固定双列网格；读取失败仅日志；虚拟列表已存在 | `h_resizable`、`Empty`、`Tag`、`Tooltip`、确认对话框；保留虚拟列表 | **高** |
| [pages/clipboard.rs](../crates/app-ui/src/pages/clipboard.rs) | 552 | 每次输入同步查库，无防抖；虚拟列表回调再次查询图片路径；读取失败仅日志并保留旧列表；单条删除无确认/撤销，批量已有确认；手写卡片/徽章；结果上限 300 条未明确呈现；无页面级列表键盘导航 | 保留虚拟列表；`Tag`、`Empty`、分段 `TabBar`、`Tooltip` | 中 |
| [pages/key_mapper.rs](../crates/app-ui/src/pages/key_mapper.rs) | 645 | **已确认** L136/201/208 先改本地规则，再保存，失败不回滚；L218 刷新失败只写 error，而渲染优先显示旧 status，错误可能被遮蔽；240px 固定选择框；普通 `Table` 全量生成；UAC 已有确认及 busy 守卫，但按钮未呈现完整禁用状态 | 保留 `Select/Switch`；`GroupBox`、`Kbd`、`Tag`；规则规模较大时用 `DataTable` | **高** |
| [pages/translation.rs](../crates/app-ui/src/pages/translation.rs) | 725 | 密钥输入未启用掩码；L331/368 术语增删会调用整页 `save()`，顺带保存尚未确认的提供商、语言与密钥；编辑第 j 行时删除前面的行，编辑索引未重定位；测试期间允许改配置，旧结果仍展示为当前结果；测试有 busy 守卫但无完整禁用；手写卡片、验证标记；宽屏字段无最大宽度 | `GroupBox/SettingGroup`、分段 `TabBar`、`Tag`、密码输入能力、`Empty`；大术语表用 `DataTable` | **高** |
| [pages/settings.rs](../crates/app-ui/src/pages/settings.rs) | 933 | L194 日志标签激活时每 800ms 无条件刷新，切去其他主页面后也可能继续；L356 读取日志失败静默；清空日志无确认；外观即时预览与整体保存混用；字体手输与预设行为不同；重复卡片使用 `secondary`，表单无最大宽度；日志固定列占 315px，消息缺 `min_w_0()`；重置已有确认 | `Settings/SettingPage/SettingGroup` 或渐进使用 `GroupBox`；`TabBar`、`Select`、`Empty`、确认对话框 | **高** |
| [quick_paste_popup.rs](../crates/app-ui/src/quick_paste_popup.rs) | 369 | 已有虚拟列表、自动聚焦、↑↓/Enter/Esc 和失焦关闭；查询同步执行、无防抖；图片路径在列表绘制时查库；失败只日志，关闭后粘贴失败也无可见反馈；最多 80 条；捕获阶段处理键盘与搜索框/输入法的冲突待测；手写选中卡片使用 `secondary` | 保留虚拟列表；`Empty`、`Tag`、`Kbd`，增加关闭后仍可用的反馈通道 | **高** |
| [tray_menu_popup.rs](../crates/app-ui/src/tray_menu_popup.rs) | 150 | 已有 Esc/失焦关闭；固定 212×258，无滚动兜底；纯文本按钮与手写分割线；缺菜单级 ↑↓/Enter 导航和快捷键展示；退出未检查 dirty 文档或录屏状态 | `PopupMenu` 菜单交互、`Separator`、`Icon`、`Kbd` | **高** |
| [record_capsule.rs](../crates/app-ui/src/record_capsule.rs) | 345 | 固定深色与全局主题按钮混用；固定 470×46，错误文本截断且无完整查看入口；启动目录操作同步；200ms 刷新连暂停时也继续；无显式拖动区、键盘入口、失败重试或打开文件入口；结束保存已放后台且有状态文字 | `Toolbar`、分段 `TabBar`、`Icon`、`Tooltip`、`Spinner`；保留录屏状态机 | **高** |
| [services.rs](../crates/app-ui/src/services.rs) | 553 | L453 `AppServices` 同时保存配置副本和动态设置接口；虽有 `current_save_dir()`，Studio 仍读取旧 `save_dir`；服务结果缺统一可见错误传递；rev 模式需页面主动轮询 | 无直接替换；统一设置读取和状态通知契约 | 中 |
| [lib.rs](../crates/app-ui/src/lib.rs) | 12 | 仅模块导出，未发现独立 UI 问题；未直接导入 FigCraft | 无 | 低 |
| [pages/mod.rs](../crates/app-ui/src/pages/mod.rs) | 6 | 仅页面模块声明，未发现独立问题 | 无 | 低 |
| [build.rs](../apps/dock-mapper/build.rs) | 4 | 仅 MSVC 栈大小链接参数，无 UI 样式职责 | 无 | 低 |

补充判断：

- `secondary` 作为卡片背景属于**语义 token 使用不一致**，不能仅凭名称认定实际对比度不合格；建议按容器语义统一，随后测量。
- Studio 的填充色、描边色、页面背景色板属于**文档内容颜色**，应保留其明确色值，不能机械替换成 UI 主题色。
- 当前主要是宽度、收缩和溢出问题；未发现足够证据将“嵌套滚动条”列为全局已确认 Bug。

## 3. 全局共性问题 Top 5

1. **主题：全局同步通道已有，但表面语义与系统跟随不完整。** 普通页面读取主题，截图和胶囊固定深色，按钮再读取全局主题。建议统一容器、浮层、选中、错误颜色规范，并明确特殊窗口是跟随主题还是采用独立配色；补充系统外观变化订阅。
2. **字体：缺安装校验、预览提交语义与布局联动。** 字体切换能传播到 Root，但没有验证字体是否真实可用；固定窗口高度、表单宽度和大量 `text_xs()` 对字体变化敏感。应明确预览、保存、取消、保存失败后的状态，并检查字体回退。
3. **图标：资产已注册，业务 UI 基本未使用。** 导航、工具栏、浮窗均以文字为主，未发现 `IconName`、业务 `Tooltip` 或 `.icon()` 使用；“× / + / − / 显 / 锁”等应统一为带说明的图标控件。快捷键提示必须来自实际绑定，避免展示未实现的快捷键。
4. **响应式：固定宽度与缺少收缩边界叠加。** 主导航 156px，Studio 两侧再占 504px，合计约 660px，尚未计边框和间距。多处 `.flex_1()` 缺 `min_w_0()`；历史固定详情栏、截图长工具栏、宽屏无上限表单需分别处理。建议分栏可调、面板可收起、工具溢出菜单和表单最大宽度。
5. **键盘交互：局部实现存在，缺跨控件的焦点与关闭层级。** Quick Paste 已有较完整导航，画布已有撤销/重做；但主导航、图层树、历史列表和托盘菜单缺统一键盘路径。截图 Esc 直接退出，未按“结果浮层→当前操作→窗口”分层。需要覆盖输入框、输入法、弹层与画布之间的快捷键归属。

## 4. 高风险窗口特别说明

### `studio_shell`

- **文档关闭保护最优先**：标签关闭、真正退出应用、托盘退出都应覆盖 dirty 文档，提供保存/放弃/取消；关闭到托盘只隐藏窗口，应与真正退出区分。
- 继续遵守现有单一文档权威：组件维护输入缓冲、展开状态即可；节点坐标、选区和撤销仍通过 `SessionPort` 命令及只读快照。
- 使用 `Tree`、可拖拽分栏时，保留画布焦点、缩放和平移行为；输入字段获得焦点后，删除/撤销不能误作用于画布。
- 异步保存应绑定标签 ID。当前完成回调刷新的是“当前活动标签”，切换标签后原标签的 dirty 显示可能滞后。
- 关闭前方标签后，应按标签身份保持活动文档，不能只修正越界索引。

### `capture_shell`

- 这是覆盖目标显示器的截图交互窗，当前未配置真正透明背景；无需为了视觉重构引入新的透明窗架构。
- **同步渲染已违反仓库主线程约束**：复制、保存、贴图经 `export_crop_*` 调用到 `figcraft_render::render_view`。应后台执行并提供 busy、失败、重试反馈。
- 工具栏已阻止部分鼠标事件冒泡，但提示条、尺寸徽章、二维码结果的事件屏蔽范围不同。重构后需实测右键、拖动和滚轮是否落到画布。
- 工具栏按 880px 假定宽度计算位置，实际包含大量文字按钮且没有对应宽度限制；窄屏、高 DPI 和选区靠边时风险较高。
- OCR、二维码、翻译应绑定选区/请求代际。旧请求完成后不能覆盖新选区状态；翻译提交涉及文档修改，更需明确取消后的行为。
- UIA 探测应限制并发或采用覆盖式请求；当前序号检查仅避免旧结果显示，不能限制后台工作量。

### `quick_paste_popup`

- 保留唤起前记录目标窗口、关闭浮窗后回贴的顺序。
- 从托盘菜单进入、目标窗口失效、目标进程权限不同等情况，需验证目标 HWND 与失败反馈；不能用“窗口已关闭”代表粘贴成功。
- 当前 `capture_key_down` 会在输入控件前处理 ↑↓/Enter/Esc，需要实测中文输入法候选确认，避免误触粘贴或关闭。
- 已有多屏 DPI 换算和工作区位置钳制；但 `clamp_popup_rect` 只改位置，**当窗口比工作区更大时不会缩小尺寸**。
- `is_movable: true` 未配明确拖动区；跨屏拖动后的 DPI/尺寸重算未见应用级处理。

### `tray_menu_popup`

- 系统托盘入口仍属于 Win32，菜单内容可复用 Kit 菜单交互，窗口仍归“轻量工具浮窗”。
- 当前焦点/失焦关闭逻辑不能直接套到拥有子菜单或弹层的新版菜单，否则可能提前关闭。
- 从菜单打开 Quick Paste 时，应核验记住的是原业务窗口，而非托盘浮窗或其他瞬时前台窗口。
- 退出动作必须接统一退出流程，覆盖未保存文档及录屏结束反馈。
- 固定高度需随菜单内容和字体变化测量，补充极小工作区兜底。

### `record_capsule`

- 必须保留四条独立 Win32 边框与防捕获机制，不能改为全屏透明边框窗；继续保持零 FFmpeg。
- **重入风险已确认**：路由创建新胶囊前直接销毁旧胶囊。若旧窗口正在录制，`RecorderHandle::Drop` 会同步 `join` 录屏线程，可能阻塞 UI；Drop 也未向用户呈现编码返回错误。
- 应先定义唯一录屏会话策略：重复入口聚焦现有胶囊，或经过明确结束流程后再创建。
- 当前胶囊未按录屏目标显示器定位，也没有工作区钳制；多屏位置与拖动需要验证。
- 完成/失败状态应能查看完整消息，并提供重试或定位输出文件；不能只在 46px 高窗口内截断显示。

## 5. 本轮已执行改动与验证结果

**代码盘点阶段：仅盘点未改动。用户随后要求将报告写入 `docs`，因此新增本文档 `docs/UI_UX_AUDIT_REPORT.md`，未修改业务代码。**

已完成：

- 读取根 `AGENTS.md`，未发现目标目录下更具体的 `AGENTS.md`；写入前也检查了 `docs`，未发现额外 `AGENTS.md`。
- 遵循 `ui-ux-pro-max`，逐文件审查指定页面、浮窗及其服务、窗口路由。
- 直接核对本地 `gpui-kit 0.13.0` 及相关组件、资产、主题、Root 源码。
- 执行 `cargo tree --locked --offline -p app-ui --depth 1`：通过，直接依赖不含 `figcraft-*`。
- 执行 `platform-win32` 依赖树筛查：通过，不含 GPUI/FigCraft。使用命令为 `cargo tree --locked --offline -p platform-win32 --prefix none`，并筛查相关依赖名称。
- 检查目标源码，未发现 `todo!()`、`unimplemented!()` 或字面形式 `let _ = ...`；仍发现多处仅记录日志或忽略失败分支的问题，已在报告标明。
- 盘点完成时 `git status --short`、`git diff --stat` 均无改动；本次后续交付仅新增此 Markdown 报告。

未运行 `cargo check`、`cargo test`：没有代码修改，也未声明里程碑完成。未执行构建、重型测试或格式检查。仓库无根 `package.json`，未运行 `pnpm typecheck`。

**未做交互验证。** 后续最短人工验收路径：

1. 打开全部辅助窗口，切换浅/深色及字体，再改变 Windows 系统外观，检查同步与对比度。
2. Studio 创建两个 dirty 标签，关闭前方标签、当前标签及托盘退出，检查文档身份和保存保护。
3. 截图选择靠近屏幕边缘的区域，操作工具栏；OCR 进行中更换选区，检查结果归属和 Esc 层级。
4. 历史对 A 启动 OCR 后立即选择 B；Quick Paste 使用中文输入法搜索并回贴。
5. 双屏不同缩放比下打开浮窗；录屏期间再次触发录屏入口，检查会话保留、响应和保存反馈。
