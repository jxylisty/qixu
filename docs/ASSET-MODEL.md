# 统一资产关系数据库模型（ASSET-MODEL）

Qixu 使用单一本机 SQLite（WAL 模式，Schema `PRAGMA user_version = 3`）承载物理索引与语义关系，不引入外部图数据库或 AI 服务。

---

## 六层数据架构

1. **物理文件事实层（P0）**
   - `roots`、`scan_rules`、`items`、`items_stage`、`similar`、`scan_issues`
   - 只索引常规文件与目录；大型依赖/构建目录（`node_modules`、`target`、`.venv` 等）**绝不展开写入 `items`**，避免索引膨胀。
2. **项目关系扩展层（P1，向后兼容保留）**
   - `projects`：记录 `id`、`identity_key`、`identity_confidence`、`tech_types`、`parent_project_id`、`total_bytes`（自身去重）/ `inclusive_bytes`（含子项目）、`source_mtime`、`previous_paths`、`scan_status`。
   - `project_artifacts`：轻量统计的依赖、构建产物、缓存、测试产物、Git 历史、文档与关联备份。
3. **统一资产实体层（Schema v3：`assets`）**
   - `kind`：`project` | `software` | `unclassified`
   - `identity_key` + `identity_confidence`：同一 Git 远端的多份本地克隆各自保留独立 `id`（`proj:<hash>`），通过 `same_identity` 边关联而不合并。
   - `status`：`active` | `uninstalled_leftover` | `unreadable` | `migrated` | `unconfirmed`。
4. **资产足迹层（Schema v3：`asset_footprints`）**
   - 统一表达文件系统目录（`filesystem`）、Uninstall 注册表、MSIX 包、自启动（`startup`）、系统服务（`service`）、运行进程（`process`）与快捷方式（`shortcut`）。
   - 每条足迹均携带 `role`、`regenerability`（`high`/`medium`/`uncertain`/`none`）、`confidence`、`needs_review` 与可读 `evidence`。
5. **资产关系边层（Schema v3：`asset_edges`）**
   - `parent_of`（Monorepo 父子项目）
   - `same_identity`（同源克隆）
   - `backup_of`（项目备份）
   - `uses_runtime`（跨层边：项目技术栈 ↔ 本机已安装工具链/运行时）
6. **历史快照与治理层（Schema v3：`asset_snapshots`、`governance_plans`、`governance_actions`）**
   - `asset_snapshots`：每次扫描记录聚合指标与 Top 目录/项目字节分布 JSON，供 P3 追踪异常增长。
   - `governance_plans` / `governance_actions`：记录治理方案、风险与置信度、隔离区路径与还原时间戳。

---

## 迁移策略（v0 → v1 → v2 → v3）

- 所有升级均在 `catalog::init` 内以 `PRAGMA user_version` 幂等执行，保留全部存量 `items` 与 `projects`。
- v2 → v3 迁移自动调用 `assets_db::sync_all_projects_to_graph`，将历史 `projects` / `project_artifacts` 无损同步到 `assets` / `asset_footprints` / `asset_edges`。
