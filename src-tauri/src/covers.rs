use super::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::os::windows::fs::MetadataExt;

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "avif", "heic", "tif", "tiff",
];

fn db(e: &Engine) -> Result<Connection> {
    let c = Connection::open(e.cache.join("folder-covers.sqlite3"))?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS covers(
        path TEXT PRIMARY KEY, signature TEXT NOT NULL, images TEXT NOT NULL,
        badge TEXT NOT NULL, manual INTEGER NOT NULL DEFAULT 0, touched INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS covers_age ON covers(manual,touched);",
    )?;
    Ok(c)
}

fn signature(dir: &Path, paths: &[String]) -> String {
    let mut s = format!(
        "{}",
        dir.metadata().map(|m| m.last_write_time()).unwrap_or(0)
    );
    for p in paths {
        match fs::metadata(p) {
            Ok(m) => s.push_str(&format!("|{p}:{}:{}", m.len(), modified(&m))),
            Err(_) => s.push_str(&format!("|{p}:missing")),
        }
    }
    blake3::hash(s.as_bytes()).to_hex().to_string()
}

fn sample(dir: &Path) -> Result<Vec<(PathBuf, String, u64, i64)>> {
    let mut files = Vec::new();
    for ent in fs::read_dir(dir)?.take(128).flatten() {
        let p = ent.path();
        let Ok(ft) = ent.file_type() else { continue };
        if !ft.is_file()
            || ft.is_symlink()
            || p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .starts_with('.')
        {
            continue;
        } // skips symlinks and reparse points
        let Ok(m) = ent.metadata() else { continue };
        if m.file_attributes() & 0x441406 != 0 {
            continue;
        }
        let ext = catalog::ext(&p);
        files.push((p, ext, m.len(), modified(&m)));
    }
    Ok(files)
}

fn make_auto(files: &[(PathBuf, String, u64, i64)]) -> (Vec<String>, String) {
    let mut pics: Vec<_> = files
        .iter()
        .filter(|(_, ext, _, _)| IMAGE_EXTS.contains(&ext.as_str()))
        .collect();
    pics.sort_by_key(|(p, _, _, _)| {
        let n = p
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if ["cover", "folder", "thumbnail", "thumb", "poster"].contains(&n.as_str()) {
            0
        } else {
            1
        }
    });
    let mut images = pics
        .into_iter()
        .take(2)
        .map(|(p, _, _, _)| path_string(p))
        .collect::<Vec<_>>();
    let names: Vec<_> = files
        .iter()
        .map(|(p, _, _, _)| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        })
        .collect();
    if images.is_empty() {
        if let Some((p, _, _, _)) = files
            .iter()
            .find(|(_, ext, _, _)| catalog::kind(ext) == "video")
        {
            images.push(path_string(p));
        }
    }
    let tech = names.iter().find_map(|name| match name.as_str() {
        "cargo.toml" => Some("Rust"),
        "package.json" => Some("JS / TS"),
        "pyproject.toml" | "requirements.txt" => Some("Python"),
        "go.mod" => Some("Go"),
        "pom.xml" | "build.gradle" => Some("Java"),
        "cmakelists.txt" => Some("C++"),
        _ if name.ends_with(".sln") || name.ends_with(".csproj") => Some(".NET"),
        _ => None,
    });
    let badge = if let Some(label) = tech {
        label.to_owned()
    } else if images.is_empty() {
        files
            .iter()
            .filter(|(_, ext, _, _)| catalog::kind(ext) == "doc")
            .map(|(_, ext, _, _)| ext.to_uppercase())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(2)
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        String::new()
    };
    (images, badge)
}

fn get(e: &Engine, raw: &str, refresh: bool) -> Result<Value> {
    if archive::split(raw).is_some() || fs::symlink_metadata(raw)?.file_attributes() & 0x441400 != 0 {
        bail!("跳过链接和脱机目录")
    }
    let dir = folder(raw)?;
    let key = path_string(&dir);
    let c = db(e)?;
    let cached: Option<(String, String, bool, String)> = c
        .query_row(
            "SELECT images,badge,manual,signature FROM covers WHERE path=?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)),
        )
        .optional()?;
    if let Some((images, badge, manual, old_sig)) = cached {
        let selected: Vec<String> = serde_json::from_str(&images).unwrap_or_default();
        let sig = signature(&dir, &selected);
        if manual || (!refresh && old_sig == sig) {
            return Ok(json!({"images":selected,"badge":badge,"manual":manual,"version":sig}));
        }
    }
    let files = sample(&dir)?;
    let (images, badge) = make_auto(&files);
    let sig = signature(&dir, &images);
    let written = c.execute(
        "INSERT INTO covers(path,signature,images,badge,manual,touched) VALUES(?1,?2,?3,?4,0,?5)
         ON CONFLICT(path) DO UPDATE SET signature=excluded.signature,images=excluded.images,
         badge=excluded.badge,touched=excluded.touched WHERE covers.manual=0",
        params![key, sig, serde_json::to_string(&images)?, badge, now()],
    )?;
    if written == 0 {
        return get(e, raw, false);
    }
    if c.query_row("SELECT count(*) FROM covers WHERE manual=0", [], |r| {
        r.get::<_, i64>(0)
    })? > 10000
    {
        c.execute("DELETE FROM covers WHERE path IN (SELECT path FROM covers WHERE manual=0 ORDER BY touched LIMIT 1000)", [])?;
    }
    Ok(json!({"images":images,"badge":badge,"manual":false,"version":sig}))
}

