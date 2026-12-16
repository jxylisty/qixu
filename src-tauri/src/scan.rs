use super::*;
use catalog::{connect, Item};
use projects::DirHandling;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    sync::mpsc,
};

#[derive(Deserialize)]
pub struct Options {
    pub duplicates: bool,
    pub images: bool,
    pub skip: String,
}

pub fn project_marker(name: &str, project: Option<&'static str>) -> Option<&'static str> {
    match name {
        "package.json" => Some("Node.js · package.json"),
        "cargo.toml" => Some("Rust · Cargo.toml"),
        "pyproject.toml" => Some("Python · pyproject.toml"),
        "requirements.txt" => Some("Python · requirements.txt"),
        "go.mod" => Some("Go · go.mod"),
        "pom.xml" => Some("Java · pom.xml"),
        "pubspec.yaml" => Some("Dart · pubspec.yaml"),
        x if x.ends_with(".sln") => Some("Visual Studio · .sln"),
        ".git" if project.is_none() => Some("Git · .git"),
        _ => project,
    }
}

pub fn active(s: &str) -> bool {
    matches!(s, "walk" | "hash" | "images")
}

struct StagedRow {
    item: Item,
    parent: String,
    empty: bool,
    project: Option<&'static str>,
}

struct ScanIssue {
    path: String,
    stage: &'static str,
    kind: &'static str,
    message: String,
}

const MAX_ISSUES_PER_SCAN: usize = 500;
const PREHASH_SLICE: usize = 16 * 1024;

#[cfg(windows)]
fn file_identity(f: &fs::File) -> (i64, i64, i64, i64) {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            h_file: isize,
            lp_file_information: *mut ByHandleFileInformation,
        ) -> i32;
    }

    let mut info: ByHandleFileInformation = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as isize, &mut info) };
    if ok != 0 {
        (
            info.volume_serial_number as i64,
            info.file_index_high as i64,
            info.file_index_low as i64,
            info.number_of_links as i64,
        )
    } else {
        (0, 0, 0, 1)
    }
}

#[cfg(not(windows))]
fn file_identity(_f: &fs::File) -> (i64, i64, i64, i64) {
    (0, 0, 0, 1)
}

fn classify_io_err(err: &std::io::Error) -> &'static str {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        "access_denied"
    } else {
        "io_error"
    }
}

struct Scan<'a> {
    e: &'a Engine,
    db: Connection,
    root: String,
    gen: i64,
    stats: Progress,
    skip: Vec<String>,
    issues: Vec<ScanIssue>,
    projects: Vec<projects::DiscoveredProject>,
    artifacts: Vec<projects::DiscoveredArtifact>,
    unreadable_dirs: Vec<String>,
}

