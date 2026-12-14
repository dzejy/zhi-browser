//! Crash recovery uses only a re-executed test child and fresh project-local files.
use rusqlite::Connection;
use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use zhi_data::{Kind, Record, Scope, Store};

const S: Scope = Scope {
    workspace: 1,
    environment: 2,
};
const CHILD: &str = "ZHI_ISOLATED_CRASH_TARGET";

#[test]
fn child_writer() {
    let Some(path) = env::var_os(CHILD) else {
        return;
    };
    let path = PathBuf::from(path).canonicalize().unwrap();
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("zhi-wal-child-")
    );
    assert_eq!(
        path.parent().unwrap(),
        env::temp_dir().canonicalize().unwrap()
    );
    assert!(fs::read_dir(&path).unwrap().next().is_none());
    let mut db = Store::open(&path).unwrap();
    db.save_state(r#"{"workspace":1,"title":"已提交"}"#)
        .unwrap();
    let note = |title: &str| Record {
        scope: S,
        title: title.into(),
        kind: Kind::Note,
        ..Default::default()
    };
    db.save(&note("已提交笔记")).unwrap();
    let gone = db.save(&note("已撤销笔记")).unwrap();
    db.begin_delete(S, gone.id, gone.version).unwrap();

    // Force the uncommitted transaction to spill to disk and leave WAL frames.
    let writer = Connection::open(path.join("library.sqlite3")).unwrap();
    writer.execute_batch("PRAGMA cache_size=6; BEGIN IMMEDIATE;
        UPDATE profile SET state_json='uncommitted';
        WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<1000)
        INSERT INTO records(workspace,environment,kind,tab,document,title,url,host,body,anchor,folder,position,created_ms,updated_ms,version,batch)
        SELECT 1,2,3,0,0,'未提交','','',printf('%090d',i),'','',i,1,1,1,'uncommitted' FROM seq;").unwrap();
    fs::write(path.join("ready"), b"ok").unwrap();
    thread::sleep(Duration::from_secs(30));
}

#[test]
fn process_interruption_keeps_committed_state_and_resumes_cleanup() {
    let tmp = tempfile::Builder::new()
        .prefix("zhi-wal-child-")
        .tempdir()
        .unwrap();
    let path = tmp.path();
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "child_writer", "--nocapture"])
        .env(CHILD, path)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !path.join("ready").exists() && start.elapsed() < Duration::from_secs(20) {
        if let Some(exit) = child.try_wait().unwrap() {
            panic!("unexpected child exit {exit}")
        }
        thread::sleep(Duration::from_millis(15))
    }
    child.kill().unwrap();
    let exit = child.wait().unwrap();
    assert!(path.join("ready").exists());
    assert!(!exit.success());
    let wal = fs::metadata(path.join("library.sqlite3-wal"))
        .unwrap()
        .len();
    println!("killed only fixture writer, WAL={wal} bytes");
    assert!(wal > 4096);
    let mut db = Store::open(path).unwrap();
    assert_eq!(
        db.load_state().unwrap().unwrap(),
        r#"{"workspace":1,"title":"已提交"}"#
    );
    assert_eq!(db.pending_cleanup().unwrap().records, 0);
    assert_eq!(db.totals(S).unwrap().records, 1);
    assert_eq!(db.search(S, None, "已提交笔记", 8).unwrap().len(), 1);
    assert!(db.search(S, None, "已撤销", 8).unwrap().is_empty());
    db.rebuild_index().unwrap();
    assert!(db.search(S, None, "未提交", 8).unwrap().is_empty());
    db.save_state(r#"{"workspace":2}"#).unwrap();
    println!("uncommitted batch rolled back, removed note inaccessible, new state write accepted");
}
