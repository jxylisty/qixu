use super::*;
use catalog::connect;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// P3: Read-only Space Value Analysis & Snapshot Growth Tracking.
pub fn space_value_report(e: &Engine, root: &str) -> Result<Value> {
    let c = connect(e)?;
    let scope = "(?1='' OR root=?1)";
    let phys_expr =
        "CASE WHEN vol_serial!=0 THEN printf('%d:%d:%d',vol_serial,file_id_hi,file_id_lo) ELSE path END";

    // 1. Project value buckets (non-overlapping exclusive own totals)
    let (proj_core, proj_regen, proj_caution): (i64, i64, i64) = c.query_row(
        &format!(
            "SELECT coalesce(sum(source_bytes+doc_bytes+git_bytes),0),
                    coalesce(sum(dep_bytes+cache_bytes+test_bytes),0),
                    coalesce(sum(build_bytes+other_artifact_bytes),0)
             FROM projects WHERE {scope} AND primary_type!='unclassified_git'"
        ),
        [root],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;

    // Split `target`/`obj`/`.next` (high regenerability) vs `dist`/`build`/`vendor`/`bin` (caution_review) accurately from project_artifacts
    let (art_high_regen, art_caution): (i64, i64) = c.query_row(
        &format!(
            "SELECT coalesce(sum(CASE WHEN regenerability='high' THEN bytes ELSE 0 END),0),
                    coalesce(sum(CASE WHEN regenerability IN ('medium','uncertain') THEN bytes ELSE 0 END),0)
             FROM project_artifacts WHERE {scope} AND project_id IS NOT NULL AND category NOT IN ('backup','documentation')"
        ),
        [root],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    let (orphan_bytes, unclassified_git_bytes): (i64, i64) = (
        c.query_row(
            &format!(
                "SELECT coalesce(sum(bytes),0) FROM project_artifacts WHERE {scope} AND project_id IS NULL AND category!='backup'"
            ),
            [root],
            |r| r.get(0),
        )?,
        c.query_row(
            &format!(
                "SELECT coalesce(sum(total_bytes),0) FROM projects WHERE {scope} AND primary_type='unclassified_git'"
            ),
            [root],
            |r| r.get(0),
        )?,
    );

    // Software footprints (system-wide) when root is empty, or zero when scoped to a folder
    let (sw_core, sw_caution, sw_leftover): (i64, i64, i64) = if root.is_empty() {
        (
            c.query_row(
                "SELECT coalesce(sum(bytes),0) FROM asset_footprints WHERE asset_id LIKE 'sw:%' AND role IN ('install_dir','config','user_data')",
                [],
                |r| r.get(0),
            )?,
            c.query_row(
                "SELECT coalesce(sum(bytes),0) FROM asset_footprints WHERE asset_id LIKE 'sw:%' AND role IN ('cache','logs')",
                [],
                |r| r.get(0),
            )?,
            c.query_row(
                "SELECT coalesce(sum(total_bytes),0) FROM assets WHERE kind='software' AND status='uninstalled_leftover'",
                [],
                |r| r.get(0),
            )?,
        )
    } else {
        (0, 0, 0)
    };

    // P0 duplicate savings
    let dup_saved: i64 = c.query_row(
        &format!(
            "SELECT coalesce(sum((phys_n - 1) * b), 0)
             FROM (
                 SELECT count(DISTINCT {phys_expr}) AS phys_n,
                        max(bytes) AS b,
                        max(CASE WHEN ?1='' OR root=?1 THEN 1 ELSE 0 END) AS in_scope
                 FROM items WHERE digest IS NOT NULL
                 GROUP BY digest
                 HAVING count(DISTINCT {phys_expr}) > 1 AND in_scope = 1
             )"
        ),
        [root],
        |r| r.get(0),
    )?;

    // Non-project indexed files (media, documents, archives, etc.)
    let indexed_non_folder: i64 = c.query_row(
        &format!("SELECT coalesce(sum(bytes),0) FROM items WHERE {scope} AND kind!='folder'"),
        [root],
        |r| r.get(0),
    )?;
    let unattributed_files = (indexed_non_folder - proj_core).max(0);

    let core_irreplaceable = proj_core + sw_core + unattributed_files;
    let regenerable_dev = if art_high_regen + art_caution > 0 {
        art_high_regen
    } else {
        proj_regen
    };
    let caution_review = (if art_high_regen + art_caution > 0 {
        art_caution
    } else {
        proj_caution
    }) + sw_caution;
    let unassigned_leftover = orphan_bytes + unclassified_git_bytes + sw_leftover;

    let total_evaluated =
        core_irreplaceable + regenerable_dev + caution_review + dup_saved + unassigned_leftover;

    // 2. Top Space Consumers with semantic attribution
    let mut consumers: Vec<Value> = Vec::new();
    {
        let mut ps = c.prepare(&format!(
            "SELECT id, name, path, primary_type, inclusive_bytes, dep_bytes+build_bytes+cache_bytes+test_bytes, confidence
             FROM projects WHERE {scope} AND primary_type!='unclassified_git'
             ORDER BY inclusive_bytes DESC LIMIT 20"
        ))?;
        for r in ps.query_map([root], |r| {
            let pid: String = r.get(0)?;
            let name: String = r.get(1)?;
            let path: String = r.get(2)?;
            let ptype: String = r.get(3)?;
            let total: i64 = r.get(4)?;
            let rec: i64 = r.get(5)?;
            let conf: String = r.get(6)?;
            Ok(json!({
                "asset_id": format!("proj:{pid}"),
                "kind": "project",
                "name": name,
                "path": path,
                "why_it_exists": format!("{ptype} 开发项目（含源码、依赖与构建产物）"),
                "total_bytes": total,
                "reclaimable_bytes": rec,
                "confidence": conf
            }))
        })? {
            consumers.push(r?);
        }
    }

    if root.is_empty() {
        let mut ss = c.prepare(
            "SELECT id, name, primary_path, install_source, total_bytes, reclaimable_bytes, confidence, status
             FROM assets WHERE kind='software' AND total_bytes > 0
             ORDER BY total_bytes DESC LIMIT 15",
        )?;
        for r in ss.query_map([], |r| {
            let sid: String = r.get(0)?;
            let name: String = r.get(1)?;
            let path: Option<String> = r.get(2)?;
            let src: String = r.get(3)?;
            let total: i64 = r.get(4)?;
            let rec: i64 = r.get(5)?;
            let conf: String = r.get(6)?;
            let status: String = r.get(7)?;
            let why = if status == "uninstalled_leftover" {
                "疑似软件卸载后遗留目录（待确认）".to_string()
            } else {
                format!("已安装软件足迹 ({src})")
            };
            Ok(json!({
                "asset_id": sid,
                "kind": if status == "uninstalled_leftover" { "leftover" } else { "software" },
                "name": name,
                "path": path.unwrap_or_default(),
                "why_it_exists": why,
                "total_bytes": total,
                "reclaimable_bytes": rec,
                "confidence": conf
            }))
        })? {
            consumers.push(r?);
        }
    }
    consumers.sort_by(|a, b| b["total_bytes"].as_i64().cmp(&a["total_bytes"].as_i64()));
    consumers.truncate(25);

    // 3. Snapshot History & Abnormal Growth Diff
    let snap_scope = if root.is_empty() { "" } else { root };
    let mut snapshots_raw: Vec<(i64, i64, String, i64, i64, i64, i64, i64, i64, String)> = if snap_scope.is_empty() {
        c.prepare(
            "SELECT id, captured_at, scope, total_bytes, file_count, project_count, software_count, reclaimable_bytes, duplicate_bytes, breakdown_json
             FROM asset_snapshots WHERE scope!='system:software' ORDER BY captured_at DESC LIMIT 24",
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
                r.get(9)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
    } else {
        c.prepare(
            "SELECT id, captured_at, scope, total_bytes, file_count, project_count, software_count, reclaimable_bytes, duplicate_bytes, breakdown_json
             FROM asset_snapshots WHERE scope=?1 ORDER BY captured_at DESC LIMIT 24",
        )?
        .query_map([snap_scope], |r| {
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
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?
    };

    // Group by scope to compute per-scope delta & latest vs previous breakdown diff
    let mut snapshots_json: Vec<Value> = Vec::new();
    let mut growing_items: Vec<Value> = Vec::new();
    let mut by_scope: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, row) in snapshots_raw.iter().enumerate() {
        by_scope.entry(row.2.clone()).or_default().push(idx);
    }

    for (sc, indices) in &by_scope {
        for (pos, &idx) in indices.iter().enumerate() {
            let (id, ts, _scope, tb, fc, pc, swc, rb, db, _) = &snapshots_raw[idx];
            let (delta_bytes, delta_files) = if pos + 1 < indices.len() {
                let prev = &snapshots_raw[indices[pos + 1]];
                (tb - prev.3, fc - prev.4)
            } else {
                (0, 0)
            };
            snapshots_json.push(json!({
                "id": id,
                "captured_at": ts,
                "scope": sc,
                "total_bytes": tb,
                "file_count": fc,
                "project_count": pc,
                "software_count": swc,
                "reclaimable_bytes": rb,
                "duplicate_bytes": db,
                "delta_bytes": delta_bytes,
                "delta_files": delta_files
            }));
        }

        if indices.len() >= 2 {
            let cur_bd: BTreeMap<String, i64> =
                serde_json::from_str(&snapshots_raw[indices[0]].9).unwrap_or_default();
            let prev_bd: BTreeMap<String, i64> =
                serde_json::from_str(&snapshots_raw[indices[1]].9).unwrap_or_default();
            for (path, &cur_b) in &cur_bd {
                let prev_b = prev_bd.get(path).copied().unwrap_or(0);
                let delta = cur_b - prev_b;
                if delta > 0 {
                    let pct = if prev_b > 0 {
                        (delta as f64 / prev_b as f64) * 100.0
                    } else {
                        100.0
                    };
                    growing_items.push(json!({
                        "scope": sc,
                        "path": path,
                        "name": Path::new(path).file_name().unwrap_or_default().to_string_lossy(),
                        "prev_bytes": prev_b,
                        "current_bytes": cur_b,
                        "delta_bytes": delta,
                        "growth_pct": pct.round() as i64
                    }));
                }
            }
        }
    }
    snapshots_raw.clear();
    snapshots_json.sort_by(|a, b| b["captured_at"].as_i64().cmp(&a["captured_at"].as_i64()));
    growing_items.sort_by(|a, b| b["delta_bytes"].as_i64().cmp(&a["delta_bytes"].as_i64()));
    growing_items.truncate(20);

    Ok(json!({
        "buckets": {
            "total_evaluated": total_evaluated,
            "core_irreplaceable": core_irreplaceable,
            "regenerable_dev": regenerable_dev,
            "caution_review": caution_review,
            "duplicates": dup_saved,
            "unassigned_leftover": unassigned_leftover
        },
        "consumers": consumers,
        "snapshots": snapshots_json,
        "growing_items": growing_items
    }))
}
