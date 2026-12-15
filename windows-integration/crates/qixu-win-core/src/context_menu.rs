use crate::error::CoreResult;
use crate::ledger::{
    apply_managed_entries_transactional, apply_restore_filtered, inspect_entry,
    DesiredRegistryEntry, ManagedEntry, ManagedFeature, OwnershipStatus, RecoveryLedger,
    RecoveryPlan,
};
use crate::registry::{RegValue, RegistryBackend, RegistryHive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const MENU_VERB_KEY: &str = "QixuOpen";
pub const MENU_DISPLAY_NAME: &str = "使用栖序打开";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMenuKeyStatus {
    pub id: String,
    pub subkey: String,
    pub tracked_in_ledger: bool,
    pub live_exists: bool,
    pub ownership: Option<OwnershipStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMenuStatusReport {
    pub items: Vec<ContextMenuKeyStatus>,
}

fn static_targets() -> [(&'static str, ManagedFeature, &'static str, &'static str); 6] {
    [
        (
            "ctx_dir_verb",
            ManagedFeature::ContextMenuDirectory,
            r"Software\Classes\Directory\shell\QixuOpen",
            "%1",
        ),
        (
            "ctx_dir_cmd",
            ManagedFeature::ContextMenuDirectory,
            r"Software\Classes\Directory\shell\QixuOpen\command",
            "%1",
        ),
        (
            "ctx_bg_verb",
            ManagedFeature::ContextMenuBackground,
            r"Software\Classes\Directory\Background\shell\QixuOpen",
            "%V",
        ),
        (
            "ctx_bg_cmd",
            ManagedFeature::ContextMenuBackground,
            r"Software\Classes\Directory\Background\shell\QixuOpen\command",
            "%V",
        ),
        (
            "ctx_drive_verb",
            ManagedFeature::ContextMenuDrive,
            r"Software\Classes\Drive\shell\QixuOpen",
            "%1",
        ),
        (
            "ctx_drive_cmd",
            ManagedFeature::ContextMenuDrive,
            r"Software\Classes\Drive\shell\QixuOpen\command",
            "%1",
        ),
    ]
}

/// Builds the 6 HKCU static context-menu registry entries for
/// `Directory`, `Directory\Background`, and `Drive`.
pub fn build_context_menu_entries(
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
) -> Vec<DesiredRegistryEntry> {
    let launcher_str = launcher_exe.to_string_lossy();
    let icon_str = icon_exe
        .unwrap_or(launcher_exe)
        .to_string_lossy()
        .into_owned();

    let mut out = Vec::with_capacity(6);
    for (id, feature, subkey, arg_token) in static_targets() {
        let mut values = BTreeMap::new();
        if id.ends_with("_verb") {
            values.insert(String::new(), RegValue::Sz(MENU_DISPLAY_NAME.to_string()));
            values.insert("Icon".to_string(), RegValue::Sz(format!("{icon_str},0")));
        } else {
            values.insert(
                String::new(),
                RegValue::Sz(format!(
                    "\"{launcher_str}\" --from-context-menu --open \"{arg_token}\""
                )),
            );
        }
        out.push(DesiredRegistryEntry {
            id: id.to_string(),
            feature,
            hive: RegistryHive::Hkcu,
            subkey: subkey.to_string(),
            values,
        });
    }
    out
}

pub fn inspect_context_menu_status(
    backend: &dyn RegistryBackend,
    ledger: &RecoveryLedger,
) -> CoreResult<ContextMenuStatusReport> {
    let mut items = Vec::with_capacity(6);
    for (id, _, subkey, _) in static_targets() {
        let snap = backend.read_key_snapshot(RegistryHive::Hkcu, subkey)?;
        let ledger_entry = ledger.entries.iter().find(|e| e.id == id);
        let ownership = match ledger_entry {
            Some(entry) => Some(inspect_entry(backend, entry)?),
            None => None,
        };
        items.push(ContextMenuKeyStatus {
            id: id.to_string(),
            subkey: subkey.to_string(),
            tracked_in_ledger: ledger_entry.is_some(),
            live_exists: snap.existed,
            ownership,
        });
    }
    Ok(ContextMenuStatusReport { items })
}

pub fn install_context_menu(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
    dry_run: bool,
) -> CoreResult<Vec<ManagedEntry>> {
    let desired = build_context_menu_entries(launcher_exe, icon_exe);
    let launcher_str = launcher_exe.to_string_lossy().into_owned();
    let icon_str = icon_exe.map(|p| p.to_string_lossy().into_owned());
    apply_managed_entries_transactional(
        backend,
        ledger,
        ledger_path,
        &launcher_str,
        icon_str.as_deref(),
        &desired,
        dry_run,
    )
}

pub fn uninstall_context_menu(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    force: bool,
    dry_run: bool,
) -> CoreResult<RecoveryPlan> {
    apply_restore_filtered(
        backend,
        ledger,
        ledger_path,
        Some(&[
            ManagedFeature::ContextMenuDirectory,
            ManagedFeature::ContextMenuBackground,
            ManagedFeature::ContextMenuDrive,
        ]),
        force,
        dry_run,
    )
}
