//! Offline acceptance cases. Each test owns its directory and opens no URLs.
use std::fs;
use tempfile::tempdir;
use zhi_data::{
    Error, HISTORY_PAGE, HistoryRule, Kind, Record, Result, Scope, Store, history_host,
};

const A: Scope = Scope {
    workspace: 11,
    environment: 7,
};
const B: Scope = Scope {
    workspace: 12,
    environment: 7,
};
const C: Scope = Scope {
    workspace: 11,
    environment: 8,
};

fn visit(s: Scope, url: &str) -> Record {
    Record {
        kind: Kind::History,
        title: "历史".into(),
        scope: s,
        url: url.into(),
        ..Default::default()
    }
}

#[test]
fn exclusions_are_exact_host_bound_and_reject_malformed_input() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    for bad in [
        "https://host.test/",
        "name@host.test",
        "host:90",
        "host.test/path",
        "*.test",
        "a..test",
    ] {
        assert!(history_host(bad).is_err(), "{bad}");
    }
    assert_eq!(history_host("EXAMPLE.test.")?, "example.test");
    assert!(history_host("书籍.test")?.starts_with("xn--"));
    db.exclude_site(A, "example.test", true)?;
    assert!(db.exclude_site(A, "example.test", true).is_err());
    assert!(!db.site_excluded(A, "")?);
    for raw in [
        "not a link",
        "https://bad:secret@example.test",
        "file:///D:/x",
        "zhi://network",
    ] {
        assert!(db.site_excluded(A, raw).is_err());
    }
    assert!(!db.site_excluded(A, "https://sub.example.test/x")?);
    assert!(!db.site_excluded(B, "https://example.test/x")?);
    assert!(!db.site_excluded(C, "https://example.test/x")?);
    for url in [
        "https://example.test",
        "https://example.test./p",
        "http://EXAMPLE.test:8080/",
    ] {
        assert!(db.site_excluded(A, url)?);
        let mut r = visit(A, url);
        assert_eq!(db.save_history(&r)?, None);
        r.kind = Kind::Source;
        r.body = "排除词".to_owned();
        assert!(matches!(db.save(&r), Err(Error::Denied)));
    }
    assert!(db.save_history(&visit(A, "bad history")).is_err());
    assert!(
        db.save_history(&Record {
            private: true,
            ..visit(A, "https://example.test")
        })
        .is_err()
    );
    assert!(
        db.save_history(&visit(A, "https://a.example.test/"))?
            .is_some()
    );
    for s in [B, C] {
        assert!(
            db.save_history(&visit(s, "https://example.test"))?
                .is_some()
        );
    }
    let r = db.history_review(A, "EXAMPLE.test", 0)?;
    assert_eq!(r.excluded_sites, ["example.test"]);
    assert!(r.excluded && r.rows.is_empty());
    drop(db);
    let mut db = Store::open(dir.path())?;
    db.exclude_site(A, "EXAMPLE.test.", false)?;
    assert!(
        db.save_history(&visit(A, "https://example.test"))?
            .is_some()
    );
    assert!(db.search(A, None, "排除词", 10)?.is_empty());
    Ok(())
}

