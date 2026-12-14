# Batch 1：P0 正确性止血与 UI 公共底座

范围：保留页面布局、系统标题栏与 `Assets`；未引入自绘 TitleBar、AllAssets、新依赖或新测试框架。未改动 Cargo.lock；ort / ort-sys 仍为 2.0.0-rc.12。

## 修改文件与关键修复

| 模块 | 文件 | 修改内容 |
|---|---|---|
| 公共底座 | `crates/app-ui/src/{layout,icons,hud_theme,lib}.rs` | 840/1200 逻辑像素断点；业务图标映射及默认嵌入资产回归测试；独立高对比深色 HUD token，供截图工具栏和录屏胶囊使用。已核对本地 gpui-kit-assets 0.13.0/default-icons.txt 的 106 项。 |
| 导航与轮询 | `crates/app-ui/src/main_shell.rs`、`pages/dashboard.rs`、`pages/settings.rs` | 惰性创建不再刷新已存在页面；History/Clipboard 仅显式切换时刷新；内容容器补 min_w_0；Dashboard/Settings 按页面激活状态跳过隐藏页数据拉取与重绘。日志仅激活日志页且 rev 变化时自动刷新。 |
| 设置 | `crates/app-ui/src/pages/settings.rs`、`services.rs`、`apps/dock-mapper/src/services_impl.rs` | 清空日志二次确认；读取错误可见且能手动刷新重试；主题/预设字体只提交该偏好，持久化成功后应用，失败保持原偏好与外观；不提交其他表单草稿。重置透传热键告警。 |
| Studio | `crates/app-ui/src/studio_shell.rs` | 动态读取保存目录；dirty 标签提供保存并关闭/放弃/取消；按 ID 保持活动文档；打开、已有路径保存、另存为和导入在后台执行；文件 busy 守卫；保存回调按标签 ID 刷新，保存中又有修改则保留标签；数值及效果参数错误可见。 |
| 截图 | `crates/app-ui/src/capture_shell.rs` | 复制/保存/贴图导出及写入移到后台，忙碌时阻止重复操作，错误通知并保留按钮重试；QR 复制失败不再声称成功；OCR/QR/翻译按请求代际丢弃过期结果，翻译提交也经过校验；UIA 单飞、60ms 节流、保留最新坐标；Esc 按结果层→工具→选区→窗口分层退出。 |
| 历史与剪贴板 | `crates/app-ui/src/pages/{history,clipboard}.rs` | 历史 OCR/QR 绑定记录 ID，切换记录后不覆写当前预览；图片读取、复制、贴图解码和 QR 在后台执行并反馈错误；单条历史删除确认；列表读取错误可见；剪贴板搜索 180ms 防抖，图片路径在加载批次解析，虚拟列表绘制不再查询路径。 |
| 按键映射 | `crates/app-ui/src/pages/key_mapper.rs`、`apps/dock-mapper/src/services_impl.rs` | 先持久化再应用运行态；应用失败恢复旧配置和运行态，恢复失败原因向 UI 透传；页面失败恢复规则/全局开关并保留编辑目标；刷新失败清除旧 status，防止遮蔽错误。 |
| 翻译 | `crates/app-ui/src/pages/translation.rs` | 密钥默认掩码且可显隐；术语增删只改本地草稿，由保存按钮统一提交；删除前方行重定位编辑目标；测试期间禁用配置修改，并校验结果所属配置，避免旧结果显示为新配置结果。 |
| 路由、录屏与浮窗 | `apps/dock-mapper/src/window_router.rs`、`crates/app-ui/src/record_capsule.rs`、`services.rs`、`crates/platform-win32/src/window_style.rs` | 托盘 request_quit 与主窗真正关闭汇入统一守卫：文件操作中拒绝退出，dirty 文档支持保存全部并退出/放弃/取消（保存失败或取消另存为则中止退出），有录屏会话先聚焦并提示完成或取消；重复录屏入口聚焦旧胶囊，不销毁会话；录制/收尾期间阻止系统关闭胶囊；暂停停止计时任务；截图采集和 Session 初始化后台化；订阅系统外观，仅 system 配置同步；浮窗超大时缩小并将尺寸应用到 HWND。托盘页面现有 request_quit 调用已复用，无需修改其菜单布局。 |

## 新增单测

- `layout::tests::boundaries`：840/1200 临界值。
- `icons::tests::business_icons_are_embedded_in_default_assets`：全部业务映射实际存在于默认 Assets。
- `studio_shell::tests::closing_earlier_tab_preserves_active_document`：关闭前方、后方、当前和最后标签后的活动文档身份。
- `translation::index_tests::deleting_glossary_row_preserves_edit_target`：删除前方/当前/后方行的编辑索引。
- `capture_shell::tests::new_selection_or_request_rejects_old_results`：新请求/选区取消后旧结果失效及计数回绕。
- `window_style::tests::oversized_popup_shrinks_to_work_area`：负坐标工作区、超大尺寸与极小工作区。

## 验证

- `cargo check --workspace --locked`：通过，无新增编译警告。
- `cargo test --workspace --locked`：通过，162 passed / 0 failed / 27 ignored。忽略项为既有 3 项模型测试与 24 项文档示例；新增 6 项测试全部通过。
- `cargo tree --locked --offline -p app-ui --depth 1`：直接依赖不含 figcraft-*。
- `cargo tree --locked --offline -p platform-win32 --prefix none`：不含 GPUI/FigCraft。
- 生产代码占位/静默吞错字面检查通过；未新增 todo!() / unimplemented!() / let _ = ...。
- Cargo.lock 无改动；ort / ort-sys 保持 2.0.0-rc.12。

项目为纯 Rust workspace，无 package.json，pnpm typecheck 不适用；未执行 pnpm build 或模型初始化测试。

## 人工验收（未做交互验证）

1. 在历史/剪贴板页操作后切走再进入，观察刷新；停留 Studio 时确认日志与 Dashboard 不持续拉取数据。清空日志先取消再确认，检查读取失败提示和重试。
2. 更换主题/预设字体，不按保存即重启，确认偏好已保存；模拟配置写入失败，确认外观不变。跟随系统时切换 Windows 深浅色，再选择固定主题确认不被系统覆盖。
3. Studio 建立三个有修改的标签，关闭当前标签前方的标签；检查当前文档不变。逐项验证保存并关闭、放弃、取消及另存为取消。异步保存期间切换标签，确认 dirty 归属；修改输出目录后再保存/导出。
4. 大选区分别复制/保存/贴图；失败后再点同一按钮重试。OCR/二维码/翻译期间按 Esc 或更换选区，确认旧结果不覆盖、不写入图层。连续悬停并检查 UIA 工作量；逐层按 Esc。
5. 历史对 A 执行 OCR/QR 后选 B，确认预览不串位；单条删除先取消再确认。剪贴板连续输入搜索，确认防抖及图片缩略图展示。
6. 模拟映射持久化失败，验证规则、开关及运行映射恢复；刷新 Scancode 状态失败时显示最新错误。测试翻译期间检查输入禁用、密钥显隐和术语草稿保存语义。
7. 录屏准备/录制/暂停/收尾各阶段再次触发录屏和托盘退出，确认现有会话保留、暂停不刷新计时、停止后正常保存。主窗关闭到托盘仍只隐藏；真正退出与托盘退出都检查 dirty 文档，并分别验证保存全部并退出、放弃、取消和保存失败保留工作台。
8. 在双屏不同 DPI、负坐标与小工作区打开 Quick Paste/托盘菜单，确认缩小后的窗口不溢出且可操作。
