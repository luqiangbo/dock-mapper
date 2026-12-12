# 三项目源码对照与迁移证据

> 2026-12-10，补充于初版路线图之后。本文是源码研究记录，不是已运行的功能验收。入口见 [总计划](screenshot-project-learning-roadmap.md)。

实施补记（同日，V1-01）：重新核对工作区 `screenshot_overlay.rs` blob `cbf1e582e220fef0dafbc32fc2c6e19df1feffde`，D1 的重复边界换算与 2px/4px 差异仍存在。现已由 `SelectionRect::image_rect` / `ImageSelectionRect` 收敛几何，保留导出 2px、区域采集 4px 的既有准入规则；PX 角标也使用边界差值。下表 D1 保留为研究时事实，不能当作修改后的实时状态。实现与消费者核对见 [V1-01 记录](screenshot-learning-v1.md#7-v1-01-实施记录2026-12-10)，自动化结果见 [验证记录](screenshot-learning-validation.md#7-v1-01-实施验证2026-12-10)；未做交互验证。未引入或复制第三方源码、资源和依赖。

## 1. 证据等级与基线

V1 整体实施补记（2026-12-11）：重新核对当前工作区后补 V1-02～05。确认并修复了失焦清理短路、标注取消没有恢复、逻辑坐标阈值替代物理框比较、历史错误只记日志、贴图入队即关闭浮层，以及文字/序号盖过后续矢量对象的层序差异。当前截图路径使用一次性创建回执、会话代次与窗口实例匹配，回执未接收则释放窗口；V2 未确认窗口不进入恢复清单。旧 D2/D3 等条目继续保留研究语境，修改后的实际决策和验证界限见 [V1 整体记录](screenshot-learning-v1.md#8-v1-整体实施记录2026-12-11)。未做真实交互或竞品运行对比，没有复制第三方代码或引入新依赖。

V2 实施补记（2026-12-10）：重新核对 Native 贴图基线 `8dfde5c0d8f92b1d65a8740bdcc995cdb2ccd97a` 与设置页 `99de34cd92fba26c474aa3cea2238905b3562be0` 后，已修补 D4～D7 对应的 ID、实际工作区、持久化及组状态接缝，另修退出写空恢复清单及恢复中逐张覆盖清单。下表继续保留研究时事实，修改后的字段、语义、验证结果和 V1-04 依赖边界见 [V2 实施记录](screenshot-learning-v2.md#6-v2-实施记录2026-12-10)。没有引入上游代码/模型或新依赖；未做交互验收。

V3 实施补记（2026-12-12）：再次核对 D8/D9 及全部 OCR 消费者，已分离无装饰的原图/合成输入，将服务全局最新取消改为按来源 FIFO 有限队列，并修历史预览回写早于归属检查、贴图旧 HWND 回调和翻译执行时重读配置的接缝。既有预处理、模型冷却和 Markdown 转换保留。下表继续保留调研时事实；实现决定及兼容影响见 [V3 实施记录](screenshot-learning-v3.md#6-v3-实施记录2026-12-12)，本轮实际命令证据见 [验证记录](screenshot-learning-validation.md#10-v3-实施验证2026-12-12)。没有升级模型或引入依赖，未做交互验收。

V4 实施补记（2026-12-12）：重查 D10～D13，原问题仍存在，已迁移到分类长图会话及一次片段合成、串行假源可注入采集器、按capacity的预算和共享帧/逐帧编码、冻结FPS/活动时间线、取消及后台join；另修区域GDI失败时DC清理、控制条可能覆盖选区和主输出/历史部分成功。旧Option/GIF签名保留兼容适配，无实时调用方继续使用旧调度。下表保留调研事实；见 [V4实施记录](screenshot-learning-v4.md#7-v4-实施记录2026-12-12) 与 [实际验证](screenshot-learning-validation.md#11-v4-实施验证2026-12-12)。仅合成夹具与假源，不升级模型/新增依赖，不把静态预算写成已测内存峰值；未做交互验收。

V5/V6实施补记（2026-12-12）：重新核对原生贴图及GPUI标注已有能力，实施受限只读GDI桌面区域会话、基础静态白板，再按用户追加要求接入V3离线OCR的核对后复制流程。Core单槽/版本与纯模型夹具不代表真实Windows后端支持矩阵已验收；独立窗口采集、节点画布和跨设备立项仍未实施。官方API核查链接、范围、真实未测项及兼容性见[V5/V6记录](screenshot-learning-v5-v6.md#6-v5-实施记录2026-12-12)，实际命令见[验证记录](screenshot-learning-validation.md#12-v5v6-实施验证2026-12-12)。无新增依赖、模型、Node或网络服务。

- **源码已核对**：实际读过指定文件/符号；证明该实现或调用存在，不证明界面可用、性能或所有边界都正确。
- **方案推导**：根据源码和本项目约束提出的实现方式；须由实现者用实验和测试确认。
- **未验证**：尚未执行本地程序、上游二进制、Windows 采集实验和 UI 交互；本文没有“竞品运行对比通过”或“迁移实现通过”的结论。

上游使用固定提交，资料必须通过下表链接回查，不能用后来变化的默认分支替代：

| 项目 | 固定提交 | 范围 |
| --- | --- | --- |
| Snow Shot | `f858661266da0153eb93bcace7c08295f0a354c8` | 事务、吸附、定向采集、录制时钟等源码；没有执行其 Qt/GPUI 编辑器 |
| SnowAir | `85eb0868a492ccbf667ec1cc116fd59e71ea3a0c` | 长截图匹配、采集控制、贴图和架构；未公开的 Ling 实现不在核验范围 |
| Otter | `270ddbf8e2d7fb53fd0f47bdefec1d9e3c6e0b6d` | 选区手势、拼接会话/合成、字节预算和相关测试源码；没有执行 Loom 或投射 |

DockMapper 是 HEAD `064065d06` 加未提交迁移工作区。为避免后续把旧观察套到新代码，本次读取时的 Git blob 如下（可用 `git hash-object <路径>` 重新核对；这是文件内容身份，不是提交）：

| 文件，路径均相对仓库根 | blob |
| --- | --- |
| `crates/dock-mapper-gpui/src/windows/screenshot_overlay.rs` | `cbf1e582e220fef0dafbc32fc2c6e19df1feffde` |
| `crates/dock-mapper-gpui/src/windows/region_capture.rs` | `87fbc03eb4f79ef32fe3bdacc11a4db75f44be93` |
| `crates/dock-mapper-native-win/src/native_pin.rs` | `8dfde5c0d8f92b1d65a8740bdcc995cdb2ccd97a` |
| `crates/dock-mapper-core/src/screenshot/stitch.rs` | `091f8505dc403686838e7d0d7da6aa0286986f77` |
| `crates/dock-mapper-core/src/screenshot/gif_recorder.rs` | `f7fc7af0424a1df9cf462321e7c9c05494f330ef` |
| `crates/dock-mapper-core/src/ocr.rs` | `a788285e8c3658b7ef46758a81387556cf7060a0` |
| `crates/dock-mapper-core/src/history.rs` | `b395fc74586b6ce8b5e3487d6daeafb7dc24c55d` |

## 2. 从上游实际学什么

| 编号与源码 | 源码已核对的事实 | 如何用于 DockMapper；不能据此推出什么 |
| --- | --- | --- |
| S1 Snow Shot [transaction.rs](https://github.com/mg-chao/snow-shot/blob/f858661266da0153eb93bcace7c08295f0a354c8/snow_draw_engine_qt/crates/snow-draw-engine-document/src/transaction.rs) | `Operation` 显式区分插入、更新数据/元信息、移除、恢复及重排；恢复保留 paint index，`Transaction` 聚合多项操作 | 学习一次用户动作的修改边界和层序恢复。现有 AnnotationStack 足够时先保留；此文件本身不能证明完整撤销原子性，不能因此整体移植编辑器 |
| S5 Snow Shot [history.rs](https://github.com/mg-chao/snow-shot/blob/f858661266da0153eb93bcace7c08295f0a354c8/snow_draw_engine_qt/crates/snow-draw-engine/src/history.rs) | `HistoryEntry` 保存 undo/redo 事务及对应同步快照，`HistoryStore::push_committed` 可合并连续操作并清除重做分支，`validate_session` 检查重放往返一致性 | 补充 S1 的历史链路，学习手势级历史和完整性检查；不能证明与 DockMapper 草稿格式兼容，首批不迁入其历史序列化 |
| S2 Snow Shot [snap.rs](https://github.com/mg-chao/snow-shot/blob/f858661266da0153eb93bcace7c08295f0a354c8/snow_draw_engine_qt/crates/snow-draw-engine-core/src/snap.rs) | 区分 None/Object/Grid，持续配置与修饰键生效策略分离；`SnapGuide` 表达参考线 | 把纯几何判断和 GPUI 绘制分开；保留本项目键位。这是对象吸附，不能当作系统窗口/UIA 选区检测已实现 |
| S3 Snow Shot [target_screenshot.rs](https://github.com/mg-chao/snow-shot/blob/f858661266da0153eb93bcace7c08295f0a354c8/snow-crates/crates/snow-capture-c/src/target_screenshot.rs) | `plan` 检查请求版本与结构大小，显示器和窗口目标二选一，并允许 raster 准入回调 | 学习目标和容量检查；DockMapper 内部 Rust 调用无需加 C ABI。这不证明本项目可以直接得到被遮挡窗口内容 |
| S4 Snow Shot [recording.rs](https://github.com/mg-chao/snow-shot/blob/f858661266da0153eb93bcace7c08295f0a354c8/snow-crates/crates/snow-audio-recorder/src/recording.rs) | 音轨配置区分 enabled/required；录制配置带取消、采样和缓冲深度；start/pause/resume/stop_at 配合时钟 | 学习暂停与停止的时间语义，作为 V4 GIF 时间线和未来音频研究材料；未核验视频同步质量，不列为直接依赖 |
| A1 SnowAir [LongMatch.h](https://github.com/CM-idea/SnowAir/blob/85eb0868a492ccbf667ec1cc116fd59e71ea3a0c/Native/Src/Win/LongMatch.h) | `FrameProfile` 按行抽样，`Step` 含 shift、静态首尾、置信与越界；`Stitched` 区分 accepted/grew/sawMotion/tooLong | 优先学会返回“为何没增长”；再评估固定栏和重复纹理消歧。匹配思想不等于适合所有页面的算法保证 |
| A2 SnowAir [CapLong.cpp](https://github.com/CM-idea/SnowAir/blob/85eb0868a492ccbf667ec1cc116fd59e71ea3a0c/Native/Src/Win/CapLong.cpp) | 对无运动和无帧使用不同判断；源码首帧尝试多个后端并检查尺寸/近黑帧，包含采集遮罩的后端差异处理 | 把“到达底部”“采集失败”“滚动太快”分开；后端选择、屏蔽自有窗口先做本机实验。其阈值和黑帧判据不能照搬，合法黑色画面不能一概拒绝 |
| A3 SnowAir [WinPin.cpp](https://github.com/CM-idea/SnowAir/blob/85eb0868a492ccbf667ec1cc116fd59e71ea3a0c/Native/Src/Win/WinPin.cpp) | 窗口集合拥有贴图对象，临时隐藏为会话态；恢复键组合历史 ID 与创建时间，按历史重新读图 | 学习稳定身份、窗口实例和恢复去重的区别；不能仅据此声称跨重启位置/透明度已完整持久化 |
| O1 Otter [capture_drag_gesture.rs](https://github.com/aiaimimi0920/Otter/blob/270ddbf8e2d7fb53fd0f47bdefec1d9e3c6e0b6d/native/otter-core/src/capture_drag_gesture.rs) | `Gesture` 分开保存 anchor、corner、raw、pointer，移动受限时更新各自语义；方向键使用带符号半开边界，有四象限与边界手势测试 | 学习夹边后释放空格不跳动、负坐标及逐像素测试；参数和快捷键按本项目实际行为定义 |
| O2 Otter [long_capture_session.rs](https://github.com/aiaimimi0920/Otter/blob/270ddbf8e2d7fb53fd0f47bdefec1d9e3c6e0b6d/native/otter-core/src/long_capture_session.rs) | 区分 Duplicate、Rejected、Added；append 在检查后提交状态；compose 借用会话；有固定边界确认和输出容量准入 | 学习失败不破坏已接受结果，给 V4 建立明确状态。横向/空间拼接复杂度较高，首批仍限向下竖向 |
| O3 Otter [long_capture_compose.rs](https://github.com/aiaimimi0920/Otter/blob/270ddbf8e2d7fb53fd0f47bdefec1d9e3c6e0b6d/native/otter-core/src/long_capture_compose.rs) | 先规划片段及输出尺寸，再准入和分配，按片段拷贝并检查取消 | 学习在完成时合成，降低每轮重建整张长图的成本；必须把输入帧存储一起算入预算 |
| O4 Otter [byte_budget.rs](https://github.com/aiaimimi0920/Otter/blob/270ddbf8e2d7fb53fd0f47bdefec1d9e3c6e0b6d/native/otter-core/src/byte_budget.rs) | `Budget` 原子准入，`Lease` 跟随所有权释放；失败申请保持计数；测试涵盖并发和增长 | 学习“分配前检查、最后拥有者释放”的规则。初期可以用更小的会话预算实现，不要求迁入整个跨线程预算系统 |

上游结构依赖不同：Snow Shot 绘制包依赖多个内部 model/document/interaction 包；SnowAir 长截图直接耦合 Ling、遮罩、贴图和工具条。迁移单位应为行为契约、算法边界与测试场景。Otter 的 Rust 模块也依赖自身像素容器、预算、运行时与 Loom，不能据后缀 `.rs` 就判定可直接拷贝。

## 3. 本项目具体接缝与风险

下面是研究中确认的代码特征与风险推导；未做真机复现，不把推导写成用户已遇到的故障。实施前若 blob 已变化，应重新核查。

| 编号 | 当前源码与事实 | 风险及对应任务 |
| --- | --- | --- |
| D1 | [浮层](../crates/dock-mapper-gpui/src/windows/screenshot_overlay.rs) `physical_selection_rect` 最小边 4，`export_selection_rgba` 最小边 2；均各自换算、取整 | 极小框在输出与启动录制时可得到不同结果。V1-01 收敛统一裁剪契约，阈值按旧版和明确产品规则决定 |
| D2 | 同文件已有 output_busy、保存取消保留编辑、复制失败提示、历史 best-effort；不是从零缺失 | 应补一致性与失败反馈，不重写已存在的闭环。V1-03 区分主动作成功和历史失败 |
| D3 | [native_pin](../crates/dock-mapper-native-win/src/native_pin.rs) `pin_png_bytes → send_cmd` 只入队，命令通知结果未反馈创建方；窗口创建发生在另一线程 | 当前返回成功并非窗口创建确认；V1-04 增加异步完成事件或回复，并验证调用方的关闭时机 |
| D4 | 同文件 NEXT_PIN_ID 从 1 起；恢复保留旧 ID，当前恢复循环未更新生成器；组成员使用该 ID | 有恢复后新图重名的风险，需复现。V2-01 选择跨重启唯一 ID 并保留旧成员关系 |
| D5 | `restore_persisted_pins` 将 x/y 夹到固定数值范围，而非实际显示器工作区 | 数值合法不等于用户能看到；V2-02 用当前显示器工作区及窗口尺寸恢复可操作位置 |
| D6 | `persist_open_pins` 保存 base_rgba、位置、scale、opacity、locked、thumbnail；写入错误多数忽略；visible/passthrough 未写 manifest | 必须明确重启恢复范围，旋转/翻转是否需要恢复也要决定。V2-03 先做字段兼容表，不把内存全量状态当作已落盘 |
| D7 | 分组页面已有显示/隐藏/关闭、恢复交互入口；原生菜单已接 `assign_pin`；列表读取失败处可降级空集合 | 不应重复创建分组模块；V2-04 验证实际接线，区分读取失败与没有分组 |
| D8 | 浮层已有 OCR/翻译本地 generation，Core `OcrService::recognize_input` 每请求更新服务级 generation，worker 比较同一代次 | 本地丢弃旧回调不能解决多个入口互相取消。V3-02 明确全局串行/来源隔离策略，取消一个贴图不能误伤其他任务 |
| D9 | 浮层 `action_ocr` 使用 `export_selection_rgba`，其包含译文、标注及输出装饰；PNG 编码失败有直接 return 分支 | 输入内容、OCR 块坐标与装饰偏移需要明确定义；V3-01 区分原始裁剪、用户可见合成和最终装饰输出，V3-03 补具体失败反馈 |
| D10 | [stitch](../crates/dock-mapper-core/src/screenshot/stitch.rs) 单一 `Option` 混合重复、尺寸不合、弱匹配、长度上限，当前限制高 16,384；每次成功分配并复制累计长图 | V4-01 先分离结果，再扩展匹配。不能把 None 一律当作到达底部；固定栏支持也不能仅依赖注释 |
| D11 | [region_capture](../crates/dock-mapper-gpui/src/windows/region_capture.rs) 宽大于 720 会等比缩小、最多 300 帧；保存前 clone 全部帧；编码 [gif_recorder](../crates/dock-mapper-core/src/screenshot/gif_recorder.rs) 还有量化副本和输出缓存 | 宽度及帧数限制不是总字节预算，竖长区域尤其需要检查。V4-03 将字节、输入帧、编码临时内存一起限额 |
| D12 | 同录制窗口以当前 fps 生成整段 GIF 统一 delay；暂停时可改 fps；捕获周期还包含处理耗时 | 不同阶段可能回放时长失真。V4-04 冻结会话帧率或记录逐帧时戳；不能用 count/fps 当成测得的录制时长 |
| D13 | 采帧循环中采集错误被 `if let Ok` 跳过，线程启动 `.ok()`；Drop 置停止标志；编码任务未传入取消信号 | V4-02/05 补启动、持续断帧、关闭后编码的状态和资源收尾证据；置标志不等于线程已经退出 |
| D14 | [history](../crates/dock-mapper-core/src/history.rs) 已有临时目录、rename、索引失败回滚、草稿/base 和重启相关测试 | 保留已有存储协议，先核对旧记录。V1/V2 不应为本计划另建历史数据库或未经验证的 GC |

建议优先级：先处理可能导致错误成功或数据身份混乱的 D3/D4，再统一 D1/D9 的坐标与输入；扩展多入口前解决 D8 的取消归属；增强录制前解决 D10～D13 的反馈、容量和任务生命周期。D2/D7/D14 说明已有能力应保留，属于避免重复开发的依据。这是风险排序，不表示所有项已复现为产品缺陷。

## 4. 已做与待做的验证

本次做了固定源码阅读、调用链追踪、文件内容身份记录；另以轻量数学检查验证裁剪示例和内存估算（实际数值见 [验证设计](screenshot-learning-validation.md)）。没有修改产品代码，没有运行 Rust 构建/模型测试，没有运行上述三个产品。

仍需实现阶段完成：状态契约测试、故障注入、截图像素比较、Windows 混合 DPI、贴图重启、资源采样。后续各版文档明确实验的停止条件：实验不成立时应收缩能力或改方案，不能继续把未经证明的能力写成完成。
