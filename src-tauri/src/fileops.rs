use super::*;
use std::ffi::c_void;

use std::os::windows::ffi::OsStrExt;
use tauri::Emitter;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictItem {
    pub src: String,
    pub dst: String,
    pub name: String,
    pub src_bytes: i64,
    pub dst_bytes: i64,
    pub src_mtime: i64,
    pub dst_mtime: i64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpProgress {
    pub active: bool,
    pub id: String,
    pub kind: String,
    pub current: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<String>,
    pub completed_items: usize,
    pub total_items: usize,
    pub completed_bytes: u64,
    pub total_bytes: u64,
    pub status: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpEntryRecord {
    pub src: String,
    pub dst: String,
    pub is_dir: bool,
    #[serde(skip)]
    seal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpRecord {
    pub id: String,
    pub timestamp: i64,
    pub kind: String,
    pub summary: String,
    pub entries: Vec<OpEntryRecord>,
    pub status: String,
    pub reversible: bool,
    pub undone: bool,
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileOpRequest {
    pub kind: String,
    pub sources: Vec<String>,
    pub dest_dir: String,
    pub conflict: String,
}

fn next_op_id(prefix: &str) -> String {
    format!("{prefix}-{}", now())
}

fn push_history(engine: &Engine, record: OpRecord) {
    let mut history = engine.op_history.lock().unwrap();
    history.insert(0, record);
    let mut total = 0;
    let keep = history
        .iter()
        .take(60)
        .take_while(|rec| {
            total += rec.entries.len();
            total <= 12000
        })
        .count();
    history.truncate(keep.max(1));
}

pub fn record_simple_op(engine: &Engine, kind: &str, src: &Path, dst: &Path, is_dir: bool) {
    let summary = match kind {
        "mkdir" => format!(
            "新建文件夹 {}",
            dst.file_name().unwrap_or_default().to_string_lossy()
        ),
        "rename" => format!(
            "重命名 {} → {}",
            src.file_name().unwrap_or_default().to_string_lossy(),
            dst.file_name().unwrap_or_default().to_string_lossy()
        ),
        _ => kind.to_string(),
    };
    let seal = fingerprint(dst, &AtomicBool::new(false), kind != "rename")
        .map(|f| f.0)
        .unwrap_or_default();
    let reversible = !seal.is_empty();
    push_history(
        engine,
        OpRecord {
            id: next_op_id(kind),
            timestamp: now(),
            kind: kind.to_string(),
            summary,
            entries: vec![OpEntryRecord {
                src: path_string(src),
                dst: path_string(dst),
                is_dir,
                seal,
            }],
            status: "done".into(),
            reversible,
            undone: false,
            note: String::new(),
        },
    );
}

use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::*,
        System::Com::*,
        UI::Shell::{
            FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
            FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FOF_NO_UI,
        },
    },
};

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn checked_meta(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
        bail!(
            "请在资源管理器中处理链接、重解析点或脱机文件：{}",
            path.display()
        )
    }
    Ok(m)
}
pub fn source(raw: &str) -> Result<PathBuf> {
    if archive::split(raw).is_some() {
        bail!("请先提取文件")
    }
    checked_meta(Path::new(raw))?;
    let path = local(raw)?;
    if path.parent().is_none() || path.file_name().is_none() {
        bail!("不能操作磁盘根目录")
    }
    checked_meta(&path)?;
    Ok(path)
}

// Never replace an existing name. MOVEFILE_COPY_ALLOWED is deliberately absent.
pub fn move_local(src: &Path, dst: &Path) -> Result<()> {
    unsafe {
        MoveFileExW(
            PCWSTR(wide(src).as_ptr()),
            PCWSTR(wide(dst).as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )?;
    }
    Ok(())
}

fn recycle(path: &Path) -> Result<()> {
    let drive = path
        .ancestors()
        .last()
        .ok_or_else(|| anyhow::anyhow!("路径无效"))?;
    if path == drive || unsafe { super::GetDriveTypeW(wide(drive).as_ptr()) } != 3 {
        bail!("仅允许在本机固定磁盘上使用回收站")
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apt = Apartment;
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.SetOperationFlags(FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE | FOF_NO_UI)?;
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(path).as_ptr()), None)?;
        op.DeleteItem(&item, None)?;
        op.PerformOperations()?;
        if op.GetAnyOperationsAborted()?.as_bool() || path.try_exists()? {
            bail!("未能将项目移入回收站：{}", path.display())
        }
    }
    Ok(())
}

