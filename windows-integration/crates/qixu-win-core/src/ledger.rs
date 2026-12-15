use crate::error::{CoreError, CoreResult};
use crate::ipc::unix_now_secs;
use crate::registry::{RegValue, RegistryBackend, RegistryHive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const LEDGER_SCHEMA_VERSION: u32 = 1;

fn allowed_value_names(id: &str) -> &'static [&'static str] {
    match id {
        "win_e_override" => &["", "DelegateExecute"],
        "dir_open_override" | "drive_open_override" => &[""],
        "folder_open_override" => &["", "DelegateExecute"],
        "autostart_run" => &["Qixu"],
        "ctx_dir_verb" | "ctx_bg_verb" | "ctx_drive_verb" => &["", "Icon"],
        "ctx_dir_cmd" | "ctx_bg_cmd" | "ctx_drive_cmd" => &[""],
        _ => &[],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedFeature {
    ContextMenuDirectory,
    ContextMenuBackground,
    ContextMenuDrive,
    WinEOverride,
    FolderOpenOverride,
    DriveOpenOverride,
    AutostartRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedEntry {
    pub id: String,
    pub feature: ManagedFeature,
    pub hive: RegistryHive,
    pub subkey: String,
    pub existed_before: bool,
    pub original_values: BTreeMap<String, RegValue>,
    pub written_values: BTreeMap<String, RegValue>,
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditOperation {
    pub timestamp_unix: u64,
    pub action: String,
    pub outcome: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryLedger {
    pub schema_version: u32,
    pub updated_at_unix: u64,
    pub launcher_path: String,
    pub icon_path: Option<String>,
    pub entries: Vec<ManagedEntry>,
    pub operations: Vec<AuditOperation>,
}

impl Default for RecoveryLedger {
    fn default() -> Self {
        Self {
            schema_version: LEDGER_SCHEMA_VERSION,
            updated_at_unix: unix_now_secs(),
            launcher_path: String::new(),
            icon_path: None,
            entries: Vec::new(),
            operations: Vec::new(),
        }
    }
}

impl RecoveryLedger {
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("com.qixu.desktop")
            .join("recovery")
            .join("ledger.json")
    }

    pub fn load_or_default(path: &Path) -> CoreResult<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let ledger: Self = serde_json::from_str(&raw)?;
        if ledger.schema_version != LEDGER_SCHEMA_VERSION {
            return Err(CoreError::Ledger(format!(
                "不支持的账本版本: {}",
                ledger.schema_version
            )));
        }
        let mut ids = std::collections::BTreeSet::new();
        for entry in &ledger.entries {
            if !ids.insert(&entry.id) {
                return Err(CoreError::Ledger("账本含重复条目".into()));
            }
            let allowed = match entry.id.as_str() {
                "win_e_override" => entry
                    .subkey
                    .eq_ignore_ascii_case(crate::takeover::WIN_E_CLSID_SUBKEY),
                "dir_open_override" => entry
                    .subkey
                    .eq_ignore_ascii_case(crate::takeover::DIRECTORY_OPEN_SUBKEY),
                "folder_open_override" => entry
                    .subkey
                    .eq_ignore_ascii_case(crate::takeover::FOLDER_OPEN_SUBKEY),
                "drive_open_override" => entry
                    .subkey
                    .eq_ignore_ascii_case(crate::takeover::DRIVE_OPEN_SUBKEY),
                "autostart_run" => entry
                    .subkey
                    .eq_ignore_ascii_case(crate::takeover::AUTOSTART_RUN_SUBKEY),
                "ctx_dir_verb" => entry
                    .subkey
                    .eq_ignore_ascii_case(r"Software\Classes\Directory\shell\QixuOpen"),
                "ctx_dir_cmd" => entry
                    .subkey
                    .eq_ignore_ascii_case(r"Software\Classes\Directory\shell\QixuOpen\command"),
                "ctx_bg_verb" => entry
                    .subkey
                    .eq_ignore_ascii_case(r"Software\Classes\Directory\Background\shell\QixuOpen"),
                "ctx_bg_cmd" => entry.subkey.eq_ignore_ascii_case(
                    r"Software\Classes\Directory\Background\shell\QixuOpen\command",
                ),
                "ctx_drive_verb" => entry
                    .subkey
                    .eq_ignore_ascii_case(r"Software\Classes\Drive\shell\QixuOpen"),
                "ctx_drive_cmd" => entry
                    .subkey
                    .eq_ignore_ascii_case(r"Software\Classes\Drive\shell\QixuOpen\command"),
                _ => false,
            };
            let names = allowed_value_names(&entry.id);
            if !allowed
                || entry.hive != RegistryHive::Hkcu
                || entry.written_values.is_empty()
                || entry
                    .written_values
                    .keys()
                    .any(|name| !names.contains(&name.as_str()))
                || entry
                    .original_values
                    .keys()
                    .any(|name| !names.contains(&name.as_str()))
            {
                return Err(CoreError::Ledger(format!(
                    "账本包含不受支持的注册表目标: {}",
                    entry.id
                )));
            }
        }
        Ok(ledger)
    }

    /// Writes the ledger atomically via a temporary file + rename in the same directory.
    pub fn save_atomic(&mut self, path: &Path) -> CoreResult<()> {
        self.updated_at_unix = unix_now_secs();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let payload = serde_json::to_string_pretty(self)?;
        use std::io::Write;
        let mut file = fs::File::create(&tmp)?;
        file.write_all(payload.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn push_audit(&mut self, action: &str, outcome: &str, detail: impl Into<String>) {
        if self.operations.len() >= 256 {
            self.operations.drain(..self.operations.len() - 255);
        }
        self.operations.push(AuditOperation {
            timestamp_unix: unix_now_secs(),
            action: action.to_string(),
            outcome: outcome.to_string(),
            detail: detail.into(),
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredRegistryEntry {
    pub id: String,
    pub feature: ManagedFeature,
    pub hive: RegistryHive,
    pub subkey: String,
    pub values: BTreeMap<String, RegValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "current_values", rename_all = "snake_case")]
pub enum OwnershipStatus {
    OwnedByQixu,
    CleanAbsent,
    ExternallyModified(BTreeMap<String, RegValue>),
    PartiallyDrifted(BTreeMap<String, RegValue>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreAction {
    RestoreOriginal,
    DeleteCreatedKey,
    SkipAlreadyClean,
    SkipExternalModified,
    ForceOverwriteExternal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryPlan {
    pub id: String,
    pub subkey: String,
    pub ownership: OwnershipStatus,
    pub action: RestoreAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryPlan {
    pub dry_run: bool,
    pub items: Vec<EntryPlan>,
}

pub fn inspect_entry(
    backend: &dyn RegistryBackend,
    entry: &ManagedEntry,
) -> CoreResult<OwnershipStatus> {
    let snap = backend.read_key_snapshot(entry.hive, &entry.subkey)?;
    if !snap.existed
        || entry
            .written_values
            .keys()
            .all(|name| !snap.values.contains_key(name))
    {
        return Ok(OwnershipStatus::CleanAbsent);
    }

    let mut all_match = !entry.written_values.is_empty();
    let mut any_match = false;
    for (k, expected) in &entry.written_values {
        if snap.values.get(k) == Some(expected) {
            any_match = true;
        } else {
            all_match = false;
        }
    }

    if all_match {
        Ok(OwnershipStatus::OwnedByQixu)
    } else if any_match {
        Ok(OwnershipStatus::PartiallyDrifted(snap.values))
    } else {
        Ok(OwnershipStatus::ExternallyModified(snap.values))
    }
}

pub fn plan_restore(
    backend: &dyn RegistryBackend,
    ledger: &RecoveryLedger,
    force: bool,
) -> CoreResult<RecoveryPlan> {
    plan_restore_filtered(backend, ledger, None, force)
}

pub fn plan_restore_filtered(
    backend: &dyn RegistryBackend,
    ledger: &RecoveryLedger,
    feature_filter: Option<&[ManagedFeature]>,
    force: bool,
) -> CoreResult<RecoveryPlan> {
    let mut items = Vec::with_capacity(ledger.entries.len());
    // Inspect in reverse order to mirror safe bottom-up restoration.
    for entry in ledger.entries.iter().rev() {
        if let Some(filter) = feature_filter {
            if !filter.contains(&entry.feature) {
                continue;
            }
        }
        let ownership = inspect_entry(backend, entry)?;
        let action = match &ownership {
            OwnershipStatus::CleanAbsent => {
                if !entry.original_values.is_empty() {
                    if force {
                        RestoreAction::ForceOverwriteExternal
                    } else {
                        RestoreAction::SkipExternalModified
                    }
                } else {
                    RestoreAction::SkipAlreadyClean
                }
            }
            OwnershipStatus::OwnedByQixu => {
                if entry.existed_before {
                    RestoreAction::RestoreOriginal
                } else {
                    RestoreAction::DeleteCreatedKey
                }
            }
            OwnershipStatus::ExternallyModified(_) | OwnershipStatus::PartiallyDrifted(_) => {
                if force {
                    RestoreAction::ForceOverwriteExternal
                } else {
                    RestoreAction::SkipExternalModified
                }
            }
        };
        items.push(EntryPlan {
            id: entry.id.clone(),
            subkey: entry.subkey.clone(),
            ownership,
            action,
        });
    }
    Ok(RecoveryPlan {
        dry_run: true,
        items,
    })
}

pub fn apply_restore(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    force: bool,
    dry_run: bool,
) -> CoreResult<RecoveryPlan> {
    apply_restore_filtered(backend, ledger, ledger_path, None, force, dry_run)
}

pub fn apply_restore_filtered(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    feature_filter: Option<&[ManagedFeature]>,
    force: bool,
    dry_run: bool,
) -> CoreResult<RecoveryPlan> {
    let mut plan = plan_restore_filtered(backend, ledger, feature_filter, force)?;
    plan.dry_run = dry_run;
    if dry_run {
        return Ok(plan);
    }

    let mut remaining_entries = Vec::new();
    let mut restored_count = 0usize;
    let mut skipped_conflict_count = 0usize;

    for entry in ledger.entries.iter().rev() {
        if let Some(filter) = feature_filter {
            if !filter.contains(&entry.feature) {
                remaining_entries.push(entry.clone());
                continue;
            }
        }
        let item = plan
            .items
            .iter_mut()
            .find(|p| p.id == entry.id)
            .expect("plan item must match ledger entry");

        if !force {
            let current = inspect_entry(backend, entry)?;
            if current != item.ownership {
                item.ownership = current;
                item.action = RestoreAction::SkipExternalModified;
            }
        }
        match item.action {
            RestoreAction::SkipAlreadyClean => {
                restored_count += 1;
            }
            RestoreAction::SkipExternalModified => {
                skipped_conflict_count += 1;
                remaining_entries.push(entry.clone());
            }
            RestoreAction::RestoreOriginal | RestoreAction::ForceOverwriteExternal => {
                if entry.existed_before {
                    for k in entry.written_values.keys() {
                        if !entry.original_values.contains_key(k) {
                            backend.delete_value(entry.hive, &entry.subkey, k)?;
                        }
                    }
                    if !entry.original_values.is_empty() {
                        backend.write_values(entry.hive, &entry.subkey, &entry.original_values)?;
                    }
                } else {
                    for k in entry.written_values.keys() {
                        backend.delete_value(entry.hive, &entry.subkey, k)?;
                    }
                    backend.delete_key_if_empty(entry.hive, &entry.subkey)?;
                }
                restored_count += 1;
            }
            RestoreAction::DeleteCreatedKey => {
                for k in entry.written_values.keys() {
                    backend.delete_value(entry.hive, &entry.subkey, k)?;
                }
                backend.delete_key_if_empty(entry.hive, &entry.subkey)?;
                restored_count += 1;
            }
        }
    }

    remaining_entries.reverse();
    ledger.entries = remaining_entries;
    ledger.push_audit(
        if feature_filter.is_some() {
            "restore_feature"
        } else {
            "restore"
        },
        if skipped_conflict_count == 0 {
            "ok"
        } else {
            "partial_conflict"
        },
        format!("restored={restored_count}, skipped_external={skipped_conflict_count}"),
    );
    ledger.save_atomic(ledger_path)?;
    backend.notify_shell_assoc_changed();

    Ok(plan)
}

/// Applies desired HKCU entries using strict backup-first transactional order:
/// 1. Inspect live registry & verify no unowned external values would be clobbered.
/// 2. Persist original values into `ledger` BEFORE writing any registry key.
/// 3. Write desired values to HKCU and update audit trail.
pub fn apply_managed_entries_transactional(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_path: &str,
    icon_path: Option<&str>,
    desired: &[DesiredRegistryEntry],
    dry_run: bool,
) -> CoreResult<Vec<ManagedEntry>> {
    let mut staged_entries = Vec::with_capacity(desired.len());
    let prior_written: BTreeMap<String, BTreeMap<String, RegValue>> = ledger
        .entries
        .iter()
        .map(|entry| (entry.id.clone(), entry.written_values.clone()))
        .collect();

    for item in desired {
        let names = allowed_value_names(&item.id);
        if names.is_empty()
            || item
                .values
                .keys()
                .any(|name| !names.contains(&name.as_str()))
        {
            return Err(CoreError::Ledger(format!(
                "不受支持的注册表值名称: {}",
                item.id
            )));
        }
        let live = backend.read_key_snapshot(item.hive, &item.subkey)?;
        if live.values.keys().any(|name| {
            item.values
                .keys()
                .any(|k| k != name && k.eq_ignore_ascii_case(name))
        }) {
            return Err(CoreError::OwnershipConflict(
                "检测到同名注册表值，已中止".into(),
            ));
        }
        let existing_ledger = ledger.entries.iter().find(|e| e.id == item.id);

        if let Some(prev) = existing_ledger {
            // Preserve the true original pre-Qixu state across updates.
            if live.existed {
                let matches_prev_written = prev
                    .written_values
                    .iter()
                    .all(|(k, v)| live.values.get(k) == Some(v));
                let matches_desired = item
                    .values
                    .iter()
                    .all(|(k, v)| live.values.get(k) == Some(v));
                if !matches_prev_written && !matches_desired {
                    return Err(CoreError::OwnershipConflict(format!(
                        "键 {} 已被外部修改，拒绝覆盖",
                        item.subkey
                    )));
                }
            }
            staged_entries.push(ManagedEntry {
                id: item.id.clone(),
                feature: item.feature.clone(),
                hive: item.hive,
                subkey: item.subkey.clone(),
                existed_before: prev.existed_before,
                original_values: prev.original_values.clone(),
                written_values: item.values.clone(),
                created_at_unix: unix_now_secs(),
            });
        } else {
            if live.existed {
                let already_same = item
                    .values
                    .iter()
                    .all(|(k, v)| live.values.get(k) == Some(v));
                if !already_same && item.values.keys().any(|k| live.values.contains_key(k)) {
                    return Err(CoreError::OwnershipConflict(format!(
                        "键 {} 已存在非栖序配置，已中止写入以保护原有设置",
                        item.subkey
                    )));
                }
            }
            staged_entries.push(ManagedEntry {
                id: item.id.clone(),
                feature: item.feature.clone(),
                hive: item.hive,
                subkey: item.subkey.clone(),
                existed_before: live.existed,
                original_values: live
                    .values
                    .into_iter()
                    .filter(|(key, _)| item.values.contains_key(key))
                    .collect(),
                written_values: item.values.clone(),
                created_at_unix: unix_now_secs(),
            });
        }
    }

    if dry_run {
        return Ok(staged_entries);
    }

    // Step 2: Persist backup ledger BEFORE touching Windows Registry.
    ledger.launcher_path = launcher_path.to_string();
    ledger.icon_path = icon_path.map(str::to_string);
    for entry in &staged_entries {
        if let Some(slot) = ledger.entries.iter_mut().find(|e| e.id == entry.id) {
            *slot = entry.clone();
        } else {
            ledger.entries.push(entry.clone());
        }
    }
    ledger.push_audit(
        "backup_before_write",
        "ok",
        format!("staged {} entries", staged_entries.len()),
    );
    ledger.save_atomic(ledger_path)?;

    // Step 3: Write HKCU registry values.
    for entry in &staged_entries {
        let live = backend.read_key_snapshot(entry.hive, &entry.subkey)?;
        if live.values.keys().any(|name| {
            entry
                .written_values
                .keys()
                .any(|k| k != name && k.eq_ignore_ascii_case(name))
        }) {
            return Err(CoreError::OwnershipConflict(
                "注册表值在备份后被修改".into(),
            ));
        }
        let previous = prior_written.get(&entry.id);
        let managed_names_clear = entry.written_values.keys().all(|name| {
            live.values.get(name).is_none()
                || live.values.get(name) == entry.written_values.get(name)
                || entry.original_values.get(name) == live.values.get(name)
                || previous.is_some_and(|old| old.get(name) == live.values.get(name))
        });
        if !managed_names_clear {
            return Err(CoreError::OwnershipConflict(format!(
                "键 {} 在备份后发生变化，拒绝写入",
                entry.subkey
            )));
        }
        backend.write_values(entry.hive, &entry.subkey, &entry.written_values)?;
    }

    ledger.push_audit(
        "write_registry",
        "ok",
        format!("applied {} HKCU entries", staged_entries.len()),
    );
    ledger.save_atomic(ledger_path)?;
    backend.notify_shell_assoc_changed();

    Ok(staged_entries)
}
