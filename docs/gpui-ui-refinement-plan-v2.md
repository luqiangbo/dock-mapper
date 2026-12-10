# DockMapper 界面细节完善计划 V2

**本轮建议先做两个样板：用全局设置定下表单密度，用截图历史定下集合页的操作层级。** 两页分别覆盖“看懂一个设置并修改”和“找到一条内容并操作”两类高频任务。验收这两页后，再把同样的做法推广到剪贴板、映射编辑和浮动工具条。

## 1. 对照基线与设计取舍

本计划承接已执行的 [V1 功能差异计划](gpui-parity-implementation-plan.md)。当前态取 2026-12-09 的 Rust 工作区，旧版取 Git 提交 `064065d06` 的 React/Ant Design 文件。版本与组件能力按 [Cargo.toml](../Cargo.toml)、[Cargo.lock](../Cargo.lock) 及本机 gpui-component 0.13.0 源码核对。旧文件可用 `git show 064065d06:src/components/ScreenshotHistory.tsx` 等方式读取。

对照美术方向时，打开仓库里的[浅色仪表盘](theme-light.png)和[深色仪表盘](theme-dark.png)。两张图里最先读到的是“系统概览”和四个指标值，范围选择贴着图表，图例与峰值退到标题右侧。深色版依靠相邻表面明度和细边界区分区域，明亮颜色集中在数据曲线和当前导航。设置页可以借用这种主次关系，历史页则应让缩略图成为第一眼看到的内容。旧版图片是参考样张，当前 GPUI 的判断来自源码，**未做当前版本真机交互或截图对照**。

| 当前已具备 | V2 应改进的地方 |
| --- | --- |
| 侧栏已读宽度和折叠偏好，导航行由 `render_nav_row` 绘制 | 统一鼠标悬停、当前页和键盘焦点的表现，保留已有布局记忆 |
| 全局设置有主题预览卡、模式 TabBar、字体 Select，主题色已同步给 Kit | 降低表单内重复边框的比重，验证自定义强调色下按钮文字可读 |
| 历史页已有日期起止、列数、排序、收藏优先和加载更多 | 用日历选日期、直接选列数，拉开内容动作与批量管理的距离 |
| 快速粘贴已查询 30 条，支持滚动、搜索及提交保护 | 保留键盘与中文输入流程，用 Kit 列表表达选中项，确保回车提交眼前那一条 |
| 截图浮层和预览已经大量用 Kit Button，详情已有 Sheet | 按使用顺序组织按钮，让用户看得出当前工具、下一步和退出方式 |

## 2. 两个先做的样板

### V2-01　全局设置：让人从左到右读完一行

**现状。** `section_card` 已用边框、底色、标题条区分分区。其内的 `setting_row` 又给每一行加边框、底色、30 像素图标块和至少 220 像素的说明区。在短开关行上，装饰和开关争夺注意力；在长字体名、窄窗口上，标签与控件又容易分别换行。原版 `GeneralSettings.tsx` 的主题缩略图值得保留，它能在应用前展示侧栏、强调色和内容表面的关系。[现有设置行](../crates/dock-mapper-gpui/src/theme_tokens.rs) · [全局设置](../crates/dock-mapper-gpui/src/pages/settings.rs)

**实施顺序。**

1. 先调整“关闭到托盘”和“开机自启”所在的普通设置组。保留外层分区标题；内部用 Kit `setting::SettingGroup` 的行布局试排，或用 `Form/Field` 排需要描述和校验的字段。每项只出现一份标题和说明。普通行用留白或细分隔线；图标留在组标题。Switch、Select、ColorPicker 直接沿用当前状态与回调。
2. 以逻辑像素试排：区间距 16、行间距 8、短标签与值间距 8；普通表单用 Kit 默认或 small 的统一档位。正文建议 14、次要说明 12、组标题 15～16。旧壳的 10 像素外边距作为对照。先截两张图再定 token，避免全局批量替换 `.small()`。
3. 宽布局让同组控件右边缘对齐；可用宽度放不下“长中文标签 + 控件”时，整行改为标签在上、控件在下。开关仍可与短标签并排。主题预览保留自绘缩略图，加明确选择标记、可见焦点；卡片名称优先于英文名和说明。预览中的模拟按钮不进 Tab 顺序。
4. “恢复设置”保留独立区域与确认框；普通开关就地反映保存状态，失败在对应行显示可恢复的值与原因。连续切换时，避免旧通知覆盖当前值。这里沿用 V1 的配置提交结果。