fn check_stop(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Relaxed) {
        bail!("操作已取消")
    }
    Ok(())
}

// Protect undo from replacement at the same path and edits anywhere inside a copied folder.
fn fingerprint(p: &Path, stop: &AtomicBool, deep: bool) -> Result<(String, u64)> {
    let mut hash = blake3::Hasher::new();
    let mut pending = vec![p.to_path_buf()];
    let mut size = 0u64;
    while let Some(path) = pending.pop() {
        check_stop(stop)?;
        let meta = checked_meta(&path)?;
        let f = fs::OpenOptions::new()
            .access_mode(0x80)
            .custom_flags(0x02000000 | 0x00200000)
            .open(&path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info)?;
        }
        for n in [
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ] {
            hash.update(&n.to_le_bytes());
        }
        hash.update(path.strip_prefix(p)?.as_os_str().as_encoded_bytes());
        hash.update(&meta.creation_time().to_le_bytes());
        hash.update(&meta.last_write_time().to_le_bytes());
        hash.update(&meta.len().to_le_bytes());
        if meta.is_dir() && deep {
            let from = pending.len();
            for child in fs::read_dir(&path)? {
                check_stop(stop)?;
                pending.push(child?.path());
            }
            pending[from..].sort_unstable();
        } else {
            size = size.saturating_add(meta.len());
        }
    }
    Ok((hash.finalize().to_string(), size))
}