impl Scan<'_> {
    fn check(&self) -> Result<()> {
        if self.e.stop.load(Ordering::Relaxed) {
            bail!("已停止")
        }
        Ok(())
    }

    fn publish(&mut self, p: &Path) {
        self.stats.current = path_string(p);
        *self.e.progress.lock().unwrap() = self.stats.clone();
    }

    fn push_issue(&mut self, path: &Path, stage: &'static str, kind: &'static str, msg: String) {
        if self.issues.len() < MAX_ISSUES_PER_SCAN {
            self.issues.push(ScanIssue {
                path: path_string(path),
                stage,
                kind,
                message: msg,
            });
        }
    }

    fn tally_dir_lightweight(&mut self, p: &Path, depth: u32) -> Result<(i64, i64, i64, i64)> {
        self.check()?;
        if depth > 200 {
            self.stats.skipped += 1;
            self.push_issue(p, "walk", "depth_limit", "目录深度超过 200 层，已跳过".into());
            return Ok((0, 0, 0, 0));
        }
        let entries = match fs::read_dir(p) {
            Ok(entries) => entries,
            Err(err) => {
                self.stats.errors += 1;
                let kind = classify_io_err(&err);
                self.push_issue(p, "walk", kind, err.to_string());
                self.unreadable_dirs.push(path_string(p));
                return Ok((0, 0, 0, 0));
            }
        };
        let mut total_bytes = 0i64;
        let mut total_files = 0i64;
        let mut total_dirs = 0i64;
        let mut latest_mtime = 0i64;

        for entry in entries {
            self.check()?;
            let d = match entry {
                Ok(d) => d,
                Err(err) => {
                    self.stats.errors += 1;
                    let kind = classify_io_err(&err);
                    self.push_issue(p, "walk", kind, err.to_string());
                    continue;
                }
            };
            let path = d.path();
            let m = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(err) => {
                    self.stats.errors += 1;
                    let kind = classify_io_err(&err);
                    self.push_issue(&path, "walk", kind, err.to_string());
                    continue;
                }
            };
            if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
                || path == self.e.db.parent().unwrap()
            {
                self.stats.skipped += 1;
                continue;
            }
            let mt = modified(&m);
            latest_mtime = latest_mtime.max(mt);
            if m.is_dir() {
                let (sb, sf, sd, sm) = self.tally_dir_lightweight(&path, depth + 1)?;
                total_bytes += sb;
                total_files += sf;
                total_dirs += 1 + sd;
                latest_mtime = latest_mtime.max(sm);
            } else {
                total_files += 1;
                total_bytes += m.len() as i64;
            }
            if (total_files + total_dirs) % 128 == 0 {
                self.publish(p);
            }
        }
        Ok((total_bytes, total_files, total_dirs, latest_mtime))
    }

    fn walk(
        &mut self,
        p: &Path,
        depth: u32,
        tx: &mpsc::SyncSender<StagedRow>,
        active_proj: Option<usize>,
        git_ctx: Option<&projects::GitContext>,
        in_docs: bool,
    ) -> Result<(i64, bool, Option<&'static str>, i64)> {
        self.check()?;
        if depth > 200 {
            self.stats.skipped += 1;
            self.push_issue(p, "walk", "depth_limit", "目录深度超过 200 层，已跳过".into());
            return Ok((0, false, None, 0));
        }
        let entries = match fs::read_dir(p) {
            Ok(entries) => entries,
            Err(err) if depth == 0 => return Err(err.into()),
            Err(err) => {
                self.stats.errors += 1;
                let kind = classify_io_err(&err);
                self.push_issue(p, "walk", kind, err.to_string());
                self.unreadable_dirs.push(path_string(p));
                return Ok((0, false, None, 0));
            }
        };
        let parent = path_string(p);
        let mut size = 0;
        let mut empty = true;
        let mut project = None;
        let mut latest = 0;

        let mut collected = Vec::new();
        let mut detect_entries = Vec::new();
        let mut sibling_names = Vec::new();

        for entry in entries {
            self.check()?;
            empty = false;
            let d = match entry {
                Ok(d) => d,
                Err(err) => {
                    self.stats.errors += 1;
                    let kind = classify_io_err(&err);
                    self.push_issue(p, "walk", kind, err.to_string());
                    continue;
                }
            };
            let path = d.path();
            let m = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(err) => {
                    self.stats.errors += 1;
                    let kind = classify_io_err(&err);
                    self.push_issue(&path, "walk", kind, err.to_string());
                    continue;
                }
            };
            let orig = d.file_name().to_string_lossy().into_owned();
            let name = orig.to_lowercase();
            project = project_marker(&name, project);
            detect_entries.push((path.clone(), orig, name.clone(), m.is_dir()));
            sibling_names.push(name.clone());
            collected.push((path, name, m));
        }

        let (detected_proj, detected_git) =
            projects::detect_directory(p, &detect_entries, active_proj, git_ctx);
        let entered_project = detected_proj.is_some();
        let current_proj = if let Some(proj) = detected_proj {
            let idx = self.projects.len();
            self.projects.push(proj);
            Some(idx)
        } else {
            active_proj
        };
        let next_git = detected_git.as_ref().or(git_ctx);

        for (path, name, m) in collected {
            self.check()?;
            // Skip reparse points (0x400), offline/cloud-placeholder files (0x1000 | 0x40000 | 0x400000),
            // Qixu's own data dir, and system volume folders.
            if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
                || path == self.e.db.parent().unwrap()
                || (m.is_dir()
                    && matches!(name.as_str(), "$recycle.bin" | "system volume information"))
            {
                self.stats.skipped += 1;
                if m.file_attributes() & 0x400 != 0 {
                    self.push_issue(&path, "walk", "reparse_skipped", "跳过符号链接/重解析点".into());
                }
                continue;
            }

            let mut item = Item::new(&path, &m);
            if m.is_dir() {
                let handling = projects::classify_special_dir(
                    &path,
                    &name,
                    current_proj.map(|i| &self.projects[i]),
                    &sibling_names,
                );
                match handling {
                    DirHandling::LightweightArtifact(spec) => {
                        self.stats.folders += 1;
                        let (abytes, afiles, adirs, amtime) =
                            self.tally_dir_lightweight(&path, depth + 1)?;
                        let am = amtime.max(item.mtime);
                        size += abytes;
                        self.stats.bytes += abytes as u64;
                        latest = latest.max(am);
                        let target_proj = if spec.orphan { None } else { current_proj };
                        if let Some(pidx) = target_proj {
                            projects::add_artifact_bytes(
                                &mut self.projects[pidx],
                                spec.category,
                                abytes,
                            );
                        }
                        self.artifacts.push(projects::DiscoveredArtifact {
                            project_idx: target_proj,
                            path: path_string(&path),
                            name: item.name,
                            category: spec.category.into(),
                            artifact_kind: spec.artifact_kind.into(),
                            bytes: abytes,
                            file_count: afiles,
                            dir_count: adirs,
                            mtime: am,
                            regenerability: spec.regenerability.into(),
                            confidence: spec.confidence.into(),
                            needs_review: spec.needs_review,
                            evidence: spec.evidence.into(),
                        });
                        continue;
                    }
                    DirHandling::DocumentationDir => {
                        if self.skip.contains(&name) {
                            self.stats.skipped += 1;
                            continue;
                        }
                        self.stats.folders += 1;
                        let files_before = current_proj.map(|i| self.projects[i].doc_files).unwrap_or(0);
                        let (total, blank, marker, last) =
                            self.walk(&path, depth + 1, tx, current_proj, next_git, true)?;
                        let doc_files_added = current_proj
                            .map(|i| self.projects[i].doc_files - files_before)
                            .unwrap_or(0);
                        size += total;
                        item.bytes = total;
                        item.mtime = item.mtime.max(last);
                        latest = latest.max(item.mtime);
                        if current_proj.is_some() {
                            self.artifacts.push(projects::DiscoveredArtifact {
                                project_idx: current_proj,
                                path: item.path.clone(),
                                name: item.name.clone(),
                                category: "documentation".into(),
                                artifact_kind: "docs_dir".into(),
                                bytes: total,
                                file_count: doc_files_added,
                                dir_count: 1,
                                mtime: item.mtime,
                                regenerability: "none".into(),
                                confidence: "high".into(),
                                needs_review: false,
                                evidence: "项目文档目录".into(),
                            });
                        }
                        if tx
                            .send(StagedRow {
                                item,
                                parent: parent.clone(),
                                empty: blank,
                                project: marker,
                            })
                            .is_err()
                        {
                            bail!("索引写入线程异常终止");
                        }
                    }
                    DirHandling::Normal => {
                        if self.skip.contains(&name) {
                            self.stats.skipped += 1;
                            continue;
                        }
                        self.stats.folders += 1;
                        let (total, blank, marker, last) =
                            self.walk(&path, depth + 1, tx, current_proj, next_git, in_docs)?;
                        size += total;
                        item.bytes = total;
                        item.mtime = item.mtime.max(last);
                        latest = latest.max(item.mtime);
                        if tx
                            .send(StagedRow {
                                item,
                                parent: parent.clone(),
                                empty: blank,
                                project: marker,
                            })
                            .is_err()
                        {
                            bail!("索引写入线程异常终止");
                        }
                    }
                }
            } else {
                self.stats.files += 1;
                size += item.bytes;
                self.stats.bytes += item.bytes as u64;
                latest = latest.max(item.mtime);
                if let Some(pidx) = current_proj {
                    let is_root_doc = entered_project
                        && (name.starts_with("readme")
                            || name.starts_with("changelog")
                            || name.starts_with("license")
                            || name.starts_with("contributing"));
                    let proj = &mut self.projects[pidx];
                    if in_docs || is_root_doc {
                        proj.doc_bytes += item.bytes;
                        proj.doc_files += 1;
                    } else {
                        proj.source_bytes += item.bytes;
                        proj.source_files += 1;
                    }
                    proj.source_mtime = proj.source_mtime.max(item.mtime);
                }
                if tx
                    .send(StagedRow {
                        item,
                        parent: parent.clone(),
                        empty: false,
                        project: None,
                    })
                    .is_err()
                {
                    bail!("索引写入线程异常终止");
                }
            }
            if (self.stats.files + self.stats.folders) % 64 == 0 {
                self.publish(p);
            }
        }
        Ok((size, empty, project, latest))
    }

    fn hash(&mut self) -> Result<()> {
        self.stats.phase = "hash".into();
        self.stats.processed = 0;
        self.publish(Path::new(""));

        // Stage 1: Cross-root same-size candidates needing prehash + NTFS file identity.
        self.db.execute_batch(
            "DROP TABLE IF EXISTS temp.pre_queue;
             CREATE TEMP TABLE pre_queue AS
             SELECT path, bytes, mtime FROM items
             WHERE prehash IS NULL AND kind!='folder' AND bytes>0
               AND bytes IN (SELECT bytes FROM items WHERE kind!='folder' AND bytes>0 GROUP BY bytes HAVING count(*)>1)",
        )?;
        let pre_total: u64 = self
            .db
            .query_row("SELECT count(*) FROM temp.pre_queue", [], |r| r.get(0))?;
        self.stats.total = pre_total;

        let mut slice_buf = vec![0u8; PREHASH_SLICE];
        let mut id = 0i64;
        self.db.execute_batch("BEGIN")?;
        let mut pending = 0usize;

        loop {
            self.check()?;
            let next = self
                .db
                .prepare_cached("SELECT rowid,path,bytes,mtime FROM temp.pre_queue WHERE rowid>? ORDER BY rowid LIMIT 1")?
                .query_row([id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .optional()?;
            let Some((i, path, bytes, mtime)) = next else {
                break;
            };
            id = i;
            self.publish(Path::new(&path));

            let res = (|| -> Result<(String, Option<String>, (i64, i64, i64, i64))> {
                let mut f = fs::File::open(&path)?;
                let meta = f.metadata()?;
                if modified(&meta) != mtime || meta.len() as i64 != bytes {
                    bail!("文件在预哈希期间已变更")
                }
                let ident = file_identity(&f);
                let mut h = blake3::Hasher::new();

                if bytes as usize <= PREHASH_SLICE * 2 {
                    let mut all = Vec::with_capacity(bytes as usize);
                    f.read_to_end(&mut all)?;
                    h.update(&all);
                    let digest = h.finalize().to_string();
                    Ok((digest.clone(), Some(digest), ident))
                } else {
                    f.read_exact(&mut slice_buf)?;
                    h.update(&slice_buf);
                    f.seek(SeekFrom::End(-(PREHASH_SLICE as i64)))?;
                    f.read_exact(&mut slice_buf)?;
                    h.update(&slice_buf);
                    h.update(&bytes.to_le_bytes());
                    Ok((h.finalize().to_string(), None, ident))
                }
            })();

            match res {
                Ok((pre, maybe_digest, (vol, hi, lo, nlink))) => {
                    self.db
                        .prepare_cached(
                            "UPDATE items SET prehash=?1, digest=coalesce(?2, digest), vol_serial=?3, file_id_hi=?4, file_id_lo=?5, nlink=?6 WHERE path=?7",
                        )?
                        .execute(params![pre, maybe_digest, vol, hi, lo, nlink, path])?;
                }
                Err(err) => {
                    self.stats.errors += 1;
                    self.push_issue(Path::new(&path), "hash", "changed_during_hash", err.to_string());
                }
            }

            self.stats.processed += 1;
            pending += 1;
            if pending >= 256 {
                self.db.execute_batch("COMMIT; BEGIN")?;
                pending = 0;
            }
        }
        self.db.execute_batch("COMMIT")?;

        // Stage 2: Full stream hash only where (bytes, prehash) collides across distinct physical files.
        let phys_expr = "CASE WHEN vol_serial!=0 THEN printf('%d:%d:%d',vol_serial,file_id_hi,file_id_lo) ELSE path END";
        self.db.execute_batch(&format!(
            "DROP TABLE IF EXISTS temp.full_queue;
             CREATE TEMP TABLE full_queue AS
             SELECT path, bytes, mtime FROM items
             WHERE digest IS NULL AND prehash IS NOT NULL AND kind!='folder' AND bytes>0
               AND (bytes, prehash) IN (
                   SELECT bytes, prehash FROM items
                   WHERE prehash IS NOT NULL AND kind!='folder' AND bytes>0
                   GROUP BY bytes, prehash
                   HAVING count(DISTINCT {phys_expr}) > 1
               )"
        ))?;
        let full_total: u64 = self
            .db
            .query_row("SELECT count(*) FROM temp.full_queue", [], |r| r.get(0))?;
        self.stats.processed = 0;
        self.stats.total = full_total;

        let mut buf = vec![0u8; 256 * 1024];
        id = 0;
        pending = 0;
        self.db.execute_batch("BEGIN")?;

        loop {
            self.check()?;
            let next = self
                .db
                .prepare_cached("SELECT rowid,path,bytes,mtime FROM temp.full_queue WHERE rowid>? ORDER BY rowid LIMIT 1")?
                .query_row([id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .optional()?;
            let Some((i, path, bytes, mtime)) = next else {
                break;
            };
            id = i;
            self.publish(Path::new(&path));

            let digest = (|| -> Result<String> {
                let mut f = fs::File::open(&path)?;
                let meta = f.metadata()?;
                if modified(&meta) != mtime || meta.len() as i64 != bytes {
                    bail!("文件在哈希期间已变更")
                }
                let mut h = blake3::Hasher::new();
                loop {
                    self.check()?;
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    h.update(&buf[..n]);
                }
                if modified(&f.metadata()?) != mtime {
                    bail!("文件在哈希期间已变更")
                }
                Ok(h.finalize().to_string())
            })();

            match digest {
                Ok(d) => {
                    self.db
                        .prepare_cached("UPDATE items SET digest=?1 WHERE path=?2")?
                        .execute(params![d, path])?;
                }
                Err(err) if self.e.stop.load(Ordering::Relaxed) => return Err(err),
                Err(err) => {
                    self.stats.errors += 1;
                    self.push_issue(Path::new(&path), "hash", "changed_during_hash", err.to_string());
                }
            }
            self.stats.processed += 1;
            pending += 1;
            if pending >= 128 {
                self.db.execute_batch("COMMIT; BEGIN")?;
                pending = 0;
            }
        }
        self.db.execute_batch("COMMIT")?;
        Ok(())
    }

    fn images(&mut self) -> Result<()> {
        self.stats.phase = "images".into();
        self.stats.processed = 0;
        self.stats.total = self.db.query_row(
            "SELECT count(*) FROM items WHERE root=? AND kind='image' AND ext NOT IN ('svg','heic','heif','avif')",
            [&self.root],
            |r| r.get(0),
        )?;
        let hasher = image_hasher::HasherConfig::new()
            .hash_size(8, 8)
            .to_hasher();
        let mut bands: HashMap<(u8, u16), Vec<usize>> = HashMap::new();
        // Store compact (rowid, phash, digest_fp) in memory instead of full path Strings.
        let mut pics: Vec<(i64, u64, Option<u64>)> = vec![];
        let mut id = 0i64;
        self.db.execute_batch("BEGIN")?;
        let mut pending = 0usize;

        loop {
            self.check()?;
            let row = self
                .db
                .prepare_cached(
                    "SELECT rowid,path,phash,digest FROM items WHERE rowid>? AND root=? AND kind='image' AND ext NOT IN ('svg','heic','heif','avif') ORDER BY rowid LIMIT 1",
                )?
                .query_row(params![id, self.root], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .optional()?;
            let Some((next, path, prior, digest)) = row else {
                break;
            };
            id = next;
            self.stats.processed += 1;
            self.publish(Path::new(&path));
            let hash = if let Some(v) = prior {
                v as u64
            } else {
                let img = match media::decode(Path::new(&path)) {
                    Ok(img) => img,
                    Err(err) => {
                        self.stats.errors += 1;
                        self.push_issue(Path::new(&path), "images", "decode_error", err.to_string());
                        continue;
                    }
                };
                let v = u64::from_le_bytes(hasher.hash_image(&img).as_bytes().try_into()?);
                self.db
                    .prepare_cached("UPDATE items SET phash=? WHERE rowid=?")?
                    .execute(params![v as i64, id])?;
                v
            };

            let digest_fp = digest
                .as_deref()
                .map(|d| *blake3::hash(d.as_bytes()).as_bytes())
                .map(|b| u64::from_le_bytes(b[..8].try_into().unwrap()));

            let mut best = None;
            for part in 0..4 {
                let list = bands
                    .entry((part, (hash >> (part * 16)) as u16))
                    .or_default();
                for &idx in list.iter().rev().take(96) {
                    let (_, other, d_fp) = &pics[idx];
                    if digest_fp.is_some() && &digest_fp == d_fp {
                        continue;
                    }
                    let distance = (hash ^ other).count_ones();
                    if distance <= 3 && best.is_none_or(|(v, _)| v > distance) {
                        best = Some((distance, idx));
                    }
                }
                list.push(pics.len());
            }
            if let Some((dist, idx)) = best {
                let other_rowid = pics[idx].0;
                if let Some(other_path) = self
                    .db
                    .prepare_cached("SELECT path FROM items WHERE rowid=?")?
                    .query_row([other_rowid], |r| r.get::<_, String>(0))
                    .optional()?
                {
                    self.db
                        .prepare_cached("INSERT OR REPLACE INTO similar VALUES (?,?,?,?)")?
                        .execute(params![path, other_path, dist, self.root])?;
                }
            }
            pics.push((id, hash, digest_fp));
            pending += 1;
            if pending >= 256 {
                self.db.execute_batch("COMMIT; BEGIN")?;
                pending = 0;
            }
        }
        self.db.execute_batch("COMMIT")?;
        Ok(())
    }
}

pub fn run(e: &Engine, path: &str, opt: Options) -> Result<()> {
    let p = folder(path)?;
    if p.starts_with(e.db.parent().unwrap()) {
        bail!("不能扫描栖序自身的数据目录")
    }
    let root = path_string(&p);
    let db = connect(e)?;
    for other in db
        .prepare("SELECT path FROM roots")?
        .query_map([], |r| r.get::<_, String>(0))?
    {
        let other = other?;
        let a = PathBuf::from(other.to_lowercase());
        let b = PathBuf::from(root.to_lowercase());
        if other != root && (a.starts_with(&b) || b.starts_with(&a)) {
            bail!("与现有扫描范围 {other} 重叠，请先在设置里移除对应索引")
        }
    }

    // Clear any leftover staging rows for this root; never downgrade existing complete=1 before commit.
    db.execute("DELETE FROM items_stage WHERE root=?", [&root])?;

    let gen = now();
    let mut scan = Scan {
        e,
        db,
        root: root.clone(),
        gen,
        stats: Progress {
            phase: "walk".into(),
            root: root.clone(),
            ..Default::default()
        },
        skip: opt
            .skip
            .split([',', '，', '\n'])
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect(),
        issues: Vec::new(),
        projects: Vec::new(),
        artifacts: Vec::new(),
        unreadable_dirs: Vec::new(),
    };

    // Pipelined producer-consumer staging write: directory walker -> bounded channel -> writer thread.
    let (tx, rx) = mpsc::sync_channel::<StagedRow>(4096);
    let writer_db = connect(e)?;
    let writer_root = root.clone();
    let writer = std::thread::spawn(move || -> Result<()> {
        let mut count = 0usize;
        writer_db.execute_batch("BEGIN")?;
        let write_loop = (|| -> Result<()> {
            let mut stmt = writer_db.prepare_cached(
                "INSERT OR REPLACE INTO items_stage(path,root,parent,name,ext,kind,bytes,mtime,gen,empty,project)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for row in rx {
                stmt.execute(params![
                    row.item.path,
                    writer_root,
                    row.parent,
                    row.item.name,
                    row.item.ext,
                    row.item.kind,
                    row.item.bytes,
                    row.item.mtime,
                    gen,
                    row.empty,
                    row.project
                ])?;
                count += 1;
                if count >= 2048 {
                    drop(stmt);
                    writer_db.execute_batch("COMMIT; BEGIN")?;
                    stmt = writer_db.prepare_cached(
                        "INSERT OR REPLACE INTO items_stage(path,root,parent,name,ext,kind,bytes,mtime,gen,empty,project)
                         VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                    )?;
                    count = 0;
                }
            }
            Ok(())
        })();
        match write_loop {
            Ok(()) => writer_db.execute_batch("COMMIT")?,
            Err(err) => {
                let _ = writer_db.execute_batch("ROLLBACK");
                return Err(err);
            }
        }
        Ok(())
    });

    let walk_res = scan.walk(&p, 0, &tx, None, None, false);
    drop(tx);
    let write_res = writer
        .join()
        .map_err(|_| anyhow::anyhow!("索引写入线程崩溃"))?;

    let (size, _, project, last) = match (walk_res, write_res) {
        (Ok(summary), Ok(())) => summary,
        (Err(err), _) | (_, Err(err)) => {
            let _ = scan.db.execute("DELETE FROM items_stage WHERE root=?", [&root]);
            let _ = scan.db.execute(
                "UPDATE roots SET last_error=?1 WHERE path=?2",
                params![err.to_string(), root],
            );
            return Err(err);
        }
    };
    scan.check()?;

    // Atomic single-transaction swap from items_stage -> items.
    scan.db.execute_batch("BEGIN IMMEDIATE")?;
    let swap_res = (|| -> Result<()> {
        scan.db.execute(
            "INSERT OR IGNORE INTO roots(path,complete) VALUES(?,0)",
            [&root],
        )?;
        scan.db.execute(
            "INSERT OR REPLACE INTO scan_rules(root,skip_names) VALUES(?,?)",
            params![root, opt.skip],
        )?;

        // Preserve previously indexed items under unreadable directories (P0+P1 exception isolation).
        for udir in &scan.unreadable_dirs {
            let prefix = format!("{udir}\\");
            let end = format!("{udir}]");
            scan.db.execute(
                "INSERT OR IGNORE INTO items_stage(
                    path,root,parent,name,ext,kind,bytes,mtime,gen,empty,digest,prehash,phash,project,vol_serial,file_id_hi,file_id_lo,nlink
                 )
                 SELECT path,root,parent,name,ext,kind,bytes,mtime,gen,empty,digest,prehash,phash,project,vol_serial,file_id_hi,file_id_lo,nlink
                 FROM items
                 WHERE root=?1 AND (path=?2 OR (path>=?3 AND path<?4))",
                params![root, udir, prefix, end],
            )?;
        }

        // Reuse cached prehash/digest/phash/file_id from prior items where (bytes, mtime) unchanged.
        scan.db.execute(
            "UPDATE items_stage SET
                prehash   = (SELECT i.prehash FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime),
                digest    = (SELECT i.digest  FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime),
                phash     = (SELECT i.phash   FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime),
                vol_serial= coalesce((SELECT i.vol_serial FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime), 0),
                file_id_hi= coalesce((SELECT i.file_id_hi FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime), 0),
                file_id_lo= coalesce((SELECT i.file_id_lo FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime), 0),
                nlink     = coalesce((SELECT i.nlink      FROM items i WHERE i.path=items_stage.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=items_stage.bytes AND i.mtime=items_stage.mtime), 1)
             WHERE root=?1",
            [&root],
        )?;

        let updated: u64 = scan.db.query_row(
            "SELECT count(*) FROM items_stage s
             WHERE s.root=?1 AND s.kind!='folder'
               AND NOT EXISTS (
                   SELECT 1 FROM items i
                   WHERE i.path=s.path AND i.kind!='folder' AND i.mtime!=0 AND i.bytes=s.bytes AND i.mtime=s.mtime
               )",
            [&root],
            |r| r.get(0),
        )?;
        scan.stats.updated = updated;

        scan.db.execute("DELETE FROM similar WHERE root=?", [&root])?;
        scan.db.execute("DELETE FROM items WHERE root=?", [&root])?;
        scan.db.execute(
            "INSERT INTO items(path,root,parent,name,ext,kind,bytes,mtime,gen,empty,digest,prehash,phash,project,vol_serial,file_id_hi,file_id_lo,nlink)
             SELECT path,root,parent,name,ext,kind,bytes,mtime,gen,empty,digest,prehash,phash,project,vol_serial,file_id_hi,file_id_lo,nlink
             FROM items_stage WHERE root=?",
            [&root],
        )?;
        scan.db.execute("DELETE FROM items_stage WHERE root=?", [&root])?;

        scan.db.execute("DELETE FROM root_projects WHERE root=?", [&root])?;
        if let Some(marker) = project {
            let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
            scan.db.execute(
                "INSERT INTO root_projects VALUES(?,?,?,?,?)",
                params![root, name, marker, last, size],
            )?;
        }

        projects::commit_scan_projects(
            &scan.db,
            &root,
            scan.gen,
            now(),
            &mut scan.projects,
            &mut scan.artifacts,
            &scan.unreadable_dirs,
        )?;

        Ok(())
    })();

    if let Err(err) = swap_res {
        let _ = scan.db.execute_batch("ROLLBACK");
        let _ = scan.db.execute("DELETE FROM items_stage WHERE root=?", [&root]);
        return Err(err);
    }
    scan.db.execute_batch("COMMIT")?;

    if opt.duplicates {
        scan.hash()?;
    }
    if opt.images {
        scan.images()?;
    }
    scan.check()?;

    scan.db.execute_batch("BEGIN IMMEDIATE")?;
    scan.db.execute("DELETE FROM scan_issues WHERE root=?", [&root])?;
    {
        let mut stmt = scan.db.prepare(
            "INSERT INTO scan_issues(root,path,stage,kind,message) VALUES(?,?,?,?,?)",
        )?;
        for issue in &scan.issues {
            stmt.execute(params![root, issue.path, issue.stage, issue.kind, issue.message])?;
        }
    }
    scan.db.execute(
        "UPDATE roots SET last=?,active_gen=?,complete=1,dirty=0,errors=?,skipped=?,last_error='' WHERE path=?",
        params![now(), scan.gen, scan.stats.errors, scan.stats.skipped, root],
    )?;
    scan.db.execute_batch("COMMIT; PRAGMA optimize")?;

    if let Some(marker) = project {
        scan.stats.message = format!("根目录可能是 {} 项目", marker);
    }
    scan.publish(&p);
    Ok(())
}
