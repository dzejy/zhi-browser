use super::{Error, Files, ImportPlan, Kind, Record, Result, import_list};
use crate::{backup::snapshot, model::hash, store::open_file};
use rusqlite::OptionalExtension;
use std::fs;
const DB: &str = "browser-data/history.sqlite";
const WAL: &str = "browser-data/history.sqlite-wal";
const JSON: &str = "browser-data/history.json";

pub(super) fn add(p: &mut ImportPlan, files: &Files) -> Result<()> {
    if files
        .get("browser-data/history.sqlite-journal")
        .is_some_and(|bytes| !bytes.is_empty())
    {
        return Err(Error::Busy);
    }
    let Some(main) = files.get(DB) else {
        if files.contains_key(WAL) {
            return Err(Error::Damaged);
        }
        return import_list(p, files, JSON, Kind::History);
    };
    // SQLite may need to rebuild -shm. Open a byte-verified, isolated main+WAL
    // pair and use the Backup API to materialise its last committed transaction.
    if !main.starts_with(b"SQLite format 3\0") {
        return Err(Error::Damaged);
    }
    let dir = tempfile::Builder::new().prefix("zhi-legacy-").tempdir()?;
    let lease = crate::local_path::pin_directory(dir.path())?;
    let path = dir.path().join("history.sqlite");
    fs::write(&path, main)?;
    if let Some(wal) = files.get(WAL).filter(|v| !v.is_empty()) {
        if wal.len() < 32 || !matches!(&wal[..4], b"\x37\x7f\x06\x82" | b"\x37\x7f\x06\x83") {
            return Err(Error::Damaged);
        }
        fs::write(dir.path().join("history.sqlite-wal"), wal)?;
    }
    let src = open_file(&path, false)?;
    let version = src.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))?;
    if version > 1 {
        return Err(Error::Future);
    }
    if version!=1 || src.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('visits','meta') AND sql NOT LIKE 'CREATE VIRTUAL%'",[],|r|r.get::<_,usize>(0))?!=2 {
        return Err(Error::Damaged)
    }
    let db = snapshot(&src)?;
    drop(src);
    drop(lease);
    dir.close()?;
    let meta = |key: &str| {
        db.query_row("SELECT value FROM meta WHERE key=?", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
    };
    if meta("clean")?.as_deref() == Some("yes") {
        if let Some(raw) = files.get(JSON)
            && meta("export")? != Some(hash(raw))
        {
            p.skip("历史库与降级兼容文件不一致。为防止恢复已删除项目，暂不导入历史");
            return Ok(());
        }
    } else {
        p.warn("历史库上次未正常退出。已按 SQLite 已提交记录预览，忽略旧版 JSON");
    }
    let mut q = db.prepare("SELECT id,url,title,visitedAt FROM visits ORDER BY seq DESC")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let time = r.get(3)?;
        let item = Record {
            kind: Kind::History,
            url: r.get(1)?,
            title: r.get(2)?,
            created_ms: time,
            updated_ms: time,
            ..Record::default()
        };
        // Use the same migration key as the compatibility file.
        p.add(&format!("{JSON}/{id}"), item)?;
    }
    Ok(())
}
