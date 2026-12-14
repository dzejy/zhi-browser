use std::fs;
use tempfile::tempdir;
use zhi_data::{Error, ImportPlan, Kind, LocalPreview, Record, Result, Scope, Store};

const A: Scope = Scope {
    workspace: 23,
    environment: 5,
};
const B: Scope = Scope {
    workspace: 23,
    environment: 6,
};

#[test]
fn explicit_file_import_move_and_revoke_keep_original_and_notes() -> Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("研究页.txt");
    let new = tmp.path().join("改名后.md");
    let raw = "\u{feff}未授权页\x0c入库的第二页\n验证行";
    fs::write(&old, raw)?;
    let mut db = Store::open(tmp.path().join("profile"))?;
    let preview = LocalPreview::inspect(A, &old, 2, true)?;
    assert_eq!(preview.sample, "入库的第二页\n验证行");
    assert!(LocalPreview::inspect(A, &old, 3, true).is_err());
    assert!(db.import_local(B, &old, &preview, true).is_err());
    assert!(db.import_local(A, &old, &preview, false).is_err());
    fs::write(&old, raw.replace("验证", "再次"))?;
    assert!(matches!(
        db.import_local(A, &old, &preview, true),
        Err(Error::Changed)
    ));
    fs::write(&old, raw)?;
    let row = db.import_local(A, &old, &preview, true)?;
    assert!(db.import_local(A, &old, &preview, true).is_err());
    assert_eq!(
        db.local_files(A, 0)?.rows.as_slice(),
        std::slice::from_ref(&row)
    );
    assert_eq!(db.local_files(B, 0)?.total, 0);
    assert!(db.search(A, None, "未授权页", 9)?.is_empty());
    let mut excerpt = db
        .search(A, Some(Kind::Excerpt), "入库的第二页", 10)?
        .remove(0);
    assert_eq!(excerpt.id, row.id);
    assert!(excerpt.url.is_empty());
    excerpt.body = "不允许修改这份原文".into();
    assert!(matches!(db.save(&excerpt), Err(Error::Denied)));
    fs::rename(&old, &new)?;
    let moved = LocalPreview::inspect(A, &new, 2, true)?;
    assert_eq!(moved.sha256, row.sha256);
    assert!(db.relink_local(A, &row, &new, &moved, false).is_err());
    let updated = db.relink_local(A, &row, &new, &moved, true)?;
    assert_eq!(updated.id, row.id);
    assert_eq!(updated.version, row.version + 1);
    assert_eq!(updated.revisions, 1);
    assert_eq!(updated.filename, "改名后.md");
    assert!(db.revoke_local(B, &updated).is_err());
    assert!(db.revoke_local(A, &row).is_err());
    let note = db.save(&Record {
        scope: A,
        body: "独立笔记".into(),
        ..Default::default()
    })?;
    let export = tmp.path().join("summary.json");
    db.export(A, &export)?;
    let report = fs::read_to_string(&export)?;
    assert!(!report.contains("未授权页"));
    assert!(!report.contains(tmp.path().file_name().unwrap().to_str().unwrap()));
    db.revoke_local(A, &updated)?;
    drop(db);
    let mut db = Store::open(tmp.path().join("profile"))?;
    db.rebuild_index()?;
    assert!(db.get(A, updated.id)?.is_none());
    assert_eq!(db.local_files(A, 0)?.total, 0);
    assert!(db.search(A, None, "入库的第二页", 10)?.is_empty());
    assert_eq!(db.get(A, note.id)?, Some(note));
    assert_eq!(fs::read_to_string(&new)?, raw);
    Ok(())
}

