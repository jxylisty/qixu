use super::*;
use catalog::connect;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, serde::Serialize)]
pub struct GovernanceCandidate {
    pub asset_id: Option<String>,
    pub target_path: String,
    pub name: String,
    pub action_kind: String, // "quarantine" | "review_manual"
    pub category: String,
    pub bytes: i64,
    pub risk_level: String,     // "low" | "medium" | "high"
    pub confidence: String,     // "high" | "medium" | "low"
    pub fact_type: String,      // "fact" | "heuristic"
    pub regenerability: String, // "high" | "medium" | "uncertain" | "none"
    pub evidence: String,
}

fn collect_candidates(e: &Engine, root: &str) -> Result<Vec<GovernanceCandidate>> {
    let c = connect(e)?;
    let scope = "(?1='' OR root=?1)";
    let mut out = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    // 1. High-regenerability project dependencies, build targets, and caches -> low risk quarantine candidates
    {
        let mut stmt = c.prepare(&format!(
            "SELECT a.project_id, a.path, a.name, a.category, a.bytes, a.regenerability, a.confidence, a.evidence, p.name
             FROM project_artifacts a
             LEFT JOIN projects p ON p.id = a.project_id
             WHERE (?1='' OR a.root=?1)
               AND a.project_id IS NOT NULL
               AND a.category IN ('dependency','build_artifact','cache','test_artifact')
               AND a.bytes > 0
             ORDER BY a.bytes DESC LIMIT 80"
        ))?;
        for r in stmt.query_map([root], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })? {
            let (pid, path, name, cat, bytes, regen, conf, ev, pname) = r?;
            if !seen_paths.insert(path.to_lowercase()) {
                continue;
            }
            let is_low_risk = regen == "high" && conf == "high";
            let action_kind = if is_low_risk { "quarantine" } else { "review_manual" };
            let risk = if is_low_risk { "low" } else { "medium" };
            let fact_type = if conf == "high" { "fact" } else { "heuristic" };
            let proj_label = pname.unwrap_or_else(|| "已识别项目".into());
            out.push(GovernanceCandidate {
                asset_id: Some(format!("proj:{pid}")),
                target_path: path,
                name: format!("{proj_label} / {name}"),
                action_kind: action_kind.into(),
                category: cat,
                bytes,
                risk_level: risk.into(),
                confidence: conf,
                fact_type: fact_type.into(),
                regenerability: regen,
                evidence: format!(
                    "{ev}（{}）",
                    if is_low_risk {
                        "确定事实：可由包管理器或重新编译无损重建"
                    } else {
                        "可能含构建交付物，需人工确认"
                    }
                ),
            });
        }
    }

    // 2. Software caches & logs (when scope is global)
    if root.is_empty() {
        let mut stmt = c.prepare(
            "SELECT f.asset_id, f.locator, f.name, f.role, f.bytes, f.regenerability, f.confidence, f.evidence, a.name
             FROM asset_footprints f
             JOIN assets a ON a.id = f.asset_id
             WHERE f.asset_id LIKE 'sw:%' AND f.footprint_type='filesystem'
               AND f.role IN ('cache','logs') AND f.bytes > 1048576
             ORDER BY f.bytes DESC LIMIT 30",
        )?;
        for r in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })? {
            let (aid, path, name, role, bytes, regen, conf, ev, sw_name) = r?;
            if !seen_paths.insert(path.to_lowercase()) {
                continue;
            }
            out.push(GovernanceCandidate {
                asset_id: Some(aid),
                target_path: path,
                name: format!("{sw_name} · {name}"),
                action_kind: if conf == "high" { "quarantine" } else { "review_manual" }.into(),
                category: format!("software_{role}"),
                bytes,
                risk_level: "medium".into(),
                confidence: conf.clone(),
                fact_type: if conf == "high" { "fact" } else { "heuristic" }.into(),
                regenerability: regen,
                evidence: format!("{ev}（请确认对应软件已关闭后再隔离）"),
            });
        }

        // 3. Low-confidence suspected uninstalled leftovers -> strictly manual review only!
        let mut lstmt = c.prepare(
            "SELECT id, name, primary_path, total_bytes, evidence
             FROM assets WHERE kind='software' AND status='uninstalled_leftover' AND total_bytes > 0
             ORDER BY total_bytes DESC LIMIT 20",
        )?;
        for r in lstmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })? {
            let (aid, name, path_opt, bytes, ev_raw) = r?;
            let Some(path) = path_opt else {
                continue;
            };
            if !seen_paths.insert(path.to_lowercase()) {
                continue;
            }
            let ev: Vec<String> = serde_json::from_str(&ev_raw).unwrap_or_default();
            out.push(GovernanceCandidate {
                asset_id: Some(aid),
                target_path: path,
                name: format!("疑似残留: {name}"),
                action_kind: "review_manual".into(),
                category: "software_leftover".into(),
                bytes,
                risk_level: "high".into(),
                confidence: "low".into(),
                fact_type: "heuristic".into(),
                regenerability: "uncertain".into(),
                evidence: ev.join("；"),
            });
        }
    }

    // 4. P0 exact duplicate groups (top 20 groups) -> review_manual (never auto-pick survivor)
    let phys_expr =
        "CASE WHEN vol_serial!=0 THEN printf('%d:%d:%d',vol_serial,file_id_hi,file_id_lo) ELSE path END";
    let mut dstmt = c.prepare(&format!(
        "SELECT min(path), count(DISTINCT {phys_expr}) AS phys_n, max(bytes) AS b
         FROM items
         WHERE {scope} AND digest IS NOT NULL AND kind!='folder'
         GROUP BY digest
         HAVING count(DISTINCT {phys_expr}) > 1
         ORDER BY (count(DISTINCT {phys_expr}) - 1) * max(bytes) DESC LIMIT 20"
    ))?;
    for r in dstmt.query_map([root], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
    })? {
        let (sample_path, phys_n, b) = r?;
        let wasted = (phys_n - 1) * b;
        if wasted <= 0 {
            continue;
        }
        out.push(GovernanceCandidate {
            asset_id: None,
            target_path: sample_path.clone(),
            name: format!(
                "{}（共 {phys_n} 份完全相同副本）",
                Path::new(&sample_path).file_name().unwrap_or_default().to_string_lossy()
            ),
            action_kind: "review_manual".into(),
            category: "duplicate_file".into(),
            bytes: wasted,
            risk_level: "medium".into(),
            confidence: "high".into(),
            fact_type: "fact".into(),
            regenerability: "none".into(),
            evidence: "确定事实：BLAKE3 内容摘要与文件大小完全一致（请到「重复内容」核实原件与备份后手工处理）".into(),
        });
    }

    Ok(out)
}

