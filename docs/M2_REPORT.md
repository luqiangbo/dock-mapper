# M2 实现与验证记录

日期：2026-12-13；Windows / PowerShell。范围仅 M2，未实现 M3 录屏和 M4 业务页面；普通应用入口仍由后续阶段装配。已完整阅读 AGENTS.md、REFACTOR_PLAN.md、API_NOTES.md，并核对锁定 checkout/registry 源码。

## 交付内容

- `core-session`：`Mutex<figcraft_engine::Session>` 独占文档、选择和历史；SessionPort 的 JSON 命令入口、只读 Arc 快照、指针 revision 前后比较；失败返回 Result。共享协议在这里定义，canvas-bridge 再导出，避免循环依赖。
- 截图底图以真正的 Frame + image fill 注入。`capture.beautify` 支持 soft/dark/flat，修改圆角、阴影和页面背景；flat 清除阴影。`capture.translate` 校验 OCR 块，物理像素除采集 DPI 加 Frame 原点，采样框外背景，创建 TranslationLayer 组、遮罩矩形和固定宽度自动换行文本，按原文/译文字符比缩小字号。整个列表一次撤销，失败回滚。
- PNG 与剪贴板共用 `export_rgba`：渲染后 `to_srgb`、`to_rgba8`，输出 straight RGBA。core-session 接受剪贴板 sink，canvas-bridge 接到 platform-win32，维持依赖方向。CPU 导出调用方应在后台执行。美化页面背景为文档属性；桥接预览为 alpha 对照显式覆盖成透明。
- 后台线程长期持有 `Retained::default()`；任务与结果各一个槽，尚未执行的任务直接覆盖，结果保留最新已完成帧；UI 拒绝倒序、重复和未来代际。已完成帧允许落后于最新请求并按实际 View 重投影，避免连续输入使所有完成帧失效。停止时唤醒线程，不在 UI 线程等待正在执行的 CPU 帧，完成当前帧后释放 Retained。
- 像素转换在副本上先转 sRGB，再选择预乘直出或 `figcraft_render::to_rgba8`，最后 R/B 交换为 BGRA。`RenderedFrame.actual_view` 保存 renderer 返回的实际像素对齐 View；GPU 重投影使用该 View 的 origin/scale/size，包含 zoom × DPI。
- `GpuImageSlot` 替换帧和 `cx.on_release` 清槽都调用 `cx.drop_image`。未上传到 atlas 的后台过期帧仅释放 CPU Arc。
- `overlay.rs` 用 GPU quad 绘制四块蒙版、探测框、OCR 高亮、悬停/选择框、八手柄和对齐线，不写入文档。
- 鼠标左键、悬停、双击派发给引擎；右/中键和空格+左键在桥接层平移。支持 Ctrl+滚轮锚点缩放，边界外松开结束拖拽，120ms 停顿后补 Full 帧。Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z 走同一引擎历史。
- `session_from_bgra` 接收 M1 DXGI 的 BgraFrame，生成 RawCapture 与同源 CoreSession，供截图模式先显示原始帧、再显式切入引擎渲染。未接入 M4 热键/窗口路由。

## 真实 API 补充

最重要的运行时修正：锁定版 `render_one` 在 `Options.background=None` 时回退 Page 背景；它与上游字段注释中的“None = transparent”不一致。初次 POC 截图发现白/黑底合成会被页面底色遮挡后，读取源码确认并改为 `Some(Color::TRANSPARENT)`，同时增加透明像素断言。其他核对见 [API_NOTES.md](API_NOTES.md) 的 M2 小节。

没有新增 figcraft-color 包依赖：使用同 rev 的 `figcraft_doc::color` 再导出。Cargo.lock 仅增加 core-session/canvas-bridge 对已经锁定包的依赖边，没有升级包版本；ort / ort-sys 仍为 `2.0.0-rc.12`。

## POC 启动和观察方法

```powershell
cargo run -p canvas-bridge --example poc_canvas --locked
```

窗口生成一张 3840×2160 合成测试底图，叠加圆角矩形、半透明彩色投影、箭头、矢量三角形、跨越底图边缘的半透明测试块，以及模拟 OCR 框、探测框、对齐线和选择手柄。默认 Straight（解除预乘）；初始及复位时适配整个测试场景。实际输出帧按窗口物理尺寸生成，放大窗口可压测 4K 级输出。

| 操作 | 可观察结果 |
| --- | --- |
| B | 白底/纯黑背景切换，文档保持不变 |
| P | Premultiplied / Straight 切换，提交新帧；上方显示当前模式 |
| R | 重置视口并重新请求 Full 帧，也可用于渲染失败后重试 |
| 右键 / 中键 / 空格+左键拖动 | 画布立即 GPU 重投影；后台追上后更新图像 |
| Ctrl+滚轮 | 以鼠标为中心缩放，上方显示缩放比与帧代际 |
| 左键拖动圆角矩形或箭头 | 引擎修改节点；选择框、历史与渲染来自同一个 Session |
| Ctrl+Z / Ctrl+Y | 撤销/重做引擎操作 |

关闭后再运行会重新生成干净测试文档，不保存合成内容；窗口/线程创建、文档、指针和渲染错误有状态文字或日志，不静默当成成功。

## 自动检查

