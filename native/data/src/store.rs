use crate::model::{hash, now_ms};
use crate::{Error, Kind, Record, Result, Scope, Search};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use std::{fs, io::Write, path::Path, time::Duration};
use tempfile::NamedTempFile;
use url::Url;

pub(crate) const FILE: &str = "library.sqlite3";
const APP: i64 = 0x5A484935;
const VERSION: i64 = 2;
// Optional features upgrade in the same transaction as their first use.
// v3 adds history limits. v4 adds user-attached screenshots and includes v3.
// v5 records explicit per-scope denials for excerpt transfers. An old
// reader that does not enforce them must not open the modified profile.
const MAX_VERSION: i64 = 5;
const COLUMNS: &str = "id,workspace,environment,kind,tab,document,title,url,body,anchor,folder,position,created_ms,updated_ms,version";
const MAX_BATCH: usize = 100_000;
const MAX_JSON: usize = 16 * 1024 * 1024;
const MAX_RESULT: usize = 32 * 1024 * 1024;

pub struct Store {
    pub(crate) db: Connection,
    state_revision: u64,
    _lease: crate::local_path::DirectoryLease,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub records: usize,
    pub history: usize,
    pub bookmarks: usize,
    pub notes: usize,
    pub bytes: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Cleanup {
    pub records: usize,
    pub pending_checkpoint: bool,
}

fn decode(r: &Row<'_>) -> rusqlite::Result<Record> {
    Ok(Record {
        id: r.get(0)?,
        scope: Scope {
            workspace: r.get(1)?,
            environment: r.get(2)?,
        },
        kind: Kind::parse(r.get(3)?)?,
        tab: r.get(4)?,
        document: r.get(5)?,
        title: r.get(6)?,
        url: r.get(7)?,
        body: r.get(8)?,
        anchor: r.get(9)?,
        folder: r.get(10)?,
        position: r.get(11)?,
        created_ms: r.get(12)?,
        updated_ms: r.get(13)?,
        version: r.get(14)?,
        ..Record::default()
    })
}

fn state_json(data: &str) -> Result<()> {
    if data.len() > MAX_JSON {
        return Err(Error::Invalid("会话快照过大"));
    }
    let value = serde_json::from_str::<serde_json::Value>(data)?;
    if !value.is_object() {
        return Err(Error::Invalid("会话快照必须为对象"));
    }
    // Defence in depth: actual ownership, exclusions and credentials are resolved by
    // the browser core before its serializable snapshot reaches the storage thread.
    fn forbidden(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::String(raw) => raw.starts_with("zhi5.dpapi."),
            serde_json::Value::Array(a) => a.iter().any(forbidden),
            serde_json::Value::Object(m) => m.iter().any(|(k, v)| {
                let k = k.replace(['_', '-'], "").to_ascii_lowercase();
                (matches!(
                    k.as_str(),
                    "isincognito" | "incognito" | "isprivate" | "private" | "temporary"
                ) && v.as_bool() == Some(true))
                    || (matches!(
                        k.as_str(),
                        "apikey"
                            | "password"
                            | "cookie"
                            | "cookies"
                            | "secret"
                            | "accesstoken"
                            | "refreshtoken"
                            | "proxypassword"
                            | "subscriptionurl"
                    ) && !v.is_null()
                        && !v.is_boolean()
                        && v.as_str() != Some(""))
                    || forbidden(v)
            }),
            _ => false,
        }
    }
    if forbidden(&value) {
        return Err(Error::Denied);
    }
    Ok(())
}

pub(crate) fn check_sqlite(db: &Connection) -> Result<()> {
    if db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok" {
        return Err(Error::Damaged);
    }
    Ok(())
}

pub(crate) fn validate_library(db: &Connection) -> Result<u64> {
    let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
    if version > MAX_VERSION {
        return Err(Error::Future);
    }
    if !(1..=MAX_VERSION).contains(&version)
        || db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != APP
    {
        return Err(Error::Damaged);
    }
    check_sqlite(db)?;
    let required = match version {
        1 => 7,
        2 => 11,
        3 => 12,
        4 => 13,
        _ => 14,
    };
    let tables=db.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
        ('profile','records','words','removed','revisions','citations','imports','watches','excerpt_origins','local_files','exclusions','history_limits','screenshots','share_denials')",[],|row|row.get::<_,i64>(0))?;
    if tables != required {
        return Err(Error::Damaged);
    }
    if version >= 3
        && db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='trigger'
        AND tbl_name='records' AND name IN ('history_added','history_changed','history_removed')",
            [],
            |r| r.get::<_, i64>(0),
        )? != 3
    {
        return Err(Error::Damaged);
    }
    if db
        .query_row("PRAGMA foreign_key_check", [], |_| Ok(()))
        .optional()?
        .is_some()
    {
        return Err(Error::Damaged);
    }
    let revision = db.query_row(
        "SELECT state_revision FROM profile WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    read_state(db)?;
    Ok(revision)
}

