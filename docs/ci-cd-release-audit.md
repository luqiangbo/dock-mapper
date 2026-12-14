# CI/CD 与发版优化反馈评估文档

> 本文档基于当前仓库干净基线只读排查生成，供人工审核后决定具体修改方案。

---

## 1. 当前基线与 CalVer 发版链路现状

### 1.1 工作流拓扑与触发器
- **`.github/workflows/checks.yml`**
  - **触发器**：`push`（`main`）、`pull_request`、`workflow_dispatch`、`workflow_call`。
  - **Job**：单 Job `quality`（`windows-latest`，Rust `1.100.1`，`swatinem/rust-cache@v2` `key: windows-x86_64`），依次执行：预建 `target/debug/build/{examples,deps}`、`cargo check --workspace --locked`、`cargo test --workspace --locked`、依赖边界校验（`app-ui` 不直接依赖 `figcraft-*`，`platform-win32` 不依赖 `gpui`/`figcraft-*`）。
  - **并发控制**：`group: checks-${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}`，`cancel-in-progress: true`（`.github/workflows/checks.yml:17-19`）。
- **`.github/workflows/release.yml`**
  - **触发器**：`push`（`main`，无 `paths-ignore`）、`workflow_dispatch`（可选 `version` 覆盖）。
  - **DAG**：`validate`（`uses: ./.github/workflows/checks.yml`）→ `build-release`（`windows-latest`，`concurrency: dockmapper-release` / `cancel-in-progress: false`）→ `submit-winget`（`ubuntu-latest`，`concurrency: dockmapper-winget` / `cancel-in-progress: false`）。
- **CalVer 分配逻辑**（`.github/workflows/release.yml:38-63`）
  - 东八区日期 `Year.(Month * 100 + Day)`，扫描 `git tag -l "v$datePart.*"` 取最大 patch + 1，生成 `version`（如 `2026.1207.1`）与 `tag`（`v2026.1207.1`）。
  - 通过 `softprops/action-gh-release@v2` 发布 Release（标题 `DockMapper v<version>`），上传 `dock-mapper_<version>_x64-setup.exe` 与 `dock-mapper-win64-<version>.zip`。
  - 若配置了 `WINGET_TOKEN`，由 `vedantmgoyal9/winget-releaser@main` 提交 `luqiangbo.DockMapper` 更新。

---

## 2. 发现的实际缺陷与风险清单

### P0（高危：直接导致发版竞态或误取消）
1. **被 `release.yml` 复用调用时，`checks.yml` 的 `cancel-in-progress: true` 会误取消正在进行的发版校验**
   - 位置：`.github/workflows/checks.yml:17-19`、`.github/workflows/release.yml:17-19`
   - 原因：当 `release.yml` 通过 `workflow_call` 调用 `checks.yml` 时，`github.workflow` 为 `Release`，`github.ref` 为 `refs/heads/main`。连续向 `main` 推送两次提交时，第二次的 `validate` 会直接取消第一次仍在运行的 `validate`；若第一次已经进入 `build-release`，第二次又可能与第一次形成跨阶段并发。
2. **缺少顶层 `concurrency`，连续推送 `main` 时虽不会因 `build-release` 并发算重号，但存在 `submit-winget` 与下一轮 `build-release` 交错风险**
   - 位置：`.github/workflows/release.yml:25-27`、`.github/workflows/release.yml:94-96`
   - 原因：当前 `build-release` 内部将“算号（`git tag -l`）”与“发布（`action-gh-release` 推送 Tag）”放在同一个 Job 中，且该 Job 设有 `concurrency: dockmapper-release`（`cancel-in-progress: false`），因此**单靠当前拆法不会出现两次 `build-release` 同时算重号**；但如果未来拆分 `build` 与 `publish`、或 `build-release` 完成后下一轮立即开始而上一轮 `submit-winget` 仍在排队，顶层统一 `concurrency`（`cancel-in-progress: false`）才能保证整条发版流水线严格串行。

### P1（中危：影响发版噪音、超时挂死或安装体验）
3. **纯文档/配置改动也会触发完整 Release 构建与 Winget PR**
   - 位置：`.github/workflows/release.yml:3-5`
   - 原因：`on.push` 未配置 `paths-ignore`，修改 `README.md`、`docs/**`、`AGENTS.md` 等均会触发一次正式发版和 `winget-pkgs` PR。
4. **所有 Job 均未设置 `timeout-minutes`**
   - 位置：`.github/workflows/checks.yml:14`、`.github/workflows/release.yml:21`、`.github/workflows/release.yml:90`
   - 原因：GitHub Actions 默认超时为 360 分钟（6 小时），若 Windows Runner 卡死或下载挂起会长期占用并发队列并阻塞后续发版。
5. **`installer.nsi` 进程结束等待不足，覆盖写 `dock-mapper.exe` 存在偶发占用失败风险**
   - 位置：`scripts/installer.nsi:50-54`、`scripts/installer.nsi:72-78`
   - 原因：安装与卸载阶段执行 `taskkill /F /IM dock-mapper.exe` 后未做短暂 `Sleep`（如 `Sleep 300`），在句柄释放稍慢的机器上紧接着执行 `File /r` 或 `Delete` 可能触发文件占用错误。
