# M0 锁定依赖与真实 API 核对

核对日期：2026-12-13；环境：Windows x86_64-pc-windows-msvc，rustc/cargo 1.100.1。

## 版本与边界

- FigCraft：`49f67aea67f2126983fb59cdf5a4783621e7ba9e`，当次 `git ls-remote https://github.com/storytold/figcraft HEAD` 返回值；各 figcraft crate 同一 rev，版本 0.20.0。
- gpui-kit：`=0.13.0`，通过 crates.io API 与 `cargo info gpui-kit@0.13.0` 确认最新稳定版；默认引擎为 `gpui-pre =0.3.16`。Kit 来自 registry，因此源码位于 registry/src，并非 git/checkouts。
- 按用户修正，允许 engine 传递引入 L2 `figcraft-collab` 与 `figcraft-plugin`；禁止 `figcraft-ui-egui`、`figcraft-collab-net`、`egui`、`eframe`、`winit`。直接使用官方 engine，未 fork 或修改上游。
- app-ui 在 M0 仅依赖 Kit；尚未接入 core-session/canvas-bridge。后续接入后，普通 cargo tree 会出现桥接层的传递 figcraft-render，应以直接依赖边界区分，不能同时要求依赖桥接层且整棵树无 renderer。
- M0 仅有空入口及显式依赖链接，无窗口、渲染线程、SessionPort 或业务实现。

## FigCraft 渲染 API

以下为锁定 checkout 的声明与签名摘录，省略实现体及部分非相关字段。`Retained` 派生 `Default`，使用 `Retained::default()`，没有 `new()`。render 返回实际像素对齐后的 View、借用 Pixmap 与 Work；复制帧字节后再复用 renderer。

### 再导出路径

源码：[lib.rs:29](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/lib.rs:29)

```rust
pub use dots::Dots;
pub use draw::{at_layer_depth, layer_depth, node_outline, paint_bounds, stroke_fill, subtree_outline, ts_path};
pub use export_depth::{ExportDepthError, MAX_EXPORT_DEPTH, check_export_depth, check_export_depth_with_hidden};
pub use retained::{Begun, Retained, Steps, Work};
pub use tiny_skia::{FillRule, Pixmap};
```

### Retained 与 Default

源码：[retained.rs:294](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/retained.rs:294)

```rust
#[derive(Default)]
pub struct Retained { /* 私有字段省略 */ }
// 构造：Retained::default()
```

### 图像与 render 签名

源码：[retained.rs:310](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/retained.rs:310)

```rust
pub fn image(&self) -> Option<&Pixmap>;
pub fn patched(&self) -> Option<&[[u32; 4]]>;
pub fn render(&mut self, doc: &Arc<Document>, page: NodeId, view: &View, opts: &Options) -> Option<(View, &Pixmap, Work)>;
```

### figcraft_render::View

源码：[lib.rs:40](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/lib.rs:40)

```rust
#[derive(Clone, Debug)]
pub struct View {
    /// Page coordinate shown at the pixmap's top-left.
    pub origin: (f64, f64),
    /// Device pixels per page unit.
    pub scale: f64,
    pub width: u32,
    pub height: u32,
}
```

### figcraft_render::Options

源码：[lib.rs:71](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/lib.rs:71)

```rust
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Fill the background (None = transparent, e.g. export without page colour).
    pub background: Option<Color>,
    pub outline_mode: bool,
    /// What outline mode draws besides the shapes' outlines.
    pub outline: Outline,
    /// Layers drawn in outline mode (with their contents) whatever `outline_mode` says.
    pub outlined: Vec<NodeId>,
    /// Nodes to leave out (an editor drawing them itself).
    pub skip: Vec<NodeId>,
    /// Draw only this layer of the page, where it is (Dev Mode's focus view).
    pub solo: Option<NodeId>,
    /// A preview (the canvas): when zoomed out, approximate what's too small on screen to see in
    /// detail, see [`lod`]; at any zoom, draw a large image shown smaller than its pixels from a
    /// smaller copy (see [`images::shown`]). Off for everything that must be exact (exports,
    /// thumbnails); no effect in outline mode.
    pub lod: bool,
    pub magnified_image_pixels: bool,
    /// A dot grid over the background, under the layers (a board's canvas; drawn only where the
    /// background is).
    pub dots: Option<Dots>,
    /// The interface is dark: sections draw their preset colours in dark tones (see
    /// [`figcraft_doc::section_dark_tone`]). The canvas only; the stored colours are unchanged.
    pub dark_sections: bool,
    /// What code shaders read (Motion's preview plays them; still by default).
    pub live: Live,
}

```

### Pixmap 尺寸

源码：[pixmap.rs:203](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tiny-skia-0.12.0/src/pixmap.rs:203)

```rust
    pub fn width(&self) -> u32 {
        self.size.width()
    }

    /// Returns pixmap's height.
    #[inline]
    pub fn height(&self) -> u32 {
        self.size.height()
    }
```

### Pixmap 原始字节

源码：[pixmap.rs:223](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tiny-skia-0.12.0/src/pixmap.rs:223)

```rust
pub fn data(&self) -> &[u8];
pub fn data_mut(&mut self) -> &mut [u8];
```

### Pixmap::take

源码：[pixmap.rs:259](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tiny-skia-0.12.0/src/pixmap.rs:259)

```rust
    /// Consumes the internal data.
    ///
    /// Byteorder: RGBA
    pub fn take(self) -> Vec<u8> {
        self.data
    }
```

### 解除预乘入口

源码：[lib.rs:598](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/lib.rs:598)

```rust
pub fn to_rgba8(p: &Pixmap) -> Vec<u8>;
```

### figcraft_render::to_srgb

源码：[lib.rs:618](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/render/src/lib.rs:618)

