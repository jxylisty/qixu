use super::*;
use rusqlite::{params, Connection, Row};
use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;

pub fn connect(e: &Engine) -> Result<Connection> {
    let c = Connection::open(&e.db)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; PRAGMA temp_store=FILE;")?;
    Ok(c)
}
pub fn init(e: &Engine) -> Result<()> {
    connect(e)?.execute_batch("
    PRAGMA journal_mode=WAL;
    CREATE TABLE IF NOT EXISTS roots(path TEXT PRIMARY KEY,last INTEGER DEFAULT 0,complete INTEGER DEFAULT 0,errors INTEGER DEFAULT 0,skipped INTEGER DEFAULT 0);
    CREATE TABLE IF NOT EXISTS scan_rules(root TEXT PRIMARY KEY REFERENCES roots(path) ON DELETE CASCADE, skip_names TEXT);
    CREATE TABLE IF NOT EXISTS root_projects(root TEXT PRIMARY KEY REFERENCES roots(path) ON DELETE CASCADE,
      name TEXT,project TEXT,mtime INTEGER,bytes INTEGER);
    CREATE TABLE IF NOT EXISTS items(
        path TEXT PRIMARY KEY, root TEXT NOT NULL REFERENCES roots(path) ON DELETE CASCADE,
        parent TEXT NOT NULL,name TEXT NOT NULL,ext TEXT NOT NULL,kind TEXT NOT NULL,
        bytes INTEGER NOT NULL,mtime INTEGER NOT NULL,gen INTEGER NOT NULL,
        empty INTEGER DEFAULT 0,digest TEXT,phash INTEGER,project TEXT);
    CREATE INDEX IF NOT EXISTS by_root ON items(root,gen);
    CREATE INDEX IF NOT EXISTS by_parent ON items(parent);
    CREATE INDEX IF NOT EXISTS by_type ON items(kind,bytes);
    CREATE INDEX IF NOT EXISTS scan_images ON items(root) WHERE kind='image';
    CREATE INDEX IF NOT EXISTS by_size ON items(bytes);
    CREATE INDEX IF NOT EXISTS by_time ON items(mtime);
    CREATE INDEX IF NOT EXISTS by_hash ON items(digest) WHERE digest IS NOT NULL;
    CREATE INDEX IF NOT EXISTS by_name ON items(name COLLATE NOCASE);
    CREATE TABLE IF NOT EXISTS similar(a TEXT,b TEXT,distance INTEGER,root TEXT REFERENCES roots(path) ON DELETE CASCADE,PRIMARY KEY(a,b));")?;
    Ok(())
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}
pub fn kind(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic" | "tiff"
        | "tif" | "ico" | "jfif" | "heif" => "image",
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "flv" | "webm" | "m4v" | "mts" | "m2ts" | "mpg"
        | "mpeg" | "3gp" => "video",
        "wav" | "flac" | "aac" | "mp3" | "m4a" | "ogg" | "wma" | "opus" => "audio",
        "pdf" | "txt" | "md" | "markdown" | "xlsx" | "xls" | "docx" | "doc" | "pptx" | "ppt"
        | "rtf" | "csv" | "epub" | "odt" | "log" | "tsv" => "doc",
        "rs" | "js" | "jsx" | "py" | "go" | "cpp" | "cs" | "h" | "c" | "java" | "kt" | "php"
        | "sql" | "sh" | "ts" | "tsx" | "vue" | "json" | "xml" | "html" | "css" | "scss"
        | "less" | "yaml" | "yml" | "toml" | "ini" | "ps1" | "bat" | "rb" | "swift" | "lua"
        | "lock" => "code",
        "zip" | "rar" | "7z" | "gz" | "tar" | "bz2" | "xz" | "tgz" | "zst" | "iso" => "archive",
        "exe" | "msi" | "msix" | "apk" | "dmg" | "appx" => "app",
        _ => "other",
    }
}
#[derive(Serialize, Clone)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub ext: String,
    pub kind: String,
    pub bytes: i64,
    pub mtime: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}