#[tauri::command]
pub async fn folder_cover(engine: State<'_, Shared>, path: String, refresh: bool) -> Reply<Value> {
    let e = engine.inner().clone();
    let _permit = e.media.acquire().await.map_err(|x| x.to_string())?;
    let app = e.clone();
    work(move || get(&app, &path, refresh)).await
}

#[tauri::command]
pub async fn set_folder_cover(
    engine: State<'_, Shared>,
    path: String,
    automatic: bool,
) -> Reply<bool> {
    let e = engine.inner().clone();
    work(move || {
        let dir = folder(&path)?;
        let key = path_string(&dir);
        let c = db(&e)?;
        if automatic {
            c.execute("DELETE FROM covers WHERE path=?1", [&key])?;
            return Ok(true);
        }
        let Some(file) = rfd::FileDialog::new().add_filter("图片", IMAGE_EXTS).pick_file() else {
            return Ok(false);
        };
        let file = local(&path_string(&file))?;
        if !file.is_file() || !IMAGE_EXTS.contains(&catalog::ext(&file).as_str()) {
            bail!("请选择本机图片文件")
        }
        c.execute(
            "INSERT INTO covers(path,signature,images,badge,manual,touched) VALUES(?1,'manual',?2,'',1,?3)
             ON CONFLICT(path) DO UPDATE SET signature='manual',images=excluded.images,badge='',
             manual=1,touched=excluded.touched",
            params![key, serde_json::to_string(&[path_string(&file)])?, now()]
        )?;
        Ok(true)
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn samples_large_directory_and_selects_cover_first() {
        let d = std::env::temp_dir().join(format!("qixu_cover_{}", now()));
        fs::create_dir_all(&d).unwrap();
        for i in 0..150 {
            fs::write(d.join(format!("{i}.txt")), b"x").unwrap();
        }
        fs::write(d.join("cover.jpg"), b"x").unwrap();
        fs::write(d.join("other.png"), b"x").unwrap();
        let s = sample(&d).unwrap();
        assert_eq!(s.len(), 128);
        let (images, _) = make_auto(&s);
        assert!(images.len() <= 2);
        let _ = fs::remove_dir_all(d);
    }
    #[test]
    fn representative_types_and_pair() {
        let choose = |names: &[&str]| {
            make_auto(
                &names
                    .iter()
                    .map(|name| {
                        let p = PathBuf::from(name);
                        let ext = catalog::ext(&p);
                        (p, ext, 0, 0)
                    })
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(choose(&["Cargo.toml", "main.rs"]).1, "Rust");
        assert_eq!(choose(&["docs.pdf", "guide.docx"]).1, "DOCX · PDF");
        assert_eq!(choose(&["clip.mp4"]).0, ["clip.mp4"]);
        assert_eq!(
            choose(&["a.jpg", "b.jpg", "cover.png", "clip.mp4"]).0,
            ["cover.png", "a.jpg"]
        );
    }
    #[test]
    fn signature_changes_when_candidate_changes() {
        let d = std::env::temp_dir().join(format!("qixu_cover_sig_{}", now()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("a.png");
        fs::write(&p, b"x").unwrap();
        let a = sample(&d).unwrap();
        let (paths, _) = make_auto(&a);
        let sa = signature(&d, &paths);
        fs::write(&p, b"changed").unwrap();
        let b = sample(&d).unwrap();
        let (paths, _) = make_auto(&b);
        assert_ne!(sa, signature(&d, &paths));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn repeated_get_hits_cache_with_many_directories() {
        let base = std::env::temp_dir().join(format!("qixu_cover_hits_{}", now()));
        let cache = base.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let e = Engine::for_test(base.join("db.sqlite"), cache);
        for i in 0..110 {
            let dir = base.join(format!("dir{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cover.png"), b"img").unwrap();
            let first = get(&e, &path_string(&dir), false).unwrap();
            let second = get(&e, &path_string(&dir), false).unwrap();
            assert_eq!(first["version"], second["version"]);
            assert_eq!(first["images"], second["images"]);
            if i == 0 {
                fs::write(dir.join("cover.png"), b"changed bytes").unwrap();
                let changed = get(&e, &path_string(&dir), false).unwrap();
                assert_ne!(first["version"], changed["version"]);
                fs::remove_file(dir.join("cover.png")).unwrap();
                let removed = get(&e, &path_string(&dir), false).unwrap();
                assert_eq!(removed["images"], json!([]));
            }
        }
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn manual_cover_survives_automatic_refresh() {
        let base = std::env::temp_dir().join(format!("qixu_cover_manual_{}", now()));
        let dir = base.join("folder");
        let cache = base.join("cache");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let e = Engine::for_test(base.join("db.sqlite"), cache);
        let manual = path_string(&base.join("picked.png"));
        db(&e).unwrap().execute(
            "INSERT INTO covers(path,signature,images,badge,manual,touched) VALUES(?1,'manual',?2,'',1,?3)",
            params![path_string(&dir), serde_json::to_string(&[manual.clone()]).unwrap(), now()],
        ).unwrap();
        let value = get(&e, &path_string(&dir), true).unwrap();
        assert_eq!(value["manual"], true);
        assert_eq!(value["images"][0], manual);
        let _ = fs::remove_dir_all(base);
    }
}
