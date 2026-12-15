#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use qixu_win_core::ipc::{
    allow_desktop_foreground, pipe_name_for_current_user, send_pipe_message,
    startup_mutex_name_for_current_user, unix_now_secs, LaunchAction, LauncherMessage, StartupLock,
    PROTOCOL_VERSION,
};
use qixu_win_core::path::{
    classify_path, parse_cli_args, sanitize_shell_arg, PathKind, PathRequest, RouteDecision,
};
use qixu_win_core::shortcut::{ShortcutResolver, WindowsComShortcutResolver};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const PASSTHROUGH_ENV: &str = "QIXU_LAUNCHER_PASSTHROUGH";
const DESKTOP_EXE_ENV: &str = "QIXU_DESKTOP_EXE";
const IPC_TIMEOUT_MS: u32 = 600;
const STARTUP_LOCK_TIMEOUT_MS: u32 = 4000;
const MAX_SHORTCUT_DEPTH: usize = 2;

fn explorer_exe_path() -> PathBuf {
    let win_dir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    win_dir.join("explorer.exe")
}

/// Launches native Windows Explorer directly with `QIXU_LAUNCHER_PASSTHROUGH=1`
/// to prevent any possibility of a launcher <-> explorer recursion loop.
fn passthrough_to_explorer(raw_args: &[String]) {
    let explorer = explorer_exe_path();
    let mut cmd = Command::new(explorer);
    cmd.env(PASSTHROUGH_ENV, "1");
    for arg in raw_args {
        // Strip internal launcher-only markers before forwarding to Explorer.
        let lower = arg.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "--from-context-menu" | "--win-e" | "--shell-open" | "--direct" | "--open"
        ) {
            continue;
        }
        cmd.arg(arg);
    }
    let _ = cmd.spawn();
}

fn find_desktop_executable() -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os(DESKTOP_EXE_ENV) {
        let p = PathBuf::from(override_path);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            for candidate_name in ["Qixu.exe", "qixu.exe"] {
                let sibling = dir.join(candidate_name);
                if sibling.is_file() {
                    return Some(sibling);
                }
            }
        }
    }

    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let user_install = PathBuf::from(local_app_data)
            .join("Programs")
            .join("Qixu")
            .join("Qixu.exe");
        if user_install.is_file() {
            return Some(user_install);
        }
    }

    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let machine_install = PathBuf::from(program_files).join("Qixu").join("Qixu.exe");
        if machine_install.is_file() {
            return Some(machine_install);
        }
    }

    None
}

fn decide_route(req: &PathRequest, resolver: &dyn ShortcutResolver) -> RouteDecision {
    if !req.passthrough_flags.is_empty() {
        return RouteDecision::PassthroughExplorer {
            reason: "contains_explorer_flags".into(),
            raw_args: req.raw_args.clone(),
        };
    }

    let Some(target) = &req.primary_target else {
        return RouteDecision::OpenQixuDefault;
    };

    let mut current = target.clone();
    for _depth in 0..=MAX_SHORTCUT_DEPTH {
        match classify_path(&current) {
            PathKind::Empty => return RouteDecision::OpenQixuDefault,
            PathKind::DriveRoot(root) => return RouteDecision::OpenInQixu(PathBuf::from(root)),
            PathKind::PhysicalDirectory(dir) => return RouteDecision::OpenInQixu(dir),
            PathKind::Shortcut(lnk_path) => match resolver.resolve(&lnk_path) {
                Ok(resolved) if resolved.arguments.trim().is_empty() => {
                    current = sanitize_shell_arg(&resolved.target_path.to_string_lossy());
                }
                _ => {
                    return RouteDecision::PassthroughExplorer {
                        reason: "shortcut_non_directory_or_unresolvable".into(),
                        raw_args: req.raw_args.clone(),
                    };
                }
            },
            PathKind::VirtualShell(_)
            | PathKind::UncPath(_)
            | PathKind::PhysicalFile(_)
            | PathKind::Unknown(_) => {
                return RouteDecision::PassthroughExplorer {
                    reason: "unsupported_or_virtual_shell_target".into(),
                    raw_args: req.raw_args.clone(),
                };
            }
        }
    }

    RouteDecision::PassthroughExplorer {
        reason: "shortcut_depth_exceeded".into(),
        raw_args: req.raw_args.clone(),
    }
}

