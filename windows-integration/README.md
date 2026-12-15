# 栖序 Qixu — Windows 系统集成底座 (`windows-integration`)

独立的 Rust Workspace，与现有 Tauri 主程序（`src-tauri/`）完全解耦，不依赖 WebView2、React 或 SQLite。

> Launcher 和 Recovery 已在 Windows 构建。接管与恢复仅通过模拟注册表验证，真实系统接管仍为实验性功能。

---

## 目录结构

- `crates/qixu-win-core`：共享核心库
  - `path`：Windows 路径词法与文件系统分类（磁盘根目录、物理目录/文件、UNC、`::{CLSID}`、`shell:`、`.lnk`、Explorer 参数识别、`"X:\"` 尾引号修复）
  - `shortcut`：`.lnk` 快捷方式 COM 解析接口（`IShellLinkW` + `IPersistFile`）
  - `ipc`：单实例 Named Pipe 通信协议（JSON 行协议）与冷启动互斥锁 `StartupLock`
  - `registry`：严格限定 `HKCU` 的注册表读写抽象与 `.reg` 恢复脚本导出
  - `ledger`：先备份后写入的事务账本（`ledger.json`）、所有权校验防覆盖、幂等恢复计划与执行
  - `context_menu`：`Directory` / `Directory\Background` / `Drive` 静态右键菜单「使用栖序打开」封装
- `apps/qixu-launcher`：轻量原生路由代理（`qixu-launcher.exe`）
- `apps/qixu-recovery`：独立安全恢复与静态右键管理工具（`qixu-recovery.exe`）

---

## `qixu-launcher.exe` 路由与发现规则

1. **防循环保护**：若环境变量存在 `QIXU_LAUNCHER_PASSTHROUGH=1` 或命令行包含 Explorer 专用开关（`/select,`、`/e,`、`/root,` 等），直接透传 `%SystemRoot%\explorer.exe`。
2. **路径分类与 `.lnk` 解析**：仅将物理目录、磁盘根及指向物理目录的 `.lnk`（最大解析深度 2）路由至栖序；虚拟 Shell 对象（控制面板、回收站、`::{CLSID}`、`shell:`）与 UNC/未知路径一律透传 `explorer.exe`。
3. **单实例通信**：连接 `\\.\pipe\qixu-desktop-ipc-<username>`（超时 600ms），发送 `LauncherMessage` 并调用 `AllowSetForegroundWindow`。
4. **冷启动发现顺序**：
   - `QIXU_DESKTOP_EXE` 环境变量
   - 同目录下的 `Qixu.exe` / `qixu.exe`
   - `%LOCALAPPDATA%\Programs\Qixu\Qixu.exe`
   - `%ProgramFiles%\Qixu\Qixu.exe`
5. **安全回退**：冷启动前获取 `Local\QixuLauncherStartLock-<username>` 互斥锁并二次探测管道；若主程序缺失或拉起失败，单次自动回退至 `%SystemRoot%\explorer.exe`（不无限重试）。

---

## `qixu-recovery.exe` 命令行说明

默认以**只读或 `dry-run` 模式**运行，除非显式传入 `--restore` 、`--restore-feature` 或 `--apply`，否则不会修改 Windows 注册表。

```powershell
# 1. 只读检查账本与 HKCU 实时注册表状态
qixu-recovery --status
qixu-recovery --status --json

# 2. 模拟恢复计划（不改注册表）
qixu-recovery --dry-run

# 3. 预览安装 HKCU 静态右键菜单（不改注册表）
qixu-recovery --install-context-menu --launcher "C:\Path\To\qixu-launcher.exe" --icon "C:\Path\To\Qixu.exe"

# 4. 显式写入静态右键菜单（先备份至 ledger.json，后写入 HKCU）
qixu-recovery --install-context-menu --launcher "C:\Path\To\qixu-launcher.exe" --icon "C:\Path\To\Qixu.exe" --apply

# 5. 按所有权校验幂等恢复（跳过被用户外部修改的键）
qixu-recovery --restore

# 6. 导出纯文本应急 .reg 恢复脚本
qixu-recovery --export-restore restore-qixu.reg
```

---

## 供后续集成（Astra）的 IPC 契约

主程序后续只需在 `src-tauri` 中启动 Named Pipe 服务端监听 `qixu_win_core::ipc::pipe_name_for_current_user()`，按行读取 UTF-8 JSON `LauncherMessage`：
- `action = "open_path"`：读取 `path` 并在主窗口导航打开、置顶窗口；
- `action = "focus_default"`：唤醒并置顶主窗口；
- 返回单行 JSON `DesktopResponse`（含 `ok: true` 与当前 `pid`）。