impl Item {
    pub fn new(p: &Path, m: &fs::Metadata) -> Self {
        let ext = if m.is_dir() { String::new() } else { ext(p) };
        Self {
            path: path_string(p),
            name: p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            kind: if m.is_dir() { "folder" } else { kind(&ext) }.into(),
            ext,
            bytes: if m.is_dir() { 0 } else { m.len() as i64 },
            mtime: modified(m),
            note: String::new(),
        }
    }
}
fn row(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        path: r.get(0)?,
        name: r.get(1)?,
        ext: r.get(2)?,
        kind: r.get(3)?,
        bytes: r.get(4)?,
        mtime: r.get(5)?,
        note: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
    })
}
#[derive(Default)]
pub struct Snapshot {
    key: String,
    path: String,
    items: Vec<Item>,
    indices: Vec<usize>,
    counts: BTreeMap<String, usize>,
    errors: usize,
    sort_key: String,
}
#[derive(Deserialize)]
pub struct Query {
    path: String,
    term: String,
    filter: String,
    sort: String,
    desc: bool,
    offset: usize,
    indexed: bool,
    hidden: bool,
    revision: u64,
}
pub fn browse(e: &Engine, q: Query) -> Result<Value> {
    let term = q.term.trim().to_lowercase();
    let dir = if q.desc { "DESC" } else { "ASC" };
    let order = match q.sort.as_str() {
        "kind" => "ext COLLATE NOCASE",
        "bytes" => "bytes",
        "mtime" => "mtime",
        _ => "name COLLATE NOCASE",
    };
    if q.indexed {
        let c = connect(e)?;
        let where_sql = "(?1='' OR instr(lower(name),?1)>0) AND (?2='' OR kind=?2)";
        let count: i64 = c.query_row(
            &format!("SELECT count(*) FROM items WHERE {where_sql}"),
            params![term, q.filter],
            |r| r.get(0),
        )?;
        let sql=format!("SELECT path,name,ext,kind,bytes,mtime,project FROM items WHERE {where_sql} ORDER BY {order} {dir},path LIMIT 120 OFFSET ?3");
        let items = c
            .prepare(&sql)?
            .query_map(params![term, q.filter, q.offset], row)?
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(json!({"path":q.path,"count":count,"items":items,"counts":{},"errors":0}));
    }
    let key = format!("{}:{}:{}", q.path, q.hidden, q.revision);
    let mut snap = e.snapshot.lock().unwrap();
    if snap.key != key {
        let p = folder(&q.path)?;
        let mut next = Snapshot {
            key,
            path: path_string(&p),
            ..Default::default()
        };
        for entry in fs::read_dir(p)? {
            let Ok(d) = entry else {
                next.errors += 1;
                continue;
            };
            let Ok(m) = d.metadata() else {
                next.errors += 1;
                continue;
            };
            if !q.hidden
                && (m.file_attributes() & 6 != 0
                    || d.file_name().to_string_lossy().starts_with('.'))
            {
                continue;
            }
            next.items.push(Item::new(&d.path(), &m));
        }
        *snap = next;
    }
    let s = &mut *snap;
    let sk = format!("{order}:{dir}:{}:{term}", q.filter);
    if s.sort_key != sk {
        s.counts.clear();
        s.indices.clear();
        for (idx, it) in s.items.iter().enumerate() {
            if !term.is_empty() && !it.name.to_lowercase().contains(&term) {
                continue;
            }
            *s.counts.entry(it.kind.clone()).or_insert(0) += 1;
            if q.filter.is_empty() || it.kind == q.filter {
                s.indices.push(idx)
            }
        }
        s.indices.sort_by(|a, b| {
            let (a, b) = (&s.items[*a], &s.items[*b]);
            (b.kind == "folder")
                .cmp(&(a.kind == "folder"))
                .then_with(|| {
                    let cmp = match q.sort.as_str() {
                        "kind" => a.ext.cmp(&b.ext),
                        "bytes" => a.bytes.cmp(&b.bytes),
                        "mtime" => a.mtime.cmp(&b.mtime),
                        _ => std::cmp::Ordering::Equal,
                    }
                    .then_with(|| natord::compare_ignore_case(&a.name, &b.name));
                    if q.desc {
                        cmp.reverse()
                    } else {
                        cmp
                    }
                })
        });
        s.sort_key = sk
    }
    let items = s
        .indices
        .iter()
        .skip(q.offset)
        .take(120)
        .map(|&i| &s.items[i])
        .collect::<Vec<_>>();
    Ok(
        json!({"path":s.path,"count":s.indices.len(),"items":items,"counts":s.counts,"errors":s.errors}),
    )
}

