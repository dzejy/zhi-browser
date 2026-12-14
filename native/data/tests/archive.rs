use std::fs;
use tempfile::tempdir;
use zhi_data::{BackupPassword, Error, Record, Result, Scope, Store};
#[test]
fn self_contained_encrypted_preview_recovery_and_no_stale_revival() -> Result<()> {
    let tmp = tempdir()?;
    let src = tmp.path().join("source");
    let file = tmp.path().join("备份.zhibackup");
    let target = tmp.path().join("recovered");
    let mut db = Store::open(&src)?;
    let scope = Scope {
        workspace: 12,
        environment: 4,
    };
    let note = db.save(&Record {
        scope,
        title: "archive-only-fixture".into(),
        ..Default::default()
    })?;
    let key = BackupPassword::take("local-example-passphrase".into());
    let weak = BackupPassword::take("bad".into());
    assert!(db.save_archive(&file, &weak).is_err());
    let receipt = db.save_archive(&file, &key)?;
    assert!(!fs::read(&file)?.windows(8).any(|p| p == b"archive-"));
    assert!(Store::inspect_archive(&file, &weak).is_err());
    let preview = Store::inspect_archive(&file, &key)?;
    assert_eq!(preview.info, receipt);
    assert_eq!(preview.scopes, [(scope, 1)]);
    db.restore_archive(&file, &key, &preview, &target)?;
    assert_eq!(
        Store::open(&target)?.get(scope, note.id)?,
        Some(note.clone())
    );
    db.delete(scope, note.id, note.version)?;
    assert!(
        db.restore_archive(&file, &key, &preview, tmp.path().join("stale"))
            .is_err()
    );
    assert!(matches!(
        Store::review_archive(&file, &key, &preview, false),
        Err(Error::Denied)
    ));
    let mut reviewed = Store::review_archive(&file, &key, &preview, true)?;
    assert!(reviewed.delete(scope, note.id, note.version).is_err());
    assert_eq!(reviewed.export(scope, tmp.path().join("review.json"))?, 1);
    assert_eq!(db.totals(scope)?.records, 0);
    let mut changed = fs::read(&file)?;
    changed[100] ^= 1;
    fs::write(file.clone(), changed)?;
    assert!(Store::review_archive(&file, &key, &preview, true).is_err());
    Ok(())
}
