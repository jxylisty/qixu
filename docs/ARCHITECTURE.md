# Qixu 系统架构（ARCHITECTURE）

## 技术栈

- **桌面壳层**：Tauri 2.11.6
- **后端核心**：Rust（`rusqlite` SQLite WAL + `blake3` + `image_hasher` + Win32 只读 FFI）
- **前端界面**：React 19 + TypeScript + Vite 7 + `lucide-react`
- **Windows 独立集成底座**：`windows-integration/`（`qixu-win-core`、`qixu-launcher`、`qixu-recovery`）

---

## 后端模块职责（`src-tauri/src/`）

| 模块 | 职责 | 写入边界 |
| :--- | :--- | :--- |
| `catalog.rs` | SQLite 初始化、Schema v1–v3 幂等迁移、文件浏览与汇总报告、增量索引同步 `sync_changes` | 仅读写 Qixu 自有 SQLite |
| `scan.rs` | P0 生产者-消费者流水线扫描、轻量级产物目录隔离统计 `tally_dir_lightweight`、两段式 BLAKE3 去重、感知哈希 | 对扫描目标完全只读 |
| `projects.rs` | P1 确定性项目识别、Git/子模块/Worktree 解析、项目迁移匹配、关联备份推导与项目详情查询 | 仅更新 `projects` / `project_artifacts` |
| `assets_db.rs` | Schema v3 统一资产图谱同步（`sync_all_projects_to_graph`）、根快照记录（`record_root_snapshot`）、P5 四层拓扑计算 | 仅更新统一资产表 |
| `software.rs` | P2 纯 Win32 只读采集（`advapi32` 注册表、`kernel32` 进程快照、`Get-AppxPackage`、`.lnk` 解析）与 AppData 足迹/残留关联 | **100% 只读系统，不改任何外部状态** |
| `space_value.rs` | P3 五层空间价值分桶、语义归因排行、`asset_snapshots` 增长对比 | 只读查询 |
| `governance.rs` | P4 治理方案生成（确定事实 vs 启发式推测）、带确认令牌的可逆隔离（`quarantine`）与还原（`restore`） | 仅在显式确认时移动选定项至 Qixu 隔离区 |
| `fileops.rs` | 日常文件复制/移动/回收站/撤销（复用 Win32 原生操作） | 用户显式触发 |
| `integration.rs` | 单实例 Named Pipe IPC、托盘、集成状态查询与只读恢复桥接 | 受用户开关控制 |

---

## 前端页面结构（`src/`）

- `main.tsx`：主窗口、标签页、导航栏（概览 / 文件浏览 / 资产扫描 / 智能治理 / 设置）与全局拖拽/文件操作进度条。
- `browser.tsx` & `preview.tsx`：本地/索引文件浏览、多选、剪贴板、常驻预览侧栏。
- `assets.tsx`：概览仪表盘、资产扫描容器（`大文件`、`大文件夹`、`项目考古`、`软件考古`、`空间价值`、`资产拓扑`）与设置页。
- `archaeology.tsx`（P1）、`software.tsx`（P2）、`space.tsx`（P3）、`governance.tsx`（P4）、`topology.tsx`（P5）。
