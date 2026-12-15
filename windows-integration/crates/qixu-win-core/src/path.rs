use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchSource {
    Direct,
    ContextMenu,
    ShellOpen,
    WinE,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathRequest {
    pub source: LaunchSource,
    pub raw_args: Vec<String>,
    pub primary_target: Option<String>,
    pub passthrough_flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualShellKind {
    ControlPanel,
    RecycleBin,
    ThisPc,
    Clsid(String),
    ShellNamespace(String),
    ExplorerSwitch(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathKind {
    Empty,
    DriveRoot(String),
    PhysicalDirectory(PathBuf),
    PhysicalFile(PathBuf),
    UncPath(String),
    Shortcut(PathBuf),
    VirtualShell(VirtualShellKind),
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteDecision {
    OpenInQixu(PathBuf),
    OpenQixuDefault,
    PassthroughExplorer {
        reason: String,
        raw_args: Vec<String>,
    },
}

/// Cleans surrounding quotes and fixes the Windows `%V` trailing-backslash quote artifact
/// (e.g. `"C:\"` passed by Explorer background verbs can arrive as `C:\"`).
pub fn sanitize_shell_arg(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let unquoted = if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };

    // Repair `X:\"` -> `X:\` caused by Explorer expanding `"%V"` on a drive root.
    let bytes = unquoted.as_bytes();
    if bytes.len() == 4
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'\\'
        && bytes[3] == b'"'
    {
        return format!("{}:\\", bytes[0] as char);
    }

    unquoted.trim_end_matches('"').to_string()
}

pub fn is_explorer_switch(arg: &str) -> bool {
    let lower = arg.trim().to_ascii_lowercase();
    lower == "/e"
        || lower == "/n"
        || lower == "/separate"
        || lower == "/select"
        || lower == "/root"
        || lower.starts_with("/e,")
        || lower.starts_with("/n,")
        || lower.starts_with("/select,")
        || lower.starts_with("/root,")
        || lower.starts_with("/idlist,")
}

/// Parses raw CLI arguments passed to `qixu-launcher.exe` while preserving original args
/// for safe fallback or Explorer passthrough.
pub fn parse_cli_args(args: &[String]) -> PathRequest {
    let mut source = LaunchSource::Unknown;
    let mut primary_target: Option<String> = None;
    let mut passthrough_flags = Vec::new();
    let mut i = 0usize;

    while i < args.len() {
        let arg = &args[i];
        let lower = arg.to_ascii_lowercase();
        match lower.as_str() {
            "--from-context-menu" => {
                source = LaunchSource::ContextMenu;
            }
            "--win-e" => {
                source = LaunchSource::WinE;
            }
            "--shell-open" => {
                source = LaunchSource::ShellOpen;
            }
            "--direct" => {
                source = LaunchSource::Direct;
            }
            "--open" => {
                if source == LaunchSource::Unknown {
                    source = LaunchSource::Direct;
                }
                if let Some(next) = args.get(i + 1) {
                    primary_target = Some(sanitize_shell_arg(next));
                    i += 1;
                }
            }
            _ => {
                if is_explorer_switch(arg) {
                    passthrough_flags.push(arg.clone());
                } else if primary_target.is_none() && !arg.starts_with("--") {
                    primary_target = Some(sanitize_shell_arg(arg));
                } else {
                    passthrough_flags.push(arg.clone());
                }
            }
        }
        i += 1;
    }

    PathRequest {
        source,
        raw_args: args.to_vec(),
        primary_target,
        passthrough_flags,
    }
}

/// Pure lexical classification without touching the filesystem.
pub fn classify_path_lexical(raw: &str) -> PathKind {
    let cleaned = sanitize_shell_arg(raw);
    if cleaned.is_empty() {
        return PathKind::Empty;
    }

    let lower = cleaned.to_ascii_lowercase();

    // `shell:...` namespaces (e.g. shell:RecycleBinFolder, shell:ControlPanelFolder)
    if lower.starts_with("shell:") {
        if lower.contains("recyclebin") || lower.contains("645ff040-5081-101b-9f08-00aa002f954e") {
            return PathKind::VirtualShell(VirtualShellKind::RecycleBin);
        }
        if lower.contains("controlpanel")
            || lower.contains("26ee0668-a00a-44d7-9371-beb064c98683")
            || lower.contains("21ec2020-3aea-1069-a2dd-08002b30309d")
        {
            return PathKind::VirtualShell(VirtualShellKind::ControlPanel);
        }
        if lower.contains("mycomputer") || lower.contains("20d04fe0-3aea-1069-a2d8-08002b30309d") {
            return PathKind::VirtualShell(VirtualShellKind::ThisPc);
        }
        return PathKind::VirtualShell(VirtualShellKind::ShellNamespace(cleaned));
    }

    // `::{CLSID}` virtual shell objects
    if cleaned.starts_with("::{") {
        let up = cleaned.to_ascii_uppercase();
        if up.contains("645FF040-5081-101B-9F08-00AA002F954E") {
            return PathKind::VirtualShell(VirtualShellKind::RecycleBin);
        }
        if up.contains("26EE0668-A00A-44D7-9371-BEB064C98683")
            || up.contains("21EC2020-3AEA-1069-A2DD-08002B30309D")
        {
            return PathKind::VirtualShell(VirtualShellKind::ControlPanel);
        }
        if up.contains("20D04FE0-3AEA-1069-A2D8-08002B30309D") {
            return PathKind::VirtualShell(VirtualShellKind::ThisPc);
        }
        return PathKind::VirtualShell(VirtualShellKind::Clsid(cleaned));
    }

    // UNC network paths (`\\server\share` or `\\?\UNC\server\share`)
    if cleaned.starts_with("\\\\?\\UNC\\")
        || cleaned.starts_with("\\\\?\\unc\\")
        || (cleaned.starts_with("\\\\") && !cleaned.starts_with("\\\\?\\"))
    {
        return PathKind::UncPath(cleaned);
    }

    // Strip extended local prefix `\\?\C:\...`
    let normalized = cleaned
        .strip_prefix("\\\\?\\")
        .unwrap_or(&cleaned)
        .to_string();

    // Drive root (`C:` or `C:\` or `C:/`)
    let bytes = normalized.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return PathKind::DriveRoot(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }
    if bytes.len() == 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return PathKind::DriveRoot(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()));
    }

    // `.lnk` shortcut
    if lower.ends_with(".lnk") {
        return PathKind::Shortcut(PathBuf::from(normalized));
    }

    let candidate = PathBuf::from(&normalized);
    if candidate.is_absolute() {
        return PathKind::PhysicalDirectory(candidate);
    }

    PathKind::Unknown(cleaned)
}

/// Classifies a path using both lexical rules and filesystem metadata checks.
pub fn classify_path(raw: &str) -> PathKind {
    match classify_path_lexical(raw) {
        PathKind::PhysicalDirectory(p) => {
            if p.is_dir() {
                PathKind::PhysicalDirectory(p)
            } else if p.is_file() {
                PathKind::PhysicalFile(p)
            } else {
                PathKind::Unknown(p.to_string_lossy().into_owned())
            }
        }
        other => other,
    }
}
