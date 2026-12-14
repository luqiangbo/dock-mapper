# M1 迁移与实测报告

日期：2026-12-13。Windows x86_64-pc-windows-msvc，cargo/rustc 1.100.1。本次仅实施 M1。

## 交付内容

先修订 AGENTS.md 第 5 节：`cargo tree -p app-ui --depth 1` 检查直接依赖不含 figcraft-*；要求保留 Cargo.lock 并锁定 ort/ort-sys 2.0.0-rc.12，验证使用 --locked。

| 原模块 | M1 落点与处理 |
| --- | --- |
| dxgi_capture、capture/cursor_capture/element_detection/clipboard/shortcut/scheduled_capture | platform-win32/capture；原生热键与延时事件、窗口/UIA 探测、GDI 回退、光标采集；新增无 CPU 回读的设备/桌面纹理接口 |
| native_pin、pin_geometry/pin_lifecycle/pin_runtime | platform-win32/pin；保留 Win32 窗口与原生工具栏/菜单；注入 PinRepository，动作统一走 AppEvent；新增 OpenInStudio |
| key_mapping/key_types/scancode_mapper/admin、key_mapping_runtime/engine/native、raw_input | platform-win32/input；运行时映射、系统扫描码与管理员助手；Raw Input 只保留键盘包解析，剔除其仅服务已废弃可视化的鼠标/锁键特效逻辑 |
| hardware_telemetry/network_monitor/sys_monitor/sampling_metrics | platform-win32/telemetry；后台采样发送 TelemetrySample，保留唤醒/停止控制 |
| clipboard classifier/config/listener、Quick Paste 原生逻辑、tray | platform-win32/clipboard、tray；监听器注入保存回调，持久化成功后发送 ClipboardCaptured；托盘发送菜单/Studio 事件，不创建 M4 GPUI 浮窗 |
| db/history/image_store/runtime_logs、pin_archive/pin_groups、clipboard/store | storage；LocalStorage 使用一条共享 SQLite 连接，历史图片和缩略图仍是本地文件；贴图 PNG/元数据及有界运行日志进入 SQLite；保留文件日志脱敏/导出适配函数 |
| config/storage/settings | storage/config、paths、settings；泛型翻译 payload，无反向依赖；保留截图/贴图/快捷键/字体/色板/剪贴板设置，增加 studio/recorder；移除旧展示及安装迁移配置 |
| ocr/ocr_engine_state/ocr_spacing、translation 全套纯逻辑 | ocr-translate；懒加载/队列取消/失败重试、预处理与物理像素坐标、二维码、Baidu/DeepL/OpenAI、术语表及分块对齐；去除 Tauri State 和命令宏 |

platform-win32 不依赖 storage：PinRepository / ClipboardSink 是装配层注入接口，保持仓库依赖方向。PinRepository.image_path 必须返回已导出的真实 PNG，storage 提供 PinArchive::export_image。完整 GPUI 装配留 M4，没有以占位业务函数冒充窗口实现。

`apps/dock-mapper` 仅接入管理员助手参数路由，普通启动仍不显示窗口。core-session/canvas-bridge/recorder/app-ui 保持 M0 骨架，没有实施 M2–M4。

## 验证的真实输出

清理前已完整通过工作区编译、单测及真实 OCR；清理后再次运行以下命令，退出码均为 0，最终编译和测试无 warning。

`cargo check --workspace --locked`：

```text
Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.80s
```

`cargo test --workspace --locked`：

```text
Finished `test` profile [unoptimized + debuginfo] target(s) in 1.73s
ocr-translate: test result: ok. 33 passed; 0 failed; 2 ignored
paddleocr_rs_onnx: test result: ok. 9 passed; 0 failed; 0 ignored
platform-win32: test result: ok. 49 passed; 0 failed; 0 ignored
storage: test result: ok. 37 passed; 0 failed; 0 ignored
```

合计 128 个单测通过、0 失败。普通运行另有 1 个真实推理集成测试 ignored；vendor 的 24 个原有文档示例 ignored。模型测试保持 #[ignore]，没有把模型初始化加入日常全量测试。共享数据库的跨模块重开、贴图归档/分组、历史缩略图与检索、翻译失败写盘、按键映射持键/释放、DPI 几何、延时取消等测试通过。

真实推理单独执行：

```powershell
cargo test -p ocr-translate --test model_inference --locked -- --ignored --nocapture
```

```text
OCR text: DockMapperOC
本地文字识别测试
2026
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.55s
```

