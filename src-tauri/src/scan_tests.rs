use super::*;
use rusqlite::Connection;
use std::sync::atomic::Ordering;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "qixu_p0_{label}_{}_{}",
            std::process::id(),
            now()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn default_opt(duplicates: bool) -> scan::Options {
    scan::Options {
        duplicates,
        images: false,
        skip: "node_modules, .git".into(),
    }
}

fn setup_engine(base: &Path) -> Shared {
    let data_dir = base.join("qixu_data");
    let cache_dir = data_dir.join("thumbs");
    fs::create_dir_all(&cache_dir).unwrap();
    let e = Engine::for_test(data_dir.join("assets.sqlite3"), cache_dir);
    catalog::init(&e).unwrap();
    e
}

#[test]
fn test_cancel_preserves_previous_snapshot() {
    let tmp = TempDir::new("cancel");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), b"hello world").unwrap();
    fs::write(root.join("b.txt"), b"second file").unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();

    let db = catalog::connect(&e).unwrap();
    let before: i64 = db
        .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, 2);

    // Add a 3rd file, then trigger stop before second scan runs.
    fs::write(root.join("c.txt"), b"third file").unwrap();
    e.stop.store(true, Ordering::Relaxed);
    let err = scan::run(&e, &path_string(&root), default_opt(false));
    assert!(err.is_err());

    // Official items table must remain at the intact 2-file snapshot; items_stage must be empty.
    let after: i64 = db
        .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
        .unwrap();
    let staged: i64 = db
        .query_row("SELECT count(*) FROM items_stage", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, 2);
    assert_eq!(staged, 0);
}