pub(crate) fn open_file(path: &Path, write: bool) -> Result<Connection> {
    if !crate::local_path::sqlite_family(path)? {
        return Err(Error::Damaged);
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let db = Connection::open_with_flags(
        path,
        flags | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(400))?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;",
    )?;
    Ok(db)
}

fn read_state(db: &Connection) -> Result<Option<String>> {
    let (json, expected, rev): (Option<String>, Option<String>, u64) = db.query_row(
        "SELECT state_json, sha256, state_revision FROM profile WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    match (json, expected) {
        (None, None) if rev == 0 => Ok(None),
        (Some(body), Some(sha)) if rev > 0 && hash(&body) == sha => {
            state_json(&body)?;
            Ok(Some(body))
        }
        _ => Err(Error::Damaged),
    }
}

fn bootstrap(dir: &Path, path: &Path) -> Result<()> {
    let temp = NamedTempFile::new_in(dir)?;
    {
        let mut db = open_file(temp.path(), true)?;
        let t = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        t.execute_batch(include_str!("schema.sql"))?;
        t.execute_batch(include_str!("schema_v2.sql"))?;
        t.commit()?;
        validate_library(&db)?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)
        .map_err(|e| Error::Io(e.error))?;
    Ok(())
}

pub(crate) fn lookup(db: &Connection, s: Scope, id: u64) -> Result<Option<Record>> {
    Ok(db.prepare_cached(&format!("SELECT {COLUMNS} FROM records WHERE id=? AND workspace=? AND environment=? AND purging=0"))?
        .query_row(params![id,s.workspace,s.environment],decode).optional()?)
}

pub(crate) fn write_record(
    db: &Connection,
    req: &Record,
    origin: Option<(&str, &str)>,
) -> Result<Record> {
    let mut row = req.validated()?;
    let s = row.scope;
    let h = Url::parse(&row.url)
        .ok()
        .and_then(|u| u.host_str().map(ToOwned::to_owned))
        .unwrap_or_default();
    let now = now_ms();
    if crate::history::excluded(db, s, &h)? {
        return Err(Error::Denied);
    }
    if row.id == 0 && origin.is_none() && matches!(row.kind, Kind::Bookmark | Kind::History) {
        let last=db.prepare_cached(&format!("SELECT {COLUMNS} FROM records WHERE workspace=? AND environment=? AND kind=? AND url=? AND purging=0 ORDER BY updated_ms DESC,id DESC LIMIT 1"))?
            .query_row(params![s.workspace,s.environment,row.kind as i64,row.url],decode).optional()?;
        if let Some(prev) = last {
            if row.kind == Kind::Bookmark {
                return Ok(prev);
            }
            row.id = prev.id;
            row.version = prev.version;
            if row.title.is_empty() {
                row.title = prev.title
            }
        }
    }
    if row.id == 0 {
        row.version = 1;
        if row.created_ms == 0 {
            row.created_ms = now
        }
        if row.updated_ms == 0 {
            row.updated_ms = row.created_ms
        }
        db.prepare_cached("INSERT INTO records(workspace,environment,kind,tab,document,title,url,host,body,anchor,folder,position,created_ms,updated_ms,version,import_key,batch) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,1,?,?)")?
            .execute(params![s.workspace,s.environment,row.kind as i64,row.tab,row.document,row.title,row.url,h,row.body,row.anchor,row.folder,row.position,row.created_ms,row.updated_ms,origin.map(|k|k.0),origin.map(|k|k.1)])?;
        row.id = db.last_insert_rowid() as u64;
    } else {
        let old = lookup(db, s, row.id)?.ok_or(Error::Conflict)?;
        if row.version != old.version || row.kind != old.kind || origin.is_some() {
            return Err(Error::Conflict);
        }
        if old.kind == Kind::Excerpt
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM excerpt_origins WHERE copy=?1)
                    OR EXISTS(SELECT 1 FROM local_files WHERE source=?1)",
                [row.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::Denied);
        }
        if matches!(row.kind, Kind::Note | Kind::Source | Kind::Excerpt) {
            db.execute(
                "INSERT INTO revisions(id,version,payload) VALUES(?,?,?)",
                params![old.id, old.version, serde_json::to_string(&old)?],
            )?;
        }
        row.created_ms = old.created_ms;
        row.updated_ms = now;
        let changed=db.prepare_cached("UPDATE records SET tab=?,document=?,title=?,url=?,host=?,body=?,anchor=?,folder=?,position=?,updated_ms=?,version=version+1 WHERE id=? AND workspace=? AND environment=? AND version=? AND purging=0")?
            .execute(params![row.tab,row.document,row.title,row.url,h,row.body,row.anchor,row.folder,row.position,row.updated_ms,row.id,s.workspace,s.environment,row.version])?;
        if changed != 1 {
            return Err(Error::Conflict);
        }
        row.version += 1;
    }
    Ok(row)
}

