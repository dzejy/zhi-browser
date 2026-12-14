use std::fs;
use tempfile::tempdir;
use zhi_data::{Error, Record, Result, Scope, Store};

#[test]
fn checks_wal_checksum_no_clobber_and_erasure_epoch() -> Result<()> {
    let temp = tempdir()?;
    let src = temp.path().join("测试 资料");
    let copy = temp.path().join("隔离验证");
    let mut db = Store::open(&src)?;
    let saved = db.save(&Record {
        body: "回到这里".into(),
        ..Default::default()
    })?;
    db.save_state(r#"{"workspace":1}"#)?;
    assert!(src.join("library.sqlite3-wal").metadata()?.len() > 0);
    let output = temp.path().join("资料备份.sqlite3");
    let info = db.backup(&output)?;
    assert!(db.backup(&output).is_err());
    assert_eq!(info.records, 1);
    let foreign = Store::open(temp.path().join("另一资料"))?;
    assert!(matches!(
        foreign.restore_copy(&output, &info, None, &copy),
        Err(Error::Conflict)
    ));
    db.restore_copy(&output, &info, None, &copy)?;
    assert!(db.restore_copy(&output, &info, None, &copy).is_err());
    let s = Store::open(&copy)?;
    assert_eq!(s.get(Scope::default(), saved.id)?, Some(saved.clone()));
    assert_eq!(s.load_state()?, db.load_state()?);
    let mut bad = fs::read(&output)?;
    bad[0] ^= 1;
    let damaged = temp.path().join("改动");
    let reserved = temp.path().join("不会创建");
    fs::write(&damaged, bad)?;
    assert!(matches!(
        db.restore_copy(damaged, &info, None, &reserved),
        Err(Error::Damaged)
    ));
    assert!(!reserved.exists());
    db.delete(saved.scope, saved.id, saved.version)?;
    assert!(matches!(
        db.restore_copy(output, &info, None, &reserved),
        Err(Error::Conflict)
    ));
    assert!(!reserved.exists());
    Ok(())
}

#[test]
fn encrypted_backup_rejects_bad_key_but_recovers_with_correct_key() -> Result<()> {
    let temp = tempdir()?;
    let mut db = Store::open(temp.path().join("src"))?;
    let fixture = "隔离备份不应出现原文";
    let key = b"synthetic test password";
    db.save(&Record {
        body: fixture.into(),
        ..Default::default()
    })?;
    let output = temp.path().join("sealed");
    let dst = temp.path().join("recovered");
    let info = db.encrypted_backup(&output, key)?;
    let raw = fs::read(&output)?;
    assert!(!raw.windows(fixture.len()).any(|b| b == fixture.as_bytes()));
    assert!(!raw.windows(key.len()).any(|b| b == key));
    assert!(matches!(
        db.restore_copy(&output, &info, Some(b"wrong"), &dst),
        Err(Error::Denied)
    ));
    assert!(!dst.exists());
    db.restore_copy(&output, &info, Some(key), &dst)?;
    let recovered = Store::open(&dst)?;
    assert_eq!(
        recovered.search(Scope::default(), None, fixture, 1)?.len(),
        1
    );
    Ok(())
}
