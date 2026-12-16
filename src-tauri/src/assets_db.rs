use super::*;
use catalog::connect;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Synchronize P1 `projects` and `project_artifacts` into the unified `assets`,
/// `asset_footprints`, and `asset_edges` graph without dropping existing `software`
/// assets, and rebuild cross-layer `uses_runtime` edges against installed software.
pub fn sync_all_projects_to_graph(tx: &Connection, now_ts: i64) -> Result<()> {
    // 1. Remove stale project-owned edges & footprints/assets before re-syncing cleanly.
    tx.execute(
        "DELETE FROM asset_edges WHERE edge_type IN ('parent_of', 'same_identity', 'backup_of', 'uses_runtime')",
        [],
    )?;
    tx.execute("DELETE FROM asset_footprints WHERE asset_id LIKE 'proj:%' OR (asset_id IS NULL AND footprint_type='filesystem')", [])?;
    tx.execute("DELETE FROM assets WHERE id LIKE 'proj:%'", [])?;

    struct ProjInfo {
        asset_id: String,
        identity_key: String,
        identity_confidence: String,
        root: String,
        path: String,
        name: String,
        primary_type: String,
        tech_types: Vec<String>,
        parent_project_id: Option<String>,
        is_monorepo: bool,
        is_mixed: bool,
        git_remote: Option<String>,
        git_branch: Option<String>,
        git_kind: String,
        total_bytes: i64,
        inclusive_bytes: i64,
        reclaimable_bytes: i64,
        source_mtime: i64,
        first_seen_at: i64,
        last_seen_at: i64,
        confidence: String,
        scan_status: String,
        evidence_json: String,
        previous_paths: String,
    }

    let projs: Vec<ProjInfo> = tx
        .prepare(
            "SELECT id, identity_key, identity_confidence, root, path, name, primary_type,
                    tech_types, evidence, parent_project_id, is_monorepo, is_mixed,
                    git_remote, git_branch, git_kind,
                    dep_bytes, build_bytes, cache_bytes, test_bytes,
                    total_bytes, inclusive_bytes, source_mtime, first_seen_at, last_seen_at,
                    confidence, scan_status, previous_paths
             FROM projects",
        )?
        .query_map([], |r| {
            let raw_id: String = r.get(0)?;
            let tech_raw: String = r.get(7)?;
            let tech_types: Vec<String> = serde_json::from_str(&tech_raw).unwrap_or_default();
            let dep: i64 = r.get(15)?;
            let bld: i64 = r.get(16)?;
            let cac: i64 = r.get(17)?;
            let tst: i64 = r.get(18)?;
            Ok(ProjInfo {
                asset_id: format!("proj:{raw_id}"),
                identity_key: r.get(1)?,
                identity_confidence: r.get(2)?,
                root: r.get(3)?,
                path: r.get(4)?,
                name: r.get(5)?,
                primary_type: r.get(6)?,
                tech_types,
                evidence_json: r.get(8)?,
                parent_project_id: r.get(9)?,
                is_monorepo: r.get::<_, i64>(10)? != 0,
                is_mixed: r.get::<_, i64>(11)? != 0,
                git_remote: r.get(12)?,
                git_branch: r.get(13)?,
                git_kind: r.get(14)?,
                reclaimable_bytes: dep + bld + cac + tst,
                total_bytes: r.get(19)?,
                inclusive_bytes: r.get(20)?,
                source_mtime: r.get(21)?,
                first_seen_at: r.get(22)?,
                last_seen_at: r.get(23)?,
                confidence: r.get(24)?,
                scan_status: r.get(25)?,
                previous_paths: r.get(26)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    {
        let mut ins_asset = tx.prepare_cached(
            "INSERT OR REPLACE INTO assets(
                id, kind, identity_key, identity_confidence, name, primary_path,
                publisher, version, install_source, status, confidence, evidence,
                total_bytes, reclaimable_bytes, first_seen_at, last_seen_at,
                previous_paths, metadata_json
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;

        for p in &projs {
            let kind = if p.primary_type == "unclassified_git" {
                "unclassified"
            } else {
                "project"
            };
            let status = if p.scan_status == "unreadable" {
                "unreadable"
            } else if p.primary_type == "unclassified_git" {
                "unconfirmed"
            } else if p.previous_paths != "[]" && !p.previous_paths.is_empty() {
                "migrated"
            } else {
                "active"
            };
            let meta = json!({
                "root": p.root,
                "primary_type": p.primary_type,
                "tech_types": p.tech_types,
                "is_monorepo": p.is_monorepo,
                "is_mixed": p.is_mixed,
                "git_remote": p.git_remote,
                "git_branch": p.git_branch,
                "git_kind": p.git_kind,
                "inclusive_bytes": p.inclusive_bytes,
                "source_mtime": p.source_mtime
            })
            .to_string();

            ins_asset.execute(params![
                p.asset_id,
                kind,
                p.identity_key,
                p.identity_confidence,
                p.name,
                p.path,
                "",
                "",
                p.primary_type,
                status,
                p.confidence,
                p.evidence_json,
                p.total_bytes,
                p.reclaimable_bytes,
                p.first_seen_at,
                p.last_seen_at,
                p.previous_paths,
                meta
            ])?;
        }
    }

    // 2. Sync project_artifacts -> asset_footprints
    {
        let mut art_stmt = tx.prepare(
            "SELECT project_id, path, name, category, bytes, file_count, mtime,
                    regenerability, confidence, needs_review, evidence, scan_status, last_seen_at
             FROM project_artifacts",
        )?;
        let rows: Vec<(Option<String>, String, String, String, i64, i64, i64, String, String, i64, String, String, i64)> =
            art_stmt
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

        let mut ins_fp = tx.prepare_cached(
            "INSERT OR REPLACE INTO asset_footprints(
                asset_id, footprint_type, role, locator, name, bytes, file_count,
                mtime, regenerability, confidence, needs_review, evidence, scan_status, last_seen_at
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;

        for (pid, path, name, cat, bytes, files, mtime, regen, conf, rev, ev, st, seen) in rows {
            let aid = pid.map(|id| format!("proj:{id}"));
            ins_fp.execute(params![
                aid,
                "filesystem",
                cat,
                path,
                name,
                bytes,
                files,
                mtime,
                regen,
                conf,
                rev,
                ev,
                st,
                seen
            ])?;
        }
    }

    // 3. Build project-to-project edges (parent_of, same_identity)
    {
        let mut ins_edge = tx.prepare_cached(
            "INSERT OR IGNORE INTO asset_edges(from_asset_id, to_asset_id, edge_type, confidence, evidence, last_seen_at)
             VALUES (?,?,?,?,?,?)",
        )?;
        let valid_ids: HashSet<&str> = projs.iter().map(|p| p.asset_id.as_str()).collect();
        let mut by_ident: HashMap<&str, Vec<&ProjInfo>> = HashMap::new();

        for p in &projs {
            if let Some(pid) = &p.parent_project_id {
                let parent_aid = format!("proj:{pid}");
                if valid_ids.contains(parent_aid.as_str()) {
                    ins_edge.execute(params![
                        parent_aid,
                        p.asset_id,
                        "parent_of",
                        "high",
                        "Monorepo/嵌套子项目层级关系",
                        now_ts
                    ])?;
                }
            }
            if p.identity_confidence != "low" && p.primary_type != "unclassified_git" {
                by_ident.entry(p.identity_key.as_str()).or_default().push(p);
            }
        }

        for (_k, group) in by_ident {
            if group.len() > 1 {
                let primary = group[0];
                for clone in &group[1..] {
                    ins_edge.execute(params![
                        primary.asset_id,
                        clone.asset_id,
                        "same_identity",
                        clone.identity_confidence,
                        format!("共享项目身份 {}", primary.identity_key),
                        now_ts
                    ])?;
                }
            }
        }

        // 4. Cross-layer uses_runtime edges (project ecosystem -> installed software)
        let sw_rows: Vec<(String, String)> = tx
            .prepare("SELECT id, name FROM assets WHERE kind='software' AND status='active'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        for p in &projs {
            if p.primary_type == "unclassified_git" {
                continue;
            }
            for (sw_id, sw_name) in &sw_rows {
                let sl = sw_name.to_lowercase();
                let mut matched_reason: Option<&'static str> = None;

                if p.git_kind != "none" && (sl == "git" || sl.starts_with("git ")) {
                    matched_reason = Some("项目包含 Git 仓库且本机已安装 Git");
                } else if p.tech_types.iter().any(|t| t == "Rust")
                    && (sl.contains("rust") || sl.contains("cargo") || sl.contains("visual studio"))
                {
                    matched_reason = Some("Rust 项目与本机编译/工具链关联");
                } else if p.tech_types.iter().any(|t| t == "Node.js")
                    && (sl.contains("node.js") || sl.contains("nodejs") || sl.contains("pnpm") || sl.contains("yarn"))
                {
                    matched_reason = Some("Node.js 项目与本机 Node 运行时关联");
                } else if p.tech_types.iter().any(|t| t == "Python") && sl.contains("python") {
                    matched_reason = Some("Python 项目与本机 Python 运行时关联");
                } else if p.tech_types.iter().any(|t| t == "Go")
                    && (sl.starts_with("go ") || sl.contains("go programming"))
                {
                    matched_reason = Some("Go 项目与本机 Go 工具链关联");
                } else if p.tech_types.iter().any(|t| t == "Java")
                    && (sl.contains("jdk") || sl.contains("java") || sl.contains("openjdk") || sl.contains("intellij"))
                {
                    matched_reason = Some("Java 项目与本机 JDK/IDE 关联");
                } else if p.tech_types.iter().any(|t| t == ".NET")
                    && (sl.contains(".net") || sl.contains("visual studio"))
                {
                    matched_reason = Some(".NET 项目与本机 .NET/VS 工具链关联");
                }

                if let Some(reason) = matched_reason {
                    ins_edge.execute(params![
                        p.asset_id,
                        sw_id,
                        "uses_runtime",
                        "medium",
                        reason,
                        now_ts
                    ])?;
                }
            }
        }
    }

    Ok(())
}

/// Persist an `asset_snapshots` entry for a scanned root so P3 can compute growth trends.
pub fn record_root_snapshot(tx: &Connection, root: &str, now_ts: i64) -> Result<()> {
    let (total_bytes, file_count): (i64, i64) = tx.query_row(
        "SELECT coalesce(sum(bytes),0), count(*) FROM items WHERE root=? AND kind!='folder'",
        [root],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    let (project_count, proj_reclaimable, proj_bytes): (i64, i64, i64) = tx.query_row(
        "SELECT count(*),
                coalesce(sum(dep_bytes+build_bytes+cache_bytes+test_bytes),0),
                coalesce(sum(total_bytes),0)
         FROM projects WHERE root=? AND primary_type!='unclassified_git'",
        [root],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;

    let duplicate_bytes: i64 = tx.query_row(
        "SELECT coalesce(sum((cnt - 1) * b), 0)
         FROM (
             SELECT count(*) AS cnt, max(bytes) AS b
             FROM items WHERE root=? AND digest IS NOT NULL AND kind!='folder'
             GROUP BY digest HAVING count(*) > 1
         )",
        [root],
        |r| r.get(0),
    )?;

    // Capture top 30 projects + top-level folders byte breakdown for P3 growth diffing.
    let mut breakdown: BTreeMap<String, i64> = BTreeMap::new();
    {
        let mut ps = tx.prepare(
            "SELECT path, inclusive_bytes FROM projects WHERE root=? AND primary_type!='unclassified_git'
             ORDER BY inclusive_bytes DESC LIMIT 20",
        )?;
        for r in ps.query_map([root], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (p, b) = r?;
            breakdown.insert(p, b);
        }
    }
    {
        let mut fs_stmt = tx.prepare(
            "SELECT path, bytes FROM items WHERE root=? AND parent=? AND kind='folder'
             ORDER BY bytes DESC LIMIT 20",
        )?;
        for r in fs_stmt.query_map([root, root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (p, b) = r?;
            breakdown.entry(p).or_insert(b);
        }
    }

    let software_count: i64 = tx.query_row(
        "SELECT count(*) FROM assets WHERE kind='software' AND status='active'",
        [],
        |r| r.get(0),
    )?;

    tx.execute(
        "INSERT INTO asset_snapshots(
            captured_at, scope, total_bytes, file_count, project_count,
            software_count, reclaimable_bytes, duplicate_bytes, breakdown_json
         ) VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            now_ts,
            root,
            total_bytes.max(proj_bytes),
            file_count,
            project_count,
            software_count,
            proj_reclaimable,
            duplicate_bytes,
            serde_json::to_string(&breakdown)?
        ],
    )?;
    Ok(())
}

/// P5 Digital Asset Topology (Smartscape-style 4-tier layered graph).
pub fn topology_graph(e: &Engine, root: &str) -> Result<Value> {
    let c = connect(e)?;
    let mut nodes: Vec<Value> = Vec::new();
    let mut edges: Vec<Value> = Vec::new();
    let mut node_ids: HashSet<String> = HashSet::new();

    // Tier 1: Installed Software & Runtimes (cap at 24 heaviest/connected so SVG stays legible)
    let sw_rows: Vec<(String, String, String, String, i64, i64, String, String)> = c
        .prepare(
            "SELECT id, name, install_source, status, total_bytes, reclaimable_bytes, confidence, metadata_json
             FROM assets WHERE kind='software' AND status='active'
             ORDER BY total_bytes DESC, name LIMIT 24",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    for (id, name, src, status, bytes, reclaimable, conf, meta_raw) in &sw_rows {
        let meta: Value = serde_json::from_str(meta_raw).unwrap_or(json!({}));
        let running = meta["running_processes"].as_i64().unwrap_or(0);
        let svcs = meta["services"].as_i64().unwrap_or(0);
        let sublabel = if running > 0 || svcs > 0 {
            format!("{src} · 运行中 {running} / 服务 {svcs}")
        } else {
            src.clone()
        };
        node_ids.insert(id.clone());
        nodes.push(json!({
            "id": id,
            "asset_id": id,
            "tier": 1,
            "kind": "software",
            "label": name,
            "sublabel": sublabel,
            "bytes": bytes,
            "reclaimable_bytes": reclaimable,
            "confidence": conf,
            "status": status
        }));
    }

    // Tier 2: Projects (scoped by root if provided)
    let proj_sql = if root.is_empty() {
        "SELECT id, name, primary_type, path, inclusive_bytes, dep_bytes+build_bytes+cache_bytes+test_bytes, confidence, scan_status
         FROM projects WHERE primary_type!='unclassified_git' ORDER BY inclusive_bytes DESC LIMIT 30"
            .to_string()
    } else {
        "SELECT id, name, primary_type, path, inclusive_bytes, dep_bytes+build_bytes+cache_bytes+test_bytes, confidence, scan_status
         FROM projects WHERE root=?1 AND primary_type!='unclassified_git' ORDER BY inclusive_bytes DESC LIMIT 30"
            .to_string()
    };

    let mut proj_stmt = c.prepare(&proj_sql)?;
    let proj_rows: Vec<(String, String, String, String, i64, i64, String, String)> = if root.is_empty() {
        proj_stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        proj_stmt
            .query_map([root], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };

    for (raw_id, name, ptype, path, bytes, reclaimable, conf, st) in &proj_rows {
        let aid = format!("proj:{raw_id}");
        node_ids.insert(aid.clone());
        nodes.push(json!({
            "id": aid,
            "asset_id": format!("proj:{raw_id}"),
            "tier": 2,
            "kind": "project",
            "label": name,
            "sublabel": ptype,
            "path": path,
            "bytes": bytes,
            "reclaimable_bytes": reclaimable,
            "confidence": conf,
            "status": st
        }));
    }

    // Tier 3: Heaviest Footprints (dependencies, build artifacts, caches, software cache/config)
    let fp_rows: Vec<(i64, Option<String>, String, String, String, String, i64, String, String)> = c
        .prepare(
            "SELECT id, asset_id, footprint_type, role, locator, name, bytes, confidence, evidence
             FROM asset_footprints
             WHERE role IN ('dependency','build_artifact','cache','test_artifact','git_history','config','logs','user_data')
               AND bytes > 0
             ORDER BY bytes DESC LIMIT 36",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    for (fid, aid_opt, ftype, role, locator, name, bytes, conf, ev) in fp_rows {
        if let Some(aid) = aid_opt {
            if !node_ids.contains(&aid) {
                continue;
            }
            let nid = format!("fp:{fid}");
            node_ids.insert(nid.clone());
            nodes.push(json!({
                "id": nid,
                "asset_id": aid,
                "tier": 3,
                "kind": role,
                "label": name,
                "sublabel": format!("{role} · {ftype}"),
                "path": locator,
                "bytes": bytes,
                "reclaimable_bytes": if matches!(role.as_str(), "dependency" | "cache" | "test_artifact" | "logs" | "build_artifact") { bytes } else { 0 },
                "confidence": conf,
                "status": "active"
            }));
            edges.push(json!({
                "from": aid,
                "to": nid,
                "edge_type": "owns_footprint",
                "confidence": conf,
                "evidence": ev
            }));
        }
    }

    // Tier 4: Backups & Uninstalled Leftovers
    let backup_rows: Vec<(i64, String, String, String, i64, String, String)> = c
        .prepare(
            "SELECT id, project_id, name, path, bytes, confidence, evidence
             FROM project_artifacts WHERE category='backup'
             ORDER BY bytes DESC LIMIT 16",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    for (bid, pid, name, path, bytes, conf, ev) in backup_rows {
        let proj_aid = format!("proj:{pid}");
        if !node_ids.contains(&proj_aid) {
            continue;
        }
        let nid = format!("bak:{bid}");
        node_ids.insert(nid.clone());
        nodes.push(json!({
            "id": nid,
            "asset_id": proj_aid,
            "tier": 4,
            "kind": "backup",
            "label": name,
            "sublabel": "项目关联备份",
            "path": path,
            "bytes": bytes,
            "reclaimable_bytes": 0,
            "confidence": conf,
            "status": "unconfirmed"
        }));
        edges.push(json!({
            "from": proj_aid,
            "to": nid,
            "edge_type": "backup_of",
            "confidence": conf,
            "evidence": ev
        }));
    }

    let leftover_rows: Vec<(String, String, Option<String>, i64, String)> = c
        .prepare(
            "SELECT id, name, primary_path, total_bytes, confidence
             FROM assets WHERE kind='software' AND status='uninstalled_leftover'
             ORDER BY total_bytes DESC LIMIT 12",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    for (lid, name, path, bytes, conf) in leftover_rows {
        node_ids.insert(lid.clone());
        nodes.push(json!({
            "id": lid,
            "asset_id": lid,
            "tier": 4,
            "kind": "leftover",
            "label": name,
            "sublabel": "疑似卸载残留（待确认）",
            "path": path,
            "bytes": bytes,
            "reclaimable_bytes": 0,
            "confidence": conf,
            "status": "uninstalled_leftover"
        }));
    }

    // Asset-to-asset edges from `asset_edges` where both endpoints are visible
    let edge_rows: Vec<(String, String, String, String, String)> = c
        .prepare("SELECT from_asset_id, to_asset_id, edge_type, confidence, evidence FROM asset_edges")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    for (from_id, to_id, etype, conf, ev) in edge_rows {
        if node_ids.contains(&from_id) && node_ids.contains(&to_id) {
            edges.push(json!({
                "from": from_id,
                "to": to_id,
                "edge_type": etype,
                "confidence": conf,
                "evidence": ev
            }));
        }
    }

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "stats": {
            "total_nodes": nodes.len(),
            "total_edges": edges.len(),
            "tier1_software": nodes.iter().filter(|n| n["tier"] == 1).count(),
            "tier2_projects": nodes.iter().filter(|n| n["tier"] == 2).count(),
            "tier3_footprints": nodes.iter().filter(|n| n["tier"] == 3).count(),
            "tier4_backups_leftovers": nodes.iter().filter(|n| n["tier"] == 4).count(),
        }
    }))
}