6. **`winget-releaser` 引用浮动分支 `@main`**
   - 位置：`.github/workflows/release.yml:114`
   - 原因：未固定版本号（如 `@v2`）或 commit SHA，上游破坏性变更可能直接导致发版后半段失败。

### P2（低危：可观测性与构建细节）
7. **未生成 `SHA256SUMS.txt` 校验文件**
   - 位置：`.github/workflows/release.yml:86-88`
   - 原因：Release 仅附带 `.exe` 与 `.zip`，缺少统一校验和文件。
8. **`dock-mapper.exe` 未嵌入 Windows `VERSIONINFO` 资源**
   - 位置：`apps/dock-mapper/build.rs:45`
   - 原因：`build.rs` 仅生成 `1 ICON "..."`，未写 `VS_VERSION_INFO`，在资源管理器“属性 → 详细信息”中看不到版本号与产品名（不影响 Winget，仅影响 Windows 文件属性展示）。

---

## 3. 打包与 Winget 专项核查结论

### 3.1 `scripts/installer.nsi` 与 `apps/dock-mapper/build.rs`
- **Winget 卸载注册表版本一致性（通过）**：
  - `scripts/installer.nsi:60-66` 将 `DisplayVersion` 严格写入 `${PRODUCT_VERSION}`，而 `scripts/package-release.ps1:119` 传入的是 CalVer（如 `2026.1207.1`），与 `winget-releaser` 提交的 `version` 完全一致，**不会导致 `winget upgrade luqiangbo.DockMapper` 反复检测到更新**。
  - 同时提供了 `QuietUninstallString`（`"$INSTDIR\Uninstall.exe" /S`），符合 Winget 静默卸载规范。
- **安装/卸载目录与快捷方式（基本健康，有一处小隐患）**：
  - 安装路径为 `$LOCALAPPDATA\Programs\DockMapper`（用户级 `RequestExecutionLevel user`，无需 UAC），注册表写 `HKCU`，卸载时清理开始菜单快捷方式、`$INSTDIR\resources`、`dock-mapper.exe`、`Uninstall.exe` 与注册表项。
  - 唯一隐患即上文 P1-5：`taskkill /F` 后缺少短暂 `Sleep`。
- **`VIProductVersion` 与 `build.rs`**：
  - `installer.nsi` 当前未声明 `VIProductVersion`（无 4 段版本格式报错风险）；若未来添加 `VIProductVersion`，需将 3 段 CalVer（`2026.1207.1`）补 `.0` 转为 4 段（`2026.1207.1.0`），同时保持 `DisplayVersion` 仍为 3 段 `${PRODUCT_VERSION}`。
  - `Cargo.toml` 的 `version = "0.1.0"`（`Cargo.toml:16`）仅作包内默认回退值，发版时被 `package-release.ps1 -Version` 覆盖，不参与 Winget 版本比对。

### 3.2 干净 Windows 机器运行时依赖与 `ort` / `ort-sys` 链接核查
- **结论：当前打包内容完整，不缺少 `onnxruntime.dll`**。
- **源码与产物证据**：
  - `vendor/paddleocr_rs_onnx/Cargo.toml:43` 中 `default = []`，未开启 `directml` / `cuda` 等外部 EP；`ort = "2.0.0-rc.12"` 默认启用 `download-binaries` + `copy-dylibs`。
  - 在 Windows x86_64 MSVC 下，`ort-sys 2.0.0-rc.12` 下载并**静态链接** `onnxruntime.lib` 到主程序（实测本地 `target/release/dock-mapper.exe` 体积为 132.02 MiB / 138,427,904 bytes，`target/release` 中不存在 `onnxruntime.dll`；仅有的 `DirectML.dll` 因未启用 `directml` 特性而在运行时不被加载）。
  - 图标资源已通过 `include_bytes!` 编译内嵌（`apps/dock-mapper/src/main.rs:23`、`crates/platform-win32/src/window_style.rs:34`），因此 `scripts/package-release.ps1:68-70` 只打包 `dock-mapper.exe` + `resources/ocr/*`（det/rec onnx 模型与字典）在干净 Windows 机器上可独立运行。

### 3.3 `action-gh-release` 与 `winget-releaser` 参数核查
- `action-gh-release` 上传文件（`.github/workflows/release.yml:86-88`）：
  - `dock-mapper_${{ steps.version.outputs.version }}_x64-setup.exe`
  - `dock-mapper-win64-${{ steps.version.outputs.version }}.zip`
- `winget-releaser` 参数（`.github/workflows/release.yml:115-119`）：
  - `identifier: luqiangbo.DockMapper`
  - `version: ${{ needs.build-release.outputs.version }}`（无 `v` 前缀，与 `DisplayVersion` 一致）
  - `installers-regex: '_x64-setup\.exe$'`（精确匹配唯一 NSIS 安装包，不匹配 `.zip`，未来新增 `SHA256SUMS.txt` 也不会被误匹配）
- **结论**：参数完全匹配。

---

