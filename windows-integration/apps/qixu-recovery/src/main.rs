use qixu_win_core::context_menu::{install_context_menu, uninstall_context_menu};
use qixu_win_core::ledger::{
    apply_restore, apply_restore_filtered, plan_restore, ManagedFeature, RecoveryLedger,
};
use qixu_win_core::registry::{export_restore_reg_script, HkcuRegistry};
use qixu_win_core::takeover::{
    inspect_integration_status, set_drive_takeover, set_folder_takeover, set_win_e_takeover,
};
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug)]
enum CommandMode {
    Help,
    Status {
        json: bool,
    },
    DryRun {
        json: bool,
    },
    Restore {
        force: bool,
        json: bool,
    },
    RestoreFeature {
        feature: String,
        force: bool,
        json: bool,
    },
    ExportRestore {
        output: PathBuf,
    },
    InstallContextMenu {
        launcher: Option<PathBuf>,
        icon: Option<PathBuf>,
        apply: bool,
        json: bool,
    },
    UninstallContextMenu {
        force: bool,
        apply: bool,
        json: bool,
    },
    EnableTakeover {
        kind: &'static str,
        launcher: Option<PathBuf>,
        icon: Option<PathBuf>,
        apply: bool,
        json: bool,
    },
}

struct Cli {
    ledger_path: PathBuf,
    mode: CommandMode,
}

fn print_help() {
    println!(
        "\
qixu-recovery - 栖序 Qixu 独立恢复与 HKCU 系统集成管理工具

用法（--restore 和 --restore-feature 直接执行恢复，预览请用 --dry-run）:
  qixu-recovery [--ledger <path>] --status [--json]
  qixu-recovery [--ledger <path>] --dry-run [--json]
  qixu-recovery [--ledger <path>] --restore [--force] [--json]
  qixu-recovery [--ledger <path>] --restore-feature <win-e|folder|drive|context-menu|autostart> [--force] [--json]
  qixu-recovery [--ledger <path>] --export-restore <output.reg>
  qixu-recovery [--ledger <path>] --install-context-menu --launcher <qixu-launcher.exe> [--icon <Qixu.exe>] [--apply] [--json]
  qixu-recovery [--ledger <path>] --uninstall-context-menu [--force] [--apply] [--json]
  qixu-recovery [--ledger <path>] --enable-win-e --launcher <qixu-launcher.exe> [--apply] [--json]       [实验性]
  qixu-recovery [--ledger <path>] --enable-folder --launcher <qixu-launcher.exe> [--apply] [--json]      [实验性]
  qixu-recovery [--ledger <path>] --enable-drive --launcher <qixu-launcher.exe> [--apply] [--json]       [实验性]"
    );
}

fn parse_cli() -> Result<Cli, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ledger_path = RecoveryLedger::default_path();
    let mut json = false;
    let mut force = false;
    let mut apply = false;
    let mut launcher: Option<PathBuf> = None;
    let mut icon: Option<PathBuf> = None;
    let mut export_out: Option<PathBuf> = None;
    let mut feature_name: Option<String> = None;
    let mut selected: Option<&'static str> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                return Ok(Cli {
                    ledger_path,
                    mode: CommandMode::Help,
                });
            }
            "--json" => json = true,
            "--force" => force = true,
            "--apply" => apply = true,
            "--ledger" => {
                i += 1;
                let v = args.get(i).ok_or("--ledger 缺少路径参数")?;
                ledger_path = PathBuf::from(v);
            }
            "--launcher" => {
                i += 1;
                let v = args.get(i).ok_or("--launcher 缺少路径参数")?;
                launcher = Some(PathBuf::from(v));
            }
            "--icon" => {
                i += 1;
                let v = args.get(i).ok_or("--icon 缺少路径参数")?;
                icon = Some(PathBuf::from(v));
            }
            "--status" => selected = Some("status"),
            "--dry-run" => selected = Some("dry_run"),
            "--restore" => selected = Some("restore"),
            "--restore-feature" => {
                i += 1;
                let v = args.get(i).ok_or("--restore-feature 缺少功能名称")?;
                feature_name = Some(v.clone());
                selected = Some("restore_feature");
            }
            "--export-restore" => {
                i += 1;
                let v = args.get(i).ok_or("--export-restore 缺少输出文件路径")?;
                export_out = Some(PathBuf::from(v));
                selected = Some("export_restore");
            }
            "--install-context-menu" => selected = Some("install_ctx"),
            "--uninstall-context-menu" => selected = Some("uninstall_ctx"),
            "--enable-win-e" => selected = Some("enable_win_e"),
            "--enable-folder" => selected = Some("enable_folder"),
            "--enable-drive" => selected = Some("enable_drive"),
            other => return Err(format!("未知参数: {other}")),
        }
        i += 1;
    }

    let mode = match selected.unwrap_or("status") {
        "status" => CommandMode::Status { json },
        "dry_run" => CommandMode::DryRun { json },
        "restore" => CommandMode::Restore { force, json },
        "restore_feature" => CommandMode::RestoreFeature {
            feature: feature_name.expect("feature checked"),
            force,
            json,
        },
        "export_restore" => CommandMode::ExportRestore {
            output: export_out.expect("export path checked"),
        },
        "install_ctx" => CommandMode::InstallContextMenu {
            launcher,
            icon,
            apply,
            json,
        },
        "uninstall_ctx" => CommandMode::UninstallContextMenu { force, apply, json },
        "enable_win_e" => CommandMode::EnableTakeover {
            kind: "win_e",
            launcher,
            icon,
            apply,
            json,
        },
        "enable_folder" => CommandMode::EnableTakeover {
            kind: "folder",
            launcher,
            icon,
            apply,
            json,
        },
        "enable_drive" => CommandMode::EnableTakeover {
            kind: "drive",
            launcher,
            icon,
            apply,
            json,
        },
        _ => CommandMode::Status { json },
    };

    Ok(Cli { ledger_path, mode })
}

