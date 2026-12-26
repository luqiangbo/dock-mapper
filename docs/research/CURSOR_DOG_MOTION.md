# 光标小狗：四足运动与动作细节研究

研究日期：2026-12-26。范围：现有 Quaternius Shiba、纯 Rust 行为与骨骼计算、D3D11 / DirectComposition 呈现；不引入游戏引擎，不新增依赖，不购买资源，不复制第三方控制器。本文是联网核实的一手资料研究及本地源码/资源静态检查，**未做桌面交互验证，也未测得帧时间、足滑误差或动作观感**。

## 优先结论

1. 后腿先校准骨架语义和弯曲面，再调整动作幅度。本模型脚掌是独立分支，不能把命名上的 `UpperLeg / LowerLeg / IKLeg` 当成真实连续三关节链；固定世界方向的 pole 也不能代替绑定姿态的弯曲方向。
2. 追赶运动、步态相位、接触约束、动作过渡是四个独立问题。走路与奔跑需要按实际位移驱动 cadence，但 Walk / Gallop 接触节奏不同，不宜长时间直接混合未经对齐的两个片段。
3. 保留原生 Walk / Gallop 的四足协调，把身体起伏、转弯、制动做成小幅附加层；足底只在支撑期锁定，摆动期必须释放。IK 不是整段运动的替代品。
4. Sleep / Wake / Stretch / Tilt / Brake / Spin / Roll / Play 应分别有准备、主动作、保持或接触、恢复阶段；给整身套一个正弦或持续旋转会缺少重量转移。`PawBoth` 按用户要求移除，不能再保留滚轮入口、随机入口或预览项。
5. 优先用闭式阻尼处理速度、朝向和姿态残差；帧循环应等可呈现时机后采样最新输入。提高 nominal FPS 并不能证明已经消除队列延迟或桌面位置与姿态不同步。

## 1. 已核对的资源与当前实现

