#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod archive;
mod compare;
mod covers;
mod assets_db;
mod catalog;
mod fileops;
mod governance;
mod integration;
mod media;
mod projects;
mod scan;
mod software;
mod space_value;
#[cfg(test)]
mod scan_tests;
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
    snapshot: [Mutex<catalog::Snapshot>; 2],
    progress: Mutex<Progress>,
    stop: AtomicBool,
    media: Semaphore,
    pending_open: Mutex<Option<Vec<String>>>,
    prefs: Mutex<integration::DesktopPrefs>,
    prefs_path: PathBuf,
    tray_enabled: AtomicBool,
    close_to_tray: AtomicBool,
    quitting: AtomicBool,
    pipe_stop: Arc<AtomicBool>,
    op_progress: Mutex<fileops::OpProgress>,
    writing: AtomicBool,
    op_stop: AtomicBool,
    op_history: Mutex<Vec<fileops::OpRecord>>,
}
type Shared = Arc<Engine>;
#[cfg(test)]
impl Engine {
    pub fn for_test(db: PathBuf, cache: PathBuf) -> Shared {
        let prefs_path = db.with_file_name("desktop-prefs.json");
        Arc::new(Engine {
            db,
            cache,
            snapshot: Default::default(),
            progress: Default::default(),
            stop: AtomicBool::new(false),
            media: Semaphore::new(2),
            pending_open: Mutex::new(None),
            prefs: Mutex::new(integration::DesktopPrefs::default()),
            prefs_path,
            tray_enabled: AtomicBool::new(false),
            close_to_tray: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            pipe_stop: Arc::new(AtomicBool::new(false)),
            op_progress: Mutex::new(Default::default()),
            writing: AtomicBool::new(false),
            op_stop: AtomicBool::new(false),
            op_history: Mutex::new(Vec::new()),
        })
    }
}
// A scan and a file mutation both publish index changes. Keep their commit windows disjoint.
struct WriteGuard(Shared);
impl Drop for WriteGuard {
    fn drop(&mut self) {
        self.0.writing.store(false, Ordering::Release);
    }
}
fn writer(e: &Shared) -> Result<WriteGuard> {
    if e.writing
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        bail!("请等待当前扫描或文件操作完成后再试")
    }
    Ok(WriteGuard(e.clone()))
}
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
    if archive::split(s).is_some()
        || !p.is_absolute()
        || s.starts_with(['\\', '/'])
        || s[2..].contains(':')
    {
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
        if reveal {
            integration::spawn_native_explorer(&[format!("/select,\"{}\"", p.display())])?;
        } else if !p.is_dir()
            && !matches!(
                catalog::kind(&catalog::ext(&p)),
                "image" | "video" | "audio" | "doc"
            )
        {
            return open_with(&p);
        } else {
            integration::spawn_native_explorer(&[path_string(&p)])?;
        }
        Ok(())
    })
    .await
}
#[tauri::command]
async fn name_entry(
    engine: State<'_, Shared>,
    path: String,
    name: String,
    create: bool,
) -> Reply<String> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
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
        let src = if create {
            folder(&path)?
        } else {
            fileops::source(&path)?
        };
        let dest = if create {
            src.join(name)
        } else {
            src.parent()
                .ok_or_else(|| anyhow::anyhow!("不能重命名磁盘"))?
                .join(name)
        };
        let removed = if create {
            fs::create_dir(&dest)?;
            fileops::record_simple_op(&e, "mkdir", &src, &dest, true);
            vec![]
        } else {
            fileops::move_local(&src, &dest)?;
            fileops::record_simple_op(&e, "rename", &src, &dest, dest.is_dir());
            vec![src]
        };
        catalog::sync_changes(&e, &removed, std::slice::from_ref(&dest))?;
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
async fn projects_overview(
    engine: State<'_, Shared>,
    root: String,
    stale_days: Option<i64>,
) -> Reply<Value> {
    let e = engine.inner().clone();
    let days = stale_days.unwrap_or(180);
    work(move || projects::overview(&e, &root, days)).await
}
#[tauri::command]
async fn project_detail(engine: State<'_, Shared>, project_id: String) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || projects::detail(&e, &project_id)).await
}
#[tauri::command]
async fn software_scan(engine: State<'_, Shared>) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || software::scan_software(&e)).await
}
#[tauri::command]
async fn software_overview(engine: State<'_, Shared>) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || software::software_overview(&e)).await
}
#[tauri::command]
async fn software_detail(engine: State<'_, Shared>, asset_id: String) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || software::software_detail(&e, &asset_id)).await
}
#[tauri::command]
async fn space_value_report(engine: State<'_, Shared>, root: String) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || space_value::space_value_report(&e, &root)).await
}
#[tauri::command]
async fn topology_graph(engine: State<'_, Shared>, root: String) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || assets_db::topology_graph(&e, &root)).await
}
#[tauri::command]
async fn governance_preview(engine: State<'_, Shared>, root: String) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || governance::preview_plan(&e, &root)).await
}
#[tauri::command]
async fn governance_save_plan(
    engine: State<'_, Shared>,
    root: String,
    title: Option<String>,
) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || governance::save_plan(&e, &root, title)).await
}
#[tauri::command]
async fn governance_execute_quarantine(
    engine: State<'_, Shared>,
    action_ids: Vec<i64>,
    confirm_token: String,
) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
        governance::execute_quarantine(&e, action_ids, &confirm_token)
    })
    .await
}
#[tauri::command]
async fn governance_restore_quarantine(
    engine: State<'_, Shared>,
    action_id: i64,
) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
        governance::restore_quarantine(&e, action_id)
    })
    .await
}
#[tauri::command]
async fn governance_history(engine: State<'_, Shared>) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || governance::history(&e)).await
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
    let guard = writer(&e).map_err(|err| err.to_string())?;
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
        let _guard = guard;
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
        let _guard = writer(&e)?;
        let state = e.progress.lock().unwrap();
        if scan::active(&state.phase) {
            bail!("请等待扫描结束")
        }
        let db = catalog::connect(&e)?;
        db.execute("DELETE FROM roots WHERE path=?", [root])?;
        assets_db::sync_all_projects_to_graph(&db, now())?;
        Ok(())
    })
    .await
}
fn main() {
    let Some(startup) = integration::prepare_startup() else {
        return;
    };
    let initial_open = startup.open_path.clone();

    tauri::Builder::default()
        .setup(move |app| {
            let base = app.path().app_local_data_dir()?;
            let cache = base.join("thumbs");
            fs::create_dir_all(&cache)?;
            let prefs_path = base.join("desktop-prefs.json");
            let prefs = integration::DesktopPrefs::load(&prefs_path);
            let tray_enabled = prefs.tray_enabled;
            let close_to_tray = prefs.close_to_tray;

            let engine = Arc::new(Engine {
                db: base.join("assets.sqlite3"),
                cache,
                snapshot: Default::default(),
                progress: Default::default(),
                stop: AtomicBool::new(false),
                media: Semaphore::new(2),
                pending_open: Mutex::new(Some(initial_open.into_iter().collect())),
                prefs: Mutex::new(prefs),
                prefs_path,
                tray_enabled: AtomicBool::new(tray_enabled),
                close_to_tray: AtomicBool::new(close_to_tray),
                quitting: AtomicBool::new(false),
                pipe_stop: Arc::new(AtomicBool::new(false)),
                op_progress: Mutex::new(Default::default()),
                writing: AtomicBool::new(false),
                op_stop: AtomicBool::new(false),
                op_history: Mutex::new(Vec::new()),
            });
            catalog::init(&engine)?;
            let thumbs = engine.cache.clone();
            std::thread::spawn(move || media::trim_cache(&thumbs));
            app.manage(engine.clone());
            integration::init_desktop_integration(app.handle(), engine, &startup)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let engine = window.state::<Shared>();
                if !engine.quitting.load(Ordering::Relaxed)
                    && engine.tray_enabled.load(Ordering::Relaxed)
                    && engine.close_to_tray.load(Ordering::Relaxed)
                {
                    api.prevent_close();
                    let _ = window.hide();
                } else if engine.writing.load(Ordering::Acquire) {
                    use tauri::Emitter;
                    api.prevent_close();
                    let _ = window.emit("qixu:busy", ());
                } else {
                    engine.pipe_stop.store(true, Ordering::Relaxed);
                    qixu_win_core::ipc::wake_pipe_server(
                        &qixu_win_core::ipc::pipe_name_for_current_user(),
                    );
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            places,
            pick,
            browse,
            launch,
            name_entry,
            report,
            projects_overview,
            project_detail,
            software_scan,
            software_overview,
            software_detail,
            space_value_report,
            topology_graph,
            governance_preview,
            governance_save_plan,
            governance_execute_quarantine,
            governance_restore_quarantine,
            governance_history,
            progress,
            cancel,
            scan_folder,
            forget,
            compare::compare_dirs,
            compare::compare_content,
            covers::folder_cover,
            covers::set_folder_cover,
            archive::extract_zip,
            archive::archive_folders,
            media::preview,
            media::dimensions,
            media::stream,
            media::storage,
            integration::startup_target,
            integration::integration_status,
            integration::integration_toggle,
            integration::integration_restore_all,
            integration::integration_export_restore,
            integration::integration_open_recovery_dir,
            fileops::check_conflicts,
            fileops::start_file_op,
            fileops::trash_items,
            fileops::open_recycle_bin,
            fileops::op_status,
            fileops::cancel_file_op,
            fileops::op_history,
            fileops::undo_op
        ])
        .run(tauri::generate_context!())
        .expect("无法启动栖序");
}
