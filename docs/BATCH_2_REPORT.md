# Batch 2：主外壳与常规业务页样式统一

日期：2026-12-13。范围：主导航、设置与日志、系统监控、按键映射、翻译配置。沿用系统标题栏、默认 `Assets` 与 Batch 1 服务接口；未新增第三方依赖，未引入自绘 TitleBar、Settings 状态框架或 AllAssets。

## 修改文件与替换组件清单

| 模块 | 文件 | 修改内容与组件 |
|---|---|---|
| 公共布局 | `crates/app-ui/src/components/{mod,page_header}.rs`、`lib.rs` | 无状态 `page_header` 构造函数，提供标题、副标题、状态徽章、标签栏和操作槽；统一主题底边框。未引入配置或文档状态。 |
| 图标与断点 | `crates/app-ui/src/{icons,layout}.rs` | 增加外观、刷新、导出、清空、目录、保存、恢复、密钥显隐与遥测等业务映射；增加 `is_compact()`。所有映射仍经默认资产测试验证。 |
| 主外壳 | `crates/app-ui/src/main_shell.rs` | `Sidebar` / `SidebarHeader` / `SidebarGroup` / `SidebarMenu` / `SidebarMenuItem` / `SidebarFooter` / `SidebarToggleButton` / `Separator` 替换手写侧栏。七项导航与三项快捷动作图标化；折叠菜单使用组件内置 Tooltip，快捷动作读取当前设置中的真实快捷键，空绑定不显示快捷键。主题按浅色→深色→系统循环，经独立外观持久化通道成功后应用；失败通知并保留现状。 |
| 设置 | `crates/app-ui/src/pages/settings.rs` | `page_header` + `TabBar` 顶栏、四个 `GroupBox::fill()`、960px 内容上限、快捷键两列/单列、带说明的 Switch 设置行与 Separator。录屏和主题采用分段 TabBar；MP4 禁用并弱化 WebP 质量滑块。预设字体高亮并即时保存；手输字体随底部保存，明确提示系统字体回退。保存与重置移到滚动区外，增加 saved_snapshot、Dirty Tag、保存禁用与放弃更改。 |
| 日志 | 同上 | 分段级别筛选；刷新/导出/清空的图标与 Tooltip；语义级别 Tag、等宽时间/模块、消息伸缩截断；单条选择与完整消息详情、复制反馈。详情按 ID 跟随刷新，记录被过滤或清空时移除。Empty 区分无日志和无筛选匹配，并提供重置筛选。保留清空确认与读取失败重试。 |
| 系统监控 | `crates/app-ui/src/pages/dashboard.rs` | 手写 secondary 卡片改为 GroupBox，CPU/内存/网络标题增加图标；分段采样周期、刷新按钮与状态 Tooltip。采用断点网格、等宽数值。接收新 rev 时缓存派生 CPU/GPU/内存百分比/网络 KB/s 序列，绘制只复制 Rc 引用；上游图表仍要求自有 Vec，未声称完全零分配。 |
| 按键映射 | `crates/app-ui/src/pages/key_mapper.rs` | page_header、GroupBox、运行/冲突/系统状态 Tag、源键/目标键 Kbd、空规则 Empty；弹性下拉框与窄屏堆叠。保存移到后台，加载与禁用状态覆盖保存、规则编辑、全局开关和 UAC；失败恢复规则/全局开关并保留编辑目标，沿用 Batch 1 服务端回滚。 |
| 翻译 | `crates/app-ui/src/pages/translation.rs` | page_header、GroupBox、960px 上限、弹性表单与窄屏堆叠、提供商分段 TabBar、验证 Tag、空术语 Empty。密钥显隐采用统一映射图标与 Tooltip；测试按钮显示加载并锁定所有配置/术语修改。底部固定保存条显示 Dirty，提供放弃、保存与确认重置；完整术语编辑可随底部保存提交，不完整输入提示补全。删除正在编辑的术语会清空编辑输入，防止保存时重新加入。 |

本批最终差异不含 `studio_shell.rs`、`capture_shell.rs`、`pages/history.rs`、`pages/clipboard.rs`、`quick_paste_popup.rs`、`tray_menu_popup.rs`、`record_capsule.rs`。

