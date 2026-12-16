//! A virtual location is never a native path. Only the outer file is opened.
use super::*;
use rawzip::{CompressionMethod, FileReader, ZipArchive, ZipArchiveEntryWayfinder};
use std::{
    collections::{BTreeMap, HashSet},
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    sync::OnceLock,
    time::Instant,
};
use tauri::Emitter;

pub fn split(path: &str) -> Option<(&str, &str)> {
    let (disk, inner) = path.split_once("!/")?;
    disk.to_ascii_lowercase()
        .ends_with(".zip")
        .then_some((disk, inner))
}

fn safe_name(raw: &[u8]) -> Result<&str> {
    let name =
        std::str::from_utf8(raw).map_err(|_| anyhow::anyhow!("ZIP 文件名需要 UTF-8 编码"))?;
    let name = name.strip_suffix('/').unwrap_or(name);
    if raw.ends_with(b"!/")
        || name.len() > 1024
        || name.split('/').count() > 48
        || name.contains("!/")
    {
        bail!("ZIP 路径过长或存在歧义")
    }
    for part in name.split('/') {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_uppercase();
        let device = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
        });
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.encode_utf16().count() > 255
            || device
            || part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
            || part.chars().any(char::is_control)
        {
            bail!("不安全的 ZIP 路径：{name}")
        }
    }
    Ok(name)
}

#[derive(Clone)]
struct Node {
    file: Option<ZipArchiveEntryWayfinder>,
    method: CompressionMethod,
    time: i64,
}
impl Node {
    fn size(&self) -> u64 {
        self.file.map_or(0, |f| f.uncompressed_size_hint())
    }
}
type Index = BTreeMap<String, Node>;
type Zip = ZipArchive<FileReader>;
struct ZipProvider {
    zip: Zip,
    nodes: Arc<Index>,
}

fn index(zip: &Zip) -> Result<Index> {
    let mut buffer = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
    let mut entries = zip.entries(&mut buffer);
    let mut nodes = Index::new();
    let mut names = HashSet::new();
    let mut explicit = HashSet::new();
    let mut memory = 0usize;
    while let Some(entry) = entries.next_entry()? {
        let path = entry.file_path();
        let name = safe_name(path.as_bytes())?;
        let dir = entry.is_dir();
        let method = entry.compression_method();
        let size = entry.uncompressed_size_hint();
        let packed = entry.compressed_size_hint();
        let mode = entry.mode().value() & 0o170000;
        if (entry.external_attributes() >> 16) & 0o170000 == 0o120000
            || entry.mode().is_symlink()
            || entry.external_attributes() & 0x400 != 0
            || !matches!(mode, 0 | 0o040000 | 0o100000)
            || entry.flags().is_encrypted()
            || entry.flags().has_strong_encryption()
            || (dir && size != 0)
            || !matches!(
                method,
                CompressionMethod::STORE | CompressionMethod::DEFLATE
            )
            || size > 8 << 30
            || packed > 8 << 30
            || size > packed.saturating_mul(1500) + (1 << 20)
            || (method == CompressionMethod::STORE && size != packed)
        {
            bail!("不支持的压缩方式、链接、加密或异常条目：{name}")
        }
        if !explicit.insert(name.to_owned()) {
            bail!("ZIP 存在重复名称：{name}")
        }
        let t = entry.last_modified();
        let mtime = (|| {
            let date = time::Date::from_calendar_date(
                t.year().into(),
                t.month().try_into().ok()?,
                t.day(),
            )
            .ok()?;
            let stamp = date
                .with_hms(t.hour(), t.minute(), t.second())
                .ok()?
                .assume_utc();
            i64::try_from(stamp.unix_timestamp_nanos()).ok()
        })()
        .unwrap_or(0);
        for end in name.match_indices('/').map(|(i, _)| i).chain([name.len()]) {
            let key = &name[..end];
            let is_file = !dir && end == name.len();
            if let Some(prev) = nodes.get(key) {
                if is_file || prev.file.is_some() {
                    bail!("ZIP 文件与目录同名：{key}")
                }
                continue;
            }
            memory += key.len();
            if nodes.len() >= 100_000 || memory > 32 << 20 {
                bail!("ZIP 目录索引过大")
            }
            if !names.insert(key.to_lowercase()) {
                bail!("ZIP 存在 Windows 同名路径：{key}")
            }
            nodes.insert(
                key.to_owned(),
                Node {
                    file: is_file.then(|| entry.wayfinder()),
                    method,
                    time: mtime,
                },
            );
        }
    }
    Ok(nodes)
}

