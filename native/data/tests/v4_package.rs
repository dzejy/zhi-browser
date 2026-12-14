//! Run with a disposable profile produced by ../qa/v4-fixture.cjs.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use zhi_data::{ImportFormat, ImportPlan, Kind, Scope, Store};

fn contents(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let md = path.symlink_metadata().unwrap();
        assert!(!md.file_type().is_symlink());
        if md.is_dir() {
            contents(&path, out)
        } else {
            out.insert(
                path.clone(),
                Sha256::digest(fs::read(&path).unwrap()).to_vec(),
            );
        }
    }
}
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut m = BTreeMap::new();
    contents(dir, &mut m);
    m
}

#[test]
#[ignore = "requires locally isolated packaged 4.0 fixture"]
fn packaged_export_is_untouched() {
    let source =
        PathBuf::from(std::env::var_os("ZHI_DATA_FIXTURE").expect("isolated fixture path"))
            .canonicalize()
            .unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tmp/v5/data")
        .canonicalize()
        .unwrap();
    assert_eq!(source.parent().unwrap().parent(), Some(fixtures.as_path()));
    assert!(
        source
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("zhi-e2e-")
    );
    assert!(
        source
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("fixture-")
    );
    let before = tree(&source);
    let plan = ImportPlan::preview(&source).unwrap();
    assert_eq!(plan.format(), ImportFormat::Zhi4);
    println!("warnings={:?}", plan.warnings());
    println!(
        "files={} selected_files={} records={} skipped={}",
        before.len(),
        plan.manifest().len(),
        plan.records().len(),
        plan.skipped()
    );
    assert_eq!(plan.skipped(), 0);
    let layout = plan.legacy().unwrap();
    assert_eq!(layout.previous_style, "elegant");
    assert_eq!(layout.selected_engine, "文献");
    assert_eq!(layout.engines[0].url, "https://example.test/search?q=%s");
    assert_eq!(layout.theme, "blue");
    assert_eq!(layout.navigation[0].name, "研究");
    assert_eq!(layout.navigation[0].links[0].name, "甲站");
    assert_eq!(layout.layout["name"], "资料工作台");
    assert_eq!(layout.settings["showBookmarkBar"], true);
    assert_eq!(layout.commands[0].name, "查询");
    assert_eq!(layout.snow_mode, "normal");
    assert!(layout.snow_paused);
    assert!(
        plan.records()
            .iter()
            .any(|r| r.kind == Kind::Bookmark && r.title == "本地书签")
    );
    assert!(
        plan.records()
            .iter()
            .any(|r| r.kind == Kind::Note && r.body == "需要核对的旧版笔记 🏔️")
    );
    assert!(
        plan.records()
            .iter()
            .any(|r| r.kind == Kind::History && r.url.ends_with("/research-2026"))
    );
    let ids = (0..plan.records().len()).collect::<Vec<_>>();
    let s = Scope {
        workspace: 100,
        environment: 200,
    };
    let dst = tempfile::tempdir().unwrap();
    let mut db = Store::open(dst.path()).unwrap();
    let added = db.import(s, &plan, &ids).unwrap();
    assert_eq!(added.inserted, ids.len());
    drop(db);
    let mut db = Store::open(dst.path()).unwrap();
    assert_eq!(db.search(s, None, "旧版笔记", 10).unwrap().len(), 1);
    assert_eq!(db.import(s, &plan, &ids).unwrap().duplicates, ids.len());
    assert_eq!(db.undo_import(s, &added.batch).unwrap(), ids.len());
    assert!(db.search(s, None, "", 20).unwrap().is_empty());
    let after = tree(&source);
    assert_eq!(before.len(), after.len());
    assert!(before == after, "source contents changed!");
    println!(
        "matching SHA-256 for all {} original files, no files created/deleted",
        after.len()
    );
}
