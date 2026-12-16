use super::*;
use catalog::connect;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;

const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
const KEY_READ: u32 = 0x0002_0019;
const KEY_WOW64_64KEY: u32 = 0x0100;
const KEY_WOW64_32KEY: u32 = 0x0200;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_DWORD: u32 = 4;
const ERROR_SUCCESS: i32 = 0;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        h_key: isize,
        lp_sub_key: *const u16,
        ul_options: u32,
        sam_desired: u32,
        phk_result: *mut isize,
    ) -> i32;
    fn RegEnumKeyExW(
        h_key: isize,
        dw_index: u32,
        lp_name: *mut u16,
        lpcch_name: *mut u32,
        lp_reserved: *mut u32,
        lp_class: *mut u16,
        lpcch_class: *mut u32,
        lpft_last_write_time: *mut u64,
    ) -> i32;
    fn RegEnumValueW(
        h_key: isize,
        dw_index: u32,
        lp_value_name: *mut u16,
        lpcch_value_name: *mut u32,
        lp_reserved: *mut u32,
        lp_type: *mut u32,
        lp_data: *mut u8,
        lpcb_data: *mut u32,
    ) -> i32;
    fn RegQueryValueExW(
        h_key: isize,
        lp_value_name: *const u16,
        lp_reserved: *mut u32,
        lp_type: *mut u32,
        lp_data: *mut u8,
        lpcb_data: *mut u32,
    ) -> i32;
    fn RegCloseKey(h_key: isize) -> i32;
}

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const INVALID_HANDLE_VALUE: isize = -1;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
    fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
    fn QueryFullProcessImageNameW(
        h_process: isize,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn CloseHandle(h_object: isize) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
}

struct RegKeyGuard(isize);
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

fn open_reg_readonly(root: isize, subkey: &str, wow64_flag: u32) -> Option<RegKeyGuard> {
    let mut handle: isize = 0;
    let w = wide(subkey);
    let rc = unsafe { RegOpenKeyExW(root, w.as_ptr(), 0, KEY_READ | wow64_flag, &mut handle) };
    if rc == ERROR_SUCCESS && handle != 0 {
        Some(RegKeyGuard(handle))
    } else {
        None
    }
}

fn enum_subkeys(hkey: isize) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = vec![0u16; 512];
    let mut idx = 0u32;
    loop {
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                hkey,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            break;
        }
        let s = std::ffi::OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .into_owned();
        out.push(s);
        idx += 1;
        if idx > 8192 {
            break;
        }
    }
    out
}

fn read_reg_string(hkey: isize, name: &str) -> Option<String> {
    let w = wide(name);
    let mut vtype = 0u32;
    let mut size = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            w.as_ptr(),
            std::ptr::null_mut(),
            &mut vtype,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS || size == 0 || (vtype != REG_SZ && vtype != REG_EXPAND_SZ) {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let rc2 = unsafe {
        RegQueryValueExW(
            hkey,
            w.as_ptr(),
            std::ptr::null_mut(),
            &mut vtype,
            data.as_mut_ptr(),
            &mut size,
        )
    };
    if rc2 != ERROR_SUCCESS {
        return None;
    }
    let u16s: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&v| v != 0)
        .collect();
    let raw = std::ffi::OsString::from_wide(&u16s).to_string_lossy().into_owned();
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else if vtype == REG_EXPAND_SZ {
        Some(expand_env_vars(&trimmed))
    } else {
        Some(trimmed)
    }
}

fn read_reg_dword(hkey: isize, name: &str) -> Option<u32> {
    let w = wide(name);
    let mut vtype = 0u32;
    let mut val = 0u32;
    let mut size = 4u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            w.as_ptr(),
            std::ptr::null_mut(),
            &mut vtype,
            (&mut val as *mut u32) as *mut u8,
            &mut size,
        )
    };
    if rc == ERROR_SUCCESS && vtype == REG_DWORD {
        Some(val)
    } else {
        None
    }
}

fn enum_reg_string_values(hkey: isize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut name_buf = vec![0u16; 256];
    let mut data_buf = vec![0u8; 2048];
    let mut idx = 0u32;
    loop {
        let mut nlen = name_buf.len() as u32;
        let mut dlen = data_buf.len() as u32;
        let mut vtype = 0u32;
        let rc = unsafe {
            RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut nlen,
                std::ptr::null_mut(),
                &mut vtype,
                data_buf.as_mut_ptr(),
                &mut dlen,
            )
        };
        if rc != ERROR_SUCCESS {
            break;
        }
        if (vtype == REG_SZ || vtype == REG_EXPAND_SZ) && dlen >= 2 {
            let name = std::ffi::OsString::from_wide(&name_buf[..nlen as usize])
                .to_string_lossy()
                .into_owned();
            let u16s: Vec<u16> = data_buf[..dlen as usize]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&v| v != 0)
                .collect();
            let raw = std::ffi::OsString::from_wide(&u16s).to_string_lossy().into_owned();
            let val = if vtype == REG_EXPAND_SZ {
                expand_env_vars(&raw)
            } else {
                raw
            };
            out.push((name, val.trim().to_string()));
        }
        idx += 1;
        if idx > 1024 {
            break;
        }
    }
    out
}

fn expand_env_vars(input: &str) -> String {
    let mut result = input.to_string();
    for var in [
        "SystemRoot",
        "WINDIR",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramData",
        "USERPROFILE",
    ] {
        if let Ok(val) = std::env::var(var) {
            let pat = format!("%{var}%");
            let lower_res = result.to_lowercase();
            let lower_pat = pat.to_lowercase();
            if let Some(pos) = lower_res.find(&lower_pat) {
                let mut next = String::with_capacity(result.len() + val.len());
                next.push_str(&result[..pos]);
                next.push_str(&val);
                next.push_str(&result[pos + pat.len()..]);
                result = next;
            }
        }
    }
    result
}

