# Qixu 开发状态记录（DEVELOPMENT-STATUS）

- **0.3 开发分支** feature/visual-file-workspace，详见[工作台交付与验收](VISUAL-WORKSPACE.md)。
- **下列记录对应的引擎分支**：`feature/digital-asset-engine`
- **稳定基线**：`main`（`322fe07`）
- **当前 Schema 版本**：`PRAGMA user_version = 3`

---

## 已完成模块

- **P0 扫描引擎可靠性**：原子暂存切换、`blake3` 两段式预哈希、Win32 文件句柄硬链接去重、权限受限目录旧索引保留。
- **P1 项目考古**：7 大技术栈识别、Monorepo/混合项目/子模块/独立 `.git` 区分、轻量产物统计、迁移与备份关联、`项目考古` 界面。
- **P2 软件考古**：纯 Win32 只读采集（4 处 Uninstall 树、MSIX、进程、自启动、服务、快捷方式）与 AppData/ProgramData 足迹及疑似残留关联、`软件考古` 界面。
- **P3 空间价值分析**：五层价值分桶、语义归因排行、扫描快照与异常增长对比、`空间价值` 界面。
- **P4 智能资产治理**：确定事实/启发式推测分层计划、显式二次确认、`quarantine` 可逆隔离与一键还原、`智能治理` 界面。
- **P5 数字资产拓扑**：4 层 Smartscape 风格 SVG 交互图谱、`资产拓扑` 界面。

---

## 数字资产引擎基线验证记录

- **Rust 回归测试**（`cargo test --release -j 1 --bin qixu scan_tests`）：**17/17 通过**（P0 原子扫描与异常隔离 8 项 + P1 项目考古 5 项 + P2 软件足迹关联 1 项 + P3 空间价值与快照增长对比 1 项 + P4 治理计划与隔离还原往返 1 项 + P5 四层拓扑图 1 项）。
- **前端类型检查与构建**（`tsc --noEmit && vite build`）：**退出码 0**。
- **Windows x64 Release 编译**（`cargo build --release -j 1`）：**0 警告编译通过**，已生成 [Qixu.exe](file:///e:/qixu/Qixu.exe)。
- **独立验收样本**：已生成于 `%TEMP%\qixu-acceptance-fixture`（含 Rust+TS 混合项目、多子项目 Monorepo、同源双克隆、归档备份、独立 `.git` 与长期未变化项目），待桌面 GUI 实机点击验收。

---

## 已知限制

1. **软件足迹扫描的目录遍历深度**：为避免大型安装目录或 AppData 目录拖慢响应，`software::tally_bounded` 限制单目录最多统计 3,000–5,000 个条目（深度 3–4 层），超大缓存目录的字节数为有界下界估计。
2. **P2 疑似卸载残留属于低置信度线索**：未匹配 Uninstall/MSIX 且无活跃进程/服务/启动项/快捷方式引用的陈旧目录仅作为 `low` 置信度线索提示，不可自动删除或隔离。
3. **跨根目录项目迁移**：同一扫描根内的项目移动可自动继承 `id` 与 `previous_paths`；跨不同扫描根的移动当前会作为同 `identity_key` 多路径节点通过 `same_identity` 边关联。
4. **Windows 运行态构建约束**：本机内存/虚拟提交空间有限，在 `src-tauri` 下执行 Cargo 编译与测试必须使用 `--release -j 1`。

---

## 下一步建议

1. 使用桌面端 `Qixu.exe` 对独立验收样本目录与本机软件生态完成一次完整实机点击验收。
2. 根据实机体验微调 P2 软件名称/目录归一化白名单，减少系统组件噪音。
