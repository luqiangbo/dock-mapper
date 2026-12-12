> 最新状态：用户已取消 ≥80% 来源审计要求，默认后端已改为 Craft。本文是阶段历史记录，当前行为以 readme.md 和 docs/craft-backend-default.md 为准。

# Craft 拖动事务接入记录

## 实现与实际入口

`dock-mapper-capture-engine::interaction::Interaction<T>` 已由默认截图的 `AnnotationStack` 使用，不需要额外命令行参数。已有截图窗口继续承担 UI、OCR、输出和其余工具，新事务只替换标注编辑事务及对象拖动预览的实现；不是把旧窗口重新命名成 Craft 后端。

来源是 FigCraft 固定提交 `49f67aea67f2126983fb59cdf5a4783621e7ba9e` 的 [engine/src/session/undo.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/src/session/undo.rs)，保留 begin、从起点预览、成功提交与取消恢复的状态转换。为适配现有文档，改成通用类型；去掉多文档、协作、组件、命令与样式规范化连接。这个本地适配不能把整文件自动计入四项目复用分子。

## 行为

- begin 只在首次调用时取得起点快照；重入不会更换起点。
- 每次 preview 克隆起点再修改；失败不替换当前内容，重复相同结果不增加修订号。
- 对象移动、缩放使用该预览；缺失对象返回可见错误，保留上一次有效内容。
- commit 只在内容变化时交出一个 undo 起点并清理 redo；无变化不写历史。
- cancel 恢复起点，不消耗 redo；改变过内容时更新渲染修订，防止预览缓存仍显示拖动后内容。
- 现有 Escape、右键、失焦等取消入口继续调用同一 finish_edit(false)，新建截图建立新事务状态。

矩形裁剪手势仍由现有 selection_gesture 管理，文本 IME 仍是现有适配；不能把它们写成已经迁入 FigCraft 文档内核。快照底图不进入标注事务，现有历史数量上限 80 保持。

## 验证

新增回归先实际失败：取消已改变的拖动后 revision 未增加。随后接入新事务，新增验证覆盖起点预览不累积、失败不修改当前预览、取消保留 redo、一次提交一次撤销、无变化不写历史。最终运行结果见本轮交付说明。

最终结果：`cargo check --workspace` 无警告通过（27.67 秒）；`cargo test --workspace -- --skip model` 通过，5 + 196 + 61 + 24 = **286 项，0 失败**，3 项模型测试过滤（编译/链接 1 分 18 秒）。新事务测试同时覆盖独立核心及默认截图 AnnotationStack 接入，不代表真实鼠标或 IME 验收。

**未做交互验证。** 最短人工路径：按默认启动命令运行 → 截图 → 画矩形 → 连续拖动/缩放 → Esc 取消 → 查看预览是否回原位 → 再次拖动并松手 → Ctrl+Z/Y 应各一次恢复 → Alt+Tab 取消拖动 → 关闭重进确认没有遗留状态。

## 默认切换边界

默认截图现在确实使用新 interaction 模块，但完整 FigCraft 文档/渲染后端没有切换。原先批准的切换条件仍是所有现有截图能力迁移并验收、有效生产代码来源比例达到 80%。当前尚不满足：完整模型、工具、文字/IME、OCR 画布、预览/导出统一及生产来源审计未完成。保持 Backend::Legacy 作为窗口路由默认值，不用改枚举名冒充迁移完成。