#[test]
fn test_prehash_filters_same_size_different_content() {
    let tmp = TempDir::new("prehash");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();

    // Create two 64 KB files (> 32 KB threshold) with same size but different first bytes.
    let mut f1 = vec![0xAAu8; 64 * 1024];
    let mut f2 = vec![0xAAu8; 64 * 1024];
    f1[0] = 0x01;
    f2[0] = 0x02;
    fs::write(root.join("one.bin"), &f1).unwrap();
    fs::write(root.join("two.bin"), &f2).unwrap();

    scan::run(&e, &path_string(&root), default_opt(true)).unwrap();

    let db = catalog::connect(&e).unwrap();
    let full_hashed: i64 = db
        .query_row(
            "SELECT count(*) FROM items WHERE digest IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let pre_hashed: i64 = db
        .query_row(
            "SELECT count(*) FROM items WHERE prehash IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pre_hashed, 2);
    // Because prehash already separated them, neither should need full-stream digest!
    assert_eq!(full_hashed, 0);

    let summary = catalog::report(&e, "", "summary", 0).unwrap();
    assert_eq!(summary["dups"], 0);
    assert_eq!(summary["saved"], 0);
}

#[test]
fn test_cross_root_duplicate_detection() {
    let tmp = TempDir::new("cross_root");
    let e = setup_engine(tmp.path());
    let root_a = tmp.path().join("root_a");
    let root_b = tmp.path().join("root_b");
    fs::create_dir_all(&root_a).unwrap();
    fs::create_dir_all(&root_b).unwrap();

    let payload = vec![0x5Au8; 40 * 1024];
    fs::write(root_a.join("twin_a.dat"), &payload).unwrap();
    fs::write(root_b.join("twin_b.dat"), &payload).unwrap();

    scan::run(&e, &path_string(&root_a), default_opt(true)).unwrap();
    scan::run(&e, &path_string(&root_b), default_opt(true)).unwrap();

    let global = catalog::report(&e, "", "summary", 0).unwrap();
    assert_eq!(global["dups"], 1);
    assert_eq!(global["saved"], payload.len() as i64);

    // Filtering by root_a should also surface the cross-root duplicate group.
    let scoped = catalog::report(&e, &path_string(&dunce::canonicalize(&root_a).unwrap()), "dups", 0).unwrap();
    assert_eq!(scoped["items"].as_array().unwrap().len(), 2);
}

#[test]
fn test_ntfs_hardlink_not_counted_as_duplicate() {
    let tmp = TempDir::new("hardlink");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();

    let original = root.join("orig.bin");
    let linked = root.join("link.bin");
    fs::write(&original, vec![0x77u8; 48 * 1024]).unwrap();
    fs::hard_link(&original, &linked).unwrap();

    scan::run(&e, &path_string(&root), default_opt(true)).unwrap();

    let summary = catalog::report(&e, "", "summary", 0).unwrap();
    assert_eq!(summary["dups"], 0);
    assert_eq!(summary["saved"], 0);
}

#[test]
fn test_incremental_scan_reuses_digest_and_syncs_changes() {
    let tmp = TempDir::new("incremental");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();

    let keep_a = root.join("keep_a.bin");
    let keep_b = root.join("keep_b.bin");
    let to_del = root.join("remove.bin");
    let payload = vec![0x33u8; 4096];
    fs::write(&keep_a, &payload).unwrap();
    fs::write(&keep_b, &payload).unwrap();
    fs::write(&to_del, b"bye").unwrap();

    scan::run(&e, &path_string(&root), default_opt(true)).unwrap();
    let db = catalog::connect(&e).unwrap();
    let digest_before: String = db
        .query_row(
            "SELECT digest FROM items WHERE path=?",
            [path_string(&dunce::canonicalize(&keep_a).unwrap())],
            |r| r.get(0),
        )
        .unwrap();

    fs::remove_file(&to_del).unwrap();
    fs::write(root.join("added.bin"), b"new_entry").unwrap();

    scan::run(&e, &path_string(&root), default_opt(true)).unwrap();

    let digest_after: String = db
        .query_row(
            "SELECT digest FROM items WHERE path=?",
            [path_string(&dunce::canonicalize(&keep_a).unwrap())],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(digest_before, digest_after);

    let removed_exists: i64 = db
        .query_row(
            "SELECT count(*) FROM items WHERE name='remove.bin'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let added_exists: i64 = db
        .query_row(
            "SELECT count(*) FROM items WHERE name='added.bin'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(removed_exists, 0);
    assert_eq!(added_exists, 1);
    assert_eq!(e.progress.lock().unwrap().updated, 1);
}

#[cfg(windows)]
#[test]
fn test_reparse_point_skipped_safely() {
    let tmp = TempDir::new("reparse");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    let sub = root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("ok.txt"), b"ok").unwrap();

    // Create a directory junction loop: root\sub\loop -> root (via cmd mklink /J).
    let link_dir = sub.join("loop_junction");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link_dir)
        .arg(&root)
        .status()
        .unwrap();
    assert!(status.success());

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    assert!(e.progress.lock().unwrap().skipped >= 1);

    let issues = catalog::report(&e, "", "issues", 0).unwrap();
    let arr = issues["items"].as_array().unwrap();
    assert!(arr
        .iter()
        .any(|it| it["note"].as_str().unwrap_or("").contains("reparse_skipped")));
}

#[cfg(windows)]
#[test]
fn test_unreadable_file_or_dir_isolated_in_scan_issues() {
    use std::os::windows::fs::OpenOptionsExt;

    let tmp = TempDir::new("locked");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    fs::create_dir_all(&root).unwrap();

    let locked = root.join("locked.bin");
    let peer = root.join("peer.bin");
    fs::write(&locked, vec![0x11u8; 1024]).unwrap();
    fs::write(&peer, vec![0x22u8; 1024]).unwrap();

    // Hold an exclusive lock (share_mode = 0) so prehash fails with sharing violation.
    let _guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&locked)
        .unwrap();

    scan::run(&e, &path_string(&root), default_opt(true)).unwrap();

    let summary = catalog::report(&e, "", "summary", 0).unwrap();
    assert_eq!(summary["roots"][0]["complete"], true);
    assert!(summary["issues"].as_i64().unwrap() >= 1);
}

#[test]
fn test_schema_migration_from_v0() {
    let tmp = TempDir::new("migrate");
    let data_dir = tmp.path().join("qixu_data");
    let cache_dir = data_dir.join("thumbs");
    fs::create_dir_all(&cache_dir).unwrap();
    let db_path = data_dir.join("assets.sqlite3");

    // Seed a legacy v0 schema database before calling catalog::init.
    {
        let c = Connection::open(&db_path).unwrap();
        c.execute_batch(
            "
            CREATE TABLE roots(path TEXT PRIMARY KEY,last INTEGER DEFAULT 0,complete INTEGER DEFAULT 0,errors INTEGER DEFAULT 0,skipped INTEGER DEFAULT 0);
            CREATE TABLE items(path TEXT PRIMARY KEY,root TEXT NOT NULL,parent TEXT NOT NULL,name TEXT NOT NULL,ext TEXT NOT NULL,kind TEXT NOT NULL,bytes INTEGER NOT NULL,mtime INTEGER NOT NULL,gen INTEGER NOT NULL,empty INTEGER DEFAULT 0,digest TEXT,phash INTEGER,project TEXT);
            INSERT INTO roots(path,last,complete) VALUES('C:\\Legacy',123,1);
            INSERT INTO items(path,root,parent,name,ext,kind,bytes,mtime,gen) VALUES('C:\\Legacy\\a.txt','C:\\Legacy','C:\\Legacy','a.txt','txt','doc',10,100,1);
            PRAGMA user_version=0;
            ",
        )
        .unwrap();
    }

    let e = Engine::for_test(db_path.clone(), cache_dir);
    catalog::init(&e).unwrap();

    let c = catalog::connect(&e).unwrap();
    let ver: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(ver, 3);

    for tbl in [
        "projects",
        "project_artifacts",
        "assets",
        "asset_footprints",
        "asset_edges",
        "asset_snapshots",
        "governance_plans",
        "governance_actions",
    ] {
        let exists: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
                [tbl],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "missing table {tbl}");
    }

    let legacy_count: i64 = c
        .query_row("SELECT count(*) FROM items WHERE path='C:\\Legacy\\a.txt'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(legacy_count, 1);
}

#[test]
fn test_p1_multi_ecosystem_mixed_and_standalone_git() {
    let tmp = TempDir::new("p1_multi");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("workspace");

    // 1. Mixed Rust + Node.js project
    let mixed = root.join("qixu_mixed");
    fs::create_dir_all(mixed.join("src")).unwrap();
    fs::write(mixed.join("Cargo.toml"), "[package]\nname = \"qixu-app\"\n").unwrap();
    fs::write(mixed.join("package.json"), "{\"name\":\"qixu-ui\"}").unwrap();
    fs::write(mixed.join("src\\main.rs"), b"fn main() {}").unwrap();

    // 2. Go, Python, Java, C/C++, .NET projects
    let go_p = root.join("svc_go");
    fs::create_dir_all(&go_p).unwrap();
    fs::write(go_p.join("go.mod"), "module example.com/svc\n").unwrap();

    let py_p = root.join("ml_py");
    fs::create_dir_all(&py_p).unwrap();
    fs::write(py_p.join("pyproject.toml"), "[project]\nname = \"ml-py\"\n").unwrap();

    let java_p = root.join("api_java");
    fs::create_dir_all(&java_p).unwrap();
    fs::write(java_p.join("pom.xml"), "<project><artifactId>api-java</artifactId></project>").unwrap();

    let cpp_p = root.join("engine_cpp");
    fs::create_dir_all(&cpp_p).unwrap();
    fs::write(cpp_p.join("CMakeLists.txt"), "project(engine)\n").unwrap();

    let net_p = root.join("tool_net");
    fs::create_dir_all(&net_p).unwrap();
    fs::write(net_p.join("Tool.csproj"), "<Project />").unwrap();

    // 3. Standalone .git directory with NO language manifest
    let git_only = root.join("notes_git_only");
    fs::create_dir_all(git_only.join(".git")).unwrap();
    fs::write(git_only.join(".git\\HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(git_only.join("memo.txt"), b"notes").unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let ov = projects::overview(&e, "", 180).unwrap();
    assert_eq!(ov["counts"]["projects"], 6);
    assert_eq!(ov["counts"]["mixed"], 1);
    assert_eq!(ov["counts"]["unclassified_git"], 1);

    let projs = ov["projects"].as_array().unwrap();
    let mixed_row = projs.iter().find(|p| p["name"] == "qixu_mixed").unwrap();
    assert_eq!(mixed_row["is_mixed"], true);
    assert_eq!(mixed_row["tech_types"], serde_json::json!(["Rust", "Node.js"]));
}

#[test]
fn test_p1_monorepo_nested_no_double_counting_and_submodule() {
    let tmp = TempDir::new("p1_monorepo");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("mono");

    // Parent Node.js monorepo with .git dir
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git\\HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        root.join(".git\\config"),
        "[remote \"origin\"]\n\turl = https://user:secret@github.com/acme/mono.git\n",
    )
    .unwrap();
    fs::write(root.join("package.json"), "{\"name\":\"mono\",\"workspaces\":[\"apps/*\"]}").unwrap();
    fs::write(root.join("root_src.ts"), vec![b'a'; 100]).unwrap();

    // Nested Rust subproject
    let sub_rust = root.join("apps\\core");
    fs::create_dir_all(&sub_rust).unwrap();
    fs::write(sub_rust.join("Cargo.toml"), "[package]\nname = \"mono-core\"\n").unwrap();
    fs::write(sub_rust.join("lib.rs"), vec![b'b'; 250]).unwrap();

    // Nested Git submodule (.git file pointing to ../.git/modules/...)
    let submod = root.join("vendor_sub");
    fs::create_dir_all(&submod).unwrap();
    fs::write(submod.join(".git"), "gitdir: ../.git/modules/vendor_sub\n").unwrap();
    fs::write(submod.join("go.mod"), "module example.com/sub\n").unwrap();
    fs::write(submod.join("main.go"), vec![b'c'; 150]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let ov = projects::overview(&e, "", 180).unwrap();
    assert_eq!(ov["counts"]["projects"], 3);
    assert_eq!(ov["counts"]["monorepos"], 1);
    assert_eq!(ov["counts"]["submodules"], 1);

    let projs = ov["projects"].as_array().unwrap();
    let parent_row = projs.iter().find(|p| p["name"] == "mono").unwrap();
    assert_eq!(parent_row["git_remote"], "https://github.com/acme/mono.git");
    assert_eq!(parent_row["child_count"], 2);
    // Parent own total_bytes must NOT include nested subproject source bytes, while inclusive_bytes includes all 3.
    let parent_own = parent_row["total_bytes"].as_i64().unwrap();
    let parent_inc = parent_row["inclusive_bytes"].as_i64().unwrap();
    assert!(parent_inc > parent_own);
    let sum_proj_sources: i64 = projs
        .iter()
        .map(|p| p["source_bytes"].as_i64().unwrap())
        .sum();
    assert_eq!(ov["storage"]["source_bytes"].as_i64().unwrap(), sum_proj_sources);
    assert_eq!(
        parent_row["source_bytes"].as_i64().unwrap(),
        fs::metadata(root.join("package.json")).unwrap().len() as i64 + 100
    );
}

#[test]
fn test_p1_lightweight_artifact_tally_and_source_mtime() {
    let tmp = TempDir::new("p1_artifacts");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("app");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("node_modules\\pkg")).unwrap();
    fs::create_dir_all(root.join("dist")).unwrap();

    fs::write(root.join("package.json"), "{\"name\":\"web-app\"}").unwrap();
    fs::write(root.join("src\\index.ts"), b"console.log(1)").unwrap();
    fs::write(root.join("node_modules\\pkg\\bundle.js"), vec![0x42u8; 4096]).unwrap();
    fs::write(root.join("dist\\app.js"), vec![0x43u8; 2048]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let db = catalog::connect(&e).unwrap();

    // Dependency/build files must NOT be indexed individually into items!
    let nm_items: i64 = db
        .query_row(
            "SELECT count(*) FROM items WHERE path LIKE '%node_modules%' OR path LIKE '%dist%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(nm_items, 0);

    let ov = projects::overview(&e, "", 180).unwrap();
    let proj = &ov["projects"].as_array().unwrap()[0];
    assert_eq!(proj["dep_bytes"], 4096);
    assert_eq!(proj["build_bytes"], 2048);

    // dist must be flagged needs_review = true
    let arts = ov["artifacts"].as_array().unwrap();
    let dist = arts.iter().find(|a| a["name"] == "dist").unwrap();
    assert_eq!(dist["needs_review"], true);
    assert_eq!(dist["regenerability"], "medium");
}

#[test]
fn test_p1_project_migration_and_backup_association() {
    let tmp = TempDir::new("p1_migrate_backup");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("workspace");
    let old_dir = root.join("old_loc\\my_crate");
    fs::create_dir_all(&old_dir).unwrap();
    fs::write(old_dir.join("Cargo.toml"), "[package]\nname = \"stellar-core\"\n").unwrap();
    fs::write(old_dir.join("main.rs"), b"fn main(){}").unwrap();

    // Archive backup outside project folder
    let backups = root.join("backups");
    fs::create_dir_all(&backups).unwrap();
    fs::write(backups.join("stellar-core_2026-01.zip"), vec![0x50u8; 512]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let ov1 = projects::overview(&e, "", 180).unwrap();
    let p1_id = ov1["projects"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(ov1["counts"]["backups"], 1);

    // Move project to new_loc\my_crate
    let new_dir = root.join("new_loc\\my_crate");
    fs::create_dir_all(new_dir.parent().unwrap()).unwrap();
    fs::rename(&old_dir, &new_dir).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let ov2 = projects::overview(&e, "", 180).unwrap();
    let p2 = &ov2["projects"][0];
    assert_eq!(p2["id"].as_str().unwrap(), p1_id);
    assert_eq!(p2["previous_paths"].as_array().unwrap().len(), 1);
    assert_eq!(ov2["counts"]["migrated"], 1);
}

#[cfg(windows)]
#[test]
fn test_p1_unreadable_dir_preserves_old_items_and_projects() {
    let tmp = TempDir::new("p1_unreadable");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("root");
    let sub_proj = root.join("protected_proj");
    fs::create_dir_all(&sub_proj).unwrap();
    fs::write(sub_proj.join("Cargo.toml"), "[package]\nname = \"prot\"\n").unwrap();
    fs::write(sub_proj.join("lib.rs"), b"pub fn x() {}").unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let ov1 = projects::overview(&e, "", 180).unwrap();
    assert_eq!(ov1["counts"]["projects"], 1);

    // Deny read/list on protected_proj via icacls, then rescan.
    let deny = std::process::Command::new("icacls")
        .arg(&sub_proj)
        .args(["/deny", "*S-1-1-0:(OI)(CI)(RD)"])
        .status()
        .unwrap();
    assert!(deny.success());

    let scan_res = scan::run(&e, &path_string(&root), default_opt(false));
    // Restore permissions immediately so TempDir cleanup succeeds regardless of assertions.
    let _ = std::process::Command::new("icacls")
        .arg(&sub_proj)
        .args(["/remove:d", "*S-1-1-0"])
        .status();

    scan_res.unwrap();
    let ov2 = projects::overview(&e, "", 180).unwrap();
    assert_eq!(ov2["counts"]["projects"], 1);
    assert_eq!(ov2["projects"][0]["scan_status"], "unreadable");

    let db = catalog::connect(&e).unwrap();
    let preserved_files: i64 = db
        .query_row("SELECT count(*) FROM items WHERE name='Cargo.toml'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(preserved_files, 1);
}

#[test]
fn test_p2_software_correlation_and_leftover_isolation() {
    let tmp = TempDir::new("p2_software");
    let appdata_local = tmp.path().join("Local");
    let appdata_roam = tmp.path().join("Roaming");
    fs::create_dir_all(appdata_local.join("StellarEditor\\Cache")).unwrap();
    fs::create_dir_all(appdata_roam.join("StellarEditor\\User")).unwrap();
    fs::write(appdata_local.join("StellarEditor\\Cache\\chunk.bin"), vec![0x11u8; 4096]).unwrap();
    fs::write(appdata_roam.join("StellarEditor\\User\\prefs.json"), b"{}").unwrap();

    // Unmatched old heavy directory (> 512 KB) with no live process/service/shortcut
    let orphan_dir = appdata_local.join("OldRemovedSuite");
    fs::create_dir_all(&orphan_dir).unwrap();
    let big_file = orphan_dir.join("stale_dump.bin");
    fs::write(&big_file, vec![0x22u8; 600 * 1024]).unwrap();

    let installed = vec![software::SoftwareRecord {
        asset_id: "sw:test1234".into(),
        identity_key: "uninstall:stellardev::stellareditor".into(),
        name: "StellarEditor".into(),
        publisher: "StellarDev".into(),
        version: "1.0.0".into(),
        install_source: "uninstall_hklm64".into(),
        install_dir: None,
        package_family: None,
        uninstall_key: "test".into(),
        estimated_bytes: 0,
        evidence: vec!["test".into()],
    }];

    // Simulate now_ts = 100 days in future relative to file mtime so stale threshold triggers cleanly.
    let future_now = now() + 100 * 86_400 * 1_000_000_000i64;
    let (fps, leftovers) = software::correlate_appdata_roots(
        &installed,
        &[],
        &[("AppData\\Local", appdata_local), ("AppData\\Roaming", appdata_roam)],
        future_now,
    );

    assert!(fps.iter().any(|f| f.role == "cache" && f.bytes == 4096 && f.regenerability == "high"));
    assert!(fps.iter().any(|f| f.role == "config" && f.asset_id.as_deref() == Some("sw:test1234")));
    assert_eq!(leftovers.len(), 1);
    assert_eq!(leftovers[0].name, "OldRemovedSuite");

    // Read-only Win32 process snapshot smoke check (zero mutations)
    let procs = software::collect_running_processes();
    assert!(!procs.is_empty());
}

#[test]
fn test_p3_space_value_and_snapshot_growth_diff() {
    let tmp = TempDir::new("p3_space");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("workspace");
    let proj = root.join("alpha");
    fs::create_dir_all(proj.join("node_modules\\pkg")).unwrap();
    fs::write(proj.join("package.json"), "{\"name\":\"alpha\"}").unwrap();
    fs::write(proj.join("index.js"), vec![b'x'; 500]).unwrap();
    fs::write(proj.join("node_modules\\pkg\\dep.js"), vec![b'y'; 2000]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();

    // Grow dependency directory before second scan
    fs::write(proj.join("node_modules\\pkg\\dep2.js"), vec![b'z'; 5000]).unwrap();
    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();

    let report = space_value::space_value_report(&e, &path_string(&dunce::canonicalize(&root).unwrap())).unwrap();
    assert!(report["buckets"]["regenerable_dev"].as_i64().unwrap() >= 7000);
    assert_eq!(report["snapshots"].as_array().unwrap().len(), 2);

    let growing = report["growing_items"].as_array().unwrap();
    assert!(!growing.is_empty());
    assert_eq!(growing[0]["delta_bytes"].as_i64().unwrap(), 5000);
}

#[test]
fn test_p4_governance_plan_quarantine_and_restore_roundtrip() {
    let tmp = TempDir::new("p4_gov");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("workspace");
    let proj = root.join("crate_demo");
    let target_dir = proj.join("target");
    fs::create_dir_all(target_dir.join("debug")).unwrap();
    fs::write(proj.join("Cargo.toml"), "[package]\nname = \"crate_demo\"\n").unwrap();
    fs::write(proj.join("main.rs"), b"fn main() {}").unwrap();
    let artifact_file = target_dir.join("debug\\app.pdb");
    fs::write(&artifact_file, vec![0x55u8; 8192]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let saved = governance::save_plan(&e, "", Some("测试计划".into())).unwrap();
    let actions = saved["actions"].as_array().unwrap();
    let target_act = actions
        .iter()
        .find(|a| a["action_kind"] == "quarantine" && a["target_path"].as_str().unwrap().ends_with("target"))
        .unwrap();
    let aid = target_act["id"].as_i64().unwrap();

    // Missing/wrong confirmation token must be rejected!
    assert!(governance::execute_quarantine(&e, vec![aid], "WRONG").is_err());

    // Execute reversible quarantine
    let exec_res = governance::execute_quarantine(&e, vec![aid], "CONFIRM_QUARANTINE").unwrap();
    assert_eq!(exec_res["executed"], 1);
    assert!(!target_dir.exists());

    // Restore back to exact original location
    let rest_res = governance::restore_quarantine(&e, aid).unwrap();
    assert_eq!(rest_res["status"], "restored");
    assert!(artifact_file.exists());
    assert_eq!(fs::metadata(&artifact_file).unwrap().len(), 8192);
}

#[test]
fn test_p5_topology_graph_tiers_and_edges() {
    let tmp = TempDir::new("p5_topo");
    let e = setup_engine(tmp.path());
    let root = tmp.path().join("mono");
    fs::create_dir_all(root.join("apps\\api\\target")).unwrap();
    fs::write(root.join("package.json"), "{\"name\":\"mono\",\"workspaces\":[\"apps/*\"]}").unwrap();
    fs::write(root.join("apps\\api\\Cargo.toml"), "[package]\nname = \"api\"\n").unwrap();
    fs::write(root.join("apps\\api\\target\\out.bin"), vec![0x99u8; 2048]).unwrap();

    scan::run(&e, &path_string(&root), default_opt(false)).unwrap();
    let graph = assets_db::topology_graph(&e, "").unwrap();
    let nodes = graph["nodes"].as_array().unwrap();
    let edges = graph["edges"].as_array().unwrap();

    assert!(nodes.iter().any(|n| n["tier"] == 2 && n["label"] == "mono"));
    assert!(nodes.iter().any(|n| n["tier"] == 2 && n["label"] == "api"));
    assert!(nodes.iter().any(|n| n["tier"] == 3 && n["label"] == "target"));
    assert!(edges.iter().any(|ed| ed["edge_type"] == "parent_of"));
    assert!(edges.iter().any(|ed| ed["edge_type"] == "owns_footprint"));
}
