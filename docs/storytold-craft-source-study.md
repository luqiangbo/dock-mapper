# Storytold Craft 四项目源码学习与拆分建议

研究日期：2026-12-12。范围仅 `storytold/photocraft`、`vectorcraft`、`figcraft`、`lightcraft`；此前项目不作为本报告新增学习依据。本次只写研究文档，以下重构全部**待实现**。

## 证据范围与阅读深度

通过 GitHub REST API 查询默认分支提交，再对固定 SHA 调用递归 Git tree（四份 `truncated=false`），从 `raw.githubusercontent.com` 读取正文。读取四份根 Cargo manifest、候选 crate manifest、关键实现正文；重点逐段核对手势事务、吸附优先级、历史保留、缓存代际与资源预算。没有全仓审计、没有 clone/编译上游、没有启动上游 UI、没有下载模型。目录树完整不代表所有源码已经阅读。

| 项目 | 本次固定提交 | 实际重点读取 |
|---|---|---|
| photocraft | [`a72d0250da6987b716238d6b8c31840e520e84de`](https://github.com/storytold/photocraft/commit/a72d0250da6987b716238d6b8c31840e520e84de) | [crates/algo/src/selection.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/algo/src/selection.rs)、[crates/algo/src/pixelate.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/algo/src/pixelate.rs)、[crates/engine-core/src/session/history.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/engine-core/src/session/history.rs) |
| vectorcraft | [`3f4b8713c7837bac301ddff3ea7f26b9b114778c`](https://github.com/storytold/vectorcraft/commit/3f4b8713c7837bac301ddff3ea7f26b9b114778c) | [crates/tools/src/guides/snap.rs](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/crates/tools/src/guides/snap.rs)、[crates/engine/src/history.rs](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/crates/engine/src/history.rs) |
| figcraft | [`49f67aea67f2126983fb59cdf5a4783621e7ba9e`](https://github.com/storytold/figcraft/commit/49f67aea67f2126983fb59cdf5a4783621e7ba9e) | [crates/engine/src/session/undo.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/src/session/undo.rs)、[crates/engine/src/canvas/snap.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/src/canvas/snap.rs) |
| lightcraft | [`bb23c0d718c786d538b6de440dfb9464b9977c8e`](https://github.com/storytold/lightcraft/commit/bb23c0d718c786d538b6de440dfb9464b9977c8e) | [crates/preview/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/lib.rs)、[crates/preview/src/lru.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/lru.rs)、[crates/preview/src/pool.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/pool.rs)、[crates/pipeline/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/pipeline/src/lib.rs)、[crates/develop/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/develop/src/lib.rs) |

## 先确定本地边界

本地只读核对了 `windows/capture_editor/mod.rs` 的 `CommunityCaptureView` 事件入口、`session.rs` 的 `down/moved/up/cancel/lost_focus` 等接口与已有测试名称，以及 `annotations.rs`、`history_preview.rs` 的结构。现有 `capture_editor` 是可选社区原型，仍有外部绘图引擎边界；不能把“上游做过”写成“本地已经具备”。

建议将后续学习成果收敛成 DockMapper 自己的三层：core 持有可序列化文档、事务、几何与像素操作；GPUI 只转输入、绘制 transient overlay、显示状态；Win32 继续负责截图入口、无焦点贴图、HUD 与生命周期。不要复制四套 egui 工作台、菜单、侧栏、窗口系统，也不要为了复用算法替换 GPUI/Win32。现阶段不调整现有依赖或默认入口。

## FigCraft：优先学习手势事务

[crates/engine/src/session/undo.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/src/session/undo.rs) 中：

- `begin_interaction(label)` 先处理待定点击/文本预览，检查只读与预览状态，再保存文档和选择快照。
- `preview_with` 每次从手势起点快照克隆后计算；只有闭包成功才替换当前文档；相同结果直接返回，避免无意义 revision/重绘。
- `commit_interaction_in` 仅在文档实际改变时记录一个历史步骤；`cancel_interaction` 恢复文档与选择。`grouped`/checkpoint 范围还涉及多文档、事件、计时器，截图编辑首期无需照搬。

可落地拆分：本地定义 `EditTransaction { before, draft, selection_before }` 与 `begin/preview/commit/cancel`，让裁剪、移动、缩放、文字框调整使用同一生命周期；错误返回给 GPUI 状态栏；失焦、Escape、鼠标捕获丢失均调用取消。输入坐标先统一到物理图像空间，一次手势只入栈一次。不要机械复制 FigCraft 的 `Session`。

[crates/engine/src/canvas/snap.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/src/canvas/snap.rs) 的 `Targets::gather` 排除移动对象并在手势开始收集候选；`snap_move/snap_rect` 输出位移与 `Guide`，旋转父坐标通过 `space: Affine` 处理。可学习“几何结果与辅助线分开返回”，首期仅做平面截图坐标。

独立复用成本：事务逻辑本身可用本地 `Arc` 快照/现有模型重写，新增运行依赖可为零；直接依赖 [crates/engine/Cargo.toml](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/engine/Cargo.toml) 会连带 doc、collab、layout、text、render、format、SVG/PDF、plugin 等，远超截图需求。该判断是 manifest 静态分析，未实测二进制体积。

## VectorCraft：工具状态与吸附

[crates/tools/src/guides/snap.rs](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/crates/tools/src/guides/snap.rs) 的 `PointSnap::for_op` 区分 Drawing/Moving/Scaling；`snap_from` 先处理像素或网格，再处理智能辅助线候选，输出 `(Point, Vec<Overlay>)`。候选可在拖动开始时收集，避免每帧扫描整份文档；`hold_on_path` 用路径最近点作为抓手，避免鼠标按下点偏离轮廓造成吸附错位。后者依赖路径几何，截图矩形首期无需引入曲线求交与切线/垂线计算。

[crates/engine/src/history.rs](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/crates/engine/src/history.rs) 的 `HistoryEntry` 用 `Arc<Document>`/`Arc<Selection>` 共享状态，保留 `bytes/next_bytes` 估算双向历史的独占内存；`kept` 丢弃文档 lookup cache，防止每条历史重复持有查询表。可学习历史预算和派生缓存不入历史，但不能把“估算 bytes”当成进程实际内存。

本地适配：从裁剪边、已有标注包围盒收集边缘/中心线；将屏幕像素阈值换算为图像空间阈值；拖动返回修正后的几何与 GPUI 辅助线，导出不得把辅助线烘焙进图片。Shift 约束、网格与对象吸附的优先级应固定并测试。Win32 贴图保留原有交互，不引入其 UI。

独立复用成本：小型 `SnapTargets/SnapResult` 可使用本地几何类型实现；整 [crates/tools/Cargo.toml](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/crates/tools/Cargo.toml) 依赖 craft-geom、doc、brush、effects、text、pathops、kurbo 与 serde，不能当独立轻量 crate 直接接入。根 manifest 声明 Rust 1.100，当前是否存在可用工具链没有核验，不得为学习擅自升级本地 Rust。

## LightCraft：缓存、排队与非破坏性渲染

[crates/preview/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/lib.rs) 的 `PreviewCache::get_at/put_memory_at/put_at` 用 generation 检查读写；`clear` 增代，`retire` 永久撤销旧 cache 的读写权，防止清空或重开后旧后台任务把内容放回。`put_deferred_at` 将磁盘写入移到后台并限制待写字节；写失败仍可保留内存图。DockMapper 应向用户区分“预览可见”与“保存成功”，不能以缓存成功替代持久化成功。

[crates/preview/src/pool.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/pool.rs) 的 `JobPool::submit/reprioritize/try_recv/shutdown` 以 slot 替换尚未执行的旧任务，优先可见项，并在 `Done.key` 保留任务身份；**替换排队任务不等于取消正在执行的计算**。本地历史预览/OCR 展示可用 request generation 拒绝过时结果，不能仅凭窗口仍存在就写回。

[crates/preview/src/lru.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/src/lru.rs) 的 `Lru::insert` 按成本淘汰，但刻意保留最后一个条目，即使它超过预算；`set_budget` 本身不立刻淘汰。本地如需要硬内存上限，必须额外拒绝超大图片并触发清退，不能直接承诺这是硬上限。

[crates/develop/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/develop/src/lib.rs) 将 `DevelopSettings` 作为纯可序列化参数；[crates/pipeline/src/lib.rs](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/pipeline/src/lib.rs) 的 `render_cached`/`StageCache` 按阶段复用，`RenderRequest` 区分尺寸/质量/输出空间。可学习“原图不可变 + 参数/标注序列 + 统一导出”以及参数变更仅失效相关阶段。这里的输入是 scene-linear Rec.2020、输出编码到显示空间，不可直接把截图 BGRA8 当其线性输入。

独立复用成本：`lru.rs` 的生产代码仅标准库，`pool.rs` 的生产代码也仅标准库，适合在授权与测试确认后按文件级抽取；整个 [crates/preview/Cargo.toml](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/preview/Cargo.toml) 仍依赖 raster、siphasher 与 craft-image-codecs；[crates/pipeline/Cargo.toml](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/crates/pipeline/Cargo.toml) 还引入 raw/inpaint/多项色彩与显影依赖，不适合作为截图首期依赖。缓存记录不能代替 core 的 PNG/SQLite 历史事实。

## PhotoCraft：选区覆盖率与撤销损伤区域

[crates/algo/src/selection.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/algo/src/selection.rs) 用区域内行优先 `f32` coverage mask 表达选区；`SelectionMode` 支持 Replace/Add/Subtract/Intersect，`wand_region_on` 等返回有边界的区域，`polygon`/`feather` 提供套索与羽化入口。适合后续局部模糊、局部马赛克、异形裁剪的共同蒙版，而非为每种工具另存一份像素副本。

[crates/algo/src/pixelate.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/algo/src/pixelate.rs) 是 Color Halftone/Crystallize/Facet/Fragment/Mezzotint/Pointillize 艺术滤镜：布局锚定参考区域原点、随机数以文档坐标哈希，避免切块改变结果。**这不是可直接替代隐私遮挡的矩形马赛克实现**。可借鉴坐标稳定性；隐私遮挡需要独立确认导出已真实覆盖敏感像素。

[crates/engine-core/src/session/history.rs](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/engine-core/src/session/history.rs) 的 `undo_step/redo_step` 在 active job 存在时拒绝历史移动，恢复文档后计算 `step_damage`，并区分 revision 与 saved_revision。适合本地避免后台导出读取半更新状态、撤销只失效受影响区域；首期不引入其通道/图层可见性历史的全部语义。

独立复用成本：[crates/algo/Cargo.toml](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/crates/algo/Cargo.toml) 虽然不依赖 egui，却依赖内部 geom/color/raster、craft imaging/develop/metadata、rayon/rustfft 等。对当前 BGRA8 截图，先定义本地 `CoverageMask { rect, stride, data }` 并验证边界，再选择是否移植单个纯几何/蒙版算法；不要整 crate 导入。

## 依赖与许可边界

四仓根 Cargo 均声明 `MIT OR Apache-2.0`（[photocraft manifest](https://github.com/storytold/photocraft/blob/a72d0250da6987b716238d6b8c31840e520e84de/Cargo.toml), [vectorcraft manifest](https://github.com/storytold/vectorcraft/blob/3f4b8713c7837bac301ddff3ea7f26b9b114778c/Cargo.toml), [figcraft manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/Cargo.toml), [lightcraft manifest](https://github.com/storytold/lightcraft/blob/bb23c0d718c786d538b6de440dfb9464b9977c8e/Cargo.toml)）；GitHub 元数据只返回 Apache-2.0，不能以 API 标签覆盖 manifest 的双许可声明。实际拷贝代码前需保留对应文件版权/许可并核对仓库许可文件及第三方部分；本次没有拷贝上游实现。

四仓 manifests 均有固定 rev 的 `storytold/craft-libs` 外部 Git 依赖，部分还 patch egui/winit；这里仅报告四仓源码中可见的依赖事实，**没有继续研究 craft-libs、egui fork 或其他项目**。因此“无 UI 依赖”不等于“无外部依赖”，也不代表能够离线独立编译。根 manifest 的 Rust 声明为 PhotoCraft/FigCraft/LightCraft 1.95、VectorCraft 1.100；未核对这些声明对应的发布工具链，也未做 MSRV 验证。

## 分阶段重构与可观察验收（全部待实现）

| 顺序 | 改动边界 | 用户可观察完成条件 | 失败与再次进入 |
|---|---|---|---|
| 1 FigCraft 事务 | 统一本地编辑 session；已有下游引擎只作为适配边界，不新增旧项目学习 | 入口打开截图；连续拖动仅生成一条撤销；撤销/重做恢复几何和选择；无变化拖动无历史 | Escape/失焦回滚；预览错误保留原图并提示；重开新会话无遗留 draft |
| 2 VectorCraft 吸附 | 本地候选与瞬态辅助线；首期矩形/中心/边缘 | 不同缩放和 100%/150% DPI 下视觉阈值一致；移动/缩放采用明确优先级；导出不含辅助线 | 空候选正常自由移动；取消不留辅助线；再次拖动重新收集候选 |
| 3 LightCraft 缓存 | 历史预览 request key、代际、成本预算与有界队列 | 快速切换只展示最终选中项；大图加载有状态；关闭重开不被旧任务覆盖；导出取当前文档修订 | 解码/保存失败可见且可重试；清缓存后旧任务不能回填；超预算有明确降级 |
| 4 PhotoCraft 选区 | 统一 coverage mask，再接局部像素工具 | 套索与加/减/交选区可撤销；缩放只改变视图；预览/复制/保存使用同一蒙版与操作序列 | 空选区/越界/超大分配可控；取消不损坏原图；重新进入不继承旧蒙版 |

以 README 的 C1 交互事务 → C2 吸附 → C3 缓存 → C4 选区 → C5 统一导出为主顺序；表内四项对应四个学习来源，C5 将不可变原图、当前修订、蒙版与标注序列汇入同一复制/保存/贴图输出路径，验收需比较同一修订的预览与导出像素，并对保存失败提供重试反馈。上述顺序只表示建议实施顺序。不要以原型现有测试名称推断这些验收已经通过。后续代码修改按仓库要求运行 `cargo check --workspace` 与 `cargo test --workspace -- --skip model`，不触发构建应用包或模型初始化。纯文档研究此次未运行静态检查/单元测试，也没有新增运行依赖。

**未做交互验证。** 后续最短 Windows 11 真机验收：截取含文字图片 → 拖动/取消/撤销重做 → 在不同 DPI 屏幕上吸附与缩放 → 快速切换历史并关闭重开 → 局部遮挡后复制/保存并核对实际像素。只有真实执行并记录结果后才能标为通过。