作者官网将 Ultimate Animated Animal Pack 标为 CC0，提供 glTF 等格式。这是模型来源与授权依据，不代表每只动物具备所有拟议动作。[Quaternius 原始资源页](https://quaternius.com/packs/ultimateanimatedanimals.html)

本地 `resources/cat-cursor/shiba/ShibaInu.gltf` 的 `animations[].name` 实际为：`Attack`、`Death`、`Eating`、`Gallop`、`Gallop_Jump`、`Idle`、`Idle_2`、`Idle_2_HeadLow`、`Idle_HitReact1`、`Idle_HitReact2`、`Jump_ToIdle`、`Walk`。共有 46 根蒙皮骨骼，见同目录 README。

| 行为 | 可复用的原生内容 | 需要本项目补做的内容 |
| --- | --- | --- |
| Walk / Run | Walk / Gallop | 速度匹配、起停、转向、接触修正 |
| Idle / Tilt | Idle 系列基础姿态 | 有意图的注视、歪头保持和恢复 |
| Sit / LieDown / Sleep | 只能借用 Idle 或 HeadLow 作基础 | 坐卧轮廓、落地接触、呼吸、闭眼能力核查 |
| Wake / Stretch | 无同名片段 | 分阶段原创关键姿态和安全打断 |
| Brake / Spin / Roll | 无同名片段 | 制动支撑、踏步转圈、侧躺翻滚及恢复 |
| Play | Eating 有低头动作 | 球的接近、观察、推球接触及回弹反应 |

静态检查时，`model.rs::target` 将 Play 映射为 Eating，把睡眠等行为建在 Idle 系列之上；Spin 是身体持续 yaw，Roll 是身体持续滚转，若干细节共用正弦包络。这些是当前代码事实，不能据此认定画面一定自然或一定错误。

后腿资源拓扑：

```text
AnimalArmature [47]
├─ Body [37] → Back [32] → … → BackLeg.L [23]
│                                └─ BackUpperLeg.L [22] → BackLowerLeg.L [21]
├─ IKBackLeg.L [39] → [38]
└─ IKBackLeg.R [43] → [42]
右腿：BackLeg.R [27] → BackUpperLeg.R [26] → BackLowerLeg.R [25]
```

省略号表示中间父节点；索引为当前内置 glTF 的零起始 node 索引。IKBackLeg 不属于 BackLowerLeg 后代。后腿有额外的 BackLeg 段，**不应凭名称认定 Upper 的原点就是髋、Lower 的原点就是膝**。具体解剖语义应结合绑定矩阵、原生动画、骨骼线和蒙皮权重确认。

## 2. 社区成熟做法：先运动，再步态，再约束

ozz 的 motion blending 示例将播放速度、混合权重及运动同步一起处理，并单独提供角速度；其普通 blending 示例则区分状态过渡与多动画权重混合。这里值得借鉴的是数据流，不需要接入 ozz 或照搬示例代码。[ozz motion blending](https://guillaumeblanc.github.io/ozz-animation/samples/motion_blend/)、[ozz animation blending](https://guillaumeblanc.github.io/ozz-animation/samples/blend/)

建议本项目的顺序：输入目标 → 期望速度 → 阻尼后的实际速度与位置 → 按位移推进步态 → 原生片段采样/混合 → 身体与头尾附加层 → 足底约束 → GPU 蒙皮。所有桌面位置、朝向、球和姿态来自同一更新时刻的快照。

### 2.1 距离决定节奏，速度决定权重

以下是**本项目待实测设计建议**，不是外部文档给定的柴犬参数：

- 定义狗的屏幕身体长度为 `B` DIP，速度用 `B/s`，避免大小改变后仍固定像素阈值。
- 通过原片段一个周期的支撑脚模型空间后移量估计标称步幅 `S`，再换算到屏幕地面平面；推进相位 `Δphase = 实际地面位移 / S`。不能用鼠标位移或期望速度冒充已经走出的距离。
- 先以 Walk `0.6–2.2 B/s`、Gallop `2.8–5 B/s` 为调参窗口，保留约 `0.3–0.5 B/s` 的进入/退出滞回；以原动画自然 cadence 为准，不应为了追上鼠标把原动画加速数倍。
- 播放倍率初始限制在 `0.75–1.35`，超出后调整移动速度、步幅或步态；不要让脚频无限增长。
- 最后一小段追赶允许完成当前支撑交换；停止时冻结在可信的支撑相位，或过渡到专门的停步姿态，避免速度归零但腿继续空跑。

Unity 官方强调混合片段应在归一化时间的相应时刻拥有相应脚部接触。Epic 的同步标记允许按接触标记间的相对时间同步，且只使用各片段共有的标记。[Unity Blend Trees](https://docs.unity.cn/6000.2/Documentation/Manual/class-BlendTree.html)、[Epic Sync Groups](https://dev.epicgames.com/documentation/unreal-engine/animation-sync-groups-in-unreal-engine)

对于四足，先为四只脚各建立 touchdown / toe-off 区间，检查 Walk 与 Gallop 的原始接触顺序；不能套用双足左右脚 `0 / 0.5` 的示例。两个片段没有兼容支撑结构时，优先在相近支撑姿态进行约 `0.12–0.22s` 短过渡，保留主导片段节奏；只有确认 marker 对应后再做连续混合。这里的时间是建议起点。

### 2.2 追赶与转弯

建议先对目标速度限幅、再平滑速度，由速度积分位置。期望速度可取 `min(vmax, sqrt(2*a_stop*剩余距离))`，让减速距离与速度有关；停止半径建议 `0.12–0.25B`，恢复追赶半径略大。目标快速反向时先减速和转向，禁止整身保持奔跑速度横向滑行。以上为控制器设计建议。

转向使用最短角差，单独保存角速度；头先看目标，胸部和骨盆依次跟随。初始可限 `180–300°/s`；大于约 `80–110°` 的转角应降低前进速度，以踏步转向完成。转弯附加侧倾从 `3–7°` 试起，内外侧步幅可差 `5–12%`，不要改动原生腿链的大幅关节运动。这些都需要固定相机四方向回放验证。

## 3. 半衰期阻尼与惯性化

Orange Duck 推导了随 `dt` 变化的闭式阻尼、临界弹簧及姿态切换残差衰减。临界阻尼避免额外振荡；惯性化在切换时保存位置与速度差，再将残差衰减，而不是每帧从刚更新的目标重新开始普通插值。其弹簧 `halflife` 是便于调参的约定，不保证每半衰期位置误差严格减半。[Spring Roll Call：含 Critical Spring / Inertialization 章节](https://theorangeduck.com/page/spring-roll-call)

可自行实现的一阶闭式阻尼为 `α = 1 - exp(-ln(2)*dt/h)`、`x += α*(goal-x)`；它适合权重或噪声过滤，**不保存速度连续性**。位置/速度需要二阶状态时，用临界弹簧的解析解。不要把一阶公式和二阶弹簧的 half-life 标定混在一起。

建议起点：速度 `h=0.10–0.16s`，朝向 `0.07–0.12s`，头部注视 `0.05–0.10s`，身体高度 `0.12–0.20s`；全部是待实测的独立参数。误把阻尼串联在鼠标、目标、速度、位置四层上，会积累明显迟滞。

姿态惯性化应以最终输出 pose 的当前位置与速度为起点；连续打断时保留尚未衰减的残差，避免重复从旧片段或 bind pose 起跳。平移用向量；旋转用最短弧四元数差的旋转向量及角速度，统一四元数半球，避免逐分量插值四元数。速度传播是动画系统本身的一部分。[Orange Duck：Propagating Velocities](https://theorangeduck.com/page/propagating-velocities-through-animation-systems)

Epic 官方将 inertialization 作为后处理，切换后无需继续采样旧动画，并提醒旧动画通知随之停止；因此接触事件、球推击和恢复阶段不能依赖已经停采样的旧片段。[Epic Animation Blend Nodes](https://dev.epicgames.com/documentation/en-us/unreal-engine/animation-blueprint-blend-nodes-in-unreal-engine)

如果实现成本有限，先保留明确时长的局部姿态 crossfade，但切换起点必须是**当前已混合的输出姿态**，且不能重置行走相位。把“平滑”准确写成姿态淡化，不能将其称为已实现惯性化。

## 4. 后腿与 two-bone IK

ozz 明确：两骨 IK 处理同一层级中的三个关节；pole 决定弯曲平面，中关节局部旋转轴决定弯曲方向，soften 缓解接近伸直时的跳变。求解通常放在采样与混合之后，回写局部旋转并重算全局矩阵。[ozz IK 文档](https://guillaumeblanc.github.io/ozz-animation/documentation/ik/)

对当前 Shiba 建议分两步：

1. 原生动画路径保留作者腿部动作。程序修正路径先在当前采样姿态计算 upper、lower、独立脚掌的模型空间矩阵；保存 `lower.inverse() * foot`，把脚掌当作 lower 的**虚拟末端**。求解后以同一相对关系或明确的接触目标回写独立脚掌。独立脚必须继续保留其 scale / rotation 语义，不能只改位置留下蒙皮拉伸。
2. 不论选择哪两段求解，先绘制完整 BackLeg / Upper / Lower / Foot 链检查狗的膝与跗关节。保留 BackLeg 的原生运动，不能把多段趾行后肢当作人腿强压成单一前后膝。若两骨近似在大幅坐卧时达不到目标，应减小身体位移或补做上游关节姿态，不应拉长骨骼。

pole 的项目建议：从原生或参考姿态的三点计算 `axis=normalize(foot-hip)`，将 `knee-hip` 投影到垂直于 axis 的平面得到弯曲方向；左右腿分别标定，之后随骨盆朝向转换。接近共线时使用上一次有效方向或参考方向，避免归一化零向量；每帧允许的 pole 变化应连续。不能用一个固定 `+Z/-Z` 假定所有动作都相同。

长度保护建议使用相对骨长 epsilon：可达范围 `[abs(a-b)+ε, a+b-ε]`，`ε` 初始为总长的 `0.5–1%`；从最大伸长的 `90–95%` 开始柔化。目标不可达时限制身体下压、减小 IK 权重或进入恢复；不要默默强求不可达姿态。阈值属于调参建议。

ozz 官方 foot IK 示例还明确说明它**不是完整 foot planting 实现**，必须额外考虑支撑期权重、不可达目标及更大身体高度差。其源码先修正腿，再将脚底对齐地面，同时保留原动画脚部前进方向。[ozz foot IK 边界](https://guillaumeblanc.github.io/ozz-animation/samples/foot_ik/)、[ozz 原始 foot IK 示例](https://github.com/guillaumeblanc/ozz-animation/blob/master/samples/foot_ik/sample_foot_ik.cc)

因此本项目的 planting 建议是：支撑开始记录屏幕地面上的锁定点；在每帧最新根变换下逆变换为模型目标；toe-off 前渐退权重，摆动期权重为零。初始用 `40–80ms` 权重渐变；仅修正小范围脚滑，超过腿长约 `10–15%` 就释放/重落脚。Spin 需要轮换支撑脚，Roll 需要完全释放脚底约束。

## 5. 有阶段的原创动作设计

Godot 的官方 AnimationTree 将状态、过渡条件、同步与结束切换显式建模。这一原则可在 Rust 的枚举、阶段计时器与姿态关键帧中实现，无需接入 Godot。[Godot AnimationTree](https://docs.godotengine.org/en/stable/tutorials/animation/animation_tree.html)

下面均为**本项目原创动作方案和起始时间建议**；它们不是原模型已具备的动画，也没有完成观感实测。阶段时间用秒；不同关节使用错峰包络，关键姿态之间用有切线的插值或 `smoothstep`，不让全身共享一个正弦。

| 动作 | 建议阶段 | 接触、身体与细节 |
| --- | --- | --- |
| Sleep | 降头 `0.3` → 身体落稳 `0.5` → 呼吸循环 `3–4.5` | 前爪承重后身体下沉；胸部细微呼吸，尾巴安静；当前材质/骨架若无眼睑，明确没有闭眼动画，不用头低冒充闭眼 |
| Wake | 头/耳响应 `0.15` → 抬胸 `0.25` → 后腿撑起 `0.3` → 稳定 `0.15` | 从实际睡姿起；远目标可压缩恢复，但不能直接切成奔跑；头先于身体看目标 |
| Stretch | 前爪前探 `0.25` → 胸下压髋抬高 `0.45` → 保持 `0.4–0.7` → 收回 `0.35` | 前爪稳定，后腿保留弯曲；背部、颈部、尾巴错峰，不靠夸张拉长身体 |
| Tilt | 注视 `0.12` → 单侧歪头 `0.2` → 保持 `0.4–0.8` → 回正 `0.25` | 颈链分摊约 `10–18°`，耳尾微动；避免每半周期左右自动摇摆 |
| Brake | 降速预备 `0.1` → 支撑吸收 `0.15–0.25` → 回稳 `0.2` | 根速度、胸部前倾、前爪落点协调；速度低时减幅，不能在已经静止后补一段滑行动画 |
| Spin | 低姿预备 `0.15` → 踏步转圈 `0.8–1.2` → 减速回正 `0.2` | 四腿交替抬放，头可领先，尾巴滞后；旋转与踏步 phase 同步，禁止四爪锁死后旋转躯干 |
| Roll | 收腿蹲低 `0.2` → 侧躺 `0.25` → 翻身 `0.45–0.65` → 侧躺收势 `0.2` → 站回 `0.3` | 围绕身体接触高度转动，地面高度从体型/姿态估算；腿收腹，耳尾延迟；避免身体绕原点旋转穿地 |
| Play | 接近球 → 停步观察 `0.2` → 低头或单爪试探 `0.25` → 推击 `0.1` → 回弹观察 `0.3` | 仅在接触时施球冲量，接触点对齐口鼻/单爪；球在远处时先走过去，Eating 只能提供低头基础 |

打断策略也是动作的一部分：Tilt 可随时转入追赶；Stretch 先撤销下压并释放接触；Roll 至少先恢复至腹部朝下的可站姿，再追赶；预览手动切换也从当前输出姿态开始。重复触发不应每帧重置准备阶段。冷却、输入优先级、可取消阶段应存在于行为层，不藏进骨骼函数。

`PawBoth` 明确移除：动作枚举与 ALL、名称/标签、预览、随机选择、滚轮映射、测试与文档统一清理；滚轮可以请求 Roll 或单爪动作，但不应留下“双爪”的可达隐式入口。

## 6. D3D11 / DirectComposition 稳定节拍

DXGI 官方建议创建带 frame-latency waitable 标记的交换链，在**开始渲染前**等待可呈现时机，再使用最新数据绘制；默认 latency 1 延迟较低，只有 CPU/GPU 并行不足时才考虑 2。等待包括首帧，句柄有明确释放要求。[DXGI 低延迟说明](https://learn.microsoft.com/en-us/windows/uwp/gaming/reduce-latency-with-dxgi-1-3-swap-chains)、[GetFrameLatencyWaitableObject](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nf-dxgi1_3-idxgiswapchain2-getframelatencywaitableobject)

DirectComposition 是异步执行；`Commit` 提交批次，不是“已呈现在屏幕”的证明。等待上次 commit 完成也不等同于整个帧循环已经与显示器同步。[DirectComposition 架构](https://learn.microsoft.com/en-us/windows/win32/directcomp/architecture-and-components)、[WaitForCommitCompletion](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-waitforcommitcompletion)

项目建议：

- 统一渲染线程持有 D3D immediate context 与呈现资源；每次只取最新鼠标目标，不排队补画过期帧。
- 使用单调时钟的真实 `dt`；行为积分如需限制大步长，可分为少量子步，动画时间仍依据真实时刻，不能把每帧硬编码成 `1/60`。暂停恢复应重置时间基线，避免一次跳进睡眠或把狗积分出屏。
- waitable 唤醒后再读取最新输入 → 更新位置和 pose → 同批设置窗口位置/合成属性 → GPU 绘制/呈现。窗口位置取整与 shader 内局部偏移分工固定，避免身体移动和骨骼采样来自不同 tick。
- 不在 GPUI 主线程阻塞等待；若线程还负责 Win32 消息，等待应能同时响应停止、重建和窗口消息。无可见窗口或暂停时不持续提交无效帧。
- 两个 buffer、latency 1 可作起点；透明 composition swapchain 的 alpha / swap effect / waitable 组合必须核对项目锁定 Windows API 绑定并在真机测试。微软普通窗口推荐中的 opaque alpha 模式不能直接套到透明宠物。

官方 flip model 文档说明了 buffer、等待与显示路径的性能取舍，但不保证透明桌面窗口一定走 Independent Flip。不能把独立翻转的“一帧”宣传成当前 DirectComposition 宠物窗口已经达到的延迟。[DXGI Flip Model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model)

## 7. 最短验证路径与完成边界

**本次研究只完成资料核查和文档，不包含生产代码修复或交互实测。** 无需为了文档运行全量构建。后续实现遵守用户指定的快速验证边界，不触发 `pnpm build`、模型初始化重型测试或格式检查命令。

建议后续按以下顺序验收：

1. 骨骼诊断：分别播放未修改的 Walk / Gallop，叠加完整后腿链与脚底目标，在四朝向、停止和转向时观察；然后逐项启用附加层/IK，定位异常来源。
2. 跟随：同样大小下慢移、突然移远、快速反向、画圆、近处抖动、跨 DPI；狗应先转向/制动，脚步随实际行进，停止后无持续踏步和滑行。
3. 动作：逐个预览 Sleep / Wake / Stretch / Tilt / Brake / Spin / Roll / Play；0.25 倍速看接触、收腿、恢复，再正常速度确认节奏。每个阶段触发远目标，观察能否安全恢复并继续追赶。
4. 调度：记录单调时间戳的 input/update/render/present CPU 耗时与间隔分位数，并观察 60/120/144Hz、跨屏、窗口隐藏和恢复。CPU Present 返回间隔只能用于定位，不能代替屏幕实际呈现时间或输入到显示延迟测量。
5. 再次进入：预览切换、暂停、栏目离开、重新打开、截图暂停恢复、设备失效后重建不应残留窗口或锁在动作中；关键失败必须反馈。

软件单测可以证明角差、阻尼、相位推进、IK 有限值、不可达处理、阶段转移与打断规则；GPU 静态小样可以证明特定采样帧。两者均不能证明桌面跟随“真实”“不卡顿”，这两项必须保留为人工交互结论。

## 8. 原始 glTF 的步态数值采样

补充研究直接读取内置原件，没有下载或修改模型。复现脚本：`target/dog-research/sample_gait.py`；完整结果：`target/dog-research/gait-contacts.json`。两者位于生成产物目录，不属于生产代码。脚本只使用 Python 3.12 标准库，解析 data URI buffer、bufferView offset/stride、accessor、LINEAR 平移/缩放与四元数 slerp，再按父链组合 TRS；不忽略父节点旋转。

文件 SHA256：`3236979b94a840eb72d9ce091b1361da327a96f5ce068e666680297480f30f6b`。每段动画输出 32 个等间隔相位的四足完整 world XYZ；接触分析用 512 个相位。Walk 时长 `1.0666667223s`，Gallop 时长 `0.5666666627s`。首尾四足位置最大误差分别约 `1.49e-7` 和 `0` glTF units，支持循环采样。

**这里的 world 指 glTF 场景坐标，未应用本项目屏幕缩放或相机；以下距离全是 glTF units。** 四个被测对象是 `IKFrontLeg.L/R` 与 `IKBackLeg.L/R` 的节点原点，不是蒙皮脚趾或脚底最低顶点。低点只是几何接触代理；没有原作者触地事件，不能把它当作已经验证的 touchdown。实际脚底受脚掌旋转与蒙皮影响。

接触阈值定义为 `minY + 5%*(maxY-minY)`。相位在 `[0,1)`；大于 1 的结束相位表示跨越循环接缝。`支撑后退量` 取该区间首末样本 Z 差的绝对值；`端点步幅` 为后退量除以区间周期占比。结束相位为第一个阈值外样本，数值精度约一个分析相位 `1/512`。

| Clip / 足 | Y 最低→最高 | 低位区间 phase | 支撑后退量 | 端点步幅/周期 | 区间 Z 对 phase 回归步幅/周期 |
| --- | --- | --- | --- | --- | --- |
| Walk 后 L | 0.20386→0.44409 | 0.82422→1.37891 | 1.70948 | 3.08188 | 3.94441 |
| Walk 后 R | 0.20386→0.44409 | 0.32422→0.87891 | 1.70948 | 3.08188 | 4.00832 |
| Walk 前 L | 0.21649→0.45182 | 0.98047→1.50586 | 1.02765 | 1.95598 | 2.51516 |
| Walk 前 R | 0.21383→0.45901 | 0.52734→1.03516 | 1.02492 | 2.01830 | 2.40368 |
| Gallop 后 L | 0.13961→0.84645 | 0.60156→0.67969 | 0.43263 | 5.53771 | 5.72625 |
| Gallop 后 R | 0.13997→0.84686 | 0.71875→0.79883 | 0.44297 | 5.53169 | 5.71256 |
| Gallop 前 L | 0.22489→0.58416 | 0.99023→1.30078 | 0.79196 | 2.55020 | 2.78123 |
| Gallop 前 R | 0.19054→0.75155 | 0.17578→0.47266 | 1.18201 | 3.98149 | 4.20193 |

同一支撑窗口内 Z 后移也不是匀速，所以端点步幅和线性回归步幅不同。回归步幅取 `-slope(Z, phase)`，使加入匀速根运动后的该足残余位移均方误差尽量小；它不是原片段宣告的移动距离。前后腿对应值差异明显，证明不能仅靠一个固定 stride 同时消除本片段所有足滑。

再把低位阈值改为 10% / 20%，并允许每足独立 Z 截距、全体共用根速度，求最小二乘的折中步幅：

| Clip | 5% 阈值 | 10% 阈值 | 20% 阈值 |
| --- | --- | --- | --- |
| Walk | 3.29946 | 3.17967 | 3.00603 |
| Gallop | 3.48312 | 4.00428 | 3.61181 |

上述共同根速度的目标是最小化所有低位样本的 `Z + stride*unwrapped_phase - 每足截距` 残差。长窗口和相位方差大的窗口权重自然更大。Gallop 后足在 5% 阈值下窗口仅约 8% 周期；改成 10% 后，后 L 为 `0.46094→0.70898`，后 R 为 `0.57813→0.82617`，回归步幅约 `5.47`。其窗口变化较大，**不适合将 5% 最低点窗口直接作为完整后足 stance**。

给控制器的可执行起点：

- **Walk 先取约 `3.2 units/cycle`，Gallop 先取约 `4.0 units/cycle`**，由实际地面位移除以投影缩放后的每周期步幅推进相位；这是基于低位轨迹的折中标定，不能宣称无足滑。原片段正常倍率下分别约 `3.0 units/s` 和 `7.06 units/s`。
- 不要拿 `maxZ-minZ` 当完整周期的根步幅；它只表示脚的前后摆幅。也不要将 Gallop 后足 `5.5` 的窄窗口估计独自套给四足。
- Walk 的四足低位区间可作接触权重的初始候选，边界处淡入淡出；Gallop 先用 10% 窗口做候选并观察脚底实际位置。接触事件必须经骨骼/蒙皮慢放确认，后脚低位的世界 Y 较低不代表已穿地。
- 在折中步幅上叠加有限幅的 world-space planted-foot 修正；不能为强行补偿前后足轨迹差异而让整条腿拉长、锁死摆动脚或任意增加 IK 行程。若残差过大，应减小权重并重新落脚。
- 世界 Z 在本原件中是主要前后方向；落到屏幕时需使用当前相机地面投影以及模型缩放，不能直接将 units 当 DIP。每改变模型缩放或相机俯角，都要重新检查屏幕位移到地面位移的换算。

本次数值采样验证了数据读取、轨迹与几何代理，没有做真实脚底接触标注、运行时 IK、屏幕跟随或视觉足滑验证。JSON 保留 32 点曲线与 5% / 10% / 20% 阈值敏感性，避免把研究估计固化成无依据常数。