impl ZipProvider {
    fn open(raw: &str) -> Result<Self> {
        let path = local(raw)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)?;
        let m = file.metadata()?;
        if !m.is_file() || catalog::ext(&path) != "zip" {
            bail!("请选择 ZIP 文件")
        }
        let mut buf = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
        let zip = ZipArchive::from_file(file, &mut buf)?;
        // Cache offsets only, never keep an archive locked between requests.
        type Cached = (PathBuf, u64, i64, Arc<Index>);
        static CACHE: OnceLock<Mutex<Vec<Cached>>> = OnceLock::new();
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
        if let Some((_, _, _, nodes)) = cache
            .iter()
            .find(|(p, len, ts, _)| *p == path && *len == m.len() && *ts == modified(&m))
        {
            return Ok(Self {
                zip,
                nodes: nodes.clone(),
            });
        }
        let nodes = Arc::new(index(&zip)?);
        cache.retain(|(p, ..)| p != &path);
        if cache.len() >= 2 {
            cache.remove(0);
        }
        cache.push((path, m.len(), modified(&m), nodes.clone()));
        Ok(Self { zip, nodes })
    }

    fn read(
        &self,
        name: &str,
        limit: u64,
        partial: bool,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let n = self
            .nodes
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("条目不存在"))?;
        let way = n.file.ok_or_else(|| anyhow::anyhow!("请选择文件"))?;
        if !partial && n.size() > limit {
            bail!("文件超出预览大小限制")
        }
        let entry = self.zip.get_entry(way)?;
        let mut buf = vec![0u8; 132 * 1024];
        let header = entry.local_header(&mut buf)?;
        if header.file_path().as_bytes() != name.as_bytes()
            || header.flags().is_encrypted()
            || header.compression_method() != n.method
            || entry.compressed_data_range().1 > self.zip.directory_offset()
        {
            bail!("ZIP 本地头与目录不一致")
        }
        let input: Box<dyn Read + '_> = if n.method == CompressionMethod::DEFLATE {
            Box::new(flate2::read::DeflateDecoder::new(entry.reader()))
        } else {
            Box::new(entry.reader())
        };
        let mut checked = entry.verifying_reader(input);
        let mut total = 0u64;
        loop {
            let count = checked.read(&mut buf)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > n.size() {
                bail!("解压大小异常")
            }
            if partial && total > limit {
                sink(&buf[..count - (total - limit) as usize])?;
                return Ok(());
            }
            sink(&buf[..count])?;
        }
        if total != n.size() {
            bail!("条目不完整")
        }
        Ok(())
    }
}

pub fn list(raw: &str, inner: &str, deep: bool, hidden: bool) -> Result<Vec<catalog::Item>> {
    let provider = ZipProvider::open(raw)?;
    if !inner.is_empty() && !provider.nodes.get(inner).is_some_and(|n| n.file.is_none()) {
        bail!("包内目录不存在")
    }
    let prefix = if inner.is_empty() {
        String::new()
    } else {
        format!("{inner}/")
    };
    let mut out = Vec::new();
    for (key, n) in provider.nodes.range(prefix.clone()..) {
        let Some(rel) = key.strip_prefix(&prefix) else {
            break;
        };
        if (!deep && rel.contains('/')) || (!hidden && rel.split('/').any(|s| s.starts_with('.'))) {
            continue;
        }
        let name = rel.rsplit('/').next().unwrap().to_owned();
        let ext = if n.file.is_some() {
            catalog::ext(Path::new(&name))
        } else {
            String::new()
        };
        let kind = if n.file.is_some() {
            catalog::kind(&ext)
        } else {
            "folder"
        };
        let note = n
            .file
            .map(|f| {
                format!(
                    "{} · 压缩后 {} B",
                    if n.method == CompressionMethod::STORE {
                        "Store"
                    } else {
                        "Deflate"
                    },
                    f.compressed_size_hint()
                )
            })
            .unwrap_or_default();
        out.push(catalog::Item {
            name,
            path: format!("{raw}!/{key}"),
            kind: kind.into(),
            ext,
            bytes: n.size() as i64,
            mtime: n.time,
            note,
        });
    }
    Ok(out)
}