pub fn preview_plan(e: &Engine, root: &str) -> Result<Value> {
    let items = collect_candidates(e, root)?;
    let low_risk_bytes: i64 = items
        .iter()
        .filter(|i| i.risk_level == "low")
        .map(|i| i.bytes)
        .sum();
    let medium_risk_bytes: i64 = items
        .iter()
        .filter(|i| i.risk_level == "medium")
        .map(|i| i.bytes)
        .sum();
    let high_risk_bytes: i64 = items
        .iter()
        .filter(|i| i.risk_level == "high")
        .map(|i| i.bytes)
        .sum();
    let quarantinable_count = items.iter().filter(|i| i.action_kind == "quarantine").count();

    Ok(json!({
        "summary": {
            "total_items": items.len(),
            "quarantinable_count": quarantinable_count,
            "low_risk_bytes": low_risk_bytes,
            "medium_risk_bytes": medium_risk_bytes,
            "high_risk_bytes": high_risk_bytes
        },
        "actions": items
    }))
}

pub fn save_plan(e: &Engine, root: &str, title: Option<String>) -> Result<Value> {
    let items = collect_candidates(e, root)?;
    let now_ts = now();
    let plan_id = format!("plan-{}", now_ts / 1_000_000);
    let plan_title = title.unwrap_or_else(|| {
        if root.is_empty() {
            "全局数字资产治理计划".to_string()
        } else {
            format!("{} 治理计划", Path::new(root).file_name().unwrap_or_default().to_string_lossy())
        }
    });

    let total_bytes: i64 = items.iter().map(|i| i.bytes).sum();
    let db = connect(e)?;
    db.execute_batch("BEGIN IMMEDIATE")?;
    let res = (|| -> Result<Vec<Value>> {
        db.execute(
            "INSERT INTO governance_plans(id, created_at, title, status, summary_json) VALUES (?,?,?,?,?)",
            params![
                plan_id,
                now_ts,
                plan_title,
                "proposed",
                json!({"total_items": items.len(), "total_bytes": total_bytes, "root": root}).to_string()
            ],
        )?;
        let mut ins = db.prepare_cached(
            "INSERT INTO governance_actions(
                plan_id, asset_id, target_path, action_kind, category, bytes,
                risk_level, confidence, regenerability, evidence, status
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        )?;
        let mut saved_actions = Vec::new();
        for item in &items {
            ins.execute(params![
                plan_id,
                item.asset_id,
                item.target_path,
                item.action_kind,
                item.category,
                item.bytes,
                item.risk_level,
                item.confidence,
                item.regenerability,
                item.evidence,
                "proposed"
            ])?;
            let id = db.last_insert_rowid();
            saved_actions.push(json!({
                "id": id,
                "plan_id": plan_id,
                "asset_id": item.asset_id,
                "target_path": item.target_path,
                "name": item.name,
                "action_kind": item.action_kind,
                "category": item.category,
                "bytes": item.bytes,
                "risk_level": item.risk_level,
                "confidence": item.confidence,
                "fact_type": item.fact_type,
                "regenerability": item.regenerability,
                "evidence": item.evidence,
                "status": "proposed"
            }));
        }
        Ok(saved_actions)
    })();

    let actions = match res {
        Ok(a) => {
            db.execute_batch("COMMIT")?;
            a
        }
        Err(err) => {
            let _ = db.execute_batch("ROLLBACK");
            return Err(err);
        }
    };

    Ok(json!({
        "plan": {
            "id": plan_id,
            "created_at": now_ts,
            "title": plan_title,
            "status": "proposed",
            "total_bytes": total_bytes
        },
        "actions": actions
    }))
}