fn extract_exe_path(cmd: &str) -> Option<String> {
    let s = expand_env_vars(cmd.trim());
    if s.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = s.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").trim().to_string()
    } else {
        let lower = s.to_lowercase();
        if let Some(pos) = lower.find(".exe") {
            s[..pos + 4].trim().to_string()
        } else {
            s.split_whitespace().next().unwrap_or("").trim().to_string()
        }
    };
    let clean = candidate.split(',').next().unwrap_or("").trim().trim_matches('"');
    if clean.len() >= 4 && clean.as_bytes()[1] == b':' {
        Some(clean.replace('/', "\\"))
    } else {
        None
    }
}

fn is_generic_install_root(p: &Path) -> bool {
    let lower = path_string(p).trim_end_matches('\\').to_lowercase();
    if lower.len() <= 3 {
        return true;
    }
    matches!(
        lower.as_str(),
        "c:\\windows"
            | "c:\\windows\\system32"
            | "c:\\windows\\syswow64"
            | "c:\\program files"
            | "c:\\program files (x86)"
            | "c:\\programdata"
            | "c:\\users"
    ) || lower.ends_with("\\appdata\\local")
        || lower.ends_with("\\appdata\\roaming")
        || lower.ends_with("\\appdata\\local\\programs")
}

fn normalize_token(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

fn is_ignored_appdata_dir(lower: &str) -> bool {
    matches!(
        lower,
        "microsoft"
            | "windows"
            | "temp"
            | "packages"
            | "programs"
            | "d3dscache"
            | "crashdumps"
            | "elevateddiagnostics"
            | "connecteddevicesplatform"
            | "comms"
            | "publishers"
            | "package cache"
            | "common files"
            | "windowsapps"
            | "assembly"
            | "cache"
            | "logs"
            | "tmp"
            | "pip"
            | "npm-cache"
            | "history"
            | "identities"
            | "speech"
            | "squirreltemp"
            | "peerdistrepub"
            | "cef"
            | "iconcache.db"
    )
}

#[derive(Clone, Debug)]
pub struct SoftwareRecord {
    pub asset_id: String,
    pub identity_key: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub install_source: String,
    pub install_dir: Option<String>,
    pub package_family: Option<String>,
    pub uninstall_key: String,
    pub estimated_bytes: i64,
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FootprintDraft {
    pub asset_id: Option<String>,
    pub footprint_type: String,
    pub role: String,
    pub locator: String,
    pub name: String,
    pub bytes: i64,
    pub file_count: i64,
    pub mtime: i64,
    pub regenerability: String,
    pub confidence: String,
    pub needs_review: bool,
    pub evidence: String,
}

#[derive(Clone, Debug)]
pub struct LeftoverDraft {
    pub asset_id: String,
    pub name: String,
    pub path: String,
    pub bytes: i64,
    pub file_count: i64,
    pub mtime: i64,
    pub evidence: String,
}

fn tally_bounded(dir: &Path, max_entries: usize, max_depth: u32) -> (i64, i64, i64) {
    let mut bytes = 0i64;
    let mut files = 0i64;
    let mut latest = 0i64;
    let mut seen = 0usize;
    let mut stack = vec![(dir.to_path_buf(), 0u32)];

    while let Some((cur, depth)) = stack.pop() {
        if seen >= max_entries || depth > max_depth {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            seen += 1;
            if seen > max_entries {
                break;
            }
            let p = entry.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
                continue;
            }
            latest = latest.max(modified(&m));
            if m.is_dir() {
                if depth + 1 <= max_depth {
                    stack.push((p, depth + 1));
                }
            } else {
                files += 1;
                bytes += m.len() as i64;
            }
        }
    }
    (bytes, files, latest)
}

pub fn collect_uninstall_registry() -> Vec<SoftwareRecord> {
    let trees = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_64KEY,
            "uninstall_hklm64",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_32KEY,
            "uninstall_hklm32",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_64KEY,
            "uninstall_hkcu",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_32KEY,
            "uninstall_hkcu32",
        ),
    ];

    let mut seen_ident: HashSet<String> = HashSet::new();
    let mut out = Vec::new();

    for (hive, subkey, wow, source) in trees {
        let Some(root_k) = open_reg_readonly(hive, subkey, wow) else {
            continue;
        };
        for child in enum_subkeys(root_k.0) {
            let full_sub = format!("{subkey}\\{child}");
            let Some(ck) = open_reg_readonly(hive, &full_sub, wow) else {
                continue;
            };
            if read_reg_dword(ck.0, "SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            if let Some(rt) = read_reg_string(ck.0, "ReleaseType") {
                let rtl = rt.to_lowercase();
                if rtl.contains("update") || rtl.contains("hotfix") {
                    continue;
                }
            }
            let Some(name) = read_reg_string(ck.0, "DisplayName") else {
                continue;
            };
            let publisher = read_reg_string(ck.0, "Publisher").unwrap_or_default();
            let version = read_reg_string(ck.0, "DisplayVersion").unwrap_or_default();
            let est_kb = read_reg_dword(ck.0, "EstimatedSize").unwrap_or(0) as i64;
            let raw_loc = read_reg_string(ck.0, "InstallLocation");
            let raw_icon = read_reg_string(ck.0, "DisplayIcon");
            let raw_uninst = read_reg_string(ck.0, "UninstallString");

            let mut install_dir = None;
            let mut evidence = vec![format!("Uninstall 注册表 ({source}): {child}")];
            if let Some(loc) = raw_loc {
                let cleaned = expand_env_vars(loc.trim().trim_matches('"'));
                let p = PathBuf::from(&cleaned);
                if p.is_dir() && !is_generic_install_root(&p) {
                    install_dir = Some(path_string(&p));
                    evidence.push(format!("InstallLocation: {cleaned}"));
                }
            }
            if install_dir.is_none() {
                for cand_cmd in [raw_icon.as_deref(), raw_uninst.as_deref()].into_iter().flatten() {
                    if let Some(exe) = extract_exe_path(cand_cmd) {
                        if let Some(parent) = Path::new(&exe).parent() {
                            if parent.is_dir() && !is_generic_install_root(parent) {
                                install_dir = Some(path_string(parent));
                                evidence.push(format!("可执行路径推断安装目录: {}", parent.display()));
                                break;
                            }
                        }
                    }
                }
            }

            let ident = format!(
                "uninstall:{}::{}",
                normalize_token(&publisher),
                normalize_token(&name)
            );
            if !seen_ident.insert(ident.clone()) {
                continue;
            }
            let hex = blake3::hash(ident.as_bytes()).to_hex();
            out.push(SoftwareRecord {
                asset_id: format!("sw:{}", &hex[..16]),
                identity_key: ident,
                name,
                publisher,
                version,
                install_source: source.into(),
                install_dir,
                package_family: None,
                uninstall_key: format!("{source}\\{child}"),
                estimated_bytes: est_kb * 1024,
                evidence,
            });
        }
    }
    out
}