pub fn preview(raw: &str, inner: &str, mode: &str) -> Result<Vec<u8>> {
    let provider = ZipProvider::open(raw)?;
    let text = matches!(mode, "text" | "text-pane");
    let ext = catalog::ext(Path::new(inner));
    if !text && catalog::kind(&ext) != "image" {
        bail!("请提取后查看此类型")
    }
    let limit = match mode {
        "text-pane" => 64 << 10,
        "text" => 512 << 10,
        _ if ext == "svg" => 4 << 20,
        _ => 32 << 20,
    };
    let mut data = Vec::new();
    provider.read(inner, limit, text, |chunk| {
        data.extend_from_slice(chunk);
        Ok(())
    })?;
    if text || ext == "svg" {
        return Ok(data);
    }
    media::archive_image(data, mode)
}

#[tauri::command]
pub async fn archive_folders(path: String) -> Reply<Vec<String>> {
    work(move || {
        let (raw, _) = split(&path).ok_or_else(|| anyhow::anyhow!("无效 ZIP 路径"))?;
        let zip = ZipProvider::open(raw)?;
        let mut folders = vec![String::new()];
        folders.extend(
            zip.nodes
                .iter()
                .filter(|(_, n)| n.file.is_none())
                .map(|(key, _)| key.clone()),
        );
        folders.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        Ok(folders)
    })
    .await
}

#[derive(Deserialize)]
pub struct Extract {
    path: String,
    selected: Vec<String>,
    dest: String,
    conflict: String,
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Build inside a fresh private directory. Publish only complete top-level items,
// never merge into a pre-existing tree (which could contain a junction).
fn extract(
    req: Extract,
    stop: &AtomicBool,
    progress: &mut fileops::OpProgress,
    mut emit: impl FnMut(&fileops::OpProgress),
    added: &mut Vec<PathBuf>,
) -> Result<usize> {
    let (raw, inner) = split(&req.path).ok_or_else(|| anyhow::anyhow!("无效 ZIP 路径"))?;
    if !matches!(req.conflict.as_str(), "skip" | "rename") {
        bail!("未知的文件冲突策略")
    }
    let dest = folder(&req.dest)?;
    if fs::symlink_metadata(&req.dest)?.file_attributes() & 0x400 != 0 {
        bail!("不允许提取到链接")
    }
    let provider = ZipProvider::open(raw)?;
    let prefix = if inner.is_empty() {
        String::new()
    } else {
        format!("{inner}/")
    };
    let mut selected = HashSet::new();
    for value in &req.selected {
        let (outer, name) = split(value).ok_or_else(|| anyhow::anyhow!("无效选择"))?;
        if outer != raw || !name.starts_with(&prefix) || !provider.nodes.contains_key(name) {
            bail!("无效选择")
        }
        selected.insert(name);
    }
    let mut plan = BTreeMap::<&str, Vec<(&str, &Node)>>::new();
    for (key, node) in provider.nodes.iter() {
        let Some(rel) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !selected.is_empty()
            && !selected.contains(key.as_str())
            && !key
                .match_indices('/')
                .any(|(i, _)| selected.contains(&key[..i]))
        {
            continue;
        }
        plan.entry(rel.split('/').next().unwrap())
            .or_default()
            .push((key, node));
        progress.total_bytes += node.size();
        progress.total_items += 1;
        if progress.total_bytes > 32 << 30 {
            bail!("单次提取上限 32 GiB")
        }
    }
    if plan.is_empty() {
        bail!("没有可提取的项目")
    }
    emit(progress);
    let stage = dest.join(format!(
        ".qixu-zip-{}-{}.partial",
        std::process::id(),
        now()
    ));
    fs::create_dir(&stage)?;
    let stage = Stage(stage);
    let mut skipped = 0;
    let mut last = Instant::now();
    let check = || {
        if stop.load(Ordering::Relaxed) {
            Err(anyhow::anyhow!("已取消"))
        } else {
            Ok(())
        }
    };
    for (top, entries) in plan {
        check()?;
        let directory = entries[0].1.file.is_none() || entries[0].0[prefix.len()..].contains('/');
        let target = dest.join(top);
        let target = if fs::symlink_metadata(&target).is_ok() {
            if req.conflict == "skip" {
                skipped += 1;
                progress.completed_items += entries.len();
                progress.completed_bytes += entries.iter().map(|(_, n)| n.size()).sum::<u64>();
                continue;
            }
            fileops::unique_dest_path(&dest, top, directory)
        } else {
            target
        };
        for (key, node) in entries {
            check()?;
            let rel = &key[prefix.len()..];
            progress.current = rel.to_owned();
            let mut out = stage.0.clone();
            let parts = rel.split('/').collect::<Vec<_>>();
            for (i, part) in parts.iter().enumerate() {
                out.push(part);
                if i + 1 < parts.len() || node.file.is_none() {
                    match fs::create_dir(&out) {
                        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                            return Err(e.into())
                        }
                        _ => {}
                    }
                    let m = fs::symlink_metadata(&out)?;
                    if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
                        bail!("拒绝写入链接或非目录")
                    }
                }
            }
            if node.file.is_some() {
                let mut file = fs::File::create_new(out)?;
                provider.read(key, node.size(), false, |chunk| {
                    check()?;
                    file.write_all(chunk)?;
                    progress.completed_bytes += chunk.len() as u64;
                    if last.elapsed().as_millis() >= 80 {
                        emit(progress);
                        last = Instant::now();
                    }
                    Ok(())
                })?;
                file.flush()?;
            }
            progress.completed_items += 1;
            if last.elapsed().as_millis() >= 80 {
                emit(progress);
                last = Instant::now();
            }
        }
        check()?;
        fileops::move_local(&stage.0.join(top), &target)?;
        added.push(target);
    }
    Ok(skipped)
}