**验收。** 在浅色、深色各打开一次设置，仅用 Tab 和空格切换开关，再选一个主题。可同时看清标签、当前值与焦点；从颜色选择器按 Esc 后焦点回到触发控件。缩到 640 逻辑像素宽，长中文字体名不挤掉选择箭头，重开显示已保存值。

### V2-02　截图历史：先找图，再决定对它做什么

**现状。** `render_shot_history` 已有搜索、类型和日期 TabBar、两个日期 Input、排序、收藏优先、列数轮换与清空非收藏。每张卡还有复制、贴图、OCR、二维码、收藏和删除入口。原版 `ScreenshotHistory.tsx` 使用 `DatePicker.RangePicker`，值得借鉴的是日期可视、可选、可清除。[当前页面](../crates/dock-mapper-gpui/src/pages/screenshot.rs)

| 位置 | 建议改成 | 行为与验收 |
| --- | --- | --- |
| 列表上方 | 第一行搜索 + 类型；日期放相邻位置。“视图”菜单集中排序、收藏优先与列数，当前值带勾 | 列数可直接选自动、2、3、4；搜图和切类型不必打开菜单。窄屏先收视图选项，保留搜索宽度 |
| 日期 | 复用 Kit DatePicker。优先验证范围模式；如果必须同时选两端才提交，就用两个可清除的单日期选择器 | 单独设开始、单独设结束、同一天、清除一端均能过滤；逆序给就地提示并保留上次有效结果。与现有本地日期边界一致 |
| 图片卡 | 缩略图占主要面积；复制、收藏直接可达；贴图可在宽卡常显。OCR、二维码及删除进入 Kit PopupMenu，删除前留分隔 | 键盘也能打开“更多”；点击复制不连带打开预览；收藏导致排序改变时，后续操作仍指向同一记录 ID |
| 批量操作 | “清空非收藏”移入列表级管理菜单，继续用已有危险操作确认框 | 确认时能读到影响范围；取消后搜索、滚动和收藏筛选原样保留 |
| 列表状态 | 无记录、筛选无结果用不同的 Kit Empty；读失败用 Alert + 重试；缩略图加载位置预留 | 搜索无结果时可直接清除筛选；单图加载失败只替换这一格；加载更多不把视口送回顶部 |

**最短走查。** 搜索 → 只选起始日期 → 切到三列 → 用键盘打开一张图的更多菜单 → Esc → 打开预览 → 返回。逐步记下高亮记录、滚动位置和回焦目标。宽屏与窄屏的操作都要能走通。

## 3. 将样板推广到其他入口

下表按建议实施顺序排列。旧版路径均相对于上述旧提交的 `src/`。每一项可以独立验收。