fn collect_msix_packages() -> Vec<SoftwareRecord> {
    let script = "Get-AppxPackage | Where-Object { -not $_.IsFramework -and $_.InstallLocation } | Select-Object Name,PackageFamilyName,Publisher,Version,InstallLocation | ConvertTo-Json -Compress";
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x0800_0000)
        .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let parsed: Value = match serde_json::from_str(text.trim()) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let arr = match parsed {
        Value::Array(a) => a,
        Value::Object(_) => vec![parsed],
        _ => return Vec::new(),
    };
    let mut list = Vec::new();
    for item in arr {
        let Some(name) = item["Name"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            continue;
        };
        if name.starts_with("Microsoft.Windows.")
            || name.starts_with("Microsoft.UI.")
            || name.starts_with("Microsoft.VCLibs")
            || name.starts_with("Microsoft.NET.")
        {
            continue;
        }
        let family = item["PackageFamilyName"].as_str().map(|s| s.to_string());
        let publisher = item["Publisher"].as_str().unwrap_or("").to_string();
        let version = item["Version"].as_str().unwrap_or("").to_string();
        let loc = item["InstallLocation"].as_str().map(|s| s.to_string());
        let ident = format!(
            "msix:{}",
            family.as_deref().unwrap_or(&name).to_lowercase()
        );
        let hex = blake3::hash(ident.as_bytes()).to_hex();
        list.push(SoftwareRecord {
            asset_id: format!("sw:{}", &hex[..16]),
            identity_key: ident,
            name,
            publisher,
            version,
            install_source: "msix".into(),
            install_dir: loc,
            package_family: family.clone(),
            uninstall_key: family.unwrap_or_default(),
            estimated_bytes: 0,
            evidence: vec!["MSIX/AppX 已安装包 (Get-AppxPackage 只读查询)".into()],
        });
    }
    list
}

pub fn collect_running_processes() -> Vec<(u32, String, String)> {
    let mut out = Vec::new();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE || snap == 0 {
        return out;
    }
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snap, &mut entry) };
    let mut path_buf = vec![0u16; 1024];

    while ok != 0 {
        let pid = entry.th32_process_id;
        let name_end = entry
            .sz_exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.sz_exe_file.len());
        let proc_name = std::ffi::OsString::from_wide(&entry.sz_exe_file[..name_end])
            .to_string_lossy()
            .into_owned();
        if pid > 4 {
            let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if h != 0 {
                let mut len = path_buf.len() as u32;
                let qok = unsafe { QueryFullProcessImageNameW(h, 0, path_buf.as_mut_ptr(), &mut len) };
                unsafe {
                    CloseHandle(h);
                }
                if qok != 0 && len > 0 {
                    let exe = std::ffi::OsString::from_wide(&path_buf[..len as usize])
                        .to_string_lossy()
                        .into_owned();
                    out.push((pid, proc_name, exe));
                }
            }
        }
        ok = unsafe { Process32NextW(snap, &mut entry) };
    }
    unsafe {
        CloseHandle(snap);
    }
    out
}

fn collect_startup_items() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let run_keys = [
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", KEY_WOW64_32KEY),
    ];
    for (hive, sub, wow) in run_keys {
        if let Some(k) = open_reg_readonly(hive, sub, wow) {
            for (vname, cmd) in enum_reg_string_values(k.0) {
                if let Some(exe) = extract_exe_path(&cmd) {
                    out.push((vname, cmd, exe));
                }
            }
        }
    }
    let startup_dirs = [
        std::env::var("APPDATA")
            .ok()
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")),
        std::env::var("ProgramData")
            .ok()
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")),
    ];
    for dir in startup_dirs.into_iter().flatten() {
        if let Ok(rd) = fs::read_dir(&dir) {
            use qixu_win_core::shortcut::{ShortcutResolver, WindowsComShortcutResolver};
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
                    if let Ok(res) = WindowsComShortcutResolver.resolve(&p) {
                        if !res.target_path.as_os_str().is_empty() {
                            let n = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                            out.push((n, path_string(&p), res.target_path.to_string_lossy().into_owned()));
                        }
                    }
                }
            }
        }
    }
    out
}