```rust
/// Bring a render of a document in `profile` into sRGB, the space the screen and the system
/// clipboard expect (out-of-gamut colours clip). A no-op for sRGB documents.
pub fn to_srgb(pix: &mut Pixmap, profile: ColorProfile) {
    profile.conversion_to(ColorProfile::Srgb).apply_pixels(pix.data_mut());
}
```

`Pixmap::data()` / `data_mut()` / `take()` 为预乘 RGBA8；`to_rgba8()` 返回解除预乘的 RGBA8，勿再次解除预乘。to_srgb 原地转换，参数 ColorProfile 来自 figcraft_color；将来如需该类型，应仅在 core-session/canvas-bridge 引入同一 rev 的 figcraft-color。View.scale 表示物理像素/文档单位，桥接时需结合 zoom 与 DPI；Options.lod 控制预览简化。GPUI 需要 BGRA，必须交换 R/B。半透明阴影是否解除预乘尚未实测，留 M2 POC。

## FigCraft Session API

`figcraft_engine::Session` 位于 crate 根，`Result<T>` 是 `std::result::Result<T, EngineError>`；命令参数是 `serde_json::Value`，并非 JSON 字符串。没有参考骨架中的上游 run_command 方法，未来由 core-session 解析 JSON 并调用 execute。

### Session 公开状态

源码：[lib.rs:142](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/lib.rs:142)

```rust
pub struct Session {
    pub docs: Vec<DocState>,
    pub active: usize,
    // 其余字段省略
}
```

### Session::new

源码：[new.rs:1](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/session/new.rs:1)

```rust
pub fn new() -> Self; // 创建含一个新文档的 Session
pub fn empty() -> Self; // 无打开文档
```

### 只读文档和选区

源码：[access.rs:74](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/session/access.rs:74)

```rust
pub fn ds(&self) -> Result<&DocState>;
pub fn doc(&self) -> Result<&Document>;
pub fn selection(&self) -> Vec<NodeId>;
// 同文件第 108 行：
pub fn page(&self) -> Result<NodeId>;
```

### Session::execute

源码：[exec.rs:116](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/session/exec.rs:116)

```rust
pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value>;
```

### Session::pointer

源码：[pointer.rs:184](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/canvas/tools/pointer.rs:184)

```rust
pub fn pointer(&mut self, ev: &PointerEvent) -> Result<()>;
```

### PointerKind / PointerEvent（crate 根再导出）

源码：[tools.rs:250](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/canvas/tools.rs:250)

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PointerKind {
    Down,
    Move,
    Up,
    /// Pointer moved without a button.
    Hover,
    DoubleClick,
}

/// A pointer event in page coordinates (and screen coordinates for panning).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PointerEvent {
    pub kind: PointerKind,
    pub x: f64,
    pub y: f64,
    /// Screen position (logical pixels).
    pub sx: f64,
    pub sy: f64,
    pub shift: bool,
    pub alt: bool,
    /// Cmd on macOS, Ctrl elsewhere.
    pub cmd: bool,
    pub ctrl: bool,
    /// Space held: layers being moved keep their parent (they don't go into the frame under the
    /// pointer).
    pub space: bool,
    /// Screen pixels per page unit.
    pub zoom: f64,
    /// Pen pressure, 0..1, where the device reports it (`None`: a mouse, or a platform that doesn't).
    pub pressure: Option<f32>,
}

```

### DocState 快照与 revision

源码：[doc_state.rs:216](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/doc_state.rs:216)

```rust
pub struct DocState {
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    pub page: NodeId,
    // 其他字段省略
    pub revision: u64,
}
```

### 持久文档与预览的区分

源码：[doc_state.rs:473](C:/Users/luqia/.cargo/git/checkouts/figcraft-bc55fa7002b5fc9c/49f67ae/crates/engine/src/doc_state.rs:473)

```rust
pub fn document_itself(&self) -> &Arc<Document>;
```

渲染当前可见文档可从 `session.ds()?.doc` 克隆 Arc，并读取同一个 DocState 的 page/revision；`Session::doc()` 仅返回借用。`document_itself()` 读取排除版本/文本预览的真实文档，按用途选择。PointerEvent 没有 button 字段；页面 x/y 与逻辑屏幕 sx/sy 分开传入，工具层自行处理按钮映射；pointer 返回 Result<()>，不能当 bool 使用。所有可写节点、选区及 Undo/Redo 继续由 core-session 独占。

## GPUI Kit 与 GPUI API

`gpui_kit::gpui` 是对 Kit 自身的兼容别名，再由 Kit glob 再导出实际 GPUI。应用统一通过该路径导入，不单独声明 gpui 依赖。

### GPUI 默认引擎再导出

源码：[lib.rs:103](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-kit-0.13.0/src/lib.rs:103)

```rust
#[cfg(not(feature = "gpui-fast"))]
pub use ::gpui::*;
#[cfg(feature = "gpui-fast")]
pub use ::gpui_fast::*;
```

### 兼容 gpui 模块

源码：[lib.rs:119](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-kit-0.13.0/src/lib.rs:119)

```rust
#[doc(hidden)]
pub use crate as gpui;
```

### gpui_kit::init

源码：[lib.rs:223](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-kit-0.13.0/src/lib.rs:223)

```rust
pub fn init(cx: &mut App);
```

### Window::paint_image

源码：[window.rs:5857](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/window.rs:5857)

```rust
    pub fn paint_image(
        &mut self,
        bounds: Bounds<Pixels>,
        image_bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        data: Arc<RenderImage>,
        frame_index: usize,
        grayscale: bool,
    ) -> Result<()>;
