# Batch 3：历史/剪贴板高频数据页与三浮窗体验与样式重构

日期：2026-12-13。范围：`pages/history.rs`、`pages/clipboard.rs`、`quick_paste_popup.rs`、`tray_menu_popup.rs`、`record_capsule.rs`，以及配套的 `icons.rs`、`hud_theme.rs`、`services.rs`、`window_router.rs`、`platform-win32`（`quick_paste.rs`、`tray.rs`）。
严格保持系统标题栏、默认 106 项 `Assets` 与 `Cargo.lock`（`ort` / `ort-sys` 仍锁定 `2.0.0-rc.12`）；未引入新第三方依赖、`TitleBar`、`AllAssets`、FFmpeg 或全屏透明录屏窗；`studio_shell.rs` 与 `capture_shell.rs` 零改动。

---

## 修改文件与组件清单

| 模块 | 文件 | 修改内容与使用组件 |
|---|---|---|
| 图标与 HUD 主题 | `crates/app-ui/src/{icons,hud_theme}.rs` | 新增 `Star`/`StarFill`/`Stop`/`Back`/`DragHandle`/`Grid`/`List`/`Pin`/`Qr`/`FolderOpen`/`Quit`/`Retry` 映射（全部来自默认 `default-icons.txt` 并经 `Assets` 回归测试覆盖）；在 `hud_theme.rs` 增加显式高对比深色 HUD token 与 `ButtonCustomVariant` 构造函数（`button_variant`/`active_button_variant`/`ghost_button_variant`/`danger_button_variant`）。 |
| 路由与平台支撑 | `crates/app-ui/src/services.rs`、`apps/dock-mapper/src/window_router.rs`、`crates/platform-win32/src/{clipboard/quick_paste,tray}.rs` | `HostRouter` 增加 `trigger_quick_paste_from_tray` 与 `notify_user(UserNoticeLevel, String)`；`QuickPaste` 增加 `target_hwnd()` / `has_target()`；`tray.rs` 增加非阻塞 `show_balloon` 托盘提示兜底；`WindowRouter` 实现托盘来源目标窗口回溯、可见通知/托盘提示闭环、托盘菜单动态尺寸及录屏胶囊目标屏定位。 |
| 截图历史页 | `crates/app-ui/src/pages/history.rs` | 接入 `page_header`；筛选与视图切换改用 `TabBar::segmented()`；`Medium`/`Expanded` 改用 `h_resizable` + `resizable_panel`（可拖拽分割 + 自适应 1–4 列网格），`Compact`（`< 840px`）切换单栏下钻视图并带「返回列表」按钮；详情区采用 `GroupBox`、`Tag`、`Separator`、`Empty`（区分空库与筛选无匹配 + 重置筛选）；补齐复制/保存/贴图/OCR/二维码/去工作台/收藏/删除图标与 `Tooltip`；支持搜索框失焦时的方向键、`Ctrl+C`、`Delete`、`Ctrl+F` 与 `Esc`。保留 Batch 1 异步读取/复制/贴图/OCR/QR ID 绑定与删除确认。 |
| 剪贴板页 | `crates/app-ui/src/pages/clipboard.rs` | 接入 `page_header` 与 `TabBar::segmented()` 分类筛选；补齐单条删除 `open_alert_dialog` 二次确认；达到 `300` 条上限时在头部展示 `Tag::warning("仅显示最近 300 条")`；列表条目统一采用主题语义表面、`Tag`、图标与 `Tooltip`；空态改用 `Empty`（区分空库与筛选无匹配 + 一键重置）；补齐 `.min_w_0()` 窄屏换行与 `↑`/`↓`/`Enter`/`Ctrl+C`/`Delete`/`Ctrl+F` 键盘交互。保留 180ms 防抖与路径预解析。 |
| Quick Paste 浮窗 | `crates/app-ui/src/quick_paste_popup.rs`、`window_router.rs` | 搜索改为 `120ms` 防抖 + 后台线程查询 + 请求代际 `query_gen` 防旧结果覆写，查询失败可见并支持重试；图片路径在加载批次预解析并移出虚拟列表回调；基于 `InputState::is_composing()` 实现 IME 组合态安全放行；清除手写 `secondary` 选中态，改用主题列表选中语义、`Tag`、`Empty`、底部 `Kbd` 提示条与 80 条上限徽章；顶部增加 `WindowControlArea::Drag` 拖拽条；修复托盘菜单唤起时的目标 HWND 记录，回贴失败或句柄失效经 `notify_user` 可见反馈。 |
| 托盘菜单浮窗 | `crates/app-ui/src/tray_menu_popup.rs`、`window_router.rs` | 全量补齐 `icons.rs` 图标、`Separator::horizontal()` 与来自当前设置的真实快捷键 `Kbd`（空绑定不显示）；补齐 `↑`/`↓`/`Enter`/`Esc` 键盘导航并保留失焦自动关闭；取消 `212×258` 写死尺寸，按条目数/分割线/字体缩放动态计算逻辑尺寸，容器加 `overflow_y_scrollbar()` 兜底；保留统一 `request_quit` 退出守卫。 |
| 录屏控制胶囊 | `crates/app-ui/src/record_capsule.rs`、`window_router.rs` | 全量切换为 `hud_theme.rs` 显式深色 HUD 配色与 `ButtonCustomVariant`，彻底隔绝浅/深全局主题冲突；增加独立 `WindowControlArea::Drag` 拖拽把手；等宽计时数字、`Starting`/`Finalizing` `Spinner` 忙碌态、全量图标与 `Tooltip`、`Esc`/`Space` 快捷键；目录创建与录屏启动移至后台线程；完成/失败态悬浮展示完整信息并同步推送通知，失败提供「重试」，完成提供「定位」与「复制路径」；窗口按选区所在显示器工作区避开选区内部定位并经 `clamp_popup_rect` 钳制。 |