struct Transfer<'a> {
    e: &'a Engine,
    app: Option<&'a tauri::AppHandle>,
    last: Instant,
    offset: u64,
    bytes: u64,
}
impl Transfer<'_> {
    fn report(&mut self) {
        if self.last.elapsed() < Duration::from_millis(80) {
            return;
        }
        self.last = Instant::now();
        if let Some(app) = self.app {
            let mut p = self.e.op_progress.lock().unwrap_or_else(|x| x.into_inner());
            p.completed_bytes = self.bytes.min(p.total_bytes);
            let snapshot = p.clone();
            drop(p);
            let _ = app.emit("qixu:op-progress", snapshot);
        }
    }
}
unsafe extern "system" fn copy_progress(
    _: i64,
    transferred: i64,
    _: i64,
    _: i64,
    _: u32,
    _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _: HANDLE,
    _: HANDLE,
    data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    let tx = &mut *(data as *mut Transfer<'_>);
    if tx.e.op_stop.load(Ordering::Relaxed) {
        return PROGRESS_CANCEL;
    }
    tx.bytes = tx.offset.saturating_add(transferred.max(0) as u64);
    tx.report();
    PROGRESS_CONTINUE
}

fn copy_tree(src: &Path, dst: &Path, tx: &mut Transfer<'_>) -> Result<()> {
    let mut pending = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((s, d)) = pending.pop() {
        check_stop(&tx.e.op_stop)?;
        let m = checked_meta(&s)?;
        if m.is_dir() {
            fs::create_dir(&d)?;
            for entry in fs::read_dir(&s)? {
                check_stop(&tx.e.op_stop)?;
                let entry = entry?;
                pending.push((entry.path(), d.join(entry.file_name())));
            }
        } else {
            tx.offset = tx.bytes;
            // CopyFileEx preserves NTFS streams and metadata and supports mid-file cancellation.
            unsafe {
                CopyFileExW(
                    PCWSTR(wide(&s).as_ptr()),
                    PCWSTR(wide(&d).as_ptr()),
                    Some(copy_progress),
                    Some(tx as *mut _ as *const c_void),
                    None,
                    COPY_FILE_FAIL_IF_EXISTS,
                )?;
            }
            if checked_meta(&d)?.len() != m.len() {
                bail!("复制后大小不一致，源文件已保留")
            }
            tx.bytes = tx.offset.saturating_add(m.len());
        }
        tx.report();
    }
    Ok(())
}

// Never expose a partial copy at the final path, even if the process is killed.
fn transfer(
    src: &Path,
    dst: &Path,
    moving: bool,
    before: &str,
    tx: &mut Transfer<'_>,
) -> Result<String> {
    check_stop(&tx.e.op_stop)?;
    if moving {
        match move_local(src, dst) {
            Ok(()) => return Ok(before.into()),
            Err(err)
                if err
                    .downcast_ref::<windows::core::Error>()
                    .is_some_and(|e| e.code().0 as u32 == 0x80070011) =>
            {
                ()
            }
            Err(err) => return Err(err),
        }
    }
    let dir = dst
        .parent()
        .ok_or_else(|| anyhow::anyhow!("目标目录无效"))?;
    let stage = dir.join(format!(".qixu-{}-{}.partial", std::process::id(), now()));
    fs::create_dir(&stage)?;
    let payload = stage.join("data");
    let result: Result<String> = (|| {
        copy_tree(src, &payload, tx)?;
        if fingerprint(src, &tx.e.op_stop, true)?.0 != before {
            bail!("源项目已改变，操作中止")
        }
        let seal = fingerprint(&payload, &tx.e.op_stop, true)?.0;
        check_stop(&tx.e.op_stop)?;
        move_local(&payload, dst)?;
        Ok(seal)
    })();
    // The staging directory belongs to this transfer only.
    let _ = fs::remove_dir_all(&stage);
    let seal = result?;
    if moving {
        if let Err(err) = recycle(src) {
            bail!("目标副本已保留，未能将源项目移入回收站：{err}")
        }
    }
    Ok(seal)
}
pub(crate) fn unique_dest_path(dest_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = if is_dir {
        (name.to_string(), String::new())
    } else {
        match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
            _ => (name.to_string(), String::new()),
        }
    };
    for n in 2..10000 {
        let next = dest_dir.join(format!("{stem} ({n}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    dest_dir.join(format!("{stem} ({}){ext}", now()))
}

#[tauri::command]
pub async fn check_conflicts(sources: Vec<String>, dest_dir: String) -> Reply<Vec<ConflictItem>> {
    work(move || {
        let dest = folder(&dest_dir)?;
        let mut out = Vec::new();
        for raw in sources {
            let src = source(&raw)?;
            let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            let target = dest.join(&name);
            if target.exists() && target != src {
                let sm = fs::metadata(&src)?;
                let dm = fs::metadata(&target)?;
                out.push(ConflictItem {
                    src: path_string(&src),
                    dst: path_string(&target),
                    name,
                    src_bytes: if sm.is_dir() { 0 } else { sm.len() as i64 },
                    dst_bytes: if dm.is_dir() { 0 } else { dm.len() as i64 },
                    src_mtime: modified(&sm),
                    dst_mtime: modified(&dm),
                    is_dir: sm.is_dir(),
                });
            }
        }
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn start_file_op(
    app: tauri::AppHandle,
    engine: State<'_, Shared>,
    req: FileOpRequest,
) -> Reply<String> {
    let e = engine.inner().clone();
    work(move || {
        let guard = writer(&e)?;
        if !matches!(req.kind.as_str(), "copy" | "move")
            || !matches!(req.conflict.as_str(), "skip" | "rename")
        {
            bail!("仅支持复制或移动，遇到重名可跳过或自动改名")
        }
        if req.sources.len() > 5000 {
            bail!("一次最多处理 5000 项")
        }
        if req.sources.is_empty() {
            bail!("未选择源文件")
        }
        let dest = folder(&req.dest_dir)?;
        let mut paths = std::collections::BTreeSet::new();
        let mut pairs = Vec::new();
        for raw in &req.sources {
            let src = source(raw)?;
            if dest.starts_with(&src) {
                bail!("不能将文件夹放入自身或子目录")
            }
            if !paths.insert(src.clone()) {
                continue;
            }
            pairs.push(src);
        }
        if pairs
            .iter()
            .any(|p| p.ancestors().skip(1).any(|a| paths.contains(a)))
        {
            bail!("请勿同时选择文件夹及其中的项目")
        }
        let id = next_op_id(&req.kind);
        e.op_stop.store(false, Ordering::Relaxed);
        let first = OpProgress {
            active: true,
            id: id.clone(),
            kind: req.kind.clone(),
            status: "running".into(),
            total_items: pairs.len(),
            ..Default::default()
        };
        *e.op_progress.lock().unwrap() = first.clone();
        let _ = app.emit("qixu:op-progress", first);
        let result_id = id.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut entries = vec![];
            let mut removed = vec![];
            let mut added = vec![];
            let moving = req.kind == "move";
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                    let mut tx = Transfer {
                        e: &e,
                        app: Some(&app),
                        last: Instant::now(),
                        offset: 0,
                        bytes: 0,
                    };
                    for src in &pairs {
                        check_stop(&e.op_stop)?;
                        let name = src.file_name().unwrap();
                        let is_dir = src.is_dir();
                        let mut dst = dest.join(name);
                        if dst.try_exists()? {
                            if (moving && dst == *src) || req.conflict == "skip" {
                                continue;
                            }
                            dst = unique_dest_path(&dest, &name.to_string_lossy(), is_dir);
                        }
                        {
                            let mut p = e.op_progress.lock().unwrap();
                            p.current = path_string(src);
                            p.completed_bytes = 0;
                            p.total_bytes = 0;
                        }
                        tx.bytes = 0;
                        let (before, size) = fingerprint(src, &e.op_stop, true)?;
                        e.op_progress.lock().unwrap().total_bytes = size;
                        let seal = match transfer(src, &dst, moving, &before, &mut tx) {
                            Ok(seal) => seal,
                            Err(err) => {
                                if dst.exists() {
                                    added.push(dst)
                                }
                                if !src.exists() {
                                    removed.push(src.clone())
                                }
                                return Err(err);
                            }
                        };
                        if moving {
                            removed.push(src.clone())
                        }
                        entries.push(OpEntryRecord {
                            src: path_string(src),
                            dst: path_string(&dst),
                            is_dir,
                            seal,
                        });
                        added.push(dst);
                        {
                            let mut p = e.op_progress.lock().unwrap();
                            p.completed_items = entries.len();
                            p.completed_bytes = size;
                        }
                        tx.report();
                    }
                    Ok(())
                }))
                .unwrap_or_else(|_| {
                    Err(anyhow::anyhow!("文件操作异常中断，请核对源目录与目标目录"))
                });
            let sync = catalog::sync_changes(&e, &removed, &added);
            let cancelled = result.is_err() && e.op_stop.load(Ordering::Relaxed);
            let label = if moving { "移动" } else { "复制" };
            let mut summary = format!("{label} {} 项到 {}", entries.len(), dest.display());
            if result.is_ok() && pairs.len() > entries.len() {
                summary.push_str(&format!("，跳过 {} 项", pairs.len() - entries.len()))
            }
            let mut message = match &result {
                Err(_) if cancelled => format!("已取消，已完成 {} 项", entries.len()),
                Err(err) => format!("{}，已完成 {} 项", err, entries.len()),
                Ok(_) => summary.clone(),
            };
            if let Err(err) = &sync {
                message.push_str(&format!("；索引更新失败，请重新扫描：{err}"))
            }
            if !entries.is_empty() {
                push_history(
                    &e,
                    OpRecord {
                        id,
                        timestamp: now(),
                        kind: req.kind,
                        summary,
                        entries,
                        status: "done".into(),
                        reversible: true,
                        undone: false,
                        note: message.clone(),
                    },
                );
            }
            let mut p = e.op_progress.lock().unwrap();
            if moving {
                p.moved = removed.iter().map(|p| path_string(p)).collect();
            }
            p.active = false;
            p.status = if cancelled {
                "cancelled"
            } else if result.is_err() || sync.is_err() {
                "error"
            } else {
                "done"
            }
            .into();
            p.current.clear();
            p.message = message;
            let snapshot = p.clone();
            drop(p);
            drop(guard);
            let _ = app.emit("qixu:op-progress", snapshot);
        });
        Ok(result_id)
    })
    .await
}

#[tauri::command]
pub async fn trash_items(engine: State<'_, Shared>, paths: Vec<String>) -> Reply<OpRecord> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
        let paths = paths
            .iter()
            .map(|s| source(s))
            .collect::<Result<Vec<_>>>()?;
        if paths.is_empty() {
            bail!("未选择文件")
        }
        let mut entries = vec![];
        let mut removed = vec![];
        let mut failure = None;
        for path in paths {
            let is_dir = path.is_dir();
            if let Err(err) = recycle(&path) {
                failure = Some(err);
                break;
            }
            entries.push(OpEntryRecord {
                src: path_string(&path),
                dst: String::new(),
                is_dir,
                seal: String::new(),
            });
            removed.push(path);
        }
        catalog::sync_changes(&e, &removed, &[])?;
        if entries.is_empty() {
            bail!("移至回收站失败：{}", failure.unwrap())
        }
        let mut summary = format!("已移至回收站 {} 项", entries.len());
        if let Some(err) = failure {
            summary.push_str(&format!("，其余未完成：{err}"))
        }
        let rec = OpRecord {
            id: next_op_id("trash"),
            timestamp: now(),
            kind: "trash".into(),
            summary,
            entries,
            status: "done".into(),
            reversible: false,
            undone: false,
            note: "可在 Windows 回收站中还原".into(),
        };
        push_history(&e, rec.clone());
        Ok(rec)
    })
    .await
}