fn collect_windows_services() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let sub = r"SYSTEM\CurrentControlSet\Services";
    let Some(root_k) = open_reg_readonly(HKEY_LOCAL_MACHINE, sub, KEY_WOW64_64KEY) else {
        return out;
    };
    for svc in enum_subkeys(root_k.0) {
        let full = format!("{sub}\\{svc}");
        let Some(ck) = open_reg_readonly(HKEY_LOCAL_MACHINE, &full, KEY_WOW64_64KEY) else {
            continue;
        };
        let Some(img) = read_reg_string(ck.0, "ImagePath") else {
            continue;
        };
        let lower_img = img.to_lowercase();
        if lower_img.contains("\\system32\\")
            || lower_img.contains("\\syswow64\\")
            || lower_img.starts_with("system32\\")
            || lower_img.starts_with("\\systemroot\\")
            || lower_img.ends_with(".sys")
        {
            continue;
        }
        if let Some(exe) = extract_exe_path(&img) {
            let disp = read_reg_string(ck.0, "DisplayName").unwrap_or_else(|| svc.clone());
            out.push((svc, disp, exe));
        }
    }
    out
}

fn collect_shortcuts() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let roots: Vec<PathBuf> = [
        std::env::var("APPDATA")
            .ok()
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var("ProgramData")
            .ok()
            .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs")),
        dirs::desktop_dir(),
    ]
    .into_iter()
    .flatten()
    .filter(|p| p.is_dir())
    .collect();

    use qixu_win_core::shortcut::{ShortcutResolver, WindowsComShortcutResolver};
    let mut stack: Vec<(PathBuf, u32)> = roots.into_iter().map(|p| (p, 0)).collect();
    while let Some((cur, depth)) = stack.pop() {
        if out.len() >= 400 || depth > 3 {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            if out.len() >= 400 {
                break;
            }
            let p = entry.path();
            if p.is_dir() {
                if depth < 3 {
                    stack.push((p, depth + 1));
                }
            } else if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
                if let Ok(res) = WindowsComShortcutResolver.resolve(&p) {
                    if !res.target_path.as_os_str().is_empty() {
                        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                        out.push((name, path_string(&p), res.target_path.to_string_lossy().into_owned()));
                    }
                }
            }
        }
    }
    out
}

fn classify_data_subdir(lower: &str) -> (&'static str, &'static str) {
    if matches!(
        lower,
        "cache"
            | "caches"
            | "code cache"
            | "gpucache"
            | "shadercache"
            | "blob_storage"
            | "service worker"
            | "dawnwebgpucache"
            | "dawngraphitecache"
            | "cacheddata"
            | "cachedextensionvsixs"
    ) {
        ("cache", "high")
    } else if matches!(lower, "logs" | "log" | "crashdumps" | "crashes" | "crashpad") {
        ("logs", "high")
    } else if matches!(lower, "config" | "settings" | "preferences" | "user") {
        ("config", "none")
    } else {
        ("user_data", "none")
    }
}

