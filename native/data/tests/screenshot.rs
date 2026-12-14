//! Synthetic RGBA scanlines only. No capture, display access, profile or network.
#[path = "support/png.rs"]
mod synthetic;
use rusqlite::Connection;
use std::fs;
use synthetic::{png, sample};
use tempfile::tempdir;
use zhi_data::{BackupPassword, Error, HistoryRule, Kind, Record, Result, Scope, Store};

const S: Scope = Scope {
    workspace: 2,
    environment: 3,
};
const OTHER: Scope = Scope {
    workspace: 2,
    environment: 4,
};

fn schema(folder: &std::path::Path) -> Result<i64> {
    Ok(Connection::open(folder.join("library.sqlite3"))?.query_row(
        "PRAGMA user_version",
        [],
        |r| r.get(0),
    )?)
}

fn note() -> Record {
    Record {
        scope: S,
        tab: 13,
        document: 21,
        kind: Kind::Note,
        title: "合成截图笔记".into(),
        body: "已确认的正文".into(),
        url: "https://image.test/p".into(),
        ..Default::default()
    }
}

#[test]
fn scoped_version_bound_attachment_not_part_of_text_exports() -> Result<()> {
    let dir = tempdir()?;
    let mut store = Store::open(dir.path())?;
    let original = store.save(&note())?;
    let image = sample();
    let row = store.save_screenshot(&original, &image)?;
    assert_eq!(row.version, original.version + 1);
    assert_eq!(schema(dir.path())?, 4);
    assert!(store.screenshot(S, row.id, original.version)?.is_none());
    assert!(store.screenshot(OTHER, row.id, row.version)?.is_none());
    assert!(store.screenshot_info(OTHER, row.id, row.version)?.is_none());
    let metadata = store.screenshot_info(S, row.id, row.version)?.unwrap();
    assert_eq!(
        (metadata.width, metadata.height, metadata.bytes),
        (1, 2, image.len() as u64)
    );
    assert_eq!(
        store.screenshot(S, row.id, row.version)?.as_deref(),
        Some(image.as_slice())
    );
    assert_eq!(
        store
            .deletion_preview(S, row.id, row.version)?
            .screenshot_bytes(),
        metadata.bytes
    );
    assert!(matches!(
        store.save_screenshot(&row, &image),
        Err(Error::Conflict)
    ));
    assert_eq!(store.get(S, row.id)?.as_ref(), Some(&row));
    let edited = store.save(&Record {
        body: "核对了新正文".into(),
        ..row.clone()
    })?;
    assert!(store.screenshot(S, edited.id, row.version)?.is_none());
    assert_eq!(
        store.screenshot_info(S, edited.id, edited.version)?,
        Some(metadata.clone())
    );
    assert_eq!(store.search(S, None, "截图笔记", 2)?, vec![edited.clone()]);
    let path = dir.path().join("文本.json");
    store.export(S, &path)?;
    let plain = fs::read_to_string(path)?;
    assert!(!plain.contains(&metadata.sha256) && !plain.contains("encoded"));
    let totals = store.totals(S)?;
    assert_eq!(
        totals.bytes,
        store.history_review(S, "image.test", 0)?.saved_bytes
    );
    assert!(totals.bytes > metadata.bytes);
    store.begin_delete(S, edited.id, edited.version)?;
    assert!(store.screenshot(S, edited.id, edited.version)?.is_none());
    assert!(store.backup(dir.path().join("refused")).is_err());
    drop(store);
    let store = Store::open(dir.path())?;
    assert_eq!(store.totals(S)?.bytes, 0);
    let db = Connection::open(dir.path().join("library.sqlite3"))?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM screenshots", [], |r| r
            .get::<_, u64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn rejects_invalid_pixels_metadata_wrong_type_and_blocked_origin_without_upgrading() -> Result<()> {
    let dir = tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut wrong_crc = sample();
    wrong_crc[24] ^= 1;
    for invalid in [
        wrong_crc,
        png(1, 1, &[5, 0, 1, 2, 3], false, false),
        png(1, 1, &[0, 0, 1, 2, 3], true, false),
        png(1, 1, &[0, 0, 1, 2, 3], false, true),
        png(1, 1, &[0; 32768], false, false),
        png(32768, 1, &[0; 5], false, false),
        png(32000, 2000, &[0; 5], false, false),
        png(1, 2, &[0; 5], false, false),
    ] {
        assert!(store.save_screenshot(&note(), &invalid).is_err());
    }
    for denied in [
        Record {
            private: true,
            ..note()
        },
        Record {
            excluded: true,
            ..note()
        },
        Record {
            kind: Kind::History,
            ..note()
        },
    ] {
        assert!(matches!(
            store.save_screenshot(&denied, &sample()),
            Err(Error::Denied)
        ));
    }
    store.exclude_site(S, "image.test", true)?;
    assert!(matches!(
        store.save_screenshot(&note(), &sample()),
        Err(Error::Denied)
    ));
    assert_eq!(schema(dir.path())?, 2);
    assert_eq!(store.totals(S)?.records, 0);
    store.exclude_site(S, "image.test", false)?;
    let cap = HistoryRule { days: 2, bytes: 64 };
    store.set_history_rule(S, "", HistoryRule::default(), cap)?;
    assert_eq!(schema(dir.path())?, 3);
    let large = png(32767, 1, &vec![0; 32767 * 4 + 1], false, false);
    let r = store.save_screenshot(&note(), &large)?;
    assert_eq!(schema(dir.path())?, 4);
    assert_eq!(store.history_review(S, "", 0)?.rule, cap);
    assert_eq!(store.screenshot(S, r.id, r.version)?, Some(large));
    Ok(())
}

#[test]
fn archive_recovers_original_then_epoch_blocks_automatic_resurrection() -> Result<()> {
    let dir = tempdir()?;
    let mut store = Store::open(dir.path())?;
    let row = store.save_screenshot(&note(), &sample())?;
    let file = dir.path().join("合成.zhi");
    let key = BackupPassword::take("synthetic-only-test".into());
    store.save_archive(&file, &key)?;
    let preview = Store::inspect_archive(&file, &key)?;
    assert_eq!(preview.screenshots, vec![(S, 1, sample().len() as u64)]);
    let images = dir.path().join("单独提取");
    assert!(Store::extract_archive_images(&file, &key, &preview, S, &images, false).is_err());
    assert!(Store::extract_archive_images(&file, &key, &preview, OTHER, &images, true).is_err());
    assert!(!images.try_exists()?);
    assert_eq!(
        Store::extract_archive_images(&file, &key, &preview, S, &images, true)?,
        1
    );
    let png_file = images.join(format!("note-{}-v{}.png", row.id, row.version));
    assert_eq!(fs::read(&png_file)?, sample());
    assert!(Store::extract_archive_images(&file, &key, &preview, S, &images, true).is_err());
    assert_eq!(fs::read(&png_file)?, sample());
    let restored = dir.path().join("独立恢复");
    store.restore_archive(&file, &key, &preview, &restored)?;
    let copy = Store::read_only(&restored)?;
    assert_eq!(copy.screenshot(S, row.id, row.version)?, Some(sample()));
    let deletion = store.deletion_preview(S, row.id, row.version)?;
    store.apply_deletion(deletion, &[])?;
    assert!(
        store
            .restore_archive(&file, &key, &preview, dir.path().join("refused"))
            .is_err()
    );
    assert!(store.screenshot(S, row.id, row.version)?.is_none());
    Ok(())
}

#[test]
fn altered_hash_blocks_extraction_and_backup_but_leaves_text_and_deletion_available() -> Result<()>
{
    let dir = tempdir()?;
    let mut store = Store::open(dir.path())?;
    let row = store.save_screenshot(&note(), &sample())?;
    let db = Connection::open(dir.path().join("library.sqlite3"))?;
    db.execute(
        "UPDATE screenshots SET sha256=? WHERE record=?",
        rusqlite::params!["0".repeat(64), row.id],
    )?;
    drop(db);
    assert!(matches!(
        store.screenshot(S, row.id, row.version),
        Err(Error::Damaged)
    ));
    assert!(matches!(store.verification(), Err(Error::Damaged)));
    assert_eq!(store.get(S, row.id)?.as_ref(), Some(&row));
    store.delete(S, row.id, row.version)?;
    assert_eq!(store.verification()?.records, 0);
    Ok(())
}