#[test]
fn pdf_reference_is_metadata_only_and_invalid_utf8_can_be_referenced() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("参考.pdf");
    let bad = tmp.path().join("编码.txt");
    fs::write(&path, b"%PDF-1.7\nnever index sample\n")?;
    fs::write(&bad, [0xffu8, 0, 1])?;
    assert!(LocalPreview::inspect(A, &path, 1, true).is_err());
    assert!(LocalPreview::inspect(A, &bad, 0, true).is_err());
    assert_eq!(LocalPreview::inspect(A, &bad, 0, false)?.text_chars, 0);
    let preview = LocalPreview::inspect(A, &path, 13, false)?;
    assert!(preview.sample.is_empty());
    let mut db = Store::open(tmp.path().join("db"))?;
    let row = db.import_local(A, &path, &preview, true)?;
    assert_eq!(row.page, 13);
    assert!(db.get(A, row.id)?.unwrap().body.is_empty());
    assert!(db.search(A, None, "never index", 5)?.is_empty());
    Ok(())
}

#[test]
fn local_path_boundaries_do_not_touch_untrusted_targets() -> Result<()> {
    let tmp = tempdir()?;
    let mut db = Store::open(tmp.path().join("library"))?;
    let relative = std::path::Path::new("not-absolute.txt");
    assert!(LocalPreview::inspect(A, relative, 0, true).is_err());
    assert!(db.backup(relative).is_err());
    let outside = tmp.path().join("old.md");
    fs::write(&outside, "[link](https://example.test/)")?;
    let escape = tmp.path().join("library").join("..").join("old.md");
    assert!(ImportPlan::preview(&escape).is_err());
    assert!(db.export(A, &escape).is_err());
    assert_eq!(db.history_review(A, "", 0)?.history_count, 0);
    db.save(&Record {
        scope: A,
        body: "可继续写入".into(),
        ..Default::default()
    })?;
    #[cfg(windows)]
    for s in [
        r"\\invalid.test\profiles\old.md",
        r"\\?\UNC\invalid.test\profiles\a.md",
        r"C:\profiles\COM0 .md",
        r"C:\profiles\LPT²\a.md",
        r"C:\profiles\CLOCK$.md",
        r"C:\profiles\old.md:stream",
        r"C:\profiles\NUL.txt",
        r"C:\profiles\..\a.md",
    ] {
        assert!(matches!(
            LocalPreview::inspect(A, s, 0, false),
            Err(Error::Denied)
        ));
        assert!(matches!(ImportPlan::preview(s), Err(Error::Denied)));
    }
    #[cfg(unix)]
    {
        let link = tmp.path().join("linked");
        std::os::unix::fs::symlink(tmp.path(), &link)?;
        assert!(matches!(
            ImportPlan::preview(link.join("old.md")),
            Err(Error::Denied)
        ));
        assert!(db.export(A, link.join("new.json")).is_err());
        assert!(!tmp.path().join("new.json").exists());
    }
    assert_eq!(
        fs::read_to_string(outside)?,
        "[link](https://example.test/)"
    );
    Ok(())
}
#[test]
fn shared_export_boundary_allows_one_complete_writer_and_no_replacement() -> zhi_data::Result<()> {
    use std::io::Read;
    use zhi_data::{check_local, open_local, write_local_new};
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("布局与主题 ✧.json");
    let first = vec![1u8; 98_001];
    let second = vec![2u8; 116_803];
    check_local(&path)?;
    let start = std::sync::Barrier::new(2);
    let outcomes = std::thread::scope(|pool| {
        let a = pool.spawn(|| {
            start.wait();
            write_local_new(&path, &first).is_ok()
        });
        let b = pool.spawn(|| {
            start.wait();
            write_local_new(&path, &second).is_ok()
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_ne!(outcomes.0, outcomes.1);
    let expected = if outcomes.0 { first } else { second };
    let mut actual = Vec::new();
    open_local(&path)?.read_to_end(&mut actual)?;
    assert_eq!(actual, expected);
    assert!(write_local_new(&path, b"replacement").is_err());
    assert_eq!(std::fs::read(path)?, expected);
    assert!(open_local(tmp.path()).is_err());
    assert!(write_local_new(&tmp.path().join("..").join("reject"), b"x").is_err());
    assert_eq!(std::fs::read_dir(tmp.path())?.count(), 1);
    Ok(())
}