fn is_forbidden_quarantine_target(p: &Path, db_dir: &Path) -> bool {
    if p.starts_with(db_dir) || db_dir.starts_with(p) {
        return true;
    }
    let s = path_string(p).trim_end_matches('\\').to_lowercase();
    if s.len() <= 3 {
        return true;
    }
    s.starts_with("c:\\windows") || s == "c:\\program files" || s == "c:\\program files (x86)"
}

pub fn execute_quarantine(e: &Engine, action_ids: Vec<i64>, confirm_token: &str) -> Result<Value> {
    if confirm_token != "CONFIRM_QUARANTINE" {
        bail!("需要显式确认令牌才能执行隔离操作")
    }
    if action_ids.is_empty() {
        bail!("未选择任何待隔离项")
    }

    let db_dir = e.db.parent().unwrap().to_path_buf();
    let quarantine_root = db_dir.join("quarantine");
    fs::create_dir_all(&quarantine_root)?;

    let db = connect(e)?;
    let mut moved_from: Vec<PathBuf> = Vec::new();
    let mut results = Vec::new();
    let now_ts = now();

    for aid in action_ids {
        let row: Option<(String, String, String, i64, String, String, String, String)> = db
            .prepare(
                "SELECT plan_id, target_path, action_kind, bytes, risk_level, regenerability, evidence, status
                 FROM governance_actions WHERE id=?",
            )?
            .query_row([aid], |r| {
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
            })
            .optional()?;

        let Some((plan_id, target_str, action_kind, bytes, risk_level, regen, evidence, status)) = row else {
            continue;
        };

        if status != "proposed" {
            results.push(json!({"id": aid, "status": status, "message": "该项状态不允许重复隔离"}));
            continue;
        }
        if action_kind != "quarantine" || risk_level == "high" || regen == "none" {
            bail!("安全拦截：不允许对高风险或不可再生项执行自动隔离 ({target_str})")
        }

        let src = PathBuf::from(&target_str);
        if !src.exists() {
            db.execute("UPDATE governance_actions SET status='skipped' WHERE id=?", [aid])?;
            results.push(json!({"id": aid, "status": "skipped", "message": "目标路径已不存在"}));
            continue;
        }
        if is_forbidden_quarantine_target(&src, &db_dir) {
            bail!("安全拦截：受保护的系统目录或栖序数据目录禁止隔离 ({target_str})")
        }

        let slot_dir = quarantine_root.join(&plan_id).join(format!("act_{aid}"));
        fs::create_dir_all(&slot_dir)?;
        let leaf_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("item_{aid}"));
        let dst = slot_dir.join(&leaf_name);

        fileops::move_local(&src, &dst)?;
        let manifest = json!({
            "action_id": aid,
            "plan_id": plan_id,
            "original_path": target_str,
            "quarantine_path": path_string(&dst),
            "bytes": bytes,
            "evidence": evidence,
            "quarantined_at": now_ts
        });
        fs::write(slot_dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;

        db.execute(
            "UPDATE governance_actions SET status='quarantined', quarantine_path=?1, executed_at=?2 WHERE id=?3",
            params![path_string(&dst), now_ts, aid],
        )?;
        db.execute(
            "UPDATE governance_plans SET status='partially_executed' WHERE id=?",
            [&plan_id],
        )?;
        moved_from.push(src);
        results.push(json!({
            "id": aid,
            "status": "quarantined",
            "quarantine_path": path_string(&dst)
        }));
    }

    if !moved_from.is_empty() {
        let _ = catalog::sync_changes(e, &moved_from, &[]);
    }

    Ok(json!({
        "executed": results.len(),
        "results": results
    }))
}