#[test]
fn quota_is_opt_in_versioned_and_never_replaces_a_visit_on_failure() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    let r = visit(A, "https://example.test/a");
    let first = db.save_history(&r)?.unwrap();
    let old = db.history_review(A, "example.test", 0)?;
    let cap = HistoryRule {
        days: 1,
        bytes: old.history_bytes,
    };
    db.set_history_rule(A, "example.test", old.rule, cap)?;
    assert!(
        db.set_history_rule(A, "example.test", old.rule, HistoryRule::default())
            .is_err()
    );
    assert_eq!(
        db.save_history(&Record {
            title: "替代词更长".into(),
            ..r.clone()
        })?,
        None
    );
    assert_eq!(db.get(A, first.id)?, Some(first));
    assert!(db.search(A, None, "替代词", 10)?.is_empty());
    assert_eq!(db.save_history(&visit(A, "https://example.test/b"))?, None);
    assert!(db.save_history(&visit(A, "https://other.test/"))?.is_some());
    db.set_history_rule(
        A,
        "",
        HistoryRule::default(),
        HistoryRule { days: 30, bytes: 1 },
    )?;
    assert_eq!(db.save_history(&visit(A, "https://new.test/"))?, None);
    assert!(db.save_history(&visit(B, "https://new.test/"))?.is_some());
    drop(db);
    let conn = rusqlite::Connection::open(dir.path().join("library.sqlite3"))?;
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        3
    );
    assert_eq!(
        conn.query_row(
            "SELECT used FROM history_limits WHERE host='example.test'",
            [],
            |r| r.get::<_, u64>(0)
        )?,
        old.history_bytes
    );
    drop(conn);
    let mut db = Store::open(dir.path())?;
    let both = db.history_review(A, "example.test", 0)?;
    assert_eq!(both.rule, cap);
    assert!(both.scope_limit_reached);
    assert_eq!(both.scope_rule.days, 30);
    assert_eq!(both.rows[0].expires_after, 1);
    assert_eq!(db.history_review(A, "", 0)?.history_count, 2);
    let global = db.history_review(A, "", 0)?;
    assert_eq!(
        global
            .rows
            .iter()
            .find(|v| v.host == "example.test")
            .unwrap()
            .expires_after,
        1
    );
    assert_eq!(
        global
            .rows
            .iter()
            .find(|v| v.host == "other.test")
            .unwrap()
            .expires_after,
        30
    );
    assert_eq!(
        db.history_review(A, "other.test", 0)?.rows[0].expires_after,
        30
    );
    assert_eq!(
        db.history_review(B, "new.test", 0)?.rows[0].expires_after,
        0
    );
    assert_eq!(db.save_history(&visit(A, "https://other.test/2"))?, None);
    let backup = dir.path().join("new.sqlite3");
    db.backup(&backup)?;
    assert!(fs::metadata(backup)?.len() > 0);
    Ok(())
}

#[test]
fn history_page_selection_is_atomic_and_keeps_saved_material() -> Result<()> {
    let dir = tempdir()?;
    let mut db = Store::open(dir.path())?;
    for i in 0..HISTORY_PAGE + 2 {
        db.save(&Record {
            created_ms: 1 + i as i64,
            ..visit(A, &format!("https://example.test/{i}"))
        })?;
    }
    let other = db.save(&visit(B, "https://example.test/0"))?;
    let old_note = db.save(&Record {
        scope: A,
        body: "旧版内容".into(),
        ..Default::default()
    })?;
    let note = db.save(&Record {
        body: "独立笔记".into(),
        ..old_note
    })?;
    db.set_history_rule(
        A,
        "",
        HistoryRule::default(),
        HistoryRule { days: 1, bytes: 0 },
    )?;
    let review = db.history_review(A, "", 0)?;
    assert_eq!(review.rows.len(), HISTORY_PAGE);
    assert!(review.rows.iter().all(|r| r.expired));
    assert_eq!(review.saved_count, 1);
    assert!(review.revision_bytes > 0);
    assert_eq!(db.history_review(A, "", HISTORY_PAGE)?.rows.len(), 2);
    let old = &review.rows[0];
    for invalid in [
        (other.id, other.version),
        (note.id, note.version),
        (old.id, old.version),
    ] {
        assert!(
            db.prune_history(A, &[(old.id, old.version), invalid])
                .is_err()
        );
        assert!(db.get(A, old.id)?.is_some());
    }
    let stale = &review.rows[1];
    db.save_history(&visit(A, "https://example.test/1"))?;
    assert!(
        db.prune_history(A, &[(old.id, old.version), (stale.id, stale.version)])
            .is_err()
    );
    assert_eq!(db.prune_history(A, &[(old.id, old.version)])?, [old.id]);
    assert!(db.get(A, old.id)?.is_none());
    assert_eq!(db.get(A, note.id)?, Some(note));
    assert_eq!(db.get(B, other.id)?, Some(other));
    assert_eq!(db.history_review(A, "", 0)?.history_count, HISTORY_PAGE + 1);
    let used = db.history_review(A, "", 0)?.history_bytes;
    let conn = rusqlite::Connection::open(dir.path().join("library.sqlite3"))?;
    assert_eq!(
        conn.query_row("SELECT used FROM history_limits WHERE host=''", [], |r| r
            .get::<_, u64>(
            0
        ))?,
        used
    );
    db.clear_history(A)?;
    assert_eq!(
        conn.query_row("SELECT used FROM history_limits WHERE host=''", [], |r| r
            .get::<_, u64>(
            0
        ))?,
        0
    );
    Ok(())
}