| 项目 | 当前入口与原版参照 | V2 的改动和可观察结果 |
| --- | --- | --- |
| V2-03 主壳 | [app_shell](../crates/dock-mapper-gpui/src/app_shell.rs) 自绘侧栏行、拖动边界、标题栏；旧 `App.module.scss` 的品牌区、活动菜单、底部设置 | 小样先把导航项交给 SidebarMenu/SidebarMenuItem，外壳继续持有宽度和导航目标。当前页用底色 + 标记，键盘焦点用轮廓。图标栏收起后保留名称提示。拖动宽度、双击复位、从托盘跳页后，活动项和标题同步；点标题栏按钮不触发拖窗 |
| V2-04 剪贴板 | [clipboard](../crates/dock-mapper-gpui/src/pages/clipboard.rs) 已有分类 TabBar、网格/列表按钮、详情 Sheet；旧 `ClipboardHistory.tsx` 的 Segmented、Tooltip、Drawer | 用 ButtonGroup 表示两种视图，保留类型 TabBar；列表行优先展示内容、类型、收藏、复制，其余放更多菜单。图片显示尺寸，代码节选保留等宽字。详情中的复制与卡片走同一动作。切视图后保留查询；从详情 Esc 返回原条目 |
| V2-05 快速粘贴 | [quick_paste](../crates/dock-mapper-gpui/src/windows/quick_paste.rs) 使用 ScrollHandle 与自绘行，渲染与 PressEnter 分别查询；旧 `quick-paste-entry.tsx`、`quickPasteNavigation.ts` | 优先试 Kit List/ListDelegate，共用同一批结果和选中 ID；新条目到来仍选中原项，原项消失时明确重选。行内区分类型、正文与键盘选中，底部用小键帽提示 Enter/Esc。按 ↓ 超过第 12 行仍可见；在选中后插入新条目再回车，粘贴内容与高亮一致；中文候选确认不会提前粘贴 |
| V2-06 映射管理 | [key_mapper](../crates/dock-mapper-gpui/src/pages/key_mapper.rs) 的规则行、Select、Switch 和编辑框；旧 `KeyMapper.tsx` 使用 Table、Tag、Alert 和 Modal | 宽屏用 Kit Table 试排来源键、目标键、启用、操作，键名用键帽样式；窄屏用相同数据的两行布局。系统状态用 Alert，未应用状态就近放在应用按钮旁。编辑一个规则后关闭对话框，焦点回该规则；测试时只走到系统写入确认并取消 |
| V2-07 截图设置与翻译 | [screenshot](../crates/dock-mapper-gpui/src/pages/screenshot.rs) 已有子页、快捷键选择、服务商选择和测试/保存；旧 `ScreenshotSettings.tsx`、`TranslationSettings.tsx` | 子页继续用 TabBar；快捷键、存储、工具栏顺序分组，低频项可折叠。服务商专属字段用 Form/Field；验证提示紧贴字段，测试中保留输入与按钮宽度。切换服务商后可辨别当前编辑项和已生效项，测试失败仍能修正原值 |
| V2-08 挂件与按键展示设置 | [widget_settings](../crates/dock-mapper-gpui/src/pages/widget_settings.rs) 的实时预览、每项外观和上下移按钮；[key_visualizer](../crates/dock-mapper-gpui/src/pages/key_visualizer.rs) 的开关与滑杆；旧 `WidgetPreview.tsx`、`KeyVisualizerSettings.tsx` | 预览放在所改设置附近。行内优先显示指标、启用与当前位置；颜色方案直接选择，低频项进菜单，保留键盘可达的上下移。Slider 边显示数值与单位，极值有确定显示宽度；拖动时读数和预览同步，松开后布局保持稳定 |
| V2-09 仪表盘与日志 | [dashboard](../crates/dock-mapper-gpui/src/pages/dashboard.rs) 已有范围/日志 TabBar 和趋势画布；旧 `Dashboard.tsx`、`MetricTrendChart.tsx` 与两张主题图 | 统一四个指标的数字基线和单位间隔；曲线图例与对应数值就近排列，刷新时保留卡片高度。日志搜索和等级常显，清理放管理菜单。窄屏两图上下排列，两种主题下能辨认曲线、图例及选中时间段；图表数据和采样逻辑沿用当前实现 |
| V2-10 历史大图与详情 | [history_preview](../crates/dock-mapper-gpui/src/windows/history_preview.rs) 的多组 Button；[detail_sheets](../crates/dock-mapper-gpui/src/components/detail_sheets.rs) 已承载 OCR、二维码与剪贴板详情；旧 `history-preview/HistoryPreview.tsx` | 用 ToolbarGroup 分开切图、缩放、输出；窄屏先收 OCR、贴图等次操作，保留翻页和倍率。Sheet 的内容区可滚动，复制动作在长文本下仍能到达；打开子菜单按 Esc 先关菜单，再关 Sheet。复制成功及失败显示在发起动作的上下文 |
| V2-11 截图浮层与区域控制条 | [screenshot_overlay](../crates/dock-mapper-gpui/src/windows/screenshot_overlay.rs) 的工具 Button、颜色块、更多工具；[region_capture](../crates/dock-mapper-gpui/src/windows/region_capture.rs) 用按钮循环 5/10/15 FPS；旧 `AnnotationToolbar.tsx`、`ToolOptionsBar.tsx` | 先替换一组选项：录制前用 Select 直接选择 FPS，录制中呈禁用态。再用 Toolbar 分隔绘图、识别和完成动作；线型/箭头用带形状示例的 Popover，当前值可见。工具面板靠近屏边时翻转，点面板不穿透到选区；按一次 Esc 先退出选项。取色、选区命中与画布仍使用领域实现 |

## 4. Kit 复用与公共组件边界

0.13.0 在本机源码中可定位到 `sidebar/menu.rs`、`setting/group.rs`、`form/field.rs`、`time/date_picker.rs`、`menu/popup_menu.rs`、`list/delegate.rs`、`toolbar.rs`、`button/button_group.rs`、`empty.rs`、`alert.rs`。下表是选型依据；每次先在一个真实页面核对焦点、颜色和宽度。组件数量不作为验收指标。