/// Pure, testable footprint & leftover correlation across AppData / ProgramData directories.
pub fn correlate_appdata_roots(
    software: &[SoftwareRecord],
    active_paths: &[String],
    data_roots: &[(&str, PathBuf)],
    now_ts: i64,
) -> (Vec<FootprintDraft>, Vec<LeftoverDraft>) {
    let mut footprints = Vec::new();
    let mut leftovers = Vec::new();

    struct SwMatchKey {
        idx: usize,
        name_tok: String,
        pub_tok: String,
        install_lower: Option<String>,
    }
    let keys: Vec<SwMatchKey> = software
        .iter()
        .enumerate()
        .map(|(idx, s)| SwMatchKey {
            idx,
            name_tok: normalize_token(&s.name),
            pub_tok: normalize_token(&s.publisher),
            install_lower: s.install_dir.as_ref().map(|d| d.to_lowercase()),
        })
        .collect();

    let active_lower: Vec<String> = active_paths.iter().map(|s| s.to_lowercase()).collect();
    let stale_90d = now_ts - 90 * 86_400 * 1_000_000_000i64;
    let stale_30d = now_ts - 30 * 86_400 * 1_000_000_000i64;

    for (root_label, root_dir) in data_roots {
        let Ok(rd) = fs::read_dir(root_dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            let lower = dir_name.to_lowercase();
            if is_ignored_appdata_dir(&lower) {
                continue;
            }
            let dir_tok = normalize_token(&dir_name);
            if dir_tok.len() < 3 {
                continue;
            }
            let lp = path_string(&p).to_lowercase();

            // 1. High-confidence exact path match against install_dir
            let mut matched: Option<(usize, &'static str, bool, String)> = None;
            for k in &keys {
                if let Some(inst) = &k.install_lower {
                    if lp == *inst || lp.starts_with(&format!("{inst}\\")) {
                        matched = Some((
                            k.idx,
                            "high",
                            false,
                            format!("{root_label} 目录与已登记安装目录一致"),
                        ));
                        break;
                    }
                }
            }

            // 2. Medium-confidence exact DisplayName token match (len >= 5)
            if matched.is_none() {
                for k in &keys {
                    if !k.name_tok.is_empty() && k.name_tok == dir_tok && dir_tok.len() >= 5 {
                        matched = Some((
                            k.idx,
                            "medium",
                            false,
                            format!("{root_label} 目录名与已安装软件「{}」精确匹配", software[k.idx].name),
                        ));
                        break;
                    }
                }
            }

            // 3. Medium-confidence 2-level Publisher\Product match
            if matched.is_none() {
                let mut found_nested = false;
                for k in &keys {
                    if !k.pub_tok.is_empty() && k.pub_tok.len() >= 4 && k.pub_tok == dir_tok {
                        if let Ok(sub_rd) = fs::read_dir(&p) {
                            for sub in sub_rd.flatten() {
                                let sp = sub.path();
                                if !sp.is_dir() {
                                    continue;
                                }
                                let sub_name = sub.file_name().to_string_lossy().into_owned();
                                let sub_tok = normalize_token(&sub_name);
                                if sub_tok.len() >= 4
                                    && (k.name_tok == sub_tok || k.name_tok.contains(&sub_tok))
                                {
                                    let (b, f, mt) = tally_bounded(&sp, 4000, 4);
                                    footprints.push(FootprintDraft {
                                        asset_id: Some(software[k.idx].asset_id.clone()),
                                        footprint_type: "filesystem".into(),
                                        role: "user_data".into(),
                                        locator: path_string(&sp),
                                        name: format!("{dir_name}\\{sub_name}"),
                                        bytes: b,
                                        file_count: f,
                                        mtime: mt.max(modified(&m)),
                                        regenerability: "none".into(),
                                        confidence: "medium".into(),
                                        needs_review: false,
                                        evidence: format!(
                                            "{root_label} 二级目录 ({dir_name}\\{sub_name}) 同时匹配发布商与产品名"
                                        ),
                                    });
                                    found_nested = true;
                                }
                            }
                        }
                        if found_nested {
                            break;
                        }
                    }
                }
                if found_nested {
                    continue;
                }
            }

            // 4. Low-confidence heuristic prefix match -> needs_review = true
            if matched.is_none() && dir_tok.len() >= 5 {
                for k in &keys {
                    if k.name_tok.starts_with(&dir_tok)
                        || (dir_tok.starts_with(&k.name_tok) && k.name_tok.len() >= 5)
                    {
                        matched = Some((
                            k.idx,
                            "low",
                            true,
                            format!(
                                "{root_label} 目录名与「{}」近似匹配（启发式推测，待人工确认）",
                                software[k.idx].name
                            ),
                        ));
                        break;
                    }
                }
            }

            if let Some((sw_idx, conf, needs_review, ev)) = matched {
                let sw_id = software[sw_idx].asset_id.clone();
                let mut sub_captured = false;
                if let Ok(sub_rd) = fs::read_dir(&p) {
                    for sub in sub_rd.flatten() {
                        let sp = sub.path();
                        if !sp.is_dir() {
                            continue;
                        }
                        let sname = sub.file_name().to_string_lossy().into_owned();
                        let slow = sname.to_lowercase();
                        let (role, regen) = classify_data_subdir(&slow);
                        if role != "user_data" {
                            let (b, f, mt) = tally_bounded(&sp, 3500, 3);
                            if b > 0 {
                                footprints.push(FootprintDraft {
                                    asset_id: Some(sw_id.clone()),
                                    footprint_type: "filesystem".into(),
                                    role: role.into(),
                                    locator: path_string(&sp),
                                    name: format!("{dir_name}\\{sname}"),
                                    bytes: b,
                                    file_count: f,
                                    mtime: mt,
                                    regenerability: regen.into(),
                                    confidence: conf.into(),
                                    needs_review,
                                    evidence: format!("{ev} · 子目录语义归类为 {role}"),
                                });
                                sub_captured = true;
                            }
                        }
                    }
                }
                let (b, f, mt) = tally_bounded(&p, 5000, 4);
                let final_role = if *root_label == "AppData\\Roaming" {
                    "config"
                } else {
                    "user_data"
                };
                if !sub_captured || b > 0 {
                    footprints.push(FootprintDraft {
                        asset_id: Some(sw_id),
                        footprint_type: "filesystem".into(),
                        role: final_role.into(),
                        locator: path_string(&p),
                        name: dir_name,
                        bytes: b,
                        file_count: f,
                        mtime: mt.max(modified(&m)),
                        regenerability: "none".into(),
                        confidence: conf.into(),
                        needs_review,
                        evidence: ev,
                    });
                }
            } else {
                // Multi-signal check for uninstalled leftover candidate
                let referenced_by_live = active_lower
                    .iter()
                    .any(|ap| ap == &lp || ap.starts_with(&format!("{lp}\\")));
                if referenced_by_live {
                    continue;
                }
                let (b, f, mt) = tally_bounded(&p, 3000, 3);
                let latest = mt.max(modified(&m));
                let is_old = latest > 0 && latest <= stale_90d;
                let is_heavy_stale = b >= 512 * 1024 && latest > 0 && latest <= stale_30d;
                if is_old || is_heavy_stale {
                    let days_ago = if now_ts > latest {
                        (now_ts - latest) / (86_400 * 1_000_000_000i64)
                    } else {
                        0
                    };
                    let ident = format!("leftover:{}", lp);
                    let hex = blake3::hash(ident.as_bytes()).to_hex();
                    leftovers.push(LeftoverDraft {
                        asset_id: format!("sw:leftover:{}", &hex[..14]),
                        name: dir_name,
                        path: path_string(&p),
                        bytes: b,
                        file_count: f,
                        mtime: latest,
                        evidence: format!(
                            "位于 {root_label}，未匹配 Uninstall/MSIX 登记软件，无关联进程/服务/启动项/快捷方式，且最近 {days_ago} 天无写入（低置信度线索，不可直接认定为垃圾）"
                        ),
                    });
                }
            }
        }
    }

    (footprints, leftovers)
}

pub fn scan_software(e: &Engine) -> Result<Value> {
    let now_ts = now();
    let mut software = collect_uninstall_registry();
    let msix = collect_msix_packages();
    let mut existing_ids: HashSet<String> = software.iter().map(|s| s.asset_id.clone()).collect();
    for m in msix {
        if existing_ids.insert(m.asset_id.clone()) {
            software.push(m);
        }
    }

    let procs = collect_running_processes();
    let startups = collect_startup_items();
    let services = collect_windows_services();
    let shortcuts = collect_shortcuts();

    let mut active_paths: Vec<String> = Vec::new();
    for (_, _, exe) in &procs {
        active_paths.push(exe.clone());
    }
    for (_, _, exe) in &startups {
        active_paths.push(exe.clone());
    }
    for (_, _, exe) in &services {
        active_paths.push(exe.clone());
    }
    for (_, _, exe) in &shortcuts {
        active_paths.push(exe.clone());
    }

    let mut all_footprints: Vec<FootprintDraft> = Vec::new();
    let mut sw_runtime_counts: HashMap<String, (i64, i64, i64, i64)> = HashMap::new();

    let install_index: Vec<(usize, String)> = software
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.install_dir.as_ref().map(|d| (i, d.to_lowercase())))
        .collect();

    let match_by_exe = |exe: &str| -> Option<usize> {
        let le = exe.to_lowercase();
        install_index
            .iter()
            .filter(|(_, d)| le.starts_with(&format!("{d}\\")) || le == *d)
            .max_by_key(|(_, d)| d.len())
            .map(|(i, _)| *i)
    };

    let local_appdata = std::env::var("LOCALAPPDATA").ok().map(PathBuf::from);
    for s in &software {
        if let Some(inst) = &s.install_dir {
            let p = Path::new(inst);
            let (bytes, files, mtime) = if p.is_dir() {
                let (b, f, mt) = tally_bounded(p, 4000, 3);
                (if b > 0 { b } else { s.estimated_bytes }, f, mt)
            } else {
                (s.estimated_bytes, 0, 0)
            };
            all_footprints.push(FootprintDraft {
                asset_id: Some(s.asset_id.clone()),
                footprint_type: "filesystem".into(),
                role: "install_dir".into(),
                locator: inst.clone(),
                name: Path::new(inst)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                bytes,
                file_count: files,
                mtime,
                regenerability: "none".into(),
                confidence: "high".into(),
                needs_review: false,
                evidence: s.evidence.join("；"),
            });
        }
        if let (Some(fam), Some(la)) = (&s.package_family, &local_appdata) {
            let pkg_root = la.join("Packages").join(fam);
            if pkg_root.is_dir() {
                for (sub, role, regen) in [
                    ("LocalState", "user_data", "none"),
                    ("LocalCache", "cache", "high"),
                    ("RoamingState", "config", "none"),
                ] {
                    let sp = pkg_root.join(sub);
                    if sp.is_dir() {
                        let (b, f, mt) = tally_bounded(&sp, 3000, 3);
                        all_footprints.push(FootprintDraft {
                            asset_id: Some(s.asset_id.clone()),
                            footprint_type: "filesystem".into(),
                            role: role.into(),
                            locator: path_string(&sp),
                            name: format!("{fam}\\{sub}"),
                            bytes: b,
                            file_count: f,
                            mtime: mt,
                            regenerability: regen.into(),
                            confidence: "high".into(),
                            needs_review: false,
                            evidence: format!("MSIX 标准包目录 ({fam})"),
                        });
                    }
                }
            }
        }
    }

    for (pid, pname, exe) in &procs {
        if let Some(idx) = match_by_exe(exe) {
            let aid = software[idx].asset_id.clone();
            sw_runtime_counts.entry(aid.clone()).or_default().0 += 1;
            all_footprints.push(FootprintDraft {
                asset_id: Some(aid),
                footprint_type: "process".into(),
                role: "runtime".into(),
                locator: format!("{exe}#pid={pid}"),
                name: format!("{pname} (PID {pid})"),
                bytes: 0,
                file_count: 0,
                mtime: now_ts,
                regenerability: "none".into(),
                confidence: "high".into(),
                needs_review: false,
                evidence: "运行中进程映像路径位于软件安装目录".into(),
            });
        }
    }
    for (sname, _cmd, exe) in &startups {
        if let Some(idx) = match_by_exe(exe) {
            let aid = software[idx].asset_id.clone();
            sw_runtime_counts.entry(aid.clone()).or_default().1 += 1;
            all_footprints.push(FootprintDraft {
                asset_id: Some(aid),
                footprint_type: "startup".into(),
                role: "runtime".into(),
                locator: format!("{sname} -> {exe}"),
                name: sname.clone(),
                bytes: 0,
                file_count: 0,
                mtime: now_ts,
                regenerability: "none".into(),
                confidence: "high".into(),
                needs_review: false,
                evidence: "自启动项可执行路径位于软件安装目录".into(),
            });
        }
    }
    for (svc_key, disp, exe) in &services {
        if let Some(idx) = match_by_exe(exe) {
            let aid = software[idx].asset_id.clone();
            sw_runtime_counts.entry(aid.clone()).or_default().2 += 1;
            all_footprints.push(FootprintDraft {
                asset_id: Some(aid),
                footprint_type: "service".into(),
                role: "runtime".into(),
                locator: format!("{svc_key} -> {exe}"),
                name: disp.clone(),
                bytes: 0,
                file_count: 0,
                mtime: now_ts,
                regenerability: "none".into(),
                confidence: "high".into(),
                needs_review: false,
                evidence: "Windows 服务 ImagePath 位于软件安装目录".into(),
            });
        }
    }
    for (name, lnk_path, target) in &shortcuts {
        if let Some(idx) = match_by_exe(target) {
            let aid = software[idx].asset_id.clone();
            sw_runtime_counts.entry(aid.clone()).or_default().3 += 1;
            all_footprints.push(FootprintDraft {
                asset_id: Some(aid),
                footprint_type: "shortcut".into(),
                role: "runtime".into(),
                locator: lnk_path.clone(),
                name: name.clone(),
                bytes: 0,
                file_count: 0,
                mtime: now_ts,
                regenerability: "none".into(),
                confidence: "high".into(),
                needs_review: false,
                evidence: format!("快捷方式指向 {target}"),
            });
        }
    }

    let mut data_roots = Vec::new();
    if let Some(la) = local_appdata {
        if la.is_dir() {
            data_roots.push(("AppData\\Local", la));
        }
    }
    if let Ok(roam) = std::env::var("APPDATA") {
        let p = PathBuf::from(roam);
        if p.is_dir() {
            data_roots.push(("AppData\\Roaming", p));
        }
    }
    if let Ok(pd) = std::env::var("ProgramData") {
        let p = PathBuf::from(pd);
        if p.is_dir() {
            data_roots.push(("ProgramData", p));
        }
    }
    let (data_fps, leftovers) = correlate_appdata_roots(&software, &active_paths, &data_roots, now_ts);
    all_footprints.extend(data_fps);

    let mut sw_totals: HashMap<String, (i64, i64)> = HashMap::new();
    for fp in &all_footprints {
        if let Some(aid) = &fp.asset_id {
            let entry = sw_totals.entry(aid.clone()).or_default();
            entry.0 += fp.bytes;
            if fp.regenerability == "high" {
                entry.1 += fp.bytes;
            }
        }
    }

    let db = connect(e)?;
    db.execute_batch("BEGIN IMMEDIATE")?;
    let res = (|| -> Result<()> {
        db.execute("DELETE FROM asset_footprints WHERE asset_id LIKE 'sw:%'", [])?;
        db.execute("DELETE FROM assets WHERE kind='software'", [])?;

        {
            let mut ins_a = db.prepare_cached(
                "INSERT OR REPLACE INTO assets(
                    id, kind, identity_key, identity_confidence, name, primary_path,
                    publisher, version, install_source, status, confidence, evidence,
                    total_bytes, reclaimable_bytes, first_seen_at, last_seen_at,
                    previous_paths, metadata_json
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for s in &software {
                let (tot, rec) = sw_totals
                    .get(&s.asset_id)
                    .copied()
                    .unwrap_or((s.estimated_bytes, 0));
                let (rp, st, sv, sc) = sw_runtime_counts.get(&s.asset_id).copied().unwrap_or((0, 0, 0, 0));
                let meta = json!({
                    "uninstall_key": s.uninstall_key,
                    "package_family": s.package_family,
                    "running_processes": rp,
                    "startups": st,
                    "services": sv,
                    "shortcuts": sc
                })
                .to_string();
                ins_a.execute(params![
                    s.asset_id,
                    "software",
                    s.identity_key,
                    "high",
                    s.name,
                    s.install_dir,
                    s.publisher,
                    s.version,
                    s.install_source,
                    "active",
                    "high",
                    serde_json::to_string(&s.evidence)?,
                    tot.max(s.estimated_bytes),
                    rec,
                    now_ts,
                    now_ts,
                    "[]",
                    meta
                ])?;
            }
            for l in &leftovers {
                ins_a.execute(params![
                    l.asset_id,
                    "software",
                    format!("leftover:{}", l.path.to_lowercase()),
                    "low",
                    l.name,
                    l.path,
                    "",
                    "",
                    "leftover_heuristic",
                    "uninstalled_leftover",
                    "low",
                    serde_json::to_string(&vec![l.evidence.clone()])?,
                    l.bytes,
                    0i64,
                    now_ts,
                    now_ts,
                    "[]",
                    json!({"file_count": l.file_count, "mtime": l.mtime}).to_string()
                ])?;
            }
        }

        {
            let mut ins_fp = db.prepare_cached(
                "INSERT OR REPLACE INTO asset_footprints(
                    asset_id, footprint_type, role, locator, name, bytes, file_count,
                    mtime, regenerability, confidence, needs_review, evidence, scan_status, last_seen_at
                ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for fp in &all_footprints {
                ins_fp.execute(params![
                    fp.asset_id,
                    fp.footprint_type,
                    fp.role,
                    fp.locator,
                    fp.name,
                    fp.bytes,
                    fp.file_count,
                    fp.mtime,
                    fp.regenerability,
                    fp.confidence,
                    fp.needs_review as i64,
                    fp.evidence,
                    "active",
                    now_ts
                ])?;
            }
            for l in &leftovers {
                ins_fp.execute(params![
                    l.asset_id,
                    "filesystem",
                    "leftover",
                    l.path,
                    l.name,
                    l.bytes,
                    l.file_count,
                    l.mtime,
                    "uncertain",
                    "low",
                    1i64,
                    l.evidence,
                    "active",
                    now_ts
                ])?;
            }
        }

        assets_db::sync_all_projects_to_graph(&db, now_ts)?;

        let sw_total: i64 = sw_totals.values().map(|v| v.0).sum();
        let sw_rec: i64 = sw_totals.values().map(|v| v.1).sum();
        let mut bd = std::collections::BTreeMap::new();
        for s in software.iter().take(25) {
            let (t, _) = sw_totals.get(&s.asset_id).copied().unwrap_or((s.estimated_bytes, 0));
            if t > 0 {
                bd.insert(s.name.clone(), t);
            }
        }
        db.execute(
            "INSERT INTO asset_snapshots(captured_at, scope, total_bytes, file_count, project_count, software_count, reclaimable_bytes, duplicate_bytes, breakdown_json)
             VALUES (?,'system:software',?,0,0,?,?,0,?)",
            params![
                now_ts,
                sw_total,
                software.len() as i64,
                sw_rec,
                serde_json::to_string(&bd)?
            ],
        )?;
        Ok(())
    })();

    if let Err(err) = res {
        let _ = db.execute_batch("ROLLBACK");
        return Err(err);
    }
    db.execute_batch("COMMIT")?;

    software_overview(e)
}

pub fn software_overview(e: &Engine) -> Result<Value> {
    let c = connect(e)?;
    let mut installed = Vec::new();
    let mut leftovers = Vec::new();

    let mut msix_count = 0i64;
    let mut active_proc_count = 0i64;
    let mut startup_count = 0i64;
    let mut service_count = 0i64;

    let mut stmt = c.prepare(
        "SELECT id, identity_key, name, primary_path, publisher, version, install_source,
                status, confidence, evidence, total_bytes, reclaimable_bytes, last_seen_at, metadata_json
         FROM assets WHERE kind='software'
         ORDER BY total_bytes DESC, name",
    )?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, i64>(10)?,
            r.get::<_, i64>(11)?,
            r.get::<_, i64>(12)?,
            r.get::<_, String>(13)?,
        ))
    })? {
        let (id, ident, name, path, pub_s, ver, src, status, conf, ev_raw, total, rec, seen, meta_raw) = row?;
        let ev: Vec<String> = serde_json::from_str(&ev_raw).unwrap_or_default();
        let meta: Value = serde_json::from_str(&meta_raw).unwrap_or(json!({}));

        if status == "uninstalled_leftover" {
            leftovers.push(json!({
                "id": id,
                "name": name,
                "path": path,
                "bytes": total,
                "file_count": meta["file_count"].as_i64().unwrap_or(0),
                "mtime": meta["mtime"].as_i64().unwrap_or(0),
                "confidence": conf,
                "evidence": ev.join("；")
            }));
        } else {
            if src == "msix" {
                msix_count += 1;
            }
            let rp = meta["running_processes"].as_i64().unwrap_or(0);
            let st = meta["startups"].as_i64().unwrap_or(0);
            let sv = meta["services"].as_i64().unwrap_or(0);
            let sc = meta["shortcuts"].as_i64().unwrap_or(0);
            if rp > 0 { active_proc_count += 1; }
            if st > 0 { startup_count += 1; }
            if sv > 0 { service_count += 1; }
            installed.push(json!({
                "id": id,
                "identity_key": ident,
                "name": name,
                "install_dir": path,
                "publisher": pub_s,
                "version": ver,
                "install_source": src,
                "status": status,
                "confidence": conf,
                "evidence": ev,
                "total_bytes": total,
                "reclaimable_bytes": rec,
                "last_seen_at": seen,
                "running_processes": rp,
                "startups": st,
                "services": sv,
                "shortcuts": sc
            }));
        }
    }

    let role_sum = |role: &str| -> Result<i64> {
        Ok(c.query_row(
            "SELECT coalesce(sum(bytes),0) FROM asset_footprints WHERE asset_id LIKE 'sw:%' AND role=?",
            [role],
            |r| r.get(0),
        )?)
    };
    let last_scan: i64 = c.query_row(
        "SELECT coalesce(max(last_seen_at),0) FROM assets WHERE kind='software'",
        [],
        |r| r.get(0),
    )?;

    Ok(json!({
        "last_scan": last_scan,
        "counts": {
            "installed": installed.len(),
            "msix": msix_count,
            "with_running_process": active_proc_count,
            "with_startup": startup_count,
            "with_service": service_count,
            "leftovers": leftovers.len()
        },
        "storage": {
            "install_bytes": role_sum("install_dir")?,
            "cache_bytes": role_sum("cache")?,
            "log_bytes": role_sum("logs")?,
            "config_bytes": role_sum("config")?,
            "user_data_bytes": role_sum("user_data")?,
            "leftover_bytes": role_sum("leftover")?
        },
        "installed": installed,
        "leftovers": leftovers
    }))
}

