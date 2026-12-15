use super::*;
use catalog::{connect, Item};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::HashMap, io::Read, os::windows::fs::MetadataExt};

#[derive(Deserialize)]
pub struct Options {
    duplicates: bool,
    images: bool,
    skip: String,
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
struct Scan<'a> {
    e: &'a Engine,
    db: Connection,
    root: String,
    gen: i64,
    stats: Progress,
    pending: usize,
    skip: Vec<String>,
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
    fn batch(&mut self) -> Result<()> {
        self.pending += 1;
        if self.pending >= 512 {
            self.db.execute_batch("COMMIT; BEGIN")?;
            self.pending = 0;
        }
        Ok(())
    }
    fn record(
        &mut self,
        item: Item,
        parent: &str,
        empty: bool,
        project: Option<&str>,
    ) -> Result<()> {
        let prior = self
            .db
            .prepare_cached("SELECT bytes,mtime FROM items WHERE path=?1")?
            .query_row([&item.path], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .optional()?;
        if prior == Some((item.bytes, item.mtime)) && item.kind != "folder" && item.mtime != 0 {
            self.db
                .prepare_cached("UPDATE items SET gen=?1 WHERE path=?2")?
                .execute(params![self.gen, item.path])?;
        } else {
            self.db.prepare_cached("INSERT OR REPLACE INTO items(path,root,parent,name,ext,kind,bytes,mtime,gen,empty,project)
                VALUES(?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![item.path,self.root,parent,item.name,item.ext,item.kind,item.bytes,item.mtime,self.gen,empty,project])?;
            if item.kind != "folder" {
                self.stats.updated += 1;
            }
        }
        self.batch()
    }
    fn walk(&mut self, p: &Path, depth: u32) -> Result<(i64, bool, Option<&'static str>, i64)> {
        self.check()?;
        if depth > 200 {
            self.stats.skipped += 1;
            return Ok((0, false, None, 0));
        }
        let entries = match fs::read_dir(p) {
            Ok(entries) => entries,
            Err(err) if depth == 0 => return Err(err.into()),
            Err(_) => {
                self.stats.errors += 1;
                return Ok((0, false, None, 0));
            }
        };
        let parent = path_string(p);
        let mut size = 0;
        let mut empty = true;
        let mut project = None;
        let mut latest = 0;
        for entry in entries {
            self.check()?;
            empty = false;
            let Ok(d) = entry else {
                self.stats.errors += 1;
                continue;
            };
            let path = d.path();
            let Ok(m) = d.metadata() else {
                self.stats.errors += 1;
                continue;
            };
            let name = d.file_name().to_string_lossy().to_lowercase();
            project = project_marker(&name, project);
            if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
                || path == self.e.db.parent().unwrap()
                || (m.is_dir()
                    && (self.skip.contains(&name)
                        || matches!(name.as_str(), "$recycle.bin" | "system volume information")))
            {
                self.stats.skipped += 1;
                continue;
            }
            let mut item = Item::new(&path, &m);
            if m.is_dir() {
                self.stats.folders += 1;
                let (total, blank, marker, last) = self.walk(&path, depth + 1)?;
                size += total;
                item.bytes = total;
                item.mtime = item.mtime.max(last);
                latest = latest.max(item.mtime);
                self.record(item, &parent, blank, marker)?;
            } else {
                self.stats.files += 1;
                size += item.bytes;
                self.stats.bytes += item.bytes as u64;
                latest = latest.max(item.mtime);
                self.record(item, &parent, false, None)?;
            }
            if (self.stats.files + self.stats.folders) % 64 == 0 {
                self.publish(p)
            }
        }
        Ok((size, empty, project, latest))
    }
    fn hash(&mut self) -> Result<()> {
        self.stats.phase = "hash".into();
        self.stats.processed = 0;
        self.publish(Path::new(""));
        self.db.execute_batch("CREATE TEMP TABLE queue AS SELECT path,bytes,mtime FROM items
            WHERE digest IS NULL AND kind!='folder' AND bytes>0 AND bytes IN
            (SELECT bytes FROM items WHERE kind!='folder' AND bytes>0 GROUP BY bytes HAVING count(*)>1)")?;
        self.stats.total = self
            .db
            .query_row("SELECT count(*) FROM queue", [], |r| r.get(0))?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut id = 0;
        loop {
            self.check()?;
            let next = self
                .db
                .prepare_cached(
                    "SELECT rowid,path,bytes,mtime FROM queue WHERE rowid>? ORDER BY rowid LIMIT 1",
                )?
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
                    bail!("文件已变更")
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
                    bail!("文件已变更")
                }
                Ok(h.finalize().to_string())
            })();
            if let Ok(digest) = digest {
                self.db
                    .prepare_cached("UPDATE items SET digest=?1 WHERE path=?2")?
                    .execute(params![digest, path])?;
            } else {
                self.stats.errors += 1
            }
            self.stats.processed += 1;
            self.batch()?;
        }
        Ok(())
    }
    fn images(&mut self) -> Result<()> {
        self.stats.phase = "images".into();
        self.stats.processed = 0;
        self.stats.total=self.db.query_row("SELECT count(*) FROM items WHERE root=? AND kind='image' AND ext NOT IN ('svg','heic','heif','avif')",[&self.root],|r|r.get(0))?;
        let hasher = image_hasher::HasherConfig::new()
            .hash_size(8, 8)
            .to_hasher();
        let mut bands: HashMap<(u8, u16), Vec<usize>> = HashMap::new();
        let mut pics: Vec<(String, u64, Option<String>)> = vec![];
        let mut id = 0i64;
        loop {
            self.check()?;
            let row=self.db.prepare_cached("SELECT rowid,path,phash,digest FROM items WHERE rowid>? AND root=? AND kind='image' AND ext NOT IN ('svg','heic','heif','avif') ORDER BY rowid LIMIT 1")?
                .query_row(params![id,self.root],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,Option<String>>(3)?))).optional()?;
            let Some((next, path, prior, digest)) = row else {
                break;
            };
            id = next;
            self.stats.processed += 1;
            self.publish(Path::new(&path));
            let hash = if let Some(v) = prior {
                v as u64
            } else {
                let Ok(img) = media::decode(Path::new(&path)) else {
                    self.stats.errors += 1;
                    continue;
                };
                let v = u64::from_le_bytes(hasher.hash_image(&img).as_bytes().try_into()?);
                self.db
                    .prepare_cached("UPDATE items SET phash=? WHERE path=?")?
                    .execute(params![v as i64, path])?;
                v
            };
            // Only the closest candidate is retained. Bound comparisons on low-entropy images.
            let mut best = None;
            for part in 0..4 {
                let list = bands
                    .entry((part, (hash >> (part * 16)) as u16))
                    .or_default();
                for &idx in list.iter().rev().take(96) {
                    let (_, other, d) = &pics[idx];
                    if digest.is_some() && &digest == d {
                        continue;
                    }
                    let distance = (hash ^ other).count_ones();
                    if distance <= 3 && best.is_none_or(|(v, _)| v > distance) {
                        best = Some((distance, idx))
                    }
                }
                list.push(pics.len());
            }
            if let Some((dist, idx)) = best {
                self.db
                    .prepare_cached("INSERT OR REPLACE INTO similar VALUES (?,?,?,?)")?
                    .execute(params![path, pics[idx].0, dist, self.root])?;
            }
            pics.push((path, hash, digest));
            self.batch()?;
        }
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
    db.execute(
        "INSERT INTO roots(path,complete) VALUES(?,0) ON CONFLICT(path) DO UPDATE SET complete=0",
        [&root],
    )?;
    db.execute(
        "INSERT OR REPLACE INTO scan_rules(root,skip_names) VALUES(?,?)",
        params![root, opt.skip],
    )?;
    db.execute("DELETE FROM similar WHERE root=?", [&root])?;
    let mut scan = Scan {
        e,
        db,
        root: root.clone(),
        gen: now(),
        stats: Progress {
            phase: "walk".into(),
            root: root.clone(),
            ..Default::default()
        },
        pending: 0,
        skip: opt
            .skip
            .split([',', '，', '\n'])
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect(),
    };
    scan.db.execute_batch("BEGIN")?;
    let (size, _, project, last) = scan.walk(&p, 0)?;
    scan.check()?;
    scan.db
        .execute("DELETE FROM root_projects WHERE root=?", [&root])?;
    if let Some(marker) = project {
        let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
        scan.db.execute(
            "INSERT INTO root_projects VALUES(?,?,?,?,?)",
            params![root, name, marker, last, size],
        )?;
    }
    scan.db.execute(
        "DELETE FROM items WHERE root=? AND gen!=?",
        params![root, scan.gen],
    )?;
    scan.db.execute_batch("COMMIT; BEGIN")?;
    if opt.duplicates {
        scan.hash()?
    }
    if opt.images {
        scan.images()?
    }
    scan.check()?;
    scan.db.execute(
        "UPDATE roots SET last=?,complete=1,errors=?,skipped=? WHERE path=?",
        params![now(), scan.stats.errors, scan.stats.skipped, root],
    )?;
    scan.db.execute_batch("COMMIT; PRAGMA optimize")?;
    if let Some(marker) = project {
        scan.stats.message = format!("根目录可能是 {} 项目", marker)
    }
    scan.publish(&p);
    Ok(())
}