fn sibling_binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn default_sibling_launcher() -> Option<PathBuf> {
    let candidate = sibling_binary("qixu-launcher.exe");
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn feature_filter_for(name: &str) -> Result<Vec<ManagedFeature>, String> {
    match name {
        "win-e" | "win_e" => Ok(vec![ManagedFeature::WinEOverride]),
        "folder" | "folder-open" | "folder_open" => Ok(vec![ManagedFeature::FolderOpenOverride]),
        "drive" | "drive-open" | "drive_open" => Ok(vec![ManagedFeature::DriveOpenOverride]),
        "context-menu" | "context_menu" => Ok(vec![
            ManagedFeature::ContextMenuDirectory,
            ManagedFeature::ContextMenuBackground,
            ManagedFeature::ContextMenuDrive,
        ]),
        "autostart" => Ok(vec![ManagedFeature::AutostartRun]),
        _ => Err(format!(
            "未知功能名 {name}，可选: win-e, folder, drive, context-menu, autostart"
        )),
    }
}

fn run() -> Result<(), String> {
    let cli = parse_cli()?;
    let _lock = qixu_win_core::ipc::lock_integration().map_err(|e| e.to_string())?;
    let backend = HkcuRegistry;

    match cli.mode {
        CommandMode::Help => {
            print_help();
            Ok(())
        }
        CommandMode::Status { json } => {
            let desktop_exe = sibling_binary("Qixu.exe");
            let launcher_exe = sibling_binary("qixu-launcher.exe");
            let recovery_exe =
                std::env::current_exe().unwrap_or_else(|_| sibling_binary("qixu-recovery.exe"));
            let status = inspect_integration_status(
                &backend,
                &cli.ledger_path,
                &desktop_exe,
                &launcher_exe,
                &recovery_exe,
            )
            .map_err(|e| format!("探测系统集成状态失败: {e}"))?;

            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?
                );
            } else {
                println!("总体模式: {}", status.overall_mode);
                println!(
                    "账本路径: {} (存在={})",
                    status.backup.ledger_path, status.backup.ledger_exists
                );
                println!(
                    "分发形态: {} | 已记录项={} | 路径漂移={}",
                    status.backup.distribution_mode,
                    status.backup.tracked_entries,
                    status.backup.path_drifted
                );
                println!(
                    "核心组件: launcher={} | recovery={}",
                    status.binaries.launcher_available, status.binaries.recovery_available
                );
                for f in [
                    &status.win_e,
                    &status.folder_open,
                    &status.drive_open,
                    &status.context_menu,
                    &status.autostart,
                ] {
                    println!(
                        "  - {}{}: state={} ({})",
                        f.label,
                        if f.experimental { " [实验性]" } else { "" },
                        f.state,
                        f.detail
                    );
                }
            }
            Ok(())
        }
        CommandMode::DryRun { json } => {
            let ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let plan = plan_restore(&backend, &ledger, false)
                .map_err(|e| format!("生成恢复预览失败: {e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
                );
            } else {
                println!("恢复模拟预览 (dry-run，未修改注册表):");
                if plan.items.is_empty() {
                    println!("  账本为空，无需恢复。");
                }
                for item in plan.items {
                    println!(
                        "  - [{}] action={:?} ownership={:?}",
                        item.subkey, item.action, item.ownership
                    );
                }
            }
            Ok(())
        }
        CommandMode::Restore { force, json } => {
            let mut ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let plan = apply_restore(&backend, &mut ledger, &cli.ledger_path, force, false)
                .map_err(|e| format!("执行恢复失败: {e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
                );
            } else {
                println!("恢复执行完成（幂等模式）:");
                for item in plan.items {
                    println!(
                        "  - [{}] action={:?} ownership={:?}",
                        item.subkey, item.action, item.ownership
                    );
                }
            }
            Ok(())
        }
        CommandMode::RestoreFeature {
            feature,
            force,
            json,
        } => {
            let filter = feature_filter_for(&feature)?;
            let mut ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let plan = apply_restore_filtered(
                &backend,
                &mut ledger,
                &cli.ledger_path,
                Some(&filter),
                force,
                false,
            )
            .map_err(|e| format!("按项恢复失败: {e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
                );
            } else {
                println!("已解除 {feature}:");
                for item in plan.items {
                    println!("  - [{}] action={:?}", item.subkey, item.action);
                }
            }
            Ok(())
        }
        CommandMode::ExportRestore { output } => {
            let ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let script = export_restore_reg_script(&ledger.entries);
            fs::write(&output, qixu_win_core::registry::reg_file_bytes(&script))
                .map_err(|e| format!("写入 .reg 文件失败: {e}"))?;
            println!("已导出只读恢复脚本: {}", output.display());
            Ok(())
        }
        CommandMode::InstallContextMenu {
            launcher,
            icon,
            apply,
            json,
        } => {
            let launcher_path = launcher
                .or_else(default_sibling_launcher)
                .ok_or("请通过 --launcher 指定 qixu-launcher.exe 路径")?;
            let mut ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let dry_run = !apply;
            let entries = install_context_menu(
                &backend,
                &mut ledger,
                &cli.ledger_path,
                &launcher_path,
                icon.as_deref(),
                dry_run,
            )
            .map_err(|e| format!("静态右键菜单操作失败: {e}"))?;
            if json {
                let payload = serde_json::json!({
                    "dry_run": dry_run,
                    "entries": entries,
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}静态右键菜单（{} 项 HKCU 配置）",
                    if dry_run {
                        "[dry-run 预览] "
                    } else {
                        "[已写入] "
                    },
                    entries.len()
                );
            }
            Ok(())
        }
        CommandMode::UninstallContextMenu { force, apply, json } => {
            let mut ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let dry_run = !apply;
            let plan =
                uninstall_context_menu(&backend, &mut ledger, &cli.ledger_path, force, dry_run)
                    .map_err(|e| format!("卸载静态右键菜单失败: {e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}卸载静态右键菜单（{} 项）",
                    if dry_run {
                        "[dry-run 预览] "
                    } else {
                        "[已执行] "
                    },
                    plan.items.len()
                );
            }
            Ok(())
        }
        CommandMode::EnableTakeover {
            kind,
            launcher,
            icon,
            apply,
            json,
        } => {
            let launcher_path = launcher
                .or_else(default_sibling_launcher)
                .ok_or("请通过 --launcher 指定 qixu-launcher.exe 路径")?;
            let mut ledger = RecoveryLedger::load_or_default(&cli.ledger_path)
                .map_err(|e| format!("读取账本失败: {e}"))?;
            let dry_run = !apply;
            match kind {
                "win_e" => set_win_e_takeover(
                    &backend,
                    &mut ledger,
                    &cli.ledger_path,
                    &launcher_path,
                    icon.as_deref(),
                    true,
                    false,
                    dry_run,
                ),
                "folder" => set_folder_takeover(
                    &backend,
                    &mut ledger,
                    &cli.ledger_path,
                    &launcher_path,
                    icon.as_deref(),
                    true,
                    false,
                    dry_run,
                ),
                "drive" => set_drive_takeover(
                    &backend,
                    &mut ledger,
                    &cli.ledger_path,
                    &launcher_path,
                    icon.as_deref(),
                    true,
                    false,
                    dry_run,
                ),
                _ => unreachable!(),
            }
            .map_err(|e| format!("启用实验性接管失败: {e}"))?;

            if json {
                println!(
                    "{}",
                    serde_json::json!({ "kind": kind, "experimental": true, "dry_run": dry_run })
                );
            } else {
                println!(
                    "{}[实验性] 启用 {kind} 接管",
                    if dry_run {
                        "[dry-run 预览] "
                    } else {
                        "[已写入 HKCU] "
                    }
                );
            }
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("错误: {err}");
            ExitCode::FAILURE
        }
    }
}