pub fn restore_quarantine(e: &Engine, action_id: i64) -> Result<Value> {
    let db = connect(e)?;
    let row: Option<(String, String, Option<String>, String)> = db
        .prepare(
            "SELECT plan_id, target_path, quarantine_path, status FROM governance_actions WHERE id=?",
        )?
        .query_row([action_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;

    let Some((_plan_id, target_str, q_opt, status)) = row else {
        bail!("未找到对应的隔离记录")
    };
    if status != "quarantined" {
        bail!("该记录当前不在已隔离状态")
    }
    let q_str = q_opt.ok_or_else(|| anyhow::anyhow!("缺少隔离路径记录"))?;
    let q_path = PathBuf::from(&q_str);
    let target = PathBuf::from(&target_str);

    if !q_path.exists() {
        bail!("隔离区文件已不存在：{q_str}")
    }
    if target.exists() {
        bail!("原位置已存在同名文件或目录，为防止覆盖已拒绝还原：{target_str}")
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    fileops::move_local(&q_path, &target)?;
    if let Some(slot_dir) = q_path.parent() {
        let _ = fs::remove_file(slot_dir.join("manifest.json"));
        let _ = fs::remove_dir(slot_dir);
    }

    let now_ts = now();
    db.execute(
        "UPDATE governance_actions SET status='restored', restored_at=?1 WHERE id=?2",
        params![now_ts, action_id],
    )?;
    let _ = catalog::sync_changes(e, &[], std::slice::from_ref(&target));

    Ok(json!({
        "id": action_id,
        "status": "restored",
        "target_path": target_str
    }))
}

pub fn history(e: &Engine) -> Result<Value> {
    let c = connect(e)?;
    let plans: Vec<Value> = c
        .prepare("SELECT id, created_at, title, status, summary_json FROM governance_plans ORDER BY created_at DESC LIMIT 20")?
        .query_map([], |r| {
            let sum_raw: String = r.get(4)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "created_at": r.get::<_, i64>(1)?,
                "title": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
                "summary": serde_json::from_str::<Value>(&sum_raw).unwrap_or(json!({}))
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let actions: Vec<Value> = c
        .prepare(
            "SELECT id, plan_id, target_path, action_kind, category, bytes, risk_level,
                    confidence, regenerability, evidence, status, quarantine_path, executed_at, restored_at
             FROM governance_actions
             WHERE status IN ('quarantined','restored','proposed')
             ORDER BY coalesce(executed_at, id) DESC LIMIT 120",
        )?
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "plan_id": r.get::<_, String>(1)?,
                "target_path": r.get::<_, String>(2)?,
                "action_kind": r.get::<_, String>(3)?,
                "category": r.get::<_, String>(4)?,
                "bytes": r.get::<_, i64>(5)?,
                "risk_level": r.get::<_, String>(6)?,
                "confidence": r.get::<_, String>(7)?,
                "regenerability": r.get::<_, String>(8)?,
                "evidence": r.get::<_, String>(9)?,
                "status": r.get::<_, String>(10)?,
                "quarantine_path": r.get::<_, Option<String>>(11)?,
                "executed_at": r.get::<_, Option<i64>>(12)?,
                "restored_at": r.get::<_, Option<i64>>(13)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(json!({
        "plans": plans,
        "actions": actions
    }))
}
