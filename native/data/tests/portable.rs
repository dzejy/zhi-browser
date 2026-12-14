//! Two independent synthetic machines. No account, browser, network or real user files.
#[path = "support/png.rs"]
mod synthetic;
use std::{fs, path::Path};
use tempfile::tempdir;
use zhi_data::{
    ArchiveRelation, BackupPassword, Error, ImportFormat, Kind, Record, Result, Scope, Store,
};

const OLD: Scope = Scope {
    workspace: 2,
    environment: 3,
};
const OTHER: Scope = Scope {
    workspace: 2,
    environment: 4,
};
const NEW: Scope = Scope {
    workspace: 31,
    environment: 39,
};
const SOURCE: &str = r#"{"theme":"synthetic-original","consent":true}"#;
const LOCAL: &str = r#"{"theme":"synthetic-local","consent":false}"#;

fn fixture(root: &Path) -> Result<(Store, Record)> {
    let mut original = Store::open(root.join("original"))?;
    original.save_state(SOURCE)?;
    let note = original.save_screenshot(
        &Record {
            scope: OLD,
            kind: Kind::Note,
            title: "设备迁移笔记".into(),
            body: "仅限手动选择".into(),
            url: "https://note.test/review".into(),
            tab: 8,
            document: 13,
            anchor: "past:document".into(),
            folder: "资料".into(),
            ..Default::default()
        },
        &synthetic::sample(),
    )?;
    for (scope, kind, title, url) in [
        (OLD, Kind::Bookmark, "保留的书签", "https://bookmark.test/"),
        (OLD, Kind::History, "禁止导入条目", "https://blocked.test/"),
        (OLD, Kind::Task, "绝不执行任务", ""),
        (OLD, Kind::Download, "绝不恢复下载", ""),
        (OTHER, Kind::Note, "其它环境的笔记", ""),
    ] {
        original.save(&Record {
            scope,
            kind,
            title: title.into(),
            url: url.into(),
            ..Default::default()
        })?;
    }
    original.exclude_site(OLD, "blocked.test", true)?;
    Ok((original, note))
}

#[test]
fn donor_choice_reauthentication_and_attachment_commit_are_bound_to_destination() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (mut original, note) = fixture(root)?;
    let key = BackupPassword::take("synthetic-passphrase-one".into());
    let wrong = BackupPassword::take("synthetic-passphrase-two".into());
    let encrypted = root.join("original.zhibackup");
    original.save_archive(&encrypted, &key)?;
    let original_ciphertext = fs::read(&encrypted)?;
    let preview = Store::inspect_archive(&encrypted, &key)?;
    assert_eq!(
        original.archive_relation(&preview)?,
        ArchiveRelation::Current
    );
    assert!(
        original
            .archive_import_plan(&encrypted, &key, &preview, OLD, true)
            .is_err()
    );
    let mut local = Store::open(root.join("local"))?;
    local.save_state(LOCAL)?;
    assert_eq!(
        local.archive_relation(&preview)?,
        ArchiveRelation::Independent
    );
    assert!(
        local
            .archive_import_plan(&encrypted, &key, &preview, NEW, true)
            .is_err()
    );
    assert!(
        local
            .archive_import_plan(&encrypted, &key, &preview, OLD, false)
            .is_err()
    );
    assert!(
        local
            .archive_import_plan(&encrypted, &wrong, &preview, OLD, true)
            .is_err()
    );
    let plan = local.archive_import_plan(&encrypted, &key, &preview, OLD, true)?;
    assert_eq!(plan.format(), ImportFormat::Archive);
    assert_eq!(plan.archive_scope(), Some(OLD));
    assert_eq!((plan.records().len(), plan.skipped()), (2, 3));
    assert!(plan.records().iter().all(|r| r.tab == 0
        && r.document == 0
        && r.anchor.is_empty()
        && matches!(r.kind, Kind::Bookmark | Kind::Note)));
    let index = plan
        .records()
        .iter()
        .position(|r| r.kind == Kind::Note)
        .unwrap();
    let bookmark = plan
        .records()
        .iter()
        .position(|r| r.kind == Kind::Bookmark)
        .unwrap();
    assert!(plan.archive_image(bookmark).is_none());
    assert_eq!(
        plan.archive_image(index),
        original
            .screenshot_info(OLD, note.id, note.version)?
            .as_ref()
    );
    let all = [index, bookmark];
    let proposed = local.review_import(NEW, &plan, &all)?;
    assert_eq!(proposed.eligible, 2);
    assert!(matches!(local.import(NEW, &plan, &all), Err(Error::Denied)));
    assert!(matches!(
        local.import_approved(NEW, &plan, &all, &proposed),
        Err(Error::Denied)
    ));
    assert!(
        local
            .import_archive_approved(NEW, &plan, &all, &proposed, &wrong)
            .is_err()
    );
    let mut second = Store::open(root.join("unrelated"))?;
    assert!(matches!(
        second.import_archive_approved(NEW, &plan, &all, &proposed, &key),
        Err(Error::Changed)
    ));
    assert_eq!(second.totals(NEW)?.records, 0);
    local.exclude_site(NEW, "bookmark.test", true)?;
    assert!(matches!(
        local.import_archive_approved(NEW, &plan, &all, &proposed, &key),
        Err(Error::Changed)
    ));
    assert_eq!(local.totals(NEW)?.records, 0);
    let review = local.review_import(NEW, &plan, &all)?;
    assert_eq!((review.eligible, review.excluded), (1, 1));
    let report = local.import_archive_approved(NEW, &plan, &all, &review, &key)?;
    assert_eq!((report.inserted, report.excluded), (1, 1));
    let imported = local.search(NEW, None, "设备迁移笔记", 10)?.remove(0);
    assert_eq!(
        (
            imported.scope,
            imported.version,
            imported.tab,
            imported.document
        ),
        (NEW, 1, 0, 0)
    );
    assert_eq!(
        (imported.title.as_str(), imported.body.as_str()),
        (note.title.as_str(), note.body.as_str())
    );
    assert!(imported.anchor.is_empty());
    assert_eq!(
        local.screenshot(NEW, imported.id, imported.version)?,
        Some(synthetic::sample())
    );
    assert_eq!(local.review_import(NEW, &plan, &[index])?.duplicates, 1);
    assert_eq!(local.totals(OLD)?.records, 0);
    assert_eq!(local.load_state()?.as_deref(), Some(LOCAL));
    assert_eq!(original.load_state()?.as_deref(), Some(SOURCE));
    assert_eq!(original.get(OLD, note.id)?, Some(note.clone()));
    assert_eq!(fs::read(&encrypted)?, original_ciphertext);
    assert_eq!(
        local.undo_import_detailed(NEW, &report.batch)?,
        vec![imported.id]
    );
    assert_eq!(local.screenshot(NEW, imported.id, 1)?, None);
    let review = local.review_import(NEW, &plan, &[index])?;
    assert_eq!(review.eligible, 1);
    local.import_archive_approved(NEW, &plan, &[index], &review, &key)?;
    let copied = local.search(NEW, None, "设备迁移笔记", 10)?.remove(0);
    local.delete(NEW, copied.id, copied.version)?;
    assert_eq!(local.review_import(NEW, &plan, &[index])?.removed, 1);
    let newer = root.join("newer.zhibackup");
    original.save(&Record {
        title: "原记录的后续修订".into(),
        ..note
    })?;
    original.save_archive(&newer, &key)?;
    let refreshed = Store::inspect_archive(&newer, &key)?;
    let again = local.archive_import_plan(&newer, &key, &refreshed, OLD, true)?;
    let row = again
        .records()
        .iter()
        .position(|r| r.kind == Kind::Note)
        .unwrap();
    assert_eq!(local.review_import(NEW, &again, &[row])?.removed, 1);
    fs::write(&encrypted, fs::read(&newer)?)?;
    assert!(matches!(plan.verify(), Err(Error::Changed)));
    assert!(
        local
            .import_archive_approved(NEW, &plan, &[index], &review, &key)
            .is_err()
    );
    assert_eq!(local.totals(NEW)?.records, 0);
    Ok(())
}

