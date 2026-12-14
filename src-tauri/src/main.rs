#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod media;
mod scan;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{Manager, State};
use tokio::sync::Semaphore;

#[derive(Default, Serialize, Clone)]
struct Progress {
    phase: String,
    root: String,
    current: String,
    files: u64,
    folders: u64,
    bytes: u64,
    skipped: u64,
    errors: u64,
    updated: u64,
    processed: u64,
    total: u64,
    message: String,
}
struct Engine {
    db: PathBuf,
    cache: PathBuf,
    snapshot: Mutex<catalog::Snapshot>,
    progress: Mutex<Progress>,
    stop: AtomicBool,
    media: Semaphore,
}
type Shared = Arc<Engine>;
type Reply<T> = Result<T, String>;
async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}
fn stamp(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as i64
}
fn now() -> i64 {
    stamp(SystemTime::now())
}
fn modified(m: &fs::Metadata) -> i64 {
    m.modified().map(stamp).unwrap_or(0)
}
fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn local(s: &str) -> Result<PathBuf> {
    let p = Path::new(s);
    if !p.is_absolute() || s.starts_with(['\\', '/']) || s[2..].contains(':') {
        bail!("请输入本机磁盘的完整路径")
    }
    let p = dunce::canonicalize(p)?;
    if p.to_string_lossy().starts_with("\\\\") {
        bail!("暂不支持网络或设备路径")
    }
    Ok(p)
}
fn folder(s: &str) -> Result<PathBuf> {
    let p = local(s)?;
    if !p.is_dir() {
        bail!("路径不是文件夹")
    }
    Ok(p)
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    fn GetDriveTypeW(path: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(
        path: *const u16,
        available: *mut u64,
        total: *mut u64,
        free: *mut u64,
    ) -> i32;
}
#[tauri::command]
async fn places() -> Reply<Value> {
    work(|| {
        let quick = [
            ("主目录", dirs::home_dir()),
            ("桌面", dirs::desktop_dir()),
            ("下载", dirs::download_dir()),
            ("图片", dirs::picture_dir()),
            ("文档", dirs::document_dir()),
            ("视频", dirs::video_dir()),
            ("音乐", dirs::audio_dir()),
        ]
        .into_iter()
        .filter_map(|(name, path)| {
            path.filter(|p| p.is_dir())
                .map(|path| json!({"name":name,"path":path}))
        })
        .collect::<Vec<_>>();
        let mut drives = vec![];
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let path = format!("{}:\\", (65 + i) as u8 as char);
            let wide = path.encode_utf16().chain([0]).collect::<Vec<_>>();
            let (mut total, mut free) = (0, 0);
            unsafe {
                if !matches!(GetDriveTypeW(wide.as_ptr()), 2 | 3)
                    || GetDiskFreeSpaceExW(
                        wide.as_ptr(),
                        &mut free,
                        &mut total,
                        std::ptr::null_mut(),
                    ) == 0
                {
                    continue;
                }
            }
            drives.push(json!({"path":path,"total":total,"free":free}));
        }
        Ok(json!({"quick":quick,"drives":drives,"ffmpeg":media::ffmpeg().is_some()}))
    })
    .await
}
#[tauri::command]
async fn pick(window: tauri::Window) -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("选择文件夹")
        .pick_folder()
        .await
        .map(|v| path_string(v.path()))
}
// Ask Windows for an application instead of executing an unrecognized file.
fn open_with(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct OpenAsInfo {
        file: *const u16,
        class: *const u16,
        flags: u32,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHOpenWithDialog(parent: isize, info: *const OpenAsInfo) -> i32;
    }
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let info = OpenAsInfo {
        file: name.as_ptr(),
        class: std::ptr::null(),
        flags: 4,
    }; // OAIF_EXEC
    let hr = unsafe { SHOpenWithDialog(0, &info) };
    if hr < 0 && hr as u32 != 0x800704c7 {
        bail!("无法打开系统的“打开方式”窗口")
    }
    Ok(())
}
#[tauri::command]
async fn launch(path: String, reveal: bool) -> Reply<()> {
    work(move || {
        let p = local(&path)?;
        let mut cmd = std::process::Command::new("explorer.exe");
        if reveal {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(format!("/select,\"{}\"", p.display()));
        } else if !p.is_dir()
            && !matches!(
                catalog::kind(&catalog::ext(&p)),
                "image" | "video" | "audio" | "doc"
            )
        {
            return open_with(&p);
        } else {
            cmd.arg(p);
        }
        cmd.spawn()?;
        Ok(())
    })
    .await
}
#[tauri::command]
async fn name_entry(path: String, name: String, create: bool) -> Reply<String> {
    work(move || {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::MetadataExt;
        if name.trim().is_empty()
            || name.ends_with([' ', '.'])
            || name
                .chars()
                .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
        {
            bail!("名称不能包含保留字符，也不能以空格或点结尾")
        }
        let first = name.split('.').next().unwrap().trim().to_uppercase();
        if matches!(
            first.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((first.starts_with("COM") || first.starts_with("LPT"))
            && first.len() == 4
            && first.as_bytes()[3].is_ascii_digit())
        {
            bail!("这是 Windows 保留名称")
        }
        if fs::symlink_metadata(&path)?.file_attributes() & 0x400 != 0 {
            bail!("请在资源管理器中操作链接或重解析点")
        }
        let src = local(&path)?;
        let dest = if create {
            folder(&path)?.join(name)
        } else {
            src.parent()
                .ok_or_else(|| anyhow::anyhow!("不能重命名磁盘"))?
                .join(name)
        };
        if create {
            fs::create_dir(&dest)?
        } else {
            let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
            // MoveFileW never replaces an existing destination.
            if unsafe { MoveFileW(wide(&src).as_ptr(), wide(&dest).as_ptr()) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        Ok(path_string(&dest))
    })
    .await
}
#[tauri::command]
async fn browse(engine: State<'_, Shared>, query: catalog::Query) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || catalog::browse(&e, query)).await
}
#[tauri::command]
async fn report(
    engine: State<'_, Shared>,
    root: String,
    section: String,
    offset: i64,
) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || catalog::report(&e, &root, &section, offset)).await
}
#[tauri::command]
fn progress(engine: State<Shared>) -> Progress {
    engine.progress.lock().unwrap().clone()
}
#[tauri::command]
fn cancel(engine: State<Shared>) {
    engine.stop.store(true, Ordering::Relaxed)
}
#[tauri::command]
fn scan_folder(engine: State<Shared>, path: String, options: scan::Options) -> Reply<()> {
    let e = engine.inner().clone();
    let mut state = e.progress.lock().unwrap();
    if scan::active(&state.phase) {
        return Err("已有扫描正在进行".into());
    }
    e.stop.store(false, Ordering::Relaxed);
    *state = Progress {
        phase: "walk".into(),
        root: path.clone(),
        ..Default::default()
    };
    drop(state);
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scan::run(&e, &path, options)
        }));
        let mut s = e.progress.lock().unwrap();
        match result {
            Ok(Ok(())) => s.phase = "done".into(),
            Ok(Err(_)) if e.stop.load(Ordering::Relaxed) => s.phase = "cancelled".into(),
            Ok(Err(err)) => {
                s.phase = "error".into();
                s.message = err.to_string()
            }
            Err(_) => {
                s.phase = "error".into();
                s.message = "扫描中断，可重新扫描此目录".into()
            }
        }
    });
    Ok(())
}
#[tauri::command]
async fn forget(engine: State<'_, Shared>, root: String) -> Reply<()> {
    let e = engine.inner().clone();
    work(move || {
        let state = e.progress.lock().unwrap();
        if scan::active(&state.phase) {
            bail!("请等待扫描结束")
        }
        let db = catalog::connect(&e)?;
        db.execute("DELETE FROM roots WHERE path=?", [root])?;
        Ok(())
    })
    .await
}
fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let base = app.path().app_local_data_dir()?;
            let cache = base.join("thumbs");
            fs::create_dir_all(&cache)?;
            let engine = Arc::new(Engine {
                db: base.join("assets.sqlite3"),
                cache,
                snapshot: Default::default(),
                progress: Default::default(),
                stop: AtomicBool::new(false),
                media: Semaphore::new(2),
            });
            catalog::init(&engine)?;
            let thumbs = engine.cache.clone();
            std::thread::spawn(move || media::trim_cache(&thumbs));
            app.manage(engine);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            places,
            pick,
            browse,
            launch,
            name_entry,
            report,
            progress,
            cancel,
            scan_folder,
            forget,
            media::preview,
            media::dimensions,
            media::stream,
            media::storage
        ])
        .run(tauri::generate_context!())
        .expect("无法启动栖序");
}
