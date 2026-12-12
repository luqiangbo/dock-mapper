> 最新状态：用户已取消 ≥80% 来源审计要求，默认后端已改为 Craft。本文是阶段历史记录，当前行为以 readme.md 和 docs/craft-backend-default.md 为准。

# FigCraft 最小 CPU 渲染抽取方案

研究日期：2026-12-12。固定上游为 `storytold/figcraft@49f67aea67f2126983fb59cdf5a4783621e7ba9e`。本文仅记录源码研究与可实施方案；未编译抽取结果，未运行上游应用，未做交互验证，不代表 P0 已通过。

## 结论与边界

矩形、箭头、中文文字到 PNG 的 P0 应采用 **geom + color + doc + text + pathops，配合从 render 按函数抽取的路径转换及像素转换**。这是一条静态源码层面闭合的候选路线；“最小可编译”仍必须由实际 Cargo 检查证明。不要直接依赖整个 engine，也不要把整个 render crate 称为轻量闭包。

上游完整渲染器已经有 CPU API：`render_view_single(&Document, NodeId, &View, &Options) -> Option<Pixmap>`、`render_area(&Document, &[NodeId], Rect, f64) -> Option<Pixmap>`。输出是预乘 RGBA，渲染由 tiny-skia 执行；这些 API 不需要 egui、窗口或 GPU。完整 crate 的依赖成本来自格式、图像、视频等能力，而非 GPU。[render/lib.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/render/src/lib.rs)

## 实际依赖闭包

以下为 Windows 原生目标直接依赖，不含传递第三方依赖。应保留各 crate 完整生产模块，先不要根据 P0 用到几个类型就裁掉 doc 内部模块；其序列化模型之间存在相互引用。

| 本地候选 crate | 内部依赖 | 外部直接依赖或资源 |
|---|---|---|
| figcraft-geom | 无 | kurbo 0.13（serde）、serde |
| figcraft-color | 无 | kurbo、serde；moxcms 只在本 crate 开发依赖 |
| figcraft-doc | geom、color | serde（derive/rc）、serde_json、thiserror 2、imbl 7（serde）、unicode-segmentation 1.13 |
| figcraft-text | geom、doc | skrifa 0.47、harfrust 0.13、png 0.18、unicode-bidi 0.3、unicode-segmentation、icu_segmenter 2.3（关闭默认，compiled_data）、log；构建依赖 flate2；Windows 上有固定 craft-font-catalog |
| figcraft-pathops | geom、doc | linesweeper 0.5 |

证据：[geom manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/geom/Cargo.toml)、[color manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/color/Cargo.toml)、[doc manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/doc/Cargo.toml)、[text manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/Cargo.toml)、[pathops manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/pathops/Cargo.toml)、[workspace 版本](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/Cargo.toml)。

`craft-font-catalog` 按上游统一固定到 `craft-libs@6086036ba1adcaca4dc460da2810a870b02a837a`；本研究只追加核对这项必要依赖的 manifest、目录大小与环境 API，没有把 craft-libs 扩展为第五个学习来源，没有审阅其完整传递实现。其获取和构建成本仍需在实际接入时记录。[workspace 固定版本](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/Cargo.toml)