#[tauri::command]
pub async fn extract_zip(
    app: tauri::AppHandle,
    engine: State<'_, Shared>,
    req: Extract,
) -> Reply<()> {
    let e = engine.inner().clone();
    work(move || {
        let _guard = writer(&e)?;
        e.op_stop.store(false, Ordering::Relaxed);
        let mut p = fileops::OpProgress {
            id: format!("zip-{}", now()),
            kind: "extract".into(),
            active: true,
            status: "running".into(),
            ..Default::default()
        };
        let emit = |value: &fileops::OpProgress| {
            *e.op_progress.lock().unwrap() = value.clone();
            let _ = app.emit("qixu:op-progress", value);
        };
        emit(&p);
        let mut added = Vec::new();
        let result = extract(req, &e.op_stop, &mut p, emit, &mut added);
        let sync = catalog::sync_changes(&e, &[], &added);
        p.active = false;
        p.current.clear();
        let (status, message) = match result.and_then(|skip| sync.map(|_| skip)) {
            Ok(skip) => (
                "done",
                format!("已提取 {} 个顶层项目，跳过 {skip} 项", added.len()),
            ),
            Err(err) => (
                if e.op_stop.load(Ordering::Relaxed) {
                    "cancelled"
                } else {
                    "error"
                },
                format!("{err} · 已完成 {} 项", added.len()),
            ),
        };
        p.status = status.into();
        p.message = message;
        emit(&p);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fixture {
        fn new(files: &[(&str, &[u8])]) -> Self {
            let base = std::env::temp_dir().join(format!("qixu-zip-test-{}", now()));
            fs::create_dir(&base).unwrap();
            fs::create_dir(base.join("out")).unwrap();
            let mut zip =
                rawzip::ZipArchiveWriter::new(fs::File::create(base.join("test.zip")).unwrap());
            for (name, bytes) in files {
                let (mut entry, config) = zip
                    .new_file(*name)
                    .compression_method(CompressionMethod::DEFLATE)
                    .start()
                    .unwrap();
                let encoder =
                    flate2::write::DeflateEncoder::new(&mut entry, flate2::Compression::default());
                let mut writer = config.wrap(encoder);
                writer.write_all(bytes).unwrap();
                let (encoder, desc) = writer.finish().unwrap();
                encoder.finish().unwrap();
                entry.finish(desc).unwrap();
            }
            zip.finish().unwrap();
            Self(base)
        }
        fn raw(&self) -> String {
            path_string(&self.0.join("test.zip"))
        }
        fn unpack(&self, inner: &str, names: &[&str], conflict: &str, stop: bool) -> Result<usize> {
            let req = Extract {
                path: format!("{}!/{inner}", self.raw()),
                selected: names
                    .iter()
                    .map(|n| format!("{}!/{n}", self.raw()))
                    .collect(),
                dest: path_string(&self.0.join("out")),
                conflict: conflict.into(),
            };
            extract(
                req,
                &AtomicBool::new(stop),
                &mut Default::default(),
                |_| {},
                &mut Vec::new(),
            )
        }
    }
    #[test]
    fn browse_search_preview_and_extract_one() {
        let f = Fixture::new(&[
            ("src/main.rs", b"fn main(){}"),
            ("src/readme.md", b"# Test"),
            ("empty", b""),
        ]);
        assert_eq!(list(&f.raw(), "", false, false).unwrap().len(), 2);
        assert_eq!(list(&f.raw(), "", true, false).unwrap().len(), 4);
        assert_eq!(list(&f.raw(), "src", false, false).unwrap().len(), 2);
        assert_eq!(
            preview(&f.raw(), "src/readme.md", "text").unwrap(),
            b"# Test"
        );
        f.unpack("src", &["src/main.rs"], "rename", false).unwrap();
        assert_eq!(fs::read(f.0.join("out/main.rs")).unwrap(), b"fn main(){}");
        assert!(!f.0.join("out/readme.md").exists());
        assert_eq!(f.unpack("src", &[], "skip", false).unwrap(), 1);
        f.unpack("src", &[], "rename", false).unwrap();
        assert!(f.0.join("out/main (2).rs").exists());
        f.unpack("", &[], "rename", false).unwrap();
        assert!(f.0.join("out/src/main.rs").exists());
        assert!(f.0.join("out/empty").exists());
    }
    #[test]
    fn reject_traversal_devices_duplicates_and_bad_crc() {
        for path in [
            "../a",
            "/absolute",
            "a/../../f",
            r"..\x",
            r"\\server\x",
            "C:/file",
            "D:foo",
            "a//b",
            "a:stream",
            "NUL.txt",
            "com¹",
            "a. ",
            "a/./b",
            "bad\0name",
        ] {
            assert!(safe_name(path.as_bytes()).is_err(), "{path}");
        }
        for names in [["dir", "dir/x"], ["a", "A"], ["x", "x"]] {
            let f = Fixture::new(&[(names[0], b"a"), (names[1], b"b")]);
            assert!(f.unpack("", &[], "rename", false).is_err());
        }
        for malicious in ["traversal", "link", "crc"] {
            let f = Fixture::new(&[("xx/bad", b"qixu")]);
            let mut bytes = fs::read(f.raw()).unwrap();
            let pos = bytes.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
            if malicious == "link" {
                bytes[pos + 5] = 3;
                bytes[pos + 38..pos + 42].copy_from_slice(&(0o120777_u32 << 16).to_le_bytes());
            } else if malicious == "traversal" {
                bytes[pos + 46..pos + 48].copy_from_slice(b"..");
            } else {
                bytes[pos + 16] ^= 1;
            }
            fs::write(f.raw(), bytes).unwrap();
            assert!(f.unpack("", &[], "rename", false).is_err());
            assert!(!f.0.join("bad").exists());
            assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 0);
        }
    }
    #[test]
    fn image_preview_and_native_boundary() {
        let f = Fixture::new(&[("image.png", include_bytes!("../icons/icon.png"))]);
        assert!(preview(&f.raw(), "image.png", "thumb")
            .unwrap()
            .starts_with(b"\x89PNG"));
        let path = format!("{}!/image.png", f.raw());
        assert!(local(&path).is_err());
        assert!(fileops::source(&path).is_err());
        assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 0);
    }

    #[test]
    fn cancel_and_multi_select() {
        let f = Fixture::new(&[("a.txt", b"a"), ("b.txt", b"b"), ("c.txt", b"c")]);
        assert!(f.unpack("", &[], "rename", true).is_err());
        assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 0);
        f.unpack("", &["a.txt", "c.txt"], "rename", false).unwrap();
        assert_eq!(fs::read_dir(f.0.join("out")).unwrap().count(), 2);
        assert!(!f.0.join("out/b.txt").exists());
    }
}