impl Store {
    /// Inspect an existing library without creating a profile, migrating its
    /// schema, resuming deletion, opening websites or starting background work.
    pub fn read_only(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let lease = crate::local_path::pin_directory(dir)?;
        let mut store = Self::review_connection(open_file(&dir.join(FILE), false)?)?;
        store._lease = lease;
        Ok(store)
    }
    pub(crate) fn review_connection(db: Connection) -> Result<Self> {
        db.execute_batch("PRAGMA query_only=ON;")?;
        let state_revision = validate_library(&db)?;
        Ok(Self {
            db,
            state_revision,
            _lease: Default::default(),
        })
    }

    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        crate::local_path::active_profile(dir)?;
        let lease = crate::local_path::create_directory(dir)?;
        crate::local_path::active_profile(dir)?;
        let path = dir.join(FILE);
        if !crate::local_path::sqlite_family(&path)? {
            bootstrap(dir, &path)?;
        }
        if !path.is_file()
            || fs::symlink_metadata(&path)?.file_type().is_symlink()
            || path.metadata()?.len() < 100
        {
            return Err(Error::Damaged);
        }
        let mut db = open_file(&path, true)?;
        let state_revision = validate_library(&db)?;
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? < VERSION {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1 {
                tx.execute_batch(include_str!("schema_v2.sql"))?;
                validate_library(&tx)?;
            }
            tx.commit()?;
        }
        if db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))? != "wal" {
            return Err(Error::Invalid("无法建立 WAL 日志"));
        }
        db.execute_batch(
            "PRAGMA synchronous=FULL; PRAGMA secure_delete=ON; PRAGMA wal_autocheckpoint=512;",
        )?;
        let mut store = Self {
            db,
            state_revision,
            _lease: lease,
        };
        if store.pending_cleanup()? != Cleanup::default() {
            store.finish_cleanup()?;
        }
        Ok(store)
    }

    pub fn load_state(&self) -> Result<Option<String>> {
        read_state(&self.db)
    }
    pub fn save_state(&mut self, json: &str) -> Result<()> {
        state_json(json)?;
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if t.execute(
            "UPDATE profile SET state_json=?,sha256=?,state_revision=state_revision+1
            WHERE singleton=1 AND state_revision=?",
            params![json, hash(json), self.state_revision],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        t.commit()?;
        self.state_revision += 1;
        Ok(())
    }

    pub fn get(&self, scope: Scope, id: u64) -> Result<Option<Record>> {
        lookup(&self.db, scope, id)
    }

    pub fn save(&mut self, req: &Record) -> Result<Record> {
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = write_record(&t, req, None)?;
        t.commit()?;
        Ok(row)
    }

    /// Atomic batch for paired excerpts, note drafts, or local extraction.
    pub fn save_all(&mut self, reqs: &[Record]) -> Result<Vec<Record>> {
        if reqs.len() > MAX_BATCH {
            return Err(Error::Invalid("批量记录过多"));
        }
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let rows = reqs
            .iter()
            .map(|v| write_record(&t, v, None))
            .collect::<Result<Vec<_>>>()?;
        t.commit()?;
        Ok(rows)
    }

    pub fn search(
        &self,
        scope: Scope,
        kind: Option<Kind>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Record>> {
        self.find(Search {
            scope,
            kind,
            query,
            limit,
            ..Search::default()
        })
    }

    pub fn find(&self, q: Search<'_>) -> Result<Vec<Record>> {
        if q.query.len() > 4096
            || q.query.contains('\0')
            || q.limit > MAX_BATCH
            || q.offset > i64::MAX as usize
        {
            return Err(Error::Invalid("检索范围或关键词"));
        }
        let query = q.query.trim();
        // Trigrams do not cover 1/2-character terms. For those, use a literal
        // substring scan within this scope. Never interpret arbitrary FTS syntax.
        let indexed = query.chars().take(3).count() == 3;
        let filter = if query.is_empty() {
            "?3=''"
        } else if indexed {
            "id IN (SELECT rowid FROM words WHERE words MATCH ?3)"
        } else if !query.bytes().any(|b| b.is_ascii_alphabetic()) {
            // SQLite lower() changes ASCII letters only. Avoid copying and
            // folding five complete fields for a short CJK or numeric term.
            "(instr(title,?3) OR instr(url,?3) OR instr(body,?3) OR instr(anchor,?3) OR instr(folder,?3))"
        } else {
            "(instr(lower(title),?3) OR instr(lower(url),?3) OR instr(lower(body),?3) OR instr(lower(anchor),?3) OR instr(lower(folder),?3))"
        };
        let value = if indexed {
            format!("\"{}\"", query.replace('"', "\"\""))
        } else {
            query.to_ascii_lowercase()
        };
        let site = q.site.map(|s| s.trim().to_ascii_lowercase());
        let mut stmt=self.db.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM records WHERE workspace=?1 AND environment=?2 AND purging=0 AND {filter}
            AND (?4 IS NULL OR kind=?4) AND (?5 IS NULL OR updated_ms>=?5)
            AND (?6 IS NULL OR updated_ms<?6) AND (?7 IS NULL OR host=?7)
            ORDER BY updated_ms DESC, id DESC LIMIT ?8 OFFSET ?9"))?;
        let rows = stmt.query_map(
            params![
                q.scope.workspace,
                q.scope.environment,
                value,
                q.kind.map(|v| v as i64),
                q.since_ms,
                q.before_ms,
                site,
                q.limit as i64,
                q.offset as i64
            ],
            decode,
        )?;
        let mut result = Vec::new();
        let mut bytes = 0;
        for r in rows {
            let r = r?;
            bytes += r.title.len() + r.url.len() + r.body.len() + r.folder.len() + r.anchor.len();
            if bytes > MAX_RESULT {
                return Err(Error::Invalid("检索结果过大，请缩小范围或分页"));
            }
            result.push(r)
        }
        Ok(result)
    }

    pub fn totals(&self, s: Scope) -> Result<Totals> {
        let tx = self.db.unchecked_transaction()?;
        let mut totals = tx.query_row(
            "SELECT count(*),count(*) FILTER(WHERE kind=2),count(*) FILTER(WHERE kind=1),count(*) FILTER(WHERE kind=3),
            coalesce(sum(octet_length(title)+octet_length(url)+octet_length(body)+octet_length(anchor)+octet_length(folder)),0)
            FROM records WHERE workspace=? AND environment=? AND purging=0",params![s.workspace,s.environment],
            |r|Ok(Totals{records:r.get(0)?,history:r.get(1)?,bookmarks:r.get(2)?,notes:r.get(3)?,bytes:r.get(4)?}))?;
        totals.bytes = totals
            .bytes
            .saturating_add(crate::screenshot::size(&tx, s, "")?);
        tx.commit()?;
        Ok(totals)
    }

    pub fn rebuild_index(&mut self) -> Result<()> {
        self.finish_cleanup()?;
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        t.execute_batch(
            "INSERT INTO words(words) VALUES('rebuild');
            INSERT INTO words(words,rank) VALUES('integrity-check',1);",
        )?;
        t.commit()?;
        Ok(())
    }

    pub fn pending_cleanup(&self) -> Result<Cleanup> {
        Ok(self.db.query_row("SELECT (SELECT count(*) FROM records WHERE purging=1),pending_checkpoint FROM profile WHERE singleton=1",[],
            |r|Ok(Cleanup{records:r.get(0)?,pending_checkpoint:r.get(1)?}))?)
    }

    /// Commits revocation before slower erasure. A crash after this point can
    /// delay physical removal, but reads, exports and imports cannot resurrect it.
    pub fn begin_delete(&mut self, s: Scope, id: u64, version: u64) -> Result<()> {
        self.begin_delete_all(s, &[(id, version)])
    }

    pub fn begin_delete_all(&mut self, s: Scope, rows: &[(u64, u64)]) -> Result<()> {
        if rows.is_empty() || rows.len() > MAX_BATCH {
            return Err(Error::Invalid("删除范围"));
        }
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (id, version) in rows {
            if t.prepare_cached("UPDATE records SET purging=1 WHERE id=? AND version=? AND workspace=? AND environment=? AND purging=0")?
                .execute(params![id,version,s.workspace,s.environment])?!=1 {
                return Err(Error::Conflict)
            }
        }
        revoke_marked(&t)?;
        t.commit()?;
        Ok(())
    }

    pub fn delete(&mut self, scope: Scope, id: u64, version: u64) -> Result<()> {
        self.begin_delete(scope, id, version)?;
        // The revocation already committed. Never suppress the host's
        // invalidation notice because a checkpoint is waiting for a reader.
        let _ = self.finish_cleanup();
        Ok(())
    }

    pub fn clear_history(&mut self, s: Scope) -> Result<usize> {
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n=t.execute("UPDATE records SET purging=1 WHERE workspace=? AND environment=? AND kind=? AND purging=0",
            params![s.workspace,s.environment,Kind::History as i64])?;
        if n > 0 {
            revoke_marked(&t)?;
        }
        t.commit()?;
        let _ = self.finish_cleanup();
        Ok(n)
    }

    pub fn finish_cleanup(&mut self) -> Result<Cleanup> {
        let current = self.pending_cleanup()?;
        if current.records > 0 {
            let t = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            t.execute("DELETE FROM records WHERE purging=1", [])?;
            t.commit()?;
        }
        if current.pending_checkpoint {
            let busy = self
                .db
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                    r.get::<_, i64>(0)
                })?;
            if busy == 0 {
                self.db.execute(
                    "UPDATE profile SET pending_checkpoint=0 WHERE singleton=1",
                    [],
                )?;
            }
        }
        self.pending_cleanup()
    }

    /// Plain, local, scope-bound export. Contains no hidden rows, browser state,
    /// download payloads, credentials, full revision history or grant information.
    pub fn export(&self, s: Scope, dest: impl AsRef<Path>) -> Result<usize> {
        let path = dest.as_ref();
        let _lease = crate::local_path::pin_parent(path)?;
        let mut f = NamedTempFile::new_in(crate::local_path::output(path)?)?;
        let mut stmt=self.db.prepare(&format!("SELECT {COLUMNS} FROM records WHERE workspace=? AND environment=? AND purging=0 ORDER BY position,id"))?;
        let rows = stmt.query_map(params![s.workspace, s.environment], decode)?;
        let mut count = 0;
        f.write_all(b"{\"schema\":1,\"records\":[")?;
        for row in rows {
            if count > 0 {
                f.write_all(b",")?
            }
            serde_json::to_writer(&mut f, &row?)?;
            count += 1;
        }
        f.write_all(b"]}\n")?;
        f.as_file().sync_all()?;
        crate::local_path::output(path)?;
        f.persist_noclobber(path).map_err(|e| Error::Io(e.error))?;
        Ok(count)
    }
}

pub(crate) fn revoke_marked(db: &Connection) -> Result<()> {
    let mut rows = db.prepare(
        "SELECT workspace,environment,kind,url FROM records WHERE purging=1 AND kind IN (1,2)",
    )?;
    let mut removed = db.prepare("INSERT OR IGNORE INTO removed VALUES(?,?,?)")?;
    let mut marked = rows.query([])?;
    while let Some(row) = marked.next()? {
        let fingerprint = crate::model::link_hash(row.get(2)?, row.get::<_, String>(3)?.as_str());
        removed.execute(params![
            row.get::<_, u64>(0)?,
            row.get::<_, u64>(1)?,
            fingerprint
        ])?;
    }
    db.execute_batch("INSERT OR IGNORE INTO removed(workspace,environment,import_key)
        SELECT workspace,environment,import_key FROM records WHERE purging=1 AND import_key IS NOT NULL;
        UPDATE profile SET erase_epoch=erase_epoch+1,pending_checkpoint=1 WHERE singleton=1;")?;
    Ok(())
}