---

## 本地 API 核对与关键实现说明

本批代码编写前均核对了本机锁定源码（`C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` 下 `gpui-component-0.13.0`、`gpui-base-0.13.0`、`gpui-pre-0.3.16`、`gpui-kit-assets-0.13.0`）：

1. **IME 组合态检测**：`InputState` 为 `gpui_base::input::InputBaseState<InputMode>` 别名，直接暴露 `pub fn is_composing(&self) -> bool { self.ime_marked_range.is_some() }`。`QuickPastePopup::on_key_down` 与 `InputEvent::PressEnter` 均先检查 `is_composing()`，组合态下放行 `↑`/`↓`/`Enter`/`Esc`，避免中文拼写选词时误触粘贴或关闭。
2. **深色 HUD 与浅/深全局主题隔离**：核实 `gpui-component-0.13.0/src/button/button.rs` 中 `ButtonCustomVariant` 以 `colors.color.mix_oklab(cx.theme().transparent, 0.2)` 渲染常态、`hover`/`active`/`foreground`/`hover_foreground` 原样着色，因此在 `hud_theme.rs` 中全部显式指定不依赖全局浅/深主题前背景的配色，且避免在 HUD 中使用依赖 `theme().muted_foreground` 的禁用态，保证浅色全局主题下录屏胶囊始终高对比清晰。
3. **目标显示器工作区定位**：`compute_record_capsule_rect` 以 `monitor + crop` 的物理像素矩形与 `monitor_work_area_at(crop_center)` 计算胶囊位置，按「选区下方居中 → 上方居中 → 右侧外 → 左侧外 → 工作区顶部居中」顺序避开选区内部，再经 `clamp_popup_rect` 钳制并兼容高 DPI、负坐标副屏与极小工作区。
4. **托盘唤起 Quick Paste 目标窗口与闭环反馈**：`WindowRouter::open_tray_menu_popup` 在弹出托盘菜单前即捕获并缓存原业务前台 HWND（`tray_origin_target`）；从托盘菜单点击「快捷粘贴」时通过 `trigger_quick_paste_from_tray` 复用该目标窗口，避免误记录托盘浮窗本身。回贴返回 `Ok(false)` 或 `Err` 时通过 `RouterCommand::NotifyUser` 写入运行日志，主窗可见时推送 `Notification::warning/error`，主窗隐藏时经 `platform_win32::tray::show_balloon` 展示非阻塞托盘提示。

---

## 新增单测与验证结果