#[tauri::command]
pub async fn open_recycle_bin() -> Reply<()> {
    work(|| integration::spawn_native_explorer(&["shell:RecycleBinFolder".into()])).await
}

#[tauri::command]
pub fn op_status(engine: State<Shared>) -> OpProgress {
    engine.op_progress.lock().unwrap().clone()
}

#[tauri::command]
pub fn cancel_file_op(engine: State<Shared>) {
    engine.op_stop.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub fn op_history(engine: State<Shared>) -> Vec<OpRecord> {
    engine.op_history.lock().unwrap().clone()
}

#[tauri::command]
pub async fn undo_op(engine: State<'_, Shared>, id: Option<String>) -> Reply<OpRecord> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
        let record = e
            .op_history
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.reversible && !r.undone && id.as_ref().is_none_or(|i| i == &r.id))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("没有可撤销的操作记录"))?;
        e.op_stop.store(false, Ordering::Relaxed);
        let mut removed = vec![];
        let mut added = vec![];
        let restoring = matches!(record.kind.as_str(), "move" | "rename");
        let validate = |item: &OpEntryRecord| -> Result<()> {
            let dst = source(&item.dst)?;
            if path_string(&dst) != item.dst
                || fingerprint(&dst, &e.op_stop, record.kind != "rename")?.0 != item.seal
            {
                bail!("目标已更改，为避免误操作已停止撤销：{}", item.dst)
            }
            if restoring {
                let src = Path::new(&item.src);
                let parent = src
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("原目录不存在"))?;
                if folder(&path_string(parent))? != parent || src.try_exists()? {
                    bail!("原目录已改变或原路径已存在，无法撤销：{}", item.src)
                }
            }
            Ok(())
        };
        for item in &record.entries {
            validate(item)?
        }
        let result = (|| -> Result<()> {
            let mut tx = Transfer {
                e: &e,
                app: None,
                last: Instant::now(),
                offset: 0,
                bytes: 0,
            };
            for item in record.entries.iter().rev() {
                if record.entries.len() > 1 {
                    validate(item)?
                }
                let dst = PathBuf::from(&item.dst);
                match record.kind.as_str() {
                    "rename" | "move" => {
                        let src = PathBuf::from(&item.src);
                        let result = transfer(&dst, &src, true, &item.seal, &mut tx);
                        if src.exists() {
                            added.push(src)
                        }
                        result?;
                    }
                    "copy" => recycle(&dst)?,
                    "mkdir" => fs::remove_dir(&dst)?,
                    _ => bail!("无法撤销此类型的操作"),
                }
                removed.push(dst);
            }
            Ok(())
        })();
        let sync = catalog::sync_changes(&e, &removed, &added);
        let mut history = e.op_history.lock().unwrap();
        let slot = history.iter_mut().find(|r| r.id == record.id).unwrap();
        if result.is_ok() {
            slot.undone = true
        } else if !removed.is_empty() {
            slot.entries.truncate(record.entries.len() - removed.len());
            slot.summary = format!(
                "{}（部分已撤销，剩余 {} 项）",
                record.summary,
                slot.entries.len()
            );
        }
        result?;
        sync?;
        Ok(slot.clone())
    })
    .await
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    fn fixture() -> (PathBuf, Shared) {
        let base = std::env::temp_dir().join(format!("qixu_fileops_workspace_{}", now()));
        fs::create_dir_all(base.join("cache")).unwrap();
        let e = Engine::for_test(base.join("assets.sqlite3"), base.join("cache"));
        catalog::init(&e).unwrap();
        (base, e)
    }

    fn tx(e: &Shared) -> Transfer<'_> {
        Transfer {
            e,
            app: None,
            last: Instant::now(),
            offset: 0,
            bytes: 0,
        }
    }

    #[test]
    fn same_volume_batch_copy_and_move_preserve_content() {
        let (base, e) = fixture();
        let src = base.join("source");
        let dst = base.join("destination");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("one.txt"), b"one").unwrap();
        fs::write(src.join("two.txt"), b"two").unwrap();
        let mut t = tx(&e);
        for name in ["one.txt", "two.txt"] {
            let from = src.join(name);
            let to = dst.join(name);
            let (seal, _) = fingerprint(&from, &e.op_stop, true).unwrap();
            transfer(&from, &to, false, &seal, &mut t).unwrap();
            assert_eq!(fs::read(&from).unwrap(), fs::read(&to).unwrap());
        }
        let from = dst.join("one.txt");
        let to = src.join("moved.txt");
        let (seal, _) = fingerprint(&from, &e.op_stop, true).unwrap();
        transfer(&from, &to, true, &seal, &mut t).unwrap();
        assert!(!from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"one");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn conflict_destination_is_uniquely_renamed_and_cancel_keeps_source() {
        let (base, e) = fixture();
        let src = base.join("source.txt");
        let dst = base.join("destination");
        fs::create_dir_all(&dst).unwrap();
        fs::write(&src, b"source").unwrap();
        fs::write(dst.join("source.txt"), b"existing").unwrap();
        let renamed = unique_dest_path(&dst, "source.txt", false);
        assert_eq!(renamed.file_name().unwrap(), "source (2).txt");
        let mut t = tx(&e);
        let (seal, _) = fingerprint(&src, &e.op_stop, true).unwrap();
        transfer(&src, &renamed, false, &seal, &mut t).unwrap();
        assert_eq!(fs::read(&renamed).unwrap(), b"source");
        e.op_stop.store(true, Ordering::Relaxed);
        let cancelled = transfer(&src, &dst.join("cancelled.txt"), true, &seal, &mut t);
        assert!(cancelled.is_err());
        assert_eq!(fs::read(&src).unwrap(), b"source");
        assert!(!dst.join("cancelled.txt").exists());
        fs::remove_dir_all(base).unwrap();
    }
}