该依赖的原生闭包**不是零**：默认 `system` feature 启用 fontique 0.11.1 与 Windows 的 craft-font-os-windows；基础依赖有 harfrust、kurbo、skrifa、thiserror、unicode-bidi、unicode-segmentation，Windows 另有 windows-registry 0.6。craft-font-os-windows 再依赖 windows-registry 0.6.1、windows-sys 0.61.2、windows 0.62 的 GDI/DirectWrite 等 API。可在移入 text 的 manifest 对 craft-font-catalog 显式关闭 default-features，保留它实际使用的 `FontEnv::from_process`、`font_store_dir`（Unix 的 font_dirs）以免启用额外 system 服务；这属于本地 manifest 适配，需由编译验证。它不会消除基础依赖或 windows-registry。[catalog manifest](https://github.com/storytold/craft-libs/blob/6086036ba1adcaca4dc460da2810a870b02a837a/crates/font-catalog/Cargo.toml)、[env API](https://github.com/storytold/craft-libs/blob/6086036ba1adcaca4dc460da2810a870b02a837a/crates/font-catalog/src/env.rs)、[Windows 辅助 manifest](https://github.com/storytold/craft-libs/blob/6086036ba1adcaca4dc460da2810a870b02a837a/crates/font-os-windows/Cargo.toml)

固定 tree 中 text 路径共 34 个文件、570,495 字节；pathops 共 26 个文件、304,199 字节，均包含测试。catalog 路径有 25 个文件，包含 README、示例和测试；这些源码字节不等于 Cargo 下载、编译产物或最终包体大小。[FigCraft tree](https://api.github.com/repos/storytold/figcraft/git/trees/49f67aea67f2126983fb59cdf5a4783621e7ba9e?recursive=1)、[依赖 tree](https://api.github.com/repos/storytold/craft-libs/git/trees/6086036ba1adcaca4dc460da2810a870b02a837a?recursive=1)

完整 render 另有 `figcraft-format`、`figcraft-pathops`、tiny-skia、craft-image-codecs、craft-gif、image、moxcms、png、crc32fast、log、rayon。format 又引 layout、导入格式、RAW 显影、音频、视频、HEIF 等；不能仅复制前述五个 crate 后原样挂上 render。静态源码中 render/images.rs 对 format 的引用包括 `video::{Clip, Player}`、视频 poster、JPEG 判断与方向策略；并不是删除 manifest 一行就能解除。[render manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/render/Cargo.toml)、[format manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/format/Cargo.toml)、[images.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/render/src/images.rs)

## P0 可直接使用的 API

1. 文档：`Document::new(name)` 创建文档；`first_page() -> Option<NodeId>`；`create(parent, kind, name, x, y, w, h) -> DocResult<NodeId>` 添加对象；`get_mut(id) -> DocResult<&mut Node>` 或 `node_mut(id) -> Option<&mut Node>` 修改填色、描边及变换。矩形用 `NodeKind::Rectangle`，文字用 `NodeKind::Text(TextData)`。[doc/lib.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/doc/src/lib.rs)

2. 矩形轮廓：`figcraft_doc::geometry::shape_path(&Node) -> Option<BezPath>` 保留节点的圆角参数；单独几何入口为 `figcraft_geom::rounded_rect(width, height, radii, smoothing)`。轮廓为节点局部坐标，适配层还须应用文档的世界变换。[geometry.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/doc/src/geometry.rs)、[geom/lib.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/geom/src/lib.rs)

3. 箭头：`figcraft_pathops::stroke_outline(&BezPath, &StrokeProps, closed_shape) -> BezPath`，开放线传 `false`，设置 `weight`、`cap_end: StrokeCap::TriangleArrow`（也有 LineArrow 等）；`arrowhead(&BezPath, StrokeCap, weight, at_end) -> Option<BezPath>` 可单独生成箭头。注意 `NodeKind::Line` 的 shape_path 从 `(0,0)` 到 `(width,0)`，高度不直接作为第二端点；任意方向应通过 transform 表达，或直接构造含实际端点的 BezPath。箭头轮廓作为填充区域绘制，不要再描一次同样宽度的 stroke。[pathops/lib.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/pathops/src/lib.rs)、[StrokeProps/StrokeCap](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/doc/src/props.rs)

4. 中文：`TextData { characters, style: TextStyle { font_family, font_size, ..Default::default() }, ..Default::default() }`；`figcraft_text::layout(&text, box_width, box_height) -> TextLayout`，可用 `layout_cached`。`TextLayout.glyphs` 中每个 `Glyph::path() -> BezPath` 已应用字形字号、笔位置和可变字体坐标；再应用节点/画布变换。无需自己逐字符查字或手算 baseline。需要节点竖直对齐时用 `layout_node(&Node) -> Option<(Arc<TextLayout>, f64)>` 并应用返回 dy。[text 数据](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/doc/src/text.rs)、[layout.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/src/layout.rs)、[text/lib.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/src/lib.rs)

5. 路径适配：只从 render/draw.rs 抽 `ts_path(&BezPath) -> Option<tiny_skia::Path>`，保留 Move/Line/Quad/Cubic/Close 对应转换。薄适配层负责实色填充、对象顺序、alpha 和 affine；P0 无需引入 draw.rs 的完整递归 renderer。该层是本地新增适配，不能把整层计为上游有效复用。[ts_path 原实现](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/render/src/draw.rs)

6. PNG：从 render/lib.rs 保留 `to_rgba8(&Pixmap) -> Vec<u8>` 的去预乘逻辑，转交项目已有 image 0.25.10 PNG 编码路径。上游 `encode_png` 本身经 craft-image-codecs，不必为 PNG 单一路径引入整个 codec 集合。截图 BGRA 与 RGBA 的通道转换仍归 DockMapper 适配层，不能直接混用。[to_rgba8/encode_png](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/render/src/lib.rs)

## 字体与资源

原生构建不要求下载 craft-fonts：text/build.rs 在 `CRAFT_FONTS_DIR` 未设置且未要求强制字体时生成空 catalog。保留 build.rs 及生成的 `OUT_DIR/craft_fonts.rs` include 机制即可；不要为了研究修改系统环境变量。[build.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/build.rs)

Windows 字体扫描查 `%WINDIR%/Fonts` 与 `%LOCALAPPDATA%/Microsoft/Windows/Fonts`。P0 可显式 `scan_system_fonts()`，或使用 `scan_system_fonts_on_demand()`；若要结果可重复，读取现场已存在、具有中文覆盖的系统字体字节，调用 `load_font_bytes(Vec<u8>) -> Vec<String>`，核对返回字体家族后再排版。缺字体应作为 P0 失败反馈，不能把空轮廓 PNG 当中文已通过。字体不需要进入仓库，也不能未经授权打包 Windows 系统字体。[fontdb.rs](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/src/fontdb.rs)

文字轮廓入口覆盖 P0 的普通中文。彩色 emoji、bitmap 字体、混合 runs、装饰线另有 `Glyph::color`、layout.styles、layout.decorations 语义；若适配层没有接入它们，应明确记录限制，不承诺完整 text renderer 等价。[Glyph/TextLayout](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/crates/text/src/layout.rs)

## 实施顺序与通过条件

- 将五个生产 crate、text/build.rs 和必要许可文件按固定 SHA 放入隔离 vendor 区，改 manifest 继承到本地 workspace；不复制 apps、engine、UI。记录所有 manifest 和源码本地改动，保留上游双许可声明。上游声明 edition 2024、Rust 1.95，接入前核对现场工具链，不自动安装或升级。[根 manifest](https://github.com/storytold/figcraft/blob/49f67aea67f2126983fb59cdf5a4783621e7ba9e/Cargo.toml)
- 添加仅包含路径转换、CPU 实色绘制、去预乘与现有 PNG 编码的本地适配模块；同一文档生成矩形、箭头、中文。检查矩形内部/外部像素、箭头端点范围、中文 glyph gid 非零和非空轮廓，并写出可人工查看的 PNG。
- 对文档执行添加、修改、删除与序列化往返后重绘；撤销事务需另接 session 层，不能因为文档可 clone 就声称历史已迁移。
- P0 证据分别保存编译结果、自动化像素/状态结果与 PNG 人工查看结果。检查命令由主任务依仓库边界执行；本次研究没有运行构建或测试。

这条路线证明最小 CPU 出图可行后，仍不等于截图全部工具已迁移，也不等于复用率达到 80%。只计实际参与生产路径的上游代码；未使用的 doc/pathops 能力、第三方库及新增适配不计分子。

**未做交互验证。** 最短后续人工路径：打开 P0 PNG，确认中文可读且箭头方向正确；在 Windows 11 截图原型入口添加同样三类对象，复制/保存后核对图像，再关闭重开确认无遗留状态。