## 本地 API 与资产核对

Context7 无 0.13.0 版本索引，返回的当前文档仅作检索参考；实际实现以本机锁定源码为准：`C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` 下 `gpui-component-0.13.0`、`gpui-kit-assets-0.13.0`、`gpui-pre-0.3.16` / `gpui-pre-windows-0.3.16`。

- 写入前核对了 Sidebar 系列构造、折叠传播与内置提示；GroupBox 标题/内容/变体；TabBar 的 segmented、selected_index、children 与 `on_click(&usize, ...)`。
- 核对了 `separator::Separator::horizontal()`（没有 divider 模块）、Tag 语义构造、Empty 的 header/content 槽、`Kbd::label`、Tooltip 的 new/build/key_binding，以及 Button 的 icon/tooltip/loading/disabled。
- 核对了密码 Input suffix、InputState 掩码切换、Slider 禁用、Switch 可访问名称及图表数据所有权。没有依赖记忆补造 API。
- 新增业务图标全部来自 106 项 `default-icons.txt`，通过 `icons.rs` 集中映射。刷新使用默认 `refresh-cw`；保存采用 `check`、系统主题采用 `window-maximize`，避免引用未默认嵌入的专用图标。使用完整图标枚举类型不改变 Assets 的嵌入范围。

## 响应式断点行为

所有宽度均为窗口逻辑像素，不是物理像素。

| 断点 | 主侧栏（尚未手动覆盖时） | 设置 / 翻译 / 按键映射 | 监控指标 / 图表 |
|---|---|---|---|
| Compact：小于 840px | 自动图标栏；Tooltip 保留名称和实际快捷键 | 快捷键、双滑块、语言/术语、按键选择行单列；日志隐藏时间列，详情仍保留完整时间 | 指标 1 列，图表 1 列 |
| Medium：840–1199px | 展开，208px | 快捷键 2×2；滑块/语言/按键选择弹性并列；工具栏可换行 | 指标 2 列，图表 2 列；网络图跨 2 列 |
| Expanded：至少 1200px | 展开，208px | 设置和翻译滚动内容居中，最大 960px | 指标 4 列，图表 3 列 |

点击折叠按钮会设置本次主窗口生命周期内的手动覆盖，随后窗口缩放尊重该选择；重新创建主窗口恢复自动断点行为。伸缩内容使用 min_w_0，取消旧 180/360px 监控卡片下限与 240px 按键下拉框宽度。保存条占据独立布局空间，不覆盖滚动内容。

## Batch 1 行为保留与隐藏窗口

- 惰性创建与显式历史/剪贴板刷新仍分离，render 不刷新已有页面。
- Dashboard / 日志的后台任务先检查 `window.is_visible()`，再检查页面激活和 rev；主窗隐藏到托盘、最小化时跳过样本读取、日志快照与重绘。定时唤醒仍保留以便恢复，遥测/日志生产服务继续运行，未声称停止全部后台服务。
- 外观独立持久化成功后才应用；主题切换同步设置页的已保存基线，保留其他表单及自定义字体草稿；预设字体明确替换字体输入，放弃表单不会撤销已保存外观。
- 映射失败回滚、翻译术语本地草稿、测试期间输入锁定和旧结果配置归属检查均保留。

## 新增单测

- `dashboard::tests::derived_chart_samples_handle_missing_counters_and_convert_rates`：缺失 GPU、零内存总量、内存百分比、网络 KB/s 换算和旧 rev 派生结果不变。
- `settings::tests::log_selection_survives_new_rows_but_not_filter_removal`：新日志插入不改变详情身份；筛选移除选中记录后不将详情错误绑定到其他行。
- 扩展既有 `icons::tests::business_icons_are_embedded_in_default_assets`，覆盖本批全部新增业务映射。

## 验证

