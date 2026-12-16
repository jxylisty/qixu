use super::*;
use catalog::connect;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

#[derive(Clone, Debug)]
pub struct GitContext {
    pub repo_path: String,
    pub remote: Option<String>,
    pub branch: Option<String>,
    pub kind: String, // repo | submodule | worktree | gitfile | inherited | none
}

#[derive(Clone, Debug)]
pub struct DiscoveredProject {
    pub id: String,
    pub identity_key: String,
    pub identity_confidence: String,
    pub path: String,
    pub name: String,
    pub primary_type: String,
    pub tech_types: Vec<String>,
    pub evidence: Vec<String>,
    pub parent_idx: Option<usize>,
    pub is_monorepo: bool,
    pub is_mixed: bool,
    pub git_repo_path: Option<String>,
    pub git_remote: Option<String>,
    pub git_branch: Option<String>,
    pub git_kind: String,
    pub source_bytes: i64,
    pub source_files: i64,
    pub doc_bytes: i64,
    pub doc_files: i64,
    pub dep_bytes: i64,
    pub build_bytes: i64,
    pub cache_bytes: i64,
    pub test_bytes: i64,
    pub git_bytes: i64,
    pub other_artifact_bytes: i64,
    pub total_bytes: i64,
    pub inclusive_bytes: i64,
    pub source_mtime: i64,
    pub confidence: String,
    pub scan_status: String,
}

#[derive(Clone, Debug)]
pub struct DiscoveredArtifact {
    pub project_idx: Option<usize>,
    pub path: String,
    pub name: String,
    pub category: String, // dependency | build_artifact | cache | test_artifact | git_history | documentation | backup | unconfirmed
    pub artifact_kind: String,
    pub bytes: i64,
    pub file_count: i64,
    pub dir_count: i64,
    pub mtime: i64,
    pub regenerability: String, // high | medium | uncertain | none
    pub confidence: String,     // high | medium | low
    pub needs_review: bool,
    pub evidence: String,
}

#[derive(Clone, Debug)]
pub struct ArtifactSpec {
    pub category: &'static str,
    pub artifact_kind: &'static str,
    pub regenerability: &'static str,
    pub confidence: &'static str,
    pub needs_review: bool,
    pub evidence: &'static str,
    pub orphan: bool,
}

pub enum DirHandling {
    LightweightArtifact(ArtifactSpec),
    DocumentationDir,
    Normal,
}

fn read_prefix_text(path: &Path, limit: usize) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; limit];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn sanitize_git_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(scheme_pos) = trimmed.find("://") {
        let scheme = &trimmed[..scheme_pos + 3];
        let rest = &trimmed[scheme_pos + 3..];
        if let Some(at_pos) = rest.find('@') {
            let slash_pos = rest.find('/').unwrap_or(rest.len());
            if at_pos < slash_pos {
                return format!("{scheme}{}", &rest[at_pos + 1..]);
            }
        }
    }
    trimmed.to_string()
}

fn normalize_git_identity(remote: &str) -> String {
    let s = sanitize_git_url(remote);
    let s = s.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
        return rest.to_lowercase();
    }
    if let Some(rest) = s.strip_prefix("ssh://") {
        let without_user = rest.split('@').next_back().unwrap_or(rest);
        return without_user.to_lowercase();
    }
    if let Some(rest) = s.strip_prefix("git@") {
        return rest.replacen(':', "/", 1).to_lowercase();
    }
    s.to_lowercase()
}

fn parse_git_head(head_path: &Path) -> Option<String> {
    let txt = read_prefix_text(head_path, 512)?;
    let line = txt.lines().next()?.trim();
    if let Some(r) = line.strip_prefix("ref:") {
        let r = r.trim();
        return Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    if line.len() >= 8 {
        Some(line[..8].to_string())
    } else if !line.is_empty() {
        Some(line.to_string())
    } else {
        None
    }
}

fn parse_git_remote(config_path: &Path) -> Option<String> {
    let txt = read_prefix_text(config_path, 64 * 1024)?;
    let mut in_origin = false;
    let mut fallback_remote: Option<String> = None;
    let mut in_any_remote = false;
    for raw in txt.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            let lower = line.to_ascii_lowercase();
            in_origin = lower == "[remote \"origin\"]";
            in_any_remote = lower.starts_with("[remote \"");
            continue;
        }
        if let Some(rest) = line.strip_prefix("url") {
            if let Some(val) = rest.trim_start().strip_prefix('=') {
                let cleaned = sanitize_git_url(val);
                if cleaned.is_empty() {
                    continue;
                }
                if in_origin {
                    return Some(cleaned);
                }
                if in_any_remote && fallback_remote.is_none() {
                    fallback_remote = Some(cleaned);
                }
            }
        }
    }
    fallback_remote
}

fn inspect_git(dir: &Path, has_git_dir: bool, has_git_file: bool, parent_git: Option<&GitContext>) -> Option<GitContext> {
    if has_git_dir {
        let git_dir = dir.join(".git");
        let branch = parse_git_head(&git_dir.join("HEAD"));
        let remote = parse_git_remote(&git_dir.join("config"));
        return Some(GitContext {
            repo_path: path_string(dir),
            remote,
            branch,
            kind: "repo".into(),
        });
    }
    if has_git_file {
        let git_file = dir.join(".git");
        let mut kind = "gitfile".to_string();
        let mut branch = None;
        let mut remote = None;
        if let Some(txt) = read_prefix_text(&git_file, 2048) {
            if let Some(first) = txt.lines().next() {
                if let Some(raw_target) = first.trim().strip_prefix("gitdir:") {
                    let target = raw_target.trim();
                    let lower = target.to_ascii_lowercase();
                    if lower.contains("/modules/") || lower.contains("\\modules\\") {
                        kind = "submodule".into();
                    } else if lower.contains("/worktrees/") || lower.contains("\\worktrees\\") {
                        kind = "worktree".into();
                    }
                    let target_path = Path::new(target);
                    let resolved = if target_path.is_absolute() {
                        target_path.to_path_buf()
                    } else {
                        dir.join(target_path)
                    };
                    if resolved.is_dir() {
                        branch = parse_git_head(&resolved.join("HEAD"));
                        remote = parse_git_remote(&resolved.join("config"));
                    }
                }
            }
        }
        return Some(GitContext {
            repo_path: path_string(dir),
            remote,
            branch,
            kind,
        });
    }
    parent_git.map(|g| GitContext {
        repo_path: g.repo_path.clone(),
        remote: g.remote.clone(),
        branch: g.branch.clone(),
        kind: "inherited".into(),
    })
}

