use rusqlite::Connection;
use serde_json::json;
use std::fs;
use std::time::Instant;
use tempfile::tempdir;
use zhi_data::{Error, Kind, Record, Result, Scope, Search, Store, safe_link};

const A: Scope = Scope {
    workspace: 2,
    environment: 1,
};
const B: Scope = Scope {
    workspace: 3,
    environment: 1,
};
const C: Scope = Scope {
    workspace: 2,
    environment: 2,
};

#[test]
fn offline_and_invalid_database_families_do_not_create_or_recover_files() -> Result<()> {
    use zhi_data::{LocalSecrets, downloads::Queue};
    let temp = tempdir()?;
    let dir = temp.path();
    let marker = dir.join("offline-manifest.json");
    fs::write(&marker, b"test-only")?;
    assert!(Store::open(dir).is_err());
    assert!(LocalSecrets::open(dir).is_err());
    assert!(Queue::open(dir).is_err());
    assert_eq!(fs::read_dir(dir)?.count(), 1);
    assert_eq!(fs::read(&marker)?, b"test-only");
    fs::remove_file(marker)?;

    let escape = dir.join("child").join("..").join("other");
    assert!(Store::open(&escape).is_err());
    assert!(LocalSecrets::open(&escape).is_err());
    assert!(Queue::open(&escape).is_err());
    assert_eq!(fs::read_dir(dir)?.count(), 0);

    let orphan = dir.join("library.sqlite3-wal");
    fs::write(&orphan, b"must stay")?;
    assert!(matches!(Store::open(dir), Err(Error::Damaged)));
    assert!(!dir.join("library.sqlite3").exists());
    assert_eq!(fs::read(&orphan)?, b"must stay");
    fs::remove_file(orphan)?;
    let mut db = Store::open(dir)?;
    db.save_state(r#"{"title":"offline data"}"#)?;
    drop(db);
    for suffix in ["-journal", "-shm", "-wal"] {
        let sibling = dir.join(format!("library.sqlite3{suffix}"));
        fs::create_dir(&sibling)?;
        assert!(Store::open(dir).is_err());
        assert!(Store::read_only(dir).is_err());
        fs::remove_dir(sibling)?;
    }
    let db = Store::open(dir)?;
    assert_eq!(
        db.load_state()?.as_deref(),
        Some(r#"{"title":"offline data"}"#)
    );
    drop(db);

    let orphan = dir.join("local-sealed.sqlite3-shm");
    fs::write(&orphan, b"must stay")?;
    assert!(LocalSecrets::open(dir).is_err());
    assert!(!dir.join("local-sealed.sqlite3").exists());
    fs::remove_file(orphan)?;
    let _ = LocalSecrets::open(dir)?.host_id()?;

    let transfers = dir.join("transfers");
    fs::create_dir(&transfers)?;
    let orphan = transfers.join("queue.sqlite3-journal");
    fs::write(&orphan, b"must stay")?;
    assert!(Queue::open(dir).is_err());
    assert!(!transfers.join("queue.sqlite3").exists());
    assert_eq!(fs::read(&orphan)?, b"must stay");
    fs::remove_file(orphan)?;
    assert!(Queue::open(dir)?.list(A)?.is_empty());
    Ok(())
}

fn row(i: usize) -> Record {
    Record {
        scope: A,
        kind: Kind::Source,
        title: format!("山路和测试 #{i}"),
        url: format!("https://example.test/docs/{i}"),
        body: format!("这是 Rust 与雪线的混合样本 #{i}"),
        created_ms: 1_700_000_000_000 + i as i64,
        ..Record::default()
    }
}

#[test]
fn state_busy_concurrent_future_damaged() -> Result<()> {
    let profile = tempdir()?;
    let file = profile.path().join("library.sqlite3");
    let mut a = Store::open(profile.path())?;
    let mut b = Store::open(profile.path())?;
    assert_eq!(a.load_state()?, None);
    let good = r#"{"windows":[{"title":"昨天的研究"}]}"#;
    a.save_state(good)?;
    for bad in [
        "[",
        "null",
        "{}",
        r#"{"tabs":[{"private":true}]}"#,
        r#"{"services":[{"apiKey":"fake"}]}"#,
    ] {
        if bad == "{}" {
            assert!(matches!(b.save_state(bad), Err(Error::Conflict)))
        } else {
            assert!(a.save_state(bad).is_err())
        }
        assert_eq!(a.load_state()?.as_deref(), Some(good));
    }
    let db = Connection::open(&file)?;
    db.execute_batch("BEGIN IMMEDIATE")?;
    assert!(matches!(a.save_state("{}"), Err(Error::Busy)));
    db.execute_batch("ROLLBACK")?;
    drop(a);
    drop(b);
    let mut a = Store::open(profile.path())?;
    assert_eq!(a.load_state()?.as_deref(), Some(good));
    a.save_state("{}")?;
    drop(a);
    db.execute_batch("PRAGMA user_version=33;")?;
    drop(db);
    let original = fs::read(&file)?;
    assert!(matches!(Store::open(profile.path()), Err(Error::Future)));
    assert_eq!(fs::read(&file)?, original);
    for bad in [b"corrupt".as_slice(), b"", &[1; 1024]] {
        fs::write(&file, bad)?;
        assert!(Store::open(profile.path()).is_err());
        assert_eq!(fs::read(&file)?, bad)
    }
    Ok(())
}

#[test]
fn one_scope_at_a_time_and_private_exclusion() -> Result<()> {
    let profile = tempdir()?;
    let mut s = Store::open(profile.path())?;
    let first = s.save(&row(1))?;
    for scope in [B, C] {
        assert!(s.get(scope, first.id)?.is_none());
        assert!(s.search(scope, None, "", 50)?.is_empty());
        assert!(s.delete(scope, first.id, 1).is_err());
        assert!(
            s.save(&Record {
                scope,
                ..first.clone()
            })
            .is_err()
        );
    }
    assert!(
        s.save(&Record {
            private: true,
            ..row(33)
        })
        .is_err()
    );
    assert!(
        s.save_all(&[
            row(2),
            Record {
                excluded: true,
                ..row(3)
            }
        ])
        .is_err()
    );
    assert_eq!(s.totals(A)?.records, 1);
    let path = profile.path().join("范围 A.json");
    assert_eq!(s.export(A, &path)?, 1);
    assert!(s.export(B, &path).is_err());
    let exported: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(exported, json!({"schema":1,"records":[first]}));
    assert_eq!(
        safe_link("https://example.test/doc?token=fixture#private")?,
        "https://example.test/doc"
    );
    for raw in [
        "https://example.test/doc#login?code=fixture",
        "https://example.test/doc?v=1#/login/callback?%73ignature=fixture",
        "https://example.test/doc#/?api_key=fixture",
        "https://example.test/doc#session=fixture",
    ] {
        assert_eq!(safe_link(raw)?, "https://example.test/doc");
    }
    let ordinary = "https://example.test/doc?v=1#/section?part=2";
    assert_eq!(safe_link(ordinary)?, ordinary);
    assert!(safe_link("https://x@y.test/").is_err());
    assert!(safe_link("javascript:alert(0)").is_err());
    assert!(safe_link("https://site.test\rX").is_err());
    Ok(())
}

#[test]
fn phrase_index_and_short_chinese() -> Result<()> {
    let profile = tempdir()?;
    let mut s = Store::open(profile.path())?;
    let input = (0..12_000)
        .map(|i| {
            let mut sample = row(i);
            if i % 997 == 0 {
                sample.body.push_str(" 竹径 GeoSurvey 地图");
            }
            if i % 173 == 0 {
                sample.body.push_str(" 竹林");
            }
            sample
        })
        .collect::<Vec<_>>();
    let start = Instant::now();
    let saved = s.save_all(&input)?;
    let ms = start.elapsed().as_millis();
    let mut times = Vec::new();
    for i in 0..100 {
        let tick = Instant::now();
        let res = s.search(A, Some(Kind::Source), &format!("样本 #{}", 10_000 + i), 50)?;
        times.push(tick.elapsed().as_micros());
        assert_eq!(res, vec![saved[10_000 + i].clone()]);
    }
    times.sort();
    eprintln!(
        "SQLite {} records={} insert_ms={ms} query_us n={} median={} p95={} max={}",
        rusqlite::version(),
        saved.len(),
        times.len(),
        times[49],
        times[94],
        times[99]
    );
    assert_eq!(s.search(A, None, "雪", 24)?.len(), 24);
    assert_eq!(s.search(A, None, "雪线", 24)?.len(), 24);
    assert_eq!(s.search(A, None, "Ru", 24)?, s.search(A, None, "rU", 24)?);
    assert_eq!(s.search(A, None, "RU", 24)?.len(), 24);
    assert_eq!(s.search(A, None, "99", 24)?.len(), 24);
    assert_eq!(s.search(A, None, "uSt 与雪线", 24)?.len(), 24);
    assert_eq!(s.search(A, None, "example.test/docs/901", 50)?.len(), 11);
    // The expected population is computed without SQL or FTS. Include
    // infrequent one/two-character terms to force real scope scans.
    for (group, needle) in [
        ("one-han", "竹"),
        ("two-han", "竹径"),
        ("english", "gEoSurvey"),
        ("url", "EXAMPLE.test/docs/901"),
        ("mixed", "SURVEY 地图"),
    ] {
        let pattern = needle.to_ascii_lowercase();
        let mut expected = saved
            .iter()
            .filter(|r| {
                [&r.title, &r.url, &r.body]
                    .iter()
                    .any(|part| part.to_ascii_lowercase().contains(&pattern))
            })
            .map(|r| r.id)
            .collect::<Vec<_>>();
        expected.sort_unstable();
        assert!(!expected.is_empty() && expected.len() < 250);
        let mut times = Vec::new();
        for _ in 0..20 {
            let tick = Instant::now();
            let rows = s.search(A, Some(Kind::Source), needle, 250)?;
            times.push(tick.elapsed().as_micros());
            let mut actual = rows.iter().map(|r| r.id).collect::<Vec<_>>();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{group}");
        }
        times.sort_unstable();
        eprintln!(
            "group={group} exact_id_set={}/{} n={} query_us median={} p95={} max={}",
            expected.len(),
            expected.len(),
            times.len(),
            times[9],
            times[18],
            times[19]
        );
    }
    {
        let db = Connection::open_with_flags(
            profile.path().join("library.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let (index, records, total): (i64, i64, i64) = db.query_row(
            "SELECT SUM(pgsize) FILTER (WHERE name GLOB 'words_*'),
                    SUM(pgsize) FILTER (WHERE name='records'), SUM(pgsize) FROM dbstat",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert!(index > 0 && records > 0 && index + records <= total);
        eprintln!("dbstat bytes fts5_shadows={index} records={records} all_objects={total}");
    }
    let mut q = Search {
        scope: A,
        query: "样本",
        since_ms: Some(input[4].created_ms),
        before_ms: Some(input[9].created_ms),
        site: Some("EXAMPLE.TEST"),
        limit: 20,
        ..Default::default()
    };
    assert_eq!(s.find(q.clone())?.len(), 5);
    q.offset = 4;
    assert_eq!(s.find(q)?, vec![saved[4].clone()]);
    for x in ["\" OR \"", "%", "_", "x' OR 1", "-*"] {
        assert!(s.search(A, None, x, 1)?.is_empty());
    }
    s.rebuild_index()?;
    drop(s);
    let s = Store::open(profile.path())?;
    assert_eq!(s.totals(A)?.records, 12_000);
    assert_eq!(s.search(A, None, "样本 #11801", 1)?[0], saved[11801]);
    Ok(())
}

#[test]
fn delete_prevents_late_update_and_resumes_after_restart() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    let visit = Record {
        kind: Kind::History,
        body: String::new(),
        ..row(16)
    };
    let old = db.save(&visit)?;
    let recent = db.save(&Record {
        title: "新标题".into(),
        ..visit.clone()
    })?;
    assert_eq!(recent.id, old.id);
    assert_eq!(recent.version, 2);
    assert!(db.delete(A, old.id, old.version).is_err());
    db.begin_delete(A, recent.id, recent.version)?;
    assert_eq!(db.pending_cleanup()?.records, 1);
    assert!(db.search(A, None, "新标题", 1)?.is_empty());
    assert!(db.save(&recent).is_err());
    drop(db);
    let mut db = Store::open(dir.path())?;
    assert_eq!(db.pending_cleanup()?.records, 0);
    for _ in 0..256 {
        assert!(matches!(db.save(&old), Err(Error::Conflict)))
    }
    db.rebuild_index()?;
    assert_eq!(db.totals(A)?.records, 0);
    db.save(&visit)?;
    let keep = db.save(&Record {
        scope: B,
        ..visit.clone()
    })?;
    let note = db.save(&row(75))?;
    assert_eq!(db.clear_history(A)?, 1);
    assert_eq!(db.get(B, keep.id)?, Some(keep));
    assert_eq!(db.get(A, note.id)?, Some(note));
    Ok(())
}