### 新增单测（+8 项，`app-ui` 合计 22 项全部通过）
- `pages::history::tests::grid_columns_adapt_to_available_width`：验证历史页网格列数随可用宽度在 1–4 列间自适应。
- `quick_paste_popup::tests::ime_composing_allows_navigation_and_submit_keys_through`：验证 IME 组合态下 `up`/`down`/`enter`/`escape` 全部放行，非组合态正常拦截。
- `quick_paste_popup::tests::query_generation_rejects_stale_results`：验证后台查询代际校验丢弃过期结果。
- `tray_menu_popup::tests::tray_menu_dynamic_height_scales_with_items_and_font_scale`：验证托盘菜单动态宽高随条目数与字体缩放增长。
- `tray_menu_popup::tests::tray_menu_keyboard_nav_wraps_both_directions`：验证托盘菜单 `↑`/`↓` 循环导航与空列表保护。
- `record_capsule::tests::capsule_positions_below_crop_when_space_allows`：验证录屏胶囊优先定位在选区下方居中。
- `record_capsule::tests::capsule_flips_above_crop_on_secondary_negative_monitor_near_bottom`：验证负坐标副屏贴底选区自动翻转到选区上方。
- `record_capsule::tests::capsule_clamps_to_tiny_work_area_on_high_dpi`：验证高 DPI 极小工作区下胶囊严格钳制在工作区内。
- 扩展 `icons::tests::business_icons_are_embedded_in_default_assets`，覆盖全部 12 项新增业务图标。

### 门禁验证
- `cargo check --workspace --locked`：通过，0 错误、0 新增编译警告。
- `cargo test --workspace --locked`：通过，**172 passed / 0 failed / 27 ignored**（忽略项为既有 3 项 OCR 模型测试与 24 项文档示例）。
- `cargo tree --locked --offline -p app-ui --depth 1`：确认 `app-ui` 直接依赖不含 `figcraft-*`。
- `cargo tree --locked --offline -p platform-win32 --prefix none`：确认 `platform-win32` 不含 `gpui` 与 `figcraft`。
- `git status --short` / `git diff --check`：确认 `studio_shell.rs`、`capture_shell.rs`、`Cargo.toml`、`Cargo.lock` 均无改动，无空白格式错误。

---

## 人工验收路径（未做桌面交互实测）

请在浅色与深色两种全局主题、100% 与 125%/150% DPI 下逐项验收：

1. **历史页响应式与键盘**：
   - 在 `1440px` / `1000px` 拖动 `h_resizable` 分割条，观察网格列数自适应且无横向溢出；缩窄至 `< 840px` 验证自动切换单栏列表，点击记录进入详情并点击「返回列表」或按 `Esc` 返回。
   - 搜索框未聚焦时按方向键、`Ctrl+C` 复制、`Delete` 触发删除确认弹窗、`Ctrl+F` 聚焦搜索框；测试空筛选结果的一键「重置筛选」与「保存」副本功能；切换记录验证 OCR/二维码结果不串位。
2. **剪贴板页**：
   - 验证分段分类筛选、搜索 180ms 防抖、单条删除先取消再确认；当记录达到 300 条时检查顶部「仅显示最近 300 条」`Tag`；验证窄屏下顶栏换行与 `↑`/`↓`/`Enter`/`Ctrl+C`/`Delete`/`Ctrl+F`。
3. **Quick Paste 浮窗**：
   - 使用中文输入法拼写搜索，验证拼写/选词期间按 `↑`/`↓`/`Enter`/`Esc` 不误触粘贴或关闭浮窗；通过顶部拖拽条拖动浮窗不干扰输入。
   - 在记事本/编辑器聚焦时右键托盘打开托盘菜单并点击「快捷粘贴」，选中一条后确认粘贴回到原编辑器而非失败；模拟目标窗口关闭后再选条目，确认主窗通知或隐藏态托盘气泡给出可见提示。
4. **托盘菜单浮窗**：
   - 核对每项图标、分割线与当前设置中的真实快捷键 `Kbd`（清空某快捷键后确认对应项不显示）；使用 `↑`/`↓`/`Enter`/`Esc` 操作菜单；在大字体或小工作区下确认可垂直滚动触达底部「退出 DockMapper」，且退出走未保存/录屏统一守卫。
5. **录屏控制胶囊**：
   - 在全局浅色主题下启动区域录屏，确认深色 HUD 胶囊内所有文字、图标、MP4/WebP 选中态对比清晰；拖动左侧把手不误触按钮。
   - 在主屏与负坐标副屏的上方/底部分别框选录屏区域，确认胶囊避开选区内部并贴近选区下方/上方居中。
   - 测试准备态 `Esc` 取消、录制态 `Space` 暂停/继续、停止保存期间 `Spinner` 展示；保存完成后点击「定位」打开资源管理器选中文件、「复制路径」；模拟只读目录触发失败后悬停查看完整错误并点击「重试」。
