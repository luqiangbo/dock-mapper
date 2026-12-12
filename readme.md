# DockMapper

Windows 个人桌面工具的纯 Rust 重构工作区。当前完成 M0、M1：底层模块已去 Tauri 化；普通启动暂时不显示窗口，工作台和完整界面装配留 M2–M4。

| 模块 | 内容 |
| --- | --- |
| platform-win32 | DXGI/GDI 抓屏、元素探测、原生贴图、热键、剪贴板监听、Quick Paste 原生操作、按键映射、遥测、托盘 |
| storage | 共享 SQLite、截图历史与缩略图、剪贴板历史、贴图归档与分组、配置、日志 |
| ocr-translate | 内置 PP-OCRv6_small 本地 OCR/坐标块、二维码、多源与 AI 分块翻译、术语表 |
| core-session / canvas-bridge / recorder / app-ui | 后续里程碑的依赖骨架，尚未实现相应功能 |

保留并提交 Cargo.lock；ort 与 ort-sys 固定为 2.0.0-rc.12。使用 Windows MSVC / Rust 1.100.1。

```powershell
New-Item -ItemType Directory -Force target/debug/build/examples,target/debug/build/deps | Out-Null
cargo check --workspace --locked
cargo test --workspace --locked
# 显式运行真实模型推理；日常测试保持 ignored
cargo test -p ocr-translate --test model_inference --locked -- --ignored --nocapture
```

开发期从 resources/ocr 读取模型；部署时资源位置为 exe_dir/resources/ocr，数据根目录为 exe_dir/data。独立部署运行时依赖打包尚未验证。仓库不再包含 Tauri、React、WebView 前端或旧自动发布脚本。

架构约束见 [AGENTS.md](AGENTS.md)，执行手册见 [REFACTOR_PLAN.md](docs/REFACTOR_PLAN.md)，实际 API 与 DLL 核对见 [API_NOTES.md](docs/API_NOTES.md)，M1 实测结果见 [M1_REPORT.md](docs/M1_REPORT.md)。