```

### gpui::quad

源码：[window.rs:8788](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/window.rs:8788)

```rust
pub fn quad(
    bounds: Bounds<Pixels>,
    corner_radii: impl Into<Corners<Pixels>>,
    background: impl Into<Background>,
    border_widths: impl Into<Edges<Pixels>>,
    border_color: impl Into<Hsla>,
    border_style: BorderStyle,
) -> PaintQuad;
```

### App::drop_image

源码：[app.rs:3495](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/app.rs:3495)

```rust
    pub fn drop_image(&mut self, image: Arc<RenderImage>, current_window: Option<&mut Window>);
```

### Context<T>::spawn_in

源码：[context.rs:649](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/app/context.rs:649)

```rust
    pub fn spawn_in<AsyncFn, R>(&self, window: &Window, f: AsyncFn) -> Task<R>
    where
        R: 'static,
        AsyncFn: AsyncFnOnce(WeakEntity<T>, &mut AsyncWindowContext) -> R + 'static;
```

### InteractiveElement::on_mouse_up_out

源码：[div.rs:1016](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/elements/div.rs:1016)

```rust
    fn on_mouse_up_out(
        mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
```

### Interactivity::on_mouse_up_out

源码：[div.rs:282](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/elements/div.rs:282)

```rust
    pub fn on_mouse_up_out(
        &mut self,
        button: MouseButton,
        listener: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    );
```

### RenderImage::new

源码：[assets.rs:61](C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/assets.rs:61)

```rust
    pub fn new(data: impl Into<SmallVec<[Frame; 1]>>) -> Self;
```

init 初始化已启用的 component（其内初始化 base），没有 component 时初始化 base。当前默认包含 component/assets；图表、表格、弹窗、输入控件分别是 `gpui_kit::component::{chart,table,dialog,input}`。源码：`C:/Users/luqia/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-component-0.13.0/src/lib.rs`，第 39/93/47/57 行。

paint_image 比计划骨架增加 image_bounds 参数，返回 anyhow::Result<()>，调用方必须反馈失败。quad 为六参数。App::drop_image 接收 Arc 与 Option<&mut Window>，返回 ()；替换帧或视图释放必须调用。spawn_in 的 AsyncFnOnce 闭包在主线程轮询，不能用于同步 CPU 渲染；独立渲染线程留 M2。on_mouse_up_out 在捕获阶段响应元素边界外松开，监听器参数为 &MouseUpEvent、&mut Window、&mut App。

## 依赖兼容处理

- 保持两个资产目录与 src-tauri 原目录逐文件一致；vendor 实际版本 0.2.7，与旧应用声明 =0.2.8 不符，使用本地 path。
- vendor 的 `ort = "2.0.0-rc.12"` 是范围要求，会解析到 rc.15；实测其 Session::builder 新增 Environment 参数导致 4 个 E0061。通过 `cargo update -p ort --precise 2.0.0-rc.12` 及 ort-sys 同步 rc.12 修复，保留 vendor 原始文件。必须提交 Cargo.lock，复现时使用 --locked；未来更新锁文件时保持两者同步。
- FigCraft 依赖的 craft-pdf 需要其上游定制 krilla API（CRAFT_UNWIND_POISONING、GroupColorSpace、OutputIntent 等）；只使用 registry krilla 0.8.2 会出现 8 个编译错误。在根 [patch.crates-io] 复用 FigCraft 同源 craft-libs rev `6086036ba1adcaca4dc460da2810a870b02a837a` 的 krilla 补丁修复，未修改其源码，未引入不相关的 egui/hayro 补丁。
- 当前 Cargo 1.100.1 的 build 输出层级与 ort-sys rc.12 的 `out_dir.ancestors().nth(3)` 不匹配，首次测试在 `build/dynamic_link.rs:42` 复制 DirectML.dll 时因目标目录缺失失败。未改 vendor 或系统；测试前以 PowerShell `New-Item -ItemType Directory -Force target/debug/build/examples,target/debug/build/deps | Out-Null` 补齐生成目录后重试。此为本工具链的构建目录兼容处理，删除 target 后需重新准备；不代表 OCR 模型推理或运行时 DLL 打包已验收。
- 通用依赖以旧应用版本为基准：image 0.25.10、windows 0.62.2、reqwest 0.13.5（rustls-no-provider + 显式 ring）、rusqlite 0.35.0 bundled/modern_sqlite，未引入 Tauri。不同上游 windows/image 次版本可并存，不以强行替换改变类型契约。

## figcraft-plugin 成本

- 原生 Windows 下引入 `wasmi 2.0.6`，及 `wasmi_core` / `wasmi_ir` / `wasmi_collections 2.0.6`、`wasmparser 0.228.0`、spin/libm 等。上游启用 std、stable、validate、portable-dispatch；是带计量的纯 Rust Wasm 解释器，无 JIT。
- 同时引入 figcraft-color、serde/serde_json、SHA-256 与 thiserror；没有引入 wasmtime/Cranelift。不要把整个 engine 的媒体编解码、AI 配置等成本归因于 plugin。
- 依据锁定 `crates/plugin/Cargo.toml` 与 `cargo tree -p figcraft-plugin`，运行时依赖不含开发依赖 wat。

## M0 验证记录

- `cargo check --workspace`：通过，最终运行无 warning。
- `pnpm typecheck`：通过（仅检查保留的旧 TS 工程，没有新增或迁移前端）。
- `cargo test --workspace -- --skip model`：通过；vendor 的 9 个纯逻辑单测通过，24 个原有文档示例保持 ignored，未初始化模型；自研 crate 为 M0 空骨架，无业务测试。
- `cargo tree -p app-ui`：通过，当前树无 figcraft-render。
- `cargo tree -p platform-win32`：通过，无 GPUI/FigCraft。
- `cargo tree --workspace --prefix none` 及 Cargo.lock：均不存在 egui、eframe、winit、figcraft-ui-egui、figcraft-collab-net。
- `cargo tree -p figcraft-plugin --prefix none`：确认上述 Wasm 解释器依赖。
- `cargo metadata --no-deps --format-version 1`：9 个成员（8 个自研 crate + vendor），src-tauri 排除在工作区外。
- 两份资产逐文件 SHA-256 一致：resources/ocr 4 个文件，vendor/paddleocr_rs_onnx 9 个文件；原 src-tauri 与 src 保留。
- 自研生产代码无 todo!()、unimplemented!() 或静默 let _ =；内部直接依赖符合红线。

未做交互验证：M0 不创建窗口，不实现业务。仅运行最小入口也不会显示界面；真实截图、模型推理、坐标变换、半透明阴影、显存释放与录屏留各自后续里程碑验收，不能以本次检查替代。


## M1 实际接口与运行时核对（2026-12-13）

- M1 仅迁移底层能力，没有实现 M2 Session/画布、M3 录屏或 M4 工作台。`apps/dock-mapper` 仅增加管理员助手参数分派，普通启动仍无界面。
- `platform_win32::events::EventBus::{subscribe,send,report}` 使用容量 256 的 tokio broadcast。无订阅者时允许丢弃通知，接收方必须处理 `RecvError::Lagged`；后台关键错误发 `AppEvent::ServiceError` 并记录日志。
- `ClipboardCaptured.item_id` 使用 `String`，与保留的 SQLite `clipboard_items.id TEXT` 和 `ClipboardItem.id: String` 一致，修正计划骨架中的 i64。监听器通过注入的 `ClipboardSink` 保存后再发捕获事件，不直接依赖 storage；启动失败返回 Result。
- `PinContext` 接受 `Arc<dyn PinRepository>`。仓储接口承接持久化、分组和导出，避免 platform-win32 反向依赖 storage。`image_path` 契约要求返回已存在的 PNG（可由 `storage::pin_archive::PinArchive::export_image` 导出）。贴图 OCR/保存交给 AppEvent 消费方处理，消费方通过 `native_pin::show_toast` 回传完成或失败状态。
- 原生右键菜单的“在工作台编辑”先保存贴图，再发 `PinEvent::OpenInStudio { pin_id, image_path }`；保存/导出失败显示贴图 toast 并报告服务错误。关闭与后台保存共用互斥门禁，失败时保留窗口供重试。
- `capture::dxgi_capture::CaptureManager::device(&mut self, MonitorRect) -> Result<ID3D11Device,String>` 返回同一适配器的设备。`with_desktop_texture<R>(&mut self, MonitorRect, u32, impl FnOnce(&ID3D11Device,&ID3D11DeviceContext,&ID3D11Texture2D)->Result<R,String>) -> Result<R,String>` 在 Acquire/Release 生命周期内借出桌面纹理，无 staging/Map/CPU 回读。回调必须在返回前提交 GPU copy，不得把桌面纹理留到 ReleaseFrame 后使用；RAII 处理回调错误与 unwind。M3 编码器仍未实现。
- `storage::settings::LocalStorage::open(root)` 把历史、剪贴板、分组、贴图归档、运行日志接到同一个 `Database` / SQLite 连接。原文件日志的有界读取与脱敏函数保留为文件日志适配接口。资源/data 路径基于 current_exe，不再读取 Tauri 路径。
- `ocr_translate::OcrService::new() -> Result<OcrService,String>` 懒加载模型；`recognize(Vec<u8>)` / `recognize_image(DynamicImage)` 异步返回文本及物理像素框。`resolve_resource_dir()` 先找 exe_dir/resources/ocr，仅 debug 构建允许 CARGO_MANIFEST_DIR/../../resources/ocr 回退。
- 翻译配置 payload 用 `storage::config::AppConfig<TranslationConfig>` 保存，storage 不依赖 OCR 或 Win32。原 Baidu/DeepL/OpenAI、术语表、分块对齐、已验证凭据门禁、失败写盘不发布新状态等逻辑保留。

### M1 OCR 实测及 vendor 修补

显式运行 `cargo test -p ocr-translate --test model_inference --locked -- --ignored --nocapture`，读取仓库本地 PNG 和 PP-OCRv6_small 检测/识别模型与字典，CPU 推理。未修改模型/字典，未升级 ort/ort-sys，二者仍为 2.0.0-rc.12。

第一次真实推理暴露动态识别宽度未补齐导致尾部字符丢失：年份只返回 202。`vendor/paddleocr_rs_onnx/src/rec.rs` 现在保留静态 shape 原宽度，动态 shape 使用至少 320px、32px 对齐的零填充画布；年份恢复为 2026，中文行恢复为“本地文字识别测试”。英文行实际输出 DockMapperOC，仍不是全字符准确识别，不把集成测试通过视为 OCR 准确率验收。此外修正 `recognize_text` 的错误路径，先归还 Session 到池再传播推理错误，避免连续失败耗尽 Session 池。

实测进程模块：onnxruntime.dll 未作为独立 DLL 加载；DirectML.dll 实际来自 C:\Windows\SYSTEM32\DirectML.dll；onnxruntime_providers_shared.dll 未加载。当前 ort-sys 默认下载/链接配置下测试可以运行，但这不能证明独立 DLL 打包或脱离开发机部署成功，也不代表启用了 DirectML GPU 推理。

按前文 Cargo 1.100.1 兼容方式提前创建了 target/debug/build/examples 和 target/debug/build/deps，未修改注册表、PATH 或系统 DLL。最终门禁与清理记录见 M1_REPORT.md。

## M2 新增源码核对（2026-12-13）

- **更正上文背景语义**：锁定版 `render/src/lib.rs::render_one`（第 334 行）使用 `opts.background.or_else(Page.background)`；因此 `None` 实际回退页面底色，并非透明。桥接层传 `Some(core_session::DocumentColor::TRANSPARENT)`，让 GPUI 黑/白背景真正参与 alpha 合成。`DocumentColor` 来自 `figcraft_doc::color::Color` 再导出，无需新增或升级 figcraft-color。
- `Session::grouped<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T>` 位于 `engine/src/session/undo.rs:349`。组内命令不单独推历史；失败回滚，成功合为一次撤销。截图注入、美化和翻译组均使用此入口。
- `engine::cmd::create::add_readable_image(&mut Document, Vec<u8>) -> Result<(String,u32,u32),String>` 验证解码并登记内容散列。截图用 `frame.create` 后把 `Paint::image(hash, ImageScaleMode::Fill)` 写入同一事务内的 Frame，不维护 UI 镜像文档。
- `Node::new(id, NodeKind::Group, name, width, height)`、`Document::{alloc_id,insert,world_bounds}` 用于 TranslationLayer；其子节点仍经 `Session::execute("node.create", &Value)` 建立。文本 `width` 固定、`textAutoResize:"height"` 自动换行；`page.setBackground` 参数为 `{color}`，不是计划外假设的 `page.set`。
- `EffectKind` 的 JSON tag 是 `"dropShadow"`；阴影位置是 `offset:[x,y]`，模糊为 `radius`。字段定义见 `doc/src/props.rs::{Shadow,EffectKind,Effect}`。
- GPUI `Window::focus(&FocusHandle,&mut App)` 需要两个参数。`ScrollEvent` / `InteractiveElement::on_scroll` 是锁定版入口，旧 `ScrollWheelEvent` / `on_scroll_wheel` 已废弃。
- `gpui_kit::open_window(options,cx,build)` 返回 `Task<Result<(AnyWindowHandle,Entity<V>)>>`，必须保存/await 或 `TaskExt::detach_and_log_err(cx)`，否则异步开窗被取消。源码 `gpui-kit-0.13.0/src/lib.rs:190`。
- `RenderImage::new` 直接接收 `SmallVec<[image::Frame;1]>`；桥接层从借用 Pixmap 克隆副本，先 `to_srgb`，按模式用 `data()` 或 `to_rgba8()`，再 R/B 交换。`RenderedFrame.actual_view` 保存 `Retained::render` 返回的真实 View；重投影宽高为 `actual.width / actual.scale * current.zoom`，位移使用实际 origin。
- 原计划将 SessionPort 放在 canvas-bridge 会与 core-session 的依赖方向冲突；共享协议实际定义于 core-session，并由 canvas-bridge 再导出。失败返回 `Result`，防止文档锁、命令或指针错误被当成“无变化”。后台渲染仍完全隔离在 canvas-bridge。
- Latest-Wins 指尚未开始的任务单槽覆盖。已完成帧可以早于最新请求，按其真实 View 重投影；结果槽只保留最新已完成帧，UI 拒绝倒序/重复/未来代际。POC 连续输入实测表明，若强制完成代际等于最新请求，会在输入快于 CPU 渲染时饥饿。不能在每次 submit 时清掉已完成结果。

本阶段验证与 POC 验收边界见 [M2_REPORT.md](M2_REPORT.md)。

## M3 录屏相关 API 核对（2026-12-13）

核对锁定版本：`windows 0.62.2` 与 `webp-animation 0.10.0`，以及 M1 暴露的 `platform_win32::capture::dxgi_capture::CaptureManager`。

### `platform-win32` 零拷贝接口
- `CaptureManager::device(&mut self, rect: MonitorRect) -> Result<ID3D11Device, String>`：返回与该显示器匹配的同适配器 `ID3D11Device` 克隆。
- `CaptureManager::with_desktop_texture<R>(&mut self, rect: MonitorRect, timeout_ms: u32, consume: impl FnOnce(&ID3D11Device, &ID3D11DeviceContext, &ID3D11Texture2D) -> Result<R, String>) -> Result<R, String>`：在 `AcquireNextFrame` / `ReleaseFrame` 生命周期内借出桌面纹理，无 staging/Map/CPU 回读。注意 `DXGI_ERROR_WAIT_TIMEOUT` 时返回 `Err("DXGI capture failed: ...")` 且保留输出缓存，录屏循环需区分超时（画面无变化）与真实设备丢失。

### `windows 0.62.2` 签名与差异
- **COM / MF 生命周期**：
  - `CoInitializeEx(pvreserved: Option<*const c_void>, dwcoinit: COINIT) -> HRESULT`，需调用 `.ok()?` 检查结果（独立录屏线程上使用 `COINIT_MULTITHREADED`）。
  - `MFStartup(version: u32, dwflags: u32) -> Result<()>`、`MFShutdown() -> Result<()>`。
- **D3D11 多线程与纹理**：
  - `ID3D10Multithread::SetMultithreadProtected(&self, bmtprotect: bool) -> BOOL`（0.62 接收 Rust `bool`）。
  - `ID3D11Device::CreateTexture2D(&self, pdesc, pinitialdata, pptexture2d: Option<*mut Option<ID3D11Texture2D>>) -> Result<()>`。
  - `ID3D11VideoDevice::{CreateVideoProcessorEnumerator, CreateVideoProcessor}` 返回 `Result<Interface>`；`CreateVideoProcessorInputView` / `CreateVideoProcessorOutputView` 使用 `Option<*mut Option<...>>` 输出参数；`D3D11_VIDEO_PROCESSOR_STREAM.pInputSurface` 为 `ManuallyDrop<Option<ID3D11VideoProcessorInputView>>`，调用 `VideoProcessorBlt` 后必须手动释放引用避免 COM 泄漏。
- **Media Foundation**：
  - `MFCreateDXGIDeviceManager(resettoken: *mut u32, ppdevicemanager: *mut Option<IMFDXGIDeviceManager>) -> Result<()>`。
  - `IMFDXGIDeviceManager::ResetDevice<P0: Param<IUnknown>>(&self, punkdevice: P0, resettoken: u32) -> Result<()>`。
  - `MFCreateAttributes(ppmfattributes: *mut Option<IMFAttributes>, cinitialsize: u32) -> Result<()>`。
  - `MFCreateSinkWriterFromURL<P0: Param<PCWSTR>, P1: Param<IMFByteStream>, P2: Param<IMFAttributes>>(pwszoutputurl, pbytestream, pattributes) -> Result<IMFSinkWriter>`。
  - `IMFSinkWriter::{AddStream -> Result<u32>, SetInputMediaType -> Result<()>, BeginWriting -> Result<()>, WriteSample -> Result<()>, Finalize -> Result<()>}`。
  - `MFCreateDXGISurfaceBuffer<P1: Param<IUnknown>>(riid: *const GUID, punksurface: P1, usubresourceindex: u32, fbottomupwhenlinear: bool) -> Result<IMFMediaBuffer>`（0.62 第 4 参数为 `bool`）。**真机实测修正**：第一参数 `riid` 必须传 `&ID3D11Texture2D::IID`，按计划骨架传 `&IDXGISurface::IID` 会返回 `E_INVALIDARG (0x80070057)`。
  - `IMF2DBuffer::GetContiguousLength(&self) -> Result<u32>`。
- **Win32 边框窗**：
  - `SetWindowDisplayAffinity(hwnd: HWND, dwaffinity: WINDOW_DISPLAY_AFFINITY) -> Result<()>`（配合 `WDA_EXCLUDEFROMCAPTURE`）。

### `webp-animation 0.10.0` 签名与注意点
- `Encoder::new_with_options(dimensions: (u32, u32), options: EncoderOptions) -> Result<Self, Error>`。
- `Encoder::add_frame(&mut self, data: &[u8], timestamp_ms: i32) -> Result<(), Error>` 要求 `timestamp_ms > previous_timestamp`（初始 `previous_timestamp = -1`，首帧可为 `0`，后续帧必须严格递增）。
- `Encoder::finalize(self, timestamp_ms: i32) -> Result<WebPData, Error>` 要求至少已写入 1 帧且 `timestamp_ms >= previous_timestamp`；最后一帧持续时长为 `finalize_ts - last_frame_ts`。
- 源码核对发现 `EncodingConfig::apply_to` 仅向 `libwebp` 写入 `lossless`、`quality` 与 `LossyEncodingConfig` 字段，未透传 `EncodingConfig.method` 字段（仍按规范设为 `method: 3`）。
- `Decoder::new(buffer: &[u8])` 可在测试中逐帧解码校验帧数、尺寸与时间戳。

## M4a GPUI Kit 0.13.0、窗口样式与 FigCraft 工作台 API 核对（2026-12-13）

核对锁定版本：`gpui-kit =0.13.0`（`gpui-component 0.13.0` / `gpui-base 0.13.0` / `gpui-pre 0.3.16` / `gpui-pre-windows 0.3.16` / `gpui-kit-assets 0.13.0`）与 FigCraft `49f67ae`。

### `gpui-kit 0.13.0` 应用与窗口 API
- **资源与初始化**：`gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| { gpui_kit::init(cx); ... })`（未注入 `Assets` 时组件图标会空白）。
- **窗口创建**：`gpui_kit::open_window(options: WindowOptions, cx: &mut App, build) -> Task<Result<(AnyWindowHandle, Entity<V>)>>` 自动包裹 `gpui_base::Root`，调用方必须保存或 `.detach_and_log_err(cx)`。
- **窗口类型与 Win32 句柄**：
  - `WindowKind::PopUp` 在 `gpui-pre-windows-0.3.16/src/window.rs:501` 中自动应用 `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` 并隐藏 DWM 边框。
  - `gpui::Window` 实现 `raw_window_handle::HasWindowHandle`（`gpui-pre-0.3.16/src/window.rs:8547`），`window.window_handle()` 返回 `RawWindowHandle::Win32(handle)`，可精确提取 `HWND` 用于补设 `WS_EX_TOOLWINDOW`、`HWND_TOPMOST`、全屏无边框几何与 `WDA_EXCLUDEFROMCAPTURE`。
  - 系统原生文件对话框：`App::prompt_for_paths(&self, options: PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>>` 与 `App::prompt_for_new_path(&self, directory: &Path, suggested_name: Option<&str>) -> oneshot::Receiver<Result<Option<PathBuf>>>`（`gpui-pre-0.3.16/src/app.rs:2293-2308`）。
  - 窗口控制：`Window::activate_window(&self)`、`Window::remove_window(&mut self)`、`Window::set_window_title(&mut self, &str)`、`Window::bounds(&self) -> Bounds<Pixels>`。

### `gpui-component 0.13.0` 真实控件签名
- **按钮 (`component::button::{Button, ButtonVariants}`)**:
  - `Button::new(id: impl Into<ElementId>)`、`.label(impl Into<SharedString>)`、`.icon(impl Into<ButtonIcon>)`、`.tooltip(impl Into<SharedString>)`、`.primary()` / `.secondary()` / `.ghost()` / `.danger()` / `.outline()` / `.compact()` / `.toggled(bool)` / `.with_size(Size)` / `.on_click(|ev, window, cx| ...)`。
- **输入框与数值框 (`component::input::{Input, InputState, InputEvent, NumberInput, NumberInputEvent}`)**:
  - `InputState` 是 `gpui_base::input::InputBaseState<InputMode>` 的类型别名。
  - 构造：`cx.new(|cx| InputState::new(window, cx).placeholder("...").default_value("..."))`；读取 `state.read(cx).value() -> SharedString`；更新 `state.update(cx, |s, cx| s.set_value(val, window, cx))`。
  - 事件：`InputEvent::{Change, PressEnter { secondary, shift }, Focus, Blur}`。
  - 渲染：`Input::new(&state).with_size(Size::Small)`、`NumberInput::new(&state).with_size(Size::Small)`。
- **颜色选择器 (`component::color_picker::{ColorPicker, ColorPickerState, ColorPickerEvent}`)**:
  - `ColorPickerState::new(window, cx).default_value(hsla)`、`.value() -> Option<Hsla>`、`.set_value(hsla, window, cx)`；渲染 `ColorPicker::new(&state).with_size(Size::Small)`。
- **标签栏 (`component::tab::{TabBar, Tab, TabVariant}`)**:
  - `TabBar::new(id).underline().selected_index(idx).on_click(|idx: &usize, window, cx| ...).children(...)`；`Tab::new().label(...)` / `.prefix(...)` / `.suffix(...)`。
- **下拉菜单与弹出层 (`component::menu::{DropdownMenu, PopupMenu, PopupMenuItem}`, `component::popover::Popover`, `component::select::{Select, SelectState}`)**:
  - `Button` 实现 `DropdownMenu`，可用 `btn.dropdown_menu(|menu: PopupMenu, window, cx| menu.item(PopupMenuItem::new("...").on_click(...)))`。
  - `Popover::new(id).trigger(el).content(|popover_state, window, cx| ...)`。
  - `SelectState::new(items, selected_index, window, cx)` 与 `Select::new(&state)`。
- **主题与布局辅助**：`ActiveTheme::theme(&self)`（`cx.theme().background / secondary / border / foreground / muted_foreground / accent`）、`h_flex()` / `v_flex()`、`Sizable::with_size(Size::XSmall | Size::Small | Size::Medium)`、`Separator::horizontal() / vertical()`。

### `figcraft-engine` 工作台命令与 `canvas-bridge` 背景修正
- **文件与导入导出命令**（`crates/engine/src/cmd/file.rs`）：
  - `file.open { path }`：支持 `.figcraft`、`.svg`、`.png`、`.jpg` 等。
  - `file.save { path?, overwrite? }` / `file.saveAs { path }`（无扩展名自动补 `.figcraft`）。
  - `file.import { path, x?, y?, center? }`：SVG 转为可编辑 Frame，图片转为图片图层。
  - `file.export { ids?, format: "png"|"webp"|"svg"|"pdf", scale?, path }` 与 `file.exportSvg`、`file.exportFramesPdf`。
- **工具、选区、页面与属性命令**：
  - 工具切换：`tool.move`、`tool.hand`、`tool.frame`、`tool.rectangle`、`tool.ellipse`、`tool.line`、`tool.arrow`、`tool.text`、`tool.pencil`。
  - 选区与编辑：`select.set { ids }`、`select.none`、`edit.undo`、`edit.redo`、`edit.delete`。
  - 页面：`page.add { name? }`、`page.select { id | index }`、`page.setBackground { color }`。
  - 节点属性 `node.set { id?, props: { name, visible, locked, opacity, x, y, width, height, rotation, fill, stroke, strokeWeight, cornerRadius, effects, characters, fontFamily, fontSize, fontWeight, textAlign } }`；其中模糊效果 tag 为 `"layerBlur"` / `"backgroundBlur"`（`{ "type": "layerBlur", "radius": r }`），阴影为 `"dropShadow"`（`{ "type": "dropShadow", "color": ..., "offset": [x, y], "radius": r }`）。
- **`canvas-bridge` 背景渲染修正**：新增 `RenderBackground::{PageDefault, Transparent, Solid(DocumentColor)}`；正式工作台与截图美化模式默认 `PageDefault`（向 `figcraft_render::Options.background` 传 `None`，使文档 `Page.background` 生效，不再覆盖美化背景为透明）；M2 POC 示例显式启用 `Transparent` 与调试状态栏。

## M4b GPUI Kit 0.13.0 图表/表格/表单/弹窗与常驻窗口 API 核对（2026-12-13）

核对锁定版本：`gpui-kit =0.13.0`（`gpui-component 0.13.0`、`gpui-base 0.13.0`、`gpui-pre 0.3.16`、`gpui-pre-windows 0.3.16`）。

### 图表 (`gpui_kit::component::chart::{LineChart, AreaChart}`)
- **`LineChart<T, X, Y>`**（`gpui-component-0.13.0/src/chart/line_chart.rs`）：
  - `LineChart::new(data: impl IntoIterator<Item = T>)`
  - 链式配置：`.id(impl Into<ElementId>)`、`.x(|d: &T| X)`、`.y(|d: &T| Y)`、`.stroke(impl Into<Hsla>)`、`.name(impl Into<SharedString>)`、`.natural()` / `.linear()` / `.dot()`、`.y_domain(min, max)`、`.point_count(usize)`、`.y_axis(bool)`、`.y_tick_count(usize)`、`.y_tick_format(|v: f64| SharedString)`、`.x_axis(bool)`、`.x_tick_count(usize)`、`.grid(bool)`、`.appear(bool)`（实时监控曲线必须关闭 `.appear(false)` 避免每次刷新重播入场动画）。
- **`AreaChart<T, X, Y>`**（`gpui-component-0.13.0/src/chart/area_chart.rs`）：
  - 支持多序列叠加：多次调用 `.y(|d| ...)` / `.stroke(Hsla)` / `.fill(Background)` / `.name(...)` 按索引配对。
  - 共享坐标轴与显示方法：`.id(...)`、`.y_domain(min, max)`、`.point_count(usize)`、`.y_axis(true)`、`.y_tick_format(...)`、`.x_tick_count(...)`、`.natural()` / `.linear()`、`.appear(false)`。

### 表格与虚拟列表 (`component::table`、`component::virtual_list`)
- **无状态组合表格 (`component::table::{Table, TableHeader, TableBody, TableRow, TableHead, TableCell}`)**（`gpui-component-0.13.0/src/table/table.rs`）：
  - `Table::new().id(id).with_size(Size::Small).child(TableHeader::new()...).child(TableBody::new()...)`。
- **数据表格 (`DataTable` / `TableState` / `TableDelegate` / `Column`)**（`gpui-component-0.13.0/src/table/{data_table,delegate,state,column}.rs`）：
  - `TableState::new(delegate, window, cx)` 与 `DataTable::new(&state).stripe(true).bordered(true)`。
- **虚拟列表 (`component::{v_virtual_list, VirtualList, VirtualListScrollHandle}`)**（`gpui-base-0.13.0/src/virtual_list.rs`）：
  - `v_virtual_list(cx.entity(), id, item_sizes: Rc<Vec<Size<Pixels>>>, |view, range: Range<usize>, window, cx| -> Vec<R>)`；配合 `.track_scroll(&scroll_handle)` 实现大列表零全量渲染与 `scroll_handle.scroll_to_item(ix, ScrollStrategy::Center)` 键盘跟随滚动。

### 表单、开关、下拉、滑块、弹窗与通知
- **`Switch`**（`component::switch::Switch`，`gpui-component-0.13.0/src/switch.rs`）：
  - `Switch::new(id).checked(bool).label(text).with_size(Size::Small).on_change(|checked: &bool, window, cx| ...)`（受控组件，回调中写状态并 `cx.notify()`）。
- **`Select` / `SelectState` / `SearchableVec`**（`component::select::{Select, SelectState, SelectEvent, SelectItem, SearchableVec}`，`component::IndexPath`，`gpui-component-0.13.0/src/select.rs`）：
  - 自定义选项实现 `SelectItem`（`type Value: Clone + PartialEq`、`fn title(&self) -> SharedString`、`fn value(&self) -> &Self::Value`）。
  - `SelectState::new(SearchableVec::new(items), selected: Option<IndexPath>, window, cx).searchable(true)`；读取 `.selected_value()`；程序更新 `.set_selected_value(&val, window, cx)`；订阅 `SelectEvent::Confirm(Option<Value>)`；渲染 `Select::new(&state).with_size(Size::Small)`。
- **`Slider` / `SliderState` / `SliderEvent` / `SliderValue`**（`component::slider::*`，`gpui-base-0.13.0/src/slider.rs`）：
  - `SliderState::new().min(f32).max(f32).step(f32).default_value(f32)`；更新 `.set_value(val, window, cx)`；读取 `.value().end()`；订阅 `SliderEvent::Change(SliderValue)` / `SliderEvent::Release(SliderValue)`；渲染 `Slider::new(&state)`。
- **`Dialog` / `AlertDialog` 与 `WindowExt`**（`component::{WindowExt, dialog::{Dialog, AlertDialog, DialogButtonProps}}`，`gpui-component-0.13.0/src/window_ext.rs`）：
  - `window.open_alert_dialog(cx, |alert, _, _| alert.confirm().title(...).description(...).show_cancel(true).on_ok(|_, window, cx| { ...; true }))`（源码 `alert_dialog.rs:97`，无 `.warning()` 方法）。
  - `window.open_dialog(cx, |dialog, window, cx| dialog.title(...).width(px(...)).child(...).on_ok(...))`、`window.close_dialog(cx)`。
- **Toast 通知 (`component::notification::{Notification, NotificationType}`)**（`gpui-component-0.13.0/src/notification.rs`）：
  - `window.push_notification(Notification::success("..."), cx)` / `Notification::info(...)` / `Notification::warning(...)` / `Notification::error(...)`（默认自动隐藏）。
- **主题与字体热切换 (`component::theme::{Theme, ThemeMode}`)**（`gpui-component-0.13.0/src/theme/mod.rs`）：
  - `Theme::change(ThemeMode::Light | ThemeMode::Dark, None, cx)`、`Theme::sync_system_appearance(Some(window), cx)`、`Theme::update(cx, |theme| { theme.font_family = font.into(); })` 自动同步 `gpui-base` 并调用 `cx.refresh_windows()`。

### GPUI 图像与常驻窗口生命周期
- **本地图像直接渲染 (`gpui::img`)**（`gpui-pre-0.3.16/src/elements/img.rs`）：
  - `img(path_buf)` 或 `img(Arc<RenderImage>)` 直接读取本地磁盘或内存图像渲染，支持 `.object_fit(ObjectFit::Contain | ObjectFit::Cover)`，完全无需旧版 `media_protocol`。
- **关闭主窗最小化到托盘 (`Window::on_window_should_close`)**（`gpui-pre-0.3.16/src/window.rs:7845`、`gpui-pre-windows-0.3.16/src/events.rs:318`）：
  - `window.on_window_should_close(cx, move |window, cx| -> bool { ... })` 返回 `false` 时 Windows `WM_CLOSE` 立即返回 `Some(0)` 不销毁窗口，配合 Win32 `ShowWindow(hwnd, SW_HIDE)` 隐藏至托盘；再次打开时 `ShowWindow(hwnd, SW_SHOW / SW_RESTORE)` + `SetForegroundWindow` 即时恢复，退出时置位退出标志返回 `true` 并调用 `cx.quit()`。
- **浮窗失焦自动隐藏 (`Context::observe_window_activation` + `Window::is_window_active`)**（`gpui-pre-0.3.16/src/app/context.rs:410`）：
  - 订阅窗口激活变化，当 `!window.is_window_active()` 时自动关闭 Quick Paste 或托盘菜单浮窗。
