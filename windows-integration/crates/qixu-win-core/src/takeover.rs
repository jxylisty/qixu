use crate::context_menu::{inspect_context_menu_status, install_context_menu};
use crate::error::CoreResult;
use crate::ledger::{
    apply_managed_entries_transactional, apply_restore_filtered, inspect_entry,
    DesiredRegistryEntry, ManagedFeature, OwnershipStatus, RecoveryLedger, RecoveryPlan,
};
use crate::registry::{RegValue, RegistryBackend, RegistryHive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const WIN_E_CLSID_SUBKEY: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";
pub const DIRECTORY_OPEN_SUBKEY: &str = r"Software\Classes\Directory\shell\open\command";
pub const FOLDER_OPEN_SUBKEY: &str = r"Software\Classes\Folder\shell\open\command";
pub const DRIVE_OPEN_SUBKEY: &str = r"Software\Classes\Drive\shell\open\command";
pub const AUTOSTART_RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const AUTOSTART_VALUE_NAME: &str = "Qixu";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureLiveStatus {
    pub id: String,
    pub label: String,
    pub experimental: bool,
    /// `"off"` | `"active"` | `"external_conflict"` | `"drifted"`
    pub state: String,
    pub enabled: bool,
    pub tracked_in_ledger: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupLiveStatus {
    pub ledger_path: String,
    pub ledger_exists: bool,
    pub tracked_entries: usize,
    pub last_updated_unix: u64,
    pub distribution_mode: String,
    pub path_drifted: bool,
    pub recorded_launcher_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBinaryStatus {
    pub desktop_exe: String,
    pub launcher_exe: String,
    pub launcher_available: bool,
    pub recovery_exe: String,
    pub recovery_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationStatus {
    /// `"normal"` | `"partial_takeover"` | `"full_takeover"` | `"degraded"` | `"conflict"`
    pub overall_mode: String,
    pub win_e: FeatureLiveStatus,
    pub folder_open: FeatureLiveStatus,
    pub drive_open: FeatureLiveStatus,
    pub context_menu: FeatureLiveStatus,
    pub autostart: FeatureLiveStatus,
    pub backup: BackupLiveStatus,
    pub binaries: RuntimeBinaryStatus,
}

pub fn build_win_e_entries(launcher_exe: &Path) -> Vec<DesiredRegistryEntry> {
    let launcher = launcher_exe.to_string_lossy();
    let mut values = BTreeMap::new();
    values.insert(
        String::new(),
        RegValue::Sz(format!("\"{launcher}\" --win-e")),
    );
    // Empty DelegateExecute masks HKLM handler in HKCR merged view without modifying HKLM.
    values.insert("DelegateExecute".to_string(), RegValue::Sz(String::new()));

    vec![DesiredRegistryEntry {
        id: "win_e_override".to_string(),
        feature: ManagedFeature::WinEOverride,
        hive: RegistryHive::Hkcu,
        subkey: WIN_E_CLSID_SUBKEY.to_string(),
        values,
    }]
}

pub fn build_folder_open_entries(launcher_exe: &Path) -> Vec<DesiredRegistryEntry> {
    let launcher = launcher_exe.to_string_lossy();

    let mut dir_vals = BTreeMap::new();
    dir_vals.insert(
        String::new(),
        RegValue::Sz(format!("\"{launcher}\" --shell-open --open \"%1\"")),
    );

    let mut folder_vals = BTreeMap::new();
    folder_vals.insert(
        String::new(),
        RegValue::Sz(format!("\"{launcher}\" --shell-open --open \"%1\"")),
    );
    folder_vals.insert("DelegateExecute".to_string(), RegValue::Sz(String::new()));

    vec![
        DesiredRegistryEntry {
            id: "dir_open_override".to_string(),
            feature: ManagedFeature::FolderOpenOverride,
            hive: RegistryHive::Hkcu,
            subkey: DIRECTORY_OPEN_SUBKEY.to_string(),
            values: dir_vals,
        },
        DesiredRegistryEntry {
            id: "folder_open_override".to_string(),
            feature: ManagedFeature::FolderOpenOverride,
            hive: RegistryHive::Hkcu,
            subkey: FOLDER_OPEN_SUBKEY.to_string(),
            values: folder_vals,
        },
    ]
}

pub fn build_drive_open_entries(launcher_exe: &Path) -> Vec<DesiredRegistryEntry> {
    let launcher = launcher_exe.to_string_lossy();
    let mut values = BTreeMap::new();
    values.insert(
        String::new(),
        RegValue::Sz(format!("\"{launcher}\" --shell-open --open \"%1\"")),
    );

    vec![DesiredRegistryEntry {
        id: "drive_open_override".to_string(),
        feature: ManagedFeature::DriveOpenOverride,
        hive: RegistryHive::Hkcu,
        subkey: DRIVE_OPEN_SUBKEY.to_string(),
        values,
    }]
}

pub fn build_autostart_entries(desktop_exe: &Path) -> Vec<DesiredRegistryEntry> {
    let desktop = desktop_exe.to_string_lossy();
    let mut values = BTreeMap::new();
    values.insert(
        AUTOSTART_VALUE_NAME.to_string(),
        RegValue::Sz(format!("\"{desktop}\" --background")),
    );

    vec![DesiredRegistryEntry {
        id: "autostart_run".to_string(),
        feature: ManagedFeature::AutostartRun,
        hive: RegistryHive::Hkcu,
        subkey: AUTOSTART_RUN_SUBKEY.to_string(),
        values,
    }]
}

fn inspect_desired_feature(
    backend: &dyn RegistryBackend,
    ledger: &RecoveryLedger,
    id: &str,
    label: &str,
    experimental: bool,
    desired: &[DesiredRegistryEntry],
) -> CoreResult<FeatureLiveStatus> {
    let mut all_active = !desired.is_empty();
    let mut any_tracked = false;
    let mut any_conflict = false;
    let mut any_drifted = false;

    for item in desired {
        let snap = backend.read_key_snapshot(item.hive, &item.subkey)?;
        let ledger_entry = ledger.entries.iter().find(|e| e.id == item.id);
        if let Some(entry) = ledger_entry {
            any_tracked = true;
            match inspect_entry(backend, entry)? {
                OwnershipStatus::OwnedByQixu => {
                    let matches_current_bin = item
                        .values
                        .iter()
                        .all(|(k, v)| snap.values.get(k) == Some(v));
                    if !matches_current_bin {
                        all_active = false;
                        any_drifted = true;
                    }
                }
                OwnershipStatus::CleanAbsent => {
                    all_active = false;
                    any_drifted = true;
                }
                OwnershipStatus::ExternallyModified(_) | OwnershipStatus::PartiallyDrifted(_) => {
                    all_active = false;
                    any_conflict = true;
                }
            }
        } else {
            all_active = false;
            if snap.existed {
                let any_overlap = item.values.keys().any(|k| snap.values.contains_key(k));
                if any_overlap {
                    any_conflict = true;
                }
            }
        }
    }

    let (state, detail) = if any_conflict {
        (
            "external_conflict",
            "检测到非栖序的第三方或系统覆写值，已保护现有设置".to_string(),
        )
    } else if all_active {
        ("active", "HKCU 实时注册表校验已生效".to_string())
    } else if any_drifted || any_tracked {
        (
            "drifted",
            "账本与系统当前注册表不一致（可能因 Windows 更新或移动程序目录导致）".to_string(),
        )
    } else {
        ("off", "未修改，保持 Windows 默认行为".to_string())
    };

    Ok(FeatureLiveStatus {
        id: id.to_string(),
        label: label.to_string(),
        experimental,
        state: state.to_string(),
        enabled: state == "active",
        tracked_in_ledger: any_tracked,
        detail,
    })
}

fn detect_distribution_mode(desktop_exe: &Path) -> String {
    let lower = desktop_exe.to_string_lossy().to_ascii_lowercase();
    if lower.contains("\\program files\\")
        || lower.contains("\\appdata\\local\\programs\\")
        || desktop_exe
            .parent()
            .is_some_and(|p| p.join("uninstall.exe").is_file())
    {
        "installed".to_string()
    } else {
        "portable".to_string()
    }
}

pub fn inspect_integration_status(
    backend: &dyn RegistryBackend,
    ledger_path: &Path,
    desktop_exe: &Path,
    launcher_exe: &Path,
    recovery_exe: &Path,
) -> CoreResult<IntegrationStatus> {
    let ledger_exists = ledger_path.exists();
    let ledger = RecoveryLedger::load_or_default(ledger_path)?;

    let win_e = inspect_desired_feature(
        backend,
        &ledger,
        "win_e",
        "Win + E 快捷键接管",
        true,
        &build_win_e_entries(launcher_exe),
    )?;
    let folder_open = inspect_desired_feature(
        backend,
        &ledger,
        "folder_open",
        "普通文件夹打开接管",
        true,
        &build_folder_open_entries(launcher_exe),
    )?;
    let drive_open = inspect_desired_feature(
        backend,
        &ledger,
        "drive_open",
        "磁盘打开接管",
        true,
        &build_drive_open_entries(launcher_exe),
    )?;
    let autostart = inspect_desired_feature(
        backend,
        &ledger,
        "autostart",
        "开机自动启动",
        false,
        &build_autostart_entries(desktop_exe),
    )?;

    let ctx_report = inspect_context_menu_status(backend, &ledger)?;
    let ctx_all_owned = ctx_report
        .items
        .iter()
        .all(|i| matches!(i.ownership, Some(OwnershipStatus::OwnedByQixu)));
    let ctx_any_tracked = ctx_report.items.iter().any(|i| i.tracked_in_ledger);
    let ctx_any_conflict = ctx_report.items.iter().any(|i| {
        matches!(
            i.ownership,
            Some(OwnershipStatus::ExternallyModified(_) | OwnershipStatus::PartiallyDrifted(_))
        ) || (!i.tracked_in_ledger && i.live_exists)
    });
    let (ctx_state, ctx_detail) = if ctx_any_conflict {
        ("external_conflict", "检测到同名右键菜单项冲突")
    } else if ctx_all_owned {
        ("active", "Directory / Background / Drive 已注册")
    } else if ctx_any_tracked {
        ("drifted", "部分右键菜单键缺失或已偏离")
    } else {
        ("off", "未注册右键菜单")
    };
    let context_menu = FeatureLiveStatus {
        id: "context_menu".to_string(),
        label: "右键菜单「使用栖序打开」".to_string(),
        experimental: false,
        state: ctx_state.to_string(),
        enabled: ctx_state == "active",
        tracked_in_ledger: ctx_any_tracked,
        detail: ctx_detail.to_string(),
    };

    let current_launcher_str = launcher_exe.to_string_lossy().into_owned();
    let path_drifted = !ledger.launcher_path.is_empty()
        && !ledger.entries.is_empty()
        && !ledger
            .launcher_path
            .eq_ignore_ascii_case(&current_launcher_str);

    let any_conflict = [&win_e, &folder_open, &drive_open, &context_menu, &autostart]
        .iter()
        .any(|f| f.state == "external_conflict");
    let any_drifted = [&win_e, &folder_open, &drive_open, &context_menu, &autostart]
        .iter()
        .any(|f| f.state == "drifted")
        || path_drifted;

    let overall_mode = if any_conflict {
        "conflict"
    } else if any_drifted {
        "degraded"
    } else if win_e.enabled && folder_open.enabled && drive_open.enabled {
        "full_takeover"
    } else if win_e.enabled || folder_open.enabled || drive_open.enabled || context_menu.enabled {
        "partial_takeover"
    } else {
        "normal"
    };

    Ok(IntegrationStatus {
        overall_mode: overall_mode.to_string(),
        win_e,
        folder_open,
        drive_open,
        context_menu,
        autostart,
        backup: BackupLiveStatus {
            ledger_path: ledger_path.to_string_lossy().into_owned(),
            ledger_exists,
            tracked_entries: ledger.entries.len(),
            last_updated_unix: ledger.updated_at_unix,
            distribution_mode: detect_distribution_mode(desktop_exe),
            path_drifted,
            recorded_launcher_path: ledger.launcher_path,
        },
        binaries: RuntimeBinaryStatus {
            desktop_exe: desktop_exe.to_string_lossy().into_owned(),
            launcher_exe: current_launcher_str,
            launcher_available: launcher_exe.is_file(),
            recovery_exe: recovery_exe.to_string_lossy().into_owned(),
            recovery_available: recovery_exe.is_file(),
        },
    })
}

pub fn set_win_e_takeover(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
    enabled: bool,
    force: bool,
    dry_run: bool,
) -> CoreResult<()> {
    if enabled {
        let desired = build_win_e_entries(launcher_exe);
        let l = launcher_exe.to_string_lossy().into_owned();
        let i = icon_exe.map(|p| p.to_string_lossy().into_owned());
        apply_managed_entries_transactional(
            backend,
            ledger,
            ledger_path,
            &l,
            i.as_deref(),
            &desired,
            dry_run,
        )?;
    } else {
        apply_restore_filtered(
            backend,
            ledger,
            ledger_path,
            Some(&[ManagedFeature::WinEOverride]),
            force,
            dry_run,
        )?;
    }
    Ok(())
}

pub fn set_folder_takeover(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
    enabled: bool,
    force: bool,
    dry_run: bool,
) -> CoreResult<()> {
    if enabled {
        let desired = build_folder_open_entries(launcher_exe);
        let l = launcher_exe.to_string_lossy().into_owned();
        let i = icon_exe.map(|p| p.to_string_lossy().into_owned());
        apply_managed_entries_transactional(
            backend,
            ledger,
            ledger_path,
            &l,
            i.as_deref(),
            &desired,
            dry_run,
        )?;
    } else {
        apply_restore_filtered(
            backend,
            ledger,
            ledger_path,
            Some(&[ManagedFeature::FolderOpenOverride]),
            force,
            dry_run,
        )?;
    }
    Ok(())
}

pub fn set_drive_takeover(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
    enabled: bool,
    force: bool,
    dry_run: bool,
) -> CoreResult<()> {
    if enabled {
        let desired = build_drive_open_entries(launcher_exe);
        let l = launcher_exe.to_string_lossy().into_owned();
        let i = icon_exe.map(|p| p.to_string_lossy().into_owned());
        apply_managed_entries_transactional(
            backend,
            ledger,
            ledger_path,
            &l,
            i.as_deref(),
            &desired,
            dry_run,
        )?;
    } else {
        apply_restore_filtered(
            backend,
            ledger,
            ledger_path,
            Some(&[ManagedFeature::DriveOpenOverride]),
            force,
            dry_run,
        )?;
    }
    Ok(())
}

pub fn set_autostart(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    desktop_exe: &Path,
    launcher_exe: &Path,
    enabled: bool,
    force: bool,
    dry_run: bool,
) -> CoreResult<()> {
    if enabled {
        let desired = build_autostart_entries(desktop_exe);
        let l = launcher_exe.to_string_lossy().into_owned();
        let d = desktop_exe.to_string_lossy().into_owned();
        apply_managed_entries_transactional(
            backend,
            ledger,
            ledger_path,
            &l,
            Some(&d),
            &desired,
            dry_run,
        )?;
    } else {
        apply_restore_filtered(
            backend,
            ledger,
            ledger_path,
            Some(&[ManagedFeature::AutostartRun]),
            force,
            dry_run,
        )?;
    }
    Ok(())
}

pub fn set_context_menu(
    backend: &dyn RegistryBackend,
    ledger: &mut RecoveryLedger,
    ledger_path: &Path,
    launcher_exe: &Path,
    icon_exe: Option<&Path>,
    enabled: bool,
    force: bool,
    dry_run: bool,
) -> CoreResult<Option<RecoveryPlan>> {
    if enabled {
        install_context_menu(
            backend,
            ledger,
            ledger_path,
            launcher_exe,
            icon_exe,
            dry_run,
        )?;
        Ok(None)
    } else {
        let plan = apply_restore_filtered(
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
        )?;
        Ok(Some(plan))
    }
}