fn build_ipc_message(req: &PathRequest, target: Option<&Path>) -> LauncherMessage {
    match target {
        Some(p) => LauncherMessage {
            protocol_version: PROTOCOL_VERSION,
            action: LaunchAction::OpenPath,
            source: req.source.clone(),
            path: Some(p.to_string_lossy().into_owned()),
            raw_args: req.raw_args.clone(),
            timestamp_unix: unix_now_secs(),
        },
        None => LauncherMessage {
            protocol_version: PROTOCOL_VERSION,
            action: LaunchAction::FocusDefault,
            source: req.source.clone(),
            path: None,
            raw_args: req.raw_args.clone(),
            timestamp_unix: unix_now_secs(),
        },
    }
}

fn try_route_to_running_instance(pipe_name: &str, msg: &LauncherMessage) -> bool {
    if let Ok(resp) = send_pipe_message(pipe_name, msg, IPC_TIMEOUT_MS) {
        if resp.ok {
            if let Some(pid) = resp.pid {
                allow_desktop_foreground(pid);
            }
            return true;
        }
    }
    false
}

fn launch_desktop_cold(target: Option<&Path>) -> bool {
    let Some(desktop_exe) = find_desktop_executable() else {
        return false;
    };

    let mut cmd = Command::new(desktop_exe);
    if let Some(dir) = target {
        cmd.arg("--open").arg(dir);
    }
    cmd.spawn().is_ok()
}

fn main() {
    let raw_os_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let raw_args: Vec<String> = raw_os_args
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();

    // Anti-recursion guard: never re-route if explicitly marked for Explorer passthrough.
    if std::env::var_os(PASSTHROUGH_ENV).is_some() {
        passthrough_to_explorer(&raw_args);
        return;
    }

    let req = parse_cli_args(&raw_args);
    let resolver = WindowsComShortcutResolver;
    let decision = decide_route(&req, &resolver);

    let target_dir: Option<PathBuf> = match decision {
        RouteDecision::PassthroughExplorer { raw_args, .. } => {
            passthrough_to_explorer(&raw_args);
            return;
        }
        RouteDecision::OpenInQixu(dir) => Some(dir),
        RouteDecision::OpenQixuDefault => None,
    };

    let pipe_name = pipe_name_for_current_user();
    let msg = build_ipc_message(&req, target_dir.as_deref());

    // Fast path: forward to already-running Qixu Desktop instance.
    if try_route_to_running_instance(&pipe_name, &msg) {
        return;
    }

    // Coordinated cold-start: acquire per-user mutex so burst invocations don't spawn duplicates.
    let mutex_name = startup_mutex_name_for_current_user();
    let _lock = match StartupLock::acquire(&mutex_name, STARTUP_LOCK_TIMEOUT_MS) {
        Ok(lock) => lock,
        Err(_) => {
            // Never cold-start without the lock. A concurrent launcher may still
            // be starting the desktop, so route once more before safe fallback.
            if try_route_to_running_instance(&pipe_name, &msg) {
                return;
            }
            match target_dir {
                Some(dir) => passthrough_to_explorer(&[dir.to_string_lossy().into_owned()]),
                None => passthrough_to_explorer(&req.raw_args),
            }
            return;
        }
    };

    // Re-check IPC once after acquiring the lock in case a sibling launcher just started Desktop.
    if try_route_to_running_instance(&pipe_name, &msg) {
        return;
    }

    // Single cold-start attempt; never loop or retry endlessly.
    if launch_desktop_cold(target_dir.as_deref()) {
        return;
    }

    // Safe fallback: if Qixu.exe is missing or failed to spawn, open in native Explorer.
    match target_dir {
        Some(dir) => passthrough_to_explorer(&[dir.to_string_lossy().into_owned()]),
        None => passthrough_to_explorer(&req.raw_args),
    }
}