| 原版常见表达 | Kit 优先方案 | DockMapper 负责什么 |
| --- | --- | --- |
| Card + Form.Item | 分区保留现有 section_card；简单开关优先 SettingGroup，带描述、错误的编辑项优先 Form/Field | 两页都需要相同布局以后，再收敛现有 setting_row。组件接收业务的值、错误和回调；保存仍由已有服务处理 |
| Tabs / Segmented | 内容导航用 TabBar；小型互斥视图用 ButtonGroup；选项多用 Select | 同组只有一个选中值，键盘焦点和选中态各自可辨 |
| Dropdown / Popover / Drawer / Modal | PopupMenu 用于动作，Popover 用于改选项，Sheet 用于看详情，Dialog 用于确认 | 菜单项共享既有动作与启用条件；危险项保留已有确认语义。焦点返回触发对象，记录被删除时落到邻项 |
| Tag / 键帽 / Tooltip | 状态优先 Tag，真实快捷键可用 Kbd，图标按钮配可读名称与 Tooltip | 键映射的左右修饰键、禁用目标等有业务含义，无法准确表示时保留现有 keycap。颜色之外用文字或勾选表达状态 |
| Empty / Alert / Spin / 通知 | 首次空用 Empty，局部失败用 Alert + 重试，进行中的单个动作用 Spinner 或按钮加载态；短成功反馈沿用 toast 封装 | 截图历史与剪贴板可共用空态/错误态呈现；每页自己决定“去截图”“清筛选”“重试”等动作。后台刷新时保留现有数据 |

**值得共享的是操作语义。** 历史卡、剪贴板卡和详情都需要“复制／收藏／更多”时，可共用动作描述（稳定 ID、标签、图标、是否可用、回调），由各处组合 Kit Button 或菜单项。不要为了共享一排按钮，把缩略图解码、查询、删除和回焦一并塞进卡片组件。主题缩略图、趋势图、图片视口与截图画布继续专用绘制；托盘、贴图、HUD、任务栏挂件遵守 Win32 分层窗口约束。可跨层共享颜色和尺寸约定。

## 5. 交付批次与验收记录

| 顺序 | 本批产物 | 进入下一批前看什么 |
| --- | --- | --- |
| A　样板 | V2-01、02，外加两页实际用到的颜色、间距和字段样式 | 同数据、同尺寸截取前后图。设置页能一眼对应名称与值，历史页能直接选择列数和日期；浅深色、窄窗和纯键盘路径通过 |
| B　主窗口 | V2-03、04、06～09，复用样板规则 | 截图历史与剪贴板的同类动作位置一致；导航、Sheet、Dialog 有明确回焦；改主题后菜单、输入框、确认框一起更新 |
| C　独立窗口 | V2-05、10、11，复用列表/工具栏并保留窗口特有输入规则 | 实际走一遍快粘、历史大图、截图浮层；列表刷新、输入法、边缘弹层、错误重试各留一条操作记录 |

**对照条件。** 建议在 Windows 11 记录默认窗口与 640 逻辑像素宽窗口，分别覆盖 100% 和 150% 缩放；浮层另测 200% 和副屏边缘。固定样例使用长中文标签、长英文路径、至少 30 个可区别的剪贴板条目、含收藏与无结果筛选的历史。截图应使用样例内容。每组保留普通态与一个有判别力的交互态，如键盘焦点、打开菜单或重试错误。自定义强调色至少各试一个很亮和很暗的色值：当前主按钮前景按明暗模式选色，需实看文字、勾选、焦点环在合成背景上是否清晰。

**记录格式。** 每个 ID 填“当前文件与入口 / 改前图 / 改后图 / Windows 缩放与逻辑宽度 / 键盘操作与结果 / 已知例外”。重点记三条可复核结果：菜单关后焦点去了哪里，列表重排后动作落在哪个 ID，保存或复制失败后原内容是否可继续操作。后续改代码时按仓库规则运行 `cargo check --workspace` 与 `cargo test --workspace -- --skip model`；分别记录代码检查和真机验收。本轮只编写计划。

**V3 候选**从 V2 的真机记录挑选：图片视口手势、编辑器工具面板布局、多屏 DPI 下的弹层定位，以及大列表持续滚动时的图像加载。**V4 候选**在交互稳定后处理：主题预设逐一校色、动效时长与减少动效、更多辅助技术实测、跨窗口视觉回归样张。V2 中阻断键盘操作、遮挡主要动作或导致选错记录的问题应在对应批次解决。