- `cargo check --workspace --locked`：最终源码通过，无新增编译 warning。
- `cargo test --workspace --locked`：最终源码通过，**164 passed / 0 failed / 27 ignored**；其中 app-ui 14 项通过。忽略项为既有 3 项模型测试与 24 项文档示例，未初始化实际模型。
- 首轮测试暴露的测试模块未使用导入已清除；最终测试重跑无 warning。两项新增回归测试及扩展后的默认资产测试均通过。
- `cargo tree --locked --offline -p app-ui --depth 1`：直接依赖不含 figcraft-*；`cargo tree --locked --offline -p platform-win32 --prefix none`：不含 GPUI/FigCraft。
- `git diff --check`：通过；生产代码字面核查未新增 todo!() / unimplemented!() / let _ = ...。
- 逐文件对照 HEAD：七个本批禁改文件内容一致；Cargo.toml 与 Cargo.lock 均无改动，ort / ort-sys 保持 2.0.0-rc.12。
- 格式自动修复仅保留目标文件差异；没有运行 format:check 或 cargo fmt --check。
- **未做交互验证**；窗口可见态暂停、布局、字体回退与主题对比仍需按下述路径在桌面验收。

项目为纯 Rust workspace，无 package.json，pnpm typecheck 不适用；未执行 pnpm build、格式检查命令或模型初始化测试。

## 人工验收（未做交互验证）

以下为待执行路径，编译和单测不等同于界面、键盘、DPI 或端到端交互已验证。用窗口客户区的逻辑宽度逐项验收，浅色与深色各执行一次：

1. **800px**：新建主窗口，确认侧栏为纯图标；悬停七项导航和三个快捷动作，核对提示与当前设置。进入设置，确认快捷键/两个滑块单列、目录可编辑且文件夹按钮可点；进入翻译和按键映射，确认表单纵向堆叠。监控指标与三个图表各单列。上下滚动到底，确认保存条始终可用且不挡内容。
2. **1100px**：未手动覆盖侧栏时展开；设置快捷键严格 2×2、双滑块并列；监控指标两列、CPU/GPU 与内存图并列，网络图占整行。日志搜索、级别和操作按钮在换行后仍可点击，消息列无横向挤出。
3. **1440px**：设置与翻译内容居中且不超过 960px；监控四项指标一行、三个图表并列。修改自定义字体和长目录/术语，确认文本可读、输入和保存按钮均未裁切。
4. 在 839/840、1199/1200px 两侧缩放；点击 SidebarToggleButton 后再次缩放，确认手动选择被保留。切换任一导航后再进入，确认状态保留且没有 render 触发历史/剪贴板重复刷新。
5. 设置任意表单项，观察未保存 Tag / 保存与放弃启用；放弃后值恢复、保存禁用；保存后切走重进或重启确认落盘。选 MP4，质量滑块禁用且提示仅 WebP 生效；切回 WebP 后可调。确认恢复默认仍先弹确认并保留热键冲突反馈。
6. 改动一个未保存热键和自定义字体，再用侧栏循环主题；确认主题即保存、其他草稿保留。点击预设字体确认选中态且即保存；不点底部保存重启确认外观保留。模拟配置目录不可写，确认主题/预设字体失败通知且外观不变；跟随系统时切换 Windows 外观。
7. 日志分别测试空库、无筛选匹配、一键重置、读取错误后刷新；点击长消息，在底部查看并复制完整消息。产生新日志后确认所选详情保持同一条；滤掉或清空所选记录后详情消失。清空先取消再确认，导出文件核对内容。
8. 按键映射新增、编辑、冲突、开关、删除；检查 Kbd 与 Tag。保存中按钮加载且操作锁定；模拟持久化/应用失败，确认规则和全局开关回滚、编辑目标保留。UAC 授权、取消、失败各检查加载状态解除与错误反馈，刷新注册表失败不以旧成功状态遮蔽错误。
9. 翻译输入密钥确认默认掩码及显隐提示；连通测试中所有配置和术语操作不可改，按钮显示加载。术语新增/编辑/删除后不保存即重启应未落盘；放弃恢复保存值；保存后重进应保留。编辑一行后删前方行，确认仍编辑原目标；删除当前编辑行再保存，确认不会重新加入。只填写半条术语时底部保存应提示补全，测试失败后可重试。
10. 停留监控页或设置日志页，关闭主窗到托盘/最小化，确认不再取快照或重绘；恢复后看到最新 rev。结合调试器或计数确认消费者暂停，后台遥测与日志生产正常。额外在 125%/150% DPI 下重复宽度与黑白主题检查，检查字体回退、焦点环、Tooltip 和禁用态可读性。
