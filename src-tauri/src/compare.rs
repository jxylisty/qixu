use super::*;
use serde::Serialize;
use std::{collections::BTreeMap, io::Read, os::windows::fs::MetadataExt};

#[derive(Serialize)]
struct Entry {
    name: String,
    kind: String,
    bytes: u64,
    mtime: i64,
}

fn entries(raw: &str) -> Result<BTreeMap<String, Entry>> {
    let p = folder(raw)?;
    let mut out = BTreeMap::new();
    for e in fs::read_dir(p)? {
        let e = e?;
        let m = fs::symlink_metadata(e.path())?;
        if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let ext = catalog::ext(&e.path());
        out.insert(
            name.clone(),
            Entry {
                name,
                kind: if m.is_dir() {
                    "folder".into()
                } else {
                    catalog::kind(&ext).into()
                },
                bytes: if m.is_dir() { 0 } else { m.len() },
                mtime: modified(&m),
            },
        );
    }
    Ok(out)
}

fn same_content(left: &Path, right: &Path) -> Result<Option<bool>> {
    let (Ok(a), Ok(b)) = (fs::symlink_metadata(left), fs::symlink_metadata(right)) else {
        return Ok(None);
    };
    let reparse = 0x400 | 0x1000 | 0x40000 | 0x400000;
    if !a.is_file()
        || !b.is_file()
        || a.file_attributes() & reparse != 0
        || b.file_attributes() & reparse != 0
    {
        return Ok(None);
    }
    if a.len() != b.len() {
        return Ok(Some(false));
    }
    fn hash(p: &Path) -> Result<blake3::Hash> {
        let mut f = fs::File::open(p)?;
        let mut h = blake3::Hasher::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(h.finalize())
    }
    Ok(Some(hash(left)? == hash(right)?))
}

#[tauri::command]
pub async fn compare_dirs(left: String, right: String, offset: usize) -> Reply<Value> {
    work(move || {
        let a = entries(&left)?;
        let b = entries(&right)?;
        let mut names = a.keys().chain(b.keys()).collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names.sort_by_cached_key(|n| n.to_lowercase());
        let rows = names
            .iter()
            .skip(offset)
            .take(200)
            .map(|&name| {
                let l = a.get(name);
                let r = b.get(name);
                let status = match (l, r) {
                    (None, Some(_)) => "仅右侧",
                    (Some(_), None) => "仅左侧",
                    (Some(x), Some(y)) if x.kind != y.kind => "类型不同",
                    (Some(x), Some(y)) if x.bytes != y.bytes || x.mtime != y.mtime => "属性不同",
                    _ => "属性相同",
                };
                json!({"name":name,"left":l,"right":r,"status":status})
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "left_count":a.len(), "right_count":b.len(),
            "left_bytes":a.values().map(|x|x.bytes).sum::<u64>(),
            "right_bytes":b.values().map(|x|x.bytes).sum::<u64>(),
            "total":names.len(), "items":rows
        }))
    })
    .await
}

#[tauri::command]
pub async fn compare_content(left: String, right: String, names: Vec<String>) -> Reply<Value> {
    work(move || {
        if names.len() > 100 {
            bail!("每次最多比较 100 个文件")
        }
        let a = folder(&left)?;
        let b = folder(&right)?;
        let mut result = Vec::new();
        for n in names {
            if n.contains(['\\', '/', ':']) || n == "." || n == ".." {
                bail!("无效文件名")
            }
            let x = a.join(&n);
            let y = b.join(&n);
            let equal = same_content(&x, &y)?;
            result.push(json!({"name":n,"equal":equal}));
        }
        Ok(json!(result))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn compares_real_directory_entries_and_file_bytes() {
        let base = std::env::temp_dir().join(format!(
            "qixu-compare-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let left = base.join("left");
        let right = base.join("right");
        fs::create_dir_all(&left).unwrap();
        fs::create_dir_all(&right).unwrap();
        fs::write(left.join("same.txt"), b"same").unwrap();
        fs::write(right.join("same.txt"), b"same").unwrap();
        fs::write(left.join("diff.txt"), b"left").unwrap();
        fs::write(right.join("diff.txt"), b"rght").unwrap();
        fs::write(left.join("left-only.txt"), b"x").unwrap();
        let report = tauri::async_runtime::block_on(compare_dirs(
            path_string(&left),
            path_string(&right),
            0,
        ))
        .unwrap();
        assert_eq!(report["total"], 3);
        assert_eq!(report["left_bytes"], 9);
        assert_eq!(report["right_bytes"], 8);
        assert!(report["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "left-only.txt" && r["status"] == "仅左侧"));
        let checked = tauri::async_runtime::block_on(compare_content(
            path_string(&left),
            path_string(&right),
            vec!["same.txt".into(), "diff.txt".into()],
        ))
        .unwrap();
        assert_eq!(checked[0]["equal"], true);
        assert_eq!(checked[1]["equal"], false);
        let a = entries(left.to_str().unwrap()).unwrap();
        let b = entries(right.to_str().unwrap()).unwrap();
        assert_eq!(a.len(), 3);
        assert_eq!(b.len(), 2);
        assert_eq!(
            same_content(&left.join("same.txt"), &right.join("same.txt")).unwrap(),
            Some(true)
        );
        assert_eq!(
            same_content(&left.join("diff.txt"), &right.join("diff.txt")).unwrap(),
            Some(false)
        );
        assert_eq!(
            same_content(&left.join("left-only.txt"), &right.join("left-only.txt")).unwrap(),
            None
        );
        fs::remove_dir_all(base).unwrap();
    }
}
