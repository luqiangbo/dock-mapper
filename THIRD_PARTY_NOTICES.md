# 社区截图原型的第三方来源

## FigCraft P0 文档内核

来源 https://github.com/storytold/figcraft ，固定提交 `49f67aea67f2126983fb59cdf5a4783621e7ba9e`。
`third_party/figcraft-core/` 保留 geom/color/doc/text/pathops 五个 crate 原始文件，另抽取 render 中的 ts_path/to_rgba8 原函数；外围 workspace 与导入为本地裁剪适配。
原许可证：[MIT](third_party/figcraft-core/LICENSE-MIT)、[Apache-2.0](third_party/figcraft-core/LICENSE-APACHE)。
逐文件来源和哈希见该目录 `provenance.json`；具体边界见 `DOCKMAPPER-UPSTREAM.md`。
当前仅进入独立内核的编译与测试，尚未用于默认截图；不能把整个移入目录计为有效复用率。
共享字体依赖 craft-font-catalog 固定于 `craft-libs@6086036ba1adcaca4dc460da2810a870b02a837a`，按其上游声明分发，不计入四项目源码复用分子；未分发系统字体。
`crates/dock-mapper-capture-engine/src/interaction.rs` 另适配同一 FigCraft 提交的 `crates/engine/src/session/undo.rs`，保留起点快照预览/提交/取消模式，改为通用类型并移除多文档及协作连接；使用上述双许可，本地改写部分不自动计入原样复用。该模块已接入默认截图标注事务，详见 `docs/craft-drag-transactions.md`。

本文件记录 V0/V1 社区截图原型直接移入的源码；其他 Cargo 依赖的许可仍由其各自声明约束。

## Snow Draw Engine

- 来源：https://github.com/mg-chao/snow-shot
- 固定提交：`c2f142c6ce2acbec78ed20735743490fbaf1ac6a`
- 上游路径：`snow_draw_engine_qt/crates/`
- 本地路径：`third_party/snow-draw-engine/crates/`
- 范围：`core`、`document`、`interaction`、`model`、`editor`、`display`、`scene`、`engine` 八个 Rust crate。
- Copyright (C) 2026 mg-chao；Apache-2.0。
- 完整条款与版权声明：[LICENSE](third_party/snow-draw-engine/LICENSE)、[COPYRIGHT](third_party/snow-draw-engine/COPYRIGHT)。

八个 crate 的 210 个文件与固定提交逐一 SHA-256 对照一致。外围 workspace 去掉了 C ABI member 和 release profiles，详情见 [来源记录](third_party/snow-draw-engine/DOCKMAPPER-UPSTREAM.md)。没有移入 Qt 外壳、C ABI、应用资源或上游 GPUI fork。

另有独立文字缓冲模块来自同一提交的 `snow-draw-engine-gpui/src/text_buffer.rs`，该组件的 Cargo 包声明为 Apache-2.0。本地位于 `crates/dock-mapper-gpui/src/windows/capture_editor/text_buffer.rs`，保留原算法与测试，增加来源注释并调整格式。此模块适用上述 Apache-2.0 条款；未引入上游 GPUI 渲染器或其依赖树。

## Otter

- 来源：https://github.com/aiaimimi0920/Otter
- 固定提交：`8c3c5a9816a998add82285a9a3552412bc42e0fa`
- 上游路径：`native/otter-core/src/`
- 本地路径：`third_party/otter-capture/`
- 文件：`capture_drag_gesture.rs`、`capture_loupe_layout.rs`、`capture_commit_intent.rs`。
- Copyright (c) 2026 yamiyu；MIT，完整条款见 [LICENSE](third_party/otter-capture/LICENSE)。

源码原样保留。V1 实际编译使用拖动手势与放大镜布局，`capture_commit_intent.rs` 尚未接入。详见 [来源记录](third_party/otter-capture/DOCKMAPPER-UPSTREAM.md)。

SnowAir 本轮没有直接复制源码或引入依赖。

分发包含这些组件的源码或程序时，应随分发物保留相应许可证和版权声明。更新上游时同步更新固定提交、范围和修改记录。
