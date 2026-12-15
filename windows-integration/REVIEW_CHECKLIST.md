# `windows-integration` 人工审查清单

> **重要声明**：本次任务严格遵守执行限制，**尚未运行 `cargo build`、`cargo test` 或任何 Windows 注册表写入实测**。以下代码均需经过人工静态审查与独立编译/沙盒冒烟验证后，方可合入正式发布流程。

## 1. 工程与隔离检查
- [ ] 确认 `windows-integration/` 为独立 Cargo Workspace，未修改 `src-tauri/Cargo.toml` 及主程序业务逻辑。
- [ ] 确认未包含 Win + E（`{52205fd8-5dfb-447d-801a-d0b52f2e83e1}`）、`Winlogon\Shell`、系统服务或驱动相关写入逻辑。

## 2. Win32 FFI 与 COM ABI 复核（重点）
- [ ] **`crates/qixu-win-core/src/shortcut.rs`**：
  - 核对 `IShellLinkW` 虚表索引：`QueryInterface=0`, `Release=2`, `GetPath=3`, `GetWorkingDirectory=8`, `GetArguments=10`。
  - 核对 `IPersistFile` 虚表索引：`Release=2`, `Load=5`。
  - 使用真实 `.lnk`（指向文件夹、指向 `.exe`、指向控制面板虚拟对象）做冒烟测试。
- [ ] **`crates/qixu-win-core/src/registry.rs`**：
  - 核对 `HKEY_CURRENT_USER = 0x8000_0001u32 as i32 as isize` 在 64 位 Windows 上符号扩展正确（`0xFFFFFFFF80000001`）。
  - 核对 `RegEnumValueW`、`RegSetValueExW`（空字符串 `""` 传 `NULL` 写入 `(Default)`）、`RegDeleteKeyW` 边界行为。
  - 验证 `export_restore_reg_script` 导出的 `.reg` 文件在 `regedit.exe` 导入时反斜杠与双引号转义正确。
- [ ] **`crates/qixu-win-core/src/ipc.rs`**：
  - 核对 `CreateFileW` / `WaitNamedPipeW` / `WriteFile` / `ReadFile` 与后续主程序 Named Pipe 服务端（建议使用 `OVERLAPPED` 或逐连接读写）的换行符分隔协议匹配。
  - 确认后续集成时是否需要将 `current_user_suffix()` 升级为 User SID（`ConvertSidToStringSidW`）。

## 3. 路径处理与防循环安全复核
- [ ] **`crates/qixu-win-core/src/path.rs`**：
  - 验证 `sanitize_shell_arg` 对 `C:\"`（Explorer `%V` 展开磁盘根目录时的经典引号转义问题）能正确还原为 `C:\`。
  - 验证 `::{CLSID}`、`shell:RecycleBinFolder`、`shell:ControlPanelFolder`、`\\server\share` 与 `/select,` 等参数均被分类为透传 Explorer，不会误路由给栖序。
- [ ] **`apps/qixu-launcher/src/main.rs`**：
  - 验证 `QIXU_LAUNCHER_PASSTHROUGH=1` 环境变量守卫及冷启动失败单次自动回退 `%SystemRoot%\explorer.exe`，确认无无限重试或循环启动可能。

## 4. Recovery 账本与所有权保护复核
- [ ] **`crates/qixu-win-core/src/ledger.rs`**：
  - 确认 `apply_managed_entries_transactional` 严格遵循“先读实时快照 -> 冲突拦截 -> 原子落盘 `ledger.json` -> 再写注册表”。
  - 确认 `apply_restore` 对 `ExternallyModified` / `PartiallyDrifted` 默认跳过（不覆盖用户后续自行修改的配置），仅在显式 `--force` 时覆盖。
  - 确认重复执行 `--restore` 具备严格幂等性。

## 5. 编译与沙盒验证建议（供后续阶段执行）
```powershell
cd e:\qixu\windows-integration
cargo check --workspace
cargo build --release --workspace
.\target\release\qixu-recovery.exe --status
.\target\release\qixu-recovery.exe --install-context-menu --launcher .\target\release\qixu-launcher.exe
```
