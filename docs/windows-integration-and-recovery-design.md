# 栖序 Qixu：Windows 资源管理器接管与可逆恢复专项审计与架构设计

> **文档性质**：技术审计与系统集成架构设计（仅设计，未对当前系统注册表或业务代码做任何修改）  
> **审计基准**：`e:\qixu` 当前源码（Tauri 2.11.6 + Rust + React 19 + SQLite）  
> **核心原则**：**接管不等于破坏原生系统，替代不等于不可恢复。** 所有第一阶段接管仅使用 `HKCU` 用户级配置、零管理员提权、零系统级组件注入，并由完全解耦的独立 `qixu-recovery.exe` 兜底。

---

## 目录

1. [当前项目架构审计（基于实际源码）](#1-当前项目架构审计基于实际源码)
2. [Windows 接管技术方案全景对比](#2-windows-接管技术方案全景对比)
3. [Win + E 接管可行实现路线](#3-win--e-接管可行实现路线)
4. [文件夹打开请求接管路线](#4-文件夹打开请求接管路线)
5. [Windows 右键菜单集成方案](#5-windows-右键菜单集成方案)
6. [默认文件管理入口与完整 Shell 替换可行性](#6-默认文件管理入口与完整-shell-替换可行性)
7. [独立 Recovery Manager 设计（`qixu-recovery.exe`）](#7-独立-recovery-manager-设计qixu-recoveryexe)
8. [所需 Windows API、注册表位置与权限清单](#8-所需-windows-api注册表位置与权限清单)
9. [Windows 11 兼容性与潜在风险分析](#9-windows-11-兼容性与潜在风险分析)
10. [推荐模块划分与分阶段实施路线](#10-推荐模块划分与分阶段实施路线)

---

## 1. 当前项目架构审计（基于实际源码）

通过对 `src-tauri/src/`、`src/` 及配置清单的逐行检查，当前「栖序 Qixu」处于 **0.1.0 早期桌面工具形态**，代码结构极其克制、干净，但尚不具备系统级入口接管所需的运行态与生命周期基础设施。

### 1.1 启动与退出机制

- **后端入口**（`src-tauri/src/main.rs:319-357`）：使用 `tauri::Builder::default()` 直接 `.setup(...)` 后 `.run(tauri::generate_context!())`。
  - `setup` 中通过 `app.path().app_local_data_dir()` 初始化 `assets.sqlite3`（启用 `WAL` 日志模式）与 `thumbs/` 缩略图缓存目录，并启动后台线程修剪超过 768 MB 的旧缓存。
  - **未解析命令行参数**：`main.rs` 中未读取 `std::env::args()`，无法接收外部传入的 `--open <path>` 或快捷方式目标路径。
  - **无退出拦截与后台驻留**：未注册 `on_window_event` 或 `RunEvent::ExitRequested` 处理，用户点击右上角关闭按钮（`src/main.tsx:463` 调用 `win.close()`）即直接终止进程。
- **窗口配置**（`src-tauri/tauri.conf.json:12-25`）：单主窗口 `"main"`（1320×850，`decorations: false`，`dragDropEnabled: false`）。

### 1.2 Rust 后端模块组织

后端共 4 个扁平模块（无独立 Workspace）：

| 模块 | 职责 | 关键实现与外部依赖 |
| :--- | :--- | :--- |
| `src-tauri/src/main.rs` | 应用生命周期、状态引擎 `Engine`、盘符枚举、打开与重命名 | 手写 `extern "system"` 绑定 `kernel32`（`GetLogicalDrives`, `MoveFileW`, `GetDriveTypeW`, `GetDiskFreeSpaceExW`）与 `shell32`（`SHOpenWithDialog`） |
| `src-tauri/src/catalog.rs` | SQLite 建表、目录即时快照、排序筛选与统计报告 | `rusqlite`（bundled）、`natord`（自然排序） |
| `src-tauri/src/scan.rs` | 后台递归索引、BLAKE3 重复哈希、64 位感知哈希相似图 | `blake3`、`image_hasher`、自动跳过重解析点（`0x400`）与系统隐藏目录 |
| `src-tauri/src/media.rs` | 图片/视频缩略图生成、SVG/PDF/文本读取与资产协议流 | `image`、可选外部 `ffmpeg.exe`、`tauri::ipc::Response` |

> **关键发现**：`src-tauri/Cargo.toml` 目前**未引入** `windows` 或 `windows-sys` crate，而是手写少量 `extern "system"` FFI。若引入注册表读写、Named Pipe、进程创建与 `.lnk` 解析，建议在共享集成库中按 feature 精确引入 `windows-sys`。

### 1.3 路径导航与约束机制（及接管防回环隐患）

1. **路径校验边界**（`src-tauri/src/main.rs:64-81`）：
   - `local(s)` 强制要求本机绝对盘符路径，拒绝 UNC 路径（`\\server\share`）及设备路径（`\\?\`），并调用 `dunce::canonicalize(p)`。
   - **接管影响**：当 Windows Shell 传入虚拟命名空间（如 `::{645FF040-5081-101B-9F08-00AA002F954E}` 回收站、`shell:ControlPanelFolder`）或网络共享路径时，当前 `local()` 会直接报错。因此**接管层必须先做路径分类，将虚拟对象与不支持路径直接透传原生 `explorer.exe`**。
2. **原生启动与自我循环风险**（`src-tauri/src/main.rs:179-200`）：
   - `launch(path, reveal)` 目前直接拼装 `Command::new("explorer.exe")`，并在 `reveal == true` 时传 `/select,"<path>"`，否则传 `cmd.arg(p)`。
   - **严重隐患**：一旦在注册表中接管了 `Folder\shell\open\command`，部分第三方或 Shell 路径解析行为可能回流触发接管入口；虽然直接 `CreateProcess("explorer.exe", ...)` 通常由 Explorer 自身处理，但在设计「使用系统资源管理器打开」或回退逻辑时，必须显式使用 `%SystemRoot%\explorer.exe` 并禁止无条件依赖 `ShellExecute("open", dir)`，避免死循环。
3. **前端导航状态**（`src/main.tsx:56-104, 148-158`）：
   - 采用单标签历史栈 `trail: string[]` + `cursor: number`，通过 `go(raw)` 切换路径。
   - 启动时固定调用 `places` 并默认选中「图片」或首个快速访问目录，**尚无监听后端初始路径或单实例唤醒事件的通道**。

### 1.4 文件操作现状

- 当前仅实现 `name_entry`（`src-tauri/src/main.rs:202-247`）：支持创建文件夹与 `MoveFileW` 重命名（跳过属性含 `0x400` 的重解析点）。
- **缺失项**：尚无复制、剪切、粘贴、删除（移入回收站 `IFileOperation` / `SHFileOperationW`）、拖拽（`dragDropEnabled: false`）与系统属性页呼出。
- **审计结论**：若用户在接管初期无法完成“复制/粘贴/删除到回收站”，会频繁切回原生资源管理器；因此**基础文件操作应作为 Phase 0/1 的配套演进项**，但本审计严格遵循“不重构现有业务”原则，仅在路线图中标注前置依赖。

### 1.5 多实例、系统托盘与安装卸载现状

| 能力项 | 当前代码状态 | 对接管架构的影响 |
| :--- | :--- | :--- |
| **多实例控制** | **未实现**（无 `tauri-plugin-single-instance` 或互斥锁） | 每次双击文件夹都会新开一个 WebView2 进程（占用数十 MB 内存），必须引入单实例唤醒与窗口前置通信。 |
| **系统托盘 / 后台** | **未实现**（`Cargo.toml` 未启用 `tauri` 的 `tray-icon` 特性） | 如使用可选热键或追求秒开体验，需提供最小化到托盘选项。 |
| **安装与卸载机制** | `tauri.conf.json` 中 `bundle.active = false`，当前为便携单文件 `Qixu.exe` | **无安装/卸载钩子**。用户可能随时移动或直接删除便携版 `Qixu.exe`。Recovery 必须同时兼容“NSIS 卸载钩子自动恢复”与“独立双击运行恢复”。 |
| **开机自启** | **未实现** | 普通/托盘常驻模式需明确控制权在用户，不强制自启。 |

---

## 2. Windows 接管技术方案全景对比

在 Windows 10/11 上，Microsoft **从未提供类似“默认浏览器/默认邮件客户端”的“默认文件管理器”系统设置接口**。所有成熟第三方文件管理器（Files App、Directory Opus、OneCommander、Total Commander）均在“受支持的扩展点”与“用户级 Shell 路由”之间做工程权衡。

| 接管方向 | 具体技术方案 | 官方支持程度 | 实现复杂度 | 管理员权限要求 | 系统稳定性 | 可恢复性 | 兼容性风险（Win 10/11） | 阶段结论 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Win + E 快捷键** | A. `RegisterHotKey(MOD_WIN, 'E')` | 官方 API，但 Win+E **被系统保留拒绝** | 低 | 无 | 高 | 极高 | 100% 失败（系统已占用） | **不可行** |
| **Win + E 快捷键** | B. `HKCU\...\CLSID\{52205fd8-...}\shell\opennewwindow\command` | 未公开为“第三方替换接口”，属标准 `HKCR` 用户覆写机制 | 中 | **无**（纯 HKCU） | **高**（配合独立代理） | **极高**（删键即恢复） | 中低：Windows 大版本更新偶发需自检 | **主推荐（Phase 2）** |
| **Win + E 快捷键** | C. 后台 `WH_KEYBOARD_LL` 低级键盘钩子 | 官方文档化 Hook API | 中 | 无（但管理员窗口下受 UIPI 失效） | 中（超时摘钩/卡顿风险） | 极高（退出即失效） | 中：部分杀软敏感（MITRE T1056） | **备选/不作首选** |
| **Win + E 替代** | D. `Win + Alt + E` / `Ctrl + Alt + E`（`RegisterHotKey`） | **完全官方支持** | 低 | 无 | 极高 | 极高 | 极低 | **普通模式推荐（Phase 1）** |
| **文件夹打开** | `HKCU\Classes\{Directory,Drive,Folder}\shell\open\command` + `DelegateExecute=""` | 标准 `HKCR` 合并机制（非官方替换契约） | 中高（需路由代理过滤虚拟路径） | **无**（纯 HKCU） | **高**（有失败回退 Explorer） | **极高** | 中：绝不可碰虚拟 CLSID 与控制面板 | **主推荐（Phase 2）** |
| **右键菜单** | A. `HKCU\Classes\{Directory,Directory\Background,Drive}\shell\...` | **完全官方支持**（静态注册表动词） | **低** | **无** | **极高**（零进程内加载） | **极高** | 低：Win11 下默认折叠在“显示更多选项” | **首选（Phase 1）** |
| **右键菜单** | B. `IExplorerCommand` COM DLL + MSIX Sparse Package | **Win11 官方现代标准** | 高（需 C++/Rust COM DLL + 清单 + 签名） | 安装包注册（通常需可信证书） | 中高（同步 UI 线程调用） | 高（需注销包） | 低（Win11 一级菜单原生支持） | **进阶（Phase 3）** |
| **右键菜单** | C. 传统 `IContextMenu` Shell Extension DLL | 已过时（Win11 被折叠） | 高 | 是/用户注册 | 低（崩溃可拖垮 Explorer） | 中 | 高 | **禁止采用** |
| **完整 Shell 替换** | `Winlogon\Shell` / Shell Launcher v2 | Winlogon 为传统机制；Shell Launcher 仅限企业/IoT 版 | 极高 | **必须管理员/SYSTEM** | **极低**（无桌面/任务栏/开始菜单） | 低（故障需任务管理器急救） | 极高（Home/Pro 不支持 Shell Launcher） | **Phase 1 严禁** |

---

## 3. Win + E 接管可行实现路线

### 3.1 方案横向评估

1. **`RegisterHotKey(NULL, id, MOD_WIN | MOD_NOREPEAT, 'E')` —— 实测不可行**
   - 根据 Microsoft Learn 对 [`RegisterHotKey`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey) 的明确说明：`MOD_WIN` 组合键由操作系统保留，`Win + E` 在用户登录桌面时即被 `explorer.exe` 抢先注册，第三方调用固定返回 `ERROR_HOTKEY_ALREADY_REGISTERED (1409)`。
2. **主推荐路线：`HKCU` Shell CLSID 路由（零常驻进程）**
   - **机制**：Windows 10/11 按下 `Win + E` 时，Explorer 实际通过 Shell 对象 CLSID `{52205fd8-5dfb-447d-801a-d0b52f2e83e1}`（File Explorer Root）执行 `opennewwindow` 动词。由于 `HKEY_CLASSES_ROOT` 是 `HKCU\Software\Classes` 与 `HKLM\Software\Classes` 的合并视图，在当前用户分支写入：
     - 键：`HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command`
     - `(Default)` = `"<QixuLauncherPath>" --win-e`
     - `DelegateExecute` = `""`（空字符串，**关键**：用于遮蔽 `HKLM` 中继承的原生 COM `DelegateExecute`，但绝不删除 `HKLM` 原键）。
   - **业界验证**：`files-community/Files`（GitHub 开源文件管理器）即采用此 CLSID 路径实现零后台常驻的 `Win + E` 接管。
3. **备选路线：`WH_KEYBOARD_LL` 低级键盘钩子（仅作可选补充，不作首选）**
   - AutoHotkey（`#e::`）与部分工具通过 `SetWindowsHookExW(WH_KEYBOARD_LL, ...)` 拦截 `VK_E` + `VK_LWIN`/`VK_RWIN`。
   - **缺陷**：① **UIPI 权限隔离**：当焦点位于任务管理器或管理员终端时，普通权限的栖序收不到键盘事件，`Win + E` 会静默穿透回 Explorer；② **系统卡顿摘钩**：若钩子线程因主界面阻塞未在 `LowLevelHooksTimeout`（通常 200~300ms）内返回，Windows 会直接静默卸载钩子；③ **安全软件误报**：全局拦截键盘钩子易触发 EDR/杀毒软件行为拦截。
4. **普通模式替代热键**：在未启用接管模式时，栖序可通过标准 `RegisterHotKey` 注册 `Win + Alt + E`（与 OneCommander 默认热键策略一致），完全零冲突、零系统修改。

### 3.2 核心问题逐条回答

| 核心问题 | 审计结论 |
| :--- | :--- |
| **哪种方式最稳定？** | **`HKCU` 下覆写 CLSID `{52205fd8-...}` + 轻量原生代理 `qixu-launcher.exe`** 最稳定。它由 Windows Shell 原生事件驱动，无需后台常驻钩子线程，不受 UIPI 焦点窗口权限影响，也不会因为主 UI 卡顿被系统摘钩。 |
| **是否需要管理员权限？** | **不需要**。全部修改均在 `HKCU\Software\Classes\` 下完成，标准用户即可随时写入与恢复。 |
| **是否会与 Windows 自身快捷键冲突？** | 不会破坏其他 `Win + *` 组合键（如 `Win + R`、`Win + D`、`Win + I`、`Win + V`）。唯一被重定向的是 `Win + E` 触发的 `opennewwindow` 动词。 |
| **栖序退出或崩溃后会发生什么？** | **核心安全保障**：`Win + E` 指向的是极简原生代理 `qixu-launcher.exe`（而非直接指向重型 WebView 主进程）。若栖序已退出，代理会拉起栖序；若 `Qixu.exe` 文件缺失、损坏或启动超时（如 3 秒无响应），**代理立即自动回退启动 `%SystemRoot%\explorer.exe`，用户绝不会看到“找不到应用程序”报错或失去文件管理能力**。 |
| **是否存在 Windows 更新导致失效的风险？** | **存在低概率重置或行为漂移风险**（常见于 Windows 11 跨年度大更新）。缓解策略：每次栖序启动或进入设置页时，通过 **Live State Inspector** 实测检查注册表真实键值，若发现被系统还原，提示“接管状态已失效，点击一键修复”。 |
| **如何保证 Win + E 始终有可靠的回退路径？** | 三重保险：① `qixu-launcher.exe` 运行时熔断回退 `explorer.exe`；② 独立 `qixu-recovery.exe` 一键删去 `HKCU\...\CLSID\{52205fd8-...}` 用户覆写（立即还原 `HKLM` 原生行为）；③ 附带纯文本 `.reg` 应急恢复脚本，即使所有 `.exe` 都无法运行也能双击恢复。 |

---

## 4. 文件夹打开请求接管路线

### 4.1 注册表作用域与 `DelegateExecute` 机制

Windows Shell 对“打开类路径”按以下优先级解析（均在 `HKCU\Software\Classes` 覆写即可对当前用户生效）：

1. **`Directory\shell\open\command`**：严格作用于磁盘上的**物理文件夹**。
2. **`Drive\shell\open\command`**：作用于**磁盘根目录**（如 `C:\`、`D:\`）。
3. **`Folder\shell\open\command`**：涵盖最广的抽象基类，同时包含物理文件夹、磁盘以及**部分虚拟 Shell 文件夹**（如控制面板、回收站、库）。

> **为什么必须处理 `DelegateExecute`？**  
> 在 Windows 10/11 的 `HKLM\Software\Classes\Folder\shell\open\command` 下，微软默认配置了 `DelegateExecute = "{11dbb47c-a525-400b-9e80-a54615a090c0}"`（Explorer 的 `IExecuteCommand` COM 实现）。根据 Windows Shell 调度规范，只要 `DelegateExecute` 存在且非空，Shell 就会**完全忽略 `(Default)` 命令行字符串**。  
> **正确做法**：在 `HKCU\Software\Classes\Folder\shell\open\command` 下写入自定义命令的同时，显式写入空字符串 `DelegateExecute = ""` 遮蔽 `HKLM` 继承值。**严禁修改或删除 `HKLM` 下的原始键**，这样只要删除 `HKCU` 对应项，系统立刻 100% 还原。

### 4.2 核心安全组件：轻量原生路由代理 `qixu-launcher.exe`

决不能把注册表命令直接指向 `Qixu.exe`（因为 Tauri/WebView2 冷启动较慢，且主程序无法处理虚拟 CLSID）。必须由独立的纯 Rust 无窗口可执行文件 `qixu-launcher.exe`（仅依赖 `std` + `windows-sys`，冷启动 < 15ms）担任“智能路由器”：

```
外部调用 (Win+E / 双击文件夹 / ShellExecute)
   │
   ▼
[ qixu-launcher.exe ]  (纯 Rust 原生代理，<15ms)
   │
   ├─► 1. 参数与路径分类
   │      ├─ 含 /select, /e, /root, ::{CLSID}, shell:, \\UNC, 控制面板/回收站?
   │      │     └─► 【直接透传】CreateProcessW("%SystemRoot%\explorer.exe", 原参数)
   │      ├─ 是 .lnk 快捷方式?
   │      │     └─► 解析 IShellLinkW 目标：若目标是物理目录 -> 继续；否则透传 Explorer
   │      └─ 是合法本机物理目录或磁盘根目录 (如 C:\, D:\Docs)?
   │            └─► 继续路由至栖序
   │
   ├─► 2. 单实例 IPC 转发 (Named Pipe: \\.\pipe\qixu-ipc-<UserSID>)
   │      ├─ 若 Qixu.exe 已运行：发送 {"action":"open","path":"..."} + AllowSetForegroundWindow
   │      └─ 若未运行：拉起 Qixu.exe --open "<path>"，并等待就绪信号
   │
   └─► 3. 故障熔断兜底
          └─ 若 Qixu.exe 不存在 / 启动失败 / 管道超时 (>3000ms)
                └─► 【自动回退】CreateProcessW("%SystemRoot%\explorer.exe", "<path>")
```

### 4.3 接管边界对照表（哪些能接管，哪些必须放行）

| 入口场景 | 实际调用机制 | 能否可靠接管 | 栖序处理策略 |
| :--- | :--- | :--- | :--- |
| **桌面/第三方程序打开普通文件夹** | `ShellExecuteEx("open", path)` | **是** | `Directory` / `Folder` 路由至 `qixu-launcher.exe` -> 栖序打开 |
| **打开磁盘根目录 (`C:\`, `D:\`)** | `Drive\shell\open\command` | **是** | `Drive` 路由至 `qixu-launcher.exe` -> 栖序打开 |
| **下载/图片/文档等用户目录** | `ShellExecute` 或 `KnownFolder` 路径 | **是** | 作为物理路径正常接管 |
| **桌面/目录中的文件夹快捷方式 (`.lnk`)** | Shell 解析 `.lnk` 后按 `Folder` 打开 | **是** | 若直接传 `.lnk` 路径，代理通过 `IShellLinkW` 解析目标物理目录后打开 |
| **其他程序“在文件夹中显示/打开所在位置”** | 若调 `ShellExecute("open", dir)` | **是** | 栖序接管打开目录 |
| **其他程序硬编码 `explorer.exe /select,"file"`** | 直接 `CreateProcess("explorer.exe", ...)` | **否（且不应劫持）** | 硬编码进程调用不经过 `HKCR`；强行劫持 `IFEO`（Image File Execution Options）属于高危侵入行为，**严禁使用**。 |
| **系统文件“打开/保存”公共对话框** | `IFileOpenDialog` / `IFileSaveDialog`（COM） | **否** | 由进程内 COM 组件渲染，不属于独立文件管理器进程，保持原生行为。 |
| **回收站 / 控制面板 / 此电脑虚拟节点** | `::{CLSID}` / `shell:...` | **不应接管** | `qixu-launcher.exe` 识别到 `::` 或 `shell:` 前缀后**立即透传原生 `explorer.exe`**。 |
| **Windows Search / 开始菜单固定文件夹** | 部分走 Shell 动词，部分走内部 URI | **部分可接管** | 走物理路径的动词可接管；`search-ms:` 或系统保留 URI 透传 Explorer，并提供任务栏固定「栖序」作为主动入口。 |

---

## 5. Windows 右键菜单集成方案

目标：在文件夹右键菜单、文件夹空白处右键菜单与磁盘右键菜单中提供 **「使用栖序打开」**。

### 5.1 方案对比与选型

| 方案 | 实现机制 | 官方支持 | 复杂度 | 权限 | 稳定性 | 可恢复性 | Windows 11 表现 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **方案 A（Phase 1 推荐）：纯 `HKCU` 静态注册表命令** | `Directory\shell\QixuOpen`、`Directory\Background\shell\QixuOpen`、`Drive\shell\QixuOpen` | **完全官方支持** | **极低** | **无** | **极高** | **极高** | Win10 一级菜单直出；Win11 位于“显示更多选项”或 `Shift+右键` 直达 |
| **方案 B（Phase 3 演进）：`IExplorerCommand` + MSIX Sparse Package** | 原生 COM DLL 实现 `IExplorerCommand` + `AppxManifest.xml` 稀疏包注册身份 | **Win11 官方现代标准** | 高（需 C++/Rust COM + 证书签名） | 通常需可信证书（或自签导入 Root） | 中高（Explorer UI 线程同步调用） | 高（卸载需注销 Package） | **Win11 一级现代右键菜单直接显示** |
| **方案 C：传统 `IContextMenu` COM DLL** | 进程内加载 DLL | 已过时 | 高 | 是 | 低（易拖垮 Explorer） | 中 | 仍被折叠至二级菜单，毫无收益 |
| **方案 D：修改 `{86ca1aa0-...}` 强制关闭 Win11 新菜单** | 覆写系统全局 CLSID | 非官方技巧 | 低 | 无 | 中 | 高 | 篡改用户全局系统菜单体验，**强烈不推荐** |

### 5.2 Phase 1 静态菜单精确配置（纯 HKCU，零侵入）

仅在 `HKCU\Software\Classes\` 下写入以下 3 组静态动词（不与原生 `open` 冲突，普通模式即可安全开启）：

1. **选中文件夹右键**：
   - 键：`HKCU\Software\Classes\Directory\shell\QixuOpen`
   - `(Default)` = `"使用栖序打开"`，`Icon` = `"<Qixu.exe路径>,0"`
   - 子键 `command`：`(Default)` = `"<qixu-launcher.exe路径>" --open "%1"`
2. **文件夹空白处 / 桌面空白处右键**：
   - 键：`HKCU\Software\Classes\Directory\Background\shell\QixuOpen`
   - `(Default)` = `"在此处打开栖序"`，`Icon` = `"<Qixu.exe路径>,0"`
   - 子键 `command`：`(Default)` = `"<qixu-launcher.exe路径>" --open "%V"`（注意：Background 下必须使用 `%V` 而非 `%1`）
3. **磁盘右键**：
   - 键：`HKCU\Software\Classes\Drive\shell\QixuOpen`
   - `(Default)` = `"使用栖序打开"`，`Icon` = `"<Qixu.exe路径>,0"`
   - 子键 `command`：`(Default)` = `"<qixu-launcher.exe路径>" --open "%1"`

### 5.3 Phase 3 现代菜单演进说明

当项目完成代码签名证书准备后，可参考 Microsoft 官方 [`AppModelSamples/SparsePackages`](https://github.com/microsoft/AppModelSamples/tree/master/Samples/SparsePackages) 实现轻量 `qixu-ctx.dll`（实现 `IExplorerCommand::GetTitle`, `GetIcon`, `GetState`, `Invoke`）并通过 `AppxManifest.xml`（`windows.comServer` + `windows.fileExplorerContextMenus`）以稀疏包形式注册，即可在不打包完整 MSIX 的前提下登上 Windows 11 一级现代右键菜单。

---

## 6. 默认文件管理入口与完整 Shell 替换可行性

### 6.1 默认文件管理入口的现实边界

- **无系统级“默认应用”开关**：Windows「设置 -> 应用 -> 默认应用」仅支持文件扩展名与 URI 协议（如 `http:`），不支持 `folder` 协议或“默认文件管理器”条目。
- **可行路径**：
  1. 将「栖序」固定到任务栏与开始菜单，替代用户主动点击黄色文件夹图标的习惯；
  2. 在「接管模式」下通过 `HKCU` 接管 `Win + E` 与物理文件夹/磁盘打开请求；
  3. 保留「原生打开（Explorer）」作为右键/预览侧栏的显式逃生通道，确保其他软件需要原生文件管理特性（如网络映射、BitLocker、属性安全选项卡）时不受阻碍。

### 6.2 完整 Shell 替换可行性调查（长期技术储备，Phase 1 严禁实施）

| 维度 | `Winlogon\Shell` 注册表替换 | Microsoft **Shell Launcher v2** |
| :--- | :--- | :--- |
| **配置位置** | `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell`（全局，需管理员）或 `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell`（仅当前用户，部分版本受策略限制） | 通过 Assigned Access CSP / MDM / PowerShell 配置 `ShellLauncher` 可选功能 |
| **适用系统版本** | 全版本 | **仅限 Windows 10/11 Enterprise、Education、IoT Enterprise**（Home 与 Pro 版不可用） |
| **系统依赖风险** | `explorer.exe` 在 Windows 中不仅是文件管理器，还同时承担 **桌面图标与壁纸宿主、任务栏与系统托盘、开始菜单与通知中心拉起、部分 Shell Experience 与快捷键调度**。一旦将 `Shell` 替换为非桌面环境程序，用户登录后将**没有任务栏、没有桌面、没有托盘、无法正常切换多任务窗口**。 | 虽然支持崩溃自动重启与多用户差异化，但同样不会自动提供任务栏与开始菜单，且无法覆盖主流个人版（Home/Pro）用户。 |
| **崩溃恢复难度** | 若自定义 Shell 崩溃或退出，用户将面对纯黑屏幕，只能通过 `Ctrl + Alt + Del -> 任务管理器 -> 运行新任务` 手动启动 `explorer.exe` 或 `regedit`。 | 由系统服务监控重启，但个人版不可用。 |

**结论**：在栖序尚未自建完整桌面环境之前，**第一阶段及可预见的近期版本均严禁实施完整 Shell 替换，严禁读写 `Winlogon\Shell`**。

---

## 7. 独立 Recovery Manager 设计（`qixu-recovery.exe`）

这是整个接管体系的**最高安全防线**。`qixu-recovery.exe` 必须是**零重型依赖的独立 Rust 可执行文件**（仅链接 `std` + `windows-sys`，静态编译体积约 400~600 KB），**完全不依赖 Tauri、WebView2、React 或 SQLite 数据库**。

### 7.1 核心设计原则（逐条满足 10 项安全铁律）

1. **先备份、后修改**：任何注册表写入前，先原子读取目标键当前状态并持久化至账本文件（`%LOCALAPPDATA%\com.qixu.desktop\recovery\ledger.json`），同步生成一份纯文本应急 `.reg` 快照。
2. **最小范围原则**：仅操作 `ledger.json` 显式登记的 `HKCU\Software\Classes\` 键位，绝不触碰 `HKLM` 或非栖序负责的系统配置。
3. **全量审计流水**：每次写入/恢复都在 `ledger.json` 的 `operations[]` 追加时间戳、操作类型与结果。
4. **独立一键恢复**：即使 `Qixu.exe` 损坏、WebView2 缺失或数据库损坏，用户双击 `qixu-recovery.exe` 即可弹出极简原生 Win32 对话框，或通过命令行一键恢复。
5. **CLI + 原生 Win32 双模式**：
   - `qixu-recovery.exe --status --json`：供主程序/脚本实时探针调用；
   - `qixu-recovery.exe --restore [--silent] [--force]`：执行幂等恢复；
   - `qixu-recovery.exe --export-reg <path>`：导出纯文本恢复脚本；
   - 无参数双击启动：弹出原生 Win32 `MessageBox` / 轻量向导，展示当前接管状态并提供「一键恢复 Windows 默认设置」。
6. **所有权防覆盖校验（铁律 #10）**：恢复时**绝不盲目覆盖**！先读取当前系统实时注册表值，与账本中记录的 `written_values`（栖序写入的值）比对：
   - 若**一致**：说明该键仍由栖序控制，安全还原为 `original_values`（若 `existed_before == false` 则直接删除该键）；
   - 若**不一致**：说明用户在接管期间自行修改了该键值或安装了其他文件管理器（如 Files / Opus），判定为 `external_modified`，**跳过覆盖并在报告中如实提示**（除非用户显式传入 `--force`）。
7. **严格幂等性**：`--restore` 可重复执行任意次。若键已还原或不存在，直接标记为 `already_clean` 并返回成功。
8. **主程序异常退出免疫**：接管配置指向 `qixu-launcher.exe`（具备 Explorer 自动回退），`Qixu.exe` 崩溃或被强杀不会影响用户正常打开任何文件夹。
9. **卸载与便携版双重兜底**：
   - 安装版（NSIS）：在 `NSIS_HOOK_PREUNINSTALL` 中调用 `qixu-recovery.exe --restore --silent`，卸载完成前自动清理所有接管项；
   - 便携版：随包携带 `qixu-recovery.exe` 与纯文本 `restore-explorer-defaults.reg`；即使直接删除目录，系统原生 `.reg` 仍可恢复，且一旦再次运行恢复工具即可清理悬空路径。

### 7.2 账本数据结构（`ledger.json`）

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-14T23:12:14+08:00",
  "qixu_exe_path": "C:\\Program Files\\Qixu\\Qixu.exe",
  "launcher_exe_path": "C:\\Program Files\\Qixu\\qixu-launcher.exe",
  "entries": [
    {
      "id": "win_e_override",
      "hive": "HKCU",
      "subkey": "Software\\Classes\\CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\\shell\\opennewwindow\\command",
      "existed_before": false,
      "original_values": {},
      "written_values": {
        "": "\"C:\\Program Files\\Qixu\\qixu-launcher.exe\" --win-e",
        "DelegateExecute": ""
      }
    },
    {
      "id": "folder_open_override",
      "hive": "HKCU",
      "subkey": "Software\\Classes\\Folder\\shell\\open\\command",
      "existed_before": false,
      "original_values": {},
      "written_values": {
        "": "\"C:\\Program Files\\Qixu\\qixu-launcher.exe\" --open \"%1\"",
        "DelegateExecute": ""
      }
    }
  ],
  "operations": [
    { "ts": "2026-12-14T23:15:00+08:00", "op": "enable_takeover", "result": "ok" }
  ]
}
```

> **提示**：清理空父键时，若 `existed_before == false`，恢复逻辑应自底向上安全删除由栖序新建的空子键（例如 `...\shell\opennewwindow\command` -> `opennewwindow` -> `shell` -> `{52205fd8-...}`），遇到非空父键立即停止，绝不误删其他软件的兄弟键。

---

## 8. 所需 Windows API、注册表位置与权限清单

### 8.1 注册表位置清单

| 用途 | 完整注册表路径 | 值名与类型 | 权限 | 实施阶段 |
| :--- | :--- | :--- | :--- | :--- |
| **文件夹右键菜单** | `HKCU\Software\Classes\Directory\shell\QixuOpen` & `\command` | `(Default)` (`REG_SZ`), `Icon` (`REG_SZ`) | 标准用户 | Phase 1 |
| **空白处右键菜单** | `HKCU\Software\Classes\Directory\Background\shell\QixuOpen` & `\command` | `(Default)` (`REG_SZ`, `%V`), `Icon` (`REG_SZ`) | 标准用户 | Phase 1 |
| **磁盘右键菜单** | `HKCU\Software\Classes\Drive\shell\QixuOpen` & `\command` | `(Default)` (`REG_SZ`), `Icon` (`REG_SZ`) | 标准用户 | Phase 1 |
| **开机自启（可选）** | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | `Qixu` (`REG_SZ`) | 标准用户 | Phase 1/2 |
| **Win + E 接管** | `HKCU\Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command` | `(Default)` (`REG_SZ`), `DelegateExecute` (`REG_SZ`=`""`) | 标准用户 | Phase 2 |
| **物理目录接管** | `HKCU\Software\Classes\Directory\shell\open\command` | `(Default)` (`REG_SZ`) | 标准用户 | Phase 2 |
| **磁盘根接管** | `HKCU\Software\Classes\Drive\shell\open\command` | `(Default)` (`REG_SZ`) | 标准用户 | Phase 2 |
| **Shell Folder 接管** | `HKCU\Software\Classes\Folder\shell\open\command` | `(Default)` (`REG_SZ`), `DelegateExecute` (`REG_SZ`=`""`) | 标准用户 | Phase 2 |
| **Win11 一级右键** | MSIX Sparse Package (`AppxManifest.xml` -> `windows.fileExplorerContextMenus`) | COM CLSID + 包身份 | 需可信代码签名 | Phase 3 |

### 8.2 所需 Windows API 与 Rust 生态依赖

| 系统模块 | Win32 API / COM 接口 | 用途 | 推荐 Rust 封装 |
| :--- | :--- | :--- | :--- |
| **注册表原子读写** | `RegOpenKeyExW`, `RegCreateKeyExW`, `RegQueryValueExW`, `RegSetValueExW`, `RegDeleteTreeW`, `RegDeleteKeyW` | 接管写入、Live State 实态探针、Recovery 幂等恢复 | `windows-sys` (`Win32_System_Registry`) |
| **Shell 刷新通知** | `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL)` | 修改 `HKCU\Classes` 后立即通知 Explorer 刷新缓存 | `windows-sys` (`Win32_UI_Shell`) |
| **单实例与 IPC** | `CreateNamedPipeW`, `ConnectNamedPipe`, `WaitNamedPipeW`, `CreateMutexW` | `qixu-launcher.exe` 向已运行 `Qixu.exe` 毫秒级转发路径 | `windows-sys` 或 `tauri-plugin-single-instance` |
| **窗口前置** | `AllowSetForegroundWindow`, `SetForegroundWindow`, `ShowWindow` | 单实例唤醒时把栖序窗口安全置顶 | `windows-sys` (`Win32_UI_WindowsAndMessaging`) |
| **快捷方式解析** | `CoInitializeEx`, `IShellLinkW`, `IPersistFile` | 判断 `.lnk` 目标是否为物理目录 | `windows` crate (COM) |
| **原生急救弹窗** | `MessageBoxW`, `TaskDialogIndirect` | `qixu-recovery.exe` 脱离 WebView 独立界面 | `windows-sys` |
| **安全进程回退** | `CreateProcessW`（显式 `GetWindowsDirectoryW` + `\explorer.exe`） | 虚拟路径透传与故障熔断回退 | `std::process::Command` / `windows-sys` |
| **Tauri 2 官方插件** | `tray-icon` feature、`tauri-plugin-single-instance`、`tauri-plugin-autostart` | 托盘驻留、单实例、自启 | Tauri 2 官方生态 |

---

## 9. Windows 11 兼容性与潜在风险分析

| 风险类别 | 具体表现 | 严重度 | 工程缓解措施 |
| :--- | :--- | :--- | :--- |
| **安全软件 / Defender 误报** | 修改 `DelegateExecute`、`HKCU\Classes\CLSID` 属于 MITRE ATT&CK 已知 UAC 绕过/COM 劫持敏感区，未签名二进制写入此类键易被杀软拦截。 | **高** | ① 仅在用户主动点击开启「接管模式」时写入，禁止后台静默修改；② 尽早申请正规代码签名证书签发 `Qixu.exe`、`qixu-launcher.exe`、`qixu-recovery.exe`；③ Phase 1 优先落地零敏感静态右键菜单。 |
| **Windows 11 大版本更新重置** | 22H2 / 23H2 / 24H2 / 25H2 累积或功能更新偶发重写默认 Shell CLSID 状态。 | 中 | 启动及打开设置页时运行 **Live State Inspector**，不轻信本地 JSON 配置，直接校验真实注册表；发现失效提示一键修复。 |
| **与其他文件管理器冲突** | 用户此前已安装 Files、Directory Opus、OneCommander 等并开启了接管，导致 `HKCU\Classes\Folder` 已有非原生值。 | 中 | 开启接管前由 `qixu-recovery` 检测当前键值：若检测到已被第三方接管，明确弹窗警告并提示先由原软件解除，避免多方互相覆盖账本。 |
| **便携版路径移动导致悬空** | 用户将便携版 `Qixu.exe` 从 `D:\Downloads` 移到 `D:\Apps` 后，注册表仍指向旧路径。 | 中 | 接管前建议提示“固定安装位置”；每次启动比对当前 `current_exe()` 与 `ledger.json` 中的 `launcher_exe_path`，若移动则提示更新接管路径。 |
| **Explorer 自我死循环调用** | `main.rs:launch` 若未区分接管状态而直接触发系统目录打开，可能再次命中自身。 | 中 | `launch` 中“在资源管理器中显示/系统打开”显式调用 `%SystemRoot%\explorer.exe`，且不走 `ShellExecute("open", dir)`；`qixu-launcher.exe` 仅在接收 `--win-e` / `--open` 时路由栖序。 |

---

## 10. 推荐模块划分与分阶段实施路线

### 10.1 架构评估与优化建议

用户提出的 **Qixu Desktop / Qixu Integration / Qixu Recovery** 三模块划分方向完全正确。在此基础上，强烈建议采用 **Cargo Workspace 四组件解耦架构**（新增轻量契约库 `qixu-win-core` 与极简原生代理 `qixu-launcher.exe`）：

```mermaid
flowchart LR
  User["外部入口: Win+E / 文件夹 / 右键"] --> Launcher["qixu-launcher.exe\n(纯 Rust 原生代理 <15ms)"]
  Launcher -->|"虚拟路径 / 故障熔断"| Explorer["%SystemRoot%\\explorer.exe"]
  Launcher -->|"Named Pipe / 拉起"| Desktop["Qixu.exe (Qixu Desktop)\nTauri 2 + React + SQLite"]
  Desktop -->|"状态探测 / 切换模式"| Core["qixu-win-core\n(注册表/账本/实态探针)"]
  Recovery["qixu-recovery.exe\n(独立急救程序 ~500KB)"] --> Core
  Uninstaller["NSIS 卸载钩子"] --> Recovery
```

- **`crates/qixu-win-core`**：纯 Rust 共享库（无 Tauri/WebView 依赖），封装注册表路径常量、Live State 实态探针、账本 `ledger.json` 读写与所有权比对恢复算法。
- **`crates/qixu-launcher`**：纯 Rust 无窗口路由器，负责路径分类（物理目录 vs 虚拟 CLSID）、`.lnk` 解析、Named Pipe 单实例转发及 3 秒超时回退 `explorer.exe`。
- **`crates/qixu-recovery`**：独立 CLI + 原生 Win32 急救弹窗，与 `Qixu.exe` 生命周期完全解耦。
- **`src-tauri`（Qixu Desktop）**：调用 `qixu-win-core` 为设置页提供三种模式的**真实状态视图**：
  - **普通模式**：不修改系统默认行为，栖序作为独立应用（可选 `Win + Alt + E` 与右键菜单）。
  - **接管模式**：启用 `Win + E` 与物理文件夹/磁盘打开接管，实时展示每个子项的真实注册表状态（`已生效` / `已失效` / `被外部修改`）。
  - **恢复模式**：调用 `qixu-recovery` 幂等清理全部接管项，恢复 Windows 原始行为并展示逐项核验结果。

### 10.2 分阶段实施路线

| 阶段 | 核心目标 | 关键交付物 | 风险等级 |
| :--- | :--- | :--- | :--- |
| **Phase 0：运行态基础设施**（零系统接管） | 让栖序具备成为常驻入口的能力 | ① CLI `--open <path>` 启动参数解析与前端初始定位；② 单实例 Named Pipe + 窗口前置；③ 系统托盘图标与“关闭时最小化到托盘”；④ 高频文件操作补齐（回收站删除、复制/剪切/粘贴）；⑤ `launch` 显式 `%SystemRoot%\explorer.exe` 防回环加固。 | 极低 |
| **Phase 1：安全基座与零风险右键**（全 HKCU） | 先建恢复系统，再落无冲突入口 | ① `qixu-win-core` 与独立 `qixu-recovery.exe`（含 `ledger.json` + `.reg` 应急导出）；② 设置页「普通 / 接管 / 恢复」三态与 Live State 实态探针；③ 「使用栖序打开」静态右键菜单（`Directory` / `Background` / `Drive`）；④ 普通模式全局替代热键 `Win + Alt + E`。 | 极低 |
| **Phase 2：核心入口接管**（Win + E 与文件夹） | 实现核心日常入口替换 | ① `qixu-launcher.exe` 路由代理（含虚拟路径透传、`.lnk` 解析、崩溃熔断回退）；② `HKCU` 下 `CLSID {52205fd8-...}`（`Win + E`）与 `{Directory, Drive, Folder}\shell\open\command` 接管；③ 启用 NSIS 安装包并在 `NSIS_HOOK_PREUNINSTALL` 挂载静默恢复。 | 中（可控、可秒级恢复） |
| **Phase 3：Win11 现代一级右键菜单** | 消除“显示更多选项”折叠 | 完成代码签名后，实现 `IExplorerCommand` COM DLL + MSIX Sparse Package 注册与卸载清理。 | 中高（签名与同步 UI 线程要求） |
| **Phase 4：体验深化与长期储备** | 逼近完整日常替代体验 | 多标签页/分栏浏览深化、可选高级快捷键研究；仅在文档层面保持对 Shell Launcher v2 的跟踪（**仍不修改 `Winlogon\Shell`**）。 | — |

---

## 参考依据与外部资料

1. Microsoft Learn — [`RegisterHotKey` function (`MOD_WIN` reserved behavior)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey)
2. Microsoft Learn — [Extending the Windows 11 Context Menu (`IExplorerCommand` & Sparse Packages)](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/grant-identity-to-nonpackaged-apps) / [AppModelSamples SparsePackages](https://github.com/microsoft/AppModelSamples/tree/master/Samples/SparsePackages)
3. Microsoft Learn — [`HKEY_CLASSES_ROOT` Merged View (`HKCU\Software\Classes` vs `HKLM\Software\Classes`)](https://learn.microsoft.com/en-us/windows/win32/sysinfo/hkey-classes-root-key)
4. Microsoft Learn — [Shell Launcher v2 (`Winlogon\Shell` vs Enterprise/IoT Shell Launcher)](https://learn.microsoft.com/en-us/windows/configuration/shell-launcher/)
5. Tauri v2 Documentation — [Windows NSIS Installer Hooks (`NSIS_HOOK_PREUNINSTALL`)](https://v2.tauri.app/distribute/windows-installer/#nsis)
6. `files-community/Files` — [Default File Manager (`SetFilesAsDefault` / `CLSID {52205fd8-5dfb-447d-801a-d0b52f2e83e1}` & `DelegateExecute`)](https://github.com/files-community/Files)