pub fn report(e: &Engine, root: &str, section: &str, offset: i64) -> Result<Value> {
    let c = connect(e)?;
    let scope = "(?1='' OR root=?1)";
    let old = now() - 365 * 86400 * 1_000_000_000i64;
    if section == "summary" {
        let roots=c.prepare("SELECT path,last,complete,errors,skipped FROM roots ORDER BY last DESC")?
            .query_map([],|r|Ok(json!({"path":r.get::<_,String>(0)?,"last":r.get::<_,i64>(1)?,"complete":r.get::<_,bool>(2)?,"errors":r.get::<_,i64>(3)?,"skipped":r.get::<_,i64>(4)?})))?.collect::<Result<Vec<_>,_>>()?;
        let groups=c.prepare(&format!("SELECT kind,count(*),sum(bytes) FROM items WHERE {scope} GROUP BY kind ORDER BY sum(bytes) DESC"))?
            .query_map([root],|r|Ok(json!({"kind":r.get::<_,String>(0)?,"count":r.get::<_,i64>(1)?,"bytes":r.get::<_,i64>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
        let scalar = |expr: &str| -> Result<i64> { Ok(c.query_row(expr, [root], |r| r.get(0))?) };
        let count = |filter: &str| {
            scalar(&format!(
                "SELECT count(*) FROM items WHERE {scope} AND {filter}"
            ))
        };
        let (dups,saved):(i64,i64)=c.query_row(&format!("SELECT count(*),coalesce(sum((n-1)*bytes),0) FROM (SELECT count(*) n,bytes FROM items WHERE {scope} AND digest IS NOT NULL GROUP BY digest HAVING count(*)>1)"),[root],|r|Ok((r.get(0)?,r.get(1)?)))?;
        Ok(
            json!({"roots":roots,"groups":groups,"dups":dups,"saved":saved,"empty":count("empty=1")?,
            "old":count(&format!("kind!='folder' AND mtime BETWEEN 1 AND {old}"))?,
            "similar":scalar(&format!("SELECT count(*) FROM similar WHERE {scope}"))?,
            "projects":count("project IS NOT NULL")?+scalar(&format!("SELECT count(*) FROM root_projects WHERE {scope}"))?,
            "temporary":count("ext IN ('tmp','part','crdownload','bak')")?,
            "copies":count("kind!='folder' AND (name GLOB '* ([0-9])*.*' OR name LIKE '%副本%' OR name LIKE '% - copy%')")?}),
        )
    } else {
        let (filter,order,note)=match section{
            "large"=>("kind!='folder'","bytes DESC","NULL"),
            "folders"=>("kind='folder'","bytes DESC","NULL"),
            "empty"=>("empty=1","path","NULL"),
            "old"=>("kind!='folder' AND mtime BETWEEN 1 AND ?3","mtime","NULL"),
            "projects"=>("project IS NOT NULL","bytes DESC","project"),
            "temporary"=>("ext IN ('tmp','part','crdownload','bak')","bytes DESC","NULL"),
            "copies"=>("kind!='folder' AND (name GLOB '* ([0-9])*.*' OR name LIKE '%副本%' OR name LIKE '% - copy%')","name","NULL"),
            "dups"=>("digest IN (SELECT digest FROM items WHERE (?1='' OR root=?1) AND digest IS NOT NULL GROUP BY digest HAVING count(*)>1)","bytes DESC,digest,path","substr(digest,1,10)"),
            "similar"=>("1","distance","NULL"),
            k if ["image","video","doc","code","archive","audio","app","other"].contains(&k)=>("kind=?3","bytes DESC","NULL"),
            _=>bail!("未知分类")
        };
        let sql = if section == "similar" {
            format!("SELECT a,i.name,i.ext,i.kind,i.bytes,i.mtime,b FROM (SELECT * FROM similar WHERE {scope}) s JOIN items i ON i.path=s.a ORDER BY distance,a LIMIT 61 OFFSET ?2")
        } else if section == "projects" {
            format!("SELECT path,name,ext,kind,bytes,mtime,project FROM items WHERE {scope} AND project IS NOT NULL
                UNION ALL SELECT root,name,'','folder',bytes,mtime,project FROM root_projects WHERE {scope}
                ORDER BY bytes DESC,path LIMIT 61 OFFSET ?2")
        } else {
            format!("SELECT path,name,ext,kind,bytes,mtime,{note} FROM items WHERE {scope} AND {filter} ORDER BY {order},path LIMIT 61 OFFSET ?2")
        };
        let mut stmt = c.prepare(&sql)?;
        stmt.raw_bind_parameter(1, root)?;
        stmt.raw_bind_parameter(2, offset)?;
        if stmt.parameter_count() > 2 {
            if section == "old" {
                stmt.raw_bind_parameter(3, old)?
            } else {
                stmt.raw_bind_parameter(3, section)?
            }
        }
        let mut rows = stmt.raw_query();
        let mut items = vec![];
        while let Some(r) = rows.next()? {
            items.push(row(r)?)
        }
        let more = items.len() > 60;
        items.truncate(60);
        Ok(json!({"items":items,"more":more}))
    }
}

/// Publish both sides of a mutation in one transaction. Literal path boundaries
/// avoid matching siblings containing SQL wildcard characters.
pub fn sync_changes(e: &Engine, removed: &[PathBuf], added: &[PathBuf]) -> Result<()> {
    *e.snapshot.lock().unwrap() = Default::default();
    if removed.is_empty() && added.is_empty() {
        return Ok(());
    }
    let result = sync_index(e, removed, added);
    result.map_err(|err| anyhow::anyhow!("文件操作已执行，索引未完整同步，请重新扫描：{err}"))
}

fn sync_index(e: &Engine, removed: &[PathBuf], added: &[PathBuf]) -> Result<()> {
    let mut db = connect(e)?;
    let tx = db.transaction()?;
    let roots = tx
        .prepare(
            "SELECT path,coalesce(skip_names,'') FROM roots LEFT JOIN scan_rules ON root=path",
        )?
        .query_map([], |r| {
            Ok((
                PathBuf::from(r.get::<_, String>(0)?),
                r.get::<_, String>(1)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let gen = now();
    for (base, skip) in roots {
        let root = path_string(&base);
        let skip: Vec<_> = skip
            .split([',', '，', '\n'])
            .map(|s| s.trim().to_lowercase())
            .collect();
        let mut parents = std::collections::BTreeSet::new();
        for p in removed {
            if base.starts_with(p) {
                tx.execute("UPDATE roots SET complete=0 WHERE path=?", [&root])?;
                tx.execute("DELETE FROM root_projects WHERE root=?", [&root])?;
                tx.execute("DELETE FROM similar WHERE root=?", [&root])?;
                tx.execute("DELETE FROM items WHERE root=?", [&root])?;
                continue;
            }
            if !p.starts_with(&base) {
                continue;
            }
            let s = path_string(p);
            let prefix = format!("{s}\\");
            let end = format!("{s}]");
            tx.execute("DELETE FROM similar WHERE root=?1 AND (a=?2 OR b=?2 OR (a>=?3 AND a<?4) OR (b>=?3 AND b<?4))",params![root,s,prefix,end])?;
            tx.execute(
                "DELETE FROM items WHERE root=?1 AND (path=?2 OR (path>=?3 AND path<?4))",
                params![root, s, prefix, end],
            )?;
            if let Some(dir) = p.parent() {
                parents.insert(dir.to_path_buf());
            }
        }
        let mut stack = Vec::new();
        for p in added {
            if base.starts_with(p) && base.exists() {
                stack.push(base.clone());
                continue;
            }
            if p.starts_with(&base) {
                if let Some(dir) = p.parent() {
                    if dir != base
                        && !tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM items WHERE path=? AND kind='folder')",
                            [path_string(dir)],
                            |r| r.get::<_, bool>(0),
                        )?
                    {
                        continue;
                    }
                    parents.insert(dir.to_path_buf());
                }
                stack.push(p.clone());
            }
        }
        while let Some(p) = stack.pop() {
            let m = fs::symlink_metadata(&p)?;
            let item = Item::new(&p, &m);
            let name = item.name.to_lowercase();
            if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
                || p == e.db.parent().unwrap()
                || (p != base
                    && m.is_dir()
                    && (skip.contains(&name)
                        || matches!(name.as_str(), "$recycle.bin" | "system volume information")))
            {
                continue;
            }
            if p != base {
                tx.prepare_cached(
                    "INSERT OR REPLACE INTO items(path,root,parent,name,ext,kind,bytes,mtime,gen)
                   VALUES(?,?,?,?,?,?,?,?,?)",
                )?
                .execute(params![
                    item.path,
                    root,
                    path_string(p.parent().unwrap()),
                    item.name,
                    item.ext,
                    item.kind,
                    item.bytes,
                    item.mtime,
                    gen
                ])?;
            }
            if m.is_dir() {
                for entry in fs::read_dir(&p)? {
                    stack.push(entry?.path())
                }
                parents.insert(p);
            }
        }
        let mut dirs = std::collections::BTreeSet::new();
        for p in parents {
            for dir in p.ancestors().take_while(|a| a.starts_with(&base)) {
                if !dirs.insert(dir.to_path_buf()) {
                    break;
                }
            }
        }
        for dir in dirs.into_iter().rev() {
            let path = path_string(&dir);
            let (bytes,last):(i64,i64)=tx.prepare_cached("SELECT coalesce(sum(bytes),0),coalesce(max(mtime),0) FROM items WHERE parent=?")?
                .query_row([&path],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let mut empty = true;
            let mut marker = None;
            for entry in fs::read_dir(&dir)? {
                empty = false;
                marker = scan::project_marker(
                    &entry?.file_name().to_string_lossy().to_lowercase(),
                    marker,
                );
            }
            let mtime = last.max(modified(&fs::metadata(&dir)?));
            if dir == base {
                tx.execute("DELETE FROM root_projects WHERE root=?", [&root])?;
                if let Some(project) = marker {
                    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
                    tx.execute(
                        "INSERT INTO root_projects VALUES (?,?,?,?,?)",
                        params![root, name, project, mtime, bytes],
                    )?;
                }
            } else {
                tx.prepare_cached(
                    "UPDATE items SET bytes=?,mtime=?,empty=?,project=? WHERE path=?",
                )?
                .execute(params![bytes, mtime, empty, marker, path])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}