pub fn software_detail(e: &Engine, asset_id: &str) -> Result<Value> {
    let c = connect(e)?;
    let sw = c
        .prepare(
            "SELECT id, identity_key, name, primary_path, publisher, version, install_source,
                    status, confidence, evidence, total_bytes, reclaimable_bytes, last_seen_at, metadata_json
             FROM assets WHERE id=?",
        )?
        .query_row([asset_id], |r| {
            let ev_raw: String = r.get(9)?;
            let meta_raw: String = r.get(13)?;
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "identity_key": r.get::<_, String>(1)?,
                "name": r.get::<_, String>(2)?,
                "install_dir": r.get::<_, Option<String>>(3)?,
                "publisher": r.get::<_, String>(4)?,
                "version": r.get::<_, String>(5)?,
                "install_source": r.get::<_, String>(6)?,
                "status": r.get::<_, String>(7)?,
                "confidence": r.get::<_, String>(8)?,
                "evidence": serde_json::from_str::<Vec<String>>(&ev_raw).unwrap_or_default(),
                "total_bytes": r.get::<_, i64>(10)?,
                "reclaimable_bytes": r.get::<_, i64>(11)?,
                "last_seen_at": r.get::<_, i64>(12)?,
                "metadata": serde_json::from_str::<Value>(&meta_raw).unwrap_or(json!({}))
            }))
        })
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("未找到对应的软件资产"))?;

    let footprints: Vec<Value> = c
        .prepare(
            "SELECT id, footprint_type, role, locator, name, bytes, file_count, mtime,
                    regenerability, confidence, needs_review, evidence
             FROM asset_footprints WHERE asset_id=?
             ORDER BY bytes DESC, footprint_type, name",
        )?
        .query_map([asset_id], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "footprint_type": r.get::<_, String>(1)?,
                "role": r.get::<_, String>(2)?,
                "locator": r.get::<_, String>(3)?,
                "name": r.get::<_, String>(4)?,
                "bytes": r.get::<_, i64>(5)?,
                "file_count": r.get::<_, i64>(6)?,
                "mtime": r.get::<_, i64>(7)?,
                "regenerability": r.get::<_, String>(8)?,
                "confidence": r.get::<_, String>(9)?,
                "needs_review": r.get::<_, i64>(10)? != 0,
                "evidence": r.get::<_, String>(11)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let related_projects: Vec<Value> = c
        .prepare(
            "SELECT a.id, a.name, a.primary_path, a.install_source, e.edge_type, e.evidence
             FROM asset_edges e
             JOIN assets a ON a.id = e.from_asset_id
             WHERE e.to_asset_id=? AND a.kind='project'",
        )?
        .query_map([asset_id], |r| {
            Ok(json!({
                "asset_id": r.get::<_, String>(0)?,
                "name": r.get::<_, String>(1)?,
                "path": r.get::<_, Option<String>>(2)?,
                "tech": r.get::<_, String>(3)?,
                "edge_type": r.get::<_, String>(4)?,
                "evidence": r.get::<_, String>(5)?
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(json!({
        "software": sw,
        "footprints": footprints,
        "related_projects": related_projects
    }))
}