fn extract_toml_name(txt: &str, sections: &[&str]) -> Option<String> {
    let mut active = false;
    for raw in txt.lines() {
        let line = raw.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
            active = sections.iter().any(|s| *s == sec);
            continue;
        }
        if active {
            if let Some(rest) = line.strip_prefix("name") {
                if let Some(val) = rest.trim_start().strip_prefix('=') {
                    let val = val.trim().trim_matches('"').trim_matches('\'').trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    None
}

fn extract_json_name_and_workspaces(txt: &str) -> (Option<String>, bool) {
    let val: Value = match serde_json::from_str(txt) {
        Ok(v) => v,
        Err(_) => return (None, false),
    };
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_ws = val.get("workspaces").is_some();
    (name, has_ws)
}

fn extract_go_module(txt: &str) -> Option<String> {
    for raw in txt.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("module ") {
            let m = rest.split_whitespace().next()?.trim();
            if !m.is_empty() {
                return Some(m.to_string());
            }
        }
    }
    None
}

fn extract_pom_artifact(txt: &str) -> (Option<String>, bool) {
    let has_modules = txt.contains("<modules>");
    let mut name = None;
    if let Some(start) = txt.find("<artifactId>") {
        let after = &txt[start + "<artifactId>".len()..];
        if let Some(end) = after.find("</artifactId>") {
            let v = after[..end].trim();
            if !v.is_empty() {
                name = Some(v.to_string());
            }
        }
    }
    (name, has_modules)
}

fn compute_identity(
    dir: &Path,
    folder_name: &str,
    primary_type: &str,
    pkg_name: Option<&str>,
    evidence: &[String],
    git_ctx: Option<&GitContext>,
) -> (String, String) {
    if let Some(git) = git_ctx {
        if let Some(remote) = &git.remote {
            let repo_p = Path::new(&git.repo_path);
            let rel = dir
                .strip_prefix(repo_p)
                .ok()
                .map(|r| {
                    let s = r.to_string_lossy().replace('\\', "/");
                    if s.is_empty() { ".".to_string() } else { s }
                })
                .unwrap_or_else(|| ".".to_string());
            return (
                format!("git:{}::{}", normalize_git_identity(remote), rel),
                "high".into(),
            );
        }
    }
    if let Some(pkg) = pkg_name {
        return (
            format!("manifest:{}:{}", primary_type, pkg.to_lowercase()),
            "medium".into(),
        );
    }
    let mut sorted = evidence.to_vec();
    sorted.sort();
    (
        format!(
            "path:{}:{}:{}",
            primary_type,
            folder_name.to_lowercase(),
            sorted.join("+")
        ),
        "low".into(),
    )
}

pub fn detect_directory(
    dir: &Path,
    entries: &[(PathBuf, String, String, bool)], // (path, orig_name, lower_name, is_dir)
    parent_project_idx: Option<usize>,
    parent_git: Option<&GitContext>,
) -> (Option<DiscoveredProject>, Option<GitContext>) {
    let mut has_git_dir = false;
    let mut has_git_file = false;

    let mut has_rust = false;
    let mut has_node = false;
    let mut has_python = false;
    let mut has_go = false;
    let mut has_java = false;
    let mut has_cpp = false;
    let mut has_dotnet = false;

    let mut evidence: Vec<String> = Vec::new();
    let mut workspace_flag = false;
    let mut pkg_name: Option<String> = None;

    for (epath, orig, lower, is_dir) in entries {
        if lower == ".git" {
            if *is_dir {
                has_git_dir = true;
            } else {
                has_git_file = true;
            }
            continue;
        }
        if *is_dir {
            continue;
        }
        match lower.as_str() {
            "cargo.toml" => {
                has_rust = true;
                evidence.push(orig.clone());
                if let Some(txt) = read_prefix_text(epath, 64 * 1024) {
                    if txt.contains("[workspace]") {
                        workspace_flag = true;
                    }
                    if pkg_name.is_none() {
                        pkg_name = extract_toml_name(&txt, &["package"]);
                    }
                }
            }
            "package.json" => {
                has_node = true;
                evidence.push(orig.clone());
                if let Some(txt) = read_prefix_text(epath, 64 * 1024) {
                    let (n, ws) = extract_json_name_and_workspaces(&txt);
                    if ws {
                        workspace_flag = true;
                    }
                    if pkg_name.is_none() {
                        pkg_name = n;
                    }
                }
            }
            "pnpm-workspace.yaml" | "lerna.json" | "turbo.json" | "nx.json" => {
                has_node = true;
                workspace_flag = true;
                evidence.push(orig.clone());
            }
            "pyproject.toml" => {
                has_python = true;
                evidence.push(orig.clone());
                if let Some(txt) = read_prefix_text(epath, 64 * 1024) {
                    if pkg_name.is_none() {
                        pkg_name = extract_toml_name(&txt, &["project", "tool.poetry"]);
                    }
                }
            }
            "setup.py" | "setup.cfg" | "requirements.txt" | "pipfile" | "poetry.lock" | "uv.lock" => {
                has_python = true;
                evidence.push(orig.clone());
            }
            "go.mod" => {
                has_go = true;
                evidence.push(orig.clone());
                if let Some(txt) = read_prefix_text(epath, 32 * 1024) {
                    if pkg_name.is_none() {
                        pkg_name = extract_go_module(&txt);
                    }
                }
            }
            "go.work" => {
                has_go = true;
                workspace_flag = true;
                evidence.push(orig.clone());
            }
            "pom.xml" => {
                has_java = true;
                evidence.push(orig.clone());
                if let Some(txt) = read_prefix_text(epath, 64 * 1024) {
                    let (n, mods) = extract_pom_artifact(&txt);
                    if mods {
                        workspace_flag = true;
                    }
                    if pkg_name.is_none() {
                        pkg_name = n;
                    }
                }
            }
            "build.gradle" | "build.gradle.kts" => {
                has_java = true;
                evidence.push(orig.clone());
            }
            "settings.gradle" | "settings.gradle.kts" => {
                has_java = true;
                workspace_flag = true;
                evidence.push(orig.clone());
            }
            "cmakelists.txt" | "makefile" | "meson.build" | "configure.ac" | "vcpkg.json" | "conanfile.txt" | "conanfile.py" => {
                has_cpp = true;
                evidence.push(orig.clone());
            }
            "directory.build.props" | "global.json" => {
                has_dotnet = true;
                evidence.push(orig.clone());
            }
            _ => {
                if lower.ends_with(".sln") {
                    has_dotnet = true;
                    workspace_flag = true;
                    evidence.push(orig.clone());
                } else if lower.ends_with(".csproj") || lower.ends_with(".fsproj") || lower.ends_with(".vbproj") {
                    has_dotnet = true;
                    evidence.push(orig.clone());
                } else if lower.ends_with(".vcxproj") || lower.ends_with(".xcodeproj") {
                    has_cpp = true;
                    evidence.push(orig.clone());
                }
            }
        }
    }

    let git_ctx = inspect_git(dir, has_git_dir, has_git_file, parent_git);

    let mut tech_types: Vec<String> = Vec::new();
    for (flag, label) in [
        (has_rust, "Rust"),
        (has_node, "Node.js"),
        (has_python, "Python"),
        (has_go, "Go"),
        (has_java, "Java"),
        (has_cpp, "C/C++"),
        (has_dotnet, ".NET"),
    ] {
        if flag {
            tech_types.push(label.to_string());
        }
    }

    let is_standalone_git = tech_types.is_empty() && (has_git_dir || has_git_file);
    if tech_types.is_empty() && !is_standalone_git {
        return (None, git_ctx);
    }

    let folder_name = dir
        .file_name()
        .unwrap_or(dir.as_os_str())
        .to_string_lossy()
        .into_owned();
    let path_str = path_string(dir);

    let (primary_type, confidence) = if is_standalone_git {
        evidence.push(".git (仅版本库，未检测到语言项目清单，待确认)".into());
        ("unclassified_git".to_string(), "low".to_string())
    } else {
        (tech_types[0].clone(), "high".to_string())
    };

    let (identity_key, identity_confidence) = compute_identity(
        dir,
        &folder_name,
        &primary_type,
        pkg_name.as_deref(),
        &evidence,
        git_ctx.as_ref(),
    );

    let is_mixed = tech_types.len() > 1;
    let proj = DiscoveredProject {
        id: String::new(),
        identity_key,
        identity_confidence,
        path: path_str,
        name: folder_name,
        primary_type,
        tech_types,
        evidence,
        parent_idx: parent_project_idx,
        is_monorepo: workspace_flag,
        is_mixed,
        git_repo_path: git_ctx.as_ref().map(|g| g.repo_path.clone()),
        git_remote: git_ctx.as_ref().and_then(|g| g.remote.clone()),
        git_branch: git_ctx.as_ref().and_then(|g| g.branch.clone()),
        git_kind: git_ctx
            .as_ref()
            .map(|g| g.kind.clone())
            .unwrap_or_else(|| "none".into()),
        source_bytes: 0,
        source_files: 0,
        doc_bytes: 0,
        doc_files: 0,
        dep_bytes: 0,
        build_bytes: 0,
        cache_bytes: 0,
        test_bytes: 0,
        git_bytes: 0,
        other_artifact_bytes: 0,
        total_bytes: 0,
        inclusive_bytes: 0,
        source_mtime: 0,
        confidence,
        scan_status: "active".into(),
    };

    (Some(proj), git_ctx)
}

pub fn classify_special_dir(
    dir_path: &Path,
    lower_name: &str,
    active_proj: Option<&DiscoveredProject>,
    sibling_names: &[String],
) -> DirHandling {
    let in_project = active_proj.is_some();
    let has_tech = |t: &str| {
        active_proj
            .map(|p| p.tech_types.iter().any(|x| x == t))
            .unwrap_or(false)
    };
    let is_unclassified = active_proj
        .map(|p| p.primary_type == "unclassified_git")
        .unwrap_or(false);

    match lower_name {
        ".git" => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "git_history",
            artifact_kind: "git_dir",
            regenerability: "none",
            confidence: "high",
            needs_review: false,
            evidence: "Git 版本历史与对象库 (.git)",
            orphan: false,
        }),
        "node_modules" => {
            if in_project {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "dependency",
                    artifact_kind: "node_modules",
                    regenerability: "high",
                    confidence: "high",
                    needs_review: false,
                    evidence: "Node.js 依赖目录 (node_modules)",
                    orphan: false,
                })
            } else {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "unconfirmed",
                    artifact_kind: "orphan_artifact",
                    regenerability: "high",
                    confidence: "low",
                    needs_review: true,
                    evidence: "位于已识别项目之外的 node_modules 目录，归属待确认",
                    orphan: true,
                })
            }
        }
        ".venv" | "venv" => {
            let has_cfg = dir_path.join("pyvenv.cfg").is_file();
            if in_project {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "dependency",
                    artifact_kind: "python_venv",
                    regenerability: "high",
                    confidence: if has_cfg || has_tech("Python") { "high" } else { "medium" },
                    needs_review: !has_cfg && !has_tech("Python"),
                    evidence: "Python 虚拟环境目录",
                    orphan: false,
                })
            } else if has_cfg || lower_name == ".venv" {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "unconfirmed",
                    artifact_kind: "orphan_artifact",
                    regenerability: "high",
                    confidence: "low",
                    needs_review: true,
                    evidence: "位于已识别项目之外的 Python 虚拟环境目录，归属待确认",
                    orphan: true,
                })
            } else {
                DirHandling::Normal
            }
        }
        "env" if dir_path.join("pyvenv.cfg").is_file() => {
            if in_project {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "dependency",
                    artifact_kind: "python_venv",
                    regenerability: "high",
                    confidence: "high",
                    needs_review: false,
                    evidence: "包含 pyvenv.cfg 的 Python 虚拟环境",
                    orphan: false,
                })
            } else {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "unconfirmed",
                    artifact_kind: "orphan_artifact",
                    regenerability: "high",
                    confidence: "low",
                    needs_review: true,
                    evidence: "位于已识别项目之外的 Python 虚拟环境，归属待确认",
                    orphan: true,
                })
            }
        }
        "__pycache__" => DirHandling::LightweightArtifact(ArtifactSpec {
            category: if in_project { "cache" } else { "unconfirmed" },
            artifact_kind: if in_project { "pycache" } else { "orphan_artifact" },
            regenerability: "high",
            confidence: if in_project { "high" } else { "low" },
            needs_review: !in_project,
            evidence: if in_project {
                "Python 字节码缓存 (__pycache__)"
            } else {
                "位于已识别项目之外的 __pycache__ 缓存，归属待确认"
            },
            orphan: !in_project,
        }),
        ".pytest_cache" | ".nyc_output" | "htmlcov" => DirHandling::LightweightArtifact(ArtifactSpec {
            category: if in_project { "test_artifact" } else { "unconfirmed" },
            artifact_kind: if in_project { "test_cache" } else { "orphan_artifact" },
            regenerability: "high",
            confidence: if in_project { "high" } else { "low" },
            needs_review: !in_project,
            evidence: if in_project {
                "测试运行器缓存或覆盖率报告目录"
            } else {
                "位于已识别项目之外的测试产物目录，归属待确认"
            },
            orphan: !in_project,
        }),
        "coverage" if in_project => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "test_artifact",
            artifact_kind: "coverage",
            regenerability: "high",
            confidence: "medium",
            needs_review: false,
            evidence: "测试覆盖率输出目录 (coverage)",
            orphan: false,
        }),
        ".next" | ".nuxt" | ".svelte-kit" => DirHandling::LightweightArtifact(ArtifactSpec {
            category: if in_project { "build_artifact" } else { "unconfirmed" },
            artifact_kind: if in_project { "framework_build" } else { "orphan_artifact" },
            regenerability: "high",
            confidence: if in_project { "high" } else { "low" },
            needs_review: !in_project,
            evidence: if in_project {
                "前端框架构建输出目录"
            } else {
                "位于已识别项目之外的框架构建目录，归属待确认"
            },
            orphan: !in_project,
        }),
        ".turbo" | ".parcel-cache" | ".vite" | ".mypy_cache" | ".ruff_cache" | ".gradle" => {
            if in_project {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "cache",
                    artifact_kind: "tool_cache",
                    regenerability: "high",
                    confidence: "high",
                    needs_review: false,
                    evidence: "构建或工具链缓存目录",
                    orphan: false,
                })
            } else {
                DirHandling::Normal
            }
        }
        "target" if has_tech("Rust") || has_tech("Java") => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "build_artifact",
            artifact_kind: "build_target",
            regenerability: "high",
            confidence: "high",
            needs_review: false,
            evidence: "Cargo/Maven 编译构建产物目录 (target)",
            orphan: false,
        }),
        "dist" | "build" if in_project && !is_unclassified => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "build_artifact",
            artifact_kind: "dist_build",
            regenerability: "medium",
            confidence: "medium",
            needs_review: true,
            evidence: "构建输出目录，可能包含重要交付文件，请勿直接视为垃圾",
            orphan: false,
        }),
        "vendor" if in_project && !is_unclassified => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "unconfirmed",
            artifact_kind: "vendor",
            regenerability: "uncertain",
            confidence: "medium",
            needs_review: true,
            evidence: "vendor 目录可能含本地修改或交付依赖，需人工确认",
            orphan: false,
        }),
        "obj" if has_tech(".NET") || has_tech("C/C++") => DirHandling::LightweightArtifact(ArtifactSpec {
            category: "build_artifact",
            artifact_kind: "dotnet_obj",
            regenerability: "high",
            confidence: "high",
            needs_review: false,
            evidence: "编译器中间目标文件目录 (obj)",
            orphan: false,
        }),
        "bin" if has_tech(".NET") || has_tech("Java") => {
            let has_sibling_marker = sibling_names.iter().any(|n| {
                n == "obj"
                    || n == "pom.xml"
                    || n == "build.gradle"
                    || n == "build.gradle.kts"
                    || n.ends_with(".csproj")
                    || n.ends_with(".fsproj")
                    || n.ends_with(".vbproj")
                    || n.ends_with(".sln")
            });
            if has_sibling_marker {
                DirHandling::LightweightArtifact(ArtifactSpec {
                    category: "build_artifact",
                    artifact_kind: "bin_output",
                    regenerability: "uncertain",
                    confidence: "medium",
                    needs_review: true,
                    evidence: "bin 目录可能含构建输出或手动脚本，请确认后再处理",
                    orphan: false,
                })
            } else {
                DirHandling::Normal
            }
        }
        "docs" | "doc" | "documentation" if in_project => DirHandling::DocumentationDir,
        _ => DirHandling::Normal,
    }
}