## 4. 各拟定优化项评估表

| # | 拟定优化项 | 评估结论 | 预期收益 | 潜在风险与注意事项 |
| :-: | :--- | :--- | :--- | :--- |
| 1 | `release.yml` 将 `concurrency`（`cancel-in-progress: false`）提升至顶层，并调整 `checks.yml` 被 `workflow_call` 调用时的并发策略 | **推荐实施** | 彻底消除连续推送 `main` 时 `validate` 被误取消及发版阶段交错的竞态 | `checks.yml` 在 `workflow_call` 场景下应将 `cancel-in-progress` 设为 `github.event_name != 'workflow_call'`（或由调用方控制并发，避免与 `release.yml` 顶层锁冲突） |
| 2 | `release.yml` 的 `push` 增加 `paths-ignore`（`docs/**`、`**.md`、`LICENSE` 等） | **推荐实施** | 避免纯文档提交触发耗时构建、空发 CalVer 版本及刷屏 Winget PR | 需注意若某次提交**只**改文档但仍想手动发版，可通过 `workflow_dispatch` 触发；`paths-ignore` 不影响 `workflow_dispatch` |
| 3 | `checks.yml` 开启 `CARGO_PROFILE_DEV_DEBUG` 并将 `rust-cache` 改为 `shared-key: windows-x86_64-test` | **推荐实施** | 显著减小 Windows PDB 体积与磁盘 I/O、降低 `rust-cache` 压缩/上传耗时 | 建议设为 `CARGO_PROFILE_DEV_DEBUG=line-tables-only`（而非 `0`），在大幅瘦身的同时保留失败测试的文件名与行号回溯；`shared-key` 可让 PR 分支命中 `main` 缓存 |
| 4 | `checks.yml` 将 `cargo test --workspace --locked` 替换为 `cargo nextest run --workspace --locked` | **需调整后实施** | 测试进程级隔离、并行调度更快、输出更清晰 | 经扫描：`apps/` 与 `crates/` **无 `env::set_var`**、**无非 `ignore` 的 doc-test**（`vendor/paddleocr_rs_onnx` 的 doc-test 全为 `ignore`），整体兼容 nextest；但 `crates/recorder/src/webp_sink.rs:214` 使用了固定临时文件名 `dock_mapper_webp_sink_unit.webp`（单次运行内仅一个测试使用，无并发冲突，但建议顺手改为带 PID/时间戳的唯一文件名）。另需在 CI 中通过 `taiki-e/install-action@nextest` 安装（几乎零耗时） |
| 5 | Windows Job 增加 Windows Defender 路径排除步骤，并为各 Job 设置合理 `timeout-minutes` | **推荐实施** | 减少编译/链接/打包阶段 Defender 实时扫描开销；防止 Runner 挂死占满 6 小时 | 排除路径应覆盖 `${{ github.workspace }}` 与 `${{ env.CARGO_HOME }}`（`Add-MpPreference -ExclusionPath` 在 `windows-latest` 上有管理员权限可直接生效）；超时建议：`checks` 30 分钟、`build-release` 45 分钟、`submit-winget` 15 分钟 |
| 6 | `release.yml` 改为浅克隆 `fetch-depth: 1` + `git fetch --tags --force`，并生成 `SHA256SUMS.txt` 附到 Release | **推荐实施** | 减少历史提交拉取耗时且保证 Tag 列表完整准确；提供产物完整性校验 | 已核验 `installers-regex: '_x64-setup\.exe$'` 不会匹配 `SHA256SUMS.txt`，对 Winget 提交零干扰；`git fetch --tags --force` 需在 `Allocate release version` 之前执行 |

---

## 5. 待确认的决策点与拟修改文件清单

### 待确认决策点
1. **优化项 3（Debug 信息级别）**：确认采用 `CARGO_PROFILE_DEV_DEBUG=line-tables-only`（保留行号，推荐）还是 `0`（极致瘦身）？
2. **优化项 4（引入 `cargo-nextest`）**：是否一并纳入本次改造，还是先保留 `cargo test` 仅做并发/缓存/Defender 优化？
3. **顺手修复项**：是否允许在本次一并修复：
   - `.github/workflows/release.yml:114` 将 `vedantmgoyal9/winget-releaser@main` 固定为 `@v2`；
   - `scripts/installer.nsi:50-53` / `72-75` 在 `taskkill /F` 后增加 `Sleep 300`。

### 拟修改文件清单（待审核拍板后执行）
- `.github/workflows/checks.yml`：修正 `workflow_call` 并发策略、增加 `timeout-minutes`、Defender 排除、`CARGO_PROFILE_DEV_DEBUG`、`shared-key`、（可选）`cargo-nextest`。
- `.github/workflows/release.yml`：顶层 `concurrency`、`paths-ignore`、各 Job `timeout-minutes`、Defender 排除、`fetch-depth: 1` + `git fetch --tags --force`、生成并上传 `SHA256SUMS.txt`、（可选）固定 `winget-releaser@v2`。
- `scripts/installer.nsi`（可选）：`taskkill` 后增加 `Sleep 300`。
- `Cargo.lock`：**保持零改动**。