#[test]
fn offline_copy_is_read_only_and_manifest_and_sidecars_are_checked() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (mut original, note) = fixture(root)?;
    let local = Store::open(root.join("new-machine"))?;
    let key = BackupPassword::take("portable-synthetic-secret".into());
    let file = root.join("full.zhibackup");
    original.save_archive(&file, &key)?;
    let preview = Store::inspect_archive(&file, &key)?;
    let destination = root.join("离线检查");
    assert!(
        local
            .recover_offline_archive(&file, &key, &preview, &destination, false)
            .is_err()
    );
    assert!(
        original
            .recover_offline_archive(&file, &key, &preview, &destination, true)
            .is_err()
    );
    assert!(!destination.try_exists()?);
    let existing = root.join("用户文件");
    fs::create_dir(&existing)?;
    fs::write(existing.join("保留.txt"), b"keep")?;
    assert!(
        local
            .recover_offline_archive(&file, &key, &preview, &existing, true)
            .is_err()
    );
    assert_eq!(fs::read(existing.join("保留.txt"))?, b"keep");
    assert_eq!(fs::read_dir(&existing)?.count(), 1);
    let result = local.recover_offline_archive(&file, &key, &preview, &destination, true)?;
    assert_eq!(result.records, 6);
    assert!(!result.encrypted);
    assert!(destination.join("离线副本说明.txt").is_file());
    assert!(Store::open(&destination).is_err());
    let mut copy = Store::review_offline_copy(&destination)?;
    assert_eq!(copy.load_state()?.as_deref(), Some(SOURCE));
    assert_eq!(
        copy.screenshot(OLD, note.id, note.version)?,
        Some(synthetic::sample())
    );
    assert_eq!(copy.totals(OTHER)?.records, 1);
    assert!(copy.save_state(LOCAL).is_err());
    assert_eq!(local.load_state()?, None);
    drop(copy);
    let sidecar = destination.join("library.sqlite3-wal");
    fs::write(&sidecar, b"dirty")?;
    assert!(matches!(
        Store::review_offline_copy(&destination),
        Err(Error::Changed)
    ));
    fs::remove_file(sidecar)?;
    let manifest = destination.join("offline-manifest.json");
    let mut bad = result;
    bad.sha256 = "0".repeat(64);
    fs::write(manifest, serde_json::to_vec(&bad)?)?;
    assert!(matches!(
        Store::review_offline_copy(&destination),
        Err(Error::Damaged)
    ));
    original.delete(OLD, note.id, note.version)?;
    assert_eq!(
        original.archive_relation(&preview)?,
        ArchiveRelation::CleanupChanged
    );
    assert!(
        original
            .archive_import_plan(&file, &key, &preview, OLD, true)
            .is_err()
    );
    assert!(
        original
            .recover_offline_archive(&file, &key, &preview, root.join("revived"), true)
            .is_err()
    );
    assert!(original.get(OLD, note.id)?.is_none());
    Ok(())
}