pub fn add_artifact_bytes(proj: &mut DiscoveredProject, category: &str, bytes: i64) {
    match category {
        "dependency" => proj.dep_bytes += bytes,
        "build_artifact" => proj.build_bytes += bytes,
        "cache" => proj.cache_bytes += bytes,
        "test_artifact" => proj.test_bytes += bytes,
        "git_history" => proj.git_bytes += bytes,
        "documentation" => proj.doc_bytes += bytes,
        "unconfirmed" => proj.other_artifact_bytes += bytes,
        _ => {}
    }
}

fn is_under_unreadable(path: &str, unreadable_dirs: &[String]) -> bool {
    let lp = path.to_lowercase();
    unreadable_dirs.iter().any(|u| {
        let lu = u.to_lowercase();
        lp == lu || lp.starts_with(&format!("{lu}\\"))
    })
}

fn should_preserve_missing_err(path: &str) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

pub fn commit_scan_projects(
    tx: &Connection,
    root: &str,
    gen: i64,
    now_ts: i64,
    projects: &mut Vec<DiscoveredProject>,
    artifacts: &mut Vec<DiscoveredArtifact>,
    unreadable_dirs: &[String],
) -> Result<()> {
    // 1. Mark monorepo if any nested child points to a parent, and compute own/inclusive totals bottom-up.
    let mut has_child = vec![false; projects.len()];
    for p in projects.iter() {
        if let Some(pidx) = p.parent_idx {
            has_child[pidx] = true;
        }
    }
    for (i, p) in projects.iter_mut().enumerate() {
        if has_child[i] {
            p.is_monorepo = true;
        }
        p.total_bytes = p.source_bytes
            + p.doc_bytes
            + p.dep_bytes
            + p.build_bytes
            + p.cache_bytes
            + p.test_bytes
            + p.git_bytes
            + p.other_artifact_bytes;
        p.inclusive_bytes = p.total_bytes;
    }
    for i in (0..projects.len()).rev() {
        if let Some(pidx) = projects[i].parent_idx {
            projects[pidx].inclusive_bytes += projects[i].inclusive_bytes;
        }
    }

    // 2. Load existing projects for this root to preserve unreadable entries and detect migrations.
    #[derive(Clone)]
    struct OldProject {
        id: String,
        identity_key: String,
        identity_confidence: String,
        path: String,
        first_seen_at: i64,
        previous_paths: Vec<String>,
    }

    let old_rows: Vec<OldProject> = tx
        .prepare(
            "SELECT id, identity_key, identity_confidence, path, first_seen_at, previous_paths
             FROM projects WHERE root=?",
        )?
        .query_map([root], |r| {
            let prev_raw: String = r.get(5)?;
            let prev: Vec<String> = serde_json::from_str(&prev_raw).unwrap_or_default();
            Ok(OldProject {
                id: r.get(0)?,
                identity_key: r.get(1)?,
                identity_confidence: r.get(2)?,
                path: r.get(3)?,
                first_seen_at: r.get(4)?,
                previous_paths: prev,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut old_by_lower_path: HashMap<String, usize> = HashMap::new();
    for (idx, old) in old_rows.iter().enumerate() {
        old_by_lower_path.insert(old.path.to_lowercase(), idx);
    }

    let mut matched_old = vec![false; old_rows.len()];
    let mut resolved_first_seen = vec![now_ts; projects.len()];
    let mut resolved_prev_paths: Vec<Vec<String>> = vec![Vec::new(); projects.len()];

    // Pass A: exact path match (case-insensitive).
    for (i, proj) in projects.iter_mut().enumerate() {
        let lp = proj.path.to_lowercase();
        if let Some(&oidx) = old_by_lower_path.get(&lp) {
            matched_old[oidx] = true;
            proj.id = old_rows[oidx].id.clone();
            resolved_first_seen[i] = if old_rows[oidx].first_seen_at > 0 {
                old_rows[oidx].first_seen_at
            } else {
                now_ts
            };
            resolved_prev_paths[i] = old_rows[oidx].previous_paths.clone();
        }
    }

    // Pass B: migration matching by non-low identity_key among confirmed-missing old projects.
    for (i, proj) in projects.iter_mut().enumerate() {
        if !proj.id.is_empty() || proj.identity_confidence == "low" {
            continue;
        }
        if let Some((oidx, old)) = old_rows.iter().enumerate().find(|(oidx, old)| {
            !matched_old[*oidx]
                && old.identity_confidence != "low"
                && old.identity_key == proj.identity_key
                && !is_under_unreadable(&old.path, unreadable_dirs)
                && matches!(fs::symlink_metadata(&old.path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        }) {
            matched_old[oidx] = true;
            proj.id = old.id.clone();
            resolved_first_seen[i] = if old.first_seen_at > 0 {
                old.first_seen_at
            } else {
                now_ts
            };
            let mut prev = old.previous_paths.clone();
            if !prev.iter().any(|p| p.eq_ignore_ascii_case(&old.path)) {
                prev.push(old.path.clone());
            }
            resolved_prev_paths[i] = prev;
        }
    }

    // Pass C: mint deterministic IDs for newly discovered projects.
    for proj in projects.iter_mut() {
        if proj.id.is_empty() {
            let raw = format!("{}|{}", proj.identity_key, proj.path.to_lowercase());
            let hex = blake3::hash(raw.as_bytes()).to_hex();
            proj.id = hex[..16].to_string();
        }
    }

    // 3. Preserve unreadable old projects; delete only confirmed-gone unmatched old projects.
    let mut preserved_project_ids: HashSet<String> = HashSet::new();
    for (oidx, old) in old_rows.iter().enumerate() {
        if matched_old[oidx] {
            continue;
        }
        if is_under_unreadable(&old.path, unreadable_dirs) || should_preserve_missing_err(&old.path) {
            preserved_project_ids.insert(old.id.clone());
            tx.execute(
                "UPDATE projects SET scan_status='unreadable' WHERE id=?",
                [&old.id],
            )?;
            tx.execute(
                "UPDATE project_artifacts SET scan_status='unreadable' WHERE project_id=?",
                [&old.id],
            )?;
        } else {
            tx.execute("DELETE FROM projects WHERE id=?", [&old.id])?;
        }
    }

    // Clear stale non-backup, non-unreadable artifacts for this root before upserting fresh ones.
    {
        let mut del_stmt = tx.prepare(
            "SELECT id, path, project_id FROM project_artifacts WHERE root=? AND category!='backup'",
        )?;
        let rows: Vec<(i64, String, Option<String>)> = del_stmt
            .query_map([root], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (aid, apath, pid) in rows {
            let keep = pid
                .as_ref()
                .map(|p| preserved_project_ids.contains(p))
                .unwrap_or(false)
                || is_under_unreadable(&apath, unreadable_dirs);
            if keep {
                tx.execute(
                    "UPDATE project_artifacts SET scan_status='unreadable' WHERE id=?",
                    [aid],
                )?;
            } else {
                tx.execute("DELETE FROM project_artifacts WHERE id=?", [aid])?;
            }
        }
    }

    // 4. Upsert discovered projects.
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO projects(
                id, identity_key, identity_confidence, root, path, name, primary_type, tech_types,
                evidence, parent_project_id, is_monorepo, is_mixed, git_repo_path, git_remote,
                git_branch, git_kind, source_bytes, source_files, doc_bytes, doc_files,
                dep_bytes, build_bytes, cache_bytes, test_bytes, git_bytes, other_artifact_bytes,
                total_bytes, inclusive_bytes, source_mtime, first_seen_at, last_seen_at,
                confidence, scan_status, previous_paths, gen
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;

        for (i, p) in projects.iter().enumerate() {
            let parent_id = p.parent_idx.map(|pi| projects[pi].id.clone());
            let tech_json = serde_json::to_string(&p.tech_types)?;
            let ev_json = serde_json::to_string(&p.evidence)?;
            let prev_json = serde_json::to_string(&resolved_prev_paths[i])?;
            stmt.execute(params![
                p.id,
                p.identity_key,
                p.identity_confidence,
                root,
                p.path,
                p.name,
                p.primary_type,
                tech_json,
                ev_json,
                parent_id,
                p.is_monorepo as i64,
                p.is_mixed as i64,
                p.git_repo_path,
                p.git_remote,
                p.git_branch,
                p.git_kind,
                p.source_bytes,
                p.source_files,
                p.doc_bytes,
                p.doc_files,
                p.dep_bytes,
                p.build_bytes,
                p.cache_bytes,
                p.test_bytes,
                p.git_bytes,
                p.other_artifact_bytes,
                p.total_bytes,
                p.inclusive_bytes,
                p.source_mtime,
                resolved_first_seen[i],
                now_ts,
                p.confidence,
                p.scan_status,
                prev_json,
                gen
            ])?;
        }
    }

    // 5. Insert discovered artifacts.
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO project_artifacts(
                project_id, root, path, name, category, artifact_kind, bytes, file_count,
                dir_count, mtime, last_seen_at, regenerability, confidence, needs_review,
                evidence, scan_status, gen
            ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?;
        for a in artifacts.iter() {
            let pid = a.project_idx.map(|pi| projects[pi].id.clone());
            stmt.execute(params![
                pid,
                root,
                a.path,
                a.name,
                a.category,
                a.artifact_kind,
                a.bytes,
                a.file_count,
                a.dir_count,
                a.mtime,
                now_ts,
                a.regenerability,
                a.confidence,
                a.needs_review as i64,
                a.evidence,
                "active",
                gen
            ])?;
        }
    }

    // 6. Recompute backup associations across all indexed roots.
    refresh_backup_links(tx, now_ts)?;

    // 7. Sync into unified Schema v3 asset graph & record root snapshot for P3/P5.
    assets_db::sync_all_projects_to_graph(tx, now_ts)?;
    assets_db::record_root_snapshot(tx, root, now_ts)?;
    Ok(())
}

use std::collections::HashSet;

fn backup_suffix_match(stem_lower: &str, proj_lower: &str) -> Option<&'static str> {
    if proj_lower.len() < 3 || !stem_lower.starts_with(proj_lower) {
        return None;
    }
    let rest = &stem_lower[proj_lower.len()..];
    if rest.is_empty() {
        return Some("exact_name_archive");
    }
    let sep = rest.chars().next()?;
    if !matches!(sep, '-' | '_' | '.' | ' ') {
        return None;
    }
    let tail = rest[sep.len_utf8()..].trim();
    if tail.is_empty() {
        return None;
    }
    let has_kw = ["bak", "backup", "old", "copy", "archive", "副本", "备份"]
        .iter()
        .any(|kw| tail.contains(kw));
    if has_kw {
        return Some("backup_keyword");
    }
    // Date/version pattern like 2025, 20250101, v1.2, 2026-01-01
    if tail.starts_with("20") && tail.len() >= 4 && tail[..4].chars().all(|c| c.is_ascii_digit()) {
        return Some("dated_snapshot");
    }
    if tail.starts_with('v') && tail.len() >= 2 && tail.as_bytes()[1].is_ascii_digit() {
        return Some("versioned_snapshot");
    }
    None
}

fn refresh_backup_links(tx: &Connection, now_ts: i64) -> Result<()> {
    tx.execute("DELETE FROM project_artifacts WHERE category='backup'", [])?;

    struct ProjTarget {
        id: String,
        path_lower: String,
        tokens: Vec<String>,
    }

    let proj_rows: Vec<(String, String, String, String, String)> = tx
        .prepare(
            "SELECT id, path, name, primary_type, identity_key FROM projects WHERE primary_type!='unclassified_git'",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    if proj_rows.is_empty() {
        return Ok(());
    }

    let mut targets: Vec<ProjTarget> = Vec::with_capacity(proj_rows.len());
    let mut all_proj_paths: HashSet<String> = HashSet::new();
    for (id, path, name, _ptype, ident) in proj_rows {
        let lp = path.to_lowercase();
        all_proj_paths.insert(lp.clone());
        let mut tokens = Vec::new();
        let n_low = name.to_lowercase();
        if n_low.len() >= 3 {
            tokens.push(n_low.clone());
        }
        if let Some(pkg) = ident.strip_prefix("manifest:") {
            if let Some((_, pkg_name)) = pkg.split_once(':') {
                let short = pkg_name.rsplit('/').next().unwrap_or(pkg_name).trim();
                if short.len() >= 3 && !tokens.iter().any(|t| t == short) {
                    tokens.push(short.to_string());
                }
            }
        }
        targets.push(ProjTarget {
            id,
            path_lower: lp,
            tokens,
        });
    }

    let mut insert_stmt = tx.prepare_cached(
        "INSERT OR IGNORE INTO project_artifacts(
            project_id, root, path, name, category, artifact_kind, bytes, file_count,
            dir_count, mtime, last_seen_at, regenerability, confidence, needs_review,
            evidence, scan_status, gen
        ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )?;

    // Archive files outside the project folder matching project name + backup/date pattern.
    let mut arch_stmt = tx.prepare(
        "SELECT path, root, name, ext, bytes, mtime FROM items
         WHERE kind='archive' OR lower(ext)='bak'",
    )?;
    let archives: Vec<(String, String, String, String, i64, i64)> = arch_stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    for (apath, aroot, aname, aext, abytes, amtime) in archives {
        let lp = apath.to_lowercase();
        let stem = if let Some(s) = aname.strip_suffix(".tar.gz").or_else(|| aname.strip_suffix(".tar.xz")).or_else(|| aname.strip_suffix(".tar.bz2")) {
            s.to_lowercase()
        } else if !aext.is_empty() && aname.len() > aext.len() + 1 {
            aname[..aname.len() - aext.len() - 1].to_lowercase()
        } else {
            aname.to_lowercase()
        };

        for t in &targets {
            if lp.starts_with(&format!("{}\\", t.path_lower)) {
                continue;
            }
            if let Some(reason) = t.tokens.iter().find_map(|tok| backup_suffix_match(&stem, tok)) {
                let conf = if reason == "exact_name_archive" { "low" } else { "medium" };
                let ev = format!("归档文件命名匹配项目 ({reason})，需人工核实");
                insert_stmt.execute(params![
                    t.id,
                    aroot,
                    apath,
                    aname,
                    "backup",
                    "archive_backup",
                    abytes,
                    1i64,
                    0i64,
                    amtime,
                    now_ts,
                    "none",
                    conf,
                    1i64,
                    ev,
                    "active",
                    now_ts
                ])?;
                break;
            }
        }
    }

    // Backup folders outside any project matching project name + explicit backup keyword/date.
    let mut dir_stmt = tx.prepare(
        "SELECT path, root, name, bytes, mtime FROM items WHERE kind='folder'",
    )?;
    let folders: Vec<(String, String, String, i64, i64)> = dir_stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    for (dpath, droot, dname, dbytes, dmtime) in folders {
        let lp = dpath.to_lowercase();
        if all_proj_paths.contains(&lp)
            || all_proj_paths.iter().any(|p| lp.starts_with(&format!("{p}\\")))
        {
            continue;
        }
        let dlow = dname.to_lowercase();
        for t in &targets {
            if let Some(reason) = t.tokens.iter().find_map(|tok| backup_suffix_match(&dlow, tok)) {
                if reason == "exact_name_archive" {
                    continue;
                }
                let ev = format!("非项目目录命名匹配项目备份 ({reason})，待确认");
                insert_stmt.execute(params![
                    t.id,
                    droot,
                    dpath,
                    dname,
                    "backup",
                    "folder_backup",
                    dbytes,
                    0i64,
                    1i64,
                    dmtime,
                    now_ts,
                    "none",
                    "low",
                    1i64,
                    ev,
                    "active",
                    now_ts
                ])?;
                break;
            }
        }
    }

    Ok(())
}

pub fn overview(e: &Engine, root: &str, stale_days: i64) -> Result<Value> {
    let c = connect(e)?;
    let scope = "(?1='' OR root=?1)";
    let stale_days = stale_days.max(1);
    let now_ts = now();
    let stale_cutoff = now_ts - stale_days * 86_400 * 1_000_000_000i64;

    struct ProjRow {
        id: String,
        identity_key: String,
        identity_confidence: String,
        root: String,
        path: String,
        name: String,
        primary_type: String,
        tech_types: Vec<String>,
        evidence: Vec<String>,
        parent_project_id: Option<String>,
        is_monorepo: bool,
        is_mixed: bool,
        git_repo_path: Option<String>,
        git_remote: Option<String>,
        git_branch: Option<String>,
        git_kind: String,
        source_bytes: i64,
        source_files: i64,
        doc_bytes: i64,
        doc_files: i64,
        dep_bytes: i64,
        build_bytes: i64,
        cache_bytes: i64,
        test_bytes: i64,
        git_bytes: i64,
        other_artifact_bytes: i64,
        total_bytes: i64,
        inclusive_bytes: i64,
        source_mtime: i64,
        first_seen_at: i64,
        last_seen_at: i64,
        confidence: String,
        scan_status: String,
        previous_paths: Vec<String>,
    }

    let all_projs: Vec<ProjRow> = c
        .prepare(&format!(
            "SELECT id, identity_key, identity_confidence, root, path, name, primary_type,
                    tech_types, evidence, parent_project_id, is_monorepo, is_mixed,
                    git_repo_path, git_remote, git_branch, git_kind,
                    source_bytes, source_files, doc_bytes, doc_files,
                    dep_bytes, build_bytes, cache_bytes, test_bytes, git_bytes, other_artifact_bytes,
                    total_bytes, inclusive_bytes, source_mtime, first_seen_at, last_seen_at,
                    confidence, scan_status, previous_paths
             FROM projects WHERE {scope} ORDER BY inclusive_bytes DESC, path"
        ))?
        .query_map([root], |r| {
            let tech_raw: String = r.get(7)?;
            let ev_raw: String = r.get(8)?;
            let prev_raw: String = r.get(33)?;
            Ok(ProjRow {
                id: r.get(0)?,
                identity_key: r.get(1)?,
                identity_confidence: r.get(2)?,
                root: r.get(3)?,
                path: r.get(4)?,
                name: r.get(5)?,
                primary_type: r.get(6)?,
                tech_types: serde_json::from_str(&tech_raw).unwrap_or_default(),
                evidence: serde_json::from_str(&ev_raw).unwrap_or_default(),
                parent_project_id: r.get(9)?,
                is_monorepo: r.get::<_, i64>(10)? != 0,
                is_mixed: r.get::<_, i64>(11)? != 0,
                git_repo_path: r.get(12)?,
                git_remote: r.get(13)?,
                git_branch: r.get(14)?,
                git_kind: r.get(15)?,
                source_bytes: r.get(16)?,
                source_files: r.get(17)?,
                doc_bytes: r.get(18)?,
                doc_files: r.get(19)?,
                dep_bytes: r.get(20)?,
                build_bytes: r.get(21)?,
                cache_bytes: r.get(22)?,
                test_bytes: r.get(23)?,
                git_bytes: r.get(24)?,
                other_artifact_bytes: r.get(25)?,
                total_bytes: r.get(26)?,
                inclusive_bytes: r.get(27)?,
                source_mtime: r.get(28)?,
                first_seen_at: r.get(29)?,
                last_seen_at: r.get(30)?,
                confidence: r.get(31)?,
                scan_status: r.get(32)?,
                previous_paths: serde_json::from_str(&prev_raw).unwrap_or_default(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut name_by_id: HashMap<String, String> = HashMap::new();
    let mut child_counts: HashMap<String, i64> = HashMap::new();
    let mut identity_counts: HashMap<String, i64> = HashMap::new();
    for p in &all_projs {
        name_by_id.insert(p.id.clone(), p.name.clone());
        if let Some(pid) = &p.parent_project_id {
            *child_counts.entry(pid.clone()).or_insert(0) += 1;
        }
        if p.identity_confidence != "low" && p.primary_type != "unclassified_git" {
            *identity_counts.entry(p.identity_key.clone()).or_insert(0) += 1;
        }
    }

    let mut backup_counts: HashMap<String, (i64, i64)> = HashMap::new();
    {
        let mut bstmt = c.prepare(&format!(
            "SELECT project_id, count(*), coalesce(sum(bytes),0)
             FROM project_artifacts WHERE {scope} AND category='backup' AND project_id IS NOT NULL
             GROUP BY project_id"
        ))?;
        for row in bstmt.query_map([root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })? {
            let (pid, cnt, b) = row?;
            backup_counts.insert(pid, (cnt, b));
        }
    }

    let mut type_map: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    let mut typed_count = 0i64;
    let mut monorepo_count = 0i64;
    let mut mixed_count = 0i64;
    let mut submodule_count = 0i64;
    let mut stale_count = 0i64;
    let mut migrated_count = 0i64;
    let mut unclassified_git_count = 0i64;

    let mut source_sum = 0i64;
    let mut dep_sum = 0i64;
    let mut build_sum = 0i64;
    let mut cache_sum = 0i64;
    let mut test_sum = 0i64;
    let mut git_sum = 0i64;
    let mut doc_sum = 0i64;
    let mut other_sum = 0i64;

    let mut projects_json = Vec::new();
    let mut unassigned_json = Vec::new();

    for p in &all_projs {
        source_sum += p.source_bytes;
        dep_sum += p.dep_bytes;
        build_sum += p.build_bytes;
        cache_sum += p.cache_bytes;
        test_sum += p.test_bytes;
        git_sum += p.git_bytes;
        doc_sum += p.doc_bytes;
        other_sum += p.other_artifact_bytes;

        if p.primary_type == "unclassified_git" {
            unclassified_git_count += 1;
            unassigned_json.push(json!({
                "path": p.path,
                "name": p.name,
                "kind": "standalone_git",
                "bytes": p.inclusive_bytes,
                "file_count": p.source_files,
                "mtime": p.source_mtime,
                "reason": "仅发现 .git 目录，未检测到语言项目清单，需人工确认项目类型"
            }));
            continue;
        }

        typed_count += 1;
        if p.is_monorepo { monorepo_count += 1; }
        if p.is_mixed { mixed_count += 1; }
        if p.git_kind == "submodule" { submodule_count += 1; }
        if !p.previous_paths.is_empty() { migrated_count += 1; }
        if p.source_mtime > 0 && p.source_mtime <= stale_cutoff { stale_count += 1; }

        let entry = type_map.entry(p.primary_type.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += p.total_bytes;

        let stale_days_ago = if p.source_mtime > 0 && now_ts > p.source_mtime {
            (now_ts - p.source_mtime) / (86_400 * 1_000_000_000i64)
        } else {
            0
        };
        let (b_cnt, b_bytes) = backup_counts.get(&p.id).copied().unwrap_or((0, 0));
        let sibling_paths_count = identity_counts.get(&p.identity_key).copied().unwrap_or(1);

        projects_json.push(json!({
            "id": p.id,
            "identity_key": p.identity_key,
            "identity_confidence": p.identity_confidence,
            "root": p.root,
            "path": p.path,
            "name": p.name,
            "primary_type": p.primary_type,
            "tech_types": p.tech_types,
            "evidence": p.evidence,
            "parent_project_id": p.parent_project_id,
            "parent_name": p.parent_project_id.as_ref().and_then(|pid| name_by_id.get(pid)).cloned(),
            "child_count": child_counts.get(&p.id).copied().unwrap_or(0),
            "is_monorepo": p.is_monorepo,
            "is_mixed": p.is_mixed,
            "git_repo_path": p.git_repo_path,
            "git_remote": p.git_remote,
            "git_branch": p.git_branch,
            "git_kind": p.git_kind,
            "source_bytes": p.source_bytes,
            "source_files": p.source_files,
            "doc_bytes": p.doc_bytes,
            "doc_files": p.doc_files,
            "dep_bytes": p.dep_bytes,
            "build_bytes": p.build_bytes,
            "cache_bytes": p.cache_bytes,
            "test_bytes": p.test_bytes,
            "git_bytes": p.git_bytes,
            "other_artifact_bytes": p.other_artifact_bytes,
            "total_bytes": p.total_bytes,
            "inclusive_bytes": p.inclusive_bytes,
            "source_mtime": p.source_mtime,
            "stale_days_ago": stale_days_ago,
            "first_seen_at": p.first_seen_at,
            "last_seen_at": p.last_seen_at,
            "confidence": p.confidence,
            "scan_status": p.scan_status,
            "previous_paths": p.previous_paths,
            "backup_count": b_cnt,
            "backup_bytes": b_bytes,
            "sibling_paths_count": sibling_paths_count
        }));
    }

    let mut type_dist: Vec<Value> = type_map
        .into_iter()
        .map(|(primary_type, (cnt, bytes))| json!({"primary_type": primary_type, "count": cnt, "bytes": bytes}))
        .collect();
    type_dist.sort_by(|a, b| b["bytes"].as_i64().cmp(&a["bytes"].as_i64()));

    // Top heavy artifacts (excluding backup/documentation)
    let artifacts_json: Vec<Value> = c
        .prepare(&format!(
            "SELECT a.id, a.project_id, p.name, p.primary_type, a.path, a.name, a.category, a.artifact_kind,
                    a.bytes, a.file_count, a.dir_count, a.mtime, a.regenerability, a.confidence,
                    a.needs_review, a.evidence, a.scan_status
             FROM project_artifacts a
             LEFT JOIN projects p ON p.id = a.project_id
             WHERE (?1='' OR a.root=?1) AND a.category NOT IN ('backup','documentation')
             ORDER BY a.bytes DESC, a.path LIMIT 200"
        ))?
        .query_map([root], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "project_id": r.get::<_, Option<String>>(1)?,
                "project_name": r.get::<_, Option<String>>(2)?,
                "project_type": r.get::<_, Option<String>>(3)?,
                "path": r.get::<_, String>(4)?,
                "name": r.get::<_, String>(5)?,
                "category": r.get::<_, String>(6)?,
                "artifact_kind": r.get::<_, String>(7)?,
                "bytes": r.get::<_, i64>(8)?,
                "file_count": r.get::<_, i64>(9)?,
                "dir_count": r.get::<_, i64>(10)?,
                "mtime": r.get::<_, i64>(11)?,
                "regenerability": r.get::<_, String>(12)?,
                "confidence": r.get::<_, String>(13)?,
                "needs_review": r.get::<_, i64>(14)? != 0,
                "evidence": r.get::<_, String>(15)?,
                "scan_status": r.get::<_, String>(16)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Orphan artifacts -> unassigned
    {
        let mut ostmt = c.prepare(&format!(
            "SELECT path, name, bytes, file_count, mtime, evidence
             FROM project_artifacts WHERE {scope} AND project_id IS NULL AND category!='backup'
             ORDER BY bytes DESC LIMIT 60"
        ))?;
        for row in ostmt.query_map([root], |r| {
            Ok(json!({
                "path": r.get::<_, String>(0)?,
                "name": r.get::<_, String>(1)?,
                "kind": "orphan_artifact",
                "bytes": r.get::<_, i64>(2)?,
                "file_count": r.get::<_, i64>(3)?,
                "mtime": r.get::<_, i64>(4)?,
                "reason": r.get::<_, String>(5)?
            }))
        })? {
            let v = row?;
            other_sum += v["bytes"].as_i64().unwrap_or(0);
            unassigned_json.push(v);
        }
    }

    // Top notable folders in items not inside any project and not an ancestor of any project
    {
        let proj_paths: Vec<String> = all_projs.iter().map(|p| p.path.to_lowercase()).collect();
        let mut fstmt = c.prepare(&format!(
            "SELECT path, name, bytes, mtime FROM items WHERE {scope} AND kind='folder' AND bytes>0
             ORDER BY bytes DESC LIMIT 200"
        ))?;
        let mut added_unassigned = 0usize;
        for row in fstmt.query_map([root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
        })? {
            if added_unassigned >= 40 {
                break;
            }
            let (fpath, fname, fbytes, fmtime) = row?;
            let lf = fpath.to_lowercase();
            let related = proj_paths.iter().any(|pp| {
                lf == *pp
                    || lf.starts_with(&format!("{pp}\\"))
                    || pp.starts_with(&format!("{lf}\\"))
            });
            if !related {
                added_unassigned += 1;
                unassigned_json.push(json!({
                    "path": fpath,
                    "name": fname,
                    "kind": "unrecognized_dir",
                    "bytes": fbytes,
                    "file_count": 0,
                    "mtime": fmtime,
                    "reason": "未匹配到开发项目清单或版本库标记，属于普通或待归类目录"
                }));
            }
        }
    }

    // Backups & cross-path clones
    let mut backups_json: Vec<Value> = c
        .prepare(&format!(
            "SELECT a.project_id, p.name, a.path, a.name, a.artifact_kind, a.bytes, a.mtime,
                    a.confidence, a.needs_review, a.evidence
             FROM project_artifacts a
             JOIN projects p ON p.id = a.project_id
             WHERE (?1='' OR a.root=?1) AND a.category='backup'
             ORDER BY a.bytes DESC, a.path LIMIT 120"
        ))?
        .query_map([root], |r| {
            Ok(json!({
                "project_id": r.get::<_, String>(0)?,
                "project_name": r.get::<_, String>(1)?,
                "path": r.get::<_, String>(2)?,
                "name": r.get::<_, String>(3)?,
                "kind": r.get::<_, String>(4)?,
                "bytes": r.get::<_, i64>(5)?,
                "mtime": r.get::<_, i64>(6)?,
                "confidence": r.get::<_, String>(7)?,
                "needs_review": r.get::<_, i64>(8)? != 0,
                "evidence": r.get::<_, String>(9)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Also include cross-path clones (same non-low identity_key appearing at >1 path)
    let mut by_ident: HashMap<String, Vec<&ProjRow>> = HashMap::new();
    for p in &all_projs {
        if p.identity_confidence != "low" && p.primary_type != "unclassified_git" {
            by_ident.entry(p.identity_key.clone()).or_default().push(p);
        }
    }
    for (_ident, group) in by_ident {
        if group.len() > 1 {
            let primary = group[0];
            for dup in &group[1..] {
                backups_json.push(json!({
                    "project_id": primary.id,
                    "project_name": primary.name,
                    "path": dup.path,
                    "name": dup.name,
                    "kind": "same_project_clone",
                    "bytes": dup.inclusive_bytes,
                    "mtime": dup.source_mtime,
                    "confidence": dup.identity_confidence,
                    "needs_review": false,
                    "evidence": format!("与 {} 共享同一项目身份 ({})", primary.path, primary.identity_key)
                }));
            }
        }
    }

    let total_project_bytes = source_sum + dep_sum + build_sum + cache_sum + test_sum + git_sum + doc_sum + other_sum;
    let artifact_total_bytes = dep_sum + build_sum + cache_sum + test_sum + other_sum;

    Ok(json!({
        "counts": {
            "projects": typed_count,
            "monorepos": monorepo_count,
            "mixed": mixed_count,
            "submodules": submodule_count,
            "stale": stale_count,
            "backups": backups_json.len(),
            "migrated": migrated_count,
            "unclassified_git": unclassified_git_count,
            "unassigned": unassigned_json.len()
        },
        "storage": {
            "total_project_bytes": total_project_bytes,
            "source_bytes": source_sum,
            "dep_bytes": dep_sum,
            "build_bytes": build_sum,
            "cache_bytes": cache_sum,
            "test_bytes": test_sum,
            "git_bytes": git_sum,
            "doc_bytes": doc_sum,
            "other_bytes": other_sum,
            "artifact_total_bytes": artifact_total_bytes
        },
        "type_distribution": type_dist,
        "projects": projects_json,
        "artifacts": artifacts_json,
        "backups": backups_json,
        "unassigned": unassigned_json
    }))
}

pub fn detail(e: &Engine, project_id: &str) -> Result<Value> {
    let c = connect(e)?;
    let row_to_json = |r: &rusqlite::Row| -> rusqlite::Result<Value> {
        let tech_raw: String = r.get(7)?;
        let ev_raw: String = r.get(8)?;
        let prev_raw: String = r.get(33)?;
        let tech: Vec<String> = serde_json::from_str(&tech_raw).unwrap_or_default();
        let ev: Vec<String> = serde_json::from_str(&ev_raw).unwrap_or_default();
        let prev: Vec<String> = serde_json::from_str(&prev_raw).unwrap_or_default();
        Ok(json!({
            "id": r.get::<_, String>(0)?,
            "identity_key": r.get::<_, String>(1)?,
            "identity_confidence": r.get::<_, String>(2)?,
            "root": r.get::<_, String>(3)?,
            "path": r.get::<_, String>(4)?,
            "name": r.get::<_, String>(5)?,
            "primary_type": r.get::<_, String>(6)?,
            "tech_types": tech,
            "evidence": ev,
            "parent_project_id": r.get::<_, Option<String>>(9)?,
            "is_monorepo": r.get::<_, i64>(10)? != 0,
            "is_mixed": r.get::<_, i64>(11)? != 0,
            "git_repo_path": r.get::<_, Option<String>>(12)?,
            "git_remote": r.get::<_, Option<String>>(13)?,
            "git_branch": r.get::<_, Option<String>>(14)?,
            "git_kind": r.get::<_, String>(15)?,
            "source_bytes": r.get::<_, i64>(16)?,
            "source_files": r.get::<_, i64>(17)?,
            "doc_bytes": r.get::<_, i64>(18)?,
            "doc_files": r.get::<_, i64>(19)?,
            "dep_bytes": r.get::<_, i64>(20)?,
            "build_bytes": r.get::<_, i64>(21)?,
            "cache_bytes": r.get::<_, i64>(22)?,
            "test_bytes": r.get::<_, i64>(23)?,
            "git_bytes": r.get::<_, i64>(24)?,
            "other_artifact_bytes": r.get::<_, i64>(25)?,
            "total_bytes": r.get::<_, i64>(26)?,
            "inclusive_bytes": r.get::<_, i64>(27)?,
            "source_mtime": r.get::<_, i64>(28)?,
            "first_seen_at": r.get::<_, i64>(29)?,
            "last_seen_at": r.get::<_, i64>(30)?,
            "confidence": r.get::<_, String>(31)?,
            "scan_status": r.get::<_, String>(32)?,
            "previous_paths": prev
        }))
    };

    let select_cols = "id, identity_key, identity_confidence, root, path, name, primary_type,
                       tech_types, evidence, parent_project_id, is_monorepo, is_mixed,
                       git_repo_path, git_remote, git_branch, git_kind,
                       source_bytes, source_files, doc_bytes, doc_files,
                       dep_bytes, build_bytes, cache_bytes, test_bytes, git_bytes, other_artifact_bytes,
                       total_bytes, inclusive_bytes, source_mtime, first_seen_at, last_seen_at,
                       confidence, scan_status, previous_paths";

    let project = c
        .prepare(&format!("SELECT {select_cols} FROM projects WHERE id=?"))?
        .query_row([project_id], row_to_json)
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("未找到对应的项目记录"))?;

    let parent_id = project["parent_project_id"].as_str().unwrap_or("");
    let parent = if !parent_id.is_empty() {
        c.prepare(&format!("SELECT {select_cols} FROM projects WHERE id=?"))?
            .query_row([parent_id], row_to_json)
            .optional()?
    } else {
        None
    };

    let children: Vec<Value> = c
        .prepare(&format!(
            "SELECT {select_cols} FROM projects WHERE parent_project_id=? ORDER BY inclusive_bytes DESC, path"
        ))?
        .query_map([project_id], row_to_json)?
        .collect::<Result<Vec<_>, _>>()?;

    let ident = project["identity_key"].as_str().unwrap_or("");
    let ident_conf = project["identity_confidence"].as_str().unwrap_or("low");
    let siblings: Vec<Value> = if ident_conf != "low" && !ident.is_empty() {
        c.prepare(&format!(
            "SELECT {select_cols} FROM projects WHERE identity_key=?1 AND id!=?2 ORDER BY inclusive_bytes DESC"
        ))?
        .query_map(params![ident, project_id], row_to_json)?
        .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![]
    };

    let artifacts: Vec<Value> = c
        .prepare(
            "SELECT id, project_id, path, name, category, artifact_kind, bytes, file_count, dir_count,
                    mtime, regenerability, confidence, needs_review, evidence, scan_status
             FROM project_artifacts WHERE project_id=? ORDER BY bytes DESC, path",
        )?
        .query_map([project_id], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "project_id": r.get::<_, Option<String>>(1)?,
                "path": r.get::<_, String>(2)?,
                "name": r.get::<_, String>(3)?,
                "category": r.get::<_, String>(4)?,
                "artifact_kind": r.get::<_, String>(5)?,
                "bytes": r.get::<_, i64>(6)?,
                "file_count": r.get::<_, i64>(7)?,
                "dir_count": r.get::<_, i64>(8)?,
                "mtime": r.get::<_, i64>(9)?,
                "regenerability": r.get::<_, String>(10)?,
                "confidence": r.get::<_, String>(11)?,
                "needs_review": r.get::<_, i64>(12)? != 0,
                "evidence": r.get::<_, String>(13)?,
                "scan_status": r.get::<_, String>(14)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(json!({
        "project": project,
        "parent": parent,
        "children": children,
        "siblings": siblings,
        "artifacts": artifacts
    }))
}