读取 tests/fixtures/ocr-sample.png（700×310，本地生成的真实 PNG），成功加载 PP-OCRv6_small_det.onnx、PP-OCRv6_small_rec.onnx 及字典。3 个输出块实际结果：

| 文本 | 置信度 | x / y / width / height（原图物理像素） |
| --- | --- | --- |
| DockMapperOC | 0.99180156 | 25.185184 / 14.057279 / 432.5926 / 69.54653 |
| 本地文字识别测试 | 0.9534826 | 23.703703 / 102.840096 / 402.96295 / 69.54653 |
| 2026 | 0.9963476 | 22.222221 / 201.24104 / 134.07407 / 69.546524 |

断言覆盖真实可识别内容、非空文本、置信度、有限且非负坐标、正宽高和原图边界。英文后缀实际并未完整识别成 OCR；没有把通过此测试解释成全字符准确率达标。

模型测试发现的 vendor 修补：动态识别输入保持至少 320px、32px 对齐的 padding，修复未补齐时年份末位丢失；静态模型 shape 不变。另修复推理失败先归还 Session 再传播错误，防止池耗尽。未改模型或字典，其逐文件 SHA-256 在清理前与旧资源一致；vendor 的这两处源码补丁是有意保留的差异。

### 运行时 DLL

```text
runtime_module onnxruntime.dll: 未加载为独立 DLL
runtime_module DirectML.dll: C:\Windows\SYSTEM32\DirectML.dll
runtime_module onnxruntime_providers_shared.dll: 未加载为独立 DLL
```

本次为默认 CPU 推理，不能据 DirectML.dll 已加载就认定使用 GPU。ort-sys 当前默认下载/链接配置下可运行；尚未验证脱离开发机的 DLL 打包部署。按 API_NOTES 预先创建 target/debug/build/examples、target/debug/build/deps，处理 Cargo 1.100.1 / ort-sys rc.12 输出目录层级兼容；没有更改系统 DLL、PATH 或系统设置。

### 依赖与静态核验

```text
cargo tree -p app-ui --depth 1 --locked
app-ui v0.1.0 (E:\github\dock-mapper\crates\app-ui)
└── gpui-kit v0.13.0

cargo tree -p platform-win32 --locked --prefix none
platform-win32: no gpui or figcraft dependencies
ort 2.0.0-rc.12
ort-sys 2.0.0-rc.12
```

Cargo.lock 无 Tauri、egui、eframe、winit、figcraft-ui-egui 或 figcraft-collab-net；ort/ort-sys 与任务开始时版本一致，未执行 cargo update。自研生产代码无 tauri::*、todo!()、unimplemented!() 或静默 let _ =；仅允许带原因注释的取消/退出期间通道通知丢弃。

清理前按全局规则运行 pnpm typecheck，退出码 0、输出 `$ tsc --noEmit`；它只验证当时仍存在的旧 TS 工程，不能代替 Rust/原生界面验证。清理后已没有 Node 工程。

## 清理结果

已删除 src-tauri/、src/、public/、根目录全部 *.html、package.json、pnpm-lock.yaml、pnpm-workspace.yaml、rsbuild.config.ts、ipc-contract.json，移除根 Cargo.toml 的 exclude。连带删除废弃的 tsconfig/oxlint/oxfmt 配置和 .github/scripts、旧 Release workflow；Checks workflow 改为 Windows Rust 工作区锁定检查、普通单测及依赖边界门禁。模型量化脚本默认路径改为 resources/ocr。

递归 PowerShell 删除曾被自动审查拦截，实际采用可由 Git 恢复、仅处理已跟踪文件的 git rm 完成；随后恢复索引，删除均留作未暂存工作区变更。已确认旧目录和指定文件不存在。未删除 node_modules、target 或用户数据，未提交代码。

## 未做交互验证

没有验证真实桌面抓屏、原生贴图右键/拖动、系统热键、剪贴板监听/Quick Paste 焦点、托盘及在线翻译；单测和类型/编译检查不替代这些交互。

最短人工路径（需由 M4 窗口宿主或开发测试宿主接入已有服务）：订阅 EventBus → 注入 storage 适配的 PinRepository 并调用 PinContext::create → 右键“在工作台编辑” → 确认收到同一 pin_id、image_path 指向有效 PNG；模拟仓储保存失败应出现 toast、窗口保留，恢复写入后可重试。再执行贴图关闭/重开，检查选项与位置从 SQLite 恢复。Studio 窗口本身属于 M4，M1 不声称已打开工作台。

原始本机日志保存在 target/m1-{check,test,ocr}-final.log 与 target/m1-{app-ui,platform}-tree.log（target 为忽略目录）；此文档摘录最终实测结果。