| 命令 / 检查 | 最终结果 |
| --- | --- |
| `cargo check --workspace --locked` | 通过，无新增编译 warning |
| `cargo test --workspace --locked` | 通过：137 passed，0 failed，27 ignored；M2 新增 9 个测试全部通过 |
| `cargo test --locked -- --skip model` | 通过；不初始化 OCR 模型 |
| `cargo tree -p app-ui --depth 1 --locked` | 通过，直接依赖只有 gpui-kit；M4 尚未装配 |
| `cargo tree -p platform-win32 --locked` | 通过，无 gpui/figcraft |
| `cargo tree --workspace --locked --prefix none` 禁止包扫描 | 无 egui、eframe、winit、figcraft-ui-egui、figcraft-collab-net |
| ort / ort-sys 锁版本核对 | 两者均保持 2.0.0-rc.12，无 cargo update |
| `git diff --check` | 通过 |
| 生产占位 / 静默吞错扫描 | M2 无 todo!、unimplemented! 或 let _ =；全仓其余 let _ = 为 M1 已注释的通道通知例外 |
| `pnpm typecheck` | 无法执行：当前纯 Rust 仓库没有 package.json/typecheck 脚本，pnpm 返回 Command "typecheck" not found；未恢复 TS 工程 |

覆盖：125% / 150% / 200% DPI 与非零 Frame 原点，实际 View 重投影及 DPI 差异，代际丢弃，真实 worker 的突发任务覆盖/无效任务/透明背景，R/B 与 alpha 保留，截图注入、美化、翻译组的坐标及单步撤销/重做，命令失败回滚、非法 JSON、覆盖层不改文档，sRGB/P3 导出和剪贴板错误传播。worker 回归测试还会阻塞首帧完成通知，持续提交第 2–25 代，验证第 1 代已完成帧不被新请求抹去，且下一次只渲染第 25 代。

## POC 实测与验收边界

初次启动已确认进程有响应、使用 AMD Radeon(TM) Graphics / Direct3D 11.1，PrintWindow 能取得实际窗口画面，圆角、投影、箭头、三角形、OCR 框与中文状态栏可见。上游 gpui-kit 输出 `gpui-kit-font-that-is-not-installed` 字体探测 warning；实际中文显示正常。

已通过原生窗口消息和 PrintWindow 做程序化窗口交互与实图检查，不接管用户全局键鼠；截图辅助进程只临时设置自身线程 DPI 上下文并恢复，未更改系统 DPI 设置：

- 主显示器查询为 3840×2160，POC 使用 150% DPI。正常大小窗口完整截图 1942×1329；放大压力窗口截图 3866×2186，客户区 3844×2130，减去 66px 状态区后，画布为约 3844×2064 的 4K 级输出。
- 四种组合（白/黑 × Premultiplied/Straight）均实图查看。右下半透明彩色投影在白底预乘直出时偏灰黑；Straight 恢复蓝色渐变，黑底也能看到彩色半透明投影，未观察到额外黑色描边。因此默认设为 Straight，保留 P 键对照。该结论限当前 AMD/D3D11 后端。
- 30.06 秒连续右键平移，每 50ms 投递移动事件；过程中截图显示完成帧/请求代际为 `303/331`，证实 CPU 帧持续交付并替换 atlas 图像，而非只移动最初一张纹理。停止后恢复就绪。最初压力测试发现的“完成帧必须等于最新请求”饥饿问题已修复并加入上述回归测试。
- 左键节点拖动实图确认节点和八手柄发生变化，最终显示 `541/541` 就绪；OCR 覆盖框仍保留其独立世界坐标。多次关闭并重启 POC 均重新生成合成场景；测试窗口最终已关闭。
- 通过 `Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory` 对 POC 单进程取样，结果如下。GPU 有初始纹理分配/预热增长，随后进入平台期；没有把前 10 秒的正常增长隐去，也没有用仅 GPU 重投影的旧实现数据证明纹理回收。

| 时间（秒） | DedicatedUsage（MiB） | SharedUsage（MiB） |
| --- | ---: | ---: |
| 0 | 5.92 | 154.54 |
| 5 | 6.06 | 193.91 |
| 10 | 6.20 | 226.85 |
| 15 | 6.20 | 226.85 |
| 20 | 6.20 | 226.85 |
| 25 | 6.20 | 226.85 |
| 结束后 | 6.20 | 226.85 |

原始本机证据留在被 git 忽略的 `target/`：`m2-final-tests.log`、`m2-skip-model-tests.log`、`m2-gpu-pan-final.log`、`m2-*-full.png`、`m2-4k-during-pan.png`、`m2-restored-after-node.png`。这些是本次运行产物，不是 CI 的替代品。

未做交互验证的部分：真人 Ctrl+滚轮缩放、同时交替缩放/拖节点 30 秒并肉眼观察 Windows 任务管理器；真实多显示器跨 DPI 拖动；系统剪贴板粘贴及真实 DXGI→窗口路由闭环。后者路由属于 M4，当前 M2 提供接入接口。已执行程序化平移/节点输入和图像对照，不把它们表述为上述真人验收全部通过。

最短人工验收：运行上面的命令，按 B/P 比较右下投影；Ctrl+滚轮缩放并左右拖动节点/画布持续 30 秒，同时查看该进程的 GPU 专用/共享内存是否预热后稳定；移出窗口后松开鼠标确认不粘手；关闭重开确认场景干净。M2 代码、自动门禁和上述程序化 POC 检查已交付，完整真人 POC 验收仍待这条路径确认。
