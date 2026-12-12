# DockMapper v2 项目规则

## 适用范围

本文件适用于整个仓库。子目录存在更具体的 `AGENTS.md` 时，以更近的规则为准。

## 外部项目学习与重构

最新用户指令：取消“≥80% 来源审计”门槛，默认截图后端使用 Craft；先读 `docs/craft-backend-default.md`。旧 P0/比例审计仅作历史，不得以该门槛阻止接入或将默认恢复成 Legacy。默认后端的兼容表示、平台适配及未验证项必须如实说明。

开始外部源码学习、复用或编辑器重构前，先读根 `readme.md` 的“项目学习与重构约定”和 `docs/storytold-craft-source-study.md`。当前学习来源仅限 storytold 的 PhotoCraft、VectorCraft、FigCraft、LightCraft；此前候选调研为历史记录，不再作为新接入依据。既有实现与基础依赖不因该规则自动删除。实现与验收状态须分别记录，不能把学习计划写成已实现能力。

## 项目概况

- 目标平台为 Windows 11 x64，使用 PowerShell，不使用 WSL。
- 桌面端已重构为 **100% 纯 Rust** 三层 Cargo Workspace（零 Tauri / 零 WebView2 / 零 Node 前端工具链）：
  - `crates/dock-mapper-core`：领域核心（原子 JSON 设置 `config.json`、SQLite + FTS5 `dockmapper.db`、PNG/缩略图截图历史、DXGI/GDI 截屏、INT8 离线 PaddleOCR、多服务商翻译、按键映射 ScancodeMap、网络与硬件遥测、`EventBus`）。
  - `crates/dock-mapper-native-win`：轻量 Win32 + Direct2D/DirectWrite 原生外壳（无焦点顶层任务栏挂件、2×3 自绘 D2D 托盘卡片菜单、原生分层贴图、点击穿透按键 HUD、单实例、全局热键、注册表自启、签名更新器）。
  - `crates/dock-mapper-gpui`：基于 `gpui-kit 0.13`（`gpui` + `gpui-component`）的 GPU 加速主窗口配置中心、快速粘贴弹窗、历史大图预览与零拷贝截图标注浮层（`QuitMode::Explicit`，关闭窗口即释放 GPU 资源后台常驻）。
- 截图、OCR、贴图和配置数据默认只在本机处理；不擅自增加云端依赖或遥测。

## 实现与性能约束

- 所有轻量常驻浮层（任务栏挂件、托盘 2×3 卡片菜单、贴图、按键 HUD）使用原生 Win32 + Direct2D 分层窗口（`WS_EX_LAYERED` + `UpdateLayeredWindow`），绝不引入 WebView2。
- 托盘卡片菜单必须使用 `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE` + 打开保护窗（≥ 120ms）+ 临时低级鼠标/键盘钩子关闭，禁止依赖 `WM_ACTIVATE(WA_INACTIVE)` 失焦秒关。
- 任务栏挂件禁止跨进程 `SetParent` 嵌入 `Shell_TrayWnd`；使用无焦点顶层分层窗 + 安全区滞后防抖 + 全屏应用避让 + `TaskbarCreated` 自愈。
- 网络采样不得因窗口短暂隐藏而重置计数基线；单网卡瞬时异常应降级跳过并刷新，不得令整轮采样离线。
- OCR 模型相关测试必须标记 `#[ignore]`；不得在常规验证中初始化模型。

## OCR 模型更新与 INT8 量化流程

内置离线 OCR 模型位于 `resources/ocr/`，仓库中保存的是动态 INT8（`QUInt8` + `per_channel=True`）量化产物（约 8 MB）。升级上游 PaddleOCR / RapidOCR ONNX 模型时：

1. 将新下载的上游 FP32 ONNX 模型与对应字典文件放入 `resources/ocr/`（若文件名变更，同步更新 `crates/dock-mapper-core/src/ocr.rs`）。
2. 先试跑量化与相似度校验：
   ```powershell
   uv run --with onnx --with onnxruntime python scripts/quantize-ocr-models.py --dry-run
   ```
3. 校验通过后就地转换，并更新 `resources/ocr/NOTICE.md` 的 SHA-256 哈希。

## 测试与交付证据

- 修改代码后在仓库根目录执行：
  - `cargo check --workspace`
  - `cargo test --workspace -- --skip model`
- 不在常规验证中运行 OCR 模型初始化测试。
- 交付结论需分别报告静态检查、自动化单元测试及 Windows 11 真机交互验收情况；未做真机交互验证时须明确列出待人工确认的最短路径。
